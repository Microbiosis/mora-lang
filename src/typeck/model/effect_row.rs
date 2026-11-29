//! EffectRow 的代数操作与包含（subsumption）判定。

use std::fmt;

use crate::common::types::EffectRow;

impl EffectRow {
    /// 累积一个具名 effect 到 row 中（push 到 Cons 链末尾）。
    ///
    /// 已存在同名 label 时返回 false，未追加。
    pub fn extend(&mut self, effect_name: &str) -> bool {
        if self.contains(effect_name) {
            return false;
        }
        *self = match std::mem::take(self) {
            EffectRow::Empty => {
                EffectRow::Cons(effect_name.to_string(), Box::new(EffectRow::Empty))
            }
            EffectRow::Var(_) => {
                EffectRow::Cons(effect_name.to_string(), Box::new(std::mem::take(self)))
            }
            EffectRow::Cons(h, t) => {
                let mut new_tail = *t;
                new_tail.extend(effect_name);
                EffectRow::Cons(h, Box::new(new_tail))
            }
        };
        true
    }

    pub fn contains(&self, label: &str) -> bool {
        match self {
            EffectRow::Empty => false,
            // 多态变量 — 任何 label 都可能落入
            EffectRow::Var(_) => true,
            EffectRow::Cons(h, t) => h == label || t.contains(label),
        }
    }

    /// Cons 链长度（Var 视为 0，Empty 视为 0）。
    pub fn len(&self) -> usize {
        match self {
            EffectRow::Empty | EffectRow::Var(_) => 0,
            EffectRow::Cons(_, t) => 1 + t.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, EffectRow::Empty)
    }

    /// True if this effect row ends in a polymorphic row variable (`..r`).
    pub(crate) fn is_open(&self) -> bool {
        match self {
            EffectRow::Empty => false,
            EffectRow::Var(_) => true,
            EffectRow::Cons(_, t) => t.is_open(),
        }
    }

    /// 迭代所有具名 effect label（不含 Var — Var 是多态占位符）。
    pub fn labels(&self) -> Vec<&str> {
        let mut out = Vec::new();
        Self::collect_labels(self, &mut out);
        out
    }

    /// v0.96: 移除一个具名 effect 标签（handle 吸收语义的纯函数原语）。
    ///
    /// `handle X { body }` 的残差行 = body 行去掉所有 X 出现点。Var 是
    /// 多态占位符，保持不变（未知行交由约束推迟消解）。
    pub fn remove(&self, label: &str) -> EffectRow {
        match self {
            EffectRow::Empty | EffectRow::Var(_) => self.clone(),
            EffectRow::Cons(h, t) => {
                if h == label {
                    t.remove(label)
                } else {
                    EffectRow::Cons(h.clone(), Box::new(t.remove(label)))
                }
            }
        }
    }

    fn collect_labels<'a>(row: &'a EffectRow, out: &mut Vec<&'a str>) {
        match row {
            EffectRow::Empty | EffectRow::Var(_) => {}
            EffectRow::Cons(h, t) => {
                out.push(h.as_str());
                Self::collect_labels(t, out);
            }
        }
    }
}

impl fmt::Display for EffectRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EffectRow::Empty => write!(f, "pure"),
            EffectRow::Var(s) => write!(f, "{}", s),
            EffectRow::Cons(h, t) => match t.as_ref() {
                EffectRow::Empty => write!(f, "{}", h),
                _ => write!(f, "{}, {}", h, t),
            },
        }
    }
}

fn effect_row_tail(row: &EffectRow) -> Option<&str> {
    let mut cur = row;
    loop {
        match cur {
            EffectRow::Empty => return None,
            EffectRow::Var(v) => return Some(v.as_str()),
            EffectRow::Cons(_, rest) => cur = rest,
        }
    }
}

/// True iff every effect possibly performed by `sub` is permitted by `sup`.
pub fn effect_row_subsumes(sub: &EffectRow, sup: &EffectRow) -> bool {
    let sup_tail = effect_row_tail(sup);
    if let Some(sub_var) = effect_row_tail(sub)
        && sup_tail != Some(sub_var)
    {
        return false;
    }
    let sup_labels = sup.labels();
    sub.labels()
        .iter()
        .all(|lbl| sup_labels.contains(lbl) || sup_tail.is_some())
}

#[cfg(test)]
mod tests {
    use crate::common::types::EffectRow;

    #[test]
    fn remove_absorbs_all_occurrences() {
        let row = EffectRow::Cons(
            "Ai".into(),
            Box::new(EffectRow::Cons(
                "Log".into(),
                Box::new(EffectRow::Cons("Ai".into(), Box::new(EffectRow::Empty))),
            )),
        );
        let residual = row.remove("Ai");
        assert_eq!(residual.labels(), vec!["Log"]);
    }

    #[test]
    fn remove_keeps_var_and_other_labels() {
        let var_row = EffectRow::Var("rho".into());
        assert!(matches!(var_row.remove("Ai"), EffectRow::Var(_)));
        let row = EffectRow::Cons("Log".into(), Box::new(EffectRow::Empty));
        assert_eq!(row.remove("Ai").labels(), vec!["Log"]);
        assert_eq!(EffectRow::Empty.remove("Ai"), EffectRow::Empty);
    }

    #[test]
    fn extend_into_empty() {
        let mut r = EffectRow::default();
        assert!(r.extend("Ai"));
        assert_eq!(r, EffectRow::Cons("Ai".into(), Box::new(EffectRow::Empty)));
    }

    #[test]
    fn extend_idempotent() {
        let mut r = EffectRow::default();
        assert!(r.extend("Ai"));
        assert!(!r.extend("Ai"), "second extend should return false");
        assert_eq!(r, EffectRow::Cons("Ai".into(), Box::new(EffectRow::Empty)));
    }

    #[test]
    fn extend_accumulates_multiple() {
        let mut r = EffectRow::default();
        r.extend("Ai");
        r.extend("Fs");
        assert_eq!(r.len(), 2);
        assert!(r.contains("Ai"));
        assert!(r.contains("Fs"));
        assert!(!r.contains("Mem"));
    }

    #[test]
    fn var_contains_anything() {
        let r = EffectRow::Var("e".into());
        assert!(r.contains("Ai"));
        assert!(r.contains("Fs"));
        assert_eq!(r.len(), 0, "Var 是多态占位符，不计入具名长度");
    }

    #[test]
    fn empty_contains_nothing() {
        let r = EffectRow::default();
        assert!(!r.contains("Ai"));
        assert!(r.is_empty());
        assert_eq!(r.len(), 0);
    }

    #[test]
    fn display_formatting() {
        assert_eq!(EffectRow::Empty.to_string(), "pure");
        let mut r = EffectRow::default();
        r.extend("Ai");
        assert_eq!(r.to_string(), "Ai");
        r.extend("Fs");
        assert_eq!(r.to_string(), "Ai, Fs");
    }

    #[test]
    fn labels_iterator() {
        let mut r = EffectRow::default();
        r.extend("Ai");
        r.extend("Fs");
        r.extend("Mem");
        assert_eq!(r.labels(), vec!["Ai", "Fs", "Mem"]);
    }
}
