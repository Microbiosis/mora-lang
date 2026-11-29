# mora-lang 架构与 Bug 检测报告（2026-11-15，第 3 次）

> 只读检测，未改动任何项目代码。检测对象：**工作区当前状态**（HEAD=92bd616 / v0.104.5，但工作区含一次**未提交的大规模瘦身**，Cargo.toml 已到 v0.110.0：删除 257 个文件 / 修改 185 个 / 新增 `std/math`）。
> 方法：clippy + fmt + 全量测试门禁、生产代码静态度量（剔除 `#[cfg(test)]`）、模块耦合建图、2 路 Explore 深审 + 真实 CLI 实证复现（探针脚本均在临时目录）。

---

## 一、门禁与规模

| 指标 | v0.104.5 基线（11-13/14 报告） | 当前工作区 v0.110.0 | 变化 |
|---|---|---|---|
| clippy `-D warnings` | 0 警告 | **0 警告** ✅ | — |
| fmt `--check` | 0 违规 | **0 违规** ✅ | — |
| 测试（--all-targets） | 1,731 通过 / 1 失败 | **1,658 通过 / 0 失败** ✅ | 上一轮唯一失败（盘符大小写环境敏感）已消失 |
| src 文件 / 行数 | 219 文件 / 100,195 行 | **114 文件 / 54,239 行**（生产有效 44,941） | -48% / -46% |
| tests 文件 / 行数 | 321 / 76,729 | **205 / 45,990** | -36% / -40% |
| 生产 unwrap / expect / panic! | 0 / — / — | **3 / 23 / 2**（`mir/vm/mod.rs:2`、`test_support.rs:1`） | 轻微回退但量极小 |
| 顶层模块数 | 40 | **17（lib.rs 暴露 13）** | -58% |
| 双向依赖对 | 14 | **3**（interpreter↔mir、mir↔parser_v3、mir↔typeck） | -79% |
| 最大扇出 | interpreter 30 | **mir 6** | 大幅改善 |
| 已知 🔴（json 爆栈 / CL 无上限×3 / F1-F6 / R1-R6） | 10+ 条 | **json 爆栈仍在；CL 无上限仅剩 LSP 1 处；F1-F6 与 R1-R6 随模块删除整体消失** | 大量消除 |

---

## 二、🔴 可触发崩溃 / 语言级失效（按优先级排序）

### R1. task 递归与 ≥2 层 task 调用链在运行时全面失效（语言级断裂，已亲自复现）⭐ 最高优先
- 证据链：`src/interpreter/mod.rs:439-441` `take_env` 用 `std::mem::take` **清空** `core.environment`；`src/mir/handlers/effects.rs:248-263` 把 task 注册进被 take 走的执行 env；`src/interpreter/dispatch.rs:229-230` 调用 `Value::Task` 时以**空的** `core.environment` 为父环境建子环境。
- 复现（本轮亲自验证，exit 1）：`task s(n) ... let m = s(n-1) ...` → `Runtime error (MIR): Undefined function or task: s`。任意递归、相互递归、三层调用链全部失败；typeck 对此**放行**（`tests/closure_arity_check.rs:143-151` 只测 check）→「check 通过、运行即错」。
- 影响：语言核心能力（递归）在 CLI/REPL 下不可用。

### R2. json.parse 高代理对切片越过 UTF-8 边界 → panic
- `src/flow/json.rs:132-136`：按字节判断 `\u` 后直接 `&s[*i+3..*i+7]`，未校验字符边界。实测 `json.parse("\"\\uD800\\u中中\"")` → `panicked ... not a char boundary`（exit 101）。

### R3. json.stringify 遇自引用 atom 死锁
- `src/flow/json.rs:418` `Value::Atom(arc) => value_to_json(&arc.lock())`，atom 引用自身时 `timeout 120` 仍挂死（EXIT=124）。一次序列化锁死整个进程。

### R4. 深嵌套无深度限制 → 栈溢出（历史问题仍在）
- 解析 `src/flow/json.rs:21-37/181-250`、序列化 `:359-407`、`flatten` `method_dispatch.rs:277-290`、`shape` `:251-270`。
- 实测：`json.parse` 200,000 层 → stack overflow；运行期构造 500,000 层嵌套后 `flatten()` → 同样爆栈。源码侧 `MAX_NESTING_DEPTH` 不保护数据驱动嵌套。

### R5. VM `MAX_STEPS` 耗尽后静默返回、exit 0（假成功）
- `src/mir/vm/engine.rs:355/448/734`：步数上限 1e7，耗尽后无错误无告警直接返回当前值。实测 `while i < 1200000` → 无输出、无 done、**exit 0**。与 `core_exec.rs:90-95` 同场景报错的语义不一致。对自动化最危险。

### R6-R8. 整数溢出三处（debug panic / release 错值或挂死）
- `list.window` / `list.reshape`：`method_dispatch.rs:229`（`i+size` 加法溢出）、`:354`（`rows*cols` 乘法溢出，release 下 OOM 挂死）。
- `range()`：`builtin_impls.rs:165/173` `i += step`，debug panic，release 回绕成**无限循环至 OOM**。
- `math.abs(i64::MIN)`：`builtins/math.rs:41`，debug panic，release 静默返回符号错误的 `i64::MIN`。

### R9. exec.parallel 共享 `cancelled` 标志：一条命令超时即取消全部 worker，结果静默缺失
- `src/interpreter/builtins/exec.rs:267-269/476/335-356`：单条超时置全局取消位，内层 break 不补占位项。实测 2 条输入返回 len=1，`echo b` 未执行且 **exit 0** —— 静默数据丢失。

---

## 三、🔴 架构级问题（本次瘦身新引入/暴露）

### A1. Core 层成为 2,219 行「无判据孤岛」
- `src/mir/core.rs:464` / `core_exec.rs:59` / `ehir_to_core.rs:29` 无任何生产入口；`Value::CoreClosure/CoreMacro` 只由 core_exec 自产自销；差分对拍机制（D474 退役影子路径后）已消失，等价性全靠人工测试维持。

### A2. JIT 完全无生产调用（1,116 行）
- `src/mir/jit.rs:1086 run_jit` 全仓仅 `tests/jit_compile.rs` 调用；`ssa.rs:44` 自认「从未接入 JIT」——接线点已断，却仍全额编译（含 unsafe 面）。

### A3. 每次编译 lower 两遍（witness→FCFG→MIR 重复执行）
- `ParserV3::compile` 内部已调 `pipeline::compile`（`parser_v3/mod.rs:287`），随后 `cli/mod.rs:58` 的 `compile_optimized` 第一行**再调一次**（`pipeline.rs:109`），第一次的 body 被整份丢弃。CLI / import / eval / REPL 四个入口全部命中，编译核心层开销翻倍。

### A4. Effects 是黑洞：`send` / `aggregate` 语义被静默吞掉
- `src/mir/effect.rs:205-208` 的 `sends/contributions` 全仓**零读取**；`main.rs:277-291` 收集后直接丢弃；原消费执行器（pregel/）已删但 `mir/mod.rs:388` 注释仍宣称会 merge。语言面 `send to` / `aggregate` 仍可编译执行——**什么也不做、不报错**。

### A5. 沙箱强制层被整体删除，但代码注释仍在撒谎
- `file.rs:31-36` `check_path` 现在只拒绝 NUL 字节（原调 `sandbox.check_path`，sandbox 模块已删）；`:17/:30` 仍写 "enforce sandbox"、"tests/file_sandbox_coverage.rs 逐一核对"——**该守卫测试连同 3 个 sandbox 测试一起被删**。`exec.rs:388-396` 可拼任意命令。`docs/mora-spec.md §17.1` 诚实写明「无沙箱」，但代码注释与 spec 互相矛盾，误导审计者。

---

## 四、🟡 静默错误 / 不一致 / 文档债

| # | 问题 | 证据 |
|---|---|---|
| Y1 | 未定义函数调用 typeck 静默放行（历史问题仍在） | `typeck/hm/infer.rs:521`，`nosuch_fn(1)` 通过 --check |
| Y2 | 函数返回类型标注不约束函数体（历史问题仍在） | `infer.rs:1325-1352` 无 return_type 参数；`bidirectional.rs:605-608` 不比对 |
| Y3 | 未定义方法调用同样放行 | `infer.rs:1090-1094`，`xs.tak(1)` 通过 --check |
| Y4 | 列表广播逐元素错误吞成 `Nil` | `flow.rs:240-248`，`[1i]/[0i]` → `[nil]` exit 0（标量则正确报错） |
| Y5 | `int("inf")` 静默饱和为 `i64::MAX` | `builtin_impls.rs:255-257` |
| Y6 | `dict.get()` 缺参静默返回空串 key；`dict.set` 缺 value 静默写 Nil | `method_dispatch.rs:457-463` |
| Y7 | math BigInt 分支缺失，注释却称已补 | `builtins/math.rs:73-147` |
| Y8 | trait 继承成环即无限递归（`collect_required_methods` 无 visited 集） | `trait_dispatch.rs:12-30`；相邻 `collect_parent_traits` 有 visited，判据不一致 |
| Y9 | DagCache 缓存键不含 `MirFunction.effects`（当前引擎不读该字段，暂无错值，结构性隐患） | `mir/cache.rs:173-180` |
| Y10 | LSP transport `Content-Length` 仍无上限（`vec![0u8; len]` 可 OOM；原 3 处随 http/mcp 删剩 1 处） | `lsp/transport.rs:63-68` |
| Y11 | `Value::merge` Add 策略裸 i64 加法（effect handler 合并路径，debug panic / release 错计数） | `value.rs:376` |
| Y12 | 死依赖：`tokio`、`crossbeam-channel` 零引用未清（ureq/flate2 已清，清点做了一半） | `Cargo.toml:35,39-40` |
| Y13 | runtime↔mir 双向耦合：`runtime/effect.rs:22,43,92` 直调 `mir::vm::execute`，`mir/host.rs:103-112` 又依赖 runtime trait —— host.rs「解耦枢纽」的宣称对 runtime 不成立 | — |
| Y14 | 注释系统性失真：`builtins/mod.rs:3-6` 仍列 14 个 domain（现存 6）、`mir/mod.rs:341` 用已删的 pregel 当保留 `Send` 变体的理由、`error.rs:6-7` 仍列已删问题域、`main.rs:96-112` 仍提 record/mcp 子命令 | — |
| Y15 | **README.md 整篇描述已删能力且本次未改**（ai.chat / McpServer / pregel / mora record / 沙箱 / ccr）——入库门面与代码 100% 脱节 | `README.md:15-30,102-157,312-334` |
| Y16 | `docs/` 被 gitignore（`.gitignore:8`），spec「已更新至 v0.110.0」不受版本控制、无法审计回溯；`architecture-diagram.md` 仍画已删模块 | — |
| Y17 | CHANGELOG 自相矛盾：v0.110.0 段宣布删除 TEA，紧随的 Unreleased 段还在讲 D489 TEA 接上，无一句「D489-D491 已被回滚」 | `CHANGELOG.md:7-30,89-104` |

---

## 五、🟢 健康面（有证据、无问题）

- **删除是成建制的**：`crate::<deleted>` 全仓仅 1 处 doc link（`flow.rs:345`），`MODULE_OBJECTS` / `is_builtin_object` / typeck 模块解析三处同源收敛到 7 个内建模块（`value.rs:46-54`）；146 个删除测试全部指向被删模块，无「删实现留测试」烂尾。
- **核心整数算术有 checked 保护**：`flow/numeric/int.rs:53-85`（含除零、`i64::MIN/-1`）。
- **列表下标 / MIR 越界寄存器有入口校验**：`method_dispatch.rs:116-137`、`vm/engine.rs:332-339`。
- **MIR 优化收敛有上限与防环短路**：`optimize/dag_search.rs:30-57`、`search.rs:42+`。
- **排序可复现**（`total_cmp`）、**显示深度有上限**（`display.rs:151-188`）、**linalg/stats 维度守卫完整**。
- **CLI 错误契约更一致**（UTF-8 失败给行动指引、选项落文件位明确报位置）。
- **耦合度大幅改善**：双向依赖 14→3，最大扇出 30→6，`regalloc`/`hint`/`pipeline` 确认在生产路径上（非死代码）。

---

## 六、测试覆盖薄弱点（按风险排序）

1. `interpreter/builtins/file.rs`（305 行）：0 内联测试、0 执行级测试——而它恰是「真守卫 → 只查 NUL」改动点且守卫测试被删。
2. `exec.rs`（899 行）：仅内联测试 + 2 个 arity 集成测试；shell 拼接/超时/进程组终止无外部覆盖。
3. `mir/vm/engine.rs`（1,143 行）与 `mir/dag.rs`（1,394 行）：唯一执行器 + DAG 构建，无同名专项测试，靠间接覆盖。
4. `lsp`（15 文件 3,281 行）：仅 8 个内联测试，definition/references/rename 语义正确性无直接断言。
5. 测试投入倒挂：`jit_compile.rs`（1 文件测 1,116 行死代码）+ `core_*`（5 文件测 2,219 行孤岛）。

---

## 七、总体结论

**这次未提交的瘦身是真实的复杂度净下降**：src 腰斩、模块数 -58%、双向依赖 -79%、上一轮 10+ 条 🔴 随被删子系统整体消失、门禁全绿、测试 0 失败。删除本身做得干净彻底。

但它留下**三类新债**，且出现了一条**语言级回归**：
1. **R1 递归全断**（`take_env` 清空全局环境 + task 调用父环境来源错误）——功能刚接上（D489-D491 系列）又在瘦身中被破坏，属必须最先修的单点；
2. **孤岛债**：Core（2,219 行）+ JIT（1,116 行）+ 第二套 lowering（~910 行）≈ 4.2k 行无生产入口代码，占 src 约 8%，且差分判据已随 D474 消失；
3. **诚实性债**：README/spec 架构图/代码注释/CHANGELOG 系统性描述已不存在的能力——代码层 grep 很干净，注释层全在撒谎；`docs/` 不入库使 spec 无法审计。

建议收敛顺序：修 R1 → JSON 健壮性三连（R2/R3/R4）→ R5 假成功 → 决策 Core/JIT/lower 二实现的去留（删或给生产入口）→ `compile` 去重 → 文档/注释对齐 → 清死依赖。

---
*探针脚本位于临时目录，仓库工作区全程未改动（本报告文件已被 .gitignore 覆盖，属本地报告序列）。*
