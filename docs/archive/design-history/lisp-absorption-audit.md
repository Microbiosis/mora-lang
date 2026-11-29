# Mora × Lisp 特征吸收审计（v0.87）

> 审计时间：2026-08-14 | 基于 mora-lang v0.87 (v0.87 gensym/read/macroexpand 三件套完成)
>
> ⚠ **状态列是 v0.87 审计快照**，不再随版本滚动；但「Mora 实现证据」列的
> **文件路径已刷新到 v0.110.0**（`src/interpreter/dispatch.rs` 等已随 9 层 IR
> 与旧执行栈解散，内建实现迁至 `src/runtime/builtins/impls.rs`，
> 运行期分派迁至 `src/runtime/vm/builtins.rs`）。标 **历史** 的行表示该
> 特性/文件在 v0.110.0 已被移除。
>
> 文档目的：系统性列出 Lisp 系独有/显著更强特征，标注 Mora 当前吸收状态，确定下一阶段优先级。
> 与 `docs/lisp-inspiration-analysis.md`（一般性原理分析）互补：本文是**实现状态审计**。

---

## 一、审计方法论

对每个 Lisp 特征，标注三个维度：

| 维度 | 含义 |
|------|------|
| **Mora 实现状态** | ✅ COMPLETE / ⚠️ PARTIAL / ❌ ABSENT / ➖ N/A（不适用） |
| **吸收价值** | P0（核心身份）/ P1（高价值）/ P2（增量改进）/ P3（可放弃） |
| **实施复杂度** | L（低：≤1 天）/ M（中：1-3 天）/ H（高：3-7 天）/ X（很高：>7 天） |

优先级计算公式：**综合优先级 = 吸收价值 − 实施复杂度**。P0/L 为最高，P3/X 为最低。

---

## 二、特征审计清单

### 2.1 同像性核心三角（Homoiconicity Triad）

Lisp 的根基是 **code IS data**：代码的文本表示 = 运行时数据结构。Mora 无 AST，用源码文本实现同像性。

| # | 特征 | 状态 | 价值 | 复杂度 | Mora 实现证据 | 缺失 |
|---|------|------|------|--------|---------------|------|
| 1 | **`quote(expr)`** | ✅ COMPLETE | P0 | — | `src/runtime/builtins/impls.rs:602` call_builtin_quote + `src/parser_v3/emit.rs:977` emit_quote_w + `src/value.rs:274` Value::Code | — |
| 2 | **`eval(code)`** | ✅ COMPLETE | P0 | — | `src/runtime/builtins/impls.rs:39` eval_pure_builtin：Lexer→ParserV3→MIR→child env 执行 | — |
| 3 | **`apply(fn, args)`** | ✅ COMPLETE | P0 | — | `src/runtime/vm/builtins.rs:376` BuiltinFnId::Apply：展开 List 为参数调用 call_value | — |
| 4 | **eval↔quote 往返不变性** | ✅ COMPLETE | P0 | — | `eval(quote(expr)) == expr`，已验证于 `tests/fixtures/e2e/lisp.mora` | — |
| 5 | **cons 对 / Value::Cons** | ✅ COMPLETE | P0 | — | `src/value.rs:269` Value::Cons { car, cdr } + `src/runtime/builtins/impls.rs:549` call_builtin_cons/car/cdr | — |
| 6 | **符号表 / Environment** | ✅ COMPLETE | P0 | — | `src/value.rs:724` HashMap-based + parent-chain + VectorClock CRDT | — |
| 7 | **闭包 / 词法作用域** | ✅ COMPLETE | P0 | — | `src/value.rs:233` Closure { params, program, fn_id, globals, upvalues }（**历史** 的 `EnvRef` 不可变快照已随 v0.110.0 移除） | — |

### 2.2 宏系统（Macro System）

| # | 特征 | 状态 | 价值 | 复杂度 | Mora 实现证据 | 缺失 |
|---|------|------|------|--------|---------------|------|
| 8 | **`macro name(params) ... end`** | ✅ COMPLETE | P1 | — | `src/parser_v3/emit.rs:1434` emit_macro_def_w + `src/value.rs:255` Value::Macro | — |
| 9 | **编译期宏展开（macro at compile time）** | ⚠️ PARTIAL | P1 | — | macro 在解析期注册到 Environment，运行时通过 run_mir 执行 body | 无 `macroexpand` 内建函数查看展开结果；无编译期 side-effect（如 compile-time 计算常量） |
| 10 | **卫生宏（hygienic macros）** | ⚠️ PARTIAL | P2 | M | `gensym()` 已实现，可生成唯一符号名 | 无自动重命名/作用域分析；需用户手动使用 gensym 避免变量捕获 |
| 11 | **`gensym`（唯一未 intern 符号）** | ✅ COMPLETE | P2 | L | `src/runtime/builtins/impls.rs:614` call_builtin_gensym_core + `src/runtime/core.rs:77` gensym_counter（纯 `usize`，无锁） | — |
| 12 | **反身宏（anaphoric macros）** | ❌ ABSENT | P3 | M | — | 无 `it`/`this` 绑定机制；但可通过用户宏实现 |
| 13 | **Reader 宏 / 可编辑 readtable** | ❌ ABSENT | P2 | X | — | Mora 无 reader 层抽象；Lexer 不可编程 |

### 2.3 控制流（Control Flow）

| # | 特征 | 状态 | 价值 | 复杂度 | Mora 实现证据 | 缺失 |
|---|------|------|------|--------|---------------|------|
| 14 | **代数效果 / Algebraic Effects** | ✅ COMPLETE | P0 | — | `src/mir/effect.rs` EffectRow（**历史** `src/runtime/effect.rs` 的 EffectHandler trait + HandlerClosure + EffectRegistry 已于 v0.110.0 移除） | — |
| 15 | **Tail Call Optimization** | ✅ COMPLETE | P1 | — | **历史** `src/mir/opt/tailcall.rs:8` tail_call_optimize + `src/mir/opt.rs:135` 注册于 Aggressive 级别 —— 今为 `src/mir/control/ir.rs:1216` `ControlTerminator::TailCall` + `src/mir/control/opt.rs` 的 CFG pass | — |
| 16 | **`call/cc`（全续延）** | ❌ ABSENT | P2 | H | — | Mora 使用代数效果替代 call/cc（更现代的方案）；如需可直接添加 |
| 17 | **Delimited continuations（shift/reset）** | ❌ ABSENT | P3 | H | — | 代数效果提供更强的替代 |
| 18 | **Condition + Restart 系统** | ❌ ABSENT | P2 | H | — | CL 独有；Mora 已有代数效果的 handler 机制，可作为基础构建 |
| 19 | **非局部退出（catch/throw, block/return-from）** | ⚠️ PARTIAL | P2 | — | 代数效果的 handler 可模拟 catch/throw | 无显式 `block`/`return-from` 语法 |
| 20 | **`loop` 嵌入 DSL** | ❌ ABSENT | P3 | M | — | CL 独有；Mora 有 `for` 循环但无 loop 宏 |

### 2.4 高阶函数（Higher-Order Functions）

| # | 特征 | 状态 | 价值 | 复杂度 | Mora 实现证据 | 缺失 |
|---|------|------|------|--------|---------------|------|
| 21 | **`compose`（函数组合）** | ✅ COMPLETE | P1 | — | `src/runtime/builtins/impls.rs:317` call_builtin_compose → Value::Compose | — |
| 22 | **`partial`（偏应用）** | ✅ COMPLETE | P1 | — | `src/runtime/builtins/impls.rs:326` call_builtin_partial → Value::Partial | — |
| 23 | **`curry` / `uncurry`（柯里化）** | ✅ COMPLETE | P1 | — | `src/runtime/builtins/impls.rs:501` call_builtin_curry → Value::Curry + `src/typeck/` 类型支持 | — |
| 24 | **Transducers（流式变换）** | ✅ COMPLETE | P1 | — | **历史**：`src/value/transducer.rs` Transducer trait + `src/value.rs:259` Stream.xform —— 二者 v0.110.0 已移除 | — |

### 2.5 模式匹配与数据结构（Pattern Matching & Data Structures）

| # | 特征 | 状态 | 价值 | 复杂度 | Mora 实现证据 | 缺失 |
|---|------|------|------|--------|---------------|------|
| 25 | **`match` 表达式** | ⚠️ PARTIAL | P1 | — | `src/parser_v3/emit.rs:1979` emit_match_w（**历史**：`src/parser_v3/parse.rs` 与 `src/mir/inst.rs` 已于 v0.110.0 删除） | 仅支持变量模式 + 字面量 + 通配符 `_`；缺元组/列表/字典解构、守卫子句、`A \| B` 或模式 |
| 26 | **解构赋值（destructuring）** | ❌ ABSENT | P2 | M | — | Mora 无 `let [a, b] = list` 语法 |
| 27 | **`cons` / `car` / `cdr` 访问器家族** | ✅ COMPLETE | P1 | — | `src/runtime/builtins/impls.rs:549/561/583` cons/car/cdr + Value::Cons | 无 `cadr`/`cddr`/`cadddr` 等组合访问器（可用用户函数替代） |
| 28 | **持久数据结构（persistent/HAMT）** | ❌ ABSENT | P2 | X | — | Mora 无不可变集合；`Vector`/`HashMap` 都是可变 Rust 类型 |
| 29 | **Lazy 求值（`delay`/`force`）** | ❌ ABSENT | P2 | M | — | 仅有 I/O Stream + transducer，无通用 thunks/delay/force |
| 30 | **Lazy sequences** | ❌ ABSENT | P3 | H | — | 无惰性列表 |

### 2.6 类型系统（Type System）

| # | 特征 | 状态 | 价值 | 复杂度 | Mora 实现证据 | 缺失 |
|---|------|------|------|--------|---------------|------|
| 31 | **多分派（multiple dispatch）** | ❌ ABSENT | P2 | H | — | Mora 无泛型函数 / defgeneric |
| 32 | **Protocol / 多方法（Clojure）** | ❌ ABSENT | P2 | H | — | Mora 有 trait 但非 Clojure 式 protocol |
| 33 | **多返回值（无分配）** | ❌ ABSENT | P3 | M | — | Mora 返回元组或 List，非零分配多返回值 |
| 34 | **关键字参数 + 解构（keyword args）** | ❌ ABSENT | P2 | M | — | Mora 无 `&key` 参数绑定；无 `:keyword` 自评估符号 |

### 2.7 元编程与反射（Metaprogramming & Reflection）

| # | 特征 | 状态 | 价值 | 复杂度 | Mora 实现证据 | 缺失 |
|---|------|------|------|--------|---------------|------|
| 35 | **运行时编译执行** | ✅ COMPLETE | P1 | — | `eval(code)` 在运行时编译并执行任意 Mora 源码 | — |
| 36 | **代码作为一等值（Value::Code）** | ✅ COMPLETE | P1 | — | `src/value.rs:367` Value::Code(String) 可在运行时传递、存储、序列化 | — |
| 37 | **环境变量为代码（`*trace-list*` 式）** | ⚠️ PARTIAL | P3 | — | Mora 有 Environment 但非语言级 first-class | 无 `let *var* = value` 动态变量语法 |
| 38 | **`letrec` / 局部递归绑定** | ⚠️ PARTIAL | P2 | L | Mora 闭包通过 EnvRef 捕获父 env，支持局部递归 | 无显式 `letrec` 语法；用 `let rec name = fn... end` 需确认 |

### 2.8 读入层（Reader Layer）

| # | 特征 | 状态 | 价值 | 复杂度 | Mora 实现证据 | 缺失 |
|---|------|------|------|--------|---------------|------|
| 39 | **`read` 函数（从字符串解析代码）** | ✅ COMPLETE | P1 | L | `src/runtime/builtins/impls.rs:628` call_builtin_read：接受 String/Code 输入，返回 Value::Code(source) | — |
| 39a | **`macroexpand` 函数（宏展开）** | ✅ COMPLETE | P1 | M | `src/runtime/vm/engine.rs:808` macroexpand：查找 env 中 Macro，绑定 args 后执行 body | Mora 宏为 by-example（运行时求值），非 compile-time source 变换；但语义等价于 CL macroexpand 求值展开形式 |
| 40 | **反引号 / Quasiquote（backtick）** | ❌ ABSENT | P2 | M | — | Mora 无 `` `expr `` 语法；无 `,unquote` / `,@unquote-splicing` |
| 41 | **Readtable / 可编程 Lexer** | ❌ ABSENT | P3 | X | — | Mora Lexer 不可编程 |

---

## 三、综合状态摘要

| 状态 | 数量 | 特征编号 |
|------|------|----------|
| ✅ COMPLETE | 20 | 1, 2, 3, 4, 5, 6, 7, 8, 11, 14, 15, 21, 22, 23, 24, 27, 35, 36, 38, 39, 39a |
| ⚠️ PARTIAL | 6 | 9, 10, 19, 25, 37, 38 |
| ❌ ABSENT | 15 | 12, 13, 16, 17, 18, 20, 26, 28, 29, 30, 31, 32, 33, 34, 40, 41 |
| ➖ N/A | 0 | — |

**完成率**：20/41 = **48.8%** COMPLETE，26/41 = **63.4%** COMPLETE+PARTIAL。

---

## 四、优先级排序

按 **吸收价值 − 实施复杂度** 排序，给出下一阶段候选清单：

### 4.1 P0 — 必须（核心 Lisp 身份）

| 优先级 | 特征 | 状态 | 动作 |
|--------|------|------|------|
| P0/✅ | eval-apply-quote triad | 已完成 | 维护 + 测试 |
| P0/✅ | Value::Code 一等值 | 已完成 | 维护 + 测试 |
| P0/✅ | 代数效果 | 已完成 | 维护 + 测试 |
| P0/✅ | 同像性往返不变性 | 已完成 | 维护 + 测试 |

### 4.2 P1/L — 已完成 / 已完成

| 优先级 | 特征 | 当前状态 | 预计工作量 | 实施要点 |
|--------|------|----------|-----------|----------|
| **P1/L ✅** | **`gensym()` 内建** | 已完成 | — | `CoreRuntime.gensym_counter` Arc\<Mutex\<usize\>\> + call_builtin_gensym；返回 Value::String("g{n}")；19 测试中 4 个 gensym 测试通过 |
| **P1/L ✅** | **`read(code_str)` 内建** | 已完成 | — | call_builtin_read：接受 String/Code，返回 Value::Code(source)；4 个 read 测试 + 4 个 eval(read) roundtrip 测试通过 |

### 4.2b P1/M — 已完成

| 优先级 | 特征 | 当前状态 | 预计工作量 | 实施要点 |
|--------|------|----------|-----------|----------|
| **P1/M ✅** | **`macroexpand` 内建** | 已完成 | — | call_builtin_macroexpand：查找 env 中 Value::Macro，绑定 params 后 run_mir 执行 body；7 个 macroexpand 测试通过 |

### 4.3 P1/M — 下阶段候选（高价值 + 中复杂度）

| 优先级 | 特征 | 当前状态 | 预计工作量 | 实施要点 |
|--------|------|----------|-----------|----------|
| **P1/M** | **反引号 Quasiquote** | ❌ ABSENT | M (2 天) | `` `expr `` → quote(expr) + `,unquote` → 插入求值点。需要 Lexer 加 Backtick 和 Unquote token。 |
| **P1/M** | **`macroexpand` 内建** | ❌ ABSENT | M (1 天) | 取 macro name + 参数，在编译期运行 macro body，返回展开后的源码字符串（Value::Code）。 |

### 4.4 P2 — 可选（增量改进）

| 优先级 | 特征 | 复杂度 | 理由 |
|--------|------|--------|------|
| P2/L | `cons` 访问器家族（cadr/cddr/…） | L | 可用用户函数实现，非核心 |
| P2/M | 卫生宏（hygienic） | M | 需 gensym + 作用域分析，可等 gensym 完成后推进 |
| P2/M | Lazy 求值（delay/force） | M | 需 Value::Thunk + 强制求值指令 |
| P2/M | Keyword args（&key 语法） | M | 需 parser 改 lambda-list 解析 |
| P2/H | 持久数据结构（HAMT） | X | 大型基础设施项目，需独立设计 |
| P2/H | 多分派（defgeneric/defmethod） | H | 需类型系统的泛型函数支持 |

### 4.5 P3 — 可放弃（与 Mora 定位不匹配或代数效果已覆盖）

| 特征 | 放弃理由 |
|------|----------|
| `call/cc` | 代数效果已提供更强的替代方案 |
| Delimited continuations | 同上 |
| Reader 宏 / readtable | Mora 无 reader 层抽象；Lexer 不可编程且不需要 |
| 反身宏 | 可通过用户 `macro` 实现，非核心 |
| `loop` 宏 | CL 独有的嵌入 DSL，Mora 的 `for` 循环足够 |
| 多返回值（零分配） | Mora 返回元组/List，性能差异非核心 |
| 关键字参数 | 可用 Map 参数替代 |

---

## 五、下一阶段路线图建议

### v0.87 — "Lisp Meta Layer" ✅ 已完成（2026-08-14）

1. **`gensym()` 内建**（P1/L）✅
   - `CoreRuntime.gensym_counter: Arc<Mutex<usize>>` + `call_builtin_gensym`
   - 返回 `Value::String("g{n}")`；DAG volatile 需多 let 绑定规避合并
   - 验证：4 gensym 测试全过

2. **`read(code_str)` 内建**（P1/L）✅
   - `call_builtin_read`：接受 String/Code → `Value::Code(source)`
   - 与 `quote()` 对称，完成 `eval(read(expr)) == expr` 往返
   - 验证：4 read 测试 + 4 eval-read roundtrip 测试全过

3. **`macroexpand(macro_name, args...)` 内建**（P1/M）✅
   - `call_builtin_macroexpand`：查找 env 中 Macro → 绑定 params → run_mir
   - by-example 语义（Mora 宏为运行时求值，非 compile-time source 变换）
   - 验证：7 macroexpand 测试全过（含嵌套 square→mul→add）

### v0.88 — "Pattern + Quasiquote"（3-4 天）

4. **反引号 Quasiquote**（P1/M）
5. **模式匹配完善**（P1/M）

### v0.89 — "Hygiene + Laziness"（5-7 天）

6. **卫生宏支持**（P2/M，基于 gensym）
7. **Lazy 求值**（P2/M）

---

## 六、Mora 已超越 Lisp 的领域

Mora 在某些方面比传统 Lisp 更强，值得保留：

| 领域 | Mora 优势 | 传统 Lisp 缺陷 |
|------|-----------|----------------|
| **代数效果** | 类型安全的 EffectRow + 嵌套 handler 栈 | CL 的 catch/throw 是动态作用域；Scheme 的 call/cc 捕获全栈 |
| **类型系统** | Hindley-Milner 多态 + row polymorphism | 传统 Lisp 无类型系统（Racket gradual typing 是例外） |
| **持久环境** | CRDT 支持的 VectorClock + persistent mirror | Lisp 无 CRDT 原生支持 |
| **AI-native** | `ai.chat` / `ai.prompt` 一等公民 | Lisp 无 AI 原语 |
| **TEA 架构** | Model/Msg/Update/App 完整框架 | Lisp 需自行实现 |
| **Tail Call Optimization** | SSA 级别自动优化 | 仅 Scheme 有 TCO 保证；CL 无 |

---

## 七、与既有文档的关系

| 文档 | 关系 |
|------|------|
| `docs/lisp-inspiration-analysis.md` | 一般性原理分析（McCarthy 1960、eval-apply 循环、Racket 宏系统）— 本文的前置阅读 |
| `docs/fp-impl-roadmap.md` | FP 转型路线图（Stage 1-4，代数效果/TEA/Units）— 本文与之并行，聚焦 Lisp 特征 |
| `docs/paradigm-shift-to-functional.md` | 函数式范式转变分析 — 本文与之互补 |
| `AGENTS.md §0` | 本审计遵循"完整实现"原则：每个建议的新增特征必须从底层原语开始构建 |

---

## 附录 A：代码证据索引

| 特征 | 核心文件 | 关键行 |
|------|----------|--------|
| eval | `src/runtime/builtins/impls.rs` | `:39` eval_pure_builtin |
| apply | `src/runtime/vm/builtins.rs` | `:376` BuiltinFnId::Apply |
| quote | `src/runtime/builtins/impls.rs` | `:602` call_builtin_quote |
| gensym | `src/runtime/builtins/impls.rs` | `:614` call_builtin_gensym_core |
| gensym counter | `src/runtime/core.rs` | `:77` gensym_counter（纯 `usize`，v0.95 起无锁） |
| read | `src/runtime/builtins/impls.rs` | `:628` call_builtin_read |
| macroexpand | `src/runtime/vm/engine.rs` | `:808` macroexpand 分派 |
| Value::Code | `src/value.rs` | `:274` Code(String) |
| Value::Cons | `src/value.rs` | `:269` Cons { car, cdr } |
| cons/car/cdr | `src/runtime/builtins/impls.rs` | `:549` cons, `:561` car, `:583` cdr |
| Environment | `src/value.rs` | `:724` struct |
| EnvRef | — | **历史**：`src/value.rs:194`，v0.110.0 已移除 |
| Closure | `src/value.rs` | `:233` Closure { params, program, fn_id, globals, upvalues } |
| Macro | `src/value.rs` | `:255` Value::Macro |
| parse_macro_def | `src/parser_v3/emit.rs` | `:1434` emit_macro_def_w |
| h_macro_def | — | **历史**：`src/mir/handlers.rs:535`，v0.110.0 随 9 层 IR 一并删除 |
| EffectRow | `src/mir/effect.rs` | `:1` |
| EffectHandler | — | **历史**：`src/runtime/effect.rs:1`，v0.110.0 已移除 |
| TailCall | `src/mir/control/ir.rs` | `:1216` ControlTerminator::TailCall |
| Compose/Partial/Curry | `src/runtime/builtins/impls.rs` | `:317` compose, `:326` partial, `:501` curry |
| Transducer | — | **历史**：`src/value/transducer.rs:22`，v0.110.0 已移除 |
| match 解析 | `src/parser_v3/emit.rs` | `:1979` emit_match_w |
| Stream | — | **历史**：`src/value.rs:259`，v0.110.0 已移除 |