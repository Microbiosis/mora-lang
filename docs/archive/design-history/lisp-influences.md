# Mora × Lisp 系语言：系统分析 + 落地审计 + v0.88+ 路线图

> **目的**：系统梳理 Lisp 系编程语言的核心特质，解析其底层原理，
> 对照 Mora 当前架构（无 AST / MIR linear IR / ParserV3 single-pass emit），
> 标注每一项特质的落地状态与缺口，形成后续版本路线图。
>
> **架构背景**：Mora v0.55 去 AST 化后，编译管线为
> `source → Lexer → ParserV3::compile → emit.rs (single-pass) → MirWitness[] → mir::control::lower_program → ControlProgram (SSA IR) → typeck::check_mir::check_program_witnesses → runtime::vm::execute_program`。
> **历史**：`MirExpr` 曾是 orchestrate/pregel 的数据构造类型，v0.110.0 已随旧 MIR 一并删除。
> 这一架构决定了 Lisp 特质在 Mora 上的实现路径与约束。

---

## 目录

1. [Lisp 系核心特质全景](#1-lisp-系核心特质全景)
2. [底层原理逐一解析](#2-底层原理逐一解析)
3. [Mora 架构对照](#3-mora-架构对照)
4. [特质落地审计表](#4-特质落地审计表)
5. [缺口分析与架构约束](#5-缺口分析与架构约束)
6. [v0.88+ 路线图](#6-v088-路线图)
7. [参考来源](#7-参考来源)

---

## 1. Lisp 系核心特质全景

Lisp（"LISt Processor"）自 1958 年诞生以来，其核心特质构成了整个
" homoiconic 语言家族"的设计范式。以下列出在 Mora 语境下有意义的八项特质：

| # | 特质 | Lisp 方言代表 | 核心机制 | Mora 相关性 |
|---|------|-------------|----------|-------------|
| 1 | **Homoiconicity**（同像性） | Common Lisp / Clojure / Scheme | 代码即数据结构（S 表达式），源程序本身是语言的数据类型之一 | ★★★ 已落地 |
| 2 | **Code-as-data**（代码即数据） | 同上 | `quote` 冻结求值、`eval` 重新求值，构成 `eval(quote(expr)) == expr` 往返 | ★★★ 已落地 |
| 3 | **Macro system**（宏系统） | Common Lisp `defmacro` / Clojure `defmacro` | 编译期源代码变换：用户定义的函数接受未求值表单，返回新的表单 | ★★★ 部分落地 |
| 4 | **eval-apply loop**（求值-应用循环） | 所有 Lisp | `eval` 解释表单 → 对函数调用表单 → `apply` 求值参数 → 调用函数 | ★★★ 已落地 |
| 5 | **Quasiquote**（准引号） | 所有 Lisp（`'` + `,` + `,@`） | 在冻结的模板中插入求值点：`` `(a ,x ,@ys) `` | ★★★ 已落地 v0.88 |
| 6 | **Reader macro**（读取器宏） | Common Lisp `defreader-macro` / Clojure `readmacro` | 词法层拦截：读取器遇到特定字符时调用用户函数变换 token 流 | ★☆☆ 架构不兼容 |
| 7 | **Pattern matching**（模式匹配） | Scheme `match` / Clojure `clojure.core.match` | 结构分解 + 守卫条件 + 列表 rest + dict 解构 | ★★☆ 基础已落地 |
| 8 | **Macro hygiene**（宏卫生性） | Racket `syntax-rules` / Clojure `defmacro` | 自动变量捕获避免 + `gensym` 唯一符号生成 | ★☆☆ 未落地 |

---

## 2. 底层原理逐一解析

### 2.1 Homoiconicity（同像性）

**定义**：语言的源程序在语法上就是该语言的数据结构。在 Lisp 中，
表达式 `(+ 1 2)` 既是待执行的代码，也是一个 list 值。

**底层机制**：
- S 表达式作为唯一的抽象语法形式（只有原子和列表两种节点）
- 读取器（reader）将文本映射为 S 表达式（不是解释器的一部分）
- 求值器（eval）接收 S 表达式并产生值

**在 Mora 上的映射**：
Mora 不使用 S 表达式，也去掉了 AST。但 v0.86 通过 `Value::Code` 类型
实现了同像性的核心语义——源码文本本身就是 `Value` 的一种：

```mora
let code = quote(10 + 20)   -- code: Value::Code("10 + 20")
let result = eval(code)     -- result: Value::Int(30)
```

`quote(expr)` 在解析期由 `emit_quote_w`（`src/parser_v3/emit.rs:977`）
提取 `expr` 的源码文本，构造对 `quote` 内建的调用（**历史** 形态为
`MirInst::Call(dst, "quote", [Const(String("10 + 20"))])`；`MirInst` 已于
v0.110.0 随旧 MIR 一并删除）。
运行时 `call_builtin_quote`（`src/runtime/builtins/impls.rs:602`）将
`Value::String` 包装为 `Value::Code`。`eval`（`src/runtime/builtins/impls.rs:39`）
则反向将 `Value::Code` 通过 `ParserV3::compile` + `runtime::vm::execute_program` 求值。

**架构约束**：Mora 没有 AST 树可操作——`quote` 截取的仅是源码文本
（不保留括号嵌套结构），因此 `Value::Code` 是"可编译的字符串"而非
"可操作的树"。这限制了 `cons/car/cdr` 的表达能力（见 §2.5）。

### 2.2 Code-as-data（代码即数据）

**定义**：代码和数据使用相同的数据结构表示，可以互换角色。

**底层机制**：`quote` 阻止求值（冻结），`eval` 触发求值（解冻），
形成 `eval-apply` 对偶：

```
eval(quote(expr)) == expr    -- 往返等式
quote(eval(code)) == code    -- 逆否（对值语义成立时）
```

**在 Mora 上的落地**（v0.86）：

```
src/runtime/builtins/impls.rs
├── eval_pure_builtin     (line 39)  — String/Code → compile → execute_program → Value
├── call_builtin_quote    (line 602) — String → Code
└── apply                  (src/runtime/vm/builtins.rs:376，BuiltinFnId::Apply) — fn + [args] → call_value
```

`eval` 接受 `Value::String` 或 `Value::Code` 作为参数，
在子 `Environment` 中编译并执行，返回最后表达式的值。
`apply(fn, [args...])` 将列表展开为独立参数并调用 `fn`，
与 `eval` 共同构成 eval-apply loop。

E2E 验证：`tests/fixtures/e2e/eval.mora` + `tests/e2e.rs::e2e_eval_runs`。

### 2.3 Macro system（宏系统）

**定义**：用户定义的函数，在编译期（读取器后、求值器前）接收
未求值的代码表单，返回新的代码表单供后续求值。

**底层机制**（Common Lisp `defmacro`）：
```
(defmacro when (condition &body body)
  `(if ,condition (progn ,@body)))
;; 展开：(when (> x 0) (print x))
;;   → (if (> x 0) (progn (print x)))
```

**在 Mora 上的落地**（v0.83 定义 + v0.86 环境绑定修复）：

Mora 采用"by-example"宏——宏体在解析期被编译为 `MirFunction`，
调用时以参数绑定宏 params，在子环境中执行宏体，返回结果值。

```mora
macro double(x)
  x + x
end
let d = double(21i)    -- d: Value::Int(42)
```

实现路径：
- 解析器：`emit_macro_def_w`（`src/parser_v3/emit.rs`）将 `macro` 块编译为 `ControlProgram`
- 值类型：`Value::Macro { name, params, program, fn_id, globals }`
- 调用：`call_value` → `Value::Macro` 分支（`src/runtime/vm/builtins.rs:2381`），以调用者 env 为 parent 构造子环境，绑定参数后 `runtime::vm::execute_program` 执行宏体
- 展开：`call_builtin_macroexpand(name, [args])`（`src/runtime/vm/engine.rs:808`）——查找 env 中的宏，绑定参数并执行

E2E 验证：`macro_def.mora` + `macro_advanced.mora` + `e2e_macro_define_and_expand_runs` + `e2e_macro_advanced_runs`。

**关键差异**：Mora 宏不产生源码变换——它执行宏体并返回结果值。
这与 Common Lisp 的 compile-time source transformation 不同。
Mora 无 AST 的架构使得"返回新源码"没有载体，因此采用 by-example 是架构约束下的正确映射。

### 2.4 eval-apply loop（求值-应用循环）

**定义**：Lisp 求值器的核心循环——`eval` 递归解释表单，
遇到函数调用时收集参数、求值参数、`apply` 调用函数。

```
eval(expr)
  case expr of
    Literal → expr
    Symbol  → env.lookup(expr)
    (fn args...) → apply(eval(fn), map(eval, args))
    (special args...) → eval-special(expr)
```

**在 Mora 上的落地**（v0.86）：

```
eval(code: Value::Code) → ParserV3::compile(code) → vm::run_mir → Value
apply(fn, [args])       → call_value(fn, expanded_args)
```

`eval` 和 `apply` 在 `src/runtime/builtins/impls.rs` 与 `src/runtime/vm/builtins.rs` 中对称实现，与 `quote` 构成三元组：
- `quote(expr)` → `Value::Code`（冻结）
- `eval(code)` → `Value`（求值）
- `apply(fn, args)` → `Value`（应用）

### 2.5 Quasiquote（准引号）

**定义**：在 `quote` 的冻结模板中，允许插入求值点（unquote）
和展开列表（unquote-splice）。

```lisp
`(add ,x)           ;; 等价于 (list 'add x)
`(add ,@items)      ;; 等价于 (cons 'add items)
```

**底层机制**：quasiquote 展开为 `cons`/`quote`/`append` 的组合：
```
`(a ,b c ,@d)  →  (cons 'a (cons b (cons 'c (cons 'd (cons 'c (append '() d))))))
```

**在 Mora 上的落地**（v0.88）：

反引号 `` ` `` 标记 quasiquote 开始，深度 0 时 `,` 为 unquote、`,,` 为 unquote-splice。

```mora
let q1 = `10+20         -- q1: Value::Code("10+20")
let r1 = eval(q1)      -- r1: Value::Int(30)

let x = 5
let q2 = `10+,x        -- q2: Value::Code("10+5")
let r2 = eval(q2)      -- r2: Value::Int(15)

let items = [1, 2, 3]
let q3 = `,,items      -- q3: Value::Code("1, 2, 3")

let q4 = `hello world  -- q4: Value::Code("hello world")

let q5 = `(10+20)      -- q5: Value::Code("(10+20)")
let r5 = eval(q5)      -- r5: Value::Int(30)
```

实现路径：
- 词法：`TokenType::Backtick` + `TokenType::CommaComma`（`src/lexer.rs`）
- 发射：`emit_quasiquote_w`（`src/parser_v3/emit.rs`）—— 跟踪括号深度，捕获静态源码为 Quote 段，`emit_expr_w()` 递归求值 Unquote/UnquoteSplice 段，构造 `ControlInst::Quasiquote { dst, segments }`
- 值类型：`ControlQqSegment`（`src/mir/control/ir.rs`）→ 发射为 `ControlInst::Quasiquote`
- 运行时：`eval_quasiquote`（`src/runtime/vm/value_ops.rs`）—— Quote 推源码、Unquote 格式化 `regs[r]`、UnquoteSplice 展开 `Value::List`
- 类型：`Type::String`（与 `quote` 对称）

E2E 验证：`tests/fixtures/e2e/quasiquote.mora` + `e2e_quasiquote_runs`（4 场景全过）。

### 2.6 Reader macro（读取器宏）

**定义**：读取器遇到特定字符时调用用户定义的函数，
在 token 流层面变换后续的输入。

```clojure
;; Clojure 的 #() 语法是 reader macro：
#(+ % 1)   ;; 等价于 (fn [%] (+ % 1))
;; 展开发生在读取阶段，而非求值阶段
```

**底层机制**：读取器的 `read-dispatch` 字符（如 `#` 或 `\``）
触发用户函数，该函数接收后续 token 流并返回新的表达式。

**Mora 架构不兼容原因**：
Mora v0.55 去 AST 化后，读取器直接单遍发射 MIR 指令，
没有"先读取为树、再变换"的中间层。引入 reader macro 需要：
1. 在 Lexer 之后增加一个"token 流变换层"
2. 该层必须理解 `MirInst` 语义才能正确变换

这与 Mora 的设计哲学（单遍编译、无中间表示）冲突。

**替代方案**：Mora 的 `macro` 关键字（v0.83+）在语法层提供了
类似的功能——`macro add(a, b) a+b end` 本身就是语法级变换。
对于真正的语法扩展需求，Mora 使用 `with`/`route`/`observe` 等
语法块实现上下文变换，覆盖了 reader macro 的大部分使用场景。

### 2.7 Pattern matching（模式匹配）

**定义**：将值与结构模板比较，匹配成功时绑定变量、执行对应分支。

```lisp
;; Clojure match（clojure.core.match）
(match [x y]
  [1 2]   :one-two
  [1 _]   :one-anything
  [_ _]   :anything)
```

**在 Mora 上的落地**：

Mora 的 `match` 语句支持：
- 字面量匹配：`| 0 => ...`
- 变量绑定：`| n: number => ...`
- 列表解构：`| [head, ...tail] => ...`
- 字典解构：`| {name, age} => ...`
- 默认分支：`| _ => ...`

**缺口**（`learning-plan.md` P1 已列出但未实现）：
1. 守卫条件（`when`）：`| n when n > 0 => ...`
2. 列表 rest 模式：`[a, b, ..]`（忽略剩余）
3. 字典重命名：`{name: n, age: a}`

### 2.8 Macro hygiene（宏卫生性）

**定义**：宏展开时自动避免变量名冲突，保证用户变量不被宏内部变量捕获。

```racket
;; Racket 卫生宏：
(define-syntax-rule (when cond body)
  (if cond body))
(when (let ([x 1]) (> x 0)) x)  ;; x 不被 when 内部的 x 捕获
```

**底层机制**：
- **语法对象**（syntax objects）：Racket 使用带位置信息的语法对象，
  展开器自动检查绑定来源
- **gensym**：Common Lisp 使用 `gensym` 生成唯一符号名，
  宏作者手动重命名内部变量
- **词法作用域**：hygienic macro 必须遵循词法作用域规则

**Mora 状态**：未落地。

Mora 宏的 by-example 语义（执行宏体返回结果值）实际上
"自然卫生"——宏体内的变量直接绑定到宏参数和调用者环境，
不涉及源码级变量重命名。但这仅适用于 Mora 的 by-example 宏。

如果未来引入 compile-time source transformation 宏（需要 AST），
macro hygiene 将成为必须解决的架构问题。

---

## 3. Mora 架构对照

### 3.1 架构概览

```
┌─────────────────────────────────────────────────────────────────┐
│  source code (.mora)                                            │
└──────────────────────────┬──────────────────────────────────────┘
                           │
┌──────────────────────────▼──────────────────────────────────────┐
│  Lexer                                                          │
│  (src/lexer.rs)                                                 │
│  → Token stream (Int/Float/String/Identifier/Backtick/...)      │
└──────────────────────────┬──────────────────────────────────────┘
                           │
┌──────────────────────────▼──────────────────────────────────────┐
│  ParserV3::compile (src/parser_v3/mod.rs)                       │
│  → emit.rs (single-pass, no AST)                               │
│  → MirWitness tree → lower_program → ControlProgram (SSA IR)    │
│                                                                 │
│  emit_primary_w → emit_expr_w → emit_or_w → ...                │
│  ├─ emit_quote_w          (v0.86) — Code-as-data               │
│  ├─ emit_quasiquote_w     (v0.88) — Quasiquote                 │
│  ├─ emit_macro_def_w      (v0.83) — Macro definition            │
│  └─ ...                                                           │
└──────────────────────────┬──────────────────────────────────────┘
                           │
┌──────────────────────────▼──────────────────────────────────────┐
│  MirWitness typecheck (src/typeck/)                             │
│  ├─ bidirectional.rs — WitnessKind 穷举匹配                     │
│  └─ hm/mod.rs — Hindley-Milner 推断                             │
└──────────────────────────┬──────────────────────────────────────┘
                           │
┌──────────────────────────▼──────────────────────────────────────┐
│  MIR optimize (src/mir/control/opt.rs)                          │
│  ├─ CopyProp / GVN-CSE / LICM / DCE                             │
│  └─ 纯 CFG pass（保留 CFG 不变量与 Purity 语义）                │
└──────────────────────────┬──────────────────────────────────────┘
                           │
┌──────────────────────────▼──────────────────────────────────────┐
│  VM: runtime::vm::execute_program (src/runtime/vm/)             │
│  → 指令分派 (src/runtime/vm/engine.rs)                          │
│  ├─ eval_quasiquote  (v0.88) — src/runtime/vm/value_ops.rs      │
│  ├─ eval_pure_builtin (v0.86) — src/runtime/builtins/impls.rs   │
│  └─ ...                                                           │
└─────────────────────────────────────────────────────────────────┘
```

### 3.2 关键架构决策对 Lisp 特质的影响

| 架构决策 | 影响的 Lisp 特质 | 影响方式 |
|----------|-----------------|----------|
| **无 AST**（v0.55） | Homoiconicity / Macro system | `quote` 截取源码文本而非 AST 树；宏无法做源码级变换 |
| **MIR linear IR** | Macro hygiene | 宏体是已编译 MIR，不涉及源码级变量名，天然无捕获问题 |
| **ParserV3 single-pass emit** | Reader macro | 无法在 token 流层面插入变换层 |
| **`Value::Code`** | Code-as-data | 源码文本作为一等值，支持 `eval`/`quote`/`quasiquote` 往返 |
| **`Value::Macro`** | Macro system | 宏体存储为 `Arc<MirFunction>`，调用即执行 |
| **`Value::Cons`** | cons/car/cdr | 部分落地（`cons(1, cons(2, Nil))`），但 `Value::Code` 不是 list，无法 `cons` 源码 |

---

## 4. 特质落地审计表

### 4.1 完整落地 ✅

| 特质 | 版本 | 实现文件 | 测试 | 备注 |
|------|------|---------|------|------|
| **Homoiconicity**（源码作为 Value） | v0.86 | `runtime/builtins/impls.rs:39`（`eval`）/ `:602`（`quote`） | `eval.mora` + `e2e_eval_runs` | `Value::Code` 类型承载源码文本 |
| **Code-as-data**（`eval`/`quote` 往返） | v0.86 | `runtime/builtins/impls.rs:39` / `:602` | `eval.mora` | `eval(quote(expr)) == expr` |
| **eval-apply loop** | v0.86 | `runtime/builtins/impls.rs:39`（`eval`）+ `runtime/vm/builtins.rs:376`（`apply`） | `eval.mora` | eval 通过 compile+execute_program 实现；apply 展开列表参数 |
| **apply** | v0.86 | `runtime/vm/builtins.rs:376` | `eval.mora` | `apply(fn, [args])` → `call_value(fn, expanded)` |
| **curry / uncurry** | v0.86 | `runtime/builtins/impls.rs:501` / `:537` | — | `Value::Curry { func, arity, bound_args }` |
| **cons / car / cdr** | v0.86 | `runtime/builtins/impls.rs:549/561/583` | — | `Value::Cons { car, cdr }`；car/cdr 对 List 退化兼容 |
| **Macro definition**（`macro` 关键字） | v0.83 | `lexer.rs:822` + `emit.rs::emit_macro_def_w`（`src/parser_v3/emit.rs:1434`）+ `runtime/vm/builtins.rs:2381` | `macro_def.mora` + `e2e_macro_define_and_expand_runs` | by-example：宏体编译为 MIR，调用时执行 |
| **macroexpand** | v0.86 | `runtime/vm/engine.rs:808` | `macro_def.mora` | 查找 env 中的宏，绑定参数并执行 |
| **Quasiquote** | v0.88 | `lexer.rs` + `emit.rs::emit_quasiquote_w` + `runtime/vm/value_ops.rs::eval_quasiquote` | `quasiquote.mora` + `e2e_quasiquote_runs` | `` `expr `` + `,x` + `,,items`；Type::String |
| **Pattern matching**（基础） | v0.16 | `match` 语句 + 字面量/变量/列表/字典/默认 | `e2e_match_default_runs` | 缺乏守卫条件、rest 模式、字典重命名 |

### 4.2 部分落地 ⚠️

| 特质 | 当前状态 | 缺口 | 优先级 |
|------|---------|------|--------|
| **Pattern matching 深化** | 基础匹配已实现 | 守卫条件 (`when`)、列表 rest (`..`)、字典重命名 (`{name: n}`) | 中 |
| **Macro hygiene** | by-example 宏天然卫生 | 无 `gensym`；无 compile-time source transformation | 低（当前架构无此需求） |

### 4.3 未落地 ❌

| 特质 | 未落地原因 | 替代方案 | 优先级 |
|------|-----------|---------|--------|
| **Reader macro** | 单遍编译架构无 token 流变换层 | `macro` 关键字 + `with`/`route`/`observe` 语法块 | 低 |
| **`gensym`** | by-example 宏无变量捕获问题 | 当前无需 | 极低 |
| **Compile-time macro**（返回源码） | 无 AST 可操作 | by-example 宏 | 低 |

---

## 5. 缺口分析与架构约束

### 5.1 Pattern matching 深化的架构路径

**当前实现**：Mora `match` 支持字面量、变量绑定、列表/字典解构、默认分支。

**缺口 1：守卫条件** (`when`)
```mora
-- 目标语法
let result = match value
  | n when n > 0 => "positive"
  | n when n < 0 => "negative"
  | _ => "zero"
end
```

**架构路径**：
- `emit.rs`: `emit_match_w` 中，守卫 `when` 出现在 pattern 之后、`=>` 之前
- `MirInst`: 新增 `MatchGuard { reg, cond_reg, jump_if_false }` 或在现有 match 指令上增加 guard 字段
- `MirWitness`: `WitnessKind::Match` 增加 `guards: Vec<MirWitness>`
- `typeck`: 守卫条件类型必须为 `bool`

**缺口 2：列表 rest 模式** (`[a, b, ..]`)
```mora
let [a, b, ..] = [1, 2, 3, 4]   -- a=1, b=2
```

**架构路径**：`Pattern` 类型增加 `Rest` 变体；`h_match` 中处理 rest 时跳过剩余元素。

**缺口 3：字典重命名** (`{name: n, age: a}`)
```mora
let {name: n, age: a} = {"name": "Alice", "age": 30}
```

**架构路径**：`Pattern::Dict` 中 `DictField` 增加 `rename: Option<String>`。

### 5.2 Macro hygiene 的架构约束

Mora 当前的 by-example 宏**天然卫生**——宏体在调用者环境（带 parent 链接）中执行，
不涉及源码级变量重命名。但如果未来引入 compile-time source transformation：

1. **需要的架构变更**：
   - `Value` 增加 `Ast` 或 `SyntaxObject` 变体
   - 宏接收 `Value::Ast` 参数，返回 `Value::Ast`
   - 展开器在求值前替换表单

2. **卫生性方案**：
   - **gensym 方案**（Common Lisp）：`gensym()` 返回唯一符号串，宏作者手动使用
   - **Syntax object 方案**（Racket）：每个标识符携带来源信息，展开器自动重命名

3. **Mora 适配**：
   - 由于 Mora 的 `Value::Code` 是源码文本而非结构化树，
     gensym 是更简单的方案——在宏体内使用 `gensym()` 生成 `g{n}` 形式的临时变量名
   - 不需要 syntax object 的完整基础设施

### 5.3 Reader macro 的架构不兼容

单遍编译（Lexer → emit MIR）的架构下，reader macro 需要的
"读取器 → 变换层 → 求值器"三段式管道无法插入。

替代方案：
- **语法块**：`with`/`route`/`observe`/`prompt` 等已覆盖大多数语法扩展需求
- **宏**：`macro` 关键字在语义层提供代码变换
- **`eval`/`quote`**：运行时元编程

---

## 6. v0.88+ 路线图

### 6.1 v0.89：Pattern matching 深化

**目标**：补齐 `learning-plan.md` P1 中已列出但未实现的三项。

| 特性 | 语法 | 实现文件 | 预计改动 |
|------|------|---------|---------|
| 守卫条件 | `\| n when n > 0 => ...` | `emit.rs` / `MirInst` / `typeck` | 新增 `MatchGuard` MIR 指令 |
| 列表 rest | `[a, b, ..]` | `Pattern` / `emit.rs` / `h_match` | `Pattern` 增加 `Rest` 变体 |
| 字典重命名 | `{name: n}` | `Pattern` / `h_match` | `DictField` 增加 `rename` 字段 |

**测试增量**：`match_guard.mora` + `match_rest.mora` + `match_rename.mora`（3 fixtures，9+ tests）

**里程碑**：`cargo clippy` 干净 + `cargo test` 全过 + `cargo test --test e2e` 全过

### 6.2 v0.90：gensym() + read()

**目标**：完成 Lisp 宏工具链的最后两个 builtin。

| Builtin | 签名 | 实现 |
|---------|------|------|
| `gensym()` | `→ Value::String("g{n}")` | `CoreRuntime` 增加 `Arc<Mutex<usize>>` 计数器 |
| `read(source: string)` | `→ Value::Code(source)` | 与 `quote` 对称，仅做类型转换 |

**用途**：
- `gensym` 为未来 compile-time macro 的卫生性提供基础设施
- `read` 与 `quote`/`eval` 构成三角：`eval(read(source)) == eval(quote(expr))`

**测试**：`gensym_returns_unique_strings` + `read_returns_code_value` + `read_eval_roundtrip`

### 6.3 v0.91：Cons cell 深化 + list 构造器

**目标**：让 `Value::Cons` 与 `Value::Code` 联动，实现 Clojure 式源码拼接。

```mora
-- 目标：通过 cons 构造 Code
let template = cons("print(", cons("42)", nil))
-- 当前：Cons 仅操作数据值，无法拼接为可 eval 的 Code
```

**方案**：新增 `form_to_code(cons)` builtin，将 Cons 链式结构拼接为源码文本。

### 6.4 v0.95：compile-time macro（远期探索）

**目标**：引入 AST 层，支持编译期源码变换宏。

**架构前置条件**：
1. 恢复 AST 层（或增加独立的 `SyntaxObject` 类型）
2. `Value` 增加 `Value::Syntax { tree: SyntaxObject, source: String, hygiene: HygieneInfo }`
3. 宏签名变为 `macro name(params) → SyntaxObject`
4. `gensym` 返回带 hygiene 信息的符号
5. 展开器在求值前递归展开

**风险**：与当前"无 AST 单遍编译"架构根本性冲突，需要评估是否值得。

### 6.5 路线图时间线

```
v0.88  ── Quasiquote ✅ (本次完成)
  │
v0.89  ── Pattern matching 深化（守卫 / rest / 重命名）
  │
v0.90  ── gensym() + read()
  │
v0.91  ── Cons cell → Code 拼接
  │
v0.95  ── compile-time macro 可行性评估（ADR）
  │
v1.0   ── 宏卫生性决策 + STM / Reader macro（如值得）
```

---

## 7. 参考来源

| 主题 | 来源 |
|------|------|
| Common Lisp 宏 | [Common Lisp Macros By Example](https://lisp-journey.gitlab.io/blog/common-lisp-macros-by-example-tutorial/) |
| Clojure Transducers | [Clojure Reference: Transducers](https://clojure.org/reference/transducers) |
| Racket syntax-rules | [Racket Syntax Parameters](https://docs.racket-lang.org/syntax/module-stx.html) |
| Clojure reader macros | [Clojure Read Macros](https://clojure.org/reference/reader#_read_macros) |
| Lisp homoiconicity | [The Little Schemer](https://www.amazon.com/Little-Schemer-John-Matthews-Briggs/dp/0470187955) |
| Mora 设计影响源 | `docs/influences.md` |
| Mora 特性融入计划 | `docs/learning-plan.md` |
| Mora 语言规范 | `docs/mora-spec.md` |

---

## 附录 A：代码级证据索引

| 声明 | 代码证据 |
|------|---------|
| `eval` 接受 String/Code | `src/runtime/builtins/impls.rs:39` |
| `quote` 将 String → Code | `src/runtime/builtins/impls.rs:602` |
| `apply` 展开列表参数 | `src/runtime/vm/builtins.rs:376` |
| `cons/car/cdr` | `src/runtime/builtins/impls.rs:549/561/583` |
| `macro` 关键字 | `src/lexer.rs:822` |
| `macroexpand` | `src/runtime/vm/engine.rs:808` |
| Macro 调用（by-example） | `src/runtime/vm/builtins.rs:2381` |
| `emit_quote_w` | `src/parser_v3/emit.rs:977` |
| `emit_quasiquote_w` | `src/parser_v3/emit.rs:1041` |
| quasiquote 求值 | `src/runtime/vm/value_ops.rs::eval_quasiquote` |
| Quasiquote e2e | `tests/fixtures/e2e/quasiquote.mora` + `tests/e2e.rs` |
| Macro e2e | `tests/fixtures/e2e/macro_def.mora` + `macro_advanced.mora` |
| Eval e2e | `tests/fixtures/e2e/eval.mora` |
| Genym 缺失 | `grep -rn "genym\|gensym" src/` → 空结果 |

---

*2026-08-14 — v0.88 完成时撰写*