//! HIR 输入的 HM 推断（迁移期，构造族 1 + 构造族 2）。
//!
//! 定位：把现有 src/typeck/hm/ 的推断算法（合一、替换、泛化）复用到 HIR 上，
//! 只替换 AST 遍历层。本模块不新写合一器与类型变量表示：
//! - 元变量由 HMInference::fresh_type_var 铸造；
//! - 约束用 hm::unify::Constraint 表达，用 hm::unify::solve_spanned 求解；
//! - 替换用 hm::unify::Substitution::apply 应用；
//! - let 泛化调用 hm::generalize::generalize；
//! - 绑定展开调用 HMInference::instantiate_named_binding。
//!
//! 遍历范围（构造族 1）：字面量、变量、let（含类型注解）、二元算术/比较、
//! 直接调用（调用目标用预扫描的 FnDef 签名）、if 分支统一。
//!
//! 遍历范围（构造族 2）：`list` / `dict` / `tuple` 字面量（元素类型用 HM 的
//! fresh 元变量 + 既有 `Constraint` 求解收敛）、下标访问（list 取元素、dict
//! 取值、tuple 常量下标取位、string 取 char）、字段访问（接收者是程序内 struct
//! 时查字段表）、程序内 struct 构造（为字段访问提供名义类型来源），以及
//! `export` 的透明遍历（被包裹声明按原语义推断；否则 exported let 既不登记
//! 绑定也不遍历其值）。
//!
//! 遍历范围（构造族 3）：`FnDef` 体推断。签名分两阶段登记（见
//! [`FnSignature`]）：预扫描阶段把量化后的 scheme 放进词法基作用域供调用点
//! 实例化，同时保留同一支箭头的未量化形态作为函数体的工作类型；体推断阶段把
//! 形参绑进体作用域、用 `return_targets` 栈对 `return` 施加子类型约束；
//! 体推断结束后按当前 env 的自由变量重新泛化（排除函数自身名字）并回填 scheme。
//! 语句覆盖 Let / Assign / Return / While / Loop / Block / Expr / FnDef；表达式
//! 在构造族 1/2 之上补 `and` / `or` 与一元 `!`（三者对操作数的约束与旧检查器
//! 同口径），因为它们直接决定条件与循环体的覆盖度。
//!
//! 遍历范围（构造族 5b）：效果行推断。FnDef 的体在纯数据树行走上迭代到
//! 不动点（Perform 收集标签、Handle 吸收被捕获标签并合并 handler 行、直接
//! 调用合并被调行、互递归共同不动点），结果写入箭头类型并作为
//! [`HirInferOutput::fn_effect_rows`] 供 import 投影；有 `!` 注解时以注解为
//! 声明行并检查体推断行 ⊆ 注解（闭注解）。树行走只按名字解析直接调用，
//! 方法调用与内建调用不贡献标签 —— 结果因此是旧管线体行的子集。
//!
//! 遍历范围（构造族 4）：可调用体、impl/trait 方法与闭包。
//! - 可调用体核心抽成 [`Inferencer::infer_callable_body`]：绑形参 → 压
//!   `return_targets` → 推断体 → 体值 <: 返回。FnDef、impl 方法、trait 默认
//!   方法与闭包四方共用这一条路径，不各写一份。
//! - impl/trait 方法由预扫描登记成 [`MethodSignature`]：调用点签名（未注解
//!   位置为 `Any`）与方法体工作签名（未注解位置为 fresh 元变量）两套并存，
//!   与旧 HM 的两阶段口径一致；`self` 绑定到目标类型（impl 用
//!   `HMInference::resolve_impl_target_type` 解析后的形态，trait 默认体绑定到
//!   `dyn Trait`），`Self` 出现的位置用 `HMInference::substitute_self_type`
//!   代换，泛型参数按声明登记为刚性类型变量。方法体推断结束后回填返回类型。
//! - `MethodCall` 只做「推断接收者 → 查表 → 对实参施加约束 → 返回类型」：
//!   先查本模块登记的 impl/trait 方法，其次复用已落地的纯函数表
//!   （`builtin_methods` / `ext_methods`（含 `module_method_type`）/
//!   `net_methods` / `trait_methods::TraitMethodTable`），规则只有一份实现。
//!   查表未命中时：接收者方法集合封闭（静态已知类型，见
//!   `receiver_has_closed_method_set`）则报未知方法名；接收者含动态/未定成分
//!   （Any / Unknown / TypeVar / TraitObject / 模块对象 / 含开放成员的并集）时
//!   才保持静默。
//! - 闭包用 fresh 形参/返回元变量走同一个体推断核心，类型是柯里化箭头；显式
//!   泛型参数与箭头里的刚性变量包进 `ForAll`，但不参与「按函数名重新泛化」。
//!   函数值（闭包、函数名绑定、导入的可调用量）的调用走箭头签名实例化。
//! - 效果行联动：impl/trait 方法体进入同一套不动点（方法调用按接收者可静态
//!   确定的类型查派发行的并集），结果作为
//!   [`HirInferOutput::method_effect_rows`] 供 import 投影。
//!
//! 遍历范围（构造族 6）：收口剩余构造。
//! - 表达式侧补齐 `Match`（模式绑定/守卫/分支合并）、`Spawn`（按目标三态推断，
//!   结果 `task_handle<T>`）、`Perform`（实参推断 + effect 签名结果）、
//!   `Handle`（结果取 body 值类型；handler 在宽松模式下遍历）、`Try`
//!   （`result<T,E>` 解包、`T | nil` 去 nil、名义 Result/Option 枚举解包，
//!   口径同旧 HM）、`DynTrait`（trait object 类型）、`TensorSlice`
//!   （list/string 单区间切片保持接收者类型；tensor 形状代数只在
//!   `tensor_rules`，本模块不复制）、`Pipe`（按旧 HM：右侧名字按单实参调用，
//!   其余按值调用）、`Quasiquote`（各段推断，结果 string）与表达式位置的
//!   `Block`。
//! - 语句侧补齐 `StructDef` 字段默认值、`Defer`/`NoGrad`/`Parallel`/
//!   `Worker`/`Transaction`/`Eval`/`Aggregate`/`IndexAssign`/`Select`
//!   的子表达式遍历，以及 `KernelDef`/`MacroDef` 体的宽松遍历。
//! - 语义未接入的子树统一走「宽松模式」：仍然逐个推断并登记结论，但不产生诊断
//!   （handler 体的 `__argN`、kernel 体的内建名字等词法环境尚未接入，报未绑定
//!   会变成误报）。
//!
//! 至此 `HirExprKind` 的全部变体都有分支，且每种变体都进入子节点；不再存在
//! 「整棵子树没有结论」的构造。强类型口径（ADR `strong-typing-policy`）：
//! 静态已知类型之间的检查一律执行（含显式类型标注、实参方向、返回方向）；
//! 只有操作数/规则本身含开放成分（Any / Unknown / TypeVar / 未建模形态）时
//! 才静默；`Unknown` 只作内部恢复值，不作为对外「接受」的依据。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::common::diagnostic::Diagnostic;
use crate::common::results::{
    CastConclusion, CastKind, MethodOwner, MethodResolution as ResultMethodResolution,
    MethodReturnKey, TraitResolution,
};
use crate::common::type_error::TypeError;
use crate::common::types::EffectRow;
use crate::common::types::TypeHint;
use crate::common::types::{DeviceType, DimExpr, GenericParamKind, ShapeType, Type, TypeVarId};
use crate::common::{BinaryOp, Literal, Span};
use crate::hir::results::TypeckResults;
use crate::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use crate::hir::{
    HirBuiltinOp, HirCallee, HirExpr, HirExprKind, HirMatchArm, HirParam, HirPattern, HirPlace,
    HirProgram, HirSelectArm, HirSliceAxis, HirSpawnTarget, HirStmt, HirStmtKind, HirUnpackBinding,
    NodeIdRef,
};
use crate::typeck::kernel::KernelArgExpectation;
use crate::typeck::modules::ImportedModuleSymbols;
use crate::typeck::rules::tensor as tensor_rules;
use crate::typeck::rules::tensor::{
    MethodArg, MethodOutcome, RuleConstraint, RuleOutcome, SliceAxisRule, StaticValue, TensorRule,
};
use crate::typeck::solver::error::TypeError as HmTypeError;
use crate::typeck::solver::error::to_external;
use crate::typeck::solver::generalize::generalize;
use crate::typeck::solver::unify::{
    BinaryConstraint, Constraint, SpannedConstraint, solve_spanned,
};
use crate::typeck::solver::{EffectSignature, FnParamSpec, HMInference, env as hm_env};
use crate::typeck::trait_methods::TraitMethodTable;

/// 一个 FnDef 名字在直接调用点的契约。
///
/// arity / required 按预扫描的形参表得出；checked_params 与 checked_return
/// 只有形参/返回带「可静态解析且不含 Unknown/Error 的注解」时才为真。
/// 未注解位置没有可施加的契约（类型由体推断回填），因此不在直接调用点重复约束；
/// 含 Unknown/Error 的注解属于不可判定，保持静默。
#[derive(Debug, Clone)]
struct Callable {
    arity: usize,
    required: usize,
    checked_params: Vec<bool>,
    checked_return: bool,
}

/// 词法作用域中的一条绑定。
#[derive(Debug, Clone)]
struct Binding {
    mutable: bool,
    ty: Type,
    /// 仅 FnDef 名字带调用契约；let 绑定的函数值留给后续构造族。
    callable: Option<Callable>,
}

/// 一个 FnDef 的两阶段签名（构造族 3）。
///
/// 第一阶段（预扫描）：`scheme` 量化后放进词法基作用域，调用点按它实例化；
/// 同一支箭头的**未量化**形态（`params` + `ret`）另存于此，作为函数体的工作
/// 类型——体里的形参绑定与 `return` 约束直接施加在这组元变量上。
///
/// 第二阶段（体推断结束）：对工作箭头应用当前替换，按 env 自由变量重新泛化
/// （排除函数自身名字，否则递归名字会让体里的元变量看起来是「环境自由的」而
/// 不被量化，多态函数退化成单态），把结果回填到作用域绑定与调用契约。
///
/// 之所以要保留未量化的工作箭头：预扫描的 scheme 已把形参/返回元变量量化，
/// 若体推断也用 scheme 实例化出的一份拷贝，体里对形参的约束不会回流到函数
/// 签名（与旧 HM 的 `fn_placeholders` 两阶段口径一致）。
#[derive(Debug, Clone)]
struct FnSignature {
    /// 未量化工作箭头里的形参类型（含刚性类型参数与 fresh 元变量）。
    params: Vec<Type>,
    /// 未量化工作箭头里的返回类型。
    ret: Type,
    /// 声明的泛型参数名，重新泛化时按刚性变量包进 ForAll。
    type_params: Vec<String>,
    /// 声明的泛型参数种类表（按声明顺序：`Type` / `DType` / `Device` / `ConstInt`）。
    param_kinds: Vec<(String, GenericParamKind)>,
    /// 该函数的效果行（注解声明行，或无注解时的体推断行）。
    effect_row: EffectRow,
    /// 调用契约（arity / 默认参数下限 / 可检查的形参与返回标记）。
    callable: Callable,
}

/// 程序内 struct 的字段布局（`HirStmtKind::StructDef` 的纯数据投影）。
///
/// 只登记声明头的类型参数名与字段类型，不做泛型代换：带类型参数的结构体其
/// 字段类型里含刚性类型变量，字段访问对这类结构体返回 Unknown（参数代换属于
/// 后续构造族，见 `Inferencer::infer_field`）。
#[derive(Debug, Default, Clone)]
struct StructLayout {
    type_params: Vec<String>,
    /// 声明的 const 泛型参数名（impl 方法体里按 int 值绑定，见
    /// `Inferencer::collect_active_consts`）。
    const_params: Vec<String>,
    /// 按声明顺序保存的全部泛型参数种类（`Type` / `DType` / `Device` / `ConstInt`）。
    param_kinds: Vec<(String, GenericParamKind)>,
    fields: HashMap<String, Type>,
    /// 字段声明顺序（位置实参构造按它映射）。
    field_order: Vec<String>,
    /// 带默认值的字段名（构造完整性检查用：其余字段必须显式给出）。
    defaulted_fields: HashSet<String>,
    /// 是否知道哪些字段带默认值。导入模块的布局投影不带默认值信息，
    /// 此时跳过构造完整性检查（宁可漏报，不可对合法构造误报）。
    defaults_known: bool,
}

/// 程序内 enum 的变体表（`EnumDef` / import 投影的纯数据形态）。
///
/// `Try` 对名义 Result/Option 枚举的解包要按枚举声明的类型参数代换载荷类型；
/// 本推断器没有 HM 的 `enum_defs` 求解状态，因此单独持有一份只读投影。
#[derive(Debug, Clone, Default)]
struct EnumLayout {
    type_params: Vec<String>,
    /// const 泛型参数名（构造与 impl 代换按声明顺序处理，与 struct 布局同口径）。
    const_params: Vec<String>,
    /// 按声明顺序保存的全部泛型参数种类。
    param_kinds: Vec<(String, GenericParamKind)>,
    variants: Vec<(String, Vec<Type>)>,
}

/// 可调用体的种类：决定体值 <: 返回的约束文案，不改变推断算法本身。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallableKind {
    FnDef,
    ImplMethod,
    TraitDefaultMethod,
    Closure,
}

impl CallableKind {
    /// 体值对返回类型的约束提示（诊断来源说明）。
    fn return_hint(self) -> &'static str {
        match self {
            Self::FnDef => "函数体的值类型必须与返回类型相容",
            Self::ImplMethod => "方法体的值类型必须与返回类型相容",
            Self::TraitDefaultMethod => "trait 默认方法体的值类型必须与返回类型相容",
            Self::Closure => "闭包体的值类型必须与返回类型相容",
        }
    }
}

/// 一个 impl/trait 方法的注册签名（构造族 4）。
///
/// 两套类型并存，对应旧 HM 的两阶段口径：
/// - `params` / `ret` 是**调用点**看到的签名（未注解位置为 `Any`），方法分派
///   按它做接收者泛型代换、形参名对齐与实参约束；
/// - `work_params` / `work_ret` 是**方法体**的工作类型（未注解位置为 fresh
///   元变量），体推断把形参约束与 `return` 约束施加在这组类型上。
///
/// 方法体推断结束后只回填 `ret`（与旧 HM `infer_impl_def` 回填返回类型的
/// 口径一致）；形参保持声明形态。
#[derive(Debug, Clone, PartialEq)]
struct MethodSignature {
    /// 方法名。
    name: String,
    /// trait impl / trait 声明时的 trait 名；固有 impl 为 None。
    trait_name: Option<String>,
    /// 目标类型的规范键（接收者匹配用：`Concrete` 取名字、`list` 取 `list`、
    /// 标量取规范类型名）。与 `receiver_target_key` 的输出同构。
    target_key: String,
    /// 泛型实例化的 impl 身份；同一目标类型上的不同 impl 借此区分。
    impl_key: String,
    /// 该方法声明或投影对应的效果行结论键。
    method_effect_key: Option<crate::typeck::rules::traits::MethodEffectKey>,
    /// 方法接收者的完整类型，用于 trait 契约检查时实例化 `Self`。
    receiver_ty: Type,
    /// 目标类型的类型参数名（`impl Box<T>` 的 T）；分派时按接收者实参代换。
    target_type_params: Vec<String>,
    /// 声明头与方法的泛型参数名（不含目标类型参数时作为方法自有参数实例化）。
    method_type_params: Vec<String>,
    /// 调用点签名：不含 self 的形参类型（未注解为 Any）。
    params: Vec<Type>,
    /// 调用点签名的形参名。
    param_names: Vec<String>,
    /// 调用点签名的返回类型（未注解为 Any，方法体推断后回填）。
    ret: Type,
    /// 是否有 self（分派只匹配带接收者的方法）。
    has_self: bool,
    /// 方法体的工作形参（含 self 位；未注解为 fresh 元变量）。
    work_params: Vec<Type>,
    /// 方法体的工作返回类型。
    work_ret: Type,
}

/// 方法分派结果。
enum MethodResolution {
    /// 来自本模块登记的 impl/trait 方法：带调用点签名，可对实参施加约束。
    /// 装箱是为了避免与 `External(Type)` 形成过大的变体尺寸差。
    Registered(Box<MethodSignature>),
    /// 来自已落地的纯函数方法表（builtin / ext / net / trait 表）：只有返回类型。
    External(Type),
    /// 多个互不继承的 trait 同时提供该方法，必须显式消歧。
    Ambiguous(Vec<String>),
}

#[derive(Debug, Clone)]
struct PendingMethodResolution {
    receiver: Type,
    method: String,
    owner: MethodOwner,
    member: crate::common::results::MethodMember,
    method_effect_key: Option<crate::common::results::MethodEffectKey>,
    has_builtin_signature: bool,
}

#[derive(Debug, Clone)]
struct PendingTraitResolution {
    receiver: Type,
    trait_name: String,
    method: String,
    surface: crate::common::results::TraitDispatchSurface,
}

#[derive(Debug, Clone)]
struct PendingCastConclusion {
    source: Type,
    target: Type,
    kind: CastKind,
    plan: Option<crate::common::CastPlan>,
}

/// 推断器：HIR 遍历 + 约束产生，类型算法全部委托给复用的 HMInference。
struct Inferencer {
    hm: HMInference,
    /// 词法作用域栈（HIR 遍历层的簿记，不是类型算法的一部分）。
    scopes: Vec<HashMap<String, Binding>>,
    /// 程序内 struct 字段表（纯数据查询，供字段访问与构造识别使用）。
    struct_layouts: HashMap<String, StructLayout>,
    /// 本模块 `kernel` 声明的降级产物（定义点已通过共享内存边界验证）。
    /// `.launch` / `.emit_spirv_words` 站点按静态几何再复验一次时按名查它；
    /// 导入 kernel 只投影形参签名，没有可执行程序，因此不在此表。
    kernel_programs: HashMap<String, Arc<crate::common::kernel_ir::KernelProgram>>,
    /// 程序内 enum 变体表（含 import 投影）：`Try` 名义枚举解包的来源。
    enum_layouts: HashMap<String, EnumLayout>,
    /// effect 签名表（本模块 `EffectSig` 声明 + import 投影）：`Perform` 的结果
    /// 类型与实参数目契约来源。
    effect_signatures: HashMap<String, EffectSignature>,
    /// 顶层 `kernel` / `macro` 声明名（只做名字可见性绑定，不参与顶层绑定投影）。
    callable_decls: HashSet<String>,
    /// 仍由内建签名表拥有的值名；用户声明或内层遮蔽会取消该身份。
    builtin_value_names: HashSet<String>,
    /// 当前表达式递归深度（上限 `hir::MAX_EXPR_NESTING`，与 HIR 翻译同一口径）。
    expr_depth: usize,
    /// 深度超限诊断只报一次（避免每层都产生诊断）。
    depth_error_reported: bool,
    /// 已遍历表达式的原始类型；求解完成后统一应用替换再写入结论侧表。
    recorded_exprs: Vec<(NodeIdRef, Type)>,
    /// 已遍历 let 语句的绑定类型。
    recorded_bindings: Vec<(NodeIdRef, Type)>,
    /// 已推断的命名函数返回类型。
    recorded_fn_returns: Vec<(String, Type)>,
    /// 已推断的 impl/trait 方法返回类型。
    recorded_method_returns: Vec<(MethodReturnKey, Type)>,
    /// 方法调用点实际命中的分派结论。
    recorded_method_resolutions: Vec<(NodeIdRef, PendingMethodResolution)>,
    /// 方法调用点实际命中的 trait 实现证据。
    recorded_trait_resolutions: Vec<(NodeIdRef, PendingTraitResolution)>,
    /// 定义点成功降级的 kernel 程序。
    recorded_kernels: Vec<(NodeIdRef, Arc<crate::common::kernel_ir::KernelProgram>)>,
    /// 解析证据齐备的显式转换结论（owner + 内建规格双门禁，见 `record_cast`）。
    recorded_casts: Vec<(NodeIdRef, PendingCastConclusion)>,
    /// 效果行不动点给出的每个表达式节点的直接效果贡献（唯一推导规则）。
    expr_effect_rows: HashMap<NodeIdRef, EffectRow>,
    /// 顶层值声明（let/task/macro/kernel）的名字，按声明顺序去重。
    top_level_names: Vec<String>,
    /// 预扫描的函数签名（含未量化工作箭头），先出现者生效。
    fn_signatures: HashMap<String, FnSignature>,
    /// 当前函数体的返回类型栈：`return` 对栈顶施加子类型约束。
    return_targets: Vec<Type>,
    /// FnDef 名 → 效果行（HIR 侧不动点推断结果；签名与调用点共用）。
    effect_rows: HashMap<String, EffectRow>,
    /// 导入模块已推断出的效果行，作为不动点初始表（跨模块调用由此传播）。
    imported_effect_rows: HashMap<String, EffectRow>,
    /// 导入模块的方法效果行：只作为分派初始表与中立结论使用，不参与本模块
    /// impl/trait 契约诊断，避免把导出声明误当成本模块定义。
    imported_method_effect_rows: HashMap<crate::typeck::rules::traits::MethodEffectKey, EffectRow>,
    /// 导入 impl 方法的完整身份与接收者形状，供效果行按实例分派。
    imported_effect_methods: Vec<crate::typeck::rules::effects::EffectImplMethod>,
    /// 可见的导入 impl 声明；与本模块 impl 一起参与 coherence 检查。
    imported_impl_records: Vec<crate::typeck::rules::traits::ImplRecord>,
    /// 本模块与导入的完整 trait impl 身份，供默认效果行按实例投影。
    visible_impl_records: Vec<crate::typeck::rules::traits::ImplRecord>,
    /// 本模块固有 impl 方法签名（按声明顺序，先出现者优先）。
    inherent_methods: Vec<MethodSignature>,
    /// 本模块 trait impl 方法签名（按声明顺序）。
    trait_impl_methods: Vec<MethodSignature>,
    /// 本模块 trait 声明的方法签名（含默认体），供 `dyn Trait` 与 trait impl
    /// 默认方法分派。
    trait_method_sigs: Vec<MethodSignature>,
    /// (trait 名, 目标类型名)：trait impl 关系，用于把 trait 默认方法派发到
    /// 实现类型（HIR 的父 trait 链 lowering 尚未实现，这里只看直接关系）。
    impl_trait_pairs: Vec<(String, String)>,
    /// trait 方法返回类型的纯函数表（任务 2 已落地的共享表，分派链的一环）。
    trait_table: TraitMethodTable,
    /// trait 名 → 父 trait 名（supertrait 链，方法分派按链匹配）。
    trait_parents: HashMap<String, Vec<String>>,
    /// impl 方法与 trait 默认方法 → 效果行；impl 键保留完整规范泛型身份。
    method_effect_rows: HashMap<crate::typeck::rules::traits::MethodEffectKey, EffectRow>,
    /// trait 默认方法 → 效果行（键 (trait 名, 方法名)）；收尾时并入中立结论表。
    trait_default_effect_rows: HashMap<(String, String), EffectRow>,
    /// 最终身份感知的方法效果行，供边界检查与结论行走复用。
    effect_impl_methods: Vec<crate::typeck::rules::effects::EffectImplMethod>,
    /// 方法分派结论：(接收者类型键小写, 方法名小写) → 行并集。
    method_dispatch_rows: RefCell<HashMap<(String, String), EffectRow>>,
    /// 程序内名义类型名（识别 `let 绑定 = 构造(...)` 的接收者类型）。
    nominal_names: HashSet<String>,
    /// 效果行接收者解析所需的声明类型事实。
    effect_receiver_tables: EffectReceiverTables,
    /// 当前可调用体里的维度泛型参数（impl/task 的 const 泛型、形状符号名）。
    /// 张量形状表达式里的 `B` / `S` 在 HIR 上是变量表达式，只有这里登记过才能
    /// 翻成 `DimExpr::Symbolic`；同时这些名字在体作用域里按 int 值绑定。
    active_const_params: HashSet<String>,
    /// 梯度跟踪的张量变量（`requires_grad=true` 构造 / `with_grad` / `grad` 输入）。
    grad_tracked_tensors: HashSet<String>,
    /// 零拷贝视图变量（`transpose` / `reshape` / 切片结果）。
    view_aliased_tensors: HashSet<String>,
    /// 被视图/别名引用过的源张量变量（原位写会破坏别名安全）。
    aliased_source_tensors: HashSet<String>,
    /// 命名可调用值的形参规范（名字/默认值/最小元数），供具名实参与默认参数对齐。
    fn_param_specs: HashMap<String, FnParamSpec>,
    /// 活跃函数形参表栈：`(形参名, 被原地修改的下标)`，体推断期间收集。
    active_fn_mut_stack: Vec<(Vec<String>, HashSet<usize>)>,
    /// 函数名 → 被 `.fill_`/`.add_`/`.mul_` 原地修改的形参下标（跨过程资源检查）。
    fn_mutates_tensor_params: HashMap<String, HashSet<usize>>,
    /// `no_grad` 嵌套深度：块内的表达式不产生梯度跟踪张量。
    no_grad_depth: usize,
    /// handler 体里 `__argN` 未绑定的抑制深度（effect 签名缺失时的宽松口径）。
    handler_arg_suppression: usize,
    /// memory_pool 变量 → 静态字节配额（静态资源检查用，旧 HM 同口径）。
    pool_byte_quotas: HashMap<String, usize>,
    /// 延迟求解的数值约束：数值塔要求先让调用点/注解把元变量定下来再判提升，
    /// 否则 `x + 1` 会在第一次调用时把 x 固定成 int，丢失数值塔多态。
    pending_numerics: Vec<SpannedConstraint>,
    /// Foundation #4: 单调递增的 `unpack` 作用域编号（保证嵌套 `unpack` 同名 Skolem 互不冲突）。
    unpack_counter: u32,
    /// Foundation #4: 当前活跃的 `dtype` 见证名（`unpack` 绑定的 `D`）→ 刚性 `TypeVar`。
    active_dtype_witnesses: HashMap<String, Type>,
    /// Foundation #4: 当前活跃的 `device` 见证名（`unpack` 绑定的 `Dev`）→ `DeviceType::Var`。
    active_device_witnesses: HashMap<String, DeviceType>,
    /// Foundation #4: `unpack` 局部维度表面名（如 `S`）→ 唯一 Skolem 符号名（如 `S#u1`）。
    active_dim_aliases: HashMap<String, String>,
    /// Foundation #4: 仅来自外层 `const N: int` 的维度常量集合（不随 `unpack` 污染）。
    outer_const_params: HashSet<String>,
    /// Foundation #4: 活跃 `unpack` 块引入的本地 Skolem 集合栈（防 `return`/`assign`/块值逃逸）。
    active_unpack_skolems: Vec<HashSet<String>>,
    /// Foundation #4: 当前作用域内种属为 `DType` 的刚性类型变量名（来自 `dtype D` 泛型参数或 `unpack` 存在量词），
    /// 允许 `float(x)` / `int(x)` 合法转换任一硬件标量 `DType`。
    active_dtype_vars: HashSet<String>,
    errors: Vec<TypeError>,
}

mod api;
mod diagnostics;
mod env;
mod expr;
mod method_dispatch;
mod pattern;
mod prescan;
mod signature;
mod stmt;
#[cfg(test)]
mod tests;

pub(crate) use crate::typeck::core::branch::*;
pub(crate) use crate::typeck::core::diagnostics::{external_span, externalize_hm_error};
pub(crate) use crate::typeck::core::type_util::*;
pub(crate) use crate::typeck::rules::effects::*;

pub use api::{
    HirInferOutput, infer_module, infer_program, infer_program_with_imported,
    infer_program_with_modules,
};
