use mora::migrate::{MigrationSpan, migrate_source};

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
