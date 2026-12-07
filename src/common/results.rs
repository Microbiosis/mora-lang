//! Neutral, read-only-by-convention conclusions produced by type checking.
//!
//! This module contains data only: it never reads a HIR tree, runs inference, or
//! depends on `hir`/`typeck`. Producers write conclusions once; consumers such as
//! lowering and LSP query them by `NodeIdRef` or stable declaration keys.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::common::DType;
use crate::common::Span;
use crate::common::ids::NodeIdRef;
use crate::common::kernel_ir::KernelProgram;
use crate::common::nominal_registry::NominalRegistry;
use crate::common::types::{DeviceType, EffectRow, EnumTypeDef, ShapeType, StructTypeDef, Type};

/// Owner evidence for a resolved method call.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MethodOwner {
    Inherent,
    Trait(String),
    External,
}

/// A method call resolution produced by the checker's dispatch chain.
#[derive(Debug, Clone, PartialEq)]
pub struct MethodResolution {
    pub receiver: Type,
    pub method: String,
    pub owner: MethodOwner,
}

/// Trait implementation evidence for a resolved method call.
#[derive(Debug, Clone, PartialEq)]
pub struct TraitResolution {
    pub receiver: Type,
    pub trait_name: String,
    pub method: String,
}

/// Stable declaration key for an inferred or declared method return type.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MethodReturnKey {
    pub target: String,
    pub method: String,
    pub trait_name: Option<String>,
}

/// Explicit conversion forms currently represented by HIR method/coercion nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CastKind {
    ToInt,
    ToFloat,
    ToDType,
    ToDevice,
    DynTrait,
}

/// A checked explicit conversion conclusion.
#[derive(Debug, Clone, PartialEq)]
pub struct CastConclusion {
    pub source: Type,
    pub target: Type,
    pub kind: CastKind,
}

/// Source-level constant value without a source position.
#[derive(Debug, Clone, PartialEq)]
pub enum ConstantValue {
    String(String),
    Bytes(Vec<u8>),
    Char(char),
    Int(i64),
    Float(f64),
    TypedInt(i64, DType),
    TypedFloat(f64, DType),
    Bool(bool),
    Nil,
}

/// A literal's constant value and its checked type.
#[derive(Debug, Clone, PartialEq)]
pub struct ConstantConclusion {
    pub value: ConstantValue,
    pub ty: Type,
}

/// Static tensor metadata witness recovered from a solved expression type.
#[derive(Debug, Clone, PartialEq)]
pub struct TensorWitness {
    pub dtype: Type,
    pub shape: ShapeType,
    pub device: DeviceType,
}

/// Neutral projection of one macro expansion frame.
#[derive(Debug, Clone, PartialEq)]
pub struct MacroProvenance {
    pub expansion: u32,
    pub macro_name: String,
    pub call_site: Span,
    pub def_site: Span,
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
pub struct ModuleExportConclusion {
    pub node: NodeIdRef,
    pub names: Vec<String>,
    pub kind: ExportKind,
}

/// Static producer/callsite evidence for one declared result table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProducerEvidence {
    pub producer: &'static str,
    pub callsite: &'static str,
    pub callsites: usize,
}

/// Complete table inventory and the production callsites that populate it.
///
/// The census is deliberately static evidence rather than table length: a tiny
/// program legitimately leaves macro/kernel/nominal tables empty.
pub const PRODUCER_CENSUS: &[(&str, ProducerEvidence)] = &[
    (
        "expr_types",
        ProducerEvidence {
            producer: "typeck::hir_hm::env::Inferencer::finish",
            callsite: "results.insert_expr_type(",
            callsites: 1,
        },
    ),
    (
        "bindings",
        ProducerEvidence {
            producer: "typeck::hir_hm::env::Inferencer::finish",
            callsite: "results.insert_binding(",
            callsites: 1,
        },
    ),
    (
        "fn_return_types",
        ProducerEvidence {
            producer: "typeck::hir_hm::env::Inferencer::finish",
            callsite: "results.insert_fn_return_type(",
            callsites: 1,
        },
    ),
    (
        "method_return_types",
        ProducerEvidence {
            producer: "typeck::hir_hm::env::Inferencer::finish",
            callsite: "results.insert_method_return_type(",
            callsites: 1,
        },
    ),
    (
        "expr_effects",
        ProducerEvidence {
            producer: "typeck::elaborate::populate_result_tables",
            callsite: "results.insert_expr_effect(",
            callsites: 1,
        },
    ),
    (
        "method_effect_rows",
        ProducerEvidence {
            producer: "typeck::hir_hm::env::Inferencer::finish",
            callsite: "results.insert_method_effect_row(",
            callsites: 1,
        },
    ),
    (
        "method_resolutions",
        ProducerEvidence {
            producer: "typeck::hir_hm::env::Inferencer::finish",
            callsite: "results.insert_method_resolution(",
            callsites: 1,
        },
    ),
    (
        "trait_resolutions",
        ProducerEvidence {
            producer: "typeck::hir_hm::env::Inferencer::finish",
            callsite: "results.insert_trait_resolution(",
            callsites: 1,
        },
    ),
    (
        "cast_conclusions",
        ProducerEvidence {
            producer: "typeck::elaborate::populate_result_tables",
            callsite: "results.insert_cast_conclusion(",
            callsites: 1,
        },
    ),
    (
        "constant_conclusions",
        ProducerEvidence {
            producer: "typeck::elaborate::populate_result_tables",
            callsite: "results.insert_constant_conclusion(",
            callsites: 1,
        },
    ),
    (
        "tensor_witnesses",
        ProducerEvidence {
            producer: "typeck::elaborate::populate_result_tables",
            callsite: "results.insert_tensor_witness(",
            callsites: 1,
        },
    ),
    (
        "macro_provenance",
        ProducerEvidence {
            producer: "typeck::elaborate::populate_result_tables",
            callsite: "results.insert_macro_provenance(",
            callsites: 1,
        },
    ),
    (
        "module_exports",
        ProducerEvidence {
            producer: "typeck::elaborate::populate_result_tables",
            callsite: "results.insert_module_export(",
            callsites: 1,
        },
    ),
    (
        "struct_defs",
        ProducerEvidence {
            producer: "typeck::elaborate::populate_result_tables",
            callsite: "results.struct_defs.insert(",
            callsites: 1,
        },
    ),
    (
        "enum_defs",
        ProducerEvidence {
            producer: "typeck::elaborate::populate_result_tables",
            callsite: "results.enum_defs.insert(",
            callsites: 1,
        },
    ),
    (
        "compiled_kernels",
        ProducerEvidence {
            producer: "typeck::hir_hm::env::Inferencer::finish",
            callsite: "results.insert_compiled_kernel(",
            callsites: 1,
        },
    ),
];

/// Neutral conclusion container for one checked HIR program.
#[derive(Debug, Default)]
pub struct TypeckResults {
    expr_types: HashMap<NodeIdRef, Type>,
    bindings: HashMap<NodeIdRef, Type>,
    fn_return_types: HashMap<String, Type>,
    method_return_types: HashMap<MethodReturnKey, Type>,
    expr_effects: HashMap<NodeIdRef, EffectRow>,
    method_effect_rows: HashMap<(String, String, String), EffectRow>,
    method_resolutions: HashMap<NodeIdRef, MethodResolution>,
    trait_resolutions: HashMap<NodeIdRef, TraitResolution>,
    cast_conclusions: HashMap<NodeIdRef, CastConclusion>,
    constant_conclusions: HashMap<NodeIdRef, ConstantConclusion>,
    tensor_witnesses: HashMap<NodeIdRef, TensorWitness>,
    macro_provenance: HashMap<NodeIdRef, MacroProvenance>,
    module_exports: HashMap<NodeIdRef, ModuleExportConclusion>,
    pub struct_defs: NominalRegistry<StructTypeDef>,
    pub enum_defs: NominalRegistry<EnumTypeDef>,
    compiled_kernels: HashMap<NodeIdRef, Arc<KernelProgram>>,
}

impl TypeckResults {
    pub fn new() -> Self {
        Self::default()
    }

    /// Static evidence for every declared table, independent of program size.
    pub fn producer_census(&self) -> BTreeMap<&'static str, ProducerEvidence> {
        PRODUCER_CENSUS.iter().copied().collect()
    }

    pub fn insert_expr_type(&mut self, id: NodeIdRef, ty: Type) -> Option<Type> {
        self.expr_types.insert(id, ty)
    }

    pub fn expr_type(&self, id: NodeIdRef) -> Option<&Type> {
        self.expr_types.get(&id)
    }

    pub(crate) fn insert_binding(&mut self, id: NodeIdRef, ty: Type) -> Option<Type> {
        self.bindings.insert(id, ty)
    }

    pub fn binding(&self, id: NodeIdRef) -> Option<&Type> {
        self.bindings.get(&id)
    }

    pub(crate) fn insert_fn_return_type(&mut self, name: String, ty: Type) -> Option<Type> {
        self.fn_return_types.insert(name, ty)
    }

    pub fn fn_return_type(&self, name: &str) -> Option<&Type> {
        self.fn_return_types.get(name)
    }

    pub fn fn_return_types(&self) -> impl Iterator<Item = (&str, &Type)> {
        self.fn_return_types
            .iter()
            .map(|(name, ty)| (name.as_str(), ty))
    }

    pub(crate) fn insert_method_return_type(
        &mut self,
        key: MethodReturnKey,
        ty: Type,
    ) -> Option<Type> {
        self.method_return_types.insert(key, ty)
    }

    pub fn method_return_type(&self, key: &MethodReturnKey) -> Option<&Type> {
        self.method_return_types.get(key)
    }

    pub(crate) fn insert_expr_effect(
        &mut self,
        id: NodeIdRef,
        row: EffectRow,
    ) -> Option<EffectRow> {
        self.expr_effects.insert(id, row)
    }

    pub fn expr_effect(&self, id: NodeIdRef) -> Option<&EffectRow> {
        self.expr_effects.get(&id)
    }

    pub(crate) fn insert_method_effect_row(
        &mut self,
        key: (String, String, String),
        row: EffectRow,
    ) -> Option<EffectRow> {
        self.method_effect_rows.insert(key, row)
    }

    pub fn method_effect_row(&self, key: &(String, String, String)) -> Option<&EffectRow> {
        self.method_effect_rows.get(key)
    }

    pub(crate) fn insert_method_resolution(
        &mut self,
        id: NodeIdRef,
        resolution: MethodResolution,
    ) -> Option<MethodResolution> {
        self.method_resolutions.insert(id, resolution)
    }

    pub fn method_resolution(&self, id: NodeIdRef) -> Option<&MethodResolution> {
        self.method_resolutions.get(&id)
    }

    pub(crate) fn insert_trait_resolution(
        &mut self,
        id: NodeIdRef,
        resolution: TraitResolution,
    ) -> Option<TraitResolution> {
        self.trait_resolutions.insert(id, resolution)
    }

    pub fn trait_resolution(&self, id: NodeIdRef) -> Option<&TraitResolution> {
        self.trait_resolutions.get(&id)
    }

    pub(crate) fn insert_cast_conclusion(
        &mut self,
        id: NodeIdRef,
        conclusion: CastConclusion,
    ) -> Option<CastConclusion> {
        self.cast_conclusions.insert(id, conclusion)
    }

    pub fn cast_conclusion(&self, id: NodeIdRef) -> Option<&CastConclusion> {
        self.cast_conclusions.get(&id)
    }

    pub(crate) fn insert_constant_conclusion(
        &mut self,
        id: NodeIdRef,
        conclusion: ConstantConclusion,
    ) -> Option<ConstantConclusion> {
        self.constant_conclusions.insert(id, conclusion)
    }

    pub fn constant_conclusion(&self, id: NodeIdRef) -> Option<&ConstantConclusion> {
        self.constant_conclusions.get(&id)
    }

    pub(crate) fn insert_tensor_witness(
        &mut self,
        id: NodeIdRef,
        witness: TensorWitness,
    ) -> Option<TensorWitness> {
        self.tensor_witnesses.insert(id, witness)
    }

    pub fn tensor_witness(&self, id: NodeIdRef) -> Option<&TensorWitness> {
        self.tensor_witnesses.get(&id)
    }

    pub(crate) fn insert_macro_provenance(
        &mut self,
        id: NodeIdRef,
        provenance: MacroProvenance,
    ) -> Option<MacroProvenance> {
        self.macro_provenance.insert(id, provenance)
    }

    pub fn macro_provenance(&self, id: NodeIdRef) -> Option<&MacroProvenance> {
        self.macro_provenance.get(&id)
    }

    pub(crate) fn insert_module_export(
        &mut self,
        id: NodeIdRef,
        conclusion: ModuleExportConclusion,
    ) -> Option<ModuleExportConclusion> {
        self.module_exports.insert(id, conclusion)
    }

    pub fn module_export(&self, id: NodeIdRef) -> Option<&ModuleExportConclusion> {
        self.module_exports.get(&id)
    }

    pub(crate) fn insert_compiled_kernel(
        &mut self,
        id: NodeIdRef,
        kernel: Arc<KernelProgram>,
    ) -> Option<Arc<KernelProgram>> {
        self.compiled_kernels.insert(id, kernel)
    }

    pub fn compiled_kernel(&self, id: NodeIdRef) -> Option<&Arc<KernelProgram>> {
        self.compiled_kernels.get(&id)
    }

    pub fn expr_type_count(&self) -> usize {
        self.expr_types.len()
    }

    pub fn kernel_count(&self) -> usize {
        self.compiled_kernels.len()
    }

    pub fn total_entries(&self) -> usize {
        self.expr_types.len()
            + self.bindings.len()
            + self.fn_return_types.len()
            + self.method_return_types.len()
            + self.expr_effects.len()
            + self.method_effect_rows.len()
            + self.method_resolutions.len()
            + self.trait_resolutions.len()
            + self.cast_conclusions.len()
            + self.constant_conclusions.len()
            + self.tensor_witnesses.len()
            + self.macro_provenance.len()
            + self.module_exports.len()
            + self.struct_defs.len()
            + self.enum_defs.len()
            + self.compiled_kernels.len()
    }
}
