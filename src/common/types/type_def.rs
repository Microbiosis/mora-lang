//! 语言类型数据定义：Type / TypeVarId / DimExpr / DimOp。
//!
//! 本文件只包含枚举定义；兼容 / 子类型 / 显示等算法在 crate::typeck::model
//! （同 crate 的 impl 块，按 Rust 规则可跨模块）。

use super::{DeviceType, EffectRow, ShapeType};

/// Type variable identity: inference meta-variable vs explicit rigid generic parameter.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TypeVarId {
    /// HM inference meta-variable allocated during inference.
    Meta(u32),
    /// User-declared generic type parameter (`task f<T>`, `fn<T>`).
    Rigid(String),
}

/// Kind of a declared generic parameter (`T`, `dtype D`, `device Dev`, `const N: int`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GenericParamKind {
    /// Ordinary type parameter (`T`).
    Type,
    /// Tensor element dtype parameter (`dtype D`).
    DType,
    /// Tensor placement device parameter (`device Dev`).
    Device,
    /// Compile-time integer const-generic parameter (`const N: int`).
    ConstInt,
}

/// Linear arithmetic operator inside a static tensor dimension expression (`DimExpr::BinOp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DimOp {
    Add,
    Sub,
    Mul,
    Div,
}

/// Stage 3B / G7: Static tensor dimension expression in `ShapeType::Ranked`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DimExpr {
    /// Statically known concrete dimension extent (e.g., `128`).
    Known(usize),
    /// Named symbolic dimension from user annotation (e.g., `B`, `Seq`, `Hidden`, or `"_"` wildcard).
    Symbolic(String),
    /// Unification meta-variable for dimension inference.
    Var(u32),
    /// Linear arithmetic expression over dimensions (e.g., `S + 1`, `D * 4`, `H / 2`).
    BinOp(DimOp, Box<DimExpr>, Box<DimExpr>),
}

/// Mora 类型系统：基础类型 + Any（推断不出时退路）
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    String,
    /// 一等零拷贝字节序列类型（`b"..."` 字面量、二进制 I/O 与协议编解码）
    Bytes,
    /// v0.x: 单字符类型（`string[number]` 索引结果）
    Char,
    // v0.38: numeric tower — Int(i64) and Float(f64) as distinct types.
    Int,
    Float,
    Bool,
    Nil,
    /// 任意类型（推断不出时的退路，或显式 `any` 标注）
    Any,
    /// Unknown type escape marker — fails closed in compatibility and subtyping.
    Unknown,
    /// Poison sentinel emitted after recording a type error to stop cascading errors.
    Error,
    /// Built-in stdlib module namespace (`json`, `file`, `exec`, `math`, `stats`, `linalg`).
    BuiltinModule(String),
    /// v0.x: 列表类型携带元素类型（`list<T>`）
    List(Box<Type>),
    /// v0.x: 字典类型携带键值类型（`dict<K, V>`）
    Dict(Box<Type>, Box<Type>),
    Task,
    Closure,
    Builtin,
    /// v0.99: random 模块类型（`random` 内建变量的接收者类型）。
    /// 模块方法调用 = ambient effect perform —— 每操作一个标签
    /// （`crate::common::types::ambient`）+ 预置签名，效果行随调用传播。
    RandomModule,
    /// v0.06.2: 类型化错误处理 Result<T, E>
    Result_(Box<Type>, Box<Type>),
    /// Checked numeric conversion failure.
    CastError,
    /// v0.83: 元组类型
    Tuple(Vec<Box<Type>>),
    /// v0.08: dyn trait 类型（名称）
    /// v0.09: 携带泛型参数列表（如 `dyn Container<number>`）
    Trait {
        name: String,
        generics: Vec<Type>,
    },
    /// v0.09: 具体类型（替代 v0.08.5 删的 Type::Struct）
    ///   携带泛型参数 + 实现的 trait 列表
    Concrete {
        name: String,
        generics: Vec<Type>,
        traits: Vec<Type>,
    },
    /// v0.13: Union 类型（多种类型的合集，e.g. `string | number | bool`）
    ///   用于 builtin 多类型签名（print 等）
    ///   兼容规则: A 兼容 B 当 A 是 B 的成员, 或 B 是 A 的成员, 或递归嵌套
    Union(Vec<Type>),
    /// v0.08.5: Trait object carrier (for_type + trait_name + generics + data)
    /// v0.75.86: 扩展 trait_name + generics 字段——subtype_of 升级为
    /// trait_name + generics 同构判断（之前 unit variant 返 false 是 stub）。
    /// 对应运行时 `Value::TraitObject` 包含 dyn dispatch 信息。
    TraitObject {
        trait_name: String,
        generics: Vec<Type>,
    },
    /// v0.17: Compose pipeline (arity = number of functions)
    Compose,
    /// v0.18: Partial application (boxed origin + how many args applied)
    Partial,
    /// v0.19: Atom (mutable reference cell)
    Atom,
    /// v0.20: Macro definition (name + params shape)
    Macro,
    /// HM type variable (meta-variable or rigid generic parameter).
    TypeVar(TypeVarId),
    /// Generic quantification ∀α₁...αₙ. τ — product of let-generalization / explicit generics.
    ForAll(Vec<TypeVarId>, Box<Type>),
    /// v0.80: 函数类型带 effect row（Stage 2/4 algebraic effects 的类型基础）。
    /// `fn(a) -> b ! {Ai, Fs}` — input type → output type with effect row。
    /// Koka 风格：`Arrow(input, output, EffectRow)`。
    /// 与 ForAll 的区别：ForAll 跨函数泛型量化；Arrow 标记具体函数类型的 effect。
    /// 老 `Closure` / `Task` 类型视为 `Arrow(_, _, Empty)`。
    Arrow(Box<Type>, Box<Type>, EffectRow),
    /// cons 单元类型（`cons(h, t)` / `car` / `cdr`）
    Cons(Box<Type>, Box<Type>),
    /// Wave 2: Typed concurrent message channel (`channel<T>`).
    Channel(Box<Type>),
    /// Wave 2: Asynchronous task join handle (`task_handle<T>`).
    TaskHandle(Box<Type>),
    /// Wave 2: Cooperative cancellation & deadline context (`context`).
    Context,
    /// Wave 2: Non-blocking async TCP listener (`tcp_listener`).
    TcpListener,
    /// Wave 2: Non-blocking async TCP stream (`tcp_stream`).
    TcpStream,
    /// v0.110.1: Native async TLS 1.2/1.3 listener (`tls_listener`).
    TlsListener,
    /// v0.110.1: Native async TLS 1.2/1.3 stream (`tls_stream`).
    TlsStream,
    /// Wave 4: Native fused tensor compute graph (`compute_dag`).
    ComputeDag,
    /// Wave 4: Paged KV-cache dynamic resource allocator (`kv_allocator`).
    KVAllocator,
    /// Wave 4 P1: General 64-byte aligned size-classed tensor memory pool (`memory_pool`).
    MemoryPool,
    /// P4-4: Distributed tensor collective communicator (`process_group` / `tcp_process_group`).
    ProcessGroup,
    /// P4-4: Nanosecond compute & service trace profiler (`profiler()` / `std/trace`).
    TraceProfiler,
    /// v0.112.0 (G6): First-class sandbox-verified filesystem path capability (`checked_path`).
    CheckedPath,
    /// Stage 3B: Distinct low-bitwidth / hardware-precision scalar type (`f32`, `f16`, `bf16`, `fp8`, `i32`, `i16`, `i8`, `i4`, `u64`, `u32`, `u16`, `u8`).
    /// Canonical 64-bit `i64` is `Type::Int` and `f64` is `Type::Float`.
    Scalar(crate::common::DType),
    /// Stage 3B: First-class multidimensional tensor type `Tensor<DType, Shape, Device>`.
    Tensor {
        dtype: Box<Type>,
        shape: ShapeType,
        device: DeviceType,
    },
    /// P6-3D: Bounded index refinement type `fin<N>` (erased to `int` at runtime).
    Fin(DimExpr),
    /// Foundation #4: Existentially-packed runtime-shaped/dtype/device tensor
    /// (`∃ D: DType, S: Shape, Dev: Device. Tensor<D, S, Dev>`).
    /// Subtyping permits upcasting `Tensor<D, S, Dev> <: DynTensor`, while downcasting
    /// requires explicit `unpack` elimination with Skolem escape checking.
    DynTensor,
    /// Foundation #4: Concrete device type-level argument (e.g., `cpu`, `cuda:0` in `Linear<bf16, cuda:0, 4, 3>`).
    Device(crate::common::Device),
    /// P4-1A: Compile-time integer const-generic argument (e.g., `4` in `Linear<4, 3>`).
    ConstInt(i64),
    /// P4-1B: First-class compiled GPU `kernel` block value with optional typed parameter signature.
    GpuKernel(Option<Vec<crate::common::kernel_ir::KernelParamType>>),
} // ← close pub enum Type
