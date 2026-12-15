//! 核心内核架构守卫。
//!
//! 本文件是 docs/core-kernel-contract.md 的可执行化身：只读源码文本，不依赖任何
//! 外部 crate，也不改动 src/。所有断言均为常驻结构约束：
//! - 依赖白名单：未列边、未知层、生产 test_support 边与逻辑环必须为 0；
//! - 旧栈符号与路径：出现数必须为 0，路径必须不存在；
//! - 单一事实源：数据模型 / 求解器 / 形状代数只允许位于指定 home；
//! - 单文件预算：核心组每文件有效行 <= 2000；runtime 内部值层只降不增；
//! - 前端 v2：中立 TypeckResults、编译期卫生宏单轨、预编译运行期、v7 与旧栈删除。
//!
//! 值层形状计算（runtime/compute_dag.rs）属 runtime 独立职责，不在 shape-algebra
//! 规则的 scope 内；归属证据见 docs/core-kernel-contract.md §5.3 与
//! docs/decisions/runtime-value-shape.md（已决策：两套表示、两个入口、不共享）。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// MORABC02 wire version; checked against the codec's public constant below.
const BYTECODE_VERSION: u16 = 8;

/// 契约文档路径（相对仓库根）。
const CONTRACT_DOC: &str = "docs/core-kernel-contract.md";

/// 旧栈符号必须完全退出源码树。
const LEGACY_SYMBOLS: &[&str] = &[
    "ParserV3",
    "MirWitness",
    "check_program_witnesses",
    "hir_check",
    "hir_hm",
];

/// 旧栈路径台账：所有条目必须保持不存在。
const LEGACY_STACK_PATHS: &[&str] = &[
    "src/lexer.rs",
    "src/parser.rs",
    "src/parser_v3",
    "src/formatter.rs",
    "src/runtime/macros.rs",
    "src/value.rs",
    "src/value",
    "src/flow.rs",
    "src/flow",
    "src/cli/repl.rs",
    "src/mir/witness.rs",
    "src/mir/control/lower.rs",
    "src/typeck/check_mir.rs",
    "src/typeck/hm",
    "src/typeck/hir_hm",
    "src/typeck/dispatch.rs",
    "src/lsp/providers/parsed_doc_v3.rs",
];

/// 已删除的旧栈单项（严格断言不存在；不参与上面的待删台账）。
const DELETED_LEGACY_SINGLE_FILES: &[&str] = &["src/typeck/hir_check.rs"];

/// 旧迁移期对照门禁测试：所有条目必须保持不存在。
const MIGRATION_GATE_TESTS: &[&str] = &[
    "tests/hir_hm_differential.rs",
    "tests/hir_structure_differential.rs",
    "tests/b5_coverage_census.rs",
    "tests/hir_check.rs",
    "tests/parser_v3_coverage.rs",
    "tests/nine_layer_full_census.rs",
    "tests/differential_false_negative.rs",
    "tests/typeck_coverage_boundary.rs",
    "tests/compile_differential.rs",
];

/// 单文件有效行预算（src/syntax、src/hir、src/typeck、src/mir）。
const FILE_BUDGET_LINES: usize = 2000;

/// runtime 与 value 的逐文件有效行基线（只降不增）。文件被删除视为达标。
const RUNTIME_BASELINE: &[(&str, usize)] = &[
    ("src/runtime/autograd.rs", 2135),
    ("src/runtime/autograd_higher_order.rs", 1568),
    ("src/runtime/builtins/bytes.rs", 994),
    ("src/runtime/builtins/exec.rs", 708),
    ("src/runtime/builtins/file.rs", 419),
    // P6-5：编译期校验后的 `einsum` 运行期求值器（+222 行）。
    ("src/runtime/builtins/impls.rs", 1028),
    ("src/runtime/builtins/linalg.rs", 388),
    ("src/runtime/builtins/math.rs", 356),
    ("src/runtime/builtins/method.rs", 724),
    ("src/runtime/builtins/mod.rs", 85),
    ("src/runtime/builtins/numeric.rs", 108),
    ("src/runtime/builtins/registry.rs", 166),
    ("src/runtime/builtins/stats.rs", 378),
    ("src/runtime/builtins/traits.rs", 292),
    ("src/runtime/compute_dag.rs", 5750),
    ("src/runtime/compute_dag/autodiff.rs", 1228),
    ("src/runtime/compute_dag/checkpoint.rs", 327),
    ("src/runtime/compute_dag/flash_bwd.rs", 305),
    // P6-4：trait `out` 泛型实参重载表（+4 行）。
    ("src/runtime/core.rs", 404),
    ("src/runtime/distributed.rs", 1644),
    ("src/runtime/effect_data.rs", 142),
    ("src/runtime/fbip.rs", 131),
    ("src/runtime/fs.rs", 413),
    ("src/runtime/gpu/cuda.rs", 4131),
    ("src/runtime/gpu/kernel_compiler.rs", 4061),
    ("src/runtime/gpu/metal.rs", 2836),
    ("src/runtime/gpu/mod.rs", 254),
    ("src/runtime/gpu/vulkan.rs", 3151),
    ("src/runtime/gpu/vulkan_spirv.rs", 3344),
    // epoll 后端：+9 行来自 `struct epoll_event` 的架构相关布局声明（x86_64 走
    // packed、其它架构走 repr(C)）与编译期 ABI 尺寸断言——该 ABI 修正不能省。
    // E-1 原生 IO 驱动的四处增长都来自缺陷修复，不能省：
    // epoll / kqueue / wsapoll 三个后端补上「轮询失败退避重试」（原先 `n <= 0`
    // 直接空转，会变成热自旋且一个事件都不再派发）；mod.rs 把每方向单个 waker
    // 改成等待者队列并给 `ReadyFuture` 补 `Drop`（修同一 fd 上多等待者互相顶掉
    // waker 导致的丢唤醒）。
    ("src/runtime/io_driver/epoll.rs", 173),
    ("src/runtime/io_driver/kqueue.rs", 150),
    ("src/runtime/io_driver/mod.rs", 370),
    ("src/runtime/io_driver/wsapoll.rs", 131),
    ("src/runtime/kv_cache.rs", 1368),
    ("src/runtime/memory_pool.rs", 352),
    // +3 effective lines register the runtime-internal value/value_ops modules
    // after the top-level value/flow fold; no unrelated runtime growth is hidden.
    ("src/runtime/mod.rs", 46),
    ("src/runtime/native_jit.rs", 2442),
    ("src/runtime/profiler.rs", 314),
    ("src/runtime/random.rs", 317),
    // reactor.rs +12：注册项字段前移（Rust 按声明顺序 drop → 先注销、后关句柄）
    // 与 `tcp_stream.close()` 主动注销，避免已关闭的 socket 留在内核等待集里。
    ("src/runtime/reactor.rs", 688),
    ("src/runtime/scheduler.rs", 2305),
    ("src/runtime/simd_kernels.rs", 1186),
    ("src/runtime/tls/mod.rs", 658),
    ("src/runtime/tls/openssl.rs", 1115),
    ("src/runtime/tls/pem.rs", 263),
    ("src/runtime/tls/schannel.rs", 1683),
    // Foundation #4: `DynTensor::pack` 零拷贝关联函数分发（+37 行）。
    // P6-4：按 trait 输入泛型实参选择重载的 `out` impl 分派（+116 行）。
    ("src/runtime/vm/builtins.rs", 5578),
    ("src/runtime/vm/continuation.rs", 852),
    ("src/runtime/vm/engine.rs", 3982),
    ("src/runtime/vm/loans.rs", 187),
    ("src/runtime/vm/mod.rs", 205),
    ("src/runtime/vm/value_ops.rs", 251),
    ("src/runtime/vm/value_ops/pattern.rs", 256),
    ("src/runtime/value/bytes.rs", 292),
    // `ControlConst::to_value` moved here from MIR as a runtime adapter.
    ("src/runtime/value/const_materialize.rs", 29),
    ("src/runtime/value/dict.rs", 135),
    ("src/runtime/value/display.rs", 306),
    // JSON Value adapter moved physically from flow/json.rs without semantic growth.
    ("src/runtime/value/json.rs", 483),
    ("src/runtime/value/list.rs", 623),
    ("src/runtime/value/mod.rs", 1462),
    ("src/runtime/value/struct_fields.rs", 125),
    // Foundation #4: `Tensor::{zeros_like, ones_like, full_like}` 与零拷贝 `Tensor.into_dyn()`（+65 行）。
    // P6-3C：`Tensor.split` / `Tensor.chunk` 运行时切分（+64 行）。
    ("src/runtime/value/tensor.rs", 4577),
    ("src/runtime/value/tensor/normalization.rs", 532),
    ("src/runtime/value/tensor/ops.rs", 473),
    ("src/runtime/value_ops/list_ops.rs", 155),
    ("src/runtime/value_ops/mod.rs", 816),
    ("src/runtime/value_ops/numeric.rs", 253),
];

/// 数据模型的单一 home。
const DATA_MODEL_HOME: &str = "src/common/";

/// 数据模型类型：各必须恰有 1 处定义（pub enum / pub struct 定义行）。
const DATA_MODEL_TYPES: &[&str] = &[
    "pub enum Type {",
    "pub enum ShapeType {",
    "pub enum DeviceType {",
    "pub enum EffectRow {",
    "pub struct TypeHint(",
];

/// HM 求解器单一化目标：定义不得留在旧 hm/ 目录。
const SOLVER_FUNCTIONS: &[&str] = &["fn unify(", "fn generalize(", "fn dims_equiv("];
const SOLVER_LEGACY_PREFIX: &str = "src/typeck/hm/";

/// Tensor 形状代数的唯一 home。
const SHAPE_ALGEBRA_HOME: &str = "src/typeck/tensor_rules/";
/// 形状代数标记：出现位置只能落在 SHAPE_ALGEBRA_HOME。
const SHAPE_ALGEBRA_MARKERS: &[&str] = &["broadcast_tensor_shapes", "contract_dim", "matmul_shape"];

/// 值层形状函数（执行期具体维度）：定义唯一 home。
///
/// 与类型层的 DimExpr 符号代数不同源（见 docs/decisions/runtime-value-shape.md）：
/// 这些函数只把 `&[usize]` 合成新的 `Vec<usize>`，不产出类型约束。
const VALUE_SHAPE_FUNCTIONS: &[&str] = &[
    "fn broadcast_shapes_dag(",
    "fn matmul_shape_dag(",
    "fn sum_axis_shape_dag(",
];
const VALUE_SHAPE_HOME: &str = "src/runtime/compute_dag.rs";

/// 类型层形状代数入口：定义只能落在 SHAPE_ALGEBRA_HOME。
const TYPE_SHAPE_FUNCTIONS: &[&str] = &[
    "fn broadcast_shapes(",
    "fn contract_dim(",
    "fn matmul_ranked(",
];

/// Compile-time hygienic macro coverage evidence. The guard prevents replacing
/// the real HIR expansion contract with source-only probes or deleting coverage.
const MACRO_COMPILE_TIME_EVIDENCE: &[(&str, &str)] = &[
    (
        "tests/macro_hygiene.rs",
        "fn macro_expansion_is_hygienic_and_preserves_call_site_backtrace",
    ),
    (
        "tests/macro_hygiene.rs",
        "fn parameter_substitution_and_fresh_node_id_allocation_are_deterministic",
    ),
    (
        "tests/macro_hygiene.rs",
        "fn caller_and_macro_binders_are_hygienic_in_both_directions",
    ),
    (
        "tests/macro_hygiene.rs",
        "fn nested_macro_expansion_propagates_scope_and_parent_frames",
    ),
    (
        "tests/macro_hygiene.rs",
        "fn definition_site_and_call_site_spans_form_a_nested_backtrace",
    ),
    (
        "tests/macro_hygiene.rs",
        "fn recursion_limit_failure_has_structured_diagnostics",
    ),
    (
        "tests/macro_hygiene.rs",
        "fn unknown_macro_arity_and_type_errors_fail_at_compile_time",
    ),
    (
        "tests/macro_hygiene.rs",
        "fn runtime_macro_symbols_remain_absent_from_compiled_programs",
    ),
    ("tests/e2e.rs", "fn e2e_macro_define_and_expand_runs"),
    ("tests/e2e.rs", "fn e2e_macro_advanced_runs"),
];
const MACRO_FIXTURES: &[&str] = &[
    "tests/fixtures/e2e/macro_def.mora",
    "tests/fixtures/e2e/macro_advanced.mora",
];

// ======================================================================
// 锁死签名与 API 计划表（文档-代码一致性）
// ======================================================================

/// 锁死签名：文档必须逐字包含这些行（单行规范化形式，便于文本断言）。
const LOCKED_SIGNATURES: &[&str] = &[
    "pub type VirtualModules = HashMap<String, String>;",
    "pub fn parse_hir(source: &str, ids: &mut NodeIdGen) -> Result<HirProgram, Vec<HirLowerError>>;",
    "pub struct HirLowerError { pub span: Option<Span>, pub message: String, diagnostic: Option<Diagnostic> }",
    "impl HirLowerError { pub fn new(span: Option<Span>, message: impl Into<String>) -> Self; pub fn diagnostic(&self) -> Option<&Diagnostic>; pub fn external_position(&self) -> Option<(usize, usize)>; }",
    "impl fmt::Display for HirLowerError",
    "impl std::error::Error for HirLowerError",
    "pub fn elaborate(hir: HirProgram, modules: Option<&VirtualModules>) -> Result<TypedHirProgram, Vec<TypeError>>;",
    "pub fn elaborate_for_lsp(hir: &HirProgram, modules: Option<&VirtualModules>) -> AnalysisSnapshot;",
    "pub fn lower_typed(typed: &TypedHirProgram, results: &TypeckResults) -> Result<ControlProgram, LoweringError>;",
    "pub struct CompiledProgram { pub typed_hir: TypedHirProgram, pub control: ControlProgram, pub modules: Vec<(String, CompiledModule)> }",
    "pub fn compile_source(source: &str, modules: Option<&VirtualModules>, opt: OptLevel) -> Result<CompiledProgram, PipelineError>;",
    "pub fn check_source(source: &str, modules: Option<&VirtualModules>) -> Result<(TypedHirProgram, usize), PipelineError>;",
    "pub fn verify_program(prog: &ControlProgram) -> Result<(), VerifyError>;",
    "pub(crate) fn encode_package(pkg: &CompiledPackage) -> Result<Vec<u8>, CodecError>;",
    "pub(crate) fn decode_package(data: &[u8]) -> Result<CompiledPackage, CodecError>;",
];

const HIR_LOWER_ERROR_FIELDS: &[(&str, &str)] = &[
    ("pub", "span: Option<Span>"),
    ("pub", "message: String"),
    ("private", "diagnostic: Option<Diagnostic>"),
];

const HIR_LOWER_ERROR_PUBLIC_METHODS: &[&str] = &[
    "pub fn new(span: Option<Span>, message: impl Into<String>) -> Self",
    "pub fn diagnostic(&self) -> Option<&Diagnostic>",
    "pub fn external_position(&self) -> Option<(usize, usize)>",
];

const HIR_LOWER_ERROR_TRAIT_IMPLS: &[&str] = &[
    "impl fmt::Display for HirLowerError",
    "impl std::error::Error for HirLowerError",
];

struct LockedApi {
    name: &'static str,
    target_file: &'static str,
    /// 代码存在性探针：能在 src/ 文本里找到即视为已实现。
    code_probe: &'static str,
}

const LOCKED_APIS: &[LockedApi] = &[
    LockedApi {
        name: "VirtualModules",
        target_file: "src/typeck/modules/mod.rs",
        code_probe: "pub type VirtualModules",
    },
    LockedApi {
        name: "parse_hir",
        target_file: "src/hir/lower/mod.rs",
        code_probe: "pub fn parse_hir(",
    },
    LockedApi {
        name: "HirLowerError",
        target_file: "src/hir/error.rs",
        code_probe: "pub struct HirLowerError",
    },
    LockedApi {
        name: "elaborate",
        target_file: "src/typeck/elaborate.rs",
        code_probe: "pub fn elaborate(",
    },
    LockedApi {
        name: "elaborate_for_lsp",
        target_file: "src/typeck/elaborate.rs",
        code_probe: "pub fn elaborate_for_lsp(",
    },
    LockedApi {
        name: "lower_typed",
        target_file: "src/mir/control/lower/mod.rs",
        code_probe: "pub fn lower_typed(",
    },
    LockedApi {
        name: "CompiledProgram",
        target_file: "src/pipeline.rs",
        code_probe: "pub struct CompiledProgram",
    },
    LockedApi {
        name: "compile_source",
        target_file: "src/pipeline.rs",
        code_probe: "pub fn compile_source(",
    },
    LockedApi {
        name: "check_source",
        target_file: "src/pipeline.rs",
        code_probe: "pub fn check_source(",
    },
];

/// 契约文档必须具备的章节标题（防文档被裁剪后守卫失去依据）。
const REQUIRED_DOC_SECTIONS: &[&str] = &[
    "## 1. 契约地位与不变量",
    "## 2. 唯一执行管线（7 段 + owner）",
    "## 3. 锁死签名",
    "## 4. 依赖方向 DAG",
    "## 5. 单一事实源所有权表",
    "## 6. 10 范式矩阵",
    "## 7. 规模预算",
    "## 8. 旧栈与动态代码删除清单",
    "## 9. 验证命令",
    "## 10. 性能与门禁基线",
    "## 11. 常驻结构判据",
];

/// 删除清单章节的标题（守卫从该标题起抽取到下一个二级标题）。
const DELETE_LIST_HEADING: &str = "## 8. 旧栈与动态代码删除清单";

// ======================================================================
// 通用读取工具
// ======================================================================

/// 去掉行注释后的代码文本（// 及其后内容丢弃；/// 与 //! 同样被截断）。
fn code_before_comment(line: &str) -> &str {
    match line.find("//") {
        Some(index) => &line[..index],
        None => line,
    }
}

struct SourceFile {
    rel: String,
    text: String,
}

impl SourceFile {
    /// 有效行数：非纯空白行（与主线程口径一致，去空行）。
    fn effective_lines(&self) -> usize {
        self.text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count()
    }

    /// 出现「包含 needle 的代码行」的条数：先去掉行注释再匹配。
    ///
    /// 只保留 // 之前的内容（覆盖 //、///、//! 三种注释）；字符串字面量不做特殊处理
    /// （当前语料没有在字符串里写旧栈符号的代码）。注释里的解释性提及不算依赖/计数。
    fn count_lines_with(&self, needle: &str) -> usize {
        self.text
            .lines()
            .filter(|line| code_before_comment(line).contains(needle))
            .count()
    }
}

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn repo_path(rel: &str) -> PathBuf {
    let mut path = manifest_dir();
    for segment in rel.split('/') {
        path.push(segment);
    }
    path
}

fn read_text(rel: &str) -> String {
    let path = repo_path(rel);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("读取 {rel} 失败（{}）: {error}", path.display()))
}

/// 递归收集目录下的 .rs 文件，路径统一为相对仓库根的 src/... 形式。
fn collect_rust_files(dir: &Path, out: &mut Vec<SourceFile>) {
    let entries = std::fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("读取目录 {} 失败: {error}", dir.display()));
    let root = manifest_dir();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let rel = path
                .strip_prefix(&root)
                .unwrap_or_else(|_| panic!("路径不在仓库根下: {}", path.display()))
                .to_string_lossy()
                .replace('\\', "/");
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("读取 {} 失败: {error}", path.display()));
            out.push(SourceFile { rel, text });
        }
    }
}

fn src_files() -> Vec<SourceFile> {
    let mut files = Vec::new();
    collect_rust_files(&manifest_dir().join("src"), &mut files);
    files.sort_by(|left, right| left.rel.cmp(&right.rel));
    files
}

// ======================================================================
// 规则一：完整逻辑层白名单（未列边、未知层、逻辑环与生产 test_support 均为 0）
// ======================================================================

/// Complete logical-layer adjacency from the Accepted frontend rewrite ADR.
/// Self-edges are explicit so the table remains a total whitelist rather than an
/// implicit exception; every production edge is enforced by the active guard.
const DEPENDENCY_ALLOWLIST: &[(&str, &[&str])] = &[
    (
        "app",
        &["app", "common", "error", "lsp", "pipeline", "runtime"],
    ),
    ("common", &["common"]),
    ("error", &["error", "common"]),
    ("syntax", &["syntax", "common"]),
    ("hir", &["hir", "syntax", "common"]),
    ("macro", &["macro", "hir", "common"]),
    ("typeck", &["typeck", "hir", "common"]),
    ("mir", &["mir", "common"]),
    ("mir/lower", &["mir/lower", "hir", "common", "mir"]),
    (
        "lsp",
        &["lsp", "syntax", "hir", "typeck", "macro", "common"],
    ),
    (
        "pipeline",
        &[
            "pipeline",
            "common",
            "syntax",
            "hir",
            "macro",
            "typeck",
            "mir",
            "mir/lower",
        ],
    ),
    ("runtime", &["runtime", "common", "error", "mir"]),
];

/// 源文件所属逻辑分组（不属于八个受控分组的文件返回 None，不参与依赖矩阵）。
fn group_of(rel: &str) -> Option<&'static str> {
    let rest = rel.strip_prefix("src/")?;
    let first = rest.split('/').next()?;
    match first {
        "syntax" => Some("syntax"),
        "hir" => Some("hir"),
        "typeck" => Some("typeck"),
        "mir" => Some("mir"),
        "runtime" => Some("runtime"),
        "lsp" => Some("lsp"),
        "cli" => Some("cli"),
        "common" => Some("common"),
        _ => None,
    }
}

fn is_test_only_file(rel: &str) -> bool {
    rel == "src/test_support.rs"
        || rel.starts_with("src/test_support/")
        || matches!(
            Path::new(rel).file_name().and_then(|name| name.to_str()),
            Some("tests.rs" | "test.rs")
        )
}

/// Total production source-file mapping from the Accepted ADR. Returning None
/// is intentional: the whitelist scanner must fail closed on new physical
/// locations until the ADR assigns them a logical layer.
fn logical_layer_of_source(rel: &str) -> Option<&'static str> {
    match rel {
        "src/lib.rs" | "src/main.rs" => Some("app"),
        _ if rel.starts_with("src/bin/") => Some("app"),
        _ if rel.starts_with("src/cli/") => Some("app"),
        _ if rel.starts_with("src/common/") => Some("common"),
        "src/error.rs" => Some("error"),
        _ if rel.starts_with("src/syntax/") => Some("syntax"),
        _ if rel.starts_with("src/hir/") => Some("hir"),
        _ if rel.starts_with("src/macro/") => Some("macro"),
        _ if rel.starts_with("src/typeck/") => Some("typeck"),
        _ if rel.starts_with("src/mir/control/lower/") => Some("mir/lower"),
        _ if rel.starts_with("src/mir/") => Some("mir"),
        _ if rel.starts_with("src/lsp/") => Some("lsp"),
        "src/pipeline.rs" => Some("pipeline"),
        _ if rel.starts_with("src/pipeline/") => Some("pipeline"),
        _ if rel.starts_with("src/runtime/") => Some("runtime"),
        _ => None,
    }
}

fn logical_layer_of_target(reference: &DependencyReference) -> Option<&'static str> {
    let first = reference.segments.first()?;
    let second = reference.segments.get(1).map(String::as_str).unwrap_or("");
    let third = reference.segments.get(2).map(String::as_str).unwrap_or("");
    match first.as_str() {
        "$crate_root" | "cli" => Some("app"),
        "common" => Some("common"),
        "error" => Some("error"),
        "syntax" => Some("syntax"),
        "hir" => Some("hir"),
        "macro" => Some("macro"),
        "typeck" => Some("typeck"),
        "mir" if second == "control" && third == "lower" => Some("mir/lower"),
        "mir" => Some("mir"),
        "lsp" => Some("lsp"),
        "pipeline" => Some("pipeline"),
        "runtime" => Some("runtime"),
        _ => None,
    }
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_absolute_path_introducer(bytes: &[u8], index: usize) -> bool {
    index >= 2
        && bytes[index - 2] == b':'
        && bytes[index - 1] == b':'
        && (index == 2 || (!is_ident_byte(bytes[index - 3]) && bytes[index - 3] != b':'))
}

/// Mask comments and literals while preserving byte offsets and line numbers.
///
/// The dependency guard must inspect every real `crate::` path, including fully
/// qualified expressions, without treating documentation or string contents as
/// code. This is intentionally a small Rust lexical scan rather than a parser.
fn mask_non_code(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut masked = vec![b' '; bytes.len()];
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' | b'\r' => {
                masked[index] = bytes[index];
                index += 1;
            }
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index += 2;
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                let start = index;
                index += 2;
                let mut depth = 1usize;
                while index < bytes.len() && depth > 0 {
                    if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
                        depth += 1;
                        index += 2;
                    } else if bytes[index] == b'*' && bytes.get(index + 1) == Some(&b'/') {
                        depth -= 1;
                        index += 2;
                    } else {
                        index += 1;
                    }
                }
                preserve_line_breaks(&mut masked, bytes, start, index);
            }
            b'"' => {
                let start = index;
                index = masked_string_end(bytes, index);
                preserve_line_breaks(&mut masked, bytes, start, index);
            }
            b'r' if raw_string_hashes(bytes, index).is_some() => {
                let start = index;
                index = masked_raw_string_end(bytes, index);
                preserve_line_breaks(&mut masked, bytes, start, index);
            }
            b'\'' => {
                if let Some(end) = char_literal_end(bytes, index) {
                    index = end;
                } else {
                    masked[index] = bytes[index];
                    index += 1;
                }
            }
            byte => {
                masked[index] = byte;
                index += 1;
            }
        }
    }
    String::from_utf8(masked).expect("masked source must remain valid UTF-8")
}

fn production_code(text: &str) -> String {
    mask_test_only_items(&mask_non_code(text))
}

/// Mask `#[cfg(test)]` items and `#[test]` functions without changing byte
/// offsets or line numbers. Attributes and item boundaries are scanned only
/// after comments and literals have been masked.
fn mask_test_only_items(code: &str) -> String {
    let bytes = code.as_bytes();
    let mut masked = bytes.to_vec();
    let mut index = 0usize;
    while index + 1 < bytes.len() {
        if bytes[index] != b'#' || bytes[index + 1] != b'[' {
            index += 1;
            continue;
        }
        let Some(attribute_end) = attribute_end(bytes, index) else {
            index += 1;
            continue;
        };
        let attribute = code[index + 2..attribute_end - 1].trim();
        if attribute == "cfg(test)" || attribute == "test" {
            let item_end = test_only_item_end(bytes, attribute_end);
            blank_bytes_preserving_lines(&mut masked, bytes, index, item_end);
            index = item_end;
            continue;
        }
        index = attribute_end;
    }
    String::from_utf8(masked).expect("masked test-only source must remain valid UTF-8")
}

fn attribute_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut cursor = start + 2;
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(cursor + 1);
                }
            }
            _ => {}
        }
        cursor += 1;
    }
    None
}

fn test_only_item_end(bytes: &[u8], after_attribute: usize) -> usize {
    let mut cursor = skip_whitespace(bytes, after_attribute);
    while bytes.get(cursor) == Some(&b'#') && bytes.get(cursor + 1) == Some(&b'[') {
        let Some(end) = attribute_end(bytes, cursor) else {
            return bytes.len();
        };
        cursor = skip_whitespace(bytes, end);
    }

    if identifier_at(bytes, cursor, "pub") {
        cursor = skip_whitespace(bytes, cursor + 3);
        if bytes.get(cursor) == Some(&b'(') {
            cursor = balanced_group_end(bytes, cursor, b'(', b')');
            cursor = skip_whitespace(bytes, cursor);
        }
    }

    let item_kind;
    loop {
        let (identifier, end) = identifier_at_cursor(bytes, cursor);
        if identifier.is_empty() {
            return fallback_item_end(bytes, cursor);
        }
        cursor = skip_whitespace(bytes, end);
        if matches!(identifier, "async" | "unsafe" | "default" | "auto") {
            continue;
        }
        item_kind = identifier;
        break;
    }

    match item_kind {
        "fn" | "mod" | "impl" | "trait" | "enum" | "struct" | "union" | "extern"
        | "macro_rules" => fallback_item_end(bytes, cursor),
        "use" | "type" | "const" | "static" => semicolon_item_end(bytes, cursor),
        _ => fallback_item_end(bytes, cursor),
    }
}

fn identifier_at(bytes: &[u8], cursor: usize, expected: &str) -> bool {
    identifier_at_cursor(bytes, cursor).0 == expected
}

fn identifier_at_cursor(bytes: &[u8], cursor: usize) -> (&str, usize) {
    let mut end = cursor;
    while end < bytes.len() && is_ident_byte(bytes[end]) {
        end += 1;
    }
    if end == cursor {
        ("", cursor)
    } else {
        (
            std::str::from_utf8(&bytes[cursor..end]).expect("UTF-8 identifier"),
            end,
        )
    }
}

fn semicolon_item_end(bytes: &[u8], mut cursor: usize) -> usize {
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'{' => brace_depth += 1,
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b';' if brace_depth == 0 && paren_depth == 0 && bracket_depth == 0 => {
                return cursor + 1;
            }
            _ => {}
        }
        cursor += 1;
    }
    bytes.len()
}

fn fallback_item_end(bytes: &[u8], mut cursor: usize) -> usize {
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'{' if paren_depth == 0 && bracket_depth == 0 => {
                return balanced_group_end(bytes, cursor, b'{', b'}');
            }
            b';' if paren_depth == 0 && bracket_depth == 0 => return cursor + 1,
            _ => {}
        }
        cursor += 1;
    }
    bytes.len()
}

fn balanced_group_end(bytes: &[u8], start: usize, open: u8, close: u8) -> usize {
    let mut depth = 1usize;
    let mut cursor = start + 1;
    while cursor < bytes.len() {
        if bytes[cursor] == open {
            depth += 1;
        } else if bytes[cursor] == close {
            depth -= 1;
            if depth == 0 {
                return cursor + 1;
            }
        }
        cursor += 1;
    }
    bytes.len()
}

fn blank_bytes_preserving_lines(masked: &mut [u8], bytes: &[u8], start: usize, end: usize) {
    for index in start..end.min(bytes.len()) {
        if !matches!(bytes[index], b'\n' | b'\r') {
            masked[index] = b' ';
        }
    }
}

fn preserve_line_breaks(masked: &mut [u8], bytes: &[u8], start: usize, end: usize) {
    for index in start..end {
        if matches!(bytes[index], b'\n' | b'\r') {
            masked[index] = bytes[index];
        }
    }
}

fn masked_string_end(bytes: &[u8], start: usize) -> usize {
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index = (index + 2).min(bytes.len()),
            b'"' => return index + 1,
            _ => index += 1,
        }
    }
    bytes.len()
}

fn raw_string_hashes(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'r') {
        return None;
    }
    let mut index = start + 1;
    while bytes.get(index) == Some(&b'#') {
        index += 1;
    }
    if bytes.get(index) == Some(&b'"') {
        Some(index - start - 1)
    } else {
        None
    }
}

fn masked_raw_string_end(bytes: &[u8], start: usize) -> usize {
    let hashes = raw_string_hashes(bytes, start).expect("raw string start");
    let mut index = start + 1 + hashes + 1;
    while index < bytes.len() {
        if bytes[index] == b'"'
            && bytes
                .get(index + 1..index + 1 + hashes)
                .is_some_and(|suffix| suffix.iter().all(|byte| *byte == b'#'))
        {
            return index + 1 + hashes;
        }
        index += 1;
    }
    bytes.len()
}

fn char_literal_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut index = start + 1;
    match bytes.get(index)? {
        b'\\' => {
            index += 1;
            if bytes.get(index) == Some(&b'u') && bytes.get(index + 1) == Some(&b'{') {
                index += 2;
                while index < bytes.len() && bytes[index] != b'}' {
                    index += 1;
                }
                index += 1;
            } else {
                index += 1;
            }
        }
        _ => index += 1,
    }
    if bytes.get(index) == Some(&b'\'') {
        Some(index + 1)
    } else {
        None
    }
}

#[derive(Debug)]
struct DependencyReference {
    segments: Vec<String>,
    offset: usize,
}

/// Parse every `crate::` and `mora::` path in already-masked code. The scanner
/// intentionally walks the full file so grouped imports may span any number of
/// lines and nested import trees.
fn dependency_references(code: &str) -> Vec<DependencyReference> {
    let bytes = code.as_bytes();
    let mut references = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let Some(prefix) = [b"crate::".as_slice(), b"mora::".as_slice()]
            .into_iter()
            .find(|prefix| {
                bytes.get(index..index + prefix.len()) == Some(*prefix)
                    && (index == 0
                        || (!is_ident_byte(bytes[index - 1]) && bytes[index - 1] != b':')
                        || is_absolute_path_introducer(bytes, index))
            })
        else {
            index += 1;
            continue;
        };

        let path_start = skip_whitespace(bytes, index + prefix.len());
        let (segments, first_segment, path_end, trailing_colons) =
            parse_path_segments(code, path_start);
        let group_start = skip_whitespace(bytes, path_end);
        if (segments.is_empty() || trailing_colons) && bytes.get(group_start) == Some(&b'{') {
            let group_end =
                collect_group_references(bytes, group_start, &segments, &mut references);
            index = group_end.max(index + prefix.len());
            continue;
        }

        if !segments.is_empty() {
            references.push(DependencyReference {
                segments,
                offset: first_segment,
            });
        }
        index = path_end.max(index + prefix.len());
    }
    references
}

fn collect_group_references(
    bytes: &[u8],
    brace_start: usize,
    prefix: &[String],
    references: &mut Vec<DependencyReference>,
) -> usize {
    let mut cursor = brace_start + 1;
    let mut brace_depth = 1usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut member_start = cursor;
    while cursor < bytes.len() && brace_depth > 0 {
        match bytes[cursor] {
            b'{' => brace_depth += 1,
            b'}' => {
                brace_depth -= 1;
                if brace_depth == 0 {
                    collect_member_reference(bytes, member_start, cursor, prefix, references);
                    return cursor + 1;
                }
            }
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b',' if brace_depth == 1 && paren_depth == 0 && bracket_depth == 0 => {
                collect_member_reference(bytes, member_start, cursor, prefix, references);
                member_start = cursor + 1;
            }
            _ => {}
        }
        cursor += 1;
    }
    bytes.len()
}

fn collect_member_reference(
    bytes: &[u8],
    member_start: usize,
    member_end: usize,
    prefix: &[String],
    references: &mut Vec<DependencyReference>,
) {
    let mut start = member_start;
    while start < member_end && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    if start >= member_end {
        return;
    }

    if bytes[start..member_end].starts_with(b"self")
        && (start + 4 == member_end || !is_ident_byte(bytes[start + 4]))
    {
        let cursor = skip_whitespace(bytes, start + 4);
        if bytes.get(cursor..cursor + 2) == Some(b"::") {
            start = skip_whitespace(bytes, cursor + 2);
        } else {
            let segments = if prefix.is_empty() {
                vec!["$crate_root".to_string()]
            } else {
                prefix.to_vec()
            };
            references.push(DependencyReference {
                segments,
                offset: start,
            });
            return;
        }
    }

    let code = std::str::from_utf8(&bytes[..member_end]).expect("UTF-8");
    let (segments, first_segment, path_end, trailing_colons) = parse_path_segments(code, start);
    let group_start = skip_whitespace(bytes, path_end);
    let is_import_group = (segments.is_empty() || trailing_colons)
        && bytes.get(group_start) == Some(&b'{')
        && group_start < member_end;
    let mut full_path = prefix.to_vec();
    full_path.extend(segments);
    if is_import_group {
        collect_group_references(bytes, group_start, &full_path, references);
    } else if !full_path.is_empty() {
        references.push(DependencyReference {
            segments: full_path,
            offset: first_segment,
        });
    }
}

fn parse_path_segments(code: &str, mut cursor: usize) -> (Vec<String>, usize, usize, bool) {
    let bytes = code.as_bytes();
    let mut segments = Vec::new();
    let mut first_segment = cursor;
    let mut trailing_colons = false;
    loop {
        cursor = skip_whitespace(bytes, cursor);
        let segment_start = cursor;
        let raw_identifier =
            bytes.get(cursor) == Some(&b'r') && bytes.get(cursor + 1) == Some(&b'#');
        if raw_identifier {
            cursor += 2;
        }
        let start = cursor;
        while cursor < bytes.len() && is_ident_byte(bytes[cursor]) {
            cursor += 1;
        }
        if start == cursor {
            break;
        }
        if segments.is_empty() {
            first_segment = segment_start;
        }
        segments.push(code[start..cursor].to_string());
        cursor = skip_whitespace(bytes, cursor);
        if bytes.get(cursor..cursor + 2) != Some(b"::") {
            trailing_colons = false;
            break;
        }
        trailing_colons = true;
        cursor = skip_whitespace(bytes, cursor + 2);
    }
    (segments, first_segment, cursor, trailing_colons)
}

fn skip_whitespace(bytes: &[u8], mut cursor: usize) -> usize {
    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    cursor
}

#[derive(Debug)]
struct DependencyHit {
    rule: String,
    path: String,
    count: usize,
    sample: String,
}

type DependencyHitMap = BTreeMap<(String, String), (usize, String)>;

fn add_dependency_hit(hits: &mut DependencyHitMap, rule: String, path: String, sample: String) {
    let entry = hits.entry((rule, path)).or_insert((0, String::new()));
    entry.0 += 1;
    if entry.1.is_empty() {
        entry.1 = sample;
    }
}

fn finish_dependency_allowlist_hits(hits: DependencyHitMap) -> Vec<DependencyHit> {
    hits.into_iter()
        .map(|((rule, path), (count, sample))| DependencyHit {
            rule,
            path,
            count,
            sample,
        })
        .collect()
}

fn dependency_line(text: &str, offset: usize) -> usize {
    text.as_bytes()[..offset]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
        + 1
}

fn dependency_sample(rel: &str, text: &str, offset: usize) -> String {
    let line_start = text[..offset]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let line_end = text[offset..]
        .find('\n')
        .map(|index| offset + index)
        .unwrap_or(text.len());
    format!(
        "{rel}:{}: {}",
        dependency_line(text, offset),
        text[line_start..line_end].trim()
    )
}

fn dependency_allowlist_hits(files: &[SourceFile]) -> Vec<DependencyHit> {
    let mut hits = DependencyHitMap::new();
    let mut graph: BTreeMap<String, BTreeSet<String>> = DEPENDENCY_ALLOWLIST
        .iter()
        .map(|(layer, _)| ((*layer).to_string(), BTreeSet::new()))
        .collect();
    let mut evidence: BTreeMap<(String, String), (String, String)> = BTreeMap::new();

    for file in files {
        if is_test_only_file(&file.rel) {
            continue;
        }
        let Some(source) = logical_layer_of_source(&file.rel) else {
            add_dependency_hit(
                &mut hits,
                "unknown-source".to_string(),
                file.rel.clone(),
                format!("{}:1: unknown production source layer", file.rel),
            );
            continue;
        };

        let code = production_code(&file.text);
        for reference in dependency_references(&code) {
            if reference.segments.first().map(String::as_str) == Some("test_support") {
                add_dependency_hit(
                    &mut hits,
                    "production-test-support".to_string(),
                    file.rel.clone(),
                    dependency_sample(&file.rel, &file.text, reference.offset),
                );
                continue;
            }
            let Some(target) = logical_layer_of_target(&reference) else {
                add_dependency_hit(
                    &mut hits,
                    "unknown-target".to_string(),
                    file.rel.clone(),
                    dependency_sample(&file.rel, &file.text, reference.offset),
                );
                continue;
            };
            if source == target {
                continue;
            }

            graph
                .entry(source.to_string())
                .or_default()
                .insert(target.to_string());
            let sample = dependency_sample(&file.rel, &file.text, reference.offset);
            evidence
                .entry((source.to_string(), target.to_string()))
                .or_insert_with(|| (file.rel.clone(), sample.clone()));
            if !dependency_edge_allowed(source, target) {
                add_dependency_hit(
                    &mut hits,
                    format!("{source}->{target}"),
                    file.rel.clone(),
                    sample,
                );
            }
        }
    }

    for cycle in logical_cycles(&graph) {
        let layers: Vec<&str> = cycle.split("->").collect();
        let edge = (layers[0].to_string(), layers[1].to_string());
        let (path, sample) = evidence
            .get(&edge)
            .cloned()
            .unwrap_or_else(|| ("src/".to_string(), format!("logical cycle: {cycle}")));
        add_dependency_hit(&mut hits, format!("cycle:{cycle}"), path, sample);
    }

    finish_dependency_allowlist_hits(hits)
}

fn dependency_edge_allowed(source: &str, target: &str) -> bool {
    DEPENDENCY_ALLOWLIST
        .iter()
        .any(|(source_layer, targets)| *source_layer == source && targets.contains(&target))
}

fn logical_cycles(graph: &BTreeMap<String, BTreeSet<String>>) -> Vec<String> {
    fn visit<'a>(
        node: &'a str,
        graph: &'a BTreeMap<String, BTreeSet<String>>,
        state: &mut BTreeMap<&'a str, u8>,
        stack: &mut Vec<&'a str>,
        cycles: &mut BTreeSet<String>,
    ) {
        for target in graph.get(node).into_iter().flatten() {
            if target == node {
                continue;
            }
            match state.get(target.as_str()).copied().unwrap_or(0) {
                0 => {
                    state.insert(target.as_str(), 1);
                    stack.push(target.as_str());
                    visit(target.as_str(), graph, state, stack, cycles);
                    stack.pop();
                    state.insert(target.as_str(), 2);
                }
                1 => {
                    if let Some(start) = stack.iter().position(|layer| *layer == target.as_str()) {
                        let mut cycle = stack[start..].to_vec();
                        cycle.push(target.as_str());
                        cycles.insert(canonical_cycle(&cycle));
                    }
                }
                _ => {}
            }
        }
        state.insert(node, 2);
    }

    let mut state = BTreeMap::new();
    for node in graph.keys() {
        state.insert(node.as_str(), 0);
    }
    let mut cycles = BTreeSet::new();
    for node in graph.keys() {
        if state.get(node.as_str()).copied().unwrap_or(0) != 0 {
            continue;
        }
        state.insert(node.as_str(), 1);
        let mut stack = vec![node.as_str()];
        visit(node.as_str(), graph, &mut state, &mut stack, &mut cycles);
        state.insert(node.as_str(), 2);
    }
    cycles.into_iter().collect()
}

fn canonical_cycle(cycle: &[&str]) -> String {
    let body = &cycle[..cycle.len() - 1];
    let mut best = body.to_vec();
    for rotation in 1..body.len() {
        let mut candidate = body[rotation..].to_vec();
        candidate.extend_from_slice(&body[..rotation]);
        if candidate < best {
            best = candidate;
        }
    }
    best.push(best[0]);
    best.join("->")
}

#[test]
fn dependency_scanner_detects_fully_qualified_paths() {
    let files = vec![SourceFile {
        rel: "src/mir/control/lower/regression.rs".to_string(),
        text: concat!(
            "fn probe() {\n",
            "    /* multiline comment\n",
            "       crate::typeck::rules::tensor::validate_lowering_plan();\n",
            "    */\n",
            "    const TEXT: &str = \"multiline string\n",
            "crate::typeck::methods::method_call_spec\";\n",
            "    const RAW: &str = r#\"multiline raw string\n",
            "crate::typeck::rules::traits::impl_key\"#;\n",
            "    crate::typeck::rules::traits::impl_key();\n",
            "}\n",
        )
        .to_string(),
    }];
    let hits = dependency_allowlist_hits(&files);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rule, "mir/lower->typeck");
    assert_eq!(hits[0].path, "src/mir/control/lower/regression.rs");
    assert_eq!(hits[0].count, 1);
    assert!(hits[0].sample.contains(":9:"), "{}", hits[0].sample);
}

#[test]
fn dependency_scanner_ignores_comments_and_string_literals() {
    let files = vec![SourceFile {
        rel: "src/mir/control/lower/regression.rs".to_string(),
        text: concat!(
            "// crate::typeck::rules::traits::impl_key();\n",
            "/* crate::typeck::rules::tensor::validate_lowering_plan(); */\n",
            "const TEXT: &str = \"crate::typeck::methods::method_call_spec\";\n",
            "const RAW: &str = r#\"crate::typeck::rules::traits::impl_key\"#;\n",
            "const BYTES: &[u8] = b\"crate::typeck\";\n",
            "fn probe() { crate::common::results::MethodEffectKey::trait_default(\"T\", \"m\"); }\n",
        )
        .to_string(),
    }];
    assert!(dependency_allowlist_hits(&files).is_empty());
}

#[test]
fn dependency_scanner_detects_crate_and_mora_paths() {
    let files = vec![SourceFile {
        rel: "src/mir/control/lower/regression.rs".to_string(),
        text: concat!(
            "fn probe() {\n",
            "    crate::typeck::first();\n",
            "    mora::typeck::second();\n",
            "}\n",
        )
        .to_string(),
    }];
    let hits = dependency_allowlist_hits(&files);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rule, "mir/lower->typeck");
    assert_eq!(hits[0].path, "src/mir/control/lower/regression.rs");
    assert_eq!(hits[0].count, 2);
    assert_eq!(
        hits[0].sample,
        "src/mir/control/lower/regression.rs:2: crate::typeck::first();"
    );
}

#[test]
fn dependency_scanner_detects_absolute_crate_and_mora_paths() {
    for path in ["::crate::typeck::first();", "::mora::typeck::second();"] {
        let rel = "src/mir/control/lower/regression.rs";
        let text = format!("fn probe() {{\n    {path}\n}}\n");
        let hits = dependency_allowlist_hits(&[SourceFile {
            rel: rel.to_string(),
            text,
        }]);
        assert_eq!(hits.len(), 1, "{path}: {hits:?}");
        assert_eq!(hits[0].rule, "mir/lower->typeck");
        assert_eq!(hits[0].path, rel);
        assert_eq!(hits[0].count, 1);
        assert_eq!(hits[0].sample, format!("{rel}:2: {path}"));
    }
}

#[test]
fn dependency_scanner_rejects_identifier_qualified_crate_and_mora_prefixes() {
    for path in [
        "foo::crate::typeck::first();",
        "foo::mora::typeck::second();",
    ] {
        let text = format!("fn probe() {{\n    {path}\n}}\n");
        let references = dependency_references(&production_code(&text));
        assert!(references.is_empty(), "{path}: {references:?}");
        assert!(
            dependency_allowlist_hits(&[SourceFile {
                rel: "src/mir/control/lower/regression.rs".to_string(),
                text,
            }])
            .is_empty(),
            "{path}"
        );
    }
}

#[test]
fn dependency_scanner_parses_grouped_multiline_imports() {
    let files = vec![SourceFile {
        rel: "src/mir/control/lower/regression.rs".to_string(),
        text: concat!(
            "use mora::{\n",
            "    typeck::first,\n",
            "    hir::{Second, third},\n",
            "};\n",
            "use crate::{\n",
            "    common::results::TypeckResults,\n",
            "    typeck::fourth,\n",
            "};\n",
        )
        .to_string(),
    }];
    let hits = dependency_allowlist_hits(&files);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rule, "mir/lower->typeck");
    assert_eq!(hits[0].path, "src/mir/control/lower/regression.rs");
    assert_eq!(hits[0].count, 2);
    assert_eq!(
        hits[0].sample,
        "src/mir/control/lower/regression.rs:2: typeck::first,"
    );
}

#[test]
fn dependency_scanner_expands_prefix_qualified_and_nested_groups() {
    let imports = [
        "use crate::mir::control::{ir::ControlProgram, lower::lower_typed};",
        "use crate::mir::{control::lower::lower_typed};",
        "use crate::{mir::{control::lower::lower_typed}};",
    ];
    for (source, rel) in [
        ("runtime", "src/runtime/probe.rs"),
        ("mir", "src/mir/probe.rs"),
    ] {
        for import in imports {
            let text = format!("{import}\n");
            let hits = dependency_allowlist_hits(&[SourceFile {
                rel: rel.to_string(),
                text: text.clone(),
            }]);
            let expected_rules: BTreeSet<String> =
                [format!("{source}->mir/lower")].into_iter().collect();
            let actual_rules: BTreeSet<String> = hits.iter().map(|hit| hit.rule.clone()).collect();
            assert_eq!(actual_rules, expected_rules, "{source}: {import}: {hits:?}");
            for hit in hits {
                assert_eq!(hit.path, rel);
                assert_eq!(hit.count, 1);
                assert_eq!(hit.sample, format!("{rel}:1: {import}"));
            }
        }
    }
}

#[test]
fn dependency_scanner_detects_function_body_after_return_type_block() {
    for prefix in ["crate", "mora"] {
        let rel = "src/runtime/probe.rs";
        let text = format!(
            "fn leak() -> {prefix}::common::DType {{\n    let _ = {prefix}::mir::control::lower::lower_typed;\n    {prefix}::common::DType::I64\n}}\n"
        );
        let hits = dependency_allowlist_hits(&[SourceFile {
            rel: rel.to_string(),
            text,
        }]);
        assert_eq!(hits.len(), 1, "{prefix}: {hits:?}");
        assert_eq!(hits[0].rule, "runtime->mir/lower");
        assert_eq!(hits[0].path, rel);
        assert_eq!(hits[0].count, 1);
        assert_eq!(
            hits[0].sample,
            format!("{rel}:2: let _ = {prefix}::mir::control::lower::lower_typed;")
        );
    }
}

#[test]
fn dependency_scanner_detects_control_flow_body_after_path_condition() {
    for prefix in ["crate", "mora"] {
        let rel = "src/runtime/probe.rs";
        let text = format!(
            "fn leak(dt: {prefix}::common::DType) {{\n    if dt == {prefix}::common::DType::I64 {{\n        let _ = {prefix}::typeck::elaborate::elaborate;\n    }}\n}}\n"
        );
        let hits = dependency_allowlist_hits(&[SourceFile {
            rel: rel.to_string(),
            text,
        }]);
        assert_eq!(hits.len(), 1, "{prefix}: {hits:?}");
        assert_eq!(hits[0].rule, "runtime->typeck");
        assert_eq!(hits[0].path, rel);
        assert_eq!(hits[0].count, 1);
        assert_eq!(
            hits[0].sample,
            format!("{rel}:3: let _ = {prefix}::typeck::elaborate::elaborate;")
        );
    }
}

#[test]
fn dependency_scanner_detects_struct_literal_field_references() {
    for prefix in ["crate", "mora"] {
        let rel = "src/runtime/probe.rs";
        let text = format!(
            "fn leak() {{\n    let _ = {prefix}::common::diagnostic::Diagnostic {{\n        code: {prefix}::mir::control::lower::lower_typed,\n    }};\n}}\n"
        );
        let hits = dependency_allowlist_hits(&[SourceFile {
            rel: rel.to_string(),
            text,
        }]);
        assert_eq!(hits.len(), 1, "{prefix}: {hits:?}");
        assert_eq!(hits[0].rule, "runtime->mir/lower");
        assert_eq!(hits[0].path, rel);
        assert_eq!(hits[0].count, 1);
        assert_eq!(
            hits[0].sample,
            format!("{rel}:3: code: {prefix}::mir::control::lower::lower_typed,")
        );
    }
}

#[test]
fn dependency_scanner_reports_nested_group_self_reference_line() {
    for prefix in ["crate", "mora"] {
        let rel = "src/mir/control/lower/regression.rs";
        let text = format!(
            "use {prefix}::{{\n    typeck::{{\n        self,\n        first,\n    }},\n}};\n"
        );
        let hits = dependency_allowlist_hits(&[SourceFile {
            rel: rel.to_string(),
            text,
        }]);
        assert_eq!(hits.len(), 1, "{prefix}: {hits:?}");
        assert_eq!(hits[0].rule, "mir/lower->typeck");
        assert_eq!(hits[0].path, rel);
        assert_eq!(hits[0].count, 2);
        assert_eq!(hits[0].sample, format!("{rel}:3: self,"));
    }
}

#[test]
fn dependency_scanner_masks_all_non_code_literals() {
    let files = vec![SourceFile {
        rel: "src/mir/control/lower/regression.rs".to_string(),
        text: concat!(
            "// mora::typeck::line_comment();\n",
            "/* nested /* crate::typeck::block_comment(); */ still comment */\n",
            "const TEXT: &str = \"mora::typeck::string\";\n",
            "const RAW: &str = r###\"crate::typeck::raw\"###;\n",
            "const BYTES: &[u8] = b\"crate::typeck::bytes\";\n",
            "const RAW_BYTES: &[u8] = br#\"mora::typeck::raw_bytes\"#;\n",
            "const QUOTE: char = '\"';\n",
            "const ESCAPED: char = '\\'';\n",
            "fn probe() { crate::common::results::TypeckResults; }\n",
        )
        .to_string(),
    }];
    assert!(dependency_allowlist_hits(&files).is_empty());
}

#[test]
fn dependency_scanner_excludes_cfg_test_items_and_test_functions() {
    let files = vec![SourceFile {
        rel: "src/mir/control/lower/regression.rs".to_string(),
        text: concat!(
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    use crate::typeck::hidden_module;\n",
            "}\n",
            "#[cfg(test)]\n",
            "use crate::typeck::hidden_use;\n",
            "#[test]\n",
            "fn hidden_test() {\n",
            "    mora::typeck::hidden_test();\n",
            "}\n",
            "#[cfg(test)]\n",
            "mod external_tests;\n",
            "fn probe() {\n",
            "    crate::typeck::visible();\n",
            "}\n",
        )
        .to_string(),
    }];
    let hits = dependency_allowlist_hits(&files);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rule, "mir/lower->typeck");
    assert_eq!(hits[0].path, "src/mir/control/lower/regression.rs");
    assert_eq!(hits[0].count, 1);
    assert_eq!(
        hits[0].sample,
        "src/mir/control/lower/regression.rs:14: crate::typeck::visible();"
    );
}

#[test]
fn dependency_scanner_excludes_test_only_files() {
    let files = vec![
        SourceFile {
            rel: "src/mir/control/lower/tests.rs".to_string(),
            text: "use crate::typeck::hidden;\n".to_string(),
        },
        SourceFile {
            rel: "src/mir/control/lower/test.rs".to_string(),
            text: "use mora::typeck::hidden;\n".to_string(),
        },
        SourceFile {
            rel: "src/test_support.rs".to_string(),
            text: "use crate::typeck::hidden;\n".to_string(),
        },
        SourceFile {
            rel: "src/mir/control/lower/regression.rs".to_string(),
            text: concat!("fn probe() {\n", "    crate::typeck::visible();\n", "}\n",).to_string(),
        },
    ];
    let hits = dependency_allowlist_hits(&files);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rule, "mir/lower->typeck");
    assert_eq!(hits[0].path, "src/mir/control/lower/regression.rs");
    assert_eq!(hits[0].count, 1);
    assert_eq!(
        hits[0].sample,
        "src/mir/control/lower/regression.rs:2: crate::typeck::visible();"
    );
}

fn synthetic_layer_file(layer: &str) -> &'static str {
    match layer {
        "app" => "src/main.rs",
        "common" => "src/common/probe.rs",
        "error" => "src/error.rs",
        "syntax" => "src/syntax/probe.rs",
        "hir" => "src/hir/probe.rs",
        "macro" => "src/macro/probe.rs",
        "typeck" => "src/typeck/probe.rs",
        "mir" => "src/mir/probe.rs",
        "mir/lower" => "src/mir/control/lower/probe.rs",
        "lsp" => "src/lsp/probe.rs",
        "pipeline" => "src/pipeline.rs",
        "runtime" => "src/runtime/probe.rs",
        _ => panic!("unknown synthetic layer: {layer}"),
    }
}

fn synthetic_target_path(layer: &str) -> String {
    match layer {
        "app" => "crate::cli::probe".to_string(),
        "macro" => "crate::r#macro::probe".to_string(),
        "mir/lower" => "crate::mir::control::lower::probe".to_string(),
        _ => format!("crate::{layer}::probe"),
    }
}

#[test]
fn dependency_scanner_rejects_production_test_support() {
    let files = vec![SourceFile {
        rel: "src/main.rs".to_string(),
        text: "use mora::{test_support::pipeline, runtime};\n".to_string(),
    }];
    let hits = dependency_allowlist_hits(&files);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rule, "production-test-support");
    assert_eq!(hits[0].path, "src/main.rs");
    assert_eq!(hits[0].count, 1);
    assert_eq!(
        hits[0].sample,
        "src/main.rs:1: use mora::{test_support::pipeline, runtime};"
    );
}

#[test]
fn dependency_scanner_fails_closed_on_unknown_source_layers() {
    let files = vec![SourceFile {
        rel: "src/unknown/probe.rs".to_string(),
        text: "fn probe() {}\n".to_string(),
    }];
    let hits = dependency_allowlist_hits(&files);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rule, "unknown-source");
    assert_eq!(hits[0].path, "src/unknown/probe.rs");
    assert_eq!(hits[0].count, 1);
    assert_eq!(
        hits[0].sample,
        "src/unknown/probe.rs:1: unknown production source layer"
    );
}

#[test]
fn dependency_scanner_fails_closed_on_unknown_target_layers() {
    let files = vec![SourceFile {
        rel: "src/common/probe.rs".to_string(),
        text: concat!(
            "fn probe() {\n",
            "    crate::mystery::First;\n",
            "    mora::unknown::Second;\n",
            "}\n",
        )
        .to_string(),
    }];
    let hits = dependency_allowlist_hits(&files);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rule, "unknown-target");
    assert_eq!(hits[0].path, "src/common/probe.rs");
    assert_eq!(hits[0].count, 2);
    assert_eq!(
        hits[0].sample,
        "src/common/probe.rs:2: crate::mystery::First;"
    );
}

#[test]
fn dependency_scanner_detects_logical_cycles() {
    let files = vec![
        SourceFile {
            rel: "src/common/cycle.rs".to_string(),
            text: "use crate::error::MoraError;\n".to_string(),
        },
        SourceFile {
            rel: "src/error.rs".to_string(),
            text: "use crate::common::Diagnostic;\n".to_string(),
        },
    ];
    let hits = dependency_allowlist_hits(&files);
    let cycle = hits
        .iter()
        .find(|hit| hit.rule == "cycle:common->error->common")
        .unwrap_or_else(|| panic!("logical cycle not reported: {hits:?}"));
    assert_eq!(cycle.path, "src/common/cycle.rs");
    assert_eq!(cycle.count, 1);
    assert_eq!(
        cycle.sample,
        "src/common/cycle.rs:1: use crate::error::MoraError;"
    );
}

#[test]
fn dependency_scanner_allows_every_whitelisted_edge() {
    for (source, targets) in DEPENDENCY_ALLOWLIST {
        for target in *targets {
            let rel = synthetic_layer_file(source);
            let text = format!("use {};\n", synthetic_target_path(target));
            let hits = dependency_allowlist_hits(&[SourceFile {
                rel: rel.to_string(),
                text,
            }]);
            assert!(
                hits.is_empty(),
                "whitelisted edge {source}->{target} was rejected: {hits:?}"
            );
        }
    }
}

#[test]
fn dependency_scanner_rejects_forbidden_edges_with_exact_locations() {
    let cases = [
        ("app", "hir"),
        ("app", "macro"),
        ("app", "mir"),
        ("app", "syntax"),
        ("app", "typeck"),
        ("common", "error"),
        ("syntax", "hir"),
        ("hir", "typeck"),
        ("macro", "typeck"),
        ("typeck", "macro"),
        ("typeck", "syntax"),
        ("mir", "hir"),
        ("mir/lower", "typeck"),
        ("lsp", "runtime"),
        ("pipeline", "runtime"),
        ("runtime", "hir"),
    ];
    for (source, target) in cases {
        let rel = synthetic_layer_file(source);
        let target_path = synthetic_target_path(target);
        let text = format!("use {target_path};\n");
        let hits = dependency_allowlist_hits(&[SourceFile {
            rel: rel.to_string(),
            text: text.clone(),
        }]);
        assert_eq!(hits.len(), 1, "{source}->{target}: {hits:?}");
        assert_eq!(hits[0].rule, format!("{source}->{target}"));
        assert_eq!(hits[0].path, rel);
        assert_eq!(hits[0].count, 1);
        assert_eq!(hits[0].sample, format!("{rel}:1: {}", text.trim_end()));
    }
}

#[test]
fn app_composition_root_has_no_frontend_or_test_support_edges() {
    let forbidden = ["hir", "macro", "mir", "syntax", "typeck", "test_support"];
    let mut violations = Vec::new();
    for file in src_files() {
        if !matches!(file.rel.as_str(), "src/main.rs" | "src/lib.rs")
            && !file.rel.starts_with("src/cli/")
            && !file.rel.starts_with("src/bin/")
        {
            continue;
        }
        let code = production_code(&file.text);
        for reference in dependency_references(&code) {
            if let Some(target) = reference.segments.first()
                && forbidden.contains(&target.as_str())
            {
                violations.push(dependency_sample(&file.rel, &file.text, reference.offset));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "app composition root must use pipeline/runtime/LSP facades: {violations:?}"
    );
}

#[test]
fn value_and_flow_have_no_top_level_compatibility_paths() {
    for path in ["src/value.rs", "src/value", "src/flow.rs", "src/flow"] {
        assert!(
            !repo_path(path).exists(),
            "retired top-level path remains: {path}"
        );
    }
    let lib = read_text("src/lib.rs");
    for declaration in [
        "pub mod value;",
        "pub mod flow;",
        "pub use crate::runtime::value",
        "pub use crate::runtime::value_ops",
    ] {
        assert!(
            !lib.contains(declaration),
            "crate root must not retain a value/flow compatibility facade: {declaration}"
        );
    }
}

#[test]
fn control_module_has_no_lower_typed_reexport() {
    let control = read_text("src/mir/control/mod.rs");
    for declaration in [
        "pub use lower::lower_typed;",
        "pub use crate::mir::control::lower::lower_typed;",
    ] {
        assert!(
            !control.contains(declaration),
            "mir/control must not expose a mir/lower compatibility facade: {declaration}"
        );
    }
}

#[test]
fn version_and_std_source_contracts_live_only_in_common() {
    let mut root_dependencies = Vec::new();
    for file in src_files()
        .into_iter()
        .filter(|file| file.rel.starts_with("src/typeck/") || file.rel.starts_with("src/lsp/"))
    {
        let code = production_code(&file.text);
        for reference in dependency_references(&code) {
            let first = reference.segments.first().map(String::as_str);
            if first == Some("$crate_root")
                || matches!(first, Some("VERSION" | "resolve_std_module"))
            {
                root_dependencies.push(dependency_sample(&file.rel, &file.text, reference.offset));
            }
        }
    }
    assert!(
        root_dependencies.is_empty(),
        "version and std source contracts must not create crate-root dependencies: {root_dependencies:?}"
    );

    let lib = read_text("src/lib.rs");
    for forbidden in [
        "pub const VERSION",
        "pub fn resolve_std_module",
        "pub use crate::common::version",
        "pub use crate::common::source::resolve_std_module",
    ] {
        assert!(
            !lib.contains(forbidden),
            "crate root must not retain or re-export moved contracts: {forbidden}"
        );
    }
}

#[test]
fn public_type_errors_live_only_in_common() {
    let common = read_text("src/common/type_error.rs");
    assert!(common.contains("pub struct TypeError {"));
    assert!(common.contains("pub fn format_error("));

    let typeck = read_text("src/typeck/mod.rs");
    for forbidden in [
        "pub struct TypeError {",
        "pub fn format_error(",
        "pub use crate::common::type_error",
    ] {
        assert!(
            !typeck.contains(forbidden),
            "typeck must not retain or re-export public type errors: {forbidden}"
        );
    }

    let error = read_text("src/error.rs");
    assert!(
        !error.contains("crate::typeck"),
        "error must not depend on typeck"
    );
    assert!(error.contains("crate::common::type_error"));

    let solver = read_text("src/typeck/solver/error.rs");
    assert!(solver.contains("pub enum TypeError {"));
}

#[test]
fn lsp_builtin_metadata_does_not_depend_on_flow() {
    let mut violations = Vec::new();
    for file in src_files()
        .into_iter()
        .filter(|file| file.rel.starts_with("src/lsp/"))
    {
        let code = production_code(&file.text);
        for reference in dependency_references(&code) {
            if reference.segments.first().map(String::as_str) == Some("runtime")
                && reference.segments.get(1).map(String::as_str) == Some("value_ops")
                && reference.segments.get(2).map(String::as_str) == Some("is_builtin_object")
            {
                violations.push(dependency_sample(&file.rel, &file.text, reference.offset));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "LSP builtin metadata must query common::builtins directly: {violations:?}"
    );
}

#[test]
fn json_contracts_respect_layer_boundaries() {
    let mut violations = Vec::new();
    for file in src_files() {
        let code = production_code(&file.text);
        for reference in dependency_references(&code) {
            let target = reference.segments.first().map(String::as_str);
            let lsp_or_typeck_runtime_json = (file.rel.starts_with("src/lsp/")
                || file.rel.starts_with("src/typeck/"))
                && target == Some("runtime")
                && reference.segments.get(1).map(String::as_str) == Some("value")
                && reference.segments.get(2).map(String::as_str) == Some("json");
            let common_runtime_dependency = file.rel.starts_with("src/common/json/")
                && matches!(
                    logical_layer_of_target(&reference),
                    Some("error" | "runtime")
                );
            if lsp_or_typeck_runtime_json || common_runtime_dependency {
                violations.push(dependency_sample(&file.rel, &file.text, reference.offset));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "JSON contracts must stay neutral: {violations:?}"
    );
}

#[test]
fn mir_and_lsp_do_not_depend_on_global_error() {
    let mut violations = Vec::new();
    for file in src_files() {
        if !file.rel.starts_with("src/mir/") && !file.rel.starts_with("src/lsp/") {
            continue;
        }
        let code = production_code(&file.text);
        for reference in dependency_references(&code) {
            if logical_layer_of_target(&reference) == Some("error") {
                violations.push(dependency_sample(&file.rel, &file.text, reference.offset));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "MIR and LSP must use domain-local errors: {violations:?}"
    );
}

#[test]
fn mir_has_no_runtime_dependency() {
    let mut violations = Vec::new();
    for file in src_files() {
        if !file.rel.starts_with("src/mir/") {
            continue;
        }
        let code = production_code(&file.text);
        for reference in dependency_references(&code) {
            if logical_layer_of_target(&reference) == Some("runtime") {
                violations.push(dependency_sample(&file.rel, &file.text, reference.offset));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "MIR constant folding and materialization must stay neutral: {violations:?}"
    );
}

#[test]
fn typeck_has_no_macro_dependency() {
    let mut violations = Vec::new();
    for file in src_files() {
        if !file.rel.starts_with("src/typeck/") {
            continue;
        }
        let code = production_code(&file.text);
        for reference in dependency_references(&code) {
            if logical_layer_of_target(&reference) == Some("macro")
                || reference.segments.first().map(String::as_str) == Some("typeck")
                    && reference.segments.get(1).map(String::as_str) == Some("macros")
            {
                violations.push(dependency_sample(&file.rel, &file.text, reference.offset));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "typeck must not depend on macro expansion: {violations:?}"
    );
}

#[test]
fn typeck_has_no_syntax_dependency() {
    let mut violations = Vec::new();
    for file in src_files() {
        if !file.rel.starts_with("src/typeck/") {
            continue;
        }
        let code = mask_non_code(&file.text);
        for reference in dependency_references(&code) {
            if logical_layer_of_target(&reference) == Some("syntax") {
                violations.push(dependency_sample(&file.rel, &file.text, reference.offset));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "typeck must not depend on syntax: {violations:?}"
    );
}

#[test]
fn dependency_allowlist_edges_are_clean() {
    let hits = dependency_allowlist_hits(&src_files());
    let mut rule_hits: BTreeMap<&str, usize> = BTreeMap::new();
    let mut problems = Vec::new();
    for hit in &hits {
        *rule_hits.entry(&hit.rule).or_default() += hit.count;
        problems.push(format!(
            "rule={} path={} count={} sample={}",
            hit.rule, hit.path, hit.count, hit.sample
        ));
    }

    println!("dependency whitelist violations: {} aggregated", hits.len());
    for (rule, count) in &rule_hits {
        println!("  {rule}: {count} references");
    }
    for problem in &problems {
        println!("  {problem}");
    }

    assert!(
        hits.is_empty(),
        "dependency whitelist has {} aggregated violations ({} references):\n{}",
        hits.len(),
        rule_hits.values().sum::<usize>(),
        problems.join("\n")
    );
}

// ======================================================================
// 规则二/三/四：单一事实源（数据模型 / 求解器 / 形状代数）
// ======================================================================

/// 返回 (定义所在文件, 1 基行号) 列表：行的去缩进前缀必须等于 pattern。
fn definition_lines(files: &[SourceFile], pattern: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for file in files {
        for (offset, line) in file.text.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") {
                continue;
            }
            if trimmed.starts_with(pattern) {
                out.push((file.rel.clone(), offset + 1));
            }
        }
    }
    out
}

/// 返回 (定义所在文件, 1 基行号) 列表：行内只要包含 needle 即算（匹配 pub fn / fn 变体）。
fn definition_lines_containing(files: &[SourceFile], needle: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for file in files {
        for (offset, line) in file.text.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") {
                continue;
            }
            if line.contains(needle) {
                out.push((file.rel.clone(), offset + 1));
            }
        }
    }
    out
}

#[test]
fn single_source_of_truth_locations() {
    let files = src_files();
    let mut problems = Vec::new();

    // 数据模型：各恰 1 处定义，且只能位于 DATA_MODEL_HOME。
    for pattern in DATA_MODEL_TYPES {
        let definitions = definition_lines(&files, pattern);
        let label = pattern.trim();
        match definitions.len() {
            1 => {
                let (path, line) = &definitions[0];
                if path.starts_with(DATA_MODEL_HOME) {
                    println!("数据模型 {label}: {path}:{line}");
                } else {
                    problems.push(format!(
                        "数据模型 {label} 必须定义在 {DATA_MODEL_HOME}，当前在 {path}:{line}"
                    ));
                }
            }
            0 => problems.push(format!(
                "数据模型 {label} 缺失：单一事实源要求恰有 1 处定义"
            )),
            count => problems.push(format!(
                "数据模型 {label} 出现 {count} 处定义（必须恰 1 处）: {definitions:?}"
            )),
        }
    }

    // HM 求解器：各恰 1 处定义，且不得留在旧 hm/。
    for pattern in SOLVER_FUNCTIONS {
        let definitions = definition_lines_containing(&files, pattern);
        let label = pattern.trim();
        match definitions.len() {
            1 => {
                let (path, line) = &definitions[0];
                if path.starts_with(SOLVER_LEGACY_PREFIX) {
                    problems.push(format!(
                        "求解器 {label} 不得定义在 {SOLVER_LEGACY_PREFIX}，当前 {path}:{line}"
                    ));
                } else {
                    println!("求解器 {label}: {path}:{line}");
                }
            }
            0 => problems.push(format!("求解器 {label} 缺失：单一事实源要求恰有 1 处定义")),
            count => problems.push(format!(
                "求解器 {label} 出现 {count} 处定义（必须恰 1 处）: {definitions:?}"
            )),
        }
    }

    // 形状代数：标记文本只允许出现在 tensor_rules/。
    //
    // scope 只覆盖类型层（syntax / hir / typeck / mir / common）：runtime 与 value
    // 是值层，形状是运行期 usize 具体维度（compute_dag 的 matmul_shape_dag /
    // broadcast_shapes_dag 为执行期实际张量广播与缩并计算），与 typeck 的
    // DimExpr 符号代数在表示、依赖方向与产出（约束 vs 具体形状）上都不同源，
    // 属 runtime 独立职责；不得让 runtime 依赖 typeck。证据见
    // docs/core-kernel-contract.md §5.3。
    for file in &files {
        if file.rel.starts_with("src/runtime/") {
            continue;
        }
        let mut matched: Vec<&str> = Vec::new();
        for marker in SHAPE_ALGEBRA_MARKERS {
            if file.text.contains(marker) {
                matched.push(marker);
            }
        }
        if !matched.is_empty() && !file.rel.starts_with(SHAPE_ALGEBRA_HOME) {
            problems.push(format!(
                "形状代数标记 {:?} 只能位于 {SHAPE_ALGEBRA_HOME}，当前出现在 {}",
                matched, file.rel
            ));
        }
    }

    // 值层形状代数（ADR-runtime-value-shape）：执行期形状函数只在 compute_dag.rs；
    // 类型层入口只在 tensor_rules/；runtime 内部值层不得反向依赖 typeck。
    //
    // 这三条与上面的 shape-algebra 标记规则互补：标记规则保护「类型层标记不外溢」，
    // 这里保护「值层函数不被复制/搬走」以及「反向依赖不存在」。
    for needle in VALUE_SHAPE_FUNCTIONS {
        let definitions = definition_lines_containing(&files, needle);
        match definitions.as_slice() {
            [(path, line)] if path == VALUE_SHAPE_HOME => {
                println!("值层形状函数 {needle}: {path}:{line}");
            }
            [(path, line)] => problems.push(format!(
                "值层形状函数 {needle} 的唯一 home 必须是 {VALUE_SHAPE_HOME}，当前在 {path}:{line}"
            )),
            other => problems.push(format!(
                "值层形状函数 {needle} 必须恰 1 处定义（{VALUE_SHAPE_HOME}），当前 {} 处: {other:?}",
                other.len()
            )),
        }
    }
    for needle in TYPE_SHAPE_FUNCTIONS {
        let definitions = definition_lines_containing(&files, needle);
        if definitions.is_empty() {
            problems.push(format!(
                "类型层形状代数入口 {needle} 缺失（应定义在 {SHAPE_ALGEBRA_HOME}）"
            ));
            continue;
        }
        for (path, line) in definitions {
            if !path.starts_with(SHAPE_ALGEBRA_HOME) {
                problems.push(format!(
                    "类型层形状代数入口 {needle} 只能定义在 {SHAPE_ALGEBRA_HOME}，当前 {path}:{line}"
                ));
            }
        }
    }
    let mut runtime_typeck_edges = 0usize;
    for file in &files {
        if !(file.rel.starts_with("src/runtime/")) {
            continue;
        }
        for (offset, line) in file.text.lines().enumerate() {
            if code_before_comment(line).contains("use crate::typeck") {
                runtime_typeck_edges += 1;
                problems.push(format!(
                    "runtime 不得依赖 typeck（值层形状与类型层符号代数不同源）: {}:{}: {}",
                    file.rel,
                    offset + 1,
                    line.trim()
                ));
            }
        }
    }
    println!(
        "值层形状代数: 值层函数 {} 个（home {VALUE_SHAPE_HOME}）；类型层入口 {} 个（home {SHAPE_ALGEBRA_HOME}）；runtime->typeck 边 {runtime_typeck_edges} 条",
        VALUE_SHAPE_FUNCTIONS.len(),
        TYPE_SHAPE_FUNCTIONS.len()
    );

    assert!(
        problems.is_empty(),
        "单一事实源检查失败 {} 项：\n{}",
        problems.len(),
        problems.join("\n")
    );
}

// ======================================================================
// 规则五/六：文件预算 + runtime 只降不增
// ======================================================================

#[test]
fn file_budget_and_runtime_non_growth() {
    let files = src_files();
    let mut problems = Vec::new();

    // 单文件预算：核心组与中立层每文件有效行 <= 2000。
    let mut oversize = 0usize;
    for file in &files {
        let Some(group) = group_of(&file.rel) else {
            continue;
        };
        if !matches!(group, "syntax" | "hir" | "typeck" | "mir" | "common") {
            continue;
        }
        let lines = file.effective_lines();
        if lines > FILE_BUDGET_LINES {
            oversize += 1;
            problems.push(format!(
                "文件预算超限（目标 <= {FILE_BUDGET_LINES} 行）: {} 当前 {lines} 行",
                file.rel
            ));
        }
    }

    // runtime（含内部 value/value_ops）：逐文件只降不增，且不得出现未登记的新文件。
    let mut current_total = 0usize;
    let mut baseline_total = 0usize;
    let mut current_by_path: BTreeMap<&str, usize> = BTreeMap::new();
    for file in &files {
        if !(file.rel.starts_with("src/runtime/")) {
            continue;
        }
        current_by_path.insert(&file.rel, file.effective_lines());
    }
    let baseline_by_path: BTreeMap<&str, usize> = RUNTIME_BASELINE.iter().copied().collect();
    for (path, baseline) in &baseline_by_path {
        baseline_total += *baseline;
        let current = current_by_path.get(path).copied().unwrap_or(0);
        current_total += current;
        if current > *baseline {
            problems.push(format!(
                "runtime 文件只能减少不能增长: {path} 当前 {current} 行，基线 {baseline} 行"
            ));
        }
    }
    for path in current_by_path.keys() {
        if !baseline_by_path.contains_key(path) {
            problems.push(format!(
                "runtime 出现未登记基线的新文件: {path}（不增长原则要求先登记基线）"
            ));
        }
    }
    println!("runtime 有效行: 当前 {current_total}，基线 {baseline_total}（只降不增）");
    println!("核心四组超大文件: {oversize} 个（预算 {FILE_BUDGET_LINES} 行/文件）");

    assert!(
        problems.is_empty(),
        "预算检查失败 {} 项：\n{}",
        problems.len(),
        problems.join("\n")
    );
}

// ======================================================================
// 规则七/八/九：旧栈符号删除台账、迁移门禁删除、文档删除清单
// ======================================================================

/// 抽取契约文档中「立即删除清单」章节的正文（到下一个二级标题为止）。
fn delete_list_section(doc: &str) -> String {
    let Some(start) = doc.find(DELETE_LIST_HEADING) else {
        return String::new();
    };
    let body = &doc[start + DELETE_LIST_HEADING.len()..];
    let end = body.find("\n## ").unwrap_or(body.len());
    body[..end].to_string()
}

#[test]
fn legacy_stack_deletion_ledger() {
    let files = src_files();
    let mut problems = Vec::new();

    // 旧栈符号必须完全退出源码树。
    for symbol in LEGACY_SYMBOLS {
        let current: usize = files.iter().map(|file| file.count_lines_with(symbol)).sum();
        if current != 0 {
            problems.push(format!("旧栈符号 {symbol} 必须为 0，当前 {current} 行"));
        }
        println!("旧栈符号 {symbol}: 当前 {current} 行（严格 0）");
    }

    // 旧栈路径必须保持不存在。
    let mut remaining_paths = Vec::new();
    for rel in LEGACY_STACK_PATHS {
        if repo_path(rel).exists() {
            remaining_paths.push(*rel);
            problems.push(format!("旧栈路径必须保持不存在，仍存在: {rel}"));
        }
    }
    println!(
        "旧栈路径台账: {}/{} 项仍存在（严格目标 0）{:?}",
        remaining_paths.len(),
        LEGACY_STACK_PATHS.len(),
        remaining_paths
    );

    // 已删除的旧栈单项：立即严格断言不存在（hir_check.rs 等）。
    for rel in DELETED_LEGACY_SINGLE_FILES {
        if repo_path(rel).exists() {
            problems.push(format!(
                "已删除的旧栈文件被重新引入: {rel}（必须保持不存在）"
            ));
        }
    }
    println!(
        "已删除旧栈单项: {} 个确认不存在",
        DELETED_LEGACY_SINGLE_FILES.len()
    );

    // 旧迁移期对照门禁测试必须保持不存在。
    for rel in MIGRATION_GATE_TESTS {
        if repo_path(rel).exists() {
            problems.push(format!("旧迁移期对照门禁测试被重新引入: {rel}"));
        }
    }
    println!(
        "迁移期对照门禁: {} 个文件已确认不存在",
        MIGRATION_GATE_TESTS.len()
    );

    // 契约文档的删除清单必须列出旧栈符号、路径与动态代码删除项。
    let doc = read_text(CONTRACT_DOC);
    let section = delete_list_section(&doc);
    if section.is_empty() {
        problems.push(format!(
            "契约文档缺少删除清单章节 {DELETE_LIST_HEADING}（或章节为空）"
        ));
    }
    for needle in [
        "ParserV3",
        "MirWitness",
        "check_program_witnesses",
        "hir_check",
        "hir_hm",
        "src/typeck/hir_hm/",
        "src/lexer.rs",
        "src/parser.rs",
        "src/formatter.rs",
        "src/runtime/macros.rs",
        "src/cli/repl.rs",
        "src/parser_v3/",
        "src/mir/witness.rs",
        "src/mir/control/lower.rs",
        "src/typeck/check_mir.rs",
        "src/typeck/hm/",
        "src/typeck/hir_check.rs",
        "src/typeck/dispatch.rs",
        "src/lsp/providers/parsed_doc_v3.rs",
        "target/legacy-archive/",
        "源码树不保留",
        "tests/hir_hm_differential.rs",
    ] {
        if !section.contains(needle) {
            problems.push(format!("删除清单章节必须列出 {needle}（当前未列出）"));
        }
    }

    assert!(
        problems.is_empty(),
        "旧栈删除台账检查失败 {} 项：\n{}",
        problems.len(),
        problems.join("\n")
    );
}

// ======================================================================
// 规则十：锁死签名、API 表、文档章节一致性
// ======================================================================

/// 在全部 src 文件里查找探针文本。
fn code_contains(probe: &str) -> bool {
    src_files().iter().any(|file| file.text.contains(probe))
}

fn normalized_code_fragment(fragment: &str) -> String {
    fragment
        .lines()
        .map(code_before_comment)
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn braced_item_body<'a>(source: &'a str, marker: &str) -> Option<&'a str> {
    let item_start = source.find(marker)?;
    let open = item_start + source[item_start..].find('{')?;
    let bytes = source.as_bytes();
    let mut depth = 0usize;
    for (offset, byte) in bytes.iter().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(&source[open + 1..offset]);
                }
            }
            _ => {}
        }
    }
    None
}

fn struct_field_shape(field: &str) -> (&'static str, String) {
    let normalized = normalized_code_fragment(field);
    if let Some(public) = normalized.strip_prefix("pub ") {
        ("pub", public.to_string())
    } else {
        ("private", normalized)
    }
}

fn hir_lower_error_source_problems(source: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(struct_body) = braced_item_body(source, "pub struct HirLowerError") else {
        return vec!["HirLowerError struct body not found".to_string()];
    };
    let actual_fields: Vec<(&'static str, String)> = struct_body
        .split(',')
        .map(struct_field_shape)
        .filter(|(_, field)| !field.is_empty())
        .collect();
    let expected_fields: Vec<(&'static str, String)> = HIR_LOWER_ERROR_FIELDS
        .iter()
        .map(|(visibility, field)| (*visibility, (*field).to_string()))
        .collect();
    if actual_fields != expected_fields {
        problems.push(format!(
            "HirLowerError fields drifted: expected {expected_fields:?}, got {actual_fields:?}"
        ));
    }

    let Some(impl_body) = braced_item_body(source, "impl HirLowerError") else {
        problems.push("HirLowerError inherent impl not found".to_string());
        return problems;
    };
    let actual_methods: Vec<String> = impl_body
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            trimmed.starts_with("pub fn ").then(|| {
                trimmed
                    .split_once('{')
                    .map_or(trimmed, |(signature, _)| signature.trim())
                    .to_string()
            })
        })
        .collect();
    if actual_methods != HIR_LOWER_ERROR_PUBLIC_METHODS {
        problems.push(format!(
            "HirLowerError public methods drifted: expected {:?}, got {actual_methods:?}",
            HIR_LOWER_ERROR_PUBLIC_METHODS
        ));
    }

    let normalized = normalized_code_fragment(source);
    for trait_impl in HIR_LOWER_ERROR_TRAIT_IMPLS {
        if !normalized.contains(trait_impl) {
            problems.push(format!("HirLowerError missing trait impl: {trait_impl}"));
        }
    }
    problems
}

#[test]
fn hir_lower_error_public_shape_matches_source_and_contract() {
    let source = read_text("src/hir/error.rs");
    let doc = read_text(CONTRACT_DOC);
    let mut problems = hir_lower_error_source_problems(&source);
    for signature in LOCKED_SIGNATURES
        .iter()
        .filter(|signature| signature.contains("HirLowerError"))
    {
        if !doc.contains(signature) {
            problems.push(format!("契约缺少 HirLowerError 公共形状: {signature}"));
        }
    }

    let drifted = source.replacen("pub fn diagnostic(&self)", "fn diagnostic(&self)", 1);
    assert!(
        hir_lower_error_source_problems(&drifted)
            .iter()
            .any(|problem| problem.contains("public methods drifted")),
        "structural guard must detect HirLowerError method visibility drift"
    );
    assert!(
        problems.is_empty(),
        "HirLowerError 契约漂移:\n{}",
        problems.join("\n")
    );
}

#[test]
fn locked_signatures_and_apis_match_doc() {
    let doc = read_text(CONTRACT_DOC);
    let mut problems = Vec::new();

    for section in REQUIRED_DOC_SECTIONS {
        if !doc.contains(section) {
            problems.push(format!("契约文档缺少章节: {section}"));
        }
    }

    // 锁死签名必须逐字出现在文档里。
    for signature in LOCKED_SIGNATURES {
        if !doc.contains(signature) {
            problems.push(format!("契约文档缺少锁死签名原文: {signature}"));
        }
    }
    println!("锁死签名: 文档已收录 {} 条", LOCKED_SIGNATURES.len());

    // API 表：在指定目标文件的生产代码（遮蔽注释、字符串与测试项）中校验探针与契约状态。
    for api in LOCKED_APIS {
        let target_code = production_code(&read_text(api.target_file));
        if !target_code.contains(api.code_probe) {
            problems.push(format!(
                "API {} 的源码探针未命中目标文件 {}: {}",
                api.name, api.target_file, api.code_probe
            ));
        }
        if !doc.contains(&format!("已定稿：{}", api.name)) {
            problems.push(format!(
                "API {} 已定稿，但文档缺少「已定稿：{}」标注（状态表必须同步）",
                api.name, api.name
            ));
        }
        if !doc.contains(api.target_file) {
            problems.push(format!(
                "API {} 的 target_file 未写进契约状态表: {}",
                api.name, api.target_file
            ));
        }
    }
    println!("API 表: {} 条全部为已定稿", LOCKED_APIS.len());

    // 缺口清零：契约不得再出现 FIXME 行、未落地项登记或未勾选的完成判据，
    // 也不得再出现「过渡实现」状态（parse_hir 已定稿）。
    for forbidden in ["FIXME(", "未实现项登记", "过渡实现："] {
        if doc.contains(forbidden) {
            problems.push(format!("契约文档仍含未落地标记 {forbidden:?}"));
        }
    }
    let unchecked = doc.matches("- [ ]").count();
    if unchecked != 0 {
        problems.push(format!(
            "契约第 11 节仍有 {unchecked} 条未勾选的完成判据（缺口未清零）"
        ));
    }
    println!("缺口清单: FIXME/未实现项登记 0 条，未勾选判据 0 条");

    // R3-3: macros expand once over owned HIR before typechecking/lowering.
    if !production_code(&read_text("src/macro/expand.rs")).contains("pub fn expand_macros(") {
        problems.push("src/macro/expand.rs 缺少真实的 expand_macros 生产实现".to_string());
    }
    for forbidden in [
        "Value::Macro",
        "FunctionKind::Macro",
        "GlobalKind::Macro",
        "ControlInst::RegisterMacro",
        "BuiltinFnId::Macroexpand",
        "CallAction::MacroExpand",
        "schedule_macroexpand",
        "\"macroexpand\"",
    ] {
        if code_contains(forbidden) {
            problems.push(format!("运行期宏符号仍存在: {forbidden}"));
        }
    }
    let mut macro_evidence_missing = 0usize;
    for (rel, needle) in MACRO_COMPILE_TIME_EVIDENCE {
        let path = repo_path(rel);
        if !path.is_file() || !read_text(rel).contains(needle) {
            macro_evidence_missing += 1;
            problems.push(format!(
                "编译期卫生宏缺少测试证据: {rel} 必须包含 {needle:?}"
            ));
        }
    }
    for rel in MACRO_FIXTURES {
        if !repo_path(rel).is_file() {
            macro_evidence_missing += 1;
            problems.push(format!("编译期宏 e2e fixture 缺失: {rel}"));
        }
    }
    println!(
        "宏展开阶段: owned-HIR 实现存在；运行期宏符号 0；测试证据 {}/{} 项齐备",
        MACRO_COMPILE_TIME_EVIDENCE.len() + MACRO_FIXTURES.len() - macro_evidence_missing,
        MACRO_COMPILE_TIME_EVIDENCE.len() + MACRO_FIXTURES.len()
    );

    assert!(
        problems.is_empty(),
        "文档-代码一致性检查失败 {} 项：\n{}",
        problems.len(),
        problems.join("\n")
    );
}

#[test]
fn production_module_graph_precedes_root_cst_hir() {
    let pipeline = read_text("src/pipeline.rs");
    for function in ["compile_source_with_options", "check_source_with_options"] {
        let marker = format!("pub fn {function}(");
        let body = braced_item_body(&pipeline, &marker)
            .unwrap_or_else(|| panic!("production pipeline function missing: {function}"));
        let graph = body
            .find("resolve_module_graph(")
            .unwrap_or_else(|| panic!("{function} must resolve the module graph"));
        for root_parse in [
            "parse_source_to_hir(",
            "parse_green_with_source_id(",
            "parse_hir_from_cst(",
        ] {
            if let Some(parse) = body.find(root_parse) {
                assert!(
                    graph < parse,
                    "{function} constructs root CST/HIR before ModuleGraph resolution: {root_parse}"
                );
            }
        }
        let root_bind = body
            .find("bind_root_program(&hir)")
            .unwrap_or_else(|| panic!("{function} must bind root HIR after graph resolution"));
        let root_parse = body
            .find("parse_source_to_hir(source)")
            .unwrap_or_else(|| panic!("{function} must parse root source after graph resolution"));
        assert!(
            graph < root_parse && root_parse < root_bind,
            "{function} must order ModuleGraph -> root CST/HIR -> root binding"
        );
    }
    let compile_diag = braced_item_body(&pipeline, "pub fn compile_source_with_diagnostics(")
        .unwrap_or_else(|| panic!("compile_source_with_diagnostics missing"));
    assert!(
        compile_diag.contains("compile_source_with_options("),
        "compile_source_with_diagnostics must delegate to the options-aware pipeline entrypoint"
    );
    let check_source = braced_item_body(&pipeline, "pub fn check_source(")
        .unwrap_or_else(|| panic!("check_source missing"));
    assert!(
        check_source.contains("check_source_with_options("),
        "locked check_source must delegate to check_source_with_options"
    );
    let compile_source = braced_item_body(&pipeline, "pub fn compile_source(")
        .unwrap_or_else(|| panic!("compile_source missing"));
    assert!(
        compile_source.contains("compile_source_with_diagnostics("),
        "locked compile_source must delegate to compile_source_with_diagnostics"
    );

    let bundle = read_text("src/cli/bundle.rs");
    let collector = braced_item_body(&bundle, "fn collect_import_sources(")
        .unwrap_or_else(|| panic!("bundle import collector missing"));
    assert!(
        collector.contains("discover_module_imports(source)"),
        "bundle collection must use lexical module discovery"
    );
    for root_parse in [
        "pipeline::import_paths(",
        "parse_source_to_hir(",
        "parse_green_with_source_id(",
        "parse_hir_from_cst(",
        "parse_hir_with_source_id(",
    ] {
        assert!(
            !collector.contains(root_parse),
            "bundle collection must not construct root CST/HIR before ModuleGraph resolution: {root_parse}"
        );
    }
    let package = braced_item_body(&bundle, "pub(crate) fn compile_package(")
        .unwrap_or_else(|| panic!("bundle compile_package entrypoint missing"));
    let collect = package
        .find("collect_import_sources(")
        .unwrap_or_else(|| panic!("compile_package must collect import sources"));
    let compile = package
        .find("crate::pipeline::compile_source(")
        .unwrap_or_else(|| panic!("compile_package must compile through the production pipeline"));
    assert!(
        collect < compile,
        "mora build must collect lexical import sources before root compilation"
    );

    let graph = read_text("src/typeck/modules/graph.rs");
    assert!(
        !graph.contains("root_hir: &HirProgram"),
        "ModuleGraph::resolve must not require an already-built root HIR"
    );
}

#[test]
fn bytecode_version_matches_codec() {
    assert_eq!(BYTECODE_VERSION, 8);
    assert_eq!(
        BYTECODE_VERSION,
        mora::mir::control::codec::BYTECODE_VERSION,
        "architecture guard and codec must agree on the MORABC02 wire version"
    );
}

fn contains_retired_allow_declaration(source: &str) -> bool {
    let code = mask_non_code(source);
    let bytes = code.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if !is_ident_byte(bytes[index]) {
            index += 1;
            continue;
        }

        let start = index;
        while index < bytes.len() && is_ident_byte(bytes[index]) {
            index += 1;
        }
        if !matches!(&code[start..index], "const" | "static") {
            continue;
        }

        let name_start = skip_whitespace(bytes, index);
        let mut name_end = name_start;
        while name_end < bytes.len() && is_ident_byte(bytes[name_end]) {
            name_end += 1;
        }
        if &code[name_start..name_end] == "ALLOW" {
            return true;
        }
    }
    false
}

#[test]
fn retired_allow_declarations_are_detected_across_whitespace_and_comments() {
    for source in [
        "const\nALLOW: bool = true;",
        "const/* retired */ALLOW: bool = true;",
        "static\nALLOW: bool = true;",
        "static/* retired */ALLOW: bool = true;",
    ] {
        assert!(
            contains_retired_allow_declaration(source),
            "missed retired allow declaration: {source:?}"
        );
    }
}

#[test]
fn retired_allow_detection_requires_an_exact_declaration_identifier() {
    for source in [
        "const DEPENDENCY_ALLOWLIST: &[(&str, &[&str])] = &[];",
        "static DEPENDENCY_ALLOWLIST: &[(&str, &[&str])] = &[];",
        "const ALLOWED: bool = true;",
        "static ALLOWED: bool = true;",
        "// const ALLOW: bool = true;",
        "/* static ALLOW: bool = true; */",
        "const TEXT: &str = \"const ALLOW\";",
    ] {
        assert!(
            !contains_retired_allow_declaration(source),
            "false retired allow declaration: {source:?}"
        );
    }
}

#[test]
fn frontend_v2_structural_invariants_hold_without_phase_state() {
    let guard = read_text("tests/core_architecture_guard.rs");
    let contract = read_text(CONTRACT_DOC);
    for source in [&guard, &contract] {
        for forbidden in [
            concat!("CURRENT", "_PHASE"),
            concat!("CUTOVER", "_COMPLETE"),
            concat!("struct ", "Allow"),
            concat!("allow", "_for"),
            concat!("allow", "_phase_error"),
        ] {
            assert!(
                !source.contains(forbidden),
                "retired phase scaffolding remains: {forbidden}"
            );
        }
        assert!(
            !contains_retired_allow_declaration(source),
            "retired allow declaration remains"
        );
    }

    let files = src_files();
    let dependency_violations = dependency_allowlist_hits(&files);
    assert!(
        dependency_violations.is_empty(),
        "dependency whitelist must have no unlisted edges, unknown layers, production test-support edges, or cycles: {}",
        dependency_violations
            .iter()
            .map(|hit| format!("{} {}: {}", hit.rule, hit.path, hit.sample))
            .collect::<Vec<_>>()
            .join("\n")
    );

    assert_eq!(BYTECODE_VERSION, 8);
    assert_eq!(
        BYTECODE_VERSION,
        mora::mir::control::codec::BYTECODE_VERSION
    );
    let codec = read_text("src/mir/control/codec/mod.rs");
    assert!(codec.contains("if version != BYTECODE_VERSION"));
    assert!(repo_path("tests/fixtures/r2_3_ssa_equivalence_v6.morac").is_file());
    assert!(repo_path("tests/fixtures/r5_ssa_equivalence_v7.morac").is_file());
    assert!(
        read_text("tests/bytecode_v7.rs")
            .contains("fn v8_roundtrips_and_v6_v7_are_rejected_before_decode")
    );

    let common_results = read_text("src/common/results.rs");
    assert!(common_results.contains("pub struct TypeckResults"));
    for forbidden in ["use crate::hir", "use crate::typeck"] {
        assert!(!common_results.contains(forbidden), "{forbidden}");
    }
    let result_definitions = definition_lines_containing(&files, "pub struct TypeckResults");
    assert_eq!(result_definitions.len(), 1, "{result_definitions:?}");
    assert_eq!(result_definitions[0].0, "src/common/results.rs");
    assert!(
        files.iter().any(|file| {
            file.rel.starts_with("src/typeck/")
                && file.text.contains("TypeckResults::with_arena(")
                && file.text.contains("insert_expr_type_id(")
        }),
        "typeck must produce neutral conclusions"
    );
    let lower = read_text("src/mir/control/lower/mod.rs");
    assert!(lower.contains("results: &TypeckResults"));
    assert!(lower.contains("ProgramLowerer::new(results)"));
    assert!(!lower.contains("use crate::typeck"));

    assert!(production_code(&read_text("src/macro/expand.rs")).contains("pub fn expand_macros("));
    for forbidden in [
        "Value::Macro",
        "FunctionKind::Macro",
        "GlobalKind::Macro",
        "ControlInst::RegisterMacro",
        "BuiltinFnId::Macroexpand",
        "CallAction::MacroExpand",
        "schedule_macroexpand",
        "\"macroexpand\"",
    ] {
        assert!(
            !code_contains(forbidden),
            "runtime macro path remains: {forbidden}"
        );
    }

    let runtime = read_text("src/runtime/vm/mod.rs");
    assert!(runtime.contains("Arc<ControlProgram>"));
    assert!(runtime.contains("with_precompiled_modules"));
    for forbidden in [
        "SourceCompiler",
        "SourceCompileMode",
        "with_source_compiler",
        "execute_program_with_compiler",
        "run_main_task_with_compiler",
        "compile_repl_chunk",
        "compile_eval_source",
        "Value::Code",
        "preserve_globals_at_exit",
        "BuiltinFnId::Eval",
        "BuiltinFnId::Quote",
        "BuiltinFnId::Read",
        "ControlInst::Quasiquote",
        "eval_quasiquote",
    ] {
        assert!(
            !code_contains(forbidden),
            "dynamic source/code-data path remains: {forbidden}"
        );
    }

    for path in LEGACY_STACK_PATHS
        .iter()
        .chain(DELETED_LEGACY_SINGLE_FILES)
        .chain(MIGRATION_GATE_TESTS)
    {
        assert!(
            !repo_path(path).exists(),
            "deleted legacy path remains: {path}"
        );
    }
    for symbol in LEGACY_SYMBOLS {
        assert_eq!(
            files
                .iter()
                .map(|file| file.count_lines_with(symbol))
                .sum::<usize>(),
            0,
            "legacy symbol remains: {symbol}"
        );
    }
}

#[test]
fn symbol_id_and_symbol_table_have_single_home_in_common_ids() {
    let files = src_files();
    for file in &files {
        assert_eq!(
            file.count_lines_with("SymId"),
            0,
            "duplicate SymId remains in {}",
            file.rel
        );
    }
    let defs = definition_lines_containing(&files, "pub struct SymbolTable");
    assert_eq!(defs.len(), 1, "expected 1 SymbolTable definition: {defs:?}");
    assert_eq!(defs[0].0, "src/common/ids.rs");
}

#[test]
fn ir_global_meta_and_compiled_pattern_use_symbol_id_not_raw_strings() {
    let ir_mod = read_text("src/mir/control/ir/mod.rs");
    let global_meta = braced_item_body(&ir_mod, "pub struct GlobalMeta")
        .expect("pub struct GlobalMeta definition");
    assert!(
        !global_meta.contains("String"),
        "GlobalMeta must not carry raw String symbol names:\n{global_meta}"
    );
    assert!(
        global_meta.contains("pub name_sym: SymbolId"),
        "GlobalMeta must identify its name via SymbolId:\n{global_meta}"
    );
    let compiled_pat = braced_item_body(&ir_mod, "pub enum CompiledPattern")
        .expect("pub enum CompiledPattern definition");
    let bad_lines: Vec<&str> = compiled_pat
        .lines()
        .map(|line| code_before_comment(line).trim())
        .filter(|line| line.contains("String") && *line != "String(String),")
        .collect();
    assert!(
        bad_lines.is_empty(),
        "CompiledPattern must carry SymbolId for symbol names, not String (only literal String(String) allowed): {bad_lines:?}"
    );
    for marker in [
        "required: Vec<(SymbolId, CompiledPattern)>",
        "ty_sym: SymbolId",
        "enum_sym: Option<SymbolId>",
        "variant_sym: SymbolId",
        "name_sym: SymbolId",
        "fields: Vec<(SymbolId, CompiledPattern)>",
    ] {
        assert!(
            compiled_pat.contains(marker),
            "CompiledPattern missing interned SymbolId field `{marker}`"
        );
    }
}

#[test]
fn production_typeck_uses_bidirectional_core_only() {
    assert!(
        !repo_path("src/typeck/hir_hm").exists(),
        "legacy hir_hm checker directory must be deleted"
    );
    let elaborate = read_text("src/typeck/elaborate.rs");
    assert!(
        elaborate.contains("crate::typeck::core::"),
        "src/typeck/elaborate.rs must call crate::typeck::core"
    );
    assert!(
        !elaborate.contains("hir_hm"),
        "src/typeck/elaborate.rs must not reference hir_hm"
    );
    let mod_hir = read_text("src/typeck/modules/hir.rs");
    assert!(
        mod_hir.contains("crate::typeck::core::check_module"),
        "src/typeck/modules/hir.rs must call crate::typeck::core::check_module"
    );
    for file in src_files() {
        assert_eq!(
            file.count_lines_with("hir_hm"),
            0,
            "production source {} must not reference hir_hm",
            file.rel
        );
    }
}

#[test]
fn l3002_density_config_routes_through_pipeline_and_cli_only() {
    let pipeline = read_text("src/pipeline.rs");
    for required in [
        "pub use crate::typeck::lint::any_density::{AnyDensityConfig, AnyLintError};",
        "pub struct CompileOptions",
        "pub opt: OptLevel,",
        "pub any_density: AnyDensityConfig,",
        "pub module_path: Option<String>,",
        "pub fn check_source_with_options(",
        "pub fn compile_source_with_options(",
    ] {
        assert!(
            pipeline.contains(required),
            "pipeline facade missing L3002 integration symbol: {required}"
        );
    }
    let density = read_text("src/typeck/lint/any_density.rs");
    for required in [
        "pub fn from_file(",
        "fn count_hir_explicit_any(",
        "fn lint_hir_any_density(",
    ] {
        assert!(
            density.contains(required),
            "any_density missing L3002 integration function: {required}"
        );
    }
    let elaborate = read_text("src/typeck/elaborate.rs");
    for required in [
        "lint_hir_any_density",
        "elaborate_with_density_config",
        "elaborate_with_graph_and_density_config",
    ] {
        assert!(
            elaborate.contains(required),
            "elaborate missing L3002 density wiring: {required}"
        );
    }
    let main_text = read_text("src/main.rs");
    assert!(
        main_text.contains("--any-density-config"),
        "CLI help/dispatch must document and accept --any-density-config"
    );
    let main_code = production_code(&main_text);
    for required in [
        "AnyDensityConfig::from_file",
        "check_source_with_options",
        "compile_source_with_options",
    ] {
        assert!(
            main_code.contains(required),
            "CLI composition root missing L3002 flag wiring: {required}"
        );
    }
    assert!(
        !main_code.contains("mora::typeck") && !main_code.contains("crate::typeck"),
        "CLI must route L3002 through the pipeline facade, never import typeck directly"
    );
    let document = read_text("src/lsp/document.rs");
    assert!(
        document.contains("analyze_graph_module_for_lsp") && document.contains("analyze_for_lsp"),
        "LSP document analysis must consume typeck L3002 diagnostics"
    );
    let lsp_server = read_text("src/lsp/server.rs");
    assert!(
        lsp_server.contains("tree.hir_diagnostics"),
        "LSP diagnostics must surface warning diagnostics from the analysis snapshot"
    );
}

#[test]
fn module_parse_error_matches_adr_4_2_and_no_module_syntax_error_remains() {
    let files = src_files();
    let defs = definition_lines_containing(&files, "pub struct ModuleParseError");
    assert_eq!(
        defs.len(),
        1,
        "expected 1 ModuleParseError definition: {defs:?}"
    );
    assert_eq!(defs[0].0, "src/typeck/modules/graph.rs");
    for file in &files {
        assert_eq!(
            file.count_lines_with("ModuleSyntaxError"),
            0,
            "renamed ModuleSyntaxError remains in {}",
            file.rel
        );
    }
}

#[test]
fn typeck_results_stores_interned_ids_and_l3002_is_wired() {
    let results = read_text("src/common/results.rs");
    for required in [
        "arena: TypeArena",
        "symbols: SymbolTable",
        "HashMap<K, TypeId>",
        "HashMap<K, EffectRowId>",
    ] {
        assert!(
            results.contains(required),
            "TypeckResults must store interned IDs ({required})"
        );
    }
    let pipeline = read_text("src/pipeline.rs");
    assert!(pipeline.contains("AnyDensityConfig"));
    let main_rs = read_text("src/main.rs");
    assert!(main_rs.contains("--any-density-config"));
}
