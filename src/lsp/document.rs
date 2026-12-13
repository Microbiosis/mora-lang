//! 打开文档的缓存前端树：CST + HIR + 只读分析快照。
//!
//! 三类请求数据只在 didOpen / didChange / didSave 时构建一次：
//! - 生产 CST：语法错误面与 HIR 来源；didChange 走 legacy 增量重解析；
//! - 格式化 CST：v2 词法契约的独立缓存；didChange 同样只重解析脏区间；
//! - HIR：定义 / 引用 / 折叠 / 语义高亮的符号来源；
//! - AnalysisSnapshot：类型结论，来自 typeck::elaborate::analyze_for_lsp。
//!
//! 硬约束：**请求期不重新解析 / 不重新推断**。请求只读 DocumentTree 中的分析快照；
//! 本模块的构建计数器用于测试断言（单请求期间所有计数都不增长）。

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::common::diagnostic::Diagnostic;
use crate::common::ids::SourceId;
use crate::common::source::SourceText;
use crate::common::span::SourceSpan;
use crate::common::type_error::TypeError;
use crate::hir::clone::{CloneCtx, clone_stmt};
use crate::hir::program::HirProgram;
use crate::hir::scope::MacroScopeTable;
use crate::hir::{NodeIdGen, parse_hir_from_cst};
use crate::lsp::analysis::AnalysisSnapshot;
use crate::r#macro::{
    expand_macros, expand_macros_with_imports, expand_prepared_program, prepare_macros_with_imports,
};
use crate::syntax::green::GreenNode;
use crate::typeck::modules::graph::{
    ModuleGraph, ModuleGraphError, ModuleSyntaxError, ModuleSyntaxProjection,
};
use crate::typeck::modules::source::{
    CompileTimeSourceProvider, ResolvedModuleSource, root_module_id,
};

thread_local! {
    /// 本线程的 CST 全量解析次数（didOpen / 无增量基线的重建）。
    static PARSE_COUNT: Cell<u64> = const { Cell::new(0) };
    /// 本线程的 HIR 翻译次数。
    static HIR_COUNT: Cell<u64> = const { Cell::new(0) };
    /// 本线程的类型推断（elaborate）次数。
    static ELABORATE_COUNT: Cell<u64> = const { Cell::new(0) };
    /// 本线程格式化专用 v2 CST 的构建次数（含 didChange 增量更新）。
    static FORMATTER_CST_BUILD_COUNT: Cell<u64> = const { Cell::new(0) };
}

/// 当前线程三个构建阶段的累计调用次数：`(parse, hir, elaborate)`。
///
/// 计数器是**线程局部**的：LSP server 单线程同步处理消息，请求期不重建树这条
/// 不变量在同一线程内测量即可；并行测试因此不会互相污染。
pub fn build_counts() -> (u64, u64, u64) {
    (
        PARSE_COUNT.with(Cell::get),
        HIR_COUNT.with(Cell::get),
        ELABORATE_COUNT.with(Cell::get),
    )
}

/// 当前线程格式化专用 v2 CST 的累计构建次数。
///
/// didOpen 全量构建与 didChange 增量更新都计入；格式化请求只读缓存，
/// 因此该计数在请求前后必须保持不变。
pub fn formatter_cst_build_count() -> u64 {
    FORMATTER_CST_BUILD_COUNT.with(Cell::get)
}

struct LspModuleSyntaxProjection;

impl ModuleSyntaxProjection for LspModuleSyntaxProjection {
    fn discover_imports(&self, source: &str) -> Vec<String> {
        crate::syntax::discover_module_imports(source)
    }

    fn parse_module(
        &self,
        module: &ResolvedModuleSource,
    ) -> Result<HirProgram, Vec<ModuleSyntaxError>> {
        let source = &module.source.text;
        let source_id = module.source.source_id;
        let precheck = crate::syntax::precheck_errors(source);
        if !precheck.is_empty() {
            return Err(precheck
                .into_iter()
                .map(|message| ModuleSyntaxError {
                    path: module.path.clone(),
                    span: module_span_from_position_message(source_id, &module.source, &message),
                    message,
                })
                .collect());
        }

        let cst = Arc::new(crate::syntax::parse_green_with_source_id(source_id, source));
        let diagnostics = cst.diagnostics();
        if !diagnostics.is_empty() {
            return Err(diagnostics
                .into_iter()
                .map(|diagnostic| ModuleSyntaxError {
                    path: module.path.clone(),
                    message: format_module_syntax_diagnostic(&module.source, &diagnostic),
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
                                module_source_span_from_position(
                                    source_id,
                                    &module.source,
                                    span.line + 1,
                                    span.column + 1,
                                )
                            })
                        });
                    let message = match error.diagnostic() {
                        Some(diagnostic) => {
                            format_module_hir_diagnostic(&module.source, diagnostic)
                        }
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
                    message: format_module_hir_diagnostic(&module.source, diagnostic),
                    span: Some(diagnostic.span),
                })
                .collect());
        }
        Ok(program)
    }
}

fn prepare_lsp_graph_macros(graph: &mut ModuleGraph) -> Vec<TypeError> {
    let mut errors = Vec::new();
    for module in graph.topological_order().to_vec() {
        if module == graph.root() {
            continue;
        }
        graph.refresh_imported_symbols(module);
        let path = graph
            .module(module)
            .map(|info| info.path.clone())
            .expect("topological order must contain only resolved modules");
        let imported_templates = graph
            .imported_macro_templates(module)
            .into_iter()
            .map(|(name, template)| (name, template.clone()))
            .collect::<BTreeMap<_, _>>();
        let imported_template_refs = imported_templates
            .iter()
            .map(|(name, template)| (name.clone(), template))
            .collect::<BTreeMap<_, _>>();
        let imported_bindings = graph.imported_macro_bindings(module);
        let program = graph
            .take_program(module)
            .expect("resolved non-root module must retain its HIR for macro preparation");
        let prepared = match prepare_macros_with_imports(
            program,
            &imported_template_refs,
            &imported_bindings,
            Some(module),
        ) {
            Ok(prepared) => prepared,
            Err(diagnostics) => {
                errors.extend(diagnostics.into_iter().map(|diagnostic| {
                    let mut error = TypeError::from_diagnostic(diagnostic);
                    error.prefix_message(&format!("in imported module '{path}': "));
                    error
                }));
                return errors;
            }
        };
        let exported_templates = prepared
            .local_templates
            .iter()
            .filter(|(_, template)| template.exported)
            .map(|(name, template)| (name.clone(), template.clone()))
            .collect();
        let visible_templates = prepared.templates.clone();
        let projection = clone_program_for_projection(&prepared.program);
        let expanded =
            match expand_prepared_program(projection, &mut NodeIdGen::new(), &visible_templates) {
                Ok(program) => program,
                Err(diagnostics) => {
                    errors.extend(diagnostics.into_iter().map(|diagnostic| {
                        let mut error = TypeError::from_diagnostic(diagnostic);
                        error.prefix_message(&format!("in imported module '{path}': "));
                        error
                    }));
                    return errors;
                }
            };
        graph.install_prepared_module(
            module,
            prepared.program,
            exported_templates,
            visible_templates,
            expanded,
        );
    }
    graph.refresh_root_symbols();
    errors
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

fn expand_lsp_root_macros(
    graph: &ModuleGraph,
    program: HirProgram,
) -> Result<HirProgram, Vec<TypeError>> {
    let imported_templates = graph.imported_macro_templates(graph.root());
    let imported_bindings = graph.imported_macro_bindings(graph.root());
    expand_macros_with_imports(
        program,
        &mut NodeIdGen::new(),
        &imported_templates,
        &imported_bindings,
    )
    .map_err(|diagnostics| {
        diagnostics
            .into_iter()
            .map(TypeError::from_diagnostic)
            .collect()
    })
}

fn format_module_syntax_diagnostic(source: &SourceText, diagnostic: &Diagnostic) -> String {
    let span = diagnostic.span;
    let message = match diagnostic.message.as_str() {
        "unexpected token in CST" | "invalid token" => {
            module_unexpected_token_message(&source.text[span.start()..span.end()])
        }
        message => message.to_string(),
    };
    format!(
        "{message} at {}",
        module_graph_position(source, span.start())
    )
}

fn format_module_hir_diagnostic(source: &SourceText, diagnostic: &Diagnostic) -> String {
    format!(
        "{}: {}",
        diagnostic.code,
        format_module_syntax_diagnostic(source, diagnostic)
    )
}

fn module_unexpected_token_message(text: &str) -> String {
    let mut shown: String = text.chars().take(20).collect();
    if text.chars().count() > 20 {
        shown.push_str("...");
    }
    format!("Unexpected character '{shown}'")
}

fn module_graph_position(source: &SourceText, offset: usize) -> String {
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

fn module_span_from_position_message(
    source_id: SourceId,
    source: &SourceText,
    message: &str,
) -> Option<SourceSpan> {
    let (_, position) = message.rsplit_once(" at line ")?;
    let (line, column) = position.split_once(", column ")?;
    Some(module_source_span_from_position(
        source_id,
        source,
        line.parse().ok()?,
        column.parse().ok()?,
    ))
}

fn module_source_span_from_position(
    source_id: SourceId,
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

/// 一份打开文档的缓存前端树。
pub struct DocumentTree {
    /// 生产 legacy 无损 CST（语法树，含 trivia）；HIR 与语法诊断的来源。
    pub cst: Arc<GreenNode>,
    /// 格式化专用 v2 CST；`--` 为两个一元负号，注释只认 `//` 与 `/* */`。
    pub formatter_cst: Arc<GreenNode>,
    /// 所有权 HIR（语句 + 表达式），符号遍历的唯一来源。
    pub hir: HirProgram,
    /// 类型检查结论快照（按源码位置索引）。
    pub snapshot: Arc<AnalysisSnapshot>,
    /// 树构建时一次推断出的类型诊断（未做覆盖门禁，允许部分类型缺失）。
    pub type_errors: Vec<TypeError>,
    /// HIR 边界保留的结构化诊断；LSP 按原始 SourceSpan 映射行列。
    pub hir_diagnostics: Vec<Diagnostic>,
    /// CST 恢复节点与无效 token 的结构化诊断。
    pub cst_diagnostics: Vec<Diagnostic>,
    /// HIR 翻译错误消息（管道层语法错误面）。
    pub syntax_errors: Vec<String>,
}

impl DocumentTree {
    /// 从源码一次性构建（didOpen，或没有旧树时的 didChange）。
    pub fn build(text: &str) -> Self {
        Self::build_with_source_id(SourceId::fresh(), text)
    }

    /// Builds a document tree with the caller's stable source identity.
    pub(crate) fn build_with_source_id(source_id: SourceId, text: &str) -> Self {
        PARSE_COUNT.with(|count| count.set(count.get() + 1));
        let cst = Arc::new(crate::syntax::parse_green_with_source_id(source_id, text));
        Self::from_cst(cst, text)
    }

    /// didChange 重建：生产 CST 与格式化 CST 都只重解析脏区间（增量），
    /// HIR / 快照从新文本重建。
    ///
    /// 语义层没有增量算法：HIR 与类型推断都以整份新文本为输入。增量路径的意义是
    /// 保住两棵 CST 的 Arc 复用（格式化请求直接复用），而不是省掉 HIR 构建。
    pub fn rebuild(previous: &Self, old_text: &str, new_text: &str) -> Self {
        let (start, end) = common_affix_span(old_text, new_text);
        let cst =
            crate::syntax::incremental_reparse(&previous.cst, old_text, new_text, start, end).root;
        let formatter_cst = crate::syntax::reparse::incremental_reparse_v2(
            &previous.formatter_cst,
            old_text,
            new_text,
            start,
            end,
        )
        .root;
        FORMATTER_CST_BUILD_COUNT.with(|count| count.set(count.get() + 1));
        Self::from_csts(cst, formatter_cst, new_text)
    }

    /// 以既有生产 CST 为输入构建 HIR 与类型快照，并全量构建格式化 v2 CST。
    fn from_cst(cst: Arc<GreenNode>, text: &str) -> Self {
        FORMATTER_CST_BUILD_COUNT.with(|count| count.set(count.get() + 1));
        let formatter_cst = Arc::new(crate::syntax::parse_green_v2(text));
        Self::from_csts(cst, formatter_cst, text)
    }

    /// 以两棵既有 CST 为输入构建 HIR 与类型快照。
    fn from_csts(cst: Arc<GreenNode>, formatter_cst: Arc<GreenNode>, text: &str) -> Self {
        let cst_diagnostics = cst.diagnostics();
        let mut graph_type_errors = Vec::new();
        let mut graph_syntax_errors = Vec::new();
        let mut graph = match CompileTimeSourceProvider::from_virtual_modules(None) {
            Ok(provider) => match ModuleGraph::resolve(
                &provider,
                &LspModuleSyntaxProjection,
                root_module_id(),
                text,
            ) {
                Ok(mut graph) => {
                    let macro_errors = prepare_lsp_graph_macros(&mut graph);
                    if macro_errors.is_empty() {
                        Some(graph)
                    } else {
                        graph_type_errors.extend(macro_errors);
                        None
                    }
                }
                Err(errors) => {
                    for error in errors {
                        match error {
                            ModuleGraphError::Type(error) => graph_type_errors.push(error),
                            ModuleGraphError::Syntax(error) => {
                                graph_syntax_errors.push(error.render())
                            }
                        }
                    }
                    None
                }
            },
            Err(errors) => {
                graph_type_errors.extend(errors);
                None
            }
        };
        HIR_COUNT.with(|count| count.set(count.get() + 1));
        let mut ids = NodeIdGen::new();
        // 翻译失败时不给半成品 HIR：LSP 保留空程序（符号/类型通道降级为空），
        // 但边界已产生的结构化诊断仍按 SourceSpan 发布。
        let (hir, mut syntax_errors, lowering_diagnostics) =
            match parse_hir_from_cst(&cst, text, &mut ids) {
                Ok(hir) => (hir, Vec::new(), Vec::new()),
                Err(errors) => {
                    let mut syntax_errors = Vec::new();
                    let mut diagnostics = Vec::new();
                    for error in errors {
                        if let Some(diagnostic) = error.diagnostic() {
                            diagnostics.push(diagnostic.clone());
                        } else {
                            syntax_errors.push(error.to_string());
                        }
                    }
                    (
                        crate::hir::HirProgram::new(Vec::new()),
                        syntax_errors,
                        diagnostics,
                    )
                }
            };
        if let Some(resolved_graph) = graph.as_mut()
            && syntax_errors.is_empty()
            && lowering_diagnostics.is_empty()
            && let Err(errors) = resolved_graph.bind_root_program(&hir)
        {
            for error in errors {
                match error {
                    ModuleGraphError::Type(error) => graph_type_errors.push(error),
                    ModuleGraphError::Syntax(error) => graph_syntax_errors.push(error.render()),
                }
            }
            graph = None;
        }
        ELABORATE_COUNT.with(|count| count.set(count.get() + 1));
        let (hir, snapshot, mut type_errors, mut hir_diagnostics) = if let Some(graph) = graph {
            let (hir, macro_errors) = match expand_lsp_root_macros(&graph, hir) {
                Ok(program) => (program, Vec::new()),
                Err(errors) => (crate::hir::HirProgram::new(Vec::new()), errors),
            };
            let (analyzed_hir, snapshot, mut type_errors, hir_diagnostics) =
                crate::typeck::elaborate::analyze_graph_module_for_lsp(hir, &graph, graph.root());
            type_errors.extend(macro_errors);
            (analyzed_hir, snapshot, type_errors, hir_diagnostics)
        } else {
            let (hir, macro_errors) = match expand_macros(hir, &mut NodeIdGen::new()) {
                Ok(program) => (program, Vec::new()),
                Err(diagnostics) => (
                    crate::hir::HirProgram::new(Vec::new()),
                    diagnostics
                        .into_iter()
                        .map(TypeError::from_diagnostic)
                        .collect::<Vec<_>>(),
                ),
            };
            let (snapshot, type_errors, hir_diagnostics) =
                crate::typeck::elaborate::analyze_for_lsp(&hir, None);
            let mut type_errors = type_errors;
            type_errors.extend(macro_errors);
            (hir, snapshot, type_errors, hir_diagnostics)
        };
        type_errors.extend(graph_type_errors);
        syntax_errors.extend(graph_syntax_errors);
        hir_diagnostics.extend(lowering_diagnostics);
        let snapshot = Arc::new(AnalysisSnapshot::build(
            &hir,
            snapshot,
            Vec::new(),
            text,
            cst.source_id(),
        ));
        let mut tree = Self {
            cst,
            formatter_cst,
            hir,
            snapshot,
            type_errors,
            hir_diagnostics,
            cst_diagnostics,
            syntax_errors,
        };
        let diagnostics = crate::lsp::server::diagnostics_from_tree(&tree, text);
        Arc::get_mut(&mut tree.snapshot)
            .expect("new analysis snapshot has unique ownership")
            .diagnostics = diagnostics;
        tree
    }
}

/// 求旧文本与新文本的最小公共前后缀区间 `(start, old_end)`，供增量重解析定位脏区间。
pub fn common_affix_span(old: &str, new: &str) -> (usize, usize) {
    let ob = old.as_bytes();
    let nb = new.as_bytes();
    let mut prefix = 0usize;
    let limit = ob.len().min(nb.len());
    while prefix < limit && ob[prefix] == nb[prefix] {
        prefix += 1;
    }
    while prefix > 0 && (!old.is_char_boundary(prefix) || !new.is_char_boundary(prefix)) {
        prefix -= 1;
    }
    let mut suffix = 0usize;
    let tail_limit = (ob.len() - prefix).min(nb.len() - prefix);
    while suffix < tail_limit && ob[ob.len() - 1 - suffix] == nb[nb.len() - 1 - suffix] {
        suffix += 1;
    }
    while suffix > 0
        && (!old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix))
    {
        suffix -= 1;
    }
    (prefix, old.len() - suffix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typeck::modules::source::{ResolvedModuleSource, SourceKind, stable_module_id};

    #[test]
    fn module_syntax_projection_preserves_imported_diagnostic_spans() {
        let source = "let ok = 1\nlet bad = $\n";
        let module = ResolvedModuleSource {
            module_id: stable_module_id("memory:broken"),
            identity: "memory:broken".to_string(),
            path: "broken".to_string(),
            kind: SourceKind::Test,
            source: crate::common::source::SourceText::new(SourceId::new(902), source),
        };
        let errors = LspModuleSyntaxProjection
            .parse_module(&module)
            .err()
            .expect("invalid imported token must fail projection parsing");
        assert_eq!(errors.len(), 1, "{errors:?}");
        let error = &errors[0];
        assert_eq!(error.path, "broken");
        assert_eq!(
            error.message,
            "Unexpected character '$' at line 2, column 11"
        );
        assert_eq!(
            error.span,
            Some(crate::common::span::SourceSpan::new(
                SourceId::new(902),
                21,
                22,
            ))
        );
    }

    #[test]
    fn build_fills_tree_and_snapshot() {
        let tree = DocumentTree::build("let a = 1\nlet b = a + 2.5\na");
        assert!(tree.syntax_errors.is_empty(), "{:?}", tree.syntax_errors);
        assert!(!tree.snapshot.types.is_empty());
        // 快照按 HIR 表达式 span（0 基）索引：第二行（0 基 line 1）必须有结论。
        assert!(
            tree.snapshot
                .types
                .entries()
                .iter()
                .any(|entry| entry.line == 1),
            "第二行应有类型结论: {:?}",
            tree.snapshot
                .types
                .entries()
                .iter()
                .map(|entry| (entry.line, entry.column))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn rebuild_reflects_edits() {
        let first = DocumentTree::build("let a = 1\nlet b = 2\n");
        let second =
            DocumentTree::rebuild(&first, "let a = 1\nlet b = 2\n", "let ax = 1\nlet b = 2\n");
        let names: Vec<&str> = second
            .snapshot
            .types
            .bindings()
            .iter()
            .map(|b| b.name.as_str())
            .collect();
        assert!(names.contains(&"ax"));
        assert!(!names.contains(&"a"));
    }

    #[test]
    fn formatter_cst_reuses_unchanged_subtrees() {
        let old_text = "let x=--1\nlet keep=2\n";
        let new_text = "let x=--3\nlet keep=2\n";
        let first = DocumentTree::build(old_text);
        let before_rebuild = formatter_cst_build_count();
        let second = DocumentTree::rebuild(&first, old_text, new_text);

        assert_eq!(formatter_cst_build_count(), before_rebuild + 1);
        assert_eq!(second.formatter_cst.to_text(), new_text);
        assert_eq!(
            crate::syntax::format::format_cst(&second.formatter_cst),
            "let x = - -3\nlet keep = 2\n"
        );

        let first_keep = first
            .formatter_cst
            .children()
            .iter()
            .find_map(|child| match child {
                crate::syntax::green::GreenChild::Node(node) if node.to_text().contains("keep") => {
                    Some(node)
                }
                _ => None,
            })
            .expect("unchanged keep statement");
        let second_keep = second
            .formatter_cst
            .children()
            .iter()
            .find_map(|child| match child {
                crate::syntax::green::GreenChild::Node(node) if node.to_text().contains("keep") => {
                    Some(node)
                }
                _ => None,
            })
            .expect("unchanged keep statement");
        assert!(
            Arc::ptr_eq(first_keep, second_keep),
            "incremental v2 formatting update must reuse unchanged subtrees"
        );
    }

    #[test]
    fn malformed_jump_suffix_clears_hir_and_snapshot() {
        for source in [
            "let marker = 1\ncontinue value\n",
            "'outer: loop { break 'outer + 1 }\n",
        ] {
            let tree = DocumentTree::build(source);
            assert!(
                tree.hir.stmts.is_empty(),
                "invalid jump HIR must not survive in the LSP symbol tree: {source}"
            );
            assert!(
                tree.snapshot.types.is_empty(),
                "invalid jump HIR must not produce a typed LSP snapshot: {source}"
            );
            assert!(
                !tree.cst_diagnostics.is_empty()
                    || !tree.hir_diagnostics.is_empty()
                    || !tree.syntax_errors.is_empty(),
                "invalid jump source must remain visible to LSP diagnostics: {source}"
            );
            assert!(
                tree.syntax_errors
                    .iter()
                    .all(|message| !message.contains("LabelId")),
                "LSP diagnostics must not leak internal label identity: {:?}",
                tree.syntax_errors
            );
        }
    }

    #[test]
    fn from_cst_reuses_supplied_tree_identity() {
        let source_id = SourceId::new(109);
        let cst = Arc::new(crate::syntax::parse_green_with_source_id(
            source_id,
            "let y = 2",
        ));
        let tree = DocumentTree::from_cst(Arc::clone(&cst), "let x = 1");
        assert!(Arc::ptr_eq(&tree.cst, &cst));
        let crate::hir::HirStmtKind::Let { name, .. } = &tree.hir.stmts[0].kind else {
            panic!("fixture must lower to a let statement");
        };
        assert_eq!(name, "y");
        assert!(
            tree.hir
                .walk()
                .all(|node| node.span().source_span.source_id() == source_id)
        );
    }
}
