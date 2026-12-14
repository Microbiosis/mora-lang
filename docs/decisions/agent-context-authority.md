# Decision Log: Agent 上下文权威、冲突处理与测试分类

**Date**: 2026-12-02

**Amended**: 2026-12-04（§2：等级表确立为唯一正本，新增规则 8、9，`AGENTS.md` 与 `docs/README.md` 改为引用本表；同日收录 `docs/std-library-spec.md` 与 `docs/standard-library-tiers.md` 为 Normative，新增规则 10，依据 `ADR-library-declaration-only`）

**Status**: Accepted

**Decision ID**: ADR-agent-context-authority

**Related**: AGENTS.md、docs/architecture-diagram.md、std/manifest.json、tests/test_classification.json、tests/test_classification.rs、tests/agent_context_authority.rs

## 1. 背景与根因

`AGENTS.md` 是 AI 编码助手始终加载的项目级规则来源，但历史内容同时混合了：

1. 永久不变量：单一执行管线、零外部依赖、禁止伪自举；
2. 版本化历史：Wave / Phase / Stage 的完成状态；
3. 当前实现描述：具体模块、入口函数和迁移状态；
4. 语言契约：类型规则、运行期语义和工具链要求。

当第 2、3 类内容过期后，它们仍与第 1、4 类拥有同样权威。Agent 会把过期现状当成纲领，把测试通过当成语义正确，把 manifest 声明当成已实现能力，最终形成“规范捕获”：错误行为被文档、测试和后续修改反复强化。

本 ADR 将“稳定政策”“当前状态”“历史记录”“已知缺陷”分离，并规定冲突处理与测试分类协议。

## 2. 规范等级

仓库内容分为四档：

| 等级 | 含义 | 示例 | 是否可作为行为契约 |
|---|---|---|---|
| **Normative** | 必须遵守的稳定政策、语言语义或已接受决策 | `AGENTS.md`、`docs/mora-spec.md`、`docs/core-kernel-contract.md`、`docs/std-library-spec.md`、`docs/standard-library-tiers.md`、Accepted ADR | 是 |
| **Descriptive** | 当前实现、能力清单、架构图、审计报告、活跃计划 | `docs/architecture-diagram.md`、`std/manifest.json`、README、P6/缺陷整改计划 | 否，必须核对代码与验证提交 |
| **Historical** | 已发生的历史、旧方案、归档资料 | `docs/archive/**`、CHANGELOG 旧条目 | 否 |
| **Known-defect** | 已确认但尚未修复的错误行为 | 缺陷审计、Known-defect 测试 | 否，且不得作为保留错误的理由 |

规则：

1. `AGENTS.md` 只承载 Normative 内容，不登记当前实现状态、版本化历史或迁移路线。
2. `docs/mora-spec.md` 是语言语义正本；`docs/core-kernel-contract.md` 是内核边界正本。二者不得记录过期实现现状。
3. 当前架构状态写入 `docs/architecture-diagram.md`，必须带 `Status: Descriptive` 与 `Last verified commit`。
4. 架构决策写入 `docs/decisions/`，状态遵循 `Proposed → Accepted → Superseded/Deprecated`；不再使用 `Active` 等模糊状态。
5. 审计报告与整改计划只能作为证据和排期输入，不能直接提升为 Normative。
6. 代码与测试是当前行为证据，不因“已经存在”或“测试通过”而自动成为契约。
7. `docs/README.md` 只是索引，不单独创造规则；索引与正本冲突时以正本为准。
8. 本表是规范等级的**唯一正本**：`AGENTS.md`、`docs/README.md` 与其它文档只能引用本表，不得复制等级清单或另立等级；文档头自述的 `Status` 必须与本表一致，冲突时以本表为准。
9. 未在本表任何一行出现的文档为**未分级**，默认不得作为行为契约引用；需要契约地位时必须先由 ADR 修订本表显式收录。
10. `docs/std-library-spec.md` 是官方库规范正本；`docs/standard-library-tiers.md` 是分层与承诺模型正本，其中标注为「现状快照」的段落仍按 Descriptive 处理，不随整篇升级为契约。

已定级（2026-12-04）：`docs/std-library-spec.md` 与 `docs/standard-library-tiers.md` 收录进 Normative 行，依据 `ADR-library-declaration-only`（编译器对每个被 `import` 的模块在编译期强制 S3.1 / S3.2 / S3.3 / S3.4 / S2.2，违规模块的模块体不执行）。

## 3. 冲突处理协议

当规范、文档、源码或测试相互冲突时，Agent 必须：

1. **停止静默修改**：不得直接改测试或代码来制造表面一致。
2. **标明冲突双方**：给出文件、行号、提交号和具体行为。
3. **判定等级**：冲突项属于 Normative、Descriptive、Historical 还是 Known-defect。
4. **选择处理路径**：
   - 规范与代码冲突：以 Normative 为目标修代码，或先提出 ADR 修改规范；
   - Descriptive 与代码冲突：更新文档或修复代码，不得让文档阻止正确修复；
   - Historical 与当前冲突：保留历史，不把历史状态当作当前约束；
   - Known-defect 与代码一致：登记缺陷，不以测试通过作为正确性证明。
5. **同步更新证据**：行为变更必须同步 Contract/Regression 测试；文档变更必须同步验证提交号或守卫。

无法判定时，向用户显式提出冲突，不自行发明语义。

## 4. 测试分类

所有 Rust 测试必须登记到 `tests/test_classification.json`。分类作用于测试文件；同一文件内少数性质不同的测试可通过 `path::test_name` 覆盖。

### 4.1 Contract

定义语言、编译器、运行时、标准库或工具链的稳定契约。

- 可以阻止行为变更。
- 变更契约必须同步 ADR、规范文档和测试。
- 示例：类型规则、通道语义、格式化输出、CLI 退出码。

### 4.2 Regression

防止已修复缺陷重新出现。

- 可以阻止行为回退。
- 必须链接修复原因、ADR 或缺陷编号。
- 示例：特定 bug 的最小复现、安全边界回归。

### 4.3 Characterization

记录当前行为，但不宣称该行为正确。

- 不能阻止修正。
- 修正行为时应删除、改写或升级为 Contract/Regression。
- 示例：历史兼容形态、当前限制、实现细节快照。

### 4.4 Known-defect

明确记录已确认的错误行为或健全性漏洞。

- 不能阻止修正，且不得被引用为“既定契约”。
- 必须包含缺陷说明、证据和移除条件。
- 修复后应改为 Regression，或在不适用时删除。
- 示例：非穷尽 `match` 的静态类型与运行期 `nil` 不一致、`Union` 子类型使用 OR 判定。

### 4.5 分类规则

1. 不允许默认把新测试归为 Contract。
2. 文件名含 `regression`、`guard`、`parity`、`conformance` 不等于自动 Contract；必须判断其断言语义。
3. 含“当前”“历史”“兼容”“限制”“已知”等措辞的测试优先审查是否为 Characterization 或 Known-defect。
4. 同一文件混合多类时，文件使用主类，个别测试使用 override。
5. 未分类测试由 `tests/test_classification.rs` 守卫拒绝。

## 5. 分类清单与守卫

`tests/test_classification.json` 是测试分类的单一机器可读事实源，至少包含：

- `schema_version`
- `files`: `path -> { class, note }`
- `overrides`: `path::test_name -> { class, note, tracked_by? }`

`tests/test_classification.rs` 必须验证：

1. `tests/**/*.rs` 与 `src/**/*.rs` 中所有含 `#[test]` 的文件均已登记。
2. 清单中不存在已删除或不存在的测试文件。
3. 分类值只能是 Contract / Regression / Characterization / Known-defect。
4. Known-defect override 必须包含说明与移除条件。
5. 分类清单自身合法 JSON，且 schema 版本受支持。

## 6. 文档头与漂移门禁

架构、能力清单和审计文档必须标注：

```markdown
Status: Normative | Descriptive | Historical | Known-defect
Last verified commit: <sha>
```

CI 或测试守卫逐步检查：

- `AGENTS.md` 不出现版本化历史、当前模块清单或过期入口描述；
- 架构文档引用的核心路径存在；
- manifest 的每条能力声明对应可执行验证；
- Known-defect 探针保持显式标记，不得被伪装成 Contract；
- 已删除模块不得重新出现在生产入口或规则文件中。

## 7. Agent 工作流

每次修改前，Agent 必须：

1. 读取相关 Normative 规则与 ADR；
2. 对涉及的行为判定：Invariant / Decision / Current behavior / Known defect；
3. 读取对应源码与测试分类；
4. 若测试为 Characterization 或 Known-defect，不得以其当前断言拒绝正确修复；
5. 修改后同步测试分类、文档状态与验证提交号；
6. 汇报时区分“实现已改变”“契约已改变”“仅描述已更新”。

## 8. 后果

### 收益

- Agent 不再把过期现状当作纲领。
- 错误行为可以通过 ADR 和分类被显式淘汰。
- 文档、测试和源码的权威边界可审计。
- 新测试必须说明其证明目的，减少“测试通过但语义错误”。

### 成本

- 初始分类需要人工审查，不能完全依赖文件名或关键词。
- 文档变更需要维护验证提交号。
- 部分 Characterization/Known-defect 测试会在修复时失效，这是预期成本而非回归。

## 9. 验证

- `cargo test --test test_classification`：分类覆盖、路径存在性和 Known-defect 元数据守卫。
- `cargo test --test agent_context_authority`：AGENTS 稳定政策、ADR 状态、架构文档提交戳与漂移守卫。
- `cargo test --lib`：现有单元测试保持通过。
- `cargo test --all-targets`：分类变更不改变测试行为。
- 文档审查：`AGENTS.md` 仅保留稳定政策；架构状态集中在 `docs/architecture-diagram.md`。
