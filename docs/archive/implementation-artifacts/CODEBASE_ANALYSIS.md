# Mora-lang 

> ****2026-07-08v0.51 baseline, Cargo 0.0.53
> ****83  `.rs` ~40,000 LOC639 tests
> **** /  / ++  + grep 
> ** grep **

---

## 1. 

### 1.1 

```
mora-lang/
 Cargo.toml              # 0.0.53, edition 2024, 17  Rust 
 build.rs                #  MORAGIT_VERSION env
 src/
    lib.rs              # pub const VERSION + 27  pub mod
    main.rs             # CLI  mora (1043 LOC)
    bin/lsp.rs          # LSP server  mora-lsp
    common.rs           # Span/Literal/BinaryOp  (76 )
   
      (BC1 Language core) 
    lexer.rs            #  (970 LOC), TokenType 129 
    parser_v2/          #  (~3160 LOC, 3 )
    ast_v2.rs           # Arena AST, NodeId  (686 LOC)
    typeck/             #  (~3400 LOC, 3 )
    value.rs            # Value enum 27  + Environment (2372 LOC)
    flow.rs             #  + eval_binary (2701 LOC)
   
      (BC2 Execution runtime) 
    interpreter/        #  (~13000 LOC, 10 )
       mod.rs          # Interpreter struct (33 ) + interpret()  (3359 LOC)
       execute.rs      # StmtKind  (1044 LOC)
       evaluate.rs     # ExprKind 
       dispatch.rs     # Value  × method  (1318 LOC)
       builtins.rs     # call_xxx_method  (5011 LOC, 0 )
       ai_chat.rs      # AI  + retry
       orchestrate_v2.rs # Pregel BSP 
       ...
   
      (BC6 Transport) 
    http_server.rs      # async tokio HTTP (1532 LOC)
    mcp_server.rs       # async tokio MCP (1585 LOC)
    lsp/                #  LSP (10 providers)
   
      (BC3-5,7-9)  16 
        ai_infra.rs     # ContextWindow/SpeculativeVerifier  (13 )
        record/ audit/ checkpoint/  # BC5 
        sandbox/        # BC7  (policy + capability + Docker)
        document/ compress/ ccr/    # BC8  IO
        event/ schedule/             # BC9 
        skill/ plan/ refine/ toolplane/ orchestrate_dag/ heartbeat/ mock/
        trace_collector.rs
 tests/                  # 2 
 examples/               # 23  .mora (7  + 16 legacy)
 docs/                   # 22 
```

### 1.2 

|  |  | LOC |  |
|------|------|-----|--------|
| `lexer.rs` |  → Token  Error token  panic | 970 | **0** |
| `parser_v2/statements.rs` | let/task/trait/orchestrate/skill  | 1863 | **0** |
| `ast_v2.rs` | Arena  typed ASTNodeId  | 686 | **0** |
| `typeck/mod.rs` | Type 34  + TypeChecker  | 2055 | 68 |
| `typeck/check.rs` |  | 1338 | **0** |
| `interpreter/mod.rs` | Interpreter struct(33 ) + interpret()  | 3359 | 137 |
| `interpreter/builtins.rs` | call_xxx_method  | 5011 | 101 |
| `interpreter/dispatch.rs` | Value  × method  | 1318 | **0** |
| `interpreter/execute.rs` | StmtKind 40+  | 1044 | **0** |
| `interpreter/evaluate.rs` | ExprKind 22  | — | **0** |
| `main.rs` | CLI  + record/replay  | 1043 | — |
| `value.rs` | Value 27  + Environment  | 2372 | — |

---

## 2. 

### 2.1 CLI `src/main.rs:26`

```
mora <file.mora>
  → main() [main.rs:26]
    → print_banner() [main.rs:71]
    → match args[1] [main.rs:78]
      → run_file(&args[1]) [main.rs:259 ]
```

`run_file` `main.rs:370`

```
1. fs::read_to_string(path)                          [main.rs]
2. parse_with_v2(source)                             [main.rs:17]
    Lexer::new(source).scan_tokens() → Vec<Token>  [lexer.rs:172,181]
    ParserV2::new(tokens)                          [parser_v2/mod.rs:24]
       parser.parse() → Vec<NodeId>                [parser_v2/mod.rs:33]
          declaration()  switch 30+         [parser_v2/mod.rs:66]
              statements.rs  *_statement()
              expressions.rs expression()→pipe→binary→unary→call→primary
       parser.into_arena() → AstArena              [parser_v2/mod.rs:58]
3. typeck::check_program(&node_ids, &arena)          [typeck/mod.rs:1037]
     collect_signatures (Trait/Impl/Struct)  [typeck/mod.rs:1063]
     check_stmt → check_expr                 [typeck/check.rs:18,815]
       Pregel: check_orchestrate_pregel            [typeck/pregel_check.rs:62]
   →  process::exit(2)
4. Interpreter::new().interpret(&node_ids, &arena)   [interpreter/mod.rs:680]
   →  process::exit(1)
```

`--repl` / `--check` / `install <url>` / `record {list|stats|timeline|...}` / `snapshot` / `replay` / `diff` / `mcp {tool-list|tool-search|toolsets}`

### 2.2 `interpreter/mod.rs:680`

```rust
pub fn interpret(&mut self, stmt_ids: &[NodeId], arena: &AstArena) -> Result<(), String> {
    self.v2_arena = Some(Arc::new(arena.clone()));        //  arena 
    for stmt_id in stmt_ids {                              // 
        let kind = arena.get_stmt(*stmt_id).kind.clone();
        match self.execute(&kind, arena)? {
            FlowSignal::None => {}
            FlowSignal::Return(val) => return Err(...),    //  return 
            signal => return Err(...),
        }
    }
    //  main task task
    let main_task = self.globals.lock().get("main").clone();
    if let Some(Value::Task { params, .. }) = main_task
        && params.is_empty() {
        //  stmt_ids  TaskDef{name:"main", body}  body
        ...
    }
    Ok(())
}
```

****`execute(stmt_kind)` → `evaluate(expr_id)` → `call_method` → `dispatch` → `builtins` JIT`FlowSignal` Return/Break/Continue/None

### 2.3 AI 

****`p"..."` ** AI ** `PromptString` → AST `ExprKind::Prompt` → `evaluate_prompt``evaluate.rs:247` `Value::String`

 AI 

|  |  |  |
|------|------|------|
| `Conversation.chat` | `dispatch.rs:830` | → `real_ai_chat``ai_chat.rs:143`→ trace span → `real_ai_chat_inner`  JSON + retry → HTTP |
| `batch_chat` | `dispatch.rs:239` | → `do_ai_chat``ai_chat.rs:16` `OPENAI_API_KEY` → mock  `real_ai_chat` |
| `Agent.run` | `ai_chat.rs:737` | →  `model_routes` → `real_ai_chat_with_tools`  |

`with` `execute.rs:339` `model/temperature/max_tokens/system/mock_llm`  `current_ai_config``route`  API  `run_agent` 

---

## 3. 

### 3.1 

```
common.rs (, )
    ↑
lexer.rs (,  std)
    ↑
ast_v2.rs → common, typeck::Type
    ↑               ↑
parser_v2/* → ast_v2, common, lexer    typeck/* → ast_v2, common
    ↑                                        ↑
      
         (ast_v2:10 use typeck::Type  ←→  typeck:6 use ast_v2)
                    ↑
              interpreter / main / lsp
```

****`ast_v2`  `typeck` Rust  crate 

### 3.2 

```
interpret(stmt_ids, arena)                          [mod.rs:680]
   execute(stmt_kind, arena)                      [execute.rs:11]
        StmtKind::Let → env.define(name, evaluate(init))
        StmtKind::If → evaluate(cond) →  execute(then/else)
        StmtKind::TaskDef → env.define(name, Value::Task{...})
        StmtKind::Expr → evaluate(expr_id)       [evaluate.rs:12]
        StmtKind::Orchestrate → execute_orchestrate_v2
        ... (40+ StmtKind )
            
            evaluate(expr_id, arena)                 [evaluate.rs:12]
               ExprKind::Literal → literal_to_value
               ExprKind::Binary → eval_binary     [flow.rs:99]
               ExprKind::Call → evaluate_call     [:86]
               ExprKind::MethodCall → evaluate_method_call → call_method
               ExprKind::Pipe → evaluate_pipe     [:117]
               ... (22 ExprKind )
                    
                    call_method(value, method, args)  [dispatch.rs:424]
                       Value::List → list methods (map/filter/reduce/...)
                       Value::Dict → dict methods
                       Value::String → string methods
                       Value::Builtin(kind, method) → builtins.call_xxx_method
                       Value::Conversation → ai.chat/stream
                       Value::Agent → agent.run
                       Value::Router → router.listen ( HTTP server)
                       Value::McpServer → serve ( MCP server)
                            
                            builtins.rs call_xxx_method (5011 LOC)
                               call_file_method        (~242 )
                               call_sandbox_method     (~385 , )
                               call_ai_method          (~214 )
                               call_plan_method        (~190 )
                               call_toolplane_method   (~138 )
                               ... (13  call_xxx)
```

### 3.3 sync/async 

|  |  | tokio? |  |
|----|------|--------|----------|
| Language core (BC1) | sync, pure |  | — |
| Interpreter + facades (BC2-5,7-9) | sync, tree-walk |  | — |
| HTTP server (BC6) | async |  | `tokio::task::spawn_blocking`  sync  (`http_server.rs:203`) |
| MCP server (BC6) | async |  | `spawn_blocking` + `blocking_write()` (`mcp_server.rs:384`) |
| LSP server (BC6) | **** |  | ** Interpreter**—— `parse_code` + `typeck`  diagnostics |

****LSP  HTTP/MCP —— Mora hover/completion/definition  AST 

---

## 4. 

### 4.1 BC1 Language core

|  |  |  |
|------|------|----------|
| `lexer.rs` | →Token  Error token  panic | TokenType(129 ), Token, Lexer |
| `parser_v2/` | Arena  ast_v2  | ParserV2, declaration()  switch |
| `ast_v2.rs` | Arena AST NodeId  | NodeId(usize), AstArena( Vec), TypedExpr/TypedStmt, ExprKind(22), StmtKind(40+) |
| `typeck/` |  | Type(34 ), TypeChecker, check_program() |
| `common.rs` |  | Span, Literal, BinaryOp, GenericParam |
| `value.rs` |  +  | Value(27 ), Environment(HashMap ) |
| `flow.rs` |  +  | FlowSignal, eval_binary |

### 4.2 BC2 Execution runtime

|  |  |
|--------|------|
| `mod.rs` | Interpreter struct(33 ) + interpret()  + parse_code() + LruCache |
| `execute.rs` | StmtKind 40+  |
| `evaluate.rs` | ExprKind 22  |
| `dispatch.rs` | Value  × method  |
| `builtins.rs` | 13  call_xxx_method file/sandbox/ai/plan/... |
| `ai_chat.rs` | AI HTTP  + retry + mock |
| `orchestrate_v2.rs` | Pregel BSP PLAN→EXEC→UPDATE |
| `trait_dispatch.rs` | trait  |
| `ai_helpers.rs` / `orchestrate.rs` |  |

### 4.3 BC3-9

|  | BC |  | Interpreter ? |
|------|----|------|:-:|
| `ai_infra` | BC3 | ContextWindow/SpeculativeVerifier/CacheWarmer |  |
| `record` | BC5 |  record/replay/diff (JSONL) |  |
| `audit` | BC5 | SHA-256 hash  |  |
| `checkpoint` | BC5 | Pregel  (Memory/Sqlite) |  |
| `sandbox` | BC7 |  + Capability token + Docker  |  |
| `document` | BC8 |  IR + 6  (PDF/MD/HTML/DOCX/PPTX/OCR) |  |
| `compress` | BC8 | 5  + SmartCrusher |  |
| `ccr` | BC8 |  |  |
| `event` | BC9 |  (O(segments) ) |  |
| `schedule` | BC9 | cron  |  |
| `skill` | BC4 | SKILL.md  +  |  |
| `plan` | BC4 |  checklist  |  |
| `refine` | BC4 |  |  |
| `toolplane` | BC4 | Core/Extension  |  |
| `orchestrate_dag` | BC4 | DAG  (Kahn) |  |
| `heartbeat` | BC4 | markdown checklist  |  |
| `mock` | BC7 |  mock registry |  |
| `trace_collector` | BC5 |  OpenTelemetry  |  |

---

## 5. 

### 5.1   / 

| # |  |  |  |
|---|------|------|------|
| S1 | **Interpreter 33  god object** | `mod.rs:203-275` | 6  BC  struct +  + Clonepub  |
| S2 | ** 0 ** | `execute.rs` / `evaluate.rs` / `dispatch.rs` / `ai_chat.rs` | ~5000 LOC // |
| S3 | **lexer/parser 0 ** | `lexer.rs` / `parser_v2/*` |  |
| S4 | **unwrap 378 ** | builtins.rs 85  |  panic v0.52  334↑44 |
|  S5 | ~~CORS  `*`~~ **** | `http_server.rs:send_response` |  `MORA_CORS_ORIGIN` env `*`  S6  127.0.0.1  |
|  S6 | ~~ 0.0.0.0~~ **** | `dispatch.rs:Router.listen` |  `127.0.0.1:3000` `0.0.0.0:3000` |
| S7 | **install ** | `main.rs:263-308` | curl/wget  vendor/ checksum/signature SHA256  URL  `#sha256=...`  |
|  S8 | ~~tokio Runtime::new().unwrap() ~~ **** | `dispatch.rs:block_on_async` |  `block_on_async` helper `Handle::try_current()`  runtime  `block_in_place` Runtime `.unwrap()` |

### 5.2 🟡 

| # |  |  |  |
|---|------|------|------|
| M1 | **builtins.rs 5011 LOC ** | `builtins.rs` |  `builtins/{file,sandbox,ai,plan,...}.rs` |
| M2 | **dispatch.rs match ** | `dispatch.rs` |  `MethodDispatch` trait Value  impl |
| M3 | **main.rs 1043 ** | `main.rs` | CLI  + record  + install + snapshot  `cli/` |
| M4 | **ast_v2 ↔ typeck ** | `ast_v2.rs:10` ↔ `typeck/mod.rs:6` |  Type  |
| M5 | **AstArena  NodeId** | `ast_v2.rs:610` | exprs  stmts  NodeId(usize)get_expr/get_stmt  |
| M6 | **** | parser  `eprintln!`(88 ) vs typeck  `Vec<TypeError>` | LSP  parser  |
| M7 | **typeck  dead_code** | `typeck/mod.rs` | LifetimeEnv/BorrowChecker/substitute_type_hint  |
| M8 | **Pregel ** | `orchestrate_v2.rs` | Merge reducer fallback  LastHITL interrupt Send  |
| M9 | **Route/Load ** | `statements.rs:442` / `check.rs:122` | Route "parse+typecheck-only, never executed"Load "dead-but-typeable" |

### 5.3 🟢 

| # |  |  |
|---|------|------|
| L1 | parser_v2/mod.rs:75  :113  `else if Trait`  | `parser_v2/mod.rs` |
| L2 | pregel_check  check.rs  Command/Send  | `pregel_check.rs:287` / `check.rs:1307` / `check.rs:859` |
| L3 | main.rs:549 `_ensure_mode_imported`  hack | `main.rs` |
| L4 | match  vs match  | `statements.rs:261`() vs `expressions.rs:226`() |
| L5 | mcp notification  | `mcp_server.rs:186` tokio::spawn fire-and-forget |
| L6 | http_server  Host  | DNS rebinding  |

### 5.4 

" × "

1. **** S5/S6CORS + + S7install 
2. **Plateau A **S1  AiRuntime facade9  AI  god object + S2/S3 
3. ****S4 unwrap  facade PR 
4. ****M1/M2/M3  + M6 

---

## 6. 

|  |  |  |  |
|------|--------|------|------|
| TokenType | 129 | `lexer.rs:2` |  8 Identifier/String/Int/Float/... |
| Type | 34 | `typeck/mod.rs:39` |  7 +  4 + Union +  16 |
| Value | 27 | `value.rs:143` | ///AI//trait/ |
| ExprKind | 22 | `ast_v2.rs:81` |  Prompt/Command/Send (v0.50) |
| StmtKind | 40+ | `ast_v2.rs:215` |  Orchestrate/SkillDef/PromptSection |
| BuiltinKind | 28 | `value.rs:44` |  |
| Interpreter  | 33 | `mod.rs:203` | 12 pub + 21 private 6 BC |

---

## 7. 

" +  + grep "

1. ** 1** lexer/parser/ast/typeck///
2. ** 2** interpreter/  + value/flow//AI /Pregel
3. ** 3**+ main/http/mcp/lsp + 16  CLI /server //
4. **** `main.rs:26` + `interpreter/mod.rs:680` 
5. **grep **/LOC/unwrap/ grep 

** trust-but-verify **
- ADR-005
- ADR-006CheckpointSaver
- Interpreter 21 pub→  33

 grep 
