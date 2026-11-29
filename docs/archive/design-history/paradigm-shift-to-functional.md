# Mora 函数式改造：从「研究」到「路径」

> 把小众/冷门的函数式编程语言底层原理作为蓝本，
> 给 Mora 设计「AI-native scripting language」真正的函数式基因。

## 0. 诊断：函数式应该是 Mora 最契合的范式

Mora 的官方定位（`Cargo.toml:9`）：

> "An AI-native scripting language with streaming, tool calling,
> memory, routing, agent orchestration, and token budgeting"

这个定位里每一个动词，都对应函数式编程已经解决的难题：

| AI 需求 | 函数式解 |
|---------|---------|
| **确定性 + 可重放**（agent failure → 证据） | 纯函数 + immutable state |
| **token budget**（不能超支） | effect tracking + dependent types |
| **tool routing**（多个外部副作用） | algebraic effects + handlers |
| **streaming**（LLM token 流） | transducers / FRP |
| **side-effect 显式化**（什么会 fetch 网络） | effect system |

但当前 12.2% 的占比说明：Mora **名义上**支持函数式（HM 推断、闭包、`match`），
**骨子里**仍是 OOP 22.6% + 命令式 17.4% 的拼装体。

要把函数式占比从 12.2% 提升到 30%+，不能靠多写几个 `map`/`filter`。
需要**核心机制层面**的范式转移。

---

## 1. 推荐借鉴的四门语言（按杠杆比排序）

调研后，我对 22 门小众函数式语言做了分类。**真正契合 Mora 定位的 4 门**：

### 🥇 #1 Koka — 必须借鉴

**为什么第一**：Mora 的 `with { ai.chat, fs.read, db.query }` 块**本质上就是** effect handler，
Koka 的代数效应（algebraic effects）正是为此设计的语言原语。

**核心创新**（Haskell/OCaml 都没有的）：

- **效应行作为类型**（effect rows as types）：
  ```koka
  traverse : (xs : list<a>) -> yield<a> ()   // 函数签名携带效应类型
  ```
  编译器追踪函数执行了哪些效应，未被 handler 解释的效应 = 编译错误。

- **效应多态**（effect polymorphism）：
  ```koka
  inline fun traverse(xs, f)   // 适用于任何效应类型 e
  ```
  一次实现，所有 handler 复用。

- **handler 即一等函数**：`with { yield(x) -> resume(x+1) }` 可以作为参数传递，
  没有特殊的 handler 语法糖——它就是普通函数。

- **Perceus 引用计数 + 重用分析**（PLDI'21 distinguished paper）：
  纯函数式程序自动编译成**就地修改**——零 GC 也能跑出 FP 性能。
  Mora 的解释器正是 GC 密集型，Perceus 范式可借鉴。

- **async/await 是库函数**（非语言特性）：
  Koka 没有 async/await 关键字，async 是用户定义的 effect handler。
  Mora 已经走「同步解释器不引入 async runtime」的红线，**正好适合这条路径**。

**借鉴到 Mora 的具体方案**：

```mora
// 当前（隐式）：
with { model = "gpt-4", temperature = 0.7 }
  print(ai.chat("hello"))    // 副作用被藏起来
end

// 借鉴后（效应类型）：
with handler Effect : {Ai, Fs, Db} -> a
  let! resp = ai.chat(prompt)        // 编译期知道这个函数有 !Ai 效应
  print(resp)
end
//  编译错误：handler 没解释 Ai 效应
```

### 🥈 #2 Elm — 必须借鉴

**为什么第二**：Mora 的 agent loop 是「状态 + 事件 + 转换 + 渲染」，
Elm Architecture（TEA）正是为此而生的最简模型。

**核心创新**：

- **`Update` 是 `(Msg, Model) -> (Model, Cmd Msg)` 的纯函数**——所有副作用都是 `Cmd Msg` **数据**。
  运行时不直接执行 I/O，而是解释这个数据。这是「重放 agent」的唯一可行路径。
  Mora 的 record/replay 子系统正是为此而建，但目前 record 的是 HTTP 流量（粗粒度）；
  TEA 风格是从更细的 `Msg` 流重放。

- **`Cmd` 是非确定性列表**：`Cmd.none` | `batch [sendHttp req, generateId]`。
  每个 Cmd 都是可被调度的数据，**不是直接 I/O**。

- **`Subscriptions` 用于输入消息流**：WebSocket / 时钟 / 鼠标 → Msg 流。
  对应 Mora 的 LLM token 流 / tool 调用结果 / 用户输入。

- **「永远不会有运行时异常」**：`MaybeAge = Age Int | InvalidInput`，
  模式匹配强制穷举，**消除 `null`/`undefined`**。
  Mora 当前有 `Value::Nil`（对应 `null`）和 `Result<T, E>` 部分使用——可以进一步收敛。

- **编译器是教练**：错误消息友好、多语言、直接告诉如何修。

**借鉴到 Mora 的具体方案**：

```mora
// 当前（隐式）：
let response = ""
let mut conversation = []
fn step(msg) {
  conversation.push(msg)
  response = ai.chat(conversation)   // 直接 I/O
}

// 借鉴后（TEA）：
agent chat_session {
  model : Conversation
  cmd : Cmd Msg                      // 副作用列表（数据）
  update : Msg -> Model -> (Model, Cmd Msg)
}
// 每次运行都是 replayable：给定初始 Model + Msg 流 = 确定性结果
// record/replay 不再是 HTTP-level 流量记录，而是纯函数 + Msg 流
```

### 🥉 #3 Clojure — 必须借鉴

**为什么第三**：Mora 的解释器 environment 需要「不可变 + 高效更新 + 多版本共存」——
这正是 Clojure 的 HAMT（Hash Array Mapped Trie）+ 持久化数据结构的核心。

**核心创新**（连 Haskell 用户都会忽略的）：

- **Transducers**（核心洞察）：
  ```clojure
  (def xf (comp (filter odd?) (map inc) (take 5)))
  ```
  同一个 transducer `xf` 可以作用于：
  - vector `(into [] xf coll)`
  - lazy seq `(sequence xf coll)`
  - core.async channel `(chan 1 xf)`
  - Observable `(transduce xf … obs)`
  - **LLM token stream**

  **Mora 当前困境是每个 transport 都要重写一遍 filter/map/take**——transducer 一次实现全平台复用。

- **持久化数据结构（HAMT）**：`assoc-in env ["tokens"] 5` 返回新 env，
  O(log₃₂ N) ≈ 1 hop，**结构共享无复制**。**让 agent state 的 undo/redo 接近零成本**。

- **Software Transactional Memory（STM）**：`dosync (alter registry …)`。
  Mora 的 tool registry 跨多 agent 共享，STM 比锁干净。

- **`reduce` 三态 arity** `([init]) ([acc] finalize) ([acc input] step)`：
  early-termination + init + finalization 全部可表达。
  对应 Mora 的「取 N 个 token 或 N ms 截止」。

**借鉴到 Mora 的具体方案**：

```mora
// 当前（每个 transport 写一遍）：
let tokens = stream.filter(keep_non_empty).map(tokenize).take(budget)
let tokens_async = async_stream.filter(keep_non_empty).map(tokenize).take(budget)
let tokens_chan = channel.filter(keep_non_empty).map(tokenize).take(budget)

// 借鉴后（transducer 一次定义，全平台复用）：
def pipeline = comp(
  filter(keep_non_empty),
  map(tokenize),
  take_while(budget_left)
)
let tokens = transduce(pipeline, coll)         // sync
let tokens_async = transduce_async(pipeline)  // async
let tokens_chan = transduce_chan(pipeline)    // channel
```

### 🏅 #4 F# — 强烈推荐

**为什么第四**：F# 的 Computation Expressions (CE) 是 **Haskell `do` 之上的超集**——
它不仅能表达 monad，还能表达任意组合工作流；`and!` 提供 applicative 语义让并行副作用显式化。

**核心创新**：

- **CE 的 `and!`**（核心洞察）：
  ```fsharp
  async {
    let! ctx1 = rag.Search q       // 不阻塞
    and! ctx2 = llm.Embed q        // 同时跑（并行！）
    return merge ctx1 ctx2
  }
  ```
  编译器自动决定是 `BindNReturn` 还是 `MergeSources`。
  Mora 当前 LLM tool calls 是顺序的，`and!` 可让并行调用显式化。

- **单位量纲（Units of Measure）**：
  ```fsharp
  9.81<m/s^2> * 5<s> = 49.05<m>     // 编译期维度算术
  ```
  零运行时开销。Mora 可以加 `Tokens`/`Messages`/`Seconds` 量纲：
  `5 * Tokens + 3 * Tokens` 类型检查通过；`5 * Tokens + 3 * Messages` 是静态错误。

- **Type Providers**：编译期从 SQL/JSON/CSV/OData 推导类型。
  Mora 用户可以 `type tool = json! "schema.json"` 在编译期拿到 typed tool-call 响应。

---

## 2. 完整的 12 条借鉴清单（按优先级排序）

| # | 语言 | 借鉴项 | 对应 Mora 模块 | 占比影响 |
|---|------|--------|----------------|----------|
| 1 | **Koka** | effect rows as types | `with { }` 块 + **历史** `mir/handlers.rs`（v0.110.0 已随 9 层 IR 删除；效应行现由 `src/mir/effect.rs` 承载） | +6% |
| 2 | **Elm** | TEA (Model/Msg/Update/Cmd) | `record/` + **历史** `interpreter/ai_chat.rs`（v0.110.0 已随 `ai` 模块移除） | +5% |
| 3 | **Clojure** | Transducers | **历史** `interpreter/ai_chat.rs` (SSE 流) —— v0.110.0 已移除 | +3% |
| 4 | **Clojure** | HAMT 持久化环境 | `runtime/core.rs::Environment` | +2% |
| 5 | **F#** | Computation Expressions + `and!` | 全部 effectful builtin | +4% |
| 6 | **F#** | Units of Measure | `TokenBudget` / 时间量化 | +1% |
| 7 | **Elm** | 无运行时异常 + 穷举模式匹配 | 全类型系统 | +2% |
| 8 | **Idris 2** | Dependent types for budgets | `TokenBudget` 类型 | +1%（后期） |
| 9 | **PureScript** | Effect polymorphism | HM 推断 + effect rows | +2% |
| 10 | **Roc** | `!` 后缀约定 + 零 I/O core + 平台分离 | 解释器架构 | +1% |
| 11 | **Unison** | Content-addressed tool schemas | `registry/` + `toolplane/` | +1% |
| 12 | **Clojure** | STM for shared state | tool registry | +1%（后期） |

---

## 3. 重构后的范式占比预测

```
当前：                        借鉴后：
OOP         22.6%            Functional 28-32%    (+15-20%)
Domain      18.4%            OOP         18%      (-4.6%)
Imperative  17.4%            Domain      16%
Functional  12.2%            Imperative  12%      (-5.4%)
Logic        7.5%            Logic        8%      (rewrite rules 升级)
AI-native    5.7%            AI-native    7%
Concurrent   5.9%            Concurrent   6%
Scripting    4.7%            Meta-prog    5%
Meta-prog    4.0%            Reactive     5%      (TEA pattern)
Reactive     3.7%            Scripting    3%
```

**函数式占比从 12.2% → 28-32%**——仍不是纯函数式（OOP + Imperative 保留），但成为**主导范式**。

---

## 4. 实施路线图（3 阶段）

### Phase A：效应类型（最大杠杆）
- 在 `with { }` 块加 effect row 类型签名
- 加 `let!` / `and!` 语法（CE-style）
- 引入 `Try<T, E>` 替代 throw/catch
- **目标**：runtime/builtins 全部 effectful 函数签名带 effect row
- **预期**：functional 占比从 12.2% → 18%

### Phase B：纯函数式数据 + 流（持久化 + 流式）
- Environment 改为 HAMT
- token pipeline 改为 transducer
- TEA 风格 agent loop（Model/Msg/Update/Cmd）
- **目标**：streaming/recording 重放不依赖 HTTP 流量
- **预期**：functional 占比 → 25%

### Phase C：高级（dependent types + Roc 风格平台分离）
- `Tokens`/`Messages`/`Seconds` units of measure
- tool schemas content-addressing
- 解释器 zero-I/O-core + 平台分离
- **目标**：函数式 + AI-native 共占 35%+
- **预期**：functional 占比 → 30%

---

## 5. 一句话总结

**Mora 的函数式转型路径是：Koka 拿效应系统 → Elm 拿 agent loop 模型 → Clojure 拿流与持久化 → F# 拿并行与单位量纲。**

把这四门语言的核心创新按上述顺序合并，Mora 就有了真正的函数式基因——而不只是再多几个 `map`/`filter`。当 functional 占比突破 25%，「AI-native scripting language」才不是营销话术，而是**类型系统强制**的工程现实。