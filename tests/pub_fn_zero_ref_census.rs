//! v0.104.6 D386 —— 全仓 **`pub fn` 零引用普查**：「完整但未接入」的库能力有多少
//!
//! 「功能未接通」是本会话最常见的结论类型（D346 `xform` / D356 / D360
//! `orchestrate loop` / D361 `IndexAssign` / D363 / D385）。
//! 但那些都是**个案** —— 本轮做**全仓普查**，把这类结论一次性量化。
//!
//! ## 普查方法
//!
//! `#[allow(dead_code)]` 全仓 **0 处** —— 编译器视角没有死代码
//! （`pub` 项本来就不算 dead）。所以只能**人工判调用链**：
//! 对每个 `pub fn`，数它在全仓 `src/` 出现几次；只出现 1 次 ⇒ 只有定义、零引用。
//!
//! ## D386 原始快照（v0.104.6）：815 个 `pub fn` 里 **37 个**零引用
//!
//! 按模块分组：
//!
//! | 模块 | 零引用数 | 代表 |
//! |---|---|---|
//! | `value.rs` / `value/list.rs` | 6 | `is_exported` / `is_moved` / `reversed` / `sorted_by_key` / `to_mut_vec` / `into_value` |
//! | `typeck/` | 7 | `is_empty_union` / `enter_scope` / `exit_scope` / `push_scope` / `pop_scope` / `fresh_closure` / `is_builtin_type_name` |
//! | `pregel/` + `trace_collector/` | 6 | `with_step_timeout` / `set_otel_endpoint` / `metrics_json` |
//! | `mir/` + `flow.rs` + `orchestrate_dag/` | 8 | `run_with_signal_cached` / `label_index` / `is_pipe_method` |
//! | **历史** `interpreter/` + `tea/` + `toolplane/` | 6 | `save_checkpoint` / `dispatch_many` / `shared_default_registry` |
//!
//! ⚠ 上表含**已被删除**的历史模块（`interpreter/` 等，见 AGENTS.md §0.6
//! Wave 1/2 的编译器瘦身），**不再反映当前源码树** —— 保留它只作历史记录。
//!
//! ## 当前实测（2026-11-26，P6-1 收尾重测）：535 个 `pub fn` 里 **22 个**零引用
//!
//! | 模块 | 零引用数 | 代表 |
//! |---|---|---|
//! | `typeck/`（`mod.rs` + `hm/env.rs`） | 7 | `is_empty_union` / `enter_scope` / `exit_scope` / `push_scope` / `pop_scope` / `is_builtin_type_name` / `from_span_with_detail` |
//! | `value.rs` / `value/list.rs` | 5 | `is_moved` / `is_borrowed_mut` / `into_value` / `sorted_by_key` / `to_mut_vec` |
//! | `runtime/`（`scheduler.rs` / `core.rs` / `autograd.rs` / `vm/continuation.rs`） | 5 | `spawn_mora_task` / `fiber_stats` / `with_fs_root` / `active_tape_id` / `cell_key` |
//! | `common/` + `error.rs` | 3 | `is_buffer` / `at_line` / `from_type_errors` |
//! | `flow.rs` | 2 | `is_pipe_method` / `literal_to_value_static` |
//!
//! 口径：普查按**名字**去重（`pub fn` 行 642 条 → 唯一名字 535 个）。
//!
//! ### P6-1 的**二次分类**（本文件既定契约：超上界 ⇒ 重做分类）
//!
//! P6-1（Perceus / FBIP 所有权转移与零拷贝原地复用）落地后 `pub fn` 总数
//! 从 **515 涨到 538**，突破原上界 520。分类结论：新增的 23 个 public API
//! 里**只有 2 个零引用**，且都不是「库 API 备用」，而是本次变更自身的遗留，
//! 故**删除**而非保留：
//!
//! | 删除项 | 位置 | 原因 |
//! |---|---|---|
//! | `as_hashmap` | `value/dict.rs` | 与 `Deref<Target = HashMap>` 完全重复，零调用 |
//! | `is_unique` | `value/dict.rs` + `value/list.rs` | 零调用；唯一性判定已在 `set_owned` / `push_owned` 内部以 `Arc::get_mut` 实现 |
//! | `eval_binary_tracked` | `flow.rs` | 被 P6-1 的 `eval_binary_fbip` 取代后零调用，留下即是重复路径 |
//!
//! 删除后：**535 个 `pub fn` 里 22 个零引用**，与 P6-1 之前的基线**完全相同**
//! —— P6-1 净增 20 个 public API 名称，**零引用集合零变化**（全部已接线）。
//!
//! ### P6-2 的**复核**（SciLean 符号自动微分 `TensorComputeDag` 与多输出执行）
//!
//! P6-2 落地后 `pub fn` 唯一名字由 **539 涨到 544**（净增 5 个：`autodiff`、`autodiff_checkpointed`、
//! `log_softmax`、`output_count`、`run_multi`），均已完整接线（在 `src/` 内各被引用 8~44 次），
//! 零引用集合保持 **22 个完全不变**；上界收紧抬至 **550**。
//!
//! ⚠ 普查按**名字**计数，同名方法会互相遮蔽（`Dict::is_unique` 与
//! `List::is_unique` 合并成一个名字）。故「零引用」判定**必须逐个核实调用点**，
//! 不能只看名字计数 —— 本次删除 3 项即靠逐点核实得出。
//!
//! ## 抽查结论：全是**库 API 备用**，不是「写残的半成品」
//!
//! - `is_moved(&self) -> bool { matches!(self, Binding::Moved) }` —— 语义完整
//! - `reversed(&self) -> List { let mut v = self.to_vec(); … }` —— 完整实现
//! - `to_mut_vec` 带着**解释性注释**（不可变 list 语义下如何取回可改副本）
//! - `is_empty_union` 判 `Type::Union(m) if m.is_empty()` —— 完整
//!
//! ⇒ 属 D385 建立的**三层**分层里的「底层实现 + 上层无入口」，
//! **不是** D361 那种「定义了但零调用」的真死代码。
//!
//! **判定：全部保留，不擅动。**
//! 库 API 备用是正常设计（未来接线、或给下游用）；
//! 删掉它们的风险高于收益。
//!
//! ⚠ 该判定只适用于**既有**库 API。本次变更**自己引入**的零调用 public API
//! 不适用 —— 新代码不该带着「以后再说」的钩子交付（AGENTS.md §0）。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// 递归收集 `src/` 下所有 `.rs`。
fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

fn src_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

/// 全仓 `pub fn` 名字 → (文件相对路径, 全仓出现次数)。
fn pub_fn_census() -> BTreeMap<String, (String, usize)> {
    let mut files = Vec::new();
    collect(&src_root(), &mut files);
    let mut sources = Vec::new();
    for p in &files {
        sources.push(fs::read_to_string(p).unwrap_or_default());
    }
    let all: String = sources.join("\n");

    let mut out = BTreeMap::new();
    for (i, p) in files.iter().enumerate() {
        let rel = p
            .strip_prefix(src_root())
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/");
        for line in sources[i].lines() {
            let t = line.trim();
            let Some(rest) = t.strip_prefix("pub fn ") else {
                continue;
            };
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if name.is_empty() {
                continue;
            }
            let n = all.matches(&name).count();
            out.insert(name, (rel.clone(), n));
        }
    }
    out
}

/// **普查规模**：`pub fn` 总数落在 `[250, 825]`（P6-1/P6-2 补齐 Perceus/FBIP 与符号自动微分公开原语，
/// 树架构 Stage C/C1 新增无损 CST 基座，R1-1 增加中立前端契约，R1-6 增加唯一公开的 v2 CST 入口后）。
///
/// 低于下界说明抽样的源码树变了；高于上界说明**新增了大量 public API**，
/// 应重新做一次「零引用」分类。
///
/// v0.110.1 时上界是 520（当时实测 515）。P6-1 清理到 535（后期收尾 539），上界提到 540；
/// P6-2 净增 5 个已接线 public API（544，零引用保持 22 不变），上界相应提到 550 —— 保持
/// 「超界即触发重新分类」的紧箍咒，而不是把上界一路放宽。
///
/// 树架构 Stage C/C1–C4（v0.113.0）新增 `src/syntax/`（无损词法 / 绿红树 / 解析器 / 格式化 / 增量重解析）public fn，
/// Stage B/B1 新增 `src/hir/`（身份/溯源/卫生作用域/节点树）后B2 补齐借用遍历器与 clone_reidentified 后总数 586，上界提到 **590**。零引用计数未变，
/// 依据本文件「超界即重新分类」的约定：零引用基线仍落在 `[20, 60]` 内。
#[test]
fn d386_pub_fn_census_scale_is_stable() {
    let c = pub_fn_census();
    // C2a 基线上调 650 -> 700：单一编译管线落地带来新的公开入口
    // （`pipeline::*`、`typeck::elaborate::*`、`typeck::modules::*`、
    // `typeck::methods` facade、`tensor_rules` 容器广播规则、
    // `runtime::vm` 的编译器注入 API）。实测总数 667。
    // Foundation #1 基线上调 700 -> 720：一等 `bytes`（`value/bytes.rs` 与
    // `runtime/builtins/bytes.rs`）新增 41 个已接线 public API，实测总数 708。
    // R1-1 adds three unique neutral-frontend API names (`primary`, `secondary`,
    // and `line_column`). Fix Round 1 adds `try_new` and `line_column_range`;
    // they are complete contract entry points covered by `tests/common_contracts.rs`.
    // The measured census is now 725, within the enforced [250, 730] bound.
    // R1-5 adds the owned NodeId/NodeIdRef boundary, TypeAst parsing, HIR walking,
    // source-aware HirSpan anchors, and diagnostic-free TypedHirProgram construction.
    // These entry points are wired through HIR lowering, pipeline/LSP, or contract tests;
    // the measured census is now 736, so the upper bound moves to 740.
    // R1-6 adds exactly one public name: `syntax::parse_green_v2`. The formatter consumes
    // the v2 lexical contract (`//` + `/* */` comments, `--` = two unary minus), and the
    // formatter contract tests are separate crates that must observe the very CST
    // `format_document` consumes, so this single entry point cannot be `pub(crate)`.
    // Its companions (`tokenize_v2`, `tokenize_v2_with_errors`, `parse_v2`) are
    // crate-internal and are therefore not counted. Measured census: 741.
    // R2-3 Fix Round 1 adds two test-support entry points: `elaborate_lenient`
    // for the conformance matrix's real lowering stage and
    // `clear_lowering_method_effect_row` for key-level fail-closed probes.
    // Both are wired through contract tests; measured census: 747.
    // R2-7 adds 25 unique public names for the reviewed Any census/ledger,
    // configurable density policy, and structured lint errors. They are the
    // external contract surface consumed by `tests/any_policy.rs`; the measured
    // census is 772 and the zero-reference baseline remains unchanged.
    // R3-3 adds the public compile-time macro entry point and its HIR identity,
    // scope, span, and clone helpers. The measured census is 777; the new API
    // names are wired through `tests/macro_hygiene.rs` and the production pipeline.
    // R4-2 adds 14 unique public names for the read-only LSP analysis snapshot,
    // per-module cache, and observable formatter build counter, while removing
    // the three obsolete request-time HIR collectors. The measured census is 787;
    // the new API is wired through `tests/lsp_no_reparse.rs` and `tests/lsp_incremental.rs`.
    // R4-3 Fix Round 1 measures 791 after the frontend v2 corpus migration; subsequent
    // dependency-whitelist and neutral-error convergence reached 800 at the Phase 6 anchor.
    // Phase 6 P6-1 adds 9 audited neutral contract API names required by ADR §4.1, §6.2,
    // and OD-4 Option A (`SymbolTable::from_names` and `TypeArena::{intern,resolve}_{shape,
    // device,effect_row,nominal}`), all exercised by `tests/common_contracts.rs` and
    // `tests/type_arena.rs` ahead of P6-2/P6-3/P6-12 production wiring. Measured census: 809
    // (zero-ref in `src/`: 46, within [20, 60]); upper bound moves tightly from 800 to 810.
    // Phase 6 P6-2 adds 11 audited neutral contract API names on `common::results::TypeckResults`
    // required by ADR §4.1, §6.2, and OD-4 Option A (`with_arena`, `arena`, `arena_mut`,
    // `symbols`, `symbols_mut`, `resolve_type`, `resolve_symbol`, `expr_type_id`, `binding_id`,
    // `fn_return_type_id`, `expr_effect_id`), all wired in `src/` (2..360 refs each) and covered
    // by `tests/typeck_results_contract.rs`; wiring also consumes 5 P6-1 `TypeArena` methods in
    // `src/`, reducing zero-ref in `src/` from 46 to 41 (within [20, 60]). Measured census: 820;
    // upper bound moves tightly from 810 to 825.
    // Phase 6 P6-10 adds 3 audited module-aware core entry points
    // (`check_program_with_modules`, `check_program_with_imported`, `check_module`) required
    // by ADR §6.1 and §2.2, all wired in production by the P6-11 cutover in
    // `src/typeck/elaborate.rs` and `src/typeck/modules/hir.rs`. Measured census: 826;
    // upper bound moves tightly from 825 to 830.
    assert!(
        (250..=830).contains(&c.len()),
        "`pub fn` 总数 {} 超出 [250, 830] —— 源码树结构变了？",
        c.len()
    );
}

/// **零引用的 `pub fn` 数量**落在 `[20, 60]`。
///
/// 这是「完整但未接入」的量化基线。突破上界说明**新增了一批未接线的库能力**
/// （值得逐个看）；跌破下界说明大批能力**被接上了**（好消息）。
///
/// P6-1 收尾实测 **22** —— 与 P6-1 之前的基线相同：本次变更**未新增任何**
/// 零引用 public API（新增的 20 个名字全部已接线）。
#[test]
fn d386_zero_reference_pub_fn_count_is_bounded() {
    let c = pub_fn_census();
    let zero: Vec<&String> = c
        .iter()
        .filter(|(_, (_, n))| *n <= 1)
        .map(|(k, _)| k)
        .collect();
    assert!(
        (20..=60).contains(&zero.len()),
        "零引用 `pub fn` = {} 个，超出 [20, 60]。\
         清单：{:?}",
        zero.len(),
        zero
    );
}

/// **几个代表性条目**确实零引用（钉住具体事实，而非总数）。
#[test]
fn d386_representative_zero_reference_functions() {
    let c = pub_fn_census();
    for name in [
        // D385 确认过的「底层齐全、上层无入口」
        "is_moved",
        "is_borrowed_mut",
        "into_value",
        "is_buffer",
        "is_macro_generated",
        // typeck; R3-5 wires is_empty_union through trait coherence.
        "from_span_with_detail",
        "enter_scope",
        "exit_scope",
    ] {
        let Some((rel, n)) = c.get(name) else {
            panic!("`pub fn {name}` 不在普查结果里 —— 源码树可能变了（被删或改名）");
        };
        assert!(
            *n <= 1,
            "`{name}`（{rel}）现在全仓出现 {n} 次 —— 它**已被接入**了，\
             请重新分类（可能是好改动，也可能是新暴露的未接线 API）"
        );
    }
}

/// **`#[allow(dead_code)]` 保持 0 处**。
///
/// 若将来有人用 `#[allow(dead_code)]` 压掉新警告，
/// 编译器视角的死代码就会**静默** —— 本条守住这个信号。
#[test]
fn d386_no_dead_code_allow_attributes() {
    let mut files = Vec::new();
    collect(&src_root(), &mut files);
    let mut hits = Vec::new();
    for p in &files {
        let s = fs::read_to_string(p).unwrap_or_default();
        if s.contains("#[allow(dead_code)]") {
            hits.push(
                p.strip_prefix(src_root())
                    .unwrap_or(p)
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    assert!(
        hits.is_empty(),
        "出现 `#[allow(dead_code)]` 于 {hits:?} —— 编译器视角的死代码会**静默**，\
         本判据的「零引用普查」将失去交叉验证能力"
    );
}
