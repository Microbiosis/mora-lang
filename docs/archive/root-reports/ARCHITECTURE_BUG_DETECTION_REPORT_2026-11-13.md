# Mora-lang 架构与 Bug 检测报告

> **检测日期**: 2026-11-13
> **版本**: `Cargo.toml` v0.104.5（tag `v0.104.5`），HEAD `92bd616`（D491「模块导入接上」）
> **检测范围**: `src/` 219 个 `.rs`（100,195 行）+ `tests/` 321 个文件（76,729 行）
> **检测方式**: 静态度量（Python 剔除 `#[cfg(test)]` 后精确统计）+ 模块耦合图 + 4 路人工/子代理代码审查 + **真实 CLI 实证复现**
> **对比基线**: `ARCHITECTURE_BUG_DETECTION_REPORT_2026-08-04.md`（v0.75.82, commit `af70149`）
> **约束**: 本次仅检测，**未修改任何项目文件**

---

## 1. 执行摘要

| 维度 | 结果 | 评级 |
|------|------|------|
| `cargo build` | ✅ 零错误 | 🟢 |
| `cargo clippy --all-targets --all-features -D warnings` | ✅ **零警告** | 🟢 |
| `cargo fmt --all --check` | ✅ 零违规 | 🟢 |
| `cargo test --all-targets` | ✅ **327 个目标 / 2,976 通过 / 0 失败 / 15 忽略**（2m53s） | 🟢 |
| 生产代码 `.unwrap()` | **0 处**（v0.55 时为 473 处） | 🟢 |
| 生产代码 `panic!` | **2 处**（上期 3 处） | 🟡 |
| 生产代码 `.expect()` | **61 处**（上期 80 处） | 🟡 |
| TODO/FIXME/XXX/HACK | **0 处** | 🟢 |
| `unsafe` | 19 处，**全部有 SAFETY 论证**；零 `unsafe impl Send/Sync` | 🟢 |
| 模块耦合 | 40 模块 / **14 组双向依赖** / 17 个 3 元环 | 🔴 |
| 锁中毒即 panic | **22 处** `.lock().expect()`（上期 29 处） | 🟡 |
| 编译前端并行实现 | **4 条降维链** + **2 套执行调度** | 🔴 |
| 进程级崩溃入口 | **2 个**（JSON 递归栈溢出【已实测】、`Content-Length` 无上限） | 🔴 |

**总体评级**: 🟡 **工程纪律优秀，架构债务与输入边界是短板**

三项硬指标（编译/静态检查/格式化/全量测试）全部绿灯，`unwrap` 在生产代码中彻底清零，21 处 `unsafe` 全部带具体安全论证且走 W^X —— 这些在同类语言实现中属于上游水平。**但**本次发现两类结构性问题：

1. **架构层**：编译器前端存在 **4 条并行的 witness→MIR/Core 降维链**（`witness_to_fcfg` / `fcfg_lower` / `lower` / `ehir_to_core`）与 **2 套执行调度**（DAG/BSP 引擎 vs Core 块解释器），其中 Core 层与 JIT 后端**在生产路径上完全不可达**（`jit: false` 双处硬编码、`compile_core` 仅测试调用）—— 即「维护 4 份语义实现，只跑 1 份」。
2. **输入边界**：`json.parse` 深嵌套实测**直接栈溢出崩溃**（`thread 'mora-main' has overflowed its stack`），HTTP/MCP 的 `Content-Length` 无上限（`vec![0u8; n]` 失败即 abort）。这两条是当前唯一「一行输入杀死进程」的路径。

---

## 2. 编译、静态检查与测试（实测）

```
cargo clippy --all-targets --all-features -- -D warnings
  → Finished `dev` profile in 12.10s（0 warning，-D warnings 下未被拒）

cargo fmt --all -- --check
  → exit 0（零违规）

cargo test --all-targets --no-fail-fast
  → 327 个测试目标：2,976 passed / 0 failed / 15 ignored（总耗时 2m53s）
  → cargo test --lib 单跑：1,071 passed / 0 failed / 13 ignored（2.89s）
```

**与上期对比**：

| 项 | 2026-08-04（v0.75.82） | 2026-11-13（v0.104.5） |
|---|---|---|
| 测试总数 | 611（lib） | **2,976**（全目标）/ 1,071（lib） |
| 测试失败 | 0 | 0 |
| **测试卡死** | 🔴 `runtime::sandbox::tests::clone_shares_container_arc` 挂起 6 分钟 | 🟢 **已消失**，全量 3 分钟内跑完 |
| 测试文件 | 18 个集成测试 | **321 个** |

上期唯一的 🔴（测试卡死）已确认修复。测试规模增长近 5 倍且零失败，同时 `#[cfg(test)]` 门控严格（本次统计脚本需两层剔除才能剥离测试专用文件），说明测试没有为了凑数而污染生产模块。

---

## 3. 代码规模与结构度量

### 3.1 规模

| 指标 | 当前值 | 上期值 | 变化 |
|------|--------|--------|------|
| `src/` 文件数 | **219** | 146 | +73 |
| `src/` 总行数 | **100,195** | 54,700 | **+83%** |
| **生产有效行**（剔空行/注释/测试块） | **52,230** | — | — |
| 内联测试行（`#[cfg(test)]` 块） | 22,684 | — | — |
| `tests/` 集成测试 | **321 文件 / 76,729 行** | 18 文件 | +1,683% |
| 顶层模块数 | **40** | 26 | +14 |
| `pub fn` | 846 | 607 `pub` | — |
| `.clone()`（生产） | 1,725 | 1,026 | +68% |
| `as` 数值转换（生产） | 421 | — | — |

测试代码（约 4.8 万行）已接近生产代码体量（5.2 万行），符合「类型系统强制」的项目承诺。但 `.clone()` 增长 68% 与规模增长同步，说明值语义（`Value` 全量克隆）仍是主要成本模型，尚未引入引用计数/HAMT 优化（`value/persistent.rs` 已存在但未覆盖热路径）。

### 3.2 巨型函数 TOP 10（生产代码）

| 行数 | 位置 | 函数 |
|------|------|------|
| **1,034** | `src/mir/lower.rs:335` | `lower_witness()` |
| **974** | `src/mir/witness_to_fcfg.rs:74` | `build_node()` |
| **963** | `src/mir/ehir_to_core.rs:171` | `lower_node()` |
| **837** | `src/mir/fcfg_lower.rs:252` | `lower_node()` |
| 680 | `src/typeck/annotate.rs:19` | `annotate_node()` |
| 626 | `src/record/serialization.rs:14` | `event_to_jsonl()` |
| 569 | `src/mir/dag.rs:292` | `dag_analyze()` |
| 568 | `src/mir/core_exec.rs:142` | `exec_inst()` |
| 559 | `src/mir/ssa/deconstruct.rs:59` | `deconstruct()` |
| 488 | `src/typeck/hm/mod.rs:875` | `infer_expr()` |

前 4 名全部是 **`Node` 变体的大 match**，且第 2/3/4 名做的是**同一件事**（把 witness 树的 `Node` 变体翻译成另一种 IR）。这解释了为什么新增一个语言构造要改 3~4 个 600~1000 行的函数——**这不是文件大，是同一决策被复制了 4 份**。

### 3.3 模块耦合（40 模块）

**扇出 TOP**（依赖他人最多，即「知道太多」）：

| 模块 | 依赖模块数 |
|------|-----------|
| `interpreter` | **30 / 40** |
| `runtime` | 16 |
| `mir` | 13 |
| `typeck` | 7 |

`interpreter` 一个模块依赖全仓 75% 的模块 —— 上期报告指出的「Interpreter god object」问题**未改变，且随模块总数增长而恶化**（上期 26 模块中依赖数未统计，但 `interpreter/mod.rs` 已从 1,149 行拆出 `method_dispatch.rs` 等，拆分做了，耦合没降）。

**扇入 TOP**：`value`（被 16 个模块依赖）、`common`（13）、`mir`（11）、`flow`（9）—— 核心数据类型的中心化合理。

**双向依赖 14 组**（架构分层失效的直接证据）：

```
mir <-> typeck          ← 类型检查依赖 witness，MIR 管线又调用 typeck
mir <-> parser_v3       ← MIR 依赖 parser 的 witness 类型（应下沉到共享 crate）
mir <-> value / tea / runtime / pregel
typeck <-> parser_v3 / value
interpreter <-> cli / mcp_server / http_server
document <-> value, rel <-> value, tea <-> value
```

其中 **`mir <-> typeck` + `parser_v3 <-> typeck` + `mir <-> parser_v3` 构成 3 元环**（`mir -> parser_v3 -> typeck -> mir`），意味着「前端 / 中端 / 类型系统」三层之间**没有单向依赖方向**，任何一层的改动都可能波及另两层。这是本仓最需要在 v1.0 前解决的结构问题（对应 AGENTS.md §6「扩展成本最小化」：改一层要改三层的概率很高）。

---

## 4. 架构检测

### 4.1 【P0-架构】4 条并行降维链 + 2 套执行调度，其中 2 条生产不可达

生产路径（`src/mir/pipeline.rs` 文档明示）：

```
Token → ParserV3::compile → MirWitness[]
     → witness_to_fcfg → FCFG
     → lower_fcfg      → MirInst[]  → vm::execute（DAG/BSP 引擎）
```

与此同时存在的**其他实现**：

| 实现 | 位置 | 用途 | 生产可达？ |
|------|------|------|-----------|
| `witness_to_fcfg::build_node` | 974 行 | Witness → FCFG | ✅ 是 |
| `fcfg_lower::lower_node` | 837 行 | FCFG → MIR | ✅ 是 |
| `lower::lower_witness` | 1,034 行 | Witness → MIR（另一条） | ⚠️ `lower_block_witness_to_mir` 供 handle/orchestrate 内嵌块 |
| `ehir_to_core::lower_node` | 963 行 | EHIR → Core（第三套值表示） | ❌ **仅测试** |
| `mir/jit.rs`（1,111 行） | — | copy-and-patch JIT | ❌ **`jit: false` 双处硬编码** |
| `core_exec::exec_inst`（568 行） | — | Core 块解释器（第二套调度） | ❌ **自环，仅测试** |

**证据（实测）**：

```bash
$ grep -rn "jit: true" src | wc -l
0
$ grep -n "jit: " src/mir/lower.rs src/mir/fcfg_lower.rs
src/mir/lower.rs:1361:                    jit: false,
src/mir/fcfg_lower.rs:1005:                jit: false,
```

```bash
$ grep -rn "compile_core" src tests | grep -v "pub fn"
src/mir/core_exec.rs:605:  ... compile_core(&func, &witnesses)     ← Core 执行器自身的 Import 分支
tests/core_exec_differential.rs:59 / tests/core_value_repr.rs:48  ← 测试
```

`compile_core` 的生产调用点位于 Core 执行器内部 —— **只有先执行 Core 才能触发 Core**，构成自环（`ehir_to_core.rs:1027` 自述「影子/统计层」）。同一件事的两个后果：

- **好消息**：Core/JIT 的缺陷对用户零风险。
- **坏消息**：`mir/jit.rs` 1,111 行 + `core_exec.rs` 568 行 + `ehir_to_core.rs` 1,293 行 + 相关测试（`core_exec_differential.rs` 等）**目前是纯维护成本**。且 JIT 一开就有已知错值：`try_compile` 用「body 线性末尾产 dst 的指令」作结果寄存器（`jit.rs:899/916/959`），而解释器取「实际执行路径上最后写入」，含 `JumpIf` 时二者不一致（`jit.rs:1103` vs `vm/engine.rs:632`）。

**判断**：这是「**已验证的双实现**」而非「未完成的第二执行器」。语义 handler（`h_call`/`h_binary_op`/`self_match_pattern`）确实共享、未重复；**但控制流调度与降维各写了两份**。历史上 5 次调度层缺陷（`engine.rs:383-431` 有据）在 Core 侧必须重演一次才能验证。

**建议**：v1.0 前必须二选一 ——（a）把 Core 接入生产并删掉 MIR 降维链，或（b）删除 Core/JIT 及对拍测试，只在文档保留设计记录。继续维持「4 份实现跑 1 份」是最贵的选项。

### 4.2 【P1】Core 层两处「降维说谎」，D481/D483 的保真度收口未覆盖

| 构造 | MIR 语义 | Core 降维 | 证据 |
|------|---------|----------|------|
| `Node::DynTrait`（`x as Trait`） | 构造 `Value::TraitObject{for_type, trait_name, data, ...}` 五字段 | **`CoreInst::Copy`（等价于 `let y = x`）** | `ehir_to_core.rs:265-267` vs `handlers/values.rs:238-272` |
| `Node::TraitDef` / `ImplDef` | 发射 `MirInst`，写入 `trait_registry` / `impl_table` | **无操作**（注释自认「D492+」） | `ehir_to_core.rs:809-816` vs `fcfg_lower.rs:747/769` |

`core_exec::exec_inst` 对 30 个 `CoreInst` 变体确实是**穷尽 match、无兜底 Nil**（`core_exec.rs:153-708`），D487 的「不支持清单清空」在 `CoreInst` 层成立；但**降维层不发指令**这件事，编译器管不到。D487 的守卫测试是源码文本 grep「不含『不支持』」(`tests/core_no_dead_variants.rs:112`)—— 判据弱，英文措辞即可绕过。

### 4.3 【P1】优化器把非纯调用当纯表达式外提（`--opt=2` 可触达）

`src/mir/opt/loops.rs:227-238` 的 LICM 把 `Call` / `MethodCall` / `Pipe` / `CallValue` / `Var` 判定为「循环不变量」并外提到 preheader。而同项目 CSE 规则明确写着这类指令**不可证明纯**（`optimize/dag_rule.rs:559-561` 特意排除）—— 两处对同一事实给出相反结论。

后果：`for i in range(10) { print("hi") }` 在 `--opt=2` 下可能只打印一次；循环 0 次时反而执行一次。

### 4.4 【P2】`x * 0 → 0` 折叠规则不校验类型域（当前被 typeck 挡住，未复现）

`optimize/dag_rule.rs:636-643` 把 `Mul(x, Int(0))` 折叠为 `Int(0)`，不校验 `x` 是否为数值。**本次用真实 CLI 实测未能触发**：`let x = 2.5; x * 0` → `0.0`，`let b = true; b * 0` → 编译期即报类型错（`handlers`/typeck 拦截在优化之前）。因此该规则目前是**潜伏缺陷**：一旦类型检查放宽（或从 MIR 直构 DAG 绕过 typeck，如 `h_call` 内嵌块），`"abc" * 0` 会静默得 `0` 而非报错。同族 `x + 0` / `x * 1` 已在 D302 停用，唯 `x * 0` 残留。

### 4.5 【P2】类型检查器是两套互不认同的实现

`typeck/bidirectional.rs`（预扫，用 `compatible_with`）与 `typeck/hm/`（全树，用 `unify`）对同一构造给出**相反裁决**：

| 构造 | 双向层 | HM 层 |
|------|--------|-------|
| `if` 条件 | 强制 `Bool`（`bidirectional.rs:243`） | **不检查**（`infer.rs:1809`） |
| `Unknown` | top type 放行（`mod.rs:464`） | fail-fast（`unify.rs:317`） |
| `Dict ↔ TeaModel` | 兼容（`mod.rs:530`） | 无 arm → 报错（`unify.rs:428`） |

`compatible_with` 见到 `TypeVar` 一律返回 true（`mod.rs:476`），使双向层在「左侧未解析」时形同虚设（D55 缺陷根因，已两次回退）。更严重的是 `solve_constraints` 在**单条约束失败后清空整个替换表**（`hm/mod.rs:305-315`：`subst = Substitution::new()`），使失败之前的有效绑定全部丢失、之后的约束在空白状态下独立求解 —— 这不是「跳过一条错误」，是让后续约束语义整体失真。

### 4.6 【P2】测试策略的两处结构性缺口

1. **零 compile-fail 基线**：`tests/` 321 个文件中 `trybuild` / `compile_fail` **零命中**；断言「应当报类型错」的文件约 10 个。仓库注释多次记录「假阳性测试」（如 `infer.rs:130`「只查编译出的 MIR，从不跑 typeck」）。后果：**新增一条宽松规则不会让任何测试变红** —— 本次发现的「未定义函数静默通过」就是长期无负例保护的产物。
2. **对拍是精选子集**：`core_exec_differential.rs` 约 28 个程序级用例，未覆盖 `IndexAssign`、复合模式（tuple/list/dict）、`tolerance`、`span/observe` 的执行、`break/continue` 回填、深递归、嵌套闭包捕获。这些构造「两侧都有语义但无人对拍」。

---

## 5. Bug 检测（实测 + 静态证据）

> 标注说明：**【实测】** = 本次用 `target/debug/mora.exe` 真实运行复现；**【静态】** = 代码证据充分但未构造运行用例。

### 5.1 P0（进程崩溃 / 语义丢失）

#### P0-1 【实测】`json.parse` 深嵌套直接栈溢出，进程崩溃

```mora
let s = "[[[[ ... ]]]]"      # 20 万层
let v = json.parse(s)
```

```
thread 'mora-main' (71244) has overflowed its stack
```

- **证据**：`src/lsp/json.rs:150-161`（`parse_value` ↔ `parse_array`/`parse_object` 互递归，**无 depth 参数**）；`src/flow/json.rs:181/211` 同型；序列化侧 `value_to_json`（`:377`）同样无深度限制。
- **对照**：`Display` 侧有 `DISPLAY_MAX_DEPTH = 16`（`value/display.rs:225`）—— 团队知道该问题，只是漏了 JSON 两侧。
- **影响**：`json.parse` 用户输入、HTTP 请求体（`http_server.rs:278` → `lsp::json::parse`）、MCP frame 三个入口均可触发。**栈溢出无法被 `Result` 兜住**，进程直接死亡。
- **修复成本**：极低（加 `depth: u32` 形参 + 上限 128，返回 `MoraError`）。

#### P0-2 【静态】`Content-Length` 无上限，`vec![0u8; n]` 失败即 abort

```rust
// src/http_server.rs:417
let mut buf = vec![0u8; content_length];   // content_length 由客户端头决定
// src/mcp_server.rs:254
let mut body = vec![0u8; len];
```

`Content-Length: 100000000000` → 分配失败 → `handle_alloc_error` → `abort`（不可捕获）。零认证端口上一条 `printf` 即可杀死 `mora serve` / `mora-lsp`（MCP 模式）。同处 `parse().unwrap_or(0)` 还会把畸形头静默当 0 字节（`http_server.rs:410`）。

#### P0-3 【静态】`x as Trait` 在 Core 产物中被降成普通拷贝

见 §4.2。若 Core 层接入生产，「trait 动态分派」将整体失效（`dispatch_trait_method` 依赖 `for_type`）。当前因 Core 不可达而未暴露。

#### P0-4 【静态】`trait` / `impl` 声明在 Core 产物中完全消失

见 §4.2。与 P0-3 同源：这是「保真度收口」未覆盖的最后一层。

### 5.2 P1（正确性 / 可用性 / 数据安全）

#### P1-1 【实测】未定义的函数名静默通过 `--check`

```
$ mora --check t1.mora
No type errors found. (1 expressions)

$ mora t1.mora
Runtime error (MIR): Undefined function or task: nosuch_function
```

- **证据**：`hm/infer.rs:675-683` —— `WitnessCallee::Name` 既不在 env 也非 builtin 时，直接发 `fresh_type_var()` 并与 `Arrow(arg, fresh)` 合一，**恒成功**。仓库自己在 `infer.rs:1531-1534` 承认此事。
- **影响**：最常见的拼写错误（函数名/方法名）零编译期诊断，而这正是脚本语言用户对 `--check` 的核心期待。

#### P1-2 【实测】函数返回类型标注完全不约束函数体

```mora
task g(): int
    return "hello"        # --check: No type errors found
end
print(g())                # 运行输出 hello
```

反向同样成立：`task g(): string / return 1` 通过检查并输出 `1.0`。

- **证据**：`hm/mod.rs:519-582` 把 `return_type` 只包成 `Arrow` 登记进 env（供**调用点**查签名），`hm/infer.rs:1548-1575` 推断函数体时**从不读取** `return_type`，也未产生任何 `Constraint`。
- **影响**：声明的返回类型是「只对外、不对内」的空头支票 —— 调用方按声明检查，函数体可返回任意值。这是「类型系统承诺未兑现」里最直接的一条。

#### P1-3 【实测】未知方法名静默通过 `--check`

```
$ mora --check o.mora     → No type errors found.
$ mora o.mora             → Runtime error (MIR): String has no method: uppr
```

- **证据**：`typeck/dispatch.rs:1549-1557` 未知组合返回 `Type::Unknown` → `hm/infer.rs:1296-1312` 把 `Unknown` 换成 `fresh_type_var()`，连 arity 检查一并跳过。

#### P1-4 【静态】5 处 `unwrap_or_default()` 把编译错误变成「永远返回 Nil 的空函数」

```rust
// src/mir/orchestrate/mod.rs:138,155,158,176,212
let task_body = lower_mir_witnesses(&[a.task_expr]).unwrap_or_default();
```

lowering 失败（`Err(String)`）被替换成 `MirFunction::default()`。agent task / MoE prompt / MoE router 会以空函数进入执行 —— **编译错误不上报、不终止，程序带病静默运行**。同型：`lower.rs:1522`（`let _ = l.lower_witness(...)`）、`parser_v3/emit.rs:1334`（结果整体弃用 `let _body_mir = ...`）。

#### P1-5 【静态】一阶 panic 毒化 22 处锁 → server 模式永久 500

- **证据**：22 处生产 `.lock().expect(...)`：`schedule/mod.rs`(8)、`builtins/sandbox.rs`(4)、`builtins/mora.rs`(3)、`pregel/worker_pool.rs`(2)、`builtins/exec.rs`(2)、`runtime/orch.rs`(2)、`runtime/infra.rs`+`interpreter/mod.rs`(2)、`plan/skill/toolplane`(各 1)。**上期 29 处 → 本期 22 处**：`trace_collector`(10)、`event`(6)、`audit`(4) 已全部改为 `lock_or_recover` / `AuditError::Poisoned`（`common/lock.rs` 的 A/B 分类机制），**`schedule` 的 8 处漏改**。
- **为什么仍是 P1**：`http_server.rs:212-219` 用 `spawn_blocking` + `timeout` 调 handler，panic 被 `JoinHandle` 捕获成 `Ok(Err(_))` → **返回 500 但进程存活**。于是：一次 handler panic → 相关注册表永久毒化 → 后续每个请求都命中 `.expect()` 再 panic → **永久 500**。CLI 下无害（进程本就退出），server 下致命。

#### P1-6 【静态】`sandbox.container_exec` 无超时、无中断通道

```rust
// src/sandbox/container.rs:295
pub fn exec(&self, cmd: &[&str]) -> Result<...> { self.exec_with_timeout(cmd, None) }  // None = 无限阻塞
```

调用点 `builtins/sandbox.rs:371`。脚本一行 `sandbox.container_exec("sleep", "99999")` 即永久挂死解释器 —— 而 sandbox 的全部意义就是隔离不可信命令。同文件 `container_exec` 在 `containerize` 路径做对了（取 clone 后 `drop(guard)`），此处不一致。

#### P1-7 【静态】自引用 atom → `json.stringify` 自锁，永久挂起无诊断

`flow/json.rs:456`：`Value::Atom(arc) => value_to_json(&arc.lock())` —— `parking_lot::Mutex` **不可重入且不中毒**，重入即永久阻塞。`swap(a, f)` 可构造 `a` 指向自身（`builtin_impls.rs:387` 无自引用检查）。对照 `value/display.rs:225` 有 `DISPLAY_MAX_DEPTH = 16` + `try_lock` 打 `<locked>` —— 同一数据两条输出路径，一条有牙齿一条没有。

#### P1-8 【静态】`stream.collect()` 持锁做无超时网络读

`method_dispatch.rs:971-996` 在整个流期间持有 `reader` 锁；`ai_helpers.rs:231` 的 `read_line` 无超时、无长度上限。对端挂不断 → 锁永久持有 → 任何其他线程 `collect()` 该流即死锁；且 `ai_helpers.rs:266` 把 JSON 解析失败的行**静默 continue**（看起来「没数据」而非「协议坏了」）。

#### P1-9 【静态】`main.rs` 安装依赖用 curl 但没加 `-f`

`main.rs:424-428`：`Command::new("curl").args(["-L","-o",&dest,url])` 后判 `output.status.success()`。**curl 遇到 HTTP 404/500 默认退出码仍为 0** ⇒ 把 404 页面写成 `<pkg>.mora`，并继续 `update_lock` 记入 `mora.lock`。用户看到「Installed xxx」，之后 import 得到语法错误。

#### P1-10 【静态】4 处无界内存增长

| 结构 | 证据 | 为什么必然增长 |
|------|------|---------------|
| `TraceCollector.spans` | `trace_collector.rs:55,136` | 每 span 含 `HashMap`，serve 模式开 tracing → 线性 OOM；导出时再拼成单个 `String`（峰值 ×2） |
| `InMemoryCcrStore.entries` | `ccr/mod.rs:90` | 每次有损压缩**永久保留完整原文**，专为大 tool 输出设计 |
| `MemorySaver.checkpoints` | `checkpoint/memory.rs:66` | pregel 每 step 一份 |
| `CapabilityStore` | `capability.rs:267,321` | 撤销表无过期清理 |

#### P1-11 【静态】`Substitution` 重置 + FV(Γ) 欠近似（类型系统两个静默漏洞）

- `hm/mod.rs:305-315`：单条约束失败后 `subst = Substitution::new()`（见 §4.5）。
- `hm/env.rs:85-104` 的 `collect_type_vars` 只处理 `TypeVar/List/Dict/Result/ForAll`，**`Arrow`/`Union`/`Tuple`/`Cons` 落 `_ => Vec::new()`** ⇒ 环境里被 `Arrow` 包住的自由变量不计入 FV(Γ) ⇒ 被错误泛化（let-polymorphism 的环境泄漏），类型一致性与约束集脱钩。

### 5.3 P2（诊断质量 / 潜在风险 / 纪律）

| ID | 问题 | 证据 | 备注 |
|----|------|------|------|
| P2-1 | 二元运算类型错误诊断**方向反了** | 实测：`let s="abc"; s*0` → `expected String, got Float`；`let b=true; b*0` → `expected Bool, got Float` | 把左操作数当 expected、右操作数当 got，用户会以为 `*` 期望 Bool |
| P2-2 | 约束错误不携带 span | `unify.rs:116-125`；实测输出 `Type error (位置未跟踪)` | D126 已记为待办 |
| P2-3 | `ssa/deconstruct.rs:313,434` 生产 `panic!("unmapped SSA reg")` | 全仓仅剩的 2 处生产 panic | SSA 一致性失守即崩 |
| P2-4 | `DAG MAX_STEPS = 10_000_000` 超限**静默正常返回** | `vm/engine.rs:363,456,742` | 超长循环后半段整体蒸发、退出码 0；对照 Core 执行器超限**报错**（`core_exec.rs:89`） |
| P2-5 | `DagCache` key 只含 `params + n_regs + body`，且 miss 时 `format!("{:?}", body)` 全量序列化 | `cache.rs:173-187` | 新增 `MirFunction` 字段会静默命中错 DAG；热路径 O(body) 分配回来了 |
| P2-6 | Quasiquote 用 `Literal(Bool(true))` 当 splice 标记 | `witness_to_fcfg.rs:1013` | 真值 `true` 字面量段会被当标记吞掉（带外协议撞车） |
| P2-7 | `node_result_reg` 用哨兵 0，缺 arm 即静默饿死整条链 | `witness_to_fcfg.rs:1060` + 自述注释 | 建议改 Rust 穷尽 match（同 D314 对 `max_reg_in_nodes` 的处理） |
| P2-8 | `schedule` 时间溢出 | `schedule/mod.rs:173`：`now + interval_s`，`1e30 as u64 == u64::MAX` | debug panic / release 回绕 → job 每 tick 触发 |
| P2-9 | `schedule::save` 落盘 `let _ = fs::write(...)` | `schedule/mod.rs:304` | 当前 `set_persist_path` 仅测试可达；**一旦接线即数据静默丢失** |
| P2-10 | `event` 读侧 `if let Ok(..)` 丢弃毒化 | `event/mod.rs:120,134,159` | 写侧 `write_or_recover` 恢复、读侧丢弃 —— 同模块两套语义 |
| P2-11 | `curl`/`killpg`/`taskkill` 返回值丢弃 | `exec.rs:551`、`container.rs:466` | 「杀失败」不可观测，只能看到 timeout |
| P2-12 | `jit.rs:255` `as_fn_ptr` 无类型态（信任调用顺序） | `transmute` 到 `extern "C" fn`，无 `is_exec` 标志 | 若在 `make_exec()` 前调用 → SIGSEGV；建议 `struct ExecMemRx` 类型态 |
| P2-13 | 二进制体积/构建产物残留 | `target/` 未清理；`build_output.txt`/`clippy_output.txt`/`fmt_output.txt` 入库 | 属仓库卫生 |

---

## 6. 与上期报告（2026-08-04）的修复确认

| 上期问题 | 状态 | 证据 |
|---------|------|------|
| 🔴 测试卡死 `clone_shares_container_arc` | ✅ **已修复** | 全量 2,976 测试 3 分钟内完成 |
| 🔴 锁中毒 29 处 | 🟡 **部分修复**（29 → 22） | trace/event/audit 全改恢复式；`schedule` 8 处漏改 |
| 🟡 生产 `.expect()` 80 处 | 🟢 降至 61 | 静态度量 |
| 🟡 生产 `panic!` 3 处 | 🟢 降至 2 处 | 仅 `ssa/deconstruct.rs` |
| 🟡 最大文件 3,393 行（`parser_v3/mod.rs`） | 🟢 已拆分 | 最大生产文件转为 `pregel/mod.rs`(985 生产行) / `emit.rs`(1,864) |
| 🟢 `unwrap` 0 处 | ✅ 保持 0 | 静态度量（生产 `unwrap` 为零） |

**本期新增的 🔴**：模块双向依赖 14 组（上期未统计）；4 条降维链 + 2 套调度的实现冗余（D480~D491 引入 Core 层后显著化）；JSON 深嵌套栈溢出与 `Content-Length` 无上限（上期未覆盖输入边界维度）。

---

## 7. 修复优先级建议（按「收益 / 成本」排序）

| 序 | 项 | 成本 | 收益 |
|----|----|------|------|
| 1 | JSON 解析/序列化加 `depth` 上限（P0-1） | 极低 | 把「进程崩溃」降级为可操作错误，堵住远程崩溃入口 |
| 2 | `Content-Length` 上限 8 MiB + 超限 413（P0-2） | 极低 | 同上 |
| 3 | 未知 callee 报错（P1-1）+ 返回类型压约束（P1-2） | 低 | 恢复 `--check` 的核心价值，两处小改动 |
| 4 | `orchestrate`/`lower_block` 的 `unwrap_or_default`→`Result` 透传（P1-4） | 低 | 消除「编译错误 → 空函数静默执行」 |
| 5 | `schedule` 8 处锁改恢复式（P1-5） | 低 | server 模式一次 panic 不再永久 500 |
| 6 | LICM 白名单移除 `Call/MethodCall/Pipe/CallValue`（§4.3） | 低 | `--opt=2` 不再改变副作用次数 |
| 7 | 建 compile-fail 基线（30 条「必须报错」用例）（§4.6） | 中 | 长期防宽松规则回归，是其他类型系统修复的护栏 |
| 8 | Core 层二选一：接入生产（补 DynTrait/trait 语义 + 扩对拍）或删除（§4.1） | 高 | 决定 v1.0 前是否继续付 4 份实现的维护成本 |
| 9 | 拆 `mir <-> typeck <-> parser_v3` 三元环（§3.3） | 高 | 恢复分层单向依赖，是「扩展成本最小化」的结构前提 |

---

## 8. 结论

**代码质量纪律**：编译、clippy（`-D warnings`）、fmt、2,976 个测试**全部通过**；生产 `unwrap` 清零、`unsafe` 全部有安全论证、锁分级（A/B 类）与降级可观测性（`recovery_count()` / `lockPoisonRecoveries`）属于同类项目中的优等生实践。

**架构**：真正的风险不在「文件大」，而在 **同一决策被实现 4 次**（4 条降维链 + 2 套调度），其中 2 条（Core / JIT）生产不可达却仍随每次语言构造变更同步维护。`mir <-> typeck <-> parser_v3` 三元环意味着前端三层无单向依赖，是 v1.0 前最需要处理的结构债。上期报告的「Interpreter god object」不仅未改善，`interpreter` 现已依赖 40 个模块中的 30 个。

**Bug**：最需要立刻处理的是两个**输入边界**（JSON 深度、`Content-Length`），它们是当前唯一「一行输入杀死进程」的路径且修复成本极低；其次是**类型检查的两处静默放行**（未定义函数、未强制的返回类型），它们直接削弱 `--check` 的可信度 —— 而「类型系统强制」正是本项目 `AGENTS.md §0` 立下的第一性原则。

---

### 附录：检测方法与可复现命令

```bash
# 1. 静态检查
cargo clippy --all-targets --all-features -- -D warnings   # 0 warning
cargo fmt --all -- --check                                  # exit 0

# 2. 全量测试
cargo test --all-targets --no-fail-fast
# → 327 targets / 2976 passed / 0 failed / 15 ignored

# 3. 生产代码度量（Python 剔除 #[cfg(test)] 块与 tests/ 专用文件）
python mora_audit.py   # 生产有效行 52,230；unwrap 0 / expect 61 / panic 2 / unsafe 19

# 4. 模块耦合（crate:: 引用建图，剔测试文件）
python mora_arch.py    # 40 模块 / 14 组双向依赖 / 17 个三元环

# 5. 实证复现（不改动仓库，全部在临时目录）
mora --check t1.mora   # print(nosuch_function(42)) → No type errors found
mora t1.mora           # → Runtime error: Undefined function or task
mora --check l.mora    # task g(): int / return "hello" → No type errors found
mora q.mora            # json.parse(20 万层) → thread 'mora-main' has overflowed its stack
```
