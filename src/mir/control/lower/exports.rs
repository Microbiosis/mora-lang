use std::collections::{BTreeMap, HashMap};

use crate::hir::results::TypeckResults;
use crate::hir::{HirProgram, NodeIdRef};
use crate::mir::control::ir::{GlobalMeta, GlobalSlot, SymbolId, SymbolTable};

#[derive(Default)]
pub(super) struct ExportBindings {
    public_to_internal: HashMap<String, String>,
    closure_exports: BTreeMap<String, String>,
}

impl ExportBindings {
    pub(super) fn load(&mut self, program: &HirProgram) {
        self.public_to_internal = program
            .export_aliases()
            .iter()
            .map(|(internal, public)| (public.clone(), internal.clone()))
            .collect();
        self.closure_exports = program.closure_exports().clone();
    }

    pub(super) fn internal_name(&self, public: &str) -> String {
        self.public_to_internal
            .get(public)
            .cloned()
            .unwrap_or_else(|| public.to_string())
    }

    pub(super) fn public_export_symbols(
        &self,
        results: &TypeckResults,
        stmt_id: NodeIdRef,
        fallback_names: &[String],
        symbols: &mut SymbolTable,
    ) -> Vec<SymbolId> {
        if let Some(export) = results.module_export(stmt_id) {
            export.names.clone()
        } else {
            fallback_names.iter().map(|n| symbols.intern(n)).collect()
        }
    }

    pub(super) fn apply_closure_exports(
        &self,
        globals: &mut [GlobalMeta],
        global_by_name: &HashMap<String, GlobalSlot>,
        symbols: &mut SymbolTable,
    ) -> Vec<GlobalSlot> {
        let mut slots = Vec::new();
        for (internal, runtime) in &self.closure_exports {
            if let Some(&slot) = global_by_name.get(internal) {
                let sym = symbols.intern(runtime);
                let meta = &mut globals[slot.0 as usize];
                if meta.exported {
                    // Keep the public export name primary; the symbol table carries
                    // the additional module-local closure identity for import finalization.
                    meta.sym = sym;
                } else {
                    meta.sym = sym;
                    meta.exported = true;
                    meta.name_sym = sym;
                }
                slots.push(slot);
            }
        }
        slots
    }
}
