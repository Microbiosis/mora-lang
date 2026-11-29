//! 核心内核架构守卫（单一 cutover 阶段）。
//!
//! 本文件是 docs/core-kernel-contract.md 的可执行化身：只读源码文本，不依赖任何
//! 外部 crate，也不改动 src/。全部规则的目标状态都是「干净」的：
//! - 依赖矩阵：禁止边命中数目标 0；
//! - 旧栈符号：ParserV3 / MirWitness / check_program_witnesses / hir_check 出现数目标 0；
//! - 单一事实源：数据模型 / 求解器 / 形状代数只允许位于指定 home；
//! - 单文件预算：核心四组每文件有效行 <= 2000；runtime 与 value 只降不增；
//! - 迁移期对照门禁：tests/ 下 9 个过渡门禁文件必须不存在
//!
//! 旧栈（parser_v3 / mir::witness / typeck::check_mir / typeck::hm / dispatch /
//! lsp::parsed_doc_v3）已在 v0.113.0 C2b 从源码树删除；本守卫中旧栈符号基线全部为 0、
//! 旧栈路径全部按「必须不存在」严格断言。
//!
//! CUTOVER_COMPLETE = true（本轮结构收口完成）：
//! 1. 数据模型 home：Type / ShapeType / DeviceType / TypeVarId / DimExpr / DimOp
//!    / EffectRow / TypeHint 的定义唯一落在 src/common/types/，算法在
//!    src/typeck/model/；hir / mir / runtime 只依赖 common::types，不再依赖 typeck；
//! 2. 单文件预算：hir/lower.rs / mir/control/{ir,codec}.rs / typeck/hir_hm/mod.rs
//!    已按职责拆分为多个文件，核心四组每文件有效行 <= 2000；
//! 3. 依赖矩阵、旧栈符号/路径、迁移期对照门禁全部严格清零，ALLOW 为空。
//!
//! 值层形状计算（runtime/compute_dag.rs）属 runtime 独立职责，不在 shape-algebra
//! 规则的 scope 内；归属证据见 docs/core-kernel-contract.md §5.3。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// 单一阶段名：本仓不再有多阶段编号。ALLOW 条目的 phase 只能是这个值。
const CURRENT_PHASE: &str = "cutover";

/// cutover 是否已完成：true = 严格口径。
///
/// 严格口径下：ALLOW 必须为空、旧栈符号计数严格 0、旧栈路径必须不存在、依赖禁止边
/// 目标 0、数据模型唯一位于 src/common/、核心四组单文件有效行 <= 2000。
const CUTOVER_COMPLETE: bool = true;

/// 契约文档路径（相对仓库根）。
const CONTRACT_DOC: &str = "docs/core-kernel-contract.md";

// ======================================================================
// 允许清单：只允许登记「当前真实存在、必须在 cutover 内清零」的基线项。
// ======================================================================

/// 一条允许项：规则名 + 违规定位（文件路径；旧栈符号规则用符号名）+ 阶段。
struct Allow {
    rule: &'static str,
    path: &'static str,
    phase: &'static str,
}

const ALLOW: &[Allow] = &[];
// CUTOVER_COMPLETE = true 后允许清单必须为空：上面 13 条已逐条修复（数据模型迁
// src/common/types/、四个超大文件拆分、依赖边清零、Tensor 形状代数归属核实），
// 每条对应的源码事实都已落到目标状态，本清单不再保留任何基线项。
/// 旧栈符号的实测基线（出现行数）：C2b 删除后全部为 0。
///
/// 基线即目标 0：非 CUTOVER_COMPLETE 分支断言「当前 <= 基线」，基线为 0 时等价于
/// 严格 0（旧栈符号不允许以任何形式回到 src/）。
const LEGACY_SYMBOL_BASELINE: &[(&str, usize)] = &[
    ("ParserV3", 0),
    ("MirWitness", 0),
    ("check_program_witnesses", 0),
    ("hir_check", 0),
];

/// 旧栈路径台账（与 target/legacy-archive/MANIFEST.md 的 23 文件一一对应，目录按目录记）。
///
/// 除 src/typeck/hir_check.rs 已删除外，其余在 C2 切换提交中一次性删除；
/// src/mir/control/lower.rs 依赖 lower_typed 接管后才能删（见 contract §8）。
/// 非 CUTOVER_COMPLETE 时只打印仍存在的项，CUTOVER_COMPLETE 后严格断言全部不存在。
const LEGACY_STACK_PATHS: &[&str] = &[
    "src/parser_v3",
    "src/mir/witness.rs",
    "src/mir/control/lower.rs",
    "src/typeck/check_mir.rs",
    "src/typeck/hm",
    "src/typeck/dispatch.rs",
    "src/lsp/providers/parsed_doc_v3.rs",
];

/// 已删除的旧栈单项（严格断言不存在；不参与上面的待删台账）。
const DELETED_LEGACY_SINGLE_FILES: &[&str] = &["src/typeck/hir_check.rs"];

/// 迁移期对照门禁测试：cutover 完成后这些文件必须不存在。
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
    ("src/runtime/autograd.rs", 2096),
    ("src/runtime/autograd_higher_order.rs", 1535),
    ("src/runtime/builtins/exec.rs", 708),
    ("src/runtime/builtins/file.rs", 450),
    ("src/runtime/builtins/impls.rs", 795),
    ("src/runtime/builtins/linalg.rs", 388),
    ("src/runtime/builtins/math.rs", 356),
    ("src/runtime/builtins/method.rs", 706),
    ("src/runtime/builtins/mod.rs", 84),
    ("src/runtime/builtins/numeric.rs", 108),
    ("src/runtime/builtins/registry.rs", 162),
    ("src/runtime/builtins/stats.rs", 378),
    ("src/runtime/builtins/traits.rs", 292),
    ("src/runtime/compute_dag.rs", 5660),
    ("src/runtime/compute_dag/autodiff.rs", 1209),
    ("src/runtime/compute_dag/checkpoint.rs", 327),
    ("src/runtime/compute_dag/flash_bwd.rs", 305),
    ("src/runtime/core.rs", 400),
    ("src/runtime/distributed.rs", 1644),
    ("src/runtime/effect_data.rs", 142),
    ("src/runtime/fbip.rs", 114),
    ("src/runtime/fs.rs", 415),
    ("src/runtime/gpu/cuda.rs", 4131),
    ("src/runtime/gpu/kernel_compiler.rs", 4061),
    ("src/runtime/gpu/metal.rs", 2836),
    ("src/runtime/gpu/mod.rs", 254),
    ("src/runtime/gpu/vulkan.rs", 3151),
    ("src/runtime/gpu/vulkan_spirv.rs", 3344),
    ("src/runtime/io_driver/epoll.rs", 158),
    ("src/runtime/io_driver/kqueue.rs", 144),
    ("src/runtime/io_driver/mod.rs", 296),
    ("src/runtime/io_driver/wsapoll.rs", 110),
    ("src/runtime/kv_cache.rs", 1368),
    ("src/runtime/memory_pool.rs", 352),
    ("src/runtime/mod.rs", 43),
    ("src/runtime/native_jit.rs", 2442),
    ("src/runtime/profiler.rs", 314),
    ("src/runtime/random.rs", 317),
    ("src/runtime/reactor.rs", 676),
    ("src/runtime/scheduler.rs", 2305),
    ("src/runtime/simd_kernels.rs", 1186),
    ("src/runtime/tls/mod.rs", 658),
    ("src/runtime/tls/openssl.rs", 1115),
    ("src/runtime/tls/pem.rs", 263),
    ("src/runtime/tls/schannel.rs", 1683),
    ("src/runtime/vm/builtins.rs", 5439),
    ("src/runtime/vm/continuation.rs", 865),
    ("src/runtime/vm/engine.rs", 3944),
    ("src/runtime/vm/loans.rs", 187),
    ("src/runtime/vm/mod.rs", 205),
    ("src/runtime/vm/value_ops.rs", 247),
    ("src/runtime/vm/value_ops/pattern.rs", 253),
    ("src/value/dict.rs", 141),
    ("src/value/display.rs", 314),
    ("src/value/list.rs", 623),
    ("src/value/tensor.rs", 4322),
    ("src/value/tensor/normalization.rs", 532),
];

/// 数据模型的单一 home（cutover 目标目录）。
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
/// 形状代数标记：出现位置只能落在 SHAPE_ALGEBRA_HOME 或 ALLOW 中。
const SHAPE_ALGEBRA_MARKERS: &[&str] = &["broadcast_tensor_shapes", "contract_dim", "matmul_shape"];

// ======================================================================
// 锁死签名与 API 计划表（文档-代码一致性）
// ======================================================================

/// 锁死签名：文档必须逐字包含这些行（单行规范化形式，便于文本断言）。
const LOCKED_SIGNATURES: &[&str] = &[
    "pub type VirtualModules = HashMap<String, String>;",
    "pub fn parse_hir(source: &str, ids: &mut NodeIdGen, modules: Option<&VirtualModules>) -> MoraResult<HirProgram>;",
    "pub fn expand_hir_macros(hir: HirProgram, ids: &mut NodeIdGen) -> MoraResult<HirProgram>;",
    "pub fn elaborate(hir: HirProgram, modules: Option<&VirtualModules>) -> Result<TypedHirProgram, Vec<TypeError>>;",
    "pub fn elaborate_for_lsp(hir: &HirProgram, modules: Option<&VirtualModules>) -> AnalysisSnapshot;",
    "pub fn lower_typed(typed: &TypedHirProgram) -> MoraResult<ControlProgram>;",
    "pub struct CompiledProgram { pub typed_hir: TypedHirProgram, pub control: ControlProgram, pub modules: Vec<(String, CompiledModule)> }",
    "pub fn compile_source(source: &str, modules: Option<&VirtualModules>, opt: OptLevel) -> MoraResult<CompiledProgram>;",
];

/// API 当前实现状态。PresentFinal 在锁死签名真正落地后才会被构造（当前无此项），
/// 保留该分支是为了让状态表能表达「已定稿」，因此对本守卫允许暂未构造。
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApiStatus {
    /// 过渡实现已存在，锁死签名未落地。
    PresentTransitional,
    /// 锁死签名已落地。
    PresentFinal,
    /// 尚未实现（文档 FIXME 清单必须列出）。
    Absent,
}

struct PlannedApi {
    name: &'static str,
    target_file: &'static str,
    status: ApiStatus,
    /// 代码存在性探针：能在 src/ 文本里找到即视为已实现。
    code_probe: &'static str,
}

const PLANNED_APIS: &[PlannedApi] = &[
    PlannedApi {
        name: "VirtualModules",
        target_file: "src/typeck/modules/mod.rs",
        status: ApiStatus::PresentFinal,
        code_probe: "pub type VirtualModules",
    },
    PlannedApi {
        name: "parse_hir",
        target_file: "src/hir/lower.rs",
        status: ApiStatus::PresentTransitional,
        code_probe: "pub fn parse_hir(",
    },
    PlannedApi {
        name: "expand_hir_macros",
        target_file: "src/hir/macros.rs",
        status: ApiStatus::Absent,
        code_probe: "pub fn expand_hir_macros(",
    },
    PlannedApi {
        name: "elaborate",
        target_file: "src/typeck/elaborate.rs",
        status: ApiStatus::PresentFinal,
        code_probe: "pub fn elaborate(",
    },
    PlannedApi {
        name: "elaborate_for_lsp",
        target_file: "src/typeck/elaborate.rs",
        status: ApiStatus::PresentFinal,
        code_probe: "pub fn elaborate_for_lsp(",
    },
    PlannedApi {
        name: "lower_typed",
        target_file: "src/mir/control/lower/typed/mod.rs",
        status: ApiStatus::PresentFinal,
        code_probe: "pub fn lower_typed(",
    },
    PlannedApi {
        name: "CompiledProgram",
        target_file: "src/pipeline.rs",
        status: ApiStatus::PresentFinal,
        code_probe: "pub struct CompiledProgram",
    },
    PlannedApi {
        name: "compile_source",
        target_file: "src/pipeline.rs",
        status: ApiStatus::PresentFinal,
        code_probe: "pub fn compile_source(",
    },
];

/// 契约文档必须具备的章节标题（防文档被裁剪后守卫失去依据）。
const REQUIRED_DOC_SECTIONS: &[&str] = &[
    "## 1. 契约地位与阶段",
    "## 2. 唯一执行管线（7 段 + owner）",
    "## 3. 锁死签名",
    "## 4. 依赖方向 DAG",
    "## 5. 单一事实源所有权表",
    "## 6. 10 范式矩阵",
    "## 7. 规模预算",
    "## 8. 本阶段立即删除清单",
    "## 9. 验证命令",
    "## 10. 性能与门禁基线",
    "## 11. cutover 完成判据",
];

/// 删除清单章节的标题（守卫从该标题起抽取到下一个二级标题）。
const DELETE_LIST_HEADING: &str = "## 8. 本阶段立即删除清单";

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
// ALLOW 查询与策略
// ======================================================================

fn allow_for(rule: &str, path: &str) -> Option<&'static Allow> {
    ALLOW
        .iter()
        .find(|allow| allow.rule == rule && allow.path == path)
}

fn allow_phase_error(allow: &Allow) -> Option<String> {
    if allow.phase == CURRENT_PHASE {
        None
    } else {
        Some(format!(
            "ALLOW 条目 rule={} path={} 的 phase 只能是 {CURRENT_PHASE}，当前是 {}",
            allow.rule, allow.path, allow.phase
        ))
    }
}

/// 规则名是否属于「依赖矩阵」规则集（用于未使用条目检查）。
fn is_dependency_rule(rule: &str) -> bool {
    DEPENDENCY_FORBIDDEN.iter().any(|(source, targets)| {
        targets
            .iter()
            .any(|target| format!("{source}->{target}") == rule)
    })
}

// ======================================================================
// 规则一：依赖矩阵（禁止边目标 0）
// ======================================================================

/// (来源分组, 禁止的目标分组)。目标 "mir::control" 只禁止该子模块。
const DEPENDENCY_FORBIDDEN: &[(&str, &[&str])] = &[
    ("typeck", &["mir::control"]),
    ("mir", &["typeck", "parser_v3"]),
    ("runtime", &["syntax", "hir", "typeck", "parser_v3"]),
    ("hir", &["typeck"]),
    ("syntax", &["hir", "typeck", "mir", "runtime", "lsp", "cli"]),
    (
        "common",
        &["syntax", "hir", "typeck", "mir", "runtime", "lsp", "cli"],
    ),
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

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// 从 use 行的 crate:: 路径解析出目标分组键（可能一行多条）。
///
/// 支持的形态：use crate::a::b; / use crate::{a, b::c}; / pub use crate::a::{b, c};
/// 目标键规则：第一段 + （当第一段是 mir 且第二段是 control 时）mir::control。
fn crate_use_target_keys(line: &str) -> Vec<String> {
    // 先去掉行注释：注释里的依赖描述不是真实依赖边。
    let line = code_before_comment(line);
    // 只扫描 use 语句（含 pub use / 函数内 use）；代码里的全限定路径不是依赖边。
    if !line.contains("use crate::") {
        return Vec::new();
    }
    let bytes = line.as_bytes();
    let needle = b"crate::";
    let mut keys = Vec::new();
    let mut index = 0usize;
    while index + needle.len() <= bytes.len() {
        if &bytes[index..index + needle.len()] != needle {
            index += 1;
            continue;
        }
        let mut cursor = index + needle.len();
        if cursor < bytes.len() && bytes[cursor] == b'{' {
            // 分组导入：逐个顶层成员取第一段。
            cursor += 1;
            let mut depth = 1usize;
            let mut member_start = cursor;
            while cursor < bytes.len() && depth > 0 {
                match bytes[cursor] {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            push_member_keys(&line[member_start..cursor], &mut keys);
                            break;
                        }
                    }
                    b',' if depth == 1 => {
                        push_member_keys(&line[member_start..cursor], &mut keys);
                        member_start = cursor + 1;
                    }
                    _ => {}
                }
                cursor += 1;
            }
            index = cursor;
            continue;
        }
        // 普通路径：取第一段与第二段。
        let first_start = cursor;
        while cursor < bytes.len() && is_ident_byte(bytes[cursor]) {
            cursor += 1;
        }
        let first = &line[first_start..cursor];
        if first.is_empty() {
            index += needle.len();
            continue;
        }
        let mut second = "";
        if cursor + 2 <= bytes.len() && &bytes[cursor..cursor + 2] == b"::" {
            let second_start = cursor + 2;
            let mut end = second_start;
            while end < bytes.len() && is_ident_byte(bytes[end]) {
                end += 1;
            }
            second = &line[second_start..end];
        }
        keys.push(target_key(first, second));
        index = cursor;
    }
    keys
}

fn push_member_keys(member: &str, keys: &mut Vec<String>) {
    let member = member.trim();
    if member.is_empty() {
        return;
    }
    let bytes = member.as_bytes();
    let mut cursor = 0usize;
    while cursor < bytes.len() && is_ident_byte(bytes[cursor]) {
        cursor += 1;
    }
    let first = &member[..cursor];
    if first.is_empty() {
        return;
    }
    let mut second = "";
    if cursor + 2 <= bytes.len() && &bytes[cursor..cursor + 2] == b"::" {
        let start = cursor + 2;
        let mut end = start;
        while end < bytes.len() && is_ident_byte(bytes[end]) {
            end += 1;
        }
        second = &member[start..end];
    }
    keys.push(target_key(first, second));
}

fn target_key(first: &str, second: &str) -> String {
    if first == "mir" && second == "control" {
        "mir::control".to_string()
    } else {
        first.to_string()
    }
}

struct DependencyHit {
    rule: String,
    path: String,
    count: usize,
    sample: String,
}

/// 扫描全部 src 文件的 use crate:: 边，返回禁止边的命中（按 rule+path 聚合）。
fn dependency_hits(files: &[SourceFile]) -> Vec<DependencyHit> {
    let mut hits: BTreeMap<(String, String), (usize, String)> = BTreeMap::new();
    for file in files {
        let Some(source_group) = group_of(&file.rel) else {
            continue;
        };
        let Some(targets) = DEPENDENCY_FORBIDDEN
            .iter()
            .find(|(group, _)| *group == source_group)
            .map(|(_, targets)| *targets)
        else {
            continue;
        };
        for (offset, line) in file.text.lines().enumerate() {
            for key in crate_use_target_keys(line) {
                if !targets.contains(&key.as_str()) {
                    continue;
                }
                let rule = format!("{source_group}->{key}");
                let entry = hits
                    .entry((rule.clone(), file.rel.clone()))
                    .or_insert((0, String::new()));
                entry.0 += 1;
                if entry.1.is_empty() {
                    entry.1 = format!("{}:{}: {}", file.rel, offset + 1, line.trim());
                }
            }
        }
    }
    hits.into_iter()
        .map(|((rule, path), (count, sample))| DependencyHit {
            rule,
            path,
            count,
            sample,
        })
        .collect()
}

fn check_allow_entries() -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
    for allow in ALLOW {
        if let Some(error) = allow_phase_error(allow) {
            problems.push(error);
        }
        if !seen.insert((allow.rule, allow.path)) {
            problems.push(format!(
                "ALLOW 条目重复: rule={} path={}",
                allow.rule, allow.path
            ));
        }
    }
    problems
}

#[test]
fn allow_list_only_contains_cutover_entries() {
    let mut problems = check_allow_entries();
    if CUTOVER_COMPLETE && !ALLOW.is_empty() {
        problems.push(format!(
            "cutover 已完成（CUTOVER_COMPLETE = true）时 ALLOW 必须清空，当前仍有 {} 条",
            ALLOW.len()
        ));
    }
    println!(
        "ALLOW 条目数：{}（phase 只允许 {CURRENT_PHASE}{}）",
        ALLOW.len(),
        if CUTOVER_COMPLETE {
            "；cutover 已完成，目标 0"
        } else {
            "；切换提交前有效"
        }
    );
    for allow in ALLOW {
        println!(
            "  ALLOW {} {} phase={}",
            allow.rule, allow.path, allow.phase
        );
    }
    assert!(
        problems.is_empty(),
        "允许清单不合法：\n{}",
        problems.join("\n")
    );
}

#[test]
fn dependency_matrix_has_no_unallowed_edges() {
    let files = src_files();
    let hits = dependency_hits(&files);
    let mut problems = Vec::new();
    let mut used_allows: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut rule_hits: BTreeMap<String, (usize, usize)> = BTreeMap::new();

    for hit in &hits {
        let entry = rule_hits.entry(hit.rule.clone()).or_insert((0, 0));
        entry.0 += hit.count;
        match allow_for(&hit.rule, &hit.path) {
            Some(allow) => {
                if let Some(error) = allow_phase_error(allow) {
                    problems.push(error);
                }
                used_allows.insert((allow.rule, allow.path));
                entry.1 += 1;
            }
            None => problems.push(format!(
                "依赖矩阵违规（目标 0，未登记 ALLOW）: rule={} path={} 命中 {} 次，例如 {}",
                hit.rule, hit.path, hit.count, hit.sample
            )),
        }
    }

    // 未使用 / 多余的依赖规则 ALLOW 必须删除（剩余命中为 0 时规则自动变为严格 0）。
    for allow in ALLOW.iter().filter(|allow| is_dependency_rule(allow.rule)) {
        if !used_allows.contains(&(allow.rule, allow.path)) {
            problems.push(format!(
                "ALLOW 条目已过期（该文件当前无此项违规，请删除）: rule={} path={}",
                allow.rule, allow.path
            ));
        }
    }

    println!("依赖矩阵命中基线（目标 0）：");
    for (rule, (hits, allowed)) in &rule_hits {
        println!("  规则 {rule}: 命中 {hits} 次，ALLOW 文件 {allowed} 个");
    }
    if rule_hits.is_empty() {
        println!("  全部禁止边命中 0：依赖矩阵已严格达标");
    }

    assert!(
        problems.is_empty(),
        "依赖矩阵检查失败 {} 项：\n{}",
        problems.len(),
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

    // 数据模型：各恰 1 处定义，且只能位于 DATA_MODEL_HOME（否则需 ALLOW）。
    for pattern in DATA_MODEL_TYPES {
        let definitions = definition_lines(&files, pattern);
        let label = pattern.trim();
        match definitions.len() {
            1 => {
                let (path, line) = &definitions[0];
                if !path.starts_with(DATA_MODEL_HOME) {
                    match allow_for("data-model-home", path) {
                        Some(allow) => {
                            if let Some(error) = allow_phase_error(allow) {
                                problems.push(error);
                            }
                            println!(
                                "数据模型 {label}: 定义在 {path}:{line}（cutover 内迁往 {DATA_MODEL_HOME}）"
                            );
                        }
                        None => problems.push(format!(
                            "数据模型 {label} 必须定义在 {DATA_MODEL_HOME}，当前在 {path}:{line} 且未登记 ALLOW"
                        )),
                    }
                } else {
                    println!("数据模型 {label}: {path}:{line}");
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

    // HM 求解器：各恰 1 处定义，且不得留在旧 hm/（否则需 ALLOW）。
    let mut solver_allows_used: BTreeSet<(&str, &str)> = BTreeSet::new();
    for pattern in SOLVER_FUNCTIONS {
        let definitions = definition_lines_containing(&files, pattern);
        let label = pattern.trim();
        match definitions.len() {
            1 => {
                let (path, line) = &definitions[0];
                if path.starts_with(SOLVER_LEGACY_PREFIX) {
                    match allow_for("solver-legacy-home", path) {
                        Some(allow) => {
                            if let Some(error) = allow_phase_error(allow) {
                                problems.push(error);
                            }
                            solver_allows_used.insert((allow.rule, allow.path));
                            println!(
                                "求解器 {label}: 定义在 {path}:{line}（cutover 内迁出 {SOLVER_LEGACY_PREFIX}）"
                            );
                        }
                        None => problems.push(format!(
                            "求解器 {label} 不得定义在 {SOLVER_LEGACY_PREFIX}，当前 {path}:{line} 且未登记 ALLOW"
                        )),
                    }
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
    for allow in ALLOW
        .iter()
        .filter(|allow| allow.rule == "solver-legacy-home")
    {
        if !solver_allows_used.contains(&(allow.rule, allow.path)) {
            problems.push(format!(
                "solver-legacy-home ALLOW 条目已过期（请删除）: path={}",
                allow.path
            ));
        }
    }

    // 形状代数：标记文本只允许出现在 tensor_rules/（否则需 ALLOW）。
    //
    // scope 只覆盖类型层（syntax / hir / typeck / mir / common）：runtime 与 value
    // 是值层，形状是运行期 usize 具体维度（compute_dag 的 matmul_shape_dag /
    // broadcast_shapes_dag 为执行期实际张量广播与缩并计算），与 typeck 的
    // DimExpr 符号代数在表示、依赖方向与产出（约束 vs 具体形状）上都不同源，
    // 属 runtime 独立职责；不得让 runtime 依赖 typeck。证据见
    // docs/core-kernel-contract.md §5.3。
    let mut marker_allows_used: BTreeSet<(&str, &str)> = BTreeSet::new();
    for file in &files {
        if file.rel.starts_with("src/runtime/") || file.rel.starts_with("src/value/") {
            continue;
        }
        let mut matched: Vec<&str> = Vec::new();
        for marker in SHAPE_ALGEBRA_MARKERS {
            if file.text.contains(marker) {
                matched.push(marker);
            }
        }
        if matched.is_empty() {
            continue;
        }
        if file.rel.starts_with(SHAPE_ALGEBRA_HOME) {
            continue;
        }
        match allow_for("shape-algebra-home", &file.rel) {
            Some(allow) => {
                if let Some(error) = allow_phase_error(allow) {
                    problems.push(error);
                }
                marker_allows_used.insert((allow.rule, allow.path));
                println!(
                    "形状代数标记 {:?}: {}（cutover 内清出 {SHAPE_ALGEBRA_HOME}）",
                    matched, file.rel
                );
            }
            None => problems.push(format!(
                "形状代数标记 {:?} 只能位于 {SHAPE_ALGEBRA_HOME}，当前出现在 {} 且未登记 ALLOW",
                matched, file.rel
            )),
        }
    }
    for allow in ALLOW
        .iter()
        .filter(|allow| allow.rule == "shape-algebra-home")
    {
        if !marker_allows_used.contains(&(allow.rule, allow.path)) {
            problems.push(format!(
                "shape-algebra-home ALLOW 条目已过期（请删除）: path={}",
                allow.path
            ));
        }
    }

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

    // 单文件预算：核心四组（syntax / hir / typeck / mir）每文件有效行 <= 2000。
    let mut budget_allows_used: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut oversize = 0usize;
    for file in &files {
        let Some(group) = group_of(&file.rel) else {
            continue;
        };
        if !matches!(group, "syntax" | "hir" | "typeck" | "mir") {
            continue;
        }
        let lines = file.effective_lines();
        if lines <= FILE_BUDGET_LINES {
            if allow_for("file-budget", &file.rel).is_some() {
                problems.push(format!(
                    "file-budget ALLOW 条目已过期（{} 当前 {} 行 <= 预算）：请删除",
                    file.rel, lines
                ));
            }
            continue;
        }
        oversize += 1;
        match allow_for("file-budget", &file.rel) {
            Some(allow) => {
                if let Some(error) = allow_phase_error(allow) {
                    problems.push(error);
                }
                budget_allows_used.insert((allow.rule, allow.path));
                println!("超大文件（cutover 内拆分）: {} {} 行", file.rel, lines);
            }
            None => problems.push(format!(
                "文件预算超限（目标 <= {FILE_BUDGET_LINES} 行）: {} 当前 {} 行且未登记 ALLOW",
                file.rel, lines
            )),
        }
    }
    for allow in ALLOW.iter().filter(|allow| allow.rule == "file-budget") {
        if !budget_allows_used.contains(&(allow.rule, allow.path)) {
            // 允许项指向的文件可能已删除（拆分完成），同样视为过期。
            problems.push(format!(
                "file-budget ALLOW 条目失效（文件已达标或不存在，请删除）: path={}",
                allow.path
            ));
        }
    }

    // runtime / value：逐文件只降不增，且不得出现未登记的新文件。
    let mut current_total = 0usize;
    let mut baseline_total = 0usize;
    let mut current_by_path: BTreeMap<&str, usize> = BTreeMap::new();
    for file in &files {
        if !(file.rel.starts_with("src/runtime/") || file.rel.starts_with("src/value/")) {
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
                "runtime/value 文件只能减少不能增长: {path} 当前 {current} 行，基线 {baseline} 行"
            ));
        }
    }
    for path in current_by_path.keys() {
        if !baseline_by_path.contains_key(path) {
            problems.push(format!(
                "runtime/value 出现未登记基线的新文件: {path}（不增长原则要求先登记基线）"
            ));
        }
    }
    println!("runtime/value 有效行: 当前 {current_total}，基线 {baseline_total}（只降不增）");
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

    // 旧栈符号：C2b 已删除，基线全 0 ⇒ 严格 0（任何回涨都判失败）。
    for entry in LEGACY_SYMBOL_BASELINE {
        let (symbol, baseline) = *entry;
        let current: usize = files.iter().map(|file| file.count_lines_with(symbol)).sum();
        if current != 0 {
            problems.push(format!(
                "旧栈符号 {symbol} 必须为 0（旧栈已在 C2b 删除），当前 {current} 行"
            ));
        }
        println!("旧栈符号 {symbol}: 当前 {current} 行（基线 {baseline}，严格 0）");
    }

    // 旧栈路径台账：CUTOVER_COMPLETE 前只打印仍存在的项，之后严格断言全部不存在。
    // 旧栈路径：C2b 已删除 ⇒ 严格断言不存在（不再依赖 CUTOVER_COMPLETE 两级口径）。
    let mut remaining_paths = Vec::new();
    for rel in LEGACY_STACK_PATHS {
        if repo_path(rel).exists() {
            remaining_paths.push(*rel);
            problems.push(format!("旧栈路径必须已删除（C2b 已完成），仍存在: {rel}"));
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

    // 迁移期对照门禁测试必须已删除（lead 已删除；残留即报告）。
    for rel in MIGRATION_GATE_TESTS {
        if repo_path(rel).exists() {
            problems.push(format!(
                "迁移期对照门禁测试未被删除（单一 cutover 阶段不允许保留）: {rel}"
            ));
        }
    }
    println!(
        "迁移期对照门禁: {} 个文件已确认不存在",
        MIGRATION_GATE_TESTS.len()
    );

    // 契约文档的立即删除清单必须列出四个旧栈符号与旧栈模块。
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
// 规则十：锁死签名、API 计划表、文档章节一致性
// ======================================================================

/// 在全部 src 文件里查找探针文本。
fn code_contains(probe: &str) -> bool {
    src_files().iter().any(|file| file.text.contains(probe))
}

#[test]
fn locked_signatures_and_planned_apis_match_doc() {
    let doc = read_text(CONTRACT_DOC);
    let mut problems = Vec::new();

    if !doc.contains(CURRENT_PHASE) {
        problems.push(format!("契约文档必须声明 CURRENT_PHASE = {CURRENT_PHASE}"));
    }
    if !doc.contains("CUTOVER_COMPLETE") {
        problems.push("契约文档必须声明守卫的两级口径 CUTOVER_COMPLETE".to_string());
    }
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

    // API 计划表：状态与代码存在性必须一致；未实现项必须在文档 FIXME 清单里。
    for api in PLANNED_APIS {
        let present = code_contains(api.code_probe);
        match api.status {
            ApiStatus::PresentTransitional => {
                if !present {
                    problems.push(format!(
                        "API {} 标记为过渡实现，但源码探针未命中: {}",
                        api.name, api.code_probe
                    ));
                }
                if !doc.contains(&format!("过渡实现：{}", api.name)) {
                    problems.push(format!(
                        "API {} 已实现，但文档缺少「过渡实现：{}」标注（状态表必须同步）",
                        api.name, api.name
                    ));
                }
            }
            ApiStatus::PresentFinal => {
                if !present {
                    problems.push(format!(
                        "API {} 标记为已定稿，但源码探针未命中: {}",
                        api.name, api.code_probe
                    ));
                }
                if !doc.contains(&format!("已定稿：{}", api.name)) {
                    problems.push(format!(
                        "API {} 已定稿，但文档缺少「已定稿：{}」标注（状态表必须同步）",
                        api.name, api.name
                    ));
                }
            }
            ApiStatus::Absent => {
                if present {
                    problems.push(format!(
                        "API {} 标记为未实现，但源码已存在（探针命中 {}）；\
                         落地后必须把状态改为 PresentFinal 并更新文档",
                        api.name, api.code_probe
                    ));
                }
                let fixme = format!(
                    "FIXME({CURRENT_PHASE}): {} -> {}",
                    api.name, api.target_file
                );
                if !doc.contains(&fixme) {
                    problems.push(format!("契约文档缺少未实现 API 的 FIXME 行: {fixme}"));
                }
            }
        }
    }
    let absent = PLANNED_APIS
        .iter()
        .filter(|api| api.status == ApiStatus::Absent)
        .count();
    println!(
        "API 计划表: 已实现 {} 条，未实现 {} 条（FIXME 清单已登记）",
        PLANNED_APIS.len() - absent,
        absent
    );

    assert!(
        problems.is_empty(),
        "文档-代码一致性检查失败 {} 项：\n{}",
        problems.len(),
        problems.join("\n")
    );
}
