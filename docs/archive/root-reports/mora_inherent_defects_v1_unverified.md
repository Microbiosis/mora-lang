# mora-lang 固有缺陷分析报告

> 基线：commit `1200398`，`Cargo.toml` = 0.112.0。
> 来源：5 路子代理只读源码审计，带文件与行号证据。主代理未逐条复核，也未运行测试。

## 总览

1. 前端类型检查与后端执行断链。
2. 零依赖政策已变成安全与维护负债。
3. AI 栈停留在功能演示级。
4. 工具链、模块和宏系统不完整。
5. 工程治理偏形式化。

---

## 一、类型系统与前后端断链

### 1.1 类型信息未被后端消费
- `TypeckResults` 定义 10 张侧表，只写入 `expr_types` 和 `bindings`（`src/typeck/hir_hm/env.rs:265-300`）。
- `lower_typed_inner` 从不调用 `typed.results()`（`src/mir/control/lower/mod.rs:50-86`）。
- IR 无类型，无单态化，无去装箱。所有 `Binary` 被标为 `Fallible`（`src/mir/control/ir/inst.rs:729`），GVN、LICM、DCE 对算术基本无效。
- GPU kernel 被降级两次（`typeck/hir_hm/stmt.rs:140` 与 `mir/control/lower/stmt.rs:541`）。

### 1.2 健全性漏洞
| 问题 | 位置 |
|---|---|
| `Union` 子类型用 `.any()`，`Int\|String <: Int` | `src/typeck/model/type_def.rs:579` |
| `ForAll` 直接剥壳，无实例化和 Skolem 化 | `solver/unify.rs:867, 1099` |
| `IndexAssign` 零约束，可变容器协变 | `hir_hm/stmt.rs:210` |
| 非穷尽 `match` 运行时静默得到 `Nil` | `mir/control/lower/expr.rs:1471` |
| 跨模块导出把回调参数擦除为 `Any`，效应行变量擦除为 `Empty` | `typeck/modules/mod.rs:533-563` |
| `Any`/`Unknown`/标量与 `dict` 未知方法静默放行 | `type_util.rs:225-230` |

### 1.3 求解器与检查深度
- 整除推理被锁在 `#[cfg(test)]`，语言层无法表达 `H % KV == 0`。
- `reshape` 在体积无法判定时放行；`Unranked` 广播有反例（`tensor_rules/dim.rs:111-136`）。
- `kernel_bounds` 只验证 `shared` 内存，不验证全局 `buf`，也无法建模 `bid*bdim+tid`。
- `EffectRow` 是有序列表，`{io,async}` 与 `{async,io}` 无法合一（`solver/row.rs:115`）。
- 效应推断在 HM 之前按语法遍历，高阶闭包调用贡献的效应为 0（`hir_hm/effect_row.rs`）。
- Resource 检查依赖变量名集合，别名或放进容器即失效。

### 1.4 Trait 与泛型
- 没有 trait bound、关联类型、HKT 和函数类型注解。
- `impl` 只检查方法名，不检查签名和 supertrait（`diagnostics.rs:106`）。
- 没有 orphan 规则；重复 `impl` 时，类型检查取第一个，运行时取最后一个。
- 分派全部是运行期查表。

---

## 二、IR、VM 与运行时

| 领域 | 缺陷 |
|---|---|
| 值模型 | `Value` 约 104–112B；`RegSlot` 只内联 4 种标量；List 块约 3.5KB；2 字段 struct 构造要 4 次堆分配 |
| 热循环 | 每条指令克隆 `ControlInst`（`vm/engine.rs:1545`）；每次调用多次堆分配；默认 `OptLevel::None` |
| 打包 | `mora build` 拷贝宿主 exe 并追加 IR 字节流，无机器码 |
| 内存 | 全 `Arc`，无周期回收；`ModuleGlobals` 与 `Task`/`struct` 的强引用环在正常程序中即泄漏 |
| 续延 | 无条件克隆整个帧栈；中止时泄漏 `defer` 和 AD 磁带；多发时重复执行 `defer`，重复 `pop_tape` 而崩溃 |
| Perceus | 任一活跃 `handle` 都会关闭移动优化（`engine.rs:1525`） |
| 并发 | `exec.parallel` 在池内 `block_on`，可确定性死锁（`builtins/exec.rs:249`）；文件 IO 每次新建 OS 线程；单个全局队列锁，无 work-stealing |
| IO | epoll 只有 `ADD` 没有 `MOD`，全双工写事件不会送达；存在 O(N²) 扫描（`io_driver/epoll.rs:89-128`） |
| `select` | 提前返回路径泄漏等待票据（`scheduler.rs:2250-2295`） |
| TLS | 无 macOS 原生后端；空 `server_name` 跳过主机名校验；无吊销检查；服务端私钥落盘；并发读写破坏记录序；DLL 劫持面 |

---

## 三、AI 栈

### 3.1 计算与微分
- 以 `Vec<f64>` 为公共总线；eager matmul 用 CPU 三重循环加 D2H/H2D（`value/tensor.rs:4403`）。
- 非 5 核节点会让整张 DAG 退出 VRAM；`FlashAttentionGrad` 是单线程标量 CPU 核。
- 自动微分有 7 套实现，规则重复维护。
- `trace_dag` 借用 eager tape 追踪：控制流冻结、形状写死、`token_ids` 被烘焙为常量、只支持单输出。
- `to_dtype`/`to_device` 在追踪图中被当成 `Identity`。
- `run_profiled` 把总耗时平均分摊，是伪造的逐节点耗时（`compute_dag.rs:2993`）。

### 3.2 GPU 与 JIT
- CUDA 固定 `sm_50`，无 Tensor Core，无 shared-memory tiling，无多 stream，每次 launch 都 `cuCtxSynchronize`。
- FlashAttention 核有 `d_v` 倍冗余计算。
- Vulkan 只申请 `HOST_VISIBLE` 内存，无 `DEVICE_LOCAL`，且无子分配器。
- `fp8`/`i4` 在 GPU 上不支持，会静默回退 CPU；Vulkan 和 Metal 的 `f64` slice 路径静默截断为 `f32`。
- JIT 只有 x86-64，只覆盖 2 个算子；缓存仅以 64 位哈希为键，碰撞即 UB，可执行页永不回收（`native_jit.rs:1440-1499`）；GEMM 无缓存分块。

### 3.3 分布式与推理
- 通信全程走 D2H、CPU TCP、H2D，无 NCCL 和 RDMA。
- `broadcast` 和 `reduce_scatter` 用全量 ring；P2P 每次新建连接；`all_reduce_async` 取消后死锁。
- `read_kv` 每步下载全部历史页并重建张量；仅单层模型走 KV cache；`serving` 实为 batch=1 串行。

---

## 四、前端工具链、宏、模块与包管理

- **解析**
  - 无独立语法错误通道，未闭合语法 0 错误通过。
  - 新旧两个词法器规则已分叉，管线 4 次词法加 2 次解析。
  - `offset_to_span` 是 O(N²)，Span 混用 4 种坐标单位。
  - `incremental_reparse` 无结构校验，且可能因 UTF-8 切分而 panic。
- **CST→HIR**
  - 静默丢失 `as` 转换、借用、`break label`、元组等语义。
- **宏**
  - 宏是运行期按值调用的函数，并非卫生宏。
  - hygiene 脚手架在生产代码里零调用，`MacroScopeSet` 是单链表。
  - `quasiquote` 规范示例不展开；语句位置的 `eval` 被劫持成断言。
- **模块**
  - 导入是扁平的，无命名空间；后写覆盖前写。
  - 类型检查与运行时在传递导出上不一致。
  - 运行时无模块缓存和环检测，循环导入无限递归，菱形导入重复执行。
  - 路径解析有 4 套规则。
- **包管理**
  - 只有 `curl` 下载单个文件，无版本和校验和，`import` 不搜索 `vendor/`。
- **LSP**
  - 增量更新是假的，一个语法错误就让 HIR 置空，所有功能失效。
  - 无跨文件能力。
  - rename 无作用域，且漏改函数调用和赋值目标，可能改坏用户代码。
  - 补全不读取光标位置。
- **fmt**
  - `Enum::Variant` 被格式化成 `Enum ::Variant`；范围格式化抹平嵌套缩进。

---

## 五、零依赖政策与工程债务

- **零依赖的代价**
  - 约 3.6 万行手写 FFI、JIT、GPU 和 TLS 代码。
  - 311 个 `unsafe {}` 块，656 处裸指针。
  - 已出现真实 ABI 回归：aarch64 的 `epoll_event` 布局错误曾导致静默失效。
- **标准库**
  - 0 个 trait、0 个 enum，198 处 `any`。
  - 有 4 套并存的错误处理范式，缺 crypto、regex、压缩和时间等基础库。
  - GGUF 反量化、BPE 和 BigInt 在解释 VM 里运行，性能差几个数量级。
  - HTTP 服务端 `workers` 列表无限增长。
- **工程**
  - 单 crate 约 15 万行，加 264 个集成测试二进制；本机 `target/` 为 71.5GB。
  - 13 个文件超过 2000 行。
- **文档漂移**
  - `std/manifest.json` 声称 HTTP 对 h2c 返回 505、tokenizer 支持 WordPiece，代码中没有。
  - 文档仍引用已删除的旧前端路径。
  - 版本号在 `Cargo.toml` 与 `lib.rs` 之间不一致。
  - 符合性门禁的"已逐条核对"是复制粘贴的盖章。
  - 仓库根目录有脏文件堆积和 7 个 AI 工具残留目录。

---

## 优先级建议

| 优先级 | 事项 |
|---|---|
| P0 | 类型结果接入 lowering；修 Union 子类型和 `IndexAssign`；补语法错误通道；修运行时模块缓存与环检测；修 `exec.parallel` 死锁；修 TLS 主机名校验与私钥落盘；给 JIT 缓存加结构校验 |
| P1 | 修续延与 `defer`/AD 磁带的交互（one-shot 或线性约束）；消除 `Vec<f64>` 总线并统一 AD；修 epoll；修 LSP 容错与 rename；统一词法器和 Span |
| P2 | 拆分巨石文件并改为 workspace；治理文档与脏文件；补标准库基础能力 |
