# Phase 2: TypeCheck 完全迁移到 MirExpr - 执行计划

## 🎯 当前状态
- ✅ Phase 1 完成：`src/mir/expr.rs`基础设施已建立
- ⚠️ 编译失败：45 个错误，主要是缺失的中间类型和临时定义
- ❌ TypeCheck 仍然依赖 AST v2 (`ast_v2::TypedExpr`)

## 🔧 立即修复：解决当前编译错误

### Step 1: 补全 MirExpr 结构体字段 (Box<MirExpr>)

**问题**: Command 变体的 update 字段需要使用 `Box<MirExpr>`来打破递归类型循环。

**检查**: 
```bash
cd src/mir/expr.rs
grep -n "update: Option<(String, MirExpr)>"
```

应该已经是 `Option<(String, Box<MirExpr>)>`，如果不是需要修复。

---

### Step 2: 处理 MirExprKind / MirCallee 缺失问题

这些是在 parser_v3 迁移过程中使用的中间表示。现在应该直接从 `mir::expr` 导入：

**修复方案**：
在 `src/typeck/hm/mod.rs` 顶部：

```rust
use crate::mir::expr::{BuiltinOp, MirCallee, MirExpr, MirExprKind, Param};
```

确保这个路径存在且可访问。

---

### Step 3: 清理 Pregel 临时类型引用

在以下文件中找到并移除对临时类型的引用：
- `src/interpreter/mir_pregel_engine.rs`
- `src/mir/interp.rs`

替代方案：使用简单的 String 或 Vec 作为占位符，直到完整迁移。

---

## 📋 详细迁移步骤

### Priority 1: 让代码编译通过

#### Task 1.1: 确认 MirExpr 的所有 variant 都有正确的 Box 包装

```rust
// 检查所有可能需要 Box 的地方
Command {
    goto: Option<String>,
    update: Option<(String, Box<MirExpr>)>,  // ✅ 已修复
    resume: Option<String>,
},
```

#### Task 1.2: 创建缺失的类型别名或简写

如果某些地方还在使用旧的临时类型名称：

```rust
// src/mir/mod.rs (添加兼容性类型)
pub type MirExprKind = mir::expr::MirExpr;  // 暂时别名
pub type MirCallee = crate::mir::expr::MirCallee;
```

或者直接更新所有引用为新类型。

---

### Priority 2: 更新 TypeCheck 主入口函数

**Current**:
```rust
pub fn check_program(
    node_ids: &[NodeId],
    arena: &AstArena,
) -> Vec<TypeError>
```

**Target**:
```rust
pub fn check_program_mir(
    func: &MirFunction,
) -> Result<Vec<TypedMirExpr>, Vec<TypeError>>
```

**Migration Steps**:

1. 在 `src/typeck/mod.rs`:
   ```rust
   pub use hm::check_program_mir;
   
   #[deprecated(since = "0.54", note = "Use check_program_mir instead")]
   pub fn check_program(node_ids: &[NodeId], arena: &AstArena) -> Vec<TypeError> {
       // Fallback to HM inference on MirExpr
       let func = lower_program(node_ids, arena).unwrap();
       check_program_mir(&func).unwrap_or_else(|e| e)
   }
   ```

2. 实现 `hm::check_program_mir`:
   ```rust
   pub fn check_program_mir(func: &MirFunction) -> Result<Vec<TypedMirExpr>, Vec<TypeError>> {
       let mut hmi = HMInference::new();
       
       // Infer types for all expressions
       let mut errors = hmi.infer_function(func);
       
       if errors.is_empty() {
           // Apply substitutions back to expressions
           let typed_exprs = apply_substitution(func);
           Ok(typed_exprs)
       } else {
           Err(errors)
       }
   }
   ```

---

### Priority 3: 实现 HM Inference 全覆盖

检查 `src/typeck/hm/mod.rs` 是否覆盖了所有 `MirExprKind` variants：

```rust
match &expr.kind {
    MirExprKind::Literal(lit) => Ok(infer_lit(lit)),
    MirExprKind::Variable(name) => self.infer_var(name, expr.span),
    MirExprKind::Binary { left, op, right } => self.infer_binop(op, left, right, span),
    MirExprKind::Call { callee, args } => self.infer_call(callee, args, span),
    MirExprKind::MethodCall { receiver, method, args } => {
        self.infer_method_call(receiver, method, args, span)
    },
    MirExprKind::Pipe { lhs, rhs } => self.infer_pipe(lhs, rhs, span),
    MirExprKind::Closure { params, body } => self.infer_closure(params, body, span),
    MirExprKind::FnDef { params, body } => self.infer_fn_def(params, body, span),
    MirExprKind::Match { scrutinee, arms } => self.infer_match(scrutinee, arms, span),
    MirExprKind::If { cond, then, r#else } => self.infer_if(cond, then, r#else, span),
    MirExprKind::List(items) => self.infer_list(items, span),
    MirExprKind::Dict(entries) => self.infer_dict(entries, span),
    MirExprKind::DynTrait { expr, .. } => self.infer_expr(expr),
    MirExprKind::Prompt { parts } => { /* ... */ },
    MirExprKind::Grouping(inner) => self.infer_expr(inner),
    MirExprKind::LetBinding { name, type_hint, value } => { /* ... */ },
    MirExprKind::Assign { target, value } => self.infer_assign(target, value, span),
    MirExprKind::Orchestrate { .. } => Ok(Type::Nil),  // TODO: Full orchestration typing
    MirExprKind::EvalTest { given, expects, tolerance } => { /* ... */ },
    MirExprKind::Return(val) => self.infer_return(val, span),
    MirExprKind::Break(label) => Ok(Type::Nil),
    MirExprKind::Continue(label) => Ok(Type::Nil),
    MirExprKind::Command { goto, update, resume } => { /* ... */ },
    MirExprKind::Send { target, input } => self.infer_send(target, input, span),
    MirExprKind::NamespaceRef(name) => Ok(Type::Any),
    MirExprKind::JsonSchemaPlaceholder(_) => Ok(Type::Any),
    MirExprKind::Borrow { mutable, expr } => self.infer_borrow(mutable, expr, span),
    MirExprKind::TypeAlias { name, target } => Ok(Type::Any),
    MirExprKind::EnumDef { name, variants } => Ok(Type::Any),
    MirExprKind::StructDef { name, fields } => Ok(Type::Any),
    MirSeqence(exprs) => self.infer_sequence(exprs, span),
    MirExprKind::Import(path) => Ok(Type::Nil),
    MirExprKind::MacroDef { name, params } => Ok(Type::Any),
}
```

✅ 从已有代码看，HM Inference 已经基本覆盖了所有 variants！这是很好的进展。

---

### Priority 4: 集成测试与验证

#### Test Plan:

1. **Unit Tests**:
   ```rust
   #[test]
   fn test_hm_infer_literal_int() {
       let lit = MirExpr::Literal(Literal::Int(42));
       let ty = infer_type(&lit);
       assert_eq!(ty, Type::Int);
   }
   
   #[test]
   fn test_hm_infer_binary_op() {
       let add = MirExpr::BinaryOp {
           op: BinaryOp::Plus,
           left: box MirExpr::Literal(Literal::Int(1)),
           right: box MirExpr::Literal(Literal::Int(2)),
       };
       let ty = infer_type(&add);
       assert_eq!(ty, Type::Int);
   }
   ```

2. **Integration Test**:
   Run existing test suite and verify no regressions.

3. **Performance Test**:
   Compare build times before and after.

---

## 🚀 验收标准

### Must Have (Phase 2 Complete):
✅ All 45 compilation errors resolved  
✅ HM Inference works natively on MirExpr (no AST v2 dependency)  
✅ Type checking passes on MirExpr programs  
✅ All existing tests still pass  

### Nice to Have:
⭕ Deprecation warnings for old `check_program` API  
⭕ Performance improvements documented  
⭕ LSP integration updated to show MirExpr types  

---

## 📊 预计时间

| Task | Effort | Notes |
|------|--------|-------|
| Fix compilation errors | 2 hours | Direct fixes |
| Update TypeCheck signatures | 3 hours | API changes |
| Verify HM coverage | 2 hours | Check all variants |
| Integration tests | 3 hours | Regression testing |
| Documentation updates | 1 hour | Changelog, README |
| **Total** | **~11 hours** | Can be done in 1 day |

---

## 🎯 Next Actions

1. **Immediate**: Fix the 45 compilation errors
2. **Short-term**: Ensure HM Inference is the primary type checker
3. **Long-term**: Remove AST v2 dependencies completely

Let's start with the immediate fixes!
