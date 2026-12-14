//! Shared import vocabulary for the checker submodules.
//!
//! Every submodule needs the same HIR, type-model, tensor-rule, and solver-rule
//! names. The prelude is the single spelling of that vocabulary: it re-exports
//! (it never defines), so the single owner of each rule is unchanged and no
//! submodule grows its own copy of a long import header.

pub(super) use std::cell::RefCell;
pub(super) use std::collections::{HashMap, HashSet};
pub(super) use std::sync::Arc;

pub(super) use crate::common::diagnostic::Diagnostic;
pub(super) use crate::common::results::{
    CastConclusion, CastKind, MethodEffectKey, MethodMember, MethodOwner, MethodReturnKey,
    TraitResolution,
};
pub(super) use crate::common::types::{
    DeviceType, DimExpr, EffectRow, GenericParamKind, ShapeType, Type, TypeHint, TypeVarId,
};
pub(super) use crate::common::{BinaryOp, Literal, Span};
pub(super) use crate::hir::results::TypeckResults;
pub(super) use crate::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
pub(super) use crate::hir::{
    HirBuiltinOp, HirCallee, HirExpr, HirExprKind, HirMatchArm, HirParam, HirPattern, HirPlace,
    HirProgram, HirSelectArm, HirSliceAxis, HirSpawnTarget, HirStmt, HirStmtKind, HirUnpackBinding,
    NodeIdRef,
};
pub(super) use crate::typeck::kernel::KernelArgExpectation;
pub(super) use crate::typeck::rules::effects::*;
pub(super) use crate::typeck::rules::tensor as tensor_rules;
pub(super) use crate::typeck::rules::tensor::{
    MethodArg, MethodOutcome, RuleConstraint, RuleOutcome, SliceAxisRule, TensorRule,
};
pub(super) use crate::typeck::solver::error::TypeError as HmTypeError;
pub(super) use crate::typeck::solver::unify::{
    BinaryConstraint, Constraint, SpannedConstraint, solve_spanned,
};
pub(super) use crate::typeck::solver::{EffectSignature, FnParamSpec, HMInference};
pub(super) use crate::typeck::trait_methods::TraitMethodTable;

pub(super) use super::type_util::*;
