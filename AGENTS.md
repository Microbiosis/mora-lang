# Agent Rules for mora-lang

本文件约束所有 AI 编码助手在此仓库中的工作方式。

## Authority and conflict handling

- **规范等级**：仓库内容的等级（Normative / Descriptive / Historical / Known-defect）以 [docs/decisions/agent-context-authority.md](docs/decisions/agent-context-authority.md) §2 的等级表为**唯一正本**；本文件与其它文档只引用该表，不复制等级清单、不另立等级。
- **Normative**：本文件与 `docs/decisions/` 中状态为 `Accepted` 的 ADR（含其 §2 等级表）。
- **Descriptive / Historical**：按上述等级表判定；它们描述实现或历史，不自动构成语言契约。
- **Current behavior**：源码与测试是当前行为的证据，但不因“已经存在”或“测试通过”而自动成为正确语义。
- **Known defect**：已登记的缺陷不是契约；Characterization 测试与 Known-defect 测试不得被用作拒绝修正的理由。
- 当规范、文档、源码或测试相互冲突时，必须显式报告冲突，禁止静默选择一方并修改另一方来制造一致。
- 当前实现状态、版本化历史和演进路线不得写入本文件；请写入带验证提交号的架构文档、ADR 或 CHANGELOG。

完整协议见 [docs/decisions/agent-context-authority.md](docs/decisions/agent-context-authority.md)。

---

## 0. 最高优先级原则：架构优先 + 完整实现

**这是整个项目的第一性原则，凌驾于其他所有规则之上。**

### 0.1 不要因噎废食，不能做保守派

实现一个功能**必须**完整实现它。任何「最小可用」「先做能跑的版本」「简易版」都属于补丁化妥协，**禁止**。

- 禁止用「未来扩展性」做借口回退到「最简实现」。
- 禁止「先做能跑的部分」分阶段交付一个不完整的功能。
- 禁止「功能先这样，refactor later」——此刻不做，将来永不会做。
- 禁止「向后兼容优先」压在「架构正确」之上。

### 0.2 实现功能必须从底层架构开始构建地基

当我们决定实现一个功能（algebraic effects / row-polymorphic types / Control SSA IR / Go-style concurrency / tensor compute graphs / 等），必须先回答：

1. **这个功能的底层原语是什么？**
2. **它的类型基础是什么？**
3. **它对现有架构的最小侵入点是什么？**
4. **它的完整语义需要哪些配套？**

把这些底层原语、类型基础和配套**全部**先建好，再写语法糖。**不能**先写 syntax sugar 然后说「底层以后再说」——「以后再说」就是补丁。

### 0.3 最小实现 = 补丁 = 因小失大 = 违反项目约束

任何「最小实现」实际意味着：

- 引入**隐式语义**（用户看不见的副作用）。
- 制造**未来技术债**（需要二次重构）。
- 与项目定位脱节：Mora 是 **AI-native 静态类型语言**，面向大模型底层、计算图与算子、大模型推理/训练与资源动态调控，同时具备 Go 式云原生并发、异步网络与编译期反射等通用正交原语。
- 让测试失去验证意义：没有类型基础的实现只能做 smoke test。

### 0.4 决策矩阵：当「保守」与「完整」冲突时

| 维度 | 保守（禁止） | 完整（要求） |
|------|-------------|--------------|
| 工作量 | 「改动小」 | 「长远正确」 |
| 风险 | 「不破坏现有」 | 「必须修对」 |
| 时间 | 「先实现，再说」 | 「地基优先」 |
| 兼容 | 「保留旧的兼容层」 | 「直接迁移到正确设计」 |
| 测试 | 「skip 一些边角」 | 「类型系统强制的全测试」 |
| 重构 | 「以后再说」 | 「现在做对」 |

### 0.5 实施前自检清单

实现任何功能前，回答以下问题，**全数回答“是”才能动手**：

- [ ] 是否能从底层原语（types/IR/traits）推导完整语义？
- [ ] 是否能在不做兼容层的前提下迁移现有调用点？
- [ ] 是否覆盖了完整的状态（包括错误路径、并发、原子性）？
- [ ] 是否与项目已承诺的范式（functional/AI-native）保持一致？
- [ ] 是否提供了类型系统级别的保证（而非运行期 assert）？
- [ ] 是否避免了引入“未来可重做”的钩子？

任何一项回答“否”，必须先回答“否”的具体原因，再决定是否能进行。

### 0.6 当前实现状态不得成为规范

- 不在本文件登记“当前管线是 X”“某版本已完成 Y”“某模块正在迁移到 Z”。
- 需要描述当前架构时，引用 [docs/architecture-diagram.md](docs/architecture-diagram.md)，并核对其 `Last verified commit` 与源码。
- 代码与架构文档不一致时，按顶部冲突协议处理；禁止为了维持文档叙述而保留错误实现。

### 0.7 违反本原则的处理

如果 AI 助手提交了「最小实现」型 PR，用户会拒绝 review。这不是用户偏好，而是项目定位与类型系统、编译器、运行时内核共同承诺的实现完整度决定的。

### 0.8 硬性禁令：冻结一切「为去 Rust 化而重写底层库」的伪自举动作

依据 [docs/decisions/freeze-pseudo-bootstrapping.md](docs/decisions/freeze-pseudo-bootstrapping.md)，在全语言原生机器码 AOT 后端与核心语言原语全部落地并冻结之前，**严禁任何形式的「伪自举」**：

- 禁止把「把 Rust 宿主原语改写为解释态 `.mora` 脚本」包装成「自举（Bootstrapping）」。
- 禁止为追求「纯 Mora 占比」而重写 OS/网络/进程原语、数值/张量/算子内核或字节密集型基础编解码。
- 禁止在 `std/manifest.json` 或规范门禁中登记「待自举后重写为纯 Mora」之类的限期例外。
- `std/**.mora` 只承载利用 Mora 类型系统、`@tag` 编译期反射、代数效应、并发编排或张量组合真正提供高层语义价值的库。

---

## 1. 信息来源：默认走 MCP 搜索，训练数据仅作辅助

**核心规则**：凡是涉及**外部知识**的信息，必须通过 MCP 搜索工具获取，不要仅依赖训练数据。

### 1.1 适用范围

以下场景**必须**先调用 MCP 搜索：

- 任何第三方库的 API、配置、版本兼容性。
- 任何外部协议/规范的最新动态。
- 当前日期附近的发布说明、breaking change、CVE。
- 官方推荐的 best practice、迁移指南。
- 用户给出的链接之外，需要补全的“周边”知识。

### 1.2 例外（可直接读仓库）

- Mora 语言自身的语法、语义、编译与执行管线：直接读 `src/` 与 `docs/`，但必须区分永久不变量、当前实现和已知缺陷。
- 永久架构不变量：
  - 所有 Mora 程序有且仅有一条执行路径：降低至 `ControlProgram` SSA IR，经校验与优化后交由堆帧状态机 VM 执行；设备算子下沉到 `TensorComputeDag` / `KernelProgram`。
  - 严禁恢复任何形式的前端树遍历解释器。
  - 前端表示按职责正交建树，采用 Rust 编译期所有权树或不可变红绿树保证无环、单父、无悬空；禁止用裸 `u32` Arena 降级编译期树不变量。
- 当前模块映射与管线状态以 [docs/architecture-diagram.md](docs/architecture-diagram.md) 和源码为准，不在本文件复制。
- 测试临时目录/文件的唯一入口是 `src/test_support.rs` 的 `TempDir` / `TempFile`；别处不得直接调用 `std::env::temp_dir()`。
- 项目内部命名、模块结构、历史 commit 含义：直接搜索源码或查询 `git log`。
- 通用编程语言基础（Rust 语法、Python 语法等）可直接使用已有知识。

### 1.3 可用工具

本仓库默认使用 `mcp__anysearch__*` 系列作为 MCP 搜索入口；涉及代码/API 调研时优先代码领域，通用事实使用默认领域。

### 1.4 工作流

1. 先识别问题是否需要外部最新事实。
2. 需要外部信息时，先搜索再回答；搜索结果与训练数据冲突时以搜索为准，并标注来源。
3. 不确定就再搜，不凭印象写版本号、参数名、错误码或 API 形态。
4. 在最终答复中给出关键外部结论对应的来源 URL。

---

## 2. 其它通用约定

- 改代码前先搜索现有实现，避免重复造轮子。
- 涉及 Rust 依赖变更，优先搜索 crate 最新稳定版本和迁移说明，再改 `Cargo.toml`。
- 提交信息遵循仓库现有风格（参考近期 `git log`）。

## 3. 代码质量

- **clippy**：所有代码必须通过 `cargo clippy --all-targets --all-features -- -D warnings`。
- **测试**：新功能必须有对应测试；行为变更必须同步更新受影响测试。
- **测试分类**：所有测试必须按 [docs/decisions/agent-context-authority.md](docs/decisions/agent-context-authority.md) 的分类协议登记为 Contract / Regression / Characterization / Known-defect。Characterization 与 Known-defect 不得被当作拒绝修正的依据。
- **unwrap**：生产代码中避免 `unwrap()`，使用 `expect("有意义的错误信息")`。
- **模块化**：大文件应拆分为职责明确的模块。

## 4. 语言设计参考

- 语言规范：`docs/mora-spec.md`
- 影响分析：`docs/influences.md`
- 架构决策记录：`docs/decisions/`
- Phase P6 计划（Descriptive 历史与实施输入）：`docs/p6_v0113_master_plan.md`
- 历史学习计划（归档）：`docs/archive/design-history/learning-plan.md`（历史资料，不作为计划）
- 变更日志：`CHANGELOG.md`（当前与近期版本）；历史详细记录见 `docs/archive/changelog/README.md`

## 5. 版本管理

- 版本号遵循语义化版本（Semantic Versioning）。
- v0.x 阶段可能有 breaking change。
- 每个版本的变更必须记录在 `CHANGELOG.md`；迁入历史归档时保持原文不变，并更新 `docs/archive/changelog/README.md` 索引。

## 6. 最小修改原则（元原则）

> 本节是 §0 的具体化展开。当 §0 与本节冲突时，以 §0 为准。

「最小修改」不是指当前变更的行数最少、文件最少或表面改动最小，而是指本次修改对项目未来可维护性、扩展性与问题排查造成的长期影响范围最小化。

### 判断标准

1. **架构正确性优先**：根本性设计缺陷必须直接修正，不允许以“改动小”为由打补丁。
2. **未来可维护性优先**：选择更容易理解、测试和调试的方案。
3. **扩展成本最小化**：避免隐含依赖耦合和技术债。
4. **问题隔离性**：修改局限在明确模块边界内。
5. **回滚友好度**：回滚依赖版本控制，不依赖代码兼容层。
6. **测试同步更新**：行为变更必须同步测试；禁止用兼容旧测试掩盖语义变化。

### 禁止行为

- 仅以“改动少”为由选择 hack、硬编码或绕过架构的捷径。
- 引入隐式全局状态、魔术数字或未经文档说明的副作用。
- 为节省当前工时而把复杂度转移给未来维护者。
- 为维持向后兼容而在错误接口上叠加适配层或兼容分支。
- 修改行为语义后不更新测试，或让测试继续断言旧行为。

### 输出要求

建议修改时必须简要说明：

1. 当前方案对未来维护的潜在风险。
2. 建议方案如何降低长期影响。
3. 是否涉及不兼容变更；若涉及，给出显式迁移路径。
4. 测试更新范围与验证方式。
5. 若存在权衡，说明现阶段成本与未来收益。

## 7. 概念分类准则：名字是检索线索，不是类型判定

在分析、归类、重构任何概念时：

1. **按“做什么”分类，不按“叫什么”分类。** 判定必须依据作用域、生命周期、类型、访问面和数据流。
2. **全限定名是事实，短名是检索线索。** 分析时始终带限定名。
3. **叙述不得制造代码中不存在的分类。** 若无法找到真实交互，应标注“命名巧合，非同源”。
4. **涉及“X 与 Y 是不是一回事”的论断时，必须先给出搜索或调用链证据。**

---

## Setup commands

- Install deps: `cargo build`
- Start dev: `cargo run -- <script.mora>`
- Build: `cargo build --release`
- Test: `cargo test --all-targets`
- Lint: `cargo clippy --all-targets --all-features -- -D warnings`
- Fmt: `cargo fmt --all -- --check`
- Typecheck: `cargo check --all-targets`

## Architecture references

- 当前架构图与状态：[docs/architecture-diagram.md](docs/architecture-diagram.md)（等级以 ADR §2 为准；使用前核对验证提交号）。
- 源码树是当前文件与模块映射的事实来源。
- 不要把当前文件清单、版本化历史或迁移状态复制进本文件。

## Code style

- Rust stable channel only，edition 2024；不使用 nightly。
- 默认 `rustfmt`，提交前运行 `cargo fmt --all`。
- Clippy 警告视为错误。
- 生产代码优先 `expect("meaningful message")`，避免 `unwrap()`。

### Toolchain policy

- 项目只在 Rust stable 发布通道上构建。
- 不引入 `rust-toolchain.toml`，不在 `Cargo.toml` 中固定 `rust-version`；工具链随 stable 更新。

## Testing instructions

- Unit + integration tests: `cargo test --all-targets`
- Library tests only: `cargo test --lib`
- Property-based tests: `std/testing.mora` generator driven by the deterministic SplitMix64 PRNG。
- LSP smoke: `cargo run --release --example lsp_smoke -- ./target/release/mora-lsp`
- 每个新行为必须补充测试；每个测试必须登记分类。
- Contract 与 Regression 测试可以阻止行为变更；Characterization 与 Known-defect 测试只记录现状，不得阻止修正。
- 所有测试必须通过才能打开 PR；已知缺陷按分类协议显式标注，不得伪装成 Contract。

## Security

- License: BSD-3-Clause（`LICENSE`）。
- 禁止提交密钥、令牌、密码或凭据文件；`.env` 与工具缓存保持被忽略。
- `AGENTS.md` 是稳定 AI 政策的单一事实源，不是当前实现状态或版本历史的载体。
