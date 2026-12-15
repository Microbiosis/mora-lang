//! Shared import vocabulary for the checker submodules.
//!
//! Every submodule needs the same HIR, type-model, tensor-rule, and solver-rule
//! names. The prelude is the single spelling of that vocabulary: it re-exports
//! (it never defines), so the single owner of each rule is unchanged and no
//! submodule grows its own copy of a long import header.

pub(super) use std::collections::{HashMap, HashSet};

pub(super) use crate::common::results::{MethodOwner, MethodReturnKey};
pub(super) use crate::common::types::{
    DeviceType, DimExpr, EffectRow, GenericParamKind, ShapeType, Type, TypeHint, TypeVarId,
};
pub(super) use crate::common::{Literal, Span};
pub(super) use crate::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
pub(super) use crate::hir::{
    HirBuiltinOp, HirCallee, HirExpr, HirExprKind, HirMatchArm, HirParam, HirPattern, HirPlace,
    HirSelectArm, HirSpawnTarget, HirStmt, HirStmtKind, HirUnpackBinding, NodeIdRef,
};
pub(super) use crate::typeck::kernel::KernelArgExpectation;
pub(super) use crate::typeck::rules::effects::*;
pub(super) use crate::typeck::rules::tensor as tensor_rules;
pub(super) use crate::typeck::rules::tensor::MethodArg;
pub(super) use crate::typeck::solver::FnParamSpec;
pub(super) use crate::typeck::solver::error::TypeError as HmTypeError;
pub(super) use crate::typeck::solver::unify::{Constraint, SpannedConstraint};

pub(super) use super::type_util::*;
