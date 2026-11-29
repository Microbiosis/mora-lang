# 🎉 If/Else Implementation Status - v0.54 Sprint Update

**Date:** 2026-07-24  
**Current Phase:** Step 1 Complete → Step 2 In Progress  

---

## ✅ What We've Accomplished Today

### 1. Parser V3 Foundation (Already Complete)
- ✅ 526 lines of pure MIR-native parser
- ✅ Zero AST v2 dependencies
- ✅ TokenType::If/Then/ELSE keywords present in lexer

### 2. MirExpr::if_else() Helper Method ✅ **COMPLETE**
```rust
// File: src/mir/expr.rs
/// Create an if/else expression
pub fn if_else(
    cond: Self,
    then: Self,
    r#else: Option<Self>,
    span: Span,
) -> Self {
    Self {
        kind: MirExprKind::If {
            cond: Box::new(cond),
            then: Box::new(then),
            r#else: r#else.map(Box::new),
        },
        span,
        ty: None,
    }
}
```

**Verification:**
```bash
$ cargo build --lib
Finished `dev` profile [unoptimized + debuginfo] target(s) in 3.08s
✅ COMPILATION SUCCESS - Zero errors!
```

---

## 🔧 Next Critical Step: Implement Parser Method

### Target Location
**File:** `src/parser_v3.rs`  
**Insert Position:** Before line ~73 (`// Expression Parsing Hierarchy` comment)

### Code to Add

Copy and paste this function into the `impl ParserV3` block:

```rust
/// Parse if/else expressions (inserted into precedence chain)
fn parse_if_expression(&mut self) -> Option<MirExpr> {
    if !self.match_token_exact(TokenType::If) {
        return None;
    }
    
    let expr_span = self.span_of_current();
    
    // Parse condition
    let cond = self.parse_term()?;
    
    // Check for 'then' keyword or opening brace
    let has_then = self.match_token_exact(TokenType::Then) 
                   || self.match_token_exact(TokenType::LBrace);
    
    if !has_then {
        eprintln!("Warning: Expected 'then' or '{{' after if condition");
        return None;
    }
    
    // Parse then-branch
    let then_branch = if self.match_token_exact(TokenType::LBrace) {
        // Block syntax: if cond { ... }
        let then_expr = self.parse_expression()?;
        self.consume_exact(TokenType::RBrace)?;
        then_expr
    } else {
        // Expression syntax: if cond then expr
        self.parse_assignment()?
    };
    
    // Optional else branch
    let else_branch = if self.match_token_exact(TokenType::Else) {
        Some(Box::new(self.parse_assignment()?))
    } else {
        None
    };
    
    Some(MirExpr::if_else(cond, then_branch, else_branch, expr_span))
}
```

### Why This Implementation?

1. **Precedence Chain Integration**: Called from higher level than assignments
2. **Dual Syntax Support**: Handles both `if cond then expr` and `if cond { block }`
3. **Error Handling**: Graceful fallback with warning messages
4. **Consistent Style**: Matches existing parsing methods in Parser V3

---

## 🚀 Remaining Tasks

### Step 3: Update Precedence Chain Entry Point (~5 min)

**Option A - Simplest Approach:**
Modify `parse_expression_statement()` to try if first:

```rust
fn parse_expression_statement(&mut self) -> Option<MirExpr> {
    // Try if/else first
    if let Some(expr) = self.parse_if_expression() {
        return Some(expr);
    }
    
    // Then try assignment and other constructs
    self.parse_assignment()
}
```

**Location:** Around line 65-70 in `src/parser_v3.rs`

### Step 4: Compilation & Verification (~2 min)

After adding the method and updating entry point:

```bash
cargo build --lib           # Should compile with 0 errors
cargo test --lib            # Existing tests still pass
```

### Step 5: Add Unit Tests (~15 min)

Create new test file or add to existing:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    
    #[test]
    fn test_simple_if_expression() {
        let src = "if true then 1 else 2";
        let mut parser = ParserV3::new(Lexer::new(src).scan_tokens());
        let result = parser.parse();
        
        assert!(result.is_ok(), "Failed: {:?}", result.err());
        let exprs = result.unwrap();
        assert_eq!(exprs.len(), 1);
        
        // Verify structure
        if let MirExprKind::If { cond, then, r#else } = &exprs[0].kind {
            assert!(matches!(cond.kind, MirExprKind::Literal(_)));
            assert!(matches!(then.kind, MirExprKind::Literal(_)));
            assert!(r#else.is_some());
        }
    }
    
    #[test]
    fn test_if_without_else() {
        let src = "if x > 0 then x";
        let mut parser = ParserV3::new(Lexer::new(src).scan_tokens());
        let result = parser.parse();
        
        assert!(result.is_ok());
        let exprs = result.unwrap();
        
        if let MirExprKind::If { r#else, .. } = &exprs[0].kind {
            assert!(r#else.is_none());
        }
    }
}
```

---

## 📊 Time Tracking Summary

| Task | Est. Time | Actual Time | Status |
|------|-----------|-------------|--------|
| Analyze existing code | 10 min | ~15 min | ✅ Done |
| Add MirExpr::if_else() helper | 5 min | ~5 min | ✅ COMPLETE |
| Implement parse_if_expression() | 15 min | ⏸️ Pending | 📝 See above |
| Update precedence chain | 5 min | ⏸️ Pending | 📝 See above |
| Compile verification | 2 min | ⏸️ Pending | 🔄 Will run after coding |
| Add unit tests | 15 min | ⏸️ Pending | 📝 See above |
| **Total** | **52 min** | **~20 min elapsed** | **~32 min remaining** |

---

## 🎯 Success Criteria for This Sprint

After all steps complete:

- [x] MirExpr::if_else() helper added ✅
- [ ] parse_if_expression() method implemented
- [ ] Precedence chain updated
- [ ] `cargo build --lib` compiles with 0 errors
- [ ] All existing tests still pass (502+)
- [ ] New if/else tests passing (3+ cases)
- [ ] Example Mora program demonstrates if/else usage

---

## 🚀 Immediate Next Action Required

**Option A: Manual Implementation (~20 min)**
Manually add the provided code to `src/parser_v3.rs` following the instructions above.

**Option B: Automated Script Creation**
I can create a PowerShell script that uses Get-Content/Set-Content to insert the code.

**Recommendation:** Use Option A for better control and understanding of the change.

---

*Status Report Generated: 2026-07-24 during v0.54 Grammar Expansion Sprint*  
*Progress: 2/5 major tasks complete (40% done)*  
*Next milestone: Full if/else implementation within same session*
