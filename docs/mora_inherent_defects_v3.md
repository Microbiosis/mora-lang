# mora-lang 固有缺陷审计 v3（独立审计）

> **基线**：commit `258c12e`（`feat(lang): 类型健全性收口与文档治理重构`，2026-12-03），`Cargo.toml` = 0.112.0，审计日 2026-12-03。
> **取代**：v2（`docs/mora_inherent_defects.md`，基线 `1200398` = 本提交的父提交）已归档至 [`docs/archive/root-reports/mora_inherent_defects_v2_superseded.md`](archive/root-reports/mora_inherent_defects_v2_superseded.md)。
> **方法**：本版是全新独立审计，不继承 v1/v2 的结论清单；五路子代理一律禁读旧报告与旧探针；**所有写入正文的条目都由主代理实跑或读码复核**，未复核的一律进 §附 C。

---

## 0. 判定标准、证据分档与本轮限制

### 0.1 「固有缺陷」的三条判据

1. **根因在结构里**：换人按同一设计实现仍会踩到，不是某次手误。
2. **无法单点补丁消除**：要么跨模块改造，要么是建模/契约缺失。
3. **现有门禁与测试发现不了**：本轮实测或读码确认门禁不覆盖该路径。

### 0.2 证据分档

| 档 | 含义 |
|---|---|
| **A** | 本轮用 `target/debug/mora.exe`（HEAD `258c12e` 构建）实跑复现；探针在 `tests/fixtures/defect_probes/`，可重放 |
| **B** | 本轮读过源码，行号可核对（行号对应 HEAD `258c12e`） |
| **C** | 未复核（沿用 v2 的未复核清单，或本轮子代理结论）；引用前必须自行验证，见 §附 C |

### 0.3 本轮限制（先读这一段再看结论）

- **未运行 `cargo test --all-targets` / `cargo clippy` / `cargo fmt --check`**：仓库记录过一次全量测试产生 104 GB pdb，本机 D 盘余量有限。**本报告不声称任何门禁为绿。**
- **本机 Windows，无 GPU、无 Linux**：GPU 与 epoll 条目只能静态定案，已逐条标注。
- **初稿未经第二模型复核**（`advisor` 前几次因上游连接中断失败）；提交后已取得两次顾问复核（第一次只读、第二次在本次修订前），意见已逐条落实，明细见 §0.4。
- **计时类结论受基线噪声限制**：同一基线探针（`v3_44`）在同机同会话两次实测为 2877 ms（本轮首次）与 1487 ms（本轮末次），相差 1390 ms；小于该量级的净耗时差一律不作为结论依据（见 §3.3）。
- 本轮**未修改任何生产代码**，只做审计与文档归档。
- **复核过程中被点名、但本轮没有闭合或没有验证的条目，集中列在 §附 E**；引用它们时必须带上「未闭合」前提。

### 0.4 本版修订记录（顾问复核后）

初稿提交为 `469718b`；随后取得两次顾问复核（均只读，不改代码）。**第一次指出的 9 处风险全部接受并逐条复核**；其中 2 处（§3.14 JIT 命中路径、§3.15 GPU 全局 buffer）在复核中被追实为独立条目。第二次在本次修订前给出 4 项收紧要求，本版已全部落实。

| # | 修订 | 处置 |
|---|---|---|
| 1 | `break` / `continue` 的后缀没有规范契约 ⇒ 缺陷是「未定义语法被静默接受」，不是「标签被丢弃」 | §2.2 改写，P0 → P1；补 `v3_49` |
| 2 | `fmt` 的不变式应为「语义保持」，可解析只是必要不充分条件 | §2.3 / §4.17 改写；补 `v3_50` |
| 3 | `v3_31` 不能区分 `V` 与 `V \| nil`；静态类型由 `infer_index` 读码定案 | §2.1 补精确根因 |
| 4 | 递归曲线只有 3 点不足以断言复杂度 | §3.3 补 5k / 80k 两点并交代基线噪声；补 `v3_51` / `v3_52` |
| 5 | 「生产代码零消费者」过宽：`typed.rs` 内部有消费 | §3.4 改为「lowering 边界零消费」；§1 同步 |
| 6 | D340 两条测试要分清：只有第一条的 `tea.rs` 谓词恒真 | §3.8 收窄 |
| 7 | JIT 三个缓存性质不同；命中后无结构校验、无淘汰 | §3.14 重写 |
| 8 | GPU 全局 buffer 索引无边界守卫（复核中新查出） | 新增 §3.15 |
| 9 | `p13` 的同池链路需追到实际入队点 | §2.5 补链路证据 |
| 10 | §4.7 / §4.8 是设计选择，缺陷只在诊断质量 | 两条改写 |
| 11 | v2 明确标注了基线，「自相矛盾」措辞不准，应为「入库即过期」 | §5.1 与归档横幅同步 |

**第二次复核追加的 4 项收紧**（本版已落实）：

- `p13` 同池链路追到 `exec.rs:248-250`（同一个 `Arc<TaskScheduler>` 既 `block_on` 又 `group.spawn`）+ `scheduler.rs:1117-1118`（唯一 `pool` 字段）+ `core.rs:435-436`（`Arc::ptr_eq` 断言）。
- 递归只报原始耗时与**依赖基线取值**的比值，不推断阈值效应、不断言渐近复杂度、不把帧栈线性扫描写成因果。
- JIT 的 `_ => mix(&mut h, 0xFF)` 分支先经 `is_chain_supported`（`native_jit.rs:126`）判定为不可达；GPU 结论限定在实读的 CUDA PTX 发射路径。
- `p3_fmt.mora` 与其格式化输出按 stdout + exit 码逐项比对：两者均输出 `Color::Red`、exit 0。

**第三次复核（收尾）追加 5 项**，本版处理如下：附录 A 的 4 行新探针曾被空行截断成独立表格（已并回主表）；§6 与 §2 章节口径同步为「lowering 边界零消费」与「§2.2 已降为 P1」；§3.3 改为同时给出原始总耗时比值与两种基线下的净比值，并撤回「对波动不敏感」的说法；§3.14 / §3.15 在补读 `is_step_supported` 全文、`kernel_cache_key` 全部调用点与 `launch_compiled_kernel` 余下部分后收窄结论；§4.17 改用**精确格式化输出**（stderr 分离）比对，并把等价性限定在该 fixture。

---

## 1. 实测基线

| 项 | 数值 | 口径 |
|---|---|---|
| 审计基线（代码状态） | `258c12e` | 审计时的 `git log --oneline -1`；本报告只新增文档与探针、未改任何生产代码，故代码状态不变 |
| `Cargo.toml` version | 0.112.0 | — |
| `unsafe {}` | 311 处 / 12 文件 | `rg 'unsafe\s*\{' src` |
| `.unwrap()` | 149 处 / 22 文件 | `rg '\.unwrap\(\)' src` |
| 裸指针 `*(const\|mut)` | 664 处 / 15 文件 | 与 v2 的 577 口径不同 |
| `as <整型>` | 1553 处 / 78 文件 | 其中 `src/runtime/builtins` 仅 69 处 |
| `.block_on(` | 14 处 / 7 文件 | 见 §2.5 |
| 含 `#[test]` 的文件 | `tests/**/*.rs` 269 个（266 含 `#[test]`）+ `src/**` 61 个 = **327** | — |
| 分类清单条目 | `files` 327 + `overrides` 8 = **335** | Contract 295 / Regression 30 / Characterization 9 / Known-defect 1 |
| 模板化注释 | **317 / 335 = 94.6%** | 「X tests for <路径>」 |
| `TypeckResults` 侧表 | 10 张 | `src/hir/results.rs` |
| 零生产者侧表 | **6 张** | 六个 `insert_*` 全仓只出现在 `src/hir/results.rs` |
| `.results()` 外部调用点 | **0** | 唯一非文档调用点是 `tests/hir_typed.rs:54`；`src/hir/typed.rs` 内部直接消费侧表（见 §3.4） |
| 探针 | 70 个 `.mora`（本轮新增 44 个 `v3_*` + 复核补 4 个 `v3_49`–`v3_52` + 复核后补 2 个 `v3_53`–`v3_54`） | `tests/fixtures/defect_probes/` |

---

## 2. P0 —— 健全性击穿 / 静默错误编译 / 死锁 / 毁源码

**本章实际 P0：§2.1、§2.3、§2.4、§2.5。** §2.2 已在顾问复核后降为 P1（见 §0.4 第 1 条），为保持全文交叉引用稳定仍留在本章。

### 2.1 dict 缺失键读取击穿类型健全性（A）

- `v3_24`：`takes_int(d["zz"])`，`--check` 输出 `No type errors found. (10 expressions)`（exit 0）；运行输出 `call =	nil`，exit 0。
- `v3_31`：`takes_str(d["a"])` 被拒 `expected string, got int` ⇒ `d[k]` 的静态类型**不是**按字面键特化的。但这条**不能区分 `V` 与 `V | nil`**（诊断消息可能折叠 union）——静态类型由下面的 `infer_index` 读码定案。
- `v3_01`：`d["zz"]` 打印 `nil`。

根因（B，读码定案）：`src/typeck/hir_hm/expr/mod.rs:1273` 的 `infer_index` 在 dict 分支（`:1279`）直接 `Type::Dict(_, value) => (**value).clone()` —— **静态类型就是 `V`**；而同一个 `dict<K,V>` 的 `get` 方法在 `src/typeck/builtin_methods/dict.rs:20` 返回 `Type::Union(vec![value.clone(), Type::Nil])`。⇒ **两种读取方式在类型层给出不同的缺失键语义**：下标承诺「键存在」（`V`），`get` 承认「可能缺失」（`V | nil`）；运行期下标对缺失键返回 `nil`，既没有 `Option`/`result` 通道，也没有「键必须存在」的静态约束。

规范口径：`docs/mora-spec.md` 检索不到 dict 缺失键读取的语义条款（检索词：缺失键 / 键不存在 / dict…nil）⇒ **既无规范依据，也无类型保护**。

影响：`d[k]` 之后的任何算术 / 字段 / 方法调用都会在运行期以 `nil` 击穿；带标注的形参（如 `takes_int`）也拦不住，因为静态类型已经骗过检查器。

修法方向：下标读取的静态类型必须反映缺失可能（`V | nil` 或 `result<V, …>`），或引入「键存在」的类型级证明。**只在运行期补 nil 检查是不够的**——那只是把静默错值换成运行期崩溃。

### 2.2 `break` / `continue` 的后缀被静默丢弃（A；定级 P0 → P1）

`v3_39`（`for i` / `for j` / `if j == 2 then break outer end`）输出：

```
i=	1	 j=	1
i=	2	 j=	1
i=	3	 j=	1
done
```

exit 0 —— **只跳内层**。`outer` 从未声明，却没有任何诊断（对照 `v3_23`：未绑定名字在表达式位置会报 `Unbound variable 'f'`）。

`v3_49`（复核补测）：`break 1 + 2` 与 `continue 1 + 2` 同样 **exit 0**，输出 4 行 `break-loop i= 1` / `continue-loop j= 1` / `continue-loop j= 3` / `done`（制表符已替换为空格）⇒ 后缀不限于标识符，**任意表达式**都被静默丢弃，控制流按裸 `break` / `continue` 执行。

根因链（B）：

| 位置 | 事实 |
|---|---|
| `src/syntax/parser.rs:787-794` `jump_stmt` | `bump()` 之后 `if !self.at_stmt_end() { self.expr(0); }` —— 标签被当成**表达式**解析 |
| `src/hir/lower/stmt.rs:171-172` | `SyntaxKind::BreakStmt => Some(self.stmt_node(offset, HirStmtKind::Break(String::new())))` —— 标签字段被**硬编码为空串**，解析出的表达式整个丢弃 |
| `src/hir/node.rs:374-375` | `Break(String)` / `Continue(String)` 确实带标签字段 |
| `src/mir/control/lower/stmt.rs:224` | `HirStmtKind::Break(_) =>` —— 下沉时也不读标签 |

⇒ IR 里有标签字段，但**没有生产者也没有消费者**：这是一个死字段。`continue <label>` 同形（`src/hir/lower/stmt.rs:174-175`）。

规范口径：`docs/mora-spec.md` 只给出 `break` / `continue`（:566、:569），未定义带标签形式，也未定义任何后缀；全仓 `.mora` 无 `break <标识符>` 用法 ⇒ **标签与后缀都没有规范契约**。

判定：这是**未定义语法被静默接受**（解析器把 `break` / `continue` 之后的一切都当表达式吞掉，lowering 再把标签字段硬编码为空串）⇒ 至少应当报「不支持的语法」，而不是安静地按裸 `break` / `continue` 执行。**定级由 P0 降为 P1**：语言从未承诺标签或后缀语义，被破坏的是「未知语法必须报错」这条解析器不变式，而不是已承诺语义的正确性；它与 §2.4 共享同一个不变式（见 §7 修复顺序）。

### 2.3 `mora fmt` 会毁掉源码（A）

- `v3_38`（`let x = - -1`）：`--check` 通过（`No type errors found. (3 expressions)`）；`fmt --stdout` 输出 `let x = --1`。
- `v3_45`（把上一条输出回灌）：`--check` 报 `parse error` / `Unexpected character '\nprint' at line 2, column 12`，exit 2。

⇒ 格式化器把 `- -1` 合成 `--1`（Mora 的注释起始符），**输出不再可解析**。

放大因素（B）：

- `src/cli/fmt.rs` `run_fmt`：非 `--check` / `--stdout` 时，对每个有差异的文件直接 `fs::write(path, formatted)`；**不带参数时递归格式化当前目录下全部 `*.mora`**（`print_fmt_usage` 与 `collect_mora_files`）。没有备份、没有 diff、没有写盘前校验。
- 同一格式化器 `crate::syntax::format::format_document` 被 `mora-lsp` 共享（`src/cli/fmt.rs` 文件头注释：「与 `mora-lsp` 共享唯一 CST 格式化器…CLI 与编辑器保存时格式化结果逐字节一致」）⇒ **编辑器保存时格式化同样会写出 `--1`**。

修法方向：不是补一张 token 表，而是把「**格式化输出必须与输入语义等价**」写成格式化器的不变式，并在写盘前做往返校验（`format_document` → 重新解析 → 失败则拒绝写盘并报错）。**可重新解析只是必要条件，不是充分条件**：`v3_50` 证明 `Color ::Red` 能重新解析、且 stdout 与 exit 码同原文件一致（§4.17），但它仍然改变了源码的规范形式 ⇒ 不变式必须同时要求「可解析」与「语义不变」。

### 2.4 `for` 头部静默吞掉多余 token（A）

- `v3_40`（`for i j in [1, 2]`）与 `v3_41`（`for i $ in [1, 2]`）都 **0 错误编译并执行**（输出 `i=1` / `i=2` / `compiled`，exit 0）。
- 对照组 `v3_42`（表达式位置的 `$`）正常报 `parse error` / `Unexpected character '$'`。

根因（B）：`src/syntax/parser.rs:796-814` `for_stmt` 只取一个 `Ident` 作循环变量，随后

```rust
while !self.at_stmt_end() && !self.at(SyntaxKind::InKw) {
    self.bump();
}
```

把 `in` 之前的所有 token 一路 bump 掉，**不产生 `ErrorNode`、不产生诊断**。

结构性问题：同一个「bump 到分隔符」模式在 `assign_stmt`（`parser.rs:1370-1393`）**已经被修成 `ErrorNode`**（HEAD 的修复，见 §5.1），在 `for_stmt` 仍是静默吞。⇒ 修复是逐点打的，没有成体系。正确做法是把「非预期 token 必须落 `ErrorNode`」写成解析器不变式，并配一条全称守卫（带计数下界，防止守卫静默少查）。

### 2.5 worker 上 `block_on` 导致池饱和死锁（A）

- `p13_exec_saturation.mora`：**60 秒无输出、进程不退**（`Command timed out`）。
- 对照 `p12_exec_parallel_spawn.mora`：正常返回（单个 spawn 调用未达饱和）。

根因（B）：`src/runtime/builtins/exec.rs:249` `sched.block_on(exec_parallel_async(...))` —— 同步 builtin 在 worker 上停车，而它等的子任务只能由同一池的 worker 执行；池大小取 `thread::available_parallelism()`（`src/runtime/scheduler.rs:1138`）。

同池链路（B，已追到入队点）：`exec.rs:248` 取 `core.reactor().scheduler()`，`:249-250` 用**同一个** `Arc<TaskScheduler>` 既 `block_on` 又传给 `exec_parallel_async`；后者在 `:274` 用它建 `group` 并 `spawn` 子任务 ⇒ 子任务入队到该调度器唯一的 `pool`（`scheduler.rs:1117-1118` 只有一个 `pool: Arc<ExecutorPool>` 字段；入队点 `:899` / `:1303` / `:1610`）。`core.rs:435-436` 的仓库自带断言 `Arc::ptr_eq(core.scheduler(), scoped.scheduler())` 与 `Arc::ptr_eq(core.reactor().scheduler(), scoped.scheduler())` 钉住「reactor 与 core 用同一个调度器实例」；`block_on`（`scheduler.rs:1161-1180`）在当前线程 `thread::park()`（`:1177`）。⇒ **阻塞方与被等的子任务确实同池**。调用线程的身份：调度器的 spawn 路径（`scheduler.rs:1292-1303`）把 future 包成 `ExecutorTask { pool: Arc::clone(&self.pool) }`（`:1301`）并 `self.pool.enqueue(...)`（`:1303`），而 `worker_loop`（`:903`）在池的工作线程上 `poll` 这些 future ⇒ `p13` 里每个 `exec.parallel` 调用都发生在被 spawn 的 future 内，**调用线程就是该池的 worker**；VM 侧取的是同一个调度器（`engine.rs:1433` / `:3634` 的 `Arc::clone(self.core.scheduler())`）。未逐行追到 `engine.rs:3634` 之后 `ControlSpawnTarget::Call` → `spawn` 的具体调用点（本轮只读到该函数头部）。

面（B）：`src` 下 `.block_on(` 共 **14 处 / 7 文件** —— `runtime/scheduler.rs`(4)、`runtime/reactor.rs`(3)、`runtime/builtins/exec.rs`(2)、`runtime/vm/engine.rs`(2)、`cli/test_runner.rs`(1)、`runtime/builtins/impls.rs`(1)、`runtime/tls/mod.rs`(1)。哪些确实落在 worker 上需逐点判定（v2 已判定 `engine.rs:236` 在顶层主线程、安全）。

修法方向（v2 §4.2，本轮复核仍成立）：阻塞 builtin 必须经 `VmYield::AwaitFuture` 让出，由 fiber 循环协作等待；**把 `block_on` 挪到独立线程无效**——worker 仍要 `join` 等结果，占用时长一分不减，死锁条件原样不变。

---

## 3. P1

### 3.1 `as <非 dyn 类型>` 是静默空操作（A）+ 规范冲突（B）

- `v3_03`：`1e19 as int` 仍输出 `10000000000000000000.0`；`-1 as u32` 仍 `-1`；`1.9 as u32` 仍 `1.9`；exit 0。
- `v3_21`：`takes_int(1.9 as int)` 报 `expected int, got float` ⇒ **静态类型也没变**。
- `v3_22`：`1.9 as int` 后 `x == 1i` 为 `false`、`str(x)` 仍是 `1.9`。
- `v3_07`：`nan as int` 仍是 `nan`。

根因（B）：`src/hir/lower/expr.rs:289-297` `lower_as_coercion` —— 目标类型首 token 不是 `DynKw` 就 `return Some(expr)`，注释自陈「非 dyn 目标不改变表达式」。

规范冲突（B）：`docs/mora-spec.md` 只定义 `expr as dyn Trait`（:131 动态分派表、:1701 优先级表），实现却接受任意 `as <TypeRef>` 并静默无操作。

⇒ 这是「规范未定义 + 实现静默接受」的组合：用户写 `x as int` 得到的是**什么都不做**，且类型检查不会拦。属于必须显式报告的规范↔实现冲突（`AGENTS.md` 顶部冲突协议）。

### 3.2 优化器对算术无效（A 量化 + B 根因）

| 口径 | `--opt=0` | `--opt=2` |
|---|---|---|
| 字节码大小 | **281 字节** | **289 字节（更大）** |
| 运行（`v3_18`，300 万次循环） | 7519 ms | 6376 ms（−15.2%） |
| 上一轮同机复测 | 6337 ms | 5750 ms（−9.2%） |

根因（B）：`src/mir/control/ir/inst.rs` 的 `purity()` —— `Pure` 只有 `Const` / `Copy` / `Unary(Truthy\|Not)` / `ListLit` / `DictLit` / `MakeDynTrait`；`Unary(Neg)` 与**全部** `Binary` 判 `Fallible`，其中 `Binary` 的 match 是死分支：

```rust
Self::Binary(_, _, op, _) => match op {
    BinaryOp::Div | BinaryOp::Mod => Purity::Fallible,
    _ => Purity::Fallible,
},
```

消费者（B）：`src/mir/control/opt.rs:449`（GVN/CSE）与 `:710`（DCE）都是 `if inst.purity() != Purity::Pure { … }`；`:291` / `:372` / `:685` 的文档注释分别写明 GVN、LICM、DCE 只处理 `Pure`。

⇒ 算术密集代码拿不到 GVN / LICM / DCE；`opt=2` 反而多出 8 字节。修法必须先回答「`Binary` 为什么全部 `Fallible`」——溢出检查是运行期语义，能否纯化要与 `tests/int_overflow_semantics.rs` 的契约一起决定，不能只改 purity 表。

### 3.3 非尾递归在 10k–80k 区间近似二次（A 量化；渐近复杂度未断言）

| 探针 | 深度 | 总耗时（原始） | 净耗时（减本轮末次基线 1487 ms） |
|---|---|---|---|
| `v3_44` 基线（本轮首次） | — | 2877 ms | — |
| `v3_44` 基线（本轮末次） | — | 1487 ms | — |
| `v3_51` | 5,000 | 1668 ms | 181 ms |
| `v3_43` | 10,000 | 2247 ms | 760 ms |
| `v3_36` | 20,000 | 4318 ms | 2831 ms |
| `v3_37` | 40,000 | 12901 ms | 11414 ms |
| `v3_52` | 80,000 | 47572 ms | 46085 ms |
| `v3_08` | 200,000 | **90 s 未完成** | — |

**原始总耗时**（不扣基线）翻倍比：10k→20k **1.92**、20k→40k **2.99**、40k→80k **3.69**；5k→10k 只有 1.35 —— 固定启动成本把浅深度的比值压低，原始比值只能当下界参考。

**净耗时**翻倍比（减末次基线 1487 ms）：5k→10k **4.20**、10k→20k **3.73**、20k→40k **4.03**、40k→80k **4.04**。

**净耗时对基线取值敏感，不作为独立证据**：改用本轮首次基线 2877 ms 时，20k→40k 的净比值变成 **6.96**、40k→80k 变成 **4.46**，而 5k / 10k 的净耗时变成**负数**（−1209 / −630 ms）⇒ 同一组原始数据在两种基线下给出不同比值，净耗时与翻倍比不能单独支撑复杂度结论。

**浅深度被基线波动淹没**：两次基线实测相差 1390 ms，而 5k 的净耗时（181 ms 或 −1209 ms）在两种基线下都小于这个量级 ⇒ **5k 点不能作为阈值效应的证据**。上一轮用 1620 ms 作基线算出「5k 净 19 ms、比值 34.9」，该量级落在基线波动内，本版不采纳。

**不据此断言渐近复杂度**：5 个点 + 未隔离的机制，只能说「原始总耗时在 20k→40k→80k 上分别增长 2.99× / 3.69×，与二次一致」；`v3_08`（20 万层）90 s 未完成与二次外推（80k 47.6 s ⇒ 200k ≈ 5 分钟）不矛盾，但也未排除其他解释。上一轮同机原始总耗时为 2353 / 4649 / 14831 ms（10k / 20k / 40k），本版不据此声称「对波动不敏感」—— 两次运行的基线未对齐，无法分离启动成本差异。

对照：尾递归正常（`v3_09` 1000 万层，27.4 s，exit 0，`tco = 10000000`）。

候选机制（B，**未隔离验证，不作因果结论**）：`src/runtime/vm/engine.rs` 有 4 处对帧栈的线性扫描 —— `:422`（`self.frames.iter().rev().find_map`）、`:1134`（`schedule_eval` 的 `self.frames.iter().enumerate().rev().find_map`）、`:1224`（`lookup_visible_binding`）、`:1241`（`find_barrier` 的 `rposition`）；每层递归若触发任一处即 O(深度)。`:1552` 每条指令克隆 `ControlInst`、`:1293` 续延恢复克隆整帧栈是每步常数/线性开销，**不能单独解释二次**。真正的二次来源本轮未定位。

### 3.4 类型结论侧表：10 张里 6 张零生产者，lowering 边界零消费（B）

- `src/hir/results.rs`：`TypeckResults` 有 10 张表（`expr_types`、`expr_effects`、`closure_param_specs`、`struct_defs`、`enum_defs`、`fn_return_types`、`method_resolutions`、`compiled_kernels`、`env_types`、`bindings`）；模块文档自陈「生产者是 HM/Trait/Omega 求解器，消费者是 `lower_typed` 与 LSP 侧表」。
- 六个写入方法 `insert_expr_effect` / `insert_closure_params` / `insert_fn_return_type` / `insert_method_resolution` / `insert_compiled_kernel` / `insert_env_type` 在 `src` 全树**只出现在 `src/hir/results.rs` 自身** ⇒ 这 6 张表**零生产者**（`expr_types` / `bindings` / `struct_defs` / `enum_defs` 有生产者，分布在 `typeck/hir_hm/{env,mod,signature}.rs`、`typeck/modules/{mod,hir}.rs`、`typeck/solver/mod.rs` 等）。
- 消费侧要分两层看（B）：
  - **lowering 边界零消费**：`src/mir/control/lower/mod.rs:50-56` 的 `lower_typed_inner` 只读 `typed.program()` 与 `typed.imported()`，不读任何侧表；`.results()` 访问器（`src/hir/typed.rs:108`）的外部调用点全仓只有 `tests/hir_typed.rs:54`（测试断言 `expr_type_count()`）与文档。
  - **`typed.rs` 内部有 4 处直接消费**：`:89`（`elaborate_with_imports` 的「每个表达式节点必须有类型结论」覆盖检查）、`:121`（`snapshot()` 读 `expr_type`）、`:214` / `:225`（`from_results` 读 `expr_type` 与 `fn_return_types()`）、`:260`（`binding_nodes` 读 `results.binding`）；`:190` 的 `AnalysisSnapshot::fn_return_type` 是给 LSP 的公开访问器。
  - ⇒ 「生产代码零消费者」这个说法**过宽**，准确表述是：**类型结论在 lowering 边界被丢弃**（无单态化、无去装箱、无类型驱动优化），而 elaborate / LSP 通道确实在用 `expr_types` / `bindings` / `fn_return_types` 三张表。

⇒ 类型检查的结论在 lowering 边界被丢弃（无单态化、无去装箱、无类型驱动优化），且 6 张表连写都没人写。`src/test_support.rs:384-387` 的 `lenient_lower` 之所以要手工补 `Type::Error`，正是因为 `elaborate_with_imports`（`typed.rs:89`）要求「每个表达式节点都有类型结论」——这条不变式只覆盖 `expr_types` 一张表。

### 3.5 dict 未知方法过类型检查（A）

`v3_01`：`d.foo()` 编译通过，运行期 `Runtime error (VM): Dict has no method: foo`，exit 1。⇒ 静态检查缺口（不是静默错值），但错误推迟到运行期。

### 3.6 epoll 兴趣位无法更新、stale 扫描 O(N²)（B；**本机 Windows 不可运行验证**）

`src/runtime/io_driver/epoll.rs`（185 行）：

- 常量只有 `EPOLL_CTL_ADD`(1) / `EPOLL_CTL_DEL`(2)（:12-13），**没有 `EPOLL_CTL_MOD`**。
- 每轮对 `snapshot` 里每个条目重发 `EPOLL_CTL_ADD`（:108），失败（`EEXIST`）不记录、不改用 MOD ⇒ **已注册期间兴趣位无法更新**；`flags == 0` 时 `continue`（:98-100），既不 DEL 也不 MOD，旧兴趣位继续生效。
- 交付后会 `armed.remove(&data)` + `DEL`（:170-176），所以「兴趣变更」只在「已注册且未交付」窗口内丢失 —— v2 的这一限定本轮复核成立；但对长期挂起、兴趣从读变写的连接，这个窗口可以是无限期。
- `armed: HashMap<u64, i32>` 以 **token** 为键（:86），内核以 **fd** 为键；stale 扫描 `armed.iter().filter(|(t, _)| !snapshot.iter().any(...))`（:113-117）是 O(|armed| × |snapshot|)。
- 未验证风险：fd 复用时按 fd `DEL` 可能摘掉另一个 token 的注册（本机无 Linux，未复现）。

### 3.7 `compute_dag` 逐节点耗时是均分伪造（B）

`src/runtime/compute_dag.rs:2993`：`let per_node = dur_ns / (self.nodes.len().max(1) as u64);`，随后 `start_ns + (i as u64) * per_node`、`dur_ns: per_node.max(1)`（:2994-3005）⇒ Chrome Trace 里每个节点的 `dur` 是「总耗时 ÷ 节点数」，与实际调度无关；`mora profile` 的 DAG 火焰图不能用于定位瓶颈。

### 3.8 数值转换守卫普查只扫 4.4% 的词法命中，且第一条测试的 `tea.rs` 谓词恒真（B）

`tests/numeric_cast_guard_census.rs`：

- 扫描目录写死为 `src/runtime/builtins`，而该目录只有 12 个 `.rs`、69 处 `as <整型>`；全仓 `src` 是 1553 处 / 78 文件 ⇒ **69/1553 = 4.4% 是词法比例**（按 `as <整型>` 的出现次数算），不等于「守卫覆盖面」：该判据真正的分母是「右值可追溯到用户实参的转换」，而 `hits` 只在这个目录内统计。
- 文件头自陈「全称普查」「历史口径：`src/` 下全部 60 处 / 210 处」，与当前实测（69 / 1553）不符。
- 两条测试要分清：
  - 第一条 `d340_user_facing_numeric_casts_all_have_guards` 的「不许有无守卫项」断言是 `!unguarded.iter().any(|u| u.contains("tea.rs"))`；`src/runtime/builtins` 的 12 个文件里**没有 `tea.rs`**（`traits / stats / registry / numeric / mod / method / math / linalg / impls / file / exec / bytes`）⇒ **该断言恒真**。
  - 第二条 `d340_every_unguarded_cast_has_a_confirmed_source` **有实质断言**：钉住 `exec.rs` 的 `Value::Int(self.idx as i64)`、`method.rs` 的 `String.len()` 转换行、`window` / `batch` 两个 arm 的 `if size <= 0.0` 守卫与消息文本、`stats.rs` 的 `n.fract() == 0.0` 与分桶转换行 ⇒ 它是「当前实现快照钉子」，不是恒真。
- 正面：它确实带了两个计数下界（`scanned >= 6`、`hits >= 1`），符合「全称判据必须配计数下界」；但下界写 6 而注释写「应有 10+ 个 .rs」，实际 12 个。

### 3.9 `core_architecture_guard` 的 `target_file` 从不打开（B）

`tests/core_architecture_guard.rs:310-315`：`lower_typed` 的 `target_file` 写成 `src/mir/control/lower/typed/mod.rs` —— **该路径不存在**（真实定义在 `src/mir/control/lower/mod.rs:34`）。

校验机制：`code_contains(probe)`（:1208-1210）是**全 `src` 文本搜索**；`PresentFinal` 分支只要求 ① 探针字符串在 `src` 任意文件出现、② 文档含「已定稿：{name}」、③ 文档含 `api.target_file` 字符串（:1239-1270）。⇒ `target_file` 只用于「文档里有没有这句字符串」，从不 `read_to_string`；**写错路径门禁照绿**。

### 3.10 `test_support::lenient_lower` 随生产库分发（B）

`src/test_support.rs:371-403`：`lenient_lower` 对缺结论的表达式节点注入 `Type::Error` 后继续降低（:384-387），注释自陈「只用于测试：生产管线不允许『带诊断继续降低』」。

但 `src/lib.rs` 里是 `pub mod test_support;`（**没有 `#[cfg(test)]`**）⇒ 这段「带诊断继续降低」的能力随生产库一起编译并对外可见。调用点目前只有 `src/test_support.rs:360`（生产 CLI 走 `pipeline::compile_source_with_diagnostics`，不注入 `Type::Error`）—— 风险在于**契约靠注释而非编译期保证**。

### 3.11 `std/manifest.json` 声称的 505 行为不存在（B）

`std/manifest.json`（`std/net/http` 条目）`degrade` 写明「收到 HTTP/2 之前的客户端先验（`PRI * HTTP/2.0`）或 h2c 升级请求时直接回 505」；`rg '505' src` **零命中**，`std/net/http.mora` 检索 `505|PRI|h2c` **零命中**。⇒ 符合性清单把未实现的行为登记为已实现。

### 3.12 HTTP 服务端 `workers` 无界增长（B）

`std/net/http.mora:587` `let workers: list<task_handle<any>> = []`；`:625` 每条连接 `assign workers = workers.push(h)`；`:628` 只在函数返回时 `for w in workers` drain ⇒ 默认无限服务时列表随连接数线性增长、永不回收。

### 3.13 每条指令克隆 IR 指令；续延恢复克隆整帧栈（B）

`src/runtime/vm/engine.rs:1552` `(blk.insts[frame.pc].clone(), km)`；`:1293` `let mut restored = cont.frames.clone();`。

### 3.14 三个 JIT 缓存命中后无结构校验、且无淘汰上限（B；碰撞概率未量化）

| 缓存 | 键 | 命中路径 | 性质 |
|---|---|---|---|
| `JIT_CACHE`（`native_jit.rs:1440`） | `kernel_cache_key`（`:1356`）的 64 位 FNV-1a 风格哈希（基 `0xcbf2_9ce4_8422_2325`、乘数 `0x0000_0100_0000_01b3`），混入 `n_inputs` / `broadcast_mask` / `use_avx2` / `steps.len()` 与每步的判别子 + 操作数 | `:1480` `cache.read().get(&key)` 直接返回 | 哈希键，**不比对结构** |
| `JIT_CACHE_F32`（`:1441`） | 同上再 `^ 0xF320_F320_F320_F320` 隔离命名空间 | `:1452` 同上 | 同上 |
| `JIT_GEMM_CACHE`（`:1785`） | `0x6E33_0000 \| is_f64<<3 \| rows_4<<2 \| has_bias<<1 \| apply_relu` | `:1799` 同上 | **4 个布尔的精确位编码（16 个取值），无哈希碰撞** |

- 命中路径三处都是 `get(&key).cloned()` 后直接 `return Ok(hit)` ⇒ **命中后不校验 `n_inputs` / `broadcast_mask` / `steps` 是否与缓存的机器码对应**。
- 键里的 `_ => mix(&mut h, 0xFF)`（未支持变体折叠成同一个混入值）**不可达**：`is_step_supported`（已读完全部分支）只对 `Add / Sub / Mul / AddScalar / SubScalar / MulScalar / Neg / Abs / Sqrt / Relu / StepPos / Sign`（无条件 `true`）与 `DivScalar(_, c, false)`（`c != 0.0`）返回 `true`，其余 `_ => false`；这 13 个变体在 `kernel_cache_key` 里各有独立判别子（1..13）⇒ 能进入键计算的 step 不会落到 `0xFF`。`kernel_cache_key` 也只有两个调用点（`:1451` / `:1479`），且都在 `try_run` 的 `is_chain_supported`（`:126`）闸门之后（`:1541` / `:1556`）。
- 三个缓存都只 `insert`；`native_jit.rs` 全文未见 `remove` / `clear` / 容量上限 ⇒ 元素链缓存的键空间随「不同链的数量」单调增长（本轮未见淘汰）。`JIT_GEMM_CACHE` 的键空间被 4 个布尔钉死在 **16 个取值**，不存在增长问题。
- **碰撞概率未量化**：64 位哈希在活跃链数量远小于 2^32 时碰撞概率极低，实际风险取决于同时活跃的不同链数量，本轮未统计 ⇒ 本条的实质风险是「命中后无结构校验 + 元素链缓存无淘汰上限」，而不是「碰撞即执行错误机器码」这种无条件断言。

### 3.15 GPU 全局 buffer 索引无边界守卫（B；本机无 GPU，仅静态定案）

三层都只对 **shared** 内存给了保证，全局 buffer 一层都没有：

| 层 | shared 路径 | 全局 buffer 路径 |
|---|---|---|
| 证明 | `src/common/kernel_bounds.rs` 的 `verify_kernel_shared_bounds` / `analyze_kernel_shared_bounds_for_codegen` 只分析 `LoadShared` / `StoreShared`，结论存 `sites: HashMap<SharedSiteId, SharedAccessSafety>`，未命中 fail-closed 为 `NeedsRuntimeGuard` | 全局 `KernelStmt::Store` / `KernelExpr::Load` 只被遍历以分析 index / value，**不产生任何安全性结论**；全仓检索 `GlobalBounds` / `global_bounds` 无命中 |
| 发射（CUDA PTX） | `StoreShared` / `LoadShared` 分支调用 `self.shared_proofs.safety_for_store` / `safety_for_load`，按结论发射守卫 | `st.global.*`（`kernel_compiler.rs:259 / 264 / 269 / 276 / 283 / 299`）与 `ld.global.*`（`:551 / 558 / 565 / 573 / 582 / 592`）都是 `mul.wide.s32 off, idx, N` → `add.u64 ptr, base, off` → 直接访存，**无任何守卫** |
| 启动 | `launch_compiled_kernel`（`:3237`）校验 grid / block 为正且不超过 `MAX_KERNEL_*`、参数个数、dtype、连续性与零偏移、跨设备一致性 | 同一函数把 buffer 长度作为 `KernelLaunchArg::VramBuffer { handle, byte_len, dtype }` 交给后端，但**不校验「索引表达式是否落在 buffer 元素数内」**（启动期也无法校验运行期索引）；PTX 发射路径也不据 `byte_len` 生成任何边界比较 |

⇒ 越界全局访存在 CUDA 上是未定义行为（静默读写相邻显存或非法访存），而 shared 路径有 fail-closed 的运行期守卫 ⇒ **同一个 `kernel` 语言里两类 buffer 的安全保证不对等**，且这个不对等在类型层与启动层都不可见。同一份 kernel 走 CPU 时进的是自述「bounds-checked, zero unsafe」的协作模拟器（buffer 以 `CpuParamBuf` 承载）⇒ **同一个越界索引在 CPU 模拟路径被拦、在 GPU PTX 路径是 UB**，不对等又叠加了一层。

限制：本条只覆盖实读的 CUDA PTX 发射路径（`emit_ptx` / `emit_ptx_for_block`，`:932` / `:938`）；SPIR-V 路径（`emit_spirv_words`，`:2375`）、后端 `launch_custom_kernel` 是否据 `byte_len` 另做检查、CPU 模拟器的边界检查实现细节，本轮均未读；本机无 GPU，未复现。

### 3.16 `to_int()` 越界饱和，违反数值塔「不饱和」契约（A）

`v3_53_to_int_saturation.mora`（HEAD 实跑）：

| 表达式 | 结果 |
|---|---|
| `let big = 1e19` 后 `big.to_int()` | `9223372036854775807`（`i64::MAX`） |
| `(1e19).to_int()`（常量） | `9223372036854775807` |
| `(-1e19).to_int()`（常量） | `-9223372036854775808`（`i64::MIN`） |
| `(2.5).to_int()` / `(-2.5).to_int()` | `2` / `-2`（截断向零） |

exit 0；`--check` 输出 `No type errors found. (21 expressions)`（exit 0）——**常量操作数也不在编译期拒绝**。

根因（B）：`src/runtime/builtins/numeric.rs:63-84` 的 `to_int` 分支对 `NaN` / `±inf` 显式报 `MoraError::Runtime("to_int: NaN/Inf cannot convert to int")`，其余直接 `Ok(Value::Int(*f as i64))` —— Rust `as` 语义是**截断向零 + 越界饱和**，越界既不报错也不回绕。

规范冲突（B）：`docs/mora-spec.md` §3.6 写明「`Int` 的溢出**报运行时错误**（不 panic、不回绕、不饱和）」，且 `tests/int_overflow_semantics.rs`（D468）把 `Int` 算术钉成 checked i64。⇒ **同一个「装不下」在算术上报错、在 `to_int()` 上静默饱和**，违反 §3.6 的核心不变式「同一对操作数，不同运算，结果必须一致」。

影响：`to_int()` 是 `ADR-strong-typing-policy` §2.2 登记的既有方法（`methods.rs:1473` 签名、`scalar.rs:64` 返回 `Type::Int`、`builtin_methods/tests.rs:660` 断言），任何依赖它做边界钳制的代码都拿到静默错值。

修法方向：与 `as` 数值转换统一到**同一语义表**——可表示性检查 + 越界 / 非有限值报错 + 常量编译期拒绝；取整方向保持截断向零（依据 D19 / D468 的除 / 模 Contract，**不是**当前实现）。迁移面：`std/**`、`examples/**`、`tests/conformance/**` 中 `to_int()` 调用点为 **0**（已 grep），受影响的是 `tests/**` 的 Rust 断言与探针。

### 3.17 `to_float()` 无可表示性检查，静默丢精度（A）

`v3_54_to_float_precision.mora`（HEAD 实跑）：

| 表达式 | 结果 | 判定 |
|---|---|---|
| `let a = 9007199254740993i` 后 `a.to_float()` | `9007199254740992.0` | 2^53+1 被舍成 2^53，**静默丢位** |
| `(9223372036854775807i).to_float()` | `9223372036854775808.0` | 值改变且越出 i64 |
| `(9007199254740994i).to_float()` | `9007199254740994.0` | 2^53+2 **可精确表示**（正确） |

exit 0；`--check` 输出 `No type errors found. (13 expressions)`（exit 0）。

根因（B）：`src/runtime/builtins/numeric.rs:57-61` 的 `to_float` 分支是 `Value::Int(n) => Ok(Value::Float(*n as f64))` —— 无任何可表示性判定。

规范冲突（B）：`docs/mora-spec.md` §3.6「**装不下就报错，不静默降级**」：跨塔运算前做可表示性检查，`a + 1.0`（`a = 2^53+1`）必须报 Runtime error；形式化不变式是 `Int(i) ≺ Float(f) ⟺ i <_exact f`（「需 i 可被 f64 精确表示」）。⇒ `to_float()` 与跨塔运算给出**不同**结论，违反「同一对操作数，不同运算，结果必须一致」。

注意（避免误判）：`2^53+2 = 9007199254740994` **可以**被 f64 精确表示，因此按形式化不变式它**必须允许**；规范正文举的 `\|i\| > 2^53` 是保守示例，与形式化不变式不等价。

修法方向：与 `as` / `to_int` 统一到同一语义表：按「`i` 能否被 f64 精确表示」判定，不可表示则报错（常量编译期拒绝）。迁移面：`std/**`、`examples/**`、`tests/conformance/**` 中 `to_float()` 调用点为 **0**（已 grep）。

---

## 4. P2

### 4.1 版本注释三处互不一致（B）

`Cargo.toml` = 0.112.0；`src/lib.rs:1` 写「v0.110.0」；`src/lib.rs` 中 `pub mod syntax;` 上方注释写「v0.113.0 Stage C」。运行期 `mora::VERSION` 由 `build.rs` 从 `Cargo.toml` 注入（`pub const VERSION: &str = env!("MORAGIT_VERSION")`）⇒ **不影响版本号输出**，但注释已漂移。

### 4.2 架构图提交戳停在父提交，门禁只查标签存在（B）

`docs/architecture-diagram.md:5` `**Last verified commit**: 1200398b…`（= HEAD 的父提交）；`tests/agent_context_authority.rs:44-48` 只断言文档含 `**Last verified commit**:` 字样，**不比对 HEAD**。同一文件对**内容**漂移有守卫（:49-59 禁止 `check_program_witnesses` / `typeck::check_mir` / `DualSpan` 等），对**新鲜度**没有。

### 4.3 嵌套上限注释与实现不一致；库入口无栈预算（B）

`src/main.rs:13` 注释写 `hir::MAX_EXPR_NESTING = 512`，`src/hir/lower/mod.rs:46` 实际 `pub const MAX_EXPR_NESTING: usize = 1200`；`stack_size` 只出现在 `src/main.rs:21`、`src/lsp/server.rs:99` 与若干测试（`tests/depth_and_diagnostics.rs:67`、`tests/pipeline_e2e.rs:318/334` 等）⇒ **作为库被调用时没有栈预算**。

### 4.4 单行 1024 token 上限先于嵌套上限触发（A）

`v3_19`（2604 token）与 `v3_20`（2204 token）都报 `statement too long: … exceeds limit 1024`（exit 2）⇒ 单行深嵌套永远先撞 token 上限，`MAX_EXPR_NESTING = 1200` 在单行写法下不可达；多行写法本轮未测。

### 4.5 负维度张量通过类型检查（A）

`v3_28`（`tensor<f32, [-3]>`）`--check` 输出 `No type errors found. (3 expressions)`，exit 0 —— 只拒 0 维，不拒负维。

### 4.6 lambda 不能自递归（A）

`v3_23` 报 `Unbound variable 'f'`（exit 2）⇒ 没有 `let rec` / 具名 lambda 形式，递归只能靠 `task`。

### 4.7 struct 字段不可写（A；设计选择，缺陷只在诊断）

`v3_17`（`assign p.x = 5i`）报 `parse error` / `Unexpected character '.x '`（exit 2）⇒ 字段写入在语法层就不存在；`assign_stmt`（`parser.rs:1370-1393`）只接受裸标识符。

判定：**不可变字段是设计选择**（规范未承诺字段写入），不算缺陷；缺陷在**诊断质量** —— 把 token 片段说成 `Unexpected character '.x '`（`.x` 不是字符，是两个 token），且不提示「字段写入不被支持」。

### 4.8 `fn` 命名声明缺失，`task` 有签名（A；设计选择，缺陷只在诊断；修正 v2 §2.5）

`v3_15`（`task add(a: int, b: int): int`）`--check` 通过；`v3_16`（`fn add(a: int, b: int) -> int`）报 **5 条 parse error，且顺序倒置**（先报第 4 行 `end`，再报第 2 行 `->` / `:` / `fn`），并把 token 说成 `Unexpected character`。

判定：**只有 `task` 一种命名声明是设计选择**（规范以 `task` 为声明形式），不算缺陷；缺陷在**诊断质量** —— 错误条数与顺序都误导（先报无关的 `end`），且把 token 描述成 `Unexpected character`。

### 4.9 JSON 深度上限 256，错误标签误导（A）

`v3_12` 输出 `len = 262144` 后 `Runtime error (VM): serialization error: json.parse: JSON nesting depth exceeds maximum of 256`（exit 1）⇒ 上限本身是好的（不爆栈），但**解析错误被归类为 `serialization error`**。

### 4.10 rename 无作用域区分 + 坐标单位不一致（B；未端到端复现）

- `src/lsp/providers/rename.rs:47-48`：`collect_definitions` / `collect_references(&doc.tree.hir, &old_name)` 按**名字**收集，无作用域/遮蔽判定 ⇒ 改名会波及同名外层绑定。
- 坐标链三处单位不一致：`offset_to_span`（`src/hir/lower/mod.rs:232-244`）产出 `Span::new(line, offset - line_start)` —— **0 基字节列**；`locate_identifier`（`src/lsp/providers/position.rs`）签名是 `column_1based`、内部按 **char** 工作并返回 0 基 char 列；`rename.rs:73` 再交给 `char_to_utf16_col`（期望 0 基 char 索引）。同行出现两次同名或行内含非 ASCII 时可能定位到错误出现位置；**本轮未做端到端复现**。
- 正面：`pos_of`（`position.rs`）对负数 position 做了钳制并写明理由；`position.rs` 是唯一换算收口。

### 4.11 两套词法器并存，旧词法器仍在生产路径（B）

`src/lexer.rs`（`scan_tokens` 在 `:224`）与 `src/syntax/lexer.rs` 同时存在；`src/hir/literal_syntax.rs:39` 仍调用 `lexer.scan_tokens()` ⇒ 旧词法器不是死代码。规则是否分叉、管线跑几次词法/解析，本轮未复核（C）。

### 4.12 测试分类清单 94.6% 是模板注释，Known-defect 只有 1 条（B）

- `tests/test_classification.json`（1349 行）：`files` 327 条 + `overrides` 8 条 = 335 条分类；Contract 295 / Regression 30 / Characterization 9 / **Known-defect 1**。
- 注释前缀分布：`Contract tests for …` 229、`Unit contract tests …` 61、`Regression tests for …` 27 ⇒ **317 条（94.6%）是「X tests for <路径>」模板**；另有 6 条半模板（`Characterization of current behavior in X; not a contract.`）；真正逐条撰写的只有 12 条。
- 覆盖守卫是实的：`manifest_covers_exactly_all_test_files` 要求 327 个含 `#[test]` 的文件**恰好**被登记；`known_defects_are_explicit_and_actionable` 要求 Known-defect 清单非空。
- 问题：Known-defect 通道只有 1 条（`json_serializers_disagree`），而本轮实测的 P0 健全性击穿一条都没登记 ⇒ 分类清单的「已知缺陷」维度基本未被使用。

### 4.13 `docs/archive/INDEX.md` 承诺的门禁不存在（B）

`docs/archive/INDEX.md:51` 写「`tests/doc_link_hygiene.rs`（cutover 阶段新增）会校验 `docs/` 活跃文档中的 `src/**` 链接存在性」；`tests/doc_link_hygiene.rs` **不存在**，全仓只有这一处提到它。（本轮**未修改**这一行，以保持审计可复现。）

### 4.14 未被调用的 reusable CI 默认只跑 `--lib`（B）

`.github/workflows/reusable-rust-ci.yml` 的 `test-command` 默认值是 `cargo test --lib`（:42-46），而全仓没有任何工作流 `uses:` 它（只在自身注释 `:5` 与归档 changelog 出现）。

**主 CI 是全量的**：`.github/workflows/ci.yml` 跑 `cargo check --workspace --all-targets`、`cargo test --workspace --lib` + `cargo test --workspace --all-targets`（ubuntu / windows / macos × stable）、`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`。⇒ 风险仅在于将来有人改用 reusable 工作流且不改默认值。

### 4.15 examples 覆盖极小（B）

`ci.yml` 的 integration job 只循环执行 `examples/hm_basic_demo.mora` **一个文件**；`examples/` 下其余脚本无 CI 覆盖。

### 4.16 `mora install` 无版本与校验和字段（B）

`src/cli/install.rs` 检索 `sha256` / `checksum` / `version` **零命中**。

### 4.17 `mora fmt` 仍会破坏 `::` 的规范形式（A，v2 遗留；**不破坏语义**）

`p3_fmt.mora` → `fmt --stdout` 输出 `let c = Color ::Red`，exit 0。根因 `src/syntax/format.rs:421-431`：`ColonColon` 只在「紧贴右侧（prev）」表里，不在「紧贴左侧（next）」表（:422-426）⇒ `::` 前被插空格。

复核补测（stderr 分离后比对）：

| 项 | `p3_fmt.mora`（原文件） | `fmt --stdout` 的**精确输出**（未加任何注释） | `v3_50_fmt_colon_roundtrip.mora`（精确输出 + 一行注释） |
|---|---|---|---|
| 运行 stdout | `Color::Red` | `Color::Red` | `Color::Red` |
| exit 码 | 0 | 0 | 0 |
| `--check` | — | — | `No type errors found. (3 expressions)`，exit 0 |

（精确输出由 `mora fmt --stdout p3_fmt.mora > <tmp>` 生成后直接运行；入库的 `v3_50` 额外带一行说明注释，因此它**不是**逐字节的格式化输出。）

⇒ 在这一个 fixture 上，`::` 的格式化**只破坏规范形式，不破坏可解析性与语义**（与 §2.3 的 `- -1` → `--1` 不同，后者输出不可解析）。它仍是格式化器缺陷（同一不变式：输出应与输入语义等价且保持规范形式），但严重度低于 §2.3。**等价性只在此 fixture 上验证**，未做全语料往返测试。

### 4.18 AI 栈若干条目升级为 B

- CUDA PTX 固定 `.target sm_50`（`src/runtime/gpu/cuda.rs:427`、`src/runtime/gpu/kernel_compiler.rs:964`）。
- AD 代码分布在 5 个文件：`src/runtime/autograd.rs`、`src/runtime/autograd_higher_order.rs`、`src/runtime/compute_dag/autodiff.rs`、`src/runtime/compute_dag/flash_bwd.rs`、`src/runtime/compute_dag/checkpoint.rs`；`FlashAttentionGrad` 出现在 `autodiff.rs` 与 `flash_bwd.rs`。（「7 套并存」未复核。）
- `read_kv` 签名 `pub fn read_kv(&self, seq_id: u64) -> MoraResult<(Arc<Tensor>, Arc<Tensor>)>`（`src/runtime/kv_cache.rs:804`）⇒ 每次返回该序列的**完整** K/V 张量。（「每步下载全部历史页」的实现细节未复核。）

---

## 5. 已推翻 / 未复现（负结果）

### 5.1 v2 的结论在 HEAD `258c12e` 上已修复（7 条）

**v2 与这些修复在同一个提交 `258c12e` 入库**，而 v2 的基线写的是父提交 `1200398`（v2 开头明确标注了基线与审计日）⇒ v2 描述的是修复前的状态，**入库即过期**（不是自相矛盾：它没有声称自己描述的是 `258c12e`）。

| v2 条目 | HEAD 实测 |
|---|---|
| §2.1 `assign a[0] = v` 静默丢下标 | `p10` / `p11` 现在报 `parse error` / `Unexpected character '[0] '`（exit 2）；`assign_stmt`（`parser.rs:1370-1393`）已改为非裸名落 `ErrorNode` |
| §2.2 非穷尽 `match` 返回 `nil` | `p2b` / `v3_10` / `v3_11` / `v3_26` / `v3_32` / `v3_33` 全部报 `non-exhaustive match`（exit 2） |
| §3.2 Union 子类型 OR 谓词反例 | `type_def.rs:595` 现在是 `members.iter().all(...)`；`p15` 报 `expected int \| nil, got float`（exit 2） |
| §3.3 `ForAll` 直接剥壳 | `type_def.rs:422-433`、`:579-590` 现在带 `skolemize_forall` 与变量比对 |
| §3.4 跨模块导出擦除 `Arrow` / 效应行变量 | `src/typeck/modules/mod.rs:523/536/545/559/600` 保留 `Type::Arrow` 与 `EffectRow::Var` |
| §3.5 `EffectRow` 是有序列表 | `src/typeck/solver/row.rs` 改用 `BTreeSet`，并有 `unify_cons_is_order_insensitive`（:317） |
| §5.2b `AGENTS.md` §1.2 过期管线描述 | `AGENTS.md` 已重写；检索 `check_program_witnesses` / `13cd3ea` / `P6-3B` 零命中 |

### 5.2 本轮子代理结论被我实跑推翻（4 条）

- **效果行逃逸**：`v3_34`（`mk().run()`）与 `v3_35`（`h.run()`）都报 `Effect row mismatch: … got { Ask }`（exit 2）。
- **穷尽性元变量绕过**：`v3_26` / `v3_32` / `v3_33` 仍报 `non-exhaustive match`。
- **「放弃续延丢 `defer`」**：`v3_46` 输出 `cleanup-ran` + `r=	body-done`（exit 0）⇒ defer 正常执行。
- **「`IndexAssign` 在普通程序可达」**：被 `in_kernel_body` 门控（`parser.rs:1409`），非裸名目标落 `ErrorNode`。

### 5.3 语义与健壮性负结果（怀疑过但未复现，10 条）

- dict 现在是强类型 `dict<K,V>`（异构被拒）；迭代序按 key 排序且稳定（`v3_02`：`keys=[a,b,c,m,y,z]`、`values=[2,4,6,3,5,1]`、`k0=a v0=2`）。
- `exec.parallel` 超时不静默丢结果：`v3_13` `len = 2`，超时项显式记 `error: timeout after 500ms`。
- JSON 深嵌套不爆栈：256 深度上限，优雅报错（`v3_12`）。
- 整数溢出 / 除零 / `i64::MIN / -1` 全部按规范报运行时错误（`v3_04` / `v3_05` / `v3_06`）。
- 字符串按字符边界索引：`v3_14` `len = 3`、`idx0 = 中`、`idx2 = 字`。
- NaN 行为符合 IEEE：`v3_07` `nan == nan = false`、`nan < 1 = false`。
- 多发重放：`v3_47`（单发）`captured-body-ran` 一次；`v3_48`（多发）`after-perform` 打印两次、`a= body-done` / `b= body-done` ⇒ 被捕获段确实重放（符合多发语义）；「线性资源帧被重放」这一层**本轮未隔离验证**。
- `p12`（单个 spawn 调 `exec.parallel`）正常返回 ⇒ 死锁需要池饱和，不是无条件。
- `p14`（无 `else` 的 if 值传给 `Int` 形参）仍被拒 `expected int, got nil`。
- 尾递归 1000 万层正常（`v3_09`）。

### 5.4 v2 说法需修正（3 条）

- §2.5「不存在带签名的函数声明语法」**不准确**：`task f(x: T): R` 存在且带签名（`v3_15`），缺的只是 `fn` 形式（`v3_16`）。
- §5.4「宏卫生脚手架近乎零使用」**在 HEAD 不成立**：`MacroScopeSet` 56 处 / 18 文件、`hygien*` 48 处 / 19 文件。
- §5.5「577 处裸指针」与本轮口径不同：本轮 `*(const|mut)` 664 处 / 15 文件（v2 自己也标注了口径差异）。

---

## 6. v2 → v3 对照

| v2 | v2 结论 | v3 处置 |
|---|---|---|
| §2.1 | `assign` 静默丢下标 | **已修复（HEAD）** → §5.1 |
| §2.2 | 非穷尽 `match` 返回 `nil` | **已修复（HEAD）** → §5.1 |
| §2.3 | `fmt` 破坏 `::` | 仍在 → §4.17 |
| §2.4 | dict 未知方法过检查 | 仍在 → §3.5 |
| §2.5 | 无带签名函数声明 | **需修正** → §4.8 / §5.4 |
| §3.1 | 类型结论不进入后端 | 仍在，并量化到「10 张表 6 张零生产者、lowering 边界零消费」→ §3.4 |
| §3.2 | Union OR 谓词 | **已修复** → §5.1 |
| §3.3 | `ForAll` 剥壳 | **已修复** → §5.1 |
| §3.4 | 跨模块擦除 | **已修复** → §5.1 |
| §3.5 | `EffectRow` 有序 | **已修复** → §5.1 |
| §3.6 | 「`let` 注解被忽略」 | 推翻（v2 已自陈）→ 保持 |
| §4 | 每条指令克隆 / 优化默认关闭 / resume 克隆整栈 / `exec` 死锁 / epoll / `select` 泄漏 / JIT 键 / `build` 拷贝 exe / TLS 空 `server_name` / 移动优化 | 克隆两项仍在（§3.13）；死锁仍在（§2.5）；epoll 细化（§3.6）；JIT 键仍在（§3.14）；其余未复核 → §附 C |
| §5.1 | 逐节点耗时伪造 | 仍在 → §3.7 |
| §5.2 | manifest 505 | 仍在 → §3.11 |
| §5.2b | `AGENTS.md` 过期 | **已修复** → §5.1 |
| §5.3 | HTTP `workers` 无界 | 仍在 → §3.12 |
| §5.4 | 宏卫生近乎零使用 | **推翻** → §5.4 |
| §5.5 | std / 工程债 | 口径更新 → §1、§4.12 |
| §6 | C 档未复核清单 | 部分升级为 B（词法器、`offset_to_span`、`read_kv`、AD 文件分布、CUDA `sm_50`、`install`、`spawn_blocking` 存在性）；其余仍 C → §4.10 / §4.11 / §4.18 / §附 C |
| §7 | 优先级 | 重排 → §7 |

---

## 7. 优先级与修复方向

| 级别 | 事项 | 依据 |
|---|---|---|
| **P0** | dict 下标读取的静态类型必须反映缺失键（语言级决策，不是运行期 nil 检查） | §2.1 |
| **P0** | 格式化器建立「输出与输入语义等价」不变式 + 写盘前往返校验（可解析是必要不充分条件） | §2.3 |
| **P0** | `for` 头部非预期 token 必须落 `ErrorNode`；把该规则写成解析器不变式并配全称守卫 | §2.4 |
| **P0** | 阻塞 builtin 改走 `VmYield::AwaitFuture`，禁止在 worker 上 `block_on` | §2.5 |
| **P1** | `break` / `continue` 之后的非预期后缀必须报错（未定义语法不得静默接受） | §2.2 |
| **P1** | `as <非 dyn>` 必须报错或实现；同步修正 `docs/mora-spec.md` | §3.1 |
| **P1** | 先决定 `Binary` 能否纯化（与溢出检查契约一起），再谈优化器 | §3.2 |
| **P1** | 定位非尾递归在 10k–80k 区间的二次来源（`v3_08` 20 万层 90 s 未完成；5k 点被基线噪声淹没，不作阈值依据） | §3.3 |
| **P1** | 类型结论侧表：先决定 6 张零生产者表是删还是补，再谈接入 lowering | §3.4 |
| **P1** | dict 未知方法应在类型检查期拒绝 | §3.5 |
| **P1** | epoll 补 `EPOLL_CTL_MOD`、兴趣为空时 `DEL`、stale 扫描改索引 | §3.6 |
| **P1** | `compute_dag` 逐节点耗时改为真实计时或删除该 trace 段 | §3.7 |
| **P1** | 数值转换普查扩到全 `src`，并把第一条测试的 `tea.rs` 恒真断言换成真实判据（第二条测试有实质断言，保留） | §3.8 |
| **P1** | `core_architecture_guard` 校验 `target_file` 真实存在 | §3.9 |
| **P1** | `test_support` 加 `#[cfg(test)]` 或把 `lenient_lower` 移出生产库 | §3.10 |
| **P1** | `std/manifest.json` 的 505 声称：实现或改清单 | §3.11 |
| **P1** | HTTP `workers` 回收已完成任务 | §3.12 |
| **P1** | 每步指令克隆 / 续延整栈克隆 | §3.13 |
| **P1** | JIT 缓存改结构键或命中后加结构校验，并补淘汰 / 上限（GEMM 键已是精确位编码，风险在无校验与无淘汰） | §3.14 |
| **P1** | GPU 全局 buffer 索引补边界守卫或 fail-closed 证明（与 shared 路径对齐；本机无 GPU，仅静态定案） | §3.15 |
| **P1** | `to_int()` / `to_float()` 与 `as` 统一到同一可表示性语义表（越界 / 非有限 / 不可精确表示一律报错；常量编译期拒绝） | §3.16 / §3.17 |
| **P2** | 版本注释、架构图提交戳与新鲜度守卫、嵌套上限注释、库入口栈预算 | §4.1–§4.3 |
| **P2** | 负维度、lambda 自递归、struct 字段写入、`fn` 声明、JSON 错误标签 | §4.5–§4.9 |
| **P2** | rename 作用域与坐标单位、词法器收敛、分类清单模板注释与 Known-defect 通道 | §4.10–§4.12 |
| **P2** | 文档承诺的不存在门禁、reusable CI 默认值、examples 覆盖、`install` 版本/校验和 | §4.13–§4.16 |

**修复顺序建议**：先修「静默接受 / 静默丢弃」这一类（§2.2、§2.4、§3.1）——它们共享同一个不变式，且是后面所有类型级保证的前提；再修格式化往返不变式（§2.3，可独立并行）；dict 缺失键（§2.1）需要语言级决策；类型结论接入 lowering（§3.4）是最大的一块地基；优化器（§3.2）依赖溢出语义契约的决定；门禁类（§3.8、§3.9、§4.2、§4.12、§4.13）可独立并行修。

---

## 附 A：探针清单（本轮新增 44 个 `v3_*` + 复核补 4 个 + 复核后补 2 个）

探针是 `.mora` 数据文件，不构成 cargo 测试目标；目录内共 70 个 `.mora`：本轮新增 44 个 `v3_*`、复核补 4 个（`v3_49`–`v3_52`）、复核后补 2 个（`v3_53`–`v3_54`）、v2 时期沿用的 20 个 `p*`（`p1`–`p15`），后者本轮在 HEAD 上重跑的结果见 §5.1。

| 探针 | 验证点 | HEAD 结果 |
|---|---|---|
| `v3_01_dict_any` | dict 强类型 / 未知方法 / 缺失键 | `keys=[a,b]`、`a+1=2`、`missing=nil`、运行期 `Dict has no method: foo`（exit 1） |
| `v3_02_dict_order` | 迭代序 | `keys=[a,b,c,m,y,z]`、`values=[2,4,6,3,5,1]`、`k0=a v0=2`（exit 0） |
| `v3_03_cast_semantics` | `as` 运行期语义 | 全部保持原值（exit 0） |
| `v3_04_int_overflow` | 整数溢出 | 运行期错误（exit 1） |
| `v3_05_div_zero` | 除零 | 运行期错误（exit 1） |
| `v3_06_min_div_neg1` | `i64::MIN / -1` | 运行期错误（exit 1） |
| `v3_07_nan` | NaN | `nan == nan = false`、`nan as int = nan`（exit 0） |
| `v3_08_deep_recursion` | 20 万层非尾递归 | **90 s 未完成** |
| `v3_09_tco` | 1000 万层尾递归 | `tco = 10000000`（27.4 s，exit 0） |
| `v3_10_match_int` | int 穷尽性 | `non-exhaustive match`（exit 2） |
| `v3_11_match_dyn` | dyn 穷尽性 | `non-exhaustive match`（exit 2） |
| `v3_12_json_deep` | JSON 深度 | 256 上限，报 `serialization error`（exit 1） |
| `v3_13_exec_timeout` | `exec.parallel` 超时 | `len = 2`，超时项 `error: timeout after 500ms`（exit 0） |
| `v3_14_str_utf8` | 字符串字符边界 | `len = 3`、`idx0 = 中`、`idx2 = 字`（exit 0） |
| `v3_15_task_decl` | `task` 带签名声明 | `--check` 通过（exit 0） |
| `v3_16_fn_decl` | `fn` 命名声明 | 5 条 parse error，顺序倒置（exit 2） |
| `v3_17_struct_field_write` | 字段写入 | parse error（exit 2） |
| `v3_18_opt_numeric` | 数值热循环 | `acc = 749999750000.0`；opt=0 7519 ms / opt=2 6376 ms；字节码 281 / 289 |
| `v3_19_nesting_over` | 单行 2604 token | `statement too long … 1024`（exit 2） |
| `v3_20_nesting_under` | 单行 2204 token | 同上（exit 2） |
| `v3_21_as_noop_type` | `as` 静态类型 | `expected int, got float`（exit 2） |
| `v3_22_as_runtime_kind` | `as` 后比较/字符串化 | `x = 1.9`、`x == 1i = false`、`str = 1.9`（exit 0） |
| `v3_23_lambda_selfref` | lambda 自递归 | `Unbound variable 'f'`（exit 2） |
| `v3_24_dict_missing_key_type` | 缺失键过类型检查 | `--check` 通过；运行 `call = nil`（exit 0） |
| `v3_26_exhaustiveness_metavar` | 元变量绕过穷尽性 | 仍报 `non-exhaustive match`（exit 2） |
| `v3_28_negative_dim` | 负维度 | `--check` 通过（exit 0） |
| `v3_31_dict_index_static_type` | `d[k]` 静态类型为 `V` | `expected string, got int`（exit 2） |
| `v3_32_match_if_scrutinee` | if 作 scrutinee | 仍报（exit 2） |
| `v3_33_match_list_elem` | list 元素 scrutinee | 仍报（exit 2） |
| `v3_34_effect_escape_call_receiver` | 效果行逃逸（调用接收者） | `Effect row mismatch … got { Ask }`（exit 2） |
| `v3_35_effect_control_bare_var` | 效果行逃逸（裸变量） | 同上（exit 2） |
| `v3_36_recursion_20k` | 2 万层 | 4318 ms（净 2831 ms；上一轮 4649 ms） |
| `v3_37_recursion_40k` | 4 万层 | 12901 ms（净 11414 ms；上一轮 14831 ms） |
| `v3_38_fmt_double_minus` | `- -1` 格式化 | `fmt --stdout` 输出 `let x = --1` |
| `v3_39_break_label` | `break outer` | 只跳内层，exit 0 |
| `v3_40_for_junk` | `for i j in` | 0 错误编译执行（exit 0） |
| `v3_41_for_dollar` | `for i $ in` | 0 错误编译执行（exit 0） |
| `v3_42_lex_error_expr` | 表达式位置 `$` | parse error（exit 2） |
| `v3_43_recursion_10k` | 1 万层 | 2247 ms（净 760 ms；上一轮 2353 ms） |
| `v3_44_baseline` | 启动基线 | 2877 ms（本轮首次）/ 1487 ms（本轮末次） |
| `v3_45_fmt_output_roundtrip` | fmt 输出回灌 | parse error（exit 2） |
| `v3_46_defer_abandon` | 放弃续延是否丢 defer | `cleanup-ran` + `r= body-done`（exit 0） |
| `v3_47_multishot_replay` | 单发重放 | `captured-body-ran` 一次（exit 0） |
| `v3_48_multishot_after_perform` | 多发重放 | `after-perform` 两次（exit 0） |
| `v3_49_break_expr_suffix` | `break` / `continue` 的任意表达式后缀 | `break-loop i= 1` / `continue-loop j= 1` / `continue-loop j= 3` / `done`（exit 0，后缀被丢弃） |
| `v3_50_fmt_colon_roundtrip` | `p3_fmt` 的 fmt 输出能否重解析、语义是否保持 | 运行 `Color::Red`（exit 0）；`--check` 通过（exit 0） |
| `v3_51_recursion_5k` | 5 千层非尾递归 | 1668 ms（净 181 ms，落在基线噪声内） |
| `v3_52_recursion_80k` | 8 万层非尾递归 | 47572 ms（净 46085 ms） |
| `v3_53_to_int_saturation` | `to_int()` 越界饱和 | `1e19 → 9223372036854775807`、`-1e19 → -9223372036854775808`；`2.5 → 2`；exit 0，`--check` 通过（21 expressions） |
| `v3_54_to_float_precision` | `to_float()` 无可表示性检查 | `2^53+1 → 9007199254740992.0`（丢位）、`i64::MAX → 9223372036854775808.0`；`2^53+2` 正确；exit 0，`--check` 通过（13 expressions） |

编号 `v3_25` / `v3_27` / `v3_29` / `v3_30` 空缺（本轮未产出）。

## 附 B：复现命令

```
cargo build --bin mora
target\debug\mora.exe tests\fixtures\defect_probes\v3_24_dict_missing_key_type.mora
target\debug\mora.exe --check tests\fixtures\defect_probes\v3_24_dict_missing_key_type.mora
target\debug\mora.exe tests\fixtures\defect_probes\v3_49_break_expr_suffix.mora
target\debug\mora.exe tests\fixtures\defect_probes\v3_50_fmt_colon_roundtrip.mora
target\debug\mora.exe --check tests\fixtures\defect_probes\v3_50_fmt_colon_roundtrip.mora
target\debug\mora.exe fmt --stdout tests\fixtures\defect_probes\p3_fmt.mora
target\debug\mora.exe tests\fixtures\defect_probes\v3_51_recursion_5k.mora
target\debug\mora.exe tests\fixtures\defect_probes\v3_52_recursion_80k.mora
target\debug\mora.exe fmt --stdout tests\fixtures\defect_probes\v3_38_fmt_double_minus.mora
target\debug\mora.exe --opt=0 build tests\fixtures\defect_probes\v3_18_opt_numeric.mora --emit-bc -o target\v3_18_o0.bc
target\debug\mora.exe --opt=2 build tests\fixtures\defect_probes\v3_18_opt_numeric.mora --emit-bc -o target\v3_18_o2.bc
```

注意：banner 与能力清单走 stderr（合并输出需过滤 `^(Mora v|\s+Built-in:|\s+并发与抽象:|\s+类型与执行:)`）；`--opt=N` 必须在 `args[1]`（`mora --opt=1 file.mora`），`mora build --help` 不认该选项；`p13_exec_saturation.mora` 需 60 s 超时观察；`v3_08` 需 90 s 以上；`v3_52_recursion_80k.mora` 约 48 s；计时类探针建议同机同会话连跑并各测两次基线（`v3_44`）。

## 附 C：未复核清单（C 档）

以下条目本轮**未复核**，引用前必须自行验证：

- **前端**：两套词法器规则是否分叉、管线词法/解析次数、`incremental_reparse`（`src/syntax/reparse.rs:28`）的 UTF-8 切分 panic 风险、CST→HIR 丢失借用/元组。
- **调度器**：无 work-stealing、`spawn_blocking`（`scheduler.rs:1045`、`:1311`）是否每次新建 OS 线程、`abort`（`:800/997/1107/1696`）是否触碰执行器任务、`select_arms`（`:2214`）提前返回是否泄漏等待票据。
- **续延/资源**：多发时线性资源帧是否被重放（`v3_48` 只验证了被捕获段重放）。
- **GPU（本机无 GPU）**：Vulkan / Metal `f64` 静默降 `f32`、VRAM 白名单、`HOST_VISIBLE`（`src` 检索零命中）、Tensor Core / shared-memory tiling / 多 stream / launch 同步、SPIR-V 发射路径（`emit_spirv_words`）的全局访存是否同样无守卫。（全局 buffer 索引无边界守卫已升级为 §3.15，限定在实读的 PTX 发射路径。）
- **数值/算子**：`fp8` / `i4` GPU 静默回退 CPU、eager matmul 走 CPU 三重循环 + D2H/H2D。
- **自动微分**：是否 7 套并存、`FlashAttentionGrad` 是否单线程标量、`trace_dag` 是否借用 eager tape。
- **分布式**：全程 D2H + CPU TCP + H2D、`all_reduce_async` 取消后死锁（`src` 只有 `src/value.rs:749` 的方法名）、P2P 每次新建连接。
- **推理**：`read_kv` 是否每步下载全部历史页（签名已确认返回整序列 K/V）、`serving` 是否 batch=1 串行。
- **值模型**：`Value` 尺寸、`RegSlot` 内联标量数、2 字段 struct 的堆分配次数。
- **模块/包管理**：导入扁平无命名空间、模块缓存与环检测、路径解析规则数。
- **TLS**：空 `server_name` 的跳过分支（调用点 `openssl.rs:824/828` 已确认）、无吊销检查、服务端私钥落盘、并发读写记录序、DLL 劫持面。
- **平台**：aarch64 `epoll_event` 布局。
- **解释态性能**：GGUF 反量化、BPE、BigInt 在 VM 里跑。

## 附 D：本轮未做的事

- 未运行 `cargo test --all-targets` / `cargo clippy` / `cargo fmt --check`（磁盘风险）⇒ **不声称任何门禁为绿**。
- 未修改任何生产代码；本轮只做审计与文档归档。
- 未验证 GPU / Linux 行为（硬件与平台限制）。
- 已取得三次顾问复核（提交后只读一次、修订前一次、收尾一次），处置明细见 §0.4；**仍未闭合 / 未验证的条目见 §附 E**。

---

## 附 E：仍未闭合 / 未验证清单（复核后）

顾问第三次复核明确要求「不要把每个复核点都报成已闭合」。本附录把**复核过程中被点名、但本轮没有闭合或没有验证**的条目集中列出，每条写明「本轮做到哪一步」与「要闭合还缺什么」；引用这些条目时必须带上「未闭合」前提。

| # | 条目 | 本轮做到哪 | 要闭合还缺什么 |
|---|---|---|---|
| E1 | §2.5 死锁的调用线程身份 | 已追到 `spawn` → `enqueue`（`scheduler.rs:1301` / `:1303`）、`worker_loop`（`:903`）在池工作线程 poll、`core.rs:435-436` 的 `Arc::ptr_eq` 断言；`p13` 60 s 挂起实测支持 | 逐行追 `engine.rs:3634` 之后 `ControlSpawnTarget::Call` → `spawn` 的具体调用点，确认 `exec.parallel` 一定在 pool future 内执行（而非主线程） |
| E2 | §3.3 非尾递归的二次来源 | 5 个深度的原始总耗时 + 两种基线下的净比值已给出；10k–80k 与二次一致 | 隔离机制（替换 / 禁用单点后重测）才能从「与二次一致」升为「机制已定位」；**渐近复杂度本版不断言** |
| E3 | §3.14 JIT 元素链缓存 | 键构造、命中路径、`is_chain_supported` 闸门、`0xFF` 分支不可达均已读码确认；`JIT_GEMM_CACHE` 为 16 取值精确编码 | 统计同时活跃的不同链数量并估算 64 位哈希碰撞概率；评估「无淘汰 / 无上限」的内存后果 |
| E4 | §3.15 GPU 全局 buffer 越界 | CUDA PTX 发射路径的 `st.global.*` / `ld.global.*` 无守卫、`kernel_bounds` 只证 shared、`launch_compiled_kernel` 传 `byte_len` 但不校验索引，均已静态确认 | 读 SPIR-V 路径（`emit_spirv_words` `:2375`）、后端 `launch_custom_kernel` 是否据 `byte_len` 另做检查、CPU 模拟器的边界检查实现；**本机无 GPU，无法复现** |
| E5 | §2.3 / §4.17 `mora fmt` 的语义保持 | 单 fixture（`p3_fmt.mora` ↔ 精确 `fmt --stdout` 输出）stdout + exit 码一致（stderr 分离） | 全语料往返对拍（格式化 → 重解析 → 运行结果比对）；入库的 `v3_50` 比精确输出多一行注释，**不是**逐字节的格式化输出 |
| E6 | 门禁状态 | 未运行 `cargo test --all-targets` / `cargo clippy --all-features` / `cargo fmt --check` | 在磁盘充足的机器上跑全量门禁（仓库记录过一次全量测试产生 104 GB pdb）；**本报告不声称任何门禁为绿** |
| E7 | §3.6 epoll 行为 | 只能静态定案（缺 `EPOLL_CTL_MOD`、兴趣为空不 DEL、stale 扫描 O(\|armed\|×\|snapshot\|)） | Linux 上实跑复现；本机 Windows 不可运行验证 |
| E8 | 渲染层 | 程序化检查通过：表格列数零错位、附录 A 表格连续、相对链接目标存在、行尾保持 LF | 未在 Markdown 渲染器里目视全篇（本报告是纯文本交付物，未做渲染截图） |
| E9 | 文档承诺的不存在门禁 | §4.13 记录 `docs/archive/INDEX.md:51` 承诺的 `tests/doc_link_hygiene.rs` 不存在；**本轮故意不改**以保持审计可复现 | 修它属于另一次改动（本轮只做审计、归档与文档修订） |

其余 C 档未复核条目（前端、调度器其余面、续延 / 资源、数值 / 算子、自动微分、分布式、推理、值模型、模块 / 包管理、TLS、平台、解释态性能）仍见 §附 C；本附录只列「复核过程中被点名、但本轮没有闭合或没有验证」的那部分。
