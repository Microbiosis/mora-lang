# 标准库体系：三层分类与承诺模型

> 状态：草案（2026-11-29）。清单落地为 `std/manifest.json`，CI 门禁为
> `tests/std_library_tiers.rs`。本文档解释**为什么这样分**、**当前仓库的真实状态**、
> 以及**规则在哪里执行**。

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

**自举期间一律 `experimental`，包括基础库。** 理由很实际：签名会反复改，
一旦对外承诺稳定，每次改接口都要连带改用例。

### 1.4 库的写法必须规范化

库是**公共契约**，写法必须规范化：缩进、空白、换行一律以 `mora fmt` 的输出为准。
否则同一份库会在不同人手里长成不同样子，review 与 diff 都失去意义。

- **由 CI 卡**：`tests/std_library_format.rs` 逐个比对 `std/**.mora` 与
  [`format_document`](https://docs.rs/mora) 的输出，不一致即失败，并指出第一处差异的行号；
- **修法**：跑一次 `mora fmt std`；
- **范围**：只有 `std/` 是「库」。`tests/fixtures/`、`tests/conformance/` 是测试输入，
  `examples/` 是示例——其中部分夹具刻意写成边界样例（深度超限、类型错误等），
  不纳入格式门禁。

> 现状：本次入库前，`std/` 15 个文件里有 **14 个**不符合规范（多为 4 空格缩进，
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

#### 现状与差距（实测）

- 编译器目前对两类代码**一视同仁**：被 import 的模块，其顶层语句**会在 import 时执行**
  （实测：库模块顶层的 `print` 出现在主程序语句之前）。后果是库的行为依赖导入顺序，
  公开面也不是「声明」而是「声明 + 隐藏的初始化」。
- 但**官方 std/ 15 个库全部合规**（顶层只有声明 + 导出常量）——编译器若强制这条规则，
  **官方库零影响**。
- 全仓 69 个 `.mora` 中 37 个顶层合规、32 个不合规；不合规的全部是 `examples/`（5）、
  `tests/conformance/`（9）、`tests/fixtures/`（16）与根目录的 1 个旧脚本——它们是
  **普通程序或测试输入**，本来就不该按库的规则要求。

#### 执行点

- **CI（已落地）**
  - `tests/std_library_conformance.rs` —— **逐库逐条符合性表**（规范 `mora-stdlib-spec/1`）；
  - `tests/std_library_format.rs` —— §1.4 写法规范化；
  - `tests/std_library_module_rules.rs` —— 顶层声明化（库顶层只允许声明 / 导出常量）；
  - `tests/std_library_tiers.rs` —— 分层、字段校验政策、依赖方向、**官方库只依赖官方库**。
- **编译器（下一步）**：被 import 的模块若含顶层可执行语句 → 编译期报错。
  影响面只有测试夹具与示例（官方库零影响）；需要先决定夹具怎么改（改成普通程序，
  或把顶层语句包进 `task main`）。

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
  - **基础库**与**特化库**都是**语言内实现**，必须全平台。基础库的承诺本来就是
    「随编译器发版，跨平台一致」，收窄即自相矛盾；特化库同理——它是本语言内实现，
    没有平台性的理由。→ 决策字段 → **拒绝**
    （`X 库是语言内实现，platform 不得收窄；只有适配库可以收窄`）；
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

## 3. 当前仓库的真实状态

### 3.1 分类结果

**基础库（8）**：`math` `stats` `linalg` `random` `file`（以上为 Rust 内建）、
`std/os` `std/io` `std/math/bigint`。

**特化库（7）**：`exec` `std/proc` `std/testing` `std/trace` `std/nn/layers` `std/nn/optim`
`std/nn/serving`。

**适配库（7）**：`json`（RFC 8259）`std/net/http`（RFC 9112）`std/net/tls`
（RFC 8446 / 5246）`std/mcp`（MCP + JSON-RPC 2.0）`std/nn/gguf` `std/nn/safetensors`
`std/nn/tokenizer`。

当前**全部 22 个库的 `stability` 都是 `experimental`**——符合「自举期间一律实验」。

### 3.2 八个已暴露的冲突（其中两条已修）

**冲突 1：JSON 有两份实现。** Rust 内建 `json.*` 与纯 Mora `std/json`（97 行 / 5 个导出 /
5 次内建调用 = 薄封装）。按分类 JSON 属适配库，最终只应留一份，且应是纯 Mora 实现。

**冲突 2：特化库直接依赖适配库。** `std/nn/layers` → `std/nn/safetensors` +
`std/nn/gguf`；`std/nn/serving` → `std/net/http` + `std/mcp` + `std/nn/tokenizer`。
规范不禁止（只禁基础库向上依赖）。**复核结论：这些耦合是正当的**——`layers` 传给
`safetensors_save` 的是**张量字典**、从 `safetensors_load` 拿回的也是张量字典，
**格式解析仍留在适配库里**，领域层没有吃外部格式的解析结果
（S4.5「领域算法不得直接吃外部格式的解析结果」是满足的）。
所以这一条不是缺陷，只需在评审时确认新代码不越过这条线。

**冲突 3：多数「纯 Mora 标准库」其实是 Rust 内建的薄封装。** 按内建调用密度实测：

| 模块 | 行数 | 导出数 | 内建调用 | 性质 |
|---|---|---|---|---|
| `std/os` | 110 | 25 | 25 | 全是薄封装 |
| `std/io` | 180 | 20 | 19 | 薄封装 |
| `std/testing` | 84 | 8 | 8 | 薄封装 |
| `std/json` | 97 | 5 | 5 | 薄封装 |
| `std/net/http` | 782 | 37 | 1 | 已是真实现 |
| `std/nn/tokenizer` | 403 | 8 | 0 | 已是真实现 |
| `std/trace` | 99 | 12 | 0 | 已是真实现 |
| `std/math/bigint` | 782 | 51 | 4 | 已是真实现 |
| `std/nn/gguf` | 816 | 62 | 9 | 已是真实现 |

自举的工作量分布由此确定：`os` / `io` / `testing` / `json` 要重写，
`nn/*` 与 `net/http` 已经基本自举。

**冲突 4（符合性检查器查出）：几乎所有库的依赖声明都是残缺的。**
清单原先只登记了 `import` 出来的依赖，但库还会**调用内建库能力**（`file.*` / `json.*` /
`math.*`）。实测依赖图（检查器按 HIR 判定）：`os → exec,file`、`bigint → json`、
`http → json`、`tls → file`、`mcp → http,json`、`gguf → file`、`safetensors → file,json`、
`layers → gguf,math,safetensors`、`optim → layers,math`、`serving → http,json,layers,mcp,tokenizer,trace`、
`testing → random`、`tokenizer → gguf`。清单已按实测图重写。

**冲突 5（符合性检查器查出 → 已修）：两处层级违规——基础库依赖了上层库。**
- `std/os`（基础库）用 `exec.parallel` → 依赖特化库 `exec`；
- `std/math/bigint`（基础库）用 `json.stringify` 把整数转字符串（4 处）→ 依赖适配库 `json`。

按规范「基础库不许调这两类」，两处都违规。**已改代码修掉，不是登记例外**：
- **拆出新库 `std/proc`**（进程执行领域，特化库，依赖内建 `exec`）：`run_cmds` 从
  `std/os` 整体搬过来——「进程执行」不是「路径 / 环境 / 平台元信息」的能力面；
  `std/os` 回到「只依赖 `file`」的干净状态。
- **`std/math/bigint` 改用自由内建 `str()`**（`str(int)` 与 `json.stringify(int)` 输出
  逐字节相同，已实测）替代 `json.stringify`，于是 bigint **零依赖**。

改完后两个库的层级违规消失，S8.2 例外已撤销——**例外不该用来掩盖实现错误**。

**冲突 6（符合性检查器查出）：`exec` 是 Rust 侧内建模块对象，却属特化库。**
特化库的承诺是「独立发版」，而 Rust 侧实现随编译器发版、无法独立发版 → 已登记 E4.1 例外
（待自举后重写为纯 Mora）。

**冲突 7：管理器没有承诺字段。** `mora install` + `vendor/` + `mora.lock` 已经是
包管理器雏形，但锁文件每行只有 `name = "url"`（`src/cli/vendor.rs`）——**没有 kind、
没有 stability、没有版本矩阵**。适配库要的「声明支持哪些版本、拒绝哪些、怎么降级」
正好缺在这里。

**冲突 8：没有任何稳定性标注。** 仓库里 `mora --version` 只报版本号，标准库模块
没有任何承诺声明，用户无从判断能不能依赖某个接口。

---

## 4. 自举：三类都用 Mora 写，只留 stage0

目标是三类库全部用 Mora 实现，Rust 侧只保留引导用的第一版编译器，之后删掉。
判据是**编译器能编译自己并产出可用的下一版**，不是「每一行都是 Mora」。
适配库也自己重写，不长期留在 Rust 侧。

**自举顺序不跟分层走，跟依赖走。** 按当前 import 闭包，自底向上：

```
L0  std/math/bigint  std/os  std/io  std/testing  std/trace        （无 import）
L1  std/json  std/net/http  std/net/tls  std/nn/gguf  std/nn/safetensors
L2  std/nn/tokenizer        → std/nn/gguf
L3  std/nn/layers           → std/nn/safetensors, std/nn/gguf
L4  std/nn/optim            → std/nn/layers
L5  std/mcp                 → std/net/http
    std/nn/serving          → std/nn/layers, std/nn/tokenizer, std/net/http, std/mcp, std/trace
```

`std/os` / `std/io` / `std/testing` / `std/json` 的重写排在 L0——它们是其他层的地基。

**前提**：不跟随任何语言或库的发版节奏，只跟规范版本。好处是不为别人的弃用节奏
付代价；代价是自己维护一份规范版本矩阵（清单里的 `supports` / `rejects` / `degrade`）。

**引导 ABI 要薄，接口要能被第三方实现替换。** 等有了生态，官方实现退化成参考实现，
而不是必须依赖。

---

## 5. 规则在哪里执行

| 层 | 位置 | 现在 | 后续 |
|---|---|---|---|
| **管理器** | `src/cli/install.rs` / `src/cli/vendor.rs`（`mora.lock`） | 装包时核对清单：库的 kind / stability / 适配库版本矩阵；不匹配直接拒装 | 最早拦截 |
| **编译器** | 模块解析（现为 `src/lib.rs::resolve_std_module` 的硬编码 `match`） | 改为清单驱动；编译期检查「基础库不得 import 特化/适配库」 | 诊断更早 |
| **CI** | `tests/std_library_tiers.rs` | ✅ 已落地：登记完整性、命名空间唯一性、字段合法性（决策字段拒 / 提示字段警告+degraded）、依赖方向（官方↔官方严查）、适配库版本矩阵、索引发布严格性 | 保持 |

CI 门禁当前能判定的部分（全部可机器判定）：

1. 磁盘上每个 `std/**.mora` 都在清单里；清单登记的 std 模块都真实存在；
2. 7 个 Rust 内建模块（`mora::value::MODULE_OBJECTS` 是其单一事实源）都在清单里；
3. `kind` / `stability` 取值合法；
4. 适配库必须声明 `follows` / `supports` / `rejects` / `degrade`；
5. **基础库不得 import 特化库/适配库**；
6. **只有适配库可以收窄 `platform`**：基础库与特化库是语言内实现，必须全平台；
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

## 7. 本文未做的事

- **未改编译器**：模块解析仍是 `src/lib.rs::resolve_std_module` 的硬编码 `match`；
  清单目前只被 CI 门禁读取。清单驱动解析是下一步。
- **未改管理器**：`mora.lock` 仍是 `name = "url"`；kind / stability / 版本矩阵
  尚未进锁文件。
- **未重写任何标准库**：`std/os` / `std/io` / `std/testing` / `std/json` 仍是
  Rust 内建的薄封装（§3.2 冲突 3）。
- **未合并 JSON 的两份实现**（§3.2 冲突 1）。
- 全部 22 个库的 `stability` 仍为 `experimental`（自举期间按规范就该如此）。
