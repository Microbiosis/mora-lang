//! v0.110.0: Effect row operations — row-polymorphic HM unification 的子模块。
//!
//! 与 typeck/mod.rs::Type::Arrow 配合使用。
//!
//! 不变量：
//! - `unify_row(a, b, subst)`: 解 row equation；空 = Empty，
//!   Var = row-polymorphic 变量（∀ρ），Cons = 具名 effect 头 + 尾。
//! - `bind_row(name, val)`: 把 row var 绑到具体 row；occur check 避免循环。
//! - `rename_row(row, fresh)`: 重命名 row var（row var 名字与
//!   `Type::TypeVar(TypeVarId)` 彼此独立）。
//! - `apply_row(row, subst)`: 把 substitution 应用到 row —— Var 替换为 bound row。

use std::collections::BTreeSet;

use crate::common::types::EffectRow;
use crate::typeck::solver::error::TypeError;

/// row var 命名器 —— 与 `typeck::Type::TypeVar(TypeVarId)` 命名空间独立，
/// row var 用 String（`rho{N}`，用户可见可读）。
#[derive(Default)]
pub struct FreshVars {
    counter: u32,
}

impl FreshVars {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn row_var(&mut self, _old: &str) -> String {
        let name = format!("rho{}", self.counter);
        self.counter += 1;
        name
    }
}

/// v0.84: row var occur check —— 检查 row var 名是否在 row 中出现。
/// 用于防止循环绑定（如 `v → Cons("Ai", Var(v))`）。
pub fn occurs_in_row(name: &str, row: &EffectRow) -> bool {
    use EffectRow::*;
    match row {
        Empty => false,
        Var(v) => v == name,
        Cons(_h, t) => occurs_in_row(name, t),
    }
}

/// 单步 unify EffectRow。
///
/// 算法骨架（参考 Koka row unification）：
/// - Empty vs Empty → OK
/// - Var(v) vs Var(w) → 同名 OK；都未绑定则单向绑定 v→Var(w)；一方已绑定则递归
/// - Var(v) vs 非-Var → occur check（v 不在对方 row 中）后单向绑定
/// - 非-Var vs Var(v) → 同上（v 不在非-Var 方中）
/// - Empty vs Cons(h, _) → Error: 0 ≠ n
/// - Cons(h, _) vs Empty → 同上
/// - Cons 链按具名标签集合比较；顺序不同但集合相同则成功
/// - 开放行变量绑定为另一侧去除已覆盖标签后的差集
pub fn unify_row(
    a: &EffectRow,
    b: &EffectRow,
    subst: &mut super::unify::Substitution,
) -> Result<(), TypeError> {
    unify_row_at(a, b, subst, None)
}

/// Unify two effect rows while propagating caller `Span` to any `EffectRowMismatch`.
pub fn unify_row_at(
    a: &EffectRow,
    b: &EffectRow,
    subst: &mut super::unify::Substitution,
    span: Option<crate::common::Span>,
) -> Result<(), TypeError> {
    let a = apply_row(a, subst);
    let b = apply_row(b, subst);
    let (left_labels, left_tail) = row_parts(&a);
    let (right_labels, right_tail) = row_parts(&b);

    match (left_tail, right_tail) {
        (None, None) => {
            if left_labels == right_labels {
                Ok(())
            } else {
                Err(TypeError::EffectRowMismatch {
                    expected: format_row_labels(&right_labels),
                    got: format_row_labels(&left_labels),
                    span,
                })
            }
        }
        (Some(variable), None) => {
            if !left_labels.is_subset(&right_labels) {
                return Err(TypeError::EffectRowMismatch {
                    expected: format_row_labels(&right_labels),
                    got: format_row_labels(&left_labels),
                    span,
                });
            }
            if occurs_in_row(&variable, &b) {
                return Err(TypeError::EffectRowMismatch {
                    expected: format!("row var `{variable}`"),
                    got: "self-referential row (occurs check)".to_string(),
                    span,
                });
            }
            let residual: BTreeSet<String> =
                right_labels.difference(&left_labels).cloned().collect();
            subst.bind_row(variable, row_from_labels(residual));
            Ok(())
        }
        (None, Some(variable)) => {
            if !right_labels.is_subset(&left_labels) {
                return Err(TypeError::EffectRowMismatch {
                    expected: format_row_labels(&right_labels),
                    got: format_row_labels(&left_labels),
                    span,
                });
            }
            if occurs_in_row(&variable, &a) {
                return Err(TypeError::EffectRowMismatch {
                    expected: format!("row var `{variable}`"),
                    got: "self-referential row (occurs check)".to_string(),
                    span,
                });
            }
            let residual: BTreeSet<String> =
                left_labels.difference(&right_labels).cloned().collect();
            subst.bind_row(variable, row_from_labels(residual));
            Ok(())
        }
        (Some(left_var), Some(right_var)) if left_var == right_var => {
            if left_labels == right_labels {
                Ok(())
            } else {
                Err(TypeError::EffectRowMismatch {
                    expected: format_row_labels(&right_labels),
                    got: format_row_labels(&left_labels),
                    span,
                })
            }
        }
        (Some(left_var), Some(right_var)) => {
            if left_labels == right_labels {
                subst.bind_row(left_var, EffectRow::Var(right_var));
                return Ok(());
            }
            if left_labels.is_subset(&right_labels) {
                if occurs_in_row(&left_var, &b) {
                    return Err(TypeError::EffectRowMismatch {
                        expected: format!("row var `{left_var}`"),
                        got: "self-referential row (occurs check)".to_string(),
                        span,
                    });
                }
                let residual: BTreeSet<String> =
                    right_labels.difference(&left_labels).cloned().collect();
                subst.bind_row(
                    left_var,
                    row_from_labels_and_tail(residual, EffectRow::Var(right_var)),
                );
                return Ok(());
            }
            if right_labels.is_subset(&left_labels) {
                if occurs_in_row(&right_var, &a) {
                    return Err(TypeError::EffectRowMismatch {
                        expected: format!("row var `{right_var}`"),
                        got: "self-referential row (occurs check)".to_string(),
                        span,
                    });
                }
                let residual: BTreeSet<String> =
                    left_labels.difference(&right_labels).cloned().collect();
                subst.bind_row(
                    right_var,
                    row_from_labels_and_tail(residual, EffectRow::Var(left_var)),
                );
                return Ok(());
            }
            Err(TypeError::EffectRowMismatch {
                expected: format_row_labels(&right_labels),
                got: format_row_labels(&left_labels),
                span,
            })
        }
    }
}

fn row_parts(row: &EffectRow) -> (BTreeSet<String>, Option<String>) {
    match row {
        EffectRow::Empty => (BTreeSet::new(), None),
        EffectRow::Var(variable) => (BTreeSet::new(), Some(variable.clone())),
        EffectRow::Cons(label, tail) => {
            let (mut labels, tail_var) = row_parts(tail);
            labels.insert(label.clone());
            (labels, tail_var)
        }
    }
}

fn row_from_labels(labels: BTreeSet<String>) -> EffectRow {
    row_from_labels_and_tail(labels, EffectRow::Empty)
}

fn row_from_labels_and_tail(labels: BTreeSet<String>, tail: EffectRow) -> EffectRow {
    labels
        .into_iter()
        .fold(tail, |rest, label| EffectRow::Cons(label, Box::new(rest)))
}

fn format_row_labels(labels: &BTreeSet<String>) -> String {
    if labels.is_empty() {
        "pure".to_string()
    } else {
        format!(
            "{{ {} }}",
            labels.iter().cloned().collect::<Vec<_>>().join(", ")
        )
    }
}

/// 把 row var 绑到具体 row（写入 substitution）。
/// v0.84: occur check 在 unify_row 内部完成，本函数只写入映射。
pub fn bind_row(
    subst: &mut super::unify::Substitution,
    name: String,
    row: EffectRow,
) -> Result<(), TypeError> {
    subst.bind_row(name, row);
    Ok(())
}

/// 重命名 row var（fresh 名由 `FreshVars` 给出：`rho{N}` 字符串）。
///
/// row var 用字符串（`EffectRow::Var(String)`），与 `Type::TypeVar(TypeVarId)`
/// 的名字空间彼此独立 —— 类型变量已是 `TypeVarId`（meta / rigid），不再
/// 占用单字符命名空间。
pub fn rename_row(row: &EffectRow, fresh: &mut FreshVars) -> EffectRow {
    use EffectRow::*;
    match row {
        Empty => EffectRow::Empty,
        Var(v) => EffectRow::Var(fresh.row_var(v)),
        Cons(h, t) => {
            let new_t = rename_row(t, fresh);
            EffectRow::Cons(h.clone(), Box::new(new_t))
        }
    }
}

/// Apply substitution: 把 row var 替换为 bound row（递归）。
pub fn apply_row(row: &EffectRow, subst: &super::unify::Substitution) -> EffectRow {
    use EffectRow::*;
    match row {
        Empty => EffectRow::Empty,
        Var(v) => {
            if let Some(bound) = subst.lookup_row(v) {
                apply_row(bound, subst)
            } else {
                EffectRow::Var(v.clone())
            }
        }
        Cons(h, t) => {
            let new_t = apply_row(t, subst);
            EffectRow::Cons(h.clone(), Box::new(new_t))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subst() -> super::super::unify::Substitution {
        super::super::unify::Substitution::new()
    }

    #[test]
    fn unify_empty_empty() {
        let mut s = subst();
        assert!(unify_row(&EffectRow::Empty, &EffectRow::Empty, &mut s).is_ok());
    }

    #[test]
    fn unify_empty_with_cons_fails() {
        let mut s = subst();
        let a = EffectRow::Empty;
        let b = EffectRow::Cons("Ai".into(), Box::new(EffectRow::Empty));
        assert!(unify_row(&a, &b, &mut s).is_err());
    }

    #[test]
    fn unify_var_with_empty_binds() {
        let mut s = subst();
        let a = EffectRow::Var("e".into());
        let b = EffectRow::Empty;
        assert!(unify_row(&a, &b, &mut s).is_ok());
        // lookup the variable to verify binding
        let bound = s.lookup_row("e").unwrap();
        assert!(matches!(bound, EffectRow::Empty));
    }

    #[test]
    fn unify_cons_same_head() {
        let mut s = subst();
        let a = EffectRow::Cons("Ai".into(), Box::new(EffectRow::Empty));
        let b = EffectRow::Cons("Ai".into(), Box::new(EffectRow::Empty));
        assert!(unify_row(&a, &b, &mut s).is_ok());
    }

    #[test]
    fn unify_cons_different_head_fails() {
        let mut s = subst();
        let a = EffectRow::Cons("Ai".into(), Box::new(EffectRow::Empty));
        let b = EffectRow::Cons("Fs".into(), Box::new(EffectRow::Empty));
        assert!(unify_row(&a, &b, &mut s).is_err());
    }

    #[test]
    fn unify_cons_is_order_insensitive() {
        let mut s = subst();
        let a = EffectRow::Cons(
            "io".into(),
            Box::new(EffectRow::Cons("async".into(), Box::new(EffectRow::Empty))),
        );
        let b = EffectRow::Cons(
            "async".into(),
            Box::new(EffectRow::Cons("io".into(), Box::new(EffectRow::Empty))),
        );
        assert!(unify_row(&a, &b, &mut s).is_ok());
    }

    #[test]
    fn unify_open_row_binds_only_the_missing_labels() {
        let mut s = subst();
        let a = EffectRow::Cons("io".into(), Box::new(EffectRow::Var("r".into())));
        let b = EffectRow::Cons(
            "io".into(),
            Box::new(EffectRow::Cons("async".into(), Box::new(EffectRow::Empty))),
        );
        assert!(unify_row(&a, &b, &mut s).is_ok());
        let expected = EffectRow::Cons("async".into(), Box::new(EffectRow::Empty));
        assert_eq!(s.lookup_row("r"), Some(&expected));
    }

    #[test]
    fn unify_open_rows_with_incompatible_fixed_labels_fails() {
        let mut s = subst();
        let a = EffectRow::Cons("io".into(), Box::new(EffectRow::Var("r".into())));
        let b = EffectRow::Cons("async".into(), Box::new(EffectRow::Var("s".into())));
        assert!(
            unify_row(&a, &b, &mut s).is_err(),
            "open tails cannot erase incompatible fixed labels"
        );
    }

    #[test]
    fn unify_open_rows_binds_the_side_with_fewer_fixed_labels() {
        let mut s = subst();
        let a = EffectRow::Cons(
            "io".into(),
            Box::new(EffectRow::Cons(
                "async".into(),
                Box::new(EffectRow::Var("r".into())),
            )),
        );
        let b = EffectRow::Cons("io".into(), Box::new(EffectRow::Var("s".into())));
        assert!(unify_row(&a, &b, &mut s).is_ok());
        let expected = EffectRow::Cons("async".into(), Box::new(EffectRow::Var("r".into())));
        assert_eq!(s.lookup_row("s"), Some(&expected));
    }

    #[test]
    fn unify_open_rows_binds_left_tail_to_residual_and_right_tail() {
        let mut s = subst();
        let a = EffectRow::Cons("io".into(), Box::new(EffectRow::Var("r".into())));
        let b = EffectRow::Cons(
            "io".into(),
            Box::new(EffectRow::Cons(
                "async".into(),
                Box::new(EffectRow::Var("s".into())),
            )),
        );
        assert!(unify_row(&a, &b, &mut s).is_ok());
        let expected = EffectRow::Cons("async".into(), Box::new(EffectRow::Var("s".into())));
        assert_eq!(s.lookup_row("r"), Some(&expected));
    }

    #[test]
    fn rename_row_vars() {
        let mut fresh = FreshVars::new();
        let row = EffectRow::Var("e".into());
        let renamed = rename_row(&row, &mut fresh);
        assert!(matches!(renamed, EffectRow::Var(_)));
        // old name should be different
        if let EffectRow::Var(new_name) = renamed {
            assert_ne!(new_name, "e");
        }
    }

    #[test]
    fn unify_same_var_ok() {
        // v0.84: Var("x") vs Var("x") should succeed (trivial identity)
        let mut s = subst();
        let a = EffectRow::Var("x".into());
        let b = EffectRow::Var("x".into());
        assert!(unify_row(&a, &b, &mut s).is_ok());
    }

    #[test]
    fn unify_two_unbound_vars_binds_one_way() {
        // v0.84: Var("x") vs Var("y") should bind x→Var(y) only (no dual-bind)
        let mut s = subst();
        let a = EffectRow::Var("x".into());
        let b = EffectRow::Var("y".into());
        assert!(unify_row(&a, &b, &mut s).is_ok());
        // x should be bound to Var("y")
        let bound = s.lookup_row("x").unwrap();
        assert!(matches!(bound, EffectRow::Var(v) if v == "y"));
        // y should NOT be bound (no dual-bind)
        assert!(s.lookup_row("y").is_none());
    }

    #[test]
    fn unify_var_with_self_referential_row_fails() {
        // v0.84: Var("x") vs Cons("Ai", Var("x")) must fail (occurs check)
        let mut s = subst();
        let a = EffectRow::Var("x".into());
        let b = EffectRow::Cons("Ai".into(), Box::new(EffectRow::Var("x".into())));
        assert!(unify_row(&a, &b, &mut s).is_err());
    }

    #[test]
    fn unify_var_with_nested_self_referential_row_fails() {
        // v0.84: Var("x") vs Cons("Ai", Cons("Fs", Var("x"))) must fail
        let mut s = subst();
        let a = EffectRow::Var("x".into());
        let b = EffectRow::Cons(
            "Ai".into(),
            Box::new(EffectRow::Cons(
                "Fs".into(),
                Box::new(EffectRow::Var("x".into())),
            )),
        );
        assert!(unify_row(&a, &b, &mut s).is_err());
    }

    #[test]
    fn unify_non_var_with_containing_var_fails() {
        // v0.84: Cons("Ai", Var("x")) vs Var("x") must fail (x in Cons)
        let mut s = subst();
        let a = EffectRow::Cons("Ai".into(), Box::new(EffectRow::Var("x".into())));
        let b = EffectRow::Var("x".into());
        assert!(unify_row(&a, &b, &mut s).is_err());
    }

    #[test]
    fn unify_bound_var_with_empty() {
        // v0.84: Var("x") already bound to Empty, unify with Var("y") should bind y→Empty
        let mut s = subst();
        s.bind_row("x".into(), EffectRow::Empty);
        let a = EffectRow::Var("x".into());
        let b = EffectRow::Var("y".into());
        assert!(unify_row(&a, &b, &mut s).is_ok());
        // x still bound to Empty
        assert!(matches!(s.lookup_row("x").unwrap(), EffectRow::Empty));
        // y should now be bound to Empty (via recursive unification of Empty vs Var(y))
        assert!(matches!(s.lookup_row("y").unwrap(), EffectRow::Empty));
    }

    #[test]
    fn occurs_in_row_basic() {
        assert!(!occurs_in_row("x", &EffectRow::Empty));
        assert!(occurs_in_row("x", &EffectRow::Var("x".into())));
        assert!(!occurs_in_row("y", &EffectRow::Var("x".into())));
        assert!(occurs_in_row(
            "x",
            &EffectRow::Cons("Ai".into(), Box::new(EffectRow::Var("x".into())))
        ));
        assert!(!occurs_in_row(
            "y",
            &EffectRow::Cons("Ai".into(), Box::new(EffectRow::Var("x".into())))
        ));
    }
}
