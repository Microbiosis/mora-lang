# Mora 树架构设计方案 v4（签名锁死定稿：单一执行管线 + 正交前端树）

> **ADR absorption notice (2026-12-04)**: Accepted `ADR-frontend-type-system-rewrite` 已吸收本文件的 CST/HIR/LSP 身份、诊断、ModuleGraph、卫生宏与类型结论契约。本文件继续作为 Descriptive 历史与现状输入，不独立批准前端方案；冲突时以 Accepted ADR、`docs/core-kernel-contract.md` 与 `docs/mora-spec.md` 为准。

> **状态（v0.113.0 C2b 完成）**：本文件的 Stage B（B5 + B6 合并的单一 cutover 阶段）已落地。
> 当前源码树只有一条前端管线：`syntax`（Red-Green CST）→ `hir`（Owned HIR）→
> `typeck::elaborate`（HIR HM 推断）→ `mir::control::lower`（`lower_typed`）→
> `runtime::vm`。旧栈（`parser_v3` / `mir::witness` / `typeck::check_mir` / `typeck::hm` /
> `typeck::dispatch` / `lsp::providers::parsed_doc_v3`）与迁移期对照门禁测试已全部删除。
> 下文 §2/§3 的诊断段落是**历史问题记录**（描述迁移前的旧结构），不再代表当前代码；
> 现行契约以 `docs/core-kernel-contract.md` 为准。仍待完成的两项独立迁移：数据模型迁
> `src/common/`、四个超大文件拆分（见契约 §11）。


> **当前基线状态（2026-11-27 实测校准）**：
> - **Git `main`**：`7a4f92e`（工作区干净）——已完成 P6-1（`c7046f6`）、P6-2（`d874eb9` + `e6bff62`）、P6-3A（`34efc5d`）、P6-3B（`13cd3ea`，全仓 **234 套件 / 1699 passed / 0 failed / 1 ignored**）以及**全仓 8 份现行文档向“单一执行管线 + 正交前端树 + 泛化云原生定位”新标准的全面校准**（`7a4f92e`，5 套规范/README 守卫测试 23/23 全通过）。
> - **工具链与依赖**：`rustc 1.100.0` / `cargo 1.100.0`（Rust edition 2024），`Cargo.lock` 严格保持 **1 个包（零外部依赖）**。
> - **关联路线图**：本文档负责 `v0.113.0`（Phase P6）的编译器前端与 Kernel IR 树底座（[p6_v0113_master_plan.md](file:///C:/Users/Weish/.gemini/antigravity/brain/52202aea-ea22-4475-89ca-c9a05b02f182/p6_v0113_master_plan.md)）；与运行时统一事件底座及底层通用传输栈 [unified_event_io_roadmap.md](file:///C:/Users/Weish/.gemini/antigravity/brain/52202aea-ea22-4475-89ca-c9a05b02f182/unified_event_io_roadmap.md)（Phase P7：E-1 → E-5）完全正交协同。
>
> **核心原则（已写入 [AGENTS.md](file:///d:/Github/mora-lang/AGENTS.md) §1.2 与 [docs/mora-spec.md](file:///d:/Github/mora-lang/docs/mora-spec.md#L349-L366)）**：
> - ❌ **废止**：旧教条“单一 SSA 管线”，以及 v1 方案中用裸 `u32` Arena 套壳 `MirWitness` / `KernelProgram`、将编译期树不变量降级为运行期校验的错误做法。
> - ✅ **第一性约束——“单一执行管线”**：全仓有且仅有一条执行管线 `ControlProgram → 堆帧状态机 VM`（及设备算子 `TensorComputeDag` / `KernelProgram` 下沉硬件后端），**严禁恢复第二条树遍历解释器**；执行之前的编译前端按职责正交建树。

---

## 1. 6 条硬约束

面向 Mora **AI-native 静态类型语言**（大模型底层、计算图与算子、推理/训练与资源调控，兼具 Go 式云原生并发与异步网络/编译期反射等通用正交原语，可直接构建各类高性能网络服务与应用层协议栈，核心零协议耦合）的定位，本次架构必须死守：

1. **单一执行管线**：所有前端树（CST / HIR）严格**无求值/解释语义**，最终统一降级到唯一执行内核 `ControlProgram → Stackful VM`（及 GPU 后端）。
2. **编译期树不变量（`AGENTS.md` §0.5 #5）**：结构边使用 Rust **所有权树（`Box`/`Vec`）或不可变 `Arc` 红绿树**，编译期静态保证无环、单父节点、无悬空引用——绝不用裸 `u32` Arena 降级为运行期环校验。
3. **编译期 `NodeId` 唯一性**：`NodeId` 内部字段私有、仅能由私有 `!Clone` 的 `NodeIdGen::alloc()` 产出；`HirExpr` / `HirStmt` / `HirProgram` **显式禁止实现 `Clone`**，编译期封死任何隐式复制 ID 的通道（详见 §3.2.2）。
4. **严格零外部 Cargo 依赖**：`Cargo.lock` 保持 **1 个包（`mora`）**，纯 Rust 2024 实现。
5. **零兼容层、直接收敛（§0.4 & §6）**：不保留 `MirWitness` 双轨，不保留旧版字节码解码桥（沿用 [codec.rs](file:///d:/Github/mora-lang/src/mir/control/codec.rs#L26-L33) 版本门禁直接递增 `BYTECODE_VERSION: 3 → 4`），不保留旧 token 流格式化器与过时的“保行数”拐杖测试。
6. **O(1) 栈深度安全**：深层树析构与遍历全部采用显式堆栈迭代，在 Windows 默认 1 MiB 线程栈下免疫栈溢出。

---

## 2. 当前过渡态实测病灶（精确行号与实测清单）

> 状态（v0.113.0 C2d）：本节列出的过渡态病灶已全部闭环——旧前端栈删除、
> lower_typed 接管降级、类型数据模型迁 common、hir_hm 拆分、LSP 缓存树落地；
> 下文保留为历史记录与判据来源。

```mermaid
flowchart TD
    S["Source (.mora)"] --> P["ParserV3::compile (parser_v3/mod.rs:307-328)\n解析入口直接调用 lower_program 返回 ControlProgram!"]
    P --> W["MirWitness[] (47变体无类型裸树，src/ 1,242处引用)"]
    P --> CP["无类型 ControlProgram SSA IR (在 HM 之前已生成!)\n且 lower.rs:126-131 & 260-266 重入前端两次重解析 std!"]
    W -->|"事后审计，算完类型/trait后丢弃!"| H["HM typeck (4张 Span HashMap + 2个诊断 Vec)"]
    H --> LSP["mora-lsp (textDocumentSync=1 全量同步\n无任何树/快照缓存，46处调用每次全量重来)"]
    CP --> VM["Stackful VM"]
    S -.->|"独立 827 行 token 流格式化器 + 保行数拐杖"| FMT["mora fmt (formatting.rs)"]
```

### 2.1 结构性硬阻断：解析入口即降级 + `lower_program` 逆向重入前端
1. [src/parser_v3/mod.rs:307-328](file:///d:/Github/mora-lang/src/parser_v3/mod.rs#L307-L328) 中 `ParserV3::compile(source)` 本身直接调用 `lower_program` 返回 `(ControlProgram, Vec<MirWitness>)`。任何调用者拿到的 SSA 天生无类型，`typeck` 只能事后审计、永远无法事前驱动 lowering（连 [parsed_doc_v3.rs:19](file:///d:/Github/mora-lang/src/lsp/providers/parsed_doc_v3.rs#L19) 都在跑完无类型 SSA 后直接丢弃），直接硬阻断 P6-4（`trait out`）、P6-5（编译期 `einsum`）与 P6-3D（`fin<N>` 擦除）。
2. 正因为 `lower_program` 跑在 `typeck` 之前，[src/mir/control/lower.rs:101-131](file:///d:/Github/mora-lang/src/mir/control/lower.rs#L101-L131) 与 [lower.rs:260-266](file:///d:/Github/mora-lang/src/mir/control/lower.rs#L260-L266) 不得不在 lowering 期间遇到 `Import(path)` 时**两次逆向重入前端**（`resolve_std_module` + `ParserV3::parse_witnesses`），只为重新扫描 `std` 结构体字段布局与任务返回名义类型——而 [src/typeck/imports.rs](file:///d:/Github/mora-lang/src/typeck/imports.rs#L25-L37) 早已完整解析了全部 `std`/文件/虚拟导入模块的 `struct_defs`。

### 2.2 `src/typeck/` 中 `Span` 容器的精确清单（4 张持久侧表 + 2 个诊断日志）

| 分类 | 位置 | 字段与类型 | 处置策略（Stage B） |
|---|---|---|---|
| **持久侧表 ①** | [src/typeck/hm/mod.rs:145](file:///d:/Github/mora-lang/src/typeck/hm/mod.rs#L145) | `HMInference::closure_param_specs: HashMap<Span, FnParamSpec>` | **必迁 `NodeId`**：移入 `TypeckResults::closure_param_specs` |
| **持久侧表 ②** | [src/typeck/hm/mod.rs:159](file:///d:/Github/mora-lang/src/typeck/hm/mod.rs#L159) | `HMInference::closure_rows: HashMap<Span, EffectRow>` | **必迁 `NodeId`**：移入 `TypeckResults::expr_effects` |
| **持久侧表 ③** | [src/typeck/hm/mod.rs:171](file:///d:/Github/mora-lang/src/typeck/hm/mod.rs#L171) | `HMInference::inferred_spans: HashMap<Span, Type>` | **必迁 `NodeId`**：移入 `TypeckResults::expr_types` |
| **持久侧表 ④** | [src/typeck/check_mir.rs:42](file:///d:/Github/mora-lang/src/typeck/check_mir.rs#L42) | `InferredProgramInfo::span_types: HashMap<Span, Type>` | **必迁 `NodeId`**：收敛至 `TypeckResults::expr_types` |
| **诊断日志 ①** | [src/typeck/hm/mod.rs:173](file:///d:/Github/mora-lang/src/typeck/hm/mod.rs#L173) | `HMInference::recorded_bindings: Vec<(Span, String, Type)>` | **保留作声明序日志**（不作身份键，顺手附带 `NodeId`） |
| **诊断日志 ②** | [src/typeck/check_mir.rs:43](file:///d:/Github/mora-lang/src/typeck/check_mir.rs#L43) | `InferredProgramInfo::bindings: Vec<(Span, String, Type)>` | **保留作诊断/补全导出** |

### 2.3 GPU `SharedBoundsProofs` 的 `#[derive(Clone)]` 静默降级陷阱与双次降级
- [src/typeck/hm/kernel_bounds.rs:96-100](file:///d:/Github/mora-lang/src/typeck/hm/kernel_bounds.rs#L96-L100) 以节点内存地址（`std::ptr::from_ref(stmt) as usize`）为键且派生了 `#[derive(Clone)]`。虽有 `'a` 保内存安全，但一旦 `KernelProgram` 被克隆或反序列化，节点地址全变，查表全落空并**静默降级为 `NeedsRuntimeGuard`**——已证明免守卫的 kernel 性能无声归零而零告警；`'a` 同时阻断持久化缓存，导致 `KernelDef` 在 `infer_kernel_def` 与 `lower.rs` 被重复降级两次。

### 2.4 LSP 零缓存全量重算 + `formatting.rs` 保行数拐杖
- [src/lsp/server.rs:241](file:///d:/Github/mora-lang/src/lsp/server.rs#L241) 实际发送 `textDocumentSync.change = 1`（Full）；`DocumentState` 无任何树或类型缓存，46 处 provider 调用每次全量重跑 parse + 13,400 行 HM（`infer.rs` 6,436 + `mod.rs` 3,469 + `stage3c.rs` 3,506）。
- [src/lsp/providers/formatting.rs](file:///d:/Github/mora-lang/src/lsp/providers/formatting.rs)（827 行）是 token 流格式化器，靠“输出换行数 == 输入换行数”撑起区间切片，且该拐杖被多条测试钉死在 [tests/lsp_formatting_fidelity.rs](file:///d:/Github/mora-lang/tests/lsp_formatting_fidelity.rs)。

---

## 3. 目标架构与锁死公开签名（三棵正交树 + 单一执行管线）

```mermaid
flowchart LR
    Src["Source (.mora)"] --> RP["Resilient Incremental Parser"]
    RP --> CST["Tree 1: Red-Green CST (src/syntax/)\nArc<GreenNode> + 增量子树复用"]
    CST --> FMT["mora fmt (CST 语义格式化)"]

    CST --> LowerH["CST → HIR + 卫生宏展开\n(!Clone, 私有 NodeIdGen, ExpansionTable)"]
    LowerH --> HIR["Tree 2: Owned HirProgram (src/hir/)\nstmts: Vec<HirStmt> + 外部 NodeIdGen + expansions + macro_scopes"]

    HIR -->|"LSP 路径（按引用借用，允部分结果）"| ELSP["elaborate_for_lsp(&HirProgram)\n→ AnalysisSnapshot"]
    CST --> Cache["LSP CachedDocumentTree\n(cst + hir + snapshot 原子缓存)"]
    HIR --> Cache
    ELSP --> Cache
    Cache --> LSP["mora-lsp 只读 Provider\n(hover/completion: 0 parse / 0 elaborate)"]

    HIR -->|"编译路径（按值消费，0错才产出）"| EComp["elaborate(HirProgram)\n→ Result<TypedHirProgram, Vec<TypeError>>"]
    EComp --> THIR["TypedHirProgram { hir, tables }\n(含 imported struct_defs / compiled_kernels)"]
    THIR --> LowerSSA["mir::control::lower_program(&TypedHirProgram)\n纯单向、零前端重入!"]
    LowerSSA --> CP["ControlProgram (SSA CFG + FBIP + MORABC02 v4)"]
    CP --> VM["Stackful VM (唯一执行管线)"]

    EComp --> KIR["Tree 3: KernelProgram (src/common/kernel_ir.rs)\n所有权树 + SharedSiteId"]
    KIR --> KB["SharedBoundsProofs (值语义 HashMap<SharedSiteId, Safety>)"]
    KB --> GPU["PTX / SPIR-V / MSL / CPU"]
```

---

### 3.1 Tree 3（Stage A）— GPU `KernelProgram` 值语义站点身份

```rust
// src/common/kernel_ir.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SharedSiteId(pub u32);
// KernelStmt::StoreShared { site_id: SharedSiteId, shared_idx, index, value }
// KernelExpr::LoadShared  { site_id: SharedSiteId, shared_idx, index, elem_ty }

// src/typeck/hm/kernel_bounds.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SharedBoundsProofs {
    sites: HashMap<SharedSiteId, SharedAccessSafety>, // 无 'a，无 *const 指针键
}
```
- `KernelProgram::encode_bytes` / `decode_bytes` 序列化 `site_id: u32`，并在解码端校验 `SharedSiteId` 全局唯一性（重复即拒收畸形字节码）。
- 彻底根除 `SharedBoundsProofs` `#[derive(Clone)]` 静默降级陷阱：克隆 `KernelProgram` 或经过 `MORABC02` v4 字节码往返后，`SharedSiteId` 100% 稳定命中，绝不静默回落 `NeedsRuntimeGuard`；未知/篡改 `SharedSiteId` 在 debug/release 下统一 fail-closed。
- 沿用 [codec.rs](file:///d:/Github/mora-lang/src/mir/control/codec.rs#L26-L33) 魔数 `MORABC02`，直接递增 `BYTECODE_VERSION: 3 → 4`（拒绝 v3 产物，零旧格式解码桥）。

#### 3.1.1 `MORABC02` 字节码版本表（三份路线文档的唯一真值）

`encode_package` 的载荷范围实测为：魔数 + `BYTECODE_VERSION` + `opt_level` + 入口 `ControlProgram` + 模块程序表 + FNV-1a 校验和（[codec.rs:2676-2697](file:///d:/Github/mora-lang/src/mir/control/codec.rs#L2676-L2697)）。`codec.rs` 中不存在 `Type` / `TraitInfo` / 声明表的编码路径，因此只有真正改变载荷的阶段才升版本：

| 版本 | 引入阶段 | 载荷变化 | 是否必须升版 |
|---|---|---|---|
| `v3` | P6-1（`80fdee7`） | 基线 | — |
| `v4` | **Tree Stage A** | `KernelProgram` 内 `StoreShared` / `LoadShared` 新增 `site_id: u32` | **必须**（已实测：`ControlInst::RegisterKernel { program }` 把 `KernelProgram` 编入载荷） |
| `v5` | **P7 / E-2** | `encode_builtin_fn_id` 新增内建 tag（当前 `0..=53` 共 54 个，显式 `u8` 表、无兜底分支） | **必须**（新 tag 不升版本时，旧加载器会以 `invalid BuiltinFnId tag` 归为「corrupt」，而非「版本不兼容」） |
| 不升版 | **P6-3C/D**（`where` + `fin<N>`） | 无 | 否：`fin<N>` 为零开销擦除，只存在于 typeck |
| 不升版 | **P6-4**（`out` 参数） | 无（HM 期静态消解，不新增指令） | 否；若改为动态分派指令，必须登记 `v5` 并前移 |

强制规则：

1. `BYTECODE_VERSION` 是**唯一**版本标量；任何载荷变更必须递增并在本表登记，禁止只在阶段性文档中单独声明「递增」。
2. 新增 `BuiltinFnId` 必须**追加**编号（不复用、不插入），且必须与版本递增同时完成；禁止只追加 tag 而不升版本。
3. `.morac` / `mora build` 产物不跨版本兼容（`decode_package` 在解码前直接拒绝），与本表一一对应。

---

### 3.2 Tree 2（Stage B）— 锁死单树 `HirProgram` + `TypeckResults` + 严格双输出通道

> **Stage B 完成状态（v0.113.0 C2d，2026-11-29）**：HirProgram 所有权树、NodeId 身份、
> HirSpan 溯源、MacroScopeSet 卫生作用域、TypeckResults 侧表（src/hir/results.rs）、
> TypedHirProgram 与 lower_typed 全部落地并接入唯一管线；hir_hm 已由单文件拆为
> mod/api/env/prescan/signature/stmt/expr/{mod,control,call,builtin}/pattern/method_dispatch/
> diagnostics/effect_row/type_util/tests 共 16 个文件（纯移动，行为不变）；旧 hm/ 目录已删除。

#### 3.2.1 身份、嵌套展开溯源、卫生作用域与私有分配器
```rust
// src/hir/id.rs

/// 唯一节点身份：内部 NonZeroU32 私有，仅允许由 NodeIdGen::alloc() 构造！
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(NonZeroU32);

/// 单调不可逆的 NodeId 分配器：私有计数 + 显式 !Clone / !Copy！
#[derive(Debug)]
pub struct NodeIdGen {
    next: u32, // 私有：外部无法篡改、回退或分叉序列
}
impl NodeIdGen {
    pub(crate) fn new() -> Self { Self { next: 1 } }
    pub fn alloc(&mut self) -> NodeId {
        let id = NonZeroU32::new(self.next).expect("NodeId exhausted (> u32::MAX)");
        self.next = self.next.checked_add(1).expect("NodeId u32 overflow");
        NodeId(id)
    }
}

/// 嵌套宏展开链帧 ID 与展开表（支持任意深度 A -> B -> C 宏展开回溯；非宏节点零堆分配！）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExpansionId(NonZeroU32);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpansionFrame {
    pub call_site: Span,             // 本次宏调用位置
    pub def_site: Span,              // 宏模板定义位置
    pub macro_name: String,          // 宏名
    pub parent: Option<ExpansionId>, // 外层展开帧（构成完整展开回溯链）
}

#[derive(Debug, Default)]
pub struct ExpansionTable {
    frames: Vec<ExpansionFrame>,
}
impl ExpansionTable {
    pub fn push(&mut self, frame: ExpansionFrame) -> ExpansionId { /* 1-based */ }
    pub fn get(&self, id: ExpansionId) -> &ExpansionFrame { /* ... */ }
    pub fn backtrace(&self, id: ExpansionId) -> impl Iterator<Item = &ExpansionFrame> { /* 沿 parent 回溯 */ }
}

/// 挂在每个 HIR 节点上的轻量化溯源标记（Copy，无每节点 Vec 堆开销）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HirSpan {
    pub span: Span,                     // 当前节点源码位置
    pub expansion: Option<ExpansionId>, // None = 源码直写；Some(id) = 任意深度宏展开链
}

/// P6-5 卫生宏作用域 ID：每次宏展开分配一个，单调递增、不可复用
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MacroScopeId(NonZeroU32);

/// 卫生宏作用域栈：全局驻留，节点只保存一个 `Copy` 句柄；嵌套由表内 parent 链表达
#[derive(Debug, Default)]
pub struct MacroScopeTable {
    parents: Vec<Option<MacroScopeId>>, // 下标 +1 即 MacroScopeId
}

/// 节点级宏作用域集：`None` = 空集（源码直写，不参与卫生比较）。
/// 成员判定沿 `MacroScopeTable` 的 parent 链上溯，而非比较裸标识符文本。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MacroScopeSet(Option<MacroScopeId>);

/// HIR 表达式节点：身份 + 溯源 + 卫生作用域 + 结构形状（不内嵌任何类型信息）
pub struct HirExpr {
    pub id: NodeId,
    pub span: HirSpan,
    pub scopes: MacroScopeSet,
    pub kind: HirExprKind,
}

/// HIR 语句/声明节点：与 `HirExpr` 同构的身份、溯源与作用域字段
pub struct HirStmt {
    pub id: NodeId,
    pub span: HirSpan,
    pub scopes: MacroScopeSet,
    pub kind: HirStmtKind,
}
```

**`HirSpan` 语义（锁定）**：

1. `span` = **该节点文本自身所在位置**：源码节点取源码位置，宏模板内节点取模板位置。诊断主位置取 `span`，因此错误总能指到真正出错的 token（可落在宏体内）。
2. `expansion` = `None` 表示源码直写；`Some(id)` 表示来自某次展开。调用点由 `ExpansionTable::backtrace(id)` 由外向内给出，用于「in macro `name` expanded at …」备注与 go-to-definition 的调用点回跳。
3. `documentSymbol` / `rename` / 引用查找只处理 `expansion == None` 的节点：宏内标识符带卫生作用域，不按裸名暴露。
4. 约束：宏模板不可跨文件导入（[imports.rs](file:///d:/Github/mora-lang/src/typeck/imports.rs) 不处理 `macro`），故 `Span { line, column }` 足以区分模板与调用点。若日后放开跨文件导入，`Span` 必须先加 `SourceId`，否则跨文件 `def_site` 不可分辨。


#### 3.2.2 单树 `HirProgram`、侧表 `TypeckResults`、与编译/LSP 双通道分离（彻底解决阻塞项 1 & 2）
```rust
// src/hir/mod.rs —— 唯一 HIR 所有权树：字段名与类型严格一致，显式禁止 impl Clone！
pub struct HirProgram {
    pub stmts: Vec<HirStmt>,           // 顶层语句/声明（字段名 stmts 与元素类型 HirStmt 严格对齐）
    pub expansions: ExpansionTable,    // 宏展开链溯源表（非宏程序为空）
    pub macro_scopes: MacroScopeTable, // P6-5 卫生作用域栈（非宏程序为空表）
}
// 分配器不属于树：HirProgram 无法自行铸造 NodeId，§0.5 #5 由此由「构造不出」承担，
// 而不是靠运行期 `verify_unique_node_ids` 事后补救（该门禁仍保留作为纵深防线）。
pub struct NodeIdGen { next: u32 }     // 无 Clone/Copy；NodeId 字段私有，只能由 alloc() 产出
impl NodeIdGen {
    pub fn new() -> Self;
    pub fn alloc(&mut self) -> NodeId;
}
impl HirProgram {
    pub fn push_expansion(&mut self, frame: ExpansionFrame) -> ExpansionId { self.expansions.push(frame) }
}

/// 唯一合法的子树复制原语：自由函数。`expr` 只被不可变借用，分配器与两张表是彼此
/// 不相交的可变借用，因此同一模板可被实例化任意次。若改写成 `&mut self` 方法，
/// rustc 直接报 E0502（模板在被 `&mut self` 借用期间仍被 `&HirExpr` 借用），
/// 且模板在一次分配后即被消费，无法第二次实例化。
pub fn clone_reidentified(
    expr: &HirExpr,
    ids: &mut NodeIdGen,
    expansions: &mut ExpansionTable,
    scopes: &mut MacroScopeTable,
    expansion: Option<ExpansionId>,
    add_scope: Option<MacroScopeId>,
) -> HirExpr;
// 注意：HirProgram / HirStmt / HirExpr / HirParam 均显式不实现 std::clone::Clone！

// src/typeck/results.rs —— 所有静态分析结果集中在侧表，按唯一 NodeId 索引
pub struct TypeckResults {
    // 原 4 张 Span HashMap 侧表全部迁至 NodeId：
    pub expr_types: HashMap<NodeId, Type>,
    pub expr_effects: HashMap<NodeId, EffectRow>,
    pub closure_param_specs: HashMap<NodeId, FnParamSpec>,
    // 下游 AI-native lowering 所需的全部静态信息（彻底消除 lower.rs 对前端的重入！）：
    /// 本地 + 全部递归导入模块（std / 文件 / virtual_modules）的合并结构体定义，
    /// 由 elaborate 通过 imports::collect_imported_symbols 一次性解析写入；
    /// lower_program 直接消费，彻底删除 lower.rs 中的 scan_imported_struct_meta 与两次 std 重解析！
    pub struct_defs: HashMap<String, StructTypeDef>,
    /// **不变量（编译期强制，已落地 `p6_duplicate_nominal_types`）**：同一编译单元内名义类型名
    /// （`struct`/`enum`/`trait` 共用同一命名空间）全局唯一；重复声明由
    /// `TypeError::DuplicateNominalType` 在 typeck 期拒绝，禁止 `HashMap` 后写覆盖
    /// （否则 lowering 会按被覆盖后的布局分配全局与字段）。跨模块合并需同时记录来源
    /// （`origin`）以区分「菱形导入」与「真实冲突」。
    pub fn_return_types: HashMap<String, Type>,               // 本地 + 导入 task 返回类型
    pub method_resolutions: HashMap<NodeId, ResolvedTarget>,  // 直通 P6-4 trait out / inherent impl
    pub einsum_plans: HashMap<NodeId, EinsumPlan>,            // 直通 P6-5 编译期 einsum 收缩计划
    pub compiled_kernels: HashMap<NodeId, VerifiedKernel>,    // GPU kernel 单次降级 + 值语义证明表
    // LSP / 诊断导出：
    pub env_types: HashMap<String, Type>,
    pub bindings: Vec<(NodeId, Span, String, Type)>,          // 保留原 2 个诊断/声明序日志语义
}

// 通道 A（编译专用）：仅 0 错误时构造，私有字段锁定 (hir, tables) 不可拆解篡改，'static 可直接嵌入 CompiledProgram
pub struct TypedHirProgram {
    hir: HirProgram,
    tables: TypeckResults,
}
impl TypedHirProgram {
    pub fn hir(&self) -> &HirProgram { &self.hir }
    pub fn tables(&self) -> &TypeckResults { &self.tables }
    pub fn type_of(&self, id: NodeId) -> Option<&Type> { self.tables.expr_types.get(&id) }
    pub fn effect_of(&self, id: NodeId) -> Option<&EffectRow> { self.tables.expr_effects.get(&id) }
    pub fn kernel_of(&self, id: NodeId) -> Option<&VerifiedKernel> { self.tables.compiled_kernels.get(&id) }
}

// 通道 B（LSP/诊断专用）：按引用借用 &HirProgram，允许部分结果，与 TypedHirProgram 类型严格隔离（编译期不可传给 lower_program！）
pub struct AnalysisSnapshot {
    pub results: TypeckResults,
    pub diagnostics: Vec<TypeError>,
}

// 顶层编译产物（明确定义 CompiledProgram）
pub struct CompiledProgram {
    pub typed_hir: TypedHirProgram, // 经 elaborate 验证的完整 HIR + 侧表
    pub control: ControlProgram,    // 经 verify_program + optimize_program 的唯一执行管线 SSA IR
    // 修订（单一 cutover 阶段）：入口之外预编译的传递模块程序表，与 CompiledPackage.modules 同义，
    // 使 compile_source 一次返回 mora build 打包所需全部载荷（权威契约见 docs/core-kernel-contract.md §3）。
    pub modules: BTreeMap<String, ControlProgram>,
}

// 锁死的单向因果公开管线签名（彻底废除返回 ControlProgram 的 ParserV3::compile）
pub fn parse_hir(source: &str, ids: &mut NodeIdGen) -> Result<HirProgram, Vec<HirLowerError>>;
pub struct HirLowerError { pub span: Option<Span>, pub message: String }
// 宏展开阶段（D1 已决策，见 docs/decisions/macro-expansion-phase.md）：
// 当前宏为运行期宏调用，parse_hir 不做展开；编译期卫生宏是整个 P6-5 计划项，
// 不在本阶段锁死签名内（src/ 不出现其实现）。
pub fn elaborate(hir: HirProgram, modules: Option<&VirtualModules>) -> Result<TypedHirProgram, Vec<TypeError>>;
pub fn elaborate_for_lsp(hir: &HirProgram, modules: Option<&VirtualModules>) -> AnalysisSnapshot;
pub fn lower_typed(typed: &TypedHirProgram, results: &TypeckResults) -> MoraResult<ControlProgram>; // 纯单向，零解析器/std 重入！与过渡期吃 &[MirWitness] 的 lower_program 区分
pub fn compile_source(
    source: &str,
    modules: Option<&VirtualModules>,
    opt: OptLevel,
) -> MoraResult<CompiledProgram>;
```

#### 3.2.3 `!Clone` 迁移量化面与分级处理规范（彻底解决阻塞项 4）
- **实测迁移规模**：全仓共 `1,793` 处 `.clone()`，其中 8 个主要 witness 消费文件合计 **`534` 处**（`infer.rs` 172、`hm/mod.rs` 138、`stage3c.rs` 119、`lower.rs` 41、`kernel_compiler.rs` 28、`kernel_bounds.rs` 23、`check_mir.rs` 10、`parsed_doc_v3.rs` 3），绝大部分是 `Type`/`String`/`Span`/`EffectRow`，但涉及 `MirWitness`/`WitnessParam` 等 HIR 子树克隆的每一处都必须由编译器逐一报错显式判定，而非机械重命名。
- **Stage B 强制迁移优先级规则**：
  1. **优先级 1（首选）— 改为借用 `&HirExpr` / `&[HirParam]`、所有权 move 或抽离轻量元数据**：例如参数签名检查只需轻量 `ParamSigMeta { name, type_hint, has_default }`，绝不克隆默认参数表达式体；
  2. **优先级 2 — 改结构消除重复消费**：通过 `TypeckResults` 侧表（如 `compiled_kernels[node_id]`、`struct_defs`）替代跨阶段重复构造或拷贝子树；
  3. **优先级 3（严格受限）— 自由函数 `clone_reidentified`**：**仅允许在 `expand_hir_macros`（宏模板实例化，P6-5 计划项，见 ADR-macro-expansion-phase）中使用**；`src/typeck/` 与 `src/mir/control/lower.rs` 中禁止调用（严格 **0 处**）。
- **防线双保险**：编译期 `!Clone` + 私有 `NodeIdGen` 之外，`elaborate` / `elaborate_for_lsp` 入口继续保留 O(N) 显式堆栈 `verify_unique_node_ids(&HirProgram)` 纵深防线；P6-5 的 `expand_hir_macros` 必测“同 `Span` 多 `NodeId` 零碰撞”与“多次展开全局 `NodeId` 严格无重复（含重复 ID 负测试必拒收）”（验收清单见 ADR-macro-expansion-phase）。

---

### 3.3 Tree 1（Stage C）— 增量 Red-Green CST + LSP 原子全栈缓存 + 真语义格式化

#### 3.3.1 原子化 LSP 文档缓存（彻底解决阻塞项 3）
只缓存 CST 不缓存 HIR 与 `AnalysisSnapshot`，则每次 hover/completion 仍会全量重跑 13,400 行 HM。Stage C 锁死 `DocumentState` 的原子缓存单元：

```rust
// src/lsp/server.rs
pub struct CachedDocumentTree {
    cst: Arc<GreenNode>,                // 私有：与 hir / snapshot 严格同版本原子刷新
    hir: Option<HirProgram>,            // 容错提取（空文档或致命损坏时为 None）
    snapshot: Option<AnalysisSnapshot>, // 由 elaborate_for_lsp(&hir) 按引用产出，绝非 TypedHirProgram
}

pub struct DocumentState {
    pub uri: String,
    pub text: String,
    pub version: i64,
    pub tree: CachedDocumentTree,       // 仅在 didOpen / didChange 时原子重建！
}
```
- **同步与重解析协议**：修复 [src/lsp/server.rs:241](file:///d:/Github/mora-lang/src/lsp/server.rs#L241) 为 **`textDocumentSync.change = 2`（Incremental）**（兼容无 `range` 全量包）；`didChange` 调用 `incremental_reparse(&old_cst, edit)` 仅重解析脏顶层单元并按 `Arc::clone` 复用未改动兄弟子树，随后原子刷新一次 `hir` 与 `snapshot`。
- **只读 Provider 零重算**：`hover`、`completion`、`definition`、`references`、`rename`、`documentSymbol`、`semanticTokens`、`foldingRange` 全部直接借用 `&doc.tree`，**单次请求内 parse / HIR 构造 / `elaborate_for_lsp` 调用次数严格为 `0`**。

#### 3.3.2 退役 `formatting.rs` 与显式废除「保行数」拐杖测试清单
删除 827 行 [src/lsp/providers/formatting.rs](file:///d:/Github/mora-lang/src/lsp/providers/formatting.rs)，启用基于 CST 的语义格式化器 `src/syntax/format.rs`（`rangeFormatting` 直接定位覆盖请求范围的最小 CST 子树做范围替换），并按 `AGENTS.md` §3 同步更新 [tests/lsp_formatting_fidelity.rs](file:///d:/Github/mora-lang/tests/lsp_formatting_fidelity.rs)：

| 旧测试与行号 | 废除的“保行数”拐杖断言 | Stage C 重写后的新断言 |
|---|---|---|
| [lsp_formatting_fidelity.rs:395](file:///d:/Github/mora-lang/tests/lsp_formatting_fidelity.rs#L395) `d202_formatting_preserves_line_count` | `f.matches('\n').count() == src.matches('\n').count()` | **重写为 `cst_formatting_idempotence_and_semantic_equivalence`**：幂等 `fmt(fmt(s)) == fmt(s)` + 空行规范化 + 全注释零丢失 + HIR/运行语义等价。 |
| [lsp_formatting_fidelity.rs:420](file:///d:/Github/mora-lang/tests/lsp_formatting_fidelity.rs#L420) `d202_blank_lines_stay_in_place` | `s.len() == g.len()` 与逐行下标对齐 | **重写为 `cst_formatting_preserves_logical_blank_separators`**：逻辑分隔空行保留（不绑死行下标）。 |
| [lsp_formatting_fidelity.rs:547](file:///d:/Github/mora-lang/tests/lsp_formatting_fidelity.rs#L547) `d210_line_count_preserved_with_escapes` | 用总行数不变间接检测 `\n` 转义 | **重写为 `d210_escaped_strings_preserved_and_idempotent`**：直接校验字符串字面量保留 `"x\ny"`、无裸控制字符、幂等、语义等价。 |
| [lsp_formatting_fidelity.rs:258](file:///d:/Github/mora-lang/tests/lsp_formatting_fidelity.rs#L258) `assert_edit_is_self_consistent` 及 D203 range 组（`L563, L607, L628, L644, L660, L700`） | `got_lines.len() == src_lines.len()` 与区间外行号对齐 | **升级为真正的 LSP 协议不变式**：`edit.range.start` 之前前缀与 `edit.range.end` 之后后缀**逐字节不变**、无注释丢失、无区间外语句重复/丢失、应用后语法合法且语义等价、二次格式化幂等。 |

---

## 4. 分阶段实施路线与硬验收清单（每阶段独立闭环、零兼容层）

| 阶段 | 状态 | 核心交付 | 不兼容变更（零兼容层） | 硬性验收门禁 |
|---|---|---|---|---|
| **前置文档校准** | ✅ 已提交（`7a4f92e`） | 8 份现行文档对齐新标准；`rustc 1.100.0`。 | 仅文档。 | 5 套规范/README 守卫测试 23/23 全通过。 |
| **Stage A**（收口 P6-3B 静默降级陷阱） | ✅ **已落地**（`SharedSiteId` + 值语义证明表 + `MORABC02` v4；新增 3 项单测） | 1. `StoreShared`/`LoadShared` 加 `SharedSiteId(u32)`；<br>2. `SharedBoundsProofs` 去 `'a` 与 `*const`；<br>3. `codec.rs` 升 `BYTECODE_VERSION: 3 → 4`。 | `MORABC02` 版本 `3 → 4`（拒收 v3，零兼容桥）；`decode_bytes` 校验 `SharedSiteId` 唯一性。 | 1. **克隆/反序列化不得静默降级断言**：`program.clone()` + `proofs.clone()` 与字节码往返后 `ProvenInBounds` 100% 保持、三 GPU 后端仍免守卫；<br>2. 未知 `SharedSiteId` fail-closed；<br>3. `rustc 1.100.0` 下全仓 `fmt`/`clippy`/测试全绿。 |
| **Stage B**（根治阶段倒置，解锁 P6-3C/4/5） | 🔨 **cutover 阶段（进行中）**：B1 ✅ 身份/溯源/卫生作用域/节点树（20k 层析构安全）；B2a ✅ 借用遍历器 + `clone_reidentified`（20k 层克隆安全）；B2b-1 ✅ CST 类型语法解析器（1704 个注解零 Unknown）；B2b-2a ✅ 字面量解码；B2b-2b ✅ CST→HIR 全量翻译（全仓零错误）；B3-1 ✅ `NominalRegistry`（成因追踪）；B3-2 ✅ `TypeckResults`；B3-3 ✅ 跨模块名义冲突升为类型错误；B4-1 ✅ `TypedHirProgram` + `AnalysisSnapshot`；B3-4 前置 ✅ `SpanIndex`（实测 18% 位置歧义 → 迁移必须由检查器直产 `NodeId`）。**计划修订（单一 cutover，取消多阶段共存）**：B5（elaborate 取代 witness 检查）与 B6（lower_typed + 删除旧栈）合并为当前 cutover 阶段；旧前端栈（parser_v3 / mir::witness / check_mir / typeck::hm / hir_check / dispatch / parsed_doc_v3）与迁移期对照门禁测试在本阶段内全部删除，不再保留后续阶段。 | 1. `src/hir/`：`HirProgram { stmts, expansions, macro_scopes }`（**无内嵌分配器**）+ 外部 `NodeIdGen` + `HirSpan` + 私有 `NodeId` + `!Clone` + `clone_reidentified` 自由函数；<br>2. `TypeckResults`（迁 4 张 `Span` 侧表 + 合并 `struct_defs`/`compiled_kernels`，消除 `lower.rs` 两次 std 重解析）；<br>3. 严格拆离 `elaborate -> Result<TypedHirProgram, _>` 与 `elaborate_for_lsp(&HirProgram) -> AnalysisSnapshot`，定义 `CompiledProgram`；<br>4. 删 `MirWitness` 与 `ParserV3::compile` 倒置入口。 | 删 `src/mir/witness.rs` 与 `ParserV3::compile`；`src/`（1,242 处）+ `tests/`（290 处）一次性迁移至新编译入口。用户 `.mora` 源码 100% 兼容。 | 1. **`.clone()` 调用点全量分类清零验收**：534 处 witness 消费文件 `.clone()` 经逐一分类处理（借用/Move > 侧表去重 > `clone_reidentified`，`typeck/` 与 `lower.rs` 中 `clone_reidentified` 严格 0 处）；<br>2. **双向 `NodeId` 唯一性测试**（同 `Span` 多节点零碰撞 + 多次展开全局无重复 + 重复 ID 负测试必拒收）；<br>3. **零前端重入验证**：`lower.rs` 0 处 `resolve_std_module` / parser 调用；<br>4. **名义类型唯一性**：`struct`/`enum`/`trait` 同名重复在 typeck 期报 `DuplicateNominalType`（含跨模块来源区分）；<br>5. 20,000 层深链 O(1) 栈析构；全仓 CI 全绿。 |
| **Stage C**（增量 CST + 原子 LSP 缓存 + 真语义格式化） | ✅ **已落地（C1–C4）**：C1 无损词法+绿/红树、C2 容错解析器（全仓零 `ErrorNode`）、C3 CST 格式化器（退役 827 行 token 流实现）、C4 `incremental_reparse` + `textDocumentSync=2` + CST 缓存 | 1. `src/syntax/`：Red-Green CST + `incremental_reparse`；<br>2. 前端切换 `Source → CST → HIR`；<br>3. LSP `textDocumentSync.change = 2` + `DocumentState` 原子缓存 `CachedDocumentTree { cst, hir, snapshot }`；<br>4. CST 版 `mora fmt` 取代 `formatting.rs`。 | 删除 `src/lsp/providers/formatting.rs`；按 §3.3.2 显式清单重写 `lsp_formatting_fidelity.rs` 废除“保行数”拐杖。 | 1. 全仓 `.mora` `cst.to_text() == src` 无损测试；<br>2. **增量重解析复用验收**：200-item 文件单点编辑后 `incremental_root == full_parse(new_src)` 且 ≥ 99% 未改动顶层 `GreenNode` 满足 `Arc::ptr_eq`；<br>3. **LSP 零重算计数器验收**：单次 `hover` / `completion` / `definition` / `documentSymbol` 请求期间 `parse_count`、`hir_build_count`、`elaborate_count` 增量均严格为 **`0`**；<br>4. 未闭合语法 LSP 不瘫痪；格式化幂等 + 注释不丢 + 语义等价 + range 前后缀逐字节不变。 |

---

## 5. `AGENTS.md` §0.5 实施前自检清单

- [x] **能否从底层原语（`SharedSiteId`、私有 `!Clone` `NodeIdGen`、`HirSpan + ExpansionTable`、单树 `!Clone` `HirProgram` + `TypeckResults` + 双通道 `TypedHirProgram`/`AnalysisSnapshot`、增量 Red-Green CST + `CachedDocumentTree`）推导完整语义？** 是。
- [x] **能否在不做兼容层的前提下迁移全部调用点？** 是（零 `MirWitness` 双轨、零 v3 字节码桥、零旧 token 格式化器、零 `lower.rs` 前端重入）。
- [x] **是否覆盖完整状态（跨模块 `std`/文件导入结构体布局、嵌套宏展开链、LSP 并发只读零重算、克隆不静默降级、未知 ID fail-closed、1 MiB 栈安全）？** 是。
- [x] **是否严格遵守“单一执行管线”与 AI-native 静态类型语言定位？** 是。
- [x] **是否提供编译期类型系统级保证？** 是（所有权树与不可变 `Arc` 红绿树编译期无环/单父；私有 `NodeId` + 私有 `!Clone` `NodeIdGen` + `!Clone` HIR 编译期防 ID 重复；`TypedHirProgram` 与 `AnalysisSnapshot` 类型隔离编译期阻断 lowering 消费未过检/部分结果）。
- [x] **是否严格零外部依赖？** 是（`Cargo.lock == 1`）。

---

## 6. 最终开工拍板确认

以上 v4 已把 4 项阻塞签名问题与 3 项次要结构隐患在动工前固定。按 `AGENTS.md` §0.4 判据（工作量取「长远正确」、时间取「地基优先」、兼容取「直接迁移」），执行顺序**已定**，不再作为待选项：

**Stage A → P7/E-1 → Stage C → Stage B → P6-3C/D → P6-4 → P6-5 → E-2…**

1. **Stage A 先行**：范围独立（`KernelProgram` + `codec` + `kernel_bounds`），且已实测证明字节码必须升 `v4`。
2. **E-1 ✅ 已落地**：零前端耦合、零字节码变更，`reactor.rs` 实测 8 处 `1ms` 轮询已全部替换为 `io_driver` 原生就绪等待（epoll / kqueue / WSAPoll，三平台 `cargo check --lib --target` 通过）。
3. **Stage C 先于 Stage B**：`parser_v3` 无 AST 中间层（[syntax.rs](file:///d:/Github/mora-lang/src/parser_v3/syntax.rs#L3) 自述「零 AST 中间层」）。先做 B 等于先把 5,637 行 token→`MirWitness` 生成器改成生成 HIR，到 Stage C 再整体替换 —— 同一份前端实现做两次，与 §6「扩展成本最小化」相反。代价是 P6-3C/D/4/5 推迟一个 CST 周期，符合「地基优先」。
4. **若 v0.113.0 里程碑不可推迟**：改选 `Stage A → Stage B → Stage C`，但必须在本表登记「Stage B 的 token→HIR 生成代码在 Stage C 被整体替换」为已知一次性成本，并接受 HIR 形状受过渡解析器影响。
