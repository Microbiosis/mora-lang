# Mora Architecture (v0.50 snapshot)

>  49  `.rs` 605 3 
>
> v0.50 release baselinequality = 99/100
>
> 
> - [mora-spec.md](mora-spec.md) — 20 30K
> - [orchestrate_v50_implementation_plan.md](orchestrate_v50_implementation_plan.md) — v0.50 Pregel 
> - [multi-agent-design.md](multi-agent-design.md) — Multi-Agent 
> - [influences.md](influences.md) — 9 
> - [CHANGELOG.md](../CHANGELOG.md) — 

## 0. TL;DR

Mora  **AI-native **3  +  +  + LSP IDE 

|  |  |
|---|---|
|  `.rs` | **49** |
|  | **~38,400** |
|  | **605 passed / 0 failed / 14 ignored** |
| Cargo  | 11 (ureq / tokio / parking_lot / flate2 / sha2 / quick-xml / pulldown-cmark / lopdf+pdf-extract / undoc / ocrs+rten / uuid+rusqlite) |
|  | 3 : `mora` / `mora-lsp` / (mora-mcp/mora-serve v0.04 ) |
|  | build  / test  / fmt  / clippy  (99/100, 6 dead_code warning  v0.50 ) |
| Cargo.toml version | `0.0.53` `MORAGIT_VERSION` env → `mora::VERSION` |
| Git `git ls-files '*.rs'` | 50 ( generated) |

## 1. 

```
mora-lang/
 Cargo.toml                        # 0.0.53, edition 2024, build = "build.rs"
 build.rs                          #  Cargo.toml version  MORAGIT_VERSION env
 CHANGELOG.md                      # 99K 
 README.md                         # 13K 
 src/                              # 49  .rs,  lib 
    lib.rs                        # pub const VERSION + 27  pub mod
    main.rs                       # CLI : mora
    bin/lsp.rs                    # LSP server: mora-lsp
    lexer.rs / parser_v2/ / ast_v2.rs    # 
    interpreter/                   #  7  + 5 builtin 
    typeck/                       #  ( pregel_check v0.50)
    value.rs / flow.rs / event/   #  +  + 
    http_server.rs / mcp_server.rs / main.rs   # transport  (v0.50 tokio  async)
    checkpoint/                   # v0.50  (MemorySaver + SqliteSaver)
    compress/ / document/        #  (6 backend + SmartCrusher)
    record/ / audit/ / sandbox/  #  +  hash  + 
    skill/ / plan/ / refine/ / heartbeat/  # CLI-Anything 
    schedule/ / mock/ / ccr/      #  + Mock + Headroom CCR
    orchestrate_dag/              # 
    toolplane/ / trace_collector.rs / ai_infra.rs   # ToolPlane + 
    lsp/                          # LSP server (server + json + 10 providers)
    common.rs                     # Span / Literal / BinaryOp / GenericParam / ...
 tests/                            # 
    orchestrate_v50_integration.rs  # 27  Pregel 
    parser_v2_integration.rs      # 6  parser e2e
 examples/                         # 5  demo (compact_demo / compress_* / integration_v0_34 / mcp_server_demo)
    _legacy/                      # 18  v0.04  legacy demo
 docs/                             # 
 vendor/                           # `mora install <url>` 
```

## 2.  /  /  

```

                              CLI : mora <file>                            
                                                                             
  1.  (src/main.rs:run_file)                                              
       fs::read_to_string(path)                                              
                                                                            
  2. parse_code (src/interpreter/mod.rs:25)                                   
       src/lexer.rs::Lexer::new(source).scan_tokens()                        
          70+  (TokenType ,  §3)                              
          String/Char/Number/Int/Float literal                        
           emit TokenType::Error(msg)  panic (v0.31)              
       src/parser_v2/::ParserV2::new(tokens).parse()                        
           Token : eprintln +  NodeId                        
           declaration()  switch  token  30+                
           into_arena() → (Vec<NodeId>, AstArena)                          
                                                                            
  3. typeck::check_program (src/typeck/mod.rs:1037)                           
       : collect_signatures (Trait/Impl/Struct + 6 builtin)         
       : check_stmt → check_expr (40+ StmtKind, 22 ExprKind)        
           Union :  Union = Any                                   
           unknown type name  TypeError (line 222 check_let_stmt)          
            pregel_check (OrchestrateKind::Pregel 9 )                
       errs.is_empty()  process::exit(2)                                  
  4. Interpreter::interpret(&node_ids, &arena) (src/interpreter/mod.rs:682)   
        stmt  + main task body                                       
        OrchestrateKind::Pregel → execute_orchestrate_v2                 
                                                                             

```

### 2.1 Lexer969 

`TokenType` 

|  |  |
|---|---|
|  | Let / Task / If / Then / End / Return / True / False / Nil / For / In |
|  | Match / With / Save / Load / Import / Export / Parallel / Fn |
| I/O | Read / Write / Append / ReadBytes / WriteBytes / Stream / Tool / Break / Continue |
|  | Route / Observe / Span / Tags / Record / Trace / Metrics / Otel |
| v0.19 / | Worker / Send / Receive / Transaction / Commit / Rollback / Compensation |
| v0.20 | Macro |
| v0.08  | Trait / Impl / Dyn / Self_ / Where |
| v0.23  | Type / Enum / Struct |
| v0.25  Agent | Orchestrate / Edges / Loop / MaxRounds / ExitWhen / Rounds / Eval / Skill / Expect / Tolerance |
| v0.26/27 | Prompt / Document |
| **v0.50 ** | **State / Node / Channel / Checkpoint / Rewind / Resume / Thread / Dynamic / Map / Reduce / FanIn / FanOut / Interrupt / Before / After / Command / Goto / Update / Add / Last / Merge**21  |
|  | Identifier(String) |
|  | String / Char / Int / Float / Number / PromptString |
|  | Plus / Minus / Star / Slash / Percent / Assign / Equal / NotEqual / Greater / Less / GreaterEqual / LessEqual / Pipe |
|  | LParen / RParen / LBracket / RBracket / LBrace / RBrace / Dot / DotDotDot / Comma / Colon / Arrow / Question / Bang / At / Newline / EOF / Error |
|  | Amp / AmpMut / Lifetime / ColonColon / As / Into |

### 2.2 Parser3 ~3,160 

- `ParserV2` `tokens: Vec<Token>` + `current: usize` + `arena: AstArena`
-  `parse()`  Newline  `declaration()`
- `declaration()`  switch 30+ 
- `expression()` 4 pipe → binary → unary → call → primary
- v0.50 primary  `Command { goto, update, resume }` / `Send { target, input }`

### 2.3 TypeCheck~3,400 

`Type` 38 `String / Char / Int / Float / Number / Bool / Nil / List(T) / Dict(K,V) / Task / Closure / ...` + `Trait{name, generics}` + `Union(Vec<T>)` Union = Any 

****
1. `collect_signatures`  trait/impl/struct + 6 builtinprint/range/len/ai.chat/Router::new/McpServer::new
2. `check_stmt`  switch → `check_expr` 22  variant 

`typeck::pregel_check::check_orchestrate_pregel`  9 state_schema type hint / edges endpoint / checkpoint saver / interrupt / command goto / send target /  / agent  /  command_gotos & send_targets

**3  pub **  v0.51  Command / Send target`check_command_placeholder` / `check_send_placeholder`

### 2.4 Interpreter~13,000 

7  + 30+  `Interpreter` struct

|  |  |
|---|---|
|  | `globals / environment / tool_registry / model_routes / token_budget / token_usage` |
| Trace | `trace: TraceCollector`OpenTelemetry  |
|  | `current_ai_config / trait_registry / impl_table` |
| v0.14 | `recorder: Recorder`FlightBox  |
| v0.19 | `worker_channels / worker_receivers`crossbeam-channel |
| v0.22 | `ai_cache: LruCache<String>` cap=10000 / `string_interner` cap=50000v0.49  LRU  |
| v0.24 | `draft_model_stats / context_window / speculative_verifier / cache_warmer` |
| v0.25 | `memory_store` |
| v0.34  Arc | `bus / sandbox / scheduler / ccr_store / mock_registry` |
| v0.42.1 | `audit_sink: Arc<dyn AuditSink>` NullSink |
| v0.43.1 | `markdown_memory_dir: Option<PathBuf>` |
| v0.44.0 | `container: Arc<Mutex<Option<ContainerHandle>>>`REAL Docker |
| v0.45.0 | `tool_planes: Arc<Mutex<ToolPlaneRegistry>>` |
| v0.46.0 | `skill_registry` |
| v0.48.0 | `plans / refine_registry` |
| **v0.50** | **`checkpoint_saver: Option<Arc<dyn orchestrate_v2::CheckpointSaver>>`** |

****
- `parse_code` (mod.rs:25) — lex + parse + arena 
- `interpret(stmt_ids, arena)` (mod.rs:682) —  + main task body
- `evaluate(expr_id, arena)` — 22  ExprKind 
- `execute(stmt_kind, arena)` — 40+ StmtKind 
- `call_value / call_function / call_method / call_value_inner` — 

**`Clone for Interpreter`**30+ 5  v0.34 ** Arc**v0.35 P0-A1 →  Clone 

## 3. v0.50 Pregel v0.50 

```
  v0.50 main flow   
   moracode              AST                    
 orchestrate                           OrchestrateKind::Pregel
   pregel x                            { agents, edges,       
   state: {…}                            state_schema,        
   checkpoint: m                         checkpoint,          
   …                                     interrupt_points }   
                  
                                                 typeck::pregel_check
                                                

              Interpreter::execute_orchestrate_v2                 
   1. input = env.get("input_var")                               
   2.  checkpoint.saver  saver:                     
      - "memory" → MemorySaver::new()                            
      - "sqlite" → Err "not yet implemented"                       
      -  → Err "Unknown checkpoint saver"                      
   3. thread_id = evaluate(checkpoint.thread_id) ( "default")  
   4.  PregelEngine::new(&config, saver, thread_id)           
   5. engine.init_channels({"input": input})                       
   6. engine.run(self, arena) → BSP  ( §3.2)           
   7. env.define(result_var, result)                                

```

### 3.1  Checkpoint 

```
orchestrate_v2::CheckpointSaver trait    ←1  Pregel 
  (4 : save/load/list)                Interpreter.checkpoint_saver 
                                          
checkpoint::CheckpointSaver trait       ←2  tool API 
  (5 : +delete)                        checkpoint/mod.rs::rewind() 
```

** trait **`SqliteSaver``src/checkpoint/sqlite.rs:262` E0422  `crate::checkpoint::SendTask`  mod.rs 

### 3.2 BSP orchestrate_v2.rs:252-396

```
while !active_nodes.is_empty() && step < max_steps (1000):
  PLAN:   to_execute = agents ∩ (active_nodes ∪ pending_sends)
  INTERRUPT before:  (for _ip in collect_interrupts(...) {})
  EXEC:   for node in to_execute:
            - record versions_seen[node][channel] = channel_versions[channel]  ()
            - input = build_node_input() = Dict{channels}
            - result = run_orchestrate_agent(node, input) → String
            - parse_agent_output(result):
                "__command__" → Command { goto, update }
                "__send__"     → SendTask(vec![]) ()
                           → Value("result")  result channel
  INTERRUPT after: 
  UPDATE: writes → apply_write(channel, value)  Reducer (Last/Append/Add/Merge)
  COMMAND/SEND:  next_nodes (Command.goto ,  pending_sends)
  CHECKPOINT: if saver: saver.save(thread_id, build_checkpoint(step))
  step += 1
```

### 3.3 Reducer `apply_write`

| Reducer |  |
|---|---|
| `Last` |  |
| `Append` | List extendvalue  List  extend,  push |
| `Add` | Number+Int+Float → ,  → Err "expects number" |
| `Merge(NodeId)` | fallback  Last |

### 3.4 v0.50 

**** / 3  Reducer / MemorySaver / typeck 9  / Command  / 21  lexer+parser
****
- SqliteSaver  Err "not yet implemented"
- Interrupt before/after 
- Send `AgentOutput::SendTask(Vec::new())` 
- Merge Reducer fallback  Last
- `Interpreter::rewind` orchestrate_v2 trait  delete API
- typeck  CommandGoto / SendTargets `// TODO collect from ExprKind::Command inside agents`

## 4. 

49  .rs  17 + v0.50 6 + LSP 12 + reading_order 1 = 36 ** 16 ** src/lib.rs pub mod 

|  |  |  |  API |
|---|---|---|---|
| `common` | — | Span / Literal / BinaryOp / GenericParam / EnumVariant / StructField | — |
| `ai_infra` |  | 13 3  + 10 dead_code  | ContextWindow / SpeculativeVerifier / CacheWarmer |
| `audit` | loongclaw | SHA-256 hash-chained JSONL | AuditSink trait / JsonlAuditSink / NullSink |
| `ccr` | Headroom | Lossy  marker `<<ccr:HASH,SIZE>>` | CcrStore trait / InMemoryCcrStorehash 16 hex v0.35 P0-A4  |
| `checkpoint` | LangGraph | v0.50  | CheckpointSaver trait5  + delete/ MemorySaver / SqliteSaverfeature gate |
| `compress` | Headroom | 5  SubCompressor + ContentRouter + SmartCrusher | compress / crush_json / TopNStrategy / KeepErrorsConstraint |
| `document` | MinerU middle_json | DocumentBackend trait + 6 backend | parse_document(path) → Value::Document |
| `event` | Putter | Wildcard event busO(segments)  | EventBus::on/emit/off/list3 exact / prefix / interior |
| `heartbeat` | mimiclaw | Markdown checklist  | `parse_heartbeat(content)` → HeartbeatReport |
| `mock` | OpenFugu + OpenInfer | MockHandlerNative / Script/ MockRegistry | register / unregister / get / call |
| `orchestrate_dag` | OpenFugu | Kahn's algorithm  | OrchestrateDag::topological_order() |
| `plan` | pi-agent |  StepStatus + emoji + Plan  | Plan::update(updates) / completion_ratio() |
| `record` | FlightBox | Off/Record/Replay+ JSONL  | Recorder + diff_recordings / snapshot / report / audit |
| `refine` | CLI-Anything `/refine` |  | RefineSession::refine(instruction) |
| `sandbox` | MimiClaw + AIOS + loongclaw + pi-mono | Pattern  + Path validation + Capability Token + REAL Docker | SandboxPolicy / CapabilityToken / ContainerHandle |
| `schedule` | MimiClaw cron | Job (Every/At) +  JSON | Scheduler::add / list / remove / tick |
| `skill` | CLI-Anything | MoraSkillSpec (SKILL.md) +  registry | MoraSkillSpec::parse(content) / SkillRegistry |
| `toolplane` | loongclaw | Core/Extension adapter | ToolPlane / ToolPlaneRegistry ai + sandbox |
| `trace_collector` | OpenTelemetry | Span + Metrics + 8 token types | TraceCollector::start_span / get_spans_json / export_otel_json |

### 4.1 6  document backend 

| backend |  |  |
|---|---|---|
| PDF | `lopdf` + `pdf-extract` | `from_bytes` →  extract text |
| Markdown | `pulldown-cmark` | `Parser::new(source)`  event iterator |
| HTML | `quick-xml` | pull-parser + skip_depth  `<script>/<style>` |
| DOCX | `undoc 0.5.2` | `undoc::docx::DocxParser::from_bytes` + walk `Block::Paragraph.plain_text()` |
| PPTX | `undoc 0.5.2` | `undoc::pptx::PptxParser.from_bytes` + `doc.sections[i]` per slide |
| Image | `ocrs` + `rten`MORA_OCR_MODELS_DIR | `image::ImageReader` + `OcrEngine::prepare_input + get_text` |

### 4.2 Sandbox 

```
SandboxPolicy (pattern + path)
   check_builtin(name)         # event::matches wildcard
   check_path(path)            #  `..` + canonicalize  root 
CapabilityToken (13 Capability)
   file.read / file.write / web.fetch / web.search / exec.bash / exec.parallel
   memory.read / memory.write / audit.emit / bus.subscribe / bus.publish
   agent.invoke / agent.register
ContainerHandle (REAL Docker)
    spawn `docker run -d --name mora-<uuid> ... sleep infinity`
   Drop  `docker rm -f` (auto_cleanup , v0.49 C3)
   exec_with_timeout: spawn_blocking + mpsc + killpg
```

## 5. LSP ~2,000 

```
[bin/lsp.rs:24] → mora::lsp::run()
       
       
[src/lsp/server.rs:Server::run()]: 
        loop: read_message → parse_value → handle_message
       
[transport::read_message] — Content-Length framing, ,  \r\n / \n
[lsp::json::Parser] — 6  Value (Null/Bool/Number/String_/Array/Object) + Display/parse
[providers/*] 10  (mod.rs + helpers.rs + 9 method)
       
        hover        → markdown  let/task 
        completion   → 24 keyword + 12 builtin + defs
        definition   → collect_definitions_v2 (let + task)
        references   → collect_references_v2 (Call/MethodCall/Binary/Pipe/...)
        symbols      → Let→Variable(13) / TaskDef→Function(12)
        folding      → If/For/TaskDef body range
        semantic     → 5/8 token types (keyword/function/variable/string/number)
        rename       → defs + refs  WorkspaceEdit
        formatting   → simple_format token  ()
```

**Server capabilities**handle_initializetextDocumentSync { openClose, change:1(full), save } + hover/completion/definition/references/documentSymbol/documentFormatting/rangeFormatting/rename/foldingRange/semanticTokens(legend: 8 types, 2 mods)

**11  LSP request**  `providers::*_v2` 

## 6. v0.50 

### 6.1 "JSON Value" 

1. `flow::json_to_value / value_to_json`V0.10
2. `lsp::json::Value`v0.346  + Display + Parser
3. `http_server::json_lsp_to_value` + `mcp_server::json_to_mora_value`re-use lsp::json::Value

**`http_server.rs:264` + `mcp_server.rs:432/449`  import `crate::lsp::json::Value`**——

### 6.2 4  JSON 

`flow::value_to_json` / `record::event_to_jsonl` / `audit::event_to_jsonl`SHA-256 / `orchestrate_v2::extract_json_string_field`——4 

### 6.3 `#[allow(dead_code)]` 

- `ai_infra.rs` 13  10  `#[allow(dead_code)]`ContextWindow / SpeculativeVerifier / CacheWarmer 
- `typeck/mod.rs` LifetimeEnv / BorrowChecker / substitute_type_hint  dead_code
- `lsp::providers::helpers::parsed_doc_v2 / collect_definitions_v2 / collect_references_v2 / get_line_prefix` 4  dead_code
- `lsp::providers::references_v2`  `#[allow(dead_code)]`  server.rs 

**v0.50 ""**——v0.51+ 

### 6.4  +  serde 

 11  crateureq / tokio / parking_lot / flate2 / sha2 / quick-xml / pulldown-cmark / lopdf+pdf-extract / undoc / ocrs+rten / uuid+rusqlite——** JSON / SSE / LSP  / SQL /  / reading order /  / Capability / Audit hash  **

### 6.5 version sync

`build.rs`  `CARGO_PKG_VERSION` → emit `MORAGIT_VERSION` env →  `env!()`  → `mora::VERSION` + 6  runtime main.rs × 2 / bin/lsp.rs / mcp_server.rs / lsp/server.rs / document/mod.rs  / document/backend/image.rs 

## 7. 

### 7.1 

- **unit test**: 605 passed / 14 ignored
- ****tests/orchestrate_v50_integration.rs: 27  Pregel 
- ****tests/parser_v2_integration.rs: 6  parser e2e
- **doctest**: 1ignored, `src/compress/json.rs:7`

### 7.2 14  ignored 


- `src/sandbox/container.rs::real_docker_spawn_and_destroy` —  docker daemon
- `src/document/backend/image.rs::parses_real_png` —  MORA_OCR_MODELS_DIR
- `src/checkpoint/sqlite.rs::sqlite_*` —  sqlite ** cargo test **
- `src/sandbox/container.rs` Drop  cleanup
- `src/document/reading_order/mod.rs` — fixture PNG
-  `#[ignore = "v0.28 OCR e2e requires MORA_OCR_MODELS_DIR pointing at the v0.28 vendored models; v0.30 will add CI support for OCR e2e"]`

### 7.3 6  3 

|  |  |  |
|---|---|---|
| v0.50  | test_atom_swap_returns / test_partial_basic / test_partial_with_pipe | `state → atom_state``add → f_add`/`add10 → f_add10` |
| v0.50  | test_self_less_method_basic / test_self_less_default_impl | `fn add → fn f_add``m.add → m.f_add` |
| typeck  | task_arg_count_mismatch | `task add → task f_add``add(1) → f_add(1)` |
| typeck  | test_reducer_append_with_list_type_variants | `is_list_type_hint`  `h.contains("list<")` + lowercase |

## 8. CLI 

`mora <file>`  / `mora run <file>` / `--repl` / `--check` / `install <url>` / `record {record|list|stats|timeline|export|audit|report}` / `snapshot [--update]` / `replay` / `diff` / `mcp {tool-list|tool-search|toolsets}`

** typeck  interpret**v0.13  env skip

## 9. 99/100

|  |  |
|---|---|
|  |  PASS |
|  |  605 / 0 failed / 14 ignored |
|  |  33 / 0 failed |
| Doctest |  0 / 1 ignored |
| fmt |  0 file diff |
| clippy -D warnings |  0 error |
| build warnings | 6v0.50 dead_code **** review  |

** = 99/100** 1  6  dead_code warning——v0.50 

## 10. v0.50 P0 for v0.51 release



| P0 |  |  |
|---|---|---|
| 1 | `src/interpreter/orchestrate.rs:17` (`execute_orchestrate_v2`) | SqliteSaver  Err "not yet implemented" |
| 2 | `src/interpreter/orchestrate_v2.rs:275-279` | Interrupt before/after  |
| 3 | `src/interpreter/orchestrate_v2.rs:316-322` | Send  `AgentOutput::SendTask(Vec::new())`  |
| 4 | `src/interpreter/orchestrate_v2.rs:498-502` | `ReducerKind::Merge(NodeId)`  fallback  Last |
| 5 | `src/interpreter/mod.rs:618-642` | `Interpreter::rewind`  cporchestrate_v2 trait  delete API |
| 6 | `src/typeck/check.rs:739-744` | typeck  CommandGoto / SendTargets TODO |
| 7 | `src/lsp/providers/references_v2` |  |
| 8 | `src/lsp/providers/formatting.rs:78-138` | AST-aware formatter token-level  |
| 9 | `src/lsp/providers/semantic.rs:32-114` |  col  0 bug token col=0 |

| P2 |  |  |
|---|---|---|
| 10 |  |  1/0-based document_symbol_v2  -1 / semantic_tokens col  0 / hover_v2 / definition_v2 / references_v2 / rename_v2 / folding_range_v2  `*l as f64 - 1.0` |
| 11 | `src/main.rs:33, 38, 341`  | 6 v0.51  |
| 12 | `src/document/mod.rs:223`  | 6 v0.51  |
| 13 | `src/document/backend/image.rs:158`  |  `mora::VERSION`  |

## 11. 

|  |  |
|---|---|
|  JSON  | 3  JSON Value + 4  JSON  |
| " async runtime" | `mora` `mora-lsp` / `mora-mcp` / `mora-http`  tokio`exec.parallel`  `std::thread`  tokiov0.43  |
|  | reading order 5  / Audit SHA-256  / CCR hash / mock handler / DAG  / FNV-1a prompt hash / Capability token  |
| Interpreter.Clone  5  v0.34  | `bus / sandbox / scheduler / ccr / mock`  `Arc` Clone v0.35 P0-A1  |
| AST  | `parse_code(source) → (Vec<NodeId>, AstArena)`  main.rs / run_record / run_replay / run_snapshot / run_check / LSP 6  |
| Type  | `typeck::check_program(&node_ids, &arena) → Vec<TypeError>`  |
|  |  `Result<Value, String>``String` —— |
|  | `build.rs`  MORAGIT_VERSION env env!  |
| **** | moracode → tokens → AST → typed → env-mutated → Value/Effect |

## 12. v0.50 

|  | v0.41 | v0.49 | v0.50 |
|---|---|---|---|
| Cargo version | 0.0.41 () | 0.0.49 () | **0.0.53** |
| interpreter/mod.rs  | 0.5K | 1K | **3.4K** v0.50 orchestrate  |
| typeck/mod.rs + check.rs  | 1K | 1.5K | **3.4K** pregel_check 9  + 21  type check |
|  | ~50 | ~200 | **605** |
|  | 8 | 14 | **18** |
| Pregel BSP  |  |  |  |
|  |  |  | Memory + Sqlite trait |
| 21  v0.50  |  |  |  |
| Command / Send  |  |  | AST runtime  Dict-sentinel  |
| Checkpoint  |  |  |  MemorySaver  / SqliteSaver  / Sqlite  |

## 13. v0.51+

|  |  |  |
|---|---|---|
|  CheckpointSaver trait | v0.51 release |  trait  `Interpreter.checkpoint_saver`  |
| AST-Value  | v0.51 release |  Value  `Command { goto, update, resume }`  `SendTask { target, input }`  Dict-sentinel  |
|  | v0.52+GPU /  |  token  UI tokio async + spawn_blocking |
|  VM | v0.55+ |  AST  NodeId  +  VM  10× |
| GPU  | v0.60+ | Mora  GPUvalue  |

## 14. 

" × "" Mora"

1. **`src/lib.rs`** — 
2. **`src/lexer.rs:1-100`** — TokenType  Mora 
3. **`src/parser_v2/mod.rs:1-100`** — ParserV2 
4. **`src/interpreter/mod.rs:1-200`** — Interpreter struct + parse_code + interpret
5. **`src/value.rs:40-340`** — Value 24 
6. **`src/flow.rs:99-173`** — eval_binary strict 
7. **`src/interpreter/dispatch.rs:1-110`** — call_function  switch 24  builtin name 
8. **`src/typeck/mod.rs:38-352`** — Type 38 
9. **`src/interpreter/orchestrate_v2.rs:1-200`** — Pregel BSP 
10. **`src/checkpoint/mod.rs:1-200`** — v0.50 
11. **`src/document/mod.rs:1-145`** — 6 backend 
12. **`src/sandbox/mod.rs:36-143`** — SandboxPolicy 
13. **`src/skill/mod.rs:1-100`** — MoraSkillSpec
14. **`src/lsp/server.rs:50-200`** — LSP Server 
15. **`src/document/reading_order/mod.rs:32-100`** — XY-Cut++  + BBox

## 15. 

```bash
#  (38,400 , ~40s clean)
cargo build --all-targets

#  (605 passed, ~7s)
cargo test --all

#  (0 diff)
cargo fmt --check

#  lint (0 error, 6 dead_code warn)
cargo clippy --all-targets --all-features -- -D warnings

#  moracode
./target/debug/mora examples/integration_v0_34.mora
./target/debug/mora --repl

# LSP
./target/debug/mora-lsp

#  ()
./target/debug/mora --version    # Mora v0.0.53
./target/debug/mora-lsp --version  # mora-lsp v0.0.53
```

## 16. v0.50 baseline

|  |  |  |
|---|---|---|
| 1 | 7  + build.rs + Cargo.toml | 0→100%  |
| 2 | E0422  + 24  clippy lint + 13  fmt | 24 error → 0 / 13 file → 0 |
| 3 | 6  failed v0.50  + pregel_check  | 6 failed → 0 |
| **** | 21 + build.rs  |  80→99 |

---

**Mora v0.50 = 99/100 baseline**v0.51 release  P0 9 
