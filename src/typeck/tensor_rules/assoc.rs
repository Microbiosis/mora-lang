//! `Tensor::*` 关联函数（构造器与设备查询）的静态结果类型规则。
//!
//! 规则来源是 `src/typeck/hm/infer.rs` 里现有的三条实现：
//!
//! - `infer_tensor_constructor_call`：带命名实参的构造器调用；
//! - `infer_tensor_constructor_positional`：纯位置实参的构造器调用；
//! - `infer_tensor_cat_call` 的列表变量回落分支，以及 `Tensor::devices` /
//!   `Tensor::device_info` 两个独立分支。
//!
//! # 纯函数边界
//!
//! 规则只吃调用点已经解出的实参类型与**可直接读出的字面量**（dtype/device 字符串、
//! 形状列表、整数维、嵌套数值列表）。它不新建推断变量：
//!
//! - 需要新推断维度变量的情形（`Tensor::eye`/`Tensor::arange` 的动态尺寸、
//!   `Tensor::from_utf8` 的字节长度、`Tensor::cat` 的列表字面量主路径）返回
//!   `None`，由 HM 原路径继续判定；
//! - dtype/device 实参不是字面量时按 HM 的既有约定回落：dtype 取构造器默认值，
//!   device 取 `Any`。这不是把 `Any` 当成已知类型，而是复刻 HM 在同一输入下
//!   的结论（HM 对非静态实参同样回落）。
//!
//! 返回约定与 `matmul_type` / `binary_numeric_type` 一致：`Some(ty)` 表示规则
//! 证明结果就是 `ty`；`None` 表示纯规则不接单，调用方落回 HM 路径（HIR 检查器
//! 没有推断变量，按保守值处理）。

use crate::common::types::{DeviceType, DimExpr, ShapeType, Type};
use crate::common::{DType, Device};
use crate::typeck::solver::HMInference;

/// 调用点可直接读出的静态字面量。
#[derive(Debug, Clone, PartialEq)]
pub enum StaticValue {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// 显式位宽整数字面量（`3i32`）：值 + dtype。
    ScalarInt(i64, DType),
    /// 显式位宽浮点字面量（`0.5f16`）：值 + dtype。
    ScalarFloat(f64, DType),
    String(String),
    /// 列表字面量；无法静态读取的元素用 `StaticValue::Dynamic` 占位。
    List(Vec<StaticValue>),
    /// 非字面量元素占位：只出现在列表内部，表示该元素需要推断才能确定。
    Dynamic,
}

impl StaticValue {
    /// 字面量自身的类型（`hm::infer::infer_lit` 的静态子集）。
    fn literal_type(&self) -> Option<Type> {
        Some(match self {
            Self::Int(_) => Type::Int,
            Self::Float(_) => Type::Float,
            Self::Bool(_) => Type::Bool,
            Self::String(_) => Type::String,
            Self::ScalarInt(_, dtype) | Self::ScalarFloat(_, dtype) => Type::Scalar(*dtype),
            Self::Nil => Type::Nil,
            Self::List(_) | Self::Dynamic => return None,
        })
    }

    /// 静态整数值：普通整数与显式位宽整数都算，其余返回 `None`。
    fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(value) | Self::ScalarInt(value, _) => Some(*value),
            _ => None,
        }
    }
}

/// 调用点的一个实参：已解出的类型 + 可选的静态字面量 / 见证溯源。
#[derive(Debug, Clone)]
pub struct CallArg {
    pub ty: Type,
    pub value: Option<StaticValue>,
    /// 当实参是 `unpack` 绑定的 `D` 见证或 `x.dtype()` 调用时携带静态 `DType`。
    pub dtype_override: Option<Type>,
    /// 当实参是 `unpack` 绑定的 `Dev` 见证或 `x.device()` 调用时携带静态 `DeviceType`。
    pub device_override: Option<DeviceType>,
    /// 当形状列表实参包含符号维度（如 `[S, V]` / `[IN, OUT]`）时携带静态维度表。
    pub dims: Option<Vec<DimExpr>>,
}

impl CallArg {
    /// 只有类型、没有静态字面量的实参（变量、调用结果等）。
    pub fn new(ty: Type) -> Self {
        Self {
            ty,
            value: None,
            dtype_override: None,
            device_override: None,
            dims: None,
        }
    }

    /// 带静态字面量的实参。
    pub fn literal(ty: Type, value: StaticValue) -> Self {
        Self {
            ty,
            value: Some(value),
            dtype_override: None,
            device_override: None,
            dims: None,
        }
    }

    pub fn with_dtype_override(mut self, dtype: Type) -> Self {
        self.dtype_override = Some(dtype);
        self
    }

    pub fn with_device_override(mut self, device: DeviceType) -> Self {
        self.device_override = Some(device);
        self
    }

    pub fn with_dims(mut self, dims: Vec<DimExpr>) -> Self {
        self.dims = Some(dims);
        self
    }
}

/// 已登记的 `Tensor::*` 关联函数名（不含 `Tensor::` 前缀）。
pub const ASSOC_NAMES: [&str; 19] = [
    "tensor",
    "from_list",
    "from_bytes",
    "from_utf8",
    "cat",
    "embedding",
    "rope",
    "zeros",
    "ones",
    "zeros_like",
    "ones_like",
    "full_like",
    "randn",
    "rand",
    "full",
    "eye",
    "arange",
    "devices",
    "device_info",
];

/// 该名字是否是已登记的 Tensor 关联函数。
///
/// 未登记的名字仍走调用方原来的「未定义函数」诊断；登记表只说明「这个名字有规则可查」。
pub fn is_known_tensor_assoc(name: &str) -> bool {
    ASSOC_NAMES.contains(&name)
}

/// 关联函数实参的静态拒绝：规则能判定非法时返回违例（诊断文案由规则拥有）。
///
/// 与 [`tensor_assoc_type`] 共用同一份参数归位与 dtype 规则：规则不接单（例如
/// dtype 实参不是字面量）返回 `None`，只有能静态证明非法时才返回 `Some`。
/// 目前覆盖 `randn` / `rand` 的浮点 dtype 守卫；运行时在
/// [`crate::runtime::value::tensor::Tensor::randn`] 同样拒绝非浮点 dtype，静态检查把这类
/// 错误提前到编译期。
pub fn tensor_assoc_violation(
    name: &str,
    positional: &[CallArg],
    named: &[(String, CallArg)],
) -> Option<crate::typeck::tensor_rules::RuleViolation> {
    use crate::typeck::tensor_rules::RuleViolation;
    let slots: Vec<Option<&CallArg>> = if named.is_empty() {
        positional.iter().map(Some).collect()
    } else {
        normalize_args(name, positional, named)?
    };
    if matches!(name, "tensor" | "from_list")
        && let Some(data) = slot(&slots, 0)
        && let Some((shape, _)) = nested_list_shape_dtype(Some(data))
        && let Some(violation) = super::dim::shape_violation(&shape)
    {
        return Some(violation);
    }
    let shape_slot = match name {
        "zeros" | "ones" | "randn" | "rand" | "full" => Some(0),
        "from_bytes" => Some(1),
        _ => None,
    };
    if let Some(index) = shape_slot
        && let Some(violation) = static_shape_violation(slot(&slots, index))
    {
        return Some(violation);
    }
    match name {
        "eye" => {
            let dimensions = if named.is_empty() {
                positional.iter().take(2).map(Some).collect::<Vec<_>>()
            } else {
                vec![slot(&slots, 0), slot(&slots, 1)]
            };
            for dimension in dimensions.into_iter().flatten() {
                if let Some(value) = dimension.value.as_ref()
                    && let Some(violation) = super::dim::static_value_dimension_violation(value)
                {
                    return Some(violation);
                }
            }
        }
        "arange" => {
            let length = if named.is_empty() {
                arange_length(positional)
            } else {
                arange_length_from_slots(&slots)
            };
            if let ArangeLength::Invalid(violation) = length {
                return Some(violation);
            }
        }
        _ => {}
    }
    let dtype = match dtype_arg(slot(&slots, 1)) {
        Ok(Some(dtype)) => dtype,
        // 未给出 dtype（取构造器默认 float）或 dtype 不是字面量：不判定。
        _ => return None,
    };
    let is_float_generator = matches!(name, "randn" | "rand");
    if is_float_generator && dtype.as_dtype().is_some_and(|dtype| !dtype.is_float()) {
        return Some(RuleViolation::RandomDType {
            constructor: name.to_string(),
            dtype: Box::new(dtype),
        });
    }
    None
}

/// `Tensor::<name>(... )` 的结果类型；规则不接单时返回 `None`。
///
/// `positional` 与 `named` 分别是位置实参与命名实参，命名实参按 HM
/// `normalize_tensor_ctor_args` 的参数名顺序归位。
pub fn tensor_assoc_type(
    name: &str,
    positional: &[CallArg],
    named: &[(String, CallArg)],
    hm: &mut HMInference,
) -> Option<Type> {
    match name {
        "devices" => {
            if positional.is_empty() && named.is_empty() {
                Some(list_of(Type::String))
            } else {
                None
            }
        }
        "device_info" => device_info(named),
        // eye/arange 的位置实参有「第二/后续实参是 dtype 还是数值」的形态判定，
        // 与命名实参路径不同，按 HM 的两条实现分别处理。
        "eye" if named.is_empty() => eye_positional(positional, hm),
        "arange" if named.is_empty() => arange_positional(positional, hm),
        "arange" => arange_named(positional, named, hm),
        _ => {
            if !is_known_tensor_assoc(name) {
                return None;
            }
            if named.is_empty() {
                if !positional_arity_ok(name, positional.len()) {
                    return None;
                }
                let slots: Vec<Option<&CallArg>> = positional.iter().map(Some).collect();
                constructor_slots(name, &slots, hm)
            } else {
                let slots = normalize_args(name, positional, named)?;
                constructor_slots(name, &slots, hm)
            }
        }
    }
}

/// `list<T>`。
fn list_of(elem: Type) -> Type {
    Type::List(Box::new(elem))
}

/// 构造一个 `Tensor` 类型。
fn tensor(dtype: Type, shape: ShapeType, device: DeviceType) -> Type {
    Type::Tensor {
        dtype: Box::new(dtype),
        shape,
        device,
    }
}

/// 位置实参路径的合法实参个数（镜像 HM 各位置分支的 arity 检查）。
fn positional_arity_ok(name: &str, len: usize) -> bool {
    match name {
        "tensor" | "from_list" | "zeros" | "ones" | "randn" | "rand" => (1..=4).contains(&len),
        "zeros_like" | "ones_like" => (1..=2).contains(&len),
        "full_like" => (2..=3).contains(&len),
        "full" => (2..=5).contains(&len),
        "from_bytes" => (3..=5).contains(&len),
        "from_utf8" => len == 1,
        "cat" => (1..=2).contains(&len),
        "embedding" => len == 2,
        "rope" => (1..=3).contains(&len),
        _ => false,
    }
}

/// 关联函数的参数名顺序（镜像 HM `normalize_tensor_ctor_args`）。
fn slot_names(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "tensor" | "from_list" => &["data", "dtype", "device", "requires_grad"],
        "zeros" | "ones" | "randn" | "rand" => &["shape", "dtype", "device", "requires_grad"],
        "zeros_like" | "ones_like" => &["like", "requires_grad"],
        "full_like" => &["like", "value", "requires_grad"],
        "full" => &["shape", "value", "dtype", "device", "requires_grad"],
        "eye" => &["n", "m", "dtype", "device", "requires_grad"],
        "arange" => &["start", "stop", "step", "dtype", "device", "requires_grad"],
        "from_bytes" => &["bytes", "shape", "dtype", "device", "requires_grad"],
        "from_utf8" => &["text"],
        "cat" => &["tensors", "axis"],
        "embedding" => &["weight", "indices"],
        "rope" => &["x", "pos_offset", "theta"],
        _ => return None,
    })
}

/// 把位置实参 + 命名实参归位到 HM 的参数槽。
fn normalize_args<'a>(
    name: &str,
    positional: &'a [CallArg],
    named: &'a [(String, CallArg)],
) -> Option<Vec<Option<&'a CallArg>>> {
    let names = slot_names(name)?;
    if positional.len() > names.len() {
        return None;
    }
    let mut slots: Vec<Option<&CallArg>> = vec![None; names.len()];
    for (index, arg) in positional.iter().enumerate() {
        slots[index] = Some(arg);
    }
    for (key, arg) in named {
        let position = names.iter().position(|candidate| candidate == key)?;
        if slots[position].is_some() {
            return None;
        }
        slots[position] = Some(arg);
    }
    Some(slots)
}

/// 取一个参数槽；槽不存在或未给出返回 `None`。
fn slot<'a>(slots: &[Option<&'a CallArg>], index: usize) -> Option<&'a CallArg> {
    slots.get(index).copied().flatten()
}

/// dtype 实参的静态结论：`Ok(None)` 表示未给出/不可静态读取（按 HM 取默认值），
/// `Ok(Some(ty))` 表示字面量给出确切 dtype，`Err(())` 表示字面量非法（HM 会报错）。
fn dtype_arg(arg: Option<&CallArg>) -> Result<Option<Type>, ()> {
    let Some(arg) = arg else {
        return Ok(None);
    };
    if let Some(ref dt) = arg.dtype_override {
        return Ok(Some(dt.clone()));
    }
    match &arg.value {
        Some(StaticValue::Nil) => Ok(None),
        Some(StaticValue::String(name)) => match DType::from_name(name) {
            Some(dtype) => Ok(Some(Type::from_dtype(dtype))),
            None => Err(()),
        },
        _ => Ok(None),
    }
}

/// device 实参的静态结论：`None` 表示字面量非法（HM 会报错）。
///
/// 未给出或显式 `nil` 时是 `cpu`；给出非字面量实参时优先使用见证溯源，
/// 否则通过 `hm` 铸造新的 device 推断变量，让后续约束把它收窄到真实设备。
fn device_arg(arg: Option<&CallArg>, hm: &mut HMInference) -> Option<DeviceType> {
    let Some(arg) = arg else {
        return Some(DeviceType::Concrete(Device::Cpu));
    };
    if let Some(ref dev) = arg.device_override {
        return Some(dev.clone());
    }
    match &arg.value {
        Some(StaticValue::Nil) => Some(DeviceType::Concrete(Device::Cpu)),
        Some(StaticValue::String(name)) => Device::parse(name).ok().map(DeviceType::Concrete),
        _ => Some(DeviceType::Var(hm.fresh_type_var_id())),
    }
}

/// dtype 实参是否是「给出了但无法静态读取」的值（区别于未给出/显式 `nil`）。
///
/// 前者需要铸造新的 dtype 推断元变量，后者才使用构造器的静态默认 dtype。
fn dtype_arg_is_dynamic(arg: Option<&CallArg>) -> bool {
    let Some(arg) = arg else {
        return false;
    };
    if arg.dtype_override.is_some() {
        return false;
    }
    match &arg.value {
        None => true,
        Some(StaticValue::Nil) => false,
        Some(StaticValue::String(_)) => false,
        Some(_) => true,
    }
}

/// 形状实参的静态正整数域校验；符号/动态维度保持开放。
fn static_shape_violation(arg: Option<&CallArg>) -> Option<super::RuleViolation> {
    let arg = arg?;
    if let Some(dims) = &arg.dims {
        return super::dim::shape_violation(&ShapeType::Ranked(dims.clone()));
    }
    let StaticValue::List(items) = arg.value.as_ref()? else {
        return None;
    };
    items
        .iter()
        .find_map(super::dim::static_value_dimension_violation)
}

/// 形状实参：静态正整数列表或符号维度列表 → `Some(dims)`；否则 `None`（调用方回落 `Unranked`）。
fn static_shape(arg: Option<&CallArg>) -> Option<Vec<DimExpr>> {
    let arg = arg?;
    if let Some(ref dims) = arg.dims {
        return super::dim::shape_violation(&ShapeType::Ranked(dims.clone()))
            .is_none()
            .then(|| dims.clone());
    }
    let value = arg.value.as_ref()?;
    let StaticValue::List(items) = value else {
        return None;
    };
    let mut dims = Vec::with_capacity(items.len());
    for item in items {
        let extent = item.as_int()?;
        if extent < 1 {
            return None;
        }
        dims.push(DimExpr::Known(extent as usize));
    }
    Some(dims)
}

/// 形状实参 → `ShapeType`（不可静态读取时是 `Unranked(None)`）。
fn shape_arg(arg: Option<&CallArg>) -> ShapeType {
    match static_shape(arg) {
        Some(dims) => ShapeType::Ranked(dims),
        None => ShapeType::Unranked(None),
    }
}

/// 嵌套数值列表实参的 (形状, 叶子类型)。
///
/// 返回 `None` 表示 HM 在该输入下会报错（非矩形、叶子类型不一致）。
/// 列表里出现非字面量元素时，HM 回落成「形状未知」，这里同样返回
/// `(Unranked(None), None)`。
fn nested_list_shape_dtype(arg: Option<&CallArg>) -> Option<(ShapeType, Option<Type>)> {
    let Some(arg) = arg else {
        return Some((ShapeType::Unranked(None), None));
    };
    let Some(value) = arg.value.as_ref() else {
        return Some((ShapeType::Unranked(None), None));
    };
    let mut shape: Vec<usize> = Vec::new();
    let mut leaf: Option<Type> = None;
    let mut dynamic = false;
    if !walk_nested(value, 0, &mut shape, &mut leaf, &mut dynamic) {
        return None;
    }
    if dynamic {
        return Some((ShapeType::Unranked(None), None));
    }
    Some((
        ShapeType::Ranked(shape.into_iter().map(DimExpr::Known).collect()),
        leaf,
    ))
}

/// 递归收集嵌套列表的形状与叶子类型；返回 `false` 表示输入非法。
fn walk_nested(
    value: &StaticValue,
    depth: usize,
    shape: &mut Vec<usize>,
    leaf: &mut Option<Type>,
    dynamic: &mut bool,
) -> bool {
    match value {
        StaticValue::List(items) => {
            if shape.len() == depth {
                shape.push(items.len());
            } else if shape[depth] != items.len() {
                return false;
            }
            for item in items {
                if !walk_nested(item, depth + 1, shape, leaf, dynamic) {
                    return false;
                }
            }
            true
        }
        StaticValue::Dynamic => {
            *dynamic = true;
            true
        }
        other => {
            let Some(ty) = other.literal_type() else {
                return false;
            };
            match leaf {
                None => *leaf = Some(ty),
                Some(previous) if previous == &ty => {}
                Some(previous) => {
                    // 与 HM 一致：int/float 混合提升为 float，其余组合是错误。
                    if matches!(
                        (previous, &ty),
                        (Type::Int, Type::Float) | (Type::Float, Type::Int)
                    ) {
                        *leaf = Some(Type::Float);
                    } else {
                        return false;
                    }
                }
            }
            true
        }
    }
}

/// 由实参类型推断的构造器默认 dtype（镜像 HM 的 `_ => Type::Float` 回落）。
fn dtype_from_type(ty: &Type) -> Type {
    match ty {
        Type::Int => Type::Int,
        Type::Float => Type::Float,
        Type::Scalar(dtype) => Type::Scalar(*dtype),
        _ => Type::Float,
    }
}

/// 按参数槽计算的构造器结果（位置实参路径与命名实参路径的公共部分）。
fn constructor_slots(name: &str, slots: &[Option<&CallArg>], hm: &mut HMInference) -> Option<Type> {
    let shape_slot = match name {
        "zeros" | "ones" | "randn" | "rand" | "full" => Some(0),
        "from_bytes" => Some(1),
        _ => None,
    };
    if let Some(index) = shape_slot
        && static_shape_violation(slot(slots, index)).is_some()
    {
        return None;
    }
    match name {
        "tensor" | "from_list" => {
            let data = slot(slots, 0)?;
            let (shape, leaf) = nested_list_shape_dtype(Some(data))?;
            if super::dim::shape_violation(&shape).is_some() {
                return None;
            }
            let explicit_arg = slot(slots, 1);
            let explicit = dtype_arg(explicit_arg).ok()?;
            let device = device_arg(slot(slots, 2), hm)?;
            let dtype = match explicit {
                Some(dtype) => dtype,
                None if dtype_arg_is_dynamic(explicit_arg) => hm.fresh_type_var(),
                None => leaf.unwrap_or_else(|| dtype_from_type(&data.ty)),
            };
            Some(tensor(dtype, shape, device))
        }
        "zeros" | "ones" => {
            let shape = shape_arg(slot(slots, 0));
            let dtype_slot = slot(slots, 1);
            let dtype = match dtype_arg(dtype_slot).ok()? {
                Some(dtype) => dtype,
                None if dtype_arg_is_dynamic(dtype_slot) => hm.fresh_type_var(),
                None => Type::Float,
            };
            let device = device_arg(slot(slots, 2), hm)?;
            Some(tensor(dtype, shape, device))
        }
        "zeros_like" | "ones_like" => {
            let like = slot(slots, 0)?;
            match &like.ty {
                Type::Tensor { .. } => Some(like.ty.clone()),
                Type::DynTensor => Some(Type::DynTensor),
                Type::Any | Type::Error | Type::TypeVar(_) => Some(Type::any_tensor()),
                _ => None,
            }
        }
        "full_like" => {
            let like = slot(slots, 0)?;
            let value = slot(slots, 1)?;
            if !matches!(
                value.ty,
                Type::Int
                    | Type::Float
                    | Type::Bool
                    | Type::Scalar(_)
                    | Type::Any
                    | Type::Error
                    | Type::TypeVar(_)
            ) {
                return None;
            }
            match &like.ty {
                Type::Tensor { .. } => Some(like.ty.clone()),
                Type::DynTensor => Some(Type::DynTensor),
                Type::Any | Type::Error | Type::TypeVar(_) => Some(Type::any_tensor()),
                _ => None,
            }
        }
        "randn" | "rand" => {
            let shape = shape_arg(slot(slots, 0));
            let dtype_slot = slot(slots, 1);
            let dtype = match dtype_arg(dtype_slot).ok()? {
                Some(dtype) => dtype,
                None if dtype_arg_is_dynamic(dtype_slot) => hm.fresh_type_var(),
                None => Type::Float,
            };
            // randn/rand 只接受浮点 dtype（HM 在静态 dtype 非浮点时直接报错）。
            if dtype.as_dtype().is_some_and(|dtype| !dtype.is_float()) {
                return None;
            }
            let device = device_arg(slot(slots, 2), hm)?;
            Some(tensor(dtype, shape, device))
        }
        "full" => {
            let shape = shape_arg(slot(slots, 0));
            let value = slot(slots, 1)?;
            let default_dtype = match &value.ty {
                Type::Int => Type::Int,
                Type::Scalar(dtype) => Type::Scalar(*dtype),
                _ => Type::Float,
            };
            let dtype_slot = slot(slots, 2);
            let dtype = match dtype_arg(dtype_slot).ok()? {
                Some(dtype) => dtype,
                None if dtype_arg_is_dynamic(dtype_slot) => hm.fresh_type_var(),
                None => default_dtype,
            };
            let device = device_arg(slot(slots, 3), hm)?;
            Some(tensor(dtype, shape, device))
        }
        "from_bytes" => {
            let buf = slot(slots, 0)?;
            if !matches!(
                buf.ty,
                Type::Bytes | Type::Any | Type::Error | Type::TypeVar(_)
            ) {
                return None;
            }
            let shape = shape_arg(slot(slots, 1));
            // 字节缓冲的 dtype 由调用方保证：非静态实参（或省略）铸造新的 dtype
            // 推断元变量，与其它构造器的 float 默认值不同。
            let dtype = match dtype_arg(slot(slots, 2)).ok()? {
                Some(dtype) => dtype,
                None => hm.fresh_type_var(),
            };
            let device = device_arg(slot(slots, 3), hm)?;
            Some(tensor(dtype, shape, device))
        }
        // from_utf8 的结果形状是「新推断维度变量」（字节长度未知），纯规则不接单。
        "from_utf8" => None,
        "cat" => {
            let tensors = slot(slots, 0)?;
            // 列表字面量走 HM 的逐元素形状合并主路径，纯规则不镜像。
            if matches!(tensors.value, Some(StaticValue::List(_))) {
                return None;
            }
            cat_fallback_type(&tensors.ty)
        }
        _ => None,
    }
}

/// `Tensor::cat` 对非列表字面量实参的回落（镜像 HM `infer_tensor_cat_call` 末段）。
fn cat_fallback_type(list_ty: &Type) -> Option<Type> {
    let elem = match list_ty {
        Type::List(inner) => inner.as_ref(),
        Type::Any | Type::Error | Type::TypeVar(_) => return Some(Type::any_tensor()),
        _ => return None,
    };
    match elem {
        Type::Tensor { dtype, device, .. } => Some(tensor(
            (**dtype).clone(),
            ShapeType::Unranked(None),
            device.clone(),
        )),
        Type::DynTensor => Some(Type::DynTensor),
        _ => None,
    }
}

/// `Tensor::eye` 的位置实参布局：`n`、可选 `m`、dtype 槽位。
fn eye_positional_layout(positional: &[CallArg]) -> Option<(Option<i64>, Option<i64>, usize)> {
    if !(1..=5).contains(&positional.len()) {
        return None;
    }
    let n = positional
        .first()
        .and_then(|arg| arg.value.as_ref())
        .and_then(StaticValue::as_int);
    let (m, offset) = match positional
        .get(1)
        .and_then(|arg| arg.value.as_ref())
        .and_then(StaticValue::as_int)
    {
        Some(m) => (Some(m), 2),
        None => match positional.get(1).map(|arg| &arg.ty) {
            Some(Type::Int | Type::Float | Type::Scalar(_)) => (None, 2),
            _ => (n, 1),
        },
    };
    Some((n, m, offset))
}

/// `Tensor::eye` 的位置实参路径（HM 允许第二个位置实参是 dtype）。
fn eye_positional(positional: &[CallArg], hm: &mut HMInference) -> Option<Type> {
    let (n, m, offset) = eye_positional_layout(positional)?;
    let (Some(n), Some(m)) = (n, m) else {
        // 尺寸是动态的：HM 用新推断维度变量占位，纯规则不接单。
        return None;
    };
    if n < 1 || m < 1 {
        return None;
    }
    let dtype_slot = positional.get(offset);
    let dtype = match dtype_arg(dtype_slot).ok()? {
        Some(dtype) => dtype,
        None if dtype_arg_is_dynamic(dtype_slot) => hm.fresh_type_var(),
        None => Type::Float,
    };
    let device = device_arg(positional.get(offset + 1), hm)?;
    let shape = ShapeType::Ranked(vec![DimExpr::Known(n as usize), DimExpr::Known(m as usize)]);
    Some(tensor(dtype, shape, device))
}

#[derive(Clone, Copy)]
enum StaticNumber {
    Int(i64),
    Float(f64),
}

impl StaticValue {
    fn as_number(&self) -> Option<StaticNumber> {
        match self {
            Self::Int(value) | Self::ScalarInt(value, _) => Some(StaticNumber::Int(*value)),
            Self::Float(value) | Self::ScalarFloat(value, _) => Some(StaticNumber::Float(*value)),
            _ => None,
        }
    }
}

impl StaticNumber {
    fn as_float(self) -> f64 {
        match self {
            Self::Int(value) => value as f64,
            Self::Float(value) => value,
        }
    }

    fn is_non_positive(self) -> bool {
        match self {
            Self::Int(value) => value <= 0,
            Self::Float(value) => value <= 0.0,
        }
    }

    fn starts_empty_range(self, stop: Self) -> bool {
        match (self, stop) {
            (Self::Int(start), Self::Int(stop)) => start >= stop,
            _ => self.as_float() >= stop.as_float(),
        }
    }

    fn violation(self) -> super::RuleViolation {
        let value = match self {
            Self::Int(value) => value,
            Self::Float(value) if value.is_finite() => value.trunc() as i64,
            Self::Float(_) => 0,
        };
        super::RuleViolation::NonPositiveDimension { value }
    }
}

enum ArangeLength {
    Known(usize),
    Open,
    Invalid(super::RuleViolation),
}

fn arange_numeric_count(positional: &[CallArg]) -> usize {
    let mut numeric = 0usize;
    while numeric < positional.len()
        && numeric < 3
        && matches!(
            positional[numeric].ty,
            Type::Int | Type::Float | Type::Scalar(_)
        )
    {
        numeric += 1;
    }
    numeric
}

fn arange_evaluate(
    start: Option<&CallArg>,
    stop: Option<&CallArg>,
    step: Option<&CallArg>,
) -> ArangeLength {
    let step = match step {
        None => Some(StaticNumber::Int(1)),
        Some(arg) => arg.value.as_ref().and_then(StaticValue::as_number),
    };
    if let Some(step) = step
        && step.is_non_positive()
    {
        return ArangeLength::Invalid(step.violation());
    }
    let Some(stop) = stop else {
        return ArangeLength::Open;
    };
    let Some(stop) = stop.value.as_ref().and_then(StaticValue::as_number) else {
        return ArangeLength::Open;
    };
    let start = match start {
        None => StaticNumber::Int(0),
        Some(arg) => {
            let Some(start) = arg.value.as_ref().and_then(StaticValue::as_number) else {
                return ArangeLength::Open;
            };
            start
        }
    };
    if start.starts_empty_range(stop) {
        return ArangeLength::Invalid(super::RuleViolation::NonPositiveDimension { value: 0 });
    }
    let Some(step) = step else {
        return ArangeLength::Open;
    };
    match (start, stop, step) {
        (StaticNumber::Int(start), StaticNumber::Int(stop), StaticNumber::Int(step)) => {
            let difference = i128::from(stop) - i128::from(start);
            let step = i128::from(step);
            let length = (difference + step - 1) / step;
            usize::try_from(length).map_or(ArangeLength::Open, ArangeLength::Known)
        }
        _ => ArangeLength::Open,
    }
}

/// `Tensor::arange` 的位置实参长度（前 1~3 个数值实参决定长度）。
fn arange_length(positional: &[CallArg]) -> ArangeLength {
    let numeric = arange_numeric_count(positional);
    let (start, stop, step) = match numeric {
        1 => (None, positional.first(), None),
        2 => (positional.first(), positional.get(1), None),
        3 => (positional.first(), positional.get(1), positional.get(2)),
        _ => return ArangeLength::Open,
    };
    arange_evaluate(start, stop, step)
}

fn arange_length_from_slots(slots: &[Option<&CallArg>]) -> ArangeLength {
    let (start, stop) = match (slot(slots, 0), slot(slots, 1)) {
        (Some(start), Some(stop)) => (Some(start), Some(stop)),
        (Some(only), None) | (None, Some(only)) => (None, Some(only)),
        (None, None) => return arange_evaluate(None, None, slot(slots, 2)),
    };
    arange_evaluate(start, stop, slot(slots, 2))
}

/// `Tensor::arange` 的位置实参路径（前 1~3 个数值实参决定长度）。
fn arange_positional(positional: &[CallArg], hm: &mut HMInference) -> Option<Type> {
    if !(1..=6).contains(&positional.len()) {
        return None;
    }
    let numeric = arange_numeric_count(positional);
    let ArangeLength::Known(len) = arange_length(positional) else {
        return None;
    };
    let all_int = positional[..numeric]
        .iter()
        .all(|arg| matches!(arg.ty, Type::Int));
    let default_dtype = if all_int { Type::Int } else { Type::Float };
    let dtype_slot = positional.get(numeric);
    let dtype = match dtype_arg(dtype_slot).ok()? {
        Some(dtype) => dtype,
        None if dtype_arg_is_dynamic(dtype_slot) => hm.fresh_type_var(),
        None => default_dtype,
    };
    let device = device_arg(positional.get(numeric + 1), hm)?;
    Some(tensor(
        dtype,
        ShapeType::Ranked(vec![DimExpr::Known(len)]),
        device,
    ))
}

fn arange_named(
    positional: &[CallArg],
    named: &[(String, CallArg)],
    hm: &mut HMInference,
) -> Option<Type> {
    if !(1..=6).contains(&(positional.len() + named.len())) {
        return None;
    }
    let slots = normalize_args("arange", positional, named)?;
    let ArangeLength::Known(len) = arange_length_from_slots(&slots) else {
        return None;
    };
    let all_int = slots[..3]
        .iter()
        .flatten()
        .all(|arg| matches!(arg.ty, Type::Int));
    let default_dtype = if all_int { Type::Int } else { Type::Float };
    let dtype_slot = slot(&slots, 3);
    let dtype = match dtype_arg(dtype_slot).ok()? {
        Some(dtype) => dtype,
        None if dtype_arg_is_dynamic(dtype_slot) => hm.fresh_type_var(),
        None => default_dtype,
    };
    let device = device_arg(slot(&slots, 4), hm)?;
    Some(tensor(
        dtype,
        ShapeType::Ranked(vec![DimExpr::Known(len)]),
        device,
    ))
}

/// `Tensor::device_info(...)`：唯一允许的命名实参是 device，至多一个实参。
fn device_info(named: &[(String, CallArg)]) -> Option<Type> {
    if named.len() > 1 {
        return None;
    }
    for (key, _) in named {
        if key != "device" {
            return None;
        }
    }
    Some(Type::Dict(Box::new(Type::String), Box::new(Type::String)))
}
