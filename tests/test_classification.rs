//! Contract/Regression/Characterization/Known-defect classification guard.
//!
//! The manifest is the single machine-readable source of test intent. A green
//! test is not automatically a contract: Characterization and Known-defect
//! entries explicitly record current behavior without making it normative.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use mora::common::json::{self, JsonValue};

const MANIFEST_JSON: &str = include_str!("test_classification.json");
const VALID_CLASSES: [&str; 4] = ["Contract", "Regression", "Characterization", "Known-defect"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let entries = std::fs::read_dir(&current)
            .unwrap_or_else(|error| panic!("read {} failed: {error}", current.display()));
        for entry in entries {
            let entry = entry.expect("directory entry");
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
}

fn contains_test(source: &str) -> bool {
    source
        .lines()
        .any(|line| line.trim_start().starts_with("#[test]"))
}

fn actual_test_files() -> BTreeSet<String> {
    let root = repo_root();
    let mut rust_files = Vec::new();
    collect_rust_files(&root.join("src"), &mut rust_files);
    collect_rust_files(&root.join("tests"), &mut rust_files);
    rust_files
        .into_iter()
        .filter(|path| {
            std::fs::read_to_string(path)
                .map(|source| contains_test(&source))
                .unwrap_or_else(|error| panic!("read {} failed: {error}", path.display()))
        })
        .map(|path| {
            path.strip_prefix(&root)
                .unwrap_or_else(|_| panic!("path outside repository: {}", path.display()))
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

fn manifest() -> JsonValue {
    json::parse(MANIFEST_JSON).expect("tests/test_classification.json must be valid JSON")
}

fn manifest_files(value: &JsonValue) -> &BTreeMap<String, JsonValue> {
    value
        .get("files")
        .and_then(JsonValue::as_object)
        .expect("manifest.files must be an object")
}

fn manifest_overrides(value: &JsonValue) -> &BTreeMap<String, JsonValue> {
    value
        .get("overrides")
        .and_then(JsonValue::as_object)
        .expect("manifest.overrides must be an object")
}

fn class_of(entry: &JsonValue) -> &str {
    entry
        .get("class")
        .and_then(JsonValue::as_str)
        .unwrap_or_else(|| panic!("classification entry has no string class: {entry:?}"))
}

fn validate_entry(key: &str, entry: &JsonValue) {
    let class = class_of(entry);
    assert!(
        VALID_CLASSES.contains(&class),
        "{key} has invalid class {class}; expected one of {VALID_CLASSES:?}"
    );
    let note = entry
        .get("note")
        .and_then(JsonValue::as_str)
        .unwrap_or_else(|| panic!("{key} has no non-empty string note"));
    assert!(!note.trim().is_empty(), "{key} has an empty note");
    if class == "Known-defect" {
        let removal = entry
            .get("removal_condition")
            .and_then(JsonValue::as_str)
            .unwrap_or_else(|| panic!("Known-defect {key} must define removal_condition"));
        assert!(
            !removal.trim().is_empty(),
            "Known-defect {key} has an empty removal_condition"
        );
    }
}

#[test]
fn manifest_schema_and_classes_are_valid() {
    let manifest = manifest();
    assert_eq!(
        manifest.get("schema_version").and_then(JsonValue::as_i64),
        Some(1),
        "unsupported test classification schema"
    );
    for (path, entry) in manifest_files(&manifest) {
        validate_entry(path, entry);
    }
    for (target, entry) in manifest_overrides(&manifest) {
        validate_entry(target, entry);
    }
}

#[test]
fn manifest_covers_exactly_all_test_files() {
    let actual = actual_test_files();
    let declared: BTreeSet<String> = manifest_files(&manifest()).keys().cloned().collect();
    let missing: Vec<&String> = actual.difference(&declared).collect();
    let stale: Vec<&String> = declared.difference(&actual).collect();
    assert!(
        missing.is_empty(),
        "unclassified test files:\n{}",
        missing
            .iter()
            .map(|path| format!("  {path}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(
        stale.is_empty(),
        "manifest contains non-test or missing files:\n{}",
        stale
            .iter()
            .map(|path| format!("  {path}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn override_targets_exist() {
    let root = repo_root();
    for target in manifest_overrides(&manifest()).keys() {
        let (relative, test_name) = target.split_once("::").unwrap_or_else(|| {
            panic!("invalid override target {target}; expected path::test_name")
        });
        let source = std::fs::read_to_string(root.join(relative))
            .unwrap_or_else(|error| panic!("read override target {target} failed: {error}"));
        let needle = format!("fn {test_name}(");
        assert!(
            source.contains(&needle),
            "override target {target} does not exist"
        );
    }
}

#[test]
fn known_defects_are_explicit_and_actionable() {
    let manifest = manifest();
    let mut known = Vec::new();
    for (path, entry) in manifest_files(&manifest) {
        if class_of(entry) == "Known-defect" {
            known.push(path.clone());
        }
    }
    for (target, entry) in manifest_overrides(&manifest) {
        if class_of(entry) == "Known-defect" {
            known.push(target.clone());
        }
    }
    known.sort();
    known.dedup();
    assert!(
        !known.is_empty(),
        "Known-defect inventory must not silently become empty; review the audit findings first"
    );
    eprintln!("known-defect test inventory: {} entries", known.len());
}
