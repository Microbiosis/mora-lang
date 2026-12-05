#![cfg(windows)]

//! Contract tests for the plan-driven SDD task gate.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use mora::test_support::TempDir;

const PLAN: &str = r#"# Fixture implementation plan

### Task R1-4: Fixture task

**Files:**
- Create: `src/syntax/{green,red}.rs`
- Modify: `src/syntax/parser/**`
- Modify: `src/one.rs`, `src/two.rs`
- Test: `tests/{gate,cst_v2}.rs::fixture_case`
- Test: `tests/standalone.rs::another_case`
- Modify: none
- Delete: `src/deleted.rs`

**Interfaces:**
- none

### Task R1-5: Next task

**Files:**
- Create: `src/next.rs`
"#;

struct GateFixture {
    _worktree: TempDir,
    worktree: PathBuf,
    plan_path: PathBuf,
    report_path: PathBuf,
    log_path: PathBuf,
    cargo_log_path: PathBuf,
    git_log_path: PathBuf,
}

impl GateFixture {
    fn new() -> Self {
        let worktree = TempDir::new("plan_task_gate");
        let root = worktree.path().to_path_buf();
        for relative in [
            "src/syntax/green.rs",
            "src/syntax/red.rs",
            "src/syntax/parser/mod.rs",
            "src/one.rs",
            "src/two.rs",
            "tests/gate.rs",
            "tests/cst_v2.rs",
            "tests/standalone.rs",
        ] {
            write_file(&root.join(relative), "fixture\n");
        }
        let plan_path = root.join("plan.md");
        let report_path = root.join("report.md");
        std::fs::write(&plan_path, PLAN).expect("write fixture plan");
        std::fs::write(&report_path, "# Task R1-4\n\nCOMPLETE\n").expect("write fixture report");
        Self {
            _worktree: worktree,
            worktree: root.clone(),
            plan_path,
            report_path,
            log_path: root.join("gate.log"),
            cargo_log_path: root.join("cargo-invocations.log"),
            git_log_path: root.join("git-invocations.log"),
        }
    }

    fn run(&self, task_id: &str, verdict: &str, validate_only: bool) -> Output {
        self.run_with_harness(task_id, verdict, validate_only, "")
    }

    fn run_with_harness(
        &self,
        task_id: &str,
        verdict: &str,
        validate_only: bool,
        harness: &str,
    ) -> Output {
        let invocation = TempDir::new("plan_task_gate_invocation");
        let wrapper_path = invocation.path().join("gate.ps1");
        let validate_only = if validate_only { "-ValidateOnly" } else { "" };
        let wrapper = format!(
            r#"$ErrorActionPreference = 'Stop'
{harness}
& {script} -PlanPath {plan} -TaskId {task} -ReportPath {report} -ReviewVerdict {verdict} -Worktree {worktree} -LogPath {log} {validate_only}
"#,
            script = powershell_path(&repository_root().join("scripts/plan_task_gate.ps1")),
            plan = powershell_path(&self.plan_path),
            task = powershell_literal(task_id),
            report = powershell_path(&self.report_path),
            verdict = powershell_literal(verdict),
            worktree = powershell_path(&self.worktree),
            log = powershell_path(&self.log_path),
        );
        std::fs::write(&wrapper_path, wrapper).expect("write gate invocation fixture");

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
            .expect("run plan task gate")
    }

    fn command_harness(&self, git_output: &str, clippy_exit_code: i32) -> String {
        format!(
            r#"function git {{
    [System.IO.File]::AppendAllText({git_log}, (($args -join ' ') + "`n"))
    $global:LASTEXITCODE = 0
    {git_output}
}}
function cargo {{
    [System.IO.File]::AppendAllText({cargo_log}, (($args -join ' ') + "`n"))
    $command = $args -join ' '
    if ($command.StartsWith('clippy ')) {{
        $global:LASTEXITCODE = {clippy_exit_code}
    }}
    else {{
        $global:LASTEXITCODE = 0
    }}
}}
"#,
            git_log = powershell_path(&self.git_log_path),
            cargo_log = powershell_path(&self.cargo_log_path),
            git_output = powershell_literal(git_output),
            clippy_exit_code = clippy_exit_code,
        )
    }

    fn log(&self) -> String {
        std::fs::read_to_string(&self.log_path).expect("read gate log")
    }

    fn cargo_invocations(&self) -> Vec<String> {
        std::fs::read_to_string(&self.cargo_log_path)
            .expect("read cargo invocation log")
            .lines()
            .map(str::to_string)
            .collect()
    }
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn write_file(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().expect("fixture file parent"))
        .expect("create fixture parent directory");
    std::fs::write(path, contents).expect("write fixture file");
}

fn powershell_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn powershell_path(value: &Path) -> String {
    powershell_literal(&value.to_string_lossy())
}

fn combined_output(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    format!("{stdout}{stderr}")
}

#[test]
fn valid_fixture_passes_validate_only_and_logs_success() {
    let fixture = GateFixture::new();

    let output = fixture.run("R1-4", "clean", true);

    assert!(
        output.status.success(),
        "valid fixture failed: {}",
        combined_output(&output)
    );
    let log = fixture.log();
    assert!(log.contains("TaskId: R1-4"), "{log}");
    assert!(
        log.contains(&fixture.plan_path.to_string_lossy().to_string()),
        "{log}"
    );
    assert!(
        log.contains(&fixture.report_path.to_string_lossy().to_string()),
        "{log}"
    );
    assert!(log.contains("ReviewVerdict: clean"), "{log}");
    assert!(log.contains("ValidateOnly: True"), "{log}");
    assert!(log.contains("Result: PASS"), "{log}");
}

#[test]
fn missing_task_fails_and_logs_failure() {
    let fixture = GateFixture::new();

    let output = fixture.run("R9-9", "clean", true);

    assert!(!output.status.success(), "missing task must fail");
    assert!(
        combined_output(&output).contains("R9-9"),
        "{}",
        combined_output(&output)
    );
    let log = fixture.log();
    assert!(log.contains("TaskId: R9-9"), "{log}");
    assert!(log.contains("Result: FAIL"), "{log}");
}

#[test]
fn missing_required_file_fails_and_logs_failure() {
    let fixture = GateFixture::new();
    std::fs::remove_file(fixture.worktree.join("src/syntax/red.rs"))
        .expect("remove required fixture file");

    let output = fixture.run("R1-4", "clean", true);

    assert!(!output.status.success(), "missing required file must fail");
    assert!(
        combined_output(&output).contains("red.rs"),
        "{}",
        combined_output(&output)
    );
    assert!(fixture.log().contains("Result: FAIL"), "{}", fixture.log());
}

#[test]
fn missing_plan_fails_and_logs_failure() {
    let fixture = GateFixture::new();
    std::fs::remove_file(&fixture.plan_path).expect("remove fixture plan");

    let output = fixture.run("R1-4", "clean", true);

    assert!(!output.status.success(), "missing plan must fail");
    assert!(
        combined_output(&output).contains("plan.md"),
        "{}",
        combined_output(&output)
    );
    assert!(fixture.log().contains("Result: FAIL"), "{}", fixture.log());
}

#[test]
fn missing_report_fails_and_logs_failure() {
    let fixture = GateFixture::new();
    std::fs::remove_file(&fixture.report_path).expect("remove fixture report");

    let output = fixture.run("R1-4", "clean", true);

    assert!(!output.status.success(), "missing report must fail");
    assert!(
        combined_output(&output).contains("report.md"),
        "{}",
        combined_output(&output)
    );
    assert!(fixture.log().contains("Result: FAIL"), "{}", fixture.log());
}

#[test]
fn incomplete_report_fails_and_logs_failure() {
    let fixture = GateFixture::new();
    std::fs::write(
        &fixture.report_path,
        "# Task R1-4\n\nImplementation in progress.\n",
    )
    .expect("write incomplete report");

    let output = fixture.run("R1-4", "clean", true);

    assert!(!output.status.success(), "incomplete report must fail");
    assert!(
        combined_output(&output).contains("COMPLETE"),
        "{}",
        combined_output(&output)
    );
    assert!(fixture.log().contains("Result: FAIL"), "{}", fixture.log());
}

#[test]
fn non_clean_review_verdict_fails_and_logs_failure() {
    let fixture = GateFixture::new();

    let output = fixture.run("R1-4", "changes_requested", true);

    assert!(
        !output.status.success(),
        "non-clean review verdict must fail"
    );
    assert!(
        combined_output(&output).contains("clean"),
        "{}",
        combined_output(&output)
    );
    let log = fixture.log();
    assert!(log.contains("ReviewVerdict: changes_requested"), "{log}");
    assert!(log.contains("Result: FAIL"), "{log}");
}

#[test]
fn full_mode_runs_required_commands_and_logs_exit_codes() {
    let fixture = GateFixture::new();
    let harness = fixture.command_harness("", 0);

    let output = fixture.run_with_harness("R1-4", "clean", false, &harness);

    assert!(
        output.status.success(),
        "full-mode fixture failed: {}",
        combined_output(&output)
    );
    assert_eq!(
        fixture.cargo_invocations(),
        vec![
            "fmt --all -- --check",
            "clippy --all-targets --all-features -- -D warnings",
            "test --all-targets -j 1 --no-fail-fast",
            "test --test core_architecture_guard --test doc_link_hygiene --test agent_context_authority",
        ]
    );
    let git_invocations =
        std::fs::read_to_string(&fixture.git_log_path).expect("read git invocation log");
    assert_eq!(git_invocations.trim(), "status --porcelain");
    let log = fixture.log();
    for command in [
        "git status --porcelain",
        "cargo fmt --all -- --check",
        "cargo clippy --all-targets --all-features -- -D warnings",
        "cargo test --all-targets -j 1 --no-fail-fast",
        "cargo test --test core_architecture_guard --test doc_link_hygiene --test agent_context_authority",
    ] {
        assert!(log.contains(&format!("Command: {command}")), "{log}");
    }
    assert_eq!(log.matches("ExitCode: 0").count(), 5, "{log}");
    assert!(log.contains("Result: PASS"), "{log}");
}

#[test]
fn full_mode_rejects_dirty_worktree_without_running_cargo() {
    let fixture = GateFixture::new();
    let harness = fixture.command_harness(" M src/one.rs", 0);

    let output = fixture.run_with_harness("R1-4", "clean", false, &harness);

    assert!(!output.status.success(), "dirty worktree must fail");
    assert!(
        combined_output(&output).contains("not clean"),
        "{}",
        combined_output(&output)
    );
    assert!(
        !fixture.cargo_log_path.exists(),
        "cargo must not run for a dirty worktree"
    );
    let log = fixture.log();
    assert!(log.contains("Command: git status --porcelain"), "{log}");
    assert!(log.contains("Result: FAIL"), "{log}");
}

#[test]
fn failed_cargo_command_fails_and_logs_exit_code() {
    let fixture = GateFixture::new();
    let harness = fixture.command_harness("", 7);

    let output = fixture.run_with_harness("R1-4", "clean", false, &harness);

    assert!(
        !output.status.success(),
        "failed cargo command must fail the gate"
    );
    assert_eq!(fixture.cargo_invocations().len(), 4);
    let log = fixture.log();
    assert!(
        log.contains("Command: cargo clippy --all-targets --all-features -- -D warnings"),
        "{log}"
    );
    assert!(log.contains("ExitCode: 7"), "{log}");
    assert!(log.contains("Result: FAIL"), "{log}");
}
