//! HIR 节点：所有权树 + 独占 `NodeId` + 溯源 + 卫生作用域。
//!
//! 三个不可妥协的约束：
//! 1. **不实现 `Clone`**：隐式复制会同时复制 `NodeId`，直接制造侧表碰撞。
//!    唯一的复制原语是 `crate::hir::clone_reidentified`（显式重新分配身份）。
//! 2. **结构边只有 `Box` / `Vec`**：无环、单父、无裸索引，Rust 编译器静态保证。
//! 3. **析构与遍历都是显式栈**：20,000 层嵌套不会打爆 1 MiB 线程栈。

use std::mem;
use std::num::NonZeroU32;

use crate::common::types::{EffectRow, GenericParamKind, TypeHint};
use crate::common::{BinaryOp, Literal};

use super::id::{NodeId, NodeIdRef};
use super::scope::MacroScopeSet;
use super::span::HirSpan;

/// 循环标签的编译期身份。
///
/// 身份来自标签 token 在编译单元中的唯一字节偏移，不占用变量命名空间；
/// 显式克隆 HIR 时保持不变，使循环声明与跳转引用继续指向同一目标。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LabelId(NonZeroU32);

impl LabelId {
    pub(crate) fn from_source_offset(offset: u32) -> Self {
        let raw = offset
            .checked_add(1)
            .and_then(NonZeroU32::new)
            .expect("loop label source offset exhausted");
        Self(raw)
    }

    pub fn get(self) -> u32 {
        self.0.get()
    }
}

/// 内建操作码（`print` / `assert` / ...）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HirBuiltinOp {
    Print,
    Assert,
    Not,
    Neg,
    Length,
}

/// 调用目标。
#[derive(Debug)]
pub enum HirCallee {
    Name(String),
    GenericName {
        name: String,
        type_args: Vec<TypeHint>,
    },
    Var(String),
    Method(String, String),
    Evaluated(Box<HirExpr>),
    Builtin(HirBuiltinOp),
}

/// 形参。
#[derive(Debug)]
pub struct HirParam {
    pub name: String,
    pub type_hint: Option<TypeHint>,
    pub default: Option<HirExpr>,
    /// Exact source range of the parameter identifier.
    pub span: HirSpan,
}

/// 匹配模式（纯数据，无身份字段，可 Clone）。
#[derive(Debug, Clone)]
pub enum HirPattern {
    Wildcard,
    Variable(String),
    Literal(Literal),
    Tuple(Vec<HirPattern>),
    List {
        head: Box<HirPattern>,
        tail: Box<HirPattern>,
    },
    ListVec {
        elements: Vec<HirPattern>,
        rest: Option<Box<HirPattern>>,
    },
    Dict {
        required: Vec<(String, HirPattern)>,
        rest: bool,
    },
    TypeAscription {
        name: String,
        pattern: Box<HirPattern>,
    },
    Variant {
        enum_name: Option<String>,
        variant: String,
        fields: Vec<HirPattern>,
    },
    Struct {
        name: String,
        fields: Vec<(String, HirPattern)>,
        rest: bool,
    },
}

/// 一个 match 臂。
#[derive(Debug)]
pub struct HirMatchArm {
    pub pattern: HirPattern,
    pub guard: Option<HirExpr>,
    pub body: HirStmt,
}

/// Foundation #4: `unpack` 的单条存在类型解包绑定（`scrutinee as var: target_type`）。
#[derive(Debug)]
pub struct HirUnpackBinding {
    pub scrutinee: HirExpr,
    pub var: String,
    pub target_type: TypeHint,
}

/// 结构体字段声明。
#[derive(Debug)]
pub struct HirStructField {
    pub name: String,
    pub type_hint: TypeHint,
    pub default: Option<HirExpr>,
    pub tags: Vec<(String, String)>,
}

/// 枚举变体声明（纯数据，无身份字段，可 Clone）。
#[derive(Debug, Clone)]
pub struct HirEnumVariant {
    pub name: String,
    pub payload_types: Vec<TypeHint>,
}

/// trait 方法（可带默认体）。
#[derive(Debug)]
pub struct HirTraitMethod {
    pub name: String,
    pub type_params: Vec<String>,
    pub param_kinds: Vec<(String, GenericParamKind)>,
    pub params: Vec<HirParam>,
    pub return_type: Option<TypeHint>,
    pub effect_annotation: Option<EffectRow>,
    pub default_body: Option<Box<HirStmt>>,
    pub has_self: bool,
}

/// impl 方法。
#[derive(Debug)]
pub struct HirImplMethod {
    pub name: String,
    pub type_params: Vec<String>,
    pub param_kinds: Vec<(String, GenericParamKind)>,
    pub params: Vec<HirParam>,
    pub return_type: Option<TypeHint>,
    pub effect_annotation: Option<EffectRow>,
    pub body: Box<HirStmt>,
    pub has_self: bool,
}

/// 张量切片轴。
#[derive(Debug)]
pub enum HirSliceAxis {
    Index(Box<HirExpr>),
    Range {
        start: Option<Box<HirExpr>>,
        stop: Option<Box<HirExpr>>,
        step: Option<Box<HirExpr>>,
    },
    Ellipsis,
    NewAxis,
}

/// `select` 分支。
#[derive(Debug)]
pub enum HirSelectArm {
    Recv {
        binding: Option<String>,
        channel: Box<HirExpr>,
        body: Box<HirStmt>,
    },
    Send {
        channel: Box<HirExpr>,
        value: Box<HirExpr>,
        body: Box<HirStmt>,
    },
    Timeout {
        ms: Box<HirExpr>,
        body: Box<HirStmt>,
    },
    Default {
        body: Box<HirStmt>,
    },
}

/// `spawn` 目标。
#[derive(Debug)]
pub enum HirSpawnTarget {
    Call {
        callee: HirCallee,
        args: Vec<HirExpr>,
        named_args: Vec<(String, HirExpr)>,
    },
    MethodCall {
        receiver: Box<HirExpr>,
        method: String,
        args: Vec<HirExpr>,
        named_args: Vec<(String, HirExpr)>,
    },
    Expr(Box<HirExpr>),
}

/// ADR §5 assignment place: a local name followed by field/index projections.
#[derive(Debug)]
pub enum HirPlace {
    Local(String),
    Field {
        object: Box<HirPlace>,
        field: String,
    },
    Index {
        object: Box<HirPlace>,
        index: HirExpr,
    },
}

impl HirPlace {
    pub fn root_name(&self) -> &str {
        match self {
            Self::Local(name) => name,
            Self::Field { object, .. } | Self::Index { object, .. } => object.root_name(),
        }
    }
}

/// 表达式节点。
#[derive(Debug)]
pub struct HirExpr {
    id: NodeId,
    pub span: HirSpan,
    pub scopes: MacroScopeSet,
    pub kind: HirExprKind,
}

/// 语句/声明节点。
#[derive(Debug)]
pub struct HirStmt {
    id: NodeId,
    pub span: HirSpan,
    pub scopes: MacroScopeSet,
    pub kind: HirStmtKind,
}

impl HirExpr {
    pub fn new(id: NodeId, span: HirSpan, scopes: MacroScopeSet, kind: HirExprKind) -> Self {
        Self {
            id,
            span,
            scopes,
            kind,
        }
    }

    /// 非拥有身份句柄，供侧表与遍历查询使用。
    pub fn id(&self) -> NodeIdRef {
        self.id.as_ref()
    }
}

impl HirStmt {
    pub fn new(id: NodeId, span: HirSpan, scopes: MacroScopeSet, kind: HirStmtKind) -> Self {
        Self {
            id,
            span,
            scopes,
            kind,
        }
    }

    /// 非拥有身份句柄，供侧表与遍历查询使用。
    pub fn id(&self) -> NodeIdRef {
        self.id.as_ref()
    }
}

/// 表达式种类：与 `WitnessKind` 的表达式子集一一对等。
#[derive(Debug)]
pub enum HirExprKind {
    Literal(Literal),
    Variable(String),
    Binary {
        left: Box<HirExpr>,
        op: BinaryOp,
        right: Box<HirExpr>,
    },
    Call {
        callee: HirCallee,
        args: Vec<HirExpr>,
        named_args: Vec<(String, HirExpr)>,
    },
    MethodCall {
        receiver: Box<HirExpr>,
        method: String,
        args: Vec<HirExpr>,
        named_args: Vec<(String, HirExpr)>,
    },
    Closure {
        type_params: Vec<String>,
        params: Vec<HirParam>,
        body: Box<HirStmt>,
    },
    Match {
        scrutinee: Box<HirExpr>,
        arms: Vec<HirMatchArm>,
    },
    /// Foundation #4: 存在类型 `DynTensor` 显式解包：
    /// `unpack e1 as x1: Tensor<D, [S, H], Dev>, ... in body [else fallback] end`
    Unpack {
        bindings: Vec<HirUnpackBinding>,
        body: Box<HirStmt>,
        else_branch: Option<Box<HirStmt>>,
    },
    If {
        cond: Box<HirExpr>,
        then_branch: Box<HirStmt>,
        else_branch: Option<Box<HirStmt>>,
    },
    Or {
        left: Box<HirExpr>,
        right: Box<HirExpr>,
    },
    And {
        left: Box<HirExpr>,
        right: Box<HirExpr>,
    },
    List(Vec<HirExpr>),
    /// 字典字面量：键与值都是表达式（键的身份参与 B3 侧表）。
    Dict(Vec<(HirExpr, HirExpr)>),
    /// 元组字面量 `(a, b)`；单位 `()` 由 `Literal(Nil)` 表示。
    Tuple(Vec<HirExpr>),
    /// 下标访问 `a[i]`。
    Index {
        object: Box<HirExpr>,
        index: Box<HirExpr>,
    },
    /// 字段访问 `a.b`（方法调用另有 `MethodCall`）。
    Field {
        object: Box<HirExpr>,
        field: String,
    },
    DynTrait {
        expr: Box<HirExpr>,
        trait_name: String,
        generics: Vec<TypeHint>,
    },
    /// Explicit numeric `as` conversion; the checker resolves its scalar plan.
    NumericCast {
        expr: Box<HirExpr>,
        target: TypeHint,
    },
    TensorSlice {
        target: Box<HirExpr>,
        axes: Vec<HirSliceAxis>,
    },
    Try {
        expr: Box<HirExpr>,
    },
    Perform {
        effect: String,
        args: Vec<HirExpr>,
    },
    Handle {
        effect: String,
        body: Box<HirStmt>,
        handler: Box<HirStmt>,
        k_param: String,
    },
    Quasiquote {
        segments: Vec<HirExpr>,
    },
    Pipe {
        left: Box<HirExpr>,
        right: Box<HirExpr>,
    },
    Spawn {
        target: HirSpawnTarget,
    },
    /// 表达式位置的块。
    Block(Box<HirStmt>),
}

/// 语句/声明种类：与 `WitnessKind` 的语句子集一一对等。
#[derive(Debug)]
// 拥有权树的节点按值内联，避免每个索引赋值额外分配；显式栈遍历与析构已消除递归风险。
#[allow(clippy::large_enum_variant)]
pub enum HirStmtKind {
    Block(Vec<HirStmt>),
    Let {
        name: String,
        mutable: bool,
        type_hint: Option<TypeHint>,
        value: Option<HirExpr>,
        init_body: Option<Box<HirStmt>>,
    },
    Assign {
        target: HirPlace,
        value: HirExpr,
    },
    FnDef {
        name: String,
        type_params: Vec<String>,
        param_kinds: Vec<(String, GenericParamKind)>,
        params: Vec<HirParam>,
        return_type: Option<TypeHint>,
        effect_annotation: Option<EffectRow>,
        body: Box<HirStmt>,
    },
    Loop {
        var: String,
        iterable: HirExpr,
        body: Box<HirStmt>,
        label: Option<LabelId>,
    },
    While {
        cond: HirExpr,
        body: Box<HirStmt>,
        label: Option<LabelId>,
    },
    Return(Option<HirExpr>),
    Break {
        label: Option<LabelId>,
    },
    Continue {
        label: Option<LabelId>,
    },
    TypeAlias {
        name: String,
        target: TypeHint,
    },
    EnumDef {
        name: String,
        type_params: Vec<String>,
        const_params: Vec<String>,
        param_kinds: Vec<(String, GenericParamKind)>,
        variants: Vec<HirEnumVariant>,
    },
    StructDef {
        name: String,
        type_params: Vec<String>,
        const_params: Vec<String>,
        param_kinds: Vec<(String, GenericParamKind)>,
        fields: Vec<HirStructField>,
    },
    TraitDef {
        name: String,
        type_params: Vec<String>,
        parents: Vec<String>,
        methods: Vec<HirTraitMethod>,
    },
    ImplDef {
        type_params: Vec<String>,
        const_params: Vec<String>,
        param_kinds: Vec<(String, GenericParamKind)>,
        trait_name: Option<String>,
        trait_generics: Vec<TypeHint>,
        target_type: String,
        target_generics: Vec<TypeHint>,
        methods: Vec<HirImplMethod>,
    },
    KernelDef {
        name: String,
        params: Vec<crate::common::kernel_ir::KernelParam>,
        shared: Vec<crate::common::kernel_ir::KernelSharedArray>,
        body: Vec<HirStmt>,
    },
    NoGrad {
        body: Box<HirStmt>,
    },
    Defer {
        body: Box<HirStmt>,
    },
    Module(String),
    Use(String),
    MacroDef {
        name: String,
        params: Vec<String>,
        body: Box<HirStmt>,
    },
    EffectSig {
        name: String,
        params: Vec<TypeHint>,
        result: Option<TypeHint>,
    },
    Parallel {
        body: Box<HirStmt>,
    },
    Public {
        names: Vec<String>,
        decl: Box<HirStmt>,
    },
    Worker {
        name: String,
        body: Box<HirStmt>,
    },
    Transaction {
        body: Box<HirStmt>,
        compensation: Box<HirStmt>,
    },
    Eval {
        name: String,
        given: HirExpr,
        expects: Vec<HirExpr>,
        tolerance: Option<f64>,
        replay_path: Option<String>,
    },
    Aggregate {
        name: String,
        value: HirExpr,
    },
    Commit,
    Rollback,
    Select {
        arms: Vec<HirSelectArm>,
    },
    /// 语句位置的表达式。
    Expr(HirExpr),
}

// 析构工作项：只在 Drop 的临时栈上存在，装箱只会给析构路径多加一次分配。
#[allow(clippy::large_enum_variant)]
enum Work {
    Stmt(HirStmt),
    Expr(HirExpr),
}

impl HirStmt {
    fn take_children(&mut self, out: &mut Vec<Work>) {
        let kind = mem::replace(&mut self.kind, HirStmtKind::Commit);
        match kind {
            HirStmtKind::Block(stmts) => out.extend(stmts.into_iter().map(Work::Stmt)),
            HirStmtKind::Let {
                mutable: _,
                value,
                init_body,
                ..
            } => {
                if let Some(v) = value {
                    out.push(Work::Expr(v));
                }
                if let Some(b) = init_body {
                    out.push(Work::Stmt(*b));
                }
            }
            HirStmtKind::Assign { target, value } => {
                push_place_children(target, out);
                out.push(Work::Expr(value));
            }
            HirStmtKind::FnDef { params, body, .. } => {
                push_params(params, out);
                out.push(Work::Stmt(*body));
            }
            HirStmtKind::Loop { iterable, body, .. } => {
                out.push(Work::Expr(iterable));
                out.push(Work::Stmt(*body));
            }
            HirStmtKind::While { cond, body, .. } => {
                out.push(Work::Expr(cond));
                out.push(Work::Stmt(*body));
            }
            HirStmtKind::Return(value) => {
                if let Some(v) = value {
                    out.push(Work::Expr(v));
                }
            }
            HirStmtKind::StructDef { fields, .. } => {
                for field in fields {
                    if let Some(d) = field.default {
                        out.push(Work::Expr(d));
                    }
                }
            }
            HirStmtKind::TraitDef { methods, .. } => {
                for method in methods {
                    push_params(method.params, out);
                    if let Some(b) = method.default_body {
                        out.push(Work::Stmt(*b));
                    }
                }
            }
            HirStmtKind::ImplDef { methods, .. } => {
                for method in methods {
                    push_params(method.params, out);
                    out.push(Work::Stmt(*method.body));
                }
            }
            HirStmtKind::KernelDef { body, .. } => {
                out.extend(body.into_iter().map(Work::Stmt));
            }
            HirStmtKind::NoGrad { body }
            | HirStmtKind::Defer { body }
            | HirStmtKind::MacroDef { body, .. }
            | HirStmtKind::Parallel { body }
            | HirStmtKind::Worker { body, .. } => out.push(Work::Stmt(*body)),
            HirStmtKind::Public { decl, .. } => out.push(Work::Stmt(*decl)),
            HirStmtKind::Transaction { body, compensation } => {
                out.push(Work::Stmt(*body));
                out.push(Work::Stmt(*compensation));
            }
            HirStmtKind::Eval { given, expects, .. } => {
                out.push(Work::Expr(given));
                out.extend(expects.into_iter().map(Work::Expr));
            }
            HirStmtKind::Aggregate { value, .. } => out.push(Work::Expr(value)),
            HirStmtKind::Select { arms } => {
                for arm in arms {
                    match arm {
                        HirSelectArm::Recv { channel, body, .. } => {
                            out.push(Work::Expr(*channel));
                            out.push(Work::Stmt(*body));
                        }
                        HirSelectArm::Send {
                            channel,
                            value,
                            body,
                        } => {
                            out.push(Work::Expr(*channel));
                            out.push(Work::Expr(*value));
                            out.push(Work::Stmt(*body));
                        }
                        HirSelectArm::Timeout { ms, body } => {
                            out.push(Work::Expr(*ms));
                            out.push(Work::Stmt(*body));
                        }
                        HirSelectArm::Default { body } => out.push(Work::Stmt(*body)),
                    }
                }
            }
            HirStmtKind::Expr(expr) => out.push(Work::Expr(expr)),
            HirStmtKind::Break { .. }
            | HirStmtKind::Continue { .. }
            | HirStmtKind::TypeAlias { .. }
            | HirStmtKind::EnumDef { .. }
            | HirStmtKind::Module(_)
            | HirStmtKind::Use(_)
            | HirStmtKind::EffectSig { .. }
            | HirStmtKind::Commit
            | HirStmtKind::Rollback => {}
        }
    }
}

fn push_place_children(place: HirPlace, out: &mut Vec<Work>) {
    match place {
        HirPlace::Local(_) => {}
        HirPlace::Field { object, .. } => push_place_children(*object, out),
        HirPlace::Index { object, index } => {
            push_place_children(*object, out);
            out.push(Work::Expr(index));
        }
    }
}

fn push_params(params: Vec<HirParam>, out: &mut Vec<Work>) {
    for param in params {
        if let Some(default) = param.default {
            out.push(Work::Expr(default));
        }
    }
}

impl HirExpr {
    fn take_children(&mut self, out: &mut Vec<Work>) {
        let kind = mem::replace(&mut self.kind, HirExprKind::Variable(String::new()));
        match kind {
            HirExprKind::Binary { left, right, .. } => {
                out.push(Work::Expr(*left));
                out.push(Work::Expr(*right));
            }
            HirExprKind::Call {
                callee,
                args,
                named_args,
            } => {
                if let HirCallee::Evaluated(e) = callee {
                    out.push(Work::Expr(*e));
                }
                out.extend(args.into_iter().map(Work::Expr));
                out.extend(named_args.into_iter().map(|(_, e)| Work::Expr(e)));
            }
            HirExprKind::MethodCall {
                receiver,
                args,
                named_args,
                ..
            } => {
                out.push(Work::Expr(*receiver));
                out.extend(args.into_iter().map(Work::Expr));
                out.extend(named_args.into_iter().map(|(_, e)| Work::Expr(e)));
            }
            HirExprKind::Closure { params, body, .. } => {
                push_params(params, out);
                out.push(Work::Stmt(*body));
            }
            HirExprKind::Match { scrutinee, arms } => {
                out.push(Work::Expr(*scrutinee));
                for arm in arms {
                    if let Some(guard) = arm.guard {
                        out.push(Work::Expr(guard));
                    }
                    out.push(Work::Stmt(arm.body));
                }
            }
            HirExprKind::Unpack {
                bindings,
                body,
                else_branch,
            } => {
                for binding in bindings {
                    out.push(Work::Expr(binding.scrutinee));
                }
                out.push(Work::Stmt(*body));
                if let Some(b) = else_branch {
                    out.push(Work::Stmt(*b));
                }
            }
            HirExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                out.push(Work::Expr(*cond));
                out.push(Work::Stmt(*then_branch));
                if let Some(b) = else_branch {
                    out.push(Work::Stmt(*b));
                }
            }
            HirExprKind::Or { left, right } | HirExprKind::And { left, right } => {
                out.push(Work::Expr(*left));
                out.push(Work::Expr(*right));
            }
            HirExprKind::List(items) | HirExprKind::Tuple(items) => {
                out.extend(items.into_iter().map(Work::Expr));
            }
            HirExprKind::Index { object, index } => {
                out.push(Work::Expr(*object));
                out.push(Work::Expr(*index));
            }
            HirExprKind::Field { object, .. } => out.push(Work::Expr(*object)),
            HirExprKind::Dict(entries) => {
                for (key, value) in entries {
                    out.push(Work::Expr(key));
                    out.push(Work::Expr(value));
                }
            }
            HirExprKind::DynTrait { expr, .. }
            | HirExprKind::NumericCast { expr, .. }
            | HirExprKind::Try { expr } => {
                out.push(Work::Expr(*expr));
            }
            HirExprKind::TensorSlice { target, axes } => {
                out.push(Work::Expr(*target));
                for axis in axes {
                    match axis {
                        HirSliceAxis::Index(e) => out.push(Work::Expr(*e)),
                        HirSliceAxis::Range { start, stop, step } => {
                            for e in [start, stop, step].into_iter().flatten() {
                                out.push(Work::Expr(*e));
                            }
                        }
                        HirSliceAxis::Ellipsis | HirSliceAxis::NewAxis => {}
                    }
                }
            }
            HirExprKind::Perform { args, .. } => {
                out.extend(args.into_iter().map(Work::Expr));
            }
            HirExprKind::Handle { body, handler, .. } => {
                out.push(Work::Stmt(*body));
                out.push(Work::Stmt(*handler));
            }
            HirExprKind::Quasiquote { segments } => {
                out.extend(segments.into_iter().map(Work::Expr));
            }
            HirExprKind::Pipe { left, right } => {
                out.push(Work::Expr(*left));
                out.push(Work::Expr(*right));
            }
            HirExprKind::Spawn { target } => match target {
                HirSpawnTarget::Call {
                    callee,
                    args,
                    named_args,
                } => {
                    if let HirCallee::Evaluated(e) = callee {
                        out.push(Work::Expr(*e));
                    }
                    out.extend(args.into_iter().map(Work::Expr));
                    out.extend(named_args.into_iter().map(|(_, e)| Work::Expr(e)));
                }
                HirSpawnTarget::MethodCall {
                    receiver,
                    args,
                    named_args,
                    ..
                } => {
                    out.push(Work::Expr(*receiver));
                    out.extend(args.into_iter().map(Work::Expr));
                    out.extend(named_args.into_iter().map(|(_, e)| Work::Expr(e)));
                }
                HirSpawnTarget::Expr(e) => out.push(Work::Expr(*e)),
            },
            HirExprKind::Block(stmt) => out.push(Work::Stmt(*stmt)),
            HirExprKind::Literal(_) | HirExprKind::Variable(_) => {}
        }
    }
}

impl Drop for HirStmt {
    fn drop(&mut self) {
        let mut stack = Vec::new();
        self.take_children(&mut stack);
        while let Some(work) = stack.pop() {
            match work {
                Work::Stmt(mut s) => s.take_children(&mut stack),
                Work::Expr(mut e) => e.take_children(&mut stack),
            }
        }
    }
}

impl Drop for HirExpr {
    fn drop(&mut self) {
        let mut stack = Vec::new();
        self.take_children(&mut stack);
        while let Some(work) = stack.pop() {
            match work {
                Work::Stmt(mut s) => s.take_children(&mut stack),
                Work::Expr(mut e) => e.take_children(&mut stack),
            }
        }
    }
}
