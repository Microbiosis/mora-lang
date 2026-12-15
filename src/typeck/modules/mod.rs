//! 跨模块 import 解析的共享核心（前端中立），以及虚拟模块表。
//!
//! 本模块是 import 规则的**单一事实源**：文件读取与路径解析、export 可见性判定、
//! 声明到符号的投影、sanitize、impl 可见性、名义冲突报告与合并，全部在这里实现。
//! 前端差异被压到一个 trait（[`ModuleProducer`]）后面：
//!
//! - witness producer（过渡期，C2b 删除）：`&[见证树] -> Vec<ModuleDecl>`
//!   （见 [`crate::typeck::imports`]）；
//! - HIR producer（新栈）：`parse_hir -> Vec<ModuleDecl>`
//!   （见 [`crate::typeck::modules::hir`]）。
//!
//! producer 只做「前端 AST 到中性声明摘要」的转换（含各自前端的类型推断取绑定类型）；
//! 可见性、sanitize、impl 可见性、名义冲突与合并全部由本文件的
//! [`decls_to_symbols`] 与 [`collect_imported_symbols_via`] 统一处理。
//!
//! 虚拟模块表在编译期替代文件系统：`path -> 源码`，供 bundle 预编译、LSP 内存文档
//! 与测试使用；未命中时依次回落到内嵌 std 模块与文件系统。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::common::nominal_registry::NominalRegistry;
use crate::common::type_error::TypeError;
use crate::common::types::{
    DeviceType, DimExpr, EffectRow, EnumTypeDef, ShapeType, StructTypeDef, Type, TypeVarId,
};
use crate::hir::HirProgram;
use crate::hir::typed::ImportedModuleInfo;
use crate::typeck::solver::{EffectSignature, FnParamSpec, ImplMethodTypeSig, TraitTypeDef};

use self::error::ModuleError;

/// 编译期虚拟模块表：`import` 路径到源码的显式映射。
///
/// 查找顺序（见 [`load_module_source`]）：
/// 1. 本表（调用方显式提供，用于 bundle 预编译、LSP 内存文档与测试）；
/// 2. 内嵌 std 模块（[`crate::common::source::resolve_std_module`]）；
/// 3. 文件系统（路径按 import 串原样读取）。
pub type VirtualModules = HashMap<String, String>;

/// Typechecker-local module source and parse errors.
mod error;
/// Compile-time module graph validation and deterministic export projection.
pub mod graph;
pub use self::graph::ModuleParseError;
/// HIR producer：parse_hir -> Vec<ModuleDecl> 与 lowering 元信息投影。
pub mod hir;
/// Library-module HIR top-level whitelist and clause-linked diagnostics.
pub mod library_rules;
/// Compile-time source providers and stable module identity mapping.
pub mod source;

/// v0.98 / Wave 4: import 收集结果 —— env 绑定、effect 签名与名义类型/impl/参数规范全量传播。
#[derive(Debug, Default, Clone)]
pub struct ImportedModuleSymbols {
    pub env_bindings: Vec<(String, Type)>,
    pub effect_signatures: Vec<(String, crate::typeck::solver::EffectSignature)>,
    pub struct_defs: NominalRegistry<StructTypeDef>,
    pub enum_defs: NominalRegistry<EnumTypeDef>,
    pub trait_defs: HashMap<String, TraitTypeDef>,
    pub inherent_impls: HashMap<crate::typeck::rules::traits::ImplMethodKey, ImplMethodTypeSig>,
    pub trait_impl_methods: HashMap<crate::typeck::rules::traits::ImplMethodKey, ImplMethodTypeSig>,
    pub trait_impl_pairs: HashSet<(String, String)>,
    /// Exported trait impl identities with module provenance for coherence checks.
    pub impl_records: Vec<crate::typeck::rules::traits::ImplRecord>,
    pub fn_param_specs: HashMap<String, FnParamSpec>,
    pub fn_arities: HashMap<String, usize>,
    pub fn_effect_rows: HashMap<String, EffectRow>,
    /// 已导出 impl 方法与 trait 默认方法的效果行。impl 行以规范泛型身份
    /// 寻址；trait 默认声明在投影前保持独立声明键。
    pub method_effect_rows: HashMap<crate::typeck::rules::traits::MethodEffectKey, EffectRow>,
    /// 导出的类型别名名（标注校验用：别名是可写标注名）。
    pub type_alias_names: HashSet<String>,
}

impl ImportedModuleSymbols {
    fn extend(&mut self, other: ImportedModuleSymbols) {
        extend_unique_named(&mut self.env_bindings, other.env_bindings);
        extend_unique_named(&mut self.effect_signatures, other.effect_signatures);
        self.struct_defs.merge(other.struct_defs);
        self.enum_defs.merge(other.enum_defs);
        self.trait_defs.extend(other.trait_defs);
        self.inherent_impls.extend(other.inherent_impls);
        self.trait_impl_methods.extend(other.trait_impl_methods);
        self.trait_impl_pairs.extend(other.trait_impl_pairs);
        self.impl_records.extend(other.impl_records);
        self.fn_param_specs.extend(other.fn_param_specs);
        self.fn_arities.extend(other.fn_arities);
        self.fn_effect_rows.extend(other.fn_effect_rows);
        self.method_effect_rows.extend(other.method_effect_rows);
        self.type_alias_names.extend(other.type_alias_names);
    }

    fn extend_ref(&mut self, other: &ImportedModuleSymbols) {
        extend_unique_named(&mut self.env_bindings, other.env_bindings.iter().cloned());
        extend_unique_named(
            &mut self.effect_signatures,
            other.effect_signatures.iter().cloned(),
        );
        self.struct_defs.merge(other.struct_defs.clone());
        self.enum_defs.merge(other.enum_defs.clone());
        self.trait_defs
            .extend(other.trait_defs.iter().map(|(k, v)| (k.clone(), v.clone())));
        self.inherent_impls.extend(
            other
                .inherent_impls
                .iter()
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        self.trait_impl_methods.extend(
            other
                .trait_impl_methods
                .iter()
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        self.trait_impl_pairs
            .extend(other.trait_impl_pairs.iter().cloned());
        self.impl_records.extend(other.impl_records.iter().cloned());
        self.fn_param_specs.extend(
            other
                .fn_param_specs
                .iter()
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        self.fn_arities
            .extend(other.fn_arities.iter().map(|(k, v)| (k.clone(), *v)));
        self.fn_effect_rows.extend(
            other
                .fn_effect_rows
                .iter()
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        self.method_effect_rows.extend(
            other
                .method_effect_rows
                .iter()
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        self.type_alias_names
            .extend(other.type_alias_names.iter().cloned());
    }

    /// Project exported trait-default rows onto every visible implementing target.
    ///
    /// This runs after nested imports have been merged so a trait and its impl may
    /// live in different modules. An explicit impl method always overrides the
    /// default projection for the same key.
    pub(crate) fn project_trait_default_effect_rows(&mut self) {
        let trait_defaults: Vec<(String, String, EffectRow)> = self
            .method_effect_rows
            .iter()
            .filter_map(|(key, row)| match key {
                crate::typeck::rules::traits::MethodEffectKey::TraitDefault {
                    trait_name,
                    method,
                } => Some((trait_name.clone(), method.clone(), row.clone())),
                crate::typeck::rules::traits::MethodEffectKey::Impl(_) => None,
            })
            .collect();
        let trait_parents: HashMap<String, Vec<String>> = self
            .trait_defs
            .iter()
            .map(|(name, def)| (name.clone(), def.parents.clone()))
            .collect();
        for (trait_name, method, row) in trait_defaults {
            for record in &self.impl_records {
                let implemented = &record.trait_name;
                if !crate::typeck::solver::trait_chain_contains(
                    &trait_parents,
                    implemented,
                    &trait_name,
                ) || self.trait_impl_methods.keys().any(|key| {
                    key.impl_key == record.key
                        && key.method == method
                        && (key.trait_name.eq_ignore_ascii_case(implemented)
                            || key.trait_name.eq_ignore_ascii_case(&trait_name))
                }) {
                    continue;
                }
                let projected = crate::typeck::rules::traits::ImplMethodKey::trait_impl(
                    &trait_name,
                    &record.target_type,
                    &method,
                    &record.key,
                );
                self.method_effect_rows.insert(
                    crate::typeck::rules::traits::MethodEffectKey::Impl(projected),
                    row.clone(),
                );
            }
        }
    }

    pub fn apply_to_hm(&self, hm: &mut crate::typeck::solver::HMInference) {
        for (name, ty) in &self.env_bindings {
            hm.env
                .add(&mut hm.symbols, &mut hm.arena, name.clone(), ty.clone());
        }
        for (label, sig) in &self.effect_signatures {
            hm.effect_signatures.insert(label.clone(), sig.clone());
        }
        for (k, v) in self.struct_defs.iter() {
            hm.struct_defs.insert(k.clone(), v.clone());
        }
        for (k, v) in self.enum_defs.iter() {
            hm.enum_defs.insert(k.clone(), v.clone());
        }
        for (k, v) in &self.trait_defs {
            hm.trait_defs.insert(k.clone(), v.clone());
        }
        for (k, v) in &self.inherent_impls {
            hm.inherent_impls.insert(k.clone(), v.clone());
        }
        for (k, v) in &self.trait_impl_methods {
            hm.trait_impl_methods.insert(k.clone(), v.clone());
        }
        for p in &self.trait_impl_pairs {
            hm.trait_impl_pairs.insert(p.clone());
        }
        for (k, v) in &self.fn_param_specs {
            hm.fn_param_specs.insert(k.clone(), v.clone());
        }
        for (k, v) in &self.fn_arities {
            hm.fn_arities.insert(k.clone(), *v);
        }
        for (k, v) in &self.fn_effect_rows {
            hm.fn_effect_rows.insert(k.clone(), v.clone());
        }
    }
}

fn extend_unique_named<T>(
    target: &mut Vec<(String, T)>,
    incoming: impl IntoIterator<Item = (String, T)>,
) {
    for (name, value) in incoming {
        if let Some((_, existing)) = target.iter_mut().find(|(existing, _)| *existing == name) {
            *existing = value;
        } else {
            target.push((name, value));
        }
    }
}

// ===================================================================
// 共享核心：前端中立的模块声明摘要与符号投影
// ===================================================================

/// 一条顶层声明的中性摘要。
///
/// producer 只负责把前端 AST 顶层声明翻译成这个形状（含 `exported` 标记）；
/// 本文件的核心只按它做符号投影、可见性过滤、sanitize 与合并。
#[derive(Debug)]
pub struct ModuleDecl {
    /// 声明产生的名字（impl 声明用目标类型名，便于诊断）。
    pub name: String,
    /// 是否被 `export` 包裹。effect 声明不受该标记影响。
    pub exported: bool,
    pub kind: ModuleDeclKind,
}

/// 中性声明的种类。
#[derive(Debug)]
pub enum ModuleDeclKind {
    /// 值绑定：类型由前端 HM 推断得到，跨模块传播前做 sanitize。
    Value { ty: Type },
    /// 类型别名：语法期目标类型，原样进入 env（既有行为不做 sanitize）。
    Alias { ty: Type },
    /// 可调用名的调用契约（arity / 形参规范 / effect row 三表各自独立）。
    Callable {
        arity: Option<usize>,
        param_spec: Option<FnParamSpec>,
        effect_row: Option<EffectRow>,
    },
    /// 名义 struct 声明。
    Struct { def: StructTypeDef },
    /// 名义 enum 声明。
    Enum { def: EnumTypeDef },
    /// 名义 trait 声明。
    Trait { def: TraitTypeDef },
    /// impl 声明：trait_name 为 None 表示固有 impl。
    Impl {
        trait_name: Option<String>,
        trait_generics: Vec<crate::common::types::TypeHint>,
        target_type: String,
        target_generics: Vec<crate::common::types::TypeHint>,
        binders: Vec<String>,
        methods: Vec<ImplMethodTypeSig>,
    },
    /// effect 声明：既有规则是不论是否 export 都随 import 传播。
    EffectSignature { signature: EffectSignature },
}

/// 前端 producer：只负责解析与「AST 到 ModuleDecl」转换。
///
/// 两条产线（witness / HIR）各自实现本 trait；import 规则不得出现在实现里。
pub(crate) trait ModuleProducer {
    /// 单个模块的前端 AST。
    type Module;

    /// 把源码解析成模块 AST；失败返回统一错误（核心统一包成 import 诊断）。
    fn parse(&self, source: &str) -> Result<Self::Module, ModuleError>;

    /// 模块的顶层 import 路径（保持出现顺序）。
    fn import_paths(&self, module: &Self::Module) -> Vec<String>;

    /// 模块 AST 到中性声明；nested 是该模块嵌套 import 已收集的符号，
    /// 供前端推断本模块自身声明类型时注入。诊断由核心统一加模块前缀。
    fn project(
        &self,
        module: &Self::Module,
        nested: &ImportedModuleSymbols,
        errors: &mut Vec<TypeError>,
    ) -> Vec<ModuleDecl>;

    /// 模块的 lowering 元信息（名义 struct 字段布局 + task 返回类型名）。
    ///
    /// 只有 HIR producer 提供（lowering 读取的 HIR 声明形状）；witness producer 返回
    /// None —— 旧 lowering 自己扫描 witness，不需要这条通道。
    fn lowering_info(&self, _module: &Self::Module) -> Option<ImportedModuleInfo> {
        None
    }
}

/// 一次 import 收集的结果：符号表 + 供 lowering 使用的模块元信息。
///
/// lowering 需要导入模块的名义 struct 字段布局与 task 返回类型名（编译期字段投影
/// 与 task 返回类型追踪用）；这些信息只在 elaborate 阶段解析一次，lowering 只读。
pub(crate) struct ImportCollection {
    pub(crate) symbols: ImportedModuleSymbols,
    pub(crate) infos: Vec<ImportedModuleInfo>,
}

/// 共享核心：按 producer 给定的顶层 import 路径收集符号（递归、防环、缓存）。
/// 共享核心：同时收集符号与 lowering 元信息（新栈 elaborate 使用）。
///
/// 符号与元信息走同一次递归：路径解析、防环、缓存、模块前缀诊断都只有一份实现。
pub(crate) fn collect_imported_symbols_with_infos_via<P: ModuleProducer>(
    producer: &P,
    root_imports: Vec<String>,
    active_stack: &mut HashSet<PathBuf>,
    errors: &mut Vec<TypeError>,
    virtual_modules: Option<&VirtualModules>,
) -> ImportCollection {
    let mut cache: HashMap<PathBuf, ImportCollection> = HashMap::new();
    collect_imported_symbols_cached(
        producer,
        root_imports,
        active_stack,
        &mut cache,
        errors,
        virtual_modules,
    )
}

fn collect_imported_symbols_cached<P: ModuleProducer>(
    producer: &P,
    import_paths: Vec<String>,
    active_stack: &mut HashSet<PathBuf>,
    cache: &mut HashMap<PathBuf, ImportCollection>,
    errors: &mut Vec<TypeError>,
    virtual_modules: Option<&VirtualModules>,
) -> ImportCollection {
    let mut out = ImportCollection {
        symbols: ImportedModuleSymbols::default(),
        infos: Vec::new(),
    };
    for path in import_paths {
        let key = std::path::Path::new(&path);
        let canon = key.canonicalize().unwrap_or_else(|_| key.to_path_buf());
        if let Some(cached) = cache.get(&canon) {
            out.symbols.extend_ref(&cached.symbols);
            out.infos.extend(cached.infos.iter().cloned());
            continue;
        }
        if !active_stack.insert(canon.clone()) {
            continue; // 真环（a 到 b 到 a），跳过
        }
        match load_module_source(&path, virtual_modules) {
            Ok(source) => match producer.parse(&source) {
                Ok(module) => {
                    let nested = collect_imported_symbols_cached(
                        producer,
                        producer.import_paths(&module),
                        active_stack,
                        cache,
                        errors,
                        virtual_modules,
                    );
                    let mut module_errors = Vec::new();
                    let decls = producer.project(&module, &nested.symbols, &mut module_errors);
                    for mut error in module_errors {
                        error.message = format!("in imported module '{}': {}", path, error.message);
                        errors.push(error);
                    }
                    let mut own = decls_to_symbols(decls, &path);
                    // lowering 元信息：嵌套依赖的在前，本模块自身的在后（后者覆盖同名项）。
                    let mut own_infos = nested.infos;
                    own.extend(nested.symbols);
                    if let Some(mut info) = producer.lowering_info(&module) {
                        info.path = path.clone();
                        own_infos.push(info);
                    }
                    // 注意：own 内部记录的名义冲突不会被 merge 带到父级 out
                    // （NominalRegistry::merge 只复制定义与来源），因此「本模块
                    // 自身声明」与「其嵌套 import 同名类型」的冲突不会上报；
                    // 直接 import 的跨模块冲突在父级 out 上正常上报。这是既有
                    // 行为，本轮只做单一事实源抽取，不改语义。
                    out.symbols.extend_ref(&own);
                    out.infos.extend(own_infos.iter().cloned());
                    cache.insert(
                        canon.clone(),
                        ImportCollection {
                            symbols: own,
                            infos: own_infos,
                        },
                    );
                }
                Err(parse_error) => errors.push(TypeError::new(
                    0,
                    format!("import error: failed to parse {}: {}", path, parse_error),
                )),
            },
            Err(read_error) => errors.push(TypeError::new(
                0,
                // 既有诊断文本只含底层 I/O 消息；用 message() 避免新增 "io error:" 前缀。
                format!(
                    "import error: failed to read {}: {}",
                    path,
                    read_error.message()
                ),
            )),
        }
        active_stack.remove(&canon);
    }
    out.symbols.project_trait_default_effect_rows();
    // 跨模块命名空间与 coherence 冲突：合并阶段已记录，这里统一转成类型错误。
    report_symbol_collisions(&out.symbols, errors);
    out
}

/// 共享核心：文件读取与路径解析（虚拟模块、内嵌 std、文件系统）。
///
/// pipeline 递归编译导入模块时复用同一入口，保证类型检查与 lowering 对同一
/// import 路径解析到同一份源码。
pub(crate) fn load_module_source(
    path: &str,
    virtual_modules: Option<&VirtualModules>,
) -> Result<String, ModuleError> {
    if let Some(source) = virtual_modules.and_then(|modules| modules.get(path)) {
        return Ok(source.clone());
    }
    if let Some(std_source) = crate::common::source::resolve_std_module(path) {
        return Ok(std_source.to_string());
    }
    std::fs::read_to_string(path).map_err(ModuleError::Io)
}

/// 共享核心：把中性声明投影成 ImportedModuleSymbols。
///
/// 这里集中了全部可见性规则：
/// - let/task/type/struct/enum/trait：默认私有，exported 才传播；
/// - impl：impl 本身导出，或其目标/trait 已导出时方法可见（既有规则）；
/// - effect 声明：不受 export 限制（既有行为）。
fn decls_to_symbols(decls: Vec<ModuleDecl>, module_path: &str) -> ImportedModuleSymbols {
    // 导出名字集合用于 impl 的「目标/trait 已导出」分支；impl 不是可引用名字，不计入。
    let mut exported_names: HashSet<String> = HashSet::new();
    for decl in &decls {
        if decl.exported && !matches!(decl.kind, ModuleDeclKind::Impl { .. }) {
            exported_names.insert(decl.name.clone());
        }
    }

    let mut symbols = ImportedModuleSymbols::default();
    for decl in decls {
        match decl.kind {
            ModuleDeclKind::Value { ty } => {
                if decl.exported {
                    symbols.env_bindings.push((decl.name, sanitize(&ty)));
                }
            }
            ModuleDeclKind::Alias { ty } => {
                if decl.exported {
                    symbols.type_alias_names.insert(decl.name.clone());
                    symbols.env_bindings.push((decl.name, ty));
                }
            }
            ModuleDeclKind::Callable {
                arity,
                param_spec,
                effect_row,
            } => {
                if !decl.exported {
                    continue;
                }
                if let Some(arity) = arity {
                    symbols.fn_arities.insert(decl.name.clone(), arity);
                }
                if let Some(param_spec) = param_spec {
                    symbols.fn_param_specs.insert(decl.name.clone(), param_spec);
                }
                if let Some(effect_row) = effect_row {
                    symbols.fn_effect_rows.insert(decl.name, effect_row);
                }
            }
            ModuleDeclKind::Struct { def } => {
                if decl.exported {
                    let _ = symbols
                        .struct_defs
                        .insert(decl.name, module_path.to_string(), def);
                }
            }
            ModuleDeclKind::Enum { def } => {
                if decl.exported {
                    let _ = symbols
                        .enum_defs
                        .insert(decl.name, module_path.to_string(), def);
                }
            }
            ModuleDeclKind::Trait { def } => {
                if decl.exported {
                    for method in &def.methods {
                        if let Some(row) = &method.effect_row {
                            symbols.method_effect_rows.insert(
                                crate::typeck::rules::traits::MethodEffectKey::trait_default(
                                    &def.name,
                                    &method.name,
                                ),
                                row.clone(),
                            );
                        }
                    }
                    symbols.trait_defs.insert(decl.name, def);
                }
            }
            ModuleDeclKind::Impl {
                trait_name,
                trait_generics,
                target_type,
                target_generics,
                binders,
                methods,
            } => {
                let visible = decl.exported
                    || exported_names.contains(&target_type)
                    || trait_name
                        .as_ref()
                        .is_some_and(|trait_name| exported_names.contains(trait_name));
                if !visible {
                    continue;
                }
                let impl_identity = crate::typeck::rules::traits::impl_key(
                    trait_name.as_deref().unwrap_or_default(),
                    &target_type,
                    &trait_generics,
                    &target_generics,
                    &binders,
                );
                if let Some(trait_name) = &trait_name {
                    symbols
                        .impl_records
                        .push(crate::typeck::rules::traits::ImplRecord {
                            key: impl_identity.clone(),
                            trait_name: trait_name.clone(),
                            target_type: target_type.clone(),
                            receiver_ty: crate::typeck::rules::traits::impl_receiver_type(
                                &target_type,
                                &target_generics,
                            ),
                            trait_generics: trait_generics
                                .iter()
                                .map(|hint| hint.to_type().clone())
                                .collect(),
                            binders,
                            origin: module_path.to_string(),
                            span: None,
                        });
                }
                for method in methods {
                    let method_key = match &trait_name {
                        Some(trait_name) => {
                            crate::typeck::rules::traits::ImplMethodKey::trait_impl(
                                trait_name,
                                &target_type,
                                &method.name,
                                &impl_identity,
                            )
                        }
                        None => crate::typeck::rules::traits::ImplMethodKey::inherent(
                            &target_type,
                            &method.name,
                            &impl_identity,
                        ),
                    };
                    symbols.method_effect_rows.insert(
                        crate::typeck::rules::traits::MethodEffectKey::Impl(method_key.clone()),
                        method.effect_row.clone(),
                    );
                    match &trait_name {
                        Some(_) => {
                            symbols.trait_impl_methods.insert(method_key, method);
                        }
                        None => {
                            symbols.inherent_impls.insert(method_key, method);
                        }
                    }
                }
                if let Some(trait_name) = trait_name {
                    symbols.trait_impl_pairs.insert((trait_name, target_type));
                }
            }
            ModuleDeclKind::EffectSignature { signature } => {
                // 既有行为：effect 契约不受 export 限制，随 import 全量传播。
                symbols.effect_signatures.push((decl.name, signature));
            }
        }
    }
    symbols
}

/// 共享核心：把合并阶段记录的命名空间与 coherence 冲突转成类型错误。
pub(crate) fn report_symbol_collisions(out: &ImportedModuleSymbols, errors: &mut Vec<TypeError>) {
    for collision in out.struct_defs.collisions() {
        errors.push(crate::typeck::solver::error::to_external(
            crate::typeck::solver::error::TypeError::DuplicateNominalType {
                kind: crate::typeck::solver::error::NominalKind::Struct,
                name: collision.name.clone(),
                first: None,
                duplicate: None,
            },
        ));
    }
    for collision in out.enum_defs.collisions() {
        errors.push(crate::typeck::solver::error::to_external(
            crate::typeck::solver::error::TypeError::DuplicateNominalType {
                kind: crate::typeck::solver::error::NominalKind::Enum,
                name: collision.name.clone(),
                first: None,
                duplicate: None,
            },
        ));
    }
    let type_names = out
        .struct_defs
        .iter()
        .map(|(name, _)| name.as_str())
        .chain(out.enum_defs.iter().map(|(name, _)| name.as_str()))
        .chain(out.trait_defs.keys().map(String::as_str))
        .chain(out.type_alias_names.iter().map(String::as_str))
        .collect::<Vec<_>>();
    let effect_names = out
        .effect_signatures
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();
    for name in crate::typeck::rules::effects::name_collisions(type_names, effect_names) {
        errors.push(TypeError::new(
            0,
            format!("effect/type name collision for `{name}`"),
        ));
    }
    for duplicate in crate::typeck::rules::traits::duplicate_impls(out.impl_records.iter().cloned())
    {
        errors.push(TypeError::new(
            0,
            format!(
                "duplicate or conflicting impl `{}` in `{}` and `{}`",
                duplicate.second.key, duplicate.first.origin, duplicate.second.origin
            ),
        ));
    }
}

/// Sanitize exported types across module boundaries: rigid type parameters
/// and `ForAll` wrappers stay polymorphic, and any unbound metavariables are
/// generalized into deterministic quantified rigid variables rather than
/// degraded to dynamic `any`.
fn sanitize(ty: &Type) -> Type {
    let mut generalizer = MetaGeneralizer::for_type(ty);
    match ty {
        Type::ForAll(vars, inner) => match inner.as_ref() {
            Type::TypeVar(_) => Type::Closure,
            _ => {
                let mut kept_vars: Vec<TypeVarId> = vars
                    .iter()
                    .filter(|v| matches!(v, TypeVarId::Rigid(_)))
                    .cloned()
                    .collect();
                let clean_inner = generalizer.rewrite(inner);
                for var in generalizer.introduced {
                    if !kept_vars.contains(&var) {
                        kept_vars.push(var);
                    }
                }
                if kept_vars.is_empty() {
                    clean_inner
                } else {
                    Type::ForAll(kept_vars, Box::new(clean_inner))
                }
            }
        },
        _ => {
            let clean = generalizer.rewrite(ty);
            if generalizer.introduced.is_empty() {
                clean
            } else {
                Type::ForAll(generalizer.introduced, Box::new(clean))
            }
        }
    }
}

fn sanitize_row(row: &EffectRow) -> EffectRow {
    crate::typeck::rules::effects::normalize(row)
}

struct MetaGeneralizer {
    used_rigids: HashSet<String>,
    meta_map: HashMap<u32, TypeVarId>,
    introduced: Vec<TypeVarId>,
    next_index: usize,
}

impl MetaGeneralizer {
    fn for_type(ty: &Type) -> Self {
        let mut used_rigids = HashSet::new();
        collect_rigid_names(ty, &mut used_rigids);
        Self {
            used_rigids,
            meta_map: HashMap::new(),
            introduced: Vec::new(),
            next_index: 0,
        }
    }

    fn meta_to_rigid(&mut self, id: u32) -> TypeVarId {
        if let Some(existing) = self.meta_map.get(&id) {
            return existing.clone();
        }
        loop {
            let name = format!("_m{}", self.next_index);
            self.next_index += 1;
            if self.used_rigids.insert(name.clone()) {
                let rigid = TypeVarId::Rigid(name);
                self.meta_map.insert(id, rigid.clone());
                self.introduced.push(rigid.clone());
                return rigid;
            }
        }
    }

    fn rewrite(&mut self, ty: &Type) -> Type {
        match ty {
            Type::TypeVar(TypeVarId::Rigid(_)) => ty.clone(),
            Type::TypeVar(TypeVarId::Meta(id)) => Type::TypeVar(self.meta_to_rigid(*id)),
            Type::ForAll(vars, inner) => {
                let kept: Vec<TypeVarId> = vars
                    .iter()
                    .filter(|v| matches!(v, TypeVarId::Rigid(_)))
                    .cloned()
                    .collect();
                let clean_inner = self.rewrite(inner);
                if kept.is_empty() {
                    clean_inner
                } else {
                    Type::ForAll(kept, Box::new(clean_inner))
                }
            }
            Type::List(e) => Type::List(Box::new(self.rewrite(e))),
            Type::Channel(e) => Type::Channel(Box::new(self.rewrite(e))),
            Type::TaskHandle(e) => Type::TaskHandle(Box::new(self.rewrite(e))),
            Type::Dict(k, v) => Type::Dict(Box::new(self.rewrite(k)), Box::new(self.rewrite(v))),
            Type::Result_(ok, err) => {
                Type::Result_(Box::new(self.rewrite(ok)), Box::new(self.rewrite(err)))
            }
            Type::Tuple(elems) => {
                Type::Tuple(elems.iter().map(|e| Box::new(self.rewrite(e))).collect())
            }
            Type::Cons(h, t) => Type::Cons(Box::new(self.rewrite(h)), Box::new(self.rewrite(t))),
            Type::Arrow(i, o, row) => Type::Arrow(
                Box::new(self.rewrite(i)),
                Box::new(self.rewrite(o)),
                sanitize_row(row),
            ),
            Type::Union(members) => Type::Union(members.iter().map(|m| self.rewrite(m)).collect()),
            Type::Concrete {
                name,
                generics,
                traits,
            } => Type::Concrete {
                name: name.clone(),
                generics: generics.iter().map(|g| self.rewrite(g)).collect(),
                traits: traits.iter().map(|t| self.rewrite(t)).collect(),
            },
            Type::Trait { name, generics } => Type::Trait {
                name: name.clone(),
                generics: generics.iter().map(|g| self.rewrite(g)).collect(),
            },
            Type::TraitObject {
                trait_name,
                generics,
            } => Type::TraitObject {
                trait_name: trait_name.clone(),
                generics: generics.iter().map(|g| self.rewrite(g)).collect(),
            },
            Type::Tensor {
                dtype,
                shape,
                device,
            } => {
                let new_dtype = Box::new(self.rewrite(dtype));
                let new_shape = match shape {
                    ShapeType::Unranked(Some(TypeVarId::Meta(id))) => {
                        ShapeType::Unranked(Some(self.meta_to_rigid(*id)))
                    }
                    ShapeType::Unranked(other) => ShapeType::Unranked(other.clone()),
                    ShapeType::Ranked(dims) => ShapeType::Ranked(
                        dims.iter()
                            .map(|dim| {
                                dim.map_leaves(&mut |leaf| match leaf {
                                    DimExpr::Var(id) => match self.meta_to_rigid(*id) {
                                        TypeVarId::Rigid(name) => DimExpr::Symbolic(name),
                                        TypeVarId::Meta(nid) => DimExpr::Var(nid),
                                    },
                                    other => other.clone(),
                                })
                            })
                            .collect(),
                    ),
                };
                let new_device = match device {
                    DeviceType::Var(TypeVarId::Meta(id)) => {
                        DeviceType::Var(self.meta_to_rigid(*id))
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
}

fn collect_rigid_names(ty: &Type, out: &mut HashSet<String>) {
    match ty {
        Type::TypeVar(TypeVarId::Rigid(name)) => {
            out.insert(name.clone());
        }
        Type::ForAll(vars, inner) => {
            for var in vars {
                if let TypeVarId::Rigid(name) = var {
                    out.insert(name.clone());
                }
            }
            collect_rigid_names(inner, out);
        }
        Type::List(e) | Type::Channel(e) | Type::TaskHandle(e) => collect_rigid_names(e, out),
        Type::Dict(k, v) | Type::Result_(k, v) | Type::Cons(k, v) => {
            collect_rigid_names(k, out);
            collect_rigid_names(v, out);
        }
        Type::Arrow(i, o, _) => {
            collect_rigid_names(i, out);
            collect_rigid_names(o, out);
        }
        Type::Tuple(elems) => {
            for elem in elems {
                collect_rigid_names(elem, out);
            }
        }
        Type::Union(members) => {
            for member in members {
                collect_rigid_names(member, out);
            }
        }
        Type::Concrete {
            generics, traits, ..
        } => {
            for g in generics {
                collect_rigid_names(g, out);
            }
            for t in traits {
                collect_rigid_names(t, out);
            }
        }
        Type::Trait { generics, .. } | Type::TraitObject { generics, .. } => {
            for g in generics {
                collect_rigid_names(g, out);
            }
        }
        Type::Tensor {
            dtype,
            shape,
            device,
        } => {
            collect_rigid_names(dtype, out);
            match shape {
                ShapeType::Unranked(Some(TypeVarId::Rigid(name))) => {
                    out.insert(name.clone());
                }
                ShapeType::Ranked(dims) => {
                    for dim in dims {
                        let _ = dim.map_leaves(&mut |leaf| {
                            if let DimExpr::Symbolic(name) = leaf {
                                out.insert(name.clone());
                            }
                            leaf.clone()
                        });
                    }
                }
                ShapeType::Unranked(_) => {}
            }
            if let DeviceType::Var(TypeVarId::Rigid(name)) = device {
                out.insert(name.clone());
            }
        }
        _ => {}
    }
}

// ===================================================================
// 可写具名类型：类型注解校验的输入
// ===================================================================

/// 收集「本程序可写」的具名类型：程序内声明（struct / enum / trait / 类型别名）
/// 与导入模块导出的名义类型 / 别名。内置类型名由 `typeck::is_known_type` 单独判定。
///
/// 这是 elaborate 阶段类型注解校验的数据源：校验只做「名字是否可写」，不解析类型，
/// 因此这里输出的是纯名字集合，不引入第二套类型表示。
pub(crate) fn collect_known_named_types(
    program: &HirProgram,
    imported: &ImportedModuleSymbols,
) -> HashSet<String> {
    use crate::hir::HirStmtKind;
    use crate::hir::walk::{HirChildRef, children_of_stmt};
    let mut names: HashSet<String> = HashSet::new();
    let mut stack: Vec<&crate::hir::HirStmt> = program.stmts.iter().collect();
    while let Some(stmt) = stack.pop() {
        match &stmt.kind {
            HirStmtKind::StructDef { name, .. }
            | HirStmtKind::EnumDef { name, .. }
            | HirStmtKind::TraitDef { name, .. }
            | HirStmtKind::TypeAlias { name, .. } => {
                names.insert(name.clone());
            }
            _ => {}
        }
        let mut children: Vec<HirChildRef<'_>> = Vec::new();
        children_of_stmt(stmt, &mut children);
        for child in children {
            if let HirChildRef::Stmt(inner) = child {
                stack.push(inner);
            }
        }
    }
    for (name, _) in imported.struct_defs.iter() {
        names.insert(name.clone());
    }
    for (name, _) in imported.enum_defs.iter() {
        names.insert(name.clone());
    }
    names.extend(imported.trait_defs.keys().cloned());
    names.extend(imported.type_alias_names.iter().cloned());
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_preserves_arrow_parameters_and_row_variables() {
        let row = EffectRow::Var("r".to_string());
        let callback = Type::Arrow(Box::new(Type::Int), Box::new(Type::Int), row.clone());
        let exported = Type::Arrow(
            Box::new(callback.clone()),
            Box::new(Type::Int),
            EffectRow::Empty,
        );
        assert_eq!(sanitize(&exported), exported);
    }
}
