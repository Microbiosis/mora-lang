#![cfg(windows)]

//! Contract test for reliable direct-child peak-working-set measurement.

use std::path::Path;
use std::process::Command;

#[test]
fn self_check_requires_non_zero_peak_working_set_for_real_child() {
    let repository_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let script = repository_root.join("scripts/measure_example_memory.ps1");
    let output = Command::new("powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script)
        .arg("-SelfCheckOnly")
        .current_dir(repository_root)
        .output()
        .expect("run example memory measurement self-check");

    assert!(
        output.status.success(),
        "self-check failed with {}: {}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let peak = stdout
        .lines()
        .find_map(|line| line.strip_prefix("SELF_CHECK_PEAK_WORKING_SET_BYTES="))
        .unwrap_or_else(|| panic!("self-check did not report peak working set:\n{stdout}"));
    let peak = peak
        .parse::<i64>()
        .unwrap_or_else(|error| panic!("invalid self-check peak working set {peak:?}: {error}"));
    assert!(
        peak > 0,
        "real child process silently recorded zero peak working set: {stdout}"
    );
    assert!(
        stdout.lines().any(|line| line == "SELF_CHECK_PASS"),
        "self-check did not report PASS:\n{stdout}"
    );
}
