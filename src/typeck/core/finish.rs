//! Finalization: apply the final substitution and write every conclusion into the
//! neutral interned `TypeckResults` tables.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::common::CastPlan;
use crate::common::diagnostic::Diagnostic;
use crate::common::ids::SymbolId;
use crate::common::kernel_ir::KernelProgram;
use crate::common::results::{
    CastConclusion, MethodEffectKey, MethodResolution, MethodReturnKey, TraitResolution,
};
use crate::common::type_error::TypeError;
use crate::common::types::{EffectRow, EffectRowId, Type, TypeArena, TypeId};
use crate::hir::NodeIdRef;
use crate::hir::results::TypeckResults;
use crate::typeck::solver::unify::Substitution;

use super::{
    Checker, CoreCheckOutput, EnumLayout, FnSignature, MethodSignature, PendingCastConclusion,
    PendingMethodResolution, PendingTraitResolution, StructLayout,
};

/// Everything a completed checker contributes to the neutral output.
///
/// The checker borrows the arena it interns into; this snapshot is taken as the
/// checker is consumed so the arena can be moved into `TypeckResults` afterwards.
pub(super) struct FinishState {
    pub(super) subst: Substitution,
    pub(super) errors: Vec<TypeError>,
    pub(super) diagnostics: Vec<Diagnostic>,
    pub(super) recorded_exprs: Vec<(NodeIdRef, TypeId)>,
    pub(super) recorded_bindings: Vec<(NodeIdRef, TypeId)>,
    pub(super) recorded_fn_returns: Vec<(String, Type)>,
    pub(super) recorded_method_returns: Vec<(MethodReturnKey, Type)>,
    pub(super) recorded_method_resolutions: Vec<(NodeIdRef, PendingMethodResolution)>,
    pub(super) recorded_trait_resolutions: Vec<(NodeIdRef, PendingTraitResolution)>,
    pub(super) recorded_kernels: Vec<(NodeIdRef, Arc<KernelProgram>)>,
    pub(super) recorded_casts: Vec<(NodeIdRef, PendingCastConclusion)>,
    pub(super) expr_effect_rows: HashMap<NodeIdRef, EffectRow>,
    pub(super) fn_effect_rows: HashMap<String, EffectRow>,
    pub(super) method_effect_rows: HashMap<MethodEffectKey, EffectRow>,
    pub(super) imported_method_effect_rows: HashMap<MethodEffectKey, EffectRow>,
    pub(super) trait_default_effect_rows: HashMap<(String, String), EffectRow>,
    pub(super) method_dispatch_rows: HashMap<(String, String), EffectRow>,
    pub(super) visible_impl_records: Vec<crate::typeck::rules::traits::ImplRecord>,
    pub(super) trait_impl_methods: Vec<MethodSignature>,
    pub(super) trait_parents: HashMap<String, Vec<String>>,
    pub(super) top_bindings: Vec<(String, Type)>,
    pub(super) struct_layouts: HashMap<String, StructLayout>,
    pub(super) enum_layouts: HashMap<String, EnumLayout>,
    pub(super) fn_signatures: HashMap<String, FnSignature>,
    pub(super) kernel_programs: HashMap<String, Arc<KernelProgram>>,
    pub(super) symbols: crate::common::ids::SymbolTable,
}

impl<'arena> Checker<'arena> {
    /// Consume the checker, releasing the arena borrow and collecting the tables.
    pub(super) fn into_finish_state(mut self) -> FinishState {
        let subst = self.inference.subst.clone();
        let env = std::mem::replace(&mut self.env, super::Env::new());
        let symbols = env.symbols().clone();
        let mut top_bindings = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for name in &self.top_level_names {
            if !seen.insert(name.clone()) {
                continue;
            }
            // kernel / macro declarations are projected by the import producer with
            // their own signature shape; a generic binding here would overwrite it.
            if self.callable_decls.contains(name) {
                continue;
            }
            if let Some(ty) = env.lookup_root(name) {
                top_bindings.push((name.clone(), subst.apply(ty)));
            }
        }
        FinishState {
            subst,
            errors: std::mem::take(&mut self.errors),
            diagnostics: std::mem::take(&mut self.diagnostics),
            recorded_exprs: std::mem::take(&mut self.recorded_exprs),
            recorded_bindings: std::mem::take(&mut self.recorded_bindings),
            recorded_fn_returns: std::mem::take(&mut self.recorded_fn_returns),
            recorded_method_returns: std::mem::take(&mut self.recorded_method_returns),
            recorded_method_resolutions: std::mem::take(&mut self.recorded_method_resolutions),
            recorded_trait_resolutions: std::mem::take(&mut self.recorded_trait_resolutions),
            recorded_kernels: std::mem::take(&mut self.recorded_kernels),
            recorded_casts: std::mem::take(&mut self.recorded_casts),
            expr_effect_rows: std::mem::take(&mut self.expr_effect_rows),
            fn_effect_rows: std::mem::take(&mut self.effect_rows),
            method_effect_rows: std::mem::take(&mut self.method_effect_rows),
            imported_method_effect_rows: std::mem::take(&mut self.imported_method_effect_rows),
            trait_default_effect_rows: std::mem::take(&mut self.trait_default_effect_rows),
            method_dispatch_rows: self.method_dispatch_rows.into_inner(),
            visible_impl_records: std::mem::take(&mut self.visible_impl_records),
            trait_impl_methods: std::mem::take(&mut self.trait_impl_methods),
            trait_parents: std::mem::take(&mut self.trait_parents),
            top_bindings,
            struct_layouts: std::mem::take(&mut self.struct_layouts),
            enum_layouts: std::mem::take(&mut self.enum_layouts),
            fn_signatures: std::mem::take(&mut self.fn_signatures),
            kernel_programs: std::mem::take(&mut self.kernel_programs),
            symbols,
        }
    }
}

/// Turn a consumed checker plus its arena into the neutral output.
pub(super) fn build_output(arena: TypeArena, state: FinishState) -> CoreCheckOutput {
    let mut results = TypeckResults::with_arena(arena, state.symbols);
    let mut subst = state.subst;
    for (id, raw_id) in &state.recorded_exprs {
        let resolved = subst.apply_id(results.arena_mut(), *raw_id);
        let _ = results.insert_expr_type_id(*id, resolved);
    }
    for (id, raw_id) in &state.recorded_bindings {
        let resolved = subst.apply_id(results.arena_mut(), *raw_id);
        let _ = results.insert_binding_id(*id, resolved);
    }
    for (name, raw) in &state.recorded_fn_returns {
        let ty = subst.apply(raw);
        if Checker::<'static>::usable_contract_type(&ty) {
            let _ = results.insert_fn_return_type(name.clone(), ty);
        }
    }
    for (key, raw) in &state.recorded_method_returns {
        let ty = subst.apply(raw);
        if Checker::<'static>::usable_contract_type(&ty) {
            let _ = results.insert_method_return_type(key.clone(), ty);
        }
    }
    for (key, row) in state
        .imported_method_effect_rows
        .iter()
        .chain(state.method_effect_rows.iter())
    {
        let _ = results.insert_method_effect_row(key.clone(), row.clone());
    }
    let imported_trait_defaults =
        state
            .imported_method_effect_rows
            .iter()
            .filter_map(|(key, row)| match key {
                MethodEffectKey::TraitDefault { trait_name, method } => {
                    Some((trait_name, method, row))
                }
                MethodEffectKey::Impl(_) => None,
            });
    let local_trait_defaults = state
        .trait_default_effect_rows
        .iter()
        .map(|((trait_name, method), row)| (trait_name, method, row));
    for (trait_name, method, row) in imported_trait_defaults.chain(local_trait_defaults) {
        let _ = results.insert_method_effect_row(
            MethodEffectKey::trait_default(trait_name, method),
            row.clone(),
        );
        for record in &state.visible_impl_records {
            let implemented = &record.trait_name;
            if !crate::typeck::solver::trait_chain_contains(
                &state.trait_parents,
                implemented,
                trait_name,
            ) || state.trait_impl_methods.iter().any(|signature| {
                signature.impl_key == record.key
                    && signature.name == *method
                    && signature.trait_name.as_deref().is_some_and(|owner| {
                        owner.eq_ignore_ascii_case(implemented)
                            || owner.eq_ignore_ascii_case(trait_name)
                    })
            }) {
                continue;
            }
            let projected = crate::typeck::rules::traits::ImplMethodKey::trait_impl(
                trait_name,
                &record.target_type,
                method,
                &record.key,
            );
            let _ = results.insert_method_effect_row(MethodEffectKey::Impl(projected), row.clone());
        }
    }
    for (id, row) in &state.expr_effect_rows {
        let _ = results.insert_expr_effect(*id, row.clone());
    }
    for (id, raw) in &state.recorded_method_resolutions {
        let receiver_ty = subst.apply(&raw.receiver);
        let receiver = results.arena_mut().intern(receiver_ty);
        let method = results.symbols_mut().intern(&raw.method);
        let resolution = MethodResolution {
            receiver,
            method,
            owner: raw.owner.clone(),
            member: raw.member,
            method_effect_key: raw.method_effect_key.clone(),
            has_builtin_signature: raw.has_builtin_signature,
        };
        let _ = results.insert_method_resolution(*id, resolution);
    }
    for (id, raw) in &state.recorded_trait_resolutions {
        let receiver_ty = subst.apply(&raw.receiver);
        let receiver = results.arena_mut().intern(receiver_ty);
        let trait_name = results.symbols_mut().intern(&raw.trait_name);
        let method = results.symbols_mut().intern(&raw.method);
        let resolution = TraitResolution {
            receiver,
            trait_name,
            method,
            surface: raw.surface.clone(),
        };
        let _ = results.insert_trait_resolution(*id, resolution);
    }
    for (id, raw) in &state.recorded_casts {
        let source_ty = subst.apply(&raw.source);
        let target_ty = subst.apply(&raw.target);
        let source = results.arena_mut().intern(source_ty);
        let target = results.arena_mut().intern(target_ty);
        let conclusion = CastConclusion {
            source,
            target,
            kind: raw.kind,
            plan: raw.plan.clone(),
        };
        let _ = results.insert_cast_conclusion(*id, conclusion);
    }
    for (id, kernel) in &state.recorded_kernels {
        let _ = results.insert_compiled_kernel(*id, Arc::clone(kernel));
    }
    let mut top_bindings: Vec<(SymbolId, TypeId)> = Vec::with_capacity(state.top_bindings.len());
    for (name, ty) in state.top_bindings {
        let sym = results.symbols_mut().intern(&name);
        let ty_id = results.arena_mut().intern(ty);
        top_bindings.push((sym, ty_id));
    }
    let mut fn_effect_rows: HashMap<SymbolId, EffectRowId> = HashMap::new();
    for (name, row) in state.fn_effect_rows {
        let sym = results.symbols_mut().intern(&name);
        let row_id = results.arena_mut().intern_effect_row(row);
        fn_effect_rows.insert(sym, row_id);
    }
    let mut method_effect_rows: HashMap<MethodEffectKey, EffectRowId> = HashMap::new();
    for (key, row) in state.method_effect_rows {
        let row_id = results.arena_mut().intern_effect_row(row);
        method_effect_rows.insert(key, row_id);
    }
    let mut method_dispatch_rows: HashMap<(String, String), EffectRowId> = HashMap::new();
    for (key, row) in state.method_dispatch_rows {
        let row_id = results.arena_mut().intern_effect_row(row);
        method_dispatch_rows.insert(key, row_id);
    }
    CoreCheckOutput {
        results,
        errors: state.errors,
        diagnostics: state.diagnostics,
        top_bindings,
        fn_effect_rows,
        method_effect_rows,
        method_dispatch_rows,
        imported_infos: Vec::new(),
        known_named_types: HashSet::new(),
    }
}
