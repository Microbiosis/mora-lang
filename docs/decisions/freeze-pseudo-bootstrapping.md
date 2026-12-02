# Decision Log: 冻结「为去 Rust 化而重写底层库」的伪自举动作

**Date**: 2026-12-01
**Version**: v0.113.0
**Status**: Accepted
**Decision ID**: ADR-freeze-pseudo-bootstrapping
**Related**: AGENTS.md §0 / §6 / §7、docs/std-library-spec.md、docs/standard-library-tiers.md、std/manifest.json、tests/std_library_conformance.rs、tests/std_library_tiers.rs

## 1. 背景与根因

在 Mora 核心原语、值内存布局、编译期卫生宏与原生机器码后端尚未定型阶段，历史迭代中出现了将「把宿主原语改写为 `.mora` 脚本」等同于「语言自举（Bootstrapping）」的倾向，具体表现为：

1. **物理上不成立的自举目标**：`docs/standard-library-tiers.md` §4 曾提出「三类库全部用 Mora 实现，Rust 侧只保留引导用的第一版编译器，之后删掉」。按 AGENTS.md §7「按做什么分类」判定：当前 Mora 一般程序唯一经由 Rust 堆帧状态机 `VmEngine`、`TaskScheduler`、`AsyncIoReactor`、`TensorStorage` 与 GPU 驱动后端解释/调度执行，不存在脱离 Rust 运行时内核的独立机器码 AOT 后端。在此前提下将宿主底层能力迁入 `.mora`，并非编译器自举，而是把原生机器码降级为解释器字节码循环。
2. **清单例外倒逼底层重写**：`std/manifest.json` 曾为 `exec`（登记 E4.1 例外，到期 `2026-12-31`）与 `json`（将内建 `json.*` 与 `std/json` 强塞进同一库条目形成 `json -> json` 自依赖，并登记 E5.1 例外，到期 `2026-12-31`）设定「自举后重写为纯 Mora / 纯 Mora 实现接管 Rust 侧 `json.*`」的限期指标。
3. **原语缺口下的连锁畸变**：在缺乏一等零拷贝 `bytes` 切片、无装箱定长 `struct` 布局、编译期卫生宏与运行期形状存在类型解包时，强推底层库「纯 Mora 化」导致了薄封装重复建设、`: any` 动态逃逸泛滥与解释循环性能倒挂。

## 2. 决策（硬性冻结）

1. **全面冻结伪自举动作**：冻结一切「为去 Rust 化 / 提高纯 Mora 占比而重写宿主底层库」的计划、排期与清单例外；废止「删除 Rust 侧只留 stage0」及 L0–L5 标准库去 Rust 化重写路线。
2. **确立宿主原语层与纯 Mora 组合层的永久职责边界**：
   - **宿主原语层（Rust 侧，随编译器发版，长期保留）**：
     - OS 与网络/安全系统原语：`file`、`exec`、`AsyncIoReactor`（epoll/kqueue/WSAPoll）、原生 TLS（Schannel/OpenSSL）；
     - 数值、张量、计算图与硬件算子内核：`math`、`stats`、`linalg`、`random`、`Tensor`、`AutogradTape`、`TensorComputeDag`、CPU SIMD / W^X JIT / CUDA / Vulkan / Metal / `ProcessGroup`；
     - 字节密集型基础线格式编解码：`json`（`src/flow/json.rs` 有界 RFC 8259 字节级解析与序列化）。
   - **纯 Mora 标准库层（`std/**.mora`）**：只在利用 Mora 类型系统、编译期 `@tag` 结构体反射、代数效应、`spawn`/`select`/`channel` 并发编排或张量算子组合能提供真实高层语义价值的边界上构建（例如：`std/json` 基于 `Struct::tags()` 与 `json.*` 提供 `@tag(json=...)` 映射；`std/proc`、`std/os`、`std/io`、`std/testing` 在 `exec`/`file`/`random` 之上提供声明式领域封装；`std/net/http`、`std/mcp`、`std/nn/*` 提供协议状态机与模型层组合）。**严禁**为了消除 Rust 内建而用解释态 `.mora` 重新实现上述宿主原语。
3. **清零 `std/manifest.json` 的伪自举例外与自依赖**：
   - 按实际职责（AGENTS.md §7）将字节级 RFC 8259 宿主原语登记为 `json`（`builtin/json`，`modules: ["json"]`，`deps: {}`），将编译期 `@tag(json=...)` 模式投影模块登记为 `std_json`（`std/json`，`modules: ["std/json"]`，`deps: { "json": ">=0.1 <0.2" }`），消除 `json -> json` 自依赖与 E5.1 例外；
   - 修正 `tests/std_library_conformance.rs` 中 `E4.1` 的判定逻辑使其忠实于规范原文（「内建库随编译器发版；基础库承诺跨平台行为一致」），承认 `exec` 等领域型宿主原语作为 `specialized` 内建库的正当性，撤销其 E4.1 例外；
   - 将 `S5.5` 的依据从「自举期间一律 experimental」更正为真实的工程判据：「v0.x 核心原语与类型边界收敛期（1.0 前）官方库一律 `stability: experimental`」。

## 3. 未来重启「编译器自举」的硬性准入条件

任何形式的编译器自举（仅限编译器前端/工具链自举，不含 OS/VM/GPU 运行时内核替换）在以下前置条件**全部落地并冻结**之前，一律不得启动：

- [x] 一等零拷贝字节序列原语（`bytes` / 字节切片）与 `O(1)` 字节偏移扫描原语（语言地基 #1 已落地）；
- [x] 名义 `struct` / `enum` 的定长槽位无装箱值表示（替代运行期 `HashMap<String, Value>` 字段表；语言地基 #2 已落地）；
- [ ] 编译期卫生宏展开（P6-5）定稿并与规范一致；
- [x] 受控的运行期配置到静态 `Tensor<DType, Shape, Device>` 存在类型解包机制（一等 `dtype`/`device` 泛型 + `DynTensor` + `unpack`，已消除 `std/nn` 标准库张量与通道 `: any` 逃逸；语言地基 #4 已落地）；
- [ ] 具备独立产出原生机器码的 AOT 编译后端（而非复制宿主解释器二进制拼接字节码尾部）。

## 4. 门禁与验证

- `tests/std_library_conformance.rs`：全量官方库自动条款违规 = 0、需评审未签署 = 0、符合性例外总数 = 0；
- `tests/std_library_tiers.rs`：断言 `std/manifest.json` 零自依赖、零符合性例外、零「重写为纯 Mora / 纯 Mora 实现接管 / stage0」伪自举指令。
