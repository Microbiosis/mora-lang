//! Declaration prescanning, import injection, coherence, and trait hierarchy validation.

use std::collections::{HashMap, HashSet};

use crate::common::Span;
use crate::common::type_error::TypeError;
use crate::common::types::{Type, TypeArena, TypeVarId};
use crate::hir::{HirProgram, HirStmt, HirStmtKind};
use crate::typeck::modules::ImportedModuleSymbols;
use crate::typeck::rules::effects::{EffectImplMethod, collect_nominal_names, walk_stmts};
use crate::typeck::rules::traits::MethodEffectKey;
use crate::typeck::solver::error::{NominalKind, TypeError as HmTypeError, to_external};
use crate::typeck::solver::{EffectSignature, FnParamSpec};

use super::diagnostics::externalize_hm_error;
use super::type_util::concrete_type_name;
use super::{Binding, Checker, EnumLayout, MethodSignature, StructLayout};

impl<'arena> Checker<'arena> {
    /// Construct a whole-program checker pre-populated with imported module symbols.
    pub(super) fn with_imports(
        arena: &'arena mut TypeArena,
        imported: &ImportedModuleSymbols,
    ) -> Self {
        let mut checker = Self::new_program(arena);
        for (name, def) in &imported.trait_defs {
            checker
                .trait_out_params
                .insert(name.clone(), def.out_params.clone());
            checker
                .inference
                .trait_defs
                .entry(name.clone())
                .or_insert_with(|| def.clone());
        }
        checker.imported_effect_rows = imported.fn_effect_rows.clone();
        checker.imported_method_effect_rows = imported.method_effect_rows.clone();
        checker.imported_impl_records = imported.impl_records.clone();
        checker.imported_effect_methods = imported
            .inherent_impls
            .iter()
            .chain(imported.trait_impl_methods.iter())
            .filter_map(|(key, signature)| {
                let row = imported
                    .method_effect_rows
                    .get(&MethodEffectKey::Impl(key.clone()))?
                    .clone();
                Some(EffectImplMethod {
                    key: key.clone(),
                    receiver_ty: signature.receiver_ty.clone(),
                    row,
                })
            })
            .collect();
        for (label, signature) in &imported.effect_signatures {
            checker
                .effect_signatures
                .insert(label.clone(), signature.clone());
        }
        for (name, def) in imported.enum_defs.iter() {
            checker.enum_layouts.insert(
                name.clone(),
                EnumLayout {
                    type_params: def.type_params.clone(),
                    const_params: def.const_params.clone(),
                    param_kinds: def.param_kinds.clone(),
                    variants: def.variants.clone(),
                },
            );
        }
        checker.inject_imported(imported);
        checker.inject_imported_nominals(imported);
        checker
    }

    pub(super) fn inject_imported(&mut self, imported: &ImportedModuleSymbols) {
        imported.apply_to_hm(&mut self.inference);
        for (name, ty) in &imported.env_bindings {
            self.bind_base(
                name.clone(),
                Binding {
                    mutable: false,
                    ty: ty.clone(),
                    callable: None,
                },
            );
        }
    }

    pub(super) fn inject_imported_nominals(&mut self, imported: &ImportedModuleSymbols) {
        for (name, def) in imported.struct_defs.iter() {
            if self.struct_layouts.contains_key(name) {
                continue;
            }
            let mut layout = StructLayout {
                type_params: def.type_params.clone(),
                const_params: def.const_params.clone(),
                param_kinds: def.param_kinds.clone(),
                fields: HashMap::with_capacity(def.fields.len()),
                field_order: Vec::with_capacity(def.fields.len()),
                defaulted_fields: HashSet::new(),
                defaults_known: false,
            };
            for field in &def.fields {
                layout.fields.insert(field.name.clone(), field.ty.clone());
                layout.field_order.push(field.name.clone());
            }
            self.struct_layouts.insert(name.clone(), layout);
        }
        for (key, signature) in &imported.inherent_impls {
            self.inherent_methods.push(MethodSignature {
                name: key.method.clone(),
                trait_name: None,
                target_key: key.target_type.clone(),
                impl_key: key.impl_key.clone(),
                method_effect_key: Some(MethodEffectKey::Impl(key.clone())),
                receiver_ty: signature.receiver_ty.clone(),
                target_type_params: signature.target_type_params.clone(),
                method_type_params: signature.type_params.clone(),
                params: signature
                    .params
                    .iter()
                    .map(|(_, ty, _)| ty.clone())
                    .collect(),
                param_names: signature
                    .params
                    .iter()
                    .map(|(name, _, _)| name.clone())
                    .collect(),
                ret: signature.return_type.clone(),
                has_self: signature.has_self,
                work_params: signature
                    .params
                    .iter()
                    .map(|(_, ty, _)| ty.clone())
                    .collect(),
                work_ret: signature.return_type.clone(),
            });
        }
        for (key, signature) in &imported.trait_impl_methods {
            self.trait_impl_methods.push(MethodSignature {
                name: key.method.clone(),
                trait_name: Some(key.trait_name.clone()),
                target_key: key.target_type.clone(),
                impl_key: key.impl_key.clone(),
                method_effect_key: Some(MethodEffectKey::Impl(key.clone())),
                receiver_ty: signature.receiver_ty.clone(),
                target_type_params: signature.target_type_params.clone(),
                method_type_params: signature.type_params.clone(),
                params: signature
                    .params
                    .iter()
                    .map(|(_, ty, _)| ty.clone())
                    .collect(),
                param_names: signature
                    .params
                    .iter()
                    .map(|(name, _, _)| name.clone())
                    .collect(),
                ret: signature.return_type.clone(),
                has_self: signature.has_self,
                work_params: signature
                    .params
                    .iter()
                    .map(|(_, ty, _)| ty.clone())
                    .collect(),
                work_ret: signature.return_type.clone(),
            });
        }
        for pair in &imported.trait_impl_pairs {
            if !self.impl_trait_pairs.contains(pair) {
                self.impl_trait_pairs.push(pair.clone());
            }
        }
        for (name, spec) in &imported.fn_param_specs {
            self.fn_param_specs
                .entry(name.clone())
                .or_insert_with(|| spec.clone());
        }
        for (trait_name, def) in &imported.trait_defs {
            self.trait_parents
                .entry(trait_name.clone())
                .or_insert_with(|| def.parents.clone());
            let receiver_ty = Type::TraitObject {
                trait_name: trait_name.clone(),
                generics: def
                    .type_params
                    .iter()
                    .map(|param| Type::TypeVar(TypeVarId::Rigid(param.clone())))
                    .collect(),
            };
            for method in &def.methods {
                if self.trait_method_sigs.iter().any(|sig| {
                    sig.name == method.name
                        && sig
                            .trait_name
                            .as_deref()
                            .is_some_and(|existing| existing == trait_name)
                }) {
                    continue;
                }
                self.trait_method_sigs.push(MethodSignature {
                    name: method.name.clone(),
                    trait_name: Some(trait_name.clone()),
                    target_key: trait_name.clone(),
                    impl_key: format!("trait:{trait_name}"),
                    method_effect_key: Some(MethodEffectKey::trait_default(
                        trait_name,
                        &method.name,
                    )),
                    receiver_ty: receiver_ty.clone(),
                    target_type_params: def.type_params.clone(),
                    method_type_params: method.type_params.clone(),
                    params: method.params.iter().map(|(_, ty, _)| ty.clone()).collect(),
                    param_names: method
                        .params
                        .iter()
                        .map(|(name, _, _)| name.clone())
                        .collect(),
                    ret: method.return_type.clone(),
                    has_self: method.has_self,
                    work_params: method.params.iter().map(|(_, ty, _)| ty.clone()).collect(),
                    work_ret: method.return_type.clone(),
                });
            }
        }
    }

    /// Run all declaration prescanning, coherence, hierarchy, and completeness passes.
    pub(super) fn prescan_program(&mut self, program: &HirProgram) {
        self.collect_top_level_names(program);
        self.seed_ambient_effect_signatures();
        self.check_duplicate_nominal_declarations(program);
        let duplicate_impl_origins = self.check_impl_coherence(program);
        self.seed_builtin_value_names();
        self.compute_effect_rows(program);
        self.prescan_type_aliases(program);
        self.prescan_fn_defs(program);
        self.prescan_callable_decls(program);
        self.prescan_struct_layouts(program);
        self.prescan_enum_layouts(program);
        self.prescan_effect_signatures(program);
        self.nominal_names = collect_nominal_names(program);
        self.prescan_method_signatures(program, &duplicate_impl_origins);
        self.check_trait_hierarchy(program);
        self.check_impl_trait_completeness(program);
    }

    pub(super) fn collect_top_level_names(&mut self, program: &HirProgram) {
        for stmt in &program.stmts {
            let target = match &stmt.kind {
                HirStmtKind::Public { decl, .. } => decl.as_ref(),
                _ => stmt,
            };
            match &target.kind {
                HirStmtKind::Let { name, .. }
                | HirStmtKind::FnDef { name, .. }
                | HirStmtKind::MacroDef { name, .. }
                | HirStmtKind::KernelDef { name, .. } => self.top_level_names.push(name.clone()),
                _ => {}
            }
        }
    }

    /// Seed static ambient effect signatures for `random.*` using polymorphic
    /// element type variables for `rand_choice` and `shuffle`.
    pub(super) fn seed_ambient_effect_signatures(&mut self) {
        use crate::common::types::ambient;
        let number = Type::Union(vec![Type::Int, Type::Float]);
        let elem = Type::TypeVar(TypeVarId::Rigid("T".to_string()));
        let entries: [(&str, Vec<Type>, Type); ambient::RANDOM_LABELS.len()] = [
            ("random_random", Vec::new(), Type::Float),
            (
                "random_rand_int",
                vec![number.clone(), number.clone()],
                Type::Int,
            ),
            (
                "random_rand_float",
                vec![number.clone(), number.clone()],
                Type::Float,
            ),
            (
                "random_rand_choice",
                vec![Type::List(Box::new(elem.clone()))],
                elem.clone(),
            ),
            ("random_seed", vec![number], Type::Nil),
            (
                "random_shuffle",
                vec![Type::List(Box::new(elem.clone()))],
                Type::List(Box::new(elem)),
            ),
        ];
        for (label, params, result) in entries {
            self.inference
                .effect_signatures
                .entry(label.to_string())
                .or_insert(EffectSignature { params, result });
        }
    }

    pub(super) fn check_duplicate_nominal_declarations(&mut self, program: &HirProgram) {
        let mut declared: HashMap<String, (NominalKind, Span)> = HashMap::new();
        let mut duplicates: Vec<(NominalKind, String, Span, Span)> = Vec::new();
        walk_stmts(program, &mut |stmt| {
            let (kind, name) = match &stmt.kind {
                HirStmtKind::StructDef { name, .. } => (NominalKind::Struct, name),
                HirStmtKind::EnumDef { name, .. } => (NominalKind::Enum, name),
                HirStmtKind::TraitDef { name, .. } => (NominalKind::Trait, name),
                _ => return,
            };
            match declared.get(name) {
                Some((_, first)) => duplicates.push((kind, name.clone(), *first, stmt.span.span)),
                None => {
                    declared.insert(name.clone(), (kind, stmt.span.span));
                }
            }
        });
        for (kind, name, first, duplicate) in duplicates {
            self.push_hm_error(HmTypeError::DuplicateNominalType {
                kind,
                name,
                first: Some(first),
                duplicate: Some(duplicate),
            });
        }
    }

    fn out_param_indices(&self, program: &HirProgram) -> HashMap<String, Vec<usize>> {
        let mut indices: HashMap<String, Vec<usize>> = HashMap::new();
        for (name, def) in &self.inference.trait_defs {
            let positions: Vec<usize> = def
                .type_params
                .iter()
                .enumerate()
                .filter(|(_, param)| def.out_params.contains(param))
                .map(|(index, _)| index)
                .collect();
            if !positions.is_empty() {
                indices.insert(name.to_ascii_lowercase(), positions);
            }
        }
        walk_stmts(program, &mut |stmt| {
            if let HirStmtKind::TraitDef {
                name, type_params, ..
            } = &stmt.kind
            {
                let Some(out_params) = self.trait_out_params.get(name) else {
                    return;
                };
                let positions: Vec<usize> = type_params
                    .iter()
                    .enumerate()
                    .filter(|(_, param)| out_params.contains(param))
                    .map(|(index, _)| index)
                    .collect();
                if !positions.is_empty() {
                    indices.insert(name.to_ascii_lowercase(), positions);
                }
            }
        });
        indices
    }

    pub(super) fn check_impl_coherence(&mut self, program: &HirProgram) -> HashSet<String> {
        let local = crate::typeck::rules::traits::local_impl_records(program);
        self.visible_impl_records = self.imported_impl_records.clone();
        self.visible_impl_records.extend(local.iter().cloned());
        let duplicates = crate::typeck::rules::traits::duplicate_impls(
            local
                .iter()
                .cloned()
                .chain(self.imported_impl_records.iter().cloned()),
        );
        let out_indices = self.out_param_indices(program);
        let out_conflicts = crate::typeck::rules::traits::conflicting_out_param_impls(
            local
                .iter()
                .cloned()
                .chain(self.imported_impl_records.iter().cloned()),
            &out_indices,
        );
        let mut skipped = HashSet::new();
        for duplicate in duplicates {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: format!("unique impl `{}`", duplicate.second.key),
                got: format!(
                    "duplicate or conflicting impl in {} and {}",
                    duplicate.first.origin, duplicate.second.origin
                ),
                span: duplicate.second.span,
            });
            skipped.insert(duplicate.second.origin);
        }
        for conflict in out_conflicts {
            if skipped.contains(&conflict.second.origin) {
                continue;
            }
            let out_indices_list = out_indices
                .get(&conflict.second.trait_name.to_ascii_lowercase())
                .cloned()
                .unwrap_or_default();
            let render = |record: &crate::typeck::rules::traits::ImplRecord| {
                out_indices_list
                    .iter()
                    .filter_map(|index| record.trait_generics.get(*index))
                    .map(|ty| ty.name())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            self.push_hm_error(HmTypeError::ConflictingTraitOutParamImpl {
                trait_name: conflict.second.trait_name.clone(),
                first_out: render(&conflict.first),
                second_out: render(&conflict.second),
                span: conflict.second.span,
            });
            skipped.insert(conflict.second.origin);
        }
        skipped
    }

    pub(super) fn seed_builtin_value_names(&mut self) {
        let mut names: HashSet<String> = HashSet::new();
        for (name, _signature) in crate::common::builtins::builtin_signatures() {
            names.insert(name);
        }
        for (name, _kind) in crate::common::builtins::MODULE_OBJECTS {
            names.insert((*name).to_string());
        }
        names.insert("random".to_string());
        let mut sorted: Vec<String> = names.into_iter().collect();
        sorted.sort();
        for name in sorted {
            if self.env.lookup(&name).is_some() {
                continue;
            }
            let ty = match name.as_str() {
                "random" => Type::RandomModule,
                other
                    if crate::common::builtins::MODULE_OBJECTS
                        .iter()
                        .any(|(module, _)| *module == other) =>
                {
                    Type::BuiltinModule(other.to_string())
                }
                _ => Type::Unknown,
            };
            self.bind_base(
                name.clone(),
                Binding {
                    mutable: false,
                    ty,
                    callable: None,
                },
            );
            self.builtin_value_names.insert(name);
        }
    }

    pub(super) fn prescan_fn_defs(&mut self, program: &HirProgram) {
        let mut defs: Vec<&HirStmt> = Vec::new();
        walk_stmts(program, &mut |stmt| {
            if matches!(&stmt.kind, HirStmtKind::FnDef { .. }) {
                defs.push(stmt);
            }
        });
        let mut seen: HashSet<String> = HashSet::new();
        for stmt in defs {
            let HirStmtKind::FnDef {
                name,
                type_params,
                param_kinds,
                params,
                return_type,
                ..
            } = &stmt.kind
            else {
                continue;
            };
            if !seen.insert(name.clone()) {
                continue;
            }
            self.register_fn_signature(
                name,
                type_params,
                param_kinds,
                params,
                return_type.as_ref(),
            );
            self.fn_param_specs.insert(
                name.clone(),
                FnParamSpec {
                    names: params.iter().map(|param| param.name.clone()).collect(),
                    has_default: params.iter().map(|param| param.default.is_some()).collect(),
                    min_arity: params
                        .iter()
                        .filter(|param| param.default.is_none())
                        .count(),
                },
            );
        }
    }

    pub(super) fn prescan_callable_decls(&mut self, program: &HirProgram) {
        for stmt in &program.stmts {
            let target = match &stmt.kind {
                HirStmtKind::Public { decl, .. } => decl.as_ref(),
                _ => stmt,
            };
            match &target.kind {
                HirStmtKind::KernelDef { name, params, .. } => {
                    self.callable_decls.insert(name.clone());
                    if self.env.lookup(name).is_some() {
                        continue;
                    }
                    let signature = params.iter().map(|param| param.ty).collect();
                    self.bind_base(
                        name.clone(),
                        Binding {
                            mutable: false,
                            ty: Type::GpuKernel(Some(signature)),
                            callable: None,
                        },
                    );
                }
                HirStmtKind::MacroDef { name, .. } => {
                    self.callable_decls.insert(name.clone());
                    if self.env.lookup(name).is_some() {
                        continue;
                    }
                    self.bind_base(
                        name.clone(),
                        Binding {
                            mutable: false,
                            ty: Type::Unknown,
                            callable: None,
                        },
                    );
                }
                _ => {}
            }
        }
    }

    pub(super) fn prescan_type_aliases(&mut self, program: &HirProgram) {
        walk_stmts(program, &mut |stmt| {
            if let HirStmtKind::TypeAlias { name, target } = &stmt.kind {
                self.inference
                    .type_aliases
                    .insert(name.clone(), target.to_type().clone());
            }
        });
    }

    pub(super) fn prescan_struct_layouts(&mut self, program: &HirProgram) {
        let mut defs: Vec<&HirStmt> = Vec::new();
        walk_stmts(program, &mut |stmt| {
            if matches!(&stmt.kind, HirStmtKind::StructDef { .. }) {
                defs.push(stmt);
            }
        });
        for stmt in defs {
            let HirStmtKind::StructDef {
                name,
                type_params,
                const_params,
                param_kinds,
                fields,
                ..
            } = &stmt.kind
            else {
                continue;
            };
            if self.struct_layouts.contains_key(name) {
                continue;
            }
            let mut layout = StructLayout {
                type_params: type_params.clone(),
                const_params: const_params.clone(),
                param_kinds: param_kinds.clone(),
                fields: HashMap::with_capacity(fields.len()),
                field_order: Vec::with_capacity(fields.len()),
                defaulted_fields: HashSet::new(),
                defaults_known: true,
            };
            for field in fields {
                layout
                    .fields
                    .insert(field.name.clone(), field.type_hint.to_type().clone());
                layout.field_order.push(field.name.clone());
                if field.default.is_some() {
                    layout.defaulted_fields.insert(field.name.clone());
                }
            }
            self.struct_layouts.insert(name.clone(), layout);
        }
    }

    pub(super) fn prescan_enum_layouts(&mut self, program: &HirProgram) {
        let mut defs: Vec<&HirStmt> = Vec::new();
        walk_stmts(program, &mut |stmt| {
            if matches!(&stmt.kind, HirStmtKind::EnumDef { .. }) {
                defs.push(stmt);
            }
        });
        for stmt in defs {
            let HirStmtKind::EnumDef {
                name,
                type_params,
                const_params,
                param_kinds,
                variants,
            } = &stmt.kind
            else {
                continue;
            };
            if self.enum_layouts.contains_key(name) {
                continue;
            }
            let layout = EnumLayout {
                type_params: type_params.clone(),
                const_params: const_params.clone(),
                param_kinds: param_kinds.clone(),
                variants: variants
                    .iter()
                    .map(|variant| {
                        (
                            variant.name.clone(),
                            variant
                                .payload_types
                                .iter()
                                .map(|hint| hint.to_type().clone())
                                .collect(),
                        )
                    })
                    .collect(),
            };
            self.enum_layouts.insert(name.clone(), layout);
        }
    }

    pub(super) fn prescan_effect_signatures(&mut self, program: &HirProgram) {
        let mut defs: Vec<&HirStmt> = Vec::new();
        walk_stmts(program, &mut |stmt| {
            if matches!(&stmt.kind, HirStmtKind::EffectSig { .. }) {
                defs.push(stmt);
            }
        });
        for stmt in defs {
            let HirStmtKind::EffectSig {
                name,
                params,
                result,
            } = &stmt.kind
            else {
                continue;
            };
            if self.effect_signatures.contains_key(name) {
                continue;
            }
            let signature = EffectSignature {
                params: params.iter().map(|hint| hint.to_type().clone()).collect(),
                result: result
                    .as_ref()
                    .map(|hint| hint.to_type().clone())
                    .unwrap_or(Type::Unknown),
            };
            self.effect_signatures.insert(name.clone(), signature);
        }
    }

    pub(super) fn prescan_method_signatures(
        &mut self,
        program: &HirProgram,
        duplicate_impl_origins: &HashSet<String>,
    ) {
        let mut trait_defs: Vec<&HirStmt> = Vec::new();
        let mut impl_defs: Vec<&HirStmt> = Vec::new();
        walk_stmts(program, &mut |stmt| match &stmt.kind {
            HirStmtKind::TraitDef { .. } => trait_defs.push(stmt),
            HirStmtKind::ImplDef { .. } => impl_defs.push(stmt),
            _ => {}
        });
        for stmt in trait_defs {
            self.register_trait_signatures(stmt);
        }
        for stmt in impl_defs {
            if duplicate_impl_origins.contains(&crate::typeck::rules::traits::local_origin(stmt)) {
                continue;
            }
            self.register_impl_signatures(stmt);
        }
    }

    pub(super) fn validate_dyn_trait_coercion(
        &mut self,
        value_ty: &Type,
        trait_name: &str,
        span: Span,
    ) {
        if !self.inference.trait_defs.contains_key(trait_name) {
            return;
        }
        let resolved = self.apply(value_ty);
        if matches!(
            resolved,
            Type::Error | Type::Unknown | Type::TypeVar(_) | Type::TraitObject { .. }
        ) || super::type_util::is_open_operand(&resolved)
        {
            return;
        }
        let Some(actual_name) = concrete_type_name(&resolved) else {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: format!("type implementing trait '{trait_name}'"),
                got: format!(
                    "'{}' does not implement trait '{trait_name}'",
                    resolved.name()
                ),
                span: Some(span),
            });
            return;
        };
        let implements = self.impl_trait_pairs.iter().any(|(implemented, target)| {
            target.eq_ignore_ascii_case(&actual_name)
                && implemented.eq_ignore_ascii_case(trait_name)
        });
        if !implements {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: format!("type implementing trait '{trait_name}'"),
                got: format!("type '{actual_name}' does not implement trait '{trait_name}'"),
                span: Some(span),
            });
        }
    }

    pub(super) fn check_trait_hierarchy(&mut self, program: &HirProgram) {
        let mut decl_spans: HashMap<String, Span> = HashMap::new();
        walk_stmts(program, &mut |stmt| {
            if let HirStmtKind::TraitDef { name, .. } = &stmt.kind {
                decl_spans.entry(name.clone()).or_insert(stmt.span.span);
            }
        });
        let mut names: Vec<String> = self.inference.trait_defs.keys().cloned().collect();
        names.sort();
        let mut reported: HashSet<String> = HashSet::new();
        for start in &names {
            let mut stack: Vec<(String, Vec<String>)> = vec![(start.clone(), vec![start.clone()])];
            let mut cycle: Option<Vec<String>> = None;
            while let Some((current, path)) = stack.pop() {
                let Some(def) = self.inference.trait_defs.get(&current) else {
                    continue;
                };
                for parent in &def.parents {
                    if parent.eq_ignore_ascii_case(start) {
                        cycle = Some(path.clone());
                        break;
                    }
                    if path.iter().any(|seen| seen.eq_ignore_ascii_case(parent)) {
                        continue;
                    }
                    let mut next_path = path.clone();
                    next_path.push(parent.clone());
                    stack.push((parent.clone(), next_path));
                }
                if cycle.is_some() {
                    break;
                }
            }
            let Some(mut members) = cycle else {
                continue;
            };
            members.push(start.clone());
            members.sort();
            let key = members.join(" -> ");
            if !reported.insert(key.clone()) {
                continue;
            }
            let span = decl_spans.get(start).copied().unwrap_or_default();
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: "acyclic trait supertrait hierarchy".to_string(),
                got: format!("cyclic supertrait chain: {key}"),
                span: Some(span),
            });
        }
    }

    pub(super) fn check_impl_trait_completeness(&mut self, program: &HirProgram) {
        let mut impl_stmts: Vec<&HirStmt> = Vec::new();
        let mut impl_spans: HashMap<(String, String, String), Span> = HashMap::new();
        walk_stmts(program, &mut |stmt| {
            if matches!(
                &stmt.kind,
                HirStmtKind::ImplDef {
                    trait_name: Some(_),
                    ..
                }
            ) {
                impl_stmts.push(stmt);
                if let HirStmtKind::ImplDef {
                    param_kinds,
                    trait_name: Some(trait_name),
                    trait_generics,
                    target_type,
                    target_generics,
                    methods,
                    ..
                } = &stmt.kind
                {
                    let binders = crate::typeck::rules::traits::impl_binders(param_kinds);
                    let impl_key = crate::typeck::rules::traits::impl_key(
                        trait_name,
                        target_type,
                        trait_generics,
                        target_generics,
                        &binders,
                    );
                    for method in methods {
                        impl_spans.insert(
                            (trait_name.clone(), impl_key.clone(), method.name.clone()),
                            stmt.span.span,
                        );
                    }
                }
            }
        });
        for stmt in impl_stmts {
            let HirStmtKind::ImplDef {
                trait_name: Some(trait_name),
                target_type,
                methods,
                ..
            } = &stmt.kind
            else {
                continue;
            };
            let Some(def) = self.inference.trait_defs.get(trait_name) else {
                continue;
            };
            let required: Vec<String> = def
                .methods
                .iter()
                .filter(|method| !method.has_default)
                .map(|method| method.name.clone())
                .collect();
            for method_name in required {
                if methods.iter().any(|method| method.name == method_name) {
                    continue;
                }
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!(
                        "all required methods of trait '{trait_name}' on '{target_type}'"
                    ),
                    got: format!("missing method '{method_name}'"),
                    span: Some(stmt.span.span),
                });
            }
        }

        let impl_trait_generics: HashMap<String, Vec<Type>> = self
            .visible_impl_records
            .iter()
            .map(|record| (record.key.clone(), record.trait_generics.clone()))
            .collect();
        let trait_param_orders: HashMap<String, Vec<String>> = self
            .inference
            .trait_defs
            .iter()
            .map(|(name, def)| (name.clone(), def.type_params.clone()))
            .collect();
        let impl_signatures = self.trait_impl_methods.clone();
        for impl_sig in impl_signatures {
            let Some(trait_name) = impl_sig.trait_name.as_deref() else {
                continue;
            };
            let Some(trait_sig) = self
                .trait_method_sigs
                .iter()
                .find(|signature| {
                    signature.trait_name.as_deref() == Some(trait_name)
                        && signature.name == impl_sig.name
                })
                .cloned()
            else {
                continue;
            };
            let span = impl_spans
                .get(&(
                    trait_name.to_string(),
                    impl_sig.impl_key.clone(),
                    impl_sig.name.clone(),
                ))
                .copied();
            if impl_sig.has_self != trait_sig.has_self {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("trait method '{trait_name}::{}' self shape", impl_sig.name),
                    got: "impl method self shape does not match the trait".to_string(),
                    span,
                });
                continue;
            }
            if impl_sig.params.len() != trait_sig.params.len() {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!(
                        "trait method '{trait_name}::{}' parameter count {}",
                        impl_sig.name,
                        trait_sig.params.len()
                    ),
                    got: format!("impl parameter count {}", impl_sig.params.len()),
                    span,
                });
                continue;
            }
            let trait_mapping: HashMap<String, Type> = match (
                trait_param_orders.get(trait_name),
                impl_trait_generics.get(&impl_sig.impl_key),
            ) {
                (Some(params), Some(args)) => params
                    .iter()
                    .zip(args.iter())
                    .map(|(param, arg)| (param.clone(), arg.clone()))
                    .collect(),
                _ => HashMap::new(),
            };
            for (index, (trait_param, impl_param)) in
                trait_sig.params.iter().zip(&impl_sig.params).enumerate()
            {
                let trait_param = Self::project_trait_contract_type(
                    trait_param,
                    trait_name,
                    &trait_sig,
                    &impl_sig.receiver_ty,
                    &trait_mapping,
                );
                if Self::usable_contract_type(&trait_param)
                    && Self::usable_contract_type(impl_param)
                    && !trait_param.subtype_of(impl_param)
                {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: format!(
                            "trait method '{trait_name}::{}' parameter {} to accept {}",
                            impl_sig.name,
                            index + 1,
                            trait_param.name()
                        ),
                        got: format!("impl parameter is {}", impl_param.name()),
                        span,
                    });
                }
            }
            let trait_ret = Self::project_trait_contract_type(
                &trait_sig.ret,
                trait_name,
                &trait_sig,
                &impl_sig.receiver_ty,
                &trait_mapping,
            );
            if Self::usable_contract_type(&trait_ret)
                && Self::usable_contract_type(&impl_sig.ret)
                && !impl_sig.ret.subtype_of(&trait_ret)
            {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!(
                        "trait method '{trait_name}::{}' return type {}",
                        impl_sig.name,
                        trait_ret.name()
                    ),
                    got: format!("impl return type is {}", impl_sig.ret.name()),
                    span,
                });
            }
        }
    }

    pub(super) fn check_impl_trait_effect_contracts(&mut self) {
        let keys: Vec<MethodEffectKey> = self
            .method_effect_rows
            .keys()
            .filter(|key| matches!(key, MethodEffectKey::Impl(key) if !key.trait_name.is_empty()))
            .cloned()
            .collect();
        let mut errors: Vec<TypeError> = Vec::new();
        for key in keys {
            let MethodEffectKey::Impl(impl_key) = key else {
                continue;
            };
            let trait_name = &impl_key.trait_name;
            let method = &impl_key.method;
            let Some(def) = self.inference.trait_defs.get(trait_name) else {
                continue;
            };
            let Some(declared) = def
                .methods
                .iter()
                .find(|method_def| method_def.name == *method)
                .and_then(|method_def| method_def.effect_row.clone())
            else {
                continue;
            };
            if declared.is_open() {
                continue;
            }
            let Some(row) = self
                .method_effect_rows
                .get(&MethodEffectKey::Impl(impl_key.clone()))
            else {
                continue;
            };
            let allowed = declared.labels();
            let forbidden: Vec<&str> = row
                .labels()
                .into_iter()
                .filter(|label| !allowed.contains(label))
                .collect();
            if forbidden.is_empty() {
                continue;
            }
            errors.push(to_external(externalize_hm_error(
                HmTypeError::EffectRowMismatch {
                    expected: format!(
                        "trait '{trait_name}' contract declared effect row `! {declared}`"
                    ),
                    got: format!(
                        "impl method '{method}' body performs forbidden effect(s): {}",
                        forbidden.join(", ")
                    ),
                    span: None,
                },
            )));
        }
        self.errors.extend(errors);
    }
}
