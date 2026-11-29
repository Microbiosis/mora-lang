# 去 AST 化的边界：MirExpr 前端树定位（v0.75.19）

> 本文回应架构审计的结论：**真正的「树」是 MirExprKind——V3 前端产物**。
> 目标是讲清三件事：(1) 它现在是运行态 AST 吗——不是；(2) 它为什么还在；
> (3) 完整语言的扩展空间如何不锁死在这棵树上。

## 1. 事实基线（v0.75.19）

```
源码 ──lexer──▶ token ──ParserV3──▶ MirExpr[] ──lower──▶ MirInst[] ──run_mir──▶ 值
               (词法)                (前端树)      (单遍)    (指令流/运行态)
```

- **运行态只有指令流**：`MirInst`（59 原语）+ `MirFunction`。树解释器
  （AST v2 `execute`）在 v0.55 已删除——不存在「运行态 AST」。
- **MirExpr 是编译期树**：ParserV3 输出、lower 输入。生命周期是单次
  `parse → lower` 调用，程序跑起来后**没有任何树被保留或遍历**。
- **它是「语法树形态」的前端桥梁**，不是运行态残留。

## 2. 为什么它还在（run-compile 边界）

MirExpr 存在的理由是编译器结构，不是运行时：

1. **typeck 依赖树**：HM 推断（`check_program_mir`）遍历 `MirExprKind`
   做全程序类型检查。若直接对 `MirInst` 做，SSA 重命名会丢失源码级
   变量名与作用域边界（定义/使用配对），错误定位退化。
2. **多遍 lower 的载体**：lower 需要先收集顶层声明（`task`/`struct`/
   `enum`/`type`/`import`）再生成指令。MirExpr 提供声明级结构；
   直接 token → MirInst 需要同等的中间结构。
3. **闭包/循环/匹配的 body 嵌套**：lower 对 `Closure`/`Match`/`Loop`
   的 body 递归另建 `MirFunction`。树的嵌套正好对应指令的嵌套。

结论：**MirExpr 在 run-compile 边界上，属于编译期（前端）**。去 AST 化
已完成的是「运行态去树」，未完成的是「编译前端也去树」——后者是 v1.0
可选的演进，不是技术债。

## 3. 增量移除路径（架构不锁定在树上）

如果未来要把「编译前端也去树」，路径是分段的，不会一次性推翻：

### 3.1 与 ParserV3 同构的变体（约 26/29）
`Literal/Variable/Binary/Call/MethodCall/Pipe/List/Dict/If/Match/While/
Loop/Assign/IndexAssign/Return/Break/Continue/And/Or/Grouping/Expr/
Prompt/Import/MacroDef/Sequence`——这些是**单遍可处理**的表达式形态：
parse 到表达式就立即发指令（递归下降 + 寄存器分配），不必先建树。
纯流式 lexer → 指令可直接替代。

### 3.2 结构型变体（3/29，多遍依赖）
`FnDef/StructDef/EnumDef/TypeAlias/Orchestrate` 需要「先收集声明、后发
指令」的两遍结构。替代方案是**显式声明收集表**（`HashMap<name, ...>`），
声明不建树、只登记签名——typeck 的符号表（M3 `imports.rs`）已经是这个
形状，可推广为编译前端唯一的「结构」持有者。

### 3.3 保持的约束
- 运行态零 AST（已达成，不得回退）。
- typeck 错误定位（行/列）质量不因前端重构下降。
- `MirInst` 是运行时原语集——词面/树形只是前端形态，原语集不受影响
  （v0.75.19 已实证：删 59 个词面零触及原语）。

## 4. 与「脚本语言天花板」原则的关系

拒绝脚本天花板的四条原则在本边界上的落点：

| 原则 | 落点 |
|---|---|
| 不回避类型系统设计 | `MirExprKind` 是 typeck 的输入——静态类型的载体在编译前端，不在运行时 |
| 运行时最小化 | 运行态已只有指令流；MirExpr 不进运行时，不增加运行时体积 |
| 零成本抽象为默认 | 前端树单遍丢弃；无持久化、无 GC 关联 |
| 向后不兼容是设计特权 | 前端形态演进不承诺 v0.x 源码兼容（v0.75.19 已演示词面收敛） |

## 5. 一句话

MirExpr 是编译前端桥（run-compile 边界的编译侧），运行态零 AST；
增量移除路径已具备（流式单遍 + 显式声明收集表），不锁定在树上。
