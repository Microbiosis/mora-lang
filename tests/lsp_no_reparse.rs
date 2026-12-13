//! R4-2: requests consume snapshots only; rename follows lexical bindings.

use mora::common::json::{JsonParser, JsonValue};
use mora::lsp::providers::{
    completion_v3, definition_v3, document_symbol_v3, folding_range_v3, formatting, hover_v3,
    references_v3, rename_v3, semantic_tokens_v3,
};
use mora::lsp::server::DocumentState;
use std::collections::HashMap;

const URI: &str = "file:///r4-2-no-reparse.mora";

fn params(line: i64, character: i64) -> JsonValue {
    JsonParser::new(&format!(
        r#"{{"textDocument":{{"uri":"{URI}"}},"position":{{"line":{line},"character":{character}}}}}"#
    ))
    .parse_value()
    .expect("params JSON")
}

fn rename_params(line: i64, character: i64) -> JsonValue {
    JsonParser::new(&format!(
        r#"{{"textDocument":{{"uri":"{URI}"}},"position":{{"line":{line},"character":{character}}},"newName":"renamed"}}"#
    ))
    .parse_value()
    .expect("rename params JSON")
}

fn docs(text: &str) -> HashMap<String, DocumentState> {
    HashMap::from([(URI.to_string(), DocumentState::for_test(URI, text))])
}

fn positions(value: &JsonValue) -> Vec<(i64, i64)> {
    fn visit(value: &JsonValue, out: &mut Vec<(i64, i64)>) {
        match value {
            JsonValue::Array(items) => items.iter().for_each(|item| visit(item, out)),
            JsonValue::Object(object) => {
                if let Some(start) = object.get("start") {
                    visit(start, out);
                } else {
                    if let (Some(JsonValue::Number(line)), Some(JsonValue::Number(character))) =
                        (object.get("line"), object.get("character"))
                    {
                        out.push((*line as i64, *character as i64));
                    }
                    object.values().for_each(|item| visit(item, out));
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    visit(value, &mut out);
    out.sort_unstable();
    out.dedup();
    out
}

fn assert_parameter_navigation(
    source: &str,
    name: &str,
    ty: &str,
    declaration: (i64, i64),
    body_use: (i64, i64),
) {
    let docs = docs(source);
    for cursor in [declaration, body_use] {
        assert_eq!(
            positions(&rename_v3(&docs, &rename_params(cursor.0, cursor.1))),
            vec![declaration, body_use],
            "rename from {cursor:?}"
        );
        assert_eq!(
            positions(&references_v3(&docs, &params(cursor.0, cursor.1))),
            vec![body_use]
        );
        assert_eq!(
            positions(&definition_v3(&docs, &params(cursor.0, cursor.1))),
            vec![declaration]
        );
        let hover = hover_v3(&docs, &params(cursor.0, cursor.1)).expect("parameter hover");
        let hover = format!("{hover:?}");
        assert!(hover.contains(name), "hover lost {name}: {hover}");
        assert!(hover.contains(ty), "hover lost {ty}: {hover}");
    }
}

#[test]
fn multiline_fn_parameters_support_rename_references_definition_and_hover() {
    let source = "fn multiline_task(\n  first: int,\n  middle: string,\n  last: bool\n) -> bool pure {\n  return last\n}\n";
    assert_parameter_navigation(source, "last", "bool", (3, 2), (5, 9));
}

#[test]
fn multiline_method_parameters_support_rename_references_definition_and_hover() {
    let source = "struct Holder {\n  marker: int\n}\nimpl Holder {\n  fn multiline_method(\n    first: int,\n    middle: string,\n    last: bool\n  ) -> bool pure {\n    return last\n  }\n}\n";
    assert_parameter_navigation(source, "last", "bool", (7, 4), (9, 11));
}

#[test]
fn multiline_closure_parameters_support_rename_references_definition_and_hover() {
    let source = "fn use_closure() -> bool {\n  let choose = fn(\n    first: int,\n    middle: string,\n    last: bool\n  ) { return last }\n  return choose(1, \"x\", true)\n}\n";
    assert_parameter_navigation(source, "last", "bool", (4, 4), (5, 13));
}

#[test]
fn single_line_fn_parameter_navigation_is_unchanged() {
    assert_parameter_navigation(
        "fn single(value: int) -> int {\n  return value\n}\n",
        "value",
        "int",
        (0, 10),
        (1, 9),
    );
}

#[test]
fn assignment_index_expression_supports_references_hover_and_rename() {
    let source = "fn main() -> int {\n  let mut xs = [0]\n  let i = 0\n  let v = 7\n  xs[i] = v\n  return xs[i]\n}\n";
    let docs = docs(source);

    assert_eq!(
        positions(&rename_v3(&docs, &rename_params(4, 5))),
        vec![(2, 6), (4, 5), (5, 12)],
        "rename from the assignment index must include its declaration and every use"
    );
    assert_eq!(
        positions(&references_v3(&docs, &params(4, 5))),
        vec![(4, 5), (5, 12)],
        "references from the assignment index must include the assignment and return uses"
    );
    assert_eq!(
        positions(&definition_v3(&docs, &params(4, 5))),
        vec![(2, 6)],
        "definition from the assignment index must resolve its declaration"
    );
    let hover = hover_v3(&docs, &params(4, 5)).expect("assignment index hover");
    let hover = format!("{hover:?}");
    assert!(hover.contains('i') && hover.contains("int"), "{hover}");

    assert_eq!(
        positions(&rename_v3(&docs, &rename_params(4, 2))),
        vec![(1, 10), (4, 2), (5, 9)],
        "assignment root projection must remain navigable"
    );
    assert_eq!(
        positions(&rename_v3(&docs, &rename_params(4, 10))),
        vec![(3, 6), (4, 10)],
        "assignment RHS traversal must remain navigable"
    );
}

#[test]
fn all_request_handlers_leave_parse_hirelaborate_and_formatter_counters_unchanged() {
    let docs = docs("let x=--1\nlet y = x + 2\nfn f(a: Int) -> Int {\n  a + y\n}\n");
    let before = mora::lsp::document::build_counts();
    let formatter_before = mora::lsp::document::formatter_cst_build_count();

    let _ = hover_v3(&docs, &params(1, 8));
    let _ = completion_v3(&docs, &params(1, 0));
    let _ = definition_v3(&docs, &params(1, 8));
    let _ = references_v3(&docs, &params(1, 8));
    let _ = document_symbol_v3(&docs, &params(0, 0));
    let _ = semantic_tokens_v3(&docs, &params(0, 0));
    let _ = folding_range_v3(&docs, &params(0, 0));
    let _ = rename_v3(&docs, &rename_params(1, 8));
    let _ = formatting(&docs, &params(0, 0), false);
    let ranged = JsonParser::new(
        r#"{"textDocument":{"uri":"file:///r4-2-no-reparse.mora"},"range":{"start":{"line":0,"character":0},"end":{"line":1,"character":5}}}"#,
    )
    .parse_value()
    .expect("range params");
    let _ = formatting(&docs, &ranged, true);

    assert_eq!(mora::lsp::document::build_counts(), before);
    assert_eq!(
        mora::lsp::document::formatter_cst_build_count(),
        formatter_before
    );
}

#[test]
fn rename_and_references_are_scope_aware_for_shadowed_parameters() {
    let source = "let x = 1\nfn outer(x: Int) {\n  let y = x + 1\n  return y\n}\nfn inner() {\n  return x\n}\n";
    let docs = docs(source);
    let baseline = positions(&rename_v3(&docs, &rename_params(1, 9)));
    assert_eq!(baseline, vec![(1, 9), (2, 10)]);

    let references = positions(&references_v3(&docs, &params(1, 9)));
    assert_eq!(references, vec![(2, 10)]);
    let definitions = positions(&definition_v3(&docs, &params(2, 10)));
    assert_eq!(definitions, vec![(1, 9)]);
}

#[test]
fn hover_uses_the_binding_in_the_cursor_scope() {
    let source = "let x = \"root\"\nfn outer(x: Int) {\n  return x\n}\n";
    let docs = docs(source);
    let outer = hover_v3(&docs, &params(2, 9)).expect("outer hover");
    let root = hover_v3(&docs, &params(0, 4)).expect("root hover");
    assert!(format!("{outer:?}").contains("int"));
    assert!(format!("{root:?}").contains("string"));
    assert_ne!(outer, root);
}

#[test]
fn position_conversion_has_one_implementation_path() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lsp");
    let mut files = vec![root.join("server.rs")];
    for entry in std::fs::read_dir(root.join("providers")).expect("providers directory") {
        let path = entry.expect("provider entry").path();
        if path.extension().is_some_and(|extension| extension == "rs")
            && path.file_name().and_then(|name| name.to_str()) != Some("position.rs")
        {
            files.push(path);
        }
    }
    let mut violations = Vec::new();
    for file in files {
        let source = std::fs::read_to_string(&file).expect("provider source");
        for (index, line) in source.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") {
                continue;
            }
            if [
                "fn position_to_byte",
                "fn byte_to_position",
                "char_to_utf16_col(",
                "utf16_to_char_col(",
            ]
            .iter()
            .any(|needle| line.contains(needle))
            {
                violations.push(format!("{}:{}", file.display(), index + 1));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "duplicate coordinate conversion paths: {violations:?}"
    );
}

#[test]
fn snapshot_diagnostics_keep_structured_macro_provenance() {
    let temp = mora::test_support::TempDir::new("r4_2_macro_provenance");
    let module = temp.path().join("macro_definitions.mora");
    std::fs::write(
        &module,
        "pub macro inner(x) {\n  x\n}\npub macro outer() {\n  inner()\n}",
    )
    .expect("write imported macro module");
    let import = module.to_string_lossy().replace('\\', "/");
    let source = format!("mod \"{import}\"\nouter()\n");
    let document = DocumentState::for_test(URI, &source);
    let diagnostic = document
        .tree
        .snapshot
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.message.contains("E3201"))
        .expect("macro diagnostic in snapshot");
    let structured = diagnostic
        .structured
        .as_ref()
        .expect("structured diagnostic");
    assert!(structured.labels.iter().any(|label| label.primary));
    assert!(structured.labels.iter().any(|label| !label.primary));
    assert!(
        structured
            .notes
            .iter()
            .any(|note| note.contains("expansion backtrace"))
    );
}

#[test]
fn builtin_module_completion_uses_common_metadata() {
    let docs = docs("let value = 1\n");
    let completion = completion_v3(&docs, &params(0, 0));
    let JsonValue::Array(items) = completion else {
        panic!("completion must return an array");
    };
    for (name, _) in mora::common::builtins::MODULE_OBJECTS {
        let item = items
            .iter()
            .find(|item| item.get("label").and_then(JsonValue::as_str) == Some(*name))
            .unwrap_or_else(|| panic!("completion lost builtin module {name}"));
        assert_eq!(item.get("kind"), Some(&JsonValue::Number(9.0)), "{name}");
        assert_eq!(
            item.get("detail").and_then(JsonValue::as_str),
            Some("module"),
            "{name}"
        );
    }
}

#[test]
fn builtin_module_references_and_hover_use_common_metadata() {
    for (name, _) in mora::common::builtins::MODULE_OBJECTS {
        let source = format!("let value = {name}\n");
        let docs = docs(&source);
        let document = docs.get(URI).expect("builtin module document");
        let reference = document
            .tree
            .snapshot
            .references
            .iter()
            .find(|reference| reference.name == *name)
            .unwrap_or_else(|| panic!("snapshot lost builtin module reference {name}"));
        assert_eq!(reference.symbol_id, None, "{name}");
        assert_eq!(reference.range.start, 12, "{name}");
        assert_eq!(reference.range.end, 12 + name.len(), "{name}");
        assert!(
            positions(&references_v3(&docs, &params(0, 12))).is_empty(),
            "builtin module {name} must not resolve to a lexical symbol"
        );

        let hover = hover_v3(&docs, &params(0, 12)).expect("builtin module hover");
        let hover = format!("{hover:?}");
        let expected = if *name == "random" {
            "random".to_string()
        } else {
            format!("module<{name}>")
        };
        assert!(
            hover.contains(&expected),
            "{name} hover lost {expected}: {hover}"
        );
    }
}
