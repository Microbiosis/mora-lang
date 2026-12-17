//! M1-3 退役回归：compose / partial / curry / uncurry 已从 typeck 与运行时清退，
//! apply / car / cdr / cons 保留且按列表语义工作；旧有签名约束不再接受已清退内建。

/// **只跑类型检查**，不执行。
fn typeck(src: &str) -> Result<(), String> {
    let (_func, witnesses) = mora::test_support::pipeline::compile_and_opt(src, None)
        .map_err(|e| format!("COMPILE: {e}"))?;
    let errs = mora::test_support::pipeline::errors_of(&witnesses);
    if errs.is_empty() {
        Ok(())
    } else {
        let msgs: Vec<String> = errs.iter().map(|e| e.message.clone()).collect();
        Err(format!("TYPECK: {msgs:?}"))
    }
}

const F: &str = "fn(x) { x + 1 }";

/// compose / partial 已清退：无论标注如何都不得通过类型检查。
#[test]
fn compose_and_partial_are_rejected_as_unbound_builtins() {
    for (name, call) in [
        ("compose", format!("compose({F}, {F})")),
        ("partial", format!("partial({F}, 1)")),
    ] {
        for annot in ["String", "any"] {
            let src = format!("let v: {annot} = {call}\nprint(1)\n");
            assert!(
                typeck(&src).is_err(),
                "[{name}] 已清退内建不得通过 typeck: {src:?}"
            );
        }
    }
}

/// 已清退内建在任何实参个数下都必须被拒。
#[test]
fn compose_and_partial_are_rejected_at_every_arity() {
    for n in [1usize, 2, 3, 4, 6, 8] {
        let args: Vec<String> = (1..=n).map(|i| i.to_string()).collect();
        let joined = args.join(", ");
        for call in [format!("compose({joined})"), format!("partial({joined})")] {
            let src = format!("let v: any = {call}\nprint(1)\n");
            assert!(
                typeck(&src).is_err(),
                "已清退内建在 {n} 元调用下仍须被拒: {src:?}"
            );
        }
    }
}

/// `gensym()` 运行期**显式拒绝任何实参**（`if !args.is_empty() { return Err(…) }`），
/// 声明成零参与运行期一致 —— 多传一个就该被 typeck 拒。
#[test]
fn gensym_rejects_extra_arguments() {
    assert!(
        typeck("let v: String = gensym()\nprint(1)\n").is_ok(),
        "`gensym()` 零参必须放行"
    );
    assert!(
        typeck("let v: String = gensym(1)\nprint(1)\n").is_err(),
        "`gensym(1)` 必须被拒 —— 运行期 `args.is_empty()` 检查同样会拒"
    );
}

/// 旧 compose / partial 返回类型精确性测试改写为退役断言：两者不再有返回类型。
#[test]
fn compose_and_partial_never_typecheck_after_retirement() {
    for src in [
        "let v: String = compose(f, f)\nprint(1)\n",
        "let v: String = partial(f, 1)\nprint(1)\n",
    ] {
        assert!(typeck(src).is_err(), "已清退内建仍通过 typeck: {src:?}");
    }
}

/// apply / car / cdr / cons 必须照常可用。
#[test]
fn apply_and_cons_family_still_usable() {
    for src in [
        format!("print(apply({F}, [1]))\n"),
        "print(car(cons(1, [2])))\n".to_string(),
        "print(cdr(cons(1, [2])))\n".to_string(),
    ] {
        assert!(typeck(&src).is_ok(), "必须照常可用\n  src={src:?}");
    }
}

/// 对照组：cons 族的既有签名不得被本次改动波及。
#[test]
fn cons_family_unchanged() {
    assert!(
        typeck("let c: any = cons(1, nil)\nprint(1)\n").is_ok(),
        "`cons` 的既有签名不得被波及"
    );
    assert!(
        typeck("print(car(cons(1, nil)))\n").is_ok(),
        "`car(cons(...))` 不得被波及"
    );
}

/// **防「注册了签名就等于收紧了类型」**：保留内建仍不得收紧实参约束。
#[test]
fn new_signatures_do_not_tighten_argument_types() {
    for src in [
        "let v: any = apply(1, 2)\nprint(1)\n".to_string(),
        "let v: any = cons(1, 2)\nprint(1)\n".to_string(),
        "let v: any = car(1)\nprint(1)\n".to_string(),
    ] {
        assert!(
            typeck(&src).is_ok(),
            "保留内建不应收紧实参类型\n  src={src:?}"
        );
    }
}
