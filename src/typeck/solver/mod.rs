//! HM 求解器内核：unify / generalize / env / error / row / omega 与 HMInference 公共部分。
//!
//! 前端中立：不读源码、不持有 AST。HIR 推断（[`crate::typeck::core`]）在这里复用
//! 类型变量铸造、ForAll 实例化、替换表与行多态工具，自己只负责遍历 HIR 与产生约束。
//!
//! 子模块：
//! - unify：约束与替换（Constraint / SpannedConstraint / Substitution / solve_spanned）
//! - generalize：let 泛化与自由变量收集
//! - env：词法类型环境
//! - error：内部诊断（对外经 error::to_external 转 common::type_error::TypeError）
//! - row：效果行多态（FreshVars / unify_row / bind_row / rename_row / apply_row）
//! - omega：符号维度代数

use std::collections::{HashMap, HashSet};

use crate::common::Span;
use crate::common::ids::SymbolTable;
use crate::common::types::{EnumTypeDef, StructTypeDef, Type, TypeArena, TypeId, TypeVarId};

pub mod env;
pub mod error;
pub mod generalize;
pub mod row;
pub mod unify;
pub mod util;

pub use error::TypeError;

use env::TypeEnv;
use unify::{SpannedConstraint, Substitution};

/// v0.98: 显式 effect 签名 —— 一个 effect 标签的静态契约。
#[derive(Debug, Clone, PartialEq)]
pub struct EffectSignature {
    pub params: Vec<Type>,
    pub result: Type,
}

impl EffectSignature {
    /// Instantiate rigid type variables in this signature into fresh metavariables,
    /// preserving sharing between parameters and result across one use site.
    pub(crate) fn instantiate(&self, hm: &mut HMInference) -> Self {
        let mut quantified = HashSet::new();
        for ty in self.params.iter().chain(std::iter::once(&self.result)) {
            for var in env::collect_type_vars(ty) {
                if matches!(var, TypeVarId::Rigid(_)) {
                    quantified.insert(var);
                }
            }
        }
        if quantified.is_empty() {
            return self.clone();
        }
        let mut remap = HashMap::new();
        let params = self
            .params
            .iter()
            .map(|ty| hm.instantiate_ty(ty, &quantified, &mut remap))
            .collect();
        let result = hm.instantiate_ty(&self.result, &quantified, &mut remap);
        Self { params, result }
    }
}

/// Wave 3 Stage 3C: Trait method signature (excluding implicit receiver `self` in `params`).
#[derive(Debug, Clone)]
pub struct TraitMethodTypeSig {
    pub name: String,
    pub type_params: Vec<String>,
    pub params: Vec<(String, Type, bool)>,
    pub return_type: Type,
    pub has_self: bool,
    pub has_default: bool,
    /// Optional explicit effect row constraint (`! pure` / `! io, async`).
    pub effect_row: Option<crate::common::types::EffectRow>,
}

/// Wave 3 Stage 3C: Source-level trait declaration descriptor.
#[derive(Debug, Clone)]
pub struct TraitTypeDef {
    pub name: String,
    pub type_params: Vec<String>,
    /// P6-4: subset of `type_params` declared with `out` (functional dependencies).
    pub out_params: Vec<String>,
    pub parents: Vec<String>,
    pub methods: Vec<TraitMethodTypeSig>,
}

/// Returns whether `wanted` is `start` or reachable through its supertrait chain.
///
/// The visited set keeps malformed cyclic hierarchies bounded; hierarchy diagnostics
/// remain the responsibility of the checker.
pub(crate) fn trait_chain_contains(
    parents: &HashMap<String, Vec<String>>,
    start: &str,
    wanted: &str,
) -> bool {
    fn visit(
        parents: &HashMap<String, Vec<String>>,
        current: &str,
        wanted: &str,
        seen: &mut HashSet<String>,
    ) -> bool {
        if current.eq_ignore_ascii_case(wanted) {
            return true;
        }
        if !seen.insert(current.to_ascii_lowercase()) {
            return false;
        }
        parents.get(current).is_some_and(|next| {
            next.iter()
                .any(|parent| visit(parents, parent, wanted, seen))
        })
    }

    visit(parents, start, wanted, &mut HashSet::new())
}

/// Wave 3 Stage 3C: Compiled inherent or trait `impl` method signature (excluding `self` in `params`).
#[derive(Debug, Clone)]
pub struct ImplMethodTypeSig {
    pub name: String,
    pub type_params: Vec<String>,
    pub target_type_params: Vec<String>,
    pub receiver_ty: Type,
    pub trait_generics: Vec<Type>,
    pub params: Vec<(String, Type, bool)>,
    pub return_type: Type,
    pub has_self: bool,
    pub effect_row: crate::common::types::EffectRow,
}

/// Wave 3 Stage 3C: Positional/keyword/default parameter contract for a function or closure.
#[derive(Debug, Clone)]
pub struct FnParamSpec {
    pub names: Vec<String>,
    pub has_default: Vec<bool>,
    pub min_arity: usize,
}

/// HM 推断状态：类型变量铸造、替换表、let 泛化约束与名义类型登记。
///
/// 这些状态由 HIR 推断（typeck::core）持有并驱动；本结构不知道任何前端 AST，
/// 也不依赖固定的 witness 顺序。
#[derive(Default)]
pub struct HMInference {
    pub env: TypeEnv,
    pub arena: TypeArena,
    pub symbols: SymbolTable,
    pub fresh_counter: u32,
    pub constraints: Vec<SpannedConstraint>,
    /// Persistent unification substitution accumulated across solves.
    pub subst: Substitution,
    /// Qualified deferred constraints attached to generalized polymorphic bindings.
    pub let_schemes: HashMap<String, Vec<SpannedConstraint>>,
    /// Row-polymorphic fresh var generator.
    pub fresh_vars: row::FreshVars,
    /// Explicit and ambient effect signatures keyed by effect label.
    pub effect_signatures: HashMap<String, EffectSignature>,
    /// Stage 3C: Parameter names & default-value arity specs for named functions/closures.
    pub fn_param_specs: HashMap<String, FnParamSpec>,
    /// Named FnDef / MacroDef / let-bound closure arities.
    pub fn_arities: HashMap<String, usize>,
    /// Precomputed effect rows for named functions/tasks.
    pub fn_effect_rows: HashMap<String, crate::common::types::EffectRow>,
    /// Pre-registered user struct, enum, trait, impl, and type alias declarations.
    pub struct_defs: HashMap<String, StructTypeDef>,
    pub enum_defs: HashMap<String, EnumTypeDef>,
    pub trait_defs: HashMap<String, TraitTypeDef>,
    pub inherent_impls: HashMap<crate::typeck::rules::traits::ImplMethodKey, ImplMethodTypeSig>,
    pub trait_impl_methods: HashMap<crate::typeck::rules::traits::ImplMethodKey, ImplMethodTypeSig>,
    pub trait_impl_pairs: HashSet<(String, String)>,
    pub type_aliases: HashMap<String, Type>,
}

impl HMInference {
    pub fn new() -> Self {
        Self::default()
    }

    /// Mint a fresh HM meta-variable identifier.
    pub fn fresh_type_var_id(&mut self) -> TypeVarId {
        let id = TypeVarId::Meta(self.fresh_counter);
        self.fresh_counter += 1;
        id
    }

    /// Mint a fresh HM meta-variable and intern it into [`Self::arena`].
    pub fn fresh_type_var_id_interned(&mut self) -> TypeId {
        let id = self.fresh_type_var_id();
        self.arena.intern(Type::TypeVar(id))
    }

    /// Mint a fresh `Type::TypeVar`.
    pub fn fresh_type_var(&mut self) -> Type {
        let id = self.fresh_type_var_id_interned();
        self.arena.resolve(id).clone()
    }
    /// Instantiate `∀α₁...αₙ. τ` into fresh variables, returning the type and var map.
    pub fn instantiate_type_with_mapping(
        &mut self,
        ty: &Type,
    ) -> (Type, HashMap<TypeVarId, TypeVarId>) {
        match ty {
            Type::ForAll(vars, inner) => {
                let quantified: HashSet<TypeVarId> = vars.iter().cloned().collect();
                let mut remap: HashMap<TypeVarId, TypeVarId> = HashMap::new();
                let inst = self.instantiate_ty(inner, &quantified, &mut remap);
                (inst, remap)
            }
            _ => (ty.clone(), HashMap::new()),
        }
    }

    /// Expand `ForAll` into fresh type variables (preserving shared var identity).
    pub fn instantiate_type(&mut self, ty: &Type) -> Type {
        self.instantiate_type_with_mapping(ty).0
    }

    /// Expand if `ForAll`, otherwise clone `ty` unchanged.
    pub fn instantiate_if_forall(&mut self, ty: &Type) -> Type {
        match ty {
            Type::ForAll(_, _) => self.instantiate_type(ty),
            _ => ty.clone(),
        }
    }

    /// Instantiate a named polymorphic binding together with any qualified `let_schemes` constraints.
    pub(crate) fn instantiate_named_binding(
        &mut self,
        name: &str,
        ty: &Type,
        use_span: Span,
    ) -> Type {
        if !matches!(ty, Type::ForAll(_, _)) {
            return ty.clone();
        }
        let (inst, mapping) = self.instantiate_type_with_mapping(ty);
        if let Some(scheme_constraints) = self.let_schemes.get(name).cloned() {
            for sc in scheme_constraints {
                self.constraints
                    .push(unify::remap_constraint(&sc, &mapping, Some(use_span)));
            }
        }
        inst
    }

    pub(super) fn instantiate_ty(
        &mut self,
        ty: &Type,
        quantified: &HashSet<TypeVarId>,
        remap: &mut HashMap<TypeVarId, TypeVarId>,
    ) -> Type {
        match ty {
            Type::TypeVar(id) => {
                if quantified.contains(id) {
                    match remap.get(id) {
                        Some(fresh) => Type::TypeVar(fresh.clone()),
                        None => {
                            let fresh = self.fresh_type_var_id();
                            remap.insert(id.clone(), fresh.clone());
                            Type::TypeVar(fresh)
                        }
                    }
                } else {
                    Type::TypeVar(id.clone())
                }
            }
            Type::List(elem) => Type::List(Box::new(self.instantiate_ty(elem, quantified, remap))),
            Type::Channel(elem) => {
                Type::Channel(Box::new(self.instantiate_ty(elem, quantified, remap)))
            }
            Type::TaskHandle(elem) => {
                Type::TaskHandle(Box::new(self.instantiate_ty(elem, quantified, remap)))
            }
            Type::Dict(k, v) => Type::Dict(
                Box::new(self.instantiate_ty(k, quantified, remap)),
                Box::new(self.instantiate_ty(v, quantified, remap)),
            ),
            Type::Result_(ok, err) => Type::Result_(
                Box::new(self.instantiate_ty(ok, quantified, remap)),
                Box::new(self.instantiate_ty(err, quantified, remap)),
            ),
            Type::Tuple(elems) => Type::Tuple(
                elems
                    .iter()
                    .map(|e| Box::new(self.instantiate_ty(e, quantified, remap)))
                    .collect(),
            ),
            Type::Cons(h, t) => Type::Cons(
                Box::new(self.instantiate_ty(h, quantified, remap)),
                Box::new(self.instantiate_ty(t, quantified, remap)),
            ),
            Type::Union(members) => Type::Union(
                members
                    .iter()
                    .map(|m| self.instantiate_ty(m, quantified, remap))
                    .collect(),
            ),
            Type::Trait { name, generics } => Type::Trait {
                name: name.clone(),
                generics: generics
                    .iter()
                    .map(|g| self.instantiate_ty(g, quantified, remap))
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
                    .map(|g| self.instantiate_ty(g, quantified, remap))
                    .collect(),
                traits: traits
                    .iter()
                    .map(|t| self.instantiate_ty(t, quantified, remap))
                    .collect(),
            },
            Type::TraitObject {
                trait_name,
                generics,
            } => Type::TraitObject {
                trait_name: trait_name.clone(),
                generics: generics
                    .iter()
                    .map(|g| self.instantiate_ty(g, quantified, remap))
                    .collect(),
            },
            Type::ForAll(inner_vars, inner) => {
                let shadowed: HashSet<TypeVarId> = inner_vars.iter().cloned().collect();
                let active: HashSet<TypeVarId> = quantified
                    .iter()
                    .filter(|c| !shadowed.contains(c))
                    .cloned()
                    .collect();
                Type::ForAll(
                    inner_vars.clone(),
                    Box::new(self.instantiate_ty(inner, &active, remap)),
                )
            }
            Type::Arrow(input, output, row) => Type::Arrow(
                Box::new(self.instantiate_ty(input, quantified, remap)),
                Box::new(self.instantiate_ty(output, quantified, remap)),
                crate::typeck::solver::row::rename_row(row, &mut self.fresh_vars),
            ),
            Type::Tensor {
                dtype,
                shape,
                device,
            } => {
                let new_dtype = Box::new(self.instantiate_ty(dtype, quantified, remap));
                let new_shape = match shape {
                    crate::common::types::ShapeType::Unranked(Some(id)) => {
                        if quantified.contains(id) {
                            let fresh = match remap.get(id) {
                                Some(f) => f.clone(),
                                None => {
                                    let f = self.fresh_type_var_id();
                                    remap.insert(id.clone(), f.clone());
                                    f
                                }
                            };
                            crate::common::types::ShapeType::Unranked(Some(fresh))
                        } else {
                            crate::common::types::ShapeType::Unranked(Some(id.clone()))
                        }
                    }
                    crate::common::types::ShapeType::Unranked(None) => {
                        crate::common::types::ShapeType::Unranked(None)
                    }
                    crate::common::types::ShapeType::Ranked(dims) => {
                        let mut new_dims = Vec::with_capacity(dims.len());
                        for d in dims {
                            let nd = d.map_leaves(&mut |leaf| match leaf {
                                crate::common::types::DimExpr::Known(n) => {
                                    crate::common::types::DimExpr::Known(*n)
                                }
                                crate::common::types::DimExpr::Var(id) => {
                                    let vid = TypeVarId::Meta(*id);
                                    if quantified.contains(&vid) {
                                        let fresh = match remap.get(&vid) {
                                            Some(f) => f.clone(),
                                            None => {
                                                let f = self.fresh_type_var_id();
                                                remap.insert(vid, f.clone());
                                                f
                                            }
                                        };
                                        match fresh {
                                            TypeVarId::Meta(nid) => {
                                                crate::common::types::DimExpr::Var(nid)
                                            }
                                            TypeVarId::Rigid(s) => {
                                                crate::common::types::DimExpr::Symbolic(s)
                                            }
                                        }
                                    } else {
                                        crate::common::types::DimExpr::Var(*id)
                                    }
                                }
                                crate::common::types::DimExpr::Symbolic(sym) => {
                                    if sym == "_" {
                                        match self.fresh_type_var_id() {
                                            TypeVarId::Meta(nid) => {
                                                crate::common::types::DimExpr::Var(nid)
                                            }
                                            TypeVarId::Rigid(s) => {
                                                crate::common::types::DimExpr::Symbolic(s)
                                            }
                                        }
                                    } else {
                                        let vid = TypeVarId::Rigid(sym.clone());
                                        if quantified.contains(&vid) {
                                            let fresh = match remap.get(&vid) {
                                                Some(f) => f.clone(),
                                                None => {
                                                    let f = self.fresh_type_var_id();
                                                    remap.insert(vid, f.clone());
                                                    f
                                                }
                                            };
                                            match fresh {
                                                TypeVarId::Meta(nid) => {
                                                    crate::common::types::DimExpr::Var(nid)
                                                }
                                                TypeVarId::Rigid(s) => {
                                                    crate::common::types::DimExpr::Symbolic(s)
                                                }
                                            }
                                        } else {
                                            crate::common::types::DimExpr::Symbolic(sym.clone())
                                        }
                                    }
                                }
                                crate::common::types::DimExpr::BinOp(..) => leaf.clone(),
                            });
                            new_dims.push(nd);
                        }
                        crate::common::types::ShapeType::Ranked(new_dims)
                    }
                };
                let new_device = match device {
                    crate::common::types::DeviceType::Var(id) => {
                        if quantified.contains(id) {
                            let fresh = match remap.get(id) {
                                Some(f) => f.clone(),
                                None => {
                                    let f = self.fresh_type_var_id();
                                    remap.insert(id.clone(), f.clone());
                                    f
                                }
                            };
                            crate::common::types::DeviceType::Var(fresh)
                        } else {
                            crate::common::types::DeviceType::Var(id.clone())
                        }
                    }
                    other => other.clone(),
                };
                Type::Tensor {
                    dtype: new_dtype,
                    shape: new_shape,
                    device: new_device,
                }
            }
            _ => ty.clone(),
        }
    }

    /// Expand declared `type Alias = Target` definitions inside `ty` with cycle protection.
    pub(super) fn resolve_type_aliases(&self, ty: &Type) -> Type {
        let mut visiting = HashSet::new();
        self.resolve_type_aliases_inner(ty, &mut visiting)
    }

    fn resolve_type_aliases_inner(&self, ty: &Type, visiting: &mut HashSet<String>) -> Type {
        match ty {
            Type::Trait { name, generics } => {
                if generics.is_empty()
                    && let Some(target) = self.type_aliases.get(name)
                    && visiting.insert(name.clone())
                {
                    let resolved = self.resolve_type_aliases_inner(target, visiting);
                    visiting.remove(name);
                    return resolved;
                }
                let resolved_generics: Vec<Type> = generics
                    .iter()
                    .map(|g| self.resolve_type_aliases_inner(g, visiting))
                    .collect();
                if self.struct_defs.contains_key(name) || self.enum_defs.contains_key(name) {
                    return Type::Concrete {
                        name: name.clone(),
                        generics: resolved_generics,
                        traits: Vec::new(),
                    };
                }
                Type::Trait {
                    name: name.clone(),
                    generics: resolved_generics,
                }
            }
            Type::List(elem) => {
                Type::List(Box::new(self.resolve_type_aliases_inner(elem, visiting)))
            }
            Type::Channel(elem) => {
                Type::Channel(Box::new(self.resolve_type_aliases_inner(elem, visiting)))
            }
            Type::TaskHandle(elem) => {
                Type::TaskHandle(Box::new(self.resolve_type_aliases_inner(elem, visiting)))
            }
            Type::Dict(k, v) => Type::Dict(
                Box::new(self.resolve_type_aliases_inner(k, visiting)),
                Box::new(self.resolve_type_aliases_inner(v, visiting)),
            ),
            Type::Result_(ok, err) => Type::Result_(
                Box::new(self.resolve_type_aliases_inner(ok, visiting)),
                Box::new(self.resolve_type_aliases_inner(err, visiting)),
            ),
            Type::Tuple(elems) => Type::Tuple(
                elems
                    .iter()
                    .map(|e| Box::new(self.resolve_type_aliases_inner(e, visiting)))
                    .collect(),
            ),
            Type::Concrete {
                name,
                generics,
                traits,
            } => {
                // 注解里的别名在没有声明表时解析成 Concrete；这里同样展开。
                if generics.is_empty()
                    && let Some(target) = self.type_aliases.get(name)
                    && visiting.insert(name.clone())
                {
                    let resolved = self.resolve_type_aliases_inner(target, visiting);
                    visiting.remove(name);
                    return resolved;
                }
                Type::Concrete {
                    name: name.clone(),
                    generics: generics
                        .iter()
                        .map(|g| self.resolve_type_aliases_inner(g, visiting))
                        .collect(),
                    traits: traits
                        .iter()
                        .map(|t| self.resolve_type_aliases_inner(t, visiting))
                        .collect(),
                }
            }
            Type::TraitObject {
                trait_name,
                generics,
            } => Type::TraitObject {
                trait_name: trait_name.clone(),
                generics: generics
                    .iter()
                    .map(|g| self.resolve_type_aliases_inner(g, visiting))
                    .collect(),
            },
            Type::Union(members) => Type::Union(
                members
                    .iter()
                    .map(|m| self.resolve_type_aliases_inner(m, visiting))
                    .collect(),
            ),
            Type::ForAll(vars, inner) => Type::ForAll(
                vars.clone(),
                Box::new(self.resolve_type_aliases_inner(inner, visiting)),
            ),
            Type::Arrow(inp, out, row) => Type::Arrow(
                Box::new(self.resolve_type_aliases_inner(inp, visiting)),
                Box::new(self.resolve_type_aliases_inner(out, visiting)),
                row.clone(),
            ),
            Type::Cons(h, t) => Type::Cons(
                Box::new(self.resolve_type_aliases_inner(h, visiting)),
                Box::new(self.resolve_type_aliases_inner(t, visiting)),
            ),
            Type::Tensor {
                dtype,
                shape,
                device,
            } => Type::Tensor {
                dtype: Box::new(self.resolve_type_aliases_inner(dtype, visiting)),
                shape: shape.clone(),
                device: device.clone(),
            },
            Type::Fin(dim) => Type::Fin(dim.clone()),
            other => other.clone(),
        }
    }

    /// Resolve a nominal or built-in `impl` target type header (`Point<T>`, `list<T>`, `int`, etc.).
    pub(super) fn resolve_impl_target_type(
        &self,
        target_type: &str,
        target_generics: &[crate::common::types::TypeHint],
    ) -> Type {
        let gen_tys: Vec<Type> = target_generics
            .iter()
            .map(|h| self.resolve_type_aliases(h.to_type()))
            .collect();
        let lower = target_type.to_lowercase();
        if let Some(dt) = crate::common::DType::from_name(&lower) {
            return Type::from_dtype(dt);
        }
        match lower.as_str() {
            "int" => Type::Int,
            "float" => Type::Float,
            "number" => Type::Union(vec![Type::Int, Type::Float]),
            "string" => Type::String,
            "bytes" => Type::Bytes,
            "char" => Type::Char,
            "bool" => Type::Bool,
            "nil" => Type::Nil,
            "context" => Type::Context,
            "tcp_listener" | "tcplistener" => Type::TcpListener,
            "tcp_stream" | "tcpstream" => Type::TcpStream,
            "tls_listener" | "tlslistener" => Type::TlsListener,
            "tls_stream" | "tlsstream" => Type::TlsStream,
            "compute_dag" | "computedag" => Type::ComputeDag,
            "kv_allocator" | "kvallocator" => Type::KVAllocator,
            "memory_pool" | "memorypool" => Type::MemoryPool,
            "process_group" | "processgroup" => Type::ProcessGroup,
            "trace_profiler" | "traceprofiler" => Type::TraceProfiler,
            "checked_path" | "checkedpath" => Type::CheckedPath,
            "gpu_kernel" | "gpukernel" => Type::GpuKernel(None),
            "list" => {
                Type::List(Box::new(gen_tys.into_iter().next().unwrap_or_else(|| {
                    Type::TypeVar(TypeVarId::Rigid("_elem".to_string()))
                })))
            }
            "dict" => {
                let mut it = gen_tys.into_iter();
                let k = it.next().unwrap_or(Type::String);
                let v = it
                    .next()
                    .unwrap_or_else(|| Type::TypeVar(TypeVarId::Rigid("_val".to_string())));
                Type::Dict(Box::new(k), Box::new(v))
            }
            "channel" => {
                Type::Channel(Box::new(gen_tys.into_iter().next().unwrap_or_else(|| {
                    Type::TypeVar(TypeVarId::Rigid("_elem".to_string()))
                })))
            }
            "task_handle" | "taskhandle" => Type::TaskHandle(Box::new(
                gen_tys
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| Type::TypeVar(TypeVarId::Rigid("_elem".to_string()))),
            )),
            "tensor" => Type::any_tensor(),
            "dyntensor" | "dyn_tensor" => Type::DynTensor,
            _ => {
                if let Some(aliased) = self.type_aliases.get(target_type) {
                    return self.resolve_type_aliases(aliased);
                }
                Type::Concrete {
                    name: target_type.to_string(),
                    generics: gen_tys,
                    traits: Vec::new(),
                }
            }
        }
    }

    /// Replace `Self` references inside trait/impl method signatures with `self_ty`.
    pub(super) fn substitute_self_type(ty: &Type, self_ty: &Type) -> Type {
        match ty {
            Type::Trait { name, generics } if name == "Self" && generics.is_empty() => {
                self_ty.clone()
            }
            Type::Concrete { name, generics, .. } if name == "Self" && generics.is_empty() => {
                self_ty.clone()
            }
            Type::TypeVar(TypeVarId::Rigid(s)) if s == "Self" => self_ty.clone(),
            Type::List(e) => Type::List(Box::new(Self::substitute_self_type(e, self_ty))),
            Type::Channel(e) => Type::Channel(Box::new(Self::substitute_self_type(e, self_ty))),
            Type::TaskHandle(e) => {
                Type::TaskHandle(Box::new(Self::substitute_self_type(e, self_ty)))
            }
            Type::Dict(k, v) => Type::Dict(
                Box::new(Self::substitute_self_type(k, self_ty)),
                Box::new(Self::substitute_self_type(v, self_ty)),
            ),
            Type::Result_(ok, err) => Type::Result_(
                Box::new(Self::substitute_self_type(ok, self_ty)),
                Box::new(Self::substitute_self_type(err, self_ty)),
            ),
            Type::Tuple(elems) => Type::Tuple(
                elems
                    .iter()
                    .map(|e| Box::new(Self::substitute_self_type(e, self_ty)))
                    .collect(),
            ),
            Type::Cons(h, t) => Type::Cons(
                Box::new(Self::substitute_self_type(h, self_ty)),
                Box::new(Self::substitute_self_type(t, self_ty)),
            ),
            Type::Union(ms) => Type::Union(
                ms.iter()
                    .map(|m| Self::substitute_self_type(m, self_ty))
                    .collect(),
            ),
            Type::Trait { name, generics } => Type::Trait {
                name: name.clone(),
                generics: generics
                    .iter()
                    .map(|g| Self::substitute_self_type(g, self_ty))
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
                    .map(|g| Self::substitute_self_type(g, self_ty))
                    .collect(),
                traits: traits
                    .iter()
                    .map(|t| Self::substitute_self_type(t, self_ty))
                    .collect(),
            },
            Type::TraitObject {
                trait_name,
                generics,
            } => Type::TraitObject {
                trait_name: trait_name.clone(),
                generics: generics
                    .iter()
                    .map(|g| Self::substitute_self_type(g, self_ty))
                    .collect(),
            },
            Type::Arrow(i, o, r) => Type::Arrow(
                Box::new(Self::substitute_self_type(i, self_ty)),
                Box::new(Self::substitute_self_type(o, self_ty)),
                r.clone(),
            ),
            Type::ForAll(vars, inner) => Type::ForAll(
                vars.clone(),
                Box::new(Self::substitute_self_type(inner, self_ty)),
            ),
            Type::Tensor {
                dtype,
                shape,
                device,
            } => Type::Tensor {
                dtype: Box::new(Self::substitute_self_type(dtype, self_ty)),
                shape: shape.clone(),
                device: device.clone(),
            },
            Type::Fin(dim) => Type::Fin(dim.clone()),
            other => other.clone(),
        }
    }
}
