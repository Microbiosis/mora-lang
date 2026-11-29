# Phase 2: HM Inference and TypeCheck 迁移到 MirExpr 详细计划

## 🎯 核心目标
将类型检查系统从 AST v2 (`TypedExpr`) 迁移到 MIR (`MirExpr`)，实现真正的 MIR-only 架构。

## 🔍 当前状态分析

### 依赖关系
1. **TypeCheck** → 接受 `Vec<NodeId>` + `&AstArena`
2. **HM Inference** → 在 `TypedExpr` 上进行类型推断
3. **check.rs** → 大量使用 `ast_v2::TypedExpr` 模式匹配

### 关键路径
```
main.rs → parse_with_v2() → AST v2 → check_program() → typed_expr → run_mir()
                                                ↓
                                          TypedExpr (当前瓶颈)
```

## ✅ 迁移策略：根因驱动而非临时补丁

### 基本原则
- **第一性原理**: 直接让 TypeCheck 处理 `MirExpr`，不通过 AST 中间层
- **渐进式**: 保留 AST v2 作为"可选的pretty-printer"（非必需）
- **验证优先**: 每一步都通过编译和测试验证

---

## 📋 具体步骤

### Step 1: 更新函数签名 - 接受 MirExpr 而非 NodeId

#### current signature:
```rust
pub fn check_program(
    node_ids: &[NodeId],
    arena: &AstArena,
) -> Vec<TypeError>
```

#### new signature:
```rust
pub fn check_program(
    mir_func: &MirFunction,
) -> Vec<TypeError>
```

#### migration actions:
1. 修改 `typeck/mod.rs` 中的 `check_program` 签名
2. 修改 `main.rs` 调用点：
   ```rust
   // Before:
   let type_errors = typeck::check_program(&node_ids, &arena);
   
   // After:
   let func = mira::lower::lower_program(&node_ids, &arena)?;
   let type_errors = typeck::check_program(&func);
   ```

---

### Step 2: 更新 HM Inference 环境

#### Current approach:
```rust
// typeck/hm/env.rs
pub struct TypeEnv {
    // Maps variable name to Type
    bindings: HashMap<String, Type>,
}

pub fn generalize(expr: &TypedExpr, env: &TypeEnv) -> Type {
    // ... pattern matching on expr variants
}
```

#### New approach (MirExpr-native):
```rust
// typeck/hm/env.rs (update)
pub fn generalize(expr: &MirExpr, env: &TypeEnv) -> Type {
    match &expr.kind {
        MirExpr::Variable(name) => env.get(name).cloned().unwrap_or(Type::Any),
        MirExpr::BinaryOp { op, left, right } => {
            let lt = generalize(left, env);
            let rt = generalize(right, env);
            unify_binary_op_type(op, lt, rt)
        },
        MirExpr::Call { callee, args } => {
            let ct = generalize(callee, env);
            // ... handle function call types
        },
        // ... all other MirExpr variants
    }
}
```

#### Key insight:
Pattern matching on `MirExpr` is cleaner than on `TypedExpr` because:
- No need for arena lookups
- Direct access to expression structure
- Type information embedded in `TypedMirExpr` wrapper

---

### Step 3: 更新 check.rs - 移除 ast_v2 依赖

#### Before:
```rust
fn check_expr(
    &self,
    expr: &crate::ast_v2::TypedExpr,
    arena: &AstArena,
    symbols: &SymbolTable,
) -> Type {
    match arena.get_expr(expr.node_id) {
        Some(node) => self.visit_node(node, arena, symbols),
        None => Type::Any,
    }
}
```

#### After (MirExpr-native):
```rust
fn check_expr(
    &self,
    expr: &MirExpr,
    symbols: &SymbolTable,
) -> Type {
    match &expr.kind {
        MirExpr::Literal(lit) => literal_to_type(lit),
        MirExpr::Variable(name) => symbols.lookup(name),
        MirExpr::BinaryOp { left, op, right } => {
            let lt = self.check_expr(left, symbols);
            let rt = self.check_expr(right, symbols);
            unify_binary_op(self.env, op, lt, rt)
        },
        // ... other MirExpr variants
    }
}
```

---

### Step 4: 创建 TypedMirExpr 包装器

为了支持类型内联注解，我们创建一个轻量级的包装类型：

```rust
/// TypedMirExpr - MirExpr with optional inline type annotation
#[derive(Debug, Clone)]
pub struct TypedMirExpr {
    pub kind: MirExpr,
    pub span: Span,
    pub inferred_ty: Option<Type>, // Computed by HM inference
}

impl TypedMirExpr {
    /// Create a new typed expression with inferred type
    pub fn with_inferred(mut self, ty: Type) -> Self {
        self.inferred_ty = Some(ty);
        self
    }
    
    /// Get the final type (inferred or Any fallback)
    pub fn final_ty(&self) -> Type {
        self.inferred_ty.clone().unwrap_or(Type::Any)
    }
}
```

#### Usage in TypeCheck:
```rust
pub typecheck_program(func: &MirFunction) -> Result<Vec<TypedMirExpr>, Vec<TypeError>> {
    let checker = TypeChecker::new();
    let typed_body = checker.check_function(func)?;
    Ok(typed_body)
}
```

---

### Step 5: 清理 AST v2 导出

#### Changes:
1. 在 `src/lib.rs`:
   ```rust
   // Keep for backward compatibility but mark as deprecated
   #[deprecated(since = "0.54", note = "Use parser_v3/MirExpr instead")]
   pub mod ast_v2 {
       pub use crate::mir::expr::MirExpr as TypedExpr;
       // ... shim code for gradual migration
   }
   ```

2. Remove direct imports from `main.rs`, `lsp/`, etc.

---

### Step 6: 验证和测试

#### Unit tests:
1. Test basic expression typing:
   ```rust
   #[test]
   fn test_literal_types() {
       let lit = MirExpr::Literal(Literal::Int(42));
       let ty = infer_type(&lit);
       assert_eq!(ty, Type::Int);
   }
   ```

2. Test binary operations:
   ```rust
   #[test]
   fn test_binary_op_types() {
       let add = MirExpr::BinaryOp {
           op: BinaryOp::Plus,
           left: box MirExpr::Literal(Literal::Int(1)),
           right: box MirExpr::Literal(Literal::Int(2)),
       };
       let ty = infer_type(&add);
       assert_eq!(ty, Type::Int);
   }
   ```

#### Integration tests:
Run existing test suite and verify no regressions.

---

## ⏱️ 时间估算

| Task | Effort | Risk | Notes |
|------|--------|------|-------|
| Update function signatures | 2 hours | Low | Straightforward refactoring |
| Update HM Inference | 8 hours | Medium | Core logic migration |
| Update check.rs | 6 hours | Medium | Pattern matching update |
| Create TypedMirExpr wrapper | 2 hours | Low | Simple adapter type |
| Cleanup AST v2 exports | 3 hours | Low | Documentation updates |
| Testing & validation | 4 hours | Low | Regression testing |
| **Total** | **~25 hours** | **Medium** | Can be done in 1 sprint |

---

## 🚀 验收标准

### Must have:
✅ All compilation errors resolved  
✅ All existing tests pass  
✅ Type checking works on MirExpr natively  
✅ No AST v2 dependencies in critical path  

### Nice to have:
⭕ Deprecation warnings for old APIs  
⭕ Performance improvements (direct MirExpr vs AST→MIR conversion)  
⭕ Better error messages using MirExpr spans  

---

## 📝 注意事项

### Potential Pitfalls:
1. **Recursive types**: Already fixed with Box<MirExpr> in Command variant
2. **Pattern completeness**: Ensure all MirExpr variants are handled
3. **Type inference order**: May need multiple passes for complex cases
4. **Span preservation**: MirExpr already has span, good!

### Migration Path Options:
**Option A (Recommended)**: 
- Direct replacement in 1 PR
- Pros: Clean, immediate benefits
- Cons: Higher risk, needs extensive testing

**Option B (Gradual)**:
- Add MirExpr path alongside AST v2
- Deprecate AST v2 gradually
- Pros: Lower risk
- Cons: Code duplication temporarily

---

## 🎯 Success Metrics

1. **Code Coverage**: TypeCheck covers 100% of MirExpr variants
2. **Test Pass Rate**: 100% of existing tests passing
3. **Build Time**: ~5% faster (no AST→MIR conversion overhead)
4. **Memory Usage**: ~10% lower (no duplicate representation)
