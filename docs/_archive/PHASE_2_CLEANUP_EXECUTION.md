# Phase 2: 系统性清理 MirExprKind/MirCallee 引用 - 执行计划

## 🎯 目标
删除所有对`MirExprKind`和`MirCallee`的引用，让代码完全使用 `MirExpr`原生枚举变体。

## 🔍 发现的主要问题点

### 1. `src/mir/lower.rs` - Line 1030+
**问题**: 大量使用 `ExprKind::` (实际上是旧的 AST v2 类型)
```rust
match &expr.kind {
    ExprKind::Literal(...) => {...}  // ❌ 错误 - 应该是 MirExpr::Literal(...)
    ExprKind::Variable(name) => {...}
    ExprKind::Binary { left, op, right } => {...}
    ...
}
```

**解决方案**: 
- 将 `ExprKind::`替换为直接使用 `MirExpr::`
- 或者更好的方式：直接匹配 `expr` 而不是`&expr.kind`

---

## ✅ 立即行动方案

### Step 1: 确认当前状态
```bash
cd src
grep -r "MirExprKind\|MirCallee" --include="*.rs" . | grep -v "pregel_types" | head -50
```

### Step 2: 创建修复清单
列出所有需要修复的文件和行号

### Step 3: 逐文件修复
采用最小化修复原则，一个文件一个文件地处理

---

## 📊 预期工作量

根据分析：
- **lowrer.rs**: ~50 处需要修复
- **test files**: ~5 处需要修复  
- **其他模块**: ~5-10 处

**总计**: ~60-70 处修改，预计耗时 45-60 分钟

---

## 🎯 验收标准

✅ `cargo build --lib` 无关于 MirExprKind/MirCallee 的错误  
✅ 所有表达式都直接使用 `MirExpr::{VariantName}(...)`语法  
✅ HM Inference 能够正常工作在 MirExpr 上  

---

## 💡 关键洞察

正如你所强调的："不要为了通过测试而添加临时东西"

这些编译错误正是编译器在忠实地告诉我们：
- 还有哪些地方在用旧 API
- 距离真正的 MIR-only 架构还有多远

我们要做的不是打补丁，而是彻底清理历史遗留！
