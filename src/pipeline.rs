//! 单一编译管线：CST -> HIR -> elaborate -> lower_typed -> ControlProgram。
//!
//! 生产入口（CLI、REPL、`mora test`/`bench`/`profile`、bundle 预编译）只允许走本模块；
//! 解析器、检查器、lowering 都是本模块的内部步骤，不再被单独调用。
//!
//! 段与 owner（与 docs/core-kernel-contract.md §2 对应）：
//! 1. 无损 CST 解析（`syntax::parse`，语法错误以 `ErrorNode` 表示 → 本模块转成诊断）；
//! 2. HIR 翻译（`hir::parse_hir`）；
//! 3. 类型精化（[`crate::typeck::elaborate::elaborate`]）；
//! 4. SSA 降低（[`crate::mir::control::lower::lower_typed`]）；
//! 5. 优化与校验（`optimize_program` + `verify_program`）；
//! 6. 按 [`ModuleGraph`] 的拓扑序编译 `import` 闭包，模块 `ControlProgram` 随
//!    [`CompiledProgram::modules`] 交出。
//!
//! 虚拟模块表（[`VirtualModules`]）、内嵌 std 模块与文件系统统一由编译期 source provider
//! 解析；图闭合后类型检查与 lowering 只消费图中的源码快照，不再重新发现模块。

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::common::diagnostic::Diagnostic;
use crate::common::ids::SourceId;
use crate::error::{MoraError, MoraResult};
use crate::hir::program::HirProgram;
use crate::hir::typed::TypedHirProgram;
use crate::hir::{NodeIdGen, parse_hir_from_cst};
use crate::mir::control::lower::{lower_typed, lower_typed_with_dyn_globals};
use crate::mir::control::{ControlProgram, OptLevel, optimize_program, verify_program};
use crate::syntax::green::GreenNode;
use crate::typeck::TypeError;
use crate::typeck::elaborate;
use crate::typeck::modules::VirtualModules;
use crate::typeck::modules::graph::{ModuleGraph, ModuleGraphError};
use crate::typeck::modules::source::{CompileTimeSourceProvider, root_module_id};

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

/// 管线失败分类。
///
/// CLI 需要区分「语法错误」「类型诊断」「其它错误」三种输出格式，因此管线在
/// 边界上保留分类；[`compile_source`] 把它压成统一的 [`MoraError`]。
#[derive(Debug)]
pub enum PipelineError {
    /// CST 语法错误或 HIR 翻译缺口（消息含源码位置）。
    Syntax(String),
    /// 类型检查诊断（已按源码顺序排列）。
    Typeck(Vec<TypeError>),
    /// I/O、lowering、SSA 校验等其它失败。
    Other(MoraError),
}

impl PipelineError {
    /// 转成统一错误：类型诊断按 `format_error` 逐条拼行。
    pub fn into_mora(self) -> MoraError {
        match self {
            PipelineError::Syntax(message) => MoraError::Parse(message),
            PipelineError::Typeck(errors) => MoraError::from_type_errors(&errors),
            PipelineError::Other(error) => error,
        }
    }
}

impl From<MoraError> for PipelineError {
    fn from(error: MoraError) -> Self {
        PipelineError::Other(error)
    }
}

impl std::fmt::Display for PipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PipelineError::Syntax(message) => write!(f, "parse error: {message}"),
            PipelineError::Typeck(errors) => {
                let text = errors
                    .iter()
                    .map(crate::typeck::format_error)
                    .collect::<Vec<_>>()
                    .join("\n");
                write!(f, "{text}")
            }
            PipelineError::Other(error) => write!(f, "{error}"),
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

/// 一条语法错误消息：与旧解析器同口径地带上原始 token 文本与 1 基行列。
///
/// 文本必须原样保留（含不可见字符如 U+FEFF）：调用方/用户靠它定位真实字符。
fn unexpected_token_message(text: &str) -> String {
    let mut shown: String = text.chars().take(20).collect();
    if text.chars().count() > 20 {
        shown.push_str("...");
    }
    format!("Unexpected character '{shown}'")
}

/// 字节偏移 -> 1 基行列（与旧解析器的诊断口径一致）。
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

/// 解析源码并返回顶层 import 路径（`mora build` 收集 import 闭包用；不做类型检查）。
pub fn import_paths(source: &str) -> Result<Vec<String>, PipelineError> {
    let hir = parse_source_to_hir(source)?;
    Ok(top_import_paths(&hir))
}

/// 入口 HIR 的顶层 import 路径（保持出现顺序）。
fn top_import_paths(hir: &HirProgram) -> Vec<String> {
    use crate::hir::HirStmtKind;
    hir.stmts
        .iter()
        .filter_map(|stmt| match &stmt.kind {
            HirStmtKind::Import(path) => Some(path.clone()),
            _ => None,
        })
        .collect()
}

/// Resolve the complete import closure before any typechecking or lowering.
fn resolve_module_graph(
    hir: &HirProgram,
    modules: Option<&VirtualModules>,
) -> Result<ModuleGraph, PipelineError> {
    let provider =
        CompileTimeSourceProvider::from_virtual_modules(modules).map_err(PipelineError::Typeck)?;
    ModuleGraph::resolve(&provider, root_module_id(), hir).map_err(graph_errors_to_pipeline)
}

fn graph_errors_to_pipeline(errors: Vec<ModuleGraphError>) -> PipelineError {
    let mut syntax = Vec::new();
    let mut types = Vec::new();
    for error in errors {
        match error {
            ModuleGraphError::Syntax(error) => syntax.push(error.render()),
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
        let typed = elaborate::elaborate_imported_with_graph(module_hir, graph, module_id)
            .map_err(|mut errors| {
                for error in &mut errors {
                    error.message = format!("in imported module '{path}': {}", error.message);
                }
                PipelineError::Typeck(errors)
            })?;
        let mut control = lower_typed(&typed, typed.results()).map_err(|error| {
            PipelineError::Other(error.with_prefix(&format!("in imported module '{path}': ")))
        })?;
        optimize_program(&mut control, opt);
        verify_program(&control).map_err(PipelineError::Other)?;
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
fn validate_graph_modules(graph: &mut ModuleGraph) -> Vec<TypeError> {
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
        if let Err(mut module_errors) =
            elaborate::elaborate_imported_with_graph(module_hir, graph, module_id)
        {
            for error in &mut module_errors {
                error.message = format!("in imported module '{path}': {}", error.message);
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
    let hir = parse_source_to_hir(source)?;
    let mut graph = resolve_module_graph(&hir, modules)?;
    let module_sink = compile_graph_modules(&mut graph, opt)?;
    let typed = elaborate::elaborate_with_graph(hir, &graph, graph.root())
        .map_err(PipelineError::Typeck)?;
    let mut control = lower_typed(&typed, typed.results()).map_err(PipelineError::Other)?;
    optimize_program(&mut control, opt);
    verify_program(&control).map_err(PipelineError::Other)?;
    Ok(CompiledProgram {
        typed_hir: typed,
        control,
        modules: module_sink,
    })
}

/// 锁死入口：编译源码为 [`CompiledProgram`]（失败压成 [`MoraError`]）。
pub fn compile_source(
    source: &str,
    modules: Option<&VirtualModules>,
    opt: OptLevel,
) -> MoraResult<CompiledProgram> {
    compile_source_with_diagnostics(source, modules, opt).map_err(PipelineError::into_mora)
}

/// 只做解析 + 类型检查（`mora --check` 使用），不做 SSA 降低与优化。
///
/// 返回表达式节点数作为规模指标（CLI 通过行打印）。
pub fn check_source(
    source: &str,
    modules: Option<&VirtualModules>,
) -> Result<(TypedHirProgram, usize), PipelineError> {
    let hir = parse_source_to_hir(source)?;
    let mut graph = resolve_module_graph(&hir, modules)?;
    let expressions = elaborate::expression_count(&hir);
    let mut errors = validate_graph_modules(&mut graph);
    match elaborate::elaborate_with_graph(hir, &graph, graph.root()) {
        Ok(typed) if errors.is_empty() => Ok((typed, expressions)),
        Ok(_) => Err(PipelineError::Typeck(errors)),
        Err(mut root_errors) => {
            errors.append(&mut root_errors);
            Err(PipelineError::Typeck(errors))
        }
    }
}

/// 编译 REPL 片段 / `eval` 源码：动态名按运行期环境解析，其余走正常管线。
///
/// 动态名先作为 `any` 绑定注入推断 env（因此片段里引用宿主绑定不会报未绑定），
/// 再以 [`lower_typed_with_dyn_globals`] 降低：这些名字在 VM 里走动态查找。
pub fn compile_eval_source(
    source: &str,
    dyn_names: &[String],
    opt: OptLevel,
) -> MoraResult<ControlProgram> {
    let hir = parse_source_to_hir(source).map_err(PipelineError::into_mora)?;
    let mut hir = crate::typeck::elaborate::expand_macros_for_typeck(hir)
        .map_err(PipelineError::Typeck)
        .map_err(PipelineError::into_mora)?;
    let mut imported = crate::typeck::modules::ImportedModuleSymbols::default();
    for name in dyn_names {
        imported
            .env_bindings
            .push((name.clone(), crate::common::types::Type::Any));
    }
    let mut output = crate::typeck::hir_hm::infer_module(&hir, &imported);
    if !output.errors.is_empty() {
        return Err(MoraError::from_type_errors(&output.errors));
    }
    crate::typeck::elaborate::populate_result_tables(&hir, &mut output);
    for diagnostic in output.diagnostics {
        hir.push_diagnostic(diagnostic);
    }
    let typed = TypedHirProgram::elaborate_with_imports(hir, output.results, Vec::new()).map_err(
        |missing| {
            MoraError::Other(format!(
                "eval: 内部错误：{} 个表达式节点缺少类型结论",
                missing.len()
            ))
        },
    )?;
    let mut control = lower_typed_with_dyn_globals(&typed, typed.results(), dyn_names)?;
    // 增量片段（REPL / eval）执行后，宿主会把每个全局槽复制回会话环境 ——
    // Perceus 因此不得把 `<main>` 私有全局的所有权移出槽位。
    control.preserve_globals_at_exit = true;
    optimize_program(&mut control, opt);
    verify_program(&control)?;
    Ok(control)
}

/// 编译 REPL 增量片段（语义同 [`compile_eval_source`]，命名表达调用场景）。
pub fn compile_repl_chunk(
    source: &str,
    dyn_names: &[String],
    opt: OptLevel,
) -> MoraResult<ControlProgram> {
    compile_eval_source(source, dyn_names, opt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::HirStmtKind;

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
