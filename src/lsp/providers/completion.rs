//! LSP completion provider —— 关键字 / 内建 / 模块 / 用户符号的合并补全。
//!
//! 数据来源（按插入顺序，后者不覆盖前者）：
//! - 文档内的 let / fn 定义（HIR 提取，类型来自分析快照）—— kind 6（Variable）；
//! - runtime::builtins::RUNTIME_BUILTIN_NAMES —— 10（Property）；
//! - value::MODULE_OBJECTS —— 9（Module）；
//! - STAGE3B_TYPES_AND_CTORS（Stage 3B 数值类型与 Tensor 构造子）—— 7（Class）；
//! - CANONICAL_KEYWORDS —— 14（Keyword）。
//!
//! 所有条目按名称去重，先到先得；请求期只读 CachedDocumentTree。

use std::collections::{BTreeSet, HashMap};

use super::hir_tree;
use super::position::{format_type, make_completion};
use crate::flow::json::JsonValue as Value;
use crate::lsp::server::DocumentState;

const CANONICAL_KEYWORDS: &[&str] = &[
    "let",
    "task",
    "if",
    "then",
    "else",
    "end",
    "for",
    "in",
    "return",
    "fn",
    "true",
    "false",
    "nil",
    "match",
    "with",
    "import",
    "export",
    "parallel",
    "break",
    "continue",
    "do",
    "while",
    "loop",
    "as",
    "macro",
    "quote",
    "dyn",
    "self",
    "type",
    "enum",
    "struct",
    "trait",
    "impl",
    "no_grad",
    "effect",
    "perform",
    "handle",
    "spawn",
    "select",
    "case",
    "default",
    "timeout",
    "when",
    "assign",
    "unpack",
    "transaction",
    "worker",
    "aggregate",
    "commit",
    "rollback",
];

const STAGE3B_TYPES_AND_CTORS: &[(&str, &str)] = &[
    ("f64", "64-bit IEEE 754 float (alias float)"),
    ("f32", "32-bit IEEE 754 float"),
    ("f16", "16-bit IEEE 754 half float"),
    ("bf16", "16-bit Brain Float"),
    ("fp8", "8-bit OCP FP8 E4M3FN"),
    ("fp8_e4m3", "8-bit OCP FP8 E4M3FN"),
    ("fp8_e5m2", "8-bit OCP FP8 E5M2"),
    ("i64", "64-bit signed integer (alias int)"),
    ("i32", "32-bit signed integer"),
    ("i16", "16-bit signed integer"),
    ("i8", "8-bit signed integer"),
    ("i4", "4-bit signed quantized integer (-8..=7)"),
    ("u64", "64-bit unsigned integer"),
    ("u32", "32-bit unsigned integer"),
    ("u16", "16-bit unsigned integer"),
    ("u8", "8-bit unsigned integer"),
    (
        "Tensor",
        "Tensor<DType, Shape, Device> first-class strided tensor",
    ),
    (
        "DynTensor",
        "Existentially packed tensor (unpack ... as x: Tensor<D, S, Dev> in ... end)",
    ),
    (
        "DynTensor::pack",
        "DynTensor::pack(tensor) -> DynTensor zero-copy existential pack",
    ),
    (
        "tcp_listener",
        "Non-blocking async TCP listener type (tcp_listen)",
    ),
    (
        "tcp_stream",
        "Non-blocking async TCP stream type (tcp_connect / accept)",
    ),
    (
        "tls_listener",
        "Native async TLS 1.2/1.3 listener type (tls_listen)",
    ),
    (
        "tls_stream",
        "Native async TLS 1.2/1.3 stream type (tls_connect / accept)",
    ),
    (
        "compute_dag",
        "Fused multi-output TensorComputeDag compute graph type (trace_dag / trace_value_and_grad_dag)",
    ),
    (
        "kv_allocator",
        "Paged KV-cache dynamic resource allocator type (kv_allocator)",
    ),
    (
        "memory_pool",
        "64-byte aligned size-classed tensor memory pool type (memory_pool)",
    ),
    (
        "process_group",
        "Distributed tensor collective group type (process_group / tcp_process_group)",
    ),
    (
        "trace_profiler",
        "Nanosecond compute & service trace profiler handle type (profiler / std/trace)",
    ),
    (
        "Tensor::zeros",
        "Tensor::zeros(shape, dtype?, device?, requires_grad?)",
    ),
    (
        "Tensor::zeros_like",
        "Tensor::zeros_like(like, requires_grad?) -> zeros tensor matching shape/dtype/device",
    ),
    (
        "Tensor::ones",
        "Tensor::ones(shape, dtype?, device?, requires_grad?)",
    ),
    (
        "Tensor::ones_like",
        "Tensor::ones_like(like, requires_grad?) -> ones tensor matching shape/dtype/device",
    ),
    (
        "Tensor::full",
        "Tensor::full(shape, value, dtype?, device?, requires_grad?)",
    ),
    (
        "Tensor::full_like",
        "Tensor::full_like(like, value, requires_grad?) -> filled tensor matching shape/dtype/device",
    ),
    (
        "Tensor::eye",
        "Tensor::eye(n, m?, dtype?, device?, requires_grad?)",
    ),
    (
        "Tensor::arange",
        "Tensor::arange(start, end?, step?, dtype?, device?, requires_grad?)",
    ),
    (
        "Tensor::randn",
        "Tensor::randn(shape, dtype?, device?, requires_grad?)",
    ),
    (
        "Tensor::rand",
        "Tensor::rand(shape, dtype?, device?, requires_grad?)",
    ),
    (
        "Tensor::from_list",
        "Tensor::from_list(data, dtype?, device?, requires_grad?)",
    ),
    (
        "Tensor::from_bytes",
        "Tensor::from_bytes(data: bytes, shape, dtype, device?, requires_grad?) -> Tensor from raw little-endian bytes",
    ),
    (
        "Tensor::from_utf8",
        "Tensor::from_utf8(text) -> Tensor<u8, [N], cpu> UTF-8 byte buffer",
    ),
    (
        "Tensor::cat",
        "Tensor::cat(tensors, axis?) -> concatenate tensors along axis",
    ),
    (
        "Tensor::embedding",
        "Tensor::embedding(weight, indices) -> differentiable embedding lookup ([...idx_shape, embed_dim])",
    ),
    (
        "Tensor::rope",
        "Tensor::rope(x, pos_offset?, theta?) -> differentiable Rotary Position Embeddings",
    ),
    (
        "Tensor::devices",
        "Tensor::devices() -> list<string> of available execution devices (cpu, cuda:N, vulkan:N, metal:N)",
    ),
    (
        "Tensor::device_info",
        "Tensor::device_info(device?) -> dict<string, string> hardware telemetry",
    ),
];

pub fn completion_v3(docs: &HashMap<String, DocumentState>, params: &Value) -> Value {
    let uri = match params
        .get("textDocument")
        .and_then(|t| t.get("uri"))
        .and_then(|u| u.as_str())
    {
        Some(s) => s,
        None => return Value::Array(vec![]),
    };

    let Some(doc) = docs.get(uri) else {
        return Value::Array(vec![]);
    };

    let mut items: Vec<Value> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    for (name, def_span) in hir_tree::collect_definitions(&doc.tree.hir) {
        if seen.insert(name.clone()) {
            let detail = doc
                .tree
                .snapshot
                .bindings()
                .iter()
                .rev()
                .find(|binding| {
                    binding.name == name
                        && binding.line == def_span.line
                        && binding.column == def_span.column
                })
                .and_then(|binding| format_type(&binding.ty))
                .or_else(|| {
                    doc.tree
                        .snapshot
                        .fn_return_type(&name)
                        .and_then(format_type)
                });
            items.push(make_completion(
                &name,
                6.0,
                Some(detail.as_deref().unwrap_or("variable")),
            ));
        }
    }

    for &builtin in crate::runtime::builtins::RUNTIME_BUILTIN_NAMES {
        if seen.insert(builtin.to_string()) {
            let detail = hir_tree::builtin_or_module_type(builtin)
                .as_ref()
                .and_then(format_type);
            items.push(make_completion(
                builtin,
                10.0,
                Some(detail.as_deref().unwrap_or("builtin")),
            ));
        }
    }

    for &(module_name, _) in crate::value::MODULE_OBJECTS {
        if seen.insert(module_name.to_string()) {
            items.push(make_completion(module_name, 9.0, Some("module")));
        }
    }

    for &(sym, detail) in STAGE3B_TYPES_AND_CTORS {
        if seen.insert(sym.to_string()) {
            items.push(make_completion(sym, 7.0, Some(detail)));
        }
    }

    for &kw in CANONICAL_KEYWORDS {
        if seen.insert(kw.to_string()) {
            items.push(make_completion(kw, 14.0, Some("keyword")));
        }
    }

    Value::Array(items)
}
