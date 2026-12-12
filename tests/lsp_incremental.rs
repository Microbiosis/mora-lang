//! R4-2: per-module incremental CST updates and deterministic analysis snapshots.

use mora::flow::json::{JsonParser, JsonValue};
use mora::lsp::analysis::CachedDocumentTree;
use mora::lsp::providers::{definition_v3, hover_v3, references_v3, rename_v3};
use mora::lsp::server::DocumentState;
use std::collections::HashMap;

const A: &str = "file:///r4-2-a.mora";
const B: &str = "file:///r4-2-b.mora";

fn params(uri: &str, line: i64, character: i64) -> JsonValue {
    JsonParser::new(&format!(
        r#"{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":{line},"character":{character}}}}}"#
    ))
    .parse_value()
    .expect("params JSON")
}

fn rename_params(uri: &str, line: i64, character: i64, new_name: &str) -> JsonValue {
    JsonParser::new(&format!(
        r#"{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":{line},"character":{character}}},"newName":"{new_name}"}}"#
    ))
    .parse_value()
    .expect("rename params JSON")
}

#[test]
fn did_change_reparses_only_changed_module_and_requests_do_not_retypecheck() {
    let mut cache = CachedDocumentTree::open(A, "let x = 1\n");
    let a_cst = cache.module(A).expect("module A").tree.cst.clone();
    let a_snapshot = cache.module(A).expect("module A").tree.snapshot.clone();

    cache.did_change(B, "let y = 2\n");

    assert_eq!(cache.parse_calls(A), 1);
    assert_eq!(cache.parse_calls(B), 1);
    assert_eq!(cache.typecheck_calls(), 2);
    let a = cache.module(A).expect("module A");
    assert!(std::sync::Arc::ptr_eq(&a_cst, &a.tree.cst));
    assert!(std::sync::Arc::ptr_eq(&a_snapshot, &a.tree.snapshot));

    let before = cache.typecheck_calls();
    let docs = HashMap::from([(A.to_string(), DocumentState::for_test(A, "let x = 1\n"))]);
    let before_build = mora::lsp::document::build_counts();
    let _ = hover_v3(&docs, &params(A, 0, 4));
    let _ = definition_v3(&docs, &params(A, 0, 4));
    let _ = references_v3(&docs, &params(A, 0, 4));
    let _ = rename_v3(&docs, &rename_params(A, 0, 4, "z"));
    assert_eq!(cache.typecheck_calls(), before);
    assert_eq!(mora::lsp::document::build_counts(), before_build);
}

#[test]
fn deterministic_snapshot_rebuild_matches_fresh_open() {
    let mut cache = CachedDocumentTree::open(A, "let x = 1\n");
    cache.did_change(A, "let x = 2\nlet y = x + 3\nprint(y)\n");
    let rebuilt = cache.module(A).expect("rebuilt module");
    let fresh = CachedDocumentTree::open(A, "let x = 2\nlet y = x + 3\nprint(y)\n");
    let fresh = fresh.module(A).expect("fresh module");

    assert_eq!(
        rebuilt.tree.snapshot.diagnostics.len(),
        fresh.tree.snapshot.diagnostics.len()
    );
    assert_eq!(
        rebuilt.tree.snapshot.symbols.len(),
        fresh.tree.snapshot.symbols.len()
    );
    assert_eq!(
        rebuilt.tree.snapshot.references.len(),
        fresh.tree.snapshot.references.len()
    );
    assert_eq!(
        rebuilt.tree.snapshot.hover.len(),
        fresh.tree.snapshot.hover.len()
    );
    assert_eq!(
        rebuilt.tree.snapshot.types.entries().len(),
        fresh.tree.snapshot.types.entries().len()
    );
    let type_entries = |tree: &mora::lsp::document::DocumentTree| {
        tree.snapshot
            .types
            .entries()
            .iter()
            .map(|entry| (entry.line, entry.column, entry.ty.name()))
            .collect::<Vec<_>>()
    };
    assert_eq!(type_entries(&rebuilt.tree), type_entries(&fresh.tree));
    for (left, right) in rebuilt
        .tree
        .snapshot
        .symbols
        .iter()
        .zip(&fresh.tree.snapshot.symbols)
    {
        assert_eq!(
            (left.name.as_str(), left.range),
            (right.name.as_str(), right.range)
        );
    }
    for (left, right) in rebuilt
        .tree
        .snapshot
        .hover
        .iter()
        .zip(&fresh.tree.snapshot.hover)
    {
        assert_eq!(
            (left.range, left.contents.as_str()),
            (right.range, right.contents.as_str())
        );
    }
}

#[test]
fn did_change_reuses_unchanged_cst_subtrees_and_formatter_cache() {
    let mut cache = CachedDocumentTree::open(A, "let x=--1\nlet keep=2\n");
    let before = cache.module(A).expect("module A");
    let old_keep = before
        .tree
        .formatter_cst
        .children()
        .iter()
        .find_map(|child| match child {
            mora::syntax::green::GreenChild::Node(node) if node.to_text().contains("keep") => {
                Some(std::sync::Arc::clone(node))
            }
            _ => None,
        })
        .expect("unchanged keep statement");
    let old_parse_calls = cache.parse_calls(A);
    let old_formatter_builds = mora::lsp::document::formatter_cst_build_count();

    cache.did_change(A, "let x=--3\nlet keep=2\n");

    let after = cache.module(A).expect("module A");
    let new_keep = after
        .tree
        .formatter_cst
        .children()
        .iter()
        .find_map(|child| match child {
            mora::syntax::green::GreenChild::Node(node) if node.to_text().contains("keep") => {
                Some(node)
            }
            _ => None,
        })
        .expect("unchanged keep statement");
    assert!(std::sync::Arc::ptr_eq(&old_keep, new_keep));
    assert_eq!(cache.parse_calls(A), old_parse_calls + 1);
    assert_eq!(
        mora::lsp::document::formatter_cst_build_count(),
        old_formatter_builds + 1
    );
    assert_eq!(
        mora::syntax::format::format_cst(&after.tree.formatter_cst),
        "let x = - -3\nlet keep = 2\n"
    );
}

#[test]
fn analysis_snapshot_exposes_all_provider_channels() {
    let cache = CachedDocumentTree::open(A, "let x = 1\nx\n");
    let snapshot = &cache.module(A).expect("module A").tree.snapshot;
    let _: &Vec<_> = &snapshot.diagnostics;
    let _: &Vec<_> = &snapshot.symbols;
    let _: &Vec<_> = &snapshot.hover;
    let _: &Vec<_> = &snapshot.references;
    assert!(!snapshot.types.is_empty());
}

#[test]
fn multiline_parameter_symbols_are_exact_and_deterministic_across_rebuild() {
    let source = "task multiline(\n  first: int,\n  second: string,\n  third: bool\n): bool ! pure\n  return third\nend\nstruct Holder\n  marker: int\nend\nimpl Holder\n  task method(\n    fourth: int,\n    fifth: string,\n    sixth: bool\n  ): bool ! pure\n    return sixth\n  end\nend\ntask closure_user(): bool\n  let choose = fn(\n    seventh: int,\n    eighth: string,\n    ninth: bool\n  ) return ninth end\n  return choose(1, \"x\", true)\nend\n";
    let mut cache = CachedDocumentTree::open(A, "let seed = 1\n");
    cache.did_change(A, source);
    let rebuilt = cache.module(A).expect("rebuilt module");
    let fresh = CachedDocumentTree::open(A, source);
    let fresh = fresh.module(A).expect("fresh module");
    let expected = [
        ("first", source.find("first").expect("first parameter")),
        ("second", source.find("second").expect("second parameter")),
        ("third", source.find("third").expect("third parameter")),
        ("fourth", source.find("fourth").expect("fourth parameter")),
        ("fifth", source.find("fifth").expect("fifth parameter")),
        ("sixth", source.find("sixth").expect("sixth parameter")),
        (
            "seventh",
            source.find("seventh").expect("seventh parameter"),
        ),
        ("eighth", source.find("eighth").expect("eighth parameter")),
        ("ninth", source.find("ninth").expect("ninth parameter")),
    ];

    for tree in [&rebuilt.tree, &fresh.tree] {
        let params: Vec<_> = tree
            .snapshot
            .symbols
            .iter()
            .filter(|symbol| symbol.kind == "param")
            .collect();
        assert_eq!(params.len(), expected.len());
        for (symbol, (name, start)) in params.iter().zip(expected) {
            assert_eq!(symbol.name, name);
            assert_eq!(symbol.range.start, start);
            assert_eq!(symbol.range.end, start + name.len());
        }
    }

    assert_eq!(
        rebuilt.tree.snapshot.symbols.len(),
        fresh.tree.snapshot.symbols.len()
    );
    for (left, right) in rebuilt
        .tree
        .snapshot
        .symbols
        .iter()
        .zip(&fresh.tree.snapshot.symbols)
    {
        assert_eq!(
            (left.name.as_str(), left.kind, left.range),
            (right.name.as_str(), right.kind, right.range)
        );
    }
    for (left, right) in rebuilt
        .tree
        .snapshot
        .references
        .iter()
        .zip(&fresh.tree.snapshot.references)
    {
        assert_eq!(
            (
                left.symbol_id,
                left.name.as_str(),
                left.range,
                left.declaration
            ),
            (
                right.symbol_id,
                right.name.as_str(),
                right.range,
                right.declaration
            )
        );
    }
}
