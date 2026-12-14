//! Inferencer 的构造、import 注入、作用域 env、推断主流程与收尾。

use super::*;

impl Inferencer {
    pub(crate) fn new() -> Self {
        let mut inferencer = Self {
            hm: HMInference::new(),
            scopes: vec![HashMap::new()],
            struct_layouts: HashMap::new(),
            kernel_programs: HashMap::new(),
            enum_layouts: HashMap::new(),
            effect_signatures: HashMap::new(),
            callable_decls: HashSet::new(),
            builtin_value_names: HashSet::new(),
            expr_depth: 0,
            depth_error_reported: false,
            recorded_exprs: Vec::new(),
            recorded_bindings: Vec::new(),
            recorded_fn_returns: Vec::new(),
            recorded_method_returns: Vec::new(),
            recorded_method_resolutions: Vec::new(),
            recorded_trait_resolutions: Vec::new(),
            recorded_kernels: Vec::new(),
            recorded_casts: Vec::new(),
            expr_effect_rows: HashMap::new(),
            top_level_names: Vec::new(),
            fn_signatures: HashMap::new(),
            return_targets: Vec::new(),
            effect_rows: HashMap::new(),
            imported_effect_rows: HashMap::new(),
            imported_method_effect_rows: HashMap::new(),
            imported_effect_methods: Vec::new(),
            imported_impl_records: Vec::new(),
            visible_impl_records: Vec::new(),
            inherent_methods: Vec::new(),
            trait_impl_methods: Vec::new(),
            trait_method_sigs: Vec::new(),
            impl_trait_pairs: Vec::new(),
            trait_table: TraitMethodTable::new(),
            trait_parents: HashMap::new(),
            method_effect_rows: HashMap::new(),
            trait_default_effect_rows: HashMap::new(),
            effect_impl_methods: Vec::new(),
            method_dispatch_rows: RefCell::new(HashMap::new()),
            nominal_names: HashSet::new(),
            effect_receiver_tables: EffectReceiverTables::default(),
            active_const_params: HashSet::new(),
            grad_tracked_tensors: HashSet::new(),
            view_aliased_tensors: HashSet::new(),
            aliased_source_tensors: HashSet::new(),
            fn_param_specs: HashMap::new(),
            active_fn_mut_stack: Vec::new(),
            fn_mutates_tensor_params: HashMap::new(),
            no_grad_depth: 0,
            handler_arg_suppression: 0,
            pool_byte_quotas: HashMap::new(),
            pending_numerics: Vec::new(),
            unpack_counter: 0,
            active_dtype_witnesses: HashMap::new(),
            active_device_witnesses: HashMap::new(),
            active_dim_aliases: HashMap::new(),
            outer_const_params: HashSet::new(),
            active_unpack_skolems: Vec::new(),
            active_dtype_vars: HashSet::new(),
            errors: Vec::new(),
        };
        inferencer.enum_layouts.insert(
            "CastError".to_string(),
            EnumLayout {
                type_params: Vec::new(),
                const_params: Vec::new(),
                param_kinds: Vec::new(),
                variants: vec![
                    ("NotRepresentable".to_string(), Vec::new()),
                    ("Overflow".to_string(), Vec::new()),
                    ("NonFinite".to_string(), Vec::new()),
                ],
            },
        );
        inferencer
    }

    /// 新建推断器并把 import 预扫描得到的符号注入 env。
    pub(crate) fn with_imports(imported: &ImportedModuleSymbols) -> Self {
        let mut inferencer = Self::new();
        inferencer.imported_effect_rows = imported.fn_effect_rows.clone();
        inferencer.imported_method_effect_rows = imported.method_effect_rows.clone();
        inferencer.imported_impl_records = imported.impl_records.clone();
        inferencer.imported_effect_methods = imported
            .inherent_impls
            .iter()
            .chain(imported.trait_impl_methods.iter())
            .filter_map(|(key, signature)| {
                let row = imported
                    .method_effect_rows
                    .get(&crate::typeck::rules::traits::MethodEffectKey::Impl(
                        key.clone(),
                    ))?
                    .clone();
                Some(crate::typeck::rules::effects::EffectImplMethod {
                    key: key.clone(),
                    receiver_ty: signature.receiver_ty.clone(),
                    row,
                })
            })
            .collect();
        // effect 签名与 enum 变体表随 import 注入：Perform 的结果类型、Try 的
        // 名义 Result/Option 解包需要被导入模块的声明。
        for (label, signature) in &imported.effect_signatures {
            inferencer
                .effect_signatures
                .insert(label.clone(), signature.clone());
        }
        for (name, def) in imported.enum_defs.iter() {
            inferencer.enum_layouts.insert(
                name.clone(),
                EnumLayout {
                    type_params: def.type_params.clone(),
                    const_params: def.const_params.clone(),
                    param_kinds: def.param_kinds.clone(),
                    variants: def.variants.clone(),
                },
            );
        }
        inferencer.inject_imported(imported);
        inferencer.inject_imported_nominals(imported);
        inferencer
    }

    /// 把导入符号注入 HM env 与词法基作用域。
    ///
    /// apply_to_hm 让 instantiate_named_binding 能取到导入类型；基作用域注入让
    /// 变量查找直接命中导入名（二者缺一都会导致导入符号被当作未绑定）。
    pub(crate) fn inject_imported(&mut self, imported: &ImportedModuleSymbols) {
        imported.apply_to_hm(&mut self.hm);
        for (name, ty) in &imported.env_bindings {
            self.bind_base(
                name.clone(),
                Binding {
                    mutable: false,
                    ty: ty.clone(),
                    // 导入函数按箭头签名检查（call_arrow_value：元数、实参类型、
                    // 返回类型都来自投影签名），不走本地 FnDef 的两阶段契约。
                    callable: None,
                },
            );
        }
    }

    /// 把导入模块的名义类型布局、impl 方法签名与形参规范注入本推断器。
    ///
    /// 只注入纯数据，不重跑任何检查：字段访问、方法分派、具名实参对齐都需要
    /// 看到导入声明（旧 HM 的 HMInference 由 apply_to_hm 注入同一份数据）。
    pub(crate) fn inject_imported_nominals(&mut self, imported: &ImportedModuleSymbols) {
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
                // 导入投影只有字段布局，没有默认值信息。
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
                method_effect_key: Some(crate::typeck::rules::traits::MethodEffectKey::Impl(
                    key.clone(),
                )),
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
            let trait_name = key.trait_name.clone();
            let target = key.target_type.clone();
            let method = key.method.clone();
            self.trait_impl_methods.push(MethodSignature {
                name: method,
                trait_name: Some(trait_name),
                target_key: target,
                impl_key: key.impl_key.clone(),
                method_effect_key: Some(crate::typeck::rules::traits::MethodEffectKey::Impl(
                    key.clone(),
                )),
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
                    method_effect_key: Some(
                        crate::typeck::rules::traits::MethodEffectKey::trait_default(
                            trait_name,
                            &method.name,
                        ),
                    ),
                    receiver_ty: Type::Any,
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

    pub(crate) fn run(&mut self, program: &HirProgram) {
        self.collect_top_level_names(program);
        // ambient 效果（random / tensor 原地写）的静态签名先于用户声明登记。
        self.seed_ambient_effect_signatures();
        // 同名名义类型检查先于任何登记：重复声明时后写者的定义不得覆盖先写者。
        self.check_duplicate_nominal_declarations(program);
        let duplicate_impl_origins = self.check_impl_coherence(program);
        self.seed_builtin_value_names();
        // 效果行先于签名预扫描计算：注册签名时要用推断结果填充箭头行。
        self.compute_effect_rows(program);
        self.prescan_fn_defs(program);
        // GPU `kernel` / `macro` 是顶层可调用声明：调用点在类型层只需「名字已绑定」
        // （返回类型由运行期/宏展开决定），绑定为 Unknown 可调用量即可，不猜签名。
        self.prescan_callable_decls(program);
        self.prescan_type_aliases(program);
        self.prescan_struct_layouts(program);
        // enum 变体表与 effect 签名表只服务 Try / Perform / Handle 的推论，
        // 不参与签名注册，因此在方法签名预扫描之前登记即可。
        self.prescan_enum_layouts(program);
        self.prescan_effect_signatures(program);
        self.nominal_names = collect_nominal_names(program);
        // 方法签名依赖 struct 布局（目标类型的类型参数名）与效果行（方法体行），
        // 因此排在两者之后、语句推断之前。
        self.prescan_method_signatures(program, &duplicate_impl_origins);
        // trait 继承图与 impl 完整性在语句推断之前检查：环会让方法分派的上溯
        // 递归失去不动点，缺方法则应在编译期就给出具体诊断。
        self.check_trait_hierarchy(program);
        self.check_impl_trait_completeness(program);
        for stmt in &program.stmts {
            let _ = self.infer_stmt(stmt);
        }
        // 推断边界：延迟的数值约束在这里按三遍口径统一求解。
        self.flush_numerics();
        // 最终效果行必须使用推断器已求解的表达式/绑定结论；方法接收者返回类型
        // 由此与真实 infer_method_call 分派保持一致，并据此检查注解和程序边界。
        self.refresh_effect_rows(program);
        self.check_impl_trait_effect_contracts();
        self.check_program_effect_boundary(program);
    }

    pub(crate) fn finish(self) -> HirInferOutput {
        let mut results = TypeckResults::new();
        for (id, raw) in &self.recorded_exprs {
            let _ = results.insert_expr_type(*id, self.hm.subst.apply(raw));
        }
        for (id, raw) in &self.recorded_bindings {
            let _ = results.insert_binding(*id, self.hm.subst.apply(raw));
        }
        // 返回类型结论与表达式/绑定结论走同一口径：记录时是推断中途的原始类型，
        // 这里统一施加**最终**替换，并只保留可作为契约使用的类型。延迟的数值约束
        // 在 `flush_numerics` 才求解，若不重新应用替换，函数返回类型会停留在
        // 尚未定型的元变量上。
        for (name, raw) in self.recorded_fn_returns {
            let ty = self.hm.subst.apply(&raw);
            if Self::usable_contract_type(&ty) {
                let _ = results.insert_fn_return_type(name, ty);
            }
        }
        for (key, raw) in self.recorded_method_returns {
            let ty = self.hm.subst.apply(&raw);
            if Self::usable_contract_type(&ty) {
                let _ = results.insert_method_return_type(key, ty);
            }
        }
        for (key, row) in self
            .imported_method_effect_rows
            .iter()
            .chain(self.method_effect_rows.iter())
        {
            let _ = results.insert_method_effect_row(key.clone(), row.clone());
        }
        // Import pre-scan cannot see root-local impls. Project both imported and
        // local default declarations only after the complete impl set is known.
        let imported_trait_defaults =
            self.imported_method_effect_rows
                .iter()
                .filter_map(|(key, row)| match key {
                    crate::typeck::rules::traits::MethodEffectKey::TraitDefault {
                        trait_name,
                        method,
                    } => Some((trait_name, method, row)),
                    crate::typeck::rules::traits::MethodEffectKey::Impl(_) => None,
                });
        let local_trait_defaults = self
            .trait_default_effect_rows
            .iter()
            .map(|((trait_name, method), row)| (trait_name, method, row));
        for (trait_name, method, row) in imported_trait_defaults.chain(local_trait_defaults) {
            let _ = results.insert_method_effect_row(
                crate::typeck::rules::traits::MethodEffectKey::trait_default(trait_name, method),
                row.clone(),
            );
            for record in &self.visible_impl_records {
                let implemented = &record.trait_name;
                if !crate::typeck::solver::trait_chain_contains(
                    &self.trait_parents,
                    implemented,
                    trait_name,
                ) || self.trait_impl_methods.iter().any(|signature| {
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
                let _ = results.insert_method_effect_row(
                    crate::typeck::rules::traits::MethodEffectKey::Impl(projected),
                    row.clone(),
                );
            }
        }
        for (id, row) in &self.expr_effect_rows {
            let _ = results.insert_expr_effect(*id, row.clone());
        }
        for (id, raw) in self.recorded_method_resolutions {
            let receiver = results.arena_mut().intern(raw.receiver);
            let method = results.symbols_mut().intern(&raw.method);
            let resolution = ResultMethodResolution {
                receiver,
                method,
                owner: raw.owner,
                member: raw.member,
                method_effect_key: raw.method_effect_key,
                has_builtin_signature: raw.has_builtin_signature,
            };
            let _ = results.insert_method_resolution(id, resolution);
        }
        for (id, raw) in self.recorded_trait_resolutions {
            let receiver = results.arena_mut().intern(raw.receiver);
            let trait_name = results.symbols_mut().intern(&raw.trait_name);
            let method = results.symbols_mut().intern(&raw.method);
            let resolution = TraitResolution {
                receiver,
                trait_name,
                method,
                surface: raw.surface,
            };
            let _ = results.insert_trait_resolution(id, resolution);
        }
        for (id, raw) in self.recorded_casts {
            let source = results.arena_mut().intern(self.hm.subst.apply(&raw.source));
            let target = results.arena_mut().intern(self.hm.subst.apply(&raw.target));
            let conclusion = CastConclusion {
                source,
                target,
                kind: raw.kind,
                plan: raw.plan,
            };
            let _ = results.insert_cast_conclusion(id, conclusion);
        }
        for (id, kernel) in self.recorded_kernels {
            let _ = results.insert_compiled_kernel(id, kernel);
        }
        let mut top_bindings = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for name in &self.top_level_names {
            if !seen.insert(name.clone()) {
                continue;
            }
            // kernel / macro 不进入顶层绑定表：它们的签名由 import producer
            // （`typeck::modules::hir::project_module`）按声明头专门投影成
            // `GpuKernel(形参种类)` / 宏形参个数；若这里再投影一次 Unknown，
            // 会覆盖那份更精确的签名。
            if self.callable_decls.contains(name) {
                continue;
            }
            let Some(binding) = self.scopes.first().and_then(|scope| scope.get(name)) else {
                continue;
            };
            top_bindings.push((name.clone(), self.hm.subst.apply(&binding.ty)));
        }
        HirInferOutput {
            results,
            errors: self.errors,
            diagnostics: Vec::new(),
            top_bindings,
            fn_effect_rows: self.effect_rows,
            method_effect_rows: self.method_effect_rows,
            method_dispatch_rows: self.method_dispatch_rows.into_inner(),
            imported_infos: Vec::new(),
            known_named_types: std::collections::HashSet::new(),
        }
    }

    // ------------------------------------------------------------------
    // 作用域
    // ------------------------------------------------------------------

    pub(crate) fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    pub(crate) fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    pub(crate) fn bind_current(&mut self, name: String, binding: Binding) {
        if self.scopes.len() == 1 {
            self.builtin_value_names.remove(&name);
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, binding);
        }
    }

    pub(crate) fn bind_base(&mut self, name: String, binding: Binding) {
        self.builtin_value_names.remove(&name);
        if let Some(scope) = self.scopes.first_mut() {
            scope.insert(name, binding);
        }
    }

    pub(crate) fn lookup(&self, name: &str) -> Option<&Binding> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    /// 当前名字是否仍解析到根作用域里的内建签名绑定。
    pub(crate) fn is_builtin_value_binding(&self, name: &str) -> bool {
        if !self.builtin_value_names.contains(name)
            || !self
                .scopes
                .first()
                .is_some_and(|scope| scope.contains_key(name))
        {
            return false;
        }
        self.scopes
            .iter()
            .rev()
            .position(|scope| scope.contains_key(name))
            == Some(self.scopes.len() - 1)
    }

    // ------------------------------------------------------------------
    // 预扫描：内建名字与 FnDef 签名
    // ------------------------------------------------------------------

    /// 登记 ambient 效果签名（random 族的参数/返回类型；与旧 HM 的种子一致）。
    pub(crate) fn seed_ambient_effect_signatures(&mut self) {
        use crate::common::types::ambient;
        let number = Type::Union(vec![Type::Int, Type::Float]);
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
                vec![Type::List(Box::new(Type::Any))],
                Type::Any,
            ),
            ("random_seed", vec![number], Type::Nil),
            (
                "random_shuffle",
                vec![Type::List(Box::new(Type::Any))],
                Type::List(Box::new(Type::Any)),
            ),
        ];
        for (label, params, result) in entries {
            self.hm
                .effect_signatures
                .entry(label.to_string())
                .or_insert(EffectSignature { params, result });
        }
    }

    /// 效果行树行走可用的表。
    pub(crate) fn row_tables(&self) -> RowTables<'_> {
        RowTables {
            fn_rows: &self.effect_rows,
            impl_methods: &self.effect_impl_methods,
            trait_defaults: &self.trait_default_effect_rows,
            impl_records: &self.visible_impl_records,
            trait_parents: &self.trait_parents,
            dispatch_rows: &self.method_dispatch_rows,
            nominal_names: &self.nominal_names,
            receivers: &self.effect_receiver_tables,
        }
    }

    /// 当前词法环境里可用于效果行接收者解析的绑定类型。
    pub(crate) fn effect_locals(&self) -> Vec<(String, Type)> {
        let mut locals: HashMap<String, Type> = HashMap::new();
        for scope in &self.scopes {
            for (name, binding) in scope {
                let ty = self.hm.subst.apply(&binding.ty);
                if is_open_operand(&ty) && !is_meta(&ty) {
                    locals.remove(name);
                } else {
                    locals.insert(name.clone(), ty);
                }
            }
        }
        locals.into_iter().collect()
    }

    pub(crate) fn compute_effect_rows(&mut self, program: &HirProgram) {
        self.effect_receiver_tables = collect_effect_receiver_tables(program);
        let analysis = precompute_fn_effect_rows(
            program,
            &self.imported_effect_rows,
            &self.imported_method_effect_rows,
            &self.imported_effect_methods,
            &self.trait_parents,
            &self.effect_receiver_tables,
            &self.imported_impl_records,
        );
        self.effect_rows = analysis.fn_rows;
        self.method_effect_rows = analysis.method_rows;
        self.trait_default_effect_rows = analysis.trait_default_rows;
        self.effect_impl_methods = analysis.impl_methods;
        self.method_dispatch_rows = RefCell::new(analysis.dispatch_rows);
        self.expr_effect_rows = analysis.expr_rows;
    }

    pub(crate) fn refresh_effect_rows(&mut self, program: &HirProgram) {
        self.effect_receiver_tables.expr_types = self
            .recorded_exprs
            .iter()
            .map(|(id, ty)| (*id, self.hm.subst.apply(ty)))
            .collect();
        self.effect_receiver_tables.binding_types = self
            .recorded_bindings
            .iter()
            .map(|(id, ty)| (*id, self.hm.subst.apply(ty)))
            .collect();
        let analysis = precompute_fn_effect_rows(
            program,
            &self.imported_effect_rows,
            &self.imported_method_effect_rows,
            &self.imported_effect_methods,
            &self.trait_parents,
            &self.effect_receiver_tables,
            &self.imported_impl_records,
        );
        self.effect_rows = analysis.fn_rows;
        self.method_effect_rows = analysis.method_rows;
        self.trait_default_effect_rows = analysis.trait_default_rows;
        self.effect_impl_methods = analysis.impl_methods;
        self.method_dispatch_rows = RefCell::new(analysis.dispatch_rows);
        self.expr_effect_rows = analysis.expr_rows;
        self.errors.extend(analysis.errors);
        for def in collect_effect_defs(program) {
            let Some(row) = self.effect_rows.get(def.name).cloned() else {
                continue;
            };
            if let Some(signature) = self.fn_signatures.get_mut(def.name) {
                signature.effect_row = row.clone();
            }
            if let Some(binding) = self
                .scopes
                .first_mut()
                .and_then(|scope| scope.get_mut(def.name))
                && let Some(updated) =
                    replace_arrow_effect_rows(&binding.ty, &row, def.params.len().max(1))
            {
                binding.ty = updated;
            }
        }
    }

    pub(crate) fn check_program_effect_boundary(&mut self, program: &HirProgram) {
        let mut errors: Vec<TypeError> = Vec::new();
        {
            let tables = self.row_tables();
            let mut locals: HashMap<String, Type> = HashMap::new();
            for stmt in &program.stmts {
                let target = top_level_decl(stmt);
                let implicit: Vec<(String, Type)> = locals
                    .iter()
                    .map(|(name, ty)| (name.clone(), ty.clone()))
                    .collect();
                let mut ambient: HashSet<String> = HashSet::new();
                let row = effect_row_only(target, &mut ambient, &tables, &implicit);
                if let HirStmtKind::Let { name, .. } = &target.kind {
                    match let_binding_type(target, &locals, &tables) {
                        Some(ty) => {
                            locals.insert(name.clone(), ty);
                        }
                        None => {
                            locals.remove(name);
                        }
                    }
                }
                let offending = row
                    .labels()
                    .into_iter()
                    .find(|label| !crate::common::types::ambient::is_ambient_label(label))
                    .map(|label| label.to_string());
                let Some(label) = offending else {
                    continue;
                };
                errors.push(to_external(externalize_hm_error(
                    HmTypeError::EffectRowMismatch {
                        expected: "no unhandled effects — wrap in a matching `handle` block"
                            .to_string(),
                        got: format!("{{ {label} }}"),
                        span: Some(stmt.span.span),
                    },
                )));
            }
        }
        self.errors.extend(errors);
    }
}
