//! Runtime behavior tests for builtin dispatch and neutral metadata consumption.

#[cfg(test)]
mod tests {

    use crate::runtime::value::Value;
    use crate::runtime::vm::execute_named;

    #[test]
    fn legacy_merge_with_builtin_is_not_registered() {
        let mut core = crate::test_support::pipeline::runtime();
        let err = execute_named(
            "merge_with",
            vec![
                Value::String("x".to_string()),
                Value::String("grow_only_set".to_string()),
            ],
            &mut core,
        )
        .expect_err("retired merge_with must not resolve");
        assert!(err.to_string().contains("merge_with"), "got: {err}");
    }

    #[test]
    fn retired_functional_builtins_are_not_resolvable() {
        let mut core = crate::test_support::pipeline::runtime();
        for name in ["compose", "partial", "curry", "uncurry", "merge_with"] {
            let err = execute_named(name, vec![Value::Int(1)], &mut core)
                .expect_err("retired functional builtin must not resolve");
            assert!(err.to_string().contains(name), "{name}: {err}");
        }
    }

    #[test]
    fn cons_car_cdr_are_resolved_on_list_values() {
        let mut core = crate::test_support::pipeline::runtime();
        let cell = execute_named(
            "cons",
            vec![
                Value::Int(1),
                Value::List(vec![Value::Int(2), Value::Int(3)].into()),
            ],
            &mut core,
        )
        .expect("cons on list");
        assert_eq!(
            cell,
            Value::List(vec![Value::Int(1), Value::Int(2), Value::Int(3)].into())
        );
        assert_eq!(
            execute_named("car", vec![cell.clone()], &mut core).expect("car"),
            Value::Int(1)
        );
        assert_eq!(
            execute_named("cdr", vec![cell], &mut core).expect("cdr"),
            Value::List(vec![Value::Int(2), Value::Int(3)].into())
        );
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
        let cell = execute_named(
            "cons",
            vec![Value::Int(1), Value::List(vec![Value::Int(2)].into())],
            &mut core,
        )
        .expect("cons should succeed");
        assert_eq!(cell, Value::List(vec![Value::Int(1), Value::Int(2)].into()));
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
