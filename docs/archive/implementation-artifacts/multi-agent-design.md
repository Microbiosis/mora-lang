# Mora  Agent 

> ****: v0.25 
> ****: 2026-06-30
> ****: 
> ****: Agent-Learning-Hub, CrewAI, Google ADK, LangGraph, Ballerina

---

## 1. 

### 1.1 

Mora  Agent 

- `ai.create("name", config).run(task)` —  Agent 
- `parallel` + `worker` — 
- `ai.critic()` — 
- `compose(f, g, h)` — 

** Agent ** Agent  Agent  Agent 

```
 Agent →  Agent →  Agent →  Agent
     ↑                                      |
     +  +
```

### 1.2 

|  |  |
|------|------|
| **** | / Agent  |
| **** | Agent  trait  |
| **** |  Agent  |
| **** |  `observe`/`span`/`record`  |
| **** | `max_rounds` `budget`  |
| **** |  |

### 1.3 

```

  Layer 2: orchestrate  ()            
  graph / edges / loop —            

  Layer 1: AgentRole trait ()           
  trait  —      

  Layer 0:                        
  ai.chat / with / agent.create / parallel   

```

**** Agent  = **** + ****

- ****"" `trait` 
- **** `orchestrate` 

---

## 2. Layer 1: AgentRole Trait

### 2.1 

 Mora  trait  Agent 

```mora
trait AgentRole
  task handle(input: string): string
end
```

**** `handle(input: string): string`  trait impl  orchestrate 

### 2.2  Agent 

```mora
-- trait + impl
trait AgentRole
  task handle(input: string): string
end

impl AgentRole for Researcher
  task handle(input: string): string
    with model("deep") do
      return ai.chat(p"\n{input}")
    end
  end
end

impl AgentRole for Writer
  task handle(input: string): string
    return ai.chat(p"\n{input}")
  end
end
```

### 2.3  trait 

AgentRole  trait ****

- `trait` 
- `impl ... for ...` 
- `dyn Trait` 
- `where` 

### 2.4  vs  Agent 

|  | `agent.create`  Agent | AgentRole trait |
|------|------------------------|-----------------|
|  |  Agent  |  |
|  |  tool_names |  AI  |
|  |  | trait impl  |
|  |  mock  agent |  handle() |
|  |  |  orchestrate  |

---

## 3. Layer 2: orchestrate 

`orchestrate`  Agent 

### 3.1 

|  |  |  |
|------|--------|----------|
| **Sequential** | `orchestrate sequential` | A → B → C |
| **Graph** | `orchestrate graph` |  |
| **Loop** | `orchestrate loop` |  |

### 3.2 Sequential 

——Agent 

```mora
orchestrate sequential input -> result
  agent researcher
    task(p": {input}")
  end
  agent writer
    task(p": {input}")
  end
  agent editor
    task(p": {input}")
  end
end
```

****

```
researcher("AI ")
  → "GPT-5 , Claude 4 , ..."
writer("GPT-5 , Claude 4 , ...")
  → "## AI \n\n, GPT-5 ..."
editor("## AI \n\n, GPT-5 ...")
  → "## AI \n\n, OpenAI  GPT-5..."
```

****

```mora
let result = input
  |> Researcher.handle()
  |> Writer.handle()
  |> Editor.handle()
```

### 3.3 Graph 

——Agent 

```mora
orchestrate graph input -> result
  agent researcher
    task(p": {input}")
  end
  agent writer
    task(p": {input}")
  end
  agent editor
    task(p": {input}")
  end

  edges
    @start -> researcher
    researcher -> writer
    writer -> editor

    --  writer 
    editor -> writer when result.contains("")

    -- 
    editor -> @exit when !result.contains("")
  end
end
```

****

```
① @start → researcher("AI ")
② researcher → writer("GPT-5 ...")
③ writer → editor("## AI ...")
④ editor 
   - ""→  writer 
   - → @exit 
```

**`@start`  `@exit` **

|  |  |
|------|------|
| `@start` |  Agent |
| `@exit` | `result`  |

 `@start`  agent
 agent  `@exit`  agent

### 3.4 Loop 

—— Agent

```mora
orchestrate loop input -> result, max_rounds: 5
  agent improver
    task(p"\n{input}")
  end
end
```

****

```
 1: improver(input) → result_v1
 2: improver(result_v1) → result_v2
 3: improver(result_v2) → result_v3
... max_rounds  break
```

** Loop**

```mora
orchestrate loop input -> result, max_rounds: 5
  agent improver
    task(p": {input}")
  end

  exit_when: !result.contains("")
end
```

### 3.5 Graph + Loop 

Graph 

```mora
orchestrate graph input -> result
  agent researcher
    task(p": {input}")
  end
  agent writer
    task(p": {input}")
  end
  agent reviewer
    task(p": {input}")
  end

  edges
    @start -> researcher
    researcher -> writer

    -- writer ↔ reviewer  3 
    writer -> reviewer
    reviewer -> writer when result.contains("") and rounds < 3
    reviewer -> @exit when !result.contains("")
  end
end
```

`rounds` writer → reviewer → writer

---

## 4. 

### 4.1 

```
orchestrate  agent  edges  loop  max_rounds  exit_when  rounds
```

`agent`  orchestrate  `Value::Builtin("agent")` 

### 4.2 EBNF

```ebnf
-- 
statement   = ... | orchestrate_stmt ;

-- orchestrate 
orchestrate_stmt = orchestrate_sequential | orchestrate_graph | orchestrate_loop ;

-- Sequential 
orchestrate_sequential = "orchestrate" "sequential" IDENTIFIER "->" IDENTIFIER
                        { agent_decl } "end" ;

-- Graph 
orchestrate_graph = "orchestrate" "graph" IDENTIFIER "->" IDENTIFIER
                    { agent_decl } "edges" { edge_decl } "end" ;

-- Loop 
orchestrate_loop = "orchestrate" "loop" IDENTIFIER "->" IDENTIFIER
                   [ "," "max_rounds" ":" NUMBER ]
                   { agent_decl }
                   [ "exit_when" ":" expr ]
                   "end" ;

-- Agent  orchestrate 
agent_decl = "agent" IDENTIFIER
             [ "with" bindings ]
             "task" "(" expr ")"
             [ "verify" "(" expr ")" ]
             "end" ;

-- 
edge_decl  = node_ref "->" node_ref [ "when" expr { "and" expr } ] ";" ;

-- 
node_ref   = "@start" | "@exit" | IDENTIFIER ;
```

### 4.3 agent 

```mora
agent <name>
  [with <bindings>]
  task(<prompt_expr>)
  [verify(<condition_expr>)]
end
```

|  |  |  |
|------|------|------|
| `name` |  | Agent  orchestrate  |
| `with` |  | AI model, temperature, budget  with  |
| `task` |  |  input string  |
| `verify` |  |  3  |

### 4.4 

 orchestrate 

|  |  |  |
|------|------|------|
| `input` | `string` |  `->`  |
| `result` | `string` |  `->`  |
| `rounds` | `number` |  loop  graph  |
| `step` | `number` |  0  |

---

## 5. 

### 5.1 

 orchestrate 

|  |  |  |
|--------|------|----------|
| Agent  |  agent  | `"Duplicate agent name: {name}"` |
|  | edges  agent  | `"Undefined agent: {name}"` |
| @start  | graph  @start  |  agent |
|  |  agent  @start  | `"Unreachable agent: {name}"` |
|  |  @exit  | `"No path to @exit"` |
|  |  `when`  `max_rounds` | `"Infinite loop risk: add condition or max_rounds"` |
| task  | task  string | `"Agent task must return string"` |

### 5.2 

```mora
-- input  result 
orchestrate graph input -> result
  -- input: string ()
  -- result: string ( agent  task  string)
end
```

### 5.3  typeck 

 `typeck.rs`  `check_orchestrate` 

```rust
fn check_orchestrate(&mut self, kind: &OrchestrateKind, symbols: &mut SymbolTable) {
    match kind {
        OrchestrateKind::Sequential { agents, .. } => {
            for agent in agents {
                let task_ty = self.check_expr(&agent.task, symbols);
                if task_ty != Type::String {
                    self.report_error("Agent task must return string");
                }
                if let Some(ref bindings) = agent.with_config {
                    for (_, expr) in bindings {
                        self.check_expr(expr, symbols);
                    }
                }
            }
        }
        OrchestrateKind::Graph { agents, edges, .. } => {
            let names: HashSet<String> = agents.iter().map(|a| a.name.clone()).collect();
            for edge in edges {
                if edge.from != "@start" && !names.contains(&edge.from) {
                    self.report_error(&format!("Undefined agent: {}", edge.from));
                }
                if edge.to != "@exit" && !names.contains(&edge.to) {
                    self.report_error(&format!("Undefined agent: {}", edge.to));
                }
            }
        }
        OrchestrateKind::Loop { agent, .. } => {
            let task_ty = self.check_expr(&agent.task, symbols);
            if task_ty != Type::String {
                self.report_error("Agent task must return string");
            }
        }
    }
}
```

---

## 6. 

### 6.1  Value 

```rust
// value.rs
/// orchestrate 
OrchestrateState {
    current_input: String,
    step: usize,
    rounds: usize,       // loop 
    history: Vec<(String, String)>,  // (agent_name, output) 
},
```

### 6.2 Sequential 

```rust
fn execute_orchestrate_sequential(
    &mut self,
    input_var: &str,
    result_var: &str,
    agents: &[OrchestrateAgent],
) -> Result<FlowSignal, String> {
    let input = self.environment.lock().expect("env")
        .get(input_var).map(|v| v.to_string())
        .unwrap_or_default();

    let mut current = input;
    for (step, agent) in agents.iter().enumerate() {
        //  with 
        let prev_config = self.current_ai_config.clone();
        if let Some(ref bindings) = agent.with_config {
            self.apply_with_bindings(bindings)?;
        }

        //  task  input
        self.environment.lock().expect("env")
            .define("__orch_input".to_string(), Value::String(current.clone()), false);
        let task_val = self.evaluate_with_input(&agent.task, &current)?;
        current = task_val.to_string();

        // verify
        if let Some(ref verify_expr) = agent.verify {
            for attempt in 0..3 {
                let ok = self.evaluate_condition(verify_expr, &current)?;
                if ok { break; }
                if attempt == 2 {
                    return Err(format!("Agent '{}' verify failed after 3 attempts", agent.name));
                }
                // 
                let retry_val = self.evaluate_with_input(&agent.task, &current)?;
                current = retry_val.to_string();
            }
        }

        // 
        self.current_ai_config = prev_config;

        // observe/span
        span!("orchestrate.agent", agent = agent.name, step = step);
    }

    //  result
    self.environment.lock().expect("env")
        .define(result_var.to_string(), Value::String(current), false);

    Ok(FlowSignal::None)
}
```

### 6.3 Graph 

```rust
fn execute_orchestrate_graph(
    &mut self,
    input_var: &str,
    result_var: &str,
    agents: &[OrchestrateAgent],
    edges: &[OrchestrateEdge],
) -> Result<FlowSignal, String> {
    let mut current = self.environment.lock().expect("env")
        .get(input_var).map(|v| v.to_string())
        .unwrap_or_default();
    let mut current_node = "@start".to_string();
    let mut step: usize = 0;
    let mut rounds_map: HashMap<(String, String), usize> = HashMap::new();

    loop {
        // 
        let next_edge = edges.iter().find(|e| {
            e.from == current_node && match &e.condition {
                Some(cond) => self.evaluate_condition(cond, &current).unwrap_or(false),
                None => true,
            }
        });

        match next_edge {
            None => break,  // 
            Some(edge) => {
                if edge.to == "@exit" {
                    break;
                }

                //  agent
                let agent = agents.iter().find(|a| a.name == edge.to)
                    .ok_or_else(|| format!("Undefined agent: {}", edge.to))?;

                // 
                let key = (edge.from.clone(), edge.to.clone());
                let round = rounds_map.entry(key).or_insert(0);
                *round += 1;

                //  agent
                let prev_config = self.current_ai_config.clone();
                if let Some(ref bindings) = agent.with_config {
                    self.apply_with_bindings(bindings)?;
                }

                let result = self.evaluate_with_input(&agent.task, &current)?;
                current = result.to_string();

                if let Some(ref verify_expr) = agent.verify {
                    for attempt in 0..3 {
                        let ok = self.evaluate_condition(verify_expr, &current)?;
                        if ok { break; }
                        if attempt == 2 {
                            return Err(format!("Agent '{}' verify failed", agent.name));
                        }
                        let retry = self.evaluate_with_input(&agent.task, &current)?;
                        current = retry.to_string();
                    }
                }

                self.current_ai_config = prev_config;
                current_node = edge.to.clone();
                step += 1;

                // observe
                span!("orchestrate.step", agent = agent.name, step = step);
            }
        }

        // 
        if step > 100 {
            return Err("Orchestrate exceeded 100 steps".to_string());
        }
    }

    self.environment.lock().expect("env")
        .define(result_var.to_string(), Value::String(current), false);

    Ok(FlowSignal::None)
}
```

### 6.4 Loop 

```rust
fn execute_orchestrate_loop(
    &mut self,
    input_var: &str,
    result_var: &str,
    agent: &OrchestrateAgent,
    max_rounds: usize,
    exit_condition: Option<&Expr>,
) -> Result<FlowSignal, String> {
    let mut current = self.environment.lock().expect("env")
        .get(input_var).map(|v| v.to_string())
        .unwrap_or_default();

    for round in 0..max_rounds {
        let prev_config = self.current_ai_config.clone();
        if let Some(ref bindings) = agent.with_config {
            self.apply_with_bindings(bindings)?;
        }

        let result = self.evaluate_with_input(&agent.task, &current)?;
        current = result.to_string();

        self.current_ai_config = prev_config;

        // exit_when 
        if let Some(cond) = exit_condition {
            let should_exit = self.evaluate_condition(cond, &current)?;
            if should_exit {
                break;
            }
        }

        span!("orchestrate.loop", agent = agent.name, round = round);
    }

    self.environment.lock().expect("env")
        .define(result_var.to_string(), Value::String(current), false);

    Ok(FlowSignal::None)
}
```

---

## 7. 

### 7.1  observe/span 

 agent  span

```
orchestrate.graph
   agent.researcher (step=0, latency=1.2s, tokens=500)
   agent.writer (step=1, latency=2.1s, tokens=800)
   agent.editor (step=2, latency=0.8s, tokens=300)
   agent.writer (step=3, latency=1.5s, tokens=600)  -- 
   agent.editor (step=4, latency=0.5s, tokens=200)  -- 
```

### 7.2  record/replay 

orchestrate  AI  record  `mora replay` 

### 7.3  with 

agent  `with` 

```mora
with model("fast") do
  orchestrate graph input -> result
    agent researcher
      with model("deep")    --  deep agent 
      task(p": {input}")
    end
    agent writer
      task(p": {input}")  --  fast
    end
  end
end
```

### 7.4  transaction 

orchestrate  transaction 

```mora
transaction
  orchestrate sequential input -> result
    agent step1 task(p" 1: {input}") end
    agent step2 task(p" 2: {input}") end
  end
compensation
  print("")
end
```

### 7.5  parallel 

orchestrate ****/parallel ****

```mora
orchestrate sequential input -> result
  agent gather
    --  agent  parallel  AI
    task(
      parallel
        let a = ai.chat(p": {input}")
        let b = ai.chat(p": {input}")
      end
      return p": {a}\n: {b}"
    )
  end
  agent writer
    task(p": {input}")
  end
end
```

---

## 8. 

### 8.1 

```mora
-- 
trait AgentRole
  task handle(input: string): string
end

impl AgentRole for Researcher
  task handle(input: string): string
    with model("deep") do
      return ai.chat(p" 3-5 \n{input}")
    end
  end
end

impl AgentRole for Writer
  task handle(input: string): string
    return ai.chat(p"\n{input}")
  end
end

impl AgentRole for Editor
  task handle(input: string): string
    return ai.chat(p"'[APPROVED]''[NEEDS_WORK]'\n{input}")
  end
end

-- 
let topic = "2026  AI Agent "

orchestrate graph topic -> final_report
  agent researcher
    with model("deep"), temperature(0.3)
    task(Researcher.handle(input))
    verify(result.len() > 100)
  end

  agent writer
    with model("fast")
    task(Writer.handle(input))
  end

  agent editor
    with model("deep")
    task(Editor.handle(input))
  end

  edges
    @start -> researcher
    researcher -> writer
    writer -> editor

    --  writer  2 
    editor -> writer when result.contains("[NEEDS_WORK]") and rounds < 2
    editor -> @exit when result.contains("[APPROVED]")
    editor -> @exit when rounds >= 2  -- 
  end
end

print(final_report)
```

### 8.2 

```mora
orchestrate sequential input -> output
  agent translate
    task(ai.chat(p"\n{input}"))
  end
  agent polish
    task(ai.chat(p"\n{input}"))
  end
end
```

### 8.3 

```mora
orchestrate loop code -> reviewed, max_rounds: 3
  agent reviewer
    with model("deep")
    task(ai.chat(p"'LGTM'\n{code}"))
  end

  exit_when: result.contains("LGTM")
end
```

### 8.4 

```mora
orchestrate graph topic -> decision
  agent proponent
    task(ai.chat(p" 3 \n{topic}"))
  end
  agent opponent
    task(ai.chat(p" 3 \n{input}"))
  end
  agent judge
    with model("deep")
    task(ai.chat(p"\n{input}"))
  end

  edges
    @start -> proponent
    proponent -> opponent
    opponent -> proponent when rounds < 2  --  2 
    opponent -> judge when rounds >= 2
    judge -> @exit
  end
end
```

### 8.5  HTTP 

```mora
import "orchestration.mora"  --  trait + impl

route POST /api/research
  task handle_research(req)
    let body = json.parse(req.body)
    let topic = body.get("topic")

    orchestrate sequential topic -> report
      agent search
        task(Researcher.handle(input))
      end
      agent write
        task(Writer.handle(input))
      end
    end

    return {status: 200, body: json.stringify({report: report})}
  end
end
```

---

## 9. 

### Phase 1: 
- [x] 
- [x] EBNF 
- [x] 
- [x] 

### Phase 2: AST + Parser 3-4 
- [ ] `OrchestrateKind` enum 
- [ ] `OrchestrateAgent` / `OrchestrateEdge` 
- [ ] Lexer  `orchestrate``edges``loop``max_rounds``exit_when``rounds` Token
- [ ] Parser  `orchestrate_statement()` 
- [ ]  sequential / graph / loop 
- [ ]  agent  edges 
- [ ] AST v2 → v1 
- [ ] Parser 

### Phase 3: Type Checker 1-2 
- [ ] `check_orchestrate()` 
- [ ] Agent 
- [ ] 
- [ ] 
- [ ] task 

### Phase 4: Interpreter — Sequential 2 
- [ ] `execute_orchestrate_sequential()` 
- [ ] Agent  `with` 
- [ ] `evaluate_with_input()` 
- [ ] `verify` 
- [ ] observe/span 
- [ ] 

### Phase 5: Interpreter — Graph 2-3 
- [ ] `execute_orchestrate_graph()` 
- [ ] 
- [ ] `rounds` 
- [ ] `@start` / `@exit` 
- [ ] max steps
- [ ] 

### Phase 6: Interpreter — Loop 1-2 
- [ ] `execute_orchestrate_loop()` 
- [ ] `max_rounds` 
- [ ] `exit_when` 
- [ ] 

### Phase 7:  +  1-2 
- [ ] record/replay 
- [ ] LSP hovercompletion
- [ ]  `examples/orchestrate_demo.mora`
- [ ]  `docs/mora-spec.md`
- [ ] CHANGELOG 

---

## 10. 

### D1:  `orchestrate`  `parallel`

`parallel` ****`orchestrate` ****

### D2:  agent  `task(expr)`  `task name(input) ... end`

orchestrate  agent ****`task(expr)`  trait impl  `handle()` 

### D3:  `result`  string  any

Agent **** string  LLM  agent  `json.parse()` / `json.stringify()` 

### D4: `rounds` 

`rounds`  edges  `when` ****from → to rounds 

### D5: 


1. **** `when`  `max_rounds`
2. **** 100 
3. ****`rounds` 

### D6:  `agent.create` 

orchestrate ****`agent.create`  Agentorchestrate ** AI ** orchestrate  agent  `agent.create` 

---

## 11.  Agent 

| Agent  | Mora  |
|---|---|
| CrewAI Sequential Process | `orchestrate sequential` |
| CrewAI Hierarchical Process | `orchestrate graph`  supervisor  |
| LangGraph StateGraph | `orchestrate graph` + edges |
| LangGraph MessageGraph | orchestrate  string  |
| Google ADK SequentialAgent | `orchestrate sequential` |
| Google ADK LoopAgent | `orchestrate loop` |
| Agent-Learning-Hub Stage 4 |  |
| MCP (Tool ) |  `serve as mcp` |
| A2A (Agent ) | orchestrate  string  A2A |
