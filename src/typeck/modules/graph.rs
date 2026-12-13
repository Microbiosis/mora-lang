//! Compile-time module graph resolution and validation.
//!
//! The graph owns source discovery for a compilation. It parses every reachable
//! module before typechecking, rejects invalid module boundaries, and publishes a
//! deterministic dependency order plus transitive export table.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use crate::common::diagnostic::Diagnostic;
use crate::common::ids::{ModuleId, SourceId};
use crate::common::source::SourceText;
use crate::common::span::SourceSpan;
use crate::common::type_error::TypeError;
use crate::hir::clone::{CloneCtx, clone_stmt};
use crate::hir::typed::ImportedModuleInfo;
use crate::hir::{
    HirProgram, HirStmt, HirStmtKind, MacroScopeTable, NodeIdGen, parse_hir_from_cst,
    parse_hir_with_source_id,
};
use crate::typeck::macros::expand_prepared_program;
use crate::typeck::macros::prepare_macros_with_imports;
use crate::typeck::macros::template::MacroTemplate;

use super::ImportedModuleSymbols;
use super::VirtualModules;
use super::hir::{project_graph_lowering_info, project_graph_module_symbols};
use super::library_rules::validate_library_module;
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

/// The type and optional trait that own an exported impl method.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ImplExportOwner {
    pub target_type: String,
    pub trait_name: Option<String>,
    pub impl_key: String,
}

/// One visible export and the module that originally declared it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ModuleExport {
    pub name: String,
    pub signature: ExportSignature,
    pub origin: ModuleId,
    pub impl_owner: Option<ImplExportOwner>,
}

/// A syntax failure in an imported module, retaining its source identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleSyntaxError {
    pub path: String,
    pub message: String,
    pub span: Option<SourceSpan>,
}

impl ModuleSyntaxError {
    pub fn render(&self) -> String {
        format!("{}: {}", self.path, self.message)
    }
}

/// A graph resolution failure with its user-facing diagnostic category.
#[derive(Debug, Clone, PartialEq)]
pub enum ModuleGraphError {
    Type(TypeError),
    Syntax(ModuleSyntaxError),
}

impl ModuleGraphError {
    pub fn message(&self) -> &str {
        match self {
            Self::Type(error) => &error.message,
            Self::Syntax(error) => &error.message,
        }
    }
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

type MacroTemplateMap = BTreeMap<String, MacroTemplate>;

struct GraphSymbolTables {
    symbols: BTreeMap<ModuleId, ImportedModuleSymbols>,
    infos: BTreeMap<ModuleId, Vec<ImportedModuleInfo>>,
    macro_templates: BTreeMap<ModuleId, MacroTemplateMap>,
}

struct ModuleNode {
    info: ModuleInfo,
    import_specs: Vec<String>,
    imports: Vec<ModuleId>,
    aliases: BTreeSet<String>,
    program: Option<HirProgram>,
    source: Option<SourceText>,
    own_exports: BTreeMap<String, ModuleExport>,
    macro_templates: BTreeMap<String, MacroTemplate>,
}

/// Fully resolved compile-time module closure.
pub struct ModuleGraph {
    root: ModuleId,
    nodes: BTreeMap<ModuleId, ModuleNode>,
    order: Vec<ModuleId>,
    exports: BTreeMap<ModuleId, BTreeMap<String, ModuleExport>>,
    symbols: BTreeMap<ModuleId, ImportedModuleSymbols>,
    infos: BTreeMap<ModuleId, Vec<ImportedModuleInfo>>,
    macro_templates_by_module: BTreeMap<ModuleId, MacroTemplateMap>,
}

impl std::fmt::Debug for ModuleGraph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModuleGraph")
            .field("root", &self.root)
            .field("order", &self.order)
            .field("exports", &self.exports)
            .field("symbols", &self.symbols)
            .field("infos", &self.infos)
            .finish_non_exhaustive()
    }
}

impl ModuleGraph {
    /// Resolve and validate the complete import closure before root CST/HIR construction.
    ///
    /// Discovery uses the shared v2 lexer only. After the graph is closed, every
    /// imported module is parsed through the single CST/HIR path and validated.
    /// The root program is bound later with [`Self::bind_root_program`].
    pub fn resolve<P: ModuleSourceProvider>(
        provider: &P,
        root: ModuleId,
        root_source: &str,
    ) -> Result<Self, Vec<ModuleGraphError>> {
        let mut errors = Vec::new();
        let mut syntax_errors = Vec::new();
        let mut nodes = BTreeMap::new();
        let mut identities = BTreeMap::new();
        let mut paths = BTreeMap::new();
        let mut pending: VecDeque<(ModuleId, String)> = VecDeque::new();

        identities.insert("root:<root>".to_string(), root);
        paths.insert("<root>".to_string(), root);
        let root_import_specs = crate::syntax::discover_module_imports(root_source);
        nodes.insert(
            root,
            ModuleNode {
                info: ModuleInfo {
                    id: root,
                    identity: "root:<root>".to_string(),
                    path: "<root>".to_string(),
                    kind: SourceKind::Root,
                },
                import_specs: root_import_specs.clone(),
                imports: Vec::new(),
                aliases: BTreeSet::from(["<root>".to_string()]),
                program: None,
                source: None,
                own_exports: BTreeMap::new(),
                macro_templates: BTreeMap::new(),
            },
        );
        for spec in root_import_specs {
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
                        let import_specs =
                            crate::syntax::discover_module_imports(&resolved.source.text);
                        nodes.insert(
                            resolved.module_id,
                            ModuleNode {
                                info: ModuleInfo {
                                    id: resolved.module_id,
                                    identity: resolved.identity,
                                    path: resolved.path,
                                    kind: resolved.kind,
                                },
                                import_specs: import_specs.clone(),
                                imports: Vec::new(),
                                aliases: BTreeSet::from([spec.clone()]),
                                program: None,
                                source: Some(resolved.source),
                                own_exports: BTreeMap::new(),
                                macro_templates: BTreeMap::new(),
                            },
                        );
                        for nested in import_specs {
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
            return Err(combine_graph_errors(errors, syntax_errors));
        }
        let order = topological_order(&nodes, &mut errors);
        if !errors.is_empty() {
            return Err(combine_graph_errors(errors, syntax_errors));
        }

        let parse_order: Vec<ModuleId> = order
            .iter()
            .copied()
            .filter(|module| *module != root)
            .collect();
        let mut programs = BTreeMap::new();
        for module_id in &parse_order {
            let node = nodes
                .get(module_id)
                .expect("parse order must contain only resolved modules");
            let resolved = ResolvedModuleSource {
                module_id: *module_id,
                identity: node.info.identity.clone(),
                path: node.info.path.clone(),
                kind: node.info.kind,
                source: node
                    .source
                    .clone()
                    .expect("resolved non-root module must retain its source"),
            };
            match parse_module(&resolved) {
                Ok(program) => {
                    programs.insert(*module_id, program);
                }
                Err(parse_errors) => syntax_errors.extend(parse_errors),
            }
        }
        if !syntax_errors.is_empty() {
            return Err(combine_graph_errors(errors, syntax_errors));
        }

        for module_id in parse_order {
            let node = nodes
                .get_mut(&module_id)
                .expect("parse order must contain only resolved modules");
            let program = programs
                .remove(&module_id)
                .expect("successfully parsed module must retain its HIR");
            if import_paths(&program) != node.import_specs {
                errors.push(TypeError::new(
                    0,
                    format!(
                        "import error: module discovery mismatch in '{}'",
                        node.info.path
                    ),
                ));
                continue;
            }
            let source = node
                .source
                .as_ref()
                .expect("resolved non-root module must retain its source");
            let library_diagnostics = validate_library_module(&program);
            syntax_errors.extend(library_diagnostics.into_iter().map(|diagnostic| {
                ModuleSyntaxError {
                    path: node.info.path.clone(),
                    message: format_graph_hir_diagnostic(source, &diagnostic),
                    span: Some(diagnostic.span),
                }
            }));
            let own_exports = collect_exports(module_id, &node.info.path, &program, &mut errors);
            node.program = Some(program);
            node.own_exports = own_exports;
        }
        if !errors.is_empty() || !syntax_errors.is_empty() {
            return Err(combine_graph_errors(errors, syntax_errors));
        }

        let exports = transitive_exports(&nodes, &order, &mut errors);
        if !errors.is_empty() {
            return Err(combine_graph_errors(errors, syntax_errors));
        }
        let GraphSymbolTables {
            symbols,
            infos,
            macro_templates: macro_templates_by_module,
        } = graph_symbol_tables(root, &mut nodes, &order, &mut errors);
        if let Some(root_symbols) = symbols.get(&root) {
            super::report_symbol_collisions(root_symbols, &mut errors);
        }
        if !errors.is_empty() {
            return Err(combine_graph_errors(errors, syntax_errors));
        }
        Ok(Self {
            root,
            nodes,
            order,
            exports,
            symbols,
            infos,
            macro_templates_by_module,
        })
    }

    /// Bind the root HIR after graph resolution and refresh root export metadata.
    pub fn bind_root_program(&mut self, program: &HirProgram) -> Result<(), Vec<ModuleGraphError>> {
        let node = self
            .nodes
            .get_mut(&self.root)
            .expect("resolved graph must contain its root module");
        let mut errors = Vec::new();
        if import_paths(program) != node.import_specs {
            errors.push(TypeError::new(
                0,
                "import error: module discovery mismatch in '<root>'".to_string(),
            ));
            return Err(errors.into_iter().map(ModuleGraphError::Type).collect());
        }
        node.own_exports = collect_exports(self.root, &node.info.path, program, &mut errors);
        self.exports = transitive_exports(&self.nodes, &self.order, &mut errors);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.into_iter().map(ModuleGraphError::Type).collect())
        }
    }

    /// Convenience resolver for deterministic in-memory test source sets.
    pub fn from_sources(sources: &[(&str, &str)]) -> Result<Self, Vec<ModuleGraphError>> {
        let provider =
            CompileTimeSourceProvider::with_test_sources(None, sources).map_err(|errors| {
                errors
                    .into_iter()
                    .map(ModuleGraphError::Type)
                    .collect::<Vec<_>>()
            })?;
        let mut root_source = String::new();
        for (path, _) in sources {
            root_source.push_str(&format!("mod {:?}\n", path.replace('\\', "/")));
        }
        let mut graph = Self::resolve(&provider, root_module_id(), &root_source)?;
        let mut ids = NodeIdGen::new();
        let root = parse_hir_with_source_id(SourceId::fresh(), &root_source, &mut ids).map_err(
            |errors| {
                errors
                    .into_iter()
                    .map(|error| {
                        ModuleGraphError::Type(TypeError::new(
                            0,
                            format!("import error: failed to parse <root>: {error}"),
                        ))
                    })
                    .collect::<Vec<_>>()
            },
        )?;
        graph.bind_root_program(&root)?;
        Ok(graph)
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

    /// Complete symbol projection consumed by graph-aware typechecking.
    pub fn imported_symbols<K: ModuleKey>(&self, module: K) -> Option<&ImportedModuleSymbols> {
        self.symbols.get(&module.resolve_module_id(self)?)
    }

    /// Lowering metadata for the module and its transitive imports.
    pub fn imported_infos<K: ModuleKey>(&self, module: K) -> Option<&[ImportedModuleInfo]> {
        self.infos
            .get(&module.resolve_module_id(self)?)
            .map(Vec::as_slice)
    }

    /// Exported macro templates visible to this module, including transitive
    /// imports. Later imports deterministically shadow earlier names.
    pub(crate) fn imported_macro_templates<K: ModuleKey>(
        &self,
        module: K,
    ) -> BTreeMap<String, &MacroTemplate> {
        let Some(module) = module.resolve_module_id(self) else {
            return BTreeMap::new();
        };
        let mut visible = BTreeMap::new();
        if let Some(node) = self.nodes.get(&module) {
            for dependency in &node.imports {
                if let Some(templates) = self.macro_templates_by_module.get(dependency) {
                    for (name, template) in templates {
                        visible.insert(name.clone(), template);
                    }
                }
            }
        }
        visible
    }

    /// Prepared local and imported templates for a non-root graph module.
    pub(crate) fn prepared_macro_templates<K: ModuleKey>(
        &self,
        module: K,
    ) -> Option<&MacroTemplateMap> {
        let module = module.resolve_module_id(self)?;
        if module == self.root {
            return None;
        }
        self.macro_templates_by_module.get(&module)
    }

    /// Imported value and callable names that form the definition-site
    /// environment of macros exported by this module's dependencies.
    pub(crate) fn imported_macro_bindings<K: ModuleKey>(&self, module: K) -> HashSet<String> {
        let Some(module) = module.resolve_module_id(self) else {
            return HashSet::new();
        };
        self.symbols
            .get(&module)
            .map(|symbols| {
                symbols
                    .env_bindings
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect()
            })
            .unwrap_or_default()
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

fn parse_module(module: &ResolvedModuleSource) -> Result<HirProgram, Vec<ModuleSyntaxError>> {
    let source = &module.source.text;
    let source_id = module.source.source_id;
    let precheck = crate::syntax::precheck_errors(source);
    if !precheck.is_empty() {
        return Err(precheck
            .into_iter()
            .map(|message| ModuleSyntaxError {
                path: module.path.clone(),
                span: span_from_position_message(source_id, &module.source, &message),
                message,
            })
            .collect());
    }

    let cst = std::sync::Arc::new(crate::syntax::parse_green_with_source_id(source_id, source));
    let diagnostics = cst.diagnostics();
    if !diagnostics.is_empty() {
        return Err(diagnostics
            .into_iter()
            .map(|diagnostic| ModuleSyntaxError {
                path: module.path.clone(),
                message: format_graph_syntax_diagnostic(&module.source, &diagnostic),
                span: Some(diagnostic.span),
            })
            .collect());
    }

    let mut ids = NodeIdGen::new();
    let program = parse_hir_from_cst(&cst, source, &mut ids).map_err(|errors| {
        errors
            .into_iter()
            .map(|error| {
                let span = error
                    .diagnostic()
                    .map(|diagnostic| diagnostic.span)
                    .or_else(|| {
                        error.span.map(|span| {
                            source_span_from_position(
                                source_id,
                                &module.source,
                                span.line + 1,
                                span.column + 1,
                            )
                        })
                    });
                let message = match error.diagnostic() {
                    Some(diagnostic) => format_graph_hir_diagnostic(&module.source, diagnostic),
                    None => error.to_string(),
                };
                ModuleSyntaxError {
                    path: module.path.clone(),
                    message,
                    span,
                }
            })
            .collect::<Vec<_>>()
    })?;
    if !program.diagnostics().is_empty() {
        return Err(program
            .diagnostics()
            .iter()
            .map(|diagnostic| ModuleSyntaxError {
                path: module.path.clone(),
                message: format_graph_hir_diagnostic(&module.source, diagnostic),
                span: Some(diagnostic.span),
            })
            .collect());
    }
    Ok(program)
}

fn format_graph_syntax_diagnostic(source: &SourceText, diagnostic: &Diagnostic) -> String {
    let span = diagnostic.span;
    let message = match diagnostic.message.as_str() {
        "unexpected token in CST" | "invalid token" => {
            unexpected_token_message(&source.text[span.start()..span.end()])
        }
        message => message.to_string(),
    };
    format!("{message} at {}", graph_position(source, span.start()))
}

fn format_graph_hir_diagnostic(source: &SourceText, diagnostic: &Diagnostic) -> String {
    format!(
        "{}: {}",
        diagnostic.code,
        format_graph_syntax_diagnostic(source, diagnostic)
    )
}

fn unexpected_token_message(text: &str) -> String {
    let mut shown: String = text.chars().take(20).collect();
    if text.chars().count() > 20 {
        shown.push_str("...");
    }
    format!("Unexpected character '{shown}'")
}

fn graph_position(source: &SourceText, offset: usize) -> String {
    let bound = offset.min(source.text.len());
    let mut line = 1usize;
    let mut column = 1usize;
    for ch in source.text[..bound].chars() {
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    format!("line {line}, column {column}")
}

fn span_from_position_message(
    source_id: crate::common::ids::SourceId,
    source: &SourceText,
    message: &str,
) -> Option<SourceSpan> {
    let (_, position) = message.rsplit_once(" at line ")?;
    let (line, column) = position.split_once(", column ")?;
    Some(source_span_from_position(
        source_id,
        source,
        line.parse().ok()?,
        column.parse().ok()?,
    ))
}

fn source_span_from_position(
    source_id: crate::common::ids::SourceId,
    source: &SourceText,
    line: usize,
    column: usize,
) -> SourceSpan {
    let line_start = source
        .line_index
        .get(line.saturating_sub(1))
        .copied()
        .unwrap_or(0);
    let offset = (line_start + column.saturating_sub(1)).min(source.text.len());
    SourceSpan::new(source_id, offset, offset)
}

fn combine_graph_errors(
    type_errors: Vec<TypeError>,
    syntax_errors: Vec<ModuleSyntaxError>,
) -> Vec<ModuleGraphError> {
    let mut errors = syntax_errors
        .into_iter()
        .map(ModuleGraphError::Syntax)
        .collect::<Vec<_>>();
    errors.extend(type_errors.into_iter().map(ModuleGraphError::Type));
    errors
}

fn graph_symbol_tables(
    root: ModuleId,
    nodes: &mut BTreeMap<ModuleId, ModuleNode>,
    order: &[ModuleId],
    errors: &mut Vec<TypeError>,
) -> GraphSymbolTables {
    let mut symbols = BTreeMap::new();
    let mut export_symbols = BTreeMap::new();
    let mut infos: BTreeMap<ModuleId, Vec<ImportedModuleInfo>> = BTreeMap::new();
    let mut export_infos: BTreeMap<ModuleId, Vec<ImportedModuleInfo>> = BTreeMap::new();
    let mut macro_templates_by_module: BTreeMap<ModuleId, MacroTemplateMap> = BTreeMap::new();
    for module in order {
        let Some(node) = nodes.get(module) else {
            continue;
        };
        let mut imported = ImportedModuleSymbols::default();
        let mut module_infos = Vec::new();
        for dependency in &node.imports {
            if let Some(dependency_symbols) = export_symbols.get(dependency) {
                imported.extend_ref(dependency_symbols);
            }
            if let Some(dependency_infos) = export_infos.get(dependency) {
                extend_unique_infos(&mut module_infos, dependency_infos);
            }
        }
        imported.project_trait_default_effect_rows();
        symbols.insert(*module, imported.clone());
        infos.insert(*module, module_infos.clone());
        let imported_templates = node
            .imports
            .iter()
            .filter_map(|dependency| macro_templates_by_module.get(dependency))
            .flat_map(|templates| templates.iter())
            .map(|(name, template)| (name.clone(), template.clone()))
            .collect::<BTreeMap<_, _>>();
        if *module == root {
            macro_templates_by_module.insert(*module, imported_templates);
            export_symbols.insert(*module, imported);
            export_infos.insert(*module, module_infos);
            continue;
        }

        let imported_names = imported
            .env_bindings
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<HashSet<_>>();
        let imported_template_refs = imported_templates
            .iter()
            .map(|(name, template)| (name.clone(), template))
            .collect::<BTreeMap<_, _>>();
        let module_path = node.info.path.clone();
        let program = nodes
            .get_mut(module)
            .expect("topological order must contain only resolved modules")
            .program
            .take()
            .expect("resolved non-root module must retain its HIR for macro preparation");
        let prepared = match prepare_macros_with_imports(
            program,
            &imported_template_refs,
            &imported_names,
            Some(*module),
        ) {
            Ok(prepared) => prepared,
            Err(diagnostics) => {
                for diagnostic in diagnostics {
                    let mut error = TypeError::from_diagnostic(diagnostic);
                    error.prefix_message(&format!("in imported module '{module_path}': "));
                    errors.push(error);
                }
                return GraphSymbolTables {
                    symbols,
                    infos,
                    macro_templates: macro_templates_by_module,
                };
            }
        };
        let exported_templates = prepared
            .local_templates
            .into_iter()
            .filter(|(_, template)| template.exported)
            .collect();
        let visible_templates = prepared.templates;
        {
            let node = nodes
                .get_mut(module)
                .expect("topological order must contain only resolved modules");
            node.program = Some(prepared.program);
            node.macro_templates = exported_templates;
        }
        macro_templates_by_module.insert(*module, visible_templates.clone());
        let node = nodes
            .get(module)
            .expect("topological order must contain only resolved modules");
        let projection_program = clone_program_for_projection(
            node.program
                .as_ref()
                .expect("prepared module must retain its HIR for symbol projection"),
        );
        let expanded = match expand_prepared_program(
            projection_program,
            &mut NodeIdGen::new(),
            &visible_templates,
        ) {
            Ok(program) => program,
            Err(diagnostics) => {
                for diagnostic in diagnostics {
                    let mut error = TypeError::from_diagnostic(diagnostic);
                    error.prefix_message(&format!("in imported module '{module_path}': "));
                    errors.push(error);
                }
                return GraphSymbolTables {
                    symbols,
                    infos,
                    macro_templates: macro_templates_by_module,
                };
            }
        };
        let own = project_graph_module_symbols(&expanded, &imported, &module_path);
        let mut combined = own;
        combined.extend(imported);
        combined.project_trait_default_effect_rows();
        let mut info = project_graph_lowering_info(&expanded);
        info.path = module_path;
        module_infos.push(info);
        export_symbols.insert(*module, combined);
        export_infos.insert(*module, module_infos);
    }
    GraphSymbolTables {
        symbols,
        infos,
        macro_templates: macro_templates_by_module,
    }
}

fn extend_unique_infos(target: &mut Vec<ImportedModuleInfo>, incoming: &[ImportedModuleInfo]) {
    let mut seen = target
        .iter()
        .map(|info| info.path.clone())
        .collect::<HashSet<_>>();
    for info in incoming {
        if seen.insert(info.path.clone()) {
            target.push(info.clone());
        }
    }
}

fn clone_program_for_projection(program: &HirProgram) -> HirProgram {
    let mut ids = NodeIdGen::new();
    let mut scopes = MacroScopeTable::default();
    let mut ctx = CloneCtx::new(&mut ids, &mut scopes, None, None);
    let stmts = program
        .stmts
        .iter()
        .map(|stmt| clone_stmt(stmt, &mut ctx))
        .collect();
    let mut clone = HirProgram::new(stmts);
    clone.macro_scopes = scopes;
    clone.export_aliases = program.export_aliases().clone();
    clone.closure_exports = program.closure_exports().clone();
    clone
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
            HirStmtKind::Module(path) | HirStmtKind::Use(path) => Some(path.clone()),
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
            HirStmtKind::Public { names, decl } => {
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

    let mut exports = declarations
        .into_iter()
        .filter(|(_, (_, exported))| *exported)
        .map(|(name, (signature, _))| {
            (
                name.clone(),
                ModuleExport {
                    name,
                    signature,
                    origin: module,
                    impl_owner: None,
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    let exported_names = exports.keys().cloned().collect::<BTreeSet<_>>();

    for stmt in &program.stmts {
        let (exported, decl) = match &stmt.kind {
            HirStmtKind::Public { decl, .. } => (true, decl.as_ref()),
            _ => (false, stmt),
        };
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
        } = &decl.kind
        else {
            continue;
        };
        let visible = exported
            || exported_names.contains(target_type)
            || trait_name
                .as_ref()
                .is_some_and(|trait_name| exported_names.contains(trait_name));
        if !visible {
            continue;
        }
        let binders =
            crate::typeck::rules::traits::impl_binders(type_params, const_params, param_kinds);
        let impl_identity = crate::typeck::rules::traits::impl_key(
            trait_name.as_deref().unwrap_or_default(),
            target_type,
            trait_generics,
            target_generics,
            &binders,
        );
        for method in methods {
            let key = impl_export_key(&impl_identity, &method.name);
            let signature = signature_for_impl_method(
                trait_name.as_deref(),
                target_type,
                target_generics,
                method,
            );
            if let Some(existing) = exports.get(&key) {
                if existing.signature != signature {
                    errors.push(impl_mismatch(module_path, &key));
                }
                continue;
            }
            exports.insert(
                key,
                ModuleExport {
                    name: method.name.clone(),
                    signature,
                    origin: module,
                    impl_owner: Some(ImplExportOwner {
                        target_type: target_type.clone(),
                        trait_name: trait_name.clone(),
                        impl_key: impl_identity.clone(),
                    }),
                },
            );
        }
    }
    exports
}

fn export_mismatch(module_path: &str, name: &str) -> TypeError {
    TypeError::new(
        0,
        format!("import error: export signature mismatch for '{name}' in '{module_path}'"),
    )
}

fn impl_mismatch(module_path: &str, name: &str) -> TypeError {
    TypeError::new(
        0,
        format!("import error: impl signature mismatch for '{name}' in '{module_path}'"),
    )
}

fn impl_export_key(impl_identity: &str, method: &str) -> String {
    format!("{impl_identity}::{method}")
}

fn signature_for_impl_method(
    trait_name: Option<&str>,
    target_type: &str,
    target_generics: &[crate::common::types::TypeHint],
    method: &crate::hir::HirImplMethod,
) -> ExportSignature {
    let target = if target_generics.is_empty() {
        target_type.to_string()
    } else {
        format!(
            "{target_type}<{}>",
            target_generics
                .iter()
                .map(type_name)
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    ExportSignature {
        kind: "impl_method",
        rendered: format!(
            "{} for {target}::{}{}({}) -> {}{}",
            trait_name.unwrap_or("<inherent>"),
            method.name,
            generic_suffix(&method.type_params),
            method
                .params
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
            method
                .return_type
                .as_ref()
                .map(type_name)
                .unwrap_or_else(|| "<inferred>".to_string()),
            method
                .effect_annotation
                .as_ref()
                .map(|row| format!(" ! {row:?}"))
                .unwrap_or_default()
        ),
    }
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
            mutable: false,
            name,
            type_hint,
            ..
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
                    if existing.signature.kind == "impl_method"
                        && incoming.signature.kind == "impl_method"
                        && existing.impl_owner.is_some()
                        && existing.impl_owner == incoming.impl_owner
                        && existing.origin != incoming.origin
                    {
                        errors.push(TypeError::new(
                            0,
                            format!(
                                "duplicate or conflicting impl `{}` in `{}` and `{}`",
                                existing
                                    .impl_owner
                                    .as_ref()
                                    .map(|owner| owner.impl_key.as_str())
                                    .unwrap_or_default(),
                                module_path(nodes, existing.origin),
                                module_path(nodes, incoming.origin)
                            ),
                        ));
                        continue;
                    }
                    if existing.signature.kind == "impl_method"
                        && incoming.signature.kind == "impl_method"
                        && existing.signature != incoming.signature
                    {
                        errors.push(TypeError::new(
                            0,
                            format!(
                                "import error: impl signature mismatch for '{name}' in '{}' between '{}' and '{}'",
                                node.info.path,
                                module_path(nodes, existing.origin),
                                module_path(nodes, incoming.origin)
                            ),
                        ));
                        continue;
                    }
                    if existing.origin != incoming.origin
                        && crate::typeck::rules::effects::declaration_kinds_collide(
                            existing.signature.kind,
                            incoming.signature.kind,
                        )
                    {
                        errors.push(TypeError::new(
                            0,
                            format!(
                                "effect/type name collision for `{name}` from '{}' and '{}'",
                                module_path(nodes, existing.origin),
                                module_path(nodes, incoming.origin)
                            ),
                        ));
                        continue;
                    }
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
