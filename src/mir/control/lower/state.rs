//! 降低器的状态机：模块级程序状态、单函数作用域、词法绑定解析。
//!
//! 本文件由旧 lower.rs 的 SSA 构造函数移植而来（遍历层换成 HIR，构造逻辑不变）：
//! - ProgramLowerer 收集模块级全局槽、函数表、结构体/枚举元信息；
//! - FuncScope 持有单个函数的已降低基本块、SSA 寄存器、局部槽与 upvalue 描述；
//! - ScopeStack 维护跨函数帧的变量解析、捕获链与默认参数前导逻辑。

use std::collections::{HashMap, HashSet};

use crate::common::Span;
use crate::common::results::{
    CastKind, ConstantValue, ImplMethodKey, MethodEffectKey, MethodMember, MethodOwner,
};
use crate::common::types::{Type, TypeHint, TypeId};
use crate::hir::results::TypeckResults;
use crate::hir::{
    HirCallee, HirChildRef, HirExpr, HirExprKind, HirParam, HirSpan, HirSpawnTarget, HirStmt,
    HirStmtKind, LabelId, children_of_expr, children_of_stmt,
};
use crate::mir::control::error::{LoweringError, LoweringResult};
use crate::mir::control::ir::{
    BasicBlock, BlockId, BuiltinFnId, CaptureSource, ControlConst, ControlFunction, ControlInst,
    ControlTerminator, FnId, FunctionKind, GlobalKind, GlobalMeta, GlobalSlot, KillMask, LocalSlot,
    SymbolId, SymbolTable, UpvalueDesc, UpvalueSlot, VReg,
};

use super::exports::ExportBindings;

/// 一条语句/表达式的降低结果。
pub(super) enum FlowState {
    /// 控制线性继续，当前块产出 SSA 寄存器 reg。
    Active(VReg),
    /// 当前基本块已终止（Return/Break/Continue/TailCall）。
    Terminated,
}

/// 当前函数的循环目标（continue/break 跳转块）。
#[derive(Clone, Copy)]
pub(super) struct LoopTargets {
    pub(super) label: Option<LabelId>,
    pub(super) continue_bb: BlockId,
    pub(super) break_bb: BlockId,
}

/// 模块级降低状态，由 main 与全部嵌套函数共享。
pub(super) struct ProgramLowerer<'a> {
    pub(super) results: &'a TypeckResults,
    pub(super) symbols: SymbolTable,
    pub(super) functions: Vec<ControlFunction>,
    pub(super) globals: Vec<GlobalMeta>,
    pub(super) global_by_name: HashMap<String, GlobalSlot>,
    pub(super) exports: ExportBindings,
    /// (parent_fn, child_fn) 边，用于全部函数降低完后统一传播 shared = true。
    pub(super) parent_edges: Vec<(FnId, FnId)>,
    /// 预扫描到的顶层 task 形参签名 (name, has_default)，用于静态关键字重排与默认槽填充。
    pub(super) task_param_specs: HashMap<FnId, Vec<(String, bool)>>,
    /// 名义 struct 泛型元信息 (type_params, const_params)。
    pub(super) struct_const_meta: HashMap<String, (Vec<String>, Vec<String>)>,
    /// 名义 struct 字段表 struct_name -> { field_name -> (declaration_slot, Option<nested_base_type>) }。
    pub(super) struct_fields: HashMap<String, HashMap<String, (u32, Option<String>)>>,
    /// 顶层 task 声明的返回名义类型名 task_name -> base_type。
    pub(super) task_return_type: HashMap<String, String>,
    /// main 全局槽的静态名义 struct 类型。
    pub(super) global_struct_ty: HashMap<GlobalSlot, String>,
}

impl<'a> ProgramLowerer<'a> {
    /// Construct the statically scoped program lowerer.
    pub(super) fn new(results: &'a TypeckResults) -> Self {
        Self {
            results,
            symbols: results.symbols().clone(),
            functions: Vec::new(),
            globals: Vec::new(),
            global_by_name: HashMap::new(),
            exports: ExportBindings::default(),
            parent_edges: Vec::new(),
            task_param_specs: HashMap::new(),
            struct_const_meta: HashMap::new(),
            struct_fields: HashMap::new(),
            task_return_type: HashMap::new(),
            global_struct_ty: HashMap::new(),
        }
    }

    /// Validate every conclusion that lowering needs for one expression node.
    ///
    /// Validation is intentionally performed at the lowering boundary rather than
    /// reconstructed from syntax. A missing or contradictory conclusion is a
    /// compiler internal error and never authorizes a name-based fallback.
    pub(super) fn validate_expr(&self, expr: &HirExpr) -> LoweringResult<()> {
        let id = expr.id();
        let ty_id = self
            .results
            .expr_type_id(id)
            .ok_or_else(|| missing_conclusion(expr, "expr_types", "expression type"))?;
        let ty = self.results.resolve_type(ty_id);

        match &expr.kind {
            HirExprKind::MethodCall {
                receiver, method, ..
            } => self.validate_method_resolution(expr, Some(receiver), method, None)?,
            HirExprKind::Call {
                callee: HirCallee::Method(_, method),
                args,
                ..
            } => self.validate_method_resolution(expr, args.first(), method, None)?,
            HirExprKind::Field { object, field } => self.validate_method_resolution(
                expr,
                Some(object),
                field,
                Some(MethodMember::Field),
            )?,
            HirExprKind::DynTrait {
                expr: _inner,
                trait_name,
                generics,
            } => self.validate_dyn_trait_cast(expr, trait_name, generics)?,
            HirExprKind::NumericCast { target, .. } => {
                let cast = self
                    .results
                    .cast_conclusion(expr.id())
                    .ok_or_else(|| missing_conclusion(expr, "cast_conclusions", "numeric cast"))?;
                if cast.kind != CastKind::As {
                    return Err(inconsistent_conclusion(
                        expr,
                        "cast_conclusions",
                        format!("expected As cast, found {:?}", cast.kind),
                    ));
                }
                self.validate_cast_conclusion(expr, cast)?;
                if target.to_type().as_dtype() != cast.plan.and_then(|plan| plan.target()) {
                    return Err(inconsistent_conclusion(
                        expr,
                        "cast_conclusions",
                        "numeric CastPlan target does not match the HIR target type",
                    ));
                }
            }
            _ => {}
        }

        if let Some(cast) = self.results.cast_conclusion(id) {
            self.validate_cast_attachment(expr, cast)?;
        }
        if let Type::Tensor { .. } = ty {
            super::tensor::validate_tensor_witness(self, expr, ty_id)?;
            super::tensor::validate_tensor_lowering_plan(self, expr, ty_id)?;
        }
        if let HirExprKind::Literal(literal) = &expr.kind {
            self.validate_constant_conclusion(expr, literal, ty_id)?;
        }

        if matches!(
            expr.kind,
            HirExprKind::MethodCall { .. }
                | HirExprKind::Perform { .. }
                | HirExprKind::Handle { .. }
                | HirExprKind::Spawn { .. }
        ) {
            self.results
                .expr_effect_id(id)
                .ok_or_else(|| missing_conclusion(expr, "expr_effects", "expression effect row"))?;
        }
        Ok(())
    }

    fn validate_method_resolution(
        &self,
        call: &HirExpr,
        receiver: Option<&HirExpr>,
        method: &str,
        expected_member: Option<MethodMember>,
    ) -> LoweringResult<()> {
        let receiver_ty_id = receiver
            .map(|receiver| {
                self.results.expr_type_id(receiver.id()).ok_or_else(|| {
                    missing_conclusion(receiver, "expr_types", "method receiver type")
                })
            })
            .transpose()?;
        let resolution = match self.results.method_resolution(call.id()) {
            Some(resolution) => resolution,
            None if expected_member.is_none()
                && receiver_ty_id.is_some_and(|ty_id| {
                    !method_resolution_required(self.results.resolve_type(ty_id))
                }) =>
            {
                return Ok(());
            }
            None => {
                return Err(missing_conclusion(
                    call,
                    "method_resolutions",
                    format!("method '{method}'"),
                ));
            }
        };
        let resolved_method = self.results.resolve_symbol(resolution.method);
        if resolved_method != method {
            return Err(inconsistent_conclusion(
                call,
                "method_resolutions",
                format!("HIR method '{method}' does not match resolved method '{resolved_method}'"),
            ));
        }
        if let Some(expected_member) = expected_member
            && resolution.member != expected_member
        {
            return Err(inconsistent_conclusion(
                call,
                "method_resolutions",
                format!(
                    "HIR member '{method}' expects {expected_member:?}, checker resolved {:?}",
                    resolution.member
                ),
            ));
        }
        if let Some(receiver_ty_id) = receiver_ty_id
            && resolution.receiver != receiver_ty_id
        {
            let resolved_receiver = self.results.resolve_type(resolution.receiver);
            let receiver_ty = self.results.resolve_type(receiver_ty_id);
            if !type_conclusion_consistent(resolved_receiver, receiver_ty) {
                return Err(inconsistent_conclusion(
                    call,
                    "method_resolutions",
                    format!(
                        "resolved receiver '{}' does not match checked receiver '{}'",
                        resolved_receiver.name(),
                        receiver_ty.name()
                    ),
                ));
            }
        }

        match &resolution.owner {
            MethodOwner::Trait(trait_name) => {
                let trait_resolution =
                    self.results.trait_resolution(call.id()).ok_or_else(|| {
                        missing_conclusion(
                            call,
                            "trait_resolutions",
                            format!("trait '{trait_name}' method '{method}'"),
                        )
                    })?;
                if !trait_resolution.matches_method_resolution(
                    self.results.arena(),
                    self.results.symbols(),
                    resolution,
                    trait_name,
                ) {
                    return Err(inconsistent_conclusion(
                        call,
                        "trait_resolutions",
                        format!("trait evidence does not match method resolution '{method}'"),
                    ));
                }
            }
            MethodOwner::Inherent | MethodOwner::External => {
                if self.results.trait_resolution(call.id()).is_some() {
                    return Err(inconsistent_conclusion(
                        call,
                        "trait_resolutions",
                        format!("non-trait method '{method}' has trait evidence"),
                    ));
                }
            }
        }
        let numeric_method = crate::common::numeric_cast::is_numeric_scalar_receiver(
            self.results.resolve_type(resolution.receiver),
        );
        if let Some(cast) = self.results.cast_conclusion(call.id()) {
            if resolution.member != MethodMember::Method {
                return Err(inconsistent_conclusion(
                    call,
                    "cast_conclusions",
                    "cast conclusion is attached to a field or non-method member",
                ));
            }
            if resolution.owner != MethodOwner::External {
                return Err(inconsistent_conclusion(
                    call,
                    "cast_conclusions",
                    format!(
                        "user-defined method resolution for '{method}' must not carry a cast conclusion"
                    ),
                ));
            }
            let kind = CastKind::from_method(method).ok_or_else(|| {
                inconsistent_conclusion(
                    call,
                    "cast_conclusions",
                    format!("method '{method}' is not a cast candidate"),
                )
            })?;
            if cast.kind != kind {
                return Err(inconsistent_conclusion(
                    call,
                    "cast_conclusions",
                    format!("expected {kind:?} cast, found {:?}", cast.kind),
                ));
            }
            if !resolution.has_builtin_signature {
                return Err(inconsistent_conclusion(
                    call,
                    "method_resolutions",
                    format!("cast method '{method}' has no builtin signature evidence"),
                ));
            }
            self.validate_cast_conclusion(call, cast)?;
        } else if numeric_method
            && resolution.owner == MethodOwner::External
            && CastKind::from_method(method).is_some()
        {
            return Err(missing_conclusion(
                call,
                "cast_conclusions",
                format!("numeric method '{method}'"),
            ));
        }
        Ok(())
    }

    pub(super) fn validate_spawn_target(
        &self,
        spawn: &HirExpr,
        target: &HirSpawnTarget,
    ) -> LoweringResult<()> {
        match target {
            HirSpawnTarget::MethodCall {
                receiver, method, ..
            } => {
                self.validate_method_resolution(spawn, Some(receiver), method, None)?;
                self.validate_spawn_method_effect_row(spawn, method)?;
            }
            HirSpawnTarget::Call {
                callee: HirCallee::Method(_, method),
                args,
                ..
            } => {
                self.validate_method_resolution(spawn, args.first(), method, None)?;
                self.validate_spawn_method_effect_row(spawn, method)?;
            }
            HirSpawnTarget::Call { .. } | HirSpawnTarget::Expr(_) => {}
        }
        Ok(())
    }

    fn validate_spawn_method_effect_row(
        &self,
        spawn: &HirExpr,
        method: &str,
    ) -> LoweringResult<()> {
        let Some(resolution) = self.results.method_resolution(spawn.id()) else {
            return Ok(());
        };
        if resolution.owner == MethodOwner::External {
            return Ok(());
        }
        let Some(key) = &resolution.method_effect_key else {
            return Err(missing_conclusion(
                spawn,
                "method_effect_rows",
                format!("resolved effect identity for spawned method '{method}'"),
            ));
        };
        if self.results.method_effect_row(key).is_none() {
            return Err(missing_conclusion(
                spawn,
                "method_effect_rows",
                format!("spawned method '{method}' with identity {key:?}"),
            ));
        }
        Ok(())
    }

    fn validate_dyn_trait_cast(
        &self,
        call: &HirExpr,
        trait_name: &str,
        generics: &[crate::common::types::TypeHint],
    ) -> LoweringResult<()> {
        let cast = self.results.cast_conclusion(call.id()).ok_or_else(|| {
            missing_conclusion(call, "cast_conclusions", format!("dyn {trait_name}"))
        })?;
        if cast.kind != CastKind::DynTrait {
            return Err(inconsistent_conclusion(
                call,
                "cast_conclusions",
                format!("expected DynTrait cast, found {:?}", cast.kind),
            ));
        }
        self.validate_cast_conclusion(call, cast)?;
        let Type::TraitObject {
            trait_name: checked_trait,
            generics: checked_generics,
        } = self.results.resolve_type(cast.target)
        else {
            return Err(inconsistent_conclusion(
                call,
                "cast_conclusions",
                "dyn cast target is not a trait object",
            ));
        };
        let expected_generics: Vec<Type> =
            generics.iter().map(|hint| hint.to_type().clone()).collect();
        if checked_trait != trait_name || checked_generics != &expected_generics {
            return Err(inconsistent_conclusion(
                call,
                "cast_conclusions",
                format!("dyn cast target does not match HIR trait '{trait_name}'"),
            ));
        }
        Ok(())
    }

    fn validate_cast_conclusion(
        &self,
        call: &HirExpr,
        cast: &crate::common::results::CastConclusion,
    ) -> LoweringResult<()> {
        let target_id = self
            .results
            .expr_type_id(call.id())
            .ok_or_else(|| missing_conclusion(call, "expr_types", "cast target type"))?;
        if cast.target != target_id {
            return Err(inconsistent_conclusion(
                call,
                "cast_conclusions",
                format!(
                    "checked target '{}' does not match expression type '{}'",
                    self.results.resolve_type(cast.target).name(),
                    self.results.resolve_type(target_id).name()
                ),
            ));
        }
        crate::common::numeric_cast::validate_plan(self.results.arena(), cast).map_err(
            |message| inconsistent_conclusion(call, "cast_conclusions", message.to_string()),
        )?;
        let source_expr = match &call.kind {
            HirExprKind::MethodCall { receiver, .. } => Some(receiver.as_ref()),
            HirExprKind::Call { args, .. } => args.first(),
            HirExprKind::DynTrait { expr, .. } | HirExprKind::NumericCast { expr, .. } => {
                Some(expr.as_ref())
            }
            _ => None,
        };
        let Some(source_expr) = source_expr else {
            return Err(inconsistent_conclusion(
                call,
                "cast_conclusions",
                "cast conclusion is attached to an unsupported expression form",
            ));
        };
        let source_id = self
            .results
            .expr_type_id(source_expr.id())
            .ok_or_else(|| missing_conclusion(source_expr, "expr_types", "cast source type"))?;
        if cast.source != source_id {
            return Err(inconsistent_conclusion(
                call,
                "cast_conclusions",
                format!(
                    "checked source '{}' does not match source expression type '{}'",
                    self.results.resolve_type(cast.source).name(),
                    self.results.resolve_type(source_id).name()
                ),
            ));
        }
        Ok(())
    }

    fn validate_cast_attachment(
        &self,
        expr: &HirExpr,
        cast: &crate::common::results::CastConclusion,
    ) -> LoweringResult<()> {
        match &expr.kind {
            HirExprKind::NumericCast { .. } | HirExprKind::DynTrait { .. } => {
                self.validate_cast_conclusion(expr, cast)
            }
            HirExprKind::MethodCall { .. }
            | HirExprKind::Call {
                callee: HirCallee::Method(_, _),
                ..
            } => self.validate_cast_conclusion(expr, cast),
            HirExprKind::Call {
                callee: HirCallee::Name(name),
                args,
                named_args,
            } => {
                let expected = match name.as_str() {
                    "int" => CastKind::ToInt,
                    "float" => CastKind::ToFloat,
                    _ => {
                        return Err(inconsistent_conclusion(
                            expr,
                            "cast_conclusions",
                            format!(
                                "ordinary function call '{name}' must not carry a cast conclusion"
                            ),
                        ));
                    }
                };
                if cast.kind != expected {
                    return Err(inconsistent_conclusion(
                        expr,
                        "cast_conclusions",
                        format!("expected {expected:?} cast, found {:?}", cast.kind),
                    ));
                }
                if self.global_by_name.contains_key(name)
                    || self.functions.iter().any(|function| {
                        function
                            .name
                            .is_some_and(|symbol| self.symbols.resolve(symbol) == name)
                    })
                {
                    return Err(inconsistent_conclusion(
                        expr,
                        "cast_conclusions",
                        format!("user-defined function '{name}' must not carry a cast conclusion"),
                    ));
                }
                if args.len() != 1 || !named_args.is_empty() {
                    return Err(inconsistent_conclusion(
                        expr,
                        "cast_conclusions",
                        format!("builtin cast '{name}' must have exactly one positional argument"),
                    ));
                }
                self.validate_cast_conclusion(expr, cast)
            }
            _ => Err(inconsistent_conclusion(
                expr,
                "cast_conclusions",
                "cast conclusion is attached to a non-cast expression",
            )),
        }
    }

    fn validate_constant_conclusion(
        &self,
        expr: &HirExpr,
        literal: &crate::common::Literal,
        ty_id: TypeId,
    ) -> LoweringResult<()> {
        let conclusion = self
            .results
            .constant_conclusion(expr.id())
            .ok_or_else(|| missing_conclusion(expr, "constant_conclusions", "literal value"))?;
        if conclusion.ty != ty_id || !constant_value_matches_literal(&conclusion.value, literal) {
            return Err(inconsistent_conclusion(
                expr,
                "constant_conclusions",
                "literal value or type does not match the checked conclusion",
            ));
        }
        Ok(())
    }

    pub(super) fn require_method_effect_row(
        &self,
        trait_name: Option<&str>,
        target: &str,
        method: &str,
        impl_key: &str,
        span: Span,
    ) -> LoweringResult<()> {
        let key = MethodEffectKey::Impl(match trait_name {
            Some(trait_name) => ImplMethodKey::trait_impl(trait_name, target, method, impl_key),
            None => ImplMethodKey::inherent(target, method, impl_key),
        });
        if self.results.method_effect_row(&key).is_none() {
            let declaration = match trait_name {
                Some(trait_name) => format!("impl<{trait_name} for {target}>::{method}"),
                None => format!("impl<{target}>::{method}"),
            };
            return Err(LoweringError::Other(format!(
                "internal error: lowering requires `method_effect_rows` conclusion for declaration `{declaration}` at line {} column {}",
                span.line + 1,
                span.column + 1
            )));
        }
        Ok(())
    }

    pub(super) fn require_trait_default_effect_row(
        &self,
        trait_name: &str,
        method: &str,
        span: Span,
    ) -> LoweringResult<()> {
        let key = MethodEffectKey::trait_default(trait_name, method);
        if self.results.method_effect_row(&key).is_none() {
            return Err(LoweringError::Other(format!(
                "internal error: lowering requires `method_effect_rows` conclusion for trait default `trait {trait_name}::{method}` at line {} column {}",
                span.line + 1,
                span.column + 1
            )));
        }
        Ok(())
    }

    /// 从 TypedHirProgram 携带的 import 元信息装载结构体布局与 task 返回类型。
    ///
    /// 这些信息由 elaborate 阶段一次性解析（本地 + 全部递归导入模块），
    /// lowering 不再读取或解析任何源码文件。
    pub(super) fn load_imported_meta(
        &mut self,
        imported: &[crate::hir::typed::ImportedModuleInfo],
    ) {
        for module in imported {
            for meta in &module.struct_metas {
                let mut fmap = HashMap::with_capacity(meta.fields.len());
                for (idx, (name, base)) in meta.fields.iter().enumerate() {
                    fmap.insert(name.clone(), (idx as u32, base.clone()));
                }
                self.struct_fields.insert(meta.name.clone(), fmap);
                if !meta.ordered_params.is_empty() || !meta.const_params.is_empty() {
                    self.struct_const_meta.insert(
                        meta.name.clone(),
                        (meta.ordered_params.clone(), meta.const_params.clone()),
                    );
                }
            }
            for (name, base) in &module.task_return_types {
                self.task_return_type.insert(name.clone(), base.clone());
            }
        }
    }

    pub(super) fn intern(&mut self, name: &str) -> SymbolId {
        self.symbols.intern(name)
    }

    pub(super) fn reserve_fn(&mut self) -> FnId {
        let id = FnId(self.functions.len() as u32);
        self.functions.push(ControlFunction {
            id,
            name: None,
            kind: FunctionKind::Closure,
            params: Vec::new(),
            param_has_default: Vec::new(),
            param_borrows: Vec::new(),
            upvalues: Vec::new(),
            shared_locals: Vec::new(),
            n_locals: 0,
            n_regs: 0,
            blocks: Vec::new(),
            entry: BlockId(0),
            handler_k_slot: None,
            handler_arg_slots: Vec::new(),
        });
        id
    }

    pub(super) fn alloc_global(&mut self, name: &str, kind: GlobalKind) -> GlobalSlot {
        if let Some(&slot) = self.global_by_name.get(name) {
            // 声明指定了具体 kind 时升级 Var 占位。
            if !matches!(kind, GlobalKind::Var) {
                self.globals[slot.0 as usize].kind = kind;
            }
            return slot;
        }
        let sym = self.intern(name);
        let slot = GlobalSlot(self.globals.len() as u16);
        self.globals.push(GlobalMeta {
            sym,
            name_sym: sym,
            exported: false,
            kind,
        });
        self.global_by_name.insert(name.to_string(), slot);
        slot
    }

    /// 预扫描模块顶层语句，让前向 task 调用、互递归与跨语句全局解析到静态 GlobalSlot。
    pub(super) fn pre_scan_top_level(&mut self, stmts: &[HirStmt]) -> Vec<GlobalSlot> {
        for stmt in stmts {
            self.pre_scan_stmt(stmt, false);
        }
        self.exports.apply_closure_exports(
            &mut self.globals,
            &self.global_by_name,
            &mut self.symbols,
        )
    }

    fn pre_scan_stmt(&mut self, stmt: &HirStmt, in_loop: bool) {
        match &stmt.kind {
            HirStmtKind::FnDef {
                name,
                params,
                return_type,
                ..
            } => {
                if let Some(rt) = return_type {
                    let bt = hint_base_type_name(rt);
                    if !bt.is_empty() {
                        self.task_return_type.insert(name.clone(), bt);
                    }
                }
                if let Some(&existing) = self.global_by_name.get(name)
                    && let GlobalKind::Task(fn_id) = self.globals[existing.0 as usize].kind
                {
                    let specs = params
                        .iter()
                        .map(|p| (p.name.clone(), p.default.is_some()))
                        .collect();
                    self.task_param_specs.insert(fn_id, specs);
                    return;
                }
                let fn_id = self.reserve_fn();
                let specs = params
                    .iter()
                    .map(|p| (p.name.clone(), p.default.is_some()))
                    .collect();
                self.task_param_specs.insert(fn_id, specs);
                self.alloc_global(name, GlobalKind::Task(fn_id));
            }
            HirStmtKind::MacroDef { .. } => {}
            HirStmtKind::EnumDef {
                name,
                const_params,
                param_kinds,
                ..
            } => {
                let ordered: Vec<String> = param_kinds.iter().map(|(n, _)| n.clone()).collect();
                self.struct_const_meta
                    .insert(name.clone(), (ordered, const_params.clone()));
                self.alloc_global(name, GlobalKind::Enum);
            }
            HirStmtKind::StructDef {
                name,
                const_params,
                param_kinds,
                fields,
                ..
            } => {
                let ordered: Vec<String> = param_kinds.iter().map(|(n, _)| n.clone()).collect();
                self.struct_const_meta
                    .insert(name.clone(), (ordered, const_params.clone()));
                let mut fmap = HashMap::with_capacity(fields.len());
                for (idx, f) in fields.iter().enumerate() {
                    let bt = hint_base_type_name(&f.type_hint);
                    fmap.insert(f.name.clone(), (idx as u32, (!bt.is_empty()).then_some(bt)));
                }
                self.struct_fields.insert(name.clone(), fmap);
                self.alloc_global(name, GlobalKind::Struct);
            }
            HirStmtKind::KernelDef { name, .. } => {
                self.alloc_global(name, GlobalKind::Kernel);
            }
            HirStmtKind::TraitDef { name, .. } => {
                self.alloc_global(name, GlobalKind::Trait);
            }
            HirStmtKind::TypeAlias { name, .. } => {
                self.alloc_global(name, GlobalKind::TypeAlias);
            }
            HirStmtKind::Let { name, .. } => {
                // P5-1A：循环体里的 let 保持每轮词法作用域（FreshLocalCell），不提升为模块全局。
                if !in_loop {
                    self.alloc_global(name, GlobalKind::Var);
                }
            }
            HirStmtKind::Public { names, decl } => {
                self.pre_scan_stmt(decl, in_loop);
                let export_syms = self.exports.public_export_symbols(
                    self.results,
                    stmt.id(),
                    names,
                    &mut self.symbols,
                );
                for sym in export_syms {
                    let internal = self.exports.internal_name(self.symbols.resolve(sym));
                    let slot = self
                        .global_by_name
                        .get(&internal)
                        .copied()
                        .unwrap_or_else(|| self.alloc_global(&internal, GlobalKind::Var));
                    let meta = &mut self.globals[slot.0 as usize];
                    meta.sym = sym;
                    meta.exported = true;
                    meta.name_sym = sym;
                }
            }
            HirStmtKind::Block(items) => {
                for item in items {
                    self.pre_scan_stmt(item, in_loop);
                }
            }
            HirStmtKind::While { body, .. } | HirStmtKind::Loop { body, .. } => {
                self.pre_scan_stmt(body, true);
            }
            // 语句位置的 if 在 HIR 里是 Expr(If)，与旧前端 If 语句等价地预扫描。
            HirStmtKind::Expr(expr) => self.pre_scan_expr(expr, in_loop),
            _ => {}
        }
    }

    fn pre_scan_expr(&mut self, expr: &HirExpr, in_loop: bool) {
        if let HirExprKind::If {
            then_branch,
            else_branch,
            ..
        } = &expr.kind
        {
            self.pre_scan_stmt(then_branch, in_loop);
            if let Some(e) = else_branch {
                self.pre_scan_stmt(e, in_loop);
            }
        }
    }

    /// 双向传播父子捕获边上的共享单元提升，直到不动点。
    pub(super) fn propagate_shared_upvalues(&mut self) {
        let mut changed = true;
        while changed {
            changed = false;
            for &(parent_id, child_id) in &self.parent_edges {
                let child_upvalues = self.functions[child_id.0 as usize].upvalues.clone();
                let mut parent_mutated = false;

                for desc in &child_upvalues {
                    if !desc.shared {
                        continue;
                    }
                    match desc.source {
                        CaptureSource::ParentLocal(slot) => {
                            let s = slot.0 as usize;
                            if !self.functions[parent_id.0 as usize].shared_locals[s] {
                                self.functions[parent_id.0 as usize].shared_locals[s] = true;
                                parent_mutated = true;
                            }
                        }
                        CaptureSource::ParentUpvalue(pu) => {
                            let idx = pu.0 as usize;
                            if !self.functions[parent_id.0 as usize].upvalues[idx].shared {
                                self.functions[parent_id.0 as usize].upvalues[idx].shared = true;
                                parent_mutated = true;
                            }
                        }
                    }
                }
                if parent_mutated {
                    changed = true;
                }

                // 向下传播：父槽/父 upvalue 共享时，子 upvalue 也必须共享。
                let mut updated = false;
                let parent_shared_locals =
                    self.functions[parent_id.0 as usize].shared_locals.clone();
                let parent_upvalues = self.functions[parent_id.0 as usize].upvalues.clone();
                let child = &mut self.functions[child_id.0 as usize];
                for desc in &mut child.upvalues {
                    let is_shared = match desc.source {
                        CaptureSource::ParentLocal(slot) => parent_shared_locals[slot.0 as usize],
                        CaptureSource::ParentUpvalue(pu) => parent_upvalues[pu.0 as usize].shared,
                    };
                    if is_shared && !desc.shared {
                        desc.shared = true;
                        updated = true;
                    }
                }
                if updated {
                    changed = true;
                }
            }
        }
    }
}

/// 单个函数内的变量位置解析结果。
#[derive(Clone, Copy)]
pub(super) enum VarBinding {
    Local(LocalSlot),
    Upvalue(UpvalueSlot),
    Global(GlobalSlot),
}

/// 单函数降低状态：基本块、SSA 寄存器、局部槽、upvalue 与循环栈。
pub(super) struct FuncScope {
    pub(super) fn_id: FnId,
    pub(super) kind: FunctionKind,
    pub(super) name_sym: Option<SymbolId>,
    pub(super) param_syms: Vec<SymbolId>,
    pub(super) param_has_default: Vec<bool>,
    pub(super) blocks: Vec<BasicBlock>,
    pub(super) cur_bb: BlockId,
    pub(super) next_reg: u32,
    /// 词法局部符号作用域：scope 0 放函数形参与顶层 let，更高层放块内 for/match 绑定。
    pub(super) local_scopes: Vec<HashMap<String, LocalSlot>>,
    pub(super) local_names: Vec<SymbolId>,
    pub(super) shared_locals: Vec<bool>,
    /// 已被更早闭包捕获的局部槽：直线重 let 时新建影子槽，不破坏先前不可变捕获。
    pub(super) captured_local_slots: HashSet<LocalSlot>,
    /// 本函数内经 assign 修改过的局部槽；捕获到的可变局部在 finish() 时提升为共享 upvalue。
    pub(super) mutated_local_slots: HashSet<LocalSlot>,
    pub(super) upvalues: Vec<UpvalueDesc>,
    pub(super) upvalue_by_name: HashMap<String, UpvalueSlot>,
    pub(super) loop_stack: Vec<LoopTargets>,
    /// 每层循环进入时压入的词法作用域下标。
    pub(super) loop_scope_bases: Vec<usize>,
    pub(super) loop_depth: usize,
    pub(super) branch_depth: usize,
    pub(super) handler_k_slot: Option<LocalSlot>,
    pub(super) handler_arg_slots: Vec<Option<LocalSlot>>,
    /// 本函数内局部槽与 SSA 寄存器已知的静态名义 struct 类型。
    pub(super) local_struct_ty: HashMap<LocalSlot, String>,
    pub(super) reg_struct_ty: HashMap<VReg, String>,
    /// 本函数内经 `GetConstGeneric` 绑定到局部槽的外层 `const` 泛型参数名集合（供 `unpack` 对齐运行期校验）。
    pub(super) const_param_names: HashSet<String>,
}

impl FuncScope {
    pub(super) fn new(
        fn_id: FnId,
        kind: FunctionKind,
        name_sym: Option<SymbolId>,
        params: &[String],
        prog: &mut ProgramLowerer<'_>,
    ) -> Self {
        let mut scope = Self {
            fn_id,
            kind,
            name_sym,
            param_syms: Vec::with_capacity(params.len()),
            param_has_default: vec![false; params.len()],
            blocks: vec![BasicBlock {
                id: BlockId(0),
                params: Vec::new(),
                insts: Vec::new(),
                inst_kill_masks: Vec::new(),
                term_kill_mask: KillMask::Empty,
                terminator: ControlTerminator::Unreachable,
            }],
            cur_bb: BlockId(0),
            next_reg: 0,
            local_scopes: vec![HashMap::new()],
            local_names: Vec::new(),
            shared_locals: Vec::new(),
            captured_local_slots: HashSet::new(),
            mutated_local_slots: HashSet::new(),
            upvalues: Vec::new(),
            upvalue_by_name: HashMap::new(),
            loop_stack: Vec::new(),
            loop_scope_bases: Vec::new(),
            loop_depth: 0,
            branch_depth: 0,
            handler_k_slot: None,
            handler_arg_slots: Vec::new(),
            local_struct_ty: HashMap::new(),
            reg_struct_ty: HashMap::new(),
            const_param_names: HashSet::new(),
        };
        for p in params {
            let sym = prog.intern(p);
            scope.param_syms.push(sym);
            let slot = scope.alloc_local_slot(sym);
            scope.local_scopes[0].insert(p.clone(), slot);
        }
        scope
    }

    pub(super) fn alloc_reg(&mut self) -> VReg {
        let r = VReg(self.next_reg);
        self.next_reg += 1;
        r
    }

    fn alloc_local_slot(&mut self, sym: SymbolId) -> LocalSlot {
        let slot = LocalSlot(self.local_names.len() as u16);
        self.local_names.push(sym);
        self.shared_locals.push(false);
        slot
    }

    pub(super) fn new_block(&mut self, n_params: usize) -> (BlockId, Vec<VReg>) {
        let id = BlockId(self.blocks.len() as u32);
        let mut params = Vec::with_capacity(n_params);
        for _ in 0..n_params {
            params.push(self.alloc_reg());
        }
        self.blocks.push(BasicBlock {
            id,
            params: params.clone(),
            insts: Vec::new(),
            inst_kill_masks: Vec::new(),
            term_kill_mask: KillMask::Empty,
            terminator: ControlTerminator::Unreachable,
        });
        (id, params)
    }

    pub(super) fn switch_to(&mut self, bb: BlockId) {
        self.cur_bb = bb;
    }

    pub(super) fn emit(&mut self, inst: ControlInst) {
        self.blocks[self.cur_bb.0 as usize].insts.push(inst);
    }

    pub(super) fn terminate(&mut self, term: ControlTerminator) {
        self.blocks[self.cur_bb.0 as usize].terminator = term;
    }

    pub(super) fn push_lexical_scope(&mut self) {
        self.local_scopes.push(HashMap::new());
    }

    pub(super) fn pop_lexical_scope(&mut self) {
        if self.local_scopes.len() > 1 {
            self.local_scopes.pop();
        }
    }

    pub(super) fn lookup_local(&self, name: &str) -> Option<LocalSlot> {
        for map in self.local_scopes.iter().rev() {
            if let Some(&slot) = map.get(name) {
                return Some(slot);
            }
        }
        None
    }

    /// 在非 Main 函数作用域里绑定 let name = ...。
    pub(super) fn bind_let_local(
        &mut self,
        name: &str,
        prog: &mut ProgramLowerer<'_>,
    ) -> LocalSlot {
        // 内层词法作用域（match 臂 / for 体）：若顶层函数作用域已声明，
        // 循环/分支内的重 let 直接重绑该变量，除非直线路径上它已被更早闭包捕获。
        if let Some(&slot) = self.local_scopes[0].get(name) {
            if self.loop_depth == 0
                && self.branch_depth == 0
                && self.captured_local_slots.contains(&slot)
            {
                let sym = prog.intern(name);
                let fresh = self.alloc_local_slot(sym);
                self.local_scopes[0].insert(name.to_string(), fresh);
                return fresh;
            }
            return slot;
        }
        let sym = prog.intern(name);
        let slot = self.alloc_local_slot(sym);
        self.local_scopes[0].insert(name.to_string(), slot);
        slot
    }

    pub(super) fn bind_block_local(
        &mut self,
        name: &str,
        prog: &mut ProgramLowerer<'_>,
    ) -> LocalSlot {
        let sym = prog.intern(name);
        let slot = self.alloc_local_slot(sym);
        if let Some(top) = self.local_scopes.last_mut() {
            top.insert(name.to_string(), slot);
        }
        slot
    }

    pub(super) fn emit_const(&mut self, c: ControlConst) -> VReg {
        let dst = self.alloc_reg();
        self.emit(ControlInst::Const(dst, c));
        dst
    }

    pub(super) fn emit_nil(&mut self) -> VReg {
        self.emit_const(ControlConst::Nil)
    }

    pub(super) fn finish(mut self) -> ControlFunction {
        for slot in &self.mutated_local_slots {
            if self.captured_local_slots.contains(slot) {
                self.shared_locals[slot.0 as usize] = true;
            }
        }
        let param_borrows = vec![false; self.param_syms.len()];
        ControlFunction {
            id: self.fn_id,
            name: self.name_sym,
            kind: self.kind,
            params: self.param_syms,
            param_has_default: self.param_has_default,
            param_borrows,
            upvalues: self.upvalues,
            shared_locals: self.shared_locals,
            n_locals: self.local_names.len() as u16,
            n_regs: self.next_reg,
            blocks: self.blocks,
            entry: BlockId(0),
            handler_k_slot: self.handler_k_slot,
            handler_arg_slots: self.handler_arg_slots,
        }
    }
}

/// 嵌套函数降低时的函数体形态：单条语句或单个表达式（struct 字段默认值等）。
pub(super) enum ChildBody<'a> {
    Stmt(&'a HirStmt),
    Expr(&'a HirExpr),
}

/// 降低期间任意嵌套 FuncScope 的干净词法栈。
pub(super) struct ScopeStack {
    pub(super) frames: Vec<FuncScope>,
}

impl ScopeStack {
    pub(super) fn new(main: FuncScope) -> Self {
        Self { frames: vec![main] }
    }

    pub(super) fn current_mut(&mut self) -> &mut FuncScope {
        self.frames.last_mut().expect("ScopeStack non-empty")
    }

    /// Whether any active lexical frame binds `name` as a compile-time const
    /// generic parameter materialized by the method/function prologue.
    pub(super) fn has_const_param(&self, name: &str) -> bool {
        self.frames
            .iter()
            .rev()
            .any(|frame| frame.const_param_names.contains(name))
    }

    /// 当前帧是否是模块顶层透明执行作用域。
    pub(super) fn is_module_top_level(&self) -> bool {
        self.frames
            .last()
            .is_some_and(|frame| frame.kind == FunctionKind::Main)
    }

    pub(super) fn resolve_binding(
        &mut self,
        prog: &mut ProgramLowerer<'_>,
        name: &str,
        mark_mutated: bool,
    ) -> Option<VarBinding> {
        let len = self.frames.len();
        debug_assert!(len >= 1);
        let (parents, cur_slice) = self.frames.split_at_mut(len - 1);
        resolve_var_binding(prog, parents, &mut cur_slice[0], name, mark_mutated)
    }

    /// 解析变量读取，并回退到内建值（print/str/math/...）或动态全局。
    pub(super) fn emit_read_var(&mut self, prog: &mut ProgramLowerer<'_>, name: &str) -> VReg {
        if let Some(binding) = self.resolve_binding(prog, name, false) {
            return emit_load_binding(self.current_mut(), prog, binding);
        }
        if let Some(bfn) = BuiltinFnId::from_name(name) {
            return self.current_mut().emit_const(ControlConst::BuiltinFn(bfn));
        }
        if let Some(kind) = module_object_by_name(name) {
            return self
                .current_mut()
                .emit_const(ControlConst::BuiltinModule(kind));
        }
        let sym = prog.intern(name);
        let dst = self.current_mut().alloc_reg();
        self.current_mut().emit(ControlInst::LoadDyn(dst, sym));
        dst
    }

    /// 降低嵌套可调用体（形参可带默认初值表达式）。默认值在入口用
    /// IsMissingArg 分支惰性求值，位于被调函数自己的词法作用域。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lower_child_fn_with_params(
        &mut self,
        prog: &mut ProgramLowerer<'_>,
        existing_fn_id: Option<FnId>,
        kind: FunctionKind,
        name: Option<&str>,
        params: &[HirParam],
        body: &HirStmt,
        handler_setup: Option<(&str, usize)>,
        capture_parent: bool,
    ) -> LoweringResult<(FnId, Vec<CaptureSource>)> {
        self.lower_child_fn_impl(
            prog,
            existing_fn_id,
            kind,
            name,
            params,
            &[],
            false,
            None,
            &[],
            ChildBody::Stmt(body),
            handler_setup,
            capture_parent,
        )
    }

    /// 以单个表达式作为嵌套函数体（struct 字段默认值等）。
    pub(super) fn lower_child_fn_with_expr_body(
        &mut self,
        prog: &mut ProgramLowerer<'_>,
        kind: FunctionKind,
        name: Option<&str>,
        expr: &HirExpr,
        capture_parent: bool,
    ) -> LoweringResult<(FnId, Vec<CaptureSource>)> {
        self.lower_child_fn_impl(
            prog,
            None,
            kind,
            name,
            &[],
            &[],
            false,
            None,
            &[],
            ChildBody::Expr(expr),
            None,
            capture_parent,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn lower_child_fn_impl(
        &mut self,
        prog: &mut ProgramLowerer<'_>,
        existing_fn_id: Option<FnId>,
        kind: FunctionKind,
        name: Option<&str>,
        params: &[HirParam],
        const_params: &[String],
        has_self: bool,
        impl_self_struct: Option<&str>,
        impl_self_generics: &[TypeHint],
        body: ChildBody<'_>,
        handler_setup: Option<(&str, usize)>,
        capture_parent: bool,
    ) -> LoweringResult<(FnId, Vec<CaptureSource>)> {
        let fn_id = match existing_fn_id {
            Some(id) => id,
            None => prog.reserve_fn(),
        };
        let parent_id = self.current_mut().fn_id;
        let name_sym = name.map(|n| prog.intern(n));
        let param_names: Vec<String> = params.iter().map(|p| p.name.clone()).collect();
        let mut child = FuncScope::new(fn_id, kind, name_sym, &param_names, prog);
        child.param_has_default = params.iter().map(|p| p.default.is_some()).collect();
        if has_self
            && let Some(st) = impl_self_struct
            && prog.struct_fields.contains_key(st)
        {
            child.local_struct_ty.insert(LocalSlot(0), st.to_string());
        }
        for (idx, param) in params.iter().enumerate() {
            if let Some(th) = &param.type_hint {
                let bt = hint_base_type_name(th);
                if prog.struct_fields.contains_key(&bt) {
                    child.local_struct_ty.insert(LocalSlot(idx as u16), bt);
                }
            }
        }

        if let Some((k_param, arg_count)) = handler_setup {
            let arg_slots: Vec<Option<LocalSlot>> = (0..arg_count)
                .map(|i| {
                    let arg_name = format!("__arg{i}");
                    let slot = child.bind_let_local(&arg_name, prog);
                    Some(slot)
                })
                .collect();
            child.handler_arg_slots = arg_slots;
            if !k_param.is_empty() && uses_identifier(&body, k_param) {
                let k_slot = child.bind_let_local(k_param, prog);
                child.handler_k_slot = Some(k_slot);
            }
        }

        let const_bindings = const_param_bindings(
            prog,
            params,
            const_params,
            has_self,
            impl_self_struct,
            impl_self_generics,
        );
        let emit_default_prologue =
            |stack: &mut ScopeStack, prog: &mut ProgramLowerer<'_>| -> LoweringResult<bool> {
                for (cname, source_slot, key) in &const_bindings {
                    let r_src = stack.current_mut().alloc_reg();
                    stack
                        .current_mut()
                        .emit(ControlInst::LoadLocal(r_src, *source_slot));
                    stack.current_mut().const_param_names.insert(cname.clone());
                    let cslot = stack.current_mut().bind_let_local(cname, prog);
                    let r_val = stack.current_mut().alloc_reg();
                    let csym = prog.intern(key);
                    stack.current_mut().emit(ControlInst::GetConstGeneric {
                        dst: r_val,
                        src: r_src,
                        name: csym,
                    });
                    stack
                        .current_mut()
                        .emit(ControlInst::StoreLocal(cslot, r_val));
                }
                for (idx, param) in params.iter().enumerate() {
                    if let Some(default_expr) = &param.default {
                        let slot = LocalSlot(idx as u16);
                        let is_missing = stack.current_mut().alloc_reg();
                        stack
                            .current_mut()
                            .emit(ControlInst::IsMissingArg(is_missing, slot));
                        let (eval_bb, _) = stack.current_mut().new_block(0);
                        let (cont_bb, _) = stack.current_mut().new_block(0);
                        stack.current_mut().terminate(ControlTerminator::Branch {
                            cond: is_missing,
                            then_bb: eval_bb,
                            then_args: Vec::new(),
                            else_bb: cont_bb,
                            else_args: Vec::new(),
                        });
                        stack.current_mut().switch_to(eval_bb);
                        if let FlowState::Active(def_reg) =
                            super::expr::lower_expr(stack, prog, default_expr, false)?
                        {
                            stack
                                .current_mut()
                                .emit(ControlInst::StoreLocal(slot, def_reg));
                            stack.current_mut().terminate(ControlTerminator::Jump {
                                target: cont_bb,
                                args: Vec::new(),
                            });
                        }
                        stack.current_mut().switch_to(cont_bb);
                    }
                }
                Ok(true)
            };

        if !capture_parent {
            let saved = std::mem::take(&mut self.frames);
            self.frames.push(child);
            if let Err(e) = emit_default_prologue(self, prog) {
                self.frames = saved;
                return Err(e);
            }
            match lower_child_body(self, prog, &body) {
                Ok(FlowState::Active(r)) => self
                    .current_mut()
                    .terminate(ControlTerminator::Return(Some(r))),
                Ok(FlowState::Terminated) => {}
                Err(e) => {
                    self.frames = saved;
                    return Err(e);
                }
            }
            let finished = self.frames.pop().expect("child frame");
            self.frames = saved;
            prog.functions[fn_id.0 as usize] = finished.finish();
            return Ok((fn_id, Vec::new()));
        }

        self.frames.push(child);
        if let Err(e) = emit_default_prologue(self, prog) {
            self.frames.pop();
            return Err(e);
        }
        match lower_child_body(self, prog, &body) {
            Ok(FlowState::Active(r)) => self
                .current_mut()
                .terminate(ControlTerminator::Return(Some(r))),
            Ok(FlowState::Terminated) => {}
            Err(e) => {
                self.frames.pop();
                return Err(e);
            }
        }
        let finished = self.frames.pop().expect("child frame");
        let captures: Vec<CaptureSource> = finished.upvalues.iter().map(|u| u.source).collect();
        prog.functions[fn_id.0 as usize] = finished.finish();
        prog.parent_edges.push((parent_id, fn_id));
        Ok((fn_id, captures))
    }

    /// 以纯形参名（无默认值）降低嵌套可调用体。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lower_child_fn(
        &mut self,
        prog: &mut ProgramLowerer<'_>,
        existing_fn_id: Option<FnId>,
        kind: FunctionKind,
        name: Option<&str>,
        params: &[String],
        body: &HirStmt,
        handler_setup: Option<(&str, usize)>,
        capture_parent: bool,
    ) -> LoweringResult<(FnId, Vec<CaptureSource>)> {
        let hparams: Vec<HirParam> = params
            .iter()
            .map(|n| HirParam {
                name: n.clone(),
                type_hint: None,
                default: None,
                span: HirSpan::new(body.span.span),
            })
            .collect();
        self.lower_child_fn_with_params(
            prog,
            existing_fn_id,
            kind,
            name,
            &hparams,
            body,
            handler_setup,
            capture_parent,
        )
    }

    /// 同 lower_child_fn，但带 const 泛型参数、self 与 impl 目标 struct。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lower_child_fn_with_params_and_consts(
        &mut self,
        prog: &mut ProgramLowerer<'_>,
        existing_fn_id: Option<FnId>,
        kind: FunctionKind,
        name: Option<&str>,
        params: &[HirParam],
        const_params: &[String],
        has_self: bool,
        impl_self_struct: Option<&str>,
        impl_self_generics: &[TypeHint],
        body: &HirStmt,
        handler_setup: Option<(&str, usize)>,
        capture_parent: bool,
    ) -> LoweringResult<(FnId, Vec<CaptureSource>)> {
        self.lower_child_fn_impl(
            prog,
            existing_fn_id,
            kind,
            name,
            params,
            const_params,
            has_self,
            impl_self_struct,
            impl_self_generics,
            ChildBody::Stmt(body),
            handler_setup,
            capture_parent,
        )
    }
}

fn nominal_const_key(
    prog: &ProgramLowerer<'_>,
    type_name: &str,
    generics: &[Type],
    cname: &str,
) -> Option<String> {
    let (ordered, consts) = prog.struct_const_meta.get(type_name)?;
    for (idx, arg) in generics.iter().enumerate() {
        if let Type::TypeVar(crate::common::types::TypeVarId::Rigid(arg_name)) = arg
            && arg_name.eq_ignore_ascii_case(cname)
            && let Some(key) = ordered.get(idx)
            && consts.contains(key)
        {
            return Some(key.clone());
        }
    }
    None
}

fn type_hint_const_key(prog: &ProgramLowerer<'_>, ty: &Type, cname: &str) -> Option<String> {
    match ty {
        Type::Concrete { name, generics, .. } | Type::Trait { name, generics } => {
            nominal_const_key(prog, name, generics, cname)
        }
        Type::List(inner) | Type::Channel(inner) | Type::TaskHandle(inner) => {
            type_hint_const_key(prog, inner, cname)
        }
        Type::Dict(key, value) | Type::Result_(key, value) => type_hint_const_key(prog, key, cname)
            .or_else(|| type_hint_const_key(prog, value, cname)),
        Type::Tuple(items) => items
            .iter()
            .find_map(|item| type_hint_const_key(prog, item, cname)),
        _ => None,
    }
}

fn const_param_bindings(
    prog: &ProgramLowerer<'_>,
    params: &[HirParam],
    const_params: &[String],
    has_self: bool,
    impl_self_struct: Option<&str>,
    impl_self_generics: &[TypeHint],
) -> Vec<(String, LocalSlot, String)> {
    let mut out = Vec::new();
    for cname in const_params {
        let mut found = None;
        if has_self && let Some(st) = impl_self_struct {
            let self_generics: Vec<Type> = impl_self_generics
                .iter()
                .map(|hint| hint.to_type().clone())
                .collect();
            if let Some(key) = nominal_const_key(prog, st, &self_generics, cname) {
                found = Some((LocalSlot(0), key));
            } else if prog
                .struct_const_meta
                .get(st)
                .is_some_and(|(_, consts)| consts.contains(cname))
            {
                found = Some((LocalSlot(0), cname.clone()));
            }
        }
        if found.is_none() {
            for (idx, param) in params.iter().enumerate() {
                let Some(hint) = &param.type_hint else {
                    continue;
                };
                if let Some(key) = type_hint_const_key(prog, hint.to_type(), cname) {
                    found = Some((LocalSlot(idx as u16), key));
                    break;
                }
            }
        }
        if let Some((slot, key)) = found {
            out.push((cname.clone(), slot, key));
        }
    }
    out
}

fn lower_child_body(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    body: &ChildBody<'_>,
) -> LoweringResult<FlowState> {
    match body {
        ChildBody::Stmt(stmt) => super::stmt::lower_stmt(stack, prog, stmt, true),
        ChildBody::Expr(expr) => super::expr::lower_expr(stack, prog, expr, true),
    }
}

/// 在 scope 内解析自由变量 name：局部、已有 upvalue、祖先函数帧、模块全局、动态全局。
fn resolve_var_binding(
    prog: &mut ProgramLowerer<'_>,
    scopes_above: &mut [FuncScope],
    scope: &mut FuncScope,
    name: &str,
    mark_mutated: bool,
) -> Option<VarBinding> {
    if let Some(slot) = scope.lookup_local(name) {
        return Some(VarBinding::Local(slot));
    }
    if let Some(&u) = scope.upvalue_by_name.get(name) {
        if mark_mutated {
            scope.upvalues[u.0 as usize].shared = true;
        }
        return Some(VarBinding::Upvalue(u));
    }
    if let Some(u_slot) = try_capture_from_chain(prog, scopes_above, scope, name, mark_mutated) {
        return Some(VarBinding::Upvalue(u_slot));
    }
    if let Some(&g_slot) = prog.global_by_name.get(name) {
        return Some(VarBinding::Global(g_slot));
    }
    None
}

/// 从 scopes_above 把 name 捕获进 scope，为中间层闭包穿起 upvalue 链。
fn try_capture_from_chain(
    prog: &mut ProgramLowerer<'_>,
    scopes_above: &mut [FuncScope],
    scope: &mut FuncScope,
    name: &str,
    mark_mutated: bool,
) -> Option<UpvalueSlot> {
    let mut origin_idx: Option<usize> = None;
    for (idx, s) in scopes_above.iter().enumerate().rev() {
        if s.lookup_local(name).is_some() || s.upvalue_by_name.contains_key(name) {
            origin_idx = Some(idx);
            break;
        }
    }
    let origin = origin_idx?;
    let sym = prog.intern(name);

    let (mut src_in_prev, mut shared) =
        if let Some(&u) = scopes_above[origin].upvalue_by_name.get(name) {
            if mark_mutated {
                scopes_above[origin].upvalues[u.0 as usize].shared = true;
            }
            let sh = scopes_above[origin].upvalues[u.0 as usize].shared;
            (CaptureSource::ParentUpvalue(u), sh)
        } else {
            let slot = scopes_above[origin].lookup_local(name)?;
            scopes_above[origin].captured_local_slots.insert(slot);
            if mark_mutated {
                scopes_above[origin].shared_locals[slot.0 as usize] = true;
            }
            let sh = scopes_above[origin].shared_locals[slot.0 as usize];
            (CaptureSource::ParentLocal(slot), sh)
        };

    if mark_mutated {
        shared = true;
    }

    for mid in &mut scopes_above[origin + 1..] {
        if let Some(&existing) = mid.upvalue_by_name.get(name) {
            if shared {
                mid.upvalues[existing.0 as usize].shared = true;
            }
            src_in_prev = CaptureSource::ParentUpvalue(existing);
            continue;
        }
        let u_slot = UpvalueSlot(mid.upvalues.len() as u16);
        mid.upvalues.push(UpvalueDesc {
            sym,
            source: src_in_prev,
            shared,
        });
        mid.upvalue_by_name.insert(name.to_string(), u_slot);
        src_in_prev = CaptureSource::ParentUpvalue(u_slot);
    }

    let u_slot = UpvalueSlot(scope.upvalues.len() as u16);
    scope.upvalues.push(UpvalueDesc {
        sym,
        source: src_in_prev,
        shared,
    });
    scope.upvalue_by_name.insert(name.to_string(), u_slot);
    Some(u_slot)
}

pub(super) fn emit_load_binding(
    scope: &mut FuncScope,
    prog: &ProgramLowerer<'_>,
    binding: VarBinding,
) -> VReg {
    let dst = scope.alloc_reg();
    match binding {
        VarBinding::Local(slot) => {
            if let Some(st) = scope.local_struct_ty.get(&slot).cloned() {
                scope.reg_struct_ty.insert(dst, st);
            }
            scope.emit(ControlInst::LoadLocal(dst, slot));
        }
        VarBinding::Upvalue(slot) => scope.emit(ControlInst::LoadUpvalue(dst, slot)),
        VarBinding::Global(slot) => {
            if let Some(st) = prog.global_struct_ty.get(&slot).cloned() {
                scope.reg_struct_ty.insert(dst, st);
            }
            scope.emit(ControlInst::LoadGlobal(dst, slot));
        }
    }
    dst
}

pub(super) fn emit_store_binding(
    scope: &mut FuncScope,
    prog: &mut ProgramLowerer<'_>,
    binding: VarBinding,
    val: VReg,
) {
    let val_sty = scope.reg_struct_ty.get(&val).cloned();
    match binding {
        VarBinding::Local(slot) => {
            if let Some(st) = val_sty {
                scope.local_struct_ty.insert(slot, st);
            } else {
                scope.local_struct_ty.remove(&slot);
            }
            scope.emit(ControlInst::StoreLocal(slot, val));
        }
        VarBinding::Upvalue(slot) => scope.emit(ControlInst::StoreUpvalue(slot, val)),
        VarBinding::Global(slot) => {
            if let Some(st) = val_sty {
                prog.global_struct_ty.insert(slot, st);
            } else {
                prog.global_struct_ty.remove(&slot);
            }
            scope.emit(ControlInst::StoreGlobal(slot, val));
        }
    }
}

/// 类型提示的基础类型名（去掉泛型实参）。
pub(super) fn hint_base_type_name(hint: &TypeHint) -> String {
    hint.to_type()
        .name()
        .split('<')
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// 内建模块对象名到 BuiltinKind 的映射。
pub(super) fn module_object_by_name(name: &str) -> Option<crate::common::builtins::BuiltinKind> {
    crate::common::builtins::MODULE_OBJECTS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, kind)| *kind)
}

/// Emit a control constant from the checked literal conclusion.
pub(super) fn constant_to_const(value: &ConstantValue) -> LoweringResult<ControlConst> {
    Ok(match value {
        ConstantValue::String(value) => ControlConst::String(value.clone()),
        ConstantValue::Bytes(value) => ControlConst::Bytes(value.clone()),
        ConstantValue::Char(value) => ControlConst::Char(*value),
        ConstantValue::Int(value) => ControlConst::Int(*value),
        ConstantValue::TypedInt(value, dtype) => {
            if *dtype == crate::common::DType::I64 {
                ControlConst::Int(i64::try_from(*value).map_err(|_| {
                    LoweringError::Other(format!(
                        "internal error: checked int constant {value} does not fit i64"
                    ))
                })?)
            } else if *dtype == crate::common::DType::U64 {
                ControlConst::Scalar(crate::common::ScalarValue::U64(
                    u64::try_from(*value).map_err(|_| {
                        LoweringError::Other(format!(
                            "internal error: checked u64 constant {value} is out of range"
                        ))
                    })?,
                ))
            } else {
                ControlConst::Scalar(crate::common::ScalarValue::from_i64_checked(
                    i64::try_from(*value).map_err(|_| {
                        LoweringError::Other(format!(
                            "internal error: checked {dtype} constant {value} does not fit i64"
                        ))
                    })?,
                    *dtype,
                )?)
            }
        }
        ConstantValue::Float(value) => ControlConst::Float(*value),
        ConstantValue::TypedFloat(value, dtype) => {
            if *dtype == crate::common::DType::F64 {
                ControlConst::Float(*value)
            } else {
                ControlConst::Scalar(
                    crate::common::ScalarValue::from_f64_quantized(*value, *dtype).ok_or_else(
                        || {
                            LoweringError::Other(format!(
                                "internal error: checked {dtype} constant cannot be encoded"
                            ))
                        },
                    )?,
                )
            }
        }
        ConstantValue::Bool(value) => ControlConst::Bool(*value),
        ConstantValue::Nil => ControlConst::Nil,
    })
}

fn constant_value_matches_literal(value: &ConstantValue, literal: &crate::common::Literal) -> bool {
    use crate::common::Literal;

    match (value, literal) {
        (ConstantValue::String(left), Literal::String(right, _)) => left == right,
        (ConstantValue::Bytes(left), Literal::Bytes(right, _)) => left == right,
        (ConstantValue::Char(left), Literal::Char(right, _)) => left == right,
        (ConstantValue::Int(left), Literal::Int(right, _)) => left == right,
        (ConstantValue::Float(left), Literal::Float(right, _)) => left == right,
        (ConstantValue::TypedInt(left, left_dtype), Literal::TypedInt(right, right_dtype, _)) => {
            *left == i128::from(*right) && left_dtype == right_dtype
        }
        (
            ConstantValue::TypedFloat(left, left_dtype),
            Literal::TypedFloat(right, right_dtype, _),
        ) => left == right && left_dtype == right_dtype,
        (ConstantValue::Bool(left), Literal::Bool(right, _)) => left == right,
        (ConstantValue::Nil, Literal::Nil(_)) => true,
        _ => false,
    }
}

fn type_conclusion_consistent(resolved: &Type, checked: &Type) -> bool {
    if resolved == checked {
        return true;
    }
    match (resolved, checked) {
        (
            Type::Any | Type::Unknown | Type::TypeVar(crate::common::types::TypeVarId::Meta(_)),
            _,
        ) => true,
        (Type::List(left), Type::List(right))
        | (Type::Channel(left), Type::Channel(right))
        | (Type::TaskHandle(left), Type::TaskHandle(right)) => {
            type_conclusion_consistent(left, right)
        }
        (Type::Cons(left_head, left_tail), Type::Cons(right_head, right_tail)) => {
            type_conclusion_consistent(left_head, right_head)
                && type_conclusion_consistent(left_tail, right_tail)
        }
        (Type::Dict(left_key, left_value), Type::Dict(right_key, right_value))
        | (Type::Result_(left_key, left_value), Type::Result_(right_key, right_value)) => {
            type_conclusion_consistent(left_key, right_key)
                && type_conclusion_consistent(left_value, right_value)
        }
        (Type::Tuple(left), Type::Tuple(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| type_conclusion_consistent(left, right))
        }
        (
            Type::Trait {
                name: left_name,
                generics: left_generics,
            },
            Type::Trait {
                name: right_name,
                generics: right_generics,
            },
        )
        | (
            Type::TraitObject {
                trait_name: left_name,
                generics: left_generics,
            },
            Type::TraitObject {
                trait_name: right_name,
                generics: right_generics,
            },
        ) => {
            left_name == right_name
                && left_generics.len() == right_generics.len()
                && left_generics
                    .iter()
                    .zip(right_generics)
                    .all(|(left, right)| type_conclusion_consistent(left, right))
        }
        (
            Type::Concrete {
                name: left_name,
                generics: left_generics,
                traits: left_traits,
            },
            Type::Concrete {
                name: right_name,
                generics: right_generics,
                traits: right_traits,
            },
        ) => {
            left_name == right_name
                && left_generics.len() == right_generics.len()
                && left_generics
                    .iter()
                    .zip(right_generics)
                    .all(|(left, right)| type_conclusion_consistent(left, right))
                && left_traits.len() == right_traits.len()
                && left_traits
                    .iter()
                    .zip(right_traits)
                    .all(|(left, right)| type_conclusion_consistent(left, right))
        }
        (Type::Union(left), Type::Union(right)) => {
            left.iter().any(|left| {
                right
                    .iter()
                    .any(|right| type_conclusion_consistent(left, right))
            }) || right.iter().any(|right| {
                left.iter()
                    .any(|left| type_conclusion_consistent(left, right))
            })
        }
        (
            Type::Tensor {
                dtype: left_dtype,
                shape: left_shape,
                device: left_device,
            },
            Type::Tensor {
                dtype: right_dtype,
                shape: right_shape,
                device: right_device,
            },
        ) => {
            type_conclusion_consistent(left_dtype, right_dtype)
                && left_shape == right_shape
                && left_device == right_device
        }
        _ => false,
    }
}

fn method_resolution_required(ty: &Type) -> bool {
    match ty {
        Type::Any
        | Type::Unknown
        | Type::Error
        | Type::TypeVar(_)
        | Type::Int
        | Type::Float
        | Type::Bool
        | Type::Nil
        | Type::Char
        | Type::Scalar(_)
        | Type::TraitObject { .. }
        | Type::Dict(_, _)
        | Type::DynTensor => false,
        Type::Union(items) => items.iter().all(method_resolution_required),
        _ => true,
    }
}

pub(super) fn missing_conclusion(
    expr: &HirExpr,
    table: &str,
    detail: impl std::fmt::Display,
) -> LoweringError {
    LoweringError::Other(format!(
        "internal error: lowering requires `{table}` conclusion for node #{} at line {} column {}: {detail}",
        expr.id().get(),
        expr.span.span.line + 1,
        expr.span.span.column + 1
    ))
}

pub(super) fn inconsistent_conclusion(
    expr: &HirExpr,
    table: &str,
    detail: impl std::fmt::Display,
) -> LoweringError {
    LoweringError::Other(format!(
        "internal error: lowering found inconsistent `{table}` conclusion for node #{} at line {} column {}: {detail}",
        expr.id().get(),
        expr.span.span.line + 1,
        expr.span.span.column + 1
    ))
}

/// 判断函数体中是否出现 target 标识符。
///
/// 不跨越遮蔽 target 的形参/闭包/嵌套 handler 边界。
pub(super) fn uses_identifier(body: &ChildBody<'_>, target: &str) -> bool {
    match body {
        ChildBody::Stmt(stmt) => uses_identifier_stmt(stmt, target),
        ChildBody::Expr(expr) => uses_identifier_expr(expr, target),
    }
}

fn uses_identifier_stmt(stmt: &HirStmt, target: &str) -> bool {
    match &stmt.kind {
        HirStmtKind::FnDef { params, body, .. } => {
            if params.iter().any(|p| p.name == target) {
                false
            } else {
                uses_identifier_stmt(body, target)
            }
        }
        HirStmtKind::Loop {
            var,
            iterable,
            body,
            ..
        } => {
            uses_identifier_expr(iterable, target)
                || (var != target && uses_identifier_stmt(body, target))
        }
        HirStmtKind::MacroDef { params, body, .. } => {
            if params.iter().any(|p| p == target) {
                false
            } else {
                uses_identifier_stmt(body, target)
            }
        }
        HirStmtKind::Assign { target: t, value } => {
            t.root_name() == target || uses_identifier_expr(value, target)
        }
        _ => {
            let mut children = Vec::new();
            children_of_stmt(stmt, &mut children);
            children_any(children, target)
        }
    }
}

fn uses_identifier_expr(expr: &HirExpr, target: &str) -> bool {
    match &expr.kind {
        HirExprKind::Variable(name) => name == target,
        HirExprKind::Call {
            callee,
            args,
            named_args,
        } => {
            let hit = match callee {
                HirCallee::Name(n) | HirCallee::GenericName { name: n, .. } | HirCallee::Var(n) => {
                    n == target
                }
                HirCallee::Method(obj, _) => obj == target,
                HirCallee::Evaluated(e) => uses_identifier_expr(e, target),
                HirCallee::Builtin(_) => false,
            };
            hit || args.iter().any(|a| uses_identifier_expr(a, target))
                || named_args
                    .iter()
                    .any(|(_, a)| uses_identifier_expr(a, target))
        }
        HirExprKind::Closure { params, body, .. } => {
            if params.iter().any(|p| p.name == target) {
                false
            } else {
                uses_identifier_stmt(body, target)
            }
        }
        HirExprKind::Handle {
            k_param,
            body,
            handler,
            ..
        } => {
            uses_identifier_stmt(body, target)
                || (k_param != target && uses_identifier_stmt(handler, target))
        }
        _ => {
            let mut children = Vec::new();
            children_of_expr(expr, &mut children);
            children_any(children, target)
        }
    }
}

fn children_any(children: Vec<HirChildRef<'_>>, target: &str) -> bool {
    children.into_iter().any(|child| match child {
        HirChildRef::Expr(expr) => uses_identifier_expr(expr, target),
        HirChildRef::Stmt(stmt) => uses_identifier_stmt(stmt, target),
    })
}

/// 返回 handler 体中引用的最大 __arg<N> 的 N + 1（handler 形参个数探测）。
pub(super) fn scan_max_handler_arg(body: &HirStmt) -> usize {
    let mut max_plus_one = 0usize;
    scan_handler_args_stmt(body, &mut max_plus_one);
    max_plus_one
}

fn scan_handler_args_stmt(stmt: &HirStmt, max_p1: &mut usize) {
    match &stmt.kind {
        HirStmtKind::Assign { target, value } => {
            record_handler_arg(target.root_name(), max_p1);
            scan_handler_args_expr(value, max_p1);
        }
        HirStmtKind::FnDef { .. } | HirStmtKind::MacroDef { .. } => {}
        _ => {
            let mut children = Vec::new();
            children_of_stmt(stmt, &mut children);
            for child in children {
                match child {
                    HirChildRef::Expr(expr) => scan_handler_args_expr(expr, max_p1),
                    HirChildRef::Stmt(stmt) => scan_handler_args_stmt(stmt, max_p1),
                }
            }
        }
    }
}

fn scan_handler_args_expr(expr: &HirExpr, max_p1: &mut usize) {
    match &expr.kind {
        HirExprKind::Variable(name) => record_handler_arg(name, max_p1),
        HirExprKind::Closure { .. } | HirExprKind::Handle { .. } => {}
        _ => {
            let mut children = Vec::new();
            children_of_expr(expr, &mut children);
            for child in children {
                match child {
                    HirChildRef::Expr(expr) => scan_handler_args_expr(expr, max_p1),
                    HirChildRef::Stmt(stmt) => scan_handler_args_stmt(stmt, max_p1),
                }
            }
        }
    }
}

fn record_handler_arg(name: &str, max_p1: &mut usize) {
    if let Some(suffix) = name.strip_prefix("__arg")
        && let Ok(idx) = suffix.parse::<usize>()
    {
        *max_p1 = (*max_p1).max(idx + 1);
    }
}
