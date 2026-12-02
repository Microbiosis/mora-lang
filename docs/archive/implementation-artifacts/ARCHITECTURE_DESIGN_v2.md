# Mora-lang 

> **** v0.50  `docs/ARCHITECTURE.md`
>
> ****Software Architect
> ****2026-07-08 v0.51 baseline
> ****DDD bounded contexts → C4  → ADR  → plateau 
>
> **** SVG
> 1. Bounded context map — 9 
> 2. Interpreter facade decomposition —  → 6 facade
> 3. Target layered architecture — sync/async 
> 4. Evolution roadmap — 4  plateau

---

## 0. 

Mora  **AI Agent  DSL + ** 

|  |  |  |
|------|------|--------|
| **C1 —  async runtime ** | tokio `AGENTS.md` " async runtime " |  |
| **C2 — /** | 17  Rust crate4  JSON  |  |
| **C3 —  v1.0 ** | HM """" | README §v1.0  |

**" async "" serde"""**

---

## 1. 9  bounded context

 83 19 Mora  9  bounded context 1

| BC |  |  |  |
|----|------|----------|----------------|
| BC1 | Language core | lexer / parser_v2 / ast_v2 / typeck / value / flow / common | **Shared kernel** BC  |
| BC2 | Execution runtime | interpreter/ | **Hub**conforms to BC1 6  BC  |
| BC3 | AI runtime | ai_infra / ai_chat / ai_helpers | BC2 AI  differentiator |
| BC4 | Agent orchestration | orchestrate_v2 / orchestrate_dag / plan / refine / skill / toolplane / heartbeat | BC2  AI |
| BC5 | Persistence & observability | checkpoint / record / audit / trace_collector / memory_store | **Conformist** BC2  |
| BC6 | Transport & serving | http_server / mcp_server / lsp / main.rs (CLI) | **ACL** Mora value  JSON/HTTP |
| BC7 | Sandbox & security | sandbox / capability / container / mock | **ACL**gate BC2  |
| BC8 | Document & data IO | document / compress / ccr / file.* / web.fetch | BC2  |
| BC9 | Scheduling & concurrency infra | schedule / event / worker_channels | BC2  / cron / worker |

### 1.1 Interpreter  service locator

 `Interpreter`  30+  **6  BC ** BC3/BC4/BC5/BC7/BC8/BC9 service locator—— service locator 

 `AUDIT_ARCHITECTURE_REPORT.md`  #1 skill/plan/refine/container 3  43  `Clone` impl**""**

---

## 2. Domain Facade 

### 2.1 

 `Interpreter` " + service locator""** + 6  facade**" 2

```rust
// 
struct Interpreter {
    // 
    core: CoreRuntime,           // globals, environment, v2_arena, tool_registry

    // 6  facade BC  + 
    ai: AiRuntime,               // BC3: model_routes, ai_cache, retry, budget, context_window
    orchestration: OrchRuntime,  // BC4: pregel, plans, refine, skill, toolplane
    persistence: PersistRuntime, // BC5: recorder, audit_sink, checkpoint_saver, memory
    sandbox: SandboxRuntime,     // BC7: sandbox, container, capability, tool_planes
    registry: RegistryRuntime,   // BC8/BC9 : trait_registry, impl_table, mock, ccr
    infra: InfraRuntime,         // BC9: bus, scheduler, string_interner
}
```

### 2.2  facade  trait object / 

|  |  |  |  |
|------|------|------|------|
| **Domain facade** | Clone  43  | facade  borrow  |   C1/C2  |
| trait object (`Box<dyn AiFacade>`) |  |  vtable" Rust" |   |
|  crate /  |  |  C1 async"" |   |

**Facade  reversible decision** struct  crate  facade  trait object facade crate 

### 2.3 sync/async  3

|  |  | tokio? |  |
|----|------|--------|------|
| Language core (BC1) | sync, pure, no I/O |  |  property-test fuzz |
| Execution runtime + facades (BC2-5,7-9) | sync, tree-walk |  |  C1  AI HTTP ureq |
| Transport (BC6) | async, tokio |  | HTTP/MCP/LSP  async |
|  | `tokio::task::spawn_blocking` + channel | — | async  sync  blocking pool channel  |

****v0.50  http_server/mcp_server  tokioADR-002 

---

## 3. ADR

### ADR-001: Interpreter  Domain Facade 

**Status**: Proposed

**Context**
`Interpreter` `src/interpreter/mod.rs:203-275` **33 **12 pub + 21 private 6  bounded context struct + 3  + 43  Clone`builtins.rs`  5011 6  BC `AUDIT_ARCHITECTURE_REPORT.md`  #1  30+2026-07-08 grep  33 12  pub 

**Decision**
 BC  6  facade structAiRuntime / OrchRuntime / PersistRuntime / SandboxRuntime / RegistryRuntime / InfraRuntime`Interpreter`  + 6  facade facade  `&Interpreter` 

**Consequences**
-   facade struct 
-   facade "builtins.rs 0 "
-  Clone  43  ~10  + 6 facade  Clone
-  facade  borrow  borrow checker ——facade  owned  facade 
-  —— InfraRuntime

---

### ADR-002: Sync-first async 

**Status**: Accepted

**Context**
" async runtime "Cargo.toml  v0.50  http_server/mcp_server/lsp  tokio(a)  async  AI / (b)  syncasync 

**Decision**
 (b)BC1-BC2 +  facadeBC6 tokio `spawn_blocking`  sync  channel  AI`ai.stream` sync /reader  sync stream  async stream

**Consequences**
-   C1  property-test / fuzz
-   HTTP ureq reqwest+tokio 
-   token  sync  transport ——spawn_blocking  tokio worker ADR-008  VM
-   AI sync reader → async sink  channel —— Plateau C 
-  **** asyncfacade  async 

---

### ADR-003:  VM

**Status**: Proposed

**Context**
 NodeId  VM  10× mora —— AI  I/Oureq `docs/ARCHITECTURE.md` §13 " VM v0.55+"

**Decision**
** Plateau A/B  VM** Plateau B bench suite" AI I/O"" VM  ≥3× " Plateau C  VM 

**Consequences**
-  VM —— VM  Plateau C
-   Plateau A 
-  ——
-  facade ""

---

### ADR-004:  JSON Value serde-free 

**Status**: Proposed

**Context**
 3  JSON Value `flow::json_to_value` / `lsp::json::Value` / transport  lsp::json::Value+ 4  JSON flow / record / audit / orchestrate_v2`ARCHITECTURE.md` §6.1-6.2  serde  C2/ + 

**Decision**
** serde** `json::Value`  `lsp::json::Value`  `src/json/mod.rs` 4  `to_string` / `from_str`transport recordauditorchestrate 

**Consequences**
-   3  Value / 4 
-   serde-free C2—— JSON parser 
-  4 ——
-   serde derive —— mora Value enum derive 

---

### ADR-005: ASTv2 

**Status**: Done v0.51  2026-07-08

**Context**
 `ParserV2 → ASTv2 → ast_v2_to_v1  →  AST → ``ast_v2_to_v1.rs` 

**Decision**
 ASTv2NodeId + AstArena `ast_v2_to_v1.rs`  AST 

**Consequences**
-  `src/ast_v2_to_v1.rs` 0 
-  `interpreter/mod.rs:18`  "v1 AST types no longer imported — all v2 paths use ast_v2 / common"
-  
- N/A  `execute` / `evaluate`  NodeId typeck / LSP  ASTv2
-  ADR  `README.md` `AUDIT_ARCHITECTURE_REPORT.md`v0.0.52  trust-but-verify

---

### ADR-006:  CheckpointSaver trait

**Status**: Done 2026-07-08

**Context**
 `CheckpointSaver` trait`orchestrate_v2::CheckpointSaver`4 Pregel  `checkpoint::CheckpointSaver`5 tool API `ARCHITECTURE.md` §3.1 + §10 P0-1 

**Decision**
 `checkpoint::CheckpointSaver` trait `delete`Pregel  trait

**Consequences**
-   `trait CheckpointSaver`  `src/checkpoint/mod.rs:294`
-  `orchestrate_v2.rs:20`  `use crate::checkpoint::{Checkpoint, CheckpointSaver, MemorySaver, SendTask}`——Pregel  trait
-  `Interpreter.checkpoint_saver: Option<Arc<dyn CheckpointSaver>>`  trait
-  ADR-005 ADR  v0.50 

---

### ADR-007: Value  Command / Send  Dict-sentinel 

**Status**: Proposed

**Context**
v0.50  Pregel  Dict-sentinel`{"__command__": ...}` / `{"__send__": ...}` agent  Command/Send `ARCHITECTURE.md` §3.4 + §10 P0-3/4  `Value` 

**Decision**
 `value.rs`  `Value` enum  `Command { goto, update, resume }`  `SendTask { target, input }` Pregel  `parse_agent_output`  sentineltypeck 

**Consequences**
-  typeck  Command/Send
-  `"__command__"` 
-  Value enum  24 → 26——mora  Value 
-   `match Value`  arm—— Rust 
-  Plateau A 

---

### ADR-008: v0.x  v1.0 

**Status**: Proposed

**Context**
README " v1.0"LSP`mora install`  surface  v0.x

**Decision**
 v0.x  `mora-spec.md` §20

|  |  |  |
|----|------|-------------------|
| **Stable** |  breakingbreaking  deprecation  | `let` / `task` / `if` / `for` / `match` / `p"..."` / `serve as http`  |
| **Evolving** |  breaking minor  | trait/impl/struct/enumorchestraterecord/replayLSP  |
| **Experimental** |  breaking | Pregel checkpointrefineskillToolPlaneCCR v0.4x+  |

**Consequences**
-  " v1.0"
-   Stable 
-   surface ——
-  "Stable"——

---

### ADR-009:  workspace crate + 

**Status**: Proposed

**Context**
 crate`mora`+ 83  workspace`mora-core` / `mora-ai` / `mora-serve` / `mora-cli` crate  crate  `pub` feature flag `Cargo.toml` LSP/binary  lib 

**Decision**
**Plateau A/B  crate** ADR-001  facade `src/runtime/ai.rs` / `src/runtime/orch.rs` / ... `mod`  crate " facade "" facade " Plateau C/D  crate

**Consequences**
-   crate /feature 
-  facade  Rust `pub(crate)` +  `pub`
-  —— clean build ~40s
-  facade  crate 

---

### ADR-010:  v1.0 

**Status**: Proposed

**Context**
`mora-spec.md` §13 T-Num/T-Str/T-Add/T-Index/T-Call/T-TraitDispatch" T-Let/T-If/T-Match/T-Pipe/T-Question"README " v1.0 """""""

**Decision**
****

1. ****`docs/semantics/`PR  let/if/for/match p"..." / orchestrate
2. ****`tests/property/` property test `let x = e; x == e` ""
3. **HM ** typeck  pass`MORA_HM=1`  ad-hoc typeck 

**Consequences**
-  " v1.0" PR 
-  property test 
-  —— spec 
-  HM  ad-hoc typeck ——CI  pass 

---

## 4. Plateau 

**** v1.0  4  plateau plateau gate——plateau 

### Plateau A — v0.52 – v0.55

****

|  |  ADR |  |
|--------|----------|----------|
| ~~ASTv2 ~~ | ~~ADR-005~~ |  2026-07-08 `ast_v2_to_v1.rs` 0  |
| ~~ CheckpointSaver trait~~ | ~~ADR-006~~ |  2026-07-08  traitPregel  |
| Interpreter facade  | ADR-001 | 6  facade struct builtins.rs  ≤400 LOC  |
| Value::Command / Send  | ADR-007 | Dict-sentinel  |
|  JSON Value | ADR-004 | 3  Value → 1 4  → 1  |
|  builtins.rs / dispatch.rs / main.rs | — | builtins.rs5011 LOC `builtins/{file,sandbox,ai,...}.rs`dispatch  MethodDispatch traitmain.rs  `cli/` |
| unwrap()  | — |  unwrap  378 ↑44 since v0.52 ≤30 `expect("")` |
|  | — | parser → typeck → builtins → dispatch  |
| v0.x  | ADR-008 | `mora-spec.md` §20  |

** gate** + CI  + 639→700+ tests

### Plateau B — v0.56 – v0.65" v1.0"

****" v1.0"——

|  |  ADR |  |
|--------|----------|----------|
|  | ADR-010 | `docs/semantics/`  let/if/for/match/task/pipe/p"..." |
|  | ADR-010 | `tests/property/`  |
| HM  pass | ADR-010 | `MORA_HM=1`  ad-hoc typeck  < 5% |
|  | ADR-003 | `benches/`  + AI I/O"" |
|  /  | — | `ai.embed` / `memory.*`     |
|  spec ↔ impl  | — | CI  spec-derived property test |

** gate** + property test HM 

### Plateau C — v0.66 – v0.75

**** Plateau B ****——

|  |  |  |
|--------|----------|----------|
|  VM | ADR-003 VM  ≥3×  | VM bench  |
| async  AI  |  | sync reader → async sink channel  |
| GPU  |  GPU  | mora  GPUvalue  |
|  | worker  | facade stress test  |

** gate**VM 

### Plateau D — v0.76 +

**** API

|  |  |
|--------|----------|
| `mora install`  |  registry +  |
| FFI /  ABI | C FFI +  ABI  |
|  |  mora  LSP/formatter/debugger  |
|  workspace | ADR-009  |

** gate** mora /

---

## 5. 

|  |  |  |  |
|------|------|------|--------|
| Facade  | Clone  | borrow  |  facade→crate  |
| Sync-first |  property-test |  token  |  facade  async  |
|  VM |  |  |  facade  |
|  JSON serde |  |  derive  |   |
| ASTv2  |  |  |   |
|  CheckpointSaver |  trait |  |   |
| Value::Command/Send |  | Value  |   |
| v0.x  |  |  |   |
|  workspace |  |  |   |
|  |  v1.0  |  |   |

---

## 6. Plateau A 

""**ADR-005ASTv2  ADR-006 CheckpointSaver 2026-07-08 **

1. ** InfraRuntime facade**ADR-001 — bus/scheduler/string_interner  facade  facade 
2. ** JSON Value**ADR-004—  facade
3. **Value::Command/Send **ADR-007— typeck 
4. ** AiRuntime facade**ADR-001 — 9  AI  god object Interpreter 
5. ** 4  facade**ADR-001 — 
6. ** builtins.rs / dispatch.rs / main.rs** — facade 
7. **unwrap **378 + **** —  facade PR 
8. **v0.x **ADR-008—  surface  Stable

---

## 7. 

|  |  |
|------|------|
| `docs/ARCHITECTURE.md` |  WHAT WHY + HOW TO |
| `RESEARCH_PRIMITIVES_MASTER_v2.md` | v0.41-v0.50  Plateau A "" |
| `docs/mora-spec.md` |  ADR-008/010  spec §13/§20  |
| `AUDIT_ARCHITECTURE_REPORT.md` | 5  ADR-001/005/006  #1/#2/#3 |
| `PROJECT_HEALTH_REPORT.md` |  Plateau A  =  P2  |

---

## 8. 



1. **""**—— ADR  ADR-005  ASTmora  639 
2. **" async/serde/"**—— best practice mora  C1/C2 "" best practice

Plateau " v1.0""/"""property testfacade  PR 

**** ADR-001facade  ADR-008 Plateau A  ADR  Plateau A  accept
