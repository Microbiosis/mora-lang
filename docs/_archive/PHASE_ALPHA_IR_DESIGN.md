#  α — IR 

> ****α ——MIR lowering  pass
> ****`METAMORPHOSIS_ROADMAP.md`α / `ARCHITECTURE_DESIGN_v2.md`
> ** Plateau**C MIR **** B  γ 
> ****C1  async / C2  MIR LLVM/Cranelift/ I5 AST 

---

## 1.  MIR  SSA / 

|  |  |  |  |
|------|------|------|------|
| ****JVM/WASM |  | lowering  |  |
| ** SSA**LLVM IR | CP/GVN/PRE/LICM  |  phi  |  |
| ****Lua  | lowering  |  phi |  |

mora ** MIR**lowering ** MIR-plain** SSA  pass  **MIR-ssa** phi pass  deconstruct  MIR-plain 

** SSA**SSA  +  + phi  + ~300  Rust ——**C2 ** SSA  C2 SSA  pass SSA-based GVNPRELICM SSA 

** SSA**phi  SSA SSA 

C2/ I2——`MORA_OPT=0`  SSA/ I5—— SSA  SSA/ SSA pass

---

## 2. MIR 

### 2.1 MIR-plainlowering  + 

```rust
/// mora Intermediate Representation — 
/// lowering 
pub struct MirFunction {
    pub params: Vec<String>,
    pub body: Vec<MirInst>,
    pub n_regs: usize,       // lowering 
    pub n_labels: usize,     // label 
}

pub type Reg = usize;        // 
pub type Label = usize;      // body 

pub enum MirInst {
    //   dst 
    Const(Reg, Value),                                    // 
    Var(Reg, String),                                     // 
    BinaryOp(Reg, BinaryOp, Reg, Reg),                    // 
    UnaryOp(Reg, UnaryOp, Reg),                           // 
    Call(Reg, Reg, Vec<Reg>),                             //  callee(args)
    MethodCall(Reg, Reg, String, Vec<Reg>),               //  recv.method(args)
    Pipe(Reg, Reg, Reg),                                  // lhs |> callee
    Prompt(Reg, Vec<Reg>),                                // p"..."  AI
    Index(Reg, Reg, Reg),                                 // a[i]
    Field(Reg, Reg, String),                              // a.field
    ListLit(Reg, Vec<Reg>),                               // [a, b, c]
    DictLit(Reg, Vec<(Reg, Reg)>),                        // {k: v, ...}

    //  
    Define(String, Reg),                                  // let name = r
    Assign(String, Reg),                                  // name = r
    Expr(Reg),                                            // 

    //   FlowSignal 
    Label(Label),
    Jump(Label),                                          // 
    JumpIf(Reg, Label),                                   // 
    JumpIfNot(Reg, Label),                                // 
    Return(Option<Reg>),                                  // 
    Break,                                                //  break
    Continue,                                             //  continue

    //   
    TaskDef { name: String, params: Vec<(String, Type)>, body: Box<MirFunction> },
    ToolDef { name: String, params: Vec<(String, Type)>, body: Box<MirFunction> },

    //  
    WithConfig { config: Vec<(String, Reg)>, body: Box<MirFunction> },  // with 
    ServeHttp { port: Reg, routes: Vec<(String, String, Reg)> },        // serve as http
    Orchestrate { config: OrchestrateConfig, body: Box<MirFunction> },  // orchestrate
}
```

****
- `Reg` lowering 
- `Label`  body Jump  pc
- `Break`/`Continue`  FlowSignal ——
- With/Serve/Orchestrate MIR with  config serve  server orchestrate  BSP 

### 2.2 MIR-ssaSSA  pass 

SSA  pass  MIR-plain  SSA  phi 

```rust
/// SSA  MIR —  pass 
///  Phi 
pub struct MirSsaFunction {
    pub params: Vec<SsaReg>,
    pub blocks: Vec<BasicBlock>,     // 
    pub entry: BlockId,
}

pub struct BasicBlock {
    pub id: BlockId,
    pub phis: Vec<Phi>,              //  phi 
    pub insts: Vec<SsaInst>,         //  Jump terminator
    pub terminator: Terminator,      // Jump / JumpIf / Return / Break / Continue
}

pub struct Phi {
    pub dst: SsaReg,
    pub incoming: Vec<(BlockId, SsaReg)>,  // 
}

pub type SsaReg = usize;  // SSA 
pub type BlockId = usize;
```

**SSA **~300 
1. ****Jump/JumpIf/Return/Break/Continue 
2. ****Lengauer-Tarjan  DFSmora CFG 
3. ****
4. **phi **Cytron —— phi
5. ****DFS 

**SSA deconstruction** MIR-plain phi  copy ~50 

** SSA**phi  SSA SSA  SSA

---

## 3. AST → MIR lowering 

lowering  AST 

### 3.1  lowering Reg

```
lower(Literal(lit)) →
  r = alloc_reg()
  emit(Const(r, literal_to_value(lit)))
  return r

lower(Binary{op, lhs, rhs}) →
  l = lower(lhs)
  r = lower(rhs)
  dst = alloc_reg()
  emit(BinaryOp(dst, op, l, r))
  return dst

lower(Call{callee, args}) →
  c = lower(callee)
  arg_regs = [lower(a) for a in args]
  dst = alloc_reg()
  emit(Call(dst, c, arg_regs))
  return dst

lower(Var{name}) →
  r = alloc_reg()
  emit(Var(r, name))
  return r
```

### 3.2  lowering

```
lower(Let{name, init}) →
  r = lower(init)
  emit(Define(name, r))

lower(Assign{name, value}) →
  r = lower(value)
  emit(Assign(name, r))

lower(If{cond, then, else}) →
  c = lower(cond)
  else_lbl = alloc_label()
  end_lbl = alloc_label()
  emit(JumpIfNot(c, else_lbl))
  for s in then: lower(s)
  emit(Jump(end_lbl))
  emit(Label(else_lbl))
  for s in else: lower(s)
  emit(Label(end_lbl))

lower(For{var, iter, body}) →
  -- for  iterator + while 
  iter_reg = lower(iter)
  loop_lbl = alloc_label()
  end_lbl = alloc_label()
  emit(Label(loop_lbl))
  -- has_next  iter 
  has_next = alloc_reg()
  emit(MethodCall(has_next, iter_reg, "has_next", vec![]))
  emit(JumpIfNot(has_next, end_lbl))
  -- 
  val = alloc_reg()
  emit(MethodCall(val, iter_reg, "next", vec![]))
  emit(Define(var, val))
  -- bodyBreak/Continue  end_lbl/loop_lbl
  for s in body: lower(s) with break=end_lbl, continue=loop_lbl
  emit(Jump(loop_lbl))
  emit(Label(end_lbl))

lower(Return{expr}) →
  r = lower(expr)  --  None
  emit(Return(r))

lower(TaskDef{name, params, body}) →
  body_mir = lower_function(params, body)
  emit(TaskDef{name, params, body: body_mir})
```

### 3.3 

 `FlowSignal` Return/Break/Continue/NoneMIR  `Jump`/`Return`/`Break`/`Continue`  pc

**beforeAST **
```rust
// execute  FlowSignal match
match self.execute(&stmt.kind, arena)? {
    FlowSignal::None => {}
    FlowSignal::Return(v) => return Ok(v),  // 
    FlowSignal::Break => return Ok(FlowSignal::Break),
    ...
}
```

**afterMIR **
```rust
MirInst::Return(r) => return Ok(self.regs[*r].clone()),  // 
MirInst::Break => { pc = self.break_targets.top(); continue; }  // 
MirInst::Jump(lbl) => { pc = *lbl; continue; }  // 
```

——Return  returnBreak/Continue  pc  MIR  AST 

---

## 4. MIR 

```rust
pub struct MirInterpreter {
    regs: Vec<Value>,              // 
    env: Environment,              // 
    // 6  facadeADR-001 
    ai: AiRuntime,
    orchestration: OrchRuntime,
    persistence: PersistRuntime,
    sandbox: SandboxRuntime,
    registry: RegistryRuntime,
    infra: InfraRuntime,
}

impl MirInterpreter {
    pub fn run(&mut self, func: &MirFunction) -> Result<Value, String> {
        let mut regs = vec![Value::Nil; func.n_regs];  // 
        let mut pc = 0;
        let mut break_stack: Vec<usize> = Vec::new();   // Break 
        let mut continue_stack: Vec<usize> = Vec::new(); // Continue 

        while pc < func.body.len() {
            match &func.body[pc] {
                MirInst::Const(dst, v) => {
                    regs[*dst] = v.clone();
                    pc += 1;
                }
                MirInst::BinaryOp(dst, op, l, r) => {
                    regs[*dst] = eval_binary(op, &regs[*l], &regs[*r])?;
                    pc += 1;
                }
                MirInst::Var(dst, name) => {
                    regs[*dst] = self.env.get(name).cloned().unwrap_or(Value::Nil);
                    pc += 1;
                }
                MirInst::Define(name, src) => {
                    self.env.define(name, regs[*src].clone());
                    pc += 1;
                }
                MirInst::Jump(lbl) => { pc = *lbl; }
                MirInst::JumpIfNot(cond, lbl) => {
                    if !is_truthy(&regs[*cond]) { pc = *lbl; } else { pc += 1; }
                }
                MirInst::Return(r) => {
                    return Ok(r.map_or(Value::Nil, |r| regs[r].clone()));
                }
                MirInst::Break => {
                    pc = break_stack.pop().expect("break without loop");
                }
                MirInst::Continue => {
                    pc = continue_stack.pop().expect("continue without loop");
                }
                MirInst::Call(dst, callee, args) => {
                    let callee_val = regs[*callee].clone();
                    let arg_vals: Vec<Value> = args.iter().map(|r| regs[*r].clone()).collect();
                    regs[*dst] = self.call_value(callee_val, arg_vals)?;
                    pc += 1;
                }
                // ... 
            }
        }
        Ok(Value::Nil)
    }
}
```

****
1. `regs: Vec<Value>` AST 
2. Jump/Return/Break/Continue  pc FlowSignal 
3.  match AST 
4. ——lowering 

---

## 5.  passSSA-based

```rust
pub fn optimize(func: &mut MirFunction, level: OptLevel) {
    if level == OptLevel::None { return; }  // MORA_OPT=0 MIR-plain
    
    // MORA_OPT >= 1: SSA  + 
    let mut ssa = construct_ssa(func);       // MIR-plain → MIR-ssa
    ssa_const_propagate(&mut ssa);           // SSA  SSA 
    ssa_dead_code_elim(&mut ssa);            // SSA-DCEuse-def 
    ssa_global_value_numbering(&mut ssa);    // GVN
    
    if level >= OptLevel::Aggressive {       // MORA_OPT=2
        ssa_loop_invariant_motion(&mut ssa); // LICM
        ssa_partial_redundancy_elim(&mut ssa); // PRESSA 
        inline_small_tasks(&mut ssa);        //  task 
    }
    
    *func = deconstruct_ssa(ssa);            // MIR-ssa → MIR-plainphi  copy
}
```

** SSA ** SSA  SSA 

|  |  SSA | SSA |  |
|------|--------|-----|------|
|  |  | worklist  |   SSA  |
|  |  | use-def  | 🟡  SSA  |
| GVN |  | SSA  |   SSA  |
| LICM |  |  |   SSA  |
| PRE |  | SSA  |   SSA  |

**** mora v0.22 AST  SSA 
```
; MIR-plainlowering 
Const(r0, 1)
Const(r1, 2)
BinaryOp(r2, Add, r0, r1)
JumpIf(r2, L1)
; SSA  +  + GVN
Const(r2, 3)              ; r0/r1 
JumpIf(r2, L1)
; deconstruct  MIR-plain 
```

****SSA  use-def  DCE ——

 pass  `MORA_OPT=0|1|2`  1SSA + I5 ——`MORA_OPT=0`  SSA  MIR-plain

---

## 6. I5 

```
 → Lexer → Parser → ASTv2 → typeck
                                        
                                        → lowering → MIR-plain → [SSA ] → MIR-ssa → [] → deconstruct → MIR-plain → 
                                                 MORA_OPT=0  SSA 
                                        
                                        → AST   (MORA_INTERP=ast, fallback)
```

****

|  |  | gate |
|------|------|------|
| α.0 | MIR-plain  + loweringlet/if/for/binary/call |  AST/MIR  |
| α.1 | MIR  α.0  |  MIR  |
| α.2 | lowering  StmtKind/ExprKind |  639  MIR  |
| α.3 | SSA  pass + phi  +  | SSA  + deconstruct  |
| α.3 |  SSA CP + DCE + GVN | bench  MIR ≥ AST  |
| α.4 | MIR `MORA_INTERP=mir` | CI  + bench  |
| α.5 |  SSA LICM + PRE +  | bench  |
| α.6 | AST  deprecated |  |

**I5 **`MORA_INTERP=ast` `MORA_OPT=0`  SSA  SSA

****property test  AST  AST  MIR / SSA SSA  + deconstruct —— α.3  gate

---

## 7. MIR  γ 

γAI  AI AI 

|  |  |  |
|------|------|------|
| AI  ASTExprKind 22 + StmtKind 40+ |  | AI  |
| **AI  MIR-plain** | ~25 phi |  α  |
| AI  MIR-ssa |  | phi  AI  |

**AI  MIR-plain****AI  phi**——SSA  mora  AI AI  SSA  MIR-plainmora  SSA  +  +  AI  AST  SSA 

```
AI 
  ai.create("gpt-4o").chat(p" orchestrate ")
  → AI  → parse → MIR-plain phi~25 AI 
  → mora SSA mora  AI 
  → mora SSA GVN/CP/DCE
  → mora typeck SSA 
  → 
```

**SSA  γ **SSA  typeck  AI ——/ SSA  SSA AI 

 α  MIR-plain  AI  phiSSA  mora ——AI mora 

---

## 8. 

|  |  |
|------|------|
| MIR  bug  | property test+ `MORA_INTERP=ast` fallback |
| lowering orchestrate/serve/with |  MIR  StmtKind  |
| MIR  overhead >  | ADR-003 bench  ≥3×  AST  |
| lowering n_regs  |  pass  |
| serve/orchestrate lowering |  MIR —— |

---

## 9. 

|  | α  |
|------|------|
| `interpret(node_ids, arena)` [mod.rs:680] | `interpret_mir(mir_func)` `interpret`  AST fallback |
| `execute(StmtKind)` [execute.rs] | MIR  match MirInst execute  |
| `evaluate(ExprKind)` [evaluate.rs] | lowering  evaluate |
| `FlowSignal`  | Break/Continue/Return  pcFlowSignal  |
| `dispatch.rs` call_method | MIR MethodCall dispatch  |
| `builtins.rs` call_xxx_method | MIR  builtins |

****α  facade ADR-001 builtins dispatch ""—— AST  MIR AI Conversation.chat/Agent.runHTTP/MCP serversandbox 

 α  Plateau Afacade ——facade  AI/transport/sandbox α  facade 

---

## 10. α.0 → α.6

- [ ] α.0`src/mir/mod.rs`  MirFunction/MirInstMIR-plainlowering  let/assign/if/for/binary/call/var/literal
- [ ] α.0`tests/mir_differential.rs` AST vs MIR 
- [ ] α.1MIR  α.0  MIR 
- [ ] α.2lowering  StmtKind/ExprKind match/pipe/prompt/with/task/trait/impl
- [ ] α.2 639  MIR `MORA_INTERP=mir``MORA_OPT=0`
- [ ] α.3`src/mir/ssa.rs` SSA  +  + phi  + + deconstruct
- [ ] α.3SSA +deconstruct 
- [ ] α.3`src/mir/opt.rs`  SSA  + DCE + GVN
- [ ] α.3`benches/`  MIR ≥ AST 
- [ ] α.4MIR `MORA_INTERP=mir``MORA_OPT=1`
- [ ] α.5 SSA LICM + PRE + 
- [ ] α.6AST  deprecated

****Plateau A facade  + —— 33  god object  MIR
