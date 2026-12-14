//! HIR 侧 import 符号预扫描 producer（producer 2）。
//!
//! 本模块只实现「HIR 到中性 ModuleDecl」的 producer 转换（含模块自身 HIR HM 推断取
//! 绑定类型）：源码解析、嵌套 import 递归、export 可见性、符号投影、sanitize、名义冲突
//! 与合并全部在 [`crate::typeck::modules`] 的共享核心中，只有一份实现。
//!
//! 对外两个入口：
//! - [`collect_imported_symbols_hir`]：符号表（`typeck::core` 注入 env）；
//! - [`collect_imported_symbols_hir_with_infos`]：符号表 + lowering 元信息
//!   （elaborate 填进 [`crate::hir::typed::TypedHirProgram`]）。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use crate::common::results::MethodReturnKey;
use crate::common::type_error::TypeError;
use crate::common::types::{
    EffectRow, EnumTypeDef, StructFieldTypeDef, StructTypeDef, Type, TypeHint, TypeVarId,
};
use crate::hir::typed::{ImportedModuleInfo, ImportedStructMeta};
use crate::hir::{HirProgram, HirStmt, HirStmtKind, NodeIdGen, parse_hir};
use crate::typeck::modules::{
    ImportedModuleSymbols, ModuleDecl, ModuleDeclKind, ModuleProducer, VirtualModules,
    collect_imported_symbols_with_infos_via,
};
use crate::typeck::solver::{
    EffectSignature, FnParamSpec, HMInference, ImplMethodTypeSig, TraitMethodTypeSig, TraitTypeDef,
};

use super::error::ModuleError;

/// HIR 侧 import 符号预扫描：递归收集 root 顶层 import 的导出符号。
///
/// 与 witness 侧 [`crate::typeck::imports::collect_imported_symbols_with_modules`]
/// 共用同一份 import 规则；本函数只负责选择 HIR producer。
pub fn collect_imported_symbols_hir(
    root: &HirProgram,
    virtual_modules: Option<&VirtualModules>,
) -> (ImportedModuleSymbols, Vec<TypeError>) {
    let (symbols, _infos, errors) = collect_imported_symbols_hir_with_infos(root, virtual_modules);
    (symbols, errors)
}

/// HIR 侧 import 预扫描（含 lowering 元信息）：符号表 + 导入模块元信息 + 诊断。
///
/// 符号与元信息走同一次递归（共享核心的缓存与防环对两者同时生效）；元信息按导入
/// 出现顺序排列，同名项由后出现的模块覆盖（与 lowering 的 `insert` 语义一致）。
pub fn collect_imported_symbols_hir_with_infos(
    root: &HirProgram,
    virtual_modules: Option<&VirtualModules>,
) -> (
    ImportedModuleSymbols,
    Vec<ImportedModuleInfo>,
    Vec<TypeError>,
) {
    let producer = HirProducer;
    let root_imports = producer.import_paths(root);
    let mut errors = Vec::new();
    if root_imports.is_empty() {
        return (ImportedModuleSymbols::default(), Vec::new(), errors);
    }
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let collection = collect_imported_symbols_with_infos_via(
        &producer,
        root_imports,
        &mut visited,
        &mut errors,
        virtual_modules,
    );
    (collection.symbols, collection.infos, errors)
}

/// HIR producer：只做 parse_hir 与「HIR 到 ModuleDecl」的转换。
struct HirProducer;

impl ModuleProducer for HirProducer {
    type Module = HirProgram;

    fn parse(&self, source: &str) -> Result<HirProgram, ModuleError> {
        let mut ids = NodeIdGen::new();
        // 翻译缺口意味着符号表不可信：按解析失败上报，交由核心统一报错。
        parse_hir(source, &mut ids).map_err(|errors| {
            ModuleError::Parse(
                errors
                    .into_iter()
                    .map(|error| error.to_string())
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        })
    }

    fn import_paths(&self, program: &HirProgram) -> Vec<String> {
        program
            .stmts
            .iter()
            .filter_map(|stmt| match &stmt.kind {
                HirStmtKind::Module(path) | HirStmtKind::Use(path) => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    fn project(
        &self,
        program: &HirProgram,
        nested: &ImportedModuleSymbols,
        errors: &mut Vec<TypeError>,
    ) -> Vec<ModuleDecl> {
        project_module(program, nested, errors)
    }

    /// lowering 元信息：只投影声明头（名义 struct 字段布局与 task 返回类型名）。
    ///
    /// 与旧 lowering 的 scan_imported_struct_meta 同口径：字段/返回的「基础类型名」
    /// 由声明的类型注解直接取（不经过推断），因此只在 lowering 的编译期字段投影与
    /// task 返回类型追踪里作为优化线索使用；缺失时 lowering 回落到动态路径。
    fn lowering_info(&self, program: &HirProgram) -> Option<ImportedModuleInfo> {
        let mut info = ImportedModuleInfo::default();
        for (_, stmt) in top_level_decls(program) {
            match &stmt.kind {
                HirStmtKind::StructDef {
                    name,
                    type_params,
                    const_params,
                    param_kinds,
                    fields,
                } => {
                    let ordered_params = if !param_kinds.is_empty() {
                        param_kinds.iter().map(|(n, _)| n.clone()).collect()
                    } else {
                        type_params
                            .iter()
                            .chain(const_params.iter())
                            .cloned()
                            .collect()
                    };
                    info.struct_metas.push(ImportedStructMeta {
                        name: name.clone(),
                        fields: fields
                            .iter()
                            .map(|field| {
                                (field.name.clone(), hint_base_type_name(&field.type_hint))
                            })
                            .collect(),
                        ordered_params,
                        const_params: const_params.clone(),
                    });
                }
                HirStmtKind::FnDef {
                    name,
                    return_type: Some(rt),
                    ..
                } => {
                    if let Some(base) = hint_base_type_name(rt) {
                        info.task_return_types.push((name.clone(), base));
                    }
                }
                _ => {}
            }
        }
        Some(info)
    }
}

/// Project one graph-resolved module with the shared visibility and sanitization rules.
///
/// Graph validation owns syntax/export errors; module-body diagnostics are emitted by
/// the graph-aware elaboration entry point, so this projection only builds symbols.
pub(crate) fn project_graph_module_symbols(
    program: &HirProgram,
    nested: &ImportedModuleSymbols,
    module_path: &str,
) -> ImportedModuleSymbols {
    let mut errors = Vec::new();
    let decls = project_module(program, nested, &mut errors);
    let decls = apply_export_aliases(program, decls);
    super::decls_to_symbols(decls, module_path)
}

fn apply_export_aliases(program: &HirProgram, decls: Vec<ModuleDecl>) -> Vec<ModuleDecl> {
    decls
        .into_iter()
        .map(|mut decl| {
            let public = program
                .export_aliases()
                .get(&decl.name)
                .cloned()
                .unwrap_or_else(|| decl.name.clone());
            match &mut decl.kind {
                ModuleDeclKind::Struct { def } => def.name = public.clone(),
                ModuleDeclKind::Enum { def } => def.name = public.clone(),
                ModuleDeclKind::Trait { def } => def.name = public.clone(),
                ModuleDeclKind::Impl {
                    trait_name,
                    target_type,
                    ..
                } => {
                    *target_type = public.clone();
                    if let Some(trait_name) = trait_name
                        && let Some(alias) = program.export_aliases().get(trait_name)
                    {
                        *trait_name = alias.clone();
                    }
                }
                ModuleDeclKind::Value { .. }
                | ModuleDeclKind::Alias { .. }
                | ModuleDeclKind::Callable { .. }
                | ModuleDeclKind::EffectSignature { .. } => {}
            }
            decl.name = public;
            decl
        })
        .collect()
}

/// Build lowering metadata from a graph-resolved HIR module.
pub(crate) fn project_graph_lowering_info(program: &HirProgram) -> ImportedModuleInfo {
    let mut info = HirProducer.lowering_info(program).unwrap_or_default();
    for meta in &mut info.struct_metas {
        if let Some(public) = program.export_aliases().get(&meta.name) {
            meta.name = public.clone();
        }
    }
    for (name, _) in &mut info.task_return_types {
        if let Some(public) = program.export_aliases().get(name) {
            *name = public.clone();
        }
    }
    info
}

/// 类型注解的基础类型名（去掉泛型实参）；无名字（如 any）返回 None。
fn hint_base_type_name(hint: &TypeHint) -> Option<String> {
    let ty = hint.to_type();
    let name = ty.name();
    let base = name.split('<').next().unwrap_or("").trim().to_string();
    (!base.is_empty()).then_some(base)
}

/// 顶层声明展平：export 包裹的声明标记为导出（HIR 的 Export 只包一条声明）。
fn top_level_decls(program: &HirProgram) -> Vec<(bool, &HirStmt)> {
    program
        .stmts
        .iter()
        .map(|stmt| match &stmt.kind {
            HirStmtKind::Public { decl, .. } => (true, &**decl),
            _ => (false, stmt),
        })
        .collect()
}

/// 声明产生的名字（值绑定与名义声明都算；impl 没有可引用名字）。
fn declared_name(stmt: &HirStmt) -> Option<&str> {
    match &stmt.kind {
        HirStmtKind::Let { name, .. }
        | HirStmtKind::FnDef { name, .. }
        | HirStmtKind::MacroDef { name, .. }
        | HirStmtKind::KernelDef { name, .. }
        | HirStmtKind::StructDef { name, .. }
        | HirStmtKind::EnumDef { name, .. }
        | HirStmtKind::TraitDef { name, .. }
        | HirStmtKind::TypeAlias { name, .. } => Some(name),
        _ => None,
    }
}

/// HIR 模块到中性声明的转换 + 模块自身 HIR HM 推断。
fn project_module(
    program: &HirProgram,
    nested: &ImportedModuleSymbols,
    errors: &mut Vec<TypeError>,
) -> Vec<ModuleDecl> {
    // 1) 模块自身 HIR HM 推断：嵌套 import 的符号先注入 env，本模块 let 引用它们
    //    时也能推断（传递 import 支持）。
    let inferred = crate::typeck::core::check_module(program, nested);
    errors.extend(inferred.errors);

    let top = top_level_decls(program);
    // 同名声明只要有任何一次被 export 包裹，就按导出处理（与 witness 侧
    // export_names 集合语义一致）。
    let mut exported_flags: HashMap<&str, bool> = HashMap::new();
    for (exported, stmt) in &top {
        if let Some(name) = declared_name(stmt) {
            exported_flags
                .entry(name)
                .and_modify(|flag| *flag |= *exported)
                .or_insert(*exported);
        }
    }

    let mut decls: Vec<ModuleDecl> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // 2) 顶层 let/task 的值绑定：类型取自 HIR HM 的顶层绑定表。
    for (sym, ty_id) in &inferred.top_bindings {
        let name = inferred.results.resolve_symbol(*sym).to_string();
        let ty = inferred.results.resolve_type(*ty_id).clone();
        seen.insert(name.clone());
        decls.push(ModuleDecl {
            exported: exported_flags.get(name.as_str()).copied().unwrap_or(false),
            name: name.clone(),
            kind: ModuleDeclKind::Value { ty: ty.clone() },
        });
        if let Some(runtime) = program.closure_exports().get(name.as_str()) {
            seen.insert(runtime.clone());
            decls.push(ModuleDecl {
                exported: true,
                name: runtime.clone(),
                kind: ModuleDeclKind::Value { ty: ty.clone() },
            });
        }
    }

    // 3) HIR HM 不登记 kernel 绑定：显式补齐，避免导入方引用时报未绑定。
    //    compile-time `MacroDef` 模板保存在 `ModuleGraph::macro_templates`，
    //    在类型检查前展开，不投影为运行期值绑定。
    for (exported, stmt) in &top {
        if let HirStmtKind::KernelDef { name, params, .. } = &stmt.kind {
            // kernel 形参种类由 HIR lowering 完整保留，签名按与 witness 侧
            // 相同的口径投影成 `GpuKernel(Some(形参种类表))`。
            if seen.insert(name.clone()) {
                let signature = params.iter().map(|param| param.ty).collect();
                decls.push(ModuleDecl {
                    exported: *exported,
                    name: name.clone(),
                    kind: ModuleDeclKind::Value {
                        ty: Type::GpuKernel(Some(signature)),
                    },
                });
            }
        }
    }

    // 4) 类型别名：语法期目标类型原样投影（与 witness 侧同口径）；同时收集原始
    //    别名表，供后续与 HM 相同的别名解析。
    let mut alias_types: BTreeMap<String, Type> = BTreeMap::new();
    for (exported, stmt) in &top {
        if let HirStmtKind::TypeAlias { name, target } = &stmt.kind {
            let ty = target.to_type().clone();
            alias_types.insert(name.clone(), ty.clone());
            decls.push(ModuleDecl {
                exported: *exported,
                name: name.clone(),
                kind: ModuleDeclKind::Alias { ty },
            });
        }
    }

    // 5) 名义声明与 impl：先原样投影声明头，再统一做别名解析与 Self 代换。
    let mut raw_structs: Vec<(bool, StructTypeDef)> = Vec::new();
    let mut raw_enums: Vec<(bool, EnumTypeDef)> = Vec::new();
    let mut raw_traits: Vec<(bool, TraitTypeDef)> = Vec::new();
    let mut unannotated_trait_params: HashSet<(String, String, usize)> = HashSet::new();
    let mut unannotated_trait_returns: HashSet<(String, String)> = HashSet::new();
    for (exported, stmt) in &top {
        match &stmt.kind {
            HirStmtKind::StructDef {
                name,
                type_params,
                const_params,
                param_kinds,
                fields,
            } => {
                raw_structs.push((
                    *exported,
                    StructTypeDef {
                        name: name.clone(),
                        type_params: type_params.clone(),
                        const_params: const_params.clone(),
                        param_kinds: param_kinds.clone(),
                        fields: fields
                            .iter()
                            .map(|field| StructFieldTypeDef {
                                name: field.name.clone(),
                                ty: field.type_hint.to_type().clone(),
                                has_default: field.default.is_some(),
                                tags: field.tags.clone(),
                            })
                            .collect(),
                    },
                ));
            }
            HirStmtKind::EnumDef {
                name,
                type_params,
                const_params,
                param_kinds,
                variants,
            } => {
                raw_enums.push((
                    *exported,
                    EnumTypeDef {
                        name: name.clone(),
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
                    },
                ));
            }
            HirStmtKind::TraitDef {
                name,
                type_params,
                parents,
                methods,
            } => {
                let mut projected_methods = Vec::with_capacity(methods.len());
                for method in methods {
                    let mut method_type_params = method.type_params.clone();
                    let mut used_vars: HashSet<String> = type_params
                        .iter()
                        .chain(method_type_params.iter())
                        .cloned()
                        .collect();
                    let mut params = Vec::new();
                    for (param_index, param) in method
                        .params
                        .iter()
                        .skip(usize::from(method.has_self))
                        .enumerate()
                    {
                        let ty = match &param.type_hint {
                            Some(hint) => hint.to_type().clone(),
                            None => {
                                if *exported {
                                    errors.push(TypeError::new(
                                        stmt.span.span.line + 1,
                                        format!(
                                            "public trait method `{name}::{}` parameter `{}` requires an explicit type annotation",
                                            method.name, param.name
                                        ),
                                    ));
                                }
                                unannotated_trait_params.insert((
                                    name.clone(),
                                    method.name.clone(),
                                    param_index,
                                ));
                                let rigid = allocate_rigid_param(
                                    &mut used_vars,
                                    &format!("_param_{param_index}"),
                                );
                                method_type_params.push(rigid.clone());
                                Type::TypeVar(TypeVarId::Rigid(rigid))
                            }
                        };
                        params.push((param.name.clone(), ty, param.default.is_some()));
                    }
                    let trait_ret_key = MethodReturnKey {
                        target: name.clone(),
                        method: method.name.clone(),
                        trait_name: Some(name.clone()),
                        impl_key: format!("trait:{name}"),
                    };
                    let return_type = if let Some(hint) = &method.return_type {
                        hint.to_type().clone()
                    } else if let Some(checked) = inferred
                        .results
                        .method_return_type(&trait_ret_key)
                        .filter(|ty| !has_recovery_type(ty))
                    {
                        strip_and_register_forall(
                            super::sanitize(checked),
                            &mut used_vars,
                            &mut method_type_params,
                        )
                    } else {
                        if *exported {
                            errors.push(TypeError::new(
                                stmt.span.span.line + 1,
                                format!(
                                    "public trait method `{name}::{}` requires an explicit return type annotation",
                                    method.name
                                ),
                            ));
                        }
                        unannotated_trait_returns.insert((name.clone(), method.name.clone()));
                        let rigid = allocate_rigid_param(&mut used_vars, "_ret");
                        method_type_params.push(rigid.clone());
                        Type::TypeVar(TypeVarId::Rigid(rigid))
                    };
                    projected_methods.push(TraitMethodTypeSig {
                        name: method.name.clone(),
                        type_params: method_type_params,
                        params,
                        return_type,
                        has_self: method.has_self,
                        has_default: method.default_body.is_some(),
                        effect_row: inferred
                            .results
                            .method_effect_row(
                                &crate::typeck::rules::traits::MethodEffectKey::trait_default(
                                    name,
                                    &method.name,
                                ),
                            )
                            .cloned()
                            .or_else(|| method.effect_annotation.clone()),
                    });
                }
                raw_traits.push((
                    *exported,
                    TraitTypeDef {
                        name: name.clone(),
                        type_params: type_params.clone(),
                        parents: parents.clone(),
                        methods: projected_methods,
                    },
                ));
            }
            _ => {}
        }
    }

    // 与 HM precompute_type_defs 相同的两遍做法：先登记全部原始别名与名义名字
    // （别名解析需要知道哪些名字是名义类型），再逐条解析并回填。
    let mut resolver = HMInference::new();
    resolver.type_aliases = alias_types.into_iter().collect();
    for (_, def) in &raw_structs {
        resolver.struct_defs.insert(def.name.clone(), def.clone());
    }
    for (_, def) in &raw_enums {
        resolver.enum_defs.insert(def.name.clone(), def.clone());
    }
    let raw_aliases = resolver.type_aliases.clone();
    for (name, target) in raw_aliases {
        let resolved = resolver.resolve_type_aliases(&target);
        resolver.type_aliases.insert(name, resolved);
    }

    for (exported, mut def) in raw_structs {
        for field in &mut def.fields {
            field.ty = resolver.resolve_type_aliases(&field.ty);
        }
        decls.push(ModuleDecl {
            exported,
            name: def.name.clone(),
            kind: ModuleDeclKind::Struct { def },
        });
    }
    for (exported, mut def) in raw_enums {
        for (_, payload_types) in &mut def.variants {
            for payload in payload_types.iter_mut() {
                *payload = resolver.resolve_type_aliases(payload);
            }
        }
        decls.push(ModuleDecl {
            exported,
            name: def.name.clone(),
            kind: ModuleDeclKind::Enum { def },
        });
    }
    let mut resolved_traits: HashMap<String, TraitTypeDef> = HashMap::new();
    for (exported, mut def) in raw_traits {
        for method in &mut def.methods {
            for (_, ty, _) in &mut method.params {
                *ty = resolver.resolve_type_aliases(ty);
            }
            method.return_type = resolver.resolve_type_aliases(&method.return_type);
        }
        resolved_traits.insert(def.name.clone(), def.clone());
        decls.push(ModuleDecl {
            exported,
            name: def.name.clone(),
            kind: ModuleDeclKind::Trait { def },
        });
    }

    // 6) impl 声明：目标类型解析与 Self 代换复用 HMInference 的现有规则
    //    （resolve_impl_target_type / substitute_self_type），不另写一份。
    for (exported, stmt) in &top {
        let HirStmtKind::ImplDef {
            type_params,
            const_params,
            param_kinds,
            trait_name,
            trait_generics,
            target_type,
            target_generics,
            methods,
            ..
        } = &stmt.kind
        else {
            continue;
        };
        let self_type = resolver.resolve_impl_target_type(target_type, target_generics);
        let target_key = method_return_target_key(&self_type, target_type);
        let impl_visible = *exported
            || exported_flags
                .get(target_type.as_str())
                .copied()
                .unwrap_or(false)
            || trait_name.as_ref().is_some_and(|trait_name| {
                exported_flags
                    .get(trait_name.as_str())
                    .copied()
                    .unwrap_or(false)
            });
        let target_type_params = resolver
            .struct_defs
            .get(target_type)
            .map(|def| {
                if !def.param_kinds.is_empty() {
                    def.param_kinds.iter().map(|(n, _)| n.clone()).collect()
                } else {
                    let mut params = def.type_params.clone();
                    for param in &def.const_params {
                        if !params.contains(param) {
                            params.push(param.clone());
                        }
                    }
                    params
                }
            })
            .or_else(|| {
                resolver.enum_defs.get(target_type).map(|def| {
                    if !def.param_kinds.is_empty() {
                        def.param_kinds.iter().map(|(n, _)| n.clone()).collect()
                    } else {
                        let mut params = def.type_params.clone();
                        for param in &def.const_params {
                            if !params.contains(param) {
                                params.push(param.clone());
                            }
                        }
                        params
                    }
                })
            })
            .unwrap_or_else(|| type_params.clone());
        let binders =
            crate::typeck::rules::traits::impl_binders(type_params, const_params, param_kinds);
        let impl_identity = crate::typeck::rules::traits::impl_key(
            trait_name.as_deref().unwrap_or_default(),
            target_type,
            trait_generics,
            target_generics,
            &binders,
        );
        let trait_def = trait_name.as_ref().and_then(|trait_name| {
            resolved_traits
                .get(trait_name)
                .or_else(|| nested.trait_defs.get(trait_name))
        });
        let mut signatures = Vec::with_capacity(methods.len());
        for method in methods {
            let trait_method_sig = trait_def.and_then(|def| {
                def.methods
                    .iter()
                    .find(|candidate| candidate.name == method.name)
            });
            let mut all_type_params = type_params.clone();
            for type_param in &method.type_params {
                if !all_type_params.contains(type_param) {
                    all_type_params.push(type_param.clone());
                }
            }
            let mut used_vars: HashSet<String> = target_type_params
                .iter()
                .chain(all_type_params.iter())
                .cloned()
                .collect();
            let mut params = Vec::with_capacity(method.params.len());
            for (param_index, param) in method
                .params
                .iter()
                .skip(usize::from(method.has_self))
                .enumerate()
            {
                let inherited_param = trait_name.as_ref().and_then(|trait_name| {
                    if unannotated_trait_params.contains(&(
                        trait_name.clone(),
                        method.name.clone(),
                        param_index,
                    )) {
                        return None;
                    }
                    trait_method_sig
                        .and_then(|sig| sig.params.get(param_index))
                        .map(|(_, ty, _)| resolver.resolve_type_aliases(ty))
                });
                let raw = if let Some(hint) = &param.type_hint {
                    resolver.resolve_type_aliases(hint.to_type())
                } else if let Some(inherited) = inherited_param {
                    inherited
                } else {
                    if impl_visible {
                        errors.push(TypeError::new(
                            stmt.span.span.line + 1,
                            format!(
                                "public impl method `{target_type}::{}` parameter `{}` requires an explicit type annotation",
                                method.name, param.name
                            ),
                        ));
                    }
                    let rigid =
                        allocate_rigid_param(&mut used_vars, &format!("_param_{param_index}"));
                    all_type_params.push(rigid.clone());
                    Type::TypeVar(TypeVarId::Rigid(rigid))
                };
                params.push((
                    param.name.clone(),
                    HMInference::substitute_self_type(&raw, &self_type),
                    param.default.is_some(),
                ));
            }
            let impl_ret_key = MethodReturnKey {
                target: target_key.clone(),
                method: method.name.clone(),
                trait_name: trait_name.clone(),
                impl_key: impl_identity.clone(),
            };
            let inherited_return = trait_name.as_ref().and_then(|trait_name| {
                if unannotated_trait_returns.contains(&(trait_name.clone(), method.name.clone())) {
                    return None;
                }
                trait_method_sig.map(|sig| resolver.resolve_type_aliases(&sig.return_type))
            });
            let return_raw = if let Some(hint) = &method.return_type {
                resolver.resolve_type_aliases(hint.to_type())
            } else if let Some(checked) = inferred
                .results
                .method_return_type(&impl_ret_key)
                .filter(|ty| !has_recovery_type(ty))
            {
                strip_and_register_forall(
                    super::sanitize(checked),
                    &mut used_vars,
                    &mut all_type_params,
                )
            } else if let Some(inherited) = inherited_return {
                inherited
            } else {
                if impl_visible {
                    errors.push(TypeError::new(
                        stmt.span.span.line + 1,
                        format!(
                            "public impl method `{target_type}::{}` requires an explicit return type annotation",
                            method.name
                        ),
                    ));
                }
                let rigid = allocate_rigid_param(&mut used_vars, "_ret");
                all_type_params.push(rigid.clone());
                Type::TypeVar(TypeVarId::Rigid(rigid))
            };
            let return_type = HMInference::substitute_self_type(&return_raw, &self_type);
            signatures.push(ImplMethodTypeSig {
                name: method.name.clone(),
                type_params: all_type_params,
                target_type_params: target_type_params.clone(),
                receiver_ty: self_type.clone(),
                trait_generics: trait_generics
                    .iter()
                    .map(|hint| resolver.resolve_type_aliases(hint.to_type()))
                    .collect(),
                params,
                return_type,
                has_self: method.has_self,
                // 效果行取 HIR HM 的方法体不动点结果（注解声明行或体推断行）；
                // 推断器未登记该方法时退回 lowering 保留的注解，避免投影丢信息。
                effect_row: inferred
                    .method_effect_rows
                    .get(&crate::typeck::rules::traits::MethodEffectKey::Impl(
                        match &trait_name {
                            Some(trait_name) => {
                                crate::typeck::rules::traits::ImplMethodKey::trait_impl(
                                    trait_name,
                                    target_type,
                                    &method.name,
                                    &impl_identity,
                                )
                            }
                            None => crate::typeck::rules::traits::ImplMethodKey::inherent(
                                target_type,
                                &method.name,
                                &impl_identity,
                            ),
                        },
                    ))
                    .map(|row_id| inferred.results.resolve_effect_row(*row_id).clone())
                    .or_else(|| method.effect_annotation.clone())
                    .unwrap_or(EffectRow::Empty),
            });
        }
        decls.push(ModuleDecl {
            exported: *exported,
            name: target_type.clone(),
            kind: ModuleDeclKind::Impl {
                trait_name: trait_name.clone(),
                trait_generics: trait_generics.clone(),
                target_type: target_type.clone(),
                target_generics: target_generics.clone(),
                binders,
                methods: signatures,
            },
        });
    }

    // 7) 调用契约：FnDef 的 arity 与形参规范可由 HIR 直接得到；effect row 取
    //    HIR HM 的效果行推断结果（注解声明行或体行不动点），使导入方在调用点
    //    看到被导入函数的完整效果行。
    let mut callable_seen: HashSet<String> = HashSet::new();
    for (exported, stmt) in &top {
        let HirStmtKind::FnDef {
            name,
            params,
            effect_annotation,
            ..
        } = &stmt.kind
        else {
            continue;
        };
        let has_default: Vec<bool> = params.iter().map(|param| param.default.is_some()).collect();
        let min_arity = has_default.iter().filter(|has| !**has).count();
        let param_spec = FnParamSpec {
            names: params.iter().map(|param| param.name.clone()).collect(),
            has_default,
            min_arity,
        };
        // 效果行优先取 HIR HM 的推断结果（注解声明行或体行不动点）；
        // 推断器未登记该名字时退回注解，保证投影不丢信息。
        let effect_row = inferred
            .results
            .symbols()
            .lookup(name)
            .and_then(|sym| inferred.fn_effect_rows.get(&sym))
            .map(|row_id| inferred.results.resolve_effect_row(*row_id).clone())
            .or_else(|| effect_annotation.clone());
        let mut projected = vec![(name.clone(), *exported)];
        if let Some(runtime) = program.closure_exports().get(name).cloned() {
            projected.push((runtime, true));
        }
        for (projected_name, exported) in projected {
            if !callable_seen.insert(projected_name.clone()) {
                continue; // 与 HM 的 entry().or_insert 同口径：同名先出现者生效。
            }
            decls.push(ModuleDecl {
                exported,
                name: projected_name,
                kind: ModuleDeclKind::Callable {
                    arity: Some(params.len()),
                    param_spec: Some(param_spec.clone()),
                    effect_row: effect_row.clone(),
                },
            });
        }
    }

    // 8) effect 声明：HIR lowering 已为 effect 声明建 `HirStmtKind::EffectSig`
    //    节点，签名原样投影进导入符号表（effect 契约不受 export 限制）。
    for (exported, stmt) in &top {
        if let HirStmtKind::EffectSig {
            name,
            params,
            result,
        } = &stmt.kind
        {
            decls.push(ModuleDecl {
                exported: *exported,
                name: name.clone(),
                kind: ModuleDeclKind::EffectSignature {
                    signature: EffectSignature {
                        params: params.iter().map(|hint| hint.to_type().clone()).collect(),
                        result: result
                            .as_ref()
                            .map(|hint| hint.to_type().clone())
                            .unwrap_or(Type::Nil),
                    },
                },
            });
        }
    }

    decls
}

fn allocate_rigid_param(used: &mut HashSet<String>, base: &str) -> String {
    if used.insert(base.to_string()) {
        return base.to_string();
    }
    let mut index = 0usize;
    loop {
        let candidate = format!("{base}_{index}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        index += 1;
    }
}

fn strip_and_register_forall(
    ty: Type,
    used: &mut HashSet<String>,
    type_params: &mut Vec<String>,
) -> Type {
    match ty {
        Type::ForAll(vars, inner) => {
            for var in vars {
                if let TypeVarId::Rigid(name) = var
                    && used.insert(name.clone())
                {
                    type_params.push(name);
                }
            }
            *inner
        }
        other => other,
    }
}

fn has_recovery_type(ty: &Type) -> bool {
    match ty {
        Type::Unknown | Type::Error => true,
        Type::List(inner)
        | Type::Channel(inner)
        | Type::TaskHandle(inner)
        | Type::ForAll(_, inner) => has_recovery_type(inner),
        Type::Dict(key, value) | Type::Result_(key, value) | Type::Cons(key, value) => {
            has_recovery_type(key) || has_recovery_type(value)
        }
        Type::Arrow(input, output, _) => has_recovery_type(input) || has_recovery_type(output),
        Type::Tuple(items) => items.iter().any(|item| has_recovery_type(item)),
        Type::Union(items) => items.iter().any(has_recovery_type),
        Type::Concrete {
            generics, traits, ..
        } => generics.iter().any(has_recovery_type) || traits.iter().any(has_recovery_type),
        Type::Trait { generics, .. } | Type::TraitObject { generics, .. } => {
            generics.iter().any(has_recovery_type)
        }
        Type::Tensor { dtype, .. } => has_recovery_type(dtype),
        _ => false,
    }
}

fn method_return_target_key(self_type: &Type, fallback: &str) -> String {
    match self_type {
        Type::Concrete { name, .. } | Type::Trait { name, .. } => name.clone(),
        Type::TraitObject { trait_name, .. } => trait_name.clone(),
        Type::Int => "int".to_string(),
        Type::Float => "float".to_string(),
        Type::Scalar(dtype) => dtype.canonical_type_name().to_string(),
        Type::String => "string".to_string(),
        Type::Bytes => "bytes".to_string(),
        Type::Char => "char".to_string(),
        Type::Bool => "bool".to_string(),
        Type::Nil => "nil".to_string(),
        Type::List(_) => "list".to_string(),
        Type::Dict(_, _) => "dict".to_string(),
        Type::Tensor { .. } => "Tensor".to_string(),
        Type::DynTensor => "DynTensor".to_string(),
        Type::Channel(_) => "channel".to_string(),
        Type::TaskHandle(_) => "task_handle".to_string(),
        Type::Context => "context".to_string(),
        Type::TcpListener => "tcp_listener".to_string(),
        Type::TcpStream => "tcp_stream".to_string(),
        Type::TlsListener => "tls_listener".to_string(),
        Type::TlsStream => "tls_stream".to_string(),
        Type::ComputeDag => "compute_dag".to_string(),
        Type::KVAllocator => "kv_allocator".to_string(),
        Type::MemoryPool => "memory_pool".to_string(),
        Type::ProcessGroup => "process_group".to_string(),
        Type::TraceProfiler => "trace_profiler".to_string(),
        Type::CheckedPath => "checked_path".to_string(),
        Type::GpuKernel(_) => "gpu_kernel".to_string(),
        ty if crate::common::numeric_cast::is_numeric_scalar_receiver(ty) => "number".to_string(),
        _ => fallback.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::common::kernel_ir::KernelParamType;

    fn parse_hir_root(source: &str) -> HirProgram {
        let mut ids = NodeIdGen::new();
        parse_hir(source, &mut ids)
            .unwrap_or_else(|errors| panic!("测试源码的 HIR 翻译必须成功: {errors:?}"))
    }

    fn virtual_modules(entries: &[(&str, &str)]) -> HashMap<String, String> {
        entries
            .iter()
            .map(|(path, source)| ((*path).to_string(), (*source).to_string()))
            .collect()
    }

    fn collect_hir(
        source: &str,
        modules: &[(&str, &str)],
    ) -> (ImportedModuleSymbols, Vec<TypeError>) {
        let program = parse_hir_root(source);
        let modules = virtual_modules(modules);
        collect_imported_symbols_hir(&program, Some(&modules))
    }

    fn binding_type<'a>(symbols: &'a ImportedModuleSymbols, name: &str) -> Option<&'a Type> {
        symbols
            .env_bindings
            .iter()
            .find_map(|(binding, ty)| (binding == name).then_some(ty))
    }

    #[test]
    fn hir_std_module_symbols_are_available() {
        let (symbols, errors) = collect_hir("mod \"std/json\"\n", &[]);
        assert!(errors.is_empty(), "std import 不应报错: {errors:?}");
        let parse_ty = binding_type(&symbols, "json_parse").expect("std/json 的导出 task 必须可见");
        assert!(
            matches!(parse_ty, Type::Arrow(..)),
            "导出 task 应投影成箭头类型，实际 {parse_ty:?}"
        );
        assert_eq!(symbols.fn_arities.get("json_parse"), Some(&1));
        let spec = symbols
            .fn_param_specs
            .get("json_parse")
            .expect("导出 task 必须带形参规范");
        assert_eq!(spec.names, vec!["text".to_string()]);
        assert_eq!(spec.min_arity, 1);
    }

    #[test]
    fn hir_export_visibility_is_enforced() {
        let module = "pub fn pub_fn(x: int) -> int {\n  return x\n}\nfn priv_fn(x: int) -> int {\n  return x\n}\npub let pub_value = 10\nlet priv_value = 20\n";
        let (symbols, errors) = collect_hir("mod \"mod_a.mora\"\n", &[("mod_a.mora", module)]);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(matches!(
            binding_type(&symbols, "pub_fn"),
            Some(Type::Arrow(..))
        ));
        assert_eq!(binding_type(&symbols, "pub_value"), Some(&Type::Int));
        assert_eq!(
            binding_type(&symbols, "priv_fn"),
            None,
            "未导出 task 不得泄漏"
        );
        assert_eq!(
            binding_type(&symbols, "priv_value"),
            None,
            "未导出 let 不得泄漏"
        );
        assert_eq!(symbols.fn_arities.get("pub_fn"), Some(&1));
        assert_eq!(symbols.fn_arities.get("priv_fn"), None);
    }

    #[test]
    fn hir_exported_enum_is_visible() {
        let module = "pub enum Color {\n  Red\n  Blue\n}\nenum Private {\n  Hidden\n}\n";
        let (symbols, errors) = collect_hir("mod \"mod_a.mora\"\n", &[("mod_a.mora", module)]);
        assert!(errors.is_empty(), "{errors:?}");
        let color = symbols.enum_defs.get("Color").expect("pub enum 必须可见");
        assert_eq!(
            color
                .variants
                .iter()
                .map(|(name, _)| name.clone())
                .collect::<Vec<String>>(),
            vec!["Red".to_string(), "Blue".to_string()]
        );
        assert!(
            !symbols.enum_defs.get("Private").is_some(),
            "未导出 enum 不得泄漏"
        );
    }

    #[test]
    fn hir_nested_import_propagates_symbols_and_types() {
        let modules = [
            ("mod_b.mora", "pub let base = 41\n"),
            (
                "mod_a.mora",
                "mod \"mod_b.mora\"\npub let derived = base + 1\n",
            ),
        ];
        let (symbols, errors) = collect_hir("mod \"mod_a.mora\"\n", &modules);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            binding_type(&symbols, "derived"),
            Some(&Type::Int),
            "HIR 路径必须把嵌套 import 的符号注入模块推断"
        );
        assert_eq!(
            binding_type(&symbols, "base"),
            Some(&Type::Int),
            "嵌套 import 的符号应继续向外传播"
        );
    }

    #[test]
    fn hir_cross_module_nominal_conflict_is_reported() {
        let modules = [
            ("mod_a.mora", "pub struct P {\n  x: int\n}\n"),
            ("mod_b.mora", "pub struct P {\n  y: string\n}\n"),
        ];
        let (symbols, errors) = collect_hir("mod \"mod_a.mora\"\nmod \"mod_b.mora\"\n", &modules);
        assert_eq!(
            errors.len(),
            1,
            "跨模块同名名义类型必须报一条类型错误: {errors:?}"
        );
        assert!(
            errors[0].message.contains('P'),
            "错误信息应点名冲突类型: {}",
            errors[0].message
        );
        assert_eq!(symbols.struct_defs.collisions().len(), 1);
        assert!(symbols.struct_defs.get("P").is_some(), "冲突时保留先到定义");
    }

    #[test]
    fn hir_impl_visibility_follows_export_markers() {
        let modules = [
            (
                "mod_a.mora",
                "pub struct Box {\n  value: int\n}\npub impl Box {\n  fn get(self) -> int {\n    return self.value\n  }\n}\n",
            ),
            (
                "mod_b.mora",
                "struct Hidden {\n  value: int\n}\nimpl Hidden {\n  fn peek(self) -> int {\n    return self.value\n  }\n}\n",
            ),
            (
                "mod_c.mora",
                "struct Mystery {\n  value: int\n}\npub impl Mystery {\n  fn reveal(self) -> int {\n    return self.value\n  }\n}\n",
            ),
        ];
        let (symbols, errors) = collect_hir(
            "mod \"mod_a.mora\"\nmod \"mod_b.mora\"\nmod \"mod_c.mora\"\n",
            &modules,
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert!(
            symbols.inherent_impls.keys().any(|key| {
                key.target_type == "Box" && key.method == "get" && key.trait_name.is_empty()
            }),
            "导出结构体的 impl 必须可见"
        );
        assert!(
            !symbols.inherent_impls.keys().any(|key| {
                key.target_type == "Hidden" && key.method == "peek" && key.trait_name.is_empty()
            }),
            "私有结构体的私有 impl 不得传播"
        );
        assert!(
            symbols.inherent_impls.keys().any(|key| {
                key.target_type == "Mystery" && key.method == "reveal" && key.trait_name.is_empty()
            }),
            "export impl 必须可见（即使目标类型未导出）"
        );
    }

    #[test]
    fn hir_exported_kernel_projects_typed_signature() {
        let module = "pub kernel saxpy(a: f32, x: buf<f32>, out: buf<f32>, n: i32) {\n}\nkernel private_k(a: f64) {\n}\n";
        let (symbols, errors) = collect_hir("mod \"mod_a.mora\"\n", &[("mod_a.mora", module)]);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            binding_type(&symbols, "saxpy"),
            Some(&Type::GpuKernel(Some(vec![
                KernelParamType::F32,
                KernelParamType::BufF32,
                KernelParamType::BufF32,
                KernelParamType::I32,
            ]))),
            "导出 kernel 的形参种类必须随符号投影，而不是未知签名"
        );
        assert_eq!(
            binding_type(&symbols, "private_k"),
            None,
            "未导出 kernel 不得泄漏"
        );
    }

    #[test]
    fn hir_exported_macro_is_not_projected_as_runtime_any_value() {
        let module =
            "pub macro add(a, b) {\na + b\n}\npub macro ping() {\n42\n}\nmacro hidden(x) {\nx\n}\n";
        let (symbols, errors) = collect_hir("mod \"mod_a.mora\"\n", &[("mod_a.mora", module)]);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            binding_type(&symbols, "add"),
            None,
            "编译期宏模板不得投影为运行期动态值绑定"
        );
        assert_eq!(
            binding_type(&symbols, "ping"),
            None,
            "零参编译期宏模板不得投影为运行期动态值绑定"
        );
        assert_eq!(binding_type(&symbols, "hidden"), None, "未导出宏不得泄漏");
    }

    #[test]
    fn hir_import_read_failure_is_reported() {
        let path = "missing_module_xyz.mora";
        let program = parse_hir_root(&format!("mod \"{path}\"\n"));
        let (symbols, errors) = collect_imported_symbols_hir(&program, None);
        let io_detail = std::fs::read_to_string(path)
            .expect_err("missing module must fail")
            .to_string();
        assert!(symbols.env_bindings.is_empty());
        assert_eq!(errors.len(), 1);
        assert_eq!(
            errors[0].message,
            format!("import error: failed to read {path}: {io_detail}")
        );
    }

    #[test]
    fn hir_import_parse_failure_preserves_exact_diagnostic() {
        let path = "broken_module.mora";
        let source = "let value =\n";
        let mut ids = NodeIdGen::new();
        let parse_errors = parse_hir(source, &mut ids)
            .err()
            .expect("invalid source must fail");
        let parse_detail = parse_errors
            .iter()
            .map(|error| error.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        let (symbols, errors) = collect_hir(&format!("mod \"{path}\"\n"), &[(path, source)]);

        assert!(symbols.env_bindings.is_empty());
        assert_eq!(errors.len(), 1);
        assert_eq!(
            errors[0].message,
            format!("import error: failed to parse {path}: parse error: {parse_detail}")
        );
    }
}
