//! Neutral builtin metadata shared by runtime, MIR, typeck, and LSP.
//!
//! This module contains names, kinds, merge strategies, and pure signature tables.
//! Typeck-only method rules remain in `crate::typeck::methods::registry`.

mod tables;

pub use tables::{
    RANDOM_METHODS, builtin_signatures, lookup_builtin, module_method_names,
    module_method_signature,
};

use crate::common::types::Type;

/// v0.37 (P1-3.6): Typed enum replacing stringly-typed builtin dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuiltinKind {
    Print,
    Range,
    Len,
    Json,
    File,
    // v0.43.0: exec.* — parallel subprocess execution
    Exec,
    // v0.91: math.* — 标量数学
    Math,
    // v0.91: stats.* — 统计
    Stats,
    // v0.91: linalg.* — 线性代数
    Linalg,
    // v0.91: random.* — PRNG
    Random,
    // v0.26: tail(path, max) — 文件尾部行读取
    Tail,
    // Wave 2 (W2.2): Remaining first-class free built-in functions (int, str, cons, apply, ...).
    FreeFn(&'static str),
}

/// 全局**模块对象**（`name.method(...)` 形式）的单一事实源。
pub const MODULE_OBJECTS: &[(&str, BuiltinKind)] = &[
    ("json", BuiltinKind::Json),
    ("file", BuiltinKind::File),
    ("exec", BuiltinKind::Exec),
    ("math", BuiltinKind::Math),
    ("stats", BuiltinKind::Stats),
    ("linalg", BuiltinKind::Linalg),
    ("random", BuiltinKind::Random),
];

impl std::fmt::Display for BuiltinKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            BuiltinKind::Print => "print",
            BuiltinKind::Range => "range",
            BuiltinKind::Len => "len",
            BuiltinKind::Json => "json",
            BuiltinKind::File => "file",
            BuiltinKind::Exec => "Exec::new",
            BuiltinKind::Math => "math",
            BuiltinKind::Stats => "stats",
            BuiltinKind::Linalg => "linalg",
            BuiltinKind::Random => "random",
            BuiltinKind::Tail => "tail",
            BuiltinKind::FreeFn(name) => name,
        };
        f.write_str(s)
    }
}

impl BuiltinKind {
    /// v0.75.52: 静态查找表（P6）— 调用名 → BuiltinKind 的单一来源。
    pub fn from_name(name: &str) -> Option<BuiltinKind> {
        match name {
            "print" => return Some(BuiltinKind::Print),
            "range" => return Some(BuiltinKind::Range),
            "len" => return Some(BuiltinKind::Len),
            "tail" => return Some(BuiltinKind::Tail),
            _ => {}
        }
        let prefix = name.split('.').next().unwrap_or(name);
        if let Some((_, kind)) = MODULE_OBJECTS.iter().find(|(n, _)| *n == prefix) {
            return Some(*kind);
        }
        None
    }
}

/// v0.104.6：运行期自由函数内建名清单，供 `tests/builtin_registry_consistency.rs`
/// 与 typeck 注册表双向核对。
pub const RUNTIME_BUILTIN_NAMES: &[&str] = &[
    "apply",
    "assert",
    "assert_eq",
    "bool",
    "bytes",
    "bytes_concat",
    "bytes_from_hex",
    "car",
    "cdr",
    "channel",
    "compose",
    "cons",
    "context",
    "curry",
    "Err",
    "fbip_reset_stats",
    "fbip_stats",
    "float",
    "gensym",
    "grad",
    "int",
    "into",
    "is_instance",
    "jvp",
    "kv_allocator",
    "len",
    "memory_pool",
    "merge_with",
    "methods_of",
    "Ok",
    "partial",
    "print",
    "process_group",
    "profiler",
    "range",
    "sleep",
    "str",
    "tail",
    "tcp_connect",
    "tcp_listen",
    "tcp_process_group",
    "tensor",
    "tls_connect",
    "tls_listen",
    "trace_dag",
    "trace_value_and_grad_dag",
    "try_bytes_from_hex",
    "try_call",
    "type_of",
    "uncurry",
    "value_and_grad",
];

/// Dedicated typeck builtins whose call rule is not described by [`builtin_signatures`].
///
/// Hygienic macro expansion must still recognize these as global callees instead of
/// renaming them into fresh macro-local identifiers.
pub const SPECIAL_BUILTIN_CALLEES: &[&str] = &["einsum"];

/// Whether `name` resolves to a builtin callee in either the signature table or
/// a dedicated typeck rule.
pub(crate) fn is_builtin_callee(name: &str) -> bool {
    lookup_builtin(name).is_some() || SPECIAL_BUILTIN_CALLEES.contains(&name)
}

/// All builtin callee names that macro hygiene must keep bound to the global
/// builtin namespace rather than macro-local gensyms.
pub(crate) fn builtin_callee_names() -> Vec<String> {
    builtin_signatures()
        .into_iter()
        .map(|(name, _)| name)
        .chain(
            SPECIAL_BUILTIN_CALLEES
                .iter()
                .map(|name| (*name).to_string()),
        )
        .collect()
}

/// Function signature used by the builtin registry.
#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
    /// v0.x parameter list as `(name, type)` pairs.
    pub params: Vec<(String, Type)>,
    /// v0.10 raw hint strings (e.g. "T" → number).
    pub raw_params: Vec<Option<String>>,
    pub return_type: Type,
    /// v0.10 raw return hint.
    pub raw_return_type: Option<String>,
    /// 可变参数标志（至少提供 `min_arity` 个参数，余下复用末位参数类型）。
    pub variadic: bool,
    /// 可选最小元数（用于 `range(end)` / `range(start, end, step)` 等可选参数函数）。
    pub min_arity: Option<usize>,
}

impl Signature {
    /// Build a signature with no raw-hint metadata (used by HM).
    pub fn new(params: Vec<(String, Type)>, return_type: Type) -> Self {
        let raw_params = params.iter().map(|_| None).collect();
        Self {
            params,
            raw_params,
            return_type,
            raw_return_type: None,
            variadic: false,
            min_arity: None,
        }
    }

    /// Fixed maximum arity with optional trailing parameters (`min_arity..=params.len()`).
    pub fn with_min_arity(
        params: Vec<(String, Type)>,
        min_arity: usize,
        return_type: Type,
    ) -> Self {
        let mut sig = Self::new(params, return_type);
        sig.min_arity = Some(min_arity);
        sig
    }

    /// v0.103: 变参签名 —— 末位参数类型可重复（`print(...)`）。
    pub fn variadic(params: Vec<(String, Type)>, return_type: Type) -> Self {
        let mut sig = Self::new(params, return_type);
        sig.variadic = true;
        sig
    }
}

// ─── Merge Strategy ─────────────────────────────────────────
/// v0.59: CRDT-inspired merge strategies for concurrent state.
///
/// When two environments (or state channels) write to the same key,
/// the merge strategy determines how the values are combined.
#[derive(Debug, Clone, PartialEq)]
pub enum MergeStrategy {
    /// Child overwrites parent (classic last-write-wins).
    LastWriteWins,
    /// List: concatenate. String: concatenate. Other: LWW.
    Append,
    /// Int/Float: numeric addition. Other: LWW.
    Add,
    /// Dict: key-level merge (child keys win on conflict).
    DictUnion,
    /// v0.75.5: G-Set（grow-only set）— List: 并集（只加新元素）；
    /// Dict: key 级并集（child 的 key 仅在 parent 缺失时插入）；其他 LWW。
    GrowOnlySet,
}

impl MergeStrategy {
    /// v0.75.24: 策略名 → 枚举的单一事实来源（替代运行时/typeck 各自的
    /// 硬编码字符串 match）。`merge_with(key, strategy)` 的运行时解析与
    /// typeck 字面量校验都走这里。
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "lww" | "last_write_wins" => Some(Self::LastWriteWins),
            "append" => Some(Self::Append),
            "add" => Some(Self::Add),
            "dict_union" => Some(Self::DictUnion),
            "grow_only_set" => Some(Self::GrowOnlySet),
            _ => None,
        }
    }
}
