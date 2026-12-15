//! v0.110.0: Unification Algorithm for HM Type Inference
//!
//! Implements the unification procedure to solve type constraints.
//! Core of HM inference: finds most general unifier (MGU) for two types.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::error::TypeError;
use crate::common::Span;
use crate::common::omega::DimConstraints;
use crate::common::types::{
    DeviceId, DeviceType, DimExpr, EffectRowId, ShapeId, ShapeType, Type, TypeArena, TypeId,
    TypeVarId,
};

/// Substitution mapping inference meta-variables, effect row variables, and tensor shape/device variables.
#[derive(Debug, Clone)]
pub struct Substitution {
    /// Arena interning types, shapes, devices, and effect rows stored inside this substitution.
    arena: Arc<TypeArena>,
    mapping: HashMap<TypeVarId, TypeId>,
    row_mapping: HashMap<String, EffectRowId>,
    dim_mapping: HashMap<u32, DimExpr>,
    shape_mapping: HashMap<TypeVarId, ShapeId>,
    device_mapping: HashMap<TypeVarId, DeviceId>,
    /// 累积的维度约束集：维度合一在整组约束上判定（避免只看单个方程而误拒合法泛型程序）。
    dim_constraints: DimConstraints,
    /// Monotonic mutation generation bumped on every binding update.
    revision: u64,
    /// Generation at which `apply_cache` entries were populated.
    apply_cache_revision: u64,
    /// Generation-stamped memo cache for [`Self::apply_id`] within a single caller [`TypeArena`].
    apply_cache: HashMap<TypeId, TypeId>,
}

impl Substitution {
    pub fn new() -> Self {
        Self {
            arena: Arc::new(TypeArena::new()),
            mapping: HashMap::new(),
            row_mapping: HashMap::new(),
            dim_mapping: HashMap::new(),
            shape_mapping: HashMap::new(),
            device_mapping: HashMap::new(),
            dim_constraints: DimConstraints::new(),
            revision: 0,
            apply_cache_revision: 0,
            apply_cache: HashMap::new(),
        }
    }

    fn clone_without_cache(&self) -> Self {
        Self {
            arena: Arc::clone(&self.arena),
            mapping: self.mapping.clone(),
            row_mapping: self.row_mapping.clone(),
            dim_mapping: self.dim_mapping.clone(),
            shape_mapping: self.shape_mapping.clone(),
            device_mapping: self.device_mapping.clone(),
            dim_constraints: self.dim_constraints.clone(),
            revision: self.revision,
            apply_cache_revision: self.revision,
            apply_cache: HashMap::new(),
        }
    }

    fn invalidate_cache(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.apply_cache.clear();
        self.apply_cache_revision = self.revision;
    }

    fn bind(&mut self, var: TypeVarId, ty: Type) {
        let ty_id = Arc::make_mut(&mut self.arena).intern(ty);
        self.mapping.insert(var, ty_id);
        self.invalidate_cache();
    }

    fn bind_if_absent(&mut self, var: TypeVarId, ty: Type) {
        if !self.mapping.contains_key(&var) {
            let ty_id = Arc::make_mut(&mut self.arena).intern(ty);
            self.mapping.insert(var, ty_id);
            self.invalidate_cache();
        }
    }

    fn bind_dim(&mut self, id: u32, dim: DimExpr) {
        self.dim_mapping.insert(id, dim);
        self.invalidate_cache();
    }

    fn bind_shape(&mut self, var: TypeVarId, shape: ShapeType) {
        let shape_id = Arc::make_mut(&mut self.arena).intern_shape(shape);
        self.shape_mapping.insert(var, shape_id);
        self.invalidate_cache();
    }

    fn bind_device(&mut self, var: TypeVarId, device: DeviceType) {
        let dev_id = Arc::make_mut(&mut self.arena).intern_device(device);
        self.device_mapping.insert(var, dev_id);
        self.invalidate_cache();
    }

    pub fn lookup(&self, id: &TypeVarId) -> Option<&Type> {
        self.mapping.get(id).map(|&ty_id| self.arena.resolve(ty_id))
    }

    pub fn lookup_row(&self, name: &str) -> Option<&crate::common::types::EffectRow> {
        self.row_mapping
            .get(name)
            .map(|&row_id| self.arena.resolve_effect_row(row_id))
    }

    pub fn bind_row(&mut self, name: String, row: crate::common::types::EffectRow) {
        let row_id = Arc::make_mut(&mut self.arena).intern_effect_row(row);
        self.row_mapping.insert(name, row_id);
        self.invalidate_cache();
    }

    pub fn apply_dim(&self, dim: &DimExpr) -> DimExpr {
        match dim {
            DimExpr::Var(id) => {
                if let Some(resolved) = self.dim_mapping.get(id)
                    && resolved != dim
                {
                    return self.apply_dim(resolved);
                }
                dim.clone()
            }
            DimExpr::BinOp(op, lhs, rhs) => DimExpr::BinOp(
                *op,
                Box::new(self.apply_dim(lhs)),
                Box::new(self.apply_dim(rhs)),
            )
            .simplify(),
            other => other.clone(),
        }
    }

    pub fn apply_shape(&self, shape: &ShapeType) -> ShapeType {
        match shape {
            ShapeType::Ranked(dims) => {
                ShapeType::Ranked(dims.iter().map(|d| self.apply_dim(d)).collect())
            }
            ShapeType::Unranked(Some(var)) => {
                if let Some(&shape_id) = self.shape_mapping.get(var) {
                    let resolved = self.arena.resolve_shape(shape_id);
                    if resolved != shape {
                        return self.apply_shape(resolved);
                    }
                }
                shape.clone()
            }
            ShapeType::Unranked(None) => ShapeType::Unranked(None),
        }
    }

    pub fn apply_device(&self, device: &DeviceType) -> DeviceType {
        match device {
            DeviceType::Var(var) => {
                if let Some(&dev_id) = self.device_mapping.get(var) {
                    let resolved = self.arena.resolve_device(dev_id);
                    if resolved != device {
                        return self.apply_device(resolved);
                    }
                }
                device.clone()
            }
            other => other.clone(),
        }
    }

    /// Apply substitution transitively to a type, avoiding capture under `ForAll`.
    pub fn apply(&self, ty: &Type) -> Type {
        self.apply_with_bound(ty, &HashSet::new())
    }

    /// Apply substitution to an interned [`TypeId`] using a generation-stamped memo cache.
    ///
    /// Callers must pass a consistent [`TypeArena`] for a given [`Substitution`] instance.
    pub fn apply_id(&mut self, arena: &mut TypeArena, id: TypeId) -> TypeId {
        if self.apply_cache_revision != self.revision {
            self.apply_cache.clear();
            self.apply_cache_revision = self.revision;
        }
        if let Some(&cached) = self.apply_cache.get(&id) {
            return cached;
        }
        let resolved = self.apply(arena.resolve(id));
        let resolved_id = arena.intern(resolved);
        self.apply_cache.insert(id, resolved_id);
        resolved_id
    }

    fn apply_with_bound(&self, ty: &Type, bound: &HashSet<TypeVarId>) -> Type {
        match ty {
            Type::TypeVar(id) => {
                if !bound.contains(id) {
                    if let Some(&resolved_id) = self.mapping.get(id) {
                        return self.apply_with_bound(self.arena.resolve(resolved_id), bound);
                    }
                    if let TypeVarId::Meta(dim_id) = id
                        && let Some(resolved_dim) = self.dim_mapping.get(dim_id)
                    {
                        match self.apply_dim(resolved_dim) {
                            DimExpr::Known(n) => return Type::ConstInt(n as i64),
                            DimExpr::Symbolic(sym) => {
                                return Type::TypeVar(TypeVarId::Rigid(sym));
                            }
                            DimExpr::Var(_) | DimExpr::BinOp(..) => {}
                        }
                    }
                    if let Some(&dev_id) = self.device_mapping.get(id) {
                        match self.apply_device(self.arena.resolve_device(dev_id)) {
                            DeviceType::Concrete(dev) => return Type::Device(dev),
                            DeviceType::Var(v) => return Type::TypeVar(v),
                            DeviceType::Any => return Type::Any,
                        }
                    }
                }
                ty.clone()
            }
            Type::List(elem) => Type::List(Box::new(self.apply_with_bound(elem, bound))),
            Type::Channel(elem) => Type::Channel(Box::new(self.apply_with_bound(elem, bound))),
            Type::TaskHandle(elem) => {
                Type::TaskHandle(Box::new(self.apply_with_bound(elem, bound)))
            }
            Type::Dict(key, value) => Type::Dict(
                Box::new(self.apply_with_bound(key, bound)),
                Box::new(self.apply_with_bound(value, bound)),
            ),
            Type::Result_(ok, err) => Type::Result_(
                Box::new(self.apply_with_bound(ok, bound)),
                Box::new(self.apply_with_bound(err, bound)),
            ),
            Type::Tuple(elems) => Type::Tuple(
                elems
                    .iter()
                    .map(|e| Box::new(self.apply_with_bound(e, bound)))
                    .collect(),
            ),
            Type::Cons(h, t) => Type::Cons(
                Box::new(self.apply_with_bound(h, bound)),
                Box::new(self.apply_with_bound(t, bound)),
            ),
            Type::Union(members) => Type::Union(
                members
                    .iter()
                    .map(|m| self.apply_with_bound(m, bound))
                    .collect(),
            ),
            Type::Trait { name, generics } => Type::Trait {
                name: name.clone(),
                generics: generics
                    .iter()
                    .map(|g| self.apply_with_bound(g, bound))
                    .collect(),
            },
            Type::Concrete {
                name,
                generics,
                traits,
            } => Type::Concrete {
                name: name.clone(),
                generics: generics
                    .iter()
                    .map(|g| self.apply_with_bound(g, bound))
                    .collect(),
                traits: traits
                    .iter()
                    .map(|t| self.apply_with_bound(t, bound))
                    .collect(),
            },
            Type::TraitObject {
                trait_name,
                generics,
            } => Type::TraitObject {
                trait_name: trait_name.clone(),
                generics: generics
                    .iter()
                    .map(|g| self.apply_with_bound(g, bound))
                    .collect(),
            },
            Type::ForAll(vars, inner) => {
                let mut next_bound = bound.clone();
                for v in vars {
                    next_bound.insert(v.clone());
                }
                Type::ForAll(
                    vars.clone(),
                    Box::new(self.apply_with_bound(inner, &next_bound)),
                )
            }
            Type::Arrow(input, output, row) => Type::Arrow(
                Box::new(self.apply_with_bound(input, bound)),
                Box::new(self.apply_with_bound(output, bound)),
                crate::typeck::solver::row::apply_row(row, self),
            ),
            Type::Tensor {
                dtype,
                shape,
                device,
            } => Type::Tensor {
                dtype: Box::new(self.apply_with_bound(dtype, bound)),
                shape: self.apply_shape(shape),
                device: self.apply_device(device),
            },
            Type::Fin(dim) => Type::Fin(self.apply_dim(dim)),
            _ => ty.clone(),
        }
    }

    pub fn extend(&self, var: TypeVarId, ty: Type) -> Result<Self, TypeError> {
        self.extend_at(var, ty, None)
    }

    pub fn extend_at(
        &self,
        var: TypeVarId,
        ty: Type,
        span: Option<Span>,
    ) -> Result<Self, TypeError> {
        if matches!(var, TypeVarId::Rigid(_)) {
            return Err(TypeError::UnificationFailure {
                expected: Type::TypeVar(var).name(),
                got: ty.name(),
                span,
            });
        }
        if occurs_in_subst(self, &var, &ty) {
            return Err(TypeError::OccursCheck {
                var,
                with_ty: ty.name(),
                span,
            });
        }

        let mut next = self.clone_without_cache();
        // 维度域是 ℤ≥1（运行期 `checked_numel` 拒收 0 维：`Tensor shape dimensions must be
        // positive (> 0)`）→ 常量 0 不能作为维度记进 dim_mapping（否则「注解写成 [0]」的
        // 0 维会原样落进替换表）。负数同理。注意 `TypeVarId::Meta` 是类型层与维度层**共享**
        // 的推断元变量 id 空间，这里无法区分「维度元变量」与「const 泛型整数元变量」，
        // 因此不合法的常量只**不记维度**（维度保持未定），而不是直接判类型错误。
        if let (TypeVarId::Meta(dim_id), Type::ConstInt(n)) = (&var, &ty)
            && *n >= 1
        {
            next.bind_dim(*dim_id, DimExpr::Known(*n as usize));
        }
        if let Type::Device(dev) = &ty {
            next.bind_device(var.clone(), DeviceType::Concrete(dev.clone()));
        }
        next.bind(var, ty);
        Ok(next)
    }

    pub fn compose(&self, other: &Self) -> Self {
        let mut next = self.clone_without_cache();
        next.revision = self.revision.max(other.revision);
        for (var, &ty_id) in &other.mapping {
            let applied_ty = self.apply(other.arena.resolve(ty_id));
            next.bind(var.clone(), applied_ty);
        }
        for (k, &row_id) in &other.row_mapping {
            let applied_row =
                crate::typeck::solver::row::apply_row(other.arena.resolve_effect_row(row_id), self);
            next.bind_row(k.clone(), applied_row);
        }
        for (k, v) in &other.dim_mapping {
            next.bind_dim(*k, self.apply_dim(v));
        }
        for (k, &shape_id) in &other.shape_mapping {
            let applied_shape = self.apply_shape(other.arena.resolve_shape(shape_id));
            next.bind_shape(k.clone(), applied_shape);
        }
        for (k, &dev_id) in &other.device_mapping {
            let applied_dev = self.apply_device(other.arena.resolve_device(dev_id));
            next.bind_device(k.clone(), applied_dev);
        }
        // 维度约束集取并集：两边知道的关系合起来才是完整的约束。
        next.dim_constraints.merge(&other.dim_constraints);
        next.invalidate_cache();
        next
    }
}

impl Default for Substitution {
    fn default() -> Self {
        Self::new()
    }
}

/// Type constraint kind emitted during HM inference.
#[derive(Debug, Clone)]
pub enum Constraint {
    /// Two types must unify strictly.
    Eq(Box<Type>, Box<Type>),
    /// Subtype constraint `sub <: sup` (allows `Int <: Float`, rejects `Float <: Int`).
    Subtype { sub: Box<Type>, sup: Box<Type> },
    /// Numeric (or overloaded `+`) binary constraint with optional result unification.
    Numeric(BinaryConstraint),
    /// Row-polymorphic effect equation.
    RowEq(
        crate::common::types::EffectRow,
        crate::common::types::EffectRow,
    ),
}

/// Constraint paired with originating source span and optional diagnostic hint.
#[derive(Debug, Clone)]
pub struct SpannedConstraint {
    pub kind: Constraint,
    pub span: Span,
    pub hint: Option<String>,
}

impl SpannedConstraint {
    pub fn new(kind: Constraint, span: Span) -> Self {
        Self {
            kind,
            span,
            hint: None,
        }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

#[derive(Debug, Clone)]
pub struct BinaryConstraint {
    pub left: Box<Type>,
    pub right: Box<Type>,
    pub result: Option<Box<Type>>,
    pub allow_string: bool,
}

impl std::fmt::Display for Constraint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Constraint::Eq(t1, t2) => write!(f, "({} == {})", format_type(t1), format_type(t2)),
            Constraint::Subtype { sub, sup } => {
                write!(f, "({} <: {})", format_type(sub), format_type(sup))
            }
            Constraint::Numeric(bc) => write!(
                f,
                "(+ {}, {})",
                format_type(&bc.left),
                format_type(&bc.right)
            ),
            Constraint::RowEq(r1, r2) => write!(f, "({} ~ {})", r1, r2),
        }
    }
}

fn format_type(ty: &Type) -> String {
    ty.name()
}

pub(crate) fn remap_constraint(
    sc: &SpannedConstraint,
    mapping: &HashMap<TypeVarId, TypeVarId>,
    span_override: Option<Span>,
) -> SpannedConstraint {
    use crate::typeck::solver::generalize::remap_type_vars;
    let kind = match &sc.kind {
        Constraint::Eq(a, b) => Constraint::Eq(
            Box::new(remap_type_vars(a, mapping)),
            Box::new(remap_type_vars(b, mapping)),
        ),
        Constraint::Subtype { sub, sup } => Constraint::Subtype {
            sub: Box::new(remap_type_vars(sub, mapping)),
            sup: Box::new(remap_type_vars(sup, mapping)),
        },
        Constraint::Numeric(bc) => Constraint::Numeric(BinaryConstraint {
            left: Box::new(remap_type_vars(&bc.left, mapping)),
            right: Box::new(remap_type_vars(&bc.right, mapping)),
            result: bc
                .result
                .as_ref()
                .map(|r| Box::new(remap_type_vars(r, mapping))),
            allow_string: bc.allow_string,
        }),
        Constraint::RowEq(r1, r2) => Constraint::RowEq(r1.clone(), r2.clone()),
    };
    SpannedConstraint {
        kind,
        span: span_override.unwrap_or(sc.span),
        hint: sc.hint.clone(),
    }
}

pub fn constraint_mentions_any(c: &Constraint, vars: &HashSet<TypeVarId>) -> bool {
    use crate::typeck::solver::generalize::collect_free_vars;
    let has = |t: &Type| collect_free_vars(t).iter().any(|v| vars.contains(v));
    match c {
        Constraint::Eq(a, b) => has(a) || has(b),
        Constraint::Subtype { sub, sup } => has(sub) || has(sup),
        Constraint::Numeric(bc) => {
            has(&bc.left) || has(&bc.right) || bc.result.as_ref().is_some_and(|r| has(r))
        }
        Constraint::RowEq(_, _) => false,
    }
}

pub fn numeric_has_unbound_meta(bc: &BinaryConstraint, subst: &Substitution) -> bool {
    let l = subst.apply(&bc.left);
    let r = subst.apply(&bc.right);
    matches!(l, Type::TypeVar(TypeVarId::Meta(_))) || matches!(r, Type::TypeVar(TypeVarId::Meta(_)))
}

pub fn solve(constraint: &Constraint, subst: &Substitution) -> Result<Substitution, TypeError> {
    solve_at(constraint, subst, None)
}

pub fn solve_spanned(
    sc: &SpannedConstraint,
    subst: &Substitution,
) -> Result<Substitution, TypeError> {
    match solve_at(&sc.kind, subst, Some(sc.span)) {
        Ok(s) => Ok(s),
        Err(e) => Err(match &sc.hint {
            Some(hint) => e.with_hint(hint.clone()),
            None => e,
        }),
    }
}

fn solve_at(
    constraint: &Constraint,
    subst: &Substitution,
    span: Option<Span>,
) -> Result<Substitution, TypeError> {
    match constraint {
        Constraint::Eq(ty1, ty2) => unify_at(ty1, ty2, subst, span),
        Constraint::Subtype { sub, sup } => unify_subtype_at(sub, sup, subst, span),
        Constraint::Numeric(bc) => solve_numeric(bc, subst, span),
        Constraint::RowEq(r1, r2) => {
            let mut new_subst = subst.clone();
            crate::typeck::solver::row::unify_row_at(r1, r2, &mut new_subst, span)?;
            Ok(new_subst)
        }
    }
}

fn is_number_union(ty: &Type) -> bool {
    matches!(ty, Type::Union(ms) if !ms.is_empty() && ms.iter().all(|m| matches!(m, Type::Int | Type::Float)))
}

fn solve_numeric(
    bc: &BinaryConstraint,
    subst: &Substitution,
    span: Option<Span>,
) -> Result<Substitution, TypeError> {
    let left = subst.apply(&bc.left);
    let right = subst.apply(&bc.right);

    if matches!(left, Type::Error) || matches!(right, Type::Error) {
        if let Some(ref result) = bc.result {
            return unify_subtype_at(&Type::Error, result, subst, span);
        }
        return Ok(subst.clone());
    }
    if matches!(left, Type::Unknown) || matches!(right, Type::Unknown) {
        return Err(TypeError::UnificationFailure {
            expected: "numeric type (int or float)".to_string(),
            got: format!("{} and {}", format_type(&left), format_type(&right)),
            span,
        });
    }

    let promoted = match (&left, &right) {
        (Type::Int, Type::Int) => Type::Int,
        (Type::Float, Type::Float) | (Type::Int, Type::Float) | (Type::Float, Type::Int) => {
            Type::Float
        }
        (Type::Scalar(dt1), Type::Scalar(dt2)) if dt1 == dt2 => Type::Scalar(*dt1),
        (Type::Tensor { .. }, Type::Tensor { .. }) => {
            let s = unify_at(&left, &right, subst, span)?;
            let res_ty = s.apply(&left);
            if let Some(ref result) = bc.result {
                return unify_at(&res_ty, result, &s, span);
            }
            return Ok(s);
        }
        (Type::Float, u) | (u, Type::Float) if is_number_union(u) => Type::Float,
        (Type::Int, u) | (u, Type::Int) if is_number_union(u) => {
            Type::Union(vec![Type::Int, Type::Float])
        }
        (a, b) if is_number_union(a) && is_number_union(b) => {
            Type::Union(vec![Type::Int, Type::Float])
        }
        (Type::String, Type::String) if bc.allow_string => Type::String,
        (Type::Bytes, Type::Bytes) if bc.allow_string => Type::Bytes,
        (Type::Any, Type::Int) | (Type::Int, Type::Any) => Type::Int,
        (Type::Any, Type::Float) | (Type::Float, Type::Any) => Type::Float,
        (Type::Any, Type::Scalar(dt)) | (Type::Scalar(dt), Type::Any) => Type::Scalar(*dt),
        (Type::Any, u) | (u, Type::Any) if is_number_union(u) => u.clone(),
        (Type::Any, Type::String) | (Type::String, Type::Any) if bc.allow_string => Type::String,
        (Type::Any, Type::Bytes) | (Type::Bytes, Type::Any) if bc.allow_string => Type::Bytes,
        (Type::Any, Type::Any) => Type::Any,
        // Unresolved inference variables when paired with a concrete type:
        (Type::TypeVar(v @ TypeVarId::Meta(_)), Type::Int)
        | (Type::Int, Type::TypeVar(v @ TypeVarId::Meta(_))) => {
            let s = subst.extend_at(v.clone(), Type::Int, span)?;
            if let Some(ref result) = bc.result {
                return unify_subtype_at(&Type::Int, result, &s, span);
            }
            return Ok(s);
        }
        (Type::TypeVar(v @ TypeVarId::Meta(_)), Type::Float)
        | (Type::Float, Type::TypeVar(v @ TypeVarId::Meta(_))) => {
            let s = subst.extend_at(v.clone(), Type::Float, span)?;
            if let Some(ref result) = bc.result {
                return unify_subtype_at(&Type::Float, result, &s, span);
            }
            return Ok(s);
        }
        (Type::TypeVar(v @ TypeVarId::Meta(_)), Type::Scalar(dt))
        | (Type::Scalar(dt), Type::TypeVar(v @ TypeVarId::Meta(_))) => {
            let sty = Type::Scalar(*dt);
            let s = subst.extend_at(v.clone(), sty.clone(), span)?;
            if let Some(ref result) = bc.result {
                return unify_subtype_at(&sty, result, &s, span);
            }
            return Ok(s);
        }
        (Type::TypeVar(v @ TypeVarId::Meta(_)), t @ Type::Tensor { .. })
        | (t @ Type::Tensor { .. }, Type::TypeVar(v @ TypeVarId::Meta(_))) => {
            let s = subst.extend_at(v.clone(), t.clone(), span)?;
            if let Some(ref result) = bc.result {
                return unify_subtype_at(t, result, &s, span);
            }
            return Ok(s);
        }
        (Type::TypeVar(v @ TypeVarId::Meta(_)), u) | (u, Type::TypeVar(v @ TypeVarId::Meta(_)))
            if is_number_union(u) =>
        {
            let s = subst.extend_at(v.clone(), u.clone(), span)?;
            if let Some(ref result) = bc.result {
                return unify_at(u, result, &s, span);
            }
            return Ok(s);
        }
        (Type::TypeVar(v @ TypeVarId::Meta(_)), Type::String)
        | (Type::String, Type::TypeVar(v @ TypeVarId::Meta(_)))
            if bc.allow_string =>
        {
            let s = subst.extend_at(v.clone(), Type::String, span)?;
            if let Some(ref result) = bc.result {
                return unify_subtype_at(&Type::String, result, &s, span);
            }
            return Ok(s);
        }
        (Type::TypeVar(v @ TypeVarId::Meta(_)), Type::Bytes)
        | (Type::Bytes, Type::TypeVar(v @ TypeVarId::Meta(_)))
            if bc.allow_string =>
        {
            let s = subst.extend_at(v.clone(), Type::Bytes, span)?;
            if let Some(ref result) = bc.result {
                return unify_subtype_at(&Type::Bytes, result, &s, span);
            }
            return Ok(s);
        }
        (Type::TypeVar(TypeVarId::Meta(_)), Type::TypeVar(TypeVarId::Meta(_))) => {
            let s = unify_at(&left, &right, subst, span)?;
            if let Some(ref result) = bc.result {
                return unify_subtype_at(&left, result, &s, span);
            }
            return Ok(s);
        }
        (Type::TypeVar(TypeVarId::Meta(_)), Type::Any)
        | (Type::Any, Type::TypeVar(TypeVarId::Meta(_))) => Type::Any,
        // Rigid generic parameters or non-numeric concrete types must fail here.
        _ => {
            let expected = if bc.allow_string {
                "numeric or string type".to_string()
            } else {
                "numeric type (int or float)".to_string()
            };
            return Err(TypeError::UnificationFailure {
                expected,
                got: format!("{} and {}", format_type(&left), format_type(&right)),
                span,
            });
        }
    };

    if let Some(ref result) = bc.result {
        unify_subtype_at(&promoted, result, subst, span)
    } else {
        Ok(subst.clone())
    }
}

fn unify_dim_at(
    d1: &DimExpr,
    d2: &DimExpr,
    subst: &mut Substitution,
    full_t1: &Type,
    full_t2: &Type,
    span: Option<Span>,
) -> Result<(), TypeError> {
    use crate::common::types::DimOp;
    let a = subst.apply_dim(d1).simplify();
    let b = subst.apply_dim(d2).simplify();
    if a == b {
        return Ok(());
    }
    match (&a, &b) {
        (DimExpr::Known(x), DimExpr::Known(y)) if x == y => Ok(()),
        (DimExpr::Symbolic(s1), DimExpr::Symbolic(s2)) if s1 == s2 || s1 == "_" || s2 == "_" => {
            Ok(())
        }
        (DimExpr::Symbolic(s), _) | (_, DimExpr::Symbolic(s)) if s == "_" => Ok(()),
        (DimExpr::Var(id1), DimExpr::Var(id2)) if id1 == id2 => Ok(()),
        (DimExpr::Var(id), other) | (other, DimExpr::Var(id)) => {
            if other.contains_var(*id) {
                return Err(TypeError::UnificationFailure {
                    expected: format_type(&subst.apply(full_t1)),
                    got: format_type(&subst.apply(full_t2)),
                    span,
                });
            }
            // 记录等式 `Meta(id) == other` 并判定该绑定是否得到**合法维度**（>= 1）。
            // 判定在累积约束集上做：泛型参数的范围被别处钉住时也能证明出来，不会误拒。
            match subst.dim_constraints.bind_dim(*id, other) {
                crate::common::omega::DimVerdict::Legal => {}
                crate::common::omega::DimVerdict::NoLegalSolution
                | crate::common::omega::DimVerdict::Undecided => {
                    return Err(TypeError::UnificationFailure {
                        expected: format_type(&subst.apply(full_t1)),
                        got: format_type(&subst.apply(full_t2)),
                        span,
                    });
                }
            }
            subst.bind_dim(*id, other.clone());
            if let DimExpr::Known(n) = other {
                subst.bind_if_absent(TypeVarId::Meta(*id), Type::ConstInt(*n as i64));
            }
            Ok(())
        }
        _ => {
            // P6-3: Presburger linear & commutative monomial dimension solver (`omega`-lite).
            match crate::common::omega::unify_dim_linear(&a, &b, &mut subst.dim_constraints) {
                crate::common::omega::DimUnifyOutcome::Equal => return Ok(()),
                crate::common::omega::DimUnifyOutcome::Bind(id, solved) => {
                    if solved.contains_var(id) {
                        return Err(TypeError::UnificationFailure {
                            expected: format_type(&subst.apply(full_t1)),
                            got: format_type(&subst.apply(full_t2)),
                            span,
                        });
                    }
                    let canon = solved.simplify();
                    subst.bind_dim(id, canon.clone());
                    if let DimExpr::Known(n) = canon {
                        subst.bind_if_absent(TypeVarId::Meta(id), Type::ConstInt(n as i64));
                    }
                    return Ok(());
                }
                crate::common::omega::DimUnifyOutcome::Contradiction(_) => {
                    return Err(TypeError::UnificationFailure {
                        expected: format_type(&subst.apply(full_t1)),
                        got: format_type(&subst.apply(full_t2)),
                        span,
                    });
                }
                crate::common::omega::DimUnifyOutcome::Defer => {}
            }
            // Fallback for non-linear / opaque expressions: solve `expr op Known(c) == Known(k)`
            // or structural BinOp recursion.
            match (&a, &b) {
                (DimExpr::BinOp(op, lhs, rhs), DimExpr::Known(k))
                | (DimExpr::Known(k), DimExpr::BinOp(op, lhs, rhs)) => {
                    if let DimExpr::Known(c) = rhs.as_ref() {
                        let solved = match op {
                            DimOp::Add if *k >= *c => Some(DimExpr::Known(*k - *c)),
                            DimOp::Sub => Some(DimExpr::Known(k.saturating_add(*c))),
                            DimOp::Mul if *c > 0 && *k % *c == 0 => Some(DimExpr::Known(*k / *c)),
                            DimOp::Div if *c > 0 => Some(DimExpr::Known(k.saturating_mul(*c))),
                            _ => None,
                        };
                        if let Some(target) = solved {
                            return unify_dim_at(lhs, &target, subst, full_t1, full_t2, span);
                        }
                    } else if let DimExpr::Known(c) = lhs.as_ref() {
                        let solved = match op {
                            DimOp::Add if *k >= *c => Some(DimExpr::Known(*k - *c)),
                            DimOp::Sub if *c >= *k => Some(DimExpr::Known(*c - *k)),
                            DimOp::Mul if *c > 0 && *k % *c == 0 => Some(DimExpr::Known(*k / *c)),
                            DimOp::Div if *k > 0 && *c % *k == 0 => Some(DimExpr::Known(*c / *k)),
                            _ => None,
                        };
                        if let Some(target) = solved {
                            return unify_dim_at(rhs, &target, subst, full_t1, full_t2, span);
                        }
                    }
                    Err(TypeError::UnificationFailure {
                        expected: format_type(&subst.apply(full_t1)),
                        got: format_type(&subst.apply(full_t2)),
                        span,
                    })
                }
                (DimExpr::BinOp(op1, l1, r1), DimExpr::BinOp(op2, l2, r2)) if op1 == op2 => {
                    unify_dim_at(l1, l2, subst, full_t1, full_t2, span)?;
                    unify_dim_at(r1, r2, subst, full_t1, full_t2, span)
                }
                _ => Err(TypeError::UnificationFailure {
                    expected: format_type(&subst.apply(full_t1)),
                    got: format_type(&subst.apply(full_t2)),
                    span,
                }),
            }
        }
    }
}

fn unify_shape_at(
    s1: &ShapeType,
    s2: &ShapeType,
    subst: &mut Substitution,
    full_t1: &Type,
    full_t2: &Type,
    span: Option<Span>,
) -> Result<(), TypeError> {
    let a = subst.apply_shape(s1);
    let b = subst.apply_shape(s2);
    match (&a, &b) {
        (ShapeType::Unranked(None), _) | (_, ShapeType::Unranked(None)) => Ok(()),
        (ShapeType::Unranked(Some(v1)), ShapeType::Unranked(Some(v2))) if v1 == v2 => Ok(()),
        (ShapeType::Unranked(Some(v @ TypeVarId::Meta(_))), other)
        | (other, ShapeType::Unranked(Some(v @ TypeVarId::Meta(_)))) => {
            subst.bind_shape(v.clone(), other.clone());
            Ok(())
        }
        (ShapeType::Ranked(dims1), ShapeType::Ranked(dims2)) if dims1.len() == dims2.len() => {
            for (d1, d2) in dims1.iter().zip(dims2.iter()) {
                unify_dim_at(d1, d2, subst, full_t1, full_t2, span)?;
            }
            Ok(())
        }
        _ => Err(TypeError::UnificationFailure {
            expected: format_type(&subst.apply(full_t1)),
            got: format_type(&subst.apply(full_t2)),
            span,
        }),
    }
}

fn unify_device_at(
    dev1: &DeviceType,
    dev2: &DeviceType,
    subst: &mut Substitution,
    full_t1: &Type,
    full_t2: &Type,
    span: Option<Span>,
) -> Result<(), TypeError> {
    let a = subst.apply_device(dev1);
    let b = subst.apply_device(dev2);
    match (&a, &b) {
        (DeviceType::Any, _) | (_, DeviceType::Any) => Ok(()),
        (DeviceType::Concrete(d1), DeviceType::Concrete(d2)) if d1 == d2 => Ok(()),
        (DeviceType::Var(v1), DeviceType::Var(v2)) if v1 == v2 => Ok(()),
        (DeviceType::Var(v @ TypeVarId::Meta(_)), other)
        | (other, DeviceType::Var(v @ TypeVarId::Meta(_))) => {
            subst.bind_device(v.clone(), other.clone());
            if let DeviceType::Concrete(dev) = other {
                subst.bind_if_absent(v.clone(), Type::Device(dev.clone()));
            }
            Ok(())
        }
        _ => Err(TypeError::UnificationFailure {
            expected: format_type(&subst.apply(full_t1)),
            got: format_type(&subst.apply(full_t2)),
            span,
        }),
    }
}

#[cfg(test)]
fn unify(ty1: &Type, ty2: &Type, subst: &Substitution) -> Result<Substitution, TypeError> {
    unify_at(ty1, ty2, subst, None)
}

fn unify_at(
    ty1: &Type,
    ty2: &Type,
    subst: &Substitution,
    span: Option<Span>,
) -> Result<Substitution, TypeError> {
    let t1 = subst.apply(ty1);
    let t2 = subst.apply(ty2);

    match (&t1, &t2) {
        (Type::Error, _) | (_, Type::Error) => Ok(subst.clone()),
        (Type::Unknown, _) | (_, Type::Unknown) => Err(TypeError::UnificationFailure {
            expected: format_type(&t1),
            got: format_type(&t2),
            span,
        }),
        (Type::TypeVar(TypeVarId::Rigid(a)), Type::TypeVar(TypeVarId::Rigid(b))) => {
            if a == b {
                Ok(subst.clone())
            } else {
                Err(TypeError::UnificationFailure {
                    expected: format_type(&t1),
                    got: format_type(&t2),
                    span,
                })
            }
        }
        (Type::Any, _) | (_, Type::Any) => Ok(subst.clone()),
        (Type::TypeVar(v1 @ TypeVarId::Meta(_)), _) => {
            if let Type::TypeVar(v2) = &t2
                && v1 == v2
            {
                return Ok(subst.clone());
            }
            subst.extend_at(v1.clone(), t2.clone(), span)
        }
        (_, Type::TypeVar(v2 @ TypeVarId::Meta(_))) => {
            subst.extend_at(v2.clone(), t1.clone(), span)
        }
        (Type::TypeVar(TypeVarId::Rigid(_)), _) | (_, Type::TypeVar(TypeVarId::Rigid(_))) => {
            Err(TypeError::UnificationFailure {
                expected: format_type(&t1),
                got: format_type(&t2),
                span,
            })
        }
        (Type::ForAll(left_vars, left_inner), Type::ForAll(right_vars, right_inner))
            if left_vars == right_vars =>
        {
            unify_at(left_inner, right_inner, subst, span)
        }
        (Type::ForAll(..), _) | (_, Type::ForAll(..)) => Err(TypeError::UnificationFailure {
            expected: format_type(&t1),
            got: format_type(&t2),
            span,
        }),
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
            let mut next = unify_at(d1, d2, subst, span)?;
            unify_shape_at(s1, s2, &mut next, &t1, &t2, span)?;
            unify_device_at(dev1, dev2, &mut next, &t1, &t2, span)?;
            Ok(next)
        }
        (Type::Fin(left), Type::Fin(right)) => {
            let mut next = subst.clone();
            unify_dim_at(left, right, &mut next, &t1, &t2, span)?;
            Ok(next)
        }
        (Type::Cons(h1, t1_rest), Type::Cons(h2, t2_rest)) => {
            let s1 = unify_at(h1, h2, subst, span)?;
            unify_at(t1_rest, t2_rest, &s1, span)
        }
        (Type::List(elem1), Type::List(elem2)) => unify_at(elem1, elem2, subst, span),
        (Type::Channel(elem1), Type::Channel(elem2)) => unify_at(elem1, elem2, subst, span),
        (Type::TaskHandle(elem1), Type::TaskHandle(elem2)) => unify_at(elem1, elem2, subst, span),
        (Type::Dict(k1, v1), Type::Dict(k2, v2)) => {
            let s1 = unify_at(k1, k2, subst, span)?;
            unify_at(v1, v2, &s1, span)
        }
        (Type::Result_(ok1, err1), Type::Result_(ok2, err2)) => {
            let s1 = unify_at(ok1, ok2, subst, span)?;
            unify_at(err1, err2, &s1, span)
        }
        (Type::Tuple(a), Type::Tuple(b)) if a.len() == b.len() => {
            let mut s = subst.clone();
            for (ea, eb) in a.iter().zip(b.iter()) {
                s = unify_at(ea, eb, &s, span)?;
            }
            Ok(s)
        }
        (
            Type::Trait {
                name: a,
                generics: ga,
            },
            Type::Trait {
                name: b,
                generics: gb,
            },
        ) if a == b && ga.len() == gb.len() => {
            let mut s = subst.clone();
            for (xa, xb) in ga.iter().zip(gb.iter()) {
                s = unify_at(xa, xb, &s, span)?;
            }
            Ok(s)
        }
        (
            Type::Concrete {
                name: a,
                generics: ga,
                ..
            },
            Type::Concrete {
                name: b,
                generics: gb,
                ..
            },
        ) if a == b && ga.len() == gb.len() => {
            let mut s = subst.clone();
            for (xa, xb) in ga.iter().zip(gb.iter()) {
                s = unify_at(xa, xb, &s, span)?;
            }
            Ok(s)
        }
        (
            Type::TraitObject {
                trait_name: a,
                generics: ga,
            },
            Type::TraitObject {
                trait_name: b,
                generics: gb,
            },
        ) if (a.is_empty() || b.is_empty() || a == b) && ga.len() == gb.len() => {
            let mut s = subst.clone();
            for (xa, xb) in ga.iter().zip(gb.iter()) {
                s = unify_at(xa, xb, &s, span)?;
            }
            Ok(s)
        }
        (Type::Arrow(i1, o1, r1), Type::Arrow(i2, o2, r2)) => {
            let s1 = unify_at(i1, i2, subst, span)?;
            let s2 = unify_at(o1, o2, &s1, span)?;
            let mut s3 = s2;
            crate::typeck::solver::row::unify_row_at(r1, r2, &mut s3, span)?;
            Ok(s3)
        }
        (Type::Union(members), other) => {
            if members.is_empty()
                || members.iter().any(|m| matches!(m, Type::Any))
                || (matches!(other, Type::Scalar(_))
                    && members.contains(&Type::Int)
                    && members.contains(&Type::Float))
            {
                Ok(subst.clone())
            } else {
                let mut next = subst.clone();
                for member in members {
                    next = unify_at(member, other, &next, span)?;
                }
                Ok(next)
            }
        }
        (other, Type::Union(members)) => {
            if members.is_empty() || members.iter().any(|m| matches!(m, Type::Any)) {
                Ok(subst.clone())
            } else {
                let mut special_err: Option<TypeError> = None;
                for member in members {
                    match unify_at(other, member, subst, span) {
                        Ok(next) => return Ok(next),
                        Err(
                            e @ (TypeError::OccursCheck { .. }
                            | TypeError::EffectRowMismatch { .. }),
                        ) => {
                            if special_err.is_none() {
                                special_err = Some(e);
                            }
                        }
                        Err(_) => {}
                    }
                }
                Err(special_err.unwrap_or(TypeError::UnificationFailure {
                    expected: format_type(&t1),
                    got: format_type(&t2),
                    span,
                }))
            }
        }
        (Type::GpuKernel(a), Type::GpuKernel(b)) => match (a, b) {
            (None, _) | (_, None) => Ok(subst.clone()),
            (Some(pa), Some(pb)) if pa == pb => Ok(subst.clone()),
            _ => Err(TypeError::UnificationFailure {
                expected: format_type(&t1),
                got: format_type(&t2),
                span,
            }),
        },
        _ if t1 == t2 => Ok(subst.clone()),
        _ => Err(TypeError::UnificationFailure {
            expected: format_type(&t1),
            got: format_type(&t2),
            span,
        }),
    }
}

fn unify_subtype_at(
    sub: &Type,
    sup: &Type,
    subst: &Substitution,
    span: Option<Span>,
) -> Result<Substitution, TypeError> {
    let t_sub = subst.apply(sub);
    let t_sup = subst.apply(sup);

    match (&t_sub, &t_sup) {
        (Type::Error, _) | (_, Type::Error) => Ok(subst.clone()),
        (Type::Unknown, _) | (_, Type::Unknown) => Err(TypeError::UnificationFailure {
            expected: format_type(&t_sup),
            got: format_type(&t_sub),
            span,
        }),
        (Type::TypeVar(TypeVarId::Rigid(a)), Type::TypeVar(TypeVarId::Rigid(b))) => {
            if a == b {
                Ok(subst.clone())
            } else {
                Err(TypeError::UnificationFailure {
                    expected: format_type(&t_sup),
                    got: format_type(&t_sub),
                    span,
                })
            }
        }
        (Type::Any, _) | (_, Type::Any) => Ok(subst.clone()),
        (Type::Union(ms), _) if ms.is_empty() => Ok(subst.clone()),
        (_, Type::Union(ms)) if ms.is_empty() => Ok(subst.clone()),
        // Subtype widening: Int <: Float (never Float <: Int).
        (Type::Int, Type::Float) => Ok(subst.clone()),
        (Type::TypeVar(v1 @ TypeVarId::Meta(_)), _) => {
            if let Type::TypeVar(v2) = &t_sup
                && v1 == v2
            {
                return Ok(subst.clone());
            }
            subst.extend_at(v1.clone(), t_sup.clone(), span)
        }
        (_, Type::TypeVar(v2 @ TypeVarId::Meta(_))) => {
            subst.extend_at(v2.clone(), t_sub.clone(), span)
        }
        (Type::Union(members), _) => {
            let mut s = subst.clone();
            for m in members {
                s = unify_subtype_at(m, &t_sup, &s, span)?;
            }
            Ok(s)
        }
        (_, Type::Union(members)) => {
            if matches!(t_sub, Type::Scalar(_))
                && members.contains(&Type::Int)
                && members.contains(&Type::Float)
            {
                return Ok(subst.clone());
            }
            let mut special_err: Option<TypeError> = None;
            for m in members {
                match unify_subtype_at(&t_sub, m, subst, span) {
                    Ok(s) => return Ok(s),
                    Err(
                        e @ (TypeError::OccursCheck { .. } | TypeError::EffectRowMismatch { .. }),
                    ) => {
                        if special_err.is_none() {
                            special_err = Some(e);
                        }
                    }
                    Err(_) => {}
                }
            }
            Err(special_err.unwrap_or(TypeError::UnificationFailure {
                expected: format_type(&t_sup),
                got: format_type(&t_sub),
                span,
            }))
        }
        (Type::TypeVar(TypeVarId::Rigid(_)), _) | (_, Type::TypeVar(TypeVarId::Rigid(_))) => {
            Err(TypeError::UnificationFailure {
                expected: format_type(&t_sup),
                got: format_type(&t_sub),
                span,
            })
        }
        (Type::ForAll(left_vars, left_inner), Type::ForAll(right_vars, right_inner))
            if left_vars == right_vars =>
        {
            unify_subtype_at(left_inner, right_inner, subst, span)
        }
        (Type::ForAll(..), _) | (_, Type::ForAll(..)) => {
            Err(TypeError::UnificationFailure {
                expected: format_type(&t_sup),
                got: format_type(&t_sub),
                span,
            })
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
            // Tensor DType is invariant in memory representation.
            let mut next = unify_at(d1, d2, subst, span)?;
            unify_shape_at(s1, s2, &mut next, &t_sup, &t_sub, span)?;
            unify_device_at(dev1, dev2, &mut next, &t_sup, &t_sub, span)?;
            Ok(next)
        }
        (Type::Fin(left), Type::Fin(right)) => {
            if t_sub.subtype_of(&t_sup)
                || crate::common::omega::dims_equiv(left, right)
                || left == right
            {
                Ok(subst.clone())
            } else {
                Err(TypeError::UnificationFailure {
                    expected: format_type(&t_sup),
                    got: format_type(&t_sub),
                    span,
                })
            }
        }
        // Existential packing upcast: `Tensor<D, S, Dev> <: DynTensor`.
        (Type::Tensor { .. }, Type::DynTensor) | (Type::DynTensor, Type::DynTensor) => {
            Ok(subst.clone())
        }
        // Existential downcast is strictly forbidden without explicit `unpack`.
        (Type::DynTensor, Type::Tensor { .. }) => Err(TypeError::UnificationFailure {
            expected: format_type(&t_sup),
            got: "DynTensor (use `unpack ... as x: Tensor<D, S, Dev> in ... end` to open an existential DynTensor)".to_string(),
            span,
        }),
        (Type::List(a), Type::List(b)) => unify_subtype_at(a, b, subst, span),
        // Channel<T> is INVARIANT in T because channels both receive and send.
        (Type::Channel(a), Type::Channel(b)) => unify_at(a, b, subst, span),
        // TaskHandle<T> is COVARIANT in T because join() only reads the produced result.
        (Type::TaskHandle(a), Type::TaskHandle(b)) => unify_subtype_at(a, b, subst, span),
        (Type::Dict(k1, v1), Type::Dict(k2, v2)) => {
            let s1 = unify_subtype_at(k1, k2, subst, span)?;
            unify_subtype_at(v1, v2, &s1, span)
        }
        (Type::Result_(ok1, err1), Type::Result_(ok2, err2)) => {
            let s1 = unify_subtype_at(ok1, ok2, subst, span)?;
            unify_subtype_at(err1, err2, &s1, span)
        }
        (Type::Cons(h1, t1_rest), Type::Cons(h2, t2_rest)) => {
            let s1 = unify_subtype_at(h1, h2, subst, span)?;
            unify_subtype_at(t1_rest, t2_rest, &s1, span)
        }
        (Type::Tuple(a), Type::Tuple(b)) if a.len() == b.len() => {
            let mut s = subst.clone();
            for (ta, tb) in a.iter().zip(b.iter()) {
                s = unify_subtype_at(ta, tb, &s, span)?;
            }
            Ok(s)
        }
        (
            Type::Concrete {
                name: a,
                generics: ga,
                ..
            },
            Type::Concrete {
                name: b,
                generics: gb,
                ..
            },
        ) if a == b && ga.len() == gb.len() => {
            let mut s = subst.clone();
            for (xa, xb) in ga.iter().zip(gb.iter()) {
                s = unify_subtype_at(xa, xb, &s, span)?;
            }
            Ok(s)
        }
        (Type::Concrete { traits, .. }, Type::Trait { .. }) => {
            for t in traits {
                if let Ok(s) = unify_subtype_at(t, &t_sup, subst, span) {
                    return Ok(s);
                }
            }
            Err(TypeError::UnificationFailure {
                expected: format_type(&t_sup),
                got: format_type(&t_sub),
                span,
            })
        }
        (
            Type::TraitObject {
                trait_name: tn1,
                generics: g1,
            },
            Type::Trait {
                name: n2,
                generics: g2,
            },
        ) if tn1 == n2 && g1.len() == g2.len() => {
            let mut s = subst.clone();
            for (a, b) in g1.iter().zip(g2.iter()) {
                s = unify_subtype_at(a, b, &s, span)?;
            }
            Ok(s)
        }
        (
            Type::Trait {
                name: a,
                generics: ga,
            },
            Type::Trait {
                name: b,
                generics: gb,
            },
        ) if a == b && ga.len() == gb.len() => {
            let mut s = subst.clone();
            for (xa, xb) in ga.iter().zip(gb.iter()) {
                s = unify_subtype_at(xa, xb, &s, span)?;
            }
            Ok(s)
        }
        (
            Type::TraitObject {
                trait_name: tn1,
                generics: g1,
            },
            Type::TraitObject {
                trait_name: tn2,
                generics: g2,
            },
        ) if (tn1.is_empty() || tn2.is_empty() || tn1 == tn2) && g1.len() == g2.len() => {
            let mut s = subst.clone();
            for (a, b) in g1.iter().zip(g2.iter()) {
                s = unify_subtype_at(a, b, &s, span)?;
            }
            Ok(s)
        }
        (Type::GpuKernel(a), Type::GpuKernel(b)) => match (a, b) {
            (None, _) | (_, None) => Ok(subst.clone()),
            (Some(pa), Some(pb)) if pa == pb => Ok(subst.clone()),
            _ => Err(TypeError::UnificationFailure {
                expected: format_type(&t_sup),
                got: format_type(&t_sub),
                span,
            }),
        },
        (Type::Arrow(i1, o1, r1), Type::Arrow(i2, o2, r2)) => {
            // Contravariant arg, covariant return, subsumed effect row.
            let s1 = unify_subtype_at(i2, i1, subst, span)?;
            let s2 = unify_subtype_at(o1, o2, &s1, span)?;
            let r1_a = crate::typeck::solver::row::apply_row(r1, &s2);
            let r2_a = crate::typeck::solver::row::apply_row(r2, &s2);
            if matches!(
                (&r1_a, &r2_a),
                (_, crate::common::types::EffectRow::Var(_))
                    | (crate::common::types::EffectRow::Var(_), _)
            ) {
                let mut s3 = s2;
                crate::typeck::solver::row::unify_row_at(&r1_a, &r2_a, &mut s3, span)?;
                return Ok(s3);
            }
            if !crate::typeck::model::effect_row::effect_row_subsumes(&r1_a, &r2_a) {
                return Err(TypeError::EffectRowMismatch {
                    expected: r2_a.to_string(),
                    got: r1_a.to_string(),
                    span,
                });
            }
            Ok(s2)
        }
        _ if t_sub == t_sup => Ok(subst.clone()),
        _ => Err(TypeError::UnificationFailure {
            expected: format_type(&t_sup),
            got: format_type(&t_sub),
            span,
        }),
    }
}

/// Transitive occurs check following substitution chains.
fn occurs_in_subst(s: &Substitution, var: &TypeVarId, ty: &Type) -> bool {
    match s.apply(ty) {
        Type::TypeVar(id) => {
            if &id == var {
                true
            } else {
                s.lookup(&id)
                    .is_some_and(|next| occurs_in_subst(s, var, next))
            }
        }
        other => contains_typevar_resolved(s, var, &other),
    }
}

fn contains_typevar_resolved(s: &Substitution, var: &TypeVarId, ty: &Type) -> bool {
    match ty {
        Type::List(elem) | Type::Channel(elem) | Type::TaskHandle(elem) => {
            occurs_in_subst(s, var, elem)
        }
        Type::Tensor { dtype, .. } => occurs_in_subst(s, var, dtype),
        Type::ForAll(bound, elem) => {
            if bound.contains(var) {
                false
            } else {
                occurs_in_subst(s, var, elem)
            }
        }
        Type::Dict(k, v) => occurs_in_subst(s, var, k) || occurs_in_subst(s, var, v),
        Type::Result_(ok, err) => occurs_in_subst(s, var, ok) || occurs_in_subst(s, var, err),
        Type::Union(members) => members.iter().any(|m| occurs_in_subst(s, var, m)),
        Type::Arrow(i, o, _) => occurs_in_subst(s, var, i) || occurs_in_subst(s, var, o),
        Type::Tuple(elems) => elems.iter().any(|e| occurs_in_subst(s, var, e)),
        Type::Cons(h, t) => occurs_in_subst(s, var, h) || occurs_in_subst(s, var, t),
        Type::Trait { generics, .. }
        | Type::Concrete { generics, .. }
        | Type::TraitObject { generics, .. } => generics.iter().any(|g| occurs_in_subst(s, var, g)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::types::{DimExpr, Type};

    fn tv(id: u32) -> Type {
        Type::TypeVar(TypeVarId::Meta(id))
    }

    fn tvid(id: u32) -> TypeVarId {
        TypeVarId::Meta(id)
    }

    fn rigid(name: &str) -> Type {
        Type::TypeVar(TypeVarId::Rigid(name.to_string()))
    }

    #[test]
    fn test_unify_same_types() {
        let subst = Substitution::new();
        assert!(unify(&Type::Int, &Type::Int, &subst).is_ok());
    }

    #[test]
    fn test_unify_type_var() {
        let subst = Substitution::new();
        let result = unify(&tv(0), &Type::Int, &subst).unwrap();
        assert_eq!(result.lookup(&tvid(0)), Some(&Type::Int));
    }

    #[test]
    fn const_int_zero_is_not_recorded_as_a_dimension() {
        // 维度域是 ℤ≥1（运行期 `checked_numel` 拒收 0 维）：常量 0 不能作为维度记进
        // `dim_mapping` —— 否则「注解写成 [0]」的 0 维会原样落进替换表，形状与运行期不符。
        let subst = Substitution::new();
        let result = unify(&tv(0), &Type::ConstInt(0), &subst).unwrap();
        assert_eq!(result.lookup(&tvid(0)), Some(&Type::ConstInt(0)));
        assert_eq!(
            result.apply_dim(&DimExpr::Var(0)),
            DimExpr::Var(0),
            "0 不是合法维度，不该被记成维度"
        );
        // 合法常量照常记成维度。
        let result = unify(&tv(1), &Type::ConstInt(4), &subst).unwrap();
        assert_eq!(result.apply_dim(&DimExpr::Var(1)), DimExpr::Known(4));
    }

    #[test]
    fn test_unify_list() {
        let subst = Substitution::new();
        let t1 = Type::List(Box::new(tv(0)));
        let t2 = Type::List(Box::new(Type::Int));
        let result = unify(&t1, &t2, &subst).unwrap();
        assert_eq!(result.lookup(&tvid(0)), Some(&Type::Int));
    }

    #[test]
    fn test_occurs_check() {
        let subst = Substitution::new();
        let t2 = Type::List(Box::new(tv(0)));
        let result = unify(&tv(0), &t2, &subst);
        assert!(matches!(result, Err(TypeError::OccursCheck { .. })));
    }

    #[test]
    fn unify_concrete_types_are_reflexive() {
        let subst = Substitution::new();
        for (name, ty) in [
            ("Int", Type::Int),
            ("String", Type::String),
            ("Char", Type::Char),
            ("RandomModule", Type::RandomModule),
            ("BuiltinModule", Type::BuiltinModule("json".to_string())),
            (
                "Concrete",
                Type::Concrete {
                    name: "Foo".to_string(),
                    generics: vec![],
                    traits: vec![],
                },
            ),
        ] {
            let r = unify(&ty, &ty, &subst);
            assert!(r.is_ok(), "unify({name}, {name}) must succeed");
        }
    }

    #[test]
    fn unify_unknown_with_itself_and_any_fails() {
        let subst = Substitution::new();
        assert!(unify(&Type::Unknown, &Type::Unknown, &subst).is_err());
        assert!(unify(&Type::Unknown, &Type::Any, &subst).is_err());
        assert!(unify(&tv(0), &Type::Unknown, &subst).is_err());
        assert!(!Type::Unknown.compatible_with(&Type::Unknown));
        assert!(!Type::Unknown.compatible_with(&Type::Any));
        assert!(!Type::Unknown.subtype_of(&Type::Any));
    }

    #[test]
    fn unify_error_sentinel_recovers_without_cascading() {
        let subst = Substitution::new();
        assert!(unify(&Type::Error, &Type::Int, &subst).is_ok());
        assert!(unify(&Type::String, &Type::Error, &subst).is_ok());
        assert!(Type::Error.compatible_with(&Type::Int));
        assert!(Type::Error.subtype_of(&Type::String));
    }

    #[test]
    fn unify_rigid_vars_enforce_parametricity() {
        let subst = Substitution::new();
        assert!(unify(&rigid("T"), &rigid("T"), &subst).is_ok());
        assert!(unify(&rigid("T"), &rigid("U"), &subst).is_err());
        assert!(unify(&rigid("T"), &Type::Int, &subst).is_err());
        // A meta var may unify with a rigid var, not the inverse:
        let res = unify(&tv(0), &rigid("T"), &subst).unwrap();
        assert_eq!(res.lookup(&tvid(0)), Some(&rigid("T")));
    }

    #[test]
    fn unify_same_typevar_is_reflexive() {
        let subst = Substitution::new();
        let result = unify(&tv(0), &tv(0), &subst).unwrap();
        assert!(result.mapping.is_empty());
    }

    #[test]
    fn unify_same_typevar_after_resolution_is_reflexive() {
        let subst = Substitution::new().extend(tvid(0), tv(1)).expect("bind");
        assert!(unify(&tv(0), &tv(1), &subst).is_ok());
    }

    #[test]
    fn occurs_check_follows_substitution_chain() {
        let subst = Substitution::new().extend(tvid(0), tv(1)).expect("bind");
        let rhs = Type::List(Box::new(tv(0)));
        let result = unify(&tv(1), &rhs, &subst);
        assert!(matches!(result, Err(TypeError::OccursCheck { .. })));
    }

    #[test]
    fn occurs_check_covers_tuple_and_cons() {
        let subst = Substitution::new();
        let tup = Type::Tuple(vec![Box::new(tv(0))]);
        assert!(matches!(
            unify(&tv(0), &tup, &subst),
            Err(TypeError::OccursCheck { .. })
        ));
        let cons = Type::Cons(Box::new(tv(0)), Box::new(Type::Nil));
        assert!(matches!(
            unify(&tv(0), &cons, &subst),
            Err(TypeError::OccursCheck { .. })
        ));
    }

    fn trait_ty(name: &str, generics: Vec<Type>) -> Type {
        Type::Trait {
            name: name.to_string(),
            generics,
        }
    }

    fn concrete(name: &str, generics: Vec<Type>, traits: Vec<Type>) -> Type {
        Type::Concrete {
            name: name.to_string(),
            generics,
            traits,
        }
    }

    #[test]
    fn subtype_int_widens_to_float_and_not_reverse() {
        assert!(Type::Int.subtype_of(&Type::Float));
        assert!(!Type::Float.subtype_of(&Type::Int));
        let subst = Substitution::new();
        let span = Span::new(4, 12);
        let ok = SpannedConstraint::new(
            Constraint::Subtype {
                sub: Box::new(Type::Int),
                sup: Box::new(Type::Float),
            },
            span,
        );
        assert!(solve_spanned(&ok, &subst).is_ok());
        let bad = SpannedConstraint::new(
            Constraint::Subtype {
                sub: Box::new(Type::Float),
                sup: Box::new(Type::Int),
            },
            span,
        );
        let err = solve_spanned(&bad, &subst).unwrap_err();
        match err {
            TypeError::UnificationFailure { span: s, .. } => assert_eq!(s, Some(span)),
            other => panic!("expected UnificationFailure with span, got {other:?}"),
        }
    }

    #[test]
    fn subtype_result_is_covariant_in_both_type_args() {
        let r_int = Type::Result_(Box::new(Type::Int), Box::new(Type::Int));
        let r_float = Type::Result_(Box::new(Type::Float), Box::new(Type::Float));
        assert!(r_int.subtype_of(&r_float));
        assert!(!r_float.subtype_of(&r_int));
    }

    #[test]
    fn subtype_arrow_uses_effect_row_subsumption() {
        let pure_fn = Type::Arrow(
            Box::new(Type::Int),
            Box::new(Type::Int),
            crate::common::types::EffectRow::Empty,
        );
        let ai_fn = Type::Arrow(
            Box::new(Type::Int),
            Box::new(Type::Int),
            crate::common::types::EffectRow::Cons(
                "Ai".to_string(),
                Box::new(crate::common::types::EffectRow::Empty),
            ),
        );
        assert!(pure_fn.subtype_of(&ai_fn));
        assert!(!ai_fn.subtype_of(&pure_fn));
    }

    #[test]
    fn subtype_concrete_and_trait_object_and_containers() {
        let comparable = trait_ty("Comparable", vec![Type::Int]);
        let int_val = concrete("MyInt", vec![Type::Int], vec![comparable.clone()]);
        assert!(int_val.subtype_of(&comparable));
        assert!(!comparable.subtype_of(&int_val));

        let obj_match = Type::TraitObject {
            trait_name: "Comparable".to_string(),
            generics: vec![Type::Int],
        };
        assert!(obj_match.subtype_of(&comparable));
        assert!(!comparable.subtype_of(&obj_match));
    }

    #[test]
    fn unify_arrow_binds_type_vars() {
        let subst = Substitution::new();
        let a = Type::Arrow(
            Box::new(tv(0)),
            Box::new(tv(1)),
            crate::common::types::EffectRow::Empty,
        );
        let b = Type::Arrow(
            Box::new(Type::Int),
            Box::new(Type::String),
            crate::common::types::EffectRow::Empty,
        );
        let result = unify(&a, &b, &subst).unwrap();
        assert_eq!(result.lookup(&tvid(0)), Some(&Type::Int));
        assert_eq!(result.lookup(&tvid(1)), Some(&Type::String));
    }

    #[test]
    fn unify_arrow_effect_row_propagates_span() {
        let subst = Substitution::new();
        let span = Span::new(9, 5);
        let row_a = crate::common::types::EffectRow::Cons(
            "Ai".to_string(),
            Box::new(crate::common::types::EffectRow::Empty),
        );
        let row_b = crate::common::types::EffectRow::Cons(
            "Fs".to_string(),
            Box::new(crate::common::types::EffectRow::Empty),
        );
        let sc = SpannedConstraint::new(
            Constraint::Eq(
                Box::new(Type::Arrow(Box::new(Type::Int), Box::new(Type::Int), row_a)),
                Box::new(Type::Arrow(Box::new(Type::Int), Box::new(Type::Int), row_b)),
            ),
            span,
        );
        let err = solve_spanned(&sc, &subst).unwrap_err();
        match err {
            TypeError::EffectRowMismatch { span: s, .. } => assert_eq!(s, Some(span)),
            other => panic!("expected EffectRowMismatch, got {other:?}"),
        }
    }
}
