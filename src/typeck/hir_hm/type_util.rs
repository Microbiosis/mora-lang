//! 类型工具函数：类型替换、箭头签名、维度符号收集、字面量/规则静态值辅助。
//!
//! 本文件集中放 hir_hm 各构造族共用的纯函数：不读写 Inferencer 状态，
//! 只把类型/表达式转换成其他构造族与 tensor_rules 需要的中间形态。

use super::*;

/// list/dict 不同质元素的判定结果（诊断用；index 为元素序号）。
#[derive(Debug, Clone)]
pub(crate) struct ElementMismatch {
    pub(crate) index: usize,
    pub(crate) expected: Type,
    pub(crate) got: Type,
    pub(crate) span: Span,
}

// ─── 类型谓词 ──────────────────────────────────────────────────────

/// 普通 int/float 数值（或全部由它们组成的非空 Union）。
pub(crate) fn is_numeric(ty: &Type) -> bool {
    match ty {
        Type::Int | Type::Float => true,
        Type::Union(members) if !members.is_empty() => members.iter().all(is_numeric),
        _ => false,
    }
}

/// 推断元变量（需要求解器后续定型的类型变量）。
pub(crate) fn is_meta(ty: &Type) -> bool {
    matches!(ty, Type::TypeVar(TypeVarId::Meta(_)))
}

/// 结论不可判定（毒化/未知/动态）：这些类型不参与静态约束与覆盖面判定。
pub(crate) fn is_unknown_like(ty: &Type) -> bool {
    matches!(ty, Type::Unknown | Type::Error)
}

/// 开放操作数：元变量、动态值与未知，可能被后续约束收窄。
pub(crate) fn is_open_operand(ty: &Type) -> bool {
    is_meta(ty) || matches!(ty, Type::Any) || is_unknown_like(ty)
}

/// 规则结果是否可交给下游使用（未知/毒化不可用）。
pub(crate) fn is_rule_result_usable(ty: &Type) -> bool {
    !is_unknown_like(ty)
}

/// 可施加子类型约束的类型：整棵类型里没有 `Unknown` / `Error`。
///
/// 语义边界（强类型收口后的唯一解释）：
/// - `Any` 与 `TypeVar` 是**可约束**的：`Any` 是显式动态逃逸（参与统一），元变量
///   会被后续约束收窄，二者都进子类型检查，不是「跳过检查」的理由；
/// - `Tensor` / `GpuKernel` / 名义类型 / 箭头等都有各自的子类型规则，因此返回 true；
/// - 只有含 `Unknown` / `Error`（推断的内部恢复值）的类型不可约束 —— 这时静默是
///   「无法判定」，不是「放过已知类型」。调用点的判断必须区分这两件事：
///   静态已知类型之间的检查一律执行，静默只允许出现在操作数含 `Unknown`/`Error`
///   时（见 `hir_hm` 各构造族的守卫写法与 ADR strong-typing-policy）。
pub(crate) fn is_covered_type(ty: &Type) -> bool {
    match ty {
        Type::Unknown | Type::Error => false,
        Type::Union(members) => members.iter().all(is_covered_type),
        Type::List(element) => is_covered_type(element),
        Type::Dict(key, value) => is_covered_type(key) && is_covered_type(value),
        Type::Result_(ok, err) => is_covered_type(ok) && is_covered_type(err),
        Type::Tuple(elements) => elements.iter().all(|element| is_covered_type(element)),
        Type::Channel(element) | Type::TaskHandle(element) => is_covered_type(element),
        Type::Cons(head, tail) => is_covered_type(head) && is_covered_type(tail),
        Type::Trait { generics, .. } | Type::Concrete { generics, .. } => {
            generics.iter().all(is_covered_type)
        }
        Type::TraitObject { generics, .. } => generics.iter().all(is_covered_type),
        Type::Arrow(input, output, _) => is_covered_type(input) && is_covered_type(output),
        Type::ForAll(_, inner) => is_covered_type(inner),
        _ => true,
    }
}

/// 浮点标量或浮点 Tensor（自动微分的可微值域）。
pub(crate) fn is_float_scalar_or_tensor(ty: &Type) -> bool {
    match ty {
        Type::Float | Type::Any | Type::Error | Type::TypeVar(_) | Type::DynTensor => true,
        Type::Scalar(dtype) => dtype.is_float(),
        Type::Tensor { dtype, shape, .. } => {
            let dtype_ok = match dtype.as_ref() {
                Type::Float | Type::Any | Type::Error | Type::TypeVar(_) => true,
                Type::Scalar(dtype) => dtype.is_float(),
                _ => false,
            };
            if !dtype_ok {
                return false;
            }
            // grad / value_and_grad 的输出必须是标量：0-D，或各维都静态为 1。
            match shape {
                ShapeType::Unranked(_) => true,
                ShapeType::Ranked(dims) => dims
                    .iter()
                    .all(|dim| !matches!(dim, DimExpr::Known(extent) if *extent != 1)),
            }
        }
        Type::List(element) => is_float_scalar_or_tensor(element),
        Type::Dict(_, value) => is_float_scalar_or_tensor(value),
        Type::Union(members) if !members.is_empty() => {
            members.iter().all(is_float_scalar_or_tensor)
        }
        _ => false,
    }
}

/// 算术二元运算（@ 与比较/位运算不在内）。
pub(crate) fn is_arithmetic_op(op: BinaryOp) -> bool {
    matches!(
        op,
        BinaryOp::Add
            | BinaryOp::Sub
            | BinaryOp::Mul
            | BinaryOp::Div
            | BinaryOp::Mod
            | BinaryOp::Pow
    )
}

/// 数值提升：int op int -> int；任一 float -> float；其余数值组合保留 Union。
pub(crate) fn promote_numeric_rule(left: &Type, right: &Type) -> Type {
    crate::typeck::tensor_rules::promote_numeric(left, right)
}

// ─── 接收者键与方法分派辅助 ──────────────────────────────────────────

/// 能从类型里静态确定的接收者键（方法分派与效果行归属共用这一份口径）。
///
/// 与旧检查器的 canonical_target_name_of 同构：命名类型取名字，内建类型取
/// 小写下划线名，Tensor 取 Tensor（调用方统一小写化）。
pub(crate) fn receiver_target_key(ty: &Type) -> Option<String> {
    match ty {
        Type::Concrete { name, .. } => Some(name.clone()),
        Type::Trait { name, .. } => Some(name.clone()),
        Type::TraitObject { trait_name, .. } => Some(trait_name.clone()),
        Type::Int => Some("int".to_string()),
        Type::Float => Some("float".to_string()),
        Type::Scalar(dtype) => Some(dtype.canonical_type_name().to_string()),
        Type::String => Some("string".to_string()),
        Type::Bytes => Some("bytes".to_string()),
        Type::Char => Some("char".to_string()),
        Type::Bool => Some("bool".to_string()),
        Type::Nil => Some("nil".to_string()),
        Type::List(_) => Some("list".to_string()),
        Type::Dict(_, _) => Some("dict".to_string()),
        Type::Tensor { .. } => Some("Tensor".to_string()),
        Type::DynTensor => Some("DynTensor".to_string()),
        Type::Channel(_) => Some("channel".to_string()),
        Type::TaskHandle(_) => Some("task_handle".to_string()),
        Type::Context => Some("context".to_string()),
        Type::TcpListener => Some("tcp_listener".to_string()),
        Type::TcpStream => Some("tcp_stream".to_string()),
        Type::TlsListener => Some("tls_listener".to_string()),
        Type::TlsStream => Some("tls_stream".to_string()),
        Type::ComputeDag => Some("compute_dag".to_string()),
        Type::KVAllocator => Some("kv_allocator".to_string()),
        Type::MemoryPool => Some("memory_pool".to_string()),
        Type::ProcessGroup => Some("process_group".to_string()),
        Type::TraceProfiler => Some("trace_profiler".to_string()),
        Type::CheckedPath => Some("checked_path".to_string()),
        Type::GpuKernel(_) => Some("gpu_kernel".to_string()),
        Type::Union(members) if !members.is_empty() && members.iter().all(is_numeric) => {
            Some("number".to_string())
        }
        _ => None,
    }
}

/// 目标键匹配：忽略大小写；注册键 number 同时接受 int/float 接收者。
fn target_key_matches(registered: &str, actual: &str) -> bool {
    crate::common::method_dispatch::target_key_matches(registered, actual)
}

/// 接收者类型是否命中已登记的方法目标键。
pub(crate) fn receiver_matches_target_key(receiver: &Type, target_key: &str) -> bool {
    receiver_target_key(receiver).is_some_and(|actual| target_key_matches(target_key, &actual))
}

/// Match an impl receiver header against a concrete receiver.
///
/// Rigid variables in the impl header are wildcards for dispatch selection;
/// concrete generic arguments must match structurally. This keeps distinct
/// instantiations such as `impl Trait for Holder<int>` and
/// `impl Trait for Holder<string>` from collapsing onto the same target key.
pub(crate) fn impl_receiver_matches(registered: &Type, actual: &Type) -> bool {
    match (registered, actual) {
        (Type::Any, _) | (_, Type::Any) => true,
        (Type::TypeVar(_), _) | (_, Type::TypeVar(_)) => true,
        (Type::Union(members), _) => members
            .iter()
            .any(|member| impl_receiver_matches(member, actual)),
        (
            Type::Concrete {
                name: left,
                generics: left_generics,
                ..
            },
            Type::Concrete {
                name: right,
                generics: right_generics,
                ..
            },
        ) => {
            left.eq_ignore_ascii_case(right)
                && left_generics.len() == right_generics.len()
                && left_generics
                    .iter()
                    .zip(right_generics)
                    .all(|(left, right)| impl_receiver_matches(left, right))
        }
        (Type::List(left), Type::List(right))
        | (Type::Channel(left), Type::Channel(right))
        | (Type::TaskHandle(left), Type::TaskHandle(right)) => impl_receiver_matches(left, right),
        (Type::Dict(lk, lv), Type::Dict(rk, rv)) => {
            impl_receiver_matches(lk, rk) && impl_receiver_matches(lv, rv)
        }
        (Type::Result_(lok, le), Type::Result_(rok, re)) => {
            impl_receiver_matches(lok, rok) && impl_receiver_matches(le, re)
        }
        (Type::Tuple(left), Type::Tuple(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| impl_receiver_matches(left, right))
        }
        _ => registered == actual,
    }
}

/// 接收者的泛型实参（impl 方法签名代换用：目标类型参数 ← 这一列）。
pub(crate) fn receiver_type_generics(receiver: &Type) -> Vec<Type> {
    match receiver {
        Type::Concrete { generics, .. }
        | Type::Trait { generics, .. }
        | Type::TraitObject { generics, .. } => generics.clone(),
        Type::List(element) => vec![(**element).clone()],
        Type::Dict(key, value) => vec![(**key).clone(), (**value).clone()],
        Type::Result_(ok, err) => vec![(**ok).clone(), (**err).clone()],
        Type::Channel(element) | Type::TaskHandle(element) => vec![(**element).clone()],
        Type::Tensor { dtype, .. } => vec![(**dtype).clone()],
        _ => Vec::new(),
    }
}

/// 封闭传输类型：TCP/TLS 监听器与流的可调方法集合是封闭的。
pub(crate) fn is_closed_transport_type(ty: &Type) -> bool {
    matches!(
        ty,
        Type::TcpListener | Type::TcpStream | Type::TlsListener | Type::TlsStream
    )
}

/// 封闭传输接收者（含「并集成员全是封闭传输」）上出现未知方法名是静态错误。
pub(crate) fn closed_transport_rejects_method(ty: &Type) -> bool {
    is_closed_transport_type(ty)
        || matches!(ty, Type::Union(members)
            if !members.is_empty() && members.iter().all(is_closed_transport_type))
}

/// 方法集合在类型层已建模、方法名封闭的接收者：未知方法名必须静态报错。
///
/// 白名单按「typeck 有方法规则且方法集封闭的接收者变体」枚举，而不是按
/// 「非 Any/Unknown」黑名单：
/// - 并集含 `Nil` 时视为封闭：`Nil` 没有方法面，调用必须显式收窄，未知方法静态报错；
///   其他并集仍要求每个成员都封闭（含 `Any`/`Unknown`/`TypeVar` 时保持静默）；
/// - `Bool` / `Char` / `Nil` 的方法集为空且运行期明确报「Can only call methods on …」，
///   现有护栏把这一形态钉成运行期错误，故不在本判定范围内（ADR 残余豁免）；
/// - `TraitObject` 走 dyn 运行期分派；`BuiltinModule` / `RandomModule` 的模块方法由
///   模块规则与运行期负责；`GpuKernel` 的未知方法由 `typeck::kernel` 报错；
/// - 数值标量（`int`/`float`/`Scalar`）不在此列：数值塔/DAG 泛型闭包里，
///   `0.25f32` 这类低位宽标量会参与运算并让元变量收窄成 `Scalar`，运行期实参却
///   可能是 Tensor（`tests/g3_g4_g5_g7_*` 的 trace_dag 闭包），静态拒绝 `.relu()`
///   之类 Tensor 方法会误伤合法程序；
/// - `dict<K, V>` 的键类型为显式 `any` 时保留运行期键分派，其余键类型的方法集合封闭。
pub(crate) fn receiver_has_closed_method_set(ty: &Type) -> bool {
    match ty {
        Type::String
        | Type::Bytes
        | Type::List(_)
        | Type::Tuple(_)
        | Type::Result_(_, _)
        | Type::Channel(_)
        | Type::TaskHandle(_)
        | Type::Tensor { .. }
        | Type::DynTensor
        | Type::Concrete { .. }
        | Type::Context
        | Type::CheckedPath
        | Type::ComputeDag
        | Type::KVAllocator
        | Type::MemoryPool
        | Type::ProcessGroup
        | Type::TraceProfiler
        | Type::TcpListener
        | Type::TcpStream
        | Type::TlsListener
        | Type::TlsStream => true,
        Type::Dict(key, _) => crate::typeck::rules::builtins::dict_has_closed_method_set(key),
        Type::Union(members) => {
            !members.is_empty()
                && (members.iter().any(|member| matches!(member, Type::Nil))
                    || members.iter().all(receiver_has_closed_method_set))
        }
        _ => false,
    }
}

// ─── 箭头类型 ──────────────────────────────────────────────────────

/// 柯里化箭头链的层数与末尾是否开放（末位是元变量/动态值）。
pub(crate) fn arrow_chain_info(ty: &Type) -> (usize, bool) {
    if let Type::Arrow(input, _, _) = ty
        && matches!(&**input, Type::Tuple(elements) if elements.is_empty())
    {
        return (0, false);
    }
    let mut current = ty;
    let mut count = 0;
    while let Type::Arrow(_, output, _) = current {
        count += 1;
        current = output;
    }
    let open_tail = matches!(current, Type::TypeVar(_) | Type::Any | Type::Error);
    (count, open_tail)
}

/// 取前 arity 层箭头的形参与剩余返回类型。
///
/// 0 参函数在 Type::curried_arrow 里是 Arrow(Tuple([]), ret)；本函数把空 Tuple
/// 域视为 0 个形参。箭头层数不足或形态不符时返回 None。
pub(crate) fn arrow_signature(ty: &Type, arity: usize) -> Option<(Vec<Type>, Type)> {
    let mut params: Vec<Type> = Vec::with_capacity(arity);
    let mut current = ty.clone();
    for _ in 0..arity {
        let Type::Arrow(input, output, _) = current else {
            return None;
        };
        match &*input {
            Type::Tuple(elements) if elements.is_empty() => {}
            _ => params.push((*input).clone()),
        }
        current = (*output).clone();
    }
    if arity == 0 {
        // 0 参调用只接受 curried_arrow 产出的空 Tuple 域箭头；其余形态不可调用。
        if let Type::Arrow(input, output, _) = &current
            && matches!(&**input, Type::Tuple(elements) if elements.is_empty())
        {
            return Some((Vec::new(), (**output).clone()));
        }
        return None;
    }
    Some((params, current))
}

/// 对函数箭头做方案量化：显式泛型参数 + 不在环境自由变量里的元变量。
pub(crate) fn quantify_fn_scheme(
    arrow: &Type,
    type_params: &[String],
    free_in_env: &[TypeVarId],
) -> Type {
    let mut quantified: Vec<TypeVarId> = type_params
        .iter()
        .map(|param| TypeVarId::Rigid(param.clone()))
        .collect();
    for var in hm_env::collect_type_vars(arrow) {
        if free_in_env.contains(&var) || quantified.contains(&var) {
            continue;
        }
        quantified.push(var);
    }
    if quantified.is_empty() {
        arrow.clone()
    } else {
        Type::ForAll(quantified, Box::new(arrow.clone()))
    }
}

// ─── 类型替换 ──────────────────────────────────────────────────────

/// 按 名字 -> 类型 映射替换刚性泛型参数。
///
/// 未登记的刚性参数（const 泛型参数等）代换成 Unknown：让下游按「未覆盖」处理，
/// 绝不让刚性变量泄漏进统一求解器。
pub(crate) fn substitute_type_params(ty: &Type, mapping: &HashMap<String, Type>) -> Type {
    if mapping.is_empty() {
        return ty.clone();
    }
    match ty {
        Type::TypeVar(TypeVarId::Rigid(name)) => {
            mapping.get(name.as_str()).cloned().unwrap_or(Type::Unknown)
        }
        Type::TypeVar(_) => ty.clone(),
        Type::Trait { name, generics } if generics.is_empty() => mapping
            .get(name.as_str())
            .cloned()
            .unwrap_or_else(|| ty.clone()),
        Type::List(element) => Type::List(Box::new(substitute_type_params(element, mapping))),
        Type::Channel(element) => Type::Channel(Box::new(substitute_type_params(element, mapping))),
        Type::TaskHandle(element) => {
            Type::TaskHandle(Box::new(substitute_type_params(element, mapping)))
        }
        Type::Dict(key, value) => Type::Dict(
            Box::new(substitute_type_params(key, mapping)),
            Box::new(substitute_type_params(value, mapping)),
        ),
        Type::Result_(ok, err) => Type::Result_(
            Box::new(substitute_type_params(ok, mapping)),
            Box::new(substitute_type_params(err, mapping)),
        ),
        Type::Tuple(elements) => Type::Tuple(
            elements
                .iter()
                .map(|element| Box::new(substitute_type_params(element, mapping)))
                .collect(),
        ),
        Type::Cons(head, tail) => Type::Cons(
            Box::new(substitute_type_params(head, mapping)),
            Box::new(substitute_type_params(tail, mapping)),
        ),
        Type::Union(members) => Type::Union(
            members
                .iter()
                .map(|member| substitute_type_params(member, mapping))
                .collect(),
        ),
        Type::Trait { name, generics } => Type::Trait {
            name: name.clone(),
            generics: generics
                .iter()
                .map(|generic| substitute_type_params(generic, mapping))
                .collect(),
        },
        Type::Concrete {
            name,
            generics,
            traits,
        } => Type::Concrete {
            name: name.clone(),
            generics: generics
                .iter()
                .map(|generic| substitute_type_params(generic, mapping))
                .collect(),
            traits: traits
                .iter()
                .map(|trait_ty| substitute_type_params(trait_ty, mapping))
                .collect(),
        },
        Type::TraitObject {
            trait_name,
            generics,
        } => Type::TraitObject {
            trait_name: trait_name.clone(),
            generics: generics
                .iter()
                .map(|generic| substitute_type_params(generic, mapping))
                .collect(),
        },
        Type::Arrow(input, output, row) => Type::Arrow(
            Box::new(substitute_type_params(input, mapping)),
            Box::new(substitute_type_params(output, mapping)),
            row.clone(),
        ),
        Type::ForAll(vars, inner) => {
            let filtered: HashMap<String, Type> = mapping
                .iter()
                .filter(|(name, _)| !vars.contains(&TypeVarId::Rigid((*name).clone())))
                .map(|(name, ty)| (name.clone(), ty.clone()))
                .collect();
            Type::ForAll(
                vars.clone(),
                Box::new(substitute_type_params(inner, &filtered)),
            )
        }
        Type::Tensor {
            dtype,
            shape,
            device,
        } => Type::Tensor {
            dtype: Box::new(substitute_type_params(dtype, mapping)),
            shape: substitute_shape_params(shape, mapping),
            device: substitute_device_params(device, mapping),
        },
        _ => ty.clone(),
    }
}

/// 形状里的刚性维度参数按映射替换（const 泛型 -> 静态维度，元变量 -> 维度变量）。
pub(crate) fn substitute_shape_params(
    shape: &ShapeType,
    mapping: &HashMap<String, Type>,
) -> ShapeType {
    match shape {
        ShapeType::Ranked(dims) => ShapeType::Ranked(
            dims.iter()
                .map(|dim| substitute_dim_params(dim, mapping))
                .collect(),
        ),
        ShapeType::Unranked(Some(TypeVarId::Rigid(name))) => match mapping.get(name.as_str()) {
            Some(Type::TypeVar(var)) => ShapeType::Unranked(Some(var.clone())),
            _ => shape.clone(),
        },
        other => other.clone(),
    }
}

/// 单个维度表达式里的刚性维度参数按映射替换。
pub(crate) fn substitute_dim_params(dim: &DimExpr, mapping: &HashMap<String, Type>) -> DimExpr {
    dim.map_leaves(&mut |leaf| match leaf {
        DimExpr::Symbolic(symbol) => match mapping.get(symbol.as_str()) {
            Some(Type::ConstInt(value)) if *value >= 0 => DimExpr::Known(*value as usize),
            Some(Type::TypeVar(TypeVarId::Meta(id))) => DimExpr::Var(*id),
            Some(Type::TypeVar(TypeVarId::Rigid(name))) => DimExpr::Symbolic(name.clone()),
            _ => leaf.clone(),
        },
        other => other.clone(),
    })
}

/// 设备位置里的刚性设备参数按映射替换。
fn substitute_device_params(device: &DeviceType, mapping: &HashMap<String, Type>) -> DeviceType {
    match device {
        DeviceType::Var(TypeVarId::Rigid(name)) => match mapping.get(name.as_str()) {
            Some(Type::Device(dev)) => DeviceType::Concrete(dev.clone()),
            Some(Type::TypeVar(var)) => DeviceType::Var(var.clone()),
            Some(Type::Any) => DeviceType::Any,
            _ => device.clone(),
        },
        other => other.clone(),
    }
}

// ─── 类型合并（list/dict 同质化与 select 臂合并） ─────────────────────

/// 合并两个元素类型；不可合并时返回 None（调用方按不同质处理）。
pub(crate) fn list_element_join(left: &Type, right: &Type) -> Option<Type> {
    join_element_types(left, right)
}

/// 两个类型的最紧公共类型（list 元素 / dict 值 / select 臂共用）。
pub(crate) fn join_element_types(left: &Type, right: &Type) -> Option<Type> {
    if left == right {
        return Some(left.clone());
    }
    match (left, right) {
        (Type::Error, other) | (other, Type::Error) => Some(other.clone()),
        (Type::Any, other) | (other, Type::Any) => Some(other.clone()),
        (Type::TypeVar(TypeVarId::Meta(_)), other) | (other, Type::TypeVar(TypeVarId::Meta(_))) => {
            Some(other.clone())
        }
        _ if is_numeric(left) && is_numeric(right) => Some(promote_numeric_rule(left, right)),
        // 空 Union 是 any 占位：与任何元素同质，取另一侧。
        (Type::Union(members), other) | (other, Type::Union(members)) if members.is_empty() => {
            Some(other.clone())
        }
        // T 与 T | nil（或其成员）同质化：取 Union 一侧作为容器元素类型。
        (Type::Union(_), other) if other.subtype_of(left) => Some(left.clone()),
        (other, Type::Union(_)) if other.subtype_of(right) => Some(right.clone()),

        (Type::List(left_element), Type::List(right_element)) => Some(Type::List(Box::new(
            join_element_types(left_element, right_element)?,
        ))),
        (Type::Dict(left_key, left_value), Type::Dict(right_key, right_value)) => Some(Type::Dict(
            Box::new(join_element_types(left_key, right_key)?),
            Box::new(join_element_types(left_value, right_value)?),
        )),
        (Type::Result_(left_ok, left_err), Type::Result_(right_ok, right_err)) => {
            Some(Type::Result_(
                Box::new(join_element_types(left_ok, right_ok)?),
                Box::new(join_element_types(left_err, right_err)?),
            ))
        }
        (Type::Channel(left_element), Type::Channel(right_element)) => Some(Type::Channel(
            Box::new(join_element_types(left_element, right_element)?),
        )),
        (Type::TaskHandle(left_element), Type::TaskHandle(right_element)) => Some(
            Type::TaskHandle(Box::new(join_element_types(left_element, right_element)?)),
        ),
        (Type::Tensor { .. }, Type::Tensor { .. }) => {
            Some(crate::typeck::tensor_rules::promote_list_elem(left, right))
        }
        (Type::DynTensor, Type::DynTensor)
        | (Type::DynTensor, Type::Tensor { .. })
        | (Type::Tensor { .. }, Type::DynTensor) => Some(Type::DynTensor),
        _ => None,
    }
}

/// 合并一组 select 臂的结果类型（不可合并时保留先出现的类型：臂类型组合
/// 无法静态合并时，结果类型只用于下游展示，不用于施加新的子类型约束）。
pub(crate) fn merge_arm_types(arm_types: Vec<Type>) -> Type {
    let mut result: Option<Type> = None;
    for arm_ty in arm_types {
        if matches!(arm_ty, Type::Error) {
            continue;
        }
        match result.take() {
            None => result = Some(arm_ty),
            Some(previous) => {
                if matches!(previous, Type::Error) {
                    result = Some(arm_ty);
                } else if matches!(
                    (&previous, &arm_ty),
                    (Type::Int, Type::Float) | (Type::Float, Type::Int)
                ) {
                    result = Some(Type::Float);
                } else if !matches!(previous, Type::TypeVar(_))
                    && !matches!(arm_ty, Type::TypeVar(_))
                    && !arm_ty.subtype_of(&previous)
                    && previous.subtype_of(&arm_ty)
                {
                    result = Some(arm_ty);
                } else if let Some(joined) = join_element_types(&previous, &arm_ty) {
                    result = Some(joined);
                } else {
                    result = Some(previous);
                }
            }
        }
    }
    result.unwrap_or(Type::Nil)
}

// ─── 表达式静态读取辅助 ──────────────────────────────────────────────

/// 字面量自身的类型（与旧检查器 infer_lit 一一对应）。
pub(crate) fn literal_type(literal: &Literal) -> Type {
    match literal {
        Literal::Int(_, _) => Type::Int,
        Literal::TypedInt(_, dtype, _) => Type::from_dtype(*dtype),
        Literal::Float(_, _) => Type::Float,
        Literal::TypedFloat(_, dtype, _) => Type::from_dtype(*dtype),
        Literal::String(_, _) => Type::String,
        Literal::Bytes(_, _) => Type::Bytes,
        Literal::Char(_, _) => Type::Char,
        Literal::Bool(_, _) => Type::Bool,
        Literal::Nil(_) => Type::Nil,
    }
}

/// 语法值判定（ML Value Restriction）：只有纯语法值可 let 泛化。
pub(crate) fn is_generalizable_value(expr: &HirExpr) -> bool {
    match &expr.kind {
        HirExprKind::Literal(_) | HirExprKind::Variable(_) | HirExprKind::Closure { .. } => true,
        HirExprKind::List(items) => items.iter().all(is_generalizable_value),
        HirExprKind::Dict(entries) => entries
            .iter()
            .all(|(_, value)| is_generalizable_value(value)),
        _ => false,
    }
}

/// 从表达式读出静态整数（普通整数、显式位宽整数、一元负号折叠）。
pub(crate) fn static_int_literal(expr: &HirExpr) -> Option<i64> {
    match &expr.kind {
        HirExprKind::Literal(Literal::Int(value, _))
        | HirExprKind::Literal(Literal::TypedInt(value, _, _)) => Some(*value),
        HirExprKind::Call {
            callee: HirCallee::Builtin(HirBuiltinOp::Neg),
            args,
            ..
        } if args.len() == 1 => static_int_literal(&args[0])?.checked_neg(),
        _ => None,
    }
}

/// 常量整数下标（tuple 常量下标取位用；与静态整数字面量同一口径）。
pub(crate) fn constant_int(expr: &HirExpr) -> Option<i64> {
    static_int_literal(expr)
}

/// 从表达式读出静态字符串字面量。
pub(crate) fn static_string_literal(expr: &HirExpr) -> Option<String> {
    match &expr.kind {
        HirExprKind::Literal(Literal::String(text, _)) => Some(text.clone()),
        _ => None,
    }
}

/// 静态形状的元素总数（维度列表字面量逐位相乘；非矩形/负维返回 None）。
pub(crate) fn static_shape_numel(expr: &HirExpr) -> Option<usize> {
    let HirExprKind::List(items) = &expr.kind else {
        return None;
    };
    let mut numel: usize = 1;
    for item in items {
        let dim = static_int_literal(item)?;
        if dim < 0 {
            return None;
        }
        numel = numel.checked_mul(dim as usize)?;
    }
    Some(numel)
}

/// dict 键的展示文本（诊断文案用）。
pub(crate) fn dict_key_text(key: &HirExpr) -> String {
    match &key.kind {
        HirExprKind::Variable(name) => name.clone(),
        HirExprKind::Literal(Literal::String(text, _)) => text.clone(),
        _ => "<key>".to_string(),
    }
}

/// 从表达式读出接收者源变量名（tensor 视图链：transpose/reshape/with_grad/切片）。
pub(crate) fn tensor_view_source_var(expr: &HirExpr) -> Option<String> {
    match &expr.kind {
        HirExprKind::Variable(name) => Some(name.clone()),
        HirExprKind::MethodCall {
            receiver, method, ..
        } => match method.as_str() {
            "transpose" | "reshape" | "with_grad" => tensor_view_source_var(receiver),
            _ => None,
        },
        HirExprKind::TensorSlice { target, .. } => tensor_view_source_var(target),
        HirExprKind::Index { object, .. } => tensor_view_source_var(object),
        _ => None,
    }
}

/// 类型的具体名字（诊断与 impl 注册键用；Tensor 统一为 Tensor）。
pub(crate) fn concrete_type_name(ty: &Type) -> Option<String> {
    receiver_target_key(ty)
}

// ─── 维度/形状符号收集 ──────────────────────────────────────────────

/// 形状里出现的具名维度符号（Tensor<..., [B, 128], ...> 的 B）。
pub(crate) fn collect_shape_symbols(shape: &ShapeType) -> HashSet<String> {
    let mut symbols = HashSet::new();
    if let ShapeType::Ranked(dims) = shape {
        for dim in dims {
            collect_dim_symbols(dim, &mut symbols);
        }
    }
    symbols
}

/// 递归收集类型内部所有形状的具名维度符号。
pub(crate) fn collect_type_dim_symbols(ty: &Type, symbols: &mut HashSet<String>) {
    match ty {
        Type::List(element) | Type::Channel(element) | Type::TaskHandle(element) => {
            collect_type_dim_symbols(element, symbols);
        }
        Type::Dict(key, value) => {
            collect_type_dim_symbols(key, symbols);
            collect_type_dim_symbols(value, symbols);
        }
        Type::Result_(ok, err) => {
            collect_type_dim_symbols(ok, symbols);
            collect_type_dim_symbols(err, symbols);
        }
        Type::Tuple(elements) => {
            for element in elements {
                collect_type_dim_symbols(element, symbols);
            }
        }
        Type::Cons(head, tail) => {
            collect_type_dim_symbols(head, symbols);
            collect_type_dim_symbols(tail, symbols);
        }
        Type::Union(members) => {
            for member in members {
                collect_type_dim_symbols(member, symbols);
            }
        }
        Type::Trait { generics, .. } | Type::Concrete { generics, .. } => {
            for generic in generics {
                collect_type_dim_symbols(generic, symbols);
            }
        }
        Type::TraitObject { generics, .. } => {
            for generic in generics {
                collect_type_dim_symbols(generic, symbols);
            }
        }
        Type::Arrow(input, output, _) => {
            collect_type_dim_symbols(input, symbols);
            collect_type_dim_symbols(output, symbols);
        }
        Type::ForAll(_, inner) => collect_type_dim_symbols(inner, symbols),
        Type::Tensor { dtype, shape, .. } => {
            collect_type_dim_symbols(dtype, symbols);
            symbols.extend(collect_shape_symbols(shape));
        }
        _ => {}
    }
}

/// 单条维度表达式里的具名符号。
pub(crate) fn collect_dim_symbols(dim: &DimExpr, symbols: &mut HashSet<String>) {
    match dim {
        DimExpr::Symbolic(symbol) if symbol != "_" => {
            symbols.insert(symbol.clone());
        }
        DimExpr::BinOp(_, left, right) => {
            collect_dim_symbols(left, symbols);
            collect_dim_symbols(right, symbols);
        }
        _ => {}
    }
}

/// 函数签名里的维度参数名：形参/返回类型形状出现、且声明在 type_params 里的名字。
pub(crate) fn dim_param_names(type_params: &[String], types: &[Type]) -> Vec<String> {
    let mut symbols: HashSet<String> = HashSet::new();
    for ty in types {
        collect_type_dim_symbols(ty, &mut symbols);
    }
    let mut names: Vec<String> = type_params
        .iter()
        .filter(|param| symbols.contains(param.as_str()))
        .cloned()
        .collect();
    names.sort();
    names.dedup();
    names
}

// ─── tensor_rules 静态实参 ──────────────────────────────────────────

fn static_int_binary(op: BinaryOp, left: i64, right: i64) -> Option<i64> {
    match op {
        BinaryOp::Add => left.checked_add(right),
        BinaryOp::Sub => left.checked_sub(right),
        BinaryOp::Mul => left.checked_mul(right),
        BinaryOp::Div => left.checked_div(right),
        _ => None,
    }
}

fn static_float_binary(op: BinaryOp, left: f64, right: f64) -> Option<f64> {
    match op {
        BinaryOp::Add => Some(left + right),
        BinaryOp::Sub => Some(left - right),
        BinaryOp::Mul => Some(left * right),
        BinaryOp::Div => Some(left / right),
        _ => None,
    }
}

fn static_float(value: &StaticValue) -> Option<f64> {
    match value {
        StaticValue::Int(value) | StaticValue::ScalarInt(value, _) => Some(*value as f64),
        StaticValue::Float(value) | StaticValue::ScalarFloat(value, _) => Some(*value),
        _ => None,
    }
}

fn static_binary_value(op: BinaryOp, left: StaticValue, right: StaticValue) -> Option<StaticValue> {
    match (&left, &right) {
        (StaticValue::Int(left), StaticValue::Int(right)) => {
            static_int_binary(op, *left, *right).map(StaticValue::Int)
        }
        (StaticValue::ScalarInt(left, left_dtype), StaticValue::ScalarInt(right, right_dtype))
            if left_dtype == right_dtype =>
        {
            static_int_binary(op, *left, *right)
                .map(|value| StaticValue::ScalarInt(value, *left_dtype))
        }
        (StaticValue::Float(left), StaticValue::Float(right)) => {
            static_float_binary(op, *left, *right).map(StaticValue::Float)
        }
        (
            StaticValue::ScalarFloat(left, left_dtype),
            StaticValue::ScalarFloat(right, right_dtype),
        ) if left_dtype == right_dtype => static_float_binary(op, *left, *right)
            .map(|value| StaticValue::ScalarFloat(value, *left_dtype)),
        _ => static_float_binary(op, static_float(&left)?, static_float(&right)?)
            .map(StaticValue::Float),
    }
}

/// HIR 表达式 -> tensor_rules 的静态值（字面量、一元负号、常量四则运算、列表字面量）。
pub(crate) fn rule_static_value(expr: &HirExpr) -> Option<StaticValue> {
    match &expr.kind {
        HirExprKind::Literal(Literal::Int(value, _)) => Some(StaticValue::Int(*value)),
        HirExprKind::Literal(Literal::Float(value, _)) => Some(StaticValue::Float(*value)),
        HirExprKind::Literal(Literal::TypedInt(value, dtype, _)) => {
            Some(StaticValue::ScalarInt(*value, *dtype))
        }
        HirExprKind::Literal(Literal::TypedFloat(value, dtype, _)) => {
            Some(StaticValue::ScalarFloat(*value, *dtype))
        }
        HirExprKind::Literal(Literal::Bool(value, _)) => Some(StaticValue::Bool(*value)),
        HirExprKind::Literal(Literal::String(text, _)) => Some(StaticValue::String(text.clone())),
        HirExprKind::Literal(Literal::Nil(_)) => Some(StaticValue::Nil),
        HirExprKind::Call {
            callee: HirCallee::Builtin(HirBuiltinOp::Neg),
            args,
            ..
        } if args.len() == 1 => {
            let operand = rule_static_value(&args[0])?;
            match operand {
                StaticValue::Int(value) => Some(StaticValue::Int(value.checked_neg()?)),
                StaticValue::Float(value) => Some(StaticValue::Float(-value)),
                StaticValue::ScalarInt(value, dtype) => {
                    Some(StaticValue::ScalarInt(value.checked_neg()?, dtype))
                }
                StaticValue::ScalarFloat(value, dtype) => {
                    Some(StaticValue::ScalarFloat(-value, dtype))
                }
                _ => None,
            }
        }
        HirExprKind::Binary { left, op, right } => {
            static_binary_value(*op, rule_static_value(left)?, rule_static_value(right)?)
        }
        HirExprKind::List(items) => Some(StaticValue::List(
            items
                .iter()
                .map(|item| rule_static_value(item).unwrap_or(StaticValue::Dynamic))
                .collect(),
        )),
        _ => None,
    }
}

/// 调用点实参：已解出的类型 + 可静态读出的字面量（交给 tensor_rules）。
pub(crate) fn rule_call_arg(expr: &HirExpr, ty: Type) -> tensor_rules::CallArg {
    match rule_static_value(expr) {
        Some(value) => tensor_rules::CallArg::literal(ty, value),
        None => tensor_rules::CallArg::new(ty),
    }
}
