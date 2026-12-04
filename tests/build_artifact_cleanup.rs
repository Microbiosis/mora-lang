#![cfg(windows)]

//! Contract tests for the SDD post-review build-artifact cleanup script.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use mora::test_support::TempDir;

const MANIFEST: &str = r#"[package]
name = "cleanup_fixture"
version = "0.0.0"
edition = "2024"
"#;
const CACHEDIR_TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n";

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn create_worktree() -> (TempDir, PathBuf) {
    let worktree = TempDir::new("build_artifact_cleanup");
    std::fs::write(worktree.path().join("Cargo.toml"), MANIFEST).expect("write fixture manifest");
    std::fs::create_dir_all(worktree.path().join("src")).expect("create fixture source directory");
    std::fs::write(worktree.path().join("src/lib.rs"), "").expect("write fixture library");
    let dummy = worktree.path().join("target/debug/dummy");
    std::fs::create_dir_all(dummy.parent().expect("dummy parent")).expect("create fixture target");
    std::fs::write(worktree.path().join("target/CACHEDIR.TAG"), CACHEDIR_TAG)
        .expect("write fixture cache tag");
    std::fs::write(&dummy, "build artifact").expect("write fixture artifact");
    (worktree, dummy)
}

fn run_cleanup(worktree: &Path, log_path: &Path, what_if: bool) -> Output {
    let script = repository_root().join("scripts/clean_build_artifacts.ps1");
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script)
        .arg("-Worktree")
        .arg(worktree)
        .arg("-LogPath")
        .arg(log_path)
        .current_dir(repository_root());
    if what_if {
        command.arg("-WhatIf");
    }
    command.output().expect("run cleanup script")
}

fn combined_output(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    format!("{stdout}{stderr}")
}

#[test]
fn what_if_preserves_artifacts_and_logs_the_intended_command() {
    let (worktree, dummy) = create_worktree();
    let log_path = worktree.path().join("cleanup.log");

    let output = run_cleanup(worktree.path(), &log_path, true);

    assert!(
        output.status.success(),
        "cleanup -WhatIf failed: {}",
        combined_output(&output)
    );
    assert!(dummy.is_file(), "-WhatIf must preserve the dummy artifact");
    let log = std::fs::read_to_string(&log_path).expect("read cleanup log");
    assert!(log.contains("cargo clean --target-dir"), "{log}");
    assert!(log.contains("ExitCode"), "{log}");
    assert!(log.contains("WhatIf"), "{log}");
    assert!(
        log.contains(worktree.path().to_string_lossy().as_ref()),
        "{log}"
    );
}

#[test]
fn real_invocation_removes_target_and_logs_cargo_output() {
    let (worktree, dummy) = create_worktree();
    let log_path = worktree.path().join("cleanup.log");

    let output = run_cleanup(worktree.path(), &log_path, false);
    let log = std::fs::read_to_string(&log_path).unwrap_or_default();

    assert!(
        output.status.success(),
        "cleanup failed: {}\n{log}",
        combined_output(&output)
    );
    assert!(
        !dummy.exists(),
        "cargo clean must remove the dummy artifact"
    );
    assert!(
        !worktree.path().join("target").exists(),
        "cargo clean must remove the target directory"
    );
    assert!(log.contains("ExitCode: 0"), "{log}");
    assert!(log.contains("CargoOutput:"), "{log}");
    assert!(log.to_ascii_lowercase().contains("removed"), "{log}");
}

#[test]
fn missing_manifest_fails_without_deleting_anything() {
    let worktree = TempDir::new("build_artifact_cleanup_missing_manifest");
    let dummy = worktree.path().join("target/debug/dummy");
    std::fs::create_dir_all(dummy.parent().expect("dummy parent")).expect("create fixture target");
    std::fs::write(&dummy, "build artifact").expect("write fixture artifact");
    let log_path = worktree.path().join("cleanup.log");

    let output = run_cleanup(worktree.path(), &log_path, false);

    assert!(!output.status.success(), "missing Cargo.toml must fail");
    assert!(
        dummy.is_file(),
        "missing Cargo.toml must preserve artifacts"
    );
    assert!(
        worktree.path().join("target").is_dir(),
        "missing Cargo.toml must preserve the target directory"
    );
    assert!(
        combined_output(&output).contains("Cargo.toml"),
        "failure must identify the missing manifest: {}",
        combined_output(&output)
    );
}
