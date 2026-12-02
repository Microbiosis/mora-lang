# Mora v0.50  — 

> ****:  5  P0 : Channel+Reducer, Checkpoint, Command, Dynamic Dispatch, Pregel BSP 
> ****: RESEARCH_PRIMITIVES_6NEW_PROJECTS.md §3 P0-1~P0-4
> ****: v0.49 ( +  + )

---

## 0. 

- ****OrchestrateKind::Sequential/Graph/Loop  Pregel variant
- **** orchestrate 
- ** panic** Result 
- **** 3 unit + integration + stress

---

## 1. AST  (ast_v2.rs)

### 1.1  Token  (lexer.rs)

```rust
// v0.50: 
State,       // 'state' keyword (orchestrate )
Node,        // 'node' keyword (orchestrate ) —  NodeId
Channel,     // 'channel' (orchestrate )
Checkpoint,  // 'checkpoint' (orchestrate decorator)
Rewind,      // 'rewind' (builtin)
Resume,      // 'resume' (builtin)
Thread,      // 'thread' (checkpoint thread_id)
Send,        //  (Worker send) `send` 
Dynamic,     // 'dynamic' (edge )
Map,         // 'map' (dynamic )
Reduce,      // 'reduce' (dynamic )
FanIn,       // 'fan_in' (JoinNode)
FanOut,      // 'fan_out' (parallel worker)
Interrupt,   //  (v0.34) `interrupt before/after` 
Before,      // 'before' (interrupt )
After,       // 'after' (interrupt )
Command,     // 'command' ()
Goto,        // 'goto' (command )
Update,      // 'update' (command )
Append,      // '@append'  ( At + Identifier )
Add,         // '@add' 
Last,        // '@last'  ()
Merge,       // '@merge' 
```

****:  `lexer.rs` TokenType enum  variant`@append`  `At` + `Identifier("append")`  token  token 

### 1.2  OrchestrateKind

```rust
pub enum OrchestrateKind {
    Sequential { agents: Vec<OrchestrateAgent> },
    Graph { agents: Vec<OrchestrateAgent>, edges: Vec<OrchestrateEdge> },
    Loop { agent: OrchestrateAgent, max_rounds: usize, exit_when: Option<NodeId> },
    // v0.50 Pregel 
    Pregel {
        agents: Vec<OrchestrateAgent>,
        edges: Vec<OrchestrateEdge>,
        state_schema: Vec<StateChannel>,
        checkpoint: Option<CheckpointConfig>,
        interrupt_points: Vec<InterruptPoint>,
    },
}
```

### 1.3 

```rust
/// Schema 
pub struct StateChannel {
    pub name: String,
    pub type_hint: Option<String>,
    pub reducer: ReducerKind,
}

/// Reducer 
pub enum ReducerKind {
    Last,       // 
    Append,     // 
    Add,        // 
    Merge(NodeId), // 
}

/// 
pub struct CheckpointConfig {
    pub saver: String,      // "memory" | "sqlite"
    pub thread_id: Option<NodeId>, // 
}

/// 
pub struct InterruptPoint {
    pub node_name: String,
    pub when: InterruptWhen,
}

pub enum InterruptWhen {
    Before,
    After,
}

/// 
pub struct OrchestrateEdge {
    pub from: String,
    pub to: String,
    pub condition: Option<NodeId>,
    pub dynamic: Option<DynamicKind>,  // v0.50 
}

pub enum DynamicKind {
    Map,       //  N 
    Reduce,    //  N 
    FanOut,    //  worker
    FanIn,     // 
}

/// Command 
pub struct CommandExpr {
    pub goto: Option<String>,      // 
    pub update: Vec<(String, NodeId)>, // 
    pub resume: Option<NodeId>,     // HITL
}
```

### 1.4 

```rust
pub enum ExprKind {
    // ... existing ...
    // v0.50: Command 
    Command { goto: Option<String>, update: Vec<(String, NodeId)>, resume: Option<NodeId> },
    // v0.50: Send 
    Send { target: String, input: NodeId },
}
```

---

## 2. Parser  (parser_v2/statements.rs)

### 2.1 

```mora
// Pregel  orchestrate 
orchestrate pregel input -> result
  state: {
    messages: [Message] @append,
    total_cost: number @add,
    last_decision: string @last,      -- 
    context: Context @merge(merge_context)
  }
  checkpoint: sqlite, thread: "user_123"  -- 
  
  agent classifier
    task(ai.chat(p"Classify: {input}"))
  end
  agent handler_urgent
    task(ai.chat(p"Urgent: {input}"))
  end
  agent handler_normal
    task(ai.chat(p"Normal: {input}"))
  end
  
  edges
    @start -> classifier
    classifier -> handler_urgent when result == "urgent"
    classifier -> handler_normal when result == "normal"
  end
  
  interrupt before handler_urgent    -- HITL 
end

// Command 
node classifier {
  let result = ai.chat p"Classify..."
  return command { goto: result.category, update: { priority: result.confidence } }
}

// Dynamic dispatch (Map-Reduce)
node split {
  let tasks = ai.chat p"Split: {goal}".tool("split")
  return tasks.map(t => send("process", { task: t }))
}
```

### 2.2 

- `orchestrate_statement`  `pregel` 
-  `parse_agent_decls`  `state:`  `checkpoint:` 
-  `parse_edge_decl`  `dynamic: map/reduce/fan_in/fan_out`
-  `parse_agent_decls`  `interrupt before/after <agent_name>`
-  `command_expression` 
-  `send_expression` 

---

## 3. Pregel BSP  (interpreter/orchestrate_v2.rs)

### 3.1 

 LangGraph  Pregel 
- **Bulk Synchronous Parallel**: 
- ****: 
- **Channel + Reducer**:  Reducer  Channel

### 3.2 

```rust
pub struct PregelEngine {
    // 
    agents: HashMap<String, OrchestrateAgent>,
    edges: Vec<OrchestrateEdge>,
    state_schema: HashMap<String, ReducerKind>,
    
    // 
    channels: HashMap<String, Value>,           // 
    channel_versions: HashMap<String, u64>,      // 
    versions_seen: HashMap<String, HashMap<String, u64>>, // 
    
    // 
    pending_sends: Vec<SendTask>,
    
    // 
    max_steps: usize,
    checkpoint_saver: Option<Arc<dyn CheckpointSaver>>,
}

struct SendTask {
    target_node: String,
    input: Value,
}
```

### 3.3 

```rust
impl PregelEngine {
    pub fn run(&mut self, interpreter: &mut Interpreter, arena: &AstArena) -> Result<Value, String> {
        let mut step = 0;
        let mut active_nodes: Vec<String> = vec!["@start".to_string()];
        
        while !active_nodes.is_empty() && step < MAX_GRAPH_STEPS {
            // 1. PLAN:  @start 
            let mut to_execute: Vec<String> = Vec::new();
            for node in &active_nodes {
                if node == "@start" { continue; }
                if let Some(agent) = self.agents.get(node) {
                    to_execute.push(node.clone());
                }
            }
            
            // 2. EXEC: 
            let mut writes: Vec<(String, String, Value)> = Vec::new(); // (node, channel, value)
            for node_name in &to_execute {
                // 
                let seen = self.versions_seen.entry(node_name.clone()).or_default();
                for (ch, ver) in &self.channel_versions {
                    seen.insert(ch.clone(), *ver);
                }
                
                let agent = self.agents.get(node_name).unwrap();
                let result = interpreter.run_orchestrate_agent(agent, arena)?;
                
                //  result:  Command  Value
                match parse_agent_output(&result) {
                    AgentOutput::Command(cmd) => {
                        //  Command 
                        for (ch, val) in cmd.update {
                            writes.push((node_name.clone(), ch, val));
                        }
                        // 
                        if let Some(goto) = cmd.goto {
                            active_nodes = vec![goto];
                        }
                    }
                    AgentOutput::Value(val) => {
                        //  result 
                        writes.push((node_name.clone(), "result".to_string(), val));
                    }
                }
            }
            
            // 3. UPDATE:  Channels
            for (node, channel, value) in writes {
                self.apply_write(channel, value)?;
            }
            
            // 4. 
            if let Some(ref saver) = self.checkpoint_saver {
                self.save_checkpoint(saver, step)?;
            }
            
            step += 1;
        }
        
        Ok(self.channels.get("result").cloned().unwrap_or(Value::Nil))
    }
    
    fn apply_write(&mut self, channel: String, value: Value) -> Result<(), String> {
        let reducer = self.state_schema.get(&channel).cloned().unwrap_or(ReducerKind::Last);
        let current = self.channels.get(&channel).cloned();
        
        let new_value = match reducer {
            ReducerKind::Last => value,
            ReducerKind::Append => {
                let mut list = match current {
                    Some(Value::List(l)) => l,
                    _ => vec![],
                };
                match value {
                    Value::List(v) => list.extend(v),
                    v => list.push(v),
                }
                Value::List(list)
            }
            ReducerKind::Add => {
                let cur_num = match current {
                    Some(Value::Number(n)) => n,
                    Some(Value::Int(n)) => n as f64,
                    _ => 0.0,
                };
                let new_num = match value {
                    Value::Number(n) => n,
                    Value::Int(n) => n as f64,
                    _ => return Err(format!("@add reducer expects number, got {:?}", value)),
                };
                Value::Number(cur_num + new_num)
            }
            ReducerKind::Merge(_) => {
                //  interpreter 
                // fallback to Last
                value
            }
        };
        
        self.channels.insert(channel.clone(), new_value);
        *self.channel_versions.entry(channel).or_insert(0) += 1;
        Ok(())
    }
}
```

---

## 4. Checkpoint  (checkpoint/mod.rs)

### 4.1 

- 
-  SQLite 
-  `thread_id` 
-  `rewind`  `resume`

### 4.2 

```rust
pub trait CheckpointSaver: Send + Sync {
    fn save(&self, thread_id: &str, checkpoint: &Checkpoint) -> Result<(), String>;
    fn load(&self, thread_id: &str, checkpoint_id: Option<&str>) -> Result<Option<Checkpoint>, String>;
    fn list(&self, thread_id: &str) -> Result<Vec<String>, String>;
}

pub struct Checkpoint {
    pub id: String,              // UUID
    pub v: u32,                 // schema 
    pub thread_id: String,
    pub step: usize,
    pub channel_values: HashMap<String, Value>,
    pub channel_versions: HashMap<String, u64>,
    pub versions_seen: HashMap<String, HashMap<String, u64>>,
    pub pending_sends: Vec<SendTask>,
    pub timestamp_ms: u128,
}

pub struct MemorySaver {
    checkpoints: Mutex<HashMap<String, Vec<Checkpoint>>>,
}

pub struct SqliteSaver {
    conn: Mutex<rusqlite::Connection>,
}
```

### 4.3 

- SQLite : `checkpoints(thread_id, id, v, step, data_json, timestamp_ms)`
- JSON  channel_values  `serde_json` 
- `rewind(thread_id, before_step)` 
- `resume(thread_id)`  PregelEngine 

---

## 5. Command  (interpreter/orchestrate.rs + orchestrate_v2.rs)

### 5.1 

-  `Command` 
-  `goto` 
-  `update`  UPDATE 
-  `resume`  HITL 

### 5.2 

-  `run_orchestrate_agent`  JSON  `__command__` 
-  Command  `goto`/`update`/`resume`
- PregelEngine  `goto` 
- `update`  UPDATE 

```rust
#[derive(Debug, Clone)]
struct ParsedCommand {
    goto: Option<String>,
    update: HashMap<String, Value>,
    resume: Option<Value>,
}

fn parse_command_output(output: &str) -> Result<Either<Value, ParsedCommand>, String> {
    //  JSON  Command
    if let Ok(json) = serde_json::from_str::<serde_json::Value>(output) {
        if json.get("__command__").is_some() {
            return Ok(Either::Right(ParsedCommand {
                goto: json.get("goto").and_then(|v| v.as_str()).map(|s| s.to_string()),
                update: json.get("update")
                    .and_then(|v| v.as_object())
                    .map(|obj| obj.iter().map(|(k, v)| (k.clone(), json_to_value(v))).collect())
                    .unwrap_or_default(),
                resume: json.get("resume").map(json_to_value),
            }));
        }
    }
    Ok(Either::Left(Value::String(output.to_string())))
}
```

---

## 6. Dynamic Dispatch (interpreter/orchestrate_v2.rs)

### 6.1 

- `send("node_name", { key: value })` 
- `edge ... { dynamic: map }` 
- `edge ... { dynamic: reduce }` 

### 6.2 

```rust
//  PregelEngine  UPDATE  pending_sends
fn process_pending_sends(&mut self) -> Vec<String> {
    let mut next_nodes = Vec::new();
    for send in self.pending_sends.drain(..) {
        //  send 
        //  send  active_nodes
        next_nodes.push(send.target_node);
    }
    next_nodes
}

//  run_orchestrate_agent  send 
// send  Value::Send { target, input }
//  execute UPDATE 
```

### 6.3 

```mora
edge split -> process { dynamic: map }
edge process -> join { dynamic: reduce }
```

 `parse_edge_decl`  `dynamic: <kind>` 

---

## 7. Typeck  (typeck/check.rs)

### 7.1 

- `check_orchestrate_pregel_stmt`:  Pregel  state_schema 
-  `state_schema`  hint 
-  `reducer`  `type_hint` `@append` `@add` 
-  `Command`  `goto` 
-  `Send` 

### 7.2 

```rust
fn check_orchestrate_pregel_stmt(
    &mut self,
    agents: &[OrchestrateAgent],
    edges: &[OrchestrateEdge],
    state_schema: &[StateChannel],
    checkpoint: &Option<CheckpointConfig>,
    arena: &AstArena,
    symbols: &mut SymbolTable,
) {
    //  agent
    for agent in agents { ... }
    
    //  state_schema 
    for ch in state_schema {
        if let Some(ref hint) = ch.type_hint {
            self.resolve_type(hint, arena); // 
        }
        match ch.reducer {
            ReducerKind::Append => {
                //  hint  list 
                if let Some(ref hint) = ch.type_hint {
                    if !hint.starts_with('[') && !hint.contains("List") {
                        self.errors.push(format!("State channel '{}' with @append requires list type, got '{}'", ch.name, hint));
                    }
                }
            }
            ReducerKind::Add => {
                if let Some(ref hint) = ch.type_hint {
                    if !hint.contains("number") && !hint.contains("Int") && !hint.contains("Float") {
                        self.errors.push(format!("State channel '{}' with @add requires number type, got '{}'", ch.name, hint));
                    }
                }
            }
            _ => {}
        }
    }
    
    //  edge 
    let agent_names: HashSet<&str> = agents.iter().map(|a| a.name.as_str()).collect();
    for edge in edges {
        if edge.from != "@start" && !agent_names.contains(edge.from.as_str()) {
            self.errors.push(format!("Edge references unknown node '{}'", edge.from));
        }
        if edge.to != "@exit" && !agent_names.contains(edge.to.as_str()) {
            self.errors.push(format!("Edge references unknown node '{}'", edge.to));
        }
    }
    
    //  Command goto 
    // 
}
```

---

## 8. 

### 8.1 

|  |  |  |
|------|------|------|
| `test_pregel_basic` | Pregel  |  |
| `test_pregel_parallel` |  @append  channel |  2  |
| `test_pregel_checkpoint` |  save + load |  |
| `test_pregel_command_goto` |  Command  |  |
| `test_pregel_command_update` |  Command  |  |
| `test_pregel_dynamic_map` |  map  | N  |
| `test_pregel_dynamic_reduce` |  reduce  |  |
| `test_pregel_interrupt_resume` | interrupt before + resume |  |
| `test_pregel_rewind` |  |  |
| `test_pregel_stress_100_steps` | 100  |  panic |

### 8.2 

- `tests/orchestrate_v50_integration.rs` — 
- `src/interpreter/orchestrate_v2.rs`  `#[cfg(test)]`  — 
- `src/checkpoint/mod.rs`  `#[cfg(test)]`  — 

---

## 9. 

### 

|  |  |
|------|------|
| `src/interpreter/orchestrate_v2.rs` | Pregel BSP  |
| `src/checkpoint/mod.rs` | Checkpoint  |
| `src/checkpoint/memory.rs` | MemorySaver  |
| `src/checkpoint/sqlite.rs` | SqliteSaver  |
| `tests/orchestrate_v50_integration.rs` |  |

### 

|  |  |
|------|----------|
| `src/ast_v2.rs` |  OrchestrateKind::Pregel, StateChannel, ReducerKind, CheckpointConfig, InterruptPoint, DynamicKind, Command  |
| `src/lexer.rs` |  TokenType: State, Node, Channel, Checkpoint, Rewind, Resume, Thread, Dynamic, Map, Reduce, FanIn, FanOut, Command, Goto, Update, Append, Add, Last, Merge, Before, After |
| `src/parser_v2/statements.rs` |  orchestrate_statement  Pregel parse_edge_decl  dynamic interrupt command/send  |
| `src/parser_v2/expressions.rs` |  Command  Send  |
| `src/interpreter/mod.rs` |  `mod orchestrate_v2;`  `checkpoint_saver`  `rewind`/`resume`  |
| `src/interpreter/orchestrate.rs` |  `run_orchestrate_v2`  |
| `src/interpreter/execute.rs` |  StmtKind::Orchestrate  Pregel variant |
| `src/interpreter/evaluate.rs` |  ExprKind::Command  ExprKind::Send  |
| `src/typeck/check.rs` |  `check_orchestrate_pregel_stmt`  |
| `src/lib.rs` |  checkpoint  |
| `src/value.rs` |  Value::Command  Value::Send  |
| `Cargo.toml` |  `rusqlite`  |

---

## 10. 

- `rusqlite` (optional, feature = "checkpoint-sqlite"): SQLite 
- `serde_json` (): 
- `uuid` ():  ID 

---

**
