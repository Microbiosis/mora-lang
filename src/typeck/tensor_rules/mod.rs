//! Tensor 类型规则：形状/dtype/device 代数的唯一事实源。
//!
//! 规则有两种入口，共用同一份实现：
//!
//! - **静态入口**：[`matmul_type`] / [`binary_numeric_type`] / [`tensor_assoc_type`]，
//!   给没有推断元变量的 HIR 检查使用，返回 `Option<Type>`。规则需要求解器写回
//!   替换表时返回 `None`；
//! - **约束入口**：[`tensor_binary_rule`] / [`tensor_matmul_rule`]，给 HM 推断使用，
//!   返回 [`RuleOutcome`]。运算成立时，结果类型模板与待求解约束一起交给
//!   `hm::infer`；求解器只负责把约束应用到替换表，不再判断形状/广播/缩并/dtype/
//!   device 的任何代数关系。
//!
//! 这里集中实现：
//!
//! - 逐元素二元运算的 dtype 一致、device 一致、shape 广播；
//! - `@` 的 dtype/device 一致、缩并内维一致、1D/2D/批量 ≥2D 的秩组合与批量广播；
//! - 列表形式 `list<number>` / `list<list<number>>` 矩阵乘的操作数形态；
//! - `Tensor::*` 关联函数的静态结果类型（[assoc]）；
//! - 上述规则的全部分支判定与诊断文案。
//!
//! 约束表达见 [rule]：dtype/device/维度/shape 秩变量的相等都编码为一条 `TypeEq`
//! 约束，为通过现有合一器传递，device/维度/shape 的载体是一个除被测分量外其余分量
//! 均为通配的 `Tensor` 类型；载体由规则构造，求解器不感知其内容。

mod assoc;
mod container;
mod dim;
mod einsum;
mod elementwise;
mod matmul;
mod method;
mod rule;
mod shared;

use crate::common::BinaryOp;
use crate::common::types::Type;

pub use assoc::{CallArg, StaticValue, tensor_assoc_violation};
pub(crate) use container::list_binary_broadcast;
pub use container::{promote_list_elem, promote_numeric};
pub(crate) use dim::shape_violation;
pub use einsum::infer_einsum;
pub use method::{
    MethodArg, MethodOutcome, SliceAxisRule, tensor_cat_rule, tensor_embedding_rule,
    tensor_method_rule, tensor_rope_rule, tensor_slice_rule, to_list_type,
};
pub use rule::{ArithmeticContext, RuleConstraint, RuleOutcome, RuleViolation, TensorRule};
pub use rule::{
    bool_dtype_violation, device_equality, device_merge, dtype_equality, dtype_is_bool,
};

/// 矩阵乘 `@` 的静态结果类型；形状/dtype/device 不相容或需要求解时返回 `None`。
///
/// 覆盖两侧都是 [`Type::Tensor`] 的缩并规则（1D 点积、2D 矩阵乘、矩阵/向量混合、
/// 秩 ≥ 2 的批量广播缩并，以及任一侧 shape 为 `Unranked` 的回落），也覆盖两侧都是
/// 列表形式 list 矩阵/向量（`list<list<T>>`、`list<T>`）的规则。
pub fn matmul_type(lhs: &Type, rhs: &Type) -> Option<Type> {
    matmul::matmul_type(lhs, rhs)
}

/// 两侧都是 Tensor 时的 `@` 规则：结果模板 + 待求解约束。
pub fn tensor_matmul_rule(lhs: &Type, rhs: &Type) -> RuleOutcome {
    matmul::tensor_matmul_rule(lhs, rhs)
}

/// 列表形式 list 矩阵/向量操作数的形态：`list<list<T>>` 是 2 阶，`list<T>` 是 1 阶。
///
/// HM 推断的 list 矩阵乘分支与静态规则共用这一份形态判定。
pub fn list_matmul_operand(ty: &Type) -> Option<(usize, Type)> {
    matmul::list_matmul_operand(ty)
}

/// 数值二元运算的静态结果类型；不相容或需要求解时返回 `None`。
///
/// `op` 只接受算术运算（`Add`/`Sub`/`Mul`/`Div`/`Mod`/`Pow`）；比较、
/// 位运算与 `MatMul` 返回 `None`（它们各有自己的规则，不在本函数范围）。
///
/// 覆盖：Tensor 与 Tensor 的逐元素运算（dtype 一致、device 一致、shape 广播）、
/// Tensor 与数值标量的逐元素运算（结果保持 Tensor 的 shape/device）、低位宽标量
/// （`Type::Scalar`）的精确 dtype 匹配、普通 `int`/`float` 的数值提升，以及
/// `Add` 的 `string + string` 拼接。
pub fn binary_numeric_type(op: BinaryOp, lhs: &Type, rhs: &Type) -> Option<Type> {
    elementwise::binary_numeric_type(op, lhs, rhs)
}

/// 至少一侧是 Tensor 时的逐元素二元运算规则：结果模板 + 待求解约束。
pub fn tensor_binary_rule(lhs: &Type, rhs: &Type) -> RuleOutcome {
    elementwise::tensor_binary_rule(lhs, rhs)
}

/// `Tensor::<name>(...)` 关联函数调用的静态结果类型；规则不接单时返回 `None`。
///
/// `positional` / `named` 是调用点的位置实参与命名实参。规则只吃已解出的类型与
/// 可直接读出的字面量；运行时才确定的 dtype/device 实参通过 `hm` 铸造新的推断
/// 元变量（`TypeVarId::Meta` / `DeviceType::Var`），需要新推断维度变量的构造器
/// （动态尺寸的 `eye`/`arange`、`from_utf8`、`cat` 的列表字面量主路径）返回 `None`。
pub fn tensor_assoc_type(
    name: &str,
    positional: &[CallArg],
    named: &[(String, CallArg)],
    hm: &mut crate::typeck::solver::HMInference,
) -> Option<Type> {
    assoc::tensor_assoc_type(name, positional, named, hm)
}

/// 该名字是否是已登记的 `Tensor::*` 关联函数（不含 `Tensor::` 前缀）。
///
/// 调用方据此区分「有规则可查但规则不接单」与「根本没有这个名字的方法」：
/// 后者仍应报「未定义函数」。
pub fn is_known_tensor_assoc(name: &str) -> bool {
    assoc::is_known_tensor_assoc(name)
}

#[cfg(test)]
mod tests;
