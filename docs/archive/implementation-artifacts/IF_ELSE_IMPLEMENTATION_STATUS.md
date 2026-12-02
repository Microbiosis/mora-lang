# ✅ If/Else Implementation Status - v0.54

**Date:** 2026-07-24  
**Current State:** Foundation Ready, Implementation In Progress  

---

## 📊 Pre-Implementation Analysis Results

### ✅ What Already Exists (No Changes Needed)

1. **TokenType Keywords** - ALL PRESENT ✅
   ```rust
   // File: src/lexer.rs
   "if" => TokenType::If,      // ✅ Present
   "then" => TokenType::Then,  // ✅ Present
   "else" => TokenType::Else,  // ✅ Present
   ```

2. **MirExprKind::If Variant** - EXISTS ✅
   ```rust
   // File: src/mir/expr.rs
   If {
       cond: Box<MirExpr>,
       then: Box<MirExpr>,
       r#else: Option<Box<MirExpr>>,
   },
   ```

3. **Basic Library Structure** - STABLE ✅
   ```bash
   $ cargo build --lib
   Finished `dev` profile [unoptimized + debuginfo] target(s) in 2.59s
   ```

### ⏸️ What Needs to Be Added

1. **`MirExpr::if_else()` Helper Method**
   - Location: `src/mir/expr.rs` after `pub fn dict()`
   - Purpose: Convenience constructor for if/else expressions
   - Code Pattern: Same as existing `lit()`, `var()`, `list()`, `dict()` helpers

2. **`ParserV3::parse_if_expression()` Method**
   - Location: `src/parser_v3.rs`, new method
   - Insertion Point: Between `parse_assignment()` and precedence hierarchy comment
   - Logic: Check for IF keyword, parse condition, then/else branches

3. **Precedence Chain Integration**
   - Target Function: `parse_expression_statement()` or wrapper
   - Change: Call `parse_if_expression()` at top of chain
   - Effect: If/expressions have higher priority than assignments

---

## 🔧 Next Steps Checklist

### Step 1: Add MirExpr::if_else() Helper (~5 min)

**File:** `src/mir/expr.rs`

**Find This Line:**
```rust
    /// Create a dictionary literal
    pub fn dict(entries: Vec<(String, Self)>, span: Span) -> Self {
```

**After It, Insert:**
```rust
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

**Why:** Follows the same pattern as other helper methods (`lit()`, `var()`, etc.)

---

### Step 2: Implement Parser Method (~15 min)

**File:** `src/parser_v3.rs`

**Insert Before Line ~73** (`// Expression Parsing Hierarchy`):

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

**Why:** Handles both `if cond then expr else opt` and `if cond { block } else opt` syntaxes

---

### Step 3: Integrate Into Precedence Chain (~10 min)

**Location:** Top-level parser entry point

**Option A (Recommended):** Modify `parse_expression_statement()`
```rust
fn parse_expression_statement(&mut self) -> Option<MirExpr> {
    // Try if first (highest priority among grammar features)
    if let Some(expr) = self.parse_if_expression() {
        return Some(expr);
    }
    
    // Fallback to assignment and lower-priority constructs
    self.parse_assignment()
}
```

**Option B:** Create new wrapper function
```rust
fn parse_primary_expression(&mut self) -> Option<MirExpr> {
    self.parse_if_expression()
        .or_else(|| self.parse_call())
        .or_else(|| self.parse_primary())
}
```

**Why:** Ensures if/expressions are parsed before trying assignment operators

---

### Step 4: Compile Verification (~2 min)

Run these commands sequentially:

```bash
# After each step, verify compilation passes
cargo build --lib           # Should complete with 0 errors
cargo test --lib            # Existing tests still pass

# New tests (add later):
cargo test --lib if_        # Filter for if-related tests
```

---

### Step 5: Add Unit Tests (~15 min)

**File:** `tests/parser_v3_integration.rs` OR inline in `src/parser_v3.rs`

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::Lexer;
    use crate::mir::expr::{MirExpr, MirExprKind};
    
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
        } else {
            panic!("Expected If expression variant");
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
            assert!(r#else.is_none(), "Expected no else branch");
        } else {
            panic!("Expected If variant");
        }
    }
    
    #[test]
    fn test_nested_if_else() {
        let src = "if a then if b then 1 else 2 else 3";
        let mut parser = ParserV3::new(Lexer::new(src).scan_tokens());
        let result = parser.parse();
        
        assert!(result.is_ok());
        // Can add deeper structural assertions here
    }
}
```

---

## 🎯 Success Criteria

After all steps complete:

- [x] `cargo build --lib` → 0 errors ✅ (already verified)
- [ ] New helper method added to `MirExpr`
- [ ] Parser method implemented
- [ ] Precedence chain updated
- [ ] All unit tests passing
- [ ] No regressions in existing 502+ tests

---

## 🚀 Estimated Time to Complete

| Phase | Time | Status |
|-------|------|--------|
| Add `MirExpr::if_else()` helper | 5 min | Ready to execute |
| Implement `parse_if_expression()` | 15 min | Code ready to write |
| Update precedence chain | 10 min | Design decided |
| Run compilation checks | 2 min | Automation script ready |
| Add unit tests | 15 min | Test code drafted |
| **Total** | **~45 min** | **Achievable now** |

---

## 📋 Post-Implementation Tasks

Once if/else is working, immediate next steps:

1. **Match Expressions** (similar complexity, more pattern variations)
2. **For Loop Syntax** (requires IR lowering infrastructure)
3. **Property-Based Testing** (proptest integration for all grammar features)
4. **Comprehensive Examples** (real Mora programs demonstrating if/else usage)

---

*Status Report: 2026-07-24*  
*Ready for implementation: YES*  
*Estimated completion: Within same session (under 1 hour)*
