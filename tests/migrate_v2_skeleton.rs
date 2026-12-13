use mora::pipeline::migrate::{MigrationSpan, migrate_source};

#[test]
fn migrates_task_keyword() {
    assert_eq!(migrate_source("task f()\nend").unwrap(), "fn f() {\n}");
}

#[test]
fn migrates_import_keyword() {
    assert_eq!(migrate_source("import \"m\"").unwrap(), "mod \"m\"");
}

#[test]
fn migrates_export_keyword() {
    assert_eq!(
        migrate_source("export task f()\nend").unwrap(),
        "pub fn f() {\n}"
    );
}

#[test]
fn migrates_assign_to_place_assignment() {
    assert_eq!(migrate_source("assign x = 1").unwrap(), "x = 1");
    assert_eq!(migrate_source("assign x = spawn").unwrap(), "x = spawn");
    assert_eq!(migrate_source("assign x = select").unwrap(), "x = select");
    assert_eq!(migrate_source("assign x = unpack").unwrap(), "x = unpack");
}

#[test]
fn migrates_tag_attributes() {
    assert_eq!(
        migrate_source("x: int @tag(json=\"x\")").unwrap(),
        "x: int #[tag(json=\"x\")]"
    );
}

#[test]
fn migrates_line_comments() {
    assert_eq!(migrate_source("-- c").unwrap(), "// c");
}

#[test]
fn migrates_labels() {
    assert_eq!(
        migrate_source("outer: for x in xs\nend").unwrap(),
        "'outer: for x in xs {\n}"
    );
}

#[test]
fn migrates_for_block_delimiters() {
    assert_eq!(
        migrate_source("for x in xs\nend").unwrap(),
        "for x in xs {\n}"
    );
}

#[test]
fn unsupported_construct_returns_structured_diagnostic() {
    let source = "unsupported_syntax";
    let errors = migrate_source(source).unwrap_err();
    let diagnostic = errors
        .iter()
        .find(|diagnostic| diagnostic.old_span.start == 0)
        .expect("diagnostic for unsupported construct");

    assert_eq!(
        diagnostic.old_span,
        MigrationSpan {
            start: 0,
            end: source.len(),
        }
    );
    assert_eq!(
        diagnostic.new_span,
        MigrationSpan {
            start: 0,
            end: source.len(),
        }
    );
    assert!(!diagnostic.reason.trim().is_empty());
}

#[test]
fn diagnostic_spans_map_through_prior_edits() {
    let source = "import \"m\"\nunsupported_syntax";
    let unsupported = "unsupported_syntax";
    let old_start = source.find(unsupported).expect("unsupported construct");
    let errors = migrate_source(source).unwrap_err();
    let diagnostic = errors
        .iter()
        .find(|diagnostic| diagnostic.old_span.start == old_start)
        .expect("diagnostic after migrated import");

    assert_eq!(diagnostic.old_span.start, old_start);
    assert_eq!(diagnostic.old_span.end, old_start + unsupported.len());
    assert_eq!(
        diagnostic.new_span.start,
        old_start - "import".len() + "mod".len()
    );
    assert_eq!(
        diagnostic.new_span.end,
        diagnostic.new_span.start + unsupported.len()
    );
    assert!(diagnostic.reason.contains("unsupported"));
}

#[test]
fn migration_does_not_rewrite_string_or_comment_contents() {
    assert_eq!(
        migrate_source("-- task assign import\nimport \"task\"").unwrap(),
        "// task assign import\nmod \"task\""
    );
}

#[test]
fn rejects_malformed_task_header() {
    for source in ["task ???\nend", "task f(\nend", "task f() ???\nend"] {
        let errors = migrate_source(source).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|diagnostic| !diagnostic.reason.trim().is_empty()),
            "expected structured diagnostics for {source:?}"
        );
    }
}

#[test]
fn rejects_malformed_for_header() {
    for source in [
        "for x in xs ???\nend",
        "for x xs\nend",
        "for x in xs unsupported_syntax\nend",
    ] {
        let errors = migrate_source(source).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|diagnostic| !diagnostic.reason.trim().is_empty()),
            "expected structured diagnostics for {source:?}"
        );
    }
}

#[test]
fn rejects_unsupported_assignment_rhs_tokens() {
    for source in [
        "assign x = 1 unsupported_syntax",
        "assign x = 1 ???",
        "assign x = 1 +",
    ] {
        let errors = migrate_source(source).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|diagnostic| !diagnostic.reason.trim().is_empty()),
            "expected structured diagnostics for {source:?}"
        );
    }
}

#[test]
fn migrates_task_header_with_trailing_comment() {
    assert_eq!(
        migrate_source("task f() -- header\nend").unwrap(),
        "fn f() { // header\n}"
    );
}

#[test]
fn migrates_for_header_with_trailing_comment() {
    assert_eq!(
        migrate_source("for x in xs -- header\nend").unwrap(),
        "for x in xs { // header\n}"
    );
}

#[test]
fn migrates_labeled_for_header_with_trailing_comment() {
    assert_eq!(
        migrate_source("outer: for x in xs -- header\nend").unwrap(),
        "'outer: for x in xs { // header\n}"
    );
}

#[test]
fn migrates_exported_task_header_with_trailing_comment() {
    assert_eq!(
        migrate_source("export task f() -- header\nend").unwrap(),
        "pub fn f() { // header\n}"
    );
}

#[test]
fn rejects_task_parameter_list_with_missing_operand() {
    let errors = migrate_source("task f(,)\nend").unwrap_err();
    assert!(
        errors
            .iter()
            .all(|diagnostic| !diagnostic.reason.trim().is_empty())
    );
}

#[test]
fn rejects_task_parameter_with_missing_type() {
    let errors = migrate_source("task f(a:)\nend").unwrap_err();
    assert!(
        errors
            .iter()
            .all(|diagnostic| !diagnostic.reason.trim().is_empty())
    );
}

#[test]
fn rejects_for_header_with_trailing_as() {
    let errors = migrate_source("for x in xs as \nend").unwrap_err();
    assert!(
        errors
            .iter()
            .all(|diagnostic| !diagnostic.reason.trim().is_empty())
    );
}

#[test]
fn rejects_assignment_rhs_with_trailing_as() {
    let errors = migrate_source("assign x = 1 as \n").unwrap_err();
    assert!(
        errors
            .iter()
            .all(|diagnostic| !diagnostic.reason.trim().is_empty())
    );
}

#[test]
fn rejects_assignment_rhs_if_expression() {
    let errors = migrate_source("assign x = if true then 1 else 2 end").unwrap_err();
    assert!(
        errors
            .iter()
            .all(|diagnostic| !diagnostic.reason.trim().is_empty())
    );
}

#[test]
fn rejects_for_header_if_expression() {
    let errors = migrate_source("for x in if true then xs else ys end\nend").unwrap_err();
    assert!(
        errors
            .iter()
            .all(|diagnostic| !diagnostic.reason.trim().is_empty())
    );
}

#[test]
fn rejects_contextual_constructs_in_assignment_rhs() {
    for source in [
        "assign x = select(foo)",
        "assign x = perform(foo)",
        "assign x = handle(foo)",
        "assign x = spawn(xs)",
        "assign x = no_grad\nend",
        "assign x = unpack xs as y: int in ys end",
    ] {
        assert_rejected(source);
    }
}

#[test]
fn rejects_nested_contextual_constructs_in_assignment_rhs() {
    for source in [
        "assign x = foo(select(a))",
        "assign x = foo(perform(a))",
        "assign x = foo(handle(a))",
        "assign x = foo(spawn(a))",
        "assign x = [select(a)]",
    ] {
        assert_rejected(source);
    }
}

#[test]
fn rejects_contextual_constructs_in_for_headers() {
    for source in [
        "for x in select(xs)\nend",
        "for x in perform(xs)\nend",
        "for x in handle(xs)\nend",
        "for x in spawn(xs)\nend",
        "for x in no_grad\nend",
        "for x in unpack xs as y: int in ys end\nend",
    ] {
        assert_rejected(source);
    }
}

#[test]
fn rejects_nested_contextual_constructs_in_for_headers() {
    for source in [
        "for x in foo(select(a))\nend",
        "for x in foo(perform(a))\nend",
        "for x in foo(handle(a))\nend",
        "for x in foo(spawn(a))\nend",
        "for x in [select(a)]\nend",
    ] {
        assert_rejected(source);
    }
}

#[test]
fn rejects_invalid_literal_spellings_in_assignment_rhs() {
    for literal in [
        "1banana", "1e", "0x10", r#"b"\q""#, r#""\q""#, "1_", "1__0", "999i8",
    ] {
        assert_rejected(&format!("assign x = {literal}"));
    }
}

#[test]
fn rejects_invalid_literal_spellings_in_for_headers() {
    for literal in [
        "1banana", "1e", "0x10", r#"b"\q""#, r#""\q""#, "1_", "1__0", "999i8",
    ] {
        assert_rejected(&format!("for x in {literal}\nend"));
    }
}

#[test]
fn rejects_invalid_literal_spellings_in_nested_expressions() {
    for source in [
        "assign x = foo(1banana)",
        "assign x = [1e]",
        "assign x = foo(0x10)",
        r#"assign x = foo(b"\q")"#,
        r#"assign x = ["\q"]"#,
    ] {
        assert_rejected(source);
    }
}

#[test]
fn rejects_invalid_literal_spellings_in_tag_arguments() {
    for source in [
        "x: int @tag(json=1banana)",
        "x: int @tag(json=1e)",
        "x: int @tag(json=0x10)",
        r#"x: int @tag(json=b"\q")"#,
        r#"x: int @tag(json="\q")"#,
    ] {
        assert_rejected(source);
    }
}

#[test]
fn rejects_cross_newline_select_in_assignment_rhs() {
    for source in [
        "assign x = select\nassign y = 1",
        "assign x = select\nexport task f()\nend",
        "assign x = select\nx: int @tag(json=\"x\")",
        "assign x = select\n-- comment\ncase x: 1",
    ] {
        assert_rejected(source);
    }
}

#[test]
fn rejects_cross_newline_select_in_for_header_iterables() {
    for source in [
        "for x in foo(select\ncase x: 1)\nend",
        "for x in [select\ncase x: 1]\nend",
    ] {
        assert_rejected(source);
    }
}

#[test]
fn migrates_valid_import_strings() {
    for source in [r#"import "mod""#, r#"import "a\n\t\"\\""#] {
        assert_eq!(
            migrate_source(source).unwrap(),
            source.replacen("import", "mod", 1)
        );
    }
}

#[test]
fn rejects_invalid_import_strings() {
    for source in [
        r#"import "\q" -> mod "\q""#,
        r#"import "mod\x41""#,
        "import \"a\u{1}b\"",
    ] {
        assert_rejected(source);
    }
}

#[test]
fn migrates_supported_literal_spellings() {
    let source =
        r#"assign x = [1_000, 1.5, 1e3, 8i8, 1.5f16, "a\n", b"\x41", 'a', true, false, nil]"#;
    assert_eq!(migrate_source(source).unwrap(), &source["assign ".len()..]);
}

#[test]
fn deeply_nested_expression_returns_diagnostic_in_subprocess() {
    const HELPER_ENV: &str = "MORA_MIGRATE_DEPTH_HELPER";
    if std::env::var_os(HELPER_ENV).is_some() {
        let source = format!("assign x = {}1{}", "(".repeat(5_000), ")".repeat(5_000));
        let errors = migrate_source(&source).expect_err("deep expression must return diagnostics");
        assert!(
            errors.iter().any(|diagnostic| {
                diagnostic.reason.contains("nesting") || diagnostic.reason.contains("depth")
            }),
            "expected a nesting diagnostic, got {errors:?}"
        );
        return;
    }

    let output =
        std::process::Command::new(std::env::current_exe().expect("current test executable"))
            .args([
                "--exact",
                "deeply_nested_expression_returns_diagnostic_in_subprocess",
                "--nocapture",
            ])
            .env(HELPER_ENV, "1")
            .output()
            .expect("run deep migration subprocess");
    assert!(
        output.status.success(),
        "deep migration subprocess failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_rejected(source: &str) {
    let errors = migrate_source(source).unwrap_err();
    assert!(
        errors
            .iter()
            .all(|diagnostic| !diagnostic.reason.trim().is_empty()),
        "expected structured diagnostics for {source:?}, got {errors:?}"
    );
}
