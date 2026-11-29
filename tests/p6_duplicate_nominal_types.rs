//! v0.113.0: 同名名义类型（`struct` / `enum` / `trait`）在类型检查期必须被拒绝。
//!
//! 依据：Mora 的名义类型共用单一符号命名空间（`imports.rs` 按裸名合并、`lower_typed`
//! 按裸名分配全局与结构体字段布局）。若同名声明静默后写覆盖，lowering 会按被覆盖后的
//! 布局生成代码 —— 属于 `docs/mora-spec.md` §3.6「装不下就报错，不静默降级」禁止的
//! 隐式语义。本测试集钉住该行为，防止回退。

fn typeck_messages(source: &str) -> Vec<String> {
    let (_, witnesses) =
        mora::test_support::pipeline::compile_and_opt(source, None).expect("parse + lower succeed");
    mora::test_support::pipeline::errors_of(&witnesses)
        .into_iter()
        .map(|e| e.message)
        .collect()
}

fn has_duplicate(messages: &[String]) -> bool {
    messages.iter().any(|m| m.contains("只能声明一次"))
}

#[test]
fn duplicate_struct_declaration_is_rejected() {
    let src = "struct P\n  x: int\nend\n\nstruct P\n  y: int\nend\n\nprint(1)\n";
    let msgs = typeck_messages(src);
    assert!(has_duplicate(&msgs), "同名 struct 必须报错，实际：{msgs:?}");
    assert!(
        msgs.iter().any(|m| m.contains("struct `P`")),
        "诊断需指名冲突的类型，实际：{msgs:?}"
    );
}

#[test]
fn duplicate_enum_declaration_is_rejected() {
    let src = "enum E\n  A(int)\nend\n\nenum E\n  B(string)\nend\n\nprint(1)\n";
    let msgs = typeck_messages(src);
    assert!(has_duplicate(&msgs), "同名 enum 必须报错，实际：{msgs:?}");
}

#[test]
fn duplicate_trait_declaration_is_rejected() {
    let src = "trait T\n  task f(self, x: int): int\nend\n\ntrait T\n  task g(self): int\nend\n\nprint(1)\n";
    let msgs = typeck_messages(src);
    assert!(has_duplicate(&msgs), "同名 trait 必须报错，实际：{msgs:?}");
}

#[test]
fn cross_kind_same_name_is_rejected() {
    // struct 与 enum 共用同一名义命名空间，跨种类同名同样必须拒绝。
    let src = "struct A\n  x: int\nend\n\nenum A\n  Yes(int)\nend\n\nprint(1)\n";
    let msgs = typeck_messages(src);
    assert!(has_duplicate(&msgs), "跨种类同名必须报错，实际：{msgs:?}");
}

#[test]
fn distinct_nominal_names_are_accepted() {
    let src = "struct A\n  x: int\nend\n\nenum B\n  Yes(int)\nend\n\ntrait C\n  task f(self): int\nend\n\nprint(1)\n";
    let msgs = typeck_messages(src);
    assert!(!has_duplicate(&msgs), "不同名不应报重名，实际：{msgs:?}");
}

#[test]
fn user_trait_may_override_builtin_operator_trait() {
    // 内置算子 trait 先注册；用户显式重声明属有意覆盖（见 hm::mod 内置注册注释），
    // 不得被判为重复声明，否则 `impl Add for Vec2` 的既有用法会全线失败。
    let src = "trait Add\n  task add(self, other: int): int\nend\n\nprint(1)\n";
    let msgs = typeck_messages(src);
    assert!(
        !has_duplicate(&msgs),
        "覆盖内置 trait 不应报重名，实际：{msgs:?}"
    );
}
