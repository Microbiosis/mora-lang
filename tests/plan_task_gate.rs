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

### Task R4-4: Documentation gate phase

**Files:**
- Modify: none
"#;

struct GateInputPaths<'a> {
    plan: &'a Path,
    report: &'a Path,
    log: Option<&'a Path>,
}

struct GateFixture {
    _worktree: TempDir,
    worktree: PathBuf,
    plan_path: PathBuf,
    report_path: PathBuf,
    log_path: PathBuf,
    cargo_log_path: PathBuf,
    cargo_cwd_log_path: PathBuf,
    git_log_path: PathBuf,
    git_cwd_log_path: PathBuf,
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
            "src/comma,name.rs",
            "std/sample.mora",
            "examples/sample.mora",
            "tests/gate.rs",
            "tests/cst_v2.rs",
            "tests/standalone.rs",
            "tests/doc_link_hygiene.rs",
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
            cargo_cwd_log_path: root.join("cargo-cwds.log"),
            git_log_path: root.join("git-invocations.log"),
            git_cwd_log_path: root.join("git-cwds.log"),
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
        self.invoke(
            &repository_root(),
            task_id,
            verdict,
            validate_only,
            harness,
            GateInputPaths {
                plan: &self.plan_path,
                report: &self.report_path,
                log: Some(&self.log_path),
            },
        )
    }

    fn invoke(
        &self,
        caller_dir: &Path,
        task_id: &str,
        verdict: &str,
        validate_only: bool,
        harness: &str,
        paths: GateInputPaths<'_>,
    ) -> Output {
        let invocation = TempDir::new("plan_task_gate_invocation");
        let wrapper_path = invocation.path().join("gate.ps1");
        let validate_only = if validate_only { "-ValidateOnly" } else { "" };
        let log_argument = paths
            .log
            .map(|path| format!("-LogPath {}", powershell_path(path)))
            .unwrap_or_default();
        let wrapper = format!(
            r#"$ErrorActionPreference = 'Stop'
{harness}
& {script} -PlanPath {plan} -TaskId {task} -ReportPath {report} -ReviewVerdict {verdict} -Worktree {worktree} {log_argument} {validate_only}
"#,
            script = powershell_path(&repository_root().join("scripts/plan_task_gate.ps1")),
            plan = powershell_path(paths.plan),
            task = powershell_literal(task_id),
            report = powershell_path(paths.report),
            verdict = powershell_literal(verdict),
            worktree = powershell_path(&self.worktree),
            log_argument = log_argument,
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
            .current_dir(caller_dir)
            .output()
            .expect("run plan task gate")
    }

    fn command_harness(&self, git_output: &str, clippy_exit_code: i32) -> String {
        self.command_harness_with_git(&[git_output], 0, clippy_exit_code)
    }

    fn command_harness_with_git(
        &self,
        git_status_outputs: &[&str],
        check_ignore_exit_code: i32,
        clippy_exit_code: i32,
    ) -> String {
        let git_status_outputs = git_status_outputs
            .iter()
            .map(|output| powershell_literal(output))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            r#"$global:GitStatusCall = 0
$global:GitStatusOutputs = @({git_status_outputs})
function git {{
    $command = $args -join ' '
    [System.IO.File]::AppendAllText({git_log}, ($command + "`n"))
    [System.IO.File]::AppendAllText({git_cwd}, ((Get-Location).Path + "`n"))
    if ($command.StartsWith('check-ignore ')) {{
        $global:LASTEXITCODE = {check_ignore_exit_code}
        return
    }}
    if ($command -eq 'status --porcelain') {{
        $index = $global:GitStatusCall
        $global:GitStatusCall++
        if ($index -lt $global:GitStatusOutputs.Count) {{
            $global:GitStatusOutputs[$index]
        }}
        else {{
            $global:GitStatusOutputs[-1]
        }}
        $global:LASTEXITCODE = 0
        return
    }}
    $global:LASTEXITCODE = 0
}}
function cargo {{
    $command = $args -join ' '
    [System.IO.File]::AppendAllText({cargo_log}, ($command + "`n"))
    [System.IO.File]::AppendAllText({cargo_cwd}, ((Get-Location).Path + "`n"))
    if ($command.StartsWith('clippy ')) {{
        $global:LASTEXITCODE = {clippy_exit_code}
    }}
    else {{
        $global:LASTEXITCODE = 0
    }}
}}
"#,
            git_log = powershell_path(&self.git_log_path),
            git_cwd = powershell_path(&self.git_cwd_log_path),
            cargo_log = powershell_path(&self.cargo_log_path),
            cargo_cwd = powershell_path(&self.cargo_cwd_log_path),
            git_status_outputs = git_status_outputs,
            check_ignore_exit_code = check_ignore_exit_code,
            clippy_exit_code = clippy_exit_code,
        )
    }

    fn log(&self) -> String {
        std::fs::read_to_string(&self.log_path).expect("read gate log")
    }

    fn cargo_invocations(&self) -> Vec<String> {
        read_lines(&self.cargo_log_path)
    }

    fn git_invocations(&self) -> Vec<String> {
        read_lines(&self.git_log_path)
    }

    fn cargo_cwds(&self) -> Vec<String> {
        read_lines(&self.cargo_cwd_log_path)
    }

    fn git_cwds(&self) -> Vec<String> {
        read_lines(&self.git_cwd_log_path)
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

fn read_lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .expect("read fixture log")
        .lines()
        .map(str::to_string)
        .collect()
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
fn annotated_file_entries_ignore_parenthetical_tokens_and_require_real_paths() {
    let fixture = GateFixture::new();
    let plan = PLAN.replace(
        "- Modify: `src/syntax/parser/**`",
        "- Modify: `std/**/*.mora`, `examples/**/*.mora` (mechanical `--` → `//` comment migration only)",
    );
    std::fs::write(&fixture.plan_path, plan).expect("write annotated fixture plan");

    let output = fixture.run("R1-4", "clean", true);

    assert!(
        output.status.success(),
        "annotated file entry failed: {}",
        combined_output(&output)
    );
    assert!(fixture.log().contains("Result: PASS"), "{}", fixture.log());

    std::fs::remove_file(fixture.worktree.join("examples/sample.mora"))
        .expect("remove annotated required fixture file");
    let output = fixture.run("R1-4", "clean", true);
    let combined = combined_output(&output);

    assert!(
        !output.status.success(),
        "missing annotated required path must fail"
    );
    assert!(combined.contains("examples/**/*.mora"), "{combined}");
    assert!(
        !combined.contains("Plan path must be worktree-relative: //"),
        "annotation tokens must not be treated as paths: {combined}"
    );
}

#[test]
fn rooted_plan_path_fails_closed() {
    let fixture = GateFixture::new();
    let plan = PLAN.replace(
        "- Modify: `src/syntax/parser/**`",
        r"- Modify: `C:\plan-gate-rooted.rs`",
    );
    std::fs::write(&fixture.plan_path, plan).expect("write rooted-path fixture plan");

    let output = fixture.run("R1-4", "clean", true);
    let combined = combined_output(&output);

    assert!(!output.status.success(), "rooted plan path must fail");
    assert!(
        combined.contains(r"Plan path must be worktree-relative: C:\plan-gate-rooted.rs"),
        "{combined}"
    );
    assert!(fixture.log().contains("Result: FAIL"), "{}", fixture.log());
}

#[test]
fn malformed_backtick_path_spec_fails_closed() {
    let fixture = GateFixture::new();
    let plan = PLAN.replace(
        "- Modify: `src/syntax/parser/**`",
        "- Modify: `src/syntax/parser/**",
    );
    std::fs::write(&fixture.plan_path, plan).expect("write malformed fixture plan");

    let output = fixture.run("R1-4", "clean", true);
    let combined = combined_output(&output);

    assert!(
        !output.status.success(),
        "malformed backtick path spec must fail"
    );
    assert!(combined.contains("Unbalanced backtick"), "{combined}");
    assert!(fixture.log().contains("Result: FAIL"), "{}", fixture.log());
}

#[test]
fn mixed_backticked_and_unbackticked_paths_are_all_required() {
    for payload in [
        "`std/sample.mora`, examples/sample.mora",
        "std/sample.mora, `examples/sample.mora`",
    ] {
        let fixture = GateFixture::new();
        let plan = PLAN.replace(
            "- Modify: `src/syntax/parser/**`",
            &format!("- Modify: {payload}"),
        );
        std::fs::write(&fixture.plan_path, plan).expect("write mixed-path fixture plan");

        let output = fixture.run("R1-4", "clean", true);
        assert!(
            output.status.success(),
            "mixed path list failed: {payload}\n{}",
            combined_output(&output)
        );

        std::fs::remove_file(fixture.worktree.join("examples/sample.mora"))
            .expect("remove mixed-list required fixture file");
        let output = fixture.run("R1-4", "clean", true);
        let combined = combined_output(&output);
        assert!(
            !output.status.success(),
            "missing unbackticked path must fail: {payload}"
        );
        assert!(combined.contains("examples/sample.mora"), "{combined}");
    }
}

#[test]
fn mixed_path_list_rejects_rooted_unbackticked_path() {
    for payload in [
        r"`src/one.rs`, C:\plan-gate-rooted.rs",
        r"C:\plan-gate-rooted.rs, `src/one.rs`",
    ] {
        let fixture = GateFixture::new();
        let plan = PLAN.replace(
            "- Modify: `src/syntax/parser/**`",
            &format!("- Modify: {payload}"),
        );
        std::fs::write(&fixture.plan_path, plan).expect("write rooted mixed-path fixture plan");

        let output = fixture.run("R1-4", "clean", true);
        let combined = combined_output(&output);
        assert!(
            !output.status.success(),
            "rooted path in mixed list must fail: {payload}"
        );
        assert!(
            combined.contains(r"Plan path must be worktree-relative: C:\plan-gate-rooted.rs"),
            "{combined}"
        );
    }
}

#[test]
fn mixed_path_list_rejects_empty_top_level_items() {
    for payload in [
        "`src/one.rs`,, src/two.rs",
        "`src/one.rs`,",
        "`src/one.rs`, ,src/two.rs",
    ] {
        let fixture = GateFixture::new();
        let plan = PLAN.replace(
            "- Modify: `src/syntax/parser/**`",
            &format!("- Modify: {payload}"),
        );
        std::fs::write(&fixture.plan_path, plan).expect("write empty-item fixture plan");

        let output = fixture.run("R1-4", "clean", true);
        let combined = combined_output(&output);
        assert!(
            !output.status.success(),
            "empty top-level item must fail: {payload}"
        );
        assert!(combined.contains("Empty path"), "{combined}");
    }
}

#[test]
fn empty_path_specs_fail_closed() {
    for payload in ["", "``", "` `"] {
        let fixture = GateFixture::new();
        let plan = PLAN.replace(
            "- Modify: `src/syntax/parser/**`",
            &format!("- Modify: {payload}"),
        );
        std::fs::write(&fixture.plan_path, plan).expect("write empty-spec fixture plan");

        let output = fixture.run("R1-4", "clean", true);
        let combined = combined_output(&output);
        assert!(
            !output.status.success(),
            "empty path spec must fail: {payload:?}"
        );
        assert!(combined.contains("Empty path"), "{combined}");
    }
}

#[test]
fn unbalanced_parenthetical_annotations_fail_closed() {
    for payload in [
        "src/one.rs (see docs",
        "src/one.rs )",
        "`src/one.rs` (outer (inner)",
    ] {
        let fixture = GateFixture::new();
        let plan = PLAN.replace(
            "- Modify: `src/syntax/parser/**`",
            &format!("- Modify: {payload}"),
        );
        std::fs::write(&fixture.plan_path, plan).expect("write unbalanced-annotation fixture plan");

        let output = fixture.run("R1-4", "clean", true);
        let combined = combined_output(&output);
        assert!(
            !output.status.success(),
            "unbalanced annotation must fail: {payload}"
        );
        assert!(
            combined.contains("Unbalanced parenthetical annotation"),
            "{combined}"
        );
    }
}

#[test]
fn annotation_only_payload_fails_structurally() {
    for payload in ["(annotation only)", "(`annotation only`)"] {
        let fixture = GateFixture::new();
        let plan = PLAN.replace(
            "- Modify: `src/syntax/parser/**`",
            &format!("- Modify: {payload}"),
        );
        std::fs::write(&fixture.plan_path, plan).expect("write annotation-only fixture plan");

        let output = fixture.run("R1-4", "clean", true);
        let combined = combined_output(&output);
        assert!(
            !output.status.success(),
            "annotation-only payload must fail: {payload}"
        );
        assert!(
            combined.contains("no path outside parenthetical annotations"),
            "{combined}"
        );
        assert!(
            !combined.contains("Missing required plan paths"),
            "{combined}"
        );
    }
}

#[test]
fn unbackticked_path_with_backticked_annotation_is_preserved() {
    let fixture = GateFixture::new();
    let plan = PLAN.replace(
        "- Modify: `src/syntax/parser/**`",
        "- Modify: src/one.rs (see `docs/mora-spec.md`)",
    );
    std::fs::write(&fixture.plan_path, plan).expect("write unbackticked annotated fixture plan");

    let output = fixture.run("R1-4", "clean", true);
    assert!(
        output.status.success(),
        "unbackticked annotated path failed: {}",
        combined_output(&output)
    );

    std::fs::remove_file(fixture.worktree.join("src/one.rs"))
        .expect("remove unbackticked annotated fixture file");
    let output = fixture.run("R1-4", "clean", true);
    let combined = combined_output(&output);
    assert!(
        !output.status.success(),
        "missing unbackticked annotated path must fail"
    );
    assert!(combined.contains("src/one.rs"), "{combined}");
}

#[test]
fn nested_annotations_ignore_backticks_and_commas() {
    let fixture = GateFixture::new();
    let plan = PLAN.replace(
        "- Modify: `src/syntax/parser/**`",
        "- Modify: src/one.rs (outer (inner `token,with,commas`))",
    );
    std::fs::write(&fixture.plan_path, plan).expect("write nested-annotation fixture plan");

    let output = fixture.run("R1-4", "clean", true);

    assert!(
        output.status.success(),
        "nested annotation failed: {}",
        combined_output(&output)
    );
}

#[test]
fn commas_inside_backticked_paths_are_not_list_separators() {
    let fixture = GateFixture::new();
    let plan = PLAN.replace(
        "- Modify: `src/syntax/parser/**`",
        "- Modify: `src/comma,name.rs`",
    );
    std::fs::write(&fixture.plan_path, plan).expect("write quoted-comma fixture plan");

    let output = fixture.run("R1-4", "clean", true);

    assert!(
        output.status.success(),
        "comma inside backticked path failed: {}",
        combined_output(&output)
    );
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
            "test --test core_architecture_guard --test agent_context_authority",
        ]
    );
    assert_eq!(
        fixture.git_invocations(),
        vec![
            "check-ignore -q -- gate.log",
            "status --porcelain",
            "status --porcelain",
        ]
    );
    let worktree = fixture.worktree.to_string_lossy().to_string();
    assert_eq!(fixture.cargo_cwds(), vec![worktree.clone(); 4]);
    assert_eq!(fixture.git_cwds(), vec![worktree; 3]);
    let log = fixture.log();
    for command in [
        "git check-ignore -q -- gate.log",
        "git status --porcelain",
        "cargo fmt --all -- --check",
        "cargo clippy --all-targets --all-features -- -D warnings",
        "cargo test --all-targets -j 1 --no-fail-fast",
        "cargo test --test core_architecture_guard --test agent_context_authority",
    ] {
        assert!(log.contains(&format!("Command: {command}")), "{log}");
    }
    assert_eq!(log.matches("ExitCode: 0").count(), 7, "{log}");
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

#[test]
fn incomplete_token_report_fails_and_logs_failure() {
    let fixture = GateFixture::new();
    std::fs::write(&fixture.report_path, "# Task R1-4\n\nINCOMPLETE\n")
        .expect("write adversarial incomplete report");

    let output = fixture.run("R1-4", "clean", true);

    assert!(!output.status.success(), "INCOMPLETE must fail");
    assert!(
        combined_output(&output).contains("INCOMPLETE"),
        "{}",
        combined_output(&output)
    );
    assert!(fixture.log().contains("Result: FAIL"), "{}", fixture.log());
}

#[test]
fn not_complete_report_fails_and_logs_failure() {
    let fixture = GateFixture::new();
    std::fs::write(&fixture.report_path, "# Task R1-4\n\nNOT COMPLETE\n")
        .expect("write adversarial not-complete report");

    let output = fixture.run("R1-4", "clean", true);

    assert!(!output.status.success(), "NOT COMPLETE must fail");
    assert!(
        combined_output(&output).contains("NOT COMPLETE"),
        "{}",
        combined_output(&output)
    );
    assert!(fixture.log().contains("Result: FAIL"), "{}", fixture.log());
}

#[test]
fn supported_complete_report_formats_pass_validate_only() {
    let fixture = GateFixture::new();

    for report in [
        "# Task R1-4\n\nStatus: COMPLETE\n",
        "# Task R1-4\n\nCOMPLETE.\n",
        "# Task R1-4\n\nStatus: COMPLETE\nThe gate rejects INCOMPLETE and NOT COMPLETE.\n",
    ] {
        std::fs::write(&fixture.report_path, report).expect("write complete report format");
        let output = fixture.run("R1-4", "clean", true);
        assert!(
            output.status.success(),
            "supported report format failed: {report}\n{}",
            combined_output(&output)
        );
    }
}

#[test]
fn implementation_plan_defines_task_61_gate_identity() {
    let plan = include_str!("../docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md");

    assert!(
        plan.contains("### Task 61: Establish the plan-driven task gate"),
        "Task 61 identity is missing from the implementation plan"
    );
    for path in [
        "scripts/plan_task_gate.ps1",
        "tests/plan_task_gate.rs",
        "docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md",
        "tests/test_classification.json",
        "tests/frontend_rewrite_test_migration.json",
        "tests/frontend_rewrite_test_migration.rs",
    ] {
        assert!(plan.contains(path), "Task 61 plan section omits {path}");
    }
}

#[test]
fn default_log_path_uses_target_directory() {
    let fixture = GateFixture::new();

    let output = fixture.invoke(
        &repository_root(),
        "R1-4",
        "clean",
        true,
        "",
        GateInputPaths {
            plan: &fixture.plan_path,
            report: &fixture.report_path,
            log: None,
        },
    );

    assert!(
        output.status.success(),
        "default-log fixture failed: {}",
        combined_output(&output)
    );
    assert!(
        fixture.worktree.join("target/plan-task-gate.log").is_file(),
        "default log must be target/plan-task-gate.log"
    );
    assert!(
        !fixture.log_path.exists(),
        "explicit fixture log must not be used"
    );
}

#[test]
fn worktree_controls_command_cwd_and_relative_paths() {
    let fixture = GateFixture::new();
    let caller = TempDir::new("plan_task_gate_caller");
    let harness = fixture.command_harness("", 0);

    let output = fixture.invoke(
        caller.path(),
        "R1-4",
        "clean",
        false,
        &harness,
        GateInputPaths {
            plan: Path::new("plan.md"),
            report: Path::new("report.md"),
            log: Some(Path::new("target/gate.log")),
        },
    );

    assert!(
        output.status.success(),
        "different-CWD fixture failed: {}",
        combined_output(&output)
    );
    assert!(fixture.worktree.join("target/gate.log").is_file());
    assert!(!caller.path().join("target/gate.log").exists());
    let worktree = fixture.worktree.to_string_lossy().to_string();
    assert_eq!(fixture.cargo_cwds(), vec![worktree.clone(); 4]);
    assert_eq!(fixture.git_cwds(), vec![worktree; 3]);
}

#[test]
fn post_r4_4_full_mode_runs_doc_link_hygiene() {
    let fixture = GateFixture::new();
    std::fs::write(&fixture.report_path, "# Task R4-4\n\nCOMPLETE\n")
        .expect("write post-R4-4 report");
    let harness = fixture.command_harness("", 0);

    let output = fixture.run_with_harness("R4-4", "clean", false, &harness);

    assert!(
        output.status.success(),
        "post-R4-4 fixture failed: {}",
        combined_output(&output)
    );
    assert_eq!(
        fixture.cargo_invocations().last(),
        Some(&"test --test core_architecture_guard --test doc_link_hygiene --test agent_context_authority".to_string())
    );
    assert!(fixture.log().contains("Result: PASS"), "{}", fixture.log());
}

#[test]
fn post_r4_4_missing_doc_link_hygiene_fails_before_cargo() {
    let fixture = GateFixture::new();
    std::fs::remove_file(fixture.worktree.join("tests/doc_link_hygiene.rs"))
        .expect("remove doc link hygiene fixture");
    std::fs::write(&fixture.report_path, "# Task R4-4\n\nCOMPLETE\n")
        .expect("write post-R4-4 report");
    let harness = fixture.command_harness("", 0);

    let output = fixture.run_with_harness("R4-4", "clean", false, &harness);

    assert!(
        !output.status.success(),
        "post-R4-4 missing doc_link_hygiene must fail"
    );
    assert!(
        combined_output(&output).contains("doc_link_hygiene"),
        "{}",
        combined_output(&output)
    );
    assert!(
        !fixture.cargo_log_path.exists(),
        "cargo must not run when a required post-R4-4 target is missing"
    );
}

#[test]
fn full_mode_rejects_unignored_log_without_running_cargo() {
    let fixture = GateFixture::new();
    let harness = fixture.command_harness_with_git(&[""], 1, 0);

    let output = fixture.run_with_harness("R1-4", "clean", false, &harness);

    assert!(!output.status.success(), "unignored log path must fail");
    assert!(
        combined_output(&output).contains("not ignored"),
        "{}",
        combined_output(&output)
    );
    assert!(
        !fixture.cargo_log_path.exists(),
        "cargo must not run with an unignored in-worktree log"
    );
    assert!(
        !fixture.log_path.exists(),
        "failure logging must not dirty the worktree through an unignored path"
    );
}

#[test]
fn full_mode_rechecks_cleanliness_after_pass_log() {
    let fixture = GateFixture::new();
    let harness = fixture.command_harness_with_git(&["", " M gate.log"], 0, 0);

    let output = fixture.run_with_harness("R1-4", "clean", false, &harness);

    assert!(
        !output.status.success(),
        "post-log worktree dirtiness must fail the gate"
    );
    assert!(
        combined_output(&output).contains("after writing the PASS log"),
        "{}",
        combined_output(&output)
    );
    assert_eq!(fixture.cargo_invocations().len(), 4);
    assert_eq!(
        fixture
            .git_invocations()
            .iter()
            .filter(|command| *command == "status --porcelain")
            .count(),
        2
    );
    let log = fixture.log();
    assert!(log.contains("Result: PASS"), "{log}");
    assert!(log.contains("Result: FAIL"), "{log}");
}
