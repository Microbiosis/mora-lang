//! P6-3: Zero-dependency Presburger Linear Arithmetic & Monomial Volume Solver (`omega`-lite).
//!
//! 提供对 Mora 静态张量形状（`DimExpr`）的可判定编译期推理：仿射规范形、交换单项式积、
//! 线性维度守卫、`fin<N>` 有界索引，以及 GPU `kernel` 共享内存边界。
//!
//! 1. **Canonical Affine Normal Form（[`affine::AffineExpr`]）**：把线性组合
//!    `c_0 + sum(c_i v_i)` 规范化，处理交换律、结合律、抵消（`(S + P) - P == S`）、
//!    同项合并（`D + D == 2 * D`）、常数分配（`2 * (A + B) == 2 * A + 2 * B`）与
//!    精确常数除法（`(2 * D + 4) / 2 == D + 2`）。
//! 2. **Commutative Monomial Product Normal Form（[`monomial::MonomialProduct`]）**：
//!    规范化乘积形状/体积表达式，证明静态 `reshape` 体积守恒（`[B, S, H * DH] ==
//!    [B, S, H, DH]`），并拒绝可证不等（`[B, S, 4 * D] != [B, S, 3 * D]`）。
//! 3. **Decidable Integer Linear Solver（[`solver::OmegaContext`]）**：Pugh Omega Test
//!    lite，零外部依赖：
//!    - 整数高斯消元 + Pugh 单模模替换消等式（含 GCD 不可满足性判定，
//!      例如 `2 * X == 3` 在 Z 上 UNSAT）；
//!    - 精确整除下降（`d | expr` ⟺ ∃q ∈ Z: `expr - d q = 0`）——**只在测试内可达**
//!      （`assume_divides` / `entails_divides` 收在 `solver.rs` 的 `#[cfg(test)] impl` 块里：
//!      语言层还没有「维度整除契约」的表达方式，类型层无从把整除约束喂进来，这套能力因此
//!      没有生产消费者）；
//!    - GCD 归一的不等式 + 整数上取整收紧 + 反向平行对检测；
//!    - 精确 Fourier-Motzkin 投影，带 Real / Dark / 有界 Gray 影（fuel 耗尽则
//!      fail-closed 返回 `SolveResult::Unknown`）。
//!
//! **按职责拆分**（原单文件 1848 行）：
//!
//! - [`affine`]：仿射规范形 `AffineExpr` 与整数辅助；
//! - [`constraints`]：累积的维度约束集（维度合一在整组约束上判定，避免误拒合法泛型程序）；
//! - [`monomial`]：交换单项式积 `MonomialProduct` 与 `reshape` 体积守恒；
//! - [`dims`]：维度等价 `dims_equiv` 与线性/单项式维度合一；
//! - [`solver`]：可判定整数线性求解器 `OmegaContext`（Pugh Omega Test lite，零外部依赖）。
//!
//! 本文件是**门面**：所有既有路径 `crate::common::omega::X` 保持不变。
//!
//! ## 已知缺口
//!
//! - **维度整除契约还没有语言层的表达方式**：官方库存在整除型前提（如 `std/nn/layers` 的
//!   `n_heads / n_kv_heads`（GQA 要求整除）与 `d_model / n_heads`）。这些值是**运行期整数**，
//   编译期不可判定 → 已改为库侧**运行期前置检查**（`expand_kv_heads` / `gqa_init` 显式拒绝
//!   非整除，不再让除法静默取整）。但**类型层**的维度整除契约（「这个维度必须是那个维度的
//!   整数倍」）仍然无处表达：本模块备有整除下降能力，却因没有消费方而只能留在 `#[cfg(test)]`。
//!   要让这类前提在编译期被检查，需要先有「库级维度契约」的表达方式。
//! - 求解器的**唯一生产消费者**是 `src/common/kernel_bounds.rs` 的 GPU 共享内存边界证明。
//!
//! ## 可靠性
//!
//! `solver::differential` 与 `dims::differential` 用**穷举精确真值**（单变量系统的解集
//! 可解析为区间/单点）做差分回归：`check_sat` / `entails_le` / `dims_equiv` /
//! `check_reshape_volume` 都不得「判真而假」。

pub mod affine;
pub mod constraints;
pub mod dims;
pub mod monomial;
pub mod solver;

pub(crate) use affine::{AffineExpr, DimAtom};
pub(crate) use constraints::{DimConstraints, DimVerdict};
pub(crate) use dims::{DimUnifyOutcome, canonicalize_dim, dims_equiv, unify_dim_linear};
pub use monomial::{VolumeCheck, check_reshape_volume};
pub use solver::positive_dim_context;
pub(crate) use solver::{OmegaContext, SolveResult};

#[cfg(test)]
mod tests {
    use crate::common::types::{DimExpr, DimOp};

    use super::*;

    fn sym(s: &str) -> DimExpr {
        DimExpr::Symbolic(s.to_string())
    }

    fn add(a: DimExpr, b: DimExpr) -> DimExpr {
        DimExpr::BinOp(DimOp::Add, Box::new(a), Box::new(b))
    }

    fn sub(a: DimExpr, b: DimExpr) -> DimExpr {
        DimExpr::BinOp(DimOp::Sub, Box::new(a), Box::new(b))
    }

    fn mul(a: DimExpr, b: DimExpr) -> DimExpr {
        DimExpr::BinOp(DimOp::Mul, Box::new(a), Box::new(b))
    }

    fn div(a: DimExpr, b: DimExpr) -> DimExpr {
        DimExpr::BinOp(DimOp::Div, Box::new(a), Box::new(b))
    }

    #[test]
    fn affine_commutativity_cancellation_distributivity_and_exact_div() {
        assert!(dims_equiv(
            &add(sym("S1"), sym("S2")),
            &add(sym("S2"), sym("S1"))
        ));
        assert!(dims_equiv(
            &sub(add(sym("S1"), sym("S2")), sym("S1")),
            &sym("S2")
        ));
        assert!(dims_equiv(
            &add(sym("D"), sym("D")),
            &mul(DimExpr::Known(2), sym("D"))
        ));
        assert!(dims_equiv(
            &mul(DimExpr::Known(2), add(sym("A"), sym("B"))),
            &add(
                mul(sym("A"), DimExpr::Known(2)),
                mul(sym("B"), DimExpr::Known(2))
            )
        ));
        assert!(dims_equiv(
            &div(
                add(mul(DimExpr::Known(2), sym("D")), DimExpr::Known(4)),
                DimExpr::Known(2)
            ),
            &add(sym("D"), DimExpr::Known(2))
        ));
        assert!(!dims_equiv(
            &add(sym("S"), DimExpr::Known(1)),
            &add(sym("S"), DimExpr::Known(2))
        ));
    }

    #[test]
    fn monomial_volume_conservation_for_reshape() {
        // [B, S, H * DH] == [B, S, H, DH]
        assert_eq!(
            check_reshape_volume(
                &[sym("B"), sym("S"), mul(sym("H"), sym("DH"))],
                &[sym("B"), sym("S"), sym("H"), sym("DH")]
            ),
            VolumeCheck::Equal
        );
        // [B, 2 * S, D] == [B, S, D + D]
        assert_eq!(
            check_reshape_volume(
                &[sym("B"), mul(DimExpr::Known(2), sym("S")), sym("D")],
                &[sym("B"), sym("S"), add(sym("D"), sym("D"))]
            ),
            VolumeCheck::Equal
        );
        // [B, S, 4 * D] != [B, S, 3 * D]
        assert!(matches!(
            check_reshape_volume(
                &[sym("B"), sym("S"), mul(DimExpr::Known(4), sym("D"))],
                &[sym("B"), sym("S"), mul(DimExpr::Known(3), sym("D"))]
            ),
            VolumeCheck::ProvablyUnequal { .. }
        ));
        // [B, S] != [B, S * 2]
        assert!(matches!(
            check_reshape_volume(
                &[sym("B"), sym("S")],
                &[sym("B"), mul(sym("S"), DimExpr::Known(2))]
            ),
            VolumeCheck::ProvablyUnequal { .. }
        ));
        // Unrelated free symbols [B, 4] vs [2, D] stay Unknown
        assert_eq!(
            check_reshape_volume(
                &[sym("B"), DimExpr::Known(4)],
                &[DimExpr::Known(2), sym("D")]
            ),
            VolumeCheck::Unknown
        );
    }

    #[test]
    fn linear_meta_var_unification_and_integer_contradiction() {
        // 2 * _d0 + 4 == 2 * S + 8  ==>  _d0 = S + 2
        let res = unify_dim_linear(
            &add(mul(DimExpr::Known(2), DimExpr::Var(0)), DimExpr::Known(4)),
            &add(mul(DimExpr::Known(2), sym("S")), DimExpr::Known(8)),
            &mut DimConstraints::new(),
        );
        assert_eq!(
            res,
            DimUnifyOutcome::Bind(0, add(sym("S"), DimExpr::Known(2)))
        );

        // _d0 + S1 == S1 + S2  ==>  _d0 = S2
        let res2 = unify_dim_linear(
            &add(DimExpr::Var(7), sym("S1")),
            &add(sym("S1"), sym("S2")),
            &mut DimConstraints::new(),
        );
        assert_eq!(res2, DimUnifyOutcome::Bind(7, sym("S2")));

        // 2 * _d0 == 3  ==>  Contradiction over Z
        let bad = unify_dim_linear(
            &mul(DimExpr::Known(2), DimExpr::Var(0)),
            &DimExpr::Known(3),
            &mut DimConstraints::new(),
        );
        assert!(matches!(bad, DimUnifyOutcome::Contradiction(_)));

        // _d0 + 10 == 4  ==>  Contradiction (-6 < 0)
        let neg = unify_dim_linear(
            &add(DimExpr::Var(0), DimExpr::Known(10)),
            &DimExpr::Known(4),
            &mut DimConstraints::new(),
        );
        assert!(matches!(neg, DimUnifyOutcome::Contradiction(_)));

        // Monomial cancellation: _d0 * H == 4 * H  ==>  _d0 = 4
        let mono = unify_dim_linear(
            &mul(DimExpr::Var(3), sym("H")),
            &mul(DimExpr::Known(4), sym("H")),
            &mut DimConstraints::new(),
        );
        assert_eq!(mono, DimUnifyOutcome::Bind(3, DimExpr::Known(4)));
    }

    #[test]
    fn omega_context_bounds_divisibility_and_gray_shadow() {
        // 1. Bounds proof for GPU shared tile / fin<N>: 0 <= tid < 256 |= 0 <= tid < 256
        let mut ctx = OmegaContext::new();
        ctx.assume_non_negative(DimAtom::Symbolic("tid".into()));
        ctx.assume_lt(&AffineExpr::symbolic("tid"), &AffineExpr::constant(256));
        assert_eq!(
            ctx.entails_in_bounds(&AffineExpr::symbolic("tid"), &AffineExpr::constant(256)),
            SolveResult::True
        );
        assert_eq!(
            ctx.entails_in_bounds(&AffineExpr::symbolic("tid"), &AffineExpr::constant(128)),
            SolveResult::False
        );
        // tid + 1 < 256 is NOT entailed (tid could be 255)
        let tid_p1 = AffineExpr::symbolic("tid")
            .add(&AffineExpr::constant(1))
            .expect("add");
        assert_eq!(
            ctx.entails_in_bounds(&tid_p1, &AffineExpr::constant(256)),
            SolveResult::False
        );

        // 2. Transitive inequality + fin<M> widening to fin<N>: 0 <= i < M, M <= N |= 0 <= i < N
        let mut wctx = OmegaContext::new();
        wctx.assume_non_negative(DimAtom::Symbolic("i".into()));
        wctx.assume_lt(&AffineExpr::symbolic("i"), &AffineExpr::symbolic("M"));
        wctx.assume_le(&AffineExpr::symbolic("M"), &AffineExpr::symbolic("N"));
        assert_eq!(
            wctx.entails_in_bounds(&AffineExpr::symbolic("i"), &AffineExpr::symbolic("N")),
            SolveResult::True
        );

        // 3. Divisibility (GQA H % KV == 0 and constant modulus)
        let mut dctx = OmegaContext::new();
        dctx.assume_positive(DimAtom::Symbolic("KV".into()));
        dctx.assume_eq(
            &AffineExpr::symbolic("H"),
            &AffineExpr::symbolic("KV").scale(4).expect("scale"),
        );
        assert_eq!(
            dctx.entails_divides_expr(&AffineExpr::symbolic("H"), &AffineExpr::symbolic("KV")),
            SolveResult::True
        );
        assert_eq!(
            dctx.entails_divides(4, &AffineExpr::symbolic("H")),
            SolveResult::True
        );
        let h_plus_1 = AffineExpr::symbolic("H")
            .add(&AffineExpr::constant(1))
            .expect("add");
        assert_eq!(dctx.entails_divides(4, &h_plus_1), SolveResult::False);

        // 4. Concrete divisibility refutation: H = 12, KV = 5 => 12 % 5 == 0 is False
        let mut gqa_bad = OmegaContext::new();
        gqa_bad.assume_eq(&AffineExpr::symbolic("H"), &AffineExpr::constant(12));
        gqa_bad.assume_eq(&AffineExpr::symbolic("KV"), &AffineExpr::constant(5));
        assert_eq!(
            gqa_bad.entails_divides_expr(&AffineExpr::symbolic("H"), &AffineExpr::symbolic("KV")),
            SolveResult::False
        );

        // 5. Non-exact Gray Shadow test: 3*y + 1 <= 2*x <= 3*y + 1 with 2 | y is UNSAT over Z
        //    (if y = 2k, 2x = 6k + 1 impossible!), while without 2 | y it is SAT (y = 1, x = 2)!
        let mut gray_sat = OmegaContext::new();
        let two_x = AffineExpr::symbolic("x").scale(2).expect("2x");
        let three_y_p1 = AffineExpr::symbolic("y")
            .scale(3)
            .expect("3y")
            .add(&AffineExpr::constant(1))
            .expect("3y+1");
        gray_sat.assume_le(&three_y_p1, &two_x);
        gray_sat.assume_le(&two_x, &three_y_p1);
        assert_eq!(gray_sat.check_sat(), SolveResult::True);

        let mut gray_unsat = gray_sat.clone();
        gray_unsat.assume_divides(2, &AffineExpr::symbolic("y"));
        assert_eq!(gray_unsat.check_sat(), SolveResult::False);

        // 6. Real-feasible but integer-infeasible triangle:
        //    2x - 2y >= 1, 2x - 2y <= 1 -> tightened by GCD to x - y >= 1 and x - y <= 0 -> UNSAT!
        let mut int_gap = OmegaContext::new();
        let two_xm2y = AffineExpr::symbolic("x")
            .sub(&AffineExpr::symbolic("y"))
            .expect("x-y")
            .scale(2)
            .expect("2(x-y)");
        int_gap.assume_le(&AffineExpr::constant(1), &two_xm2y);
        int_gap.assume_le(&two_xm2y, &AffineExpr::constant(1));
        assert_eq!(int_gap.check_sat(), SolveResult::False);

        // 7. Genuine Gray Shadow case where NO GCD tightening triggers:
        //    2x >= 3y + 1, 2x <= 3y + 2, 3x <= 4y, 3x >= 4y -> x=4, y=3 (2*4=8 not in [10,11]);
        //    simpler: 2x >= 3y + 1, 2x <= 3y + 1 -> tight pair catches it;
        //    use strict non-tight gap: 2x >= 3y + 1, 2x <= 3y + 1 + 0 vs
        //    real-only point (x = 0.5, y = 0.5): 2x + 2y >= 2? No, try:
        //    3x >= 2y + 1, 3x <= 2y + 2, y >= 0, y <= 0 => 1 <= 3x <= 2 => NO integer x!
        let mut real_only = OmegaContext::new();
        let three_x = AffineExpr::symbolic("x").scale(3).expect("3x");
        let two_y = AffineExpr::symbolic("y").scale(2).expect("2y");
        real_only.assume_le(&two_y.add(&AffineExpr::constant(1)).expect("+1"), &three_x);
        real_only.assume_le(&three_x, &two_y.add(&AffineExpr::constant(2)).expect("+2"));
        real_only.assume_le(&AffineExpr::constant(0), &AffineExpr::symbolic("y"));
        real_only.assume_le(&AffineExpr::symbolic("y"), &AffineExpr::constant(0));
        assert_eq!(real_only.check_sat(), SolveResult::False);
    }
}
