//! v0.110.0: Canonical explicit-CFG Control SSA IR（ControlProgram / ControlFunction）。
//!
//! 本目录按职责拆分为三个文件（纯移动，行为不变）：
//! - `mod.rs`：符号/存储索引类型（SymId / VReg / LocalSlot / ...）、BuiltinFnId、
//!   指令共用的辅助枚举（Purity / ControlConst / CalleeTarget / CompiledPattern / ...）；
//! - `inst.rs`：指令与控制终结符（ControlInst / ControlTerminator / KillMask）；
//! - `program.rs`：函数/程序结构与 CFG 验证（BasicBlock / ControlFunction /
//!   ControlProgram / verify_program）。
//!
//! Design principles:
//! - Explicit BasicBlock + structured ControlTerminator: no linear pc jump patching,
//!   no fragile Phi edge reconstruction.
//! - Compile-time symbol & storage resolution: locals -> LocalSlot, closed-over vars ->
//!   UpvalueSlot, module-top declarations -> GlobalSlot, dynamic globals -> SymId.
//! - Explicit Purity classification so optimization passes (DCE / GVN / LICM) never
//!   reorder or hoist trapping, effectful, or mutable-storage operations.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::common::{BinaryOp, ScalarValue};
use crate::error::{MoraError, MoraResult};
use crate::value::{BuiltinKind, Value};

/// Interned identifier index within a [`ControlProgram`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SymId(pub u32);

/// Index of a [`BasicBlock`] inside a [`ControlFunction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockId(pub u32);

/// Index of a [`ControlFunction`] inside a [`ControlProgram`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FnId(pub u32);

/// SSA virtual value register inside a [`ControlFunction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VReg(pub u32);

/// Per-frame local variable slot index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LocalSlot(pub u16);

/// Per-closure captured upvalue slot index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UpvalueSlot(pub u16);

/// Module-level statically declared global slot index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GlobalSlot(pub u16);

/// String interner mapping symbol names to compact copyable [`SymId`]s.
#[derive(Debug, Clone, Default)]
pub struct SymbolTable {
    names: Vec<String>,
    index: HashMap<String, SymId>,
}

impl SymbolTable {
    /// Create an empty symbol table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Intern `name` and return its canonical [`SymId`].
    pub fn intern(&mut self, name: &str) -> SymId {
        if let Some(&id) = self.index.get(name) {
            return id;
        }
        let id = SymId(self.names.len() as u32);
        let owned = name.to_string();
        self.names.push(owned.clone());
        self.index.insert(owned, id);
        id
    }

    /// Resolve a [`SymId`] back to its string slice.
    pub fn resolve(&self, id: SymId) -> &str {
        self.names
            .get(id.0 as usize)
            .map(String::as_str)
            .unwrap_or("<unknown>")
    }

    /// Number of interned symbols.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Return whether no symbols have been interned.
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Borrow the ordered slice of interned symbol names for deterministic binary serialization.
    pub(crate) fn as_slice(&self) -> &[String] {
        &self.names
    }

    /// Reconstruct a [`SymbolTable`] preserving exact [`SymId`] ordering from serialized names.
    pub(crate) fn from_names(names: Vec<String>) -> Self {
        let mut index = HashMap::with_capacity(names.len());
        for (i, name) in names.iter().enumerate() {
            index.insert(name.clone(), SymId(i as u32));
        }
        Self { names, index }
    }
}

/// Exhaustive compile-time IDs for Mora's built-in free functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BuiltinFnId {
    Apply,
    Assert,
    AssertEq,
    Atom,
    Bool,
    Bytes,
    BytesConcat,
    BytesFromHex,
    Car,
    Cdr,
    Channel,
    Compose,
    Cons,
    Context,
    Curry,
    Deref,
    Err,
    Eval,
    FbipResetStats,
    FbipStats,
    Float,
    Gensym,
    Grad,
    Int,
    Into,
    IsInstance,
    Jvp,
    KvAllocator,
    Len,
    Macroexpand,
    MemoryPool,
    MergeWith,
    MethodsOf,
    Ok,
    Partial,
    Print,
    ProcessGroup,
    Profiler,
    Quote,
    Range,
    Read,
    Sleep,
    Str,
    Swap,
    Tail,
    TcpConnect,
    TcpListen,
    TcpProcessGroup,
    Tensor,
    TlsConnect,
    TlsListen,
    TraceDag,
    TraceValueAndGradDag,
    TryBytesFromHex,
    TryCall,
    TypeOf,
    Uncurry,
    ValueAndGrad,
}

impl BuiltinFnId {
    /// Resolve a built-in free function name at compile time.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "apply" => Some(Self::Apply),
            "assert" => Some(Self::Assert),
            "assert_eq" => Some(Self::AssertEq),
            "atom" => Some(Self::Atom),
            "bool" => Some(Self::Bool),
            "bytes" => Some(Self::Bytes),
            "bytes_concat" => Some(Self::BytesConcat),
            "bytes_from_hex" => Some(Self::BytesFromHex),
            "car" => Some(Self::Car),
            "cdr" => Some(Self::Cdr),
            "channel" => Some(Self::Channel),
            "compose" => Some(Self::Compose),
            "cons" => Some(Self::Cons),
            "context" => Some(Self::Context),
            "curry" => Some(Self::Curry),
            "deref" => Some(Self::Deref),
            "Err" => Some(Self::Err),
            "eval" => Some(Self::Eval),
            "fbip_reset_stats" => Some(Self::FbipResetStats),
            "fbip_stats" => Some(Self::FbipStats),
            "float" => Some(Self::Float),
            "gensym" => Some(Self::Gensym),
            "grad" => Some(Self::Grad),
            "int" => Some(Self::Int),
            "into" => Some(Self::Into),
            "is_instance" => Some(Self::IsInstance),
            "jvp" => Some(Self::Jvp),
            "kv_allocator" => Some(Self::KvAllocator),
            "len" => Some(Self::Len),
            "macroexpand" => Some(Self::Macroexpand),
            "memory_pool" => Some(Self::MemoryPool),
            "merge_with" => Some(Self::MergeWith),
            "methods_of" => Some(Self::MethodsOf),
            "Ok" => Some(Self::Ok),
            "partial" => Some(Self::Partial),
            "print" => Some(Self::Print),
            "process_group" => Some(Self::ProcessGroup),
            "profiler" => Some(Self::Profiler),
            "quote" => Some(Self::Quote),
            "range" => Some(Self::Range),
            "read" => Some(Self::Read),
            "sleep" => Some(Self::Sleep),
            "str" => Some(Self::Str),
            "swap" => Some(Self::Swap),
            "tail" => Some(Self::Tail),
            "tcp_connect" => Some(Self::TcpConnect),
            "tcp_listen" => Some(Self::TcpListen),
            "tcp_process_group" => Some(Self::TcpProcessGroup),
            "tensor" => Some(Self::Tensor),
            "tls_connect" => Some(Self::TlsConnect),
            "tls_listen" => Some(Self::TlsListen),
            "trace_dag" => Some(Self::TraceDag),
            "trace_value_and_grad_dag" => Some(Self::TraceValueAndGradDag),
            "try_bytes_from_hex" => Some(Self::TryBytesFromHex),
            "try_call" => Some(Self::TryCall),
            "type_of" => Some(Self::TypeOf),
            "uncurry" => Some(Self::Uncurry),
            "value_and_grad" => Some(Self::ValueAndGrad),
            _ => None,
        }
    }

    /// Return the canonical source name for this built-in function.
    pub fn name(self) -> &'static str {
        match self {
            Self::Apply => "apply",
            Self::Assert => "assert",
            Self::AssertEq => "assert_eq",
            Self::Atom => "atom",
            Self::Bool => "bool",
            Self::Bytes => "bytes",
            Self::BytesConcat => "bytes_concat",
            Self::BytesFromHex => "bytes_from_hex",
            Self::Car => "car",
            Self::Cdr => "cdr",
            Self::Channel => "channel",
            Self::Compose => "compose",
            Self::Cons => "cons",
            Self::Context => "context",
            Self::Curry => "curry",
            Self::Deref => "deref",
            Self::Err => "Err",
            Self::Eval => "eval",
            Self::FbipResetStats => "fbip_reset_stats",
            Self::FbipStats => "fbip_stats",
            Self::Float => "float",
            Self::Gensym => "gensym",
            Self::Grad => "grad",
            Self::Int => "int",
            Self::Into => "into",
            Self::IsInstance => "is_instance",
            Self::Jvp => "jvp",
            Self::KvAllocator => "kv_allocator",
            Self::Len => "len",
            Self::Macroexpand => "macroexpand",
            Self::MemoryPool => "memory_pool",
            Self::MergeWith => "merge_with",
            Self::MethodsOf => "methods_of",
            Self::Ok => "Ok",
            Self::Partial => "partial",
            Self::Print => "print",
            Self::ProcessGroup => "process_group",
            Self::Profiler => "profiler",
            Self::Quote => "quote",
            Self::Range => "range",
            Self::Read => "read",
            Self::Sleep => "sleep",
            Self::Str => "str",
            Self::Swap => "swap",
            Self::Tail => "tail",
            Self::TcpConnect => "tcp_connect",
            Self::TcpListen => "tcp_listen",
            Self::TcpProcessGroup => "tcp_process_group",
            Self::Tensor => "tensor",
            Self::TlsConnect => "tls_connect",
            Self::TlsListen => "tls_listen",
            Self::TraceDag => "trace_dag",
            Self::TraceValueAndGradDag => "trace_value_and_grad_dag",
            Self::TryBytesFromHex => "try_bytes_from_hex",
            Self::TryCall => "try_call",
            Self::TypeOf => "type_of",
            Self::Uncurry => "uncurry",
            Self::ValueAndGrad => "value_and_grad",
        }
    }
}

/// Side-effect classification used by optimization passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purity {
    /// Deterministic value computation depending only on SSA operands. Safe for DCE, CSE, LICM.
    Pure,
    /// Value computation that can trap on bad inputs (div-by-zero, OOB index, type error).
    /// Must NOT be speculated out of loops or across guards, and dead unused traps cannot be deleted.
    Fallible,
    /// Reads/writes mutable storage, invokes calls/effects/handlers, or performs I/O.
    Effectful,
}

/// Literal scalar constant embedded in IR instructions.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlConst {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// Wave 3 — Stage 3B: Explicit hardware-width scalar (`f32`, `f16`, `bf16`, `fp8`, `i4`..`i32`, `u8`..`u64`).
    Scalar(ScalarValue),
    String(String),
    Bytes(Vec<u8>),
    Char(char),
    BuiltinFn(BuiltinFnId),
    BuiltinModule(BuiltinKind),
    /// Wave 3 Stage 3C: Internal sentinel instructing callee prologue to evaluate its default arg.
    MissingArg,
}

impl ControlConst {
    /// Materialize this constant into a runtime [`Value`].
    pub fn to_value(&self) -> Value {
        match self {
            Self::Nil => Value::Nil,
            Self::Bool(b) => Value::Bool(*b),
            Self::Int(i) => Value::Int(*i),
            Self::Float(f) => Value::Float(*f),
            Self::Scalar(s) => Value::Scalar(*s),
            Self::String(s) => Value::String(s.clone()),
            Self::Bytes(b) => Value::Bytes(crate::value::bytes::Bytes::from_slice(b)),
            Self::Char(c) => Value::Char(*c),
            Self::BuiltinFn(id) => Value::Builtin(match id {
                BuiltinFnId::Print => BuiltinKind::Print,
                BuiltinFnId::Range => BuiltinKind::Range,
                BuiltinFnId::Len => BuiltinKind::Len,
                BuiltinFnId::Eval => BuiltinKind::Eval,
                BuiltinFnId::Tail => BuiltinKind::Tail,
                _ => BuiltinKind::FreeFn(id.name()),
            }),
            Self::BuiltinModule(kind) => Value::Builtin(*kind),
            Self::MissingArg => Value::MissingArg,
        }
    }
}

/// Unary register operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    Truthy,
    Not,
    Neg,
}

/// Kind of a compiled [`ControlFunction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionKind {
    Main,
    Task,
    Closure,
    Macro,
    HandleBody,
    HandleHandler,
    TransactionBody,
    TransactionComp,
    Worker,
    ParallelSeq,
    SelectArm,
    NoGradBody,
    TraitDefault,
    ImplMethod,
    DefaultArg,
}

/// How a closure/sub-function captures a variable from its enclosing lexical frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureSource {
    ParentLocal(LocalSlot),
    ParentUpvalue(UpvalueSlot),
}

/// Descriptor for one captured upvalue slot in a [`ControlFunction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpvalueDesc {
    pub sym: SymId,
    pub source: CaptureSource,
    /// When true, outer local uses an interior-mutable `UpvalueCell` shared across capture boundaries.
    pub shared: bool,
}

/// Kind metadata for a statically declared module global.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalKind {
    Var,
    Task(FnId),
    Macro(FnId),
    Enum,
    Struct,
    Trait,
    TypeAlias,
    Kernel,
}

/// Metadata entry for one module-level [`GlobalSlot`].
#[derive(Debug, Clone)]
pub struct GlobalMeta {
    pub sym: SymId,
    pub name: String,
    pub exported: bool,
    pub kind: GlobalKind,
}

/// Pre-resolved callee descriptor on `ControlInst::Call` / `ControlTerminator::TailCall`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalleeTarget {
    /// Free built-in function (print, len, range, int, str, ...).
    Builtin(BuiltinFnId),
    /// Direct static call to a top-level `task` within this program.
    Fn(FnId),
    /// Indirect call through a value register (closure, continuation, task value, compose/curry).
    Value(VReg),
    /// Dynamic symbol fallback for imported names or `Trait::new("...")`.
    DynGlobal(SymId),
}

/// Segments of a compiled quasiquote expression.
#[derive(Debug, Clone)]
pub enum ControlQqSegment {
    Quote(String),
    Unquote(VReg),
    UnquoteSplice(VReg),
}

/// Structured binding destination for a compiled pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternTarget {
    Local(LocalSlot),
    Global(GlobalSlot),
    Dyn(SymId),
    Discard,
}

/// Compiled structural match pattern (eliminating runtime string-split parsing).
#[derive(Debug, Clone)]
pub enum CompiledPattern {
    Wildcard,
    Bind(PatternTarget),
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Scalar(ScalarValue),
    Char(char),
    String(String),
    Bytes(Vec<u8>),
    Tuple(Vec<CompiledPattern>),
    ListVec {
        elements: Vec<CompiledPattern>,
        rest: Option<Box<CompiledPattern>>,
    },
    ListCons {
        head: Box<CompiledPattern>,
        tail: Box<CompiledPattern>,
    },
    Dict {
        required: Vec<(String, CompiledPattern)>,
        rest: bool,
    },
    TypeAscription {
        ty_name: String,
        inner: Box<CompiledPattern>,
    },
    /// Wave 3 Stage 3C: Enum variant pattern (`Enum::Variant(p1, p2)`).
    Variant {
        enum_name: Option<String>,
        variant: String,
        fields: Vec<CompiledPattern>,
    },
    /// Wave 3 Stage 3C: Nominal struct destructuring pattern (`Point { x: a, .. }`).
    Struct {
        name: String,
        fields: Vec<(String, CompiledPattern)>,
        rest: bool,
    },
}

/// Wave 3 Stage 3C: Compiled slice axis for `ControlInst::TensorSlice`.
#[derive(Debug, Clone)]
pub enum ControlSliceAxis {
    Index(VReg),
    Range {
        start: Option<VReg>,
        stop: Option<VReg>,
        step: Option<VReg>,
    },
    Ellipsis,
    NewAxis,
}

/// Wave 3 Stage 3C: Compiled struct field descriptor in `ControlInst::RegisterStruct`.
#[derive(Debug, Clone)]
pub struct ControlStructField {
    pub name: SymId,
    pub type_name: String,
    pub default_fn: Option<FnId>,
    pub tags: Vec<(String, String)>,
}

/// Wave 3 Stage 3C: Compiled trait method descriptor in `ControlInst::RegisterTrait`.
#[derive(Debug, Clone)]
pub struct ControlTraitMethod {
    pub name: SymId,
    pub params: Vec<(SymId, Option<String>)>,
    pub return_type: Option<String>,
    pub has_self: bool,
    pub default_fn: Option<FnId>,
}

/// Wave 3 Stage 3C: Compiled impl method descriptor in `ControlInst::RegisterImpl`.
#[derive(Debug, Clone)]
pub struct ControlImplMethod {
    pub name: SymId,
    pub fn_id: FnId,
    pub has_self: bool,
}

/// One segment inside `ControlInst::Parallel`.
#[derive(Debug, Clone)]
pub enum ParallelSegment {
    /// Batch of concurrent `worker` bodies executed in declaration order for deterministic merge.
    WorkerBatch(Vec<(SymId, FnId, Vec<CaptureSource>)>),
    /// Non-worker statement segment run sequentially on the caller scope.
    Sequential(FnId, Vec<CaptureSource>),
}

/// Target inside `ControlInst::Spawn`.
#[derive(Debug, Clone)]
pub enum ControlSpawnTarget {
    Call {
        target: CalleeTarget,
        args: Vec<VReg>,
        named_args: Vec<(SymId, VReg)>,
    },
    MethodCall {
        receiver: VReg,
        method: SymId,
        args: Vec<VReg>,
        named_args: Vec<(SymId, VReg)>,
    },
    Callable(VReg),
}

/// One branch inside `ControlInst::Select`.
#[derive(Debug, Clone)]
pub enum ControlSelectArm {
    Recv {
        channel: VReg,
        has_binding: bool,
        body_fn: FnId,
        captures: Vec<CaptureSource>,
    },
    Send {
        channel: VReg,
        value: VReg,
        body_fn: FnId,
        captures: Vec<CaptureSource>,
    },
    Timeout {
        ms: VReg,
        body_fn: FnId,
        captures: Vec<CaptureSource>,
    },
    Default {
        body_fn: FnId,
        captures: Vec<CaptureSource>,
    },
}

mod inst;
mod program;

pub use inst::{ControlInst, ControlTerminator, KillMask};
pub use program::{BasicBlock, ControlFunction, ControlProgram, verify_program};
