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
    let fixture = TempDir::new("build_artifact_cleanup_invocation");
    let wrapper_path = fixture.path().join("cleanup.ps1");
    let what_if = if what_if { "-WhatIf" } else { "" };
    let wrapper = format!(
        r#"function Get-CimInstance {{
    param([string]$ClassName, [string]$Filter)
    return
}}
& {script} -Worktree {worktree} -LogPath {log} {what_if}
"#,
        script = powershell_path(&repository_root().join("scripts/clean_build_artifacts.ps1")),
        worktree = powershell_path(worktree),
        log = powershell_path(log_path),
    );
    std::fs::write(&wrapper_path, wrapper).expect("write cleanup invocation fixture");

    Command::new("powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(wrapper_path)
        .current_dir(repository_root())
        .output()
        .expect("run cleanup script")
}

fn combined_output(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    format!("{stdout}{stderr}")
}

fn powershell_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn powershell_path(value: &Path) -> String {
    powershell_literal(&value.to_string_lossy())
}

fn short_path(path: &Path) -> PathBuf {
    let fixture = TempDir::new("build_artifact_cleanup_short_path");
    let script_path = fixture.path().join("short_path.ps1");
    let script = format!(
        r#"Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class MoraCleanupTestNativePaths {{
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern uint GetShortPathName(
        string longPath,
        StringBuilder shortPath,
        uint shortPathCapacity);
}}
'@
$builder = New-Object System.Text.StringBuilder 32768
$length = [MoraCleanupTestNativePaths]::GetShortPathName({path}, $builder, $builder.Capacity)
if ($length -eq 0) {{
    throw 'GetShortPathName failed.'
}}
[Console]::Write($builder.ToString())
"#,
        path = powershell_literal(&path.to_string_lossy()),
    );
    std::fs::write(&script_path, script).expect("write short-path fixture");
    let output = Command::new("powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script_path)
        .output()
        .expect("resolve Windows short path");
    assert!(
        output.status.success(),
        "short-path resolution failed: {}",
        combined_output(&output)
    );
    let resolved = String::from_utf8_lossy(&output.stdout).trim().to_string();
    assert!(
        !resolved.is_empty(),
        "short-path resolution returned no path"
    );
    PathBuf::from(resolved)
}

fn run_cleanup_with_process_command_line(worktree: &Path, command_line: Option<&str>) -> Output {
    let fixture = TempDir::new("build_artifact_cleanup_process_guard");
    let wrapper_path = fixture.path().join("process_guard.ps1");
    let log_path = fixture.path().join("cleanup.log");
    let command_line = match command_line {
        Some(value) => powershell_literal(value),
        None => "$null".to_string(),
    };
    let process_name = if command_line.contains("rustc.exe") {
        "rustc.exe"
    } else {
        "cargo.exe"
    };
    let wrapper = format!(
        r#"function Get-CimInstance {{
    param([string]$ClassName, [string]$Filter)
    if ($ClassName -ne 'Win32_Process') {{
        throw "Unexpected CIM class: $ClassName"
    }}
    [pscustomobject]@{{
        Name = '{process_name}'
        ProcessId = 424242
        CommandLine = {command_line}
    }}
}}
& {script} -Worktree {worktree} -LogPath {log} -WhatIf
"#,
        script = powershell_path(&repository_root().join("scripts/clean_build_artifacts.ps1")),
        worktree = powershell_path(worktree),
        log = powershell_path(&log_path),
    );
    std::fs::write(&wrapper_path, wrapper).expect("write process-guard fixture");

    Command::new("powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(wrapper_path)
        .current_dir(repository_root())
        .output()
        .expect("run cleanup script with process fixture")
}

fn cargo_command(manifest: &Path, target_dir: &Path) -> String {
    format!(
        "cargo build --manifest-path \"{}\" --target-dir \"{}\"",
        manifest.display(),
        target_dir.display()
    )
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

#[test]
fn zero_argument_what_if_uses_the_current_execution_worktree() {
    let (worktree, dummy) = create_worktree();
    let fixture = TempDir::new("build_artifact_cleanup_zero_argument");
    let script_path = fixture
        .path()
        .join("repo/scripts/clean_build_artifacts.ps1");
    std::fs::create_dir_all(script_path.parent().expect("script parent"))
        .expect("create temporary repository scripts directory");
    std::fs::copy(
        repository_root().join("scripts/clean_build_artifacts.ps1"),
        &script_path,
    )
    .expect("copy cleanup script into temporary repository");
    let wrapper_path = fixture.path().join("zero_argument.ps1");
    let wrapper = format!(
        r#"function Get-CimInstance {{
    param([string]$ClassName, [string]$Filter)
    return
}}
& {script} -WhatIf
"#,
        script = powershell_path(&script_path),
    );
    std::fs::write(&wrapper_path, wrapper).expect("write zero-argument fixture");

    let output = Command::new("powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(wrapper_path)
        .current_dir(worktree.path())
        .output()
        .expect("run zero-argument cleanup");

    assert!(
        output.status.success(),
        "zero-argument -WhatIf failed: {}",
        combined_output(&output)
    );
    assert!(
        dummy.is_file(),
        "zero-argument -WhatIf must preserve the current worktree artifact"
    );
    let log_path = fixture.path().join("repo/.superpowers/sdd/cleanup.log");
    let log = std::fs::read_to_string(log_path).expect("read temporary default cleanup log");
    assert!(
        log.contains(worktree.path().to_string_lossy().as_ref()),
        "default log must identify the current worktree: {log}"
    );
    assert!(log.contains("not-run (WhatIf)"), "{log}");
}

#[test]
fn process_guard_matches_canonical_and_alternate_absolute_paths() {
    let (worktree, dummy) = create_worktree();
    let manifest = worktree.path().join("Cargo.toml");
    let target_dir = worktree.path().join("target");
    let short_worktree = short_path(worktree.path());
    let dotted_worktree = worktree
        .path()
        .parent()
        .expect("worktree parent")
        .join("unused")
        .join("..")
        .join(worktree.path().file_name().expect("worktree name"));
    let dotted_manifest = dotted_worktree.join("Cargo.toml");
    let dotted_target = dotted_worktree.join("target");
    let cases = [
        (
            "short 8.3 path",
            cargo_command(
                &short_worktree.join("Cargo.toml"),
                &short_worktree.join("target"),
            ),
        ),
        (
            "dot-segment normalized path",
            cargo_command(&dotted_manifest, &dotted_target),
        ),
        (
            "forward-slash path",
            cargo_command(&manifest, &target_dir).replace('\\', "/"),
        ),
        (
            "extended-length path",
            cargo_command(
                &PathBuf::from(format!("\\\\?\\{}", manifest.display())),
                &PathBuf::from(format!("\\\\?\\{}", target_dir.display())),
            ),
        ),
    ];

    for (label, command_line) in cases {
        let output = run_cleanup_with_process_command_line(worktree.path(), Some(&command_line));
        assert!(
            !output.status.success(),
            "{label} must block cleanup: {command_line}\n{}",
            combined_output(&output)
        );
        assert!(
            combined_output(&output).contains("references this worktree"),
            "{label} must fail through the worktree guard: {command_line}\n{}",
            combined_output(&output)
        );
        assert!(dummy.is_file(), "{label} must preserve artifacts");
    }
}

#[test]
fn process_guard_fails_closed_for_relative_path_references() {
    let (worktree, dummy) = create_worktree();
    let other = TempDir::new("build_artifact_cleanup_relative_source");
    let other_source = other.path().join("lib.rs");
    let cases = [
        (
            "current worktree root",
            "cargo build --manifest-path Cargo.toml --target-dir target".to_string(),
        ),
        (
            "nested process cwd",
            r"cargo build --manifest-path ..\Cargo.toml --target-dir ..\target".to_string(),
        ),
        (
            "drive-relative cargo path",
            r"cargo build --manifest-path C:Cargo.toml --target-dir C:target".to_string(),
        ),
        (
            "root-relative cargo path",
            r"cargo build --manifest-path \Cargo.toml --target-dir \target".to_string(),
        ),
        (
            "relative rustc input",
            r"rustc.exe --crate-name foo --edition=2021 lib.rs --out-dir target".to_string(),
        ),
        (
            "relative rustc --out-dir",
            format!(
                r#"rustc.exe --crate-name foo --edition=2021 "{}" --out-dir target"#,
                other_source.display()
            ),
        ),
        (
            "relative rustc -o",
            format!(
                r#"rustc.exe --crate-name foo --edition=2021 "{}" -o target\foo.exe"#,
                other_source.display()
            ),
        ),
        (
            "relative rustc -L",
            format!(
                r#"rustc.exe --crate-name foo --edition=2021 "{}" -L "dependency=target\deps""#,
                other_source.display()
            ),
        ),
        (
            "relative rustc --emit",
            format!(
                r#"rustc.exe --crate-name foo --edition=2021 "{}" --emit=link=target\foo.exe,dep-info=target\foo.d"#,
                other_source.display()
            ),
        ),
    ];

    for (label, command_line) in cases {
        let output = run_cleanup_with_process_command_line(worktree.path(), Some(&command_line));
        assert!(
            !output.status.success(),
            "{label} relative reference must block cleanup: {command_line}\n{}",
            combined_output(&output)
        );
        assert!(
            combined_output(&output).contains("cannot prove"),
            "{label} must fail closed as unprovable: {command_line}\n{}",
            combined_output(&output)
        );
        assert!(dummy.is_file(), "{label} must preserve artifacts");
    }
}

#[test]
fn process_guard_classifies_rustc_output_path_options() {
    let (worktree, dummy) = create_worktree();
    let other = TempDir::new("build_artifact_cleanup_rustc_source");
    let source = other.path().join("lib.rs");
    let out_dir = worktree.path().join("target/artifacts");
    let output_file = worktree.path().join("target/foo.exe");
    let dependency_dir = worktree.path().join("target/deps");
    let dep_info = worktree.path().join("target/foo.d");
    let cases = [
        (
            "--out-dir",
            format!(
                r#"rustc.exe --crate-name foo --edition=2021 "{}" --out-dir "{}""#,
                source.display(),
                out_dir.display()
            ),
        ),
        (
            "--out-dir=",
            format!(
                r#"rustc.exe --crate-name foo --edition=2021 "{}" --out-dir="{}""#,
                source.display(),
                out_dir.display()
            ),
        ),
        (
            "-o",
            format!(
                r#"rustc.exe --crate-name foo --edition=2021 "{}" -o "{}""#,
                source.display(),
                output_file.display()
            ),
        ),
        (
            "-L with kind",
            format!(
                r#"rustc.exe --crate-name foo --edition=2021 "{}" -L "dependency={}""#,
                source.display(),
                dependency_dir.display()
            ),
        ),
        (
            "-L attached",
            format!(
                r#"rustc.exe --crate-name foo --edition=2021 "{}" -L"dependency={}""#,
                source.display(),
                dependency_dir.display()
            ),
        ),
        (
            "--emit=",
            format!(
                r#"rustc.exe --crate-name foo --edition=2021 "{}" --emit=link="{}",dep-info="{}""#,
                source.display(),
                output_file.display(),
                dep_info.display()
            ),
        ),
        (
            "--emit separate",
            format!(
                r#"rustc.exe --crate-name foo --edition=2021 "{}" --emit link="{}""#,
                source.display(),
                output_file.display()
            ),
        ),
    ];

    for (label, command_line) in cases {
        let output = run_cleanup_with_process_command_line(worktree.path(), Some(&command_line));
        assert!(
            !output.status.success(),
            "{label} must block cleanup: {command_line}\n{}",
            combined_output(&output)
        );
        assert!(
            combined_output(&output).contains("references this worktree"),
            "{label} must match the rustc output path: {command_line}\n{}",
            combined_output(&output)
        );
        assert!(dummy.is_file(), "{label} must preserve artifacts");
    }

    let unrelated = format!(
        r#"rustc.exe --crate-name foo --edition=2021 "{}" --out-dir "{}""#,
        source.display(),
        other.path().join("target").display()
    );
    let output = run_cleanup_with_process_command_line(worktree.path(), Some(&unrelated));
    assert!(
        output.status.success(),
        "absolute rustc paths outside the worktree must be proven unrelated: {unrelated}\n{}",
        combined_output(&output)
    );
    assert!(
        dummy.is_file(),
        "unrelated rustc output must preserve artifacts"
    );
}

#[test]
fn process_guard_tracks_end_of_options_positional_paths() {
    let (worktree, dummy) = create_worktree();
    let other = TempDir::new("build_artifact_cleanup_end_of_options");
    let cases = [
        (
            "relative dash-prefixed input after --",
            r"rustc.exe --edition=2021 -L C:\other -- -dir\lib.rs".to_string(),
            "cannot prove",
        ),
        (
            "absolute worktree input after --",
            format!(
                r#"rustc.exe --edition=2021 -L C:\other -- "{}""#,
                worktree.path().join("target/lib.rs").display()
            ),
            "references this worktree",
        ),
        (
            "absolute unrelated input after --",
            format!(
                r#"rustc.exe --edition=2021 -L C:\other -- "{}""#,
                other.path().join("lib.rs").display()
            ),
            "",
        ),
    ];

    for (label, command_line, expected_message) in cases {
        let output = run_cleanup_with_process_command_line(worktree.path(), Some(&command_line));
        if expected_message.is_empty() {
            assert!(
                output.status.success(),
                "{label} must be proven unrelated: {command_line}\n{}",
                combined_output(&output)
            );
        } else {
            assert!(
                !output.status.success(),
                "{label} must block cleanup: {command_line}\n{}",
                combined_output(&output)
            );
            assert!(
                combined_output(&output).contains(expected_message),
                "{label} must fail with {expected_message:?}: {command_line}\n{}",
                combined_output(&output)
            );
        }
        assert!(
            dummy.is_file(),
            "{label} must preserve artifacts under -WhatIf"
        );
    }
}

#[test]
fn process_guard_treats_rustc_test_as_boolean() {
    let (worktree, dummy) = create_worktree();
    let other = TempDir::new("build_artifact_cleanup_rustc_test");
    let cases = [
        (
            "worktree input",
            format!(
                r#"rustc.exe --test "{}" -L C:\other"#,
                worktree.path().join("target/lib.rs").display()
            ),
            false,
        ),
        (
            "unrelated input",
            format!(
                r#"rustc.exe --test "{}" -L C:\other"#,
                other.path().join("lib.rs").display()
            ),
            true,
        ),
    ];

    for (label, command_line, should_succeed) in cases {
        let output = run_cleanup_with_process_command_line(worktree.path(), Some(&command_line));
        assert_eq!(
            output.status.success(),
            should_succeed,
            "{label} has incorrect --test arity: {command_line}\n{}",
            combined_output(&output)
        );
        if !should_succeed {
            assert!(
                combined_output(&output).contains("references this worktree"),
                "{label} must match the rustc input: {command_line}\n{}",
                combined_output(&output)
            );
        }
        assert!(
            dummy.is_file(),
            "{label} must preserve artifacts under -WhatIf"
        );
    }
}

#[test]
fn process_guard_fails_closed_unless_a_process_is_proven_unrelated() {
    let (worktree, dummy) = create_worktree();
    for command_line in [
        None,
        Some(""),
        Some("   "),
        Some("cargo build"),
        Some("cargo build --manifest-path"),
        Some("cargo build --target-dir"),
        Some(
            r#"cargo build --manifest-path "C:\other\Cargo.toml" --target-dir "C:\other\target" --unknown-path="C:\other\output""#,
        ),
    ] {
        let output = run_cleanup_with_process_command_line(worktree.path(), command_line);
        assert!(
            !output.status.success(),
            "unprovable command line {command_line:?} must block cleanup: {}",
            combined_output(&output)
        );
        assert!(
            dummy.is_file(),
            "unprovable command line {command_line:?} must preserve artifacts"
        );
    }

    let other = TempDir::new("build_artifact_cleanup_unrelated");
    let unrelated_cases = [
        (
            "different absolute worktree",
            cargo_command(
                &other.path().join("Cargo.toml"),
                &other.path().join("target"),
            ),
        ),
        (
            "shared path prefix",
            cargo_command(
                &PathBuf::from(format!("{}-other/Cargo.toml", worktree.path().display())),
                &PathBuf::from(format!("{}-other/target", worktree.path().display())),
            ),
        ),
    ];
    for (label, command_line) in unrelated_cases {
        let output = run_cleanup_with_process_command_line(worktree.path(), Some(&command_line));
        assert!(
            output.status.success(),
            "{label} must be proven unrelated: {command_line}\n{}",
            combined_output(&output)
        );
        assert!(
            dummy.is_file(),
            "{label} must preserve artifacts under -WhatIf"
        );
    }
}
