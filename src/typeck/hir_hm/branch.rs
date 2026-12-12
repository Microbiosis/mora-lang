//! 分支规则单一事实源：`if` 的 nil 收窄、分支类型合并与 `==` / `!=` 判定。
//!
//! 这些规则原本是 `expr/mod.rs` 的私有函数，只有 `hir_hm` 一条前端在用；
//! 双向核心（`crate::typeck::core`）必须与它同口径，否则 `if x != nil { x }`
//! 会在两套规则下得到不同结论。规则因此上移到本模块，两条前端共用同一份实现。

use crate::common::types::Type;
use crate::common::{BinaryOp, Literal};
use crate::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use crate::hir::{HirExpr, HirExprKind, HirStmt, HirStmtKind};

use super::type_util::{is_meta, is_numeric};

/// 去掉联合类型里的 `Nil` 成员。
///
/// `None` 表示该类型不是联合类型、不含 `Nil`，或去掉 `Nil` 后为空 —— 这三种
/// 情况都没有可用的收窄结论。
pub(crate) fn strip_nil_from_union(ty: &Type) -> Option<Type> {
    let Type::Union(members) = ty else {
        return None;
    };
    let remaining: Vec<Type> = members
        .iter()
        .filter(|m| !matches!(m, Type::Nil))
        .cloned()
        .collect();
    if remaining.is_empty() || remaining.len() == members.len() {
        return None;
    }
    if remaining.len() == 1 {
        Some(remaining.into_iter().next().expect("1 member"))
    } else {
        Some(Type::Union(remaining))
    }
}

/// 收集条件里「`x != nil`」形态的变量名（`and` 的两侧都算）。
pub(crate) fn collect_non_nil_vars(expr: &HirExpr, out: &mut Vec<String>) {
    match &expr.kind {
        HirExprKind::Binary {
            left,
            op: BinaryOp::NotEqual,
            right,
        } => {
            if let (HirExprKind::Variable(name), HirExprKind::Literal(Literal::Nil(_)))
            | (HirExprKind::Literal(Literal::Nil(_)), HirExprKind::Variable(name)) =
                (&left.kind, &right.kind)
            {
                out.push(name.clone());
            }
        }
        HirExprKind::And { left, right } => {
            collect_non_nil_vars(left, out);
            collect_non_nil_vars(right, out);
        }
        _ => {}
    }
}

/// 收集条件里「`x == nil`」形态的变量名。
pub(crate) fn collect_eq_nil_vars(expr: &HirExpr, out: &mut Vec<String>) {
    if let HirExprKind::Binary {
        left,
        op: BinaryOp::Equal,
        right,
    } = &expr.kind
        && let (HirExprKind::Variable(name), HirExprKind::Literal(Literal::Nil(_)))
        | (HirExprKind::Literal(Literal::Nil(_)), HirExprKind::Variable(name)) =
            (&left.kind, &right.kind)
    {
        out.push(name.clone());
    }
}

/// 分支体内是否对该变量赋值（赋值则不收窄，避免收窄结论被覆盖）。
pub(crate) fn stmt_assigns_var(root: &HirStmt, var: &str) -> bool {
    let mut stack: Vec<HirChildRef<'_>> = vec![HirChildRef::Stmt(root)];
    let mut expr_children = Vec::new();
    let mut stmt_children = Vec::new();
    while let Some(node) = stack.pop() {
        match node {
            HirChildRef::Stmt(stmt) => {
                if let HirStmtKind::Assign { target, .. } = &stmt.kind
                    && target.root_name() == var
                {
                    return true;
                }
                stmt_children.clear();
                children_of_stmt(stmt, &mut stmt_children);
                stack.append(&mut stmt_children);
            }
            HirChildRef::Expr(expr) => {
                expr_children.clear();
                children_of_expr(expr, &mut expr_children);
                stack.append(&mut expr_children);
            }
        }
    }
    false
}

/// `if` 有 else 分支时的合并判定。
pub(crate) enum BranchJoin {
    /// 数值塔提升（`int` / `float` 混合）后的结论。
    Promote(Type),
    /// `then <: else` 且 `else` 不是 `then` 的子类型：取更宽的 `else`。
    Widen(Type),
    /// 其余情形：约束 `else <: then`，结论为 `then`。
    ConstrainElseToThen,
}

/// 两个分支结论的合并判定（`hir_hm` 与 `core` 共用）。
pub(crate) fn decide_branch_join(then_ty: &Type, else_ty: &Type) -> BranchJoin {
    if matches!(
        (then_ty, else_ty),
        (Type::Int, Type::Float) | (Type::Float, Type::Int)
    ) {
        BranchJoin::Promote(Type::Float)
    } else if !matches!(then_ty, Type::TypeVar(_))
        && !matches!(else_ty, Type::TypeVar(_))
        && !else_ty.subtype_of(then_ty)
        && then_ty.subtype_of(else_ty)
    {
        BranchJoin::Widen(else_ty.clone())
    } else {
        BranchJoin::ConstrainElseToThen
    }
}

/// `if` 没有 else 分支：分支结论与 `nil` 组成联合（不做扁平化 / 去重）。
pub(crate) fn join_branch_with_nil(then_ty: Type) -> Type {
    Type::Union(vec![then_ty, Type::Nil])
}

/// `==` / `!=` 两侧的判定结果。
pub(crate) enum EqualityRule {
    /// 至少一侧是硬件标量：走数值约束。
    Numeric,
    /// 两侧相容但不需要合一（数值对、联合成员判定、`nil` 对开放元变量）。
    Dynamic,
    /// 两侧必须合一。
    Unify,
    /// 两侧不相容。
    Incompatible,
}

/// `==` / `!=` 的权威判定（`hir_hm` 与 `core` 共用）。
pub(crate) fn decide_equality(left: &Type, right: &Type) -> EqualityRule {
    if matches!(left, Type::Scalar(_)) || matches!(right, Type::Scalar(_)) {
        return EqualityRule::Numeric;
    }
    if !equality_operands_compatible(left, right) {
        return EqualityRule::Incompatible;
    }
    if is_numeric(left) && is_numeric(right) {
        return EqualityRule::Dynamic;
    }
    // 与联合成员比较是合法的动态谓词：不需要每个成员都与另一侧合一。
    if matches!(left, Type::Union(_)) || matches!(right, Type::Union(_)) {
        return EqualityRule::Dynamic;
    }
    let left_meta = is_meta(left);
    let right_meta = is_meta(right);
    if (matches!(left, Type::Nil) && right_meta) || (matches!(right, Type::Nil) && left_meta) {
        // `x == nil` 的开放元变量不因比较而收窄成 `nil`。
        return EqualityRule::Dynamic;
    }
    if (is_numeric(left) && right_meta) || (is_numeric(right) && left_meta) {
        return EqualityRule::Numeric;
    }
    EqualityRule::Unify
}

/// 相等比较的相容性判定：联合只要有一个成员相容即可。
fn equality_operands_compatible(left: &Type, right: &Type) -> bool {
    left.compatible_with(right)
        || match (left, right) {
            (Type::Union(members), other) => {
                members.iter().any(|member| member.compatible_with(other))
            }
            (other, Type::Union(members)) => {
                members.iter().any(|member| other.compatible_with(member))
            }
            _ => false,
        }
}
