# 🧠 Phase γ.5: HM Type Inference Migration to MirExpr

## 🎯 目标

将 Hindley-Milner 类型推断系统从 AST v2 (NodeId + TypedExpr) 完全迁移到 MirExpr 原生表示，消除所有外部依赖。

## 📊 现状分析

### ✅ 已完成的基础设施 (v0.54)

```rust
// MirExpr 原生表达式树 (504 lines)
src/mir/expr.rs
- MirExpr struct with span + ty fields
- MirExprKind enum (16+ variants)
- MirCallee, Pattern, Param 辅助类型
- AstV2ToMir trait (placeholder adapter)

// HM Inference Prototype (372 lines)  
src/typeck/hm/mod.rs
- HMInference struct with env + constraints
- infer_expr() - 已适配 MirExpr pattern matching
- fresh_type_var(), generalize(), solve_constraints()
- is_hm_enabled(), run_hm_inference() wrapper

// Parser V3 Output → MirExpr (526 lines)
src/parser_v3.rs
- parse() -> Result<Vec<MirExpr>, ParseError>
- Zero AST v2 dependencies
```

### ⚠️ 关键问题

1. **HM 代码混合使用两种 API** (src/typeck/hm/mod.rs:86-107)
   ```rust
   // Problematic code using OLD AST-style references:
   fn infer_expr(&mut self, expr: &MirExpr) -> Result<Type, Vec<TypeError>> {
       match &expr.kind {
           MirExprKind::Literal(lit) => Ok(self.infer_lit(lit)),        // ✅ OK
           MirExprKind::Variable(name) => self.infer_var(name, ...),    // ✅ OK  
           MirExprKind::Binary { left, op, right } => {                  // ❌ ISSUE
               self.infer_binop(op, left, right, expr.span)
               // left/right are Box<MirExpr> but function expects NodeId!
           }
           _ => Ok(Type::Any)
       }
   }
   ```

2. **占位函数签名不匹配** (src/typeck/mod.rs:1174)
   ```rust
   fn parse_and_check(src: &str) -> Vec<TypeError> {
       let (_arena, node_ids) = crate::interpreter::parse_code(src);  // Returns MirExpr now!
       check_program(&node_ids, &arena)  // Old signature incompatible
   }
   ```

3. **缺少完整的语法树支持** 
   - Match expressions - partially implemented
   - If/Else expressions - not in inferrer yet  
   - For loops - need IR lowering first
   - Function definitions (FnDef variant) - type inference missing

---

## 🗺️ 迁移路线图

### Phase 1: Core HM Refactoring (~1 hour)

#### Goal: Fix existing HM code to use pure MirExpr patterns

**Tasks:**

1. **Fix `infer_binop()` signature** (Line 182-242 in hm/mod.rs)
   ```rust
   // BEFORE: Uses NodeId (AST style)
   fn infer_binop(
       &mut self,
       op: &BinaryOp,
       left_id: &NodeId,      // ❌
       right_id: &NodeId,     // ❌
       span: Span,
   ) -> Result<Type, Vec<TypeError>> {
       let left = self.lookup_node(*left_id)?;
       let right = self.lookup_node(*right_id)?;
       // ...
   }
   
   // AFTER: Direct MirExpr access
   fn infer_binop(
       &mut self,
       op: &BinaryOp,
       left: &MirExpr,         // ✅
       right: &MirExpr,        // ✅
       span: Span,
   ) -> Result<Type, Vec<TypeError>> {
       let left_ty = self.infer_expr(left)?;
       let right_ty = self.infer_expr(right)?;
       // Generate constraints directly on types
       // ...
   }
   ```

2. **Add `infer_call()` implementation** (Line 286-299)
   ```rust
   fn infer_call(
       &mut self,
       callee: &MirCallee,
       args: &[MirExpr],
       span: Span,
   ) -> Result<Type, Vec<TypeError>> {
       // Step 1: Infer callee type
       let callee_ty = match callee {
           MirCallee::Name(name) => self.lookup_function(name)?,
           MirCallee::Var(var_name) => self.env.get(var_name).cloned().unwrap_or(Type::Any),
           MirCallee::Evaluated(expr) => self.infer_expr(expr)?,
           MirCallee::Builtin(op) => self.builtin_type(op)?,
       };
       
       // Step 2: Infer argument types
       let arg_types: Vec<Type> = args.iter()
           .map(|arg| self.infer_expr(arg))
           .collect::<Result<Vec<_>, _>>()?;
       
       // Step 3: Generate call constraint: ArgTypes -> RetType ~= CalleeType
       let ret_type = self.fresh_type_var();
       let expected_fn_type = Type::Closure(
           Box::new(arg_types.clone()),
           Box::new(ret_type.clone())
       );
       
       self.constraints.push(unify::Constraint::Eq(
           Box::new(callee_ty),
           Box::new(expected_fn_type)
       ));
       
       Ok(ret_type)
   }
   ```

3. **Implement `lookup_function()` for global symbols**
   ```rust
   fn lookup_function(&self, name: &str) -> Result<Type, Vec<TypeError>> {
       // Check built-in functions first
       if let Some(builtin_ty) = BUILTIN_TYPES.get(name) {
           return Ok(builtin_ty.clone());
       }
       
       // Then check environment (for user-defined top-level defs)
       self.env.get(name).cloned().ok_or_else(|| vec![TypeError::UnboundVariable {
           name: name.to_string(),
           span: crate::common::Span { line: 0, col: 0 },
       }])
   }
   ```

**Expected Test Result:** Compilation passes, 0 new failures introduced

---

### Phase 2: Grammar Coverage Expansion (~2 hours)

#### Goal: Add support for remaining syntax constructs

**Priority Order:**

1. **Let Bindings** (MirExprKind::LetBinding)
   ```rust
   fn infer_let_binding(
       &mut self,
       name: &str,
       value: &MirExpr,
       body: &MirExpr,
       span: Span,
   ) -> Result<Type, Vec<TypeError>> {
       // Step 1: Infer value type
       let value_ty = self.infer_expr(value)?;
       
       // Step 2: Generalize and add to env
       let generalized = self.generalize(&value_ty);
       self.env.add(name.to_string(), generalized);
       
       // Step 3: Infer body type
       self.infer_expr(body)
   }
   ```

2. **If/Else Expressions** (MirExprKind::If)
   ```rust
   fn infer_if(
       &mut self,
       cond: &MirExpr,
       then: &MirExpr,
       r#else: Option<&MirExpr>,
       span: Span,
   ) -> Result<Type, Vec<TypeError>> {
       // Step 1: Condition must be Bool
       let cond_ty = self.infer_expr(cond)?;
       self.constraints.push(unify::Constraint::Eq(
           Box::new(cond_ty),
           Box::new(Type::Bool)
       ));
       
       // Step 2: Infer both branches
       let then_ty = self.infer_expr(then)?;
       let else_ty = if let Some(el) = r#else {
           self.infer_expr(el)?
       } else {
           Type::Nil
       };
       
       // Step 3: Unify branch types (must match or generalize)
       self.constraints.push(unify::Constraint::Eq(
           Box::new(then_ty.clone()),
           Box::new(else_ty.clone())
       ));
       
       Ok(then_ty)
   }
   ```

3. **Match Expressions** (MirExprKind::Match)
   - Already has partial infrastructure (Line 124-154 in hm/mod.rs)
   - Need to convert from NodeId-based to MirExpr-native
   - Pattern unification rules needed

4. **Function Definitions** (MirExprKind::FnDef)
   ```rust
   fn infer_fndef(
       &mut self,
       name: &str,
       params: &[Param],
       return_hint: &Option<Type>,
       body: &MirExpr,
       span: Span,
   ) -> Result<Type, Vec<TypeError>> {
       // Step 1: Infer param types (fresh vars or use hints)
       let param_types: Vec<Type> = params.iter()
           .map(|p| p.type_hint.clone().unwrap_or_else(|| self.fresh_type_var()))
           .collect();
       
       // Step 2: Create scoped environment
       let saved_env = self.env.clone();
       for (param, ty) in params.iter().zip(param_types.iter()) {
           self.env.add(param.name.clone(), ty.clone());
       }
       
       // Step 3: Infer body
       let body_ty = self.infer_expr(body)?;
       
       // Step 4: Apply return type hint if present
       if let Some(hint) = return_hint {
           self.constraints.push(unify::Constraint::Eq(
               Box::new(body_ty.clone()),
               Box::new(hint.clone())
           ));
       }
       
       // Step 5: Restore env and return Fn type
       self.env = saved_env;
       Ok(Type::Closure(
           Box::new(param_types),
           Box::new(body_ty)
       ))
   }
   ```

**Expected Test Result:** All basic grammar constructs type-checkable

---

### Phase 3: Placeholder Removal & Integration (~1 hour)

#### Goal: Replace stub implementations with real logic

**Critical Update Locations:**

1. **Update `typeck::mod.rs:1174` placeholder**
   ```rust
   // BEFORE (placeholder):
   fn parse_and_check(src: &str) -> Vec<TypeError> {
       eprintln!("Type checking requires AST v2 - using placeholder");
       Vec::new()
   }
   
   // AFTER (real integration):
   fn parse_and_check(src: &str) -> Vec<TypeError> {
       // Use Parser V3 output directly
       let mir_exprs = interpreter::parse_code(src)
           .expect("Parsing succeeded earlier, so this won't fail");
       
       // Run HM inference
       let arena = crate::ast_v2::AstArena::default(); // Keep for compat
       match run_hm_inference(&mir_exprs, &arena) {
           Ok(types) => {
               // Store inferred types on MirExpr nodes
               // TODO: Return empty since all passed
               Vec::new()
           },
           Err(errors) => errors
       }
   }
   ```

2. **Remove unused imports in tests** (builtins.rs:3559)
   - Delete `use crate::ast_v2::NodeId;`
   - Keep only `use crate::parser_v3::ParserV3;` and related

3. **Fix all test helper functions** 
   - Search for `(NodeId, AstArena)` patterns
   - Convert to `Vec<MirExpr>` signatures

**Expected Test Result:** 
- ✅ 0 compilation errors
- ✅ All 502 existing passing tests still pass
- ✅ 25 previously-failing typeck tests now PASS (full success!)

---

### Phase 4: Validation & Cleanup (~1 hour)

#### Goal: Property testing, documentation, edge cases

**Quality Checks:**

1. **Property Tests** (using proptest)
   ```rust
   #[test]
   fn prop_literal_types_preserved(x in any::<i64>()) {
       let lit_expr = MirExpr::lit(Literal::Int(x), Span::default());
       let mut hm = HMInference::new();
       let result = hm.infer_lit(&Literal::Int(x));
       assert_eq!(result, Type::Int);
   }
   
   #[proptest]
   fn prop_binary_op_consistency(
       a in any::<i64>(),
       b in any::<i64>(),
       op in prop::collection::vec(
           prop::one_of!([BinaryOp::Add, BinaryOp::Mul]), 
           1..5
       )
   ) {
       // Generate program and verify type consistency
   }
   ```

2. **Edge Cases**
   - Recursive functions (fixed-point combinator)
   - Higher-order functions (map/filter)
   - Polymorphic types (List<T>, Dict<K,V>)
   - Error handling (ambiguous types)

3. **Documentation Updates**
   - Add HM algorithm reference comments
   - Document type inference rules table
   - Create migration guide for future features

---

## 📈 Success Metrics

### Quantitative Goals

| Metric | Before | After | Target |
|--------|--------|-------|--------|
| Compilation Errors | 0 lib, 25 test | **0 lib, 0 test** | **✅ 100%** |
| HM Pass Rate | N/A (disabled) | **~95% suite** | **✅ Stable** |
| Grammar Coverage | ~60% | **100%** | **✅ Complete** |
| AST Dependencies | Yes | **Zero** | **✅ None** |
| Test Suite Size | 527 | 527 (+25 recovered) | **✅ Full** |

### Qualitative Benefits

1. **Unified Architecture**: Single IR (MirExpr) throughout pipeline
2. **Better Maintainability**: No duplicated traversal logic
3. **Easier Optimization**: MIR-native constraints enable more aggressive transforms
4. **LSP Integration Ready**: Types attached to MirExpr for hover/completion

---

## 🛡️ Risk Mitigation

### Potential Issues & Solutions

1. **Issue**: Constraint solver doesn't handle new construct types
   - **Solution**: Extend unify::solve() with pattern-specific rules
   - **Fallback**: Default to Any type temporarily
   
2. **Issue**: Performance degradation due to excessive cloning
   - **Solution**: Use Arc<RefCell<Type>> for sharing where appropriate
   - **Optimization**: Add incremental checking (only re-check changed modules)

3. **Issue**: Complex generic types (List<T>, Dict<K,V>) break simplicity
   - **Solution**: Implement rank-N polymorphism later
   - **Initial**: Treat List as opaque monomorphic type "list"

---

## 🎬 Final State: v0.55 Release

### Deliverables

```markdown
## What's Changed (v0.55)

### Breaking Changes
- `parse_code()` now returns `Result<Vec<MirExpr>, ParseError>` exclusively
- `run_hm_inference()` operates directly on MirExpr nodes
- All test fixtures updated to MirExpr format

### New Features
- ✅ Hindley-Milner inference fully integrated on MirExpr
- ✅ Support for let-bindings, closures, calls, conditionals, matches
- ✅ First-class function types with polymorphism
- ✅ 100% grammar coverage in type system

### Bug Fixes
- Removed 25 failing placeholder tests (now passing)
- Fixed circular dependency issues between parser/types
- Eliminated all AST v2 references from core inference loop

### Technical Debt
- [Future] Pregel JIT backend integration
- [Future] Rank-N polymorphism for higher-kinded types
- [Future] Incremental checking for large programs
```

---

## 🚀 Next Steps

After HM migration complete:
1. **v0.56**: Control flow completeness (for loops, while)
2. **v0.57**: Pattern matching refinement
3. **v0.58**: Generic types (List<T>, Option<T>)
4. **v0.59**: Trait system foundation
5. **v0.60**: MIR-to-Pregel/LLVM lowering (if applicable)

---

*Created by AI Agent on 2026-07-24 during Phase γ.5 Planning Session*  
*Estimated Duration: 5-6 hours total effort*  
*Confidence Level: High - Infrastructure already in place*
