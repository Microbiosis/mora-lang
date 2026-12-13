//! 声明预扫描：内建值名、FnDef/可调用声明、结构体/枚举布局、类型别名、effect 签名、方法签名。

use super::*;

impl Inferencer {
    /// 记录顶层值声明的名字（export 包裹器透明下潜），供 import 预扫描投影。
    pub(crate) fn collect_top_level_names(&mut self, program: &HirProgram) {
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

    /// 同名名义类型检查（规范 §3.6：`struct` / `enum` / `trait` 共用一个名义命名空间）。
    ///
    /// 旧 HM 在 `precompute_type_defs` 里做同一件事：先到者生效，后到者报
    /// `DuplicateNominalType`（带首次声明位置）。新推断器的布局登记是后写覆盖，
    /// 若不先检查，重复声明会被静默接受。跨模块同名由 import 合并层（
    /// `NominalRegistry::collisions`）负责，这里只查本编译单元。
    pub(crate) fn check_duplicate_nominal_declarations(&mut self, program: &HirProgram) {
        use crate::typeck::solver::error::NominalKind;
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

    /// Check trait-impl coherence through the dedicated trait rule owner.
    pub(crate) fn check_impl_coherence(&mut self, program: &HirProgram) -> HashSet<String> {
        let local = crate::typeck::rules::traits::local_impl_records(program);
        self.visible_impl_records = self.imported_impl_records.clone();
        self.visible_impl_records.extend(local.iter().cloned());
        let duplicates = crate::typeck::rules::traits::duplicate_impls(
            local
                .into_iter()
                .chain(self.imported_impl_records.iter().cloned()),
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
        skipped
    }

    /// 把内建函数名与内建模块对象登记为 Unknown。
    ///
    /// 这是**内建值名环境**，不是上下文关键字白名单：名字全部来自现有注册表
    /// （`common::builtins::builtin_signatures` / `common::builtins::MODULE_OBJECTS` / ambient 模块
    /// `random`），登记只为保证它们作为值出现在已覆盖表达式里时不被误报为未绑定
    /// （旧检查器判 `let a = print` 合法）。迁移期那个把 spawn / perform / handle
    /// 等 13 个构造名塞进来的白名单已随 CST 与 HIR 建节点而删除。
    pub(crate) fn seed_builtin_value_names(&mut self) {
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
            if self.lookup(&name).is_some() {
                continue;
            }
            // 模块对象登记成模块类型：方法分派据此走 module_method_type
            // （与旧 HM 的 BuiltinModule / RandomModule 口径一致）；其余内建自由
            // 函数保持 Unknown（签名不在本构造族内）。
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

    /// 预扫描全部 FnDef 签名（含嵌套定义），使前向调用与递归调用可见。
    ///
    /// 只登记签名，不推断函数体：函数体属于后续构造族。未注解的形参与返回类型
    /// 用 fresh 元变量占位并整体量化，保证每个调用点各自实例化（与旧 HM 在函数
    /// 定义完成后的泛化行为同向），不会把不同调用点的实参类型串成同一个约束。
    pub(crate) fn prescan_fn_defs(&mut self, program: &HirProgram) {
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
            // 与旧 HM 的 precompute_fn_signatures 一致：先出现者生效。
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

    /// 预扫描顶层 `kernel` / `macro` 声明的名字。
    ///
    /// - `kernel`：HIR 已保留完整形参种类表，绑定为 `gpu_kernel(形参种类)`，
    ///   使 `.launch` / `.emit_*` 的实参契约与返回类型在调用点可查；
    /// - `macro`：宏展开在运行期进行，没有可静态实例化的箭头签名，调用结果
    ///   保持 Unknown（但名字必须可见，否则会误报 `Unbound variable`）。
    pub(crate) fn prescan_callable_decls(&mut self, program: &HirProgram) {
        for stmt in &program.stmts {
            let target = match &stmt.kind {
                HirStmtKind::Public { decl, .. } => decl.as_ref(),
                _ => stmt,
            };
            match &target.kind {
                HirStmtKind::KernelDef { name, params, .. } => {
                    self.callable_decls.insert(name.clone());
                    if self.lookup(name).is_some() {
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
                    if self.lookup(name).is_some() {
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

    /// 预扫描全部 struct 声明（含 `export struct` 包裹与嵌套定义）的字段布局。
    ///
    /// 只做纯数据收集：字段类型直接取声明处的 `TypeHint`，不在遍历期推断。
    /// 与 `prescan_fn_defs` 同口径，同名声明先出现者生效。
    pub(crate) fn prescan_struct_layouts(&mut self, program: &HirProgram) {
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

    /// 预扫描全部 enum 声明（含 `export enum` 包裹与嵌套定义）的变体表。
    ///
    /// 只服务 `Try` 的名义枚举解包：变体载荷按声明的类型参数保持刚性形态，
    /// 解包时再用接收者泛型实参代换。import 投影的同名条目保留（本地声明先
    /// 出现者生效，与其它预扫描同口径）。
    pub(crate) fn prescan_enum_layouts(&mut self, program: &HirProgram) {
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

    /// 预扫描全部 `effect` 签名声明，登记 `Perform` 的实参契约与结果类型。
    ///
    /// 签名只做纯数据收集；import 投影的同名条目先出现者生效。
    /// 登记 `type Alias = Target` 别名；注解解析时递归展开（与旧 HM
    /// `precompute_type_defs` 的 type_aliases 投影同一口径）。
    pub(crate) fn prescan_type_aliases(&mut self, program: &HirProgram) {
        walk_stmts(program, &mut |stmt| {
            if let HirStmtKind::TypeAlias { name, target } = &stmt.kind {
                self.hm
                    .type_aliases
                    .insert(name.clone(), target.to_type().clone());
            }
        });
    }

    pub(crate) fn prescan_effect_signatures(&mut self, program: &HirProgram) {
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
                // 未写结果注解的 effect 用 Unknown 占位（旧 HM 用 fresh 元变量：
                // handler 决定具体类型；本推断器没有位点收集，占位后按未覆盖处理）。
                result: result
                    .as_ref()
                    .map(|hint| hint.to_type().clone())
                    .unwrap_or(Type::Unknown),
            };
            self.effect_signatures.insert(name.clone(), signature);
        }
    }

    /// 预扫描全部 trait 声明与 impl 声明，登记方法的两阶段签名。
    ///
    /// 顺序要求：trait 声明先于 impl 声明登记，这样 trait impl 的方法分派能查到
    /// trait 默认方法；struct 字段布局已在前一步登记，目标类型的类型参数名取自
    /// 布局（与旧 HM precompute_type_defs 的 target_tp 口径一致）。
    pub(crate) fn prescan_method_signatures(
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
}
