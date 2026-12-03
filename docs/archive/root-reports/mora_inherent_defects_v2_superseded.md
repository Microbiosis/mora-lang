> **已归档（2026-12-03）** —— 本文件不再作为事实源。
>
> - **为什么归档**：① 基线 `1200398` 是现行 HEAD `258c12e` 的**父提交**，而 v2 与该提交的修复**同时入库**，因此 §2.1 / §2.2 / §3.2 / §3.3 / §3.4 / §3.5 / §5.2b 描述的是修复前的状态 —— v2 开头明确标注了自己的基线与审计日，所以这是**入库即过期**，不是自相矛盾；② §2.5、§5.4、§5.5 的说法经复核需修正；③ v3 已重扫全仓并给出 A/B/C 证据分档与负结果。
> - **现状入口**：[`docs/mora_inherent_defects_v3.md`](../../mora_inherent_defects_v3.md)。
> - **正文保持原文不动**：其中的行号、测试数量与探针结果均为当时快照，不做维护。

# mora-lang 固有缺陷审计（复核版）

> 基线：commit `1200398`，`Cargo.toml` = 0.112.0，审计日 2026-12-02。
> 前版（未复核）已归档至 `docs/archive/root-reports/mora_inherent_defects_v1_unverified.md`，本版逐条复核后取代之。

## 证据分档

| 档 | 含义 |
|---|---|
| **A** | 本次用 `target/debug/mora.exe` 实际运行复现，可重放 |
| **B** | 已定位并读过源码，行号可核对 |
| **C** | 沿用前版说法，本次未复核 |

复核覆盖：前版约 55 条可指认论断 → A 档 6 条、B 档 16 条、推翻 1 条、降级 3 条、修正 2 条；其余约 30 条仍为 C 档（见 §6）。

**独立核验（对抗式，只读）**：实证类 5 条（§2.1、§2.2、§2.3、§4、§5.1）裁决 5/5 TRUE；代码定位类 8 条裁决 6 TRUE / 1 PARTIAL / 1 FALSE。核验方纠正了两处——epoll 的「永不生效」应改为「仅在已注册且未交付的窗口内失效」（§4 表），§3.2 的「不可达」判断被推翻并由本机复现确认（该条从 P2 升回 P0）。

本版另有四处自我修正，均已在正文标注：§2.1 初稿归因错误（真因在解析器而非类型检查器）、TLS 一条判高（调用方有回退）、`engine.rs:236` 误列为缺陷（顶层主线程，安全）、§3.2 的可达性判断反转。

---

## 1. 实测基线

| 项 | 数值 | 口径 |
|---|---|---|
| `src/` Rust | 242 文件 / 142,442 行 | `Get-Content \| Measure-Object -Line` |
| `std/` Mora | 17 文件 / 5,815 行 | 同上 |
| 集成测试 | 264 个 `.rs` | `tests/*.rs` |
| `unsafe` 块 | 311 | `rg 'unsafe\s*\{' src` |
| 裸指针 | 577 | `rg '\*(const\|mut)\s' src`（前版记 656，口径不同） |
| >2000 行文件 | 12 个 | 见下 |
| `[dependencies]` | 0 条 | `Cargo.toml`（零外部依赖成立） |
| `target/` | 71.52 GB | 递归求和 |
| 工作区脏文件 | 42 | `git status --short` |
| `cargo check --all-targets` | 通过，16.43s | — |
| `std/` trait / enum | 0 / 0 | `rg '^\s*(pub\s+)?(trait\|enum)\s+\w' std` |
| `std/` `any` 出现 | 231 次 | `rg -o 'any' std`（前版记 198，口径不同） |

超大文件（前版记 13 个，实测 12 个）：
`compute_dag.rs` 5750、`vm/builtins.rs` 5462、`value/tensor.rs` 4513、`gpu/cuda.rs` 4131、`gpu/kernel_compiler.rs` 4061、`vm/engine.rs` 3982、`gpu/vulkan_spirv.rs` 3344、`gpu/vulkan.rs` 3151、`gpu/metal.rs` 2836、`native_jit.rs` 2442、`scheduler.rs` 2305、`autograd.rs` 2135。

---

## 2. 本次实测新增的缺陷（A 档）

### 2.1 `assign a[i] = v` 静默丢弃下标 —— 静默错误编译

前版称「`IndexAssign` 零约束，可变容器协变」；本版初稿改成「检查器拿容器类型比右值」。**两版都不对**，根因在解析器。

`src/syntax/parser.rs:1367-1377` 的 `assign_stmt` 在 `assign` 之后把所有 token 一路 bump 到 `=` 为止：

```rust
while !self.at_stmt_end() && !self.at(SyntaxKind::Assign) {
    self.bump();
}
```

`src/hir/lower/stmt.rs:154-156` 再从该节点里取**第一个标识符**当目标：

```rust
let target = self.first_ident_except_keyword(node, "assign").unwrap_or_default();
```

于是 `assign a[0] = X` 被编译成 `assign a = X`——下标整个消失，退化为**整表替换**。

实测（`p10_assign_drop.mora`）：

```mora
let a = [1, 2, 3]
assign a[0] = [9, 9, 9]
print("a =", a)          -- 输出 a = [9, 9, 9]，exit 0
```

dict 同理（`p11`）：`assign d["a"] = { a: 5, b: 6 }` → `d = { a: 5, b: 6 }`。

三种表象：

1. **类型相容时 → 静默错误编译**：程序语义与字面意图不同，无任何告警，exit 0。这是本次审计发现的最高危项——比崩溃更坏，因为它安静地跑出错误结果。
2. **类型不相容时 → 误导性报错**：报 `expected list<int>, got int`，看起来像类型错误，实际是解析阶段把下标丢了。
3. **真正的元素写入在普通程序里不存在**：`IndexAssign` 被 `in_kernel_body` 门控（`parser.rs:1393`），注释写明「普通程序里的容器是值语义/不可变的」，仅 GPU `kernel` 体内可达。

第 3 点作为语言设计选择可以讨论，但**不能用静默丢弃下标的方式表达**：`assign` 遇到非裸名目标应当直接报错，而不是猜一个目标继续编译。

### 2.2 非穷尽 `match` 静默返回 `nil`

```mora
enum Color
  Red
  Green
end
let c = Color::Green
let r = match c with
  Color::Red => 1
end
print("非穷尽 match 结果 =", r)
```

实测输出 `非穷尽 match 结果 =	nil`，**exit 0，零告警**。静态类型推断为 `int`，运行期得到 `nil` —— 类型健全性被击穿。位置 `src/mir/control/lower/expr.rs:1471-1476`，注释直言「所有臂都不匹配时落到 Nil（与 parser 恢复契约一致）」。解析器的容错契约漏进了运行期语义。

### 2.3 `mora fmt` 破坏 `::`

`mora fmt --stdout` 把 `Color::Red` 输出为 `Color ::Red`，且 exit 0（即它认为这是正确格式）。前版称 `Enum ::Variant`，一致。

根因（独立核验补出，已复核）：`src/syntax/format.rs:409` 的 `need_space` 判定中，`ColonColon` 只出现在「前一个 token 是它时不加空格」的表里（`:429`），却**不在「下一个 token 是它时不加空格」的表**（`:421-426`）中。于是 `::` 前面落到函数末尾的 `true` 分支，被插入一个空格。修法是把这个表补上 `ColonColon`。

### 2.4 dict 未知方法通过类型检查

`let d = { a: 1 }; print(d.foo())` 编译通过，运行期报 `Runtime error (VM): Dict has no method: foo`。前版称「静默放行」——准确说法是**类型检查静默放行、运行期才失败**，属静态检查缺口，不是静默错误值。

### 2.5 不存在带签名的函数声明语法

`fn need_int(x: Int) -> Int` 触发 4 处 parse error。只有 `let f = fn(x) ... end` / `let f = fn(x: Int) ... end` 两种形态。前版记「没有函数类型注解」，实际更彻底：**命名函数声明这一形态整体缺失**。

---

## 3. 类型系统与求解器

### 3.1 类型结论不进入后端 —— 成立（B）
`src/mir/control/lower/mod.rs:50-86` 的 `lower_typed_inner` 只取 `typed.program()` 与 `typed.imported()`，从不读 `typed.results()`。`TypeckResults` 的十张表（`src/hir/results.rs:33-45`）在 `results.rs:10` 自述「消费者是 `lower_typed` 与 LSP 侧表」——与实现不符。整个 HM 求解结果在下沉边界被丢弃，因此无单态化、无去装箱、无类型驱动的优化。

### 3.2 合并子类型的 OR 判定 —— **可达性判断被推翻，降级撤回**

`src/typeck/model/type_def.rs:579-583`：`Type::Union(members) => members.iter().any(|m| m.subtype_of(super_ty))`，即 `Int | String <: Int` 为真。格上的缺陷本身成立。

**本版初稿曾判定它「不可达、仅潜伏」，该判断是错的**，经独立核验指出并由本机复现确认：

1. `if` 无 `else` 分支会产生 `T | Nil`。这不是推测——仓库自己的测试 `src/typeck/hir_hm/tests.rs:230` `if_without_else_is_union_with_nil` 就断言 `let a = if true then 1 end` 的类型是 `Union[Int, Nil]`。
2. 有了真实的 Union 值之后，OR 谓词就能把 `nil` 分支"或"过去。实测（`p15_union_counter.mora`）：

```mora
let y = if true then (if false then 1 end) else 2.5 end
print("y 的值 =", y)          -- 输出 y 的值 = nil，exit 0
```

类型检查通过、静态类型为 `Float`，运行期得到 `nil`，零告警。这就是一次**可复现的健全性击穿**，不是潜伏缺陷。

3. 但该 OR 谓词并非万能：`let u = if false then 1 end` 传给标注 `Int` 的形参仍被拒（`p14`，报 `expected int, got nil`）。所以「`Int | String <: Int` 可直接利用」这一步尚未证实，能证实的是 `Union` 上的 OR 判定确实放行了运行时为 `nil` 的表达式。

结论：这条应从「P2 潜伏」提到 **P0/P1**，且修法不只是把 `any` 改 `all`——还要同时处理 `if` 无 `else` 时的 `T | Nil` 与分支合并的传播，否则改完谓词仍会有同类逃逸。

### 3.3 `ForAll` 直接剥壳 —— 成立（B）
`type_def.rs:422-427` 与 `573-577`：`Type::ForAll(_, inner) => inner.compatible_with(...)`，无实例化、无 Skolem 化。全称量词退化为「忽略量词」。

### 3.4 跨模块导出擦除 —— 成立（B）
`src/typeck/modules/mod.rs:544` 与 `:554`：`Type::Arrow(_, _, _) => Type::Any`；`:535`：`EffectRow::Var(_) => EffectRow::Empty`。回调参数类型与效应行变量在导出边界被擦成顶层，跨模块的调用者拿到的信息比模块内少。

### 3.5 `EffectRow` 是有序列表 —— 成立（B）
`src/typeck/solver/row.rs:115-127` 要求 `h1 == h2` 才继续合一，因此 `{io, async}` 与 `{async, io}` 无法合一。效应集合本质无序，用列表编码是类型基础层的建模错误。

### 3.6 推翻：`let` 类型注解并非被忽略
前版未直接主张这点，但「类型系统形同虚设」的叙述容易引出该推论。实测 `let x: Int = "abc"` 被正确拒绝（`let 的类型注解与初始值类型不一致`）。注解是**强制执行**的。

---

## 4. IR、VM 与运行时

| 缺陷 | 证据 | 档 |
|---|---|---|
| 每条指令克隆 `ControlInst` | `src/runtime/vm/engine.rs:1552` `(blk.insts[frame.pc].clone(), km)` | B |
| 优化默认关闭 | `src/mir/control/opt.rs:52` `unwrap_or(OptLevel::None)`；`:66-70` `Default` 走 `from_env()` | B |
| 续延 resume 无条件克隆整个帧栈 | `engine.rs:1293` `let mut restored = cont.frames.clone();` | B |
| `exec.parallel` 在 worker 上 `block_on`，池子饱和即挂死 | `src/runtime/builtins/exec.rs:249`；`block_on` 在当前线程 park（`scheduler.rs:1161-1180`），而其等待的子任务只能跑在同一池；池大小 = `available_parallelism` 钳 2–16（`scheduler.rs:1138-1141`）。**复现**：`p12`（单个 spawn 调用）正常退出；`p13`（64 个 spawn 各调一次）25 秒零输出、进程不退 | **A** |
| epoll 只有 ADD / DEL，无 MOD | `src/runtime/io_driver/epoll.rs:108` 仅 `EPOLL_CTL_ADD`，且失败（`EEXIST`）时不记录。兴趣从只读变读写时，在「已注册且尚未交付」的窗口内新兴趣被丢弃；交付后 `:161` 会 DEL，下一轮可重新 ADD，故不是永久失效 | B |
| epoll 主循环 O(N²) | `epoll.rs:113-117` 对每个 `armed` 项线性扫 `snapshot` | B |
| `select` 提前返回泄漏等待票据 | `src/runtime/scheduler.rs:2261` 直接 `return`，此时 `cleanup_guard.channels` 仍为空，已 park 的 channel 保留陈旧 waiter | B |
| JIT 缓存仅以 64 位哈希为键 | `src/runtime/native_jit.rs:1440-1471`、`:1479-1494`，`HashMap<u64, Arc<..>>`；碰撞即执行错误机器码；无淘汰，可执行页不回收 | B |
| `mora build` = 拷贝宿主 exe + 追加字节流 | `src/cli/bundle.rs:27-28` `MORABC02TAIL`、`:135` 注释「Clone current mora runtime executable」 | B |
| TLS 空 `server_name` 关闭主机名校验 | **复核后降级为 PARTIAL**：`tls/openssl.rs:673` + `:819-842` 确实在 `server_name` 为空时整段跳过 `set1_host` / `set1_ip_asc`；但调用方 `vm/builtins.rs:748-750` 在空值时会回退到 `extract_host_from_addr(addr)`，而该函数（`builtins.rs:2737-2749`）仅在 addr 为 `":443"` 或空串时返回空。故正常调用不可达，属纵深防御缺失而非可用漏洞 | **B（降级）** |
| 任一活跃 handle 关闭移动优化 | `engine.rs:1525` `let can_move = !self.has_active_barrier();` | B |

### 4.1 根因：VM 的 await 一律靠阻塞线程实现 —— 成立（A）

`exec.parallel` 不是孤立 bug，是同一模式的第 N 个实例。全仓有 **14 处** `.block_on(`。需要区分两类，否则会误判：

- **安全**：`src/runtime/vm/engine.rs:236` 位于顶层 `run_loop`，只用于主线程驱动（`execute_program` / REPL），此处 `block_on` 不占 worker；
- **有害**：`src/runtime/builtins/exec.rs:249` 等**同步 builtin 内部**的 `block_on`。builtin 由 `step_script` 直接调用，此时线程正是调度器的 worker。

`spawn` 出来的任务由同一个池的 worker 执行（`p13` 挂死即为证据：64 个 spawn 任务占满 worker）。于是形成闭环：

> VM 帧跑在 worker 上 → 同步 builtin 在该 worker 上 `block_on` 停车 → 它等的子任务只能由同一池的其他 worker 执行 → 并发数 ≥ 池大小时，所有 worker 都在停车，无人能跑。

因此触发条件不是"用了 `exec.parallel`"，而是**在 `spawn` 任务里触发了任何同步阻塞 builtin**（`exec.parallel`、`File` 异步 IO、TLS、`Import` 的 `run_fs`）。池大小 2–16（`scheduler.rs:1138-1141`），门槛很低。

### 4.2 修法方向：复用已有的 `VmYield::AwaitFuture` 通道

关键事实在 `src/runtime/scheduler.rs:1617-1660`：M:N fiber 循环**本来就**是正确的。它拿到 `VmYield::AwaitFuture(fut)` 时用 `race2(task_ctx.cancelled(), fut).await` 协作等待，再 `resume_with_value` 恢复帧——全程不阻塞 worker。

缺陷不在调度器，而在"同步 builtin 私自 `block_on`"这个契约：它绕过了 yield 通道，把 worker 停死，fiber 循环永远拿不回控制权。

两条结论：

1. **正确修法是让阻塞 builtin 经由 `VmYield::AwaitFuture` 让出**，由 fiber 循环协作等待。机制已经存在，属于"把已有正确通道接上"，不是新造地基。
2. **把 `block_on` 挪到独立线程无效**：worker 仍要 `join` 等结果，占用时长一分不减，死锁条件原样不变。这一点极易被误判成"换个线程就好了"，特意记下。

真正的修法是逐个把 `exec.parallel`、`File` 异步 IO、TLS、`Import` 的 `run_fs` 从"同步阻塞"改造成"发起 future 并让出"。这是跨 builtin 的系统性改造，不是单点修复——也因此本次审计**不给出**临时补丁。

---

## 5. AI 栈、前端工具链与工程

### 5.1 逐节点耗时是伪造的 —— 成立（A/B）
`src/runtime/compute_dag.rs:2993`：`let per_node = dur_ns / (self.nodes.len().max(1) as u64);`，随后按序号均分时间轴（`start_ns + i * per_node`）。Chrome Trace 里每个节点的 `dur` 是**总耗时除以节点数**，与实际调度无关。`mora profile` 输出的 DAG 火焰图因此不可用于定位瓶颈。

### 5.2 文档声称的行为在代码中不存在 —— 成立（B）
`std/manifest.json:498` 写明「收到 HTTP/2 之前的客户端先验（`PRI * HTTP/2.0`）或 h2c 升级请求时直接回 505」，但 `src` 全树 `rg '505'` **零命中**。符合性门禁把未实现的行为登记为已实现。

### 5.2b `AGENTS.md` 描述的「当前代码现状」已过期 —— 成立（B）

`AGENTS.md` §1.2 把「当前代码现状（截至 P6-3B `13cd3ea`）」写成 `Lexer::scan_tokens → ParserV3::compile (MirWitness[]) → typeck::check_mir::check_program_witnesses`。实测：

- `rg 'check_program_witnesses' src` **零命中**；
- `src/pipeline.rs:313-329` 的真实调用链是 `parse_source_to_hir → elaborate::elaborate → lower_typed → optimize_program → verify_program → VM`。

即实际跑的已经是该节描述的「目标标准管线」（CST → HIR → HM → Control SSA），而被称为「过渡态」的见证人管线已不存在。规则文件里最权威的那段架构描述与代码不符，会误导后续所有 agent 与协作者——它比 manifest 漂移更值得优先修，因为它决定别人怎么改代码。

### 5.3 HTTP 服务端 `workers` 无界增长 —— 成立（A/B）
`std/net/http.mora:587` 声明 `workers: list<task_handle<any>> = []`；`:625` 每接受一条连接 `assign workers = workers.push(h)`；`:628` 只在函数返回时 drain。`max_requests <= 0`（默认无限服务）时该列表随连接数线性增长，永不回收。

### 5.4 宏卫生脚手架近乎零使用 —— 成立（B）
`MacroScopeSet` 全树 20 处引用，`hygien*`（大小写不敏感）仅 2 处。宏是运行期按值调用的函数，卫生机制停留在类型定义层。

### 5.5 标准库与工程债 —— 实测
`std/` 0 个 trait、0 个 enum、231 次 `any`；零外部依赖下 311 个 `unsafe {}`、577 处裸指针；12 个超 2000 行文件；`target/` 71.52 GB；工作区 42 个脏文件。

---

## 6. 未复核清单（C 档）

以下沿用前版说法，本次**未**定位或未复现，引用前需自行验证：

- GPU：CUDA 固定 `sm_50`、无 Tensor Core、无 shared-memory tiling、无多 stream、每次 launch 同步；FlashAttention 的 `d_v` 冗余；Vulkan 只申请 `HOST_VISIBLE`。
- 数值/算子：`fp8`/`i4` GPU 静默回退 CPU；Vulkan/Metal `f64` slice 静默截断为 `f32`；eager matmul 走 CPU 三重循环 + D2H/H2D。
- 自动微分：7 套并存实现；`FlashAttentionGrad` 单线程标量；`trace_dag` 借用 eager tape 导致控制流冻结、形状写死。
- 分布式：全程 D2H + CPU TCP + H2D，无 NCCL/RDMA；`all_reduce_async` 取消后死锁；P2P 每次新建连接。
- 推理：`read_kv` 每步下载全部历史页；`serving` 实为 batch=1 串行。
- 续延语义：中止时泄漏 `defer` 与 AD 磁带；多发时重复执行 `defer`、重复 `pop_tape`。
- 值模型：`Value` 约 104–112 B；`RegSlot` 只内联 4 种标量；2 字段 struct 构造 4 次堆分配。
- 前端：新旧两个词法器规则分叉、管线 4 次词法 + 2 次解析；`offset_to_span` O(N²)；`incremental_reparse` 可能因 UTF-8 切分 panic；CST→HIR 丢失 `as`/借用/`break label`/元组。
- LSP：增量更新是假的、一个语法错误让 HIR 置空；rename 无作用域且漏改调用点；补全不读光标位置。
- 模块/包管理：导入扁平无命名空间；运行时无模块缓存与环检测；路径解析 4 套规则；`mora install` 无版本与校验和。
- TLS 其余：无 macOS 后端、无吊销检查、服务端私钥落盘、并发读写破坏记录序、DLL 劫持面。
- 平台：aarch64 的 `epoll_event` 布局曾错误导致静默失效。
- 解释态性能：GGUF 反量化、BPE、BigInt 在 VM 里跑。

---

## 7. 优先级（按「已实证 + 影响」重排）

| 优先级 | 事项 | 依据 |
|---|---|---|
| **P0** | `assign` 遇到非裸名目标必须报错，禁止静默丢弃下标 | §2.1 实测，静默错误编译 |
| **P0** | 补穷尽性检查，或让 `match` 缺臂报错而非 `nil` | §2.2 实测，健全性 |
| **P0** | 合并谓词 `any` → `all`，并同时处理 `if` 无 `else` 的 `T \| Nil` 传播 | §3.2，已复现 p15 |
| **P0** | 类型结论接入 lowering | §3.1 |
| **P0** | `exec.parallel` 禁止在 worker 上 `block_on`（池子饱和即挂死，已复现） | §4 |
| **P0** | epoll 补 `EPOLL_CTL_MOD` | §4 |
| **P0** | JIT 缓存改为完整结构键（或加结构校验） | §4 |
| **P1** | 导出边界保留 `Arrow` / 效应行变量 | §3.4 |
| **P1** | `EffectRow` 改为集合语义 | §3.5 |
| **P1** | 续延 resume 按需还原，不克隆整栈 | §4 |
| **P1** | `select` 提前返回补齐票据清理 | §4 |
| **P1** | `mora fmt` 修 `::` 前后空白 | §2.3 实测 |
| **P1** | HTTP `workers` 回收已完成任务 | §5.3 |
| **P1** | 修 `AGENTS.md` §1.2 的过期管线描述；对齐 manifest 与实际实现 | §5.2、§5.2b |
| **P2** | 拆分 12 个巨型文件为 workspace | §1 |
| **P2** | 清理 42 个脏文件与 C 档未复核项 | §1、§6 |
| **P2** | TLS：空 `server_name` 应当显式拒绝，而非依赖调用方回退（纵深防御） | §4，已降级 |

---

## 附：可重放探针

探针脚本已纳入仓库 `tests/fixtures/defect_probes/`（不参与 `cargo test` / `mora test` 自动发现，只作为可重放的证据）：

| 文件 | 验证点 | 结果 |
|---|---|---|
| `p2b_match.mora` | 非穷尽 match | 输出 `nil`，exit 0 |
| `p3_fmt.mora` | `mora fmt` 对 `::` | `Color ::Red` |
| `p8b_indexassign.mora` | 异型下标赋值 | 被拒（报容器类型） |
| `p8c_legit_index.mora` | 同型下标赋值 | 被拒（报容器类型） |
| `p8d_dict_index.mora` | dict 键赋值 | 被拒（报容器类型） |
| `p9_unknownmethod.mora` | 未知方法 | 过检查，运行期失败 |
| `p10_assign_drop.mora` | `assign a[0] = [...]` | 下标被丢弃，整表替换，exit 0 |
| `p11_assign_drop_dict.mora` | `assign d["a"] = {...}` | 同上，整表替换 |
| `p12_exec_parallel_spawn.mora` | 单个 spawn 内调 `exec.parallel` | 正常返回（未达饱和） |
| `p13_exec_saturation.mora` | 64 个 spawn 各调 `exec.parallel` | **挂死**，25s 无输出 |
| `p14_if_noelse.mora` | 无 `else` 的 if 值传给 `Int` 形参 | 被拒：`expected int, got nil` |
| `p15_union_counter.mora` | 嵌套无 `else` 的 if | **静态 Float / 运行期 nil**，exit 0 |
| `p1b_union.mora` / `p5` / `p6` / `p7` | 合并类型可达性 | 均被拒，判定为不可达 |
| `p4_ann.mora` | `let` 注解强制力 | 正确拒绝 |

复现方式（逐条）：

```
target\debug\mora.exe tests\fixtures\defect_probes\p2b_match.mora
target\debug\mora.exe fmt --stdout tests\fixtures\defect_probes\p3_fmt.mora
```

批量复现：

```powershell
Get-ChildItem tests\fixtures\defect_probes\*.mora | ForEach-Object {
  "===== $($_.Name) ====="
  & .\target\debug\mora.exe $_.FullName 2>&1 | Select-Object -Skip 4
  "exit=$LASTEXITCODE"
}
```

期望：`p2b` 打印 `nil` 且 exit 0；`p8b/p8c/p8d` 全部报 `expected <容器类型>`；`p9` 过检查后运行期失败；`p10/p11` 打印出被整表替换后的值且 exit 0（静默错误编译）。

注意 `p3` 用 `run` 跑只会打印枚举值的 `Display`（`Color::Red`），**看不出**格式化缺陷——它必须用 `mora fmt --stdout` 才复现（见上方逐条命令）。
