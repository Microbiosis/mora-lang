//! 单一 v2 生产管线：source provider → ModuleGraph → CST → HIR → macros →
//! typeck → typed results → lowering → v8 → runtime。
//!
//! CLI、`mora test`/`bench`/`profile` 与 bundle 预编译只允许走本模块；不存在
//! 兼容分支、第二套解析器、fallback interpreter 或运行期源码编译。
//!
//! 段与 owner（与 docs/core-kernel-contract.md §2 对应）：
//! 1. 编译期 source provider 与 [`ModuleGraph`] 闭合全部 `mod`/`use` 依赖；
//! 2. 无损 v2 CST 解析（语法错误以 `ErrorNode` 表示 → 本模块转成诊断）；
//! 3. HIR 翻译与编译期卫生宏展开；
//! 4. 类型精化并生产 [`crate::common::results::TypeckResults`]；
//! 5. 结论驱动 SSA 降低（[`crate::mir::control::lower::lower_typed`]）；
//! 6. 优化与校验（`optimize_program` + `verify_program`）；
//! 7. 按 [`ModuleGraph`] 的拓扑序编译导入闭包，模块 `ControlProgram` 随
//!    [`CompiledProgram::modules`] 交出，由 runtime 直接执行。
//!
//! 虚拟模块表（[`VirtualModules`]）、内嵌 std 模块与文件系统统一由编译期 source provider
//! 解析；图闭合后类型检查与 lowering 只消费图中的源码快照，不再重新发现模块。

pub mod migrate;

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::common::diagnostic::Diagnostic;
use crate::common::ids::SourceId;
use crate::common::source::SourceText;
use crate::common::span::SourceSpan;
use crate::common::type_error::{TypeError, format_error};
use crate::hir::clone::{CloneCtx, clone_stmt};
use crate::hir::program::HirProgram;
use crate::hir::scope::MacroScopeTable;
use crate::hir::typed::TypedHirProgram;
use crate::hir::{NodeIdGen, parse_hir_from_cst};
use crate::r#macro::{
    expand_macros_with_imports, expand_prepared_program, prepare_macros_with_imports,
};
pub use crate::mir::control::codec::CompiledPackage;
use crate::mir::control::codec::{
    decode_package as decode_package_inner, encode_package as encode_package_inner,
    is_bytecode_bytes as is_bytecode_bytes_inner,
};
pub use crate::mir::control::error::{CodecError, LoweringError, VerifyError};
use crate::mir::control::lower::lower_typed;
pub use crate::mir::control::{ControlProgram, FnId, OptLevel};
use crate::mir::control::{optimize_program, verify_program};
use crate::syntax::green::GreenNode;
use crate::typeck::elaborate;
pub use crate::typeck::lint::any_density::{AnyDensityConfig, AnyLintError};
use crate::typeck::modules::ModuleParseError;
pub use crate::typeck::modules::VirtualModules;
use crate::typeck::modules::graph::{ModuleGraph, ModuleGraphError, ModuleSyntaxProjection};
use crate::typeck::modules::source::{
    CompileTimeSourceProvider, ResolvedModuleSource, root_module_id,
};

/// Discover top-level module imports through the production syntax projection.
pub(crate) fn discover_module_imports(source: &str) -> Vec<String> {
    crate::syntax::discover_module_imports(source)
}

/// Format source through the same CST formatter used by the LSP.
pub(crate) fn format_source(source: &str) -> String {
    crate::syntax::format::format_document(source)
}

/// Encode a verified package through the pipeline facade.
pub(crate) fn encode_package(package: &CompiledPackage) -> Result<Vec<u8>, CodecError> {
    encode_package_inner(package)
}

/// Decode and verify a package through the pipeline facade.
pub(crate) fn decode_package(data: &[u8]) -> Result<CompiledPackage, CodecError> {
    decode_package_inner(data)
}

/// Return whether bytes carry the production bytecode magic.
pub(crate) fn is_bytecode_bytes(bytes: &[u8]) -> bool {
    is_bytecode_bytes_inner(bytes)
}

/// 一个被编译的导入模块。
///
/// 目前只携带 `ControlProgram`：`mora build` 的 `MORABC02` 包与运行时 `import` 只需要
/// 可执行的模块程序。后续如需模块级类型侧表，在这里加字段而不是另开一条模块通道。
#[derive(Debug, Clone)]
pub struct CompiledModule {
    pub control: ControlProgram,
}

/// 一次编译的完整产物：入口程序的类型/控制流 + 全部递归导入模块的控制流。
#[derive(Debug)]
pub struct CompiledProgram {
    pub typed_hir: TypedHirProgram,
    pub control: ControlProgram,
    pub modules: Vec<(String, CompiledModule)>,
}

impl CompiledProgram {
    /// 导入路径 -> 模块程序（bundle 编码与运行时预编译注入用；按路径排序）。
    pub fn module_map(&self) -> BTreeMap<String, ControlProgram> {
        self.modules
            .iter()
            .map(|(path, module)| (path.clone(), module.control.clone()))
            .collect()
    }

    /// 运行时预编译模块表（`CoreRuntime::with_precompiled_modules` 的入参形状）。
    pub fn precompiled_modules(&self) -> std::collections::HashMap<String, Arc<ControlProgram>> {
        self.modules
            .iter()
            .map(|(path, module)| (path.clone(), Arc::new(module.control.clone())))
            .collect()
    }

    /// 拆成运行时需要的两部分：入口程序与预编译模块表（所有权转移，不克隆）。
    pub fn into_runtime_parts(
        self,
    ) -> (
        ControlProgram,
        std::collections::HashMap<String, Arc<ControlProgram>>,
    ) {
        let modules = self
            .modules
            .into_iter()
            .map(|(path, module)| (path, Arc::new(module.control)))
            .collect();
        (self.control, modules)
    }
}

/// Per-compilation options routed through the pipeline facade.
#[derive(Debug, Clone, Default)]
pub struct CompileOptions {
    /// SSA optimization level for lowering/optimization.
    pub opt: OptLevel,
    /// Per-module explicit `any` density policy (L3002 warnings).
    pub any_density: AnyDensityConfig,
    /// Module path used when applying `module_limits`; defaults to `<root>`.
    pub module_path: Option<String>,
}

/// 管线失败分类。
///
/// 管线只聚合中立领域错误；CLI composition root 负责投影为进程输出与退出码。
#[derive(Debug)]
pub enum PipelineError {
    /// CST 语法错误或 HIR 翻译缺口（消息含源码位置）。
    Syntax(String),
    /// 类型检查诊断（已按源码顺序排列）。
    Typeck(Vec<TypeError>),
    /// HIR 到 Control SSA 降低失败。
    Lowering(LoweringError),
    /// Control SSA 结构校验失败。
    Verify(VerifyError),
}

impl std::fmt::Display for PipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PipelineError::Syntax(message) => write!(f, "parse error: {message}"),
            PipelineError::Typeck(errors) => {
                let text = errors
                    .iter()
                    .map(format_error)
                    .collect::<Vec<_>>()
                    .join("\n");
                write!(f, "{text}")
            }
            PipelineError::Lowering(error) => write!(f, "{error}"),
            PipelineError::Verify(error) => write!(f, "{error}"),
        }
    }
}

/// 扫描 CST 里的 `ErrorNode`，返回带位置的语法错误消息。
///
/// CST 解析器永不失败：无法识别的 token 落入 `ErrorNode` 并前进，保证源码完整可达。
/// 管线在翻译 HIR 之前先把这个错误面显式报出来，避免「容错解析成功 = 程序合法」。
fn collect_syntax_errors(source: &str, root: &GreenNode) -> Vec<String> {
    root.diagnostics()
        .into_iter()
        .map(|diagnostic| format_syntax_diagnostic(source, diagnostic))
        .collect()
}

fn format_hir_diagnostic(source: &str, diagnostic: &Diagnostic) -> String {
    format!(
        "{}: {}",
        diagnostic.code,
        format_syntax_diagnostic(source, diagnostic.clone())
    )
}

fn format_hir_lower_error(source: &str, error: &crate::hir::HirLowerError) -> String {
    match error.diagnostic() {
        Some(diagnostic) => format_hir_diagnostic(source, diagnostic),
        None => error.to_string(),
    }
}

fn format_syntax_diagnostic(source: &str, diagnostic: Diagnostic) -> String {
    let span = diagnostic.span;
    let message = match diagnostic.message.as_str() {
        "unexpected token in CST" | "invalid token" => {
            unexpected_token_message(&source[span.start()..span.end()])
        }
        message => message.to_string(),
    };
    format!("{message} at {}", offset_position(source, span.start()))
}

/// 一条语法错误消息：带上原始 token 文本与 1 基行列。
///
/// 文本必须原样保留（含不可见字符如 U+FEFF）：调用方/用户靠它定位真实字符。
fn unexpected_token_message(text: &str) -> String {
    let mut shown: String = text.chars().take(20).collect();
    if text.chars().count() > 20 {
        shown.push_str("...");
    }
    format!("Unexpected character '{shown}'")
}

/// 字节偏移 -> 1 基行列。
fn offset_position(source: &str, offset: usize) -> String {
    let bound = offset.min(source.len());
    let mut line = 1usize;
    let mut column = 1usize;
    for ch in source[..bound].chars() {
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    format!("line {line}, column {column}")
}

/// 纯语法层错误（词法诊断 + 规模超限 + CST `ErrorNode` + HIR 翻译缺口）：
/// 不做类型检查、不降低。
///
/// 给「这段字节是不是一个语法完整的 Mora 程序」这类判定用（例如 `mora vendor`
/// 的残留清理），避免把语义错误误当成语法错误。
pub fn syntax_errors(source: &str) -> Vec<String> {
    // 词法诊断与深嵌套 / 超长语句闸必须发生在递归下降之前（见 syntax::precheck）。
    let mut errors = crate::syntax::precheck_errors(source);
    if !errors.is_empty() {
        return errors;
    }
    let source_id = SourceId::fresh();
    let cst = Arc::new(crate::syntax::parse_green_with_source_id(source_id, source));
    errors.extend(collect_syntax_errors(source, &cst));
    if !errors.is_empty() {
        return errors;
    }
    let mut ids = NodeIdGen::new();
    match parse_hir_from_cst(&cst, source, &mut ids) {
        Err(hir_errors) => {
            errors.extend(
                hir_errors
                    .into_iter()
                    .map(|error| format_hir_lower_error(source, &error)),
            );
        }
        Ok(hir) => {
            errors.extend(
                hir.diagnostics()
                    .iter()
                    .map(|diagnostic| format_hir_diagnostic(source, diagnostic)),
            );
        }
    }
    errors
}

/// 解析源码为 HIR（语法错误 / 翻译缺口都归为 [`PipelineError::Syntax`]）。
fn parse_source_to_hir(source: &str) -> Result<HirProgram, PipelineError> {
    // 与 syntax_errors 同一前置闸：深嵌套不会进入递归下降，词法错误保留精确原因。
    let precheck = crate::syntax::precheck_errors(source);
    if !precheck.is_empty() {
        return Err(PipelineError::Syntax(precheck.join("; ")));
    }
    let source_id = SourceId::fresh();
    let cst = Arc::new(crate::syntax::parse_green_with_source_id(source_id, source));
    parse_source_to_hir_with_cst(cst, source)
}

fn parse_source_to_hir_with_cst(
    cst: Arc<GreenNode>,
    source: &str,
) -> Result<HirProgram, PipelineError> {
    let syntax_errors = collect_syntax_errors(source, &cst);
    if !syntax_errors.is_empty() {
        return Err(PipelineError::Syntax(syntax_errors.join("; ")));
    }
    let mut ids = NodeIdGen::new();
    let hir = parse_hir_from_cst(&cst, source, &mut ids).map_err(|hir_errors| {
        PipelineError::Syntax(
            hir_errors
                .into_iter()
                .map(|error| format_hir_lower_error(source, &error))
                .collect::<Vec<_>>()
                .join("; "),
        )
    })?;
    if !hir.diagnostics().is_empty() {
        return Err(PipelineError::Syntax(
            hir.diagnostics()
                .iter()
                .map(|diagnostic| format_hir_diagnostic(source, diagnostic))
                .collect::<Vec<_>>()
                .join("; "),
        ));
    }
    Ok(hir)
}

struct PipelineModuleSyntaxProjection;

impl ModuleSyntaxProjection for PipelineModuleSyntaxProjection {
    fn discover_imports(&self, source: &str) -> Vec<String> {
        crate::syntax::discover_module_imports(source)
    }

    fn parse_module(
        &self,
        module: &ResolvedModuleSource,
    ) -> Result<HirProgram, Vec<ModuleParseError>> {
        let source = &module.source.text;
        let source_id = module.source.source_id;
        let precheck = crate::syntax::precheck_errors(source);
        if !precheck.is_empty() {
            return Err(precheck
                .into_iter()
                .map(|message| ModuleParseError {
                    path: module.path.clone(),
                    span: module_span_from_position_message(source_id, &module.source, &message),
                    message,
                    diagnostic: None,
                })
                .collect());
        }

        let cst = Arc::new(crate::syntax::parse_green_with_source_id(source_id, source));
        let diagnostics = cst.diagnostics();
        if !diagnostics.is_empty() {
            return Err(diagnostics
                .into_iter()
                .map(|diagnostic| {
                    let span = Some(diagnostic.span);
                    let message = format_syntax_diagnostic(source, diagnostic.clone());
                    ModuleParseError {
                        path: module.path.clone(),
                        message,
                        span,
                        diagnostic: Some(diagnostic),
                    }
                })
                .collect());
        }

        let mut ids = NodeIdGen::new();
        let program = parse_hir_from_cst(&cst, source, &mut ids).map_err(|errors| {
            errors
                .into_iter()
                .map(|error| {
                    let diagnostic = error.diagnostic().cloned();
                    let span = diagnostic
                        .as_ref()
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
                    let message = match &diagnostic {
                        Some(diagnostic) => format_hir_diagnostic(source, diagnostic),
                        None => error.to_string(),
                    };
                    ModuleParseError {
                        path: module.path.clone(),
                        message,
                        span,
                        diagnostic,
                    }
                })
                .collect::<Vec<_>>()
        })?;
        if !program.diagnostics().is_empty() {
            return Err(program
                .diagnostics()
                .iter()
                .map(|diagnostic| {
                    let message = format_hir_diagnostic(source, diagnostic);
                    ModuleParseError {
                        path: module.path.clone(),
                        message,
                        span: Some(diagnostic.span),
                        diagnostic: Some(diagnostic.clone()),
                    }
                })
                .collect());
        }
        Ok(program)
    }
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

/// Resolve the complete import closure before root CST/HIR construction.
fn resolve_module_graph(
    source: &str,
    modules: Option<&VirtualModules>,
) -> Result<ModuleGraph, PipelineError> {
    let provider =
        CompileTimeSourceProvider::from_virtual_modules(modules).map_err(PipelineError::Typeck)?;
    ModuleGraph::resolve(
        &provider,
        &PipelineModuleSyntaxProjection,
        root_module_id(),
        source,
    )
    .map_err(graph_errors_to_pipeline)
}

/// Prepare every imported module's macro environment in topological order.
///
/// The graph only stores neutral HIR template data and symbol projections; the
/// pipeline owns all expansion algorithm calls and diagnostic ordering.
pub fn prepare_module_graph(graph: &mut ModuleGraph) -> Result<(), Vec<TypeError>> {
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
        let prepared = prepare_macros_with_imports(
            program,
            &imported_template_refs,
            &imported_bindings,
            Some(module),
        )
        .map_err(|diagnostics| {
            diagnostics
                .into_iter()
                .map(|diagnostic| {
                    let mut error = TypeError::from_diagnostic(diagnostic);
                    error.prefix_message(&format!("in imported module '{path}': "));
                    error
                })
                .collect::<Vec<_>>()
        })?;
        let exported_templates = prepared
            .local_templates
            .iter()
            .filter(|(_, template)| template.exported)
            .map(|(name, template)| (name.clone(), template.clone()))
            .collect();
        let visible_templates = prepared.templates.clone();
        let projection = clone_program_for_projection(&prepared.program);
        let expanded =
            expand_prepared_program(projection, &mut NodeIdGen::new(), &visible_templates)
                .map_err(|diagnostics| {
                    diagnostics
                        .into_iter()
                        .map(|diagnostic| {
                            let mut error = TypeError::from_diagnostic(diagnostic);
                            error.prefix_message(&format!("in imported module '{path}': "));
                            error
                        })
                        .collect::<Vec<_>>()
                })?;
        graph.install_prepared_module(
            module,
            prepared.program,
            exported_templates,
            visible_templates,
            expanded,
        );
    }
    graph.refresh_root_symbols();
    Ok(())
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

fn expand_imported_module(
    graph: &ModuleGraph,
    module: crate::common::ids::ModuleId,
    program: HirProgram,
) -> Result<HirProgram, Vec<TypeError>> {
    let path = graph
        .module(module)
        .map(|info| info.path.clone())
        .expect("imported module must exist");
    let templates = graph
        .prepared_macro_templates(module)
        .expect("prepared imported module must retain macro templates");
    expand_prepared_program(program, &mut NodeIdGen::new(), templates).map_err(|diagnostics| {
        diagnostics
            .into_iter()
            .map(|diagnostic| {
                let mut error = TypeError::from_diagnostic(diagnostic);
                error.prefix_message(&format!("in imported module '{path}': "));
                error
            })
            .collect()
    })
}

fn expand_root_module(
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

fn graph_errors_to_pipeline(errors: Vec<ModuleGraphError>) -> PipelineError {
    let mut syntax = Vec::new();
    let mut types = Vec::new();
    for error in errors {
        match error {
            ModuleGraphError::Parse(error) => syntax.push(error.render()),
            ModuleGraphError::Type(error) => types.push(error),
        }
    }
    if syntax.is_empty() {
        PipelineError::Typeck(types)
    } else {
        PipelineError::Syntax(syntax.join("; "))
    }
}

/// Compile every graph module once, in dependency-first topological order.
fn compile_graph_modules(
    graph: &mut ModuleGraph,
    opt: OptLevel,
    density: &AnyDensityConfig,
) -> Result<Vec<(String, CompiledModule)>, PipelineError> {
    let mut out = Vec::new();
    let order = graph.topological_order().to_vec();
    for module_id in order {
        if module_id == graph.root() {
            continue;
        }
        let Some(info) = graph.module(module_id) else {
            continue;
        };
        let path = info.path.clone();
        let mut aliases = graph.aliases(module_id);
        if aliases.is_empty() {
            aliases.push(path.clone());
        }
        let module_hir = graph
            .take_program(module_id)
            .expect("resolved non-root module must retain its HIR");
        let module_hir =
            expand_imported_module(graph, module_id, module_hir).map_err(PipelineError::Typeck)?;
        let typed = elaborate::elaborate_with_graph_and_density_config(
            module_hir, graph, module_id, &path, density,
        )
        .map_err(|mut errors| {
            for error in &mut errors {
                error.prefix_message(&format!("in imported module '{path}': "));
            }
            PipelineError::Typeck(errors)
        })?;
        let mut control = lower_typed(&typed, typed.results()).map_err(|error| {
            PipelineError::Lowering(error.with_prefix(&format!("in imported module '{path}': ")))
        })?;
        optimize_program(&mut control, opt);
        verify_program(&control).map_err(PipelineError::Verify)?;
        for alias in aliases {
            out.push((
                alias,
                CompiledModule {
                    control: control.clone(),
                },
            ));
        }
    }
    Ok(out)
}

/// Typecheck every imported module against the graph-owned symbol tables.
fn validate_graph_modules(graph: &mut ModuleGraph, density: &AnyDensityConfig) -> Vec<TypeError> {
    let mut errors = Vec::new();
    for module_id in graph.topological_order().to_vec() {
        if module_id == graph.root() {
            continue;
        }
        let path = graph
            .module(module_id)
            .map(|info| info.path.clone())
            .expect("topological order must contain only resolved modules");
        let module_hir = graph
            .take_program(module_id)
            .expect("resolved non-root module must retain its HIR");
        let module_hir = match expand_imported_module(graph, module_id, module_hir) {
            Ok(program) => program,
            Err(module_errors) => {
                errors.extend(module_errors);
                continue;
            }
        };
        if let Err(mut module_errors) = elaborate::elaborate_with_graph_and_density_config(
            module_hir, graph, module_id, &path, density,
        ) {
            for error in &mut module_errors {
                error.prefix_message(&format!("in imported module '{path}': "));
            }
            errors.extend(module_errors);
        }
    }
    errors
}

/// 编译入口源码与其全部递归导入模块（带诊断分类的版本，CLI 使用）。
pub fn compile_source_with_diagnostics(
    source: &str,
    modules: Option<&VirtualModules>,
    opt: OptLevel,
) -> Result<CompiledProgram, PipelineError> {
    let options = CompileOptions {
        opt,
        any_density: AnyDensityConfig::default(),
        module_path: None,
    };
    compile_source_with_options(source, modules, &options)
}

/// Compile with explicit pipeline options (optimization, L3002 density policy, module path).
pub fn compile_source_with_options(
    source: &str,
    modules: Option<&VirtualModules>,
    options: &CompileOptions,
) -> Result<CompiledProgram, PipelineError> {
    let mut graph = resolve_module_graph(source, modules)?;
    prepare_module_graph(&mut graph).map_err(PipelineError::Typeck)?;
    let hir = parse_source_to_hir(source)?;
    graph
        .bind_root_program(&hir)
        .map_err(graph_errors_to_pipeline)?;
    let module_sink = compile_graph_modules(&mut graph, options.opt, &options.any_density)?;
    let hir = expand_root_module(&graph, hir).map_err(PipelineError::Typeck)?;
    let module_path = options.module_path.as_deref().unwrap_or("<root>");
    let typed = elaborate::elaborate_with_graph_and_density_config(
        hir,
        &graph,
        graph.root(),
        module_path,
        &options.any_density,
    )
    .map_err(PipelineError::Typeck)?;
    let mut control = lower_typed(&typed, typed.results()).map_err(PipelineError::Lowering)?;
    optimize_program(&mut control, options.opt);
    verify_program(&control).map_err(PipelineError::Verify)?;
    Ok(CompiledProgram {
        typed_hir: typed,
        control,
        modules: module_sink,
    })
}

/// 锁死入口：编译源码为 [`CompiledProgram`]，失败保留中立 [`PipelineError`] 分类。
pub fn compile_source(
    source: &str,
    modules: Option<&VirtualModules>,
    opt: OptLevel,
) -> Result<CompiledProgram, PipelineError> {
    compile_source_with_diagnostics(source, modules, opt)
}

/// 只做解析 + 类型检查（`mora --check` 使用），不做 SSA 降低与优化。
///
/// 返回表达式节点数作为规模指标（CLI 通过行打印）。
pub fn check_source(
    source: &str,
    modules: Option<&VirtualModules>,
) -> Result<(TypedHirProgram, usize), PipelineError> {
    let options = CompileOptions {
        opt: OptLevel::None,
        any_density: AnyDensityConfig::default(),
        module_path: None,
    };
    check_source_with_options(source, modules, &options)
}

/// Check source with explicit pipeline options (L3002 density policy and module path).
pub fn check_source_with_options(
    source: &str,
    modules: Option<&VirtualModules>,
    options: &CompileOptions,
) -> Result<(TypedHirProgram, usize), PipelineError> {
    let mut graph = resolve_module_graph(source, modules)?;
    prepare_module_graph(&mut graph).map_err(PipelineError::Typeck)?;
    let hir = parse_source_to_hir(source)?;
    graph
        .bind_root_program(&hir)
        .map_err(graph_errors_to_pipeline)?;
    let expressions = elaborate::expression_count(&hir);
    let mut errors = validate_graph_modules(&mut graph, &options.any_density);
    let hir = match expand_root_module(&graph, hir) {
        Ok(program) => program,
        Err(mut root_errors) => {
            errors.append(&mut root_errors);
            return Err(PipelineError::Typeck(errors));
        }
    };
    let module_path = options.module_path.as_deref().unwrap_or("<root>");
    match elaborate::elaborate_with_graph_and_density_config(
        hir,
        &graph,
        graph.root(),
        module_path,
        &options.any_density,
    ) {
        Ok(typed) if errors.is_empty() => Ok((typed, expressions)),
        Ok(_) => Err(PipelineError::Typeck(errors)),
        Err(mut root_errors) => {
            errors.append(&mut root_errors);
            Err(PipelineError::Typeck(errors))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::HirStmtKind;
    use crate::typeck::modules::source::{ResolvedModuleSource, SourceKind, stable_module_id};

    #[test]
    fn module_syntax_projection_preserves_imported_diagnostic_spans() {
        let source = "let ok = 1\nlet bad = $\n";
        let module = ResolvedModuleSource {
            module_id: stable_module_id("memory:broken"),
            identity: "memory:broken".to_string(),
            path: "broken".to_string(),
            kind: SourceKind::Test,
            source: crate::common::source::SourceText::new(SourceId::new(901), source),
        };
        let errors = PipelineModuleSyntaxProjection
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
                SourceId::new(901),
                21,
                22,
            ))
        );
    }

    #[test]
    fn pipeline_hir_lowering_reuses_supplied_cst() {
        let source_id = SourceId::new(107);
        let cst = Arc::new(crate::syntax::parse_green_with_source_id(
            source_id,
            "let y = 2",
        ));
        let hir = parse_source_to_hir_with_cst(Arc::clone(&cst), "let x = 1")
            .expect("the supplied CST must lower without reparsing");
        let HirStmtKind::Let { name, .. } = &hir.stmts[0].kind else {
            panic!("fixture must lower to a let statement");
        };
        assert_eq!(name, "y");
        assert!(
            hir.walk()
                .all(|node| node.span().source_span.source_id() == source_id)
        );
    }
}
