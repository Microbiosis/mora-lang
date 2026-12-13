//! Contract tests for neutral builtin metadata shared by runtime, MIR, typeck, and LSP.

use mora::common::builtins::{
    BuiltinKind, MODULE_OBJECTS, MergeStrategy, RUNTIME_BUILTIN_NAMES, Signature,
    builtin_signatures, lookup_builtin, module_method_names, module_method_signature,
};
use mora::common::types::Type;

#[test]
fn builtin_kind_lookup_preserves_free_names_module_prefixes_and_display() {
    for (name, expected) in [
        ("print", BuiltinKind::Print),
        ("range", BuiltinKind::Range),
        ("len", BuiltinKind::Len),
        ("tail", BuiltinKind::Tail),
        ("file.read_text", BuiltinKind::File),
        ("json.parse", BuiltinKind::Json),
        ("exec.parallel", BuiltinKind::Exec),
        ("math.sin", BuiltinKind::Math),
        ("stats.mean", BuiltinKind::Stats),
        ("linalg.dot", BuiltinKind::Linalg),
        ("random.rand", BuiltinKind::Random),
    ] {
        assert_eq!(BuiltinKind::from_name(name), Some(expected), "{name}");
    }
    assert_eq!(BuiltinKind::from_name("no_such_fn"), None);
    assert_eq!(BuiltinKind::Exec.to_string(), "Exec::new");
    assert_eq!(BuiltinKind::FreeFn("custom").to_string(), "custom");
}

#[test]
fn module_objects_preserve_registration_order_and_lookup() {
    let expected = [
        ("json", BuiltinKind::Json),
        ("file", BuiltinKind::File),
        ("exec", BuiltinKind::Exec),
        ("math", BuiltinKind::Math),
        ("stats", BuiltinKind::Stats),
        ("linalg", BuiltinKind::Linalg),
        ("random", BuiltinKind::Random),
    ];
    assert_eq!(MODULE_OBJECTS, expected);
    for (name, expected_kind) in expected {
        assert_eq!(
            MODULE_OBJECTS
                .iter()
                .find(|(registered, _)| *registered == name)
                .map(|(_, kind)| *kind),
            Some(expected_kind),
            "{name}"
        );
    }
    for (name, expected_kind) in MODULE_OBJECTS {
        assert_eq!(BuiltinKind::from_name(name), Some(*expected_kind), "{name}");
    }
}

#[test]
fn merge_strategy_parsing_preserves_aliases_and_rejects_unknown_names() {
    for (name, expected) in [
        ("lww", MergeStrategy::LastWriteWins),
        ("last_write_wins", MergeStrategy::LastWriteWins),
        ("append", MergeStrategy::Append),
        ("add", MergeStrategy::Add),
        ("dict_union", MergeStrategy::DictUnion),
        ("grow_only_set", MergeStrategy::GrowOnlySet),
    ] {
        assert_eq!(MergeStrategy::from_name(name), Some(expected), "{name}");
    }
    for name in ["", "Append", "grow-only-set", "unknown"] {
        assert_eq!(MergeStrategy::from_name(name), None, "{name}");
    }
}

#[test]
fn builtin_signature_lookup_preserves_order_and_representative_signatures() {
    let expected_names = [
        "compose",
        "partial",
        "merge_with",
        "assert",
        "assert_eq",
        "print",
        "range",
        "len",
        "str",
        "int",
        "float",
        "bool",
        "bytes",
        "bytes_concat",
        "bytes_from_hex",
        "try_bytes_from_hex",
        "channel",
        "context",
        "sleep",
        "tcp_listen",
        "tcp_connect",
        "tls_listen",
        "tls_connect",
        "tensor",
        "grad",
        "value_and_grad",
        "jvp",
        "trace_dag",
        "trace_value_and_grad_dag",
        "kv_allocator",
        "memory_pool",
        "process_group",
        "tcp_process_group",
        "profiler",
        "fbip_stats",
        "fbip_reset_stats",
        "Ok",
        "Err",
        "try_call",
        "math",
        "stats",
        "linalg",
    ];
    let signatures = builtin_signatures();
    assert_eq!(
        signatures
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        expected_names
    );

    assert_eq!(
        lookup_builtin("print"),
        Some(Signature::variadic(
            vec![("x".to_string(), Type::Any)],
            Type::Nil,
        ))
    );
    assert_eq!(
        lookup_builtin("range"),
        Some(Signature::with_min_arity(
            vec![
                (
                    "start".to_string(),
                    Type::Union(vec![Type::Int, Type::Float])
                ),
                ("end".to_string(), Type::Union(vec![Type::Int, Type::Float])),
                (
                    "step".to_string(),
                    Type::Union(vec![Type::Int, Type::Float])
                ),
            ],
            1,
            Type::List(Box::new(Type::Int)),
        ))
    );
    assert_eq!(
        lookup_builtin("bytes"),
        Some(Signature::with_min_arity(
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
        ))
    );
    assert_eq!(lookup_builtin("no_such_builtin"), None);
}

#[test]
fn runtime_builtin_names_preserve_registry_order() {
    assert_eq!(
        RUNTIME_BUILTIN_NAMES,
        &[
            "apply",
            "assert",
            "assert_eq",
            "atom",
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
            "deref",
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
            "swap",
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
        ]
    );
}

#[test]
fn typeck_module_registry_consumes_common_signatures() {
    for module in ["math", "json", "file", "exec", "stats", "linalg"] {
        for method in module_method_names(module) {
            let common = module_method_signature(module, method).expect("common signature");
            let typeck = mora::typeck::methods::method_signature(
                &Type::BuiltinModule(module.to_string()),
                method,
            )
            .expect("typeck signature");
            assert_eq!(typeck, common, "{module}.{method}");
        }
    }
}
