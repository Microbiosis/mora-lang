//! Neutral, read-only-by-convention conclusions produced by type checking.
//!
//! This module contains data only: it never reads a HIR tree, runs inference, or
//! depends on `hir`/`typeck`. The container is generic over its node key `K` so the
//! neutral layer never names a HIR identity type: `hir` specializes it with its
//! sealed `NodeIdRef`, and no other crate module can mint that handle. Producers
//! write conclusions once; consumers such as lowering and LSP query them by node key
//! or by stable declaration keys.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::hash::Hash;
use std::sync::Arc;

use crate::common::ids::{SymbolId, SymbolTable};
use crate::common::kernel_ir::KernelProgram;
use crate::common::nominal_registry::NominalRegistry;
use crate::common::span::SourceSpan;
use crate::common::types::{
    DeviceId, DeviceType, EffectRow, EffectRowId, EnumTypeDef, NominalId, ShapeId, ShapeType,
    StructTypeDef, Type, TypeArena, TypeId,
};
use crate::common::{BinaryOp, DType};

/// Owner evidence for a resolved method call.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MethodOwner {
    Inherent,
    Trait(String),
    External,
}

/// Checked member selected by the checker's dispatch chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MethodMember {
    Method,
    Field,
}

/// A method-call or field resolution produced by the checker's dispatch chain.
#[derive(Debug, Clone, PartialEq)]
pub struct MethodResolution {
    pub receiver: TypeId,
    pub method: SymbolId,
    pub owner: MethodOwner,
    pub member: MethodMember,
    /// Exact effect-row declaration selected for a registered method call.
    /// External members have no user method effect row.
    pub method_effect_key: Option<MethodEffectKey>,
    /// Whether the checker found a builtin method signature for this resolution.
    /// Lowering consumes this evidence instead of consulting the checker registry.
    pub has_builtin_signature: bool,
}

/// Receiver surface that produced a trait method resolution.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TraitDispatchSurface {
    Concrete,
    StaticTrait { contract_trait: String },
}

impl TraitDispatchSurface {
    pub(crate) fn for_receiver(receiver: &Type) -> Self {
        match receiver {
            Type::Trait { name, .. }
            | Type::TraitObject {
                trait_name: name, ..
            } => Self::StaticTrait {
                contract_trait: name.clone(),
            },
            _ => Self::Concrete,
        }
    }
}

/// Trait implementation evidence for a resolved method call.
#[derive(Debug, Clone, PartialEq)]
pub struct TraitResolution {
    pub receiver: TypeId,
    pub trait_name: SymbolId,
    pub method: SymbolId,
    pub surface: TraitDispatchSurface,
}

impl TraitResolution {
    pub(crate) fn matches_method_resolution(
        &self,
        arena: &TypeArena,
        symbols: &SymbolTable,
        resolution: &MethodResolution,
        trait_name: &str,
    ) -> bool {
        symbols.resolve(self.trait_name) == trait_name
            && self.method == resolution.method
            && self.receiver == resolution.receiver
            && self.surface
                == TraitDispatchSurface::for_receiver(arena.resolve(resolution.receiver))
    }
}

/// Stable declaration key for an inferred or declared method return type.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MethodReturnKey {
    pub target: String,
    pub method: String,
    pub trait_name: Option<String>,
    pub impl_key: String,
}

/// Identity of one impl method. The plain trait/target/method tuple is
/// insufficient because distinct generic instantiations may share all three.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImplMethodKey {
    pub trait_name: String,
    pub target_type: String,
    pub method: String,
    pub impl_key: String,
}

impl ImplMethodKey {
    pub fn inherent(target_type: &str, method: &str, impl_key: &str) -> Self {
        Self {
            trait_name: String::new(),
            target_type: target_type.to_string(),
            method: method.to_string(),
            impl_key: impl_key.to_string(),
        }
    }

    pub fn trait_impl(trait_name: &str, target_type: &str, method: &str, impl_key: &str) -> Self {
        Self {
            trait_name: trait_name.to_string(),
            target_type: target_type.to_string(),
            method: method.to_string(),
            impl_key: impl_key.to_string(),
        }
    }
}

/// Declaration key for an inferred or exported method effect row.
///
/// Explicit and inherent methods use the same canonical impl identity as
/// coherence and signatures. Trait declaration methods have no impl identity
/// until their rows are projected onto a concrete impl declaration.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MethodEffectKey {
    Impl(ImplMethodKey),
    TraitDefault { trait_name: String, method: String },
}

impl MethodEffectKey {
    pub fn trait_default(trait_name: &str, method: &str) -> Self {
        Self::TraitDefault {
            trait_name: trait_name.to_string(),
            method: method.to_string(),
        }
    }
}

/// Explicit conversion forms currently represented by HIR method/coercion nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CastKind {
    As,
    ToInt,
    ToFloat,
    ToDType,
    ToDevice,
    DynTrait,
}

impl CastKind {
    /// Candidate conversion methods. Callers must still require dispatch evidence.
    pub(crate) fn from_method(method: &str) -> Option<Self> {
        match method {
            "to_int" => Some(Self::ToInt),
            "to_float" => Some(Self::ToFloat),
            "to_dtype" | "to" => Some(Self::ToDType),
            "to_device" => Some(Self::ToDevice),
            _ => None,
        }
    }
}

/// A checked explicit conversion conclusion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CastConclusion {
    pub source: TypeId,
    pub target: TypeId,
    pub kind: CastKind,
    /// Numeric conversions always carry a resolved plan. Non-numeric casts use `None`.
    pub plan: Option<crate::common::CastPlan>,
}

/// Source-level constant value without a source position.
#[derive(Debug, Clone, PartialEq)]
pub enum ConstantValue {
    String(String),
    Bytes(Vec<u8>),
    Char(char),
    Int(i64),
    Float(f64),
    TypedInt(i128, DType),
    TypedFloat(f64, DType),
    Bool(bool),
    Nil,
}

/// A literal's constant value and its checked type.
#[derive(Debug, Clone, PartialEq)]
pub struct ConstantConclusion {
    pub value: ConstantValue,
    pub ty: TypeId,
}

/// Static tensor metadata witness recovered from a solved expression type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TensorWitness {
    pub dtype: TypeId,
    pub shape: ShapeId,
    pub device: DeviceId,
}

/// Checked tensor operation selected by the domain rule owner.
#[derive(Debug, Clone, PartialEq)]
pub enum TensorLoweringOperation {
    /// A tensor value with no operation-specific lowering rule.
    Value,
    /// A tensor-producing arithmetic binary operator.
    Binary { op: BinaryOp },
    /// A tensor-producing method call.
    Method { method: String },
    /// A tensor slice expression.
    Slice,
}

/// Fail-closed validation errors for neutral tensor lowering evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TensorEvidenceError {
    WitnessOnNonTensor,
    WitnessMismatch,
    PlanResultMismatch,
    PlanOperationMismatch,
    PlanOperandsMismatch,
    MissingOperandType(&'static str),
    RuleMismatch(String),
    RuleResultMismatch { checked: String, ruled: String },
    NoApplicableBinaryRule,
}

impl std::fmt::Display for TensorEvidenceError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WitnessOnNonTensor => {
                formatter.write_str("tensor witness is attached to a non-tensor expression type")
            }
            Self::WitnessMismatch => formatter
                .write_str("tensor witness metadata does not match the checked tensor type"),
            Self::PlanResultMismatch => {
                formatter.write_str("tensor lowering plan result does not match its tensor witness")
            }
            Self::PlanOperationMismatch => formatter
                .write_str("tensor lowering plan operation does not match the HIR expression"),
            Self::PlanOperandsMismatch => formatter
                .write_str("tensor lowering plan operands do not match the checked operand types"),
            Self::MissingOperandType(side) => {
                write!(formatter, "tensor binary {side} operand type is missing")
            }
            Self::RuleMismatch(message) => formatter.write_str(message),
            Self::RuleResultMismatch { checked, ruled } => write!(
                formatter,
                "tensor lowering plan result '{checked}' does not match rule result '{ruled}'"
            ),
            Self::NoApplicableBinaryRule => {
                formatter.write_str("tensor lowering plan has no applicable binary rule")
            }
        }
    }
}

/// Validate tensor metadata against the checked expression type.
pub fn validate_tensor_witness(
    arena: &TypeArena,
    ty: TypeId,
    witness: &TensorWitness,
) -> Result<(), TensorEvidenceError> {
    let Type::Tensor {
        dtype,
        shape,
        device,
    } = arena.resolve(ty)
    else {
        return Err(TensorEvidenceError::WitnessOnNonTensor);
    };
    if arena.resolve(witness.dtype) != dtype.as_ref()
        || arena.resolve_shape(witness.shape) != shape
        || arena.resolve_device(witness.device) != device
    {
        return Err(TensorEvidenceError::WitnessMismatch);
    }
    Ok(())
}

/// Typed lowering evidence for one tensor-valued expression.
#[derive(Debug, Clone, PartialEq)]
pub struct TensorLoweringPlan {
    pub operation: TensorLoweringOperation,
    pub result: TensorWitness,
    /// Checked operand identities for a binary tensor operation.
    pub operands: Option<(TypeId, TypeId)>,
}

/// Validate the neutral structural evidence consumed by MIR lowering.
///
/// Domain shape-rule validation remains in `typeck`; producers call this before
/// recording a plan, and consumers call it without depending on the checker.
pub fn validate_tensor_lowering_plan(
    arena: &TypeArena,
    ty: TypeId,
    witness: &TensorWitness,
    plan: &TensorLoweringPlan,
    expected_operation: &TensorLoweringOperation,
    expected_operands: Option<(TypeId, TypeId)>,
) -> Result<(), TensorEvidenceError> {
    validate_tensor_witness(arena, ty, witness)?;
    if &plan.result != witness {
        return Err(TensorEvidenceError::PlanResultMismatch);
    }
    if &plan.operation != expected_operation {
        return Err(TensorEvidenceError::PlanOperationMismatch);
    }
    if plan.operands != expected_operands {
        return Err(TensorEvidenceError::PlanOperandsMismatch);
    }
    Ok(())
}

/// Neutral projection of one macro expansion frame.
///
/// Call-site and definition-site provenance are source-aware: a neutral consumer can
/// map them back to a concrete source text and byte range without re-parsing.
#[derive(Debug, Clone, PartialEq)]
pub struct MacroProvenance {
    pub expansion: u32,
    pub macro_name: String,
    pub call_site: SourceSpan,
    pub def_site: SourceSpan,
    pub parent: Option<u32>,
}

/// Declaration category carried by a module export conclusion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportKind {
    Value,
    Function,
    Struct,
    Enum,
    Trait,
    Impl,
    Kernel,
    Macro,
    Effect,
    TypeAlias,
}

/// A compile-time module export decision.
#[derive(Debug, Clone, PartialEq)]
pub struct ModuleExportConclusion<K> {
    pub node: K,
    pub names: Vec<SymbolId>,
    pub kind: ExportKind,
}

/// Static producer/callsite evidence for one declared result table.
///
/// `source` is the repository-relative production file that owns the callsite and
/// `callsites` is the exact number of occurrences of `callsite` in that file, so the
/// census can be verified against real source instead of trusting a hand-written list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProducerEvidence {
    pub producer: &'static str,
    pub source: &'static str,
    pub callsite: &'static str,
    pub callsites: usize,
}

/// Declares every result table exactly once and derives both the container fields and
/// the producer census from that single declaration.
///
/// A table cannot exist without a census entry, and a census entry cannot exist
/// without a table: adding a field automatically adds its producer evidence.
macro_rules! typeck_result_tables {
    (
        node_tables {
            $(
                $node_field:ident : $node_value:ty
                    => ($node_producer:literal, $node_source:literal, $node_callsite:literal, $node_count:literal);
            )*
        }
        decl_tables {
            $(
                $decl_field:ident : $decl_key:ty => $decl_value:ty
                    => ($decl_producer:literal, $decl_source:literal, $decl_callsite:literal, $decl_count:literal);
            )*
        }
        registries {
            $(
                $registry_field:ident : $registry_ty:ty
                    => ($registry_producer:literal, $registry_source:literal, $registry_callsite:literal, $registry_count:literal);
            )*
        }
    ) => {
        /// Neutral conclusion container for one checked program.
        ///
        /// `K` is the node identity key; `hir` specializes it with its sealed
        /// `NodeIdRef`. Node tables (`HashMap<K, TypeId>`, `HashMap<K, EffectRowId>`,
        /// and ID-bearing conclusion structs) resolve against the owned `TypeArena`
        /// and `SymbolTable`. Tables keyed by a stable declaration key do not depend on `K`.
        pub struct TypeckResults<K: Eq + Hash> {
            arena: TypeArena,
            symbols: SymbolTable,
            $( $node_field: HashMap<K, $node_value>, )*
            $( $decl_field: HashMap<$decl_key, $decl_value>, )*
            $( pub $registry_field: $registry_ty, )*
        }

        impl<K: Eq + Hash> Default for TypeckResults<K> {
            fn default() -> Self {
                Self::with_arena(TypeArena::new(), SymbolTable::new())
            }
        }

        impl<K: Eq + Hash> fmt::Debug for TypeckResults<K> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct("TypeckResults")
                    .field("total_entries", &self.total_entries())
                    .finish()
            }
        }

        /// Complete table inventory and the production callsites that populate it.
        ///
        /// The census is deliberately static evidence rather than table length: a tiny
        /// program legitimately leaves macro/kernel/nominal tables empty.
        pub const PRODUCER_CENSUS: &[(&str, ProducerEvidence)] = &[
            $(
                (
                    stringify!($node_field),
                    ProducerEvidence {
                        producer: $node_producer,
                        source: $node_source,
                        callsite: $node_callsite,
                        callsites: $node_count,
                    },
                ),
            )*
            $(
                (
                    stringify!($decl_field),
                    ProducerEvidence {
                        producer: $decl_producer,
                        source: $decl_source,
                        callsite: $decl_callsite,
                        callsites: $decl_count,
                    },
                ),
            )*
            $(
                (
                    stringify!($registry_field),
                    ProducerEvidence {
                        producer: $registry_producer,
                        source: $registry_source,
                        callsite: $registry_callsite,
                        callsites: $registry_count,
                    },
                ),
            )*
        ];

        impl<K: Eq + Hash> TypeckResults<K> {
            pub fn new() -> Self {
                Self::default()
            }

            pub fn with_arena(arena: TypeArena, symbols: SymbolTable) -> Self {
                Self {
                    arena,
                    symbols,
                    $( $node_field: HashMap::new(), )*
                    $( $decl_field: HashMap::new(), )*
                    $( $registry_field: Default::default(), )*
                }
            }

            /// Static evidence for every declared table, independent of program size.
            pub fn producer_census(&self) -> BTreeMap<&'static str, ProducerEvidence> {
                PRODUCER_CENSUS.iter().copied().collect()
            }

            pub fn total_entries(&self) -> usize {
                0 $( + self.$node_field.len() )* $( + self.$decl_field.len() )*
                    $( + self.$registry_field.len() )*
            }
        }
    };
}

typeck_result_tables! {
    node_tables {
        expr_types: TypeId
            => ("typeck::core::finish::build_output", "src/typeck/core/finish.rs", "results.insert_expr_type_id(", 1);
        bindings: TypeId
            => ("typeck::core::finish::build_output", "src/typeck/core/finish.rs", "results.insert_binding_id(", 1);
        expr_effects: EffectRowId
            => ("typeck::core::finish::build_output", "src/typeck/core/finish.rs", "results.insert_expr_effect(", 1);
        method_resolutions: MethodResolution
            => ("typeck::core::finish::build_output", "src/typeck/core/finish.rs", "results.insert_method_resolution(", 1);
        trait_resolutions: TraitResolution
            => ("typeck::core::finish::build_output", "src/typeck/core/finish.rs", "results.insert_trait_resolution(", 1);
        cast_conclusions: CastConclusion
            => ("typeck::core::finish::build_output", "src/typeck/core/finish.rs", "results.insert_cast_conclusion(", 1);
        constant_conclusions: ConstantConclusion
            => ("typeck::elaborate::populate_result_tables", "src/typeck/elaborate.rs", "results.insert_constant_conclusion(", 2);
        tensor_witnesses: TensorWitness
            => ("typeck::elaborate::populate_result_tables", "src/typeck/elaborate.rs", "results.insert_tensor_witness(", 1);
        tensor_lowering_plans: TensorLoweringPlan
            => ("typeck::rules::tensor::emit_lowering_plan", "src/typeck/rules/tensor.rs", "results.insert_tensor_lowering_plan(", 1);
        macro_provenance: MacroProvenance
            => ("typeck::elaborate::populate_result_tables", "src/typeck/elaborate.rs", "results.insert_macro_provenance(", 1);
        module_exports: ModuleExportConclusion<K>
            => ("typeck::elaborate::populate_result_tables", "src/typeck/elaborate.rs", "results.insert_module_export(", 1);
        compiled_kernels: Arc<KernelProgram>
            => ("typeck::core::finish::build_output", "src/typeck/core/finish.rs", "results.insert_compiled_kernel(", 1);
    }
    decl_tables {
        fn_return_types: SymbolId => TypeId
            => ("typeck::core::finish::build_output", "src/typeck/core/finish.rs", "results.insert_fn_return_type(", 1);
        method_return_types: MethodReturnKey => TypeId
            => ("typeck::core::finish::build_output", "src/typeck/core/finish.rs", "results.insert_method_return_type(", 1);
        method_effect_rows: MethodEffectKey => EffectRowId
            => ("typeck::core::finish::build_output", "src/typeck/core/finish.rs", "results.insert_method_effect_row(", 3);
    }
    registries {
        struct_defs: NominalRegistry<StructTypeDef>
            => ("typeck::elaborate::populate_result_tables", "src/typeck/elaborate.rs", "results.struct_defs.insert(", 1);
        enum_defs: NominalRegistry<EnumTypeDef>
            => ("typeck::elaborate::populate_result_tables", "src/typeck/elaborate.rs", "results.enum_defs.insert(", 1);
    }
}

impl<K: Eq + Hash> TypeckResults<K> {
    pub fn arena(&self) -> &TypeArena {
        &self.arena
    }

    pub fn arena_mut(&mut self) -> &mut TypeArena {
        &mut self.arena
    }

    pub fn symbols(&self) -> &SymbolTable {
        &self.symbols
    }

    pub fn symbols_mut(&mut self) -> &mut SymbolTable {
        &mut self.symbols
    }

    pub fn resolve_type(&self, id: TypeId) -> &Type {
        self.arena.resolve(id)
    }

    pub fn resolve_shape(&self, id: ShapeId) -> &ShapeType {
        self.arena.resolve_shape(id)
    }

    pub fn resolve_device(&self, id: DeviceId) -> &DeviceType {
        self.arena.resolve_device(id)
    }

    pub fn resolve_effect_row(&self, id: EffectRowId) -> &EffectRow {
        self.arena.resolve_effect_row(id)
    }

    pub fn resolve_symbol(&self, id: SymbolId) -> &str {
        self.symbols.resolve(id)
    }

    /// Interned nominal identity for a declared symbol name, when present.
    pub fn nominal_id(&self, name: &str) -> Option<NominalId> {
        let symbol = self.symbols.lookup(name)?;
        self.arena.nominal_id(symbol)
    }

    /// Source name attached to an interned nominal identity.
    pub fn resolve_nominal(&self, id: NominalId) -> &str {
        self.symbols.resolve(self.arena.resolve_nominal(id))
    }

    pub fn insert_expr_type(&mut self, id: K, ty: Type) -> Option<Type> {
        let ty_id = self.arena.intern(ty);
        self.expr_types
            .insert(id, ty_id)
            .map(|previous| self.arena.resolve(previous).clone())
    }

    pub(crate) fn insert_expr_type_id(&mut self, id: K, ty_id: TypeId) -> Option<TypeId> {
        self.expr_types.insert(id, ty_id)
    }

    pub fn expr_type_id(&self, id: K) -> Option<TypeId> {
        self.expr_types.get(&id).copied()
    }

    pub fn expr_type(&self, id: K) -> Option<&Type> {
        self.expr_type_id(id).map(|ty| self.resolve_type(ty))
    }

    #[cfg(test)]
    pub(crate) fn insert_binding(&mut self, id: K, ty: Type) -> Option<Type> {
        let ty_id = self.arena.intern(ty);
        self.bindings
            .insert(id, ty_id)
            .map(|previous| self.arena.resolve(previous).clone())
    }

    pub(crate) fn insert_binding_id(&mut self, id: K, ty_id: TypeId) -> Option<TypeId> {
        self.bindings.insert(id, ty_id)
    }

    pub fn binding_id(&self, id: K) -> Option<TypeId> {
        self.bindings.get(&id).copied()
    }

    pub fn binding(&self, id: K) -> Option<&Type> {
        self.binding_id(id).map(|ty| self.resolve_type(ty))
    }

    pub(crate) fn insert_fn_return_type(&mut self, name: String, ty: Type) -> Option<Type> {
        let sym = self.symbols.intern(&name);
        let ty_id = self.arena.intern(ty);
        self.fn_return_types
            .insert(sym, ty_id)
            .map(|previous| self.arena.resolve(previous).clone())
    }

    pub fn fn_return_type_id(&self, sym: SymbolId) -> Option<TypeId> {
        self.fn_return_types.get(&sym).copied()
    }

    pub fn fn_return_type(&self, name: &str) -> Option<&Type> {
        self.symbols
            .lookup(name)
            .and_then(|sym| self.fn_return_type_id(sym))
            .map(|ty| self.resolve_type(ty))
    }

    pub fn fn_return_types(&self) -> impl Iterator<Item = (&str, &Type)> {
        self.fn_return_types
            .iter()
            .map(|(&sym, &ty)| (self.resolve_symbol(sym), self.resolve_type(ty)))
    }

    pub(crate) fn insert_method_return_type(
        &mut self,
        key: MethodReturnKey,
        ty: Type,
    ) -> Option<Type> {
        let ty_id = self.arena.intern(ty);
        self.method_return_types
            .insert(key, ty_id)
            .map(|previous| self.arena.resolve(previous).clone())
    }

    pub fn method_return_type(&self, key: &MethodReturnKey) -> Option<&Type> {
        self.method_return_types
            .get(key)
            .map(|&ty| self.resolve_type(ty))
    }

    pub(crate) fn insert_expr_effect(&mut self, id: K, row: EffectRow) -> Option<EffectRow> {
        let row_id = self.arena.intern_effect_row(row);
        self.expr_effects
            .insert(id, row_id)
            .map(|previous| self.arena.resolve_effect_row(previous).clone())
    }

    pub fn expr_effect_id(&self, id: K) -> Option<EffectRowId> {
        self.expr_effects.get(&id).copied()
    }

    pub fn expr_effect(&self, id: K) -> Option<&EffectRow> {
        self.expr_effect_id(id)
            .map(|row| self.resolve_effect_row(row))
    }

    /// Impl methods and inherited trait-default projections use the canonical
    /// impl identity; trait-default declarations keep their own declaration key.
    /// Imported declarations use the same keys as their exported conclusions.
    pub(crate) fn insert_method_effect_row(
        &mut self,
        key: MethodEffectKey,
        row: EffectRow,
    ) -> Option<EffectRow> {
        let row_id = self.arena.intern_effect_row(row);
        self.method_effect_rows
            .insert(key, row_id)
            .map(|previous| self.arena.resolve_effect_row(previous).clone())
    }

    pub fn method_effect_row(&self, key: &MethodEffectKey) -> Option<&EffectRow> {
        self.method_effect_rows
            .get(key)
            .map(|&row| self.resolve_effect_row(row))
    }

    pub fn method_effect_rows(&self) -> impl Iterator<Item = (&MethodEffectKey, &EffectRow)> {
        self.method_effect_rows
            .iter()
            .map(|(key, &row)| (key, self.resolve_effect_row(row)))
    }

    pub fn method_effect_row_for(
        &self,
        trait_name: Option<&str>,
        target: &str,
        method: &str,
    ) -> Option<&EffectRow> {
        self.method_effect_rows
            .iter()
            .find_map(|(key, &row)| match key {
                MethodEffectKey::Impl(key)
                    if key.target_type.eq_ignore_ascii_case(target)
                        && key.method == method
                        && key
                            .trait_name
                            .eq_ignore_ascii_case(trait_name.unwrap_or_default()) =>
                {
                    Some(self.resolve_effect_row(row))
                }
                _ => None,
            })
    }

    pub fn has_method_effect_row(
        &self,
        trait_name: Option<&str>,
        target: &str,
        method: &str,
    ) -> bool {
        self.method_effect_row_for(trait_name, target, method)
            .is_some()
    }

    pub(crate) fn insert_method_resolution(
        &mut self,
        id: K,
        resolution: MethodResolution,
    ) -> Option<MethodResolution> {
        self.method_resolutions.insert(id, resolution)
    }

    pub fn method_resolution(&self, id: K) -> Option<&MethodResolution> {
        self.method_resolutions.get(&id)
    }

    pub(crate) fn insert_trait_resolution(
        &mut self,
        id: K,
        resolution: TraitResolution,
    ) -> Option<TraitResolution> {
        self.trait_resolutions.insert(id, resolution)
    }

    pub fn trait_resolution(&self, id: K) -> Option<&TraitResolution> {
        self.trait_resolutions.get(&id)
    }

    pub(crate) fn insert_cast_conclusion(
        &mut self,
        id: K,
        conclusion: CastConclusion,
    ) -> Option<CastConclusion> {
        self.cast_conclusions.insert(id, conclusion)
    }

    pub fn cast_conclusion(&self, id: K) -> Option<&CastConclusion> {
        self.cast_conclusions.get(&id)
    }

    pub(crate) fn insert_constant_conclusion(
        &mut self,
        id: K,
        conclusion: ConstantConclusion,
    ) -> Option<ConstantConclusion> {
        self.constant_conclusions.insert(id, conclusion)
    }

    pub fn constant_conclusion(&self, id: K) -> Option<&ConstantConclusion> {
        self.constant_conclusions.get(&id)
    }

    pub(crate) fn insert_tensor_witness(
        &mut self,
        id: K,
        witness: TensorWitness,
    ) -> Option<TensorWitness> {
        self.tensor_witnesses.insert(id, witness)
    }

    pub fn tensor_witness(&self, id: K) -> Option<&TensorWitness> {
        self.tensor_witnesses.get(&id)
    }

    pub(crate) fn insert_tensor_lowering_plan(
        &mut self,
        id: K,
        plan: TensorLoweringPlan,
    ) -> Option<TensorLoweringPlan> {
        self.tensor_lowering_plans.insert(id, plan)
    }

    pub fn tensor_lowering_plan(&self, id: K) -> Option<&TensorLoweringPlan> {
        self.tensor_lowering_plans.get(&id)
    }

    pub(crate) fn insert_macro_provenance(
        &mut self,
        id: K,
        provenance: MacroProvenance,
    ) -> Option<MacroProvenance> {
        self.macro_provenance.insert(id, provenance)
    }

    pub fn macro_provenance(&self, id: K) -> Option<&MacroProvenance> {
        self.macro_provenance.get(&id)
    }

    pub(crate) fn insert_module_export(
        &mut self,
        id: K,
        conclusion: ModuleExportConclusion<K>,
    ) -> Option<ModuleExportConclusion<K>> {
        self.module_exports.insert(id, conclusion)
    }

    pub fn module_export(&self, id: K) -> Option<&ModuleExportConclusion<K>> {
        self.module_exports.get(&id)
    }

    pub(crate) fn insert_compiled_kernel(
        &mut self,
        id: K,
        kernel: Arc<KernelProgram>,
    ) -> Option<Arc<KernelProgram>> {
        self.compiled_kernels.insert(id, kernel)
    }

    pub fn compiled_kernel(&self, id: K) -> Option<&Arc<KernelProgram>> {
        self.compiled_kernels.get(&id)
    }

    pub fn expr_type_count(&self) -> usize {
        self.expr_types.len()
    }

    pub fn kernel_count(&self) -> usize {
        self.compiled_kernels.len()
    }

    /// Test-support-only mutation hook for fail-closed lowering probes.
    ///
    /// Production consumers keep the neutral contract read-only; integration
    /// tests reach this crate-private hook through `test_support`.
    pub(crate) fn clear_table_for_test(&mut self, table: &str) {
        match table {
            "method_resolutions" => self.method_resolutions.clear(),
            "trait_resolutions" => self.trait_resolutions.clear(),
            "cast_conclusions" => self.cast_conclusions.clear(),
            "constant_conclusions" => self.constant_conclusions.clear(),
            "tensor_witnesses" => self.tensor_witnesses.clear(),
            "tensor_lowering_plans" => self.tensor_lowering_plans.clear(),
            "expr_effects" => self.expr_effects.clear(),
            "method_effect_rows" => self.method_effect_rows.clear(),
            "compiled_kernels" => self.compiled_kernels.clear(),
            _ => panic!("unknown TypeckResults table '{table}'"),
        }
    }

    /// Test-support-only mutation hook that drops exactly one declaration row.
    ///
    /// Table-wide clearing cannot isolate the trait-default projection from the
    /// trait-default declaration row, so fail-closed probes for an inherited
    /// default method need key-level removal.
    pub(crate) fn clear_method_effect_row_for_test(&mut self, key: &MethodEffectKey) {
        self.method_effect_rows.remove(key);
    }

    pub(crate) fn clear_method_builtin_signature_for_test(&mut self, id: K) {
        if let Some(resolution) = self.method_resolutions.get_mut(&id) {
            resolution.has_builtin_signature = false;
        }
    }

    pub(crate) fn clear_cast_plans_for_test(&mut self) {
        for cast in self.cast_conclusions.values_mut() {
            cast.plan = None;
        }
    }

    pub(crate) fn set_cast_plan_for_test(&mut self, id: K, plan: crate::common::CastPlan) {
        let cast = self
            .cast_conclusions
            .get_mut(&id)
            .expect("cast conclusion exists for fail-closed test");
        cast.plan = Some(plan);
    }

    pub(crate) fn insert_cast_conclusion_for_test(&mut self, id: K, cast: CastConclusion) {
        let _ = self.insert_cast_conclusion(id, cast);
    }
}
