//! Compile-time module graph resolution and validation.
//!
//! The graph owns source discovery for a compilation. It parses every reachable
//! module before typechecking, rejects invalid module boundaries, and publishes a
//! deterministic dependency order plus transitive export table.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::common::ids::ModuleId;
use crate::common::source::SourceText;
use crate::hir::{HirProgram, HirStmt, HirStmtKind, NodeIdGen, parse_hir_with_source_id};
use crate::typeck::TypeError;

use super::VirtualModules;
use super::source::{
    CompileTimeSourceProvider, ModuleSourceProvider, ResolvedModuleSource, SourceKind,
    SourceResolutionError, root_module_id,
};

/// Canonical, comparable signature for one exported declaration.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ExportSignature {
    pub kind: &'static str,
    pub rendered: String,
}

/// One visible export and the module that originally declared it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ModuleExport {
    pub name: String,
    pub signature: ExportSignature,
    pub origin: ModuleId,
}

/// Stable metadata for a resolved module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleInfo {
    pub id: ModuleId,
    pub identity: String,
    pub path: String,
    pub kind: SourceKind,
}

/// Lookup key for graph APIs: stable identity or resolved module path.
pub trait ModuleKey {
    fn resolve_module_id(self, graph: &ModuleGraph) -> Option<ModuleId>;
}

impl ModuleKey for ModuleId {
    fn resolve_module_id(self, graph: &ModuleGraph) -> Option<ModuleId> {
        graph.nodes.contains_key(&self).then_some(self)
    }
}

impl ModuleKey for &str {
    fn resolve_module_id(self, graph: &ModuleGraph) -> Option<ModuleId> {
        graph.module_id_by_path(self)
    }
}

impl ModuleKey for String {
    fn resolve_module_id(self, graph: &ModuleGraph) -> Option<ModuleId> {
        graph.module_id_by_path(&self)
    }
}

impl ModuleKey for &String {
    fn resolve_module_id(self, graph: &ModuleGraph) -> Option<ModuleId> {
        graph.module_id_by_path(self)
    }
}

struct ModuleNode {
    info: ModuleInfo,
    imports: Vec<ModuleId>,
    aliases: BTreeSet<String>,
    program: Option<HirProgram>,
    source: Option<SourceText>,
    own_exports: BTreeMap<String, ModuleExport>,
}

/// Fully resolved compile-time module closure.
pub struct ModuleGraph {
    root: ModuleId,
    nodes: BTreeMap<ModuleId, ModuleNode>,
    order: Vec<ModuleId>,
    exports: BTreeMap<ModuleId, BTreeMap<String, ModuleExport>>,
}

impl std::fmt::Debug for ModuleGraph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModuleGraph")
            .field("root", &self.root)
            .field("order", &self.order)
            .field("exports", &self.exports)
            .finish_non_exhaustive()
    }
}

impl ModuleGraph {
    /// Resolve and validate the complete import closure rooted at `root_hir`.
    pub fn resolve<P: ModuleSourceProvider>(
        provider: &P,
        root: ModuleId,
        root_hir: &HirProgram,
    ) -> Result<Self, Vec<TypeError>> {
        let mut errors = Vec::new();
        let mut nodes = BTreeMap::new();
        let mut identities = BTreeMap::new();
        let mut paths = BTreeMap::new();
        let mut pending = VecDeque::new();

        let root_exports = collect_exports(root, "<root>", root_hir, &mut errors);
        nodes.insert(
            root,
            ModuleNode {
                info: ModuleInfo {
                    id: root,
                    identity: "root:<root>".to_string(),
                    path: "<root>".to_string(),
                    kind: SourceKind::Root,
                },
                imports: Vec::new(),
                aliases: BTreeSet::from(["<root>".to_string()]),
                program: None,
                source: None,
                own_exports: root_exports,
            },
        );
        for spec in import_paths(root_hir) {
            pending.push_back((root, spec));
        }

        while let Some((from, spec)) = pending.pop_front() {
            match provider.resolve_module(&spec) {
                Ok(resolved) => {
                    if let Some(existing) = identities.get(&resolved.identity) {
                        if *existing != resolved.module_id {
                            errors.push(TypeError::new(
                                0,
                                format!(
                                    "import error: ModuleId collision for module '{}'",
                                    resolved.path
                                ),
                            ));
                            continue;
                        }
                    } else {
                        identities.insert(resolved.identity.clone(), resolved.module_id);
                    }
                    if let Some(existing) = paths.get(&resolved.path) {
                        if *existing != resolved.module_id {
                            errors.push(TypeError::new(
                                0,
                                format!("import error: duplicate module path '{}'", resolved.path),
                            ));
                            continue;
                        }
                    } else {
                        paths.insert(resolved.path.clone(), resolved.module_id);
                    }

                    if let Some(node) = nodes.get_mut(&resolved.module_id) {
                        if node.info.identity != resolved.identity
                            || node.source.as_ref() != Some(&resolved.source)
                        {
                            errors.push(TypeError::new(
                                0,
                                format!(
                                    "import error: duplicate module path '{}' resolved to conflicting source",
                                    resolved.path
                                ),
                            ));
                            continue;
                        }
                        node.aliases.insert(spec);
                    } else {
                        let program = match parse_module(&resolved) {
                            Ok(program) => program,
                            Err(parse_errors) => {
                                errors.extend(parse_errors);
                                continue;
                            }
                        };
                        let nested_imports = import_paths(&program);
                        let own_exports = collect_exports(
                            resolved.module_id,
                            &resolved.path,
                            &program,
                            &mut errors,
                        );
                        nodes.insert(
                            resolved.module_id,
                            ModuleNode {
                                info: ModuleInfo {
                                    id: resolved.module_id,
                                    identity: resolved.identity,
                                    path: resolved.path,
                                    kind: resolved.kind,
                                },
                                imports: Vec::new(),
                                aliases: BTreeSet::from([spec.clone()]),
                                program: Some(program),
                                source: Some(resolved.source),
                                own_exports,
                            },
                        );
                        for nested in nested_imports {
                            pending.push_back((resolved.module_id, nested));
                        }
                    }
                    if let Some(node) = nodes.get_mut(&from)
                        && !node.imports.contains(&resolved.module_id)
                    {
                        node.imports.push(resolved.module_id);
                    }
                }
                Err(error) => errors.push(import_read_error(error)),
            }
        }

        if !errors.is_empty() {
            return Err(errors);
        }
        let order = topological_order(&nodes, &mut errors);
        if !errors.is_empty() {
            return Err(errors);
        }
        let exports = transitive_exports(&nodes, &order, &mut errors);
        if !errors.is_empty() {
            return Err(errors);
        }
        Ok(Self {
            root,
            nodes,
            order,
            exports,
        })
    }

    /// Convenience resolver for deterministic in-memory test source sets.
    pub fn from_sources(sources: &[(&str, &str)]) -> Result<Self, Vec<TypeError>> {
        let provider = CompileTimeSourceProvider::with_test_sources(None, sources)?;
        let mut root_source = String::new();
        for (path, _) in sources {
            root_source.push_str(&format!("import {:?}\n", path.replace('\\', "/")));
        }
        let mut ids = NodeIdGen::new();
        let root = parse_hir_with_source_id(
            crate::common::ids::SourceId::fresh(),
            &root_source,
            &mut ids,
        )
        .map_err(|errors| {
            errors
                .into_iter()
                .map(|error| {
                    TypeError::new(0, format!("import error: failed to parse <root>: {error}"))
                })
                .collect::<Vec<_>>()
        })?;
        Self::resolve(&provider, root_module_id(), &root)
    }

    pub fn root(&self) -> ModuleId {
        self.root
    }

    pub fn topological_order(&self) -> &[ModuleId] {
        &self.order
    }

    pub fn module<K: ModuleKey>(&self, module: K) -> Option<&ModuleInfo> {
        self.nodes
            .get(&module.resolve_module_id(self)?)
            .map(|node| &node.info)
    }

    pub fn imports<K: ModuleKey>(&self, module: K) -> Vec<ModuleId> {
        module
            .resolve_module_id(self)
            .and_then(|id| self.nodes.get(&id))
            .map(|node| node.imports.to_vec())
            .unwrap_or_default()
    }

    /// Import specifiers that resolve to this module, in deterministic order.
    pub fn aliases<K: ModuleKey>(&self, module: K) -> Vec<String> {
        module
            .resolve_module_id(self)
            .and_then(|id| self.nodes.get(&id))
            .map(|node| node.aliases.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn exports<K: ModuleKey>(&self, module: K) -> Option<&BTreeMap<String, ModuleExport>> {
        self.exports.get(&module.resolve_module_id(self)?)
    }

    pub fn program(&self, module: ModuleId) -> Option<&HirProgram> {
        self.nodes.get(&module)?.program.as_ref()
    }

    pub fn take_program(&mut self, module: ModuleId) -> Option<HirProgram> {
        self.nodes.get_mut(&module)?.program.take()
    }

    /// Complete in-memory source snapshot for downstream typechecking.
    pub fn source_snapshot(&self) -> VirtualModules {
        let mut snapshot = VirtualModules::new();
        for node in self.nodes.values() {
            if let Some(source) = &node.source {
                for alias in &node.aliases {
                    snapshot.insert(alias.clone(), source.text.clone());
                }
            }
        }
        snapshot
    }

    fn module_id_by_path(&self, path: &str) -> Option<ModuleId> {
        self.nodes
            .values()
            .find(|node| node.info.path == path || node.aliases.contains(path))
            .map(|node| node.info.id)
    }
}

fn parse_module(module: &ResolvedModuleSource) -> Result<HirProgram, Vec<TypeError>> {
    let mut ids = NodeIdGen::new();
    let program = parse_hir_with_source_id(module.source.source_id, &module.source.text, &mut ids)
        .map_err(|errors| {
            errors
                .into_iter()
                .map(|error| {
                    TypeError::new(
                        0,
                        format!("import error: failed to parse {}: {}", module.path, error),
                    )
                })
                .collect::<Vec<_>>()
        })?;
    if !program.diagnostics().is_empty() {
        let detail = program
            .diagnostics()
            .iter()
            .map(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.message))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(vec![TypeError::new(
            0,
            format!("import error: failed to parse {}: {}", module.path, detail),
        )]);
    }
    Ok(program)
}

fn import_read_error(error: SourceResolutionError) -> TypeError {
    TypeError::new(
        0,
        format!(
            "import error: failed to read {}: {}",
            error.path, error.message
        ),
    )
}

fn import_paths(program: &HirProgram) -> Vec<String> {
    program
        .stmts
        .iter()
        .filter_map(|stmt| match &stmt.kind {
            HirStmtKind::Import(path) => Some(path.clone()),
            _ => None,
        })
        .collect()
}

fn collect_exports(
    module: ModuleId,
    module_path: &str,
    program: &HirProgram,
    errors: &mut Vec<TypeError>,
) -> BTreeMap<String, ModuleExport> {
    let mut declarations: BTreeMap<String, (ExportSignature, bool)> = BTreeMap::new();
    for stmt in &program.stmts {
        let (exported, decl) = match &stmt.kind {
            HirStmtKind::Export { names, decl } => {
                if let Some(expected) = declared_name(decl)
                    && (names.len() != 1 || names[0] != expected)
                {
                    errors.push(TypeError::new(
                        0,
                        format!(
                            "import error: visibility violation in '{module_path}': export names {names:?} do not match declaration '{expected}'"
                        ),
                    ));
                }
                (true, decl.as_ref())
            }
            _ => (false, stmt),
        };
        let Some(name) = declared_name(decl) else {
            continue;
        };
        let signature = signature_for(decl);
        let always_visible = matches!(decl.kind, HirStmtKind::EffectSig { .. });
        match declarations.get_mut(name) {
            Some((previous, was_exported)) => {
                if *previous != signature {
                    if *was_exported && exported {
                        errors.push(export_mismatch(module_path, name));
                    } else if *was_exported || exported {
                        errors.push(TypeError::new(
                            0,
                            format!(
                                "import error: visibility violation in '{module_path}': private declaration conflicts with exported signature '{name}'"
                            ),
                        ));
                    }
                } else {
                    *was_exported |= exported || always_visible;
                }
            }
            None => {
                declarations.insert(name.to_string(), (signature, exported || always_visible));
            }
        }
    }
    declarations
        .into_iter()
        .filter(|(_, (_, exported))| *exported)
        .map(|(name, (signature, _))| {
            (
                name.clone(),
                ModuleExport {
                    name,
                    signature,
                    origin: module,
                },
            )
        })
        .collect()
}

fn export_mismatch(module_path: &str, name: &str) -> TypeError {
    TypeError::new(
        0,
        format!("import error: export signature mismatch for '{name}' in '{module_path}'"),
    )
}

fn declared_name(stmt: &HirStmt) -> Option<&str> {
    match &stmt.kind {
        HirStmtKind::Let { name, .. }
        | HirStmtKind::FnDef { name, .. }
        | HirStmtKind::MacroDef { name, .. }
        | HirStmtKind::KernelDef { name, .. }
        | HirStmtKind::StructDef { name, .. }
        | HirStmtKind::EnumDef { name, .. }
        | HirStmtKind::TraitDef { name, .. }
        | HirStmtKind::TypeAlias { name, .. }
        | HirStmtKind::EffectSig { name, .. } => Some(name),
        _ => None,
    }
}

fn signature_for(stmt: &HirStmt) -> ExportSignature {
    match &stmt.kind {
        HirStmtKind::Let {
            name, type_hint, ..
        } => ExportSignature {
            kind: "value",
            rendered: format!(
                "let {name}: {}",
                type_hint
                    .as_ref()
                    .map(type_name)
                    .unwrap_or_else(|| "<inferred>".to_string())
            ),
        },
        HirStmtKind::FnDef {
            name,
            type_params,
            params,
            return_type,
            effect_annotation,
            ..
        } => ExportSignature {
            kind: "function",
            rendered: format!(
                "fn {name}{}({}) -> {}{}",
                generic_suffix(type_params),
                params
                    .iter()
                    .map(|param| format!(
                        "{}: {}{}",
                        param.name,
                        param
                            .type_hint
                            .as_ref()
                            .map(type_name)
                            .unwrap_or_else(|| "<inferred>".to_string()),
                        if param.default.is_some() {
                            " = ..."
                        } else {
                            ""
                        }
                    ))
                    .collect::<Vec<_>>()
                    .join(", "),
                return_type
                    .as_ref()
                    .map(type_name)
                    .unwrap_or_else(|| "<inferred>".to_string()),
                effect_annotation
                    .as_ref()
                    .map(|row| format!(" ! {row:?}"))
                    .unwrap_or_default()
            ),
        },
        HirStmtKind::StructDef {
            name,
            type_params,
            const_params,
            fields,
            ..
        } => ExportSignature {
            kind: "struct",
            rendered: format!(
                "struct {name}{}{} {{ {} }}",
                generic_suffix(type_params),
                generic_suffix(const_params),
                fields
                    .iter()
                    .map(|field| format!(
                        "{}: {}{}",
                        field.name,
                        type_name(&field.type_hint),
                        if field.default.is_some() {
                            " = ..."
                        } else {
                            ""
                        }
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        HirStmtKind::EnumDef {
            name,
            type_params,
            const_params,
            variants,
            ..
        } => ExportSignature {
            kind: "enum",
            rendered: format!(
                "enum {name}{}{} {{ {} }}",
                generic_suffix(type_params),
                generic_suffix(const_params),
                variants
                    .iter()
                    .map(|variant| format!(
                        "{}({})",
                        variant.name,
                        variant
                            .payload_types
                            .iter()
                            .map(type_name)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        HirStmtKind::TypeAlias { name, target } => ExportSignature {
            kind: "type_alias",
            rendered: format!("type {name} = {}", type_name(target)),
        },
        HirStmtKind::TraitDef {
            name,
            type_params,
            parents,
            methods,
        } => ExportSignature {
            kind: "trait",
            rendered: format!(
                "trait {name}{}: {} {{ {} }}",
                generic_suffix(type_params),
                parents.join(" + "),
                methods
                    .iter()
                    .map(|method| format!(
                        "{}({}) -> {}",
                        method.name,
                        method
                            .params
                            .iter()
                            .map(|param| param
                                .type_hint
                                .as_ref()
                                .map(type_name)
                                .unwrap_or_else(|| "<inferred>".to_string()))
                            .collect::<Vec<_>>()
                            .join(", "),
                        method
                            .return_type
                            .as_ref()
                            .map(type_name)
                            .unwrap_or_else(|| "<inferred>".to_string())
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        HirStmtKind::KernelDef { name, params, .. } => ExportSignature {
            kind: "kernel",
            rendered: format!(
                "kernel {name}({})",
                params
                    .iter()
                    .map(|param| format!("{:?}", param.ty))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        HirStmtKind::MacroDef { name, params, .. } => ExportSignature {
            kind: "macro",
            rendered: format!("macro {name}({})", params.join(", ")),
        },
        HirStmtKind::ImplDef {
            trait_name,
            target_type,
            methods,
            ..
        } => ExportSignature {
            kind: "impl",
            rendered: format!(
                "impl {} for {target_type} {{ {} }}",
                trait_name.as_deref().unwrap_or("<inherent>"),
                methods
                    .iter()
                    .map(|method| format!(
                        "{}({}) -> {}",
                        method.name,
                        method
                            .params
                            .iter()
                            .map(|param| param
                                .type_hint
                                .as_ref()
                                .map(type_name)
                                .unwrap_or_else(|| "<inferred>".to_string()))
                            .collect::<Vec<_>>()
                            .join(", "),
                        method
                            .return_type
                            .as_ref()
                            .map(type_name)
                            .unwrap_or_else(|| "<inferred>".to_string())
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        HirStmtKind::EffectSig {
            name,
            params,
            result,
        } => ExportSignature {
            kind: "effect",
            rendered: format!(
                "effect {name}({}) -> {}",
                params.iter().map(type_name).collect::<Vec<_>>().join(", "),
                result
                    .as_ref()
                    .map(type_name)
                    .unwrap_or_else(|| "<inferred>".to_string())
            ),
        },
        _ => ExportSignature {
            kind: "value",
            rendered: "unsupported export".to_string(),
        },
    }
}

fn type_name(hint: &crate::common::types::TypeHint) -> String {
    hint.to_type().name()
}

fn generic_suffix(params: &[String]) -> String {
    if params.is_empty() {
        String::new()
    } else {
        format!("<{}>", params.join(", "))
    }
}

fn topological_order(
    nodes: &BTreeMap<ModuleId, ModuleNode>,
    errors: &mut Vec<TypeError>,
) -> Vec<ModuleId> {
    let mut starts = nodes.values().collect::<Vec<_>>();
    starts.sort_by(|left, right| left.info.identity.cmp(&right.info.identity));
    let mut colors = BTreeMap::new();
    let mut order = Vec::with_capacity(nodes.len());
    for start in starts {
        let start = start.info.id;
        if colors.get(&start).copied().unwrap_or(0) != 0 {
            continue;
        }
        colors.insert(start, 1);
        let mut stack = vec![(start, 0usize)];
        while let Some(&(module, next_dependency)) = stack.last() {
            let dependencies = sorted_dependencies(nodes, module);
            if next_dependency < dependencies.len() {
                stack
                    .last_mut()
                    .expect("DFS stack must remain nonempty while visiting a module")
                    .1 += 1;
                let dependency = dependencies[next_dependency];
                match colors.get(&dependency).copied().unwrap_or(0) {
                    1 => {
                        let cycle = stack
                            .iter()
                            .position(|(id, _)| *id == dependency)
                            .map(|start| {
                                let mut names = stack[start..]
                                    .iter()
                                    .map(|(id, _)| module_path(nodes, *id))
                                    .collect::<Vec<_>>();
                                names.push(module_path(nodes, dependency));
                                names.join(" -> ")
                            })
                            .unwrap_or_else(|| module_path(nodes, dependency));
                        errors.push(TypeError::new(
                            0,
                            format!("import error: module cycle detected: {cycle}"),
                        ));
                        return Vec::new();
                    }
                    0 => {
                        colors.insert(dependency, 1);
                        stack.push((dependency, 0));
                    }
                    _ => {}
                }
            } else {
                colors.insert(module, 2);
                order.push(module);
                stack.pop();
            }
        }
    }
    order
}

fn sorted_dependencies(nodes: &BTreeMap<ModuleId, ModuleNode>, module: ModuleId) -> Vec<ModuleId> {
    let mut dependencies = nodes
        .get(&module)
        .map(|node| node.imports.to_vec())
        .unwrap_or_default();
    dependencies.sort_by(|left, right| nodes[left].info.identity.cmp(&nodes[right].info.identity));
    dependencies
}

fn module_path(nodes: &BTreeMap<ModuleId, ModuleNode>, module: ModuleId) -> String {
    nodes
        .get(&module)
        .map(|node| node.info.path.clone())
        .unwrap_or_else(|| module.get().to_string())
}

fn is_type_export(export: &ModuleExport) -> bool {
    matches!(
        export.signature.kind,
        "struct" | "enum" | "type_alias" | "trait" | "effect"
    )
}

fn transitive_exports(
    nodes: &BTreeMap<ModuleId, ModuleNode>,
    order: &[ModuleId],
    errors: &mut Vec<TypeError>,
) -> BTreeMap<ModuleId, BTreeMap<String, ModuleExport>> {
    let mut all: BTreeMap<ModuleId, BTreeMap<String, ModuleExport>> = BTreeMap::new();
    for module in order {
        let Some(node) = nodes.get(module) else {
            continue;
        };
        let mut exports = node.own_exports.clone();
        for dependency in &node.imports {
            let Some(dependency_exports) = all.get(dependency) else {
                continue;
            };
            for (name, incoming) in dependency_exports {
                if let Some(existing) = exports.get(name) {
                    if existing.origin != incoming.origin
                        && (is_type_export(existing) || is_type_export(incoming))
                    {
                        errors.push(TypeError::new(
                            0,
                            format!(
                                "import error: visibility violation in '{}': ambiguous export '{name}' from '{}' and '{}'",
                                node.info.path,
                                module_path(nodes, existing.origin),
                                module_path(nodes, incoming.origin)
                            ),
                        ));
                        continue;
                    }
                    exports.insert(name.to_string(), incoming.clone());
                } else {
                    exports.insert(name.to_string(), incoming.clone());
                }
            }
        }
        all.insert(*module, exports);
    }
    all
}
