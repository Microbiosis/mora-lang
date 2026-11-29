# Mora × Lisp：底层架构对比分析与吸收方案

> 分析时间：2026-08-14 | 基于 mora-lang v0.0.53 + AGENTS.md §0 架构优先原则
>
> ⚠ **历史快照**：本文的状态表与差距评级描述的是 **v0.0.53**，
> 不随版本滚动。此后宏系统、`quote`/`eval`/`quasiquote` 等均已落地
> （见 `docs/lisp-absorption-audit.md`），`MirExpr` / `MirInst` /
> `Interpreter` 等旧类型与 9 层 IR 已于 **v0.110.0** 全部删除 ——
> 本文中标 **历史** 的引用即指这些已消失的构件。

---

## 第一部分：Lisp 系语言核心特点与底层原理

### 1.1 Homoiconicity（同像性）—— Lisp 的元能力根基

**定义**：Lisp 程序的源代码本身就是该语言的合法数据结构。代码即数据，数据即代码。

**底层机制**：
```
源代码 "(+ 1 2)"
  → Reader 读取为 list(symbol:"+", int:1, int:2)
  → 这就是 Value 类型中的 List(symbols, ints)
  → Eval 可以对其求值
  → 求值结果也可以再次作为代码传入 Eval
```

McCarthy 1960 年论文中定义 Lisp 时，核心洞察是：让程序表示与数据表示共享同一套结构，则**元编程不再需要特殊的反射 API 或预处理管线**——它只是对数据的普通操作。

**实现关键点**：
- 单一数据结构类型（cons 对 / list）统一表示代码和数据
- 无"编译期"与"运行期"的语法鸿沟
- Reader（词法→S-expr）与 Eval（S-expr→值）构成最小完整闭环

### 1.2 Eval-Apply 循环

Lisp 的求值规则只有两条（McCarthy 1960 / SICP §4.1）：

```
eval(expr, env):
  如果是字面量 → 返回自身
  如果是符号 → 在 env 中查找
  如果是 (f a1 a2 ...) → apply(eval(f, env), map(eval, [a1,a2,...], env))

apply(proc, args):
  如果是原始过程 → 调用底层实现
  如果是复合过程 → 在扩展 env 中 eval body
```

这个二元循环（eval ↔ apply）是**所有 Lisp 方言的公共内核**。宏系统、特殊形式、模式匹配都是在这个循环上叠加的**变换层**，而非新的执行原语。

**对 Mora 的意义**：Mora 当前的 `run_mir` 线性解释器本质上是 `eval` 的编译版本（已优化为指令序列）。但 Mora 缺少的是：能让用户代码在**运行时**调用 `eval` 的能力，以及让代码在**编译时**被自身变换的能力。

### 1.3 宏系统 —— 代码即数据的最大体现

Lisp 宏的本质：**在求值前对语法树做变换**。

```
(macroexpand '(when condition body))
→ (if condition (begin body))
```

**三层宏系统演进**：

| 层次 | 代表 | 核心能力 | Mora 对应 |
|------|------|----------|-----------|
| L1: 文本替换 | C 宏 | 简单字符串替换 | Mora 无 |
| L2: S-expr 变换 | Common Lisp defmacro | 操作 S-expr 树，无 hygiene | Mora `macro` placeholder（body 为空） |
| L3: 模式匹配 + 模板填充 | Racket syntax-rules / syntax-case | 模式变量绑定、卫生宏、编译期代码执行 | Mora 无 |

**Racket 宏系统的独特性**（值得借鉴）：
1. **Pattern-based macros** (`define-syntax-rule`)：声明式模式匹配，零运行时开销
2. **Syntax-case**：在编译期执行任意 Racket 代码进行宏展开，同时保持 hygiene
3. **Anaphoric macros**：宏内部定义"魔术变量"（如 `it`），可引用已求值条件
4. **Macro-generating macros**：宏可以生成宏（如 `define-get/put-id`）
5. **Phases of evaluation**：编译期与运行期的清晰分层，宏在 phase 1 编译，代码在 phase 0 执行

### 1.4 Reader 与 Parser 的分离

Lisp 将语法解析分为两个阶段：
1. **Reader**：字符流 → S-expr（只关心括号匹配和词法单元）
2. **Parser/Evaluator**：S-expr → 值

这个分离使得：
- **Reader macros**：用户可定义自定义 Reader（如 `#(1 2 3)` → vector）
- 语法扩展在 Reader 层完成，无需修改 Evaluator
- `quote` / `'` 就是 Reader 层面的一等能力

**Mora 现状**：Lexer 直接产出 Token，ParserV3 直接 emit MirInst。无 Reader 抽象层，无法实现代码即数据的语法级变换。

### 1.5 Metacircular Evaluator（元循环求值器）

用 Lisp 自身实现的 Lisp 解释器。SICP §4.1 的 200 行 Scheme 代码实现了完整的 Scheme。

**核心价值**：
- 语言可以**在自身中扩展自身**（不需要修改编译器源码）
- 宏系统本身就是元循环求值器的一个特例（在 eval 前插入 transform 步骤）
- **Racket 的完整哲学**就是"语言可以是程序"（Language as Program）

### 1.6 Clojure 的独特贡献

| 特性 | 原理 | 对 Mora 的价值 |
|------|------|---------------|
| **Spec** | 数据驱动的设计/验证/生成 | Mora 可吸收为数据模式声明系统 |
| **Protocols** | 类似 trait 的多态分发 | Mora 已有 Trait 系统，可参考 Clojure 的扩展方式 |
| **Multimethods** | 基于运行时类型的分发 | 补充 Trait 静态分发的运行期多态 |
| **core.async** | CSP 风格的 channel 并发 | Mora Pregel 引擎的补充模式 |
| **Atoms/Refs** | 软件事务内存（STM） | Mora 已有 Atom，可增强 STM 语义 |
| **Data as Code** | 所有配置都是 Clojure 代码 | 与 Mora 的 `with` 块互补 |

### 1.7 模式匹配在元编程中的角色

Racket 的 `syntax-case` 不仅是宏展开工具，也是一种**编译期 DSL 编译器**：
- 模式匹配输入 S-expr → 绑定模式变量
- 模板填充输出 S-expr
- Fender 谓词做条件分支
- Depth marker（`...`）支持变长序列

Mora 的 `match` 语句（§7.3）已支持运行时模式匹配，但缺乏**编译期模式匹配**（即宏展开时的语法树匹配）。

---

## 第二部分：Mora-lang 当前架构全景（精简）

### 2.1 编译管线

```
source → Lexer → ParserV3::compile → MirWitness[] → lower_program → ControlProgram (SSA IR)
     → witness typecheck (bidirectional + HM) → MIR optimize → runtime::vm::execute_program
```

### 2.2 与 Lisp 相关的关键模块状态

| 模块 | 路径 | 当前状态 |
|------|------|----------|
| 宏定义 | `MirInst::MacroDef` | **placeholder** — body 为空，不执行展开 |
| 宏值类型 | `Value::Macro` | 已定义但未被任何 emit 路径填入 |
| Eval | `MirInst::Eval` + `h_eval` | 已实现（测试断言用），非真正的 `eval(code)` |
| 代码即数据 | **历史** `MirExpr`（v0.110.0 已删除）/ `MirWitness` | v0.0.53 口径：存在但仅在 legacy/LSP 路径使用 |
| Quote | 无 | 语言层面无 quote 概念 |
| Reader 层 | 无 | Lexer 直接到 ParserV3 |
| Hygiene | 无 | 宏系统未实现 |
| 元循环求值 | 无 | 无法从 Mora 代码调用 Mora eval |

### 2.3 Mora 已有的独特优势（不应被 Lisp 化覆盖）

| 能力 | 实现 | 状态 |
|------|------|------|
| Algebraic Effects | `Perform`/`Handle` MirInst + `EffectRow` 类型 | v0.80 完整 |
| TEA 完整架构 | Model/Msg/Update/Cmd | v0.83 完整 |
| Pregel BSP 引擎 | 并行 DAG 执行 | v0.75.10 |
| 录制/重放/审计 | JSONL flight recorder | v0.25+ |
| Transducers | Push-based 流式管道 | 类型完成，builtin placeholder |
| 统一文档 IR | 6 种 backend | v0.27 |
| 类型系统 | HM + bidirectional + row-polymorphic | 完整 |
| 闭包 | `EnvRef` 不可变捕获 | v0.40 |
| Algebraic Effects as delimited continuations | EffectHandler stack | v0.80 |

---

## 第三部分：对比分析矩阵

### 3.1 能力对比

| Lisp 能力 | Lisp 实现 | Mora 现状 | 差距等级 | 吸收优先级 |
|-----------|----------|-----------|----------|-----------|
| **同像性**（code=data） | S-expr = 数据 = 代码 | **历史** `MirExpr` / `MirWitness` 仅编译期可见 | 🔴 根本差距 | P0 |
| **宏系统** | defmacro / syntax-case | `MacroDef` placeholder（body 空） | 🔴 根本差距 | P0 |
| **Eval（运行时求值）** | 原生 eval(expr) | `h_eval` 仅做断言比较 | 🔴 根本差距 | P0 |
| **Quote** | `'` / `(quote ...)` | 无 | 🟡 缺失 | P1 |
| **Reader 层分离** | Reader → S-expr → Eval | Lexer → Token → ParserV3（紧耦合） | 🟡 缺失 | P1 |
| **Pattern-based macro** | syntax-rules | 无 | 🟡 缺失 | P2 |
| **Hygiene** | 自动 hygiene | 无 | 🟡 缺失 | P2 |
| **Anaphoric macro** | aif / acond | 无 | 🟢 可选 | P3 |
| **Metacircular evaluator** | SICP 200 行 | 无 | 🟢 可选 | P3 |
| **Spec/数据驱动验证** | Clojure spec | 无 | 🟡 缺失 | P2 |
| **Clojure Atom/STM** | ref/atom+commute | `Value::Atom` 有，STM 无 | 🟢 部分 | P3 |
| **core.async/CSP** | channels | Pregel BSP 已有不同路径 | 🟢 已有替代 | - |
| **一等延续** | call/cc | Algebraic Effects 等价 | 🟢 已有替代 | - |

### 3.2 不应对齐的 Lisp 特性

| Lisp 特性 | 不吸收原因 |
|-----------|-----------|
| **括号语法** | Mora 定位是"AI-native scripting"，类 Python/Rust 语法更适合 AI 生成和人类阅读。同像性不要求括号语法，要求**代码可被表示为语言内的数据结构** |
| **动态类型** | Mora 已有 HM + bidirectional 类型系统，是更强的选择 |
| **垃圾回收风格** | Mora 已有自己的内存管理 |
| **CLOS 多重分派** | Mora 有 Trait 系统，且代数效果替代了 CLOS 的 metaobject protocol |
| **完整 metacircular evaluator** | Mora 已有编译管线，metacircular 在编译语言中不是必须的；关键是**运行时 eval** + **编译时宏** |

---

## 第四部分：可执行的架构吸收方案

### 4.1 总体原则

> **核心策略**：在保持 Mora 现有编译管线（Lexer → ParserV3 → MIR → VM）不变的前提下，叠加 Lisp 式的**同像性层**和**宏系统层**。不改变语法、不引入括号表示法，但让 Mora 代码在运行期可被读取为数据结构并求值。

### 4.2 P0：宏系统完整实现（v0.86 目标）

**底层原语设计**：

```
macro my_when(condition_expr, body_expr_list)
  // 宏体：返回一个 MirInst 序列（即"变换后的代码"）
  return if condition_expr then begin body_expr_list... end
end
```

**架构设计**：

1. **`Value::Macro` 完整化**：
```
Value::Macro {
    name: String,
    params: Vec<String>,
    body: Arc<MirFunction>,  // 宏体是一个 Mora 函数
    // 运行时求值返回 MirInst 列表（变换后的代码）
}
```

2. **宏展开阶段**（ParserV3 中）：
   - 在 `emit_program_w()` 的顶层循环中，检测 `MacroCall` 节点
   - 查找 `Value::Macro` → 在编译期执行宏体函数（闭包捕获参数）
   - 宏体函数返回 `Vec<MirInst>` → 内联插入当前指令流
   - 展开后的指令流**重新经过 witness 收集**（保证类型检查一致性）

3. **`MirInst::MacroCall`**（新增）：
```
MacroCall { macro_reg: Reg, args: Vec<Reg>, dst: Option<Reg> }
```

4. **卫生性（Hygiene）**：
   - 宏展开时使用独立 `EmitContext`（已有的 sub-EmitContext pattern）
   - 宏体中的自由变量在宏定义的闭包环境中解析
   - 宏调用点的局部变量不泄漏到宏体中

**实施步骤**：

| 步骤 | 内容 | 涉及文件 |
|------|------|----------|
| 1 | `Value::Macro.body` 填入 `Arc<MirFunction>`（而非空） | `value.rs` |
| 2 | `emit_macro_def_w()` 编译宏体为 `MirFunction` | `parser_v3/emit.rs:1114-1152` |
| 3 | 新增 `emit_macro_call_w()`（在 emit 路径中检测 macro 作为函数调用） | `parser_v3/emit.rs` |
| 4 | 新增 `MirInst::MacroCall` 变体 | `mir/mod.rs` |
| 5 | 新增 `h_macro_call()`：查找 Macro → 执行宏体 → 内联结果 | `mir/handlers.rs` |
| 6 | WitnessKind 增加 `MacroCall` 变体 | `mir/witness.rs` |
| 7 | 类型检查：MacroCall 的类型 = 宏体返回类型 | `typeck/hm/infer.rs` |
| 8 | 测试：定义 `macro when(cond, body)`，使用 `when(x > 0, print(x))` | `tests/` |

### 4.3 P0：运行时 Eval（v0.86 目标）

**底层原语**：

```
// 核心：从 Mora 代码中执行 Mora 代码
let code = "x + 1"
let result = eval(code)        // → 2（假设 x=1）
```

**架构设计**：

1. **`builtin eval(code: String) -> Value`**：
   - 调用 `Lexer::scan_tokens(code)` → `ParserV3::compile()` → `run_mir()`
   - 在当前 `CoreRuntime` 和 `Environment` 上下文中执行（**历史** 表述为 `Interpreter` 门面，v0.110.0 已解散）
   - 返回结果值

2. **`builtin compile(code: String) -> CompiledCode`**：
   - 只编译不求值，返回可缓存的编译结果
   - `CompiledCode` 包含 `Arc<MirFunction>` + `MirWitness`

3. **`builtin disassemble(code: String) -> List`**：
   - 展示编译后的 MIR 指令序列（调试/教育用途）

**关键设计约束**：
- Eval 执行在**当前环境**中，可以访问外层变量（通过闭包捕获运行时状态引用；**历史** 表述为捕获 `Interpreter`）
- 错误处理：编译失败 → `TypeError` 包装为 `Value` 返回
- 安全沙箱：可通过 `sandbox.revoke` 限制 eval 的可用工具

### 4.4 P1：Quote（v0.87 目标）

**语法**：

```
// 方式 1：quote 关键字
let code = quote(x + 1)
// code = Value::Expr { op: BinaryOp::Add, left: "x", right: 1 }

// 方式 2：q' 前缀（更接近 Lisp）
let code = q'(x + 1)

// 方式 3：反引号插值（类似 Python f-string）
let expr = q!(+ @a 1)  // a 被插值为当前值，+ 保持符号
```

**架构设计**：

```
Value::Expr {  // 新增 Value 变体：表示未求值的表达式
    kind: ExprKind,
    span: Span,
}

enum ExprKind {
    Literal(Literal),
    Variable(String),
    Binary { op: BinaryOp, left: Box<Value>, right: Box<Value> },
    Call { callee: Box<Value>, args: Vec<Value> },
    List(Vec<Value>),
    If { condition: Box<Value>, then: Box<Value>, else_: Box<Value> },
    // ... mirror 主要语法结构
}
```

**与 Eval 的关系**：
```
eval(quote(x + 1)) == 2  // 如果 x = 1
```

### 4.5 P1：数据驱动的 Spec 系统（v0.88 目标）

参考 Clojure spec，为 Mora 的数据结构提供**声明式验证**：

```
// 定义数据模式
spec User = {
  name: string,
  age: number(0..150),  // 带约束
  email: string(regex@"^[^@]+@[^@]+$"),
  tags: list(string),
}

// 验证
assert User, { name: "Alice", age: 30, email: "a@b.com", tags: ["admin"] }

// 生成随机测试数据
let user = generate(User)
```

**架构设计**：
- 新增 `MirInst::SpecDef`（类似 `EnumDef`/`StructDef`）
- `builtin spec.validate(spec_name, value)` → bool
- `builtin spec.generate(spec_name)` → Value
- 与 HM 类型系统集成：Spec 是运行期类型约束，Type 是编译期类型

### 4.6 P2：Pattern-based Macro（v0.90 目标）

参考 Racket `define-syntax-rule`：

```
// 声明式宏定义
macro my-if [condition then_expr else_expr]
  => if condition then then_expr else else_expr end
end

// 可变参数
macro unless [condition &rest body]
  => if not condition then begin @body end end
end
```

**底层实现**：
- Parser 层面识别 `macro ... [pattern] => template end` 语法
- 模式变量用 `&` 前缀标记（如 `&rest` 收集剩余参数，`@` 展开列表）
- 展开为普通的 `Value::Macro`（与 4.2 统一）

### 4.7 P2：运行时反射 / 内省

```
// 查看函数的参数
reflect(fn_name).params  // → ["x", "y"]

// 查看类型的字段
reflect(User).fields     // → ["name", "age", "email"]

// 查看当前作用域的所有绑定
scope.vars()             // → { "x": Value::Int(1), ... }
```

**架构设计**：
- `builtin reflect(value) -> Dict`：返回值的结构信息
- `builtin scope() -> Dict`：返回当前环境的所有绑定
- 基于 `MirWitness` 树（已存在）提供编译期信息
- 基于 `Environment` 提供运行期信息

---

## 第五部分：Mora 与 Lisp 的架构哲学对比

### 5.1 Mora 已做的正确选择

| Mora 选择 | Lisp 对应 | Mora 优势 |
|-----------|----------|-----------|
| 编译型 + 类型推断 | 动态类型 | 提前发现错误，AI 生成代码更安全 |
| Algebraic Effects | call/cc + CLOS MOP | 更清晰的效果组合，无 continuation 复杂度 |
| Pregel BSP | 无原生并行 | 内置大规模并行能力 |
| 录制/重放 | 无 | AI 调试的一等公民能力 |
| 单遍编译 | N/A | 编译速度极快 |

### 5.2 Mora 应吸收的 Lisp 能力

| 吸收项 | 对 Mora 定位的价值 |
|--------|-------------------|
| **宏系统** | AI 生成 DSL 能力：用户可用 Mora 定义领域语法，AI 可生成宏观层面的代码变换 |
| **运行时 Eval** | AI Agent 动态生成并执行代码：Agent 思考 → 生成 Mora 代码 → eval 执行 → 观察结果 → 迭代 |
| **Quote + Code-as-Data** | AI 的代码生成结果可作为数据结构传递、组合、分析 |
| **数据驱动 Spec** | AI 生成的数据结构可被自动验证，减少无效输出 |
| **模式匹配宏** | 让 AI 更容易生成复杂的语法变换 |

### 5.3 吸收后的 Mora 愿景

```
// AI Agent 用 Mora 定义一个 DSL
macro sql(query_string)
  return perform Database(execute(query_string))
end

// 使用
let result = sql("SELECT * FROM users WHERE age > @min_age")
// 编译期展开为：
//   perform Database(execute("SELECT * FROM users WHERE age > ?"), [min_age])

// AI 动态生成代码
let user_input = ask("What calculation do you want?")
let code = generate_mora_code(user_input)  // AI 生成 Mora 代码
let result = eval(code)  // 安全执行

// 数据验证
spec QueryResult = {
  rows: list(Dict),
  count: number(0..),
}
assert QueryResult, result
```

---

## 第六部分：实施路线图

| 版本 | 里程碑 | 关键交付 |
|------|--------|----------|
| **v0.86** | 宏系统 + 运行时 Eval | `macro` 完整实现、`eval(code)` builtin、`compile(code)` builtin |
| **v0.87** | Quote + Code-as-Data | `quote` 语法、`Value::Expr` 类型、`eval(quote(...))` |
| **v0.88** | Spec 系统 | `spec` 声明、`spec.validate/generate` |
| **v0.89** | 内省/反射 | `reflect()` builtin、`scope()` builtin |
| **v0.90** | Pattern-based macro | 声明式宏语法（`=>` 模板） |

---

## 附录：参考来源

- McCarthy, J. (1960). "Recursive Functions of Symbolic Expressions and Their Computation by Machine, Part I." CACM.
- Abelson, H. & Sussman, G. (1996). SICP §4.1 The Metacircular Evaluator.
- Racket Documentation: Pattern-Based Macros, syntax-case, Anaphoric Macros
- Clojure: core.async, spec library, protocols, atoms/STM
- Paul Graham. "The Roots of Lisp" (2001)
- Matt Might. "First-class, run-time macros from meta-circular evaluators"
- Mora 语言规范：`docs/mora-spec.md`（§11.5 用户自定义宏已规划）
- Mora 架构文档：`docs/ARCHITECTURE.md`