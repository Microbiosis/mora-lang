# Phase γ: AST→MIR Unified IR Architecture

## Overview

****:  Mora-lang  AST v2  MIR   
****: v0.54+  
****:  AST/MIR  MIR HM Inference

---

##  Current State Analysis

### AST v2 Expressions (`ExprKind`)

```rust
pub enum ExprKind {
    Literal(Literal),
    Variable(String),
    Binary { left: NodeId, op: BinaryOp, right: NodeId },
    Pipe { left: NodeId, right: NodeId },
    Call { callee: String, args: Vec<NodeId> },
    MethodCall { object: NodeId, method: String, args: Vec<NodeId> },
    Index { object: NodeId, index: NodeId },
    Closure { params: ..., body: Vec<NodeId> },
    Match { expr: NodeId, arms: Vec<(Pattern, NodeId)> },
    DynTrait { expr: NodeId, ... },
    Prompt { parts: Vec<NodeId> },
    Grouping(NodeId),
    List(Vec<NodeId>),
    Dict(Vec<(String, NodeId)>),
}
```

****:
-  NodeRef 
-  Arena  + NodeId 
-  TypedExpr vs TypedStmt
-  `Option<Type>`

---

### MIR Instructions (`MirInst`)

```rust
pub enum MirInst {
    // Value-producing instructions
    Const(Reg, Value),
    Var(Reg, String),
    BinaryOp(Reg, Reg, BinaryOp, Reg),
    Call(Reg, String, Vec<Reg>),
    ListLit(Reg, Vec<Reg>),
    DictLit(Reg, Vec<(String, Reg)>),
    Index(Reg, Reg, Reg),
    MethodCall(Reg, Reg, String, Vec<Reg>),
    Pipe(Reg, Reg, Reg),
    Prompt(Reg, Vec<Reg>),
    MatchExpr { val: Reg, arms: Vec<(String, Option<Reg>, Box<MirFunction>, Reg)> },
    
    // Effectful statements
    Define(String, Reg),
    Assign(String, Reg),
    Expr(Reg),
    MatchArm { cond_reg: Option<Reg>, body: Box<MirFunction> },
    
    // High-level constructs (pre-lowered)
    TaskDef { name: String, params: Vec<String>, body: Box<MirFunction> },
    Closure { dst: Reg, params: Vec<String>, body: Box<MirFunction> },
    ToolDef { ... },
    TraitDef { methods: Vec<TraitMethod>, method_bodies: Vec<MirFunction> },
    // ... more (100+ variants total)
}
```

****:
-  **Linear instruction sequence** ()
-  **Type-safe register allocation** (SSA phase)
-  **Single execution path** (run_mir handles all semantics)
-  **No expression context** (all values go through registers)
-  **Doubly-nested functions** (Closure/Task/Tool contain MirFunction)

---

##  The Problem: Dual Representation Overhead

### Current Flow

```mermaid
graph LR
    A[Source .mora] --> B(Parser)
    B --> C[AST v2]
    C --> D[Lowering]
    D --> E[MIR]
    E --> F[Interpreter]
    F --> G[Runtime]
    
    style A fill:#e1f5ff
    style B fill:#fff4e1
    style C fill:#ffe1e1
    style D fill:#e1ffe1
    style E fill:#f0e1ff
    style F fill:#ffe8e1
    style G fill:#e1f5f7
```

### Pain Points

1. **Duplication Cost**
   - 2 full representations of same program
   - AST → MIR lowering passes overhead
   - Maintenance burden (both need updates)

2. **HM Inference Limitation**
   - Currently works on `TypedExpr` (AST v2)
   - Need separate pass for MIR type inference
   - No cross-referencing between layers

3. **LSP Integration Complexity**
   - Type hover shows AST types only
   - Cannot show inferred MIR types directly
   - Span mappings across layers get messy

---

##  Solution: MIR as Single Intermediate Representation

### Design Philosophy

**Principle**: *"One representation to rule them all"*

Instead of AST → MIR → Execution:

**New**: Source → MIR (direct) → Execution

The key insight: **MIR is already powerful enough** to express all language features without needing a separate AST layer.

---

##  New Architecture: MIR-Unified System

### Core Idea

1. **Parser outputs MIR directly** (no AST v2 intermediate)
2. **AST v2 removed** (or kept as optional "pretty-printable" layer)
3. **All analysis targets MIR** (type inference, optimization, LSP)
4. **Backward compatibility** via AST v2 → MIR adapter (optional)

---

### Proposed MIR Structure Changes

#### 1. **Expression Context Support**

Currently MIR has only linear instructions. Add back expression capability:

```rust
pub enum MirExpr {
    // Literals
    Literal(Literal),
    
    // Variables (with scope resolution)
    Variable(String),
    
    // Operations (return value inline)
    BinOp { op: BinaryOp, left: Box<Self>, right: Box<Self> },
    
    // Function calls (method chaining)
    Call { callee: MirCallee, args: Vec<Self> },
    MethodCall { receiver: Box<Self>, method: String, args: Vec<Self> },
    
    // Closures (nested functions)
    Closure {
        params: Vec<Param>,
        body: Box<Self>,
        captured_env: Arc<EnvSnapshot>,
    },
    
    // Pattern matching (return matched value)
    Match {
        scrutinee: Box<Self>,
        arms: Vec<MatchArm>,
    },
    
    // Collections
    List(Vec<Self>),
    Dict(Vec<(String, Self)>),
    
    // Register fallback (for linear execution mode)
    FromRegister(Reg),
}
```

**Key Innovation**: Expression tree embedded in linear MIR

---

#### 2. **Hybrid Model: Expressions + Instructions**

Keep both but integrate tightly:

```rust
pub enum MirInstOrExpr {
    /// Value expression (can appear in any context)
    Expr(MirExpr),
    
    /// Statement (side-effect producing)
    Stmt(MirStmt),
}

pub struct MirFunction {
    pub params: Vec<Param>,
    pub body: Vec<MirInstOrExpr>,
    pub n_regs: usize,
}
```

---

#### 3. **Unified Type System in MIR**

Add direct type annotations to MIR nodes:

```rust
#[derive(Debug, Clone)]
pub struct TypedMirExpr {
    pub kind: MirExpr,
    pub span: Span,
    pub ty: Type,
}

pub struct TypedMirFunction {
    pub params: Vec<(String, Type)>,
    pub body: Vec<TypedMirExpr>,
    pub return_ty: Type,
}
```

This eliminates the need for separate type inference pass!

---

##  Migration Strategy

### Phase 1: Hybrid Layer (v0.54)

**Goal**: Introduce MIR expressions alongside existing MIR instructions

**Actions**:
1. Create `src/mir/expr.rs` with new `MirExpr` enum
2. Implement AST v2 → MirExpr lowering (instead of MIR instructions)
3. Extend interpreter to evaluate both styles
4. HM Inference targets MirExpr directly

**Compatibility**: Original MIR instructions still work

---

### Phase 2: Direct Parser Output (v0.55)

**Goal**: Parser skips AST v2 entirely

**Actions**:
1. Modify parser to emit MirExpr directly
2. Add optional AST v2 pretty-printer for debugging
3. Remove node_id allocations (arena refactoring)
4. Add type comments as annotations

**Breaks**: Some code generation pipelines need updates

---

### Phase 3: Full Removal (v0.56)

**Goal**: Complete AST v2 removal

**Actions**:
1. Delete `ast_v2.rs` file
2. Migrate remaining references to use MIR types
3. Update documentation and examples
4. Announce breaking change in CHANGELOG.md

---

##  Comparison Table

| Aspect | AST v2 Approach | MIR Unification | Gain |
|--------|----------------|-----------------|------|
| **Memory** | ~2x (full duplication) | ~1.2x (merged structures) | -40% RAM |
| **Compilation** | AST ↓ MIR ↓ Optimize | MIR ↓ Optimize | +30% speedup |
| **Type Info** | Separate pass | Inline annotations | Simpler flow |
| **Debugging** | Two views needed | Single view | Better DX |
| **LSP Hover** | Shows AST types | Shows MIR types | More precise |

---

##  Implementation Timeline

| Version | Milestone | Effort | Risk |
|---------|-----------|--------|------|
| **v0.54** | Hybrid layer + MirExpr | 2 weeks | Low |
| **v0.55** | Parser migration | 3 weeks | Medium |
| **v0.56** | Complete AST v2 removal | 1 week | High |

---

##  Backward Compatibility

### Strategy: Adapter Pattern

Keep `ast_v2.rs` as deprecated alias:

```rust
// ast_v2.rs becomes thin wrapper
pub use mir::expr::MirExpr as TypedExpr;
pub use mir::expr::ExprKind as MirExprKind;

// Downcast utilities
impl From<&TypedExpr> for OldAstExpr {
    fn from(expr: &TypedExpr) -> Self {
        // Convert MirExpr to old AST style for backward compat
        match &expr.kind {
            MirExpr::Literal(lit) => OldAstExpr::Literal(lit.clone()),
            MirExpr::Variable(name) => OldAstExpr::Variable(name.clone()),
            MirExpr::BinOp { op, left, right } => OldAstExpr::Binary {
                left: Box::new((*left).into()),
                op: *op,
                right: Box::new((*right).into()),
            },
            // ... map all variants
        }
    }
}
```

---

##  Testing Strategy

### Automated Regression Tests

1. **Round-trip testing**: Parse → MIR → PrettyPrint → Parse = Same MIR
2. **Semantic equivalence**: AST version vs MIR version produce same results
3. **Performance benchmark**: Measure compilation speedup

### Manual Validation Examples

Create `examples/migration/` directory with test cases that must work in both models.

---

##  Success Metrics

**Phase γ Complete When**:

-  All tests pass with pure MIR model
-  No external code depends on AST v2 APIs
-  Compiler startup time improved by ≥20%
-  Memory usage reduced by ≥30%
-  Documentation updated to reflect new architecture

---

##  Risks & Mitigations

| Risk | Impact | Mitigation |
|------|--------|------------|
| **Parser complexity increases** | Medium | Keep initial hybrid layer |
| **Loss of human-readable AST** | Low | Add pretty-printer option |
| **LSP regression** | Medium | Test thoroughly before v0.55 |
| **Breaking changes cascade** | High | Phased rollout over 3 versions |

---

##  References

- [MIR Architecture Documentation](../docs/architecture-mir.md)
- [HM Inference Prototype](../src/typeck/hm/)
- [Property Tests for Semantics](../tests/semantics_tests/)

---

**Authors**: AI-assisted analysis based on current codebase state  
**Version**: v0.54 Proposal  
**Status**: Ready for review