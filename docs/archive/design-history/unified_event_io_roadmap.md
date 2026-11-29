# Mora 统一事件底座与底层通用传输栈路线计划（Phase P7 / `v0.114.0` 规划）

> **目标**：在不向编译器核心写死一行应用层协议代码、且严格保持 **零外部 Cargo 依赖（`Cargo.lock == 1`）** 与 **单一执行管线** 的前提下，将 Mora 的异步 I/O 与传输底座从当前的“TCP/TLS + 1ms 轮询”演进为**OS 原生事件驱动的统一 I/O 底座 + 分层正交传输原语 + 零拷贝字节视图**，使开发者能纯用 Mora 构建从 L2/L3/L4（UDP/QUIC/VPN）到 L7（HTTP/MCP/RPC/流式网关）乃至 AI 集群超低延迟 SHM/RDMA 传输的各类协议栈。

---

## 1. 现状实测瓶颈（代码库依据）

审查 [src/runtime/reactor.rs](file:///d:/Github/mora-lang/src/runtime/reactor.rs#L40-L170)、[src/runtime/scheduler.rs](file:///d:/Github/mora-lang/src/runtime/scheduler.rs#L54-L95) 与 [src/runtime/distributed.rs](file:///d:/Github/mora-lang/src/runtime/distributed.rs#L1-L25)，当前实现存在 3 类根本限制（第 1 类含 8 个实测位置）：

1. **1ms 定时器轮询唤醒（全仓实测 8 处；**E-1 已全部消除**）**：`sleep(Duration::from_millis(1))` 出现在 [reactor.rs](file:///d:/Github/mora-lang/src/runtime/reactor.rs) 的 8 个位置——`AsyncTcpListener::accept`（`:53`、`:58`）、`AsyncTcpStream::write_all`（`:146`、`:151`）、`AsyncTcpStream::read`（`:172`、`:177`）、`MoraTcpStream::read_some`（`:377`，`close_notify` 等待）与 `MoraTcpStream::write_bytes`（`:496`，同上）；均以 `race2(cancelled, sleep(1ms))` 或裸 `sleep(1ms)` 退避 `WouldBlock`，`mora-timer` 线程是唯一唤醒源——导致：
   - 本机 loopback 与局域网单跳尾延迟高达 ~1 ms（拖慢 HTTP/MCP 与 `ProcessGroup` TCP Ring AllReduce）；
   - 每个空闲等待连接每秒触发 `mora-timer` 线程唤醒 1,000 次，高并发连接下 CPU 空转开销随连接数线性上升。
2. **传输原语仅覆盖 L4 流式 TCP 与 TLS**：缺少数据报（`UdpSocket`）、本机零协议栈 IPC（UDS / Named Pipe）、AI 集群零拷贝直连（SHM Ring / RDMA Verbs）及底层原始帧（Raw Socket / TUN）。
3. **缺少一等零拷贝字节视图与网络能力沙箱**：底层二进制协议解析目前依赖 `Tensor<u8, [N]>` 或 `string`，尚未提供与 P6-1 FBIP 原位复用及 P6-3 `omega` 静态报文边界直连的 `ByteBuf`/`ByteSlice`，也尚未建立与 `FsPolicy` 对称的 `NetPolicy` 权限边界。

---

## 2. 总体分层架构与核心约束

### 不可违背的 5 条硬约束（`AGENTS.md` §0–§7）

1. **零外部依赖（`Cargo.lock == 1`）**：全部 OS 事件驱动与传输接口直接通过纯 Rust FFI 调用**公开、文档化的 OS ABI**（Linux `libc`/syscall、macOS `libSystem`、Windows `ws2_32.dll`/`kernel32.dll`，以及动态 `dlopen` 加载 `libibverbs`），**严禁依赖未文档化内核私有接口**（如 Windows 未公开的 `\Device\Afd` 私有 IOCTL）。
2. **与 M:N 纤程调度器无缝正交**：一切等待均通过 `std::task::Waker` 挂起 `CapturedFrames` 纤程，绝不阻塞 `TaskScheduler` 工作线程；与 `TaskContext` 分层协作取消、`select` 公平多路复用原生打通。
3. **零兼容双轨（§0.4 & §6）**：E-1 落地后彻底删除 [reactor.rs](file:///d:/Github/mora-lang/src/runtime/reactor.rs) 全部 `sleep(1ms)` 轮询路径，绝不保留新旧两套 Reactor 开关。
4. **能力最小化与效果行静态隔离**：普通网络（`! net`）、原始套接字/虚拟网卡（`! net_raw`）、集群直连（`! rdma`）分属不同 `EffectRow` 效果标签，并受 `NetPolicy` 运行时白名单门禁约束（对标 `FsPolicy`/`CheckedPath`）。
5. **编译器核心零协议耦合**：HTTP/1.1/2/3、QUIC、DNS、WebSocket、gRPC、MCP、WireGuard 等协议全部位于纯 Mora 标准库或用户代码层，绝不进入编译器语法或 VM 指令集。

```mermaid
flowchart TB
    subgraph MORA_PROTO["纯 Mora 协议与服务生态（编译器核心零耦合）"]
        L7["L7 应用层: std/net/http · std/mcp · WebSocket · gRPC · 自定义 RPC"]
        L4U["L4/用户态传输: 纯 Mora QUIC / HTTP3 · DNS · RTP · 可靠 UDP"]
        AI_COLL["AI 集群通信: ProcessGroup Ring / Tree / KV-Cache 直传"]
        L3U["L3/L2 (可选特权): 隧道 / VPN / 自定义包协议"]
    end

    subgraph LANG_PRIMS["语言与类型系统配套原语"]
        BYTES["ByteBuf / ByteSlice\n(零拷贝切片 + P6-1 FBIP 原位复用 + 端序编解码)"]
        OMEGA_NET["P6-3 omega 静态报文头长度边界证明 + 固定宽整数/位运算/@tag"]
        POLICY["NetPolicy 沙箱白名单 + EffectRow (! net / ! net_raw / ! rdma)"]
    end

    subgraph TRANSPORTS["正交传输原语 (共享同一 IoRegistration)"]
        TCP_TLS["TCP / TLS 1.2/1.3 (已有，切换至原生事件)"]
        UDP_IPC["UDP (send_to/recv_from/ECN/组播) + UDS / Named Pipe"]
        RDMA_SHM["SHM 无锁 Ring + 动态加载 RDMA Verbs (GPUDirect VRAM MR)"]
        RAW_TUN["RawSocket (SOCK_RAW/AF_PACKET) + TUN/TAP"]
    end

    subgraph EVENT_BASE["统一事件底座 (src/runtime/io_driver/, 零外部依赖)"]
        REG["IoRegistration / Readiness { readable, writable } + Waker + TaskContext 取消"]
        DRV_R["E-1 就绪型原生 Poller:\nLinux epoll (EPOLLET + eventfd)\nmacOS kqueue (EV_CLEAR + EVFILT_USER)\nWindows WSAPoll (Win10 2004+ 公开 API + loopback Waker)"]
        DRV_C["E-2 最小完成路径 (Windows Named Pipe)\nE-4 完成型高吞吐引擎:\nLinux io_uring (注册缓冲池)\nWindows IOCP (Overlapped Socket/Pipe/File)"]
    end

    MORA_PROTO --> LANG_PRIMS
    LANG_PRIMS --> TRANSPORTS
    TRANSPORTS --> REG
    REG --> DRV_R
    REG -.->|"E-4 演进升级"| DRV_C
```

---

## 3. 分阶段实施路线（E-1 → E-5）

### Phase E-1：统一 OS 原生事件底座（消灭 `1ms` 轮询，零语法变更）✅ 已落地

- **目标**：以统一 `SysPoller` + `IoRegistration` 替换 [reactor.rs](file:///d:/Github/mora-lang/src/runtime/reactor.rs) 全部 `sleep(1ms)` 退避，让现有 TCP / TLS / HTTP / MCP / `ProcessGroup` 延迟直降 ~50×，空闲连接 CPU 归零。
- **核心原语（`src/runtime/io_driver/`）**：
  - `RawIoHandle`（Unix `RawFd` / Windows `RawSocket`）与 `Interest { READABLE, WRITABLE }`；
  - `SysPoller` 三端零依赖实现：
    - **Linux**：`epoll_create1(EPOLL_CLOEXEC)` + `epoll_ctl`（`EPOLLET | EPOLLRDHUP`）+ `eventfd(EFD_NONBLOCK | EFD_CLOEXEC)` 即时跨线程唤醒；
    - **macOS**：`kqueue()` + `kevent`（`EV_CLEAR | EV_ADD`）+ `EVFILT_USER` 即时唤醒；
    - **Windows**：公开 Winsock2 `WSAPoll`（Microsoft Learn 明确记录 Windows 10 2004+ 已修复非阻塞 `connect()` 失败上报 `POLLHUP | POLLERR | POLLWRNORM`，无 64 句柄上限、无未公开 NT AFD 依赖）+ 本机 loopback UDP `Waker` 瞬时打断；
  - 独立后台线程 `mora-io-reactor`（生命周期绑定 `EngineShared`，随进程安全回收），`IoRegistration` 持有原子就绪位图 + 读/写双 `Waker` 槽位，`Drop` 时自动 `deregister` 杜绝 fd 泄漏；
  - `AsyncTcpListener`、`AsyncTcpStream`、`AsyncTlsStream`、`ProcessGroup` TCP Ring 全面接入 `registration.readable(ctx).await` / `writable(ctx).await`，**彻底删除上述全部 8 处 `1ms` sleep 退避（含 `read_some` / `write_bytes` 的 `close_notify` 等待路径）**。
- **验收标准**：
  - loopback ping-pong 延迟中位数从 ~1 ms 降至 **< 100 µs**；
  - 1,000 个空闲并发 TCP 连接下后台唤醒次数为 **0**；
  - `TaskContext` 取消与 `timeout` 在等待就绪期立即唤醒返回（不等待超时）；
  - 静态门禁：[reactor.rs](file:///d:/Github/mora-lang/src/runtime/reactor.rs) 中 `Duration::from_millis(1)` 出现次数为 **0**（全仓 grep 断言，防止回归）；
  - Windows / Linux / macOS 三端 CI 全绿，`w2_tcp_networking`、`w4_std_http_and_mcp`、`p5_distributed_v2` 零回归。

### Phase E-2：一等零拷贝 `ByteBuf`/`ByteSlice` + `UdpSocket` + 本机 IPC（UDS / Named Pipe）+ `NetPolicy`

- **目标**：解锁纯 Mora 编写 QUIC/HTTP3、DNS、RTP、自定义二进制 RPC 与同机零协议栈高速 IPC 的全部必备原语。
- **底层原语**：
  1. **一等 `ByteBuf` / `ByteSlice`**（`src/value/bytes.rs` + HM + `ControlProgram`）：
     - 共享 `Arc<AlignedByteBuffer>` + `(offset, len)` 零拷贝切片视图；
     - 接入 **P6-1 Perceus FBIP**：唯一持有（`Arc::strong_count == 1`）时 `push_bytes` / `write_u16_be` / `write_u32_be` / `write_u64_le` 直接原位复用缓冲；
     - 接入 **P6-3 `omega`**：对静态定长切片（如 `hdr = pkt[0..20]`）支持编译期长度与边界证明；
     - `tcp_stream` / `tls_stream` / `udp_socket` 直接收发 `ByteSlice`/`ByteBuf`（消除 `string` UTF-8 往返与多余分配）。
  2. **`udp_bind` / `UdpSocket`**（直接注册至 E-1 `IoRegistration`）：`send_to` / `recv_from` / `connect` / `set_broadcast` / `join_multicast_v4` / `SO_REUSEPORT` / TTL 与 ECN 标记支持。
  3. **本机 IPC（Unix Domain Socket / Windows Named Pipe）**：`ipc_listen(path)` / `ipc_connect(path)`，供同机多进程推理 Worker 与本地 MCP 服务以微秒级延迟通信。
     - **Unix**：`AF_UNIX` 套接字，直接注册至 E-1 `IoRegistration`（就绪型）。
     - **Windows**：`WSAPoll` 只接受套接字句柄、无法监视命名管道，故 E-2 必须为 Windows 引入**最小重叠完成路径**（`CreateNamedPipe` + `Overlapped` + 单一 `IoCompletionPort` / `GetQueuedCompletionStatus`），挂在同一 `IoDriver` 抽象下；E-4 再扩展为 `GetQueuedCompletionStatusEx` 并覆盖套接字与文件 I/O。该路径是同一 `IoDriver` 的完成型后端首版，不是第二套业务实现（不违反 E-1 硬约束 3）。
  4. **`NetPolicy` 能力沙箱 + `! net` 效果行**：对称于 `FsPolicy`，支持 `Unrestricted` / `LoopbackOnly` / `AllowList(cidr, ports)` / `Denied`，并纳入 HM 静态效果检查。
- **验收标准**：纯 Mora 编写的 **DNS 报文编解码+查询** 与 **带 ACK/重传的极简可靠 UDP 帧协议** 测试在三平台通过；`ByteBuf` FBIP 复用计数断言达标；`NetPolicy` 越权拦截单测全通过。

### Phase E-3：AI 集群超低延迟直连（SHM 无锁 Ring + 零依赖动态加载 RDMA Verbs）

- **目标**：直接服务 Mora 的 **AI-native 大模型分布式推理/训练** 核心定位，消除大规模 TP/PP/EP 与分离式推理 KV-Cache 迁移中的内核 TCP 拷贝瓶颈。
- **底层原语**：
  1. **跨进程共享内存无锁 Ring（`src/runtime/shm_ring.rs`）**：Linux `shm_open`+`mmap` / Windows `CreateFileMapping`，64 字节缓存行对齐 SPSC/MPSC 环形队列 + E-1 事件通知，直接承接同机多卡进程间张量与 KV 页传递。
  2. **零依赖动态加载 RDMA Verbs（`src/runtime/rdma.rs`）**：复刻 `cuda.rs`/`vulkan.rs`/`tls` 的 `dlopen("libibverbs.so.1")` 零编译依赖模式，将 64B 对齐 `Tensor` 宿主缓冲或 `DeviceVramBuffer`（支持 GPUDirect RDMA 时）注册为 Memory Region，向 `ProcessGroup` 提供 RDMA `send`/`recv`/`rdma_write` 后端（无 RDMA 硬件时透明回退 E-1 原生事件 TCP Ring）。
  3. **静态安全**：纳入独立效果标签 `! rdma` 与 `NetPolicy::allow_rdma`。
- **验收标准**：同机跨进程 SHM Ring 吞吐/延迟压测显著优于 loopback TCP；无 RDMA 硬件环境下动态探测优雅降级且 CI 模拟路径全覆盖。

### Phase E-4：高吞吐零拷贝完成式引擎（Linux `io_uring` + Windows 原生 `IOCP`）

- **目标**：突破万级并发与大权重文件（`safetensors`/`gguf`）异步直读的性能天花板。
- **架构演进**：
  - 在 `src/runtime/io_driver/` 内以统一 `IoDriver` 抽象将 Linux 后端升级支持 `io_uring`（`io_uring_setup` / `io_uring_enter` + 固定注册缓冲区 `IORING_REGISTER_BUFFERS`），Windows 后端由 E-2 的最小完成路径升级为 `IOCP` 全量覆盖（`GetQueuedCompletionStatusEx` + Overlapped `WSARecv` / `WSASend` / `AcceptEx` / `ConnectEx` + 套接字与异步文件 I/O；命名管道的完成路径已在 E-2 引入，此处扩展句柄类型与批量收割）；
  - 保留对老旧内核或容器 seccomp 禁用 `io_uring` 时的自动降级至 E-1 `epoll` 探测（单次启动探测，非双轨业务代码）。
- **验收标准**：10,000 并发长连接压测内存与 CPU 线性可控；大文件异步读取与高并发 HTTP/MCP 吞吐基准达标。

### Phase E-5：L3 / L2 原始协议原语（`RawSocket` + `TUN/TAP`，按需特权能力）

- **目标**：补全“底层任意协议”的最后一块拼图（用户态协议栈、ICMP/ARP 诊断、WireGuard/VPN 隧道、L3 代理）。
- **底层原语**：
  - `raw_socket(domain, proto)`（`SOCK_RAW` / Linux `AF_PACKET`）与 `tun_open(name)`（Linux `/dev/net/tun`、macOS `utun`、Windows Wintun 动态加载），统一挂载到 E-1/E-4 `IoDriver`；
  - 强制双门禁：`EffectRow` 独立效果 `! net_raw` + `NetPolicy::allow_raw_net`（默认关闭，须宿主显式授权）。
- **验收标准**：在非特权 CI 环境下严格验证权限/策略拒绝路径与纯 Mora IPv4/UDP 帧解析/封装自环测试（通过内存虚拟网卡模拟测试端到端协议栈正确性）。

---

## 4. 与当前 P6 主线的全局协同策略

```mermaid
flowchart LR
    P6T["P6 前半程 (v0.113.0 进行中)\nTree Stage A → C → B → P6-3C/D (where/fin<N>)\n→ P6-4 (trait out) → P6-5 (卫生宏 + einsum)"]
    E1["P7 / E-1: OS 原生事件底座\n(epoll / kqueue / WSAPoll，消灭 1ms 轮询)\n*零语法变更，可独立提前插入*"]
    E2["P7 / E-2: ByteBuf/ByteSlice + UDP + UDS/Pipe + NetPolicy\n(天然复用 P6-1 FBIP + P6-3 omega 报文边界 + P6-4 trait out)"]
    E3["P7 / E-3: SHM 无锁 Ring + 零依赖动态 RDMA"]
    E4["P7 / E-4: io_uring + Windows IOCP 完成引擎"]
    E5["P7 / E-5: RawSocket + TUN/TAP (! net_raw)"]

    P6T --> E1 --> E2 --> E3 --> E4 --> E5
```

### 关键策略考量（为何这样排期收益最大）

1. **为什么 E-2 放在 P6 之后收益翻倍**：
   - E-2 的 `ByteBuf` 原位写入直接依赖 **P6-1 FBIP**（已落地）；
   - 报文定长头/载荷切片的编译期零越界证明直接复用 **P6-3 `omega` + `where` + `fin<N>`**；
   - 异构二进制编解码接口（`Codec<out T>`）直接受益于 **P6-4 `trait out`**；
   - 声明式二进制报文宏（`@packet`）直接受益于 **P6-5 卫生宏**。
2. **为什么 E-1 可随时作为“独立性能插槽”提前落地**：
   - E-1 完全局限在 `src/runtime/io_driver/` + `src/runtime/reactor.rs` 内部，**零语法变更、零字节码变更、零 HM 变更**，一旦落地立即让所有现有 TCP / TLS / HTTP / MCP / `ProcessGroup` 测试与生产服务提速 1–2 个数量级。
3. **风险隔离与零兼容债务**：
   - E-1 到 E-5 每阶段自成完整闭环、独立可测、不依赖未文档化 OS 私有接口、严格保持 `Cargo.lock == 1`。

---

## 5. `AGENTS.md` §0.5 预检清单

- [x] **从底层原语出发？** 是（先建 `SysPoller` / `IoRegistration` 事件内核，再长出 UDP/IPC/SHM/RDMA/Raw 与 `ByteBuf`，绝不在应用层打协议补丁）。
- [x] **无兼容层？** 是（E-1 直接淘汰 `1ms` 轮询路径）。
- [x] **覆盖错误路径、并发、取消与权限边界？** 是（`TaskContext` 协作取消、`Drop` 自动注销防 fd 泄漏、`NetPolicy` + `! net` / `! net_raw` / `! rdma`）。
- [x] **严格符合 AI-native + 云原生定位且零外部依赖？** 是（`Cargo.lock == 1`；E-1/E-2/E-3 直接服务推理网关与大模型分布式训练）。

---

## 6. 下一步执行顺序（已定）

目前两条清晰路线图均已落盘：
- 编译器树架构路线：[tree_architecture_design_plan.md](file:///C:/Users/Weish/.gemini/antigravity/brain/52202aea-ea22-4475-89ca-c9a05b02f182/tree_architecture_design_plan.md)（**Stage A → C → B** → 接续 P6-3C/D/4/5）
- 统一事件底座与传输栈路线：本文档（E-1 → E-5）

**顺序已定**（`AGENTS.md` §0.4：地基优先、扩展成本最小化），不再作为待选项：

1. **Tree Stage A** —— 收口 P6-3B 遗留的指针键与静默降级，`MORABC02` 升 `v4`；范围独立，先行。
2. **P7 / E-1** —— 零前端耦合、零字节码变更，直接消除 `reactor.rs` 实测 8 处 `1ms` 轮询，兑现 README 已公开的「高性能网络服务」承诺。
3. **Tree Stage C → Stage B** —— CST 先建，HIR 从 CST 一次写成，避免 5,637 行 token→`MirWitness` 生成器被写两遍。
4. 之后接 P6-3C/D → P6-4 → P6-5 → E-2 … E-5。

本文档（E-1 → E-5）的分层与 5 条硬约束不变；唯一调整是 E-1 的插入位置改为 **Stage A 之后、Stage C 之前**。
