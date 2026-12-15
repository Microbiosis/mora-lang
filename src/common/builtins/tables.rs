//! 内建函数注册表 + 模块方法组表（数据）。
//!
//! `builtin_signatures()` 是内建函数签名的唯一注册表；模块方法组按模块名索引。
//! 本表只含中立元数据，typeck-only 方法规则留在 `typeck::methods::registry`。

use super::Signature;
use crate::common::types::{Type, TypeVarId};

/// A scheme's rigid type variable used as a call-site fresh-variable template.
fn rigid(name: &str) -> Type {
    Type::TypeVar(TypeVarId::Rigid(name.to_string()))
}

/// Wrap `inner` in a `ForAll` scheme over `names`; callers instantiate it per call site.
fn forall(names: &[&str], inner: Type) -> Type {
    Type::ForAll(
        names
            .iter()
            .map(|name| TypeVarId::Rigid((*name).to_string()))
            .collect(),
        Box::new(inner),
    )
}

/// Runtime TLS config dictionary: string values plus bool / string-list / nil options.
fn tls_config_type() -> Type {
    Type::Dict(
        Box::new(Type::String),
        Box::new(Type::Union(vec![
            Type::String,
            Type::Bool,
            Type::List(Box::new(Type::String)),
            Type::Nil,
        ])),
    )
}

pub fn builtin_signatures() -> Vec<(String, Signature)> {
    vec![
        (
            "compose".to_string(),
            Signature {
                params: vec![("f".to_string(), forall(&["F"], rigid("F")))],
                raw_params: vec![None],
                return_type: Type::Compose,
                raw_return_type: None,
                variadic: true,
                min_arity: None,
            },
        ),
        (
            "partial".to_string(),
            Signature {
                params: vec![("f".to_string(), forall(&["F"], rigid("F")))],
                raw_params: vec![None],
                return_type: Type::Partial,
                raw_return_type: None,
                variadic: true,
                min_arity: None,
            },
        ),
        (
            "merge_with".to_string(),
            Signature::new(
                vec![
                    ("key".to_string(), Type::String),
                    ("strategy".to_string(), Type::String),
                ],
                Type::Nil,
            ),
        ),
        // v0.110.1: First-class runtime assertions for `mora test` and scripts.
        (
            "assert".to_string(),
            Signature::with_min_arity(
                vec![
                    ("cond".to_string(), Type::Bool),
                    ("msg".to_string(), Type::String),
                ],
                1,
                Type::Nil,
            ),
        ),
        (
            "assert_eq".to_string(),
            Signature::with_min_arity(
                vec![
                    ("left".to_string(), Type::Any),
                    ("right".to_string(), Type::Any),
                    ("msg".to_string(), Type::String),
                ],
                2,
                Type::Nil,
            ),
        ),
        // v0.13: print(x...) accepts any printable value and returns nil.
        (
            "print".to_string(),
            Signature::variadic(vec![("x".to_string(), Type::Any)], Type::Nil),
        ),
        (
            "range".to_string(),
            Signature::with_min_arity(
                vec![
                    (
                        "start".to_string(),
                        Type::Union(vec![Type::Int, Type::Float]),
                    ),
                    ("end".to_string(), Type::Union(vec![Type::Int, Type::Float])),
                    (
                        "step".to_string(),
                        Type::Union(vec![Type::Int, Type::Float]),
                    ),
                ],
                1,
                Type::List(Box::new(Type::Int)),
            ),
        ),
        // len(x) for string / list / dict
        //
        // 返回 `Type::Int` —— 与运行期的 `Value::Int` 一致。两侧必须同侧，
        // 否则 typeck 会**拒绝正确标注、接受错误标注**：
        //     let n: Int   = len(xs)   → Type error: expected int, got float
        //     let n: Float = len(xs)   → 通过，但运行期拿到的是 Int
        //
        // builtin `len` 的函数签名只登记一份（本文件的 builtin 表）：HM 侧经
        // `dispatch::lookup_builtin` 取的是同一份（`hm::builtin`），不存在
        // 第二处 `len` 声明互相覆盖。
        (
            "len".to_string(),
            Signature::new(
                vec![(
                    "x".to_string(),
                    Type::Union(vec![
                        Type::String,
                        Type::Bytes,
                        Type::List(Box::new(Type::Union(vec![]))),
                        Type::Dict(Box::new(Type::Union(vec![])), Box::new(Type::Union(vec![]))),
                        Type::Channel(Box::new(Type::Union(vec![]))),
                        Type::any_tensor(),
                    ]),
                )],
                Type::Int,
            ),
        ),
        // str(x) -> string
        (
            "str".to_string(),
            Signature::new(vec![("x".to_string(), Type::Any)], Type::String),
        ),
        // int(x) -> int (accepts string, float, int, bool)
        (
            "int".to_string(),
            Signature::new(
                vec![(
                    "s".to_string(),
                    Type::Union(vec![Type::String, Type::Float, Type::Int, Type::Bool]),
                )],
                Type::Int,
            ),
        ),
        // float(x) -> float (accepts string, float, int, bool)
        (
            "float".to_string(),
            Signature::new(
                vec![(
                    "x".to_string(),
                    Type::Union(vec![Type::String, Type::Float, Type::Int, Type::Bool]),
                )],
                Type::Float,
            ),
        ),
        // bool(x) -> bool
        (
            "bool".to_string(),
            Signature::new(vec![("x".to_string(), Type::Any)], Type::Bool),
        ),
        // bytes(x?) -> bytes (accepts string, bytes, list<int>, int)
        (
            "bytes".to_string(),
            Signature::with_min_arity(
                vec![(
                    "x".to_string(),
                    Type::Union(vec![
                        Type::String,
                        Type::Bytes,
                        Type::List(Box::new(Type::Int)),
                        Type::Int,
                        Type::Nil,
                    ]),
                )],
                0,
                Type::Bytes,
            ),
        ),
        (
            "bytes_concat".to_string(),
            Signature::new(
                vec![("chunks".to_string(), Type::List(Box::new(Type::Bytes)))],
                Type::Bytes,
            ),
        ),
        (
            "bytes_from_hex".to_string(),
            Signature::new(vec![("hex".to_string(), Type::String)], Type::Bytes),
        ),
        (
            "try_bytes_from_hex".to_string(),
            Signature::new(
                vec![("hex".to_string(), Type::String)],
                Type::Result_(Box::new(Type::Bytes), Box::new(Type::String)),
            ),
        ),
        (
            "channel".to_string(),
            Signature::with_min_arity(
                vec![(
                    "capacity".to_string(),
                    Type::Union(vec![Type::Int, Type::Float, Type::Nil]),
                )],
                0,
                forall(&["T"], Type::Channel(Box::new(rigid("T")))),
            ),
        ),
        ("context".to_string(), Signature::new(vec![], Type::Context)),
        (
            "sleep".to_string(),
            Signature::new(
                vec![("ms".to_string(), Type::Union(vec![Type::Int, Type::Float]))],
                Type::Nil,
            ),
        ),
        (
            "tcp_listen".to_string(),
            Signature::new(vec![("addr".to_string(), Type::String)], Type::TcpListener),
        ),
        (
            "tcp_connect".to_string(),
            Signature::with_min_arity(
                vec![
                    ("addr".to_string(), Type::String),
                    (
                        "timeout_ms".to_string(),
                        Type::Union(vec![Type::Int, Type::Float, Type::Nil]),
                    ),
                    (
                        "ctx".to_string(),
                        Type::Union(vec![Type::Context, Type::Nil]),
                    ),
                ],
                1,
                Type::TcpStream,
            ),
        ),
        (
            "tls_listen".to_string(),
            Signature::new(
                vec![
                    ("addr".to_string(), Type::String),
                    ("config".to_string(), tls_config_type()),
                ],
                Type::TlsListener,
            ),
        ),
        (
            "tls_connect".to_string(),
            Signature::with_min_arity(
                vec![
                    ("addr".to_string(), Type::String),
                    (
                        "server_name".to_string(),
                        Type::Union(vec![Type::String, Type::Nil]),
                    ),
                    (
                        "config".to_string(),
                        Type::Union(vec![tls_config_type(), Type::Nil]),
                    ),
                    (
                        "timeout_ms".to_string(),
                        Type::Union(vec![Type::Int, Type::Float, Type::Nil]),
                    ),
                    (
                        "ctx".to_string(),
                        Type::Union(vec![Type::Context, Type::Nil]),
                    ),
                ],
                1,
                Type::TlsStream,
            ),
        ),
        (
            "tensor".to_string(),
            Signature::with_min_arity(
                vec![
                    ("data".to_string(), forall(&["T"], rigid("T"))),
                    (
                        "dtype".to_string(),
                        Type::Union(vec![Type::String, Type::Nil]),
                    ),
                    (
                        "device".to_string(),
                        Type::Union(vec![Type::String, Type::Nil]),
                    ),
                    (
                        "requires_grad".to_string(),
                        Type::Union(vec![Type::Bool, Type::Nil]),
                    ),
                ],
                1,
                Type::any_tensor(),
            ),
        ),
        (
            "grad".to_string(),
            Signature::with_min_arity(
                vec![
                    ("f".to_string(), forall(&["F"], rigid("F"))),
                    (
                        "argnums".to_string(),
                        Type::Union(vec![Type::Int, Type::List(Box::new(Type::Int)), Type::Nil]),
                    ),
                ],
                1,
                Type::Closure,
            ),
        ),
        (
            "value_and_grad".to_string(),
            Signature::with_min_arity(
                vec![
                    ("f".to_string(), forall(&["F"], rigid("F"))),
                    (
                        "argnums".to_string(),
                        Type::Union(vec![Type::Int, Type::List(Box::new(Type::Int)), Type::Nil]),
                    ),
                ],
                1,
                Type::Closure,
            ),
        ),
        (
            "jvp".to_string(),
            Signature::new(
                vec![
                    ("f".to_string(), forall(&["F"], rigid("F"))),
                    ("primals".to_string(), forall(&["T"], rigid("T"))),
                    ("tangents".to_string(), forall(&["T"], rigid("T"))),
                ],
                forall(&["T"], Type::List(Box::new(rigid("T")))),
            ),
        ),
        (
            "trace_dag".to_string(),
            Signature::variadic(
                vec![
                    ("f".to_string(), forall(&["F"], rigid("F"))),
                    ("input".to_string(), forall(&["T"], rigid("T"))),
                ],
                Type::ComputeDag,
            ),
        ),
        (
            "trace_value_and_grad_dag".to_string(),
            Signature::variadic(
                vec![
                    ("f".to_string(), forall(&["F"], rigid("F"))),
                    ("params".to_string(), forall(&["T"], rigid("T"))),
                ],
                Type::ComputeDag,
            ),
        ),
        (
            "kv_allocator".to_string(),
            Signature::with_min_arity(
                vec![
                    ("total_pages".to_string(), Type::Int),
                    ("page_tokens".to_string(), Type::Int),
                    ("num_heads".to_string(), Type::Int),
                    ("head_dim".to_string(), Type::Int),
                    (
                        "dtype".to_string(),
                        Type::Union(vec![Type::String, Type::Nil]),
                    ),
                    (
                        "device".to_string(),
                        Type::Union(vec![Type::String, Type::Nil]),
                    ),
                    (
                        "max_bytes".to_string(),
                        Type::Union(vec![Type::Int, Type::Nil]),
                    ),
                ],
                4,
                Type::KVAllocator,
            ),
        ),
        (
            "memory_pool".to_string(),
            Signature::with_min_arity(
                vec![
                    ("max_bytes".to_string(), Type::Int),
                    (
                        "device".to_string(),
                        Type::Union(vec![Type::String, Type::Nil]),
                    ),
                ],
                1,
                Type::MemoryPool,
            ),
        ),
        (
            "process_group".to_string(),
            Signature::new(
                vec![("world_size".to_string(), Type::Int)],
                Type::ProcessGroup,
            ),
        ),
        (
            "tcp_process_group".to_string(),
            Signature::new(
                vec![
                    ("rank".to_string(), Type::Int),
                    ("world_size".to_string(), Type::Int),
                    ("addrs".to_string(), Type::List(Box::new(Type::String))),
                ],
                Type::ProcessGroup,
            ),
        ),
        (
            "profiler".to_string(),
            Signature::new(vec![], Type::TraceProfiler),
        ),
        (
            "fbip_stats".to_string(),
            Signature::new(
                vec![],
                Type::Dict(Box::new(Type::String), Box::new(Type::Int)),
            ),
        ),
        (
            "fbip_reset_stats".to_string(),
            Signature::new(vec![], Type::Nil),
        ),
        (
            "Ok".to_string(),
            Signature::new(
                vec![("value".to_string(), forall(&["T"], rigid("T")))],
                forall(
                    &["T", "E"],
                    Type::Result_(Box::new(rigid("T")), Box::new(rigid("E"))),
                ),
            ),
        ),
        (
            "Err".to_string(),
            Signature::new(
                vec![("error".to_string(), forall(&["E"], rigid("E")))],
                forall(
                    &["T", "E"],
                    Type::Result_(Box::new(rigid("T")), Box::new(rigid("E"))),
                ),
            ),
        ),
        (
            "try_call".to_string(),
            Signature::variadic(
                vec![("f".to_string(), forall(&["F"], rigid("F")))],
                forall(
                    &["T"],
                    Type::Result_(Box::new(rigid("T")), Box::new(Type::String)),
                ),
            ),
        ),
        // math / stats / linalg 是 domain prefix 模块对象，不是可调用内建：注册表不保留
        // marker 签名，方法分派走 module_method_signature / Type::BuiltinModule。
        // v0.99: "random" 不在此表 —— 模块对象不可直接调用（`random(...)`
        // 应报非函数），方法调用经 infer_var → Type::RandomModule 分型。
    ]
}

// ════════════════════════════════════════════════════════════════════════════
// 模块方法表 —— 名字与签名同一张表（Wave 1 保留 7 个核心模块）
// ════════════════════════════════════════════════════════════════════════════

/// `Signature` 的 **const 可构造投影**。
#[derive(Clone, Copy, Debug)]
pub(crate) enum Ret {
    Any,
    Int,
    Float,
    Bool,
    String,
    Bytes,
    Nil,
    /// `checked_path` —— 不可绕过的沙箱校验路径凭证（`file.check_path` / `std/os` / `std/io`）。
    CheckedPath,
    /// `Type::List` —— 元素类型唯一，故是 1 元数组而非切片。
    List(&'static [Ret; 1]),
    /// `Type::Dict` —— `[键, 值]`。
    Dict(&'static [Ret; 2]),
    /// `Type::Union` —— 顺序即声明顺序，参与兼容判定，不可重排。
    Union(&'static [Ret]),
}

impl Ret {
    pub(crate) fn materialize(self) -> Type {
        match self {
            Ret::Any => Type::Any,
            Ret::Int => Type::Int,
            Ret::Float => Type::Float,
            Ret::Bool => Type::Bool,
            Ret::String => Type::String,
            Ret::Bytes => Type::Bytes,
            Ret::Nil => Type::Nil,
            Ret::CheckedPath => Type::CheckedPath,
            Ret::List([elem]) => Type::List(Box::new(elem.materialize())),
            Ret::Dict([k, v]) => Type::Dict(Box::new(k.materialize()), Box::new(v.materialize())),
            Ret::Union(xs) => Type::Union(xs.iter().map(|r| r.materialize()).collect()),
        }
    }
}

/// 一个方法组：**同签名**的一组模块方法名 + 该签名。
#[derive(Clone, Copy)]
pub(crate) struct MethodGroup {
    names: &'static [&'static str],
    /// 最小元数（**不含** `self`）。
    min_arity: usize,
    ret: Ret,
}

impl MethodGroup {
    pub(crate) const fn new(names: &'static [&'static str], min_arity: usize, ret: Ret) -> Self {
        Self {
            names,
            min_arity,
            ret,
        }
    }

    /// 物化成 `Signature` —— 与 D171 的 `params_variadic` 逐字段等价：
    /// `self: Unknown` 打头（`infer_method_call` 用 `params.len() - 1`
    /// 算 user arity），其余形参一律 `Any`（保守过近似：能拒掉
    /// `String` 之类的错标注，又不会误拒合法实参），
    /// `raw_params` 与 `params` 等长且全 `None`，一律 `variadic`。
    pub(crate) fn signature(self) -> Signature {
        let n = self.min_arity;
        let mut params = Vec::with_capacity(n + 1);
        params.push(("self".to_string(), Type::Unknown));
        for i in 0..n {
            params.push((format!("a{i}"), Type::Any));
        }
        Signature {
            params,
            raw_params: vec![None; n + 1],
            return_type: self.ret.materialize(),
            raw_return_type: None,
            variadic: true,
            min_arity: None,
        }
    }
}

// ── math ── 返回类型逐条核对自 `builtins/math.rs::call_math_method` ──────
const MATH_METHODS: &[MethodGroup] = &[
    // 零参模块常量
    MethodGroup::new(&["PI", "E", "TAU", "INF", "NAN"], 0, Ret::Float),
    // unary_float —— 运行期一律 Ok(Value::Float)
    MethodGroup::new(
        &[
            "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh", "exp", "log",
            "log2", "log10", "log1p", "sqrt", "cbrt", "fract",
        ],
        1,
        Ret::Float,
    ),
    // binary_float —— pow / hypot / atan2 是**双参**，写成 1 参会
    // 让 `math.pow(2.0, 3.0)` 报 "Expected 1 arguments, got 2"
    MethodGroup::new(&["pow", "hypot", "atan2"], 2, Ret::Float),
    // unary_preserve —— `Int` 进 `Int` 出、`Float` 进 `Float` 出，
    // 声明为数值塔（Union[Int, Float]）是**可靠的过近似**：既能拒掉
    // String 之类的错标注，又不会误拒 `Int` / `Float` 任一。
    MethodGroup::new(
        &["abs", "sign", "floor", "ceil", "round", "trunc"],
        1,
        Ret::Union(&[Ret::Int, Ret::Float]),
    ),
    // 类型谓词 —— 运行期一律 Ok(Value::Bool)
    MethodGroup::new(&["is_nan", "is_inf", "is_finite"], 1, Ret::Bool),
];

// ── json ── `call_builtin` 里 (BuiltinKind::Json, …) 两个 arm ────────────
const JSON_METHODS: &[MethodGroup] = &[
    MethodGroup::new(&["stringify"], 1, Ret::String),
    // parse 的结果由文本决定（对象/数组/标量），如实声明只能给 Any
    MethodGroup::new(&["parse"], 1, Ret::Any),
];

// ── file ── 返回类型与元数逐条核对自 `builtins/file.rs::call_file_method`
// 元数由各 arm 里 `expect_str(N, …)` / `args.get(N)` 的最大下标 +1 得出。 ──
const FILE_METHODS: &[MethodGroup] = &[
    // String —— 路径派生与文本读取
    MethodGroup::new(
        &["read_text", "abs", "basename", "dirname", "extname"],
        1,
        Ret::String,
    ),
    // 零参
    MethodGroup::new(&["cwd", "home_dir", "os_name", "arch"], 0, Ret::String),
    MethodGroup::new(&["is_confined"], 0, Ret::Bool),
    // 沙箱路径凭证构造 & 环境变量读取
    MethodGroup::new(&["check_path"], 1, Ret::CheckedPath),
    MethodGroup::new(&["env"], 1, Ret::Union(&[Ret::String, Ret::Nil])),
    // `join` 是**变参**（运行期 `for arg in args`），最小 1 元
    MethodGroup::new(&["join"], 1, Ret::String),
    // Float —— `Ok(Value::Float(meta.len() as f64))`
    MethodGroup::new(&["size"], 1, Ret::Float),
    // List[String] —— 目录列举
    MethodGroup::new(&["list"], 1, Ret::List(&[Ret::String])),
    // Bool —— 三个路径谓词
    MethodGroup::new(&["exists", "is_file", "is_dir"], 1, Ret::Bool),
    // Nil —— 写操作一族（1 元）
    MethodGroup::new(
        &[
            "mkdir",
            "mkdir_all",
            "remove",
            "remove_all",
            "touch",
            "chdir",
        ],
        1,
        Ret::Nil,
    ),
    // Nil —— 写操作一族（2 元）
    MethodGroup::new(
        &["write_text", "append_text", "write_bytes", "rename", "copy"],
        2,
        Ret::Nil,
    ),
    // Bytes —— 一等零拷贝二进制字节流读写
    MethodGroup::new(&["read_bytes"], 1, Ret::Bytes),
    MethodGroup::new(&["read_bytes_range"], 3, Ret::Bytes),
];

// ── exec ── `exec_parallel` 的成功路径返回 `Ok(Value::List[Dict])` ────────
//
// v0.104.6 D337：`min_arity` 由 **2 改为 1**。
//
// 修前 `exec.parallel(["echo a"])` 被 typeck 拒（"Expected 2 arguments, got 1"），
// 而**运行期明确支持**单参形式：
// - `exec.rs:143-145` 的错误消息自称「requires **at least 1 arg** (cmds list)」；
// - `exec.rs:176` / `:197` 用 `args.len() >= 2` / `>= 3` 把 `max_concurrent` /
//   `timeout_ms` 当**可选**处理；
// - `exec.rs:143` 的 `args.is_empty()` 守卫正是为「1 个参数」这条路径写的；
// - `exec.rs` 的运行期单测（`exec_parallel_runs_all_commands` 等）**全部用 1 个实参**。
//
// ⇒ 运行时契约 =「至少 1 个」，typeck 契约 =「至少 2 个」⇒ **契约分叉**。
// 这正是 `Signature` 文档里那句「运行期支持、类型系统拒绝 = 契约分叉」所指的情况；
// 而 D81 的 `signature_no_over_tightening` 只固化了**上限**那一侧
// （「不得拒绝多余实参」），**没管下限** ⇒ 双参的 `exec.parallel`
// 让这个下限过紧一直没人看见。
//
// 注：`min_arity` 降到 1 **不会**让 `exec.parallel([], -1)` 变成报错 ——
// `exec.rs:164` 的空列表早返回发生在可选参数校验**之前**，
// 那条不一致属另一层问题（D337 已实测并记档），本条不夹带修。
const EXEC_METHODS: &[MethodGroup] = &[MethodGroup::new(
    &["parallel"],
    1,
    Ret::List(&[Ret::Dict(&[Ret::String, Ret::Any])]),
)];

// ── stats ── 逐条核对自 `builtins/stats.rs::call_stats_method` ───────────
// 一元统计量（`expect_number_list(args.first(), …)`，arity 1）返 Float；
// `sum` 走 `sum_value` → `Value::Float(xs.iter().sum())`。 ────────────────
const STATS_METHODS: &[MethodGroup] = &[
    MethodGroup::new(
        &[
            "sum", "mean", "median", "var", "stddev", "min", "max", "quantile",
        ],
        1,
        Ret::Float,
    ),
    // `histogram` 的每个 bin 是 `Dict{lo, hi, count}`，外层是 List
    MethodGroup::new(
        &["histogram"],
        2,
        Ret::List(&[Ret::Dict(&[Ret::String, Ret::Float])]),
    ),
    // 双列相关 / 协方差
    MethodGroup::new(&["corr", "cov"], 2, Ret::Float),
];

// ── linalg ── 逐条核对自 `builtins/linalg.rs::call_linalg_method` ────────
const LINALG_METHODS: &[MethodGroup] = &[
    // 矩阵结果：`Vec<Vec<f64>>` → `List[List[Float]]`
    MethodGroup::new(&["transpose"], 1, Ret::List(&[Ret::List(&[Ret::Float])])),
    MethodGroup::new(&["matmul"], 2, Ret::List(&[Ret::List(&[Ret::Float])])),
    // `cross` 收两个向量 `Vec<f64>` → `List[Float]`
    MethodGroup::new(&["cross"], 2, Ret::List(&[Ret::Float])),
    MethodGroup::new(&["dot"], 2, Ret::Float),
    // `norm(vec, p?)` 的**阶数是可选的**（`args.get(1) … .unwrap_or(2.0)`）。
    // 按固定元数登记会拒掉其中一种合法写法 —— 1 参登记则
    // `linalg.norm(v, 3)` 被拒，2 参登记则 `linalg.norm(v)` 被拒。
    // 用变参（最小 1）同时放行两种；代价是第 3 个实参要到运行期才报
    // （`linalg.norm` 只读 `args.get(1)`），比现状略松但严格优于
    // 「两种写法都不检查、返回类型也丢失」。
    MethodGroup::new(&["norm"], 1, Ret::Float),
];

/// 模块名 → 方法组表。**这是模块名唯一的查表入口**（Wave 1 保留 7 个核心模块；`random` 走 `Type::RandomModule`）。
fn module_groups(module: &str) -> Option<&'static [MethodGroup]> {
    Some(match module {
        "math" => MATH_METHODS,
        "json" => JSON_METHODS,
        "file" => FILE_METHODS,
        "exec" => EXEC_METHODS,
        "stats" => STATS_METHODS,
        "linalg" => LINALG_METHODS,
        _ => return None,
    })
}

pub const RANDOM_METHODS: &[&str] = &["rand_int", "rand_float", "rand_choice", "seed", "shuffle"];

/// v0.104.6 D171：模块对象（`Value::Builtin`）的**全部方法名**。
pub fn module_method_names(module: &str) -> Vec<&'static str> {
    if module == "random" {
        return RANDOM_METHODS.to_vec();
    }
    module_groups(module)
        .map(|gs| gs.iter().flat_map(|g| g.names.iter().copied()).collect())
        .unwrap_or_default()
}

/// v0.104.6 D69：**模块对象**的方法签名，按**模块名**索引。
///
/// 与 [`method_signature`] 的区别：后者按 `Type` 索引（`Type::BuiltinModule`
/// 分支转调本表），本表按**模块名**索引 —— `infer_var` 把模块裸名解析成
/// `Type::BuiltinModule(name)`（`random` 为 `Type::RandomModule`），
/// 模块方法调用的返回类型即由此表给出。
///
/// 形参一律写 `Any`：**本表只负责给出结果类型**，不收紧实参（收紧实参需要
/// 与运行期 `call_*_method` 的逐分支校验逐条对齐，收益与风险不成比例）。
/// `self` 保留在首位，与 `method_signature` 的调用约定一致
/// （`infer_method_call` 用 `params.len() - 1` 算 user arity）。
///
/// 覆盖范围刻意保守：只登记**运行期返回类型确定且已被逐条核对**的模块。
/// 其余模块宁可继续返回 TypeVar，也不要写一个没核对过的签名 —— 那会把
/// 「不检查」换成「检查错」。
///
/// 接收者是**模块裸名**（如 `math`），不是 `Value` —— 本函数同时驱动
/// arity 与返回类型**两条路**。
///
/// D293：实现从「`match module` → `match group_of(GROUPS, method)` →
/// `Some(N) => 签名`」压平成一次线性查找，返回值逐字段与 D172 等价
/// （等价性判据见 `tests/module_method_groups_single_table.rs`）。
///
/// 找不到时返回 `None`：调用方据此把结果类型留给 `TypeVar`（不检查），
/// **而不是**报「未知方法」—— 后者由运行期的 `unknown method` 负责。
pub fn module_method_signature(module: &str, method: &str) -> Option<Signature> {
    module_groups(module)?
        .iter()
        .find(|g| g.names.contains(&method))
        .map(|g| g.signature())
}

pub fn lookup_builtin(name: &str) -> Option<Signature> {
    builtin_signatures()
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, s)| s)
}
