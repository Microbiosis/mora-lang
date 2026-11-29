# OpenInfer 

> https://github.com/openinfer-project/openinfer  
> 2026-07-03  
> clone  checkout

---

## 1. 

OpenInfer  LLM  Rust + CUDA **“-”** OpenAI-compatible KV 

|  |  |  |
|------|------|----------|
| **EngineHandle / TokenEvent ** | token LoRA  | `openinfer-engine/src/engine.rs` |
| ** Feature ** |  Cargo features  | `openinfer-server/Cargo.toml`, `openinfer-server/src/server_engine.rs` |
| **Paged KV Cache + ** | block KV sequence-hash LRU  | `openinfer-kv-cache/src/` `kvbm-logical` |
| **KV pegaflow** |  GPU  host pinned  GPU | `openinfer-kv-offload/src/engine.rs` |
| **CUDA Graph /** |  decode  kernel launch overhead | `openinfer-core/src/cuda_graph.rs` |
| **OpenAI ** |  vLLM  `vllm_server` + `vllm_engine_core_client`  EngineHandle | `openinfer-vllm-frontend/src/` |

---

## 2. 

|  |  |  |
|------|------|----------|
| `openinfer-engine/src/engine.rs` | `EngineHandle``GenerateRequest``TokenEvent``TokenSink``KvCapacity` | 17–565 |
| `openinfer-server/src/server_engine.rs` |  feature-gated  | 9–137 |
| `openinfer-server/src/main.rs` |  vLLM  | 20–233 |
| `openinfer-vllm-frontend/src/lib.rs` |  `vllm_server`  HTTP  | 47–261 |
| `openinfer-vllm-frontend/src/bridge.rs` |  EngineHandle ↔ vLLM Core  | 37–158 |
| `openinfer-kv-cache/src/manager.rs` | `KvCacheManager` GPU `KvBuffer`  `BlockPool`  | 12–70 |
| `openinfer-kv-cache/src/pool.rs` | `BlockPool`LRUpadding CPU  probe | 21–604 |
| `openinfer-kv-cache/src/view.rs` | `KvView` / `KvViewDesc` | 12–101 |
| `openinfer-kv-offload/src/engine.rs` | `OffloadEngine`GPU↔host  pegaflow  | 1–300+ |
| `openinfer-core/src/cuda_graph.rs` | `CudaGraphState`/ decode  | 35–169 |
| `openinfer-qwen3/src/scheduler.rs` | admissionchunked prefilldecodeunifiedoverlap | 40–900+ |
| `openinfer-qwen3/src/executor.rs` | `ModelExecutor` trait  `Qwen3Executor`  | 729–850 |

---

## 3.  / 

### 3.1 EngineHandle / GenerateRequest / TokenEvent 

```rust
// openinfer-engine/src/engine.rs:68-170
pub struct GenerateRequest {
    pub request_id: Option<String>,
    pub queued_at_unix_s: Option<f64>,
    pub prompt_tokens: Vec<u32>,
    pub params: SamplingParams,
    pub max_tokens: usize,
    pub lora_adapter: Option<String>,
    pub token_tx: TokenSink,   //  per-request 
    pub logprobs: usize,
    pub echo: bool,
}

pub enum TokenEvent {
    Scheduled { queued_at_unix_s, scheduled_at_unix_s, prompt_tokens, cached_tokens },
    Token { id: u32, logprob: Option<TokenLogprob> },
    PromptTokens { ids, logprobs },
    Finished { finish_reason, prompt_tokens, completion_tokens },
    Error { message, ... },
    Rejected { message, ... },
}
```

- `TokenSink``engine.rs:201` `Arc<str>`  `mpsc::UnboundedSender` `AtomicBool` “N  = N ” demux  consumer

```rust
// engine.rs:201-247
#[derive(Clone)]
pub struct TokenSink {
    tag: RequestTag,          // Arc<str>
    tx: TokenStreamSender,    //  channel
    cancelled: Arc<AtomicBool>,
}
```

### 3.2 Feature 

`openinfer-server/Cargo.toml`  `qwen3` optional

```toml
[features]
default = ["qwen3"]
qwen3 = ["dep:openinfer-qwen3"]
qwen35-4b = ["dep:openinfer-qwen35-4b", "openinfer-qwen35-4b/qwen35-4b"]
deepseek-v4 = ["dep:openinfer-deepseek-v4", ...]
```

`server_engine.rs`  `detect_model_type()`  `config.json`  `model_type`  `#[cfg(feature = ...)]`  feature bail 

```rust
// openinfer-server/src/server_engine.rs:47-70
if json.get("model_type")... model_type == "deepseek_v2" {
    #[cfg(feature = "deepseek-v2-lite")]
    { ... return Ok(ModelType::DeepSeekV2Lite); }
    #[cfg(not(feature = "deepseek-v2-lite"))]
    { anyhow::bail!("DeepSeek-V2-Lite support is feature-gated..."); }
}
```

### 3.3 Paged KV Cache 

`KvLayout`  page-first 

```rust
// openinfer-kv-cache/src/layout.rs:5-15
pub struct KvLayout {
    pub page_size: usize,
    pub num_layers: usize,
    pub num_kv_heads: usize,
    pub head_dim: usize,
    pub kv_block_len: usize,  // page_size * num_kv_heads * head_dim
    pub layer_stride: usize,  // 2 * kv_block_len (K then V)
    pub page_stride: usize,   // num_layers * layer_stride
}
```

`KvBuffer`  `num_blocks * page_stride`  bf16 GPU  `BlockManager` `openinfer-kv-cache/src/buffer.rs:19-69`

### 3.4 Prefix Caching

`BlockPool`  `kvbm-logical`  `BlockManager`

1. **** `sequence_hash` `block_hash`
2. ****`RequestKv::match_and_add_prefix()` ** token ** token

```rust
// openinfer-kv-cache/src/pool.rs:319-329
pub fn match_and_add_prefix(&mut self, pool: &BlockPool) -> anyhow::Result<usize> {
    let blocks = self.seq.match_and_add_prefix(&pool.block_manager)?;
    self.emitted_blocks = self.seq.assigned_blocks();
    Ok(blocks * self.seq.block_size())
}
```

3. **LoRA **`new_request()`  `compute_salt_hash(None, lora_name)`  LoRA  adapter  KV `pool.rs:137-156`

4. **CPU **`probe_prefix()`  GPU  `PrefixProbe` `OffloadEngine`  pegaflow  host tier `pool.rs:169-185`

### 3.5 CUDA Graph 

`CudaGraphState` “”

```rust
// openinfer-core/src/cuda_graph.rs:71-149
pub fn run_or_capture_synchronized<F, S>(&mut self, ctx: &DeviceContext, ...) -> Result<()>
where F: FnOnce() -> Result<()>
{
    if !self.exec.is_null() {
        //  executable -> cuGraphLaunch 
        check(unsafe { sys::cuGraphLaunch(self.exec, stream) }, ...)?;
        return Ok(());
    }
    // cuStreamBeginCapture_v2 ->  kernels -> cuStreamEndCapture -> instantiate
    ...
}
```

CUDA Graph Qwen3  Green Context decode  SM `openinfer-qwen3/src/executor.rs:432-449`

### 3.6 OpenAI 

- `openinfer-vllm-frontend/src/lib.rs`  `vllm_server` vLLM  HTTP tokenizerchat template
-  `LocalEngineBridge`  ZeroMQ IPC  vLLM core  `EngineCoreRequest`  `GenerateRequest`  `EngineHandle` `TokenEvent`  `wire.rs`  vLLM  `EngineCoreOutputs`

```rust
// openinfer-vllm-frontend/src/bridge.rs:248-265
let tag: RequestTag = Arc::from(request_id.as_str());
let cancelled = Arc::new(AtomicBool::new(false));
let token_tx = TokenSink::new(tag.clone(), event_tx.clone(), Arc::clone(&cancelled));
self.handle.submit(GenerateRequest { prompt_tokens, params, max_tokens, ... })?;
streams.insert(tag, RequestStreamState::new(cancelled));
```

---

## 4. 

### 4.1 

1. HTTP  vLLM tokenize  `EngineCoreRequest`
2. `bridge.rs`  `start_request`  `TokenSink` `EngineHandle::submit()`
3. `openinfer-qwen3/src/scheduler.rs` `submit_rx`  `deferred` 
4. 
   - `publish_load()`  `LoadSnapshot``watch` 
   -  KV emit store/remove 
   -  admission KV 
   - `take_prefill_chunks()`  `max_prefill_tokens`  prefill chunk
   -  decode  `ExecutionPlan::Prefill / Decode / Unified / SpeculativeDecode`
5. `execute_plan()`  `ModelExecutor` Qwen3  `Qwen3Executor`
6. `resolve_step()`  `apply_effects()`  `TokenEvent` `TokenSink::send()` 
7. `bridge.rs`  demux loop  burst  `RequestTag`  `EngineCoreOutputs`  vLLM

### 4.2 decode-overlap

Qwen3  GPU `openinfer-qwen3/src/green_ctx.rs:18-35`
- `Off`
- `SharedSm` CUDA  SM
- `GreenCtx` Green Context  SM `decode_pct`  decode  SM 

`execute_step_on_lane`  `StepCommand::SplitConcurrent`  prefill  prefill decode  decode decode prefill  CUDA event  `poll_async_prefill()` `executor.rs:397-498`

### 4.3 KV KV Offload

1. `executor.begin_kv_prefetch()`  `pool.probe_prefix()`  GPU 
2.  `probe.seq_hashes`  CPU tier  key pegaflow  `query`
3.  `reserve_loaded_blocks()`  GPU  DMA `LoadHandle::poll()` 
4. DMA  `commit_loaded_blocks()`  `match_and_add_prefix()` 
5. executor  host tier`OffloadEngine::save` `KvBlockGuard`  D2H  GPU `openinfer-kv-offload/src/engine.rs:292-300`  ordering/reuse 

### 4.4 

 crate 
- `src/lib.rs` `launch(options)` 
- `src/scheduler.rs` `ExecutionPlan`
- `src/executor.rs` `ModelExecutor` trait`execute_prefill / execute_decode / execute_unified` 
- `src/config.rs` / `src/weights.rs`
- `src/runtime`  `src/model.rs` CUDA  `openinfer-kernels`

`openinfer-server` “ →  crate  `launch()` ” Qwen3  LoRA/CUDA Graph/TP  crate `openinfer-qwen3/src/lib.rs:189-272`

---

## 5.  Mora 

 OpenInfer “ +  + ” Mora 

### 5.1 `engine` /

****

```mora
let qwen3 = Engine.load("models/Qwen3-4B", options={
    cuda_graph: true,
    device: 0,
    tensor_parallel: 1,
});

//  token 
let stream = qwen3.submit({
    prompt: [15496, 11, 616, 329, 15496],
    max_tokens: 256,
    temperature: 0.7,
    top_p: 0.9,
});

for event in stream {
    match event {
        TokenEvent.Scheduled { cached_tokens, ... } =>
            print("prefix cached: {cached_tokens}"),
        TokenEvent.Token { id } =>
            print(tokenizer.decode(id)),
        TokenEvent.Finished { finish_reason } => break,
    }
}
```

****

-  OpenInfer  `EngineHandle` + `GenerateRequest` + `TokenEvent` 
-  + per-request tag Mora  `stream`  `AsyncIterator<TokenEvent>`
-  `drop`  `cancelled` 

### 5.2 `kv_cache` 

****

```mora
resource kv_cache qwen3_kv {
    block_size: 16,
    gpu_blocks: auto_from(memory_util=0.85),
    offload: {
        host_pool: 8 GiB,
        policy: "async_save_on_seal",
    },
    prefix: {
        //  token  +  LoRA  salt
        salt: [lora_adapter_name],
        //  token 
        reserve_last_token: true,
    },
}

// 
qwen3.attach(kv_cache=qwen3_kv);
```

****

-  OpenInfer  `KvCacheManager``KvBuffer` + `BlockPool`+ `OffloadEngine` 
-  `block_size``gpu_blocks``host_pool``prefix salt`  `Cargo.toml`CLI 
- Mora /page-first layoutLRU CPU  probe 

### 5.3 `cuda_graph` 

****

```mora
@cuda_graph(capture_once=true, replay=true, allowed_streams=[decode_stream])
fn decode_step(lane: Qwen3Lane, requests: [DecodeItem]) -> [Token] {
    lane.execute_decode(requests);
}
```



```mora
let decode_graph = CudaGraph.compile({
    stream: decode_stream,
    body: || lane.execute_decode(requests),
});

//  replay 
decode_graph.run();
```

****

-  `openinfer-core/src/cuda_graph.rs`  `CudaGraphState::run_or_capture()` kernel  `cuGraphLaunch` 
-  Mora “/” effect/policybody  CPU-GPU 
-  Green Context / Mora  `CudaGraphState` OpenInfer “graph ”

---

## 6. 

OpenInfer 

> ** CUDA  crate`openinfer-engine` +  feature-gated  crate +  KV// +  vLLM  HTTP **

 Mora 

1. **/** `GenerateRequest` `TokenEvent`  per-request   
2. ** + **KV CUDA Graph   
3. **** Cargo features 

 Mora  `engine` `kv_cache`  `cuda_graph`  LLM 
