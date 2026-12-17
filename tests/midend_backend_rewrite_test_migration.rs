//! Guard for the midend/backend rewrite M0 test migration ledger.
//!
//! Mirrors the frontend A10 guard rules against baseline commit
//! `3fe712064b3965f2d08cd5277130ca19cdd47aeb`:
//! - Canonical test ID: `<repo-relative-path>::[<nested-mod>::...]<fn_name>`.
//! - Scans all non-ignored `#[test]` items in `src/` and `tests/` independently
//!   of host OS `#[cfg(...)]` gating.
//! - Reconciles the live repository against the baseline commit via Git.
//! - Links entries with `tests/test_classification.json` and the frontend
//!   migration ledger so M0 changes are registered in every ledger.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use mora::common::json::{self, JsonValue};
use mora::test_support::TempDir;

const BASELINE_COMMIT: &str = "3fe712064b3965f2d08cd5277130ca19cdd47aeb";
const BASELINE_PASSED: u64 = 2_830;
const BASELINE_UNIX_ONLY: u64 = 3;
const BASELINE_ALL_NON_IGNORED: u64 = BASELINE_PASSED + BASELINE_UNIX_ONLY;
const EXPECTED_NEW_PASSED: u64 = 2_845;
const EXPECTED_ALL_NON_IGNORED: u64 = EXPECTED_NEW_PASSED + BASELINE_UNIX_ONLY;
const LEDGER_PATH: &str = "tests/midend_backend_rewrite_test_migration.json";
const FRONTEND_LEDGER_PATH: &str = "tests/frontend_rewrite_test_migration.json";
const CLASSIFICATION_PATH: &str = "tests/test_classification.json";
const NAMING_CONVENTION: &str = "<repo-relative-path>::[<nested-mod>::...]<fn_name>";
const CATEGORIES: [&str; 6] = [
    "eval_removed",
    "repl_removed",
    "legacy_removed",
    "migrated_to_new_frontend",
    "semantic_change_replacement",
    "added",
];
const ADDED_KINDS: [&str; 3] = ["new_coverage", "migration_test", "regression_test"];

type MigrationResult<T> = Result<T, Box<dyn Error>>;

#[derive(Debug, Clone)]
struct TestMigrationEntry {
    test_name: String,
    category: String,
    reason: String,
    related_item: String,
    added_kind: Option<String>,
    replacement: Option<String>,
}

#[derive(Debug, Clone)]
struct TestMigrationLedger {
    baseline_commit: String,
    naming_convention: String,
    entries: Vec<TestMigrationEntry>,
}

impl TestMigrationLedger {
    fn load(path: &str) -> MigrationResult<Self> {
        let path = Path::new(path);
        let resolved = if path.is_absolute() {
            path.to_path_buf()
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
        };
        let source = std::fs::read_to_string(&resolved)?;
        let root = json::parse(&source)?;
        let object = root
            .as_object()
            .ok_or("migration ledger root must be an object")?;
        if object.get("schema_version").and_then(json_i64) != Some(2) {
            return Err("unsupported migration ledger schema (expected schema_version 2)".into());
        }
        let baseline_commit = string_field(object, "baseline_commit")?;
        if baseline_commit != BASELINE_COMMIT {
            return Err(format!(
                "unexpected baseline_commit {baseline_commit:?}; expected {BASELINE_COMMIT:?}"
            )
            .into());
        }
        let naming_convention = string_field(object, "naming_convention")?;
        if naming_convention != NAMING_CONVENTION {
            return Err(format!(
                "unexpected naming_convention {naming_convention:?}; expected {NAMING_CONVENTION:?}"
            )
            .into());
        }
        let values = object
            .get("entries")
            .and_then(JsonValue::as_array)
            .ok_or("migration ledger must contain an entries array")?;
        let mut entries = Vec::with_capacity(values.len());
        for (index, value) in values.iter().enumerate() {
            let entry = TestMigrationEntry::parse(value)
                .map_err(|error| format!("migration entry {index}: {error}"))?;
            entries.push(entry);
        }
        let ledger = Self {
            baseline_commit,
            naming_convention,
            entries,
        };
        ledger.validate_schema()?;
        Ok(ledger)
    }

    fn validate_schema(&self) -> Result<(), String> {
        if self.baseline_commit != BASELINE_COMMIT {
            return Err(format!(
                "baseline_commit must be {BASELINE_COMMIT}, got {}",
                self.baseline_commit
            ));
        }
        if self.naming_convention != NAMING_CONVENTION {
            return Err(format!(
                "naming_convention must be {NAMING_CONVENTION}, got {}",
                self.naming_convention
            ));
        }
        let mut test_names = BTreeSet::new();
        let mut replacements = BTreeSet::new();
        let mut added_names = BTreeSet::new();
        for entry in &self.entries {
            if entry.test_name.trim().is_empty() {
                return Err(format!("entry has an empty test_name: {entry:?}"));
            }
            if !is_canonical_test_id(&entry.test_name) {
                return Err(format!(
                    "{}: test_name must follow canonical convention {NAMING_CONVENTION}",
                    entry.test_name
                ));
            }
            if !test_names.insert(entry.test_name.as_str()) {
                return Err(format!("duplicate test_name {:?}", entry.test_name));
            }
            if !CATEGORIES.contains(&entry.category.as_str()) {
                return Err(format!(
                    "{}: invalid category {:?}",
                    entry.test_name, entry.category
                ));
            }
            if entry.reason.trim().is_empty() {
                return Err(format!("{}: reason must not be empty", entry.test_name));
            }
            if entry.related_item.trim().is_empty() {
                return Err(format!(
                    "{}: related_item must not be empty",
                    entry.test_name
                ));
            }
            match (entry.category.as_str(), entry.added_kind.as_deref()) {
                ("added", Some(kind)) if ADDED_KINDS.contains(&kind) => {
                    added_names.insert(entry.test_name.as_str());
                }
                ("added", _) => {
                    return Err(format!(
                        "{}: added entry must declare a valid added_kind",
                        entry.test_name
                    ));
                }
                (_, None) => {}
                (_, Some(_)) => {
                    return Err(format!(
                        "{}: only added entries may declare added_kind",
                        entry.test_name
                    ));
                }
            }
            match (entry.category.as_str(), entry.replacement.as_deref()) {
                ("migrated_to_new_frontend" | "semantic_change_replacement", Some(target)) => {
                    if target.trim().is_empty() || !is_canonical_test_id(target) {
                        return Err(format!(
                            "{}: replacement {target:?} must follow canonical convention {NAMING_CONVENTION}",
                            entry.test_name
                        ));
                    }
                    if target == entry.test_name {
                        return Err(format!(
                            "{}: replacement must differ from baseline test_name",
                            entry.test_name
                        ));
                    }
                    if !replacements.insert(target) {
                        return Err(format!("duplicate replacement {:?}", target));
                    }
                }
                ("migrated_to_new_frontend" | "semantic_change_replacement", None) => {
                    return Err(format!(
                        "{}: {} entry must declare a canonical replacement test ID",
                        entry.test_name, entry.category
                    ));
                }
                (_, None) => {}
                (_, Some(_)) => {
                    return Err(format!(
                        "{}: only migrated_to_new_frontend and semantic_change_replacement entries may declare replacement",
                        entry.test_name
                    ));
                }
            }
        }
        for target in &replacements {
            if added_names.contains(target) {
                return Err(format!(
                    "replacement {target:?} must not also be registered as category \"added\""
                ));
            }
        }
        Ok(())
    }

    fn removed_count(&self) -> u64 {
        self.entries
            .iter()
            .filter(|entry| {
                matches!(
                    entry.category.as_str(),
                    "eval_removed" | "repl_removed" | "legacy_removed"
                )
            })
            .count() as u64
    }

    fn added_count(&self) -> u64 {
        self.entries
            .iter()
            .filter(|entry| entry.category == "added")
            .count() as u64
    }

    fn validate(&self, baseline_passed: u64, new_passed: u64) -> Result<(), String> {
        if baseline_passed != BASELINE_PASSED {
            return Err(format!(
                "baseline passed count must remain {BASELINE_PASSED}, got {baseline_passed}"
            ));
        }
        self.validate_schema()?;
        let removed = self.removed_count();
        let added = self.added_count();
        let expected = baseline_passed
            .checked_sub(removed)
            .and_then(|count| count.checked_add(added))
            .ok_or_else(|| {
                format!("migration count underflow: {baseline_passed} - {removed} + {added}")
            })?;
        if expected != new_passed {
            return Err(format!(
                "migration count mismatch: expected {expected} ({baseline_passed} - {removed} + {added}), got {new_passed}"
            ));
        }
        Ok(())
    }

    fn reconcile_with_sets(
        &self,
        baseline_tests: &BTreeSet<String>,
        current_tests: &BTreeSet<String>,
    ) -> Result<(), String> {
        self.validate_schema()?;
        let actual_disappeared: BTreeSet<&str> = baseline_tests
            .difference(current_tests)
            .map(String::as_str)
            .collect();
        let actual_appeared: BTreeSet<&str> = current_tests
            .difference(baseline_tests)
            .map(String::as_str)
            .collect();
        let ledger_disappeared: BTreeSet<&str> = self
            .entries
            .iter()
            .filter(|entry| entry.category != "added")
            .map(|entry| entry.test_name.as_str())
            .collect();
        let mut ledger_appeared: BTreeSet<&str> = BTreeSet::new();
        for entry in &self.entries {
            if entry.category == "added" {
                ledger_appeared.insert(entry.test_name.as_str());
            } else if let Some(replacement) = entry.replacement.as_deref() {
                ledger_appeared.insert(replacement);
            }
        }
        let unregistered_removals: Vec<&str> = actual_disappeared
            .difference(&ledger_disappeared)
            .copied()
            .collect();
        if !unregistered_removals.is_empty() {
            return Err(format!(
                "unregistered baseline test removals/relocations ({}): {}",
                unregistered_removals.len(),
                unregistered_removals
                    .iter()
                    .take(10)
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let stale_removals: Vec<&str> = ledger_disappeared
            .difference(&actual_disappeared)
            .copied()
            .collect();
        if !stale_removals.is_empty() {
            return Err(format!(
                "stale non-added ledger entries not absent from current tree ({}): {}",
                stale_removals.len(),
                stale_removals
                    .iter()
                    .take(10)
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let unregistered_additions: Vec<&str> = actual_appeared
            .difference(&ledger_appeared)
            .copied()
            .collect();
        if !unregistered_additions.is_empty() {
            return Err(format!(
                "unregistered test additions ({}): {}",
                unregistered_additions.len(),
                unregistered_additions
                    .iter()
                    .take(10)
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let stale_additions: Vec<&str> = ledger_appeared
            .difference(&actual_appeared)
            .copied()
            .collect();
        if !stale_additions.is_empty() {
            return Err(format!(
                "stale added/replacement ledger entries missing from current tree ({}): {}",
                stale_additions.len(),
                stale_additions
                    .iter()
                    .take(10)
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let expected_current = (baseline_tests.len() as u64)
            .checked_sub(self.removed_count())
            .and_then(|count| count.checked_add(self.added_count()))
            .ok_or_else(|| "reconciliation count overflow".to_string())?;
        if expected_current != current_tests.len() as u64 {
            return Err(format!(
                "reconciled count mismatch: expected {expected_current}, scanned {}",
                current_tests.len()
            ));
        }
        Ok(())
    }
}

impl TestMigrationEntry {
    fn parse(value: &JsonValue) -> Result<Self, String> {
        let object = value.as_object().ok_or("entry must be an object")?;
        require_keys(object, &["test_name", "category", "reason", "related_item"])?;
        let added_kind = match object.get("added_kind") {
            None | Some(JsonValue::Null) => Ok(None),
            Some(JsonValue::String_(kind)) => Ok(Some(kind.clone())),
            Some(_) => Err("field \"added_kind\" must be a string or null".to_string()),
        }?;
        let replacement = match object.get("replacement") {
            None | Some(JsonValue::Null) => Ok(None),
            Some(JsonValue::String_(target)) => Ok(Some(target.clone())),
            Some(_) => Err("field \"replacement\" must be a string or null".to_string()),
        }?;
        Ok(Self {
            test_name: string_field(object, "test_name")?,
            category: string_field(object, "category")?,
            reason: string_field(object, "reason")?,
            related_item: string_field(object, "related_item")?,
            added_kind,
            replacement,
        })
    }
}
fn is_canonical_test_id(id: &str) -> bool {
    let Some((path, rest)) = id.split_once("::") else {
        return false;
    };
    (path.starts_with("src/") || path.starts_with("tests/"))
        && path.ends_with(".rs")
        && !rest.is_empty()
        && rest.split("::").all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
}

fn require_keys(object: &BTreeMap<String, JsonValue>, keys: &[&str]) -> Result<(), String> {
    for key in keys {
        if !object.contains_key(*key) {
            return Err(format!("missing field {key:?}"));
        }
    }
    Ok(())
}

fn string_field(object: &BTreeMap<String, JsonValue>, key: &str) -> Result<String, String> {
    object
        .get(key)
        .and_then(JsonValue::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("field {key:?} must be a string"))
}

fn json_i64(value: &JsonValue) -> Option<i64> {
    value.as_i64()
}

fn strip_comments_and_strings(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    let n = bytes.len();

    while i < n {
        let c = bytes[i];
        if c == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            while i < n && bytes[i] != b'\n' {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        if c == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            let mut depth = 1usize;
            out.push_str("  ");
            i += 2;
            while i < n && depth > 0 {
                if bytes[i] == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
                    depth += 1;
                    out.push_str("  ");
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                    depth -= 1;
                    out.push_str("  ");
                    i += 2;
                } else {
                    out.push(if bytes[i] == b'\n' { '\n' } else { ' ' });
                    i += 1;
                }
            }
            continue;
        }
        let is_raw_start = (c == b'r' || (c == b'b' && i + 1 < n && bytes[i + 1] == b'r'))
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'));
        if is_raw_start {
            let mut j = i + if c == b'b' { 2 } else { 1 };
            let mut hashes = 0usize;
            while j < n && bytes[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < n && bytes[j] == b'"' {
                for _ in i..=j {
                    out.push(' ');
                }
                i = j + 1;
                while i < n {
                    if bytes[i] == b'"'
                        && i + hashes < n
                        && bytes[i + 1..=i + hashes].iter().all(|&b| b == b'#')
                    {
                        for _ in 0..=hashes {
                            out.push(' ');
                        }
                        i += 1 + hashes;
                        break;
                    }
                    out.push(if bytes[i] == b'\n' { '\n' } else { ' ' });
                    i += 1;
                }
                continue;
            }
        }
        let is_byte_str = c == b'b'
            && i + 1 < n
            && bytes[i + 1] == b'"'
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'));
        if c == b'"' || is_byte_str {
            if is_byte_str {
                out.push(' ');
                i += 1;
            }
            out.push(' ');
            i += 1;
            while i < n {
                if bytes[i] == b'\\' && i + 1 < n {
                    out.push(' ');
                    out.push(if bytes[i + 1] == b'\n' { '\n' } else { ' ' });
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    out.push(' ');
                    i += 1;
                    break;
                }
                out.push(if bytes[i] == b'\n' { '\n' } else { ' ' });
                i += 1;
            }
            continue;
        }
        if c == b'\'' {
            if i + 2 < n && bytes[i + 1] == b'\\' {
                let mut j = i + 2;
                while j < n && bytes[j] != b'\'' && bytes[j] != b'\n' {
                    j += 1;
                }
                if j < n && bytes[j] == b'\'' {
                    for _ in i..=j {
                        out.push(' ');
                    }
                    i = j + 1;
                    continue;
                }
            } else if i + 2 < n && bytes[i + 2] == b'\'' && bytes[i + 1] != b'\n' {
                out.push_str("   ");
                i += 3;
                continue;
            }
        }
        if let Some(ch) = src[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn strip_visibility_prefix(s: &str) -> &str {
    let s = s.trim_start();
    let Some(after_pub) = s.strip_prefix("pub") else {
        return s;
    };
    if after_pub.starts_with('(') {
        if let Some(close) = after_pub.find(')') {
            return after_pub[close + 1..].trim_start();
        }
    } else if after_pub.starts_with(char::is_whitespace) {
        return after_pub.trim_start();
    }
    s
}

fn parse_mod_block_name(stripped: &str) -> Option<&str> {
    let rest = strip_visibility_prefix(stripped).strip_prefix("mod")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_start();
    let name_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    if name_len == 0 {
        return None;
    }
    let name = &rest[..name_len];
    let after = rest[name_len..].trim_start();
    if after.starts_with('{') {
        Some(name)
    } else {
        None
    }
}

fn parse_fn_name(stripped: &str) -> Option<&str> {
    let mut rest = strip_visibility_prefix(stripped);
    for kw in ["async", "unsafe"] {
        if let Some(after) = rest.strip_prefix(kw)
            && after.starts_with(char::is_whitespace)
        {
            rest = after.trim_start();
        }
    }
    let rest = rest.strip_prefix("fn")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_start();
    let name_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    if name_len == 0 {
        return None;
    }
    let name = &rest[..name_len];
    let mut after = rest[name_len..].trim_start();
    if after.starts_with('<') {
        let close = after.find('>')?;
        after = after[close + 1..].trim_start();
    }
    if after.starts_with('(') {
        Some(name)
    } else {
        None
    }
}

fn is_test_attribute(attr: &str) -> bool {
    let inner = attr
        .trim()
        .strip_prefix("#[")
        .and_then(|s| s.strip_suffix(']'))
        .map(str::trim);
    matches!(
        inner,
        Some("test" | "core::prelude::v1::test" | "std::prelude::v1::test")
    )
}

fn is_ignore_attribute(attr: &str) -> bool {
    let trimmed = attr.trim();
    trimmed == "#[ignore]" || trimmed.starts_with("#[ignore ") || trimmed.starts_with("#[ignore(")
}

fn extract_non_ignored_tests(src: &str, relative_path: &str, out: &mut BTreeSet<String>) {
    let clean = strip_comments_and_strings(src);
    let lines: Vec<&str> = clean.lines().collect();
    let mut brace_depth = 0isize;
    let mut mod_stack: Vec<(String, isize)> = Vec::new();
    let mut pending_attrs: Vec<String> = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let stripped = line.trim();
        if stripped.starts_with("#[") {
            let mut attr = stripped.to_string();
            while attr.matches('[').count() > attr.matches(']').count() && i + 1 < lines.len() {
                i += 1;
                attr.push(' ');
                attr.push_str(lines[i].trim());
            }
            pending_attrs.push(attr);
            i += 1;
            continue;
        }

        if let Some(mod_name) = parse_mod_block_name(stripped) {
            pending_attrs.clear();
            let open_depth = brace_depth;
            brace_depth += line.matches('{').count() as isize - line.matches('}').count() as isize;
            if brace_depth > open_depth {
                mod_stack.push((mod_name.to_string(), open_depth));
            }
            i += 1;
            continue;
        }

        if let Some(fn_name) = parse_fn_name(stripped) {
            let is_test = pending_attrs.iter().any(|attr| is_test_attribute(attr));
            let is_ignored = pending_attrs.iter().any(|attr| is_ignore_attribute(attr));
            if is_test && !is_ignored {
                let id = if mod_stack.is_empty() {
                    format!("{relative_path}::{fn_name}")
                } else {
                    let prefix = mod_stack
                        .iter()
                        .map(|(name, _)| name.as_str())
                        .collect::<Vec<_>>()
                        .join("::");
                    format!("{relative_path}::{prefix}::{fn_name}")
                };
                assert!(
                    out.insert(id.clone()),
                    "duplicate canonical test ID discovered during scan: {id}"
                );
            }
            pending_attrs.clear();
        } else if !stripped.is_empty() && !stripped.starts_with("mod ") {
            pending_attrs.clear();
        }

        brace_depth += line.matches('{').count() as isize - line.matches('}').count() as isize;
        while mod_stack
            .last()
            .is_some_and(|(_, open_depth)| brace_depth <= *open_depth)
        {
            mod_stack.pop();
        }
        i += 1;
    }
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

fn scan_live_repo_tests(repo_root: &Path) -> BTreeSet<String> {
    let mut files = Vec::new();
    collect_rust_files(&repo_root.join("src"), &mut files);
    collect_rust_files(&repo_root.join("tests"), &mut files);
    files.sort();
    let mut tests = BTreeSet::new();
    for path in files {
        let relative = path
            .strip_prefix(repo_root)
            .unwrap_or_else(|_| panic!("path outside repo: {}", path.display()))
            .to_string_lossy()
            .replace('\\', "/");
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {} failed: {error}", path.display()));
        extract_non_ignored_tests(&source, &relative, &mut tests);
    }
    tests
}

fn scan_git_baseline_tests(repo_root: &Path, rev: &str) -> Option<BTreeSet<String>> {
    let ls = Command::new("git")
        .args(["ls-tree", "-r", rev, "src", "tests"])
        .current_dir(repo_root)
        .output()
        .ok()?;
    if !ls.status.success() {
        return None;
    }
    let ls_text = String::from_utf8(ls.stdout).ok()?;
    let mut entries: Vec<(String, String)> = Vec::new();
    for line in ls_text.lines() {
        let Some((meta, path)) = line.split_once('\t') else {
            continue;
        };
        if !path.ends_with(".rs") {
            continue;
        }
        let Some(hash) = meta.split_whitespace().nth(2) else {
            continue;
        };
        entries.push((path.to_string(), hash.to_string()));
    }

    let mut child = Command::new("git")
        .args(["cat-file", "--batch"])
        .current_dir(repo_root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    {
        let mut stdin = child.stdin.take()?;
        for (_, hash) in &entries {
            writeln!(stdin, "{hash}").ok()?;
        }
    }
    let output = child.wait_with_output().ok()?;
    if !output.status.success() {
        return None;
    }

    let raw = output.stdout;
    let mut pos = 0usize;
    let mut tests = BTreeSet::new();
    for (path, _) in entries {
        let nl = raw[pos..].iter().position(|&b| b == b'\n')? + pos;
        let header = std::str::from_utf8(&raw[pos..nl]).ok()?;
        let size: usize = header.split_whitespace().nth(2)?.parse().ok()?;
        pos = nl + 1;
        let content = String::from_utf8_lossy(&raw[pos..pos + size]);
        pos += size + 1;
        extract_non_ignored_tests(&content, &path, &mut tests);
    }
    Some(tests)
}

#[test]
fn midend_ledger_arithmetic_matches_expected_counts() {
    let ledger = TestMigrationLedger::load(LEDGER_PATH).expect("load midend migration ledger");
    assert!(ledger.validate(BASELINE_PASSED, BASELINE_PASSED).is_err());
    assert!(
        ledger
            .validate(BASELINE_PASSED, BASELINE_PASSED - 1)
            .is_err()
    );
    let baseline_err = ledger
        .validate(BASELINE_PASSED - 1, EXPECTED_NEW_PASSED)
        .expect_err("baseline must stay fixed");
    assert!(baseline_err.contains("baseline"), "{baseline_err}");
    ledger
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect("ledger arithmetic must match expected passed test count");
}

#[test]
fn midend_ledger_reconciles_live_tests_against_baseline() {
    let ledger = TestMigrationLedger::load(LEDGER_PATH).expect("load midend migration ledger");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let current_tests = scan_live_repo_tests(root);
    assert_eq!(
        current_tests.len() as u64,
        EXPECTED_ALL_NON_IGNORED,
        "live non-ignored #[test] count drifted from expected {EXPECTED_ALL_NON_IGNORED}"
    );
    let baseline_tests = scan_git_baseline_tests(root, BASELINE_COMMIT)
        .expect("git baseline commit must be readable for midend ledger reconciliation");
    assert_eq!(
        baseline_tests.len() as u64,
        BASELINE_ALL_NON_IGNORED,
        "baseline non-ignored #[test] count must remain {BASELINE_ALL_NON_IGNORED}"
    );
    ledger
        .reconcile_with_sets(&baseline_tests, &current_tests)
        .expect("live repository tests must reconcile exactly with midend baseline and ledger");
}

#[test]
fn midend_ledger_rejects_unregistered_changes() {
    let base: BTreeSet<String> = [
        "tests/a.rs::kept",
        "tests/a.rs::deleted_eval",
        "tests/a.rs::moved_old",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let curr: BTreeSet<String> = [
        "tests/a.rs::kept",
        "tests/b.rs::moved_new",
        "tests/a.rs::new_test",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let mut del = entry("tests/a.rs::deleted_eval");
    del.category = "eval_removed".to_string();
    del.added_kind = None;
    let mut moved = entry("tests/a.rs::moved_old");
    moved.category = "semantic_change_replacement".to_string();
    moved.added_kind = None;
    moved.replacement = Some("tests/b.rs::moved_new".to_string());
    let added = entry("tests/a.rs::new_test");
    let valid = TestMigrationLedger {
        baseline_commit: BASELINE_COMMIT.to_string(),
        naming_convention: NAMING_CONVENTION.to_string(),
        entries: vec![del, moved, added],
    };
    valid
        .reconcile_with_sets(&base, &curr)
        .expect("matching sets must reconcile");

    let mut extra_curr = curr.clone();
    extra_curr.insert("tests/a.rs::unregistered_new".to_string());
    let err = valid
        .reconcile_with_sets(&base, &extra_curr)
        .expect_err("unregistered addition must fail");
    assert!(err.contains("unregistered test additions"), "{err}");

    let mut missing_curr = curr.clone();
    missing_curr.remove("tests/a.rs::kept");
    let err = valid
        .reconcile_with_sets(&base, &missing_curr)
        .expect_err("unregistered removal must fail");
    assert!(err.contains("unregistered baseline test removals"), "{err}");

    let mut stale_ledger = valid;
    stale_ledger.entries.push(entry("tests/a.rs::ghost_test"));
    let err = stale_ledger
        .reconcile_with_sets(&base, &curr)
        .expect_err("stale addition must fail");
    assert!(err.contains("stale added/replacement"), "{err}");
}

#[test]
fn midend_ledger_validates_schema_and_entry_rules() {
    let ledger = TestMigrationLedger::load(LEDGER_PATH).expect("load midend migration ledger");
    let mut invalid = ledger.clone();
    invalid.entries[0].reason = " \t\n".to_string();
    let error = invalid
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect_err("blank reason must fail");
    assert!(error.contains("reason"), "{error}");

    let mut invalid = ledger.clone();
    let duplicate = invalid.entries[0].clone();
    invalid.entries.push(duplicate);
    let error = invalid
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect_err("duplicate test name must fail");
    assert!(error.contains("duplicate"), "{error}");

    let added_idx = ledger
        .entries
        .iter()
        .position(|item| item.category == "added")
        .expect("at least one added entry");
    let mut invalid = ledger.clone();
    invalid.entries[added_idx].added_kind = None;
    let error = invalid
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect_err("added entry without added_kind must fail");
    assert!(error.contains("added_kind"), "{error}");
    let mut invalid = ledger.clone();
    invalid.entries[added_idx].added_kind = Some("unknown".to_string());
    let error = invalid
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect_err("unknown added_kind must fail");
    assert!(error.contains("added_kind"), "{error}");
    let mut invalid = ledger.clone();
    invalid.entries[added_idx].category = "unknown".to_string();
    let error = invalid
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect_err("unknown category must fail");
    assert!(error.contains("category"), "{error}");
    let mut non_added = entry("tests/example.rs::non_added");
    non_added.category = "migrated_to_new_frontend".to_string();
    non_added.added_kind = Some("migration_test".to_string());
    non_added.replacement = Some("tests/example.rs::non_added_v2".to_string());
    let mut invalid = ledger.clone();
    invalid.entries.push(non_added);
    let error = invalid
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect_err("non-added entry must not declare added_kind");
    assert!(error.contains("added_kind"), "{error}");
    let mut missing_repl = entry("tests/example.rs::missing_repl");
    missing_repl.category = "semantic_change_replacement".to_string();
    missing_repl.added_kind = None;
    let mut invalid = ledger;
    invalid.entries.push(missing_repl);
    let error = invalid
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect_err("replacement category without replacement target must fail");
    assert!(error.contains("replacement"), "{error}");
}

#[test]
fn midend_ledger_links_classification_and_frontend_ledger() {
    let ledger = TestMigrationLedger::load(LEDGER_PATH).expect("load midend migration ledger");
    let classification = load_json(CLASSIFICATION_PATH);
    let files = classification
        .get("files")
        .and_then(JsonValue::as_object)
        .expect("classification files map");
    let overrides = classification
        .get("overrides")
        .and_then(JsonValue::as_object)
        .expect("classification overrides map");
    let frontend = load_json(FRONTEND_LEDGER_PATH);
    let frontend_entries = frontend
        .get("entries")
        .and_then(JsonValue::as_array)
        .expect("frontend ledger entries");
    let frontend_by_name: BTreeMap<&str, &JsonValue> = frontend_entries
        .iter()
        .filter_map(|entry| {
            entry
                .get("test_name")
                .and_then(JsonValue::as_str)
                .map(|name| (name, entry))
        })
        .collect();

    let json_serializer_class = files
        .get("tests/json_serializers_disagree.rs")
        .and_then(|entry| entry.get("class"))
        .and_then(JsonValue::as_str);
    assert_eq!(
        json_serializer_class,
        Some("Contract"),
        "D292 closure must reclassify tests/json_serializers_disagree.rs as Contract"
    );
    let midend_guard_entry = files
        .get("tests/midend_backend_rewrite_test_migration.rs")
        .expect("midend migration guard must be classified");
    assert_eq!(
        midend_guard_entry.get("class").and_then(JsonValue::as_str),
        Some("Contract")
    );
    for (target, entry) in overrides {
        if target.starts_with("tests/lsp_transport_and_json.rs::")
            || target.starts_with("tests/json_serializers_disagree.rs::")
        {
            assert_ne!(
                entry.get("class").and_then(JsonValue::as_str),
                Some("Characterization"),
                "D292/d371 precision-limit characterization override must be removed: {target}"
            );
        }
    }

    for entry in &ledger.entries {
        if let Some(frontend_entry) = frontend_by_name.get(entry.test_name.as_str()) {
            assert_eq!(
                frontend_entry.get("category").and_then(JsonValue::as_str),
                Some(entry.category.as_str()),
                "category mismatch for {}",
                entry.test_name
            );
            assert_eq!(
                frontend_entry
                    .get("replacement")
                    .and_then(JsonValue::as_str),
                entry.replacement.as_deref(),
                "replacement mismatch for {}",
                entry.test_name
            );
        } else if let Some(target) = entry.replacement.as_deref() {
            // A test added after the frontend baseline is registered there by its
            // current name as `added`; the midend baseline still needs old->new.
            let frontend_entry = frontend_by_name.get(target).unwrap_or_else(|| {
                panic!(
                    "midend replacement target {target} is not registered in frontend migration ledger"
                )
            });
            assert_eq!(
                frontend_entry.get("category").and_then(JsonValue::as_str),
                Some("added"),
                "replacement target {target} must be registered as added in the frontend ledger"
            );
        } else {
            panic!(
                "midend entry {} is not registered in frontend migration ledger",
                entry.test_name
            );
        }
        let affected = entry
            .replacement
            .as_deref()
            .unwrap_or(entry.test_name.as_str());
        let affected_path = affected
            .split_once("::")
            .map(|(path, _)| path)
            .unwrap_or_else(|| panic!("invalid canonical id {affected}"));
        assert!(
            files.contains_key(affected_path),
            "affected test file {affected_path} is not classified in test_classification.json"
        );
    }
}

#[test]
fn midend_ledger_loader_rejects_invalid_inputs() {
    for source in [
        r#"{}"#,
        r#"{"schema_version":1,"entries":[]}"#,
        r#"{"schema_version":2.5,"entries":[]}"#,
        r#"{"schema_version":2,"baseline_commit":"3fe712064b3965f2d08cd5277130ca19cdd47aeb","naming_convention":"<repo-relative-path>::[<nested-mod>::...]<fn_name>","entries":{}}"#,
        r#"{"schema_version":2,"baseline_commit":"3fe712064b3965f2d08cd5277130ca19cdd47aeb","naming_convention":"<repo-relative-path>::[<nested-mod>::...]<fn_name>","entries":[{}]}"#,
        r#"{"schema_version":2,"baseline_commit":"3fe712064b3965f2d08cd5277130ca19cdd47aeb","naming_convention":"<repo-relative-path>::[<nested-mod>::...]<fn_name>","entries":[{"test_name":"tests/x.rs::added","category":"added","reason":"reason","related_item":"Task M0-5"}]}"#,
    ] {
        let directory = TempDir::new("midend_migration_ledger_");
        let path = directory.path().join("ledger.json");
        std::fs::write(&path, source).expect("write invalid ledger");
        TestMigrationLedger::load(path.to_str().expect("ledger path"))
            .expect_err("invalid ledger must be rejected");
    }
}

fn load_json(path: &str) -> JsonValue {
    let resolved = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    let source = std::fs::read_to_string(&resolved)
        .unwrap_or_else(|error| panic!("read {} failed: {error}", resolved.display()));
    json::parse(&source)
        .unwrap_or_else(|error| panic!("parse {} failed: {error}", resolved.display()))
}

fn entry(test_name: &str) -> TestMigrationEntry {
    TestMigrationEntry {
        test_name: test_name.to_string(),
        category: "added".to_string(),
        reason: "midend migration test reason".to_string(),
        related_item: "Task M0-5".to_string(),
        added_kind: Some("migration_test".to_string()),
        replacement: None,
    }
}
