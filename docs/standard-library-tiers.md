# 标准库体系：三层分类与承诺模型

> **Status**: Normative（分层与承诺模型；标注为「现状快照」的段落仍为 Descriptive）
>
> **Last verified commit**: `31f4814`
>
> 清单落地为 `std/manifest.json`，CI 门禁为 `tests/std_library_tiers.rs`。本文档解释**为什么这样分**、**当前仓库的真实状态**、以及**规则在哪里执行**；规范条款以 [`std-library-spec.md`](std-library-spec.md) 为准。

---

## 1. 三层分类

标准库分三类，回答「谁属于哪一层、谁能依赖谁」：

| 层 | 定位 | 版本节奏 | 承诺上限 |
|---|---|---|---|
| **基础库**（base） | 不跟随外部版本、跨平台行为一致。判据：没有它，连程序都写不出来 | 随编译器发版 | 随发行版，跨平台一致 |
| **特化库**（specialized） | 本语言内实现，服务特定领域、带领域前提。可以大，允许改签名甚至删库 | 独立发版 | 独立版本号，默认实验 |
| **适配库**（adapted） | 必须跟随外部规范或二进制格式。这里没有自主权，只有「跟上没跟上」 | 跟规范版本走 | 能编译、能过测试、跟随上游版本，**不承诺 API 不变** |

### 1.1 三个问题，按固定顺序问，第一问命中就停

1. **能不能不跟任何外部版本？** 能，且删掉它程序就写不出来 → **基础库**。
2. 不能的话，**它是否跟随外部规范或二进制格式？** 是 → **适配库**。
   （TLS 跟 RFC 8446，X.509 跟 RFC 5280，GGUF 跟容器格式，CUDA 跟驱动 ABI。）
3. 都不是 → **特化库**。本语言内实现，带领域概念：张量、算子、编译前端。

顺序不能换。**JSON 就是例子**：直觉上人人要用、会被塞进基础库；但按第二问它跟
RFC 8259 走，落适配库。

### 1.2 依赖方向

- 适配库、特化库 **可以** 依赖基础库；
- **基础库不许从这两类里调任何东西。**

这条在编译器里能查、在 CI 里能卡，但放在管理器里更早拦住（见 §5）。

### 1.3 三分不等于承诺等级

`kind` 回答「该给什么承诺」，`stability` 回答「现在给了没有」。两者**正交**：

- 基础库里也会有实验模块，特化库里也会有已经稳定的接口；把两者合并，
  「基础」会被默认读成「不会变」。
- 基础库 / 特化库 / 适配库的 `kind` 决定**承诺上限与版本节奏**；
  `stability` 记录**当前实际状态**。

**v0.x 核心收敛期（1.0 前）一律 `experimental`，包括基础库。** 理由很实际：在核心原语与类型边界冻结前签名仍会演进，
一旦过早承诺稳定，每次架构收口都会产生兼容包袱。

### 1.4 库的写法必须规范化

库是**公共契约**，写法必须规范化：缩进、空白、换行一律以 `mora fmt` 的输出为准。
否则同一份库会在不同人手里长成不同样子，review 与 diff 都失去意义。

- **由 CI 卡**：`tests/std_library_format.rs` 逐个比对 `std/**.mora` 与
  [`format_document`](https://docs.rs/mora) 的输出，不一致即失败，并指出第一处差异的行号；
- **修法**：跑一次 `mora fmt std`；
- **范围**：只有 `std/` 是「库」。`tests/fixtures/`、`tests/conformance/` 是测试输入，
  `examples/` 是示例——其中部分夹具刻意写成边界样例（深度超限、类型错误等），
  不纳入格式门禁。

> 现状快照（Descriptive）：本次入库前，`std/` 15 个文件里有 **14 个**不符合规范（多为 4 空格缩进，
> 而规范是 2 空格）。已统一格式化：499 增 / 499 删，**纯空白改动**
> （`git diff -w` 为空）——Mora 的块结构由缩进决定，格式化器只改缩进量、不改结构。

### 1.5 库是库，普通程序是普通程序，不能一概而论

两类代码，**两套规则**：

| 维度 | 库（模块） | 普通程序（入口） |
|---|---|---|
| 顶层 | **只有声明 + 导出常量**（编译期常量） | 任意语句——它就是执行体 |
| import 时 | 必须**无副作用** | 无所谓 |
| 公开面 | `export` 声明的 + 导出常量 | — |
| 依赖 | 必须在清单登记；**官方库只依赖官方库** | 自由 |
| 模块化 | 一个库 = 一个或多个模块；模块归属唯一；跨库只走 `import`，不走路径 | — |
| 写法 | `mora fmt` 规范（§1.4） | `mora fmt` 规范（同一） |

库的三条要求：**规范化**（写法以 `mora fmt` 为准）、**模块化**（模块归属唯一、
跨库只走 `import`）、**声明化**（顶层只有声明与导出常量）。

#### 现状与差距（现状快照，Descriptive）

- 编译器**已强制**这条规则（`ADR-library-declaration-only`，2026-12-04）：被 `import` 的模块
  若顶层出现可执行语句、私有顶层 `let`、非编译期常量的 `export let` 或入口 `task main`，
  在**编译期**被拒，模块体不执行。判据单一事实源在 `src/typeck/modules/library_rules.rs`，三条
  import 路径（类型检查的 import 符号收集、`pipeline::compile_imports` 递归预编译、运行期
  `SourceCompileMode::Import` 注入闭包）共用。
- 官方 `std/` 库全部合规，强制对官方库零影响；受影响的是**被 import 的测试夹具**：
  `tests/fixtures/mod_export.mora` 与 `tests/fixtures/mod_a.mora` 的私有顶层 `let` 已改为
  私有声明，`tests/w2_5_closure_and_safety.rs` 运行时构造的 `bad_mod.mora` 已改为导出的
  编译期常量 + 类型注解不匹配（保留「导入模块里的类型错误必须被拒」）。
- `examples/`、`tests/conformance/`、`tests/fixtures/` 里的顶层语句与根目录旧脚本都是
  **普通程序或测试输入**（不是被 import 的模块），不受本规则约束。

#### 执行点

- **CI（已落地）**
  - `tests/std_library_conformance.rs` —— **逐库逐条符合性表**（规范 `mora-stdlib-spec/1`）；
  - `tests/std_library_format.rs` —— §1.4 写法规范化；
  - `tests/std_library_module_rules.rs` —— 顶层声明化（库顶层只允许声明 / 导出常量）；
  - `tests/std_library_tiers.rs` —— 分层、字段校验政策、依赖方向、**官方库只依赖官方库**。
- **编译器（已落地，2026-12-04）**：被 `import` 的模块若违反 S3.1 / S3.2 / S3.3 / S3.4 / S2.2
  → 编译期报错，模块体不执行。判据单一事实源 `src/typeck/modules/library_rules.rs`；契约测试
  `tests/library_module_rules.rs`；夹具迁移见上面的现状快照。

---

## 2. 清单：唯一事实源

> 清单是**按规范实现**的：条款见 [`docs/std-library-spec.md`](std-library-spec.md)，
> 符合性由 `tests/std_library_conformance.rs` 逐库逐条判定并出符合性表。

`std/manifest.json`（`schema: mora-stdlib-tiers/1`）。每个库一条记录：

```json
{
  "id": "gguf",
  "kind": "adapted",
  "stability": "experimental",
  "since": "0.112.0",
  "modules": ["std/nn/gguf"],
  "follows": "GGUF 容器格式（ggml-org）",
  "supports": ["GGUF v2", "GGUF v3"],
  "rejects": ["GGUF v1", "未知版本号"],
  "degrade": "版本号既非 2 也非 3 时直接报错「unsupported GGUF version」；对齐参数 general.alignment 缺省 32B。",
  "why": "跟随 GGUF 二进制容器格式。"
}
```

字段职责与**校验严重度**：

| 字段 | 类别 | 非法情形 | 处置 |
|---|---|---|---|
| `namespace` | 决策 | 与另一库冲突 | **拒绝** |
| `interface` | 决策 | 接口版本无法解析 | **拒绝** |
| `deps` | 决策 | 依赖范围语法错 / 目标不存在 / 解析不到已发布版本 | **拒绝** |
| `bridge` | 决策 | 桥接描述为空 | **拒绝** |
| `stability` | 决策 | 取值越界 | **拒绝** |
| `follows`/`supports`/`rejects`/`degrade` | 决策 | 适配库版本矩阵缺失 | **拒绝** |
| `publish` | 决策 | 索引发布时字段缺失或处于降级 | **拒绝** |
| `kind` | **提示** | 提示值越界 | 警告后继续，记 degraded |
| `platform` | **提示** | 目标平台写错 | 警告后继续，记 degraded，**按全平台回落** |
| `license` | **提示** | 不是 SPDX 标识 | 警告后继续，记 degraded |
| `id` / `since` / `modules` / `why` | 元信息 | — | 登记完整性另行校验 |
| `conformance` | 元信息 | — | 规范版本、需评审条款的签署记录、对「必须」条款的例外登记 |

### 2.1 界线只有一条

**管理器要靠它做决定的字段，拒；只用来显示的，警告。**

- **拒绝**（值非法但影响解析与调用）：命名空间冲突、接口版本无法解析、
  依赖范围语法错、桥接描述为空——一律拒绝，不进构建。
- **警告**（值非法但只影响提示）：kind 提示值越界、目标平台写错、许可证不是 SPDX——
  警告后继续，**并在构建日志与 lockfile 里记 degraded**。

### 2.1b 官方侧的缺省：全平台

**我们是官方，默认全平台。** 因此：

- 官方库的 `platform` 缺省是 `all`——官方库默认在全部受支持平台上可用；
- **只有适配库的 `platform` 才可能收窄**：
  - **基础库**与**特化库**都承诺跨平台行为一致（无论底层是随编译器发版的跨平台宿主内建如 `math` / `file` / `exec`，还是纯 Mora 模块如 `std/os` / `std/proc` / `std/nn/*`），必须全平台。收窄即与其定位矛盾 → 决策字段 → **拒绝**
    （`X 库承诺全平台一致，platform 不得收窄；只有适配库可以收窄`）；
  - **适配库**跟随外部规范 / 二进制格式 / **驱动 ABI**，外部侧本身可能带平台差异
    （如 CUDA 跟驱动 ABI），因此**允许收窄**，但必须在清单里显式写出并说明理由；
- 平台串写错（如 `windws`）是提示字段问题 → 警告后继续，**按全平台回落**。

这条与 §2.3 是同一个道理的两面：官方侧的清单是**权威**的（kind 可信、平台默认全平台），
社区侧的清单只是自述（kind 只作提示）。

### 2.2 发布到索引：全字段严格，缺一不可

发布到索引的库必须字段齐全且未降级；**降级只对本地安装开放**。
即：一个库可以带着 degraded 状态被本地装上，但不得进入索引。

### 2.3 kind 只是提示的代价（要认）

`kind` 是**提示**字段——社区库可以把自己声明成 adapter 却被另一个 base 依赖，
**管理器不报错**。这是「kind 只是提示」必须付出的代价：社区侧的自述没有强制力。

因此反向依赖（基础库依赖特化/适配库）的校验强度按**两侧是否都在官方集合内**分：

| 导入方 | 被导入方 | 处置 |
|---|---|---|
| 官方 | 官方 | **拒绝**（严格校验） |
| 官方 | 社区 | 警告 |
| 社区 | 官方 | 警告 |
| 社区 | 社区 | 警告 |

**放松只发生在官方这一侧之外。** 官方库之间的反向依赖仍然严格校验。

### 2.4 可判定的与不可判定的

门禁只校验**可机器判定**的部分：登记完整性、命名空间唯一性、字段合法性
（按 §2 的严重度分级）、依赖方向（按 §2.3 的强度）、适配库版本矩阵、索引发布严格性。

不可机器判定的部分（三问的第一问「删掉它程序就写不出来吗」）是设计判断，
由清单里的 `why` 记录，交给评审。

---

## 3. 当前仓库的真实状态（现状快照，Descriptive）

### 3.1 分类结果

**基础库（8）**：`math` `stats` `linalg` `random` `file`（以上为 Rust 内建）、
`std/os` `std/io` `std/math/bigint`。

**特化库（8）**：`exec` `std/proc` `std/sync` `std/testing` `std/trace` `std/nn/layers` `std/nn/optim`
`std/nn/serving`。

**适配库（8）**：`json`（宿主字节级 RFC 8259 编解码）`std/json`（编译期 `@tag(json=...)` 映射）`std/net/http`（RFC 9112）`std/net/tls`
（RFC 8446 / 5246）`std/mcp`（MCP + JSON-RPC 2.0）`std/nn/gguf` `std/nn/safetensors`
`std/nn/tokenizer`。

当前**全部 23 个官方库的 `stability` 都是 `experimental`**（v0.x 核心原语收敛期统一口径），**符合性例外总数 = 0**。

### 3.2 历史暴露的结构性问题与收口结论

**问题 1（已收口）：宿主 `json.*` 与高层 `std/json` 曾被混装为同一库。**
按 AGENTS.md §7「按做什么分类」核定：Rust 内建 `json.*`（`src/common/json/`）承担字节级有界 RFC 8259 词法/语法解析与序列化；`std/json`（`std/json.mora`）承担基于 `Struct::tags()` 的编译期 `@tag(json=...)` 字段重命名、`omitempty` 与跳过映射。两者职责正交、上下分层（与 `file` ↔ `std/os`、`exec` ↔ `std/proc` 同构），已分别登记为 `json`（`builtin/json`）与 `std_json`（`std/json`），消除了 `json -> json` 自依赖与 E5.1 例外。

**问题 2（复核正当）：特化库直接依赖适配库。** `std/nn/layers` → `std/nn/safetensors` +
`std/nn/gguf`；`std/nn/serving` → `std/net/http` + `std/mcp` + `std/nn/tokenizer`。
规范不禁止（只禁基础库向上依赖）。**复核结论：这些耦合是正当的**——`layers` 传给
`safetensors_save` 的是**张量字典**、从 `safetensors_load` 拿回的也是张量字典，
**格式解析仍留在适配库里**，领域层没有吃外部格式的解析结果
（S4.5「领域算法不得直接吃外部格式的解析结果」是满足的）。
所以这一条不是缺陷，只需在评审时确认新代码不越过这条线。

**问题 3（已冻结伪自举重写）：宿主内建原语与纯 Mora 封装层的边界已锁定。** 按内建调用密度实测：

| 模块 | 行数 | 导出数 | 内建调用 | 职责定位 |
|---|---|---|---|---|
| `std/os` | 110 | 25 | 25 | `file.*` 宿主原语之上的路径/环境声明式封装 |
| `std/io` | 180 | 20 | 19 | `file.*` 宿主原语之上的流式读写封装 |
| `std/testing` | 84 | 8 | 8 | `random.*` 宿主原语之上的确定性属性测试生成器 |
| `std/json` | 97 | 5 | 5 | `json.*` 宿主原语之上的编译期 `@tag(json=...)` 编解码映射 |
| `std/net/http` | 782 | 37 | 1 | 基于异步 TCP 原语的 HTTP/1.1 协议栈与路由 |
| `std/nn/tokenizer` | 403 | 8 | 0 | 分词算法与词表映射 |
| `std/trace` | 99 | 12 | 0 | 基于 `profiler()` 的追踪中间件与导出 |
| `std/math/bigint` | 782 | 51 | 4 | 基于 `i64` limb 的任意精度整数 |
| `std/nn/gguf` | 816 | 62 | 9 | 基于 `file.*` 与 `Tensor<u8>` 的 GGUF 容器编解码 |

依据 [`docs/decisions/freeze-pseudo-bootstrapping.md`](decisions/freeze-pseudo-bootstrapping.md)，**已冻结一切「为去 Rust 化而将 `os` / `io` / `testing` / `json` / `exec` 宿主原语重写为解释态 `.mora`」的伪自举动作**。

**问题 4（已收口）：清单依赖声明补齐为 `import` 闭包 ∪ 内建库调用。**
清单原先只登记了 `import` 出来的依赖，遗漏了内建库调用（`file.*` / `json.*` /
`math.*`）。检查器按 HIR 实测校正后，全部官方库声明与实际依赖严格一致。

**问题 5（已收口）：修复两处基础库依赖上层库的层级违规。**
- `std/os`（基础库）曾调 `exec.parallel` → 拆出特化库 `std/proc`（依赖内建 `exec`），`std/os` 回到只依赖 `file`；
- `std/math/bigint`（基础库）曾调 `json.stringify` 转字符串 → 改用自由内建 `str()`，回到零依赖。

**问题 6（已收口）：承认领域型宿主原语 `exec` 作为 `specialized` 内建库的正当性。**
OS 进程创建、信号与进程组管理天然属于宿主系统原语（不可能脱离宿主系统调用在解释态纯 Mora 中凭空实现），同时因其服务特定领域而归类为 `specialized`。符合性检查器 `E4.1` 已对齐规范原文（「内建库随编译器发版；基础库承诺跨平台行为一致」），撤销了此前要求「重写为纯 Mora」的限期例外。

**问题 7：管理器尚待接入承诺字段。** `mora install` + `vendor/` + `mora.lock` 已经是
包管理器雏形，但锁文件每行只有 `name = "url"`（`src/cli/vendor.rs`）——**没有 kind、
没有 stability、没有版本矩阵**。适配库要的「声明支持哪些版本、拒绝哪些、怎么降级」
需在包管理器演进时接入。

**问题 8：CLI 尚未直接展示库级稳定性元数据。** 仓库里 `mora --version` 只报版本号，标准库稳定性承诺当前登记在 `std/manifest.json` 并由 CI 门禁强校验。

---

## 4. 宿主原语与纯 Mora 库的永久边界（冻结伪自举）

> 决策依据：[`docs/decisions/freeze-pseudo-bootstrapping.md`](decisions/freeze-pseudo-bootstrapping.md) 与 `AGENTS.md §0.8`。

Mora 当前采用单一执行管线（`ControlProgram` SSA IR → Rust 堆帧状态机 `VmEngine` + 原生调度器/反应器/硬件算子后端），不存在脱离宿主运行时的全语言原生机器码 AOT 后端。因此：

1. **废止「删除 Rust 侧只留 stage0」与「三类库全部去 Rust 化重写」的目标**：将底层宿主能力改写为解释态 `.mora` 不是语言自举，而是把原生机器码退化为字节码解释循环。
2. **宿主原语层（Rust `MODULE_OBJECTS` 与运行时原语）长期保留并随编译器发版**：
   - 系统与 I/O 原语：`file`、`exec`、异步 TCP/TLS 反应器；
   - 数值与算子原语：`math`、`stats`、`linalg`、`random`、`Tensor`、`ComputeDag` 及 CPU/GPU/分布式后端；
   - 字节密集型基础编解码：`json`（`src/common/json/`）。
3. **纯 Mora 库层（`std/**.mora`）专注高层语义组合**：只在利用 Mora 静态类型、编译期 `@tag` 反射、代数效应、并发原语或张量组合真正产生高层抽象价值的边界上编写，严禁为凑「纯 Mora 率」复制或替换宿主原语。
4. **未来评估编译器前端自举的硬门槛**：在一等零拷贝 `bytes`、定长无装箱 `struct`/`enum` 值布局、编译期卫生宏（P6-5）、受控运行期形状存在解包以及原生机器码 AOT 后端全部落地冻结之前，不启动任何自举工程。

---

## 5. 规则在哪里执行

下表是**执行点现状快照**（Descriptive）：「现在 / 后续」描述当前落地情况，本身不是契约。

| 层 | 位置 | 现在 | 后续 |
|---|---|---|---|
| **管理器** | `src/cli/install.rs` / `src/cli/vendor.rs`（`mora.lock`） | 装包时核对清单：库的 kind / stability / 适配库版本矩阵；不匹配直接拒装 | 最早拦截 |
| **编译器** | 模块解析（现为 `src/common/source.rs::resolve_std_module` 的硬编码 `match`） | 改为清单驱动；编译期检查「基础库不得 import 特化/适配库」 | 诊断更早 |
| **CI** | `tests/std_library_tiers.rs` | ✅ 已落地：登记完整性、命名空间唯一性、字段合法性（决策字段拒 / 提示字段警告+degraded）、依赖方向（官方↔官方严查）、适配库版本矩阵、索引发布严格性 | 保持 |

CI 门禁当前能判定的部分（全部可机器判定）：

1. 磁盘上每个 `std/**.mora` 都在清单里；清单登记的 std 模块都真实存在；
2. 7 个 Rust 内建模块（`mora::common::builtins::MODULE_OBJECTS` 是其单一事实源）都在清单里；
3. `kind` / `stability` 取值合法；
4. 适配库必须声明 `follows` / `supports` / `rejects` / `degrade`；
5. **基础库不得 import 特化库/适配库**；
6. **只有适配库可以收窄 `platform`**：基础库与特化库均承诺全平台一致，必须 `platform = all`；
   平台串写错按全平台回落并记 degraded。

不可机器判定的部分（三问的第一问「删掉它程序就写不出来吗」）由清单里的 `why`
记录，交给评审，不做自动判定。

`tests/std_library_tiers.rs` 另有**报告项**（不阻断），把 §3.2 的结构性张力显式打印：
同库多实现、特化库直连适配库。

---

## 6. 升 stable 的条件

写进管理器：

1. 先过**该类对应的验收**：
   - 基础库 / 特化库 → **parity 用例**。仓库现成载体：
     `tests/signature_parity.rs`（typeck 签名表 ↔ 运行期逐条对拍）、
     `tests/module_method_signatures.rs`、`tests/module_return_types_match_runtime.rs`、
     `tests/builtin_signature_census.rs`。
   - 适配库 → **规范测试向量**。仓库现成载体：`test_data/`（目前只有 TLS 证书样本，
     缺 JSON/GGUF/safetensors/tokenizer 的官方向量）；每个适配库需补齐其规范给出的
     测试向量文件。
2. 再**连续两个发行版不改公开签名**。

注意：适配库的 `stable` 只意味着「能编译、能过测试、跟得上上游」，**不意味着 API 不变**。

---

## 7. 本文后续演进项（非伪自举）

- **模块解析清单驱动化**：模块解析仍是 `src/common/source.rs::resolve_std_module` 的硬编码 `match`；
  清单目前只被 CI 门禁读取，后续可收敛为清单驱动校验。
- **包管理器接入承诺元数据**：`mora.lock` 仍是 `name = "url"`；`kind` / `stability` / 版本矩阵
  待接入锁文件。
- **稳定性状态**：全部 23 个官方库在 v0.x 核心原语收敛期统一保持 `stability: experimental`（不再设置任何以「去 Rust 化重写」为目标的限期例外）。
