# mora-lang 架构与 Bug 检测报告 — 2026-11-14

> 约束遵守：本次检测**只读不改**，全程未修改任何项目代码（检测结束后 `git status` 干净）。
> 上期报告：`ARCHITECTURE_BUG_DETECTION_REPORT_2026-11-13.md`（HEAD `92bd616`）。

## 0. 执行摘要

| 项 | 结果 |
|---|---|
| HEAD | `92bd616`（与 2026-11-13 基线**完全一致**，工作树干净） |
| clippy `-D warnings` | ✅ 零警告 |
| fmt `--check` | ✅ 零违规 |
| 测试（`cargo test --all-targets`，不含 doctest） | **1,731 通过 / 1 失败** ⚠️（昨日口径 2,976 通过 / 0 失败，差异来自是否含 doctest 的统计口径，非代码回归——代码零变更） |
| 新发现 | 🔴×1 测试失败（环境敏感）；🔴×10、🟡×20+、🔵×12（新增领域深审） |
| 昨日已知问题 | Content-Length 无上限（确认，且从 2 处扩到 **3 处**）、json.parse 深嵌套（确认）；schedule 锁中毒「8 处漏改」**复核为误报**（9 处锁全部有恢复语义） |

本次增量价值：补审了昨日未覆盖的 **持久化/录制/文档 IO/压缩/审计/追踪** 与 **传输协议层（HTTP/MCP/LSP）**，新发现集中在「静默丢数据」「验证说谎」「无上限资源」三族。

---

## 1. 质量门禁复跑结果

- `cargo clippy --all-targets --all-features -- -D warnings`：通过，零警告（13.8s）。
- `cargo fmt --all -- --check`：通过，exit 0。
- `cargo test --all-targets`：**1,731 passed / 1 failed**。

### 🔴 N1（新发现）`d334_chdir_inside_sandbox_still_works` 环境敏感失败

```
tests\file_sandbox_coverage.rs:309
assertion left == right failed: 实得 "nil | d:\Github\mora-lang\src"
                              期望 "nil | D:\Github\mora-lang\src"
```

**定性**：测试缺陷，不是产品代码回归（HEAD 与昨日零变更、昨日 0 失败）。
**根因**：Windows 路径**大小写不敏感**但测试做**精确字符串比较**；`chdir` 返回的 cwd 盘符大小写取决于进程启动时的工作目录写法（`d:\…` vs `D:\…`），随调用环境漂移。
**修复方向**（供参考，本次未改）：比较前对两侧做 `to_ascii_lowercase()` 或 `paths overlap` 式规范化；同类 `d:\…` 精确比较断言建议一并排查。
**测试健壮性教训**：这是典型的「测试依赖宿主环境」缺陷——CI 与本地、bash 与 PowerShell 启动的 cargo 可能给出不同盘符大小写，建议加一条「路径比较必须大小写规范化」的约定。

---

## 2. 昨日已知问题复核（静态 grep 证据）

| 昨日结论 | 今日复核 | 证据 |
|---|---|---|
| 🔴 `json.parse` 深嵌套栈溢出 | **仍在** | `src/flow/json.rs` 的 `parse_json_dict`/`parse_json_list` 递归解析，全文件无 depth 计数器（grep `depth` 零命中）；`src/parser_v3/mod.rs` 的深度统计仅用于诊断，不设限 |
| 🔴 HTTP/MCP Content-Length 无上限 | **仍在，且扩为 3 处** | `http_server.rs:417`、`mcp_server.rs:252`、`lsp/transport.rs:63` 全部 `vec![0u8; len]` 先分配后读满，无任何上限常量（三文件 grep `limit/max_body/413` 零命中） |
| 🟡 类型检查静默放行（未定义函数/方法、返回标注不约束函数体） | **沿用昨日实测结论**（HEAD 未变，运行时行为不变） | 2026-11-13 报告 §相应条目 |
| 🟡 锁中毒 schedule 8 处漏改 | **复核为误报/已修复** | `src/schedule/mod.rs` 全部 9 处 `.lock()` 均有恢复语义：`:89` 容错读（`map(..).unwrap_or(0)`），其余 8 处 `.expect("调度器 jobs/buckets 不变量已破损…")` 带 A 类显式失败信息，符合 `src/common/lock.rs` 约定 |

---

## 3. 新领域深审之一：持久化 / 录制 / 文档 IO / 压缩 / 审计

> 范围：`src/checkpoint/`、`src/record/`、`src/document/`、`src/compress/`、`src/audit/`、`src/heartbeat/`、`src/trace_collector.rs`。该领域防御性代码质量高于全仓平均（A/B 锁分类、全码点穷举判据、数值守卫收口都是范本），但存在清晰的「半程修复」分界线。

### 🔴 严重（崩溃 / 数据损坏 / 安全功能失效）

- **F1 `record report`/`record timeline` 中文错误文本 panic**：`record/analysis.rs:258,281` `&e[..e.len().min(30)]` 按字节切片，多字节字符落在边界即 panic（exit 101）。同型 bug D179 已修三处，这是漏网的第四、五处。错误串含用户 URL（`ai_chat.rs:263`），中文 IDN/query 常见。错误分支零测试覆盖（`tests/record_timeline_and_export.rs` 全部 `"error":null`）。
- **F2 `compress(..., "summary")` 错误分支 panic**：`compress/text.rs:207` `&text[..200.min(text.len())]` 字节切片——LLM 网关返回中文错误页即 panic。**错误处理自身崩溃**。附带：`read_to_string()` 无大小上限。
- **F3 JSON 压缩输出被截断成非法 JSON 且静默**：`compress/json.rs:284-286` 的 `items.len() <= 5` 直通条件使 `mod.rs:646-668` 的 12 轮收缩循环对 ≤5 项数组完全无效，最终 `mod.rs:159` `finish_within_budget` 按字节硬切 JSON → 返回括号不闭合、字符串被切断的「损坏值」，且 `Ok`。`compress_top` json 分支（`mod.rs:483`）同病。
- **F4 录制写盘非原子 + gz 分支先截断后压缩**：`record/mod.rs:394-408`。无 tmp+rename；gz 分支 `File::create` 在压缩前就截断旧文件；写盘中途崩溃 = 整档丢失，残档被 `load_jsonl` 静默当畸形行跳过，audit 在残缺数据上照常报 "No secrets found"。且 `record()` 只 push 内存、进程退出才 `save()`，被 kill 即整场录制丢失——「飞行记录仪」名不副实。
- **F5 审计日志生产路径恒为 NullSink**：`runtime/persist.rs:14` 默认 `NullSink`，全仓无生产 `set_audit_sink()` 调用、无 CLI `--audit` 开关。`sandbox.audit_emit` 恒返回 `true`——**磁盘上不会产生任何一行审计记录**，接口却报成功。
- **F6 `audit_verify()` 断链返回字符串而非错误**：`sandbox.rs:226-229` `Err(e) => Ok(Value::String(...))`，而 `flow.rs:44` 非空字符串为 truthy ⇒ **hash 链被篡改时 `if sandbox.audit_verify() {…}` 仍走进「通过」分支**。

### 🟡 健壮性 / 静默错误

- **F7** `audit/mod.rs:362-374`：`verify_chain` 没先 `writer.flush()` 就 `sync_all`（打在 `BufWriter::get_ref()` 裸 File 上）→ 最近 ≤8KB 事件不在校验范围，「验证通过」覆盖的其实是更短前缀。测试全部先手动 flush，故测不出。
- **F8** 文档 IO 无大小上限（`document/mod.rs:56,98,112,126` 直接 `fs::read`）；docx/pptx `bytes.clone()` 峰值 2×；三个 backend 永久持有整份原始字节；zip 容器解压无上限；image 未设 `image::Limits`。
- **F9** record JSONL 字段级静默降级（`serialization.rs:361-450`）：`id/tokens/payload` 解析失败一律 `unwrap_or(0)`/`Nil`，不进 `skipped_lines` —— id 全 0、成本统计失真、状态值被悄悄抹掉，零诊断。
- **F10** `record list` 吞掉整个文件的加载错误（`analysis.rs:102-111`），不可读文件报 `EVENTS 0`。
- **F11** 快照基线编解码不对称（`snapshot.rs:209-222` 写用 `esc()`、`:256-262` 读不反转义）→ 含 `"` `\` 换行的 key 被截断/改写 → 假 `EventChanged` 或假 `passed`。
- **F12** XY-Cut++ 混合 bbox 输入静默丢块（`reading_order/mod.rs:251-265`）：indices 只收有 bbox 的块，输出短于输入。
- **F13** cross-layout 检测恒为 false（`xy_cut.rs:62-69` `bbox.w ≤ 2.0*max_width` 恒真）⇒ 宣传的跨栏元素处理**从未执行过**。
- **F14** `project_to_axis` 直方图按坐标值分配（`xy_cut.rs:159-178`）：`{x:0,y:0,w:1e9,h:1}` → 4GB 分配；`inf` 溢出 debug panic/release 回绕；递归无深度上限。
- **F15** 递归切分 `as usize` 截断小数坐标（`xy_cut.rs:172-173,306-320`），宽 <1 的归一化 bbox 块被静默丢弃（D243 只修了负坐标）。
- **F16** 压缩结果不可复现（`strategies.rs:115-121`、`json.rs:232-239`）：HashMap 迭代序进入选样决策与输出；同型问题已修两处（detect.rs:45、json.rs:499），此处漏网。
- **F17** HTML 解析 `Err(_) => break` 当 EOF（`document/backend/html.rs:82,287`、`compress/html.rs:87`）→ 真实网页几乎必触发，**半篇文档静默丢失**且 `metadata().size` 仍报全量。
- **F18** checkpoint：MemorySaver 无淘汰且每步整份克隆（千步工作流 = 千份全量状态常驻）；`sqlite.rs:66` `timestamp_ms as i64` 有损转换破坏排序不变量。
- **F19** trace_collector：spans 无界增长（长驻进程内存泄漏）；`start_ms` 恒 0（OTEL 时间线全废）；`SpanHandle::drop` 空 RAII，未显式 end 的 span 永久丢失。
- **F20** 路径可信度：**`document.parse` 绕过沙箱**（`method_dispatch.rs:773-778` 无 `sandbox.check_path`，而 `file.*` 全部遵守——沙箱内任意文件读取，限 pdf/md/html/pptx/docx/png 后缀）；录制/快照名直接 `PathBuf::push`（`cli/mod.rs:125-129`），绝对路径整体替换 + `..` 不过滤；`heartbeat` 同为无 check_path 的任意读（模块自述「拆雷」，`ai.heartbeat` 已接线）。

### 🔵 架构改进点

- **A1** `document/reading_order`（1333 行）无任何语言入口，且所有文本 backend 产出 bbox 全为 0 —— 即便接线也拿不到几何数据。
- **A2** 三条 JSON 压缩入口 + 三份 target 推导，预算语义各自为政（F3 是直接后果）。
- **A3** 三份手写「简化 JSON 解析器」持续产生同类缺陷（D89/D178/D207/D239 修复史为证），应收口一个 `flow::json_get_str_field` 共用。
- **A4** checkpoint 持久化生产不可达：`set_checkpoint_saver` 生产调用点 0，`SqliteSaver::new` 零外部调用，无 CLI/builtin 入口。
- **A5** compress 层内做网络 I/O（`text.rs:176-225` 硬编码 `gpt-4o-mini`、30s 超时、失败静默退化 mock）。
- **A6** 两份 HTML→文本实现切块规则不同（D232 只修了 backend 侧）。
- **A7** record 与 audit 两条「取证」管线互不相干且都缺持久化保证，建议抽共用 `DurableLog`（tmp+rename、fsync、轮转）。
- **A8** 本领域无 god file（最大 677 生产行）、无循环依赖；依赖单向叶子化。

---

## 4. 新领域深审之二：传输协议层（HTTP / MCP / LSP）

> 范围：`src/http_server.rs`、`src/mcp_server.rs`、`src/lsp/**`、`src/cli/mcp.rs`、`src/event/`、`src/heartbeat/`。传输模块生产路径**无 unwrap/panic**，但资源边界完全缺失；provider 层判据密集（18 个 e2e），**传输层判据最薄（HTTP 0 单测、MCP framing 0 用例）**——本次 6 个 🔴 全部落在最薄段。

### 🔴 崩溃 / 可被触发挂死

- **R1** HTTP `Content-Length` 无上限（`http_server.rs:409-418`）：单条 `Content-Length: 1e12` 即分配失败 → **abort 整个 mora 进程**（非可捕获 panic），且零初始化同步发生在 async worker 上，30s timeout 打不断。无鉴权路径。
- **R2** MCP `read_message` 无上限（`mcp_server.rs:248-255`）：stdin 由宿主控制，畸形头即 abort；宿主只见连接断开，无诊断信息。
- **R3** LSP `read_message` 无上限（`lsp/transport.rs:52-66`）：编辑器语言服务全灭。
- **R4** 三处不可信入口共用无深度限制的递归 JSON parser（`lsp/json.rs:150-165,328-390`；文件头自认「深度限制宽松」）：`http_server.rs:278`、`mcp_server.rs:185`、`lsp/server.rs:66`。几十 KB `[[[[[…` 即 stack overflow → abort（不可捕获）。HTTP 侧 `Content-Length: 40960` 就够，**不需要**大 CL。
- **R5** 一次 `accept()` 失败即永久终止 HTTP 服务循环（`http_server.rs:104-113` `?` 直接上抛）：EMFILE/瞬时错误 → 服务消失、脚本继续跑。且每连接无上限 `tokio::spawn`（:108）恰是制造 EMFILE 的最短路径。
- **R6** handler 全局单写锁 + 不可取消超时（`http_server.rs:209-220,261`）：timeout 只停止等待，blocking 任务继续持锁运行 → 一个慢 handler 让后续请求**连环 504**、占满 blocking 池。「一个 AI 慢响应 → 整站不可用」。

### 🟡 健壮性（摘选）

- **Y1** HTTP 首行/header 行无长度与条数上限。
- **Y2** MCP `Content-Length: abc` → 静默当 EOF 以 `Ok(())` 退出，**错误原因被覆盖成 "stdin closed" 假信息**。
- **Y3** LSP 一帧畸形即 `exit(1)`（无重同步）；且 `tests/lsp_transport_and_json.rs:106-122` 把「报错」钉成了正确行为。
- **Y4** 同一畸形帧在三套协议三种结局（Err 退出 / Ok(None) 正常退出 / 当空 body 继续），而 `mcp_server.rs:6` 文档谎称「复用 LSP transport」实为独立副本。
- **Y5** MCP 带 id 的请求缺 method/坏 JSON → 一字节不回（违反 JSON-RPC -32700/-32600），客户端永久挂起。
- **Y6** MCP/LSP 请求无超时、不可取消（HTTP 至少有 60s）；LSP didChange 每次全量 compile+typeck，无 debounce。
- **Y7** LSP 收到 `shutdown` 立即退出不等 `exit`（违反 LSP 生命周期，退出码逻辑不可达）。
- **Y8/Y9** 诊断发布失败 `let _ =` 静默；didOpen 参数畸形整条消息静默丢弃、零日志。
- **Y10** HTTP 不识别 chunked（静默空 body + 200）；重复 Content-Length 取后者（请求走私面）；解析路径从不产生 400，协议错误与 404 不可区分。
- **Y11** 响应写出无超时（零窗口囤积 task）。
- **Y12** CORS 默认 `*` + 无预检：本机无鉴权服务可被任意网页 fetch 读响应；OPTIONS 落 404 且无 Allow-Methods/Headers，实际 CORS 对非简单请求不可用。
- **Y13** 路由模式匹配遍历 HashMap，重叠模式命中不确定（跨进程行为随机）。
- **Y14** `Content-Length: abc` 静默降级为 0，handler 收空 body 正常 200。

### 🔵 架构改进点

- **B1** 三套 framing + 两套 write_message 重复，应抽 `src/rpc/framing.rs` 参数化（max_frame_bytes / 缺 CL 策略 / UTF-8 策略）。
- **B2** 全仓无任何帧/头体积常量（grep `limit|max_body|413|too large` 零命中）。
- **B3/B4** `http_server.rs` 479 行 **0 单测**、关键函数私有不可测；`mcp_server.rs` 0 单测，framing 边界完全没测。
- **B6** EventBus 写路径可恢复、读路径吞中毒（`event/mod.rs:120,134,159`）——中毒后 `emit()` 静默不投递，与 `common/lock.rs` 分类约定冲突。
- **B8** HTTP handler 跑在解释器**克隆**上（`method_dispatch.rs:1084-1085`），全局状态写入只落副本；R6 那把全局锁的根因。
- **B9** `Router.listen` 正常路径永不返回，`Ok(Nil)` 死代码；`block_on_async` 永久占住 blocking 线程。
- **B10** heartbeat 任意路径读（与 F20 呼应），接线即口子。

---

## 5. 与 2026-11-13 基线的对照

**沿用仍成立**（HEAD 未变）：Interpreter facade 化后的 14 组双向依赖 / 17 个三元环 / `interpreter` 扇出 30；4 条降维链 + 2 套调度；Core 层与 JIT 生产不可达；类型检查静默放行两案（运行时实测）。

**口径变化**：昨日「测试 2,976 通过」含 doctest（`cargo test` 全量口径）；今日 `--all-targets` 口径为 1,731。两者不可直接比较，不代表测试减少。

**修正**：昨日「schedule 锁中毒 8 处漏改」经逐点复核为**误报**（9 处全部有恢复语义）。

**净变化**：新增 1 个环境敏感失败测试（N1）；新增约 40 条带证据的发现，其中 **`document.parse` 绕过沙箱（F20-1）** 与 **audit_verify 假通过（F6）** 是安全语义级别的问题，建议与昨日两个进程级崩溃入口并列为本仓最高优先级。

## 6. 建议修复优先级（Top 10）

| # | 条目 | 成本 | 说明 |
|---|---|---|---|
| 1 | R1/R2/R3/R4 四处无上限（统一 max_frame_bytes + 先判长度再分配） | 低-中 | 一并封掉 abort 与栈溢出全家 |
| 2 | F1/F2 两处字节切片 → 走 `truncate_display`/`floor_char_boundary` | 极低（各 1 行） | 消除两个 crash |
| 3 | F6 audit_verify 失败改返回 Err + F7 verify_chain 先 flush | 低 | 修复「验证说谎」 |
| 4 | F20-1 `document.parse` 补 `sandbox.check_path` | 低 | 关掉沙箱任意读 |
| 5 | N1 测试路径比较大小写规范化 | 极低 | 恢复测试绿灯 |
| 6 | F3 压缩 passthrough 条件改 `items.len() <= target` | 低 | 消除损坏输出 |
| 7 | F5 加 `set_audit_sink` + CLI `--audit`，NullSink 下 `audit_emit` 返回 Err | 中 | 安全功能从假变真 |
| 8 | F4 录制 tmp+rename + 定期落盘 | 中 | 飞行记录仪名副其实 |
| 9 | R5/R6 accept 容错 + handler 锁按会话隔离 | 中 | 消除整站级联故障 |
| 10 | F17/F12/F9/F10 静默降级改显式诊断 | 中 | 消除「静默丢数据」族 |

## 7. 结论

仓库「已踩过坑并写了长注释」的地方修得非常好（A/B 锁分类、数值守卫收口、全码点穷举判据都是范本），但**凡是没人写过判据的地方就还留着同型缺陷**：D179 漏了 F1/F2、D227 只收口一半（F3）、D243 只修负坐标（F15）、D241 只修两个 HashMap（F16）、传输层从无判据（R1-R6 全落此处）。当前最高风险面不是业务逻辑，而是 **资源边界缺失（4 处无上限 → 进程级 abort/栈溢出）** 与 **安全功能的「假成功」语义（F5/F6/F20-1）**。补齐这些「半程修复」的性价比远高于新增功能。
