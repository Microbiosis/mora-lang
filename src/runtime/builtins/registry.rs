//! Runtime behavior tests for builtin dispatch and neutral metadata consumption.

#[cfg(test)]
mod tests {

    use crate::runtime::value::Value;
    use crate::runtime::vm::execute_named;

    #[test]
    fn merge_with_builtin_sets_per_key_strategy() {
        let mut core = crate::test_support::pipeline::runtime();
        execute_named(
            "merge_with",
            vec![
                Value::String("x".to_string()),
                Value::String("grow_only_set".to_string()),
            ],
            &mut core,
        )
        .expect("merge_with should succeed");
        let strategies = core.environment.merge_strategies().expect("strategies set");
        assert_eq!(
            strategies.get("x"),
            Some(&crate::common::builtins::MergeStrategy::GrowOnlySet)
        );
    }

    #[test]
    fn merge_with_accumulates_multiple_keys() {
        let mut core = crate::test_support::pipeline::runtime();
        for (k, s) in [
            ("a", "append"),
            ("b", "add"),
            ("c", "dict_union"),
            ("d", "lww"),
        ] {
            execute_named(
                "merge_with",
                vec![Value::String(k.to_string()), Value::String(s.to_string())],
                &mut core,
            )
            .expect("merge_with should succeed");
        }
        let strategies = core.environment.merge_strategies().expect("strategies set");
        assert_eq!(strategies.len(), 4, "多次调用应累积 per-key 策略");
        assert_eq!(
            strategies.get("a"),
            Some(&crate::common::builtins::MergeStrategy::Append)
        );
        assert_eq!(
            strategies.get("b"),
            Some(&crate::common::builtins::MergeStrategy::Add)
        );
    }

    #[test]
    fn merge_with_unknown_strategy_errors() {
        let mut core = crate::test_support::pipeline::runtime();
        let err = execute_named(
            "merge_with",
            vec![
                Value::String("x".to_string()),
                Value::String("bogus".to_string()),
            ],
            &mut core,
        )
        .unwrap_err();
        assert!(err.to_string().contains("unknown strategy"), "got: {}", err);
    }

    #[test]
    fn testcase_instrumented_branches_reachable() {
        let mut core = crate::test_support::pipeline::runtime();
        let n = execute_named("len", vec![Value::List(vec![].into())], &mut core).unwrap();
        assert_eq!(n, Value::Int(0));
        let n = execute_named("len", vec![Value::String("ab".into())], &mut core).unwrap();
        assert_eq!(n, Value::Int(2));
        let n = execute_named("len", vec![Value::Dict(Default::default())], &mut core).unwrap();
        assert_eq!(n, Value::Int(0));
        execute_named(
            "merge_with",
            vec![Value::String("k".into()), Value::String("append".into())],
            &mut core,
        )
        .expect("merge_with should succeed");
    }

    /// BuiltinKind::from_name 覆盖检查 —— 内建自由函数名与模块前缀全可查，
    /// 未登记名返回 None（fallback）。
    #[test]
    fn builtin_kind_from_name_coverage() {
        use crate::common::builtins::BuiltinKind;
        for (name, kind) in [
            ("print", BuiltinKind::Print),
            ("range", BuiltinKind::Range),
            ("len", BuiltinKind::Len),
            ("file.read_text", BuiltinKind::File),
            ("json.parse", BuiltinKind::Json),
            ("exec.parallel", BuiltinKind::Exec),
            ("math.sin", BuiltinKind::Math),
            ("stats.mean", BuiltinKind::Stats),
            ("linalg.dot", BuiltinKind::Linalg),
            ("random.rand", BuiltinKind::Random),
        ] {
            assert_eq!(
                BuiltinKind::from_name(name),
                Some(kind),
                "from_name({name})"
            );
        }
        assert_eq!(BuiltinKind::from_name("no_such_fn"), None, "未登记应 None");
    }
}
