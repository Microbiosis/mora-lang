//! 测试用临时目录 / 临时文件 —— **本仓唯一的临时文件创建入口**。
//!
//! # 为什么要有这个模块
//!
//! 修复前，全仓有 **163 处**「在 `%TEMP%` 下建目录 / 写文件」的动作，散落在
//! **145 个文件**里，每个站点**各写各的**：
//!
//! | 维度 | 修复前的形态 | 数量 |
//! |---|---|---|
//! | 命名 | `mora_d198_{tag}` / `mora_audit_{pid}_{nanos}` / `d363_{n}_{slug}` / `mora_sandbox_{pid}` / `mora_schema_test_{name}` … | **5 种以上** |
//! | 回收 | `Drop` 守卫 / 开头清一次 / 结尾清一次 / **完全不清** | **4 种** |
//! | 根目录 | 全部 `%TEMP%` | 1 种（但没有主人） |
//!
//! 后果是 `%TEMP%` 里累积了 **9 205 个空目录**（最早 2026-08-15）——
//! 根因不是「某几处忘了删」，而是**机制本身是碎的**：每加一个测试就要
//! 重新发明一次命名与回收，而「忘了删」只是默认结局。
//!
//! ⇒ 本模块把三件事**收敛成一处**：
//!
//! 1. **根目录**：优先用**仓库内**的 `target/test-scratch/`（gitignore 覆盖、
//!    `cargo clean` 顺带清掉）；仓库不可写时（如 crate 作为依赖被测试）
//!    退回 `%TEMP%/mora_test_scratch/`。
//! 2. **命名**：一处决定，带 pid + 纳秒时间戳 ⇒ 并行测试**天然不撞名**
//!    （修复前 `mora_sandbox_{pid}` 这类**按 pid 命名**的目录会被同一
//!    进程内的多个并行测试共享）。
//! 3. **回收**：`Drop` 时 `remove_dir_all` **整个目录** ⇒ panic（unwind）
//!    路径也不漏。
//!
//! # 用法
//!
//! ```ignore
//! use mora::test_support::TempDir;
//!
//! #[test]
//! fn something() {
//!     let dir = TempDir::new("audit");           // 独占目录，结束即回收
//!     let p = dir.path().join("x.jsonl");
//!     std::fs::write(&p, "…").unwrap();
//!     // … 用 p …
//! } // ← dir 在这里被 Drop，整个目录（含子文件）被删掉
//! ```
//!
//! `TempDir` 实现了 `Deref<Target = Path>`，所以 `dir.join("a")`、
//! `&dir` 当 `&Path` 用都可以**一字不改**。
//!
//! # 纪律一：**持有路径的测试必须同时持有守卫**
//!
//! 守卫是**唯一**的回收者 —— 它一析构，目录连同里面的文件当场消失。
//! 于是：
//!
//! - ❌ helper 返回裸路径（守卫随 helper 返回而析构 ⇒ 文件在用之前就没了）；
//! - ❌ `let f = temp_dir().join("a.mora");`（守卫是语句内的临时值 ⇒ 立刻析构）；
//! - ❌ `let md = md.to_string_lossy();`（同名遮蔽把守卫覆盖掉）。
//!
//! ✅ helper 返回 `(TempDir, PathBuf)`，调用方 `let (_guard, path) = …`；
//! ✅ 需要单个**文件**时用 [`TempFile`]（它只建父目录，文件本身不建 ——
//! 「测一个不存在的文件」正好用它）。
//!
//! # 纪律二：命名是机制的事，调用方不必自己 slug
//!
//! `TempDir::new` 会对 tag 做**文件名安全**规整（见 [`sanitize_tag`]），
//! 所以调用方可以随便传 tag（含表达式、空格、标点）。
//!
//! # 纪律
//!
//! **不要在别处直接调 `std::env::temp_dir()`。**
//! `tests/test_tempdir_hygiene.rs` 会扫全仓 `src/` + `tests/`，发现
//! `src/test_support.rs` 之外的直接调用就判失败 —— 碎片化**不许重新长出来**。

#[cfg(test)]
mod codec_tests;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Drive a future on the shared scheduler for unit tests that exercise async runtime APIs.
pub fn drive_async<F: std::future::Future>(future: F) -> F::Output {
    crate::runtime::scheduler::TaskScheduler::shared().block_on(future)
}

/// Shared syntax projection for integration tests that exercise `ModuleGraph`.
pub struct TestModuleSyntaxProjection;

impl crate::typeck::modules::graph::ModuleSyntaxProjection for TestModuleSyntaxProjection {
    fn discover_imports(&self, source: &str) -> Vec<String> {
        crate::syntax::discover_module_imports(source)
    }

    fn parse_module(
        &self,
        module: &crate::typeck::modules::source::ResolvedModuleSource,
    ) -> Result<crate::hir::HirProgram, Vec<crate::typeck::modules::graph::ModuleParseError>> {
        let source = &module.source.text;
        let source_id = module.source.source_id;
        let precheck = crate::syntax::precheck_errors(source);
        if !precheck.is_empty() {
            return Err(precheck
                .into_iter()
                .map(|message| crate::typeck::modules::graph::ModuleParseError {
                    path: module.path.clone(),
                    span: test_span_from_position_message(source_id, &module.source, &message),
                    message,
                    diagnostic: None,
                })
                .collect());
        }

        let cst = std::sync::Arc::new(crate::syntax::parse_green_with_source_id(source_id, source));
        let diagnostics = cst.diagnostics();
        if !diagnostics.is_empty() {
            return Err(diagnostics
                .into_iter()
                .map(|diagnostic| {
                    let message = test_format_syntax_diagnostic(&module.source, &diagnostic);
                    crate::typeck::modules::graph::ModuleParseError {
                        path: module.path.clone(),
                        message,
                        span: Some(diagnostic.span),
                        diagnostic: Some(diagnostic),
                    }
                })
                .collect());
        }

        let mut ids = crate::hir::NodeIdGen::new();
        let program = crate::hir::parse_hir_from_cst(&cst, source, &mut ids).map_err(|errors| {
            errors
                .into_iter()
                .map(|error| {
                    let diagnostic = error.diagnostic().cloned();
                    let span = diagnostic
                        .as_ref()
                        .map(|diagnostic| diagnostic.span)
                        .or_else(|| {
                            error.span.map(|span| {
                                test_source_span_from_position(
                                    source_id,
                                    &module.source,
                                    span.line + 1,
                                    span.column + 1,
                                )
                            })
                        });
                    let message = match &diagnostic {
                        Some(diagnostic) => test_format_hir_diagnostic(&module.source, diagnostic),
                        None => error.to_string(),
                    };
                    crate::typeck::modules::graph::ModuleParseError {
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
                    let message = test_format_hir_diagnostic(&module.source, diagnostic);
                    crate::typeck::modules::graph::ModuleParseError {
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

fn test_format_syntax_diagnostic(
    source: &crate::common::source::SourceText,
    diagnostic: &crate::common::diagnostic::Diagnostic,
) -> String {
    let span = diagnostic.span;
    let message = match diagnostic.message.as_str() {
        "unexpected token in CST" | "invalid token" => {
            test_unexpected_token_message(&source.text[span.start()..span.end()])
        }
        message => message.to_string(),
    };
    format!("{message} at {}", test_graph_position(source, span.start()))
}

fn test_format_hir_diagnostic(
    source: &crate::common::source::SourceText,
    diagnostic: &crate::common::diagnostic::Diagnostic,
) -> String {
    format!(
        "{}: {}",
        diagnostic.code,
        test_format_syntax_diagnostic(source, diagnostic)
    )
}

fn test_unexpected_token_message(text: &str) -> String {
    let mut shown: String = text.chars().take(20).collect();
    if text.chars().count() > 20 {
        shown.push_str("...");
    }
    format!("Unexpected character '{shown}'")
}

fn test_graph_position(source: &crate::common::source::SourceText, offset: usize) -> String {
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

fn test_span_from_position_message(
    source_id: crate::common::ids::SourceId,
    source: &crate::common::source::SourceText,
    message: &str,
) -> Option<crate::common::span::SourceSpan> {
    let (_, position) = message.rsplit_once(" at line ")?;
    let (line, column) = position.split_once(", column ")?;
    Some(test_source_span_from_position(
        source_id,
        source,
        line.parse().ok()?,
        column.parse().ok()?,
    ))
}

fn test_source_span_from_position(
    source_id: crate::common::ids::SourceId,
    source: &crate::common::source::SourceText,
    line: usize,
    column: usize,
) -> crate::common::span::SourceSpan {
    let line_start = source
        .line_index
        .get(line.saturating_sub(1))
        .copied()
        .unwrap_or(0);
    let offset = (line_start + column.saturating_sub(1)).min(source.text.len());
    crate::common::span::SourceSpan::new(source_id, offset, offset)
}

/// Clear one neutral conclusion table for fail-closed lowering tests.
///
/// The production `TypeckResults` API remains read-only to consumers; this
/// explicit test-support hook is the only integration-test mutation entrypoint.
pub fn clear_lowering_conclusion(typed: &mut crate::hir::TypedHirProgram, table: &str) {
    typed.results_mut().clear_table_for_test(table);
}

/// Remove only numeric plans to prove lowering fails closed without re-deriving them.
pub fn clear_lowering_cast_plans(typed: &mut crate::hir::TypedHirProgram) {
    typed.results_mut().clear_cast_plans_for_test();
}

/// Replace one numeric plan for fail-closed consistency tests.
pub fn set_lowering_cast_plan(
    typed: &mut crate::hir::TypedHirProgram,
    node: crate::hir::NodeIdRef,
    plan: crate::common::CastPlan,
) {
    typed.results_mut().set_cast_plan_for_test(node, plan);
}

/// Attach a cast conclusion to an arbitrary expression for fail-closed lowering tests.
pub fn set_lowering_cast_conclusion(
    typed: &mut crate::hir::TypedHirProgram,
    node: crate::hir::NodeIdRef,
    source: crate::common::types::Type,
    target: crate::common::types::Type,
    kind: crate::common::results::CastKind,
    plan: Option<crate::common::CastPlan>,
) {
    let results = typed.results_mut();
    let source = results.arena_mut().intern(source);
    let target = results.arena_mut().intern(target);
    results.insert_cast_conclusion_for_test(
        node,
        crate::common::results::CastConclusion {
            source,
            target,
            kind,
            plan,
        },
    );
}

/// Replace one tensor metadata witness for fail-closed lowering tests.
pub fn set_lowering_tensor_witness(
    typed: &mut crate::hir::TypedHirProgram,
    node: crate::hir::NodeIdRef,
    dtype: crate::common::types::Type,
    shape: crate::common::types::ShapeType,
    device: crate::common::types::DeviceType,
) {
    let results = typed.results_mut();
    let dtype = results.arena_mut().intern(dtype);
    let shape = results.arena_mut().intern_shape(shape);
    let device = results.arena_mut().intern_device(device);
    let _ = results.insert_tensor_witness(
        node,
        crate::common::results::TensorWitness {
            dtype,
            shape,
            device,
        },
    );
}

/// Replace one typed tensor lowering plan for fail-closed lowering tests.
pub fn set_lowering_tensor_plan(
    typed: &mut crate::hir::TypedHirProgram,
    node: crate::hir::NodeIdRef,
    operation: crate::common::results::TensorLoweringOperation,
    result: crate::common::results::TensorWitness,
    operands: Option<(crate::common::types::Type, crate::common::types::Type)>,
) {
    let results = typed.results_mut();
    let operands = operands.map(|(left, right)| {
        (
            results.arena_mut().intern(left),
            results.arena_mut().intern(right),
        )
    });
    let _ = results.insert_tensor_lowering_plan(
        node,
        crate::common::results::TensorLoweringPlan {
            operation,
            result,
            operands,
        },
    );
}

/// Clear builtin signature evidence for one resolved method call.
pub fn clear_lowering_method_builtin_signature(
    typed: &mut crate::hir::TypedHirProgram,
    node: crate::hir::NodeIdRef,
) {
    typed
        .results_mut()
        .clear_method_builtin_signature_for_test(node);
}

/// Drop exactly one `method_effect_rows` declaration key.
///
/// Table-wide clearing removes the trait-default declaration row together with
/// its projections, so a probe that must isolate one declaration needs key-level
/// removal. Test-only; the production contract stays read-only.
pub fn clear_lowering_method_effect_row(
    typed: &mut crate::hir::TypedHirProgram,
    key: crate::common::results::MethodEffectKey,
) {
    typed.results_mut().clear_method_effect_row_for_test(&key);
}

/// Lenient elaboration for stage-isolated lowering tests.
///
/// Production [`crate::typeck::elaborate::elaborate`] rejects any diagnostic. The
/// conformance matrix keeps its transitional elaborate assertion (type-coverage
/// only, diagnostics not asserted) and still needs a `TypedHirProgram` so the
/// lower stage can run the real `lower_typed`. Missing expression types are
/// filled with `Type::Error` and elaboration-owned tables are populated by their
/// single owner — the same bridge `pipeline::lenient_lower` uses.
///
/// Test-only: the production pipeline never lowers a program with diagnostics.
pub fn elaborate_lenient(
    program: crate::hir::HirProgram,
) -> crate::error::MoraResult<crate::hir::TypedHirProgram> {
    let program = crate::r#macro::expand_macros(program, &mut crate::hir::NodeIdGen::new())
        .map_err(|diagnostics| {
            let errors = diagnostics
                .into_iter()
                .map(crate::common::type_error::TypeError::from_diagnostic)
                .collect::<Vec<_>>();
            crate::error::MoraError::from_type_errors(&errors)
        })?;
    let mut output = crate::typeck::core::check_program_with_modules(&program, None);
    for (id, _span) in crate::hir::typed::expression_nodes(&program) {
        if output.results.expr_type(id).is_none() {
            let _ = output
                .results
                .insert_expr_type(id, crate::common::types::Type::Error);
        }
    }
    crate::typeck::elaborate::populate_result_tables(&program, &mut output);
    crate::hir::TypedHirProgram::elaborate_with_imports(
        program,
        output.results,
        output.imported_infos,
    )
    .map_err(|missing| {
        crate::error::MoraError::Other(format!(
            "测试宽松降低：{} 个表达式节点仍缺类型结论",
            missing.len()
        ))
    })
}

/// 同一进程内的**单调计数**。
///
/// 纳秒时间戳已经足够唯一，但两台机器的时钟可能相同、且 `SystemTime` 在
/// Windows 上的分辨率有限 —— 再叠一个进程内计数，杜绝同毫秒内的碰撞。
static SEQ: AtomicU64 = AtomicU64::new(0);

/// 临时目录的**根** —— 本仓所有测试临时产物的唯一落点。
///
/// 优先级：
/// 1. 若运行期显式设置 `CARGO_TARGET_DIR`，落到 `$CARGO_TARGET_DIR/test-scratch/`
///    （相对路径按 `CARGO_MANIFEST_DIR` 解析），避免产物写回原仓库 `target/`；
/// 2. 否则落在仓库内 `target/test-scratch/`（`target/` 已被 gitignore，`cargo clean`
///    顺带清理，也不会污染系统 `%TEMP%`）；
/// 3. 仓库不可写时（crate 作为**依赖**被别处测试时 `CARGO_MANIFEST_DIR`
///    指向只读的 registry 缓存）退回 `%TEMP%/mora_test_scratch/`。
fn target_dir_from_env(cargo_target_dir: Option<&std::ffi::OsStr>, manifest_dir: &Path) -> PathBuf {
    if let Some(raw) = cargo_target_dir.filter(|v| !v.is_empty()) {
        let base = PathBuf::from(raw);
        let dir = if base.is_absolute() {
            base
        } else {
            manifest_dir.join(base)
        };
        return dir.join("test-scratch");
    }
    manifest_dir.join("target").join("test-scratch")
}

fn scratch_root() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let env_target = std::env::var_os("CARGO_TARGET_DIR");
    let primary = target_dir_from_env(env_target.as_deref(), manifest_dir);
    if std::fs::create_dir_all(&primary).is_ok() {
        return primary;
    }
    if env_target.as_deref().is_some_and(|v| !v.is_empty()) {
        let fallback = manifest_dir.join("target").join("test-scratch");
        if std::fs::create_dir_all(&fallback).is_ok() {
            return fallback;
        }
    }
    std::env::temp_dir().join("mora_test_scratch")
}

/// 把 tag 规整成**文件名安全**的片段。
///
/// ## 为什么机制要管这件事
///
/// D475 之前，每个测试站点都得自己把 tag 规整好才能拼进路径 —— 于是全仓
/// 长出了一批各写各的 `slug()` 辅助函数（41 处复制品），而**漏掉一处**就是
/// 一个 `Os { code: 123, InvalidFilename }`（Windows 路径非法字符）。
///
/// ⇒ 命名既然是**机制**的事，规整也必须是机制的事：调用方随便传什么 tag，
/// 机制保证拼出来的路径**合法**。
///
/// 保留 `[A-Za-z0-9_-]`，其余（`:` `*` `?` `"` `<` `>` `|`、空白、路径分隔符
/// 等）一律替换为 `_`；并截断到 48 字符（留出后缀空间，也避免超长路径）。
fn sanitize_tag(tag: &str) -> String {
    let mut out = String::with_capacity(tag.len().min(48));
    for ch in tag.chars() {
        if out.len() >= 48 {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}

/// 造一个**独占**的临时目录名。
fn unique_name(tag: &str) -> String {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}_{pid}_{nanos}_{seq}", sanitize_tag(tag))
}

/// 一个**独占**的临时目录，生命周期结束时**整树回收**。
///
/// 回收发生在 [`Drop`] —— Rust 的析构在 unwind（测试 panic）时同样执行，
/// 故**异常路径也不漏**。
///
/// [`Drop`]: std::ops::Drop
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// 建一个独占的临时目录。
    ///
    /// `tag` 只用于**人读**（在 `%TEMP%` / `target/test-scratch/` 里一眼看出
    /// 是哪个测试留下的），不参与唯一性。
    pub fn new(tag: &str) -> Self {
        let path = scratch_root().join(unique_name(tag));
        std::fs::create_dir_all(&path).expect("建测试临时目录");
        Self { path }
    }

    /// 目录路径。
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 目录下的某个文件路径（**不创建**该文件）。
    pub fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl std::ops::Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

/// `AsRef<Path>` —— `Command::current_dir(&dir)` 这类**泛型边界**不会走
/// deref 强制转换，必须显式实现。
impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

/// `AsRef<OsStr>` —— `Path::new(&dir)` / `PathBuf::from(&dir)` 需要它。
impl AsRef<std::ffi::OsStr> for TempDir {
    fn as_ref(&self) -> &std::ffi::OsStr {
        self.path.as_os_str()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // 整树删除：测试常在目录里散落多个文件，只删目录会漏文件。
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// 一个**独占**的临时文件，生命周期结束时回收。
///
/// 与 [`TempDir`] 同源：同一条根目录、同一套命名、同一套回收策略。
pub struct TempFile {
    path: PathBuf,
}

impl TempFile {
    /// 在临时根目录下造一个**独占**的临时文件路径（文件本身**不**创建）。
    pub fn new(tag: &str, name: &str) -> Self {
        let path = scratch_root().join(unique_name(tag)).join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("建测试临时目录");
        }
        Self { path }
    }

    /// 文件路径。
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl std::ops::Deref for TempFile {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

/// `AsRef<Path>` —— `fs::remove_file(&file)` 这类**泛型边界**不会走 deref
/// 强制转换，必须显式实现。
impl AsRef<Path> for TempFile {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

/// `AsRef<OsStr>` —— `Path::new(&file)` / `PathBuf::from(&file)` 需要它。
impl AsRef<std::ffi::OsStr> for TempFile {
    fn as_ref(&self) -> &std::ffi::OsStr {
        self.path.as_os_str()
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::remove_dir_all(parent);
        }
    }
}

// ======================================================================
// 单一管线测试辅助（替代已删除的 witness API）
// ======================================================================

/// 测试侧对**单一编译管线**的薄封装。
///
/// 本模块让测试通过生产用的同一条管线（`pipeline::compile_source_with_diagnostics`）
/// 表达「解析 + 类型检查 + lowering」。
///
/// 行为约定：
/// - 解析 + 降低入口只做语法与结构，**不**做类型检查；这里类型错误也会返回
///   `Ok((占位 ControlProgram, 诊断))`，让「先编译、再单独看诊断」的测试写法保持成立；
/// - 类型检查诊断由 [`pipeline::errors_of`] 投影（诊断在第一次 `compile` 时已算好，
///   不重复推断）。
pub mod pipeline {
    use crate::common::type_error::TypeError;
    use crate::error::{MoraError, MoraResult};
    use crate::mir::control::{
        BasicBlock, BlockId, ControlFunction, ControlProgram, ControlTerminator, FnId,
        FunctionKind, KillMask, OptLevel, SymbolTable,
    };

    /// 契约一致的空程序：入口函数存在，且是一个直接 `return nil` 的合法 CFG。
    ///
    /// 只在「编译失败但测试只关心诊断」的路径使用，不会被真正执行。入口必须可
    /// 解析（`verify_program` 通过），否则「`Ok` 就意味着可验证的程序」这条
    /// 测试管线契约会被破坏（proptest 会拿到 entry 越界的占位程序）。
    fn placeholder_control() -> ControlProgram {
        let main_id = FnId(0);
        let entry_block = BlockId(0);
        let main = ControlFunction {
            id: main_id,
            name: None,
            kind: FunctionKind::Main,
            params: Vec::new(),
            param_has_default: Vec::new(),
            param_borrows: Vec::new(),
            upvalues: Vec::new(),
            shared_locals: Vec::new(),
            n_locals: 0,
            n_regs: 0,
            blocks: vec![BasicBlock {
                id: entry_block,
                params: Vec::new(),
                insts: Vec::new(),
                inst_kill_masks: Vec::new(),
                term_kill_mask: KillMask::Empty,
                terminator: ControlTerminator::Return(None),
            }],
            entry: entry_block,
            handler_k_slot: None,
            handler_arg_slots: Vec::new(),
        };
        ControlProgram {
            symbols: SymbolTable::new(),
            functions: vec![main],
            entry: main_id,
            globals: Vec::new(),
        }
    }

    /// 单一管线编译：成功给 (ControlProgram, 空诊断)；有类型诊断时给
    /// (尽力降低出的 ControlProgram, 诊断)。
    ///
    /// 语义约定：解析 + 降低不跑类型检查，因此「先编译、后单独看诊断（或直接执行）」
    /// 的测试写法必须仍能拿到可执行的程序。这里在类型检查失败后再做一次**宽松降低**
    /// （错误节点按 Type::Error 占位），
    /// 让执行路径与负例诊断路径互不干扰。
    ///
    /// 语法错误与 lowering 失败仍返回 Err（语法上不可编译的程序不应被当成
    /// 「有类型错误」）。
    pub fn compile_with_opt(
        src: &str,
        opt: Option<OptLevel>,
    ) -> MoraResult<(ControlProgram, Vec<TypeError>)> {
        let opt = opt.unwrap_or_default();
        match crate::pipeline::compile_source_with_diagnostics(src, None, opt) {
            Ok(program) => Ok((program.control, Vec::new())),
            Err(crate::pipeline::PipelineError::Typeck(errors)) => {
                let control = lenient_lower(src, opt).unwrap_or_else(|_| placeholder_control());
                Ok((control, errors))
            }
            Err(crate::pipeline::PipelineError::Syntax(message)) => Err(MoraError::Parse(message)),
            Err(crate::pipeline::PipelineError::Lowering(error)) => Err(match error {
                crate::pipeline::LoweringError::Parse(message) => MoraError::Parse(message),
                crate::pipeline::LoweringError::Runtime(message) => MoraError::Runtime(message),
                crate::pipeline::LoweringError::Other(message) => MoraError::Other(message),
            }),
            Err(crate::pipeline::PipelineError::Verify(error)) => {
                Err(MoraError::Verify(error.message().to_string()))
            }
        }
    }

    /// 宽松降低：推断照常跑，缺少结论的表达式节点按 Type::Error 占位后降低。
    ///
    /// 只用于测试：生产管线不允许「带诊断继续降低」。
    fn lenient_lower(src: &str, opt: OptLevel) -> MoraResult<ControlProgram> {
        let mut ids = crate::hir::NodeIdGen::new();
        let hir = crate::hir::parse_hir(src, &mut ids).map_err(|lower_errors| {
            MoraError::Parse(
                lower_errors
                    .into_iter()
                    .map(|error| error.to_string())
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        })?;
        let typed = super::elaborate_lenient(hir)?;
        let mut control = crate::mir::control::lower::lower_typed(&typed, typed.results())
            .map_err(|error| match error {
                crate::mir::control::error::LoweringError::Parse(message) => {
                    MoraError::Parse(message)
                }
                crate::mir::control::error::LoweringError::Runtime(message) => {
                    MoraError::Runtime(message)
                }
                crate::mir::control::error::LoweringError::Other(message) => {
                    MoraError::Other(message)
                }
            })?;
        crate::mir::control::optimize_program(&mut control, opt);
        crate::mir::control::verify_program(&control)
            .map_err(|error| MoraError::Verify(error.message().to_string()))?;
        Ok(control)
    }

    fn pipeline_error_to_mora(error: crate::pipeline::PipelineError) -> MoraError {
        match error {
            crate::pipeline::PipelineError::Syntax(message) => MoraError::Parse(message),
            crate::pipeline::PipelineError::Typeck(errors) => MoraError::from_type_errors(&errors),
            crate::pipeline::PipelineError::Lowering(error) => match error {
                crate::pipeline::LoweringError::Parse(message) => MoraError::Parse(message),
                crate::pipeline::LoweringError::Runtime(message) => MoraError::Runtime(message),
                crate::pipeline::LoweringError::Other(message) => MoraError::Other(message),
            },
            crate::pipeline::PipelineError::Verify(error) => {
                MoraError::Verify(error.message().to_string())
            }
        }
    }

    /// Test runtime for executing precompiled ControlProgram values.
    pub fn runtime() -> crate::runtime::CoreRuntime {
        crate::runtime::CoreRuntime::default()
    }

    /// Compile an entry point together with every imported module required at runtime.
    ///
    /// Runtime execution never resolves source text. Tests that execute imports must attach the
    /// returned module table to [`Self::runtime`] with `CoreRuntime::with_precompiled_modules`.
    pub fn compile_bundle_with_opt(
        src: &str,
        opt: Option<OptLevel>,
    ) -> MoraResult<(
        ControlProgram,
        std::collections::HashMap<String, std::sync::Arc<ControlProgram>>,
    )> {
        compile_bundle_with_modules(src, None, opt)
    }

    /// Compile an entry point and its import closure from an explicit module source table.
    ///
    /// This is the shared test path for fixtures that register virtual modules. The returned
    /// module map must still be attached to the runtime before execution; compilation never
    /// installs a runtime source compiler.
    pub fn compile_bundle_with_modules(
        src: &str,
        modules: Option<&crate::typeck::modules::VirtualModules>,
        opt: Option<OptLevel>,
    ) -> MoraResult<(
        ControlProgram,
        std::collections::HashMap<String, std::sync::Arc<ControlProgram>>,
    )> {
        let compiled = crate::pipeline::compile_source(src, modules, opt.unwrap_or_default())
            .map_err(pipeline_error_to_mora)?;
        Ok(compiled.into_runtime_parts())
    }

    /// Compile an entry point and its import closure at the default optimization level.
    pub fn compile_bundle(
        src: &str,
    ) -> MoraResult<(
        ControlProgram,
        std::collections::HashMap<String, std::sync::Arc<ControlProgram>>,
    )> {
        compile_bundle_with_opt(src, None)
    }

    /// 默认优化等级（`OptLevel::default()`）的单一管线编译。
    pub fn compile(src: &str) -> MoraResult<(ControlProgram, Vec<TypeError>)> {
        compile_with_opt(src, None)
    }

    /// 用于指定优化等级：与 `mora::pipeline::compile_source(src, opt)` 同形状。
    pub fn compile_and_opt(
        src: &str,
        opt: Option<OptLevel>,
    ) -> MoraResult<(ControlProgram, Vec<TypeError>)> {
        compile_with_opt(src, opt)
    }

    /// 只要控制流程序（无类型错误时才有意义）。
    pub fn compile_control(src: &str) -> MoraResult<ControlProgram> {
        compile(src).map(|(control, _)| control)
    }

    /// 编译并返回诊断。
    pub fn type_errors(src: &str) -> MoraResult<Vec<TypeError>> {
        compile(src).map(|(_, errors)| errors)
    }

    /// 解析入口返回诊断列表（不重复推断）。
    pub fn parse_errors(src: &str) -> MoraResult<Vec<TypeError>> {
        type_errors(src)
    }

    /// 已算好的诊断列表。
    pub fn errors_of(errors: &[TypeError]) -> Vec<TypeError> {
        errors.to_vec()
    }

    /// 把源码解析成 HIR（测试侧只需语法/翻译成功，不做类型检查）。
    fn parse(src: &str) -> MoraResult<crate::hir::HirProgram> {
        let mut ids = crate::hir::NodeIdGen::new();
        crate::hir::parse_hir(src, &mut ids).map_err(|errors| {
            MoraError::Parse(
                errors
                    .into_iter()
                    .map(|error| error.to_string())
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        })
    }

    /// 顶层 let / fn 绑定名 → 推断类型（`elaborate_for_lsp` 的投影）。
    pub fn binding_types(src: &str) -> MoraResult<Vec<(String, crate::common::types::Type)>> {
        let hir = parse(src)?;
        let snapshot = crate::typeck::elaborate::elaborate_for_lsp(&hir, None);
        Ok(snapshot
            .bindings()
            .iter()
            .map(|binding| (binding.name.clone(), binding.ty.clone()))
            .collect())
    }

    /// 命名函数 / task 的推断效果行（HM 环境里函数箭头上的 row）。
    pub fn fn_effect_rows(
        src: &str,
    ) -> MoraResult<std::collections::HashMap<String, crate::common::types::EffectRow>> {
        let hir = parse(src)?;
        let output = crate::typeck::core::check_program_with_modules(&hir, None);
        Ok(output
            .fn_effect_rows
            .iter()
            .map(|(sym, row_id)| {
                (
                    output.results.resolve_symbol(*sym).to_string(),
                    output.results.resolve_effect_row(*row_id).clone(),
                )
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::target_dir_from_env;
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    #[test]
    fn target_dir_defaults_to_repo_target_when_unset_or_empty() {
        let manifest = Path::new("repo");
        assert_eq!(
            target_dir_from_env(None, manifest),
            PathBuf::from("repo").join("target").join("test-scratch")
        );
        assert_eq!(
            target_dir_from_env(Some(OsStr::new("")), manifest),
            PathBuf::from("repo").join("target").join("test-scratch")
        );
    }

    #[test]
    fn target_dir_joins_relative_path_to_manifest_dir() {
        let manifest = Path::new("repo");
        assert_eq!(
            target_dir_from_env(Some(OsStr::new("custom-target")), manifest),
            PathBuf::from("repo")
                .join("custom-target")
                .join("test-scratch")
        );
    }

    #[test]
    fn target_dir_preserves_absolute_path() {
        let manifest = Path::new("repo");
        #[cfg(windows)]
        let abs = Path::new(r"E:\cargo-target\mora-lang");
        #[cfg(not(windows))]
        let abs = Path::new("/var/tmp/cargo-target/mora-lang");

        assert_eq!(
            target_dir_from_env(Some(abs.as_os_str()), manifest),
            abs.join("test-scratch")
        );
    }
}
