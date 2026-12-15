//! `ext_methods` 的单元测试：覆盖十种容器/运行时接收者、七个模块命名空间、
//! 未知返回 `None`、`known_modules` 的内容与顺序、大小写敏感，
//! 以及本表与 `dispatch` 签名表在已登记项上的一致性。

use super::{ext_method_type, known_modules, module_method_type};
use crate::common::types::{Type, TypeVarId};
use crate::typeck::methods;
use crate::typeck::solver::HMInference;

fn result(ok: Type, err: Type) -> Type {
    Type::Result_(Box::new(ok), Box::new(err))
}

fn channel(elem: Type) -> Type {
    Type::Channel(Box::new(elem))
}

fn task_handle(result_ty: Type) -> Type {
    Type::TaskHandle(Box::new(result_ty))
}

fn list(elem: Type) -> Type {
    Type::List(Box::new(elem))
}

fn dict(key: Type, value: Type) -> Type {
    Type::Dict(Box::new(key), Box::new(value))
}

fn union_nil(ty: Type) -> Type {
    Type::Union(vec![ty, Type::Nil])
}

fn profiler_events_expected() -> Type {
    list(dict(
        Type::String,
        Type::Union(vec![
            Type::String,
            Type::Int,
            Type::Float,
            dict(Type::String, Type::String),
        ]),
    ))
}

fn cost_report_expected() -> Type {
    dict(
        Type::String,
        Type::Union(vec![
            Type::Int,
            Type::Float,
            Type::String,
            list(dict(
                Type::String,
                Type::Union(vec![Type::Int, Type::Float, Type::String]),
            )),
        ]),
    )
}

fn run_profiled_expected() -> Type {
    dict(
        Type::String,
        Type::Union(vec![
            Type::DynTensor,
            Type::Int,
            Type::Float,
            Type::String,
            profiler_events_expected(),
        ]),
    )
}

fn profiler_summary_expected() -> Type {
    dict(
        Type::String,
        Type::Union(vec![
            Type::Int,
            Type::Bool,
            Type::Float,
            Type::String,
            dict(Type::String, Type::Int),
            dict(Type::String, Type::Float),
        ]),
    )
}

fn ext(receiver: &Type, method: &str) -> Option<Type> {
    ext_method_type(receiver, method, &mut HMInference::new())
}

fn modm(module: &str, method: &str) -> Option<Type> {
    module_method_type(module, method)
}

#[test]
fn result_methods_use_both_type_parameters() {
    let r = result(Type::Int, Type::String);
    assert_eq!(ext(&r, "is_ok"), Some(Type::Bool));
    assert_eq!(ext(&r, "is_err"), Some(Type::Bool));
    assert_eq!(ext(&r, "unwrap"), Some(Type::Int));
    assert_eq!(ext(&r, "unwrap_or"), Some(Type::Int));
    assert_eq!(ext(&r, "unwrap_err"), Some(Type::String));
    assert_eq!(ext(&r, "ok"), Some(union_nil(Type::Int)));
    assert_eq!(ext(&r, "err"), Some(union_nil(Type::String)));

    // 返回类型随接收者类型参数变化，不是固定类型。
    let nested = result(list(Type::Float), dict(Type::String, Type::Any));
    assert_eq!(ext(&nested, "unwrap"), Some(list(Type::Float)));
    assert_eq!(
        ext(&nested, "unwrap_err"),
        Some(dict(Type::String, Type::Any))
    );
    assert_eq!(ext(&nested, "ok"), Some(union_nil(list(Type::Float))));
}

#[test]
fn channel_methods_use_element_type() {
    let c = channel(Type::String);
    assert_eq!(ext(&c, "send"), Some(Type::Nil));
    assert_eq!(ext(&c, "try_send"), Some(Type::Bool));
    assert_eq!(ext(&c, "send_ctx"), Some(Type::Nil));
    assert_eq!(ext(&c, "recv"), Some(Type::String));
    assert_eq!(ext(&c, "try_recv"), Some(union_nil(Type::String)));
    assert_eq!(ext(&c, "recv_ctx"), Some(Type::String));
    assert_eq!(ext(&c, "close"), Some(Type::Nil));
    assert_eq!(ext(&c, "is_closed"), Some(Type::Bool));
    assert_eq!(ext(&c, "len"), Some(Type::Int));
    assert_eq!(ext(&c, "capacity"), Some(Type::Int));

    let nested = channel(list(Type::Int));
    assert_eq!(ext(&nested, "recv"), Some(list(Type::Int)));
    assert_eq!(ext(&nested, "try_recv"), Some(union_nil(list(Type::Int))));
}

#[test]
fn task_handle_methods_use_result_type() {
    let h = task_handle(Type::Float);
    assert_eq!(ext(&h, "join"), Some(Type::Float));
    assert_eq!(ext(&h, "abort"), Some(Type::Nil));
    assert_eq!(ext(&h, "is_done"), Some(Type::Bool));
    assert_eq!(ext(&h, "context"), Some(Type::Context));

    let tensor_handle = task_handle(Type::any_tensor());
    assert_eq!(ext(&tensor_handle, "join"), Some(Type::any_tensor()));
}

#[test]
fn context_methods() {
    assert_eq!(ext(&Type::Context, "child"), Some(Type::Context));
    assert_eq!(ext(&Type::Context, "with_timeout"), Some(Type::Context));
    assert_eq!(ext(&Type::Context, "cancel"), Some(Type::Nil));
    assert_eq!(ext(&Type::Context, "is_cancelled"), Some(Type::Bool));
    assert_eq!(
        ext(&Type::Context, "spawn"),
        Some(task_handle(Type::TypeVar(TypeVarId::Meta(0)))),
        "Context.spawn 的签名投影是新鲜结果类型变量的 task_handle<T>"
    );
}

#[test]
fn checked_path_methods() {
    let p = Type::CheckedPath;
    for method in [
        "as_str",
        "to_str",
        "basename",
        "dirname",
        "extname",
        "read_text",
    ] {
        assert_eq!(ext(&p, method), Some(Type::String), "CheckedPath.{method}");
    }
    assert_eq!(ext(&p, "join"), Some(Type::CheckedPath));
    for method in ["exists", "is_file", "is_dir"] {
        assert_eq!(ext(&p, method), Some(Type::Bool), "CheckedPath.{method}");
    }
    assert_eq!(ext(&p, "size"), Some(Type::Float));
    assert_eq!(ext(&p, "list"), Some(list(Type::String)));
    for method in ["mkdir", "mkdir_all", "remove", "remove_all", "touch"] {
        assert_eq!(ext(&p, method), Some(Type::Nil), "CheckedPath.{method}");
    }
    for method in ["write_text", "append_text", "write_bytes"] {
        assert_eq!(ext(&p, method), Some(Type::Nil), "CheckedPath.{method}");
    }
    assert_eq!(ext(&p, "read_bytes"), Some(Type::Bytes));
    assert_eq!(ext(&p, "read_bytes_range"), Some(Type::Bytes));
}

#[test]
fn process_group_methods() {
    let pg = Type::ProcessGroup;
    assert_eq!(ext(&pg, "rank"), Some(Type::Int));
    assert_eq!(ext(&pg, "world_size"), Some(Type::Int));
    assert_eq!(ext(&pg, "backend"), Some(Type::String));
    assert_eq!(ext(&pg, "ranks"), Some(list(Type::ProcessGroup)));
    for method in [
        "all_reduce",
        "reduce_scatter",
        "recv",
        "all_gather",
        "broadcast",
    ] {
        assert_eq!(
            ext(&pg, method),
            Some(Type::any_tensor()),
            "ProcessGroup.{method}"
        );
    }
    assert_eq!(
        ext(&pg, "all_reduce_async"),
        Some(task_handle(Type::any_tensor()))
    );
    assert_eq!(ext(&pg, "send"), Some(Type::Nil));
    assert_eq!(ext(&pg, "split"), Some(Type::ProcessGroup));
    assert_eq!(ext(&pg, "barrier"), Some(Type::Nil));
    assert_eq!(ext(&pg, "stats"), Some(dict(Type::String, Type::Int)));
}

#[test]
fn compute_dag_methods() {
    let dag = Type::ComputeDag;
    for method in [
        "fuse",
        "compile",
        "vjp",
        "grad",
        "jvp",
        "autodiff",
        "autodiff_checkpointed",
        "checkpoint",
    ] {
        assert_eq!(
            ext(&dag, method),
            Some(Type::ComputeDag),
            "ComputeDag.{method}"
        );
    }
    assert_eq!(ext(&dag, "run"), Some(Type::any_tensor()));
    assert_eq!(ext(&dag, "run_multi"), Some(list(Type::any_tensor())));
    assert_eq!(ext(&dag, "run_profiled"), Some(run_profiled_expected()));
    for method in ["node_count", "fused_count", "output_count"] {
        assert_eq!(ext(&dag, method), Some(Type::Int), "ComputeDag.{method}");
    }
    assert_eq!(ext(&dag, "is_fused"), Some(Type::Bool));
    assert_eq!(ext(&dag, "op_names"), Some(list(Type::String)));
    for method in ["to_dot", "cache_key"] {
        assert_eq!(ext(&dag, method), Some(Type::String), "ComputeDag.{method}");
    }
    for method in ["memory_plan", "cache_stats"] {
        assert_eq!(
            ext(&dag, method),
            Some(dict(Type::String, Type::Int)),
            "ComputeDag.{method}"
        );
    }
    assert_eq!(ext(&dag, "cost_report"), Some(cost_report_expected()));
    assert_eq!(
        ext(&dag, "backend_info"),
        Some(dict(Type::String, Type::String))
    );
}

#[test]
fn kv_allocator_methods() {
    let kv = Type::KVAllocator;
    assert_eq!(ext(&kv, "alloc_seq"), Some(Type::Bool));
    for method in [
        "set_priority",
        "set_quota",
        "on_watermark",
        "clear_watermarks",
        "write_kv",
    ] {
        assert_eq!(ext(&kv, method), Some(Type::Nil), "KVAllocator.{method}");
    }
    for method in ["append_tokens", "fork_seq"] {
        assert_eq!(
            ext(&kv, method),
            Some(list(Type::Int)),
            "KVAllocator.{method}"
        );
    }
    assert_eq!(ext(&kv, "read_kv"), Some(list(Type::any_tensor())));
    for method in ["free_seq", "seq_tokens", "seq_priority"] {
        assert_eq!(ext(&kv, method), Some(Type::Int), "KVAllocator.{method}");
    }
    assert_eq!(ext(&kv, "seq_pages"), Some(list(Type::Int)));
    assert_eq!(ext(&kv, "evict_preempt"), Some(Type::Int));
    assert_eq!(ext(&kv, "reclaim_for"), Some(list(Type::Int)));
    assert_eq!(ext(&kv, "swap_out"), Some(Type::Int));
    assert_eq!(ext(&kv, "swap_in"), Some(list(Type::Int)));
    assert_eq!(ext(&kv, "is_swapped"), Some(Type::Bool));
    for method in ["cache_prefix", "match_prefix", "attach_prefix"] {
        assert_eq!(ext(&kv, method), Some(Type::Int), "KVAllocator.{method}");
    }
    for method in [
        "evict_lru",
        "free_pages",
        "used_pages",
        "total_pages",
        "bytes_used",
        "quota_bytes",
    ] {
        assert_eq!(ext(&kv, method), Some(Type::Int), "KVAllocator.{method}");
    }
    assert_eq!(ext(&kv, "utilization"), Some(Type::Float));
    assert_eq!(ext(&kv, "stats"), Some(dict(Type::String, Type::Int)));
}

#[test]
fn memory_pool_methods() {
    let pool = Type::MemoryPool;
    for method in ["alloc", "zeros", "full"] {
        assert_eq!(
            ext(&pool, method),
            Some(Type::any_tensor()),
            "MemoryPool.{method}"
        );
    }
    assert_eq!(ext(&pool, "release"), Some(Type::Int));
    for method in ["set_quota", "on_watermark", "clear_watermarks"] {
        assert_eq!(ext(&pool, method), Some(Type::Nil), "MemoryPool.{method}");
    }
    for method in ["trim", "active_bytes", "cached_bytes", "max_bytes"] {
        assert_eq!(ext(&pool, method), Some(Type::Int), "MemoryPool.{method}");
    }
    assert_eq!(ext(&pool, "utilization"), Some(Type::Float));
    assert_eq!(ext(&pool, "stats"), Some(dict(Type::String, Type::Int)));
}

#[test]
fn trace_profiler_methods() {
    let prof = Type::TraceProfiler;
    for method in ["start", "stop", "clear", "record"] {
        assert_eq!(
            ext(&prof, method),
            Some(Type::Nil),
            "TraceProfiler.{method}"
        );
    }
    assert_eq!(ext(&prof, "is_active"), Some(Type::Bool));
    assert_eq!(ext(&prof, "now_ns"), Some(Type::Int));
    assert_eq!(ext(&prof, "events"), Some(profiler_events_expected()));
    assert_eq!(ext(&prof, "summary"), Some(profiler_summary_expected()));
    assert_eq!(ext(&prof, "to_chrome_json"), Some(Type::String));
}

#[test]
fn json_module_methods() {
    assert_eq!(modm("json", "stringify"), Some(Type::String));
    // parse 的结果由输入文本决定，已登记的签名只能给 any。
    assert_eq!(modm("json", "parse"), Some(Type::Any));
}

#[test]
fn file_module_methods() {
    for method in [
        "read_text",
        "abs",
        "basename",
        "dirname",
        "extname",
        "cwd",
        "home_dir",
        "os_name",
        "arch",
        "join",
    ] {
        assert_eq!(modm("file", method), Some(Type::String), "file.{method}");
    }
    assert_eq!(modm("file", "is_confined"), Some(Type::Bool));
    assert_eq!(modm("file", "check_path"), Some(Type::CheckedPath));
    assert_eq!(
        modm("file", "env"),
        Some(union_nil(Type::String)),
        "file.env 返回 string | nil"
    );
    assert_eq!(modm("file", "size"), Some(Type::Float));
    assert_eq!(modm("file", "list"), Some(list(Type::String)));
    for method in ["exists", "is_file", "is_dir"] {
        assert_eq!(modm("file", method), Some(Type::Bool), "file.{method}");
    }
    for method in [
        "mkdir",
        "mkdir_all",
        "remove",
        "remove_all",
        "touch",
        "chdir",
    ] {
        assert_eq!(modm("file", method), Some(Type::Nil), "file.{method}");
    }
    for method in ["write_text", "append_text", "write_bytes", "rename", "copy"] {
        assert_eq!(modm("file", method), Some(Type::Nil), "file.{method}");
    }
    for method in ["read_bytes", "read_bytes_range"] {
        assert_eq!(modm("file", method), Some(Type::Bytes), "file.{method}");
    }
}

#[test]
fn math_module_methods() {
    for constant in ["PI", "E", "TAU", "INF", "NAN"] {
        assert_eq!(modm("math", constant), Some(Type::Float), "math.{constant}");
    }
    for method in [
        "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh", "exp", "log", "log2",
        "log10", "log1p", "sqrt", "cbrt", "fract", "pow", "hypot", "atan2",
    ] {
        assert_eq!(modm("math", method), Some(Type::Float), "math.{method}");
    }
    // 保持数值类型的方法登记为 int | float，实参类型精化由 hm 负责。
    for method in ["abs", "sign", "floor", "ceil", "round", "trunc"] {
        assert_eq!(
            modm("math", method),
            Some(Type::Union(vec![Type::Int, Type::Float])),
            "math.{method}"
        );
    }
    for method in ["is_nan", "is_inf", "is_finite"] {
        assert_eq!(modm("math", method), Some(Type::Bool), "math.{method}");
    }
}

#[test]
fn stats_module_methods() {
    for method in [
        "sum", "mean", "median", "var", "stddev", "min", "max", "quantile", "corr", "cov",
    ] {
        assert_eq!(modm("stats", method), Some(Type::Float), "stats.{method}");
    }
    assert_eq!(
        modm("stats", "histogram"),
        Some(list(dict(Type::String, Type::Float)))
    );
}

#[test]
fn linalg_module_methods() {
    for method in ["transpose", "matmul"] {
        assert_eq!(
            modm("linalg", method),
            Some(list(list(Type::Float))),
            "linalg.{method}"
        );
    }
    assert_eq!(modm("linalg", "cross"), Some(list(Type::Float)));
    for method in ["dot", "norm"] {
        assert_eq!(modm("linalg", method), Some(Type::Float), "linalg.{method}");
    }
}

#[test]
fn exec_module_methods() {
    assert_eq!(
        modm("exec", "parallel"),
        Some(list(dict(Type::String, Type::Any)))
    );
}

#[test]
fn random_module_methods() {
    // 返回类型来自 hm 的 ambient 效果签名表。
    assert_eq!(modm("random", "random"), Some(Type::Float));
    assert_eq!(modm("random", "rand_int"), Some(Type::Int));
    assert_eq!(modm("random", "rand_float"), Some(Type::Float));
    assert_eq!(modm("random", "rand_choice"), Some(Type::Any));
    assert_eq!(modm("random", "seed"), Some(Type::Nil));
    assert_eq!(modm("random", "shuffle"), Some(list(Type::Any)));
}

#[test]
fn unknown_methods_are_none() {
    let receivers = [
        result(Type::Int, Type::String),
        channel(Type::Int),
        task_handle(Type::Int),
        Type::Context,
        Type::CheckedPath,
        Type::ProcessGroup,
        Type::ComputeDag,
        Type::KVAllocator,
        Type::MemoryPool,
        Type::TraceProfiler,
    ];
    for receiver in &receivers {
        for method in ["no_such_method", "Unwrap", "SEND", "Len_", "Stats2"] {
            assert_eq!(
                ext(receiver, method),
                None,
                "{receiver:?}.{method} 不应被登记"
            );
        }
    }
}

#[test]
fn unknown_receivers_are_none() {
    // 四类内置接收者由 builtin_methods 负责；模块类型由 module_method_type 负责。
    let receivers = [
        Type::String,
        Type::Int,
        Type::Bool,
        Type::Nil,
        Type::Any,
        list(Type::Int),
        dict(Type::String, Type::Int),
        Type::any_tensor(),
        Type::BuiltinModule("json".to_string()),
        Type::RandomModule,
    ];
    for receiver in &receivers {
        for method in ["unwrap", "recv", "stringify", "len"] {
            assert_eq!(
                ext(receiver, method),
                None,
                "{receiver:?}.{method} 不在本表覆盖范围内"
            );
        }
    }
}

#[test]
fn unknown_module_or_method_is_none() {
    assert_eq!(modm("os", "getenv"), None);
    assert_eq!(modm("", "stringify"), None);
    assert_eq!(modm("json", "no_such_method"), None);
    assert_eq!(modm("file", "read_json"), None);
    assert_eq!(modm("math", "no_such_method"), None);
    assert_eq!(modm("random", "rand_bytes"), None);
}

#[test]
fn lookups_are_case_sensitive() {
    // 模块名大小写敏感。
    assert_eq!(modm("JSON", "stringify"), None);
    assert_eq!(modm("Math", "sin"), None);
    assert_eq!(modm("File", "cwd"), None);
    // 方法名大小写敏感。
    assert_eq!(modm("json", "Stringify"), None);
    assert_eq!(modm("json", "Parse"), None);
    assert_eq!(modm("math", "pi"), None);
    assert_eq!(modm("math", "Sin"), None);
    assert_eq!(modm("random", "Rand_Int"), None);
    // 接收者方法名大小写敏感。
    assert_eq!(ext(&Type::Context, "Child"), None);
    assert_eq!(ext(&channel(Type::Int), "Send"), None);
    assert_eq!(ext(&Type::TraceProfiler, "NOW_NS"), None);
    // 正确大小写仍然可查。
    assert_eq!(modm("math", "PI"), Some(Type::Float));
    assert_eq!(ext(&Type::Context, "child"), Some(Type::Context));
}

#[test]
fn known_modules_is_exact_and_ordered() {
    assert_eq!(
        known_modules(),
        vec!["json", "file", "math", "stats", "linalg", "exec", "random"]
    );
    // 每个已声明的模块至少有一个已登记方法。
    for (module_name, method) in [
        ("json", "stringify"),
        ("file", "read_text"),
        ("math", "sin"),
        ("stats", "sum"),
        ("linalg", "dot"),
        ("exec", "parallel"),
        ("random", "random"),
    ] {
        assert!(
            known_modules().contains(&module_name),
            "{module_name} 应出现在 known_modules 中"
        );
        assert!(
            modm(module_name, method).is_some(),
            "{module_name}.{method} 应已登记"
        );
    }
}

const RESULT_METHODS: &[&str] = &[
    "is_ok",
    "is_err",
    "unwrap",
    "unwrap_or",
    "unwrap_err",
    "ok",
    "err",
];

const CHANNEL_METHODS: &[&str] = &[
    "send",
    "try_send",
    "send_ctx",
    "recv",
    "try_recv",
    "recv_ctx",
    "close",
    "is_closed",
    "len",
    "capacity",
];

const TASK_HANDLE_METHODS: &[&str] = &["join", "abort", "is_done", "context"];

const CONTEXT_METHODS: &[&str] = &["child", "with_timeout", "cancel", "is_cancelled", "spawn"];

const CHECKED_PATH_METHODS: &[&str] = &[
    "as_str",
    "to_str",
    "basename",
    "dirname",
    "extname",
    "read_text",
    "read_bytes",
    "read_bytes_range",
    "join",
    "exists",
    "is_file",
    "is_dir",
    "size",
    "list",
    "mkdir",
    "mkdir_all",
    "remove",
    "remove_all",
    "touch",
    "write_text",
    "append_text",
    "write_bytes",
];

const PROCESS_GROUP_METHODS: &[&str] = &[
    "rank",
    "world_size",
    "backend",
    "ranks",
    "all_reduce",
    "reduce_scatter",
    "recv",
    "all_gather",
    "broadcast",
    "all_reduce_async",
    "send",
    "split",
    "barrier",
    "stats",
];

const COMPUTE_DAG_METHODS: &[&str] = &[
    "fuse",
    "compile",
    "vjp",
    "grad",
    "jvp",
    "autodiff",
    "autodiff_checkpointed",
    "checkpoint",
    "run",
    "run_multi",
    "run_profiled",
    "node_count",
    "fused_count",
    "output_count",
    "is_fused",
    "op_names",
    "to_dot",
    "cache_key",
    "memory_plan",
    "cache_stats",
    "cost_report",
    "backend_info",
];

const KV_ALLOCATOR_METHODS: &[&str] = &[
    "alloc_seq",
    "set_priority",
    "set_quota",
    "on_watermark",
    "clear_watermarks",
    "write_kv",
    "append_tokens",
    "fork_seq",
    "read_kv",
    "free_seq",
    "seq_tokens",
    "seq_priority",
    "seq_pages",
    "evict_preempt",
    "reclaim_for",
    "swap_out",
    "swap_in",
    "is_swapped",
    "cache_prefix",
    "match_prefix",
    "attach_prefix",
    "evict_lru",
    "free_pages",
    "used_pages",
    "total_pages",
    "bytes_used",
    "quota_bytes",
    "utilization",
    "stats",
];

const MEMORY_POOL_METHODS: &[&str] = &[
    "alloc",
    "zeros",
    "full",
    "release",
    "set_quota",
    "on_watermark",
    "clear_watermarks",
    "trim",
    "active_bytes",
    "cached_bytes",
    "max_bytes",
    "utilization",
    "stats",
];

const TRACE_PROFILER_METHODS: &[&str] = &[
    "start",
    "stop",
    "clear",
    "record",
    "is_active",
    "now_ns",
    "events",
    "summary",
    "to_chrome_json",
];

#[test]
fn container_table_matches_dispatch_signatures() {
    let probes: &[(Type, &[&str])] = &[
        (result(Type::Int, Type::String), RESULT_METHODS),
        (channel(Type::Int), CHANNEL_METHODS),
        (task_handle(Type::Int), TASK_HANDLE_METHODS),
        (Type::Context, CONTEXT_METHODS),
        (Type::CheckedPath, CHECKED_PATH_METHODS),
        (Type::ProcessGroup, PROCESS_GROUP_METHODS),
        (Type::ComputeDag, COMPUTE_DAG_METHODS),
        (Type::KVAllocator, KV_ALLOCATOR_METHODS),
        (Type::MemoryPool, MEMORY_POOL_METHODS),
        (Type::TraceProfiler, TRACE_PROFILER_METHODS),
    ];
    for (receiver, methods) in probes {
        for &method in *methods {
            let ours = ext(receiver, method);
            assert!(ours.is_some(), "{receiver:?}.{method} 应已登记");
            let knocked = methods::method_return_type(receiver, method);
            // 接线后 dispatch 可能把该接收者的分支移交给本表；
            // 已移交（dispatch 不再给出具体类型）时跳过比对。
            if matches!(knocked, Type::Unknown) {
                continue;
            }
            let dispatched = HMInference::new().instantiate_if_forall(&knocked);
            assert_eq!(
                ours,
                Some(dispatched),
                "{receiver:?}.{method} 与 dispatch 签名表不一致"
            );
        }
    }
}

const JSON_METHODS: &[&str] = &["stringify", "parse"];

const FILE_METHODS: &[&str] = &[
    "read_text",
    "read_bytes",
    "read_bytes_range",
    "abs",
    "basename",
    "dirname",
    "extname",
    "cwd",
    "home_dir",
    "os_name",
    "arch",
    "join",
    "is_confined",
    "check_path",
    "env",
    "size",
    "list",
    "exists",
    "is_file",
    "is_dir",
    "mkdir",
    "mkdir_all",
    "remove",
    "remove_all",
    "touch",
    "chdir",
    "write_text",
    "append_text",
    "write_bytes",
    "rename",
    "copy",
];

const MATH_METHODS: &[&str] = &[
    "PI",
    "E",
    "TAU",
    "INF",
    "NAN",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "sinh",
    "cosh",
    "tanh",
    "exp",
    "log",
    "log2",
    "log10",
    "log1p",
    "sqrt",
    "cbrt",
    "fract",
    "pow",
    "hypot",
    "atan2",
    "abs",
    "sign",
    "floor",
    "ceil",
    "round",
    "trunc",
    "is_nan",
    "is_inf",
    "is_finite",
];

const STATS_METHODS: &[&str] = &[
    "sum",
    "mean",
    "median",
    "var",
    "stddev",
    "min",
    "max",
    "quantile",
    "corr",
    "cov",
    "histogram",
];

const LINALG_METHODS: &[&str] = &["transpose", "matmul", "cross", "dot", "norm"];

const EXEC_METHODS: &[&str] = &["parallel"];

#[test]
fn module_table_matches_dispatch_signatures() {
    let probes: &[(&str, &[&str])] = &[
        ("json", JSON_METHODS),
        ("file", FILE_METHODS),
        ("math", MATH_METHODS),
        ("stats", STATS_METHODS),
        ("linalg", LINALG_METHODS),
        ("exec", EXEC_METHODS),
    ];
    for (module_name, methods) in probes {
        for &method in *methods {
            let ours = modm(module_name, method);
            assert!(ours.is_some(), "{module_name}.{method} 应已登记");
            // 接线后 dispatch 的模块方法组表可能移交本表；没有对应签名时跳过比对。
            if let Some(sig) = crate::common::builtins::module_method_signature(module_name, method)
            {
                assert_eq!(
                    ours,
                    Some(sig.return_type),
                    "{module_name}.{method} 与 dispatch 模块签名表不一致"
                );
            }
        }
    }
}
