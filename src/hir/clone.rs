//! clone_reidentified：HIR 唯一的复制原语。
//!
//! 复制出来的是**新身份**的等价树：每个节点拿一个新 NodeId，scopes 统一改为本次实例化的
//! 新作用域，span.expansion 统一改为本次展开帧（若提供）。模板树本身不被改动。
//!
//! 实现是**后序遍历 + 结果栈**，与 walk.rs 共用同一份子节点顺序描述，因此 20,000 层
//! 嵌套同样不需要线程栈。

use std::collections::VecDeque;

use super::id::NodeIdGen;
use super::node::{
    HirCallee, HirExpr, HirExprKind, HirImplMethod, HirMatchArm, HirParam, HirPlace, HirSelectArm,
    HirSliceAxis, HirSpawnTarget, HirStmt, HirStmtKind, HirStructField, HirTraitMethod,
};
use super::scope::{MacroScopeId, MacroScopeSet, MacroScopeTable};
use super::span::{ExpansionId, HirSpan};
use super::walk::{HirChildRef, children_of_expr, children_of_stmt};

/// 克隆时如何传播展开帧。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpansionMode {
    Replace,
    Fill,
}

/// 克隆上下文：显式接收分配器与作用域表，因此同一模板可被实例化任意次。
pub struct CloneCtx<'a> {
    pub ids: &'a mut NodeIdGen,
    pub scopes: &'a mut MacroScopeTable,
    pub expansion: Option<ExpansionId>,
    /// 本次实例化的新作用域父节点；None 表示保留模板原有作用域。
    pub add_scope_parent: Option<MacroScopeId>,
    expansion_mode: ExpansionMode,
    force_scope: bool,
    assigned: Option<MacroScopeId>,
}

impl<'a> CloneCtx<'a> {
    pub fn new(
        ids: &'a mut NodeIdGen,
        scopes: &'a mut MacroScopeTable,
        expansion: Option<ExpansionId>,
        add_scope_parent: Option<MacroScopeId>,
    ) -> Self {
        Self {
            ids,
            scopes,
            expansion,
            add_scope_parent,
            expansion_mode: ExpansionMode::Replace,
            force_scope: false,
            assigned: None,
        }
    }

    /// Clone a template into a fresh expansion scope. `parent` may be empty for
    /// top-level expansions; the scope is still allocated deterministically.
    pub fn new_expansion(
        ids: &'a mut NodeIdGen,
        scopes: &'a mut MacroScopeTable,
        expansion: ExpansionId,
        parent: Option<MacroScopeId>,
    ) -> Self {
        Self {
            ids,
            scopes,
            expansion: Some(expansion),
            add_scope_parent: parent,
            expansion_mode: ExpansionMode::Replace,
            force_scope: true,
            assigned: None,
        }
    }

    /// Clone a call-site argument with fresh identity while retaining its
    /// lexical scopes and any existing, more precise expansion backtrace.
    pub fn new_splice(
        ids: &'a mut NodeIdGen,
        scopes: &'a mut MacroScopeTable,
        expansion: ExpansionId,
    ) -> Self {
        Self {
            ids,
            scopes,
            expansion: Some(expansion),
            add_scope_parent: None,
            expansion_mode: ExpansionMode::Fill,
            force_scope: false,
            assigned: None,
        }
    }

    fn scope_set(&mut self, original: MacroScopeSet) -> MacroScopeSet {
        if !self.force_scope && self.add_scope_parent.is_none() {
            return original;
        }
        let scope = match self.assigned {
            Some(scope) => scope,
            None => {
                let parent = if self.force_scope {
                    self.add_scope_parent
                } else {
                    self.add_scope_parent.or(original.head())
                };
                let scope = self.scopes.push(parent);
                self.assigned = Some(scope);
                scope
            }
        };
        MacroScopeSet::from_head(scope)
    }

    fn span(&self, original: HirSpan) -> HirSpan {
        match (self.expansion, self.expansion_mode) {
            (Some(expansion), ExpansionMode::Replace) => original.with_expansion(expansion),
            (Some(expansion), ExpansionMode::Fill) => original.with_expansion_if_none(expansion),
            (None, _) => original,
        }
    }
}

// 重建结果栈项：只在克隆的临时栈上存在，装箱只会给克隆路径多加一次分配。
#[allow(clippy::large_enum_variant)]
enum Built {
    Expr(HirExpr),
    Stmt(HirStmt),
}

/// 后序重建时按原顺序取出的子节点。
struct Kids(VecDeque<Built>);

impl Kids {
    fn expr(&mut self) -> HirExpr {
        match self.0.pop_front() {
            Some(Built::Expr(expr)) => expr,
            _ => unreachable!("克隆顺序错位：期望表达式子节点"),
        }
    }

    fn expr_box(&mut self) -> Box<HirExpr> {
        Box::new(self.expr())
    }

    fn stmt(&mut self) -> HirStmt {
        match self.0.pop_front() {
            Some(Built::Stmt(stmt)) => stmt,
            _ => unreachable!("克隆顺序错位：期望语句子节点"),
        }
    }

    fn stmt_box(&mut self) -> Box<HirStmt> {
        Box::new(self.stmt())
    }

    fn opt_expr(&mut self, present: bool) -> Option<HirExpr> {
        if present { Some(self.expr()) } else { None }
    }

    fn opt_expr_box(&mut self, present: bool) -> Option<Box<HirExpr>> {
        if present { Some(self.expr_box()) } else { None }
    }

    fn opt_stmt_box(&mut self, present: bool) -> Option<Box<HirStmt>> {
        if present { Some(self.stmt_box()) } else { None }
    }
}

fn preorder(root: HirChildRef<'_>) -> (Vec<HirChildRef<'_>>, Vec<usize>) {
    let mut order = Vec::new();
    let mut counts = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        order.push(node);
        let mut kids = Vec::new();
        match node {
            HirChildRef::Expr(expr) => children_of_expr(expr, &mut kids),
            HirChildRef::Stmt(stmt) => children_of_stmt(stmt, &mut kids),
        }
        counts.push(kids.len());
        for kid in kids.into_iter().rev() {
            stack.push(kid);
        }
    }
    (order, counts)
}

/// 深拷贝表达式子树，重新分配全部身份。
pub fn clone_expr(src: &HirExpr, ctx: &mut CloneCtx<'_>) -> HirExpr {
    let (order, counts) = preorder(HirChildRef::Expr(src));
    let mut results: Vec<Built> = Vec::with_capacity(order.len());
    for (index, node) in order.iter().enumerate().rev() {
        let mut kids = VecDeque::with_capacity(counts[index]);
        for _ in 0..counts[index] {
            kids.push_back(results.pop().expect("子节点已按后序建好"));
        }
        let built = match node {
            HirChildRef::Expr(expr) => Built::Expr(rebuild_expr(expr, Kids(kids), ctx)),
            HirChildRef::Stmt(stmt) => Built::Stmt(rebuild_stmt(stmt, Kids(kids), ctx)),
        };
        results.push(built);
    }
    match results.pop() {
        Some(Built::Expr(root)) => root,
        _ => unreachable!("根节点必然先被重建"),
    }
}

/// 深拷贝语句子树，重新分配全部身份。
pub fn clone_stmt(src: &HirStmt, ctx: &mut CloneCtx<'_>) -> HirStmt {
    let (order, counts) = preorder(HirChildRef::Stmt(src));
    let mut results: Vec<Built> = Vec::with_capacity(order.len());
    for (index, node) in order.iter().enumerate().rev() {
        let mut kids = VecDeque::with_capacity(counts[index]);
        for _ in 0..counts[index] {
            kids.push_back(results.pop().expect("子节点已按后序建好"));
        }
        let built = match node {
            HirChildRef::Expr(expr) => Built::Expr(rebuild_expr(expr, Kids(kids), ctx)),
            HirChildRef::Stmt(stmt) => Built::Stmt(rebuild_stmt(stmt, Kids(kids), ctx)),
        };
        results.push(built);
    }
    match results.pop() {
        Some(Built::Stmt(root)) => root,
        _ => unreachable!("根节点必然先被重建"),
    }
}

fn clone_callee(src: &HirCallee, kids: &mut Kids) -> HirCallee {
    match src {
        HirCallee::Name(name) => HirCallee::Name(name.clone()),
        HirCallee::GenericName { name, type_args } => HirCallee::GenericName {
            name: name.clone(),
            type_args: type_args.clone(),
        },
        HirCallee::Var(name) => HirCallee::Var(name.clone()),
        HirCallee::Method(a, b) => HirCallee::Method(a.clone(), b.clone()),
        HirCallee::Evaluated(_) => HirCallee::Evaluated(kids.expr_box()),
        HirCallee::Builtin(op) => HirCallee::Builtin(*op),
    }
}

fn rebuild_params(src: &[HirParam], kids: &mut Kids) -> Vec<HirParam> {
    src.iter()
        .map(|param| HirParam {
            name: param.name.clone(),
            type_hint: param.type_hint.clone(),
            default: kids.opt_expr(param.default.is_some()),
            span: param.span,
        })
        .collect()
}

fn rebuild_expr(src: &HirExpr, mut kids: Kids, ctx: &mut CloneCtx<'_>) -> HirExpr {
    let kind = match &src.kind {
        HirExprKind::Literal(literal) => HirExprKind::Literal(literal.clone()),
        HirExprKind::Variable(name) => HirExprKind::Variable(name.clone()),
        HirExprKind::Binary { op, .. } => HirExprKind::Binary {
            left: kids.expr_box(),
            op: *op,
            right: kids.expr_box(),
        },
        HirExprKind::Call {
            callee,
            args,
            named_args,
        } => {
            let callee = clone_callee(callee, &mut kids);
            let args = (0..args.len()).map(|_| kids.expr()).collect();
            let named = named_args
                .iter()
                .map(|(name, _)| (name.clone(), kids.expr()))
                .collect();
            HirExprKind::Call {
                callee,
                args,
                named_args: named,
            }
        }
        HirExprKind::MethodCall {
            method,
            args,
            named_args,
            ..
        } => {
            let receiver = kids.expr_box();
            let args = (0..args.len()).map(|_| kids.expr()).collect();
            let named = named_args
                .iter()
                .map(|(name, _)| (name.clone(), kids.expr()))
                .collect();
            HirExprKind::MethodCall {
                receiver,
                method: method.clone(),
                args,
                named_args: named,
            }
        }
        HirExprKind::Closure {
            type_params,
            params,
            ..
        } => HirExprKind::Closure {
            type_params: type_params.clone(),
            params: rebuild_params(params, &mut kids),
            body: kids.stmt_box(),
        },
        HirExprKind::Match { arms, .. } => {
            let scrutinee = kids.expr_box();
            let rebuilt: Vec<HirMatchArm> = arms
                .iter()
                .map(|arm| HirMatchArm {
                    pattern: arm.pattern.clone(),
                    guard: kids.opt_expr(arm.guard.is_some()),
                    body: kids.stmt(),
                })
                .collect();
            HirExprKind::Match {
                scrutinee,
                arms: rebuilt,
            }
        }
        HirExprKind::Unpack {
            bindings,
            else_branch,
            ..
        } => {
            let rebuilt: Vec<crate::hir::HirUnpackBinding> = bindings
                .iter()
                .map(|b| crate::hir::HirUnpackBinding {
                    scrutinee: kids.expr(),
                    var: b.var.clone(),
                    target_type: b.target_type.clone(),
                })
                .collect();
            HirExprKind::Unpack {
                bindings: rebuilt,
                body: kids.stmt_box(),
                else_branch: kids.opt_stmt_box(else_branch.is_some()),
            }
        }
        HirExprKind::If { else_branch, .. } => HirExprKind::If {
            cond: kids.expr_box(),
            then_branch: kids.stmt_box(),
            else_branch: kids.opt_stmt_box(else_branch.is_some()),
        },
        HirExprKind::Or { .. } => HirExprKind::Or {
            left: kids.expr_box(),
            right: kids.expr_box(),
        },
        HirExprKind::And { .. } => HirExprKind::And {
            left: kids.expr_box(),
            right: kids.expr_box(),
        },
        HirExprKind::Pipe { .. } => HirExprKind::Pipe {
            left: kids.expr_box(),
            right: kids.expr_box(),
        },
        HirExprKind::List(items) => {
            HirExprKind::List((0..items.len()).map(|_| kids.expr()).collect())
        }
        HirExprKind::Index { .. } => HirExprKind::Index {
            object: kids.expr_box(),
            index: kids.expr_box(),
        },
        HirExprKind::Field { field, .. } => HirExprKind::Field {
            object: kids.expr_box(),
            field: field.clone(),
        },
        HirExprKind::Dict(entries) => HirExprKind::Dict(
            (0..entries.len())
                .map(|_| (kids.expr(), kids.expr()))
                .collect(),
        ),
        HirExprKind::Tuple(items) => {
            HirExprKind::Tuple((0..items.len()).map(|_| kids.expr()).collect())
        }
        HirExprKind::DynTrait {
            trait_name,
            generics,
            ..
        } => HirExprKind::DynTrait {
            expr: kids.expr_box(),
            trait_name: trait_name.clone(),
            generics: generics.clone(),
        },
        HirExprKind::NumericCast { target, .. } => HirExprKind::NumericCast {
            expr: kids.expr_box(),
            target: target.clone(),
        },
        HirExprKind::TensorSlice { axes, .. } => {
            let target = kids.expr_box();
            let rebuilt: Vec<HirSliceAxis> = axes
                .iter()
                .map(|axis| match axis {
                    HirSliceAxis::Index(_) => HirSliceAxis::Index(kids.expr_box()),
                    HirSliceAxis::Range { start, stop, step } => HirSliceAxis::Range {
                        start: kids.opt_expr_box(start.is_some()),
                        stop: kids.opt_expr_box(stop.is_some()),
                        step: kids.opt_expr_box(step.is_some()),
                    },
                    HirSliceAxis::Ellipsis => HirSliceAxis::Ellipsis,
                    HirSliceAxis::NewAxis => HirSliceAxis::NewAxis,
                })
                .collect();
            HirExprKind::TensorSlice {
                target,
                axes: rebuilt,
            }
        }
        HirExprKind::Try { .. } => HirExprKind::Try {
            expr: kids.expr_box(),
        },
        HirExprKind::Perform { effect, args } => HirExprKind::Perform {
            effect: effect.clone(),
            args: (0..args.len()).map(|_| kids.expr()).collect(),
        },
        HirExprKind::Handle {
            effect, k_param, ..
        } => HirExprKind::Handle {
            effect: effect.clone(),
            body: kids.stmt_box(),
            handler: kids.stmt_box(),
            k_param: k_param.clone(),
        },
        HirExprKind::Quasiquote { segments } => HirExprKind::Quasiquote {
            segments: (0..segments.len()).map(|_| kids.expr()).collect(),
        },
        HirExprKind::Spawn { target } => HirExprKind::Spawn {
            target: match target {
                HirSpawnTarget::Call {
                    callee,
                    args,
                    named_args,
                } => HirSpawnTarget::Call {
                    callee: clone_callee(callee, &mut kids),
                    args: (0..args.len()).map(|_| kids.expr()).collect(),
                    named_args: named_args
                        .iter()
                        .map(|(name, _)| (name.clone(), kids.expr()))
                        .collect(),
                },
                HirSpawnTarget::MethodCall {
                    method,
                    args,
                    named_args,
                    ..
                } => HirSpawnTarget::MethodCall {
                    receiver: kids.expr_box(),
                    method: method.clone(),
                    args: (0..args.len()).map(|_| kids.expr()).collect(),
                    named_args: named_args
                        .iter()
                        .map(|(name, _)| (name.clone(), kids.expr()))
                        .collect(),
                },
                HirSpawnTarget::Expr(_) => HirSpawnTarget::Expr(kids.expr_box()),
            },
        },
        HirExprKind::Block(_) => HirExprKind::Block(kids.stmt_box()),
    };
    HirExpr::new(
        ctx.ids.alloc(),
        ctx.span(src.span),
        ctx.scope_set(src.scopes),
        kind,
    )
}

fn rebuild_struct_fields(src: &[HirStructField], kids: &mut Kids) -> Vec<HirStructField> {
    src.iter()
        .map(|field| HirStructField {
            name: field.name.clone(),
            type_hint: field.type_hint.clone(),
            default: kids.opt_expr(field.default.is_some()),
            tags: field.tags.clone(),
        })
        .collect()
}

fn rebuild_trait_methods(src: &[HirTraitMethod], kids: &mut Kids) -> Vec<HirTraitMethod> {
    src.iter()
        .map(|method| HirTraitMethod {
            name: method.name.clone(),
            type_params: method.type_params.clone(),
            param_kinds: method.param_kinds.clone(),
            params: rebuild_params(&method.params, kids),
            return_type: method.return_type.clone(),
            effect_annotation: method.effect_annotation.clone(),
            default_body: kids.opt_stmt_box(method.default_body.is_some()),
            has_self: method.has_self,
        })
        .collect()
}

fn rebuild_impl_methods(src: &[HirImplMethod], kids: &mut Kids) -> Vec<HirImplMethod> {
    src.iter()
        .map(|method| HirImplMethod {
            name: method.name.clone(),
            type_params: method.type_params.clone(),
            param_kinds: method.param_kinds.clone(),
            params: rebuild_params(&method.params, kids),
            return_type: method.return_type.clone(),
            effect_annotation: method.effect_annotation.clone(),
            body: kids.stmt_box(),
            has_self: method.has_self,
        })
        .collect()
}

fn rebuild_select_arms(src: &[HirSelectArm], kids: &mut Kids) -> Vec<HirSelectArm> {
    src.iter()
        .map(|arm| match arm {
            HirSelectArm::Recv { binding, .. } => HirSelectArm::Recv {
                binding: binding.clone(),
                channel: kids.expr_box(),
                body: kids.stmt_box(),
            },
            HirSelectArm::Send { .. } => HirSelectArm::Send {
                channel: kids.expr_box(),
                value: kids.expr_box(),
                body: kids.stmt_box(),
            },
            HirSelectArm::Timeout { .. } => HirSelectArm::Timeout {
                ms: kids.expr_box(),
                body: kids.stmt_box(),
            },
            HirSelectArm::Default { .. } => HirSelectArm::Default {
                body: kids.stmt_box(),
            },
        })
        .collect()
}

fn rebuild_place(src: &HirPlace, kids: &mut Kids) -> HirPlace {
    match src {
        HirPlace::Local(name) => HirPlace::Local(name.clone()),
        HirPlace::Field { object, field } => HirPlace::Field {
            object: Box::new(rebuild_place(object, kids)),
            field: field.clone(),
        },
        HirPlace::Index { object, index: _ } => HirPlace::Index {
            object: Box::new(rebuild_place(object, kids)),
            index: kids.expr(),
        },
    }
}

fn rebuild_stmt(src: &HirStmt, mut kids: Kids, ctx: &mut CloneCtx<'_>) -> HirStmt {
    let kind = match &src.kind {
        HirStmtKind::Block(stmts) => {
            HirStmtKind::Block((0..stmts.len()).map(|_| kids.stmt()).collect())
        }
        HirStmtKind::Let {
            name,
            mutable,
            type_hint,
            value,
            init_body,
        } => HirStmtKind::Let {
            name: name.clone(),
            mutable: *mutable,
            type_hint: type_hint.clone(),
            value: kids.opt_expr(value.is_some()),
            init_body: kids.opt_stmt_box(init_body.is_some()),
        },
        HirStmtKind::Assign { target, value: _ } => HirStmtKind::Assign {
            target: rebuild_place(target, &mut kids),
            value: kids.expr(),
        },
        HirStmtKind::FnDef {
            name,
            type_params,
            param_kinds,
            params,
            return_type,
            effect_annotation,
            ..
        } => {
            let params = rebuild_params(params, &mut kids);
            HirStmtKind::FnDef {
                name: name.clone(),
                type_params: type_params.clone(),
                param_kinds: param_kinds.clone(),
                params,
                return_type: return_type.clone(),
                effect_annotation: effect_annotation.clone(),
                body: kids.stmt_box(),
            }
        }
        HirStmtKind::Loop { var, label, .. } => HirStmtKind::Loop {
            var: var.clone(),
            iterable: kids.expr(),
            body: kids.stmt_box(),
            label: *label,
        },
        HirStmtKind::While { label, .. } => HirStmtKind::While {
            cond: kids.expr(),
            body: kids.stmt_box(),
            label: *label,
        },
        HirStmtKind::Return(_) => HirStmtKind::Return(kids.opt_expr(src_has_return_value(src))),
        HirStmtKind::Break { label } => HirStmtKind::Break { label: *label },
        HirStmtKind::Continue { label } => HirStmtKind::Continue { label: *label },
        HirStmtKind::TypeAlias { name, target } => HirStmtKind::TypeAlias {
            name: name.clone(),
            target: target.clone(),
        },
        HirStmtKind::EnumDef {
            name,
            type_params,
            const_params,
            param_kinds,
            variants,
        } => HirStmtKind::EnumDef {
            name: name.clone(),
            type_params: type_params.clone(),
            const_params: const_params.clone(),
            param_kinds: param_kinds.clone(),
            variants: variants.clone(),
        },
        HirStmtKind::StructDef {
            name,
            type_params,
            const_params,
            param_kinds,
            fields,
        } => {
            let fields = rebuild_struct_fields(fields, &mut kids);
            HirStmtKind::StructDef {
                name: name.clone(),
                type_params: type_params.clone(),
                const_params: const_params.clone(),
                param_kinds: param_kinds.clone(),
                fields,
            }
        }
        HirStmtKind::TraitDef {
            name,
            type_params,
            parents,
            methods,
        } => {
            let methods = rebuild_trait_methods(methods, &mut kids);
            HirStmtKind::TraitDef {
                name: name.clone(),
                type_params: type_params.clone(),
                parents: parents.clone(),
                methods,
            }
        }
        HirStmtKind::ImplDef {
            type_params,
            const_params,
            param_kinds,
            trait_name,
            trait_generics,
            target_type,
            target_generics,
            methods,
        } => {
            let methods = rebuild_impl_methods(methods, &mut kids);
            HirStmtKind::ImplDef {
                type_params: type_params.clone(),
                const_params: const_params.clone(),
                param_kinds: param_kinds.clone(),
                trait_name: trait_name.clone(),
                trait_generics: trait_generics.clone(),
                target_type: target_type.clone(),
                target_generics: target_generics.clone(),
                methods,
            }
        }
        HirStmtKind::KernelDef {
            name,
            params,
            shared,
            body,
        } => HirStmtKind::KernelDef {
            name: name.clone(),
            params: params.clone(),
            shared: shared.clone(),
            body: (0..body.len()).map(|_| kids.stmt()).collect(),
        },
        HirStmtKind::NoGrad { .. } => HirStmtKind::NoGrad {
            body: kids.stmt_box(),
        },
        HirStmtKind::Defer { .. } => HirStmtKind::Defer {
            body: kids.stmt_box(),
        },
        HirStmtKind::Module(path) => HirStmtKind::Module(path.clone()),
        HirStmtKind::Use(path) => HirStmtKind::Use(path.clone()),
        HirStmtKind::MacroDef { name, params, .. } => HirStmtKind::MacroDef {
            name: name.clone(),
            params: params.clone(),
            body: kids.stmt_box(),
        },
        HirStmtKind::EffectSig {
            name,
            params,
            result,
        } => HirStmtKind::EffectSig {
            name: name.clone(),
            params: params.clone(),
            result: result.clone(),
        },
        HirStmtKind::Parallel { .. } => HirStmtKind::Parallel {
            body: kids.stmt_box(),
        },
        HirStmtKind::Public { names, .. } => HirStmtKind::Public {
            names: names.clone(),
            decl: kids.stmt_box(),
        },
        HirStmtKind::Worker { name, .. } => HirStmtKind::Worker {
            name: name.clone(),
            body: kids.stmt_box(),
        },
        HirStmtKind::Transaction { .. } => HirStmtKind::Transaction {
            body: kids.stmt_box(),
            compensation: kids.stmt_box(),
        },
        HirStmtKind::Eval {
            name,
            tolerance,
            replay_path,
            expects,
            ..
        } => HirStmtKind::Eval {
            name: name.clone(),
            given: kids.expr(),
            expects: (0..expects.len()).map(|_| kids.expr()).collect(),
            tolerance: *tolerance,
            replay_path: replay_path.clone(),
        },
        HirStmtKind::Aggregate { name, .. } => HirStmtKind::Aggregate {
            name: name.clone(),
            value: kids.expr(),
        },
        HirStmtKind::Commit => HirStmtKind::Commit,
        HirStmtKind::Rollback => HirStmtKind::Rollback,
        HirStmtKind::Select { arms } => HirStmtKind::Select {
            arms: rebuild_select_arms(arms, &mut kids),
        },
        HirStmtKind::Expr(_) => HirStmtKind::Expr(kids.expr()),
    };
    HirStmt::new(
        ctx.ids.alloc(),
        ctx.span(src.span),
        ctx.scope_set(src.scopes),
        kind,
    )
}

fn src_has_return_value(src: &HirStmt) -> bool {
    matches!(&src.kind, HirStmtKind::Return(Some(_)))
}
