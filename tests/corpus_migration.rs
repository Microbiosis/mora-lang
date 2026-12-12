//! R4-3 corpus migration contracts: deterministic v2 syntax, lossless CST, and CLI behavior.

use std::path::{Path, PathBuf};
use std::process::Command;

use mora::migrate::migrate_source;
use mora::syntax::format::format_document;
use mora::syntax::parse_green_v2;
use mora::test_support::TempDir;

fn versioned_mora_files() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path
                .extension()
                .is_some_and(|extension| extension == "mora")
            {
                out.push(path);
            }
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for directory in ["std", "examples", "tests/conformance"] {
        walk(&root.join(directory), &mut files);
    }
    files.sort();
    files
}

#[test]
fn all_versioned_mora_files_parse_and_format_idempotently() {
    let files = versioned_mora_files();
    assert_eq!(files.len(), 31, "versioned corpus file count changed");
    for path in files {
        let source = std::fs::read_to_string(&path).expect("read versioned Mora source");
        let parsed = parse_green_v2(&source);
        assert_eq!(
            parsed.text(),
            source,
            "CST must be lossless: {}",
            path.display()
        );
        assert!(
            parsed.diagnostics().is_empty(),
            "{}: {:?}",
            path.display(),
            parsed.diagnostics()
        );
        let once = format_document(&source);
        let twice = format_document(&once);
        assert_eq!(
            once,
            twice,
            "formatting is not idempotent: {}",
            path.display()
        );
    }
}

#[test]
fn v2_module_visibility_and_attribute_syntax_parses() {
    let source = r#"mod "m"
use "n"
pub fn f(x: int): int {
  let mut y = x
  y = y + 1
  return y
}
pub struct S {
  value: int #[tag(json="value")]
}
"#;
    let parsed = parse_green_v2(source);
    assert!(
        parsed.diagnostics().is_empty(),
        "{:?}",
        parsed.diagnostics()
    );
    assert_eq!(parsed.text(), source);
}

#[test]
fn v2_module_and_use_dependencies_close_in_module_graph() {
    let graph = mora::typeck::modules::graph::ModuleGraph::from_sources(&[
        (
            "root",
            "mod \"b\"\nuse \"c\"\npub fn answer(): int {\n  return b_value + c_value\n}\n",
        ),
        (
            "b",
            "pub let b_value = 20\nfn hidden_b(): int {\n  return 0\n}\n",
        ),
        ("c", "pub let c_value = 22\n"),
    ])
    .expect("mod/use dependencies must close");
    let exports = graph.exports("root").expect("root exports");
    assert!(exports.contains_key("answer"));
    assert!(exports.contains_key("b_value"));
    assert!(exports.contains_key("c_value"));
    assert!(!exports.contains_key("hidden_b"));
}

#[test]
fn unpack_brace_block_is_followed_by_statements() {
    let source = "let x = unpack a as b: int {\n  b\n}\nassert(x == 1)\n";
    let parsed = parse_green_v2(source);
    println!("{:#?}", parsed.diagnostics());
    assert!(parsed.diagnostics().is_empty());
}

#[test]
fn migration_diagnostics_retain_old_and_new_spans() {
    let source = "import \"m\"\nlet x = 1 2\n";
    let diagnostics = migrate_source(source).expect_err("invalid expression must fail migration");
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.reason.contains("unsupported"))
        .expect("unsupported-token diagnostic");
    assert!(diagnostic.old_span.start < source.len());
    assert!(diagnostic.old_span.end <= source.len());
    assert!(diagnostic.new_span.start <= diagnostic.new_span.end);
    assert!(!diagnostic.reason.is_empty());
    let migrated_prefix = "mod \"m\"\nlet x = 1 2\n";
    assert_eq!(
        &source[diagnostic.old_span.start..diagnostic.old_span.end],
        &migrated_prefix[diagnostic.new_span.start..diagnostic.new_span.end]
    );
}

#[test]
fn migration_never_silently_drops_unsupported_significant_tokens() {
    let source = "let x = 1 2\n";
    let diagnostics = migrate_source(source).expect_err("adjacent literals must fail migration");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| &source[diagnostic.old_span.start..diagnostic.old_span.end] == "2"),
        "the unsupported literal must be reported: {diagnostics:?}"
    );
}

#[test]
fn mechanical_migration_covers_every_exported_declaration_kind() {
    let source = r#"export task f()
end
export let VALUE = 1
export struct S
end
export enum E
A
end
export type Alias = int
export trait T
end
export impl S
end
export macro m()
1
end
"#;
    let migrated = migrate_source(source).expect("migrate exported declarations");
    for declaration in [
        "pub fn f()",
        "pub let VALUE = 1",
        "pub struct S",
        "pub enum E",
        "pub type Alias = int",
        "pub trait T",
        "pub impl S",
        "pub macro m()",
    ] {
        assert!(
            migrated.contains(declaration),
            "missing {declaration:?}:\n{migrated}"
        );
    }
    assert!(!migrated.contains("export"));
}

#[test]
fn cli_migrate_check_and_apply_are_deterministic() {
    let temp = TempDir::new("r4-3-cli-migrate");
    let first = temp.path().join("a.mora");
    let second = temp.path().join("b.mora");
    std::fs::write(&first, "task f()\nreturn 1\nend\n").expect("write first fixture");
    std::fs::write(&second, "import \"m\"\n").expect("write second fixture");
    let binary = env!("CARGO_BIN_EXE_mora");

    let check = Command::new(binary)
        .args(["migrate", "--check"])
        .arg(temp.path())
        .output()
        .expect("run migrate --check");
    assert_eq!(check.status.code(), Some(1), "{check:?}");
    assert!(
        check.stdout.is_empty(),
        "check mode must be pipe-clean: {check:?}"
    );
    assert!(
        check.stderr.is_empty(),
        "check mode must be pipe-clean: {check:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&first).expect("read unchanged first fixture"),
        "task f()\nreturn 1\nend\n"
    );

    let apply = Command::new(binary)
        .arg("migrate")
        .arg(temp.path())
        .output()
        .expect("run migrate apply");
    assert_eq!(apply.status.code(), Some(0), "{apply:?}");
    assert!(
        apply.stderr.is_empty(),
        "apply mode must be pipe-clean: {apply:?}"
    );
    let output = String::from_utf8(apply.stdout).expect("UTF-8 migrate output");
    assert!(output.contains("a.mora"));
    assert!(output.contains("b.mora"));
    assert!(output.find("a.mora") < output.find("b.mora"));

    let check_after = Command::new(binary)
        .args(["migrate", "--check"])
        .arg(temp.path())
        .output()
        .expect("run migrate --check after apply");
    assert_eq!(check_after.status.code(), Some(0), "{check_after:?}");
    assert!(check_after.stdout.is_empty());
    assert!(check_after.stderr.is_empty());
}
