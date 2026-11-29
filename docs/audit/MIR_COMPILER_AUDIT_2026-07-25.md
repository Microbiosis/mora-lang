# Mora-lang MIR 编译器架构审计报告

> 审计日期: 2026-07-25  
> 审计分支: `main` (commits through `e66d118`)  
> 审计范围: MIR Lowering / SSA / 类型系统 / 执行后端  
> 前提: mora-lang 已废除 AST v2，前端 `ParserV3` 直接生成 `Vec<MirExpr>`，再由 `lower.rs` 降低为线性 `MirFunction`
>
> ⚠ **历史快照**：本报告是 2026-07-25 对**旧 MIR 栈**（`MirExpr` / `MirInst` /
> `MirFunction` / `mir/handlers.rs` / `src/interpreter/`）的一次性审计，
> 其中的行号与代码片段**均已失效** —— 9 层 IR 与旧执行栈已于 **v0.110.0**
> 全部删除，唯一管线现为
> `ParserV3::compile → MirWitness[] → mir::control::lower_program → ControlProgram`
> → `typeck::check_mir::check_program_witnesses` → `runtime::vm::execute_program`。
> 保留本文仅供追溯当时的问题与决策。

---

## 目录

- [第一部分：MIR Lowering 语义保留审计](#第一部分-mir-lowering-语义保留审计)
- [第二部分：SSA 形式与支配树审计](#第二部分-ssa-形式与支配树审计)
- [第三部分：MIR 类型安全审计](#第三部分-mir-类型安全审计)
- [第四部分：MIR 执行后端审计](#第四部分-mir-执行后端审计)
- [附录：优先级修复路线图总览](#附录优先级修复路线图总览)

---

## 第一部分：MIR Lowering 语义保留审计

> 审计对象: `src/mir/lower.rs`, `src/mir/interp.rs`, `src/mir/mod.rs`, `src/mir/expr.rs`, `src/parser_v3.rs`, `src/flow.rs`, `src/value.rs`

### 1.1 架构前提：线性 MIR，非 BasicBlock 图

mora-lang 的“MIR”是 **register-based 线性指令序列** (`Vec<MirInst>`)，不是 Rust MIR 的 `BasicBlock + Terminator` 图。

| 概念 | Rust MIR | mora-lang MIR |
|------|----------|---------------|
| 控制流图 | `BasicBlock` + `Terminator` | 无显式 CFG，`Label` 只是 PC 标记 |
| 跳转 | `Terminator::Goto` / `SwitchInt` | `Jump(Label)` / `JumpIf` / `JumpIfNot` |
| 函数调用 | `Terminator::Call` | `Call` 是普通指令，fall through |
| Phi 节点 | 标准 SSA 构造 | 线性层完全没有 |
| 返回 | `Terminator::Return` | `Return(Option<Reg>)` 也是普通指令 |

**后果：** 本报告中的“基本块”指的是 lowering 时隐含的逻辑块，不是数据结构。SSA 层 (`src/mir/ssa.rs`) 有 `BasicBlock`，但当前 JIT 路径是 stub，实际执行始终走线性解释器 `run_mir`。

### 1.2 求值顺序审计

#### 1.2.1 函数调用参数

```
源语言: Call { callee: Name("f"), args: [a, b, c] }
↓
MIR: Call(dst, "f", [reg_a, reg_b, reg_c])
```

```rust
// lower.rs:91-107
MirExprKind::Call { callee, args } => {
    let arg_regs: Vec<Reg> = args
        .iter()
        .map(|a| self.lower_mir_expr(a))
        .collect::<Result<_, _>>()?;
    self.emit(MirInst::Call(reg, name, arg_regs));
}
```

- **求值顺序：严格从左到右。** ✅
- `args.iter()` 是 `Vec` 迭代器，顺序确定。
- 与 Rust 一致（Rust 1.61+  stabilized left-to-right）。

#### 1.2.2 二元运算

```
源语言: Binary { left: a, op: Add, right: b }
↓
MIR: BinaryOp(dst, reg_l, Add, reg_r)
```

```rust
// lower.rs:86-90
MirExprKind::Binary { left, op, right } => {
    let l = self.lower_mir_expr(left)?;
    let r = self.lower_mir_expr(right)?;
    self.emit(MirInst::BinaryOp(reg, l, op.clone(), r));
}
```

- **求值顺序：left 先于 right。** ✅
- 如果 `left` 和 `right` 有副作用，顺序是 left-before-right。

#### 1.2.3 赋值表达式

```
源语言: Assign { target: "x", value: e }
↓
MIR: e → tmp
     Assign("x", tmp)
```

```rust
// lower.rs:232-235
MirExprKind::Assign { target, value } => {
    let value_reg = self.lower_mir_expr(value)?;
    self.emit(MirInst::Assign(target.clone(), value_reg));
}
```

- **右值 `e` 先求值，再 Assign。** ✅
- 左值 `target` 是变量名（字符串），不是地址表达式，不存在“左值地址在右值求值前确定”的问题。
- **限制：** parser v3 只支持 `identifier = value`，不支持 `a[i] = v` 或 `a.b = v` 作为赋值左值。

#### 1.2.4 列表/字典元素

```
源语言: List([a, b, c])
↓
MIR: ListLit(dst, [reg_a, reg_b, reg_c])

源语言: Dict({"x": a, "y": b})
↓
MIR: DictLit(dst, [("x", reg_a), ("y", reg_b)])
```

- **元素求值顺序：严格从左到右，按源码顺序。** ✅
- Dict 的 key 是字符串字面量，不求值。

#### 1.2.5 Pipe

```
源语言: Pipe { lhs: f(), rhs: g }
↓
MIR: Pipe(dst, lhs_reg, rhs_reg)
```

- **求值顺序：lhs 先于 rhs。** ✅
- 语义上 `lhs |> rhs` 等价于 `rhs(lhs)`。

#### 1.2.6 MethodCall

```
源语言: MethodCall { receiver: obj, method: "len", args: [] }
↓
MIR: MethodCall(dst, recv_reg, "obj_len", [])
```

- **求值顺序：receiver 先于所有 args，args 从左到右。** ✅

### 1.3 短路逻辑审计

#### 1.3.1 If/Else 短路（正确）

```rust
// lower.rs:161-183
MirExprKind::If { cond, then, r#else } => {
    let cond_reg = self.lower_mir_expr(cond)?;
    self.emit(MirInst::JumpIfNot(cond_reg, 0));
    let jumpifnot_idx = self.insts.len() - 1;
    let then_reg = self.lower_mir_expr(then)?;
    self.emit(MirInst::Copy(reg, then_reg));
    self.emit(MirInst::Jump(0));
    let jump_end_idx = self.insts.len() - 1;
    let else_start = self.insts.len();
    if let Some(e) = r#else {
        let else_reg = self.lower_mir_expr(e)?;
        self.emit(MirInst::Copy(reg, else_reg));
    } else {
        self.emit(MirInst::Const(reg, Value::Nil));
    }
    let end_label = self.insts.len();
    // backpatching...
}
```

生成的 MIR：
```
cond
JumpIfNot(cond, else_start)
then_body
Copy(dst, then_result)
Jump(end)
else_start:
else_body
Copy(dst, else_result)
end:
```

- **短路逻辑正确：** `JumpIfNot` 跳过 then 块到 else_start。✅
- **惰性求值：** then 和 else 根据条件只执行一个。✅

#### 1.3.2 `&&` / `||`（未实现）

```rust
// parser_v3.rs:370-378
fn parse_or(&mut self) -> Option<MirExpr> {
    // TODO: Implement later - currently skipped
    self.parse_and()
}

fn parse_and(&mut self) -> Option<MirExpr> {
    // TODO: Implement later - currently skipped
    self.parse_equality()
}
```

- `&&` / `||` 解析时直接 fall through 到 `parse_equality`（`==`/`!=`）。
- 源代码中的 `a && b` 会被解析为 `a == b` 或触发 parse error。
- **不存在短路逻辑 lowering。** ❌

#### 1.3.3 if-let / while-let（未实现）

- Parser v3 没有 `IfLet`/`WhileLet` 的 `MirExprKind`。
- `while`/`for` 循环在 MirExpr 中也不存在。
- 只有 `MirOrchestrateKind::Loop` 用于 orchestrate，不是用户循环。

### 1.4 Match  eagerly Evaluation Bug（P0）

```rust
// lower.rs:184-217
MirExprKind::Match { scrutinee, arms } => {
    let scrutinee_reg = self.lower_mir_expr(scrutinee)?;
    let mut arm_lits: Vec<(Literal, Reg)> = Vec::new();
    let mut wildcard_arm: Option<Reg> = None;
    for arm in arms {
        match &arm.pattern {
            Pattern::Literal(lit) => {
                let body_reg = self.lower_mir_expr(&arm.body)?;  // ⚠️  ALL evaluated!
                arm_lits.push((lit.clone(), body_reg));
            }
            Pattern::Wildcard => {
                let body_reg = self.lower_mir_expr(&arm.body)?;  // ⚠️  ALL evaluated!
                wildcard_arm = Some(body_reg);
            }
            _ => { return Err(...); }
        }
    }
    let chosen = if let Some(w) = wildcard_arm {
        w
    } else if let Some((_, r)) = arm_lits.first() {
        *r
    } else {
        scrutinee_reg
    };
    self.emit(MirInst::Copy(reg, chosen));
}
```

**BUG：所有 arm body 被 eager evaluation，无论哪个 arm 匹配。**

运行时 `self_match_pattern` (`interp.rs:281-305`) 只选择第一个匹配的 arm，但所有 arm 的副作用已经发生。

**示例：**
```mora
match x {
    1 => f(),
    2 => g(),
    _ => h()
}
```

 lowering 后，`f()`、`g()`、`h()` 都被执行，无论 `x` 是什么。运行时只是把其中一个的结果复制到 `reg`。

**影响：**
- 对无副作用的表达式，结果正确但浪费计算。
- 对有副作用的表达式（AI 调用、I/O），结果完全错误。

### 1.5 DynTrait 信息丢弃（P1）

```rust
// lower.rs:241-256
MirExprKind::DynTrait { expr, trait_name, generics } => {
    let src = self.lower_mir_expr(expr)?;
    self.emit(MirInst::DynTrait {
        dst: reg,
        src,
        trait_generics: vec![],   // ⚠️  被丢弃
        trait_name: String::new(), // ⚠️  trait_name 被丢弃
    });
}
```

运行时 `DynTrait` 指令创建 `Value::TraitObject { trait_name: "", ... }` (`interp.rs:190-206`)。trait dispatch 无法找到正确的 impl 方法。

### 1.6 作用域与生命周期

#### 1.6.1 StorageLive / StorageDead

**不存在。** 在整个 `src/mir/` 中搜索返回零结果。

#### 1.6.2 块级 let 绑定

`LetBinding` lowering 为 `Define(name, value_reg)`。`Define` 将值写入当前 `Environment`。

- 子 `run_mir`（TaskDef/Closure/Transaction 等）通过 `env.clone()` 创建子环境，子 env drop 时绑定释放。
- 顶层语句序列使用同一个 `env`，顶层 `let` 绑定在整个文件执行期间有效。
- **没有块级作用域**（如 `if { let x = 1; ... }` 的 `{...}` 不创建新 env）。

#### 1.6.3 临时值生命周期

临时寄存器（Temp）的生命周期是“整个函数”，不是“最后一次使用”。

- 没有指令显式释放寄存器。
- 大对象在寄存器中保留直到函数结束。
- 闭包捕获的 `EnvRef` 持有完整环境快照，可能包含大量不再需要的绑定。

### 1.7 边界情况

| 场景 | 行为 | 状态 |
|------|------|------|
| 空函数体 `fn foo() {}` | `Return(None)` → `Value::Nil` | ✅ |
| 无限循环 `loop {}` | 未实现（无 `MirExprKind::Loop`） | N/A |
| 空 match `match x { }` | `Copy(reg, scrutinee_reg)`，不写 output_reg | ⚠️ 无编译错误 |
| match 穷尽性失败 | 不检查，运行时未匹配返回 Nil | ⚠️ 无编译错误 |

### 1.8 修复路线图

| 优先级 | 问题 | 修复方向 |
|--------|------|---------|
| P0 | Match eagerly evaluates all arm bodies | 改为惰性：runtime 逐个求值 arm body |
| P0 | DynTrait 丢弃 trait_name/generics | 写入 `MirInst::DynTrait` 字段 |
| P1 | `&&`/`||` 未实现 | 实现 `parse_or`/`parse_and`，lowering 为短路跳转 |
| P1 | `while`/`for` 未实现 | 增加 `MirExprKind::While`/`For` |
| P2 | 无 StorageLive/StorageDead | 增加指令，解释器用 `Option<Value>` 栈实现 |
| P2 | Char lowering 为 String | 保留 `Value::Char` 支持 |
| P3 | 闭包捕获整个环境 | 改为精确捕获列表（closure conversion pass） |

---

## 第二部分：SSA 形式与支配树审计

> 审计对象: `src/mir/ssa.rs`, `src/mir/opt.rs`, `src/mir/typeinfer.rs`, `src/mir/mod.rs`, `src/mir/lower.rs`, `src/mir/jit.rs`, `src/typeck/dispatch.rs`

### 2.1 架构前提：两层 MIR

mora-lang 有 **两层** MIR：

| 层 | 数据结构 | 类型信息 | 使用场景 |
|---|---------|---------|---------|
| **线性 MIR** | `MirFunction { body: Vec<MirInst>, n_regs: usize }` | **无**。寄存器只是 `usize` 索引 | 解释器 `run_mir` 直接执行 |
| **SSA 图** | `MirSsaFunction { blocks: Vec<BasicBlock>, types: Vec<RegType> }` | **有** `RegType`，但仅 JIT 路径使用 | `with jit { ... }` 触发 `opt::optimize` |

**关键后果：** 解释器路径（非 SSA）不受 SSA bug 影响，但 `with jit` 路径当前产出的是**错误 MIR**。

### 2.2 SSA 形式检查

#### 2.2.1 每个局部变量是否只被赋值一次？

**在 SSA 指令层面：是。在环境层面：否，且环境操作对 SSA 不可见。**

`rename_variables` (`ssa.rs:835-854`) 对每条非 `Define` 的 SSA 指令分配 fresh `SsaReg`：

```rust
for inst in &mut block.insts {
    if let SsaInst::Define(_, _src) = inst {
        let new_dst = reg_counter; reg_counter += 1;
        set_dst(inst, new_dst);
        continue;  // 跳过 rename_reads
    }
    rename_reads(inst, &rename_stack);
    let old_dst = ssa_dst(inst);
    let new_dst = reg_counter; reg_counter += 1;
    set_dst(inst, new_dst);
    rename_stack[old_dst].push(new_dst);
}
```

这保证了 **SSA 值指令**（`Const/Var/BinaryOp/Call/...`）满足单定义原则（SSA property）。

**但 `Define`/`Assign` 是例外：**
- `Define(name, src)` 和 `Assign(name, src)` 操作 `Environment`（环境 binding），不是 SSA 值。
- `collect_definitions` (`ssa.rs:712-715`) 显式跳过 `Define`。
- `rename_variables` 为 `Define` 分配 fresh dst 但跳过 `rename_reads`。
- 结果：环境 binding 对 SSA def-use 链**完全不可见**。

#### 2.2.2 Phi 节点：致命的空 `incoming` Bug（P0）

**这是整个 SSA 管道中最严重的 bug。**

`insert_phi_nodes` (`ssa.rs:743-785`) 正确计算了支配前沿并确定哪些 block 需要 phi 节点，但创建 phi 时 **`incoming` 被初始化为空且从未填充**：

```rust
if let std::collections::hash_map::Entry::Vacant(e) = phi_map.entry((target, reg)) {
    e.insert(Phi {
        dst: reg,
        incoming: Vec::new(),   // <--- 永远为空
    });
}
```

 nowhere in the codebase is `phi.incoming` ever populated. `rename_variables` (`ssa.rs:804-812`) 读取这些空列表构建 `block_phi_map`：

```rust
let block_phi_map: HashMap<BlockId, Vec<_>> =
    phi_map.iter().fold(HashMap::new(), |mut acc, (&(bid, _), phi)| {
        acc.entry(bid).or_insert_with(Vec::new)
            .push((phi.dst, phi.incoming.clone()));  // 克隆空列表
        acc
    });
```

`deconstruct` (`ssa.rs:1097-1111`) 尝试用 `phi.incoming` 生成前驱拷贝指令：

```rust
for block in &ssa.blocks {
    for phi in &block.phis {
        let dst_p = ssa_to_plain[&phi.dst];
        for (pred_id, src_ssa) in &phi.incoming {  // <--- 空迭代
            pred_copies.entry(*pred_id).or_default().push((dst_p, *src_ssa));
        }
    }
}
```

**结果：**
- 所有 phi 节点的 `incoming` 长度 = 0，而实际前驱数 ≥ 1（对任何 if-then-else 的 join block）。
- phi 节点从未传递任何值。
- join block 中，phi 的目标寄存器永远保持初始值 `Nil`。

**触发条件：** 任何 if-then-else 中，两个分支都向同一个变量赋值。

```mora
let x = if true then 1 else 2
print(x)   // 永远打印 nil，因为 phi merge 从未发生
```

#### 2.2.3 无 Terminator 块默认 Return(None)

`split_into_ssa` (`ssa.rs:323-569`) 的默认返回：

```rust
for inst in insts {
    match inst {
        MirInst::Return(r) => return (ssa_insts, Terminator::Return(r.map(...)));
        MirInst::Jump(l) => ... return Terminator::Jump(target);
        // ... 其他 terminator ...
        MirInst::Label(_) => continue,
        // ... 非 terminator 指令 ...
    }
}
(ssa_insts, Terminator::Return(None))  // <--- 默认值 at line 568
```

在 mora-lang 的线性 MIR 中，块可以通过“fall-through”衔接（即 PC 自然递增到下一条指令）。但 `split_into_ssa` 把“无显式 terminator”等同于“函数返回”。

**触发条件：** if-then-else 的 else 分支在 lowering 时没有显式 `Jump` 到 end label（`src/mir/lower.rs:161-183`）。else 分支的最后一个指令是 `Copy`/`Const`，然后线性流继续到 end label。在 SSA 拆分时，else 块没有 terminator，被错误地标记为 `Return(None)`。

**影响：** else 分支执行后会从函数返回，而不是继续执行后续代码。

### 2.3 支配树

#### 2.3.1 是否构建了支配树？是否用于验证 SSA？

**构建了，但仅用于优化 pass，不用于 SSA 验证。**

`compute_dominators` (`ssa.rs:571-668`) 使用标准迭代不动点算法：

```rust
// Dom(b) = {b} ∪ ⋂_{p ∈ preds(b)} Dom(p)
let mut new_dom: HashSet<BlockId> = { bid };
let mut intersection = Dom(first_pred).clone();
for &pred in &preds[1..] {
    intersection.retain(|x| Dom(pred).contains(x));
}
new_dom.extend(intersection);
```

**算法正确。** idom 提取 (`ssa.rs:642-666`) 使用“最大 dom set”启发式，已验证等价于标准 immediate dominator 定义。

**用途：**
1. `compute_dominance_frontier` (`ssa.rs:670-706`) — 用于 phi 插入
2. `compute_dominated` (`opt.rs`) — 用于 LICM/LSR 循环检测

**不用于：**
- SSA 正确性验证（无 `verify_mir`）
- Use-def 支配检查
- 不可达块检测

#### 2.3.2 回边检测不完整

`opt.rs:384-394`:

```rust
for block in &ssa.blocks {
    for &succ in &block.succs {
        if succ < ssa.blocks.len()
            && dominated[succ].contains(&block.id)
            && block.id != succ
        {
            back_edges.push((block.id, succ));
        }
    }
}
```

**Bug：只捕获指向 immediate dominator 的回边。**

正确回边条件应为 `block.id ∈ Dom(succ)`（即 `succ` 支配 `block.id`）。当前代码只检查 immediate child 关系，遗漏指向非 immediate dominator 的回边。

#### 2.3.3 自然循环算法错误

`compute_natural_loop` (`opt.rs:547-567`)：

```rust
fn compute_natural_loop(blocks: &[BasicBlock], header: BlockId) -> HashSet<BlockId> {
    let mut loop_blocks: HashSet<BlockId> = HashSet::new();
    loop_blocks.insert(header);
    let mut worklist: VecDeque<BlockId> = VecDeque::new();
    worklist.push_back(header);   // <--- BUG: 从 header 开始
    while let Some(bid) = worklist.pop_front() {
        for &pred in &blocks[bid].preds {
            if !loop_blocks.contains(&pred) {
                loop_blocks.insert(pred);
                worklist.push_back(pred);   // 遍历所有前驱
            }
        }
    }
    loop_blocks
}
```

**标准算法：** 对每条回边 `A → H`，从 `A` 开始向前遍历前驱，遇到 `H` 停止。

**当前实现：** 从 `header` 开始，向所有前驱遍历。这会把 header 的所有前驱（包括循环外的 entry）都包含进来。

**示例：**
```
Entry(0) → Header(1) → Body(2) → Header
```

正确自然循环：`{1, 2}`  
当前计算结果：`{0, 1, 2}`（Entry 被错误包含）

### 2.4 优化 Pass 安全性

| Pass | 文件:行号 | 修改 CFG？ | 修改后验证 | Phi 更新 | 问题 |
|------|----------|----------|----------|---------|------|
| Const Prop | `opt.rs:79-149` | 否 | 无 | 不更新 | 可能使 phi incoming 失效 |
| Copy Prop | `opt.rs:745-777` | 否 | 无 | 不更新 | `replace_reg_in_terminator` 只处理 JumpIf/JumpIfNot/Return，**遗漏 Jump(Break/Continue)** |
| DCE | `opt.rs:158-263` | 否 | 无 | 不更新 | 局部 DCE，不跨 block |
| GVN | `opt.rs:268-291` | 否 | 无 | 不更新 | 只替换同 block 内的 BinaryOp |
| LICM | `opt.rs:379-458` | 否 | 无 | 不更新 | 使用错误自然循环 |
| LSR | `opt.rs:808-905` | 否 | 无 | 不更新 | 实际是空操作 (`opt.rs:900-904`) |
| TCO | `opt.rs:937-989` | 是 | 无 | 不更新 | `Terminator::Unreachable` 降级为 `Return(None)` |

**没有任何 pass 在修改 MIR 后运行 `verify_mir()`。**

### 2.5 `verify_mir()` 框架

mora-lang **没有 MIR 验证器**。以下是可以插入 `src/mir/ssa.rs` 的 Rust 实现：

```rust
// src/mir/ssa.rs

#[derive(Debug, Clone)]
pub struct MirVerifyError {
    pub block: BlockId,
    pub message: String,
}

pub fn verify_mir(ssa: &MirSsaFunction) -> Result<(), Vec<MirVerifyError>> {
    let mut errors = Vec::new();
    let n = ssa.blocks.len();

    // 1. Terminator 目标越界
    for block in &ssa.blocks {
        match &block.terminator {
            Terminator::Jump(t) | Terminator::Break(t) | Terminator::Continue(t) => {
                if *t >= n {
                    errors.push(MirVerifyError { block: block.id,
                        message: format!("terminator target {} out of bounds ({} blocks)", t, n) });
                }
            }
            Terminator::JumpIf(_, t, f) | Terminator::JumpIfNot(_, t, f) => {
                if *t >= n { errors.push(...); }
                if *f >= n { errors.push(...); }
            }
            Terminator::Return(_) | Terminator::Unreachable => {}
        }
    }

    // 2. Phi incoming 数量 == 前驱数量
    for block in &ssa.blocks {
        let pred_count = block.preds.len();
        for phi in &block.phis {
            if phi.incoming.len() != pred_count {
                errors.push(MirVerifyError { block: block.id,
                    message: format!("phi {} has {} incoming but block has {} predecessors",
                        phi.dst, phi.incoming.len(), pred_count) });
            }
            for (src_block, _) in &phi.incoming {
                if !block.preds.contains(src_block) {
                    errors.push(MirVerifyError { block: block.id,
                        message: format!("phi {} incoming from non-predecessor block {}", phi.dst, src_block) });
                }
            }
        }
    }

    // 3. SSA 单定义：每个 block 内 dst 唯一
    for block in &ssa.blocks {
        let mut defined: HashSet<SsaReg> = HashSet::new();
        for inst in &block.insts {
            let dst = ssa_dst(inst);
            if !defined.insert(dst) {
                errors.push(MirVerifyError { block: block.id,
                    message: format!("register {} defined twice in block {}", dst, block.id) });
            }
        }
        for phi in &block.phis {
            if defined.contains(&phi.dst) {
                errors.push(MirVerifyError { block: block.id,
                    message: format!("phi dst {} conflicts with instruction in same block", phi.dst) });
            }
        }
    }

    // 4. Use 被定义支配
    let dom_sets = compute_dom_sets(&ssa.blocks);
    for block in &ssa.blocks {
        for inst in &block.insts {
            for &src in sources(inst) {
                if let Some(def_bid) = find_def_block(ssa, src) {
                    if !dom_sets[block.id].contains(&def_bid) {
                        errors.push(MirVerifyError { block: block.id,
                            message: format!("register {} used in block {} but defined in block {} which does not dominate it",
                                src, block.id, def_bid) });
                    }
                }
            }
        }
        for phi in &block.phis {
            for &(src_block, src_reg) in &phi.incoming {
                if let Some(def_bid) = find_def_block(ssa, src_reg) {
                    if !dom_sets[block.id].contains(&def_bid) {
                        errors.push(MirVerifyError { block: block.id,
                            message: format!("phi {} incoming reg {} from block {} but definition at {} does not dominate phi",
                                phi.dst, src_reg, src_block, def_bid) });
                    }
                }
            }
        }
    }

    // 5. 不可达块
    let reachable = compute_reachable(&ssa.blocks, ssa.entry);
    for block in &ssa.blocks {
        if !reachable.contains(&block.id) {
            errors.push(MirVerifyError { block: block.id,
                message: format!("block {} is unreachable from entry", block.id) });
        }
    }

    if errors.is_empty() { Ok(()) } else { Err(errors) }
}
```

### 2.6 破坏 SSA 的测试用例

```rust
// tests/ssa_verify_broken.rs

#[test]
fn broken_ssa_phi_incoming_empty_and_missing_terminator() {
    use mora::mir::{MirFunction, MirInst, MirValue as Value};

    // 构造线性 MIR: if-then-else 没有显式 Jump from else
    let body = vec![
        MirInst::Const(0, Value::Bool(true)),
        MirInst::JumpIfNot(0, 5),
        MirInst::Const(1, Value::Int(1)),
        MirInst::Copy(3, 1),
        MirInst::Jump(7),
        MirInst::Const(2, Value::Int(2)),
        MirInst::Copy(3, 2),
        MirInst::Return(Some(3)),
    ];

    let func = MirFunction { params: vec![], body, n_regs: 4 };
    let ssa = mora::mir::ssa::construct(&func);
    let result = mora::mir::ssa::verify_mir(&ssa);

    assert!(result.is_err(), "verify_mir should catch broken SSA");
}
```

**预期 `verify_mir` 输出：**
```
phi 3 has 0 incoming values but block has 2 predecessors
```

### 2.7 修复路线图

| 优先级 | 问题 | 修复方向 |
|--------|------|---------|
| P0 | Phi incoming 永远为空 | 在 `rename_variables` 中，处理完每个前驱块后，把当前 rename stack 中相关 reg 的最新版本写入后继 phi 的 incoming |
| P0 | 无 Terminator 块默认 Return(None) | 增加 fall-through 检测：如果块不是最后一个且其后还有指令，应使用 `Jump(next_block)` |
| P0 | rename_variables 不更新 phi incoming | 在 terminator 处理之后，遍历后继 Phi，用 rename stack 更新 incoming |
| P1 | 自然循环算法错误 | 从回边 source 开始遍历前驱，遇到 header 停止 |
| P1 | 回边检测不完整 | 改为 `dominates(succ, block.id)`（即 `block.id ∈ Dom(succ)`） |
| P1 | Copy Propagation 不更新 Phi | 增加 `Terminator::Jump`/`Break`/`Continue` 的处理 |
| P2 | 无 `verify_mir` | 实现框架并在 `opt::optimize` 每个 pass 后调用 |
| P2 | DFS 遍历顺序 | 改为支配树序遍历 |
| P3 | LSR 是空操作 | 实现 `opt.rs:900-904` 中注释掉的 `replace_reg_in_loop` 逻辑 |
| P3 | JIT 是 stub | 修复 SSA pipeline 的 P0 bug 后，实现 `src/mir/jit.rs` 的 SSA → LLVM IR 转换 |

---

## 第三部分：MIR 类型安全审计

> 审计对象: `src/mir/mod.rs`, `src/mir/lower.rs`, `src/mir/typeinfer.rs`, `src/mir/ssa.rs`, `src/typeck/dispatch.rs`, `src/typeck/hm/mod.rs`, `src/typeck/hm/unify.rs`, `src/typeck/hm/env.rs`, `src/typeck/hm/generalize.rs`

### 3.1 MIR 类型标注

#### 3.1.1 线性 MIR 层完全没有类型信息

`src/mir/mod.rs:32-36`:
```rust
pub struct MirFunction {
    pub params: Vec<String>,   // 只有参数名，没有类型
    pub body: Vec<MirInst>,
    pub n_regs: usize,
}
```

`MirInst` 的寄存器是裸 `usize`：
```rust
pub enum MirInst {
    Const(Reg, Value),
    BinaryOp(Reg, Reg, BinaryOp, Reg),
    Call(Reg, String, Vec<Reg>),
    // ...
}
```

解释器 `run_mir` 用 `Vec<Value>` 保存寄存器值 (`src/mir/interp.rs:36`)。`Value` 是运行时动态类型枚举，但 **寄存器本身没有静态类型槽位**。

#### 3.1.2 SSA 层类型推断盲区

SSA 层有 `types: Vec<RegType>` (`src/mir/ssa.rs:34`)，但：
- 初始化为空 (`types: Vec::new()`)
- 只由 `infer_types` 填充，而 `infer_types` 只在 `with jit` 路径调用
- 类型信息**不回写到线性 MIR**

`infer_inst_type` (`src/mir/typeinfer.rs`) 的盲区：

| 指令 | 返回值 | 实际推导类型 | 行号 |
|------|--------|------------|------|
| `Const(value)` | `Some(value_type(value))` | Int/Float/Bool/String/Nil/List/Dict | `typeinfer.rs:172` |
| `Var` | `None` | ** stays `Any` ** | `typeinfer.rs:173` |
| `Call` | `None` | ** stays `Any` ** | `typeinfer.rs:187` |
| `MethodCall` | `None` | ** stays `Any` ** | `typeinfer.rs:219` |
| `Pipe` | `None` | ** stays `Any` ** | `typeinfer.rs:220` |
| `BinaryOp` | `Some(infer_binary_type(lt, rt))` | Int/Float/Bool/Any | `typeinfer.rs:174-186` |
| `ListLit` | 只看**第一个元素**类型 | `List(first_elem_type)` | `typeinfer.rs:188-197` |
| `DictLit` | `Some(Dict([String, Any]))` | 键 String，值 Any | `typeinfer.rs:199` |
| `Prompt` | `Some(String)` | String | `typeinfer.rs:221` |

**最严重的问题：**
- `Call`/`MethodCall`/`Pipe` 的返回类型永远是 `Any`。这意味着 `ai.chat(...)` 的返回值在 MIR 层是 `Any`，没有任何类型检查。
- `Var` 永远是 `Any`。环境中的变量在 SSA 层是不可见的。
- `ListLit` 只看第一个元素。`[1, "a"]` 的类型是 `List(Int)`，不会触发不匹配警告。

`merge_types` (`typeinfer.rs:280-302`) 实现了基本的数值提升，但 **没有不匹配错误**。类型推断是“最宽松合并”，不是“严格检查”。

### 3.2 泛型与单态化

#### 3.2.1 MIR 层不做泛型单态化

HM 层使用 `Type::TypeVar` 处理闭包类型 (`src/typeck/hm/mod.rs:70-88`)，但这只是 **类型推断** 的占位符，不是泛型单态化。

Lowering 到 MIR 时：
- `Closure { params, body }` 直接嵌入 `MirFunction` (`src/mir/lower.rs:139-149`)
- `FnDef { name, params, body }` 转为 `Closure + Define(name, reg)` (`src/mir/lower.rs:150-160`)
- **没有** `instantiate(TypeVar, ConcreteType)` 步骤
- **没有** 为不同类型参数生成不同 MIR 体的机制

#### 3.2.2 类型信息在 lowering 时丢弃

HM 推断完成后，`MirExpr.ty` 被写回类型。但 lowering 不读取 `MirExpr.ty`：

```rust
fn lower_mir_expr(&mut self, expr: &MirExpr) -> Result<Reg, String> {
    match &expr.kind {   // <--- 只读 kind，不读 ty
        // ...
    }
}
```

所以即使 HM 推断出了 `list<int>` 或 `result<string, error>`，lowering 也会丢弃这些信息。

### 3.3 AI 原语类型桥接

#### 3.3.1 MIR 层类型表示

| 构造 | MirExprKind | MIR 指令 | MIR 层类型 | HM 层类型 |
|------|------------|---------|----------|---------|
| `ai.chat(cfg, prompt)` | `Call` | `Call(dst, "ai.chat", [cfg, prompt])` | **Any** | `AiResult` |
| `p"hello {name}"` | `Prompt` | `Prompt(dst, [name, ...])` | **String** | `String` |
| `conversation.chat(msg)` | `MethodCall` | `MethodCall(dst, recv, "chat", [msg])` | **Any** | `Any` |

**问题：**
- `ai.chat` 在 `src/typeck/dispatch.rs:116-125` 中签名为 `(AiConfig, String) -> AiResult`，HM 层能检查参数。
- 但 lowering 到 MIR 后，`Call` 的返回类型是 `Any`。MIR 层无法验证 `ai.chat` 的结果是否被正确使用。
- `Prompt` 是唯一在 SSA 类型推断中保留具体类型的 AI 原语 (`typeinfer.rs:221`)。

#### 3.3.2 模型输出的反序列化

**MIR 层没有类型校验指令。**

`src/mir/interp.rs` 中 `ai.chat` 的实际调用通过 `interp.mir_call_function` 分发到 interpreter 层。JSON 反序列化发生在 interpreter 的 `call_function` 实现中，不在 MIR 层。

### 3.4 防御性 lowering 建议

#### 3.4.1 运行时类型检查指令

引入 `TypeCheck` MIR 指令：

```rust
pub enum MirInst {
    // ...
    TypeCheck {
        reg: Reg,
        expected: RegType,
        message: String,
    },
}
```

Lowering `ai.chat` 时：
```rust
// 当前:
Call(r_dst, "ai.chat", [cfg, prompt])

// 防御性:
Call(r_raw, "ai.chat", [cfg, prompt])
TypeCheck { reg: r_raw, expected: RegType::AiResult, message: "ai.chat must return AiResult" }
```

#### 3.4.2 为线性 MIR 增加类型槽位

```rust
pub struct MirFunction {
    pub params: Vec<String>,
    pub body: Vec<MirInst>,
    pub n_regs: usize,
    pub types: Vec<RegType>,  // 新增: 每个寄存器的静态类型
}
```

Lowering 时从 `MirExpr.ty` 写入：
```rust
fn lower_mir_expr(&mut self, expr: &MirExpr) -> Result<Reg, String> {
    let reg = match &expr.kind { ... };
    self.function.types[reg] = expr.ty.to_reg_type();
    Ok(reg)
}
```

### 3.5 测试用例

#### 3.5.1 泛型函数 + AI 原语组合

```mora
fn process<T>(items: list<T>, prompt: string) -> list<T> {
    let result = ai.chat(default_config(), prompt)
    items
}

fn main() {
    let nums = [1, 2, 3]
    let strs = ["a", "b", "c"]
    let r1 = process(nums, "analyze numbers")
    let r2 = process(strs, "analyze strings")
    print(r1)
    print(r2)
}
```

**预期行为：**
- HM 层：`process` 被推断为 polymorphic `∀T. list<T> -> string -> list<T>`
- MIR 层：`process` 只有一份 `MirFunction`，`T` 在 MIR 中是 `Any`
- `ai.chat` 返回 `AiResult`，被忽略

**当前实际行为：**
- HM 层能推断 polymorphic type（如果 HM 实现支持 poly）
- MIR 层 `Call` 返回 `Any`，`ListLit` 只看第一个元素类型
- 没有 monomorphization，`process` 在 MIR 中是单态 `list<Any>`

#### 3.5.2 类型不匹配检测

```mora
fn main() {
    let x: int = ai.chat(default_config(), "return a number")
    print(x)
}
```

**HM 层：** `ai.chat` 返回 `AiResult`，不能赋值给 `int`。应报类型错误。

**MIR 层：** 如果 HM 层允许此赋值，MIR 层完全不检查。`Call` 返回 `Any`，`Copy` 到 `x`，`x` 在 SSA 中是 `Any`。

### 3.6 修复路线图

| 优先级 | 问题 | 修复方向 |
|--------|------|---------|
| P0 | `Call`/`MethodCall`/`Pipe`/`Var` 类型推断返回 `None` | 建立 `MirInst::Call` → callee signature 的映射，从 dispatch table 获取返回类型 |
| P0 | 线性 MIR 无类型标注 | `MirFunction` 增加 `types: Vec<RegType>`，lowering 时写入 `MirExpr.ty` |
| P1 | `ListLit` 只看第一个元素 | 迭代所有元素，取 `merge`；不兼容则标记为 `Any` |
| P1 | AI 原语无运行时类型检查 | 引入 `TypeCheck` 指令或在 lowering 时插入 defensive checks |
| P2 | 无泛型单态化 | 在 lowering 前增加 monomorphization pass |
| P2 | 为 MIR 指令增加 `SideEffect` 标记 | 防止优化器错误移动 AI 调用 |

---

## 第四部分：MIR 执行后端审计

> 审计对象: `src/mir/interp.rs`, `src/mir/mod.rs`, `src/mir/lower.rs`, `src/mir/ssa.rs`, `src/value.rs`, `src/flow.rs`, `src/interpreter/mod.rs`, `src/mir/jit.rs`

### 4.1 架构总览

mora-lang 的 MIR 执行后端是 **线性解释器**，没有独立的字节码层。SSA 图仅用于 `with jit { ... }` 路径，但 JIT 当前是 stub，实际执行始终 fallback 到线性 MIR 解释器。

```
MirExpr --[lower]--> Linear MIR (Vec<MirInst>) --[interp]--> Value
                                |
                                v
                         SSA Graph (BasicBlock + Terminator + Phi)
                                |
                                v
                         JIT (stub, not implemented)
```

**关键事实：**
- 线性 MIR 是 register-based（`Reg = usize`），不是 stack-based
- 寄存器堆是 `Vec<Value>`，大小在 `MirFunction.n_regs`
- 命名变量存在 `Environment`（`HashMap<String, Arc<Mutex<Value>>>`）
- 没有 `StorageLive`/`StorageDead` 指令
- 没有独立的字节码验证器
- `run_mir` 是唯一的执行入口，通过 `pc`（program counter）在 `Vec<MirInst>` 上步进

### 4.2 解释器核心循环安全性

```rust
// src/mir/interp.rs:18-709
pub fn run_mir(
    func: &MirFunction,
    interp: &mut Interpreter,
    env: &mut Environment,
) -> Result<Value, String> {
    let task_registry: HashMap<&str, (&[String], &MirFunction)> = ...;
    let mut regs: Vec<Value> = vec![Value::Nil; func.n_regs];
    let mut pc: usize = 0;

    while pc < func.body.len() {
        match &func.body[pc] {
            MirInst::Const(dst, v) => {
                regs[*dst] = v.clone();
                pc += 1;
            }
            MirInst::Var(dst, name) => {
                regs[*dst] = env.get(name).unwrap_or(Value::Nil);  // ⚠️ 静默 Nil
                pc += 1;
            }
            MirInst::Copy(dst, src) => {
                regs[*dst] = regs[*src].clone();
                pc += 1;
            }
            MirInst::BinaryOp(dst, l, op, r) => {
                let lv = regs[*l].clone();
                let rv = regs[*r].clone();
                regs[*dst] = eval_binary(lv, op, rv)?;  // ⚠️ i64 溢出可能 panic
                pc += 1;
            }
            MirInst::Jump(lbl) => {
                pc = *lbl;  // ⚠️ 不检查 lbl 越界
            }
            MirInst::JumpIf(cond, lbl) => {
                if is_truthy(&regs[*cond]) { pc = *lbl; } else { pc += 1; }
            }
            MirInst::JumpIfNot(cond, lbl) => {
                if !is_truthy(&regs[*cond]) { pc = *lbl; } else { pc += 1; }
            }
            MirInst::Return(r) => {
                return Ok(r.map_or(Value::Nil, |r| regs[r].clone()));
            }
            MirInst::Break(lbl) | MirInst::Continue(lbl) => {
                pc = *lbl;  // ⚠️ 不验证 lbl 是否真的是 loop exit/header
            }
            MirInst::Call(dst, callee, args) => {
                let arg_vals: Vec<Value> = args.iter().map(|r| regs[*r].clone()).collect();
                let result = if let Some((task_params, task_func)) = task_registry.get(callee) {
                    let mut child_env = env.clone();
                    for (i, param) in task_params.iter().enumerate() {
                        let val = arg_vals.get(i).cloned().unwrap_or(Value::Nil);
                        child_env.define(param.clone(), val, false);
                    }
                    run_mir(task_func, interp, &mut child_env)  // ⚠️ 递归无深度限制
                } else {
                    interp.mir_call_function(callee, arg_vals)
                };
                let result = result?;
                regs[*dst] = result;
                pc += 1;
            }
            // ... 其他指令 ...
        }
    }
    Ok(Value::Nil)  // ⚠️ pc 越界时静默返回 Nil
}
```

#### 安全性总结

| 方面 | 状态 | 说明 |
|------|------|------|
| 指令分派 | ✅ O(1) | `Vec<MirInst>` 索引，无线性扫描 |
| 寄存器边界 | ✅ | `func.n_regs` 初始化，lowering 保证索引合法 |
| PC 越界 | ⚠️ | `Jump`/`JumpIf`/`JumpIfNot` 目标不检查越界。越界时 while 退出，静默返回 Nil |
| 环境读取 | ⚠️ | `Var`/`LoadEnv` 未绑定变量返回 Nil，不报错 |
| 递归深度 | ⚠️ | `run_mir` 递归调用自身。无栈深度限制，恶意代码可导致栈溢出 |
| 值克隆 | ✅ | `Clone` 深拷贝，无引用别名问题 |
| 类型安全 | ⚠️ | `eval_binary` 做类型检查，但 `Call`/`MethodCall` 不检查返回值类型 |

### 4.3 字节码验证器

mora-lang **没有独立的字节码层**。线性 MIR (`Vec<MirInst>`) 本身就是字节码。以下验证器应在 `lower.rs` 产出 `MirFunction` 后、`run_mir` 执行前调用。

#### 4.3.1 线性 MIR 验证器检查清单

```rust
// src/mir/verify.rs (建议新增)

pub fn verify_mir_linear(func: &MirFunction) -> Result<(), Vec<MirVerifyError>> {
    let mut errors = Vec::new();
    let body = &func.body;
    let n = body.len();

    // 1. 寄存器索引合法性
    for (pc, inst) in body.iter().enumerate() {
        // 检查所有读写 reg 的指令
    }

    // 2. 跳转目标合法性
    for (pc, inst) in body.iter().enumerate() {
        match inst {
            MirInst::Jump(lbl) => {
                if *lbl >= n {
                    errors.push(MirVerifyError { pc,
                        message: format!("Jump target {} out of bounds", lbl) });
                }
            }
            MirInst::JumpIf(_, lbl) | MirInst::JumpIfNot(_, lbl) => {
                if *lbl >= n { errors.push(...); }
            }
            MirInst::Break(lbl) | MirInst::Continue(lbl) => {
                if *lbl >= n { errors.push(...); }
            }
            _ => {}
        }
    }

    // 3. 递归子函数验证（TaskDef/Closure/Transaction 等）

    // 4. 不可达代码检测（可选，保守）

    if errors.is_empty() { Ok(()) } else { Err(errors) }
}
```

#### 检查项完备性

| 检查项 | 覆盖 | 说明 |
|--------|------|------|
| 寄存器索引越界 | ✅ | 所有读写 reg 的指令 |
| 跳转目标越界 | ✅ | Jump/JumpIf/Break/Continue |
| 子函数递归验证 | ✅ | TaskDef/Closure/Transaction/WithConfig 等 |
| 栈深度一致性 | N/A | register-based IR，无操作数栈 |
| 类型一致性 | ❌ | 线性 MIR 无类型信息，无法检查 |
| 跳转目标合法性 | ✅ | 只能跳到 Label 位置 |
| 未初始化使用 | ❌ | `Var`/`LoadEnv` 未绑定返回 Nil，不报错 |

### 4.4 内存布局

#### 4.4.1 Aggregate lowering

**mora-lang 没有将 Aggregate lowering 到内存。** MIR 层只处理堆值：

| 构造 | MIR 指令 | 运行时表示 | 内存布局 |
|------|---------|-----------|---------|
| `[1, 2, 3]` | `ListLit(dst, [r1, r2, r3])` | `Value::List(Vec<Value>)` | 堆分配 `Vec`，元素是 `Value` 枚举 |
| `{"a": 1}` | `DictLit(dst, [("a", r1)])` | `Value::Dict(HashMap<String, Value>)` | 堆分配 `HashMap` |
| `struct Foo { x, y }` | `StructDef { name, fields }` | `Value::Dict` 只存元数据 | **无字段访问指令** |
| `enum Bar { A, B }` | `EnumDef { name, variants }` | `Value::Dict` 只存元数据 | **无 discriminant 或 variant payload** |

**关键问题：**
- `StructDef` 只把 `__struct_fields__` 列表注册到 `Environment`，不生成构造函数或字段访问代码。
- `EnumDef` 只把 variant 名映射到字符串，不生成 discriminant 或 match 代码。
- 没有 `StructAccess`/`EnumConstruct` MIR 指令。

#### 4.4.2 FFI 交互

**不存在。** mora-lang 的 MIR 没有：
- `extern "C"` 声明
- `repr(C)` 类型
- 指针类型或 unsafe 块
- 与 Rust/C 直接内存共享的机制

所有外部交互通过 `interp.mir_call_function` / `interp.mir_call_method` 分发到 interpreter 层，由 Rust 代码处理序列化/反序列化。

### 4.5 错误处理与 Panic

#### 4.5.1 Assert 指令

**`Assert` 没有 lowering 到 MIR。**

`src/mir/expr.rs:278` 定义了 `BuiltinOp::Assert`，但 `src/mir/lower.rs` 没有处理它。`MirInst` 枚举中也没有 `Assert` 变体。

运行时断言由 `MirInst::Eval` 提供 (`interp.rs:599-628`)。

**缺失：**
- 除零检查：`BinaryOp::Div`/`Mod` 在 `eval_binary` 中检查，但 `numeric_op` 使用 `a / b`，Rust 整数除零会 panic！
- 数组越界：`index_value` 和 `index_assign_value` 返回 `Err`，安全
- 类型断言：无运行时 `TypeCheck` 指令

#### 4.5.2 Panic / Unwind

**mora-lang 的 MIR 解释器不处理 panic/unwind。**

`run_mir` 使用 `Result<Value, String>` 传播错误，不使用 panic。但以下路径可能导致 panic：

| 位置 | 操作 | panic 原因 |
|------|------|-----------|------|
| `flow.rs:103` | `Value::Int(a) + Value::Int(b)` | i64 加法 debug 模式溢出 |
| `flow.rs:189` | `op(af, bf).round() as i64` | f64 cast 不会 panic |
| `interp.rs:88` | `map.insert(k.clone(), ...)` | HashMap 可能 OOM |
| `interp.rs:216` | `interp.mir_call_function(...)` | 如果内置函数 panic，传播到 `run_mir` |
| `interp.rs:73` | `run_mir(task_func, interp, &mut child_env)` | 递归深度无限制 |

**无 `catch_unwind`：** 在整个 `src/mir/` 和 `src/interpreter/` 中搜索 `catch_unwind` 返回零结果。这意味着任何 panic 都会 unwind 整个调用栈，直到 main 函数，然后 abort。

#### 4.5.3 事务回滚清理

```rust
MirInst::Transaction { body, compensation } => {
    let mut child_env = env.clone();
    let result = run_mir(body, interp, &mut child_env);
    match result {
        Ok(_) => {
            for (name, val) in child_env.iter() {
                env.define(name, val, false);
            }
            pc += 1;
        }
        Err(_) => {
            let mut comp_env = env.clone();
            let _ = run_mir(compensation, interp, &mut comp_env);
            return Err("Transaction rolled back".to_string());
        }
    }
}
```

**问题：**
- 事务成功时，child_env 的所有 binding 合并回 env，但原来的 binding 不会被移除。
- 回滚时 `compensation` 的执行结果被忽略（`let _ = ...`）。
- `Rollback` 指令直接 `return Err(...)`，不执行任何 cleanup。

#### 4.5.4 损坏 MIR 处理

```rust
MirInst::Jump(lbl) => {
    pc = *lbl;  // 不检查 lbl >= body.len()
}
```

如果 `lbl >= body.len()`，while 循环条件 `pc < func.body.len()` 失败，循环退出，返回 `Ok(Value::Nil)`。

**这不是错误，是静默成功。** 损坏的 MIR（错误的跳转目标）会被解释为"正常结束，返回 Nil"。

### 4.6 Fuzzing 策略

#### 4.6.1 Layer 1: 原生线性 MIR Fuzzing

直接构造 `MirFunction`，绕过 lowering，测试 `run_mir`：

```rust
// tests/fuzz_mir.rs
fn random_mir_program(seed: u64) -> MirFunction {
    let mut rng = seeded_rng(seed);
    let mut body = Vec::new();
    let mut n_regs = 1;
    let mut pc = 0;

    for _ in 0..rng.range(1..50) {
        let inst = match rng.range(0..10) {
            0 => MirInst::Const(rng.range(0..n_regs), random_value(&mut rng)),
            1 => {
                let src = rng.range(0..n_regs);
                let dst = n_regs; n_regs += 1;
                MirInst::Copy(dst, src)
            }
            2 => {
                let l = rng.range(0..n_regs);
                let r = rng.range(0..n_regs);
                let dst = n_regs; n_regs += 1;
                MirInst::BinaryOp(dst, l, random_binary_op(&mut rng), r)
            }
            3 => {
                let lbl = rng.range(0..body.len().max(1));
                let cond = rng.range(0..n_regs);
                MirInst::JumpIf(cond, lbl)
            }
            // ... 其他指令 ...
        };
        body.push(inst);
        pc += 1;
    }
    body.push(MirInst::Return(None));

    MirFunction { params: vec![], body, n_regs }
}
```

**测试属性：**
- 不崩溃（no panic）
- 不无限循环（设置执行步数上限，如 10,000 步）
- `run_mir` 返回 `Ok` 或 `Err`，不 panic

#### 4.6.2 Layer 2: Source-level Fuzzing

通过 `parse_code` + `lower_program_from_mir` 生成 MIR：

```rust
fn fuzz_source(source: &str) {
    let exprs = match parse_code(source) { Ok(e) => e, Err(_) => return };
    let func = match lower_program_from_mir(exprs) { Ok(f) => f, Err(_) => return };
    if let Err(errors) = verify_mir_linear(&func) { return; }

    let mut interp = Interpreter::new();
    let env = Environment::new();
    let result = std::panic::catch_unwind(|| {
        run_mir(&func, &mut interp, &mut env)
    });

    match result {
        Ok(Ok(_)) => {},
        Ok(Err(_)) => {},  // 运行时错误是 expected
        Err(_) => panic!("INTERPRETER PANICKED on source: {}", source),
    }
}
```

#### 4.6.3 Layer 3: Differential Fuzzing

对同一源代码，比较解释器路径和（未来）JIT 路径的结果：

```rust
fn differential_fuzz(source: &str) {
    let exprs = parse_code(source).unwrap();
    let func = lower_program_from_mir(exprs).unwrap();

    let mut interp1 = Interpreter::new();
    let env1 = Environment::new();
    let result_interp = run_mir(&func, &mut interp1, &mut env1);

    let mut interp2 = Interpreter::new();
    let env2 = Environment::new();
    let result_jit = run_mir_with_jit(&func, &mut interp2, &mut env2);

    assert_eq!(result_interp, result_jit, "differential mismatch");
}
```

#### 4.6.4 关键 Fuzzing 场景

| 场景 | 构造方法 | 预期结果 |
|------|---------|---------|
| 空 body | `Return(None)` | 返回 Nil，不崩溃 |
| 最大寄存器索引 | `Copy(999, 0)` 但 `n_regs = 1` | `verify_mir` 捕获越界 |
| 自环 Jump | `Jump(0)` | 执行步数上限触发超时 |
| 除零 | `BinaryOp(dst, int_reg, Div, zero_reg)` | `Err`（如果修复了 panic） |
| 数组越界 | `Index(dst, list_reg, out_of_bounds_reg)` | `Err("index ... out of bounds")` |
| 未初始化寄存器 | `Return(Some(999))` | 返回 `Nil`（因为 zero-init） |
| 深层递归 | `Call` 链深度 1000 | 栈溢出（需要 catch_unwind） |
| 事务嵌套 | `Transaction { body: Transaction { ... }, ... }` | 正常或 Err，不泄漏 |

### 4.7 修复路线图

| 优先级 | 问题 | 修复方向 |
|--------|------|---------|
| P0 | Jump 目标越界静默返回 Nil | 检查 `lbl < body.len()`，越界返回 `Err("invalid jump target")` |
| P0 | i64 加法 debug panic | 使用 `checked_add`/`saturating_add`，溢出返回 `Err` |
| P0 | 递归无深度限制 | 引入 `call_depth` 参数，超过阈值返回 `Err("call stack overflow")` |
| P1 | 无线性 MIR 验证器 | 实现 `verify_mir_linear`，在 lowering 后和 `run_mir` 入口调用 |
| P1 | Var/LoadEnv 静默 Nil | 改为返回 `Err("undefined variable: ...")` |
| P1 | Assign 忽略返回值 | `env.assign(name, val)` 的返回值应检查 |
| P2 | 无 Assert MIR 指令 | 增加 `MirInst::Assert { cond, message }` |
| P2 | Struct/Enum 无字段访问 | 增加 `StructAccess` 和 `EnumConstruct` 指令 |
| P2 | JIT 是 stub | 修复 SSA pipeline 的 P0 bug 后，实现 `jit.rs` |
| P3 | 无类型标注 MIR | `MirFunction` 增加 `types: Vec<RegType>` |
| P3 | 无 unwind safety | 增加 `LandingPad` 机制和 `StorageLive`/`StorageDead` |
| P3 | 无 FFI | 增加 `ExternCall` 指令和 `repr(C)` 类型布局 |

---

## 附录：优先级修复路线图总览

### P0 — 立即修复（影响正确性）

| # | 问题 | 文件:行号 | 影响的部分 |
|---|------|----------|-----------|
| 1 | Match lowering eagerly evaluates all arm bodies | `lower.rs:184-217` | Lowering |
| 2 | Phi incoming 永远为空 | `ssa.rs:774-778` | SSA |
| 3 | 无 Terminator 块默认 Return(None) | `ssa.rs:568` | SSA |
| 4 | DynTrait 丢弃 trait_name/generics | `lower.rs:241-256` | Lowering |
| 5 | Jump 目标越界静默返回 Nil | `interp.rs:256,260,266,276` | Runtime |
| 6 | i64 加法 debug panic | `flow.rs:103` | Runtime |
| 7 | 递归无深度限制 | `interp.rs:73,243,322,...` | Runtime |

### P1 — 近期修复（影响安全性与可维护性）

| # | 问题 | 影响的部分 |
|---|------|-----------|
| 1 | `&&`/`||` 未实现 | Lowering |
| 2 | `while`/`for` 未实现 | Lowering |
| 3 | 自然循环算法错误 | SSA/Opt |
| 4 | 回边检测不完整 | SSA/Opt |
| 5 | 无线性 MIR 验证器 | Runtime |
| 6 | Var/LoadEnv 静默 Nil | Runtime |
| 7 | Call/MethodCall/Pipe/Var 类型推断返回 None | Type System |

### P2 — 中期改进（功能缺失）

| # | 问题 | 影响的部分 |
|---|------|-----------|
| 1 | 无 StorageLive/StorageDead | Runtime |
| 2 | 无 Assert MIR 指令 | Runtime |
| 3 | Struct/Enum 无字段访问 | Lowering |
| 4 | ListLit 只看第一个元素 | Type System |
| 5 | 无泛型单态化 | Type System |
| 6 | JIT 是 stub | SSA/JIT |

### P3 — 长期架构

| # | 问题 | 影响的部分 |
|---|------|-----------|
| 1 | 闭包捕获整个环境 | Lowering |
| 2 | Char lowering 为 String | Lowering |
| 3 | 无类型标注 MIR | Type System |
| 4 | 无 unwind safety | Runtime |
| 5 | 无 FFI | Runtime |
| 6 | 无 fuzzing 基础设施 | Testing |

---

*报告生成时间: 2026-07-25*  
*审计工具: ZCode Agent + 人工审查*  
*基线: `main` branch, commit `e66d118`*
