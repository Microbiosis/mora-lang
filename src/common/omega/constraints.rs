//! 维度约束集：把维度合一从「解一个方程」升级成「在一组累积约束下判定」。
//!
//! 维度域不变式是 **ℤ≥0**：0 维张量是**合法的空张量**（`std/nn/safetensors` 的
//! `Tensor<u8, [0], cpu>` 就是「零字节载荷」的类型），负数维度则没有意义。
//! （运行期的 `checked_numel` 对部分构造路径还额外要求 > 0，那是运行期的一致性检查，
//! 不是类型层的域。）因此「把某个 meta 绑到某个表达式」只有在**能证明该表达式是合法维度**
//! 时才成立。
//!
//! 早期实现把这条判据做在单个方程上：解依赖**符号量**（泛型参数）时要求它对所有实例化都
//! 可证 >= 0；解只依赖 **meta** 时靠「运行期各维度必然 >= 0 且满足等式」判定安全。
//! 前者会**误拒合法程序** —— 泛型参数的范围常常是被别的约束钉住的（例如 `S == M + 1` 蕴含
//! `S >= 2`），只看当前方程就证不出来。
//!
//! 所以这里把**所有已知的维度等式累积起来**：每条等式进约束集，后续判定在**整个约束集**上做。
//! 这样「范围被别处钉住」的泛型也能证明出来，不会误拒。

use std::collections::BTreeSet;

use crate::common::types::DimExpr;

use super::affine::{AffineExpr, DimAtom};
use super::monomial::{MonoFactor, MonomialProduct};
use super::solver::{OmegaContext, SolveResult};

/// 维度解的合法性三态判定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DimVerdict {
    /// 解可证是合法维度（>= 0）→ 可以绑定。
    Legal,
    /// 等式在「所有维度 >= 0」下无解 → 没有合法维度解 → 应判 `Contradiction`。
    NoLegalSolution,
    /// 求解器判不出来 → 不能证明解合法 → 不能当正解交出去。
    Undecided,
}

/// 累积的维度约束集。
#[derive(Debug, Clone, Default)]
pub(crate) struct DimConstraints {
    /// 累积的线性等式（`lhs == rhs`）。
    equations: Vec<(AffineExpr, AffineExpr)>,
    /// 出现过的原子维度（用于「所有维度 >= 0」的不变式假设）。
    atoms: BTreeSet<DimAtom>,
}

impl DimConstraints {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// 合并另一组约束（替换表合成时用）。
    pub(crate) fn merge(&mut self, other: &DimConstraints) {
        for (lhs, rhs) in &other.equations {
            self.assume_eq(lhs, rhs);
        }
        for atom in &other.atoms {
            self.atoms.insert(atom.clone());
        }
    }

    /// 记录一条线性等式 `lhs == rhs`，并把其中出现的原子维度纳入不变式。
    pub(crate) fn assume_eq(&mut self, lhs: &AffineExpr, rhs: &AffineExpr) {
        for atom in lhs.terms.keys().chain(rhs.terms.keys()) {
            self.atoms.insert(atom.clone());
        }
        self.equations.push((lhs.clone(), rhs.clone()));
    }

    /// 构造一个求解上下文：`skip` 指定的 meta 不假设非负（它正是待判定的那个量）。
    fn context(&self, equations: &[(AffineExpr, AffineExpr)], skip: Option<u32>) -> OmegaContext {
        let mut ctx = OmegaContext::new();
        for atom in &self.atoms {
            if let DimAtom::Meta(id) = atom
                && Some(*id) == skip
            {
                continue;
            }
            ctx.assume_non_negative(atom.clone());
        }
        for (lhs, rhs) in equations {
            ctx.assume_eq(lhs, rhs);
        }
        ctx
    }

    /// 判定「把 meta `bound` 绑到维度表达式 `value`」是否得到一个**合法维度**。
    ///
    /// 等式 `Meta(bound) == value` 会先记进约束集 —— 后续判定要在整组约束上做。
    pub(crate) fn bind_dim(&mut self, bound: u32, value: &DimExpr) -> DimVerdict {
        let bound_expr = AffineExpr::atom(DimAtom::Meta(bound));
        match AffineExpr::from_dim(value) {
            Some(aff) => match aff.sub(&bound_expr) {
                Some(residual) => {
                    self.assume_eq(&residual, &AffineExpr::constant(0));
                    self.legal_dim_binding(&residual, &aff, Some(bound))
                }
                None => DimVerdict::Undecided,
            },
            // 非线性表达式：按单项式（系数与各因子）判定。
            None => {
                let m = MonomialProduct::from_dim(value);
                self.monomial_verdict(&m)
            }
        }
    }

    /// 判定「把 `sol` 绑定给 `bound`」是否得到一个**合法维度**。
    ///
    /// * `residual` 是本条等式的残差（`lhs - rhs`），它已经在约束集里。
    /// * 解**依赖符号量**（泛型参数）时：程序要对**所有实例化**都成立 → 解必须**可证 >= 0**。
    ///   约束集里别的等式（例如 `S == M + 1`）能补上「符号量的范围」，所以这里用**累积约束集**
    ///   而不是单个方程。
    /// * 解**只依赖 meta**时：meta 由实际类型实例化，运行期各维度必然 >= 0 且满足等式 →
    ///   绑定安全；只需「本条等式在所有维度 >= 0 下有解」。
    pub(crate) fn legal_dim_binding(
        &self,
        residual: &AffineExpr,
        sol: &AffineExpr,
        bound: Option<u32>,
    ) -> DimVerdict {
        let symbolic_dependent = sol
            .terms
            .keys()
            .any(|atom| matches!(atom, DimAtom::Symbolic(_)));

        if symbolic_dependent {
            // 泛型参数：解必须对所有合法实例化都可证 >= 0。被绑定的 meta **不**假设非负 ——
            // 它的取值正是待判定的 `sol`，假设它会让判定恒真。
            let ctx = self.context(&self.equations, bound);
            match ctx.check_sat() {
                SolveResult::False => return DimVerdict::NoLegalSolution,
                SolveResult::Unknown => return DimVerdict::Undecided,
                SolveResult::True => {}
            }
            if ctx.entails_le(&AffineExpr::constant(0), sol) == SolveResult::True {
                DimVerdict::Legal
            } else {
                DimVerdict::Undecided
            }
        } else {
            // 只依赖 meta：运行期安全 —— 本条等式在「所有维度 >= 0」下必须有解。
            let local = [(residual.clone(), AffineExpr::constant(0))];
            let ctx = self.context(&local, None);
            match ctx.check_sat() {
                SolveResult::False => DimVerdict::NoLegalSolution,
                SolveResult::Unknown => DimVerdict::Undecided,
                SolveResult::True => DimVerdict::Legal,
            }
        }
    }

    /// 单项式解的正性：系数 >= 0 且**每个因子**都合法 → 乘积合法。
    pub(crate) fn monomial_verdict(&self, m: &MonomialProduct) -> DimVerdict {
        if m.coeff < 0 {
            return DimVerdict::NoLegalSolution;
        }
        for factor in m.factors.keys() {
            let MonoFactor::Affine(aff) = factor else {
                return DimVerdict::Undecided;
            };
            match self.factor_verdict(aff) {
                DimVerdict::Legal => {}
                DimVerdict::NoLegalSolution => return DimVerdict::NoLegalSolution,
                DimVerdict::Undecided => return DimVerdict::Undecided,
            }
        }
        DimVerdict::Legal
    }

    /// 单项式因子的正性：在**累积约束集**上判定。
    fn factor_verdict(&self, aff: &AffineExpr) -> DimVerdict {
        let symbolic_dependent = aff
            .terms
            .keys()
            .any(|atom| matches!(atom, DimAtom::Symbolic(_)));
        let ctx = self.context(&self.equations, None);
        if symbolic_dependent {
            if ctx.entails_le(&AffineExpr::constant(0), aff) == SolveResult::True {
                DimVerdict::Legal
            } else if ctx.entails_le(aff, &AffineExpr::constant(0)) == SolveResult::True {
                DimVerdict::NoLegalSolution
            } else {
                DimVerdict::Undecided
            }
        } else {
            // 只依赖 meta：运行期各维度必然 >= 0 → 因子可证 >= 0（其原子的非负性已在上下文里）。
            if ctx.entails_le(&AffineExpr::constant(0), aff) == SolveResult::True {
                DimVerdict::Legal
            } else {
                DimVerdict::Undecided
            }
        }
    }
}
