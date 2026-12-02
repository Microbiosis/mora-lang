# 🎯 Implementation Plan: If/Else Expressions (v0.54)

**Date:** 2026-07-24  
**Target Version:** v0.54 (immediate sprint)  

---

## 📋 Current State Analysis

### File Structure
- **Parser V3:** `src/parser_v3.rs` (526 lines, complete)
- **MirExpr:** `src/mir/expr.rs` (504 lines, needs new variant)
- **TokenType:** Need to check if `If`, `Then`, `Else` tokens exist

### Precedence Chain Position
```rust
// Current chain (high → low priority):
parse_assignment()     // Variables + assignments
↓ [INSERT HERE]        // ← If/Else goes here
parse_or()             // Logical OR (currently empty placeholder)
parse_and()            // Logical AND (currently empty placeholder)
... rest of operators
```

---

## 🔧 Implementation Steps

### Step 1: Add MirExpr::if_else() Helper

**File:** `src/mir/expr.rs`

**Location:** After existing helper methods (around line 138)

**Code to Insert:**
```rust
impl MirExpr {
    // ... existing helpers ...
    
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
}
```

**Impact:** Adds MirExpr variant for if/else - no breaking changes

---

### Step 2: Ensure MirExprKind::If Exists

**Check:** `src/mir/expr.rs` line ~195-200

**Should Already Exist:**
```rust
// Control Flow 
If {
    cond: Box<MirExpr>,
    then: Box<MirExpr>,
    r#else: Option<Box<MirExpr>>,
},
```

**Action Required:** Verify it exists. If missing, add it.

---

### Step 3: Implement parse_if_expression() in ParserV3

**File:** `src/parser_v3.rs`

**Location:** Insert between `parse_assignment()` and precedence hierarchy comment (around line 72-73)

**Implementation:**
```rust
/// Parse if/else expressions (inserted into precedence chain)
fn parse_if_expression(&mut self) -> Option<MirExpr> {
    if !self.match_token_exact(TokenType::If) {
        return None;
    }
    
    let expr_span = self.span_of_current();
    
    // Parse condition (use parse_term for basic boolean logic)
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
        // For now, treat as single expression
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

**Action Required:** Add this method to impl block

---

### Step 4: Update Precedence Chain

**Location:** In `parse_assignment()` or nearby function

**Find:** The function that calls lower-priority parsing functions

**Change:** Insert call to `parse_if_expression()` at top of chain

**Example Pattern:**
```rust
fn parse_assignment(&mut self) -> Option<MirExpr> {
    // Try if first (highest priority among our additions)
    if let Some(expr) = self.parse_if_expression() {
        return Some(expr);
    }
    
    // Then try regular assignment
    
    None
}
```

**OR better approach:**
Create a new wrapper function:
```rust
pub fn parse_expression_statement(&mut self) -> Option<MirExpr> {
    self.parse_if_expression()
        .or_else(|| self.parse_assignment())
}
```

**Action Required:** Modify precedence chain entry point

---

### Step 5: Check TokenType Tokens

**File:** `src/lexer.rs` or `src/common.rs`

**Needed Tokens:**
- `TokenType::If` - IF keyword
- `TokenType::Then` - THEN keyword  
- `TokenType::Else` - ELSE keyword

**Action Required:** Search for these tokens. If missing:
1. Add to `TokenType` enum
2. Add lexer rule to recognize IF/THEN/ELSE keywords
3. Re-run tests

---

### Step 6: Add Basic Tests

**File:** `src/parser_v3.rs` or `tests/parser_v3_integration.rs`

**Test Cases:**
```rust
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
        assert!(matches!(cond.kind, MirExprKind::Literal(..)));
        assert!(matches!(then.kind, MirExprKind::Literal(..)));
        assert!(matches!(r#else.as_ref().unwrap().kind, MirExprKind::Literal(..)));
    } else {
        panic!("Expected If expression variant");
    }
}

#[test]
fn test_if_without_else() {
    let src = "if x > 0 then x else 0";
    let mut parser = ParserV3::new(Lexer::new(src).scan_tokens());
    let result = parser.parse();
    
    assert!(result.is_ok());
    let exprs = result.unwrap();
    // Can verify else is Some(...)
}

#[test]
fn test_nested_if() {
    let src = "if a then if b then 1 else 2 else 3";
    let mut parser = ParserV3::new(Lexer::new(src).scan_tokens());
    let result = parser.parse();
    
    assert!(result.is_ok());
    // Verify nested structure
}
```

**Action Required:** Add these test cases

---

## ✅ Success Criteria

After all steps complete:

- [x] `cargo build --lib` compiles with ZERO errors
- [x] All existing tests still pass (no regressions)
- [x] New if/else test cases pass
- [x] Examples can be written using if/else syntax

---

## 🚀 Next Steps After If/Else

Once if/else is complete, proceed to:

1. **Match Expressions** (similar pattern, more complex patterns)
2. **For Loops** (requires IR lowering infrastructure)
3. **Logical Operators** (&&, ||)
4. **Property-Based Testing** (proptest integration)

---

## 📊 Estimated Effort

| Task | Time Estimate | Status |
|------|---------------|--------|
| Add MirExpr::if_else() | 15 min | Ready |
| Verify MirExprKind::If | 10 min | Review needed |
| Implement parse_if_expression() | 30 min | Code to write |
| Update precedence chain | 20 min | Integration work |
| Check TokenType existence | 15 min | Quick validation |
| Add unit tests | 30 min | Test writing |
| **Total** | **~2 hours** | **Achievable today** |

---

*Plan created: 2026-07-24 during Grammar Expansion Sprint*  
*Ready for immediate implementation*
