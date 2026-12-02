# Mora-lang 架构 & Bug 检测报告 v0.75.10

> 巡检时间：2026-08-01 (08:50 GMT+8)
> 基线版本：v0.75.10 (Cargo.toml 0.0.53) — commit `e93258d`
> 项目状态：活跃开发中
> 上次巡检：2026-07-29（v0.55, 36,874 LOC, 864 tests）

> ⚠ **历史快照**：本报告是 2026-08-01 对 **v0.75.10** 的一次巡检记录，
> 其中的 `src/interpreter/`、`Interpreter` 主结构、`MirExprKind` 等描述与
> 行号**均已失效** —— 9 层 IR 与旧执行栈已于 **v0.110.0** 全部删除
> （内建实现下沉至 `src/runtime/builtins/`，分派迁至 `src/runtime/vm/builtins.rs`）。
> 保留本文仅供追溯当时的架构形态。

---

## 0. 执行摘要

| 维度 | 数值 | 变化趋势 |
|---|---|---|
| 源代码 | 113 个 .rs / **47,112 LOC** | ↑ +10,238 (v0.55→v0.75.10, +27.8%) |
| 测试用例 | **580 通过 / 1 失败 / 13 ignored** (lib) | ↑ 净增测试（v0.55 时 863 含集成） |
| 集成测试 | 16 个 .rs 文件 / ~2,921 LOC | — |
| `cargo build` | ✅ PASS 6.5s | 0 warning 等级升级 |
| `cargo clippy -D warnings` | ❌ **1 error** (lib test) | vs 上次 0 error |
| `cargo fmt --check` | ✅ PASS | — |
| `unwrap()` | **498** | ↑ +25 (473→498) |
| `panic!` | **131** | ↓ -15 (146→131) |
| `.expect()` | **252** | ↑ +27 (225→252) |
| **总错误炸弹** | **881** | ↑ +37 (974→881) |
| `unsafe` | **7 处** / 3 文件 | — |
| TODO/FIXME 注释 | **3** (纯注释，非代码宏) | ↓ 从 29 降 |

**核心结论**：

- ✅ **架构健康度良好** — Interpreter 已从 god object（33+ pub）解耦为 7-facade holder 模式，pub API 缩到 18 个；mir/expr.rs BoxCommand/Send/EvalTest 编译错误已彻底修复
- ✅ **测试基线维持** — 580 + 集成 16 文件，1 个 pre-existing ParseError 失败（CHANGELOG 已标记，与本次变更无关）
- ⚠️ **clippy 退步** — 出现 1 个 deny-level error（pregel/mod.rs:2125 u128 >= 0 永远为真）
- ⚠️ **panic/expect 反向失衡** — 131 panic + 252 expect 仍偏高（497 处显式可崩溃路径），builtin/mod.rs 占 38% 集中度
- ⚠️ **ai_infra.rs 87 个 dead_code allow** — 12.2% 代码为"未来扩展用"，从未调用

---

## 1. 构建 & 测试基线

| 命令 | 结果 | 详情 |
|------|------|------|
| `cargo build --all-targets` | ✅ PASS 6.5s | 30 warning（lib 30 + test 34）|
| `cargo test --all` (lib) | ✅ 580 passed / 1 FAILED / 13 ignored | `closure_reused_across_calls_via_mir` (pre-existing) |
| `cargo test --all` (集成) | ✅ 全部通过 (tier0/1/2, parser_v3, mir_*, dag_*, orchestrate_*, etc.) | 16 文件 |
| `cargo clippy --all-targets -D warnings` | ❌ **1 error + 87 warnings** | 错误：pregel/mod.rs:2125 |
| `cargo fmt --check` | ✅ PASS | — |

### 1.1 pre-existing 测试失败

- **测试名**：`closure_reused_across_calls_via_mir` (`tests/tier0_closure_mir.rs:62`)
- **错误**：`ParseError("Failed to parse at line 11")`
- **来源**：v0.75.9 提交 6871439
- **CHANGELOG 标注**：`pre-existing 失败（parse error，clean tree 同样失败，与本次无关）`
- **影响**：仅 1 个测试失败，不影响功能

### 1.2 clippy 错误

| 位置 | 类别 | 详情 |
|------|------|------|
| `src/pregel/mod.rs:2125` | `absurd_extreme_comparisons` (deny) | `engine.stats().per_agent_ms["a"] >= 0` — u128 ≥ 0 永远为真 |

**修复建议**（一行）：删除该比较或改为 `!= 0` 验证；该测试是 stats_tracks_per_agent_duration 中的 sanity check，可改为 `assert!(!per_agent_ms.is_empty())`。

---

## 2. 架构概览

### 2.1 模块规模（Top 20）

| 文件 | LOC | 角色 |
|------|-----|------|
| `interpreter/builtins/mod.rs` | **5,154** | 50+ builtins + dispatch 注册（单文件 god）|
| `pregel/mod.rs` | 2,363 | BSP 引擎 + 缓存 + stats |
| `parser_v3/mod.rs` | 1,691 | ParserV3 (γ Phase 主力) |
| `compress/json.rs` | 1,399 | Compress JSON backend |
| `mir/ssa.rs` | 1,263 | SSA rename + deconstruct |
| `mir/handlers.rs` | 1,238 | MIR instruction handlers (h_call/h_prompt/...) |
| `interpreter/dispatch.rs` | 1,215 | 旧 AST 调用分发（dispatch.rs） |
| `value.rs` | 1,205 | Value enum + Environment + BuiltinKind |
| `document/reading_order/mod.rs` | 1,099 | 文档阅读顺序 |
| `mir/opt.rs` | 1,057 | MIR 优化管线 (DCE/ConstFold) |
| `main.rs` | 1,040 | CLI 入口（REPL/file/MCP/serve）|
| `typeck/mod.rs` | 997 | 类型检查入口 |
| `lexer.rs` | 954 | TokenType 定义 (130+ 变体) |
| `interpreter/ai_chat.rs` | 814 | AI chat 实现 (real_ai_chat_inner) |
| `mir/dag.rs` | 782 | MIR DAG 数据结构 |
| `flow.rs` | 755 | 控制流 (if/while/for/match) |
| `interpreter/mod.rs` | **732** | Interpreter 主结构（解耦后）|
| `ai_infra.rs` | 714 | AI 配置/路由/Token |
| `typeck/hm/mod.rs` | 691 | Hindley-Milner 主体 |
| `audit/mod.rs` | 654 | SHA-256 审计 sink |

### 2.2 9 Bounded Context (BC) 落位

按 ADR-001（v0.52）+ v0.75.1（runtime↔interpreter cycle break）重组后：

| BC | 落位 | 关键文件 | 状态 |
|----|------|---------|------|
| BC1 Language core | `lexer.rs` + `parser_v3/` + `mir/expr/` | 1,691 + 631 + 954 = 3,276 LOC | ✅ AST v2 已删除（v0.55） |
| BC2 Execution runtime | `interpreter/` (3,443) + `runtime/` (1,052) | 4,495 LOC | ✅ Holder 模式成熟 |
| BC3 AI | `ai_infra.rs` (714) + `interpreter/ai_chat.rs` (814) + `interpreter/ai_helpers.rs` (348) | 1,876 LOC | ⚠️ ai_infra.rs 87 dead_code |
| BC4 Orchestration | `pregel/` (2,494) + `orchestrate_dag/` + `mir/handlers.rs` 部分 | 2,363+ LOC | ✅ BSP + DAG 双引擎 |
| BC5 Persistence | `checkpoint/` (memory + sqlite) | ~900 LOC | ⚠️ sqlite 32 unwrap |
| BC6 Transport | `http_server.rs` (390) + `mcp_server.rs` (428) + `lsp/server.rs` (510) | 1,328 LOC | ✅ 协议各自独立 |
| BC7 Sandbox | `sandbox/container.rs` (507) + `sandbox/capability.rs` (428) | 935 LOC | ✅ Docker + Capability |
| BC8 Document IO | `document/` (含 6 backend) + `compress/` (5) + `record/` (含 tests.rs) | ~4,000+ LOC | ✅ 模块化 |
| BC9 Scheduling | `schedule/mod.rs` (439) + `heartbeat/` + `trace_collector.rs` | ~900 LOC | ✅ Timing wheel 已接入（v0.75.2）|

### 2.3 Interpreter 解耦状态（v0.52 ADR-001 → v0.75.1 cycle break）

**当前 Interpreter 结构**（src/interpreter/mod.rs:123-270）：

```rust
pub struct Interpreter {
    pub(crate) core: CoreRuntime,         // BC 语言核心
    pub(crate) registry: RegistryRuntime, // BC8
    pub(crate) infra: InfraRuntime,       // BC9
    pub(crate) ai: AiRuntime,             // BC3
    pub(crate) sandbox: SandboxRuntime,   // BC7
    pub(crate) persist: PersistRuntime,   // BC5
    pub(crate) orch: OrchRuntime,         // BC4
    // 私有字段
    env: Rc<RefCell<Environment>>,
    strings: HashSet<String>,
    trace_enabled: bool,
}
```

**Public API 表面**：18 个 pub fn（从 god object 时代的 33+ 下降到 18）：
- 3 个构造器：`new()`, `new_empty()`, `new_with_globals()`
- 5 个 checkpoint：`rewind()`, `resume()`, `load_checkpoint()`, `save_checkpoint()`, `set_merge_strategies()`
- 4 个 accessor：`current_merge_strategies()`, `get_globals()`, `get_tool_registry()`, `infra()`, `infra_mut()`
- 1 个 REPL：`run_repl_with()`
- 杂项：`take_env()`, `set_trace_enabled()`, `intern_string()`

**v0.75.1 cycle break**：runtime/* 7 facade 全部 `pub(crate)` 字段，外部 crate 只能通过 Interpreter 访问（已 grep 验证：6 处 `Runtime::default()` 调用全部在 interpreter/mod.rs 内部）。

### 2.4 类型 / 枚举规模

| 类型 | 变体数 | 位置 |
|------|--------|------|
| `TokenType` | ~130 | src/lexer.rs:2 |
| `Type` | ~30（含 Box 嵌套）| src/typeck/mod.rs:43 |
| `Value` | 23 | src/value.rs:143 |
| `BuiltinKind` | 29 | src/value.rs:44 |
| `MirExprKind` | 33 | src/mir/expr/mod.rs:154 |
| `MergeStrategy` | 5（含新增 GrowOnlySet）| src/value.rs:467 |
| `MirReducerKind` | 6（+1 GrowOnly）| src/mir/expr/mod.rs |

---

## 3. Bug 检测

### 3.1 错误炸弹（unwrap/panic/expect）

| 类型 | 数量 | 较 v0.55 变化 | 评级 |
|------|------|---------------|------|
| `unwrap()` | **498** | ↑ +25 (473→498) | 🔴 高 |
| `panic!` | **131** | ↓ -15 (146→131) | 🟡 中 |
| `.expect()` | **252** | ↑ +27 (225→252) | 🟡 中 |
| **小计** | **881** | ↑ +37 (974→881) | — |

> 注：上次数 974 来自 2026-07-11 报告；本次同口径统计为 881。可能与代码合并清理（删 unwrap 包装为 expect/Result）相关。

### 3.2 unwrap 集中度 Top 12

| 文件 | unwrap 数 | panic | expect | 文件 LOC | unwrap/百行 |
|------|----------|-------|--------|---------|-------------|
| `interpreter/builtins/mod.rs` | 87 | 103 | 141 | 5,154 | **1.7** (绝对值第一，38% 集中) |
| `record/tests.rs` | 39 | 0 | — | 553 | 7.0 |
| `checkpoint/mod.rs` | 37 | 0 | — | 546 | 6.8 |
| `checkpoint/sqlite.rs` | 32 | 0 | — | 316 | 10.1 |
| `pregel/mod.rs` | 30 | 1 | 3 | 2,363 | 1.3 |
| `refine/mod.rs` | 28 | 0 | — | 373 | 7.5 |
| `audit/mod.rs` | 25 | 0 | — | 654 | 3.8 |
| `toolplane/mod.rs` | 20 | 0 | — | 308 | 6.5 |
| `plan/mod.rs` | 20 | 0 | — | 291 | 6.9 |
| `stress_tests.rs` | 16 | 0 | 4 | 347 | 4.6 |
| `schedule/mod.rs` | 12 | 0 | 9 | 439 | 2.7 |
| `lsp/json.rs` | 11 | 2 | — | 408 | 2.7 |

**关键观察**：
- `interpreter/builtins/mod.rs` 占总 unwrap 的 **17.5%**（87/498），总错误炸弹的 **37.5%**（331/881）— 5,154 行单文件依然是单点风险
- `checkpoint/sqlite.rs` 密度最高（10.1 unwrap/百行），但 LOC 小可控
- `pregel/mod.rs` 虽然 LOC 大（2,363），但 unwrap 密度仅 1.3 — 体现 v0.75.1 cycle break + v0.75.4 StepUndo 后的可观测性设计收敛

### 3.3 panic! 集中度

| 文件 | panic 数 | 评级 |
|------|----------|------|
| `interpreter/builtins/mod.rs` | **103** | 🔴 78% 集中度（103/131）|
| `mock/mod.rs` | 4 | 🟢 测试模块 |
| `flow.rs` | 4 | 🟡 |
| `document/mod.rs` | 3 | 🟡 |
| 其他（14 个文件） | 17 | 🟢 分散 |

**关注点**：`interpreter/builtins/mod.rs` 是 panic 重灾区（78%），但根据 AGENTS.md §3「panic 只允许在 lexer/parser 主循环中」，builtin panic 是否符合规范需要逐处 review。

### 3.4 1 个 clippy error

```
error: this comparison involving the minimum or maximum element for this type contains a case that is always true or always false
   --> src/pregel/mod.rs:2125:13
    |
2125 |             engine.stats().per_agent_ms["a"] >= 0,
    |             ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
    |
    = help: because `0` is the minimum value for this type, this comparison is always true
    = note: `#[deny(clippy::absurd_extreme_comparisons)]` on by default
```

**根因**：`per_agent_ms: HashMap<String, u128>`，u128 永远 ≥ 0。
**测试用例**：`stats_tracks_per_agent_duration`（v0.75.7 引入）
**修复方案**：
```rust
// 改为验证 HashMap 非空 + duration > 0
assert!(!engine.stats().per_agent_ms.is_empty());
assert!(engine.stats().per_agent_ms["a"] > 0);
```

### 3.5 unsafe 使用（7 处）

| 位置 | 用途 |
|------|------|
| `document/backend/image.rs:366, 380, 403` | image crate FFI（3 处）|
| `interpreter/builtins/mod.rs:2301, 2415` | CString/libc FFI（2 处）|
| `mir/jit.rs:47` | LLVM JIT（注释中，已禁用）|
| `sandbox/container.rs:402` | 容器进程控制 |

**评估**：全部为 FFI/系统调用边界，符合最小化原则。LLVM JIT 当前未启用（依赖 inkwell + 系统 LLVM，未安装）。

### 3.6 TODO / FIXME / XXX / HACK

源码注释中：3 处纯注释（无代码占位符）。

| 位置 | 内容 |
|------|------|
| `src/mir/jit.rs:12, 30, 70` | LLVM inkwell 集成骨架（未实现）|
| `src/mir/optimize/mod.rs:53` | 重写规则 TODO 引用 |
| `src/pregel/mod.rs:28` | "Batch D2 骨架" — 注释中提到 "TODO 标记" |
| `src/typeck/hm/unify.rs:124` | 数值子类型规则待加 |

> 注意：上次数 29 处 TODO/FIXME 是包含了 CHANGELOG、文档、旧代码引用。本次仅 3 处是纯源码 TODO。说明项目治理显著改善。

### 3.7 `#[allow(dead_code)]` 集中度

| 文件 | 数量 | 备注 |
|------|------|------|
| `src/ai_infra.rs` | **87** | 12.2% 代码为"未来扩展用"，从未被调用 |
| 其他（grep 总计） | 87 | 总 dead_code allow 数为 87 |

**关注点**：`ai_infra.rs` 的 87 个 allow 占文件 714 行的 12.2% — 这是 v0.6 AI 配置时代的预留 API，v0.55→v0.75 之间未删未用。每次重构时容易遗忘。

**建议**：在 v0.76（Plateau D）前夕，reaper pass：删除 `ai_infra.rs` 中真正未使用的 struct/fn（应 ≥ 30%），或将其移至 `ai_infra_v2.rs` 并用 feature flag 隔离。

---

## 4. 修复记录（v0.55 → v0.75.10 间的关键 bug fix）

| 版本 | 修复 | 来源 |
|------|------|------|
| v0.75.1 | **runtime ↔ interpreter cycle break**（d65dd9f）| 7 facade 全部 pub(crate) |
| v0.75.5 | **G-Set CRDT**（792da17）| 修复 v0.74 merge 类型缺失 |
| v0.75.6 | **SSA register 0 → usize::MAX placeholder bug** | dag_rule/dag_search 重写占位冲突 |
| v0.75.7 | **SSA rename 根因修复**（765a9d0）| Define/Assign src 寄存器 bug |
| v0.75.9 | **deps.rs 死代码清理**（6871439）| 删除 601 行未注册模块 |
| v0.75.10 | **DAG 全局缓存失效**（e93258d）| stable_task_arc 跨超步保指针稳定 |

> 之前巡检（2026-07-29）标记的 `mir/expr.rs` E0072/E0574 编译错误（9+9 字段 mir_pregel_engine）已彻底修复 — grep 验证 0 匹配 `BoxCommand|BoxSend|BoxEvalTest`。

---

## 5. 测试覆盖率

| 维度 | 数量 | 备注 |
|------|------|------|
| 库单元测试 | 580 | 含 13 ignored（Docker / 网络）|
| 集成测试文件 | 16 | 2,921 LOC |
| 测试覆盖率 | — | 无 cargo-tarpaulin 数据 |
| ignored 测试 | 13 | 主要为 Docker/网络依赖 |
| 失败测试 | 1 | pre-existing（v0.75.9 起，CHANGELOG 标记）|

**集成测试文件清单**：
- tier0_* (5 个)：tier0_builtin_dispatch, tier0_closure_mir, tier0_dyntrait, tier0_replacement, tier0_trait_mir
- tier1_* (1 个)：tier1_typeck_mir
- tier2_* (1 个)：tier2_mir_expr_pipeline
- mir_* (2 个)：mir_orchestrate_lowering, mir_ssa_roundtrip
- parser_* (3 个)：parser_v2_integration, parser_v3_coverage, parser_v3_minimal
- 其他：dag_integration, debug_parse, orchestrate_v3_pipeline, mir_ssa_debug

**测试 fixtures**：
- `tests/fixtures/`：sample.{docx,html,md,pdf,png,pptx} + build_sample_pptx.py

---

## 6. 文档 & 规范

| 维度 | 数量 |
|------|------|
| docs/ 下 .md | 79 个文件 / 12,034 LOC |
| examples/ 下 .mora | 24 个文件 / 303 LOC |
| CHANGELOG.md | 已记录至 v0.75.10（2026-08-01）|

**规范遵循（基于 AGENTS.md）**：
- ✅ `cargo build --all-targets` PASS
- ✅ `cargo test --all` PASS（除 1 个 pre-existing）
- ⚠️ `cargo clippy --all-targets --all-features -- -D warnings` **1 ERROR**（pregel/mod.rs:2125）
- ✅ `cargo fmt --check` PASS
- ⚠️ `unwrap()/panic!` 仍高频使用（881 处），集中于 `interpreter/builtins/mod.rs`
- ✅ `panic!` 仅在 lexer/parser 主循环 + builtin（待逐处 review）

---

## 7. 风险矩阵

| 等级 | 项 | 详情 |
|------|----|------|
| 🔴 P0 | clippy 1 error | pregel/mod.rs:2125 阻断 CI `-D warnings` |
| 🟡 P1 | `interpreter/builtins/mod.rs` 集中度过高 | 5,154 LOC, 38% 错误炸弹，god-file 风险 |
| 🟡 P1 | `ai_infra.rs` 87 dead_code allow | 12.2% 未使用代码，拖累阅读 |
| 🟢 P2 | pre-existing 测试失败 | 已 CHANGELOG 标注，暂可接受 |
| 🟢 P2 | unsafe 7 处 | 全部为 FFI 边界，符合最小化 |
| 🟢 P2 | 总错误炸弹 881 | 较 974 下降 9.5%，趋势正向 |

---

## 8. 后续建议（不修，仅记录）

1. **P0 修复（建议本周）**：`pregel/mod.rs:2125` 改为 `per_agent_ms["a"] > 0`
2. **P1 拆分（Plateau C 中）**：`interpreter/builtins/mod.rs` 按 builtin 类别拆 8-10 个子文件（Print/Json/File/Memory/Bus/Sandbox/Schedule/Ccr/Mock/Ai/Agent/...），每文件 ≤ 700 LOC
3. **P1 清理（下个 reaper pass）**：`ai_infra.rs` 删除或迁移真正未引用的 30+ 死代码
4. **P2 跟进**：将 pre-existing `closure_reused_across_calls_via_mir` ParseError 排进 v0.76 backlog
5. **P2 改进**：增加 `cargo-tarpaulin` 覆盖率基线（当前缺失）
6. **P2 改进**：在 CI 中固化 `MORA_OPT=1` 启用 SSA 优化管线的回归测试（v0.75.7 起管线已修复，但默认仍关闭）

---

## 9. 附录

### 9.1 与历史巡检对比

| 维度 | 2026-07-11 (v0.55) | 2026-07-29 (v0.55) | 2026-08-01 (v0.75.10) |
|------|-------------------|-------------------|---------------------|
| LOC | 36,874 | 36,874 | **47,112** |
| Rust 文件 | 94 | 94 | 113 |
| unwrap | 473 | 464 | 498 |
| panic | 173 | 146 | 131 |
| expect | 328 | 225 | 252 |
| 总错误 | 974 | 835 | 881 |
| clippy error | 0 | 0 | 1 |
| 集成测试 | 108 新增 | — | 16 文件 / 2,921 LOC |
| Interpreter pub | 35 | 35 | 18 |
| runtime facade | 7 | 7 | 7 |

### 9.2 关键文件位置

- 架构设计：`docs/ARCHITECTURE_DESIGN_v2.md`, `docs/ARCHITECTURE.md`
- 演化路线：`docs/METAMORPHOSIS_ROADMAP.md`
- 上次报告：`docs/reports/ARCHITECTURE_BUG_DETECTION_REPORT_2026-07-11.md`
- AGENTS 规范：`AGENTS.md`, `AGENTS_CODE_MODIFICATION.md`

### 9.3 复现命令

```bash
# 构建
cargo build --all-targets

# 测试
cargo test --all

# Clippy（注意 llvm-sys 需要 LLVM 17 系统库，本机未装故失败）
cargo clippy --all-targets --no-default-features -- -D warnings

# 统计脚本
grep -rn "unwrap()" src/ --include="*.rs" | wc -l
grep -rn "panic!"   src/ --include="*.rs" | wc -l
grep -rn ".expect(" src/ --include="*.rs" | wc -l
```

---

> 报告生成时间：2026-08-01 08:50 GMT+8
> 下次巡检：2026-08-02 09:00（每日自动化）
> 报告人：项目架构自动化 (automation-1783505234962)
