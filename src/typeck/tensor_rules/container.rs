//! 旧式容器（`list`）二元运算的广播规则（算术六运算的单一口径）。
//!
//! 这里只有一条规则：一侧或两侧是 `list<T>` 时，`+ - * / % **` 的成立条件与结果元素
//! 类型。两条前端路径共用：
//!
//! - 旧 HM（`typeck::solver::infer::apply_binop_types`）调用它得到结果模板，再由求解器
//!   施加 `Eq` / `Subtype` 约束；
//! - HIR 推断（`typeck::hir_hm`）调用它得到结果模板，再对列表操作数施加子类型约束。
//!
//! 判定口径（与旧 HM 逐字一致）：
//! - `list<T> op number` / `number op list<T>` / `list<A> op list<B>`：元素可数值提升时
//!   结果元素类型按数值提升；
//! - `list<A> + list<B>`（仅 `+`）：元素相容（例如 `list<string> + list<string>`）时
//!   结果元素取左元素类型；
//! - 其余组合不广播，交给调用方的普通数值/字符串分支判定。

use crate::common::BinaryOp;
use crate::common::types::{Type, TypeVarId};

/// 容器广播的判定结果。
///
/// `result` 是结果类型模板 `list<elem>`；`constrain_left` / `constrain_right` 说明哪几侧
/// 是列表、需要由求解器施加 `操作数 <: result` 的子类型约束（后者的 `Subtype` 约束把
/// 列表元素类型与结果元素类型对齐）。
#[derive(Debug, Clone)]
pub(crate) struct ListBroadcast {
    pub(crate) result: Type,
    pub(crate) constrain_left: bool,
    pub(crate) constrain_right: bool,
}

/// 算术运算（`Add`/`Sub`/`Mul`/`Div`/`Mod`/`Pow`）的容器广播判定。
///
/// 返回 `None` 表示两侧都不应按容器广播处理（含两侧都不是 list 的情况）；
/// 非算术运算不适用本规则，调用方不应调用。
pub(crate) fn list_binary_broadcast(op: BinaryOp, lhs: &Type, rhs: &Type) -> Option<ListBroadcast> {
    let elem = match (lhs, rhs) {
        (Type::List(left_elem), right) if is_num_or_open(left_elem) && is_num_or_open(right) => {
            promote_list_elem(left_elem, right)
        }
        (left, Type::List(right_elem)) if is_num_or_open(left) && is_num_or_open(right_elem) => {
            promote_list_elem(left, right_elem)
        }
        (Type::List(a), Type::List(b)) if is_num_or_open(a) && is_num_or_open(b) => {
            promote_list_elem(a, b)
        }
        (Type::List(a), Type::List(b)) if matches!(op, BinaryOp::Add) && a.compatible_with(b) => {
            a.as_ref().clone()
        }
        _ => return None,
    };
    Some(ListBroadcast {
        result: Type::List(Box::new(elem)),
        constrain_left: matches!(lhs, Type::List(_)),
        constrain_right: matches!(rhs, Type::List(_)),
    })
}

/// 数值类型判定：`int` / `float` 以及成员全是数值的 `Union`。
fn is_numeric(ty: &Type) -> bool {
    match ty {
        Type::Int | Type::Float => true,
        Type::Union(members) if !members.is_empty() => members.iter().all(is_numeric),
        _ => false,
    }
}

/// 数值/开放类型：数值，或推断元变量、`any`（它们可能被后续约束收窄为数值）。
fn is_num_or_open(ty: &Type) -> bool {
    is_numeric(ty) || matches!(ty, Type::TypeVar(TypeVarId::Meta(_)) | Type::Any)
}

/// 数值提升：`int op int → int`；任一 `float` → `float`；其余数值组合保留 Union。
pub fn promote_numeric(a: &Type, b: &Type) -> Type {
    match (a, b) {
        (Type::Error, _) | (_, Type::Error) => Type::Error,
        (Type::Int, Type::Int) => Type::Int,
        (Type::Float, x) | (x, Type::Float) if is_numeric(x) => Type::Float,
        (x, y) if is_numeric(x) && is_numeric(y) => Type::Union(vec![Type::Int, Type::Float]),
        _ => Type::Float,
    }
}

/// 列表元素类型的提升/相容规则（列表字面量同质化与广播共用）。
pub fn promote_list_elem(a: &Type, b: &Type) -> Type {
    match (a, b) {
        (Type::Error, _) | (_, Type::Error) => Type::Error,
        (Type::TypeVar(TypeVarId::Meta(_)), other) | (other, Type::TypeVar(TypeVarId::Meta(_))) => {
            other.clone()
        }
        (
            Type::Tensor {
                dtype: d1,
                shape: s1,
                device: dev1,
            },
            Type::Tensor {
                dtype: d2,
                shape: s2,
                device: dev2,
            },
        ) => {
            let dtype = if d1 == d2 { (**d1).clone() } else { Type::Any };
            let shape = if s1 == s2 {
                s1.clone()
            } else {
                crate::common::types::ShapeType::Unranked(None)
            };
            let device = if dev1 == dev2 {
                dev1.clone()
            } else {
                crate::common::types::DeviceType::Any
            };
            Type::Tensor {
                dtype: Box::new(dtype),
                shape,
                device,
            }
        }
        _ if is_numeric(a) && is_numeric(b) => promote_numeric(a, b),
        _ => a.clone(),
    }
}
