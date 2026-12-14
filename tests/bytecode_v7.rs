//! Contract tests for the MORABC02 v8 wire format and its version gate.

use std::path::Path;
use std::process::Command;

use mora::test_support::TempDir;

const V6_FIXTURE: &[u8] = include_bytes!("fixtures/r2_3_ssa_equivalence_v6.morac");
const V7_FIXTURE: &[u8] = include_bytes!("fixtures/r5_ssa_equivalence_v7.morac");

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn resign(body: &[u8]) -> Vec<u8> {
    let mut bytes = body.to_vec();
    bytes.extend_from_slice(&fnv1a_64(body).to_le_bytes());
    bytes
}

fn build_bytecode(source: &str, directory: &TempDir) -> Vec<u8> {
    let source_path = directory.path().join("program.mora");
    let bytecode_path = directory.path().join("program.morac");
    std::fs::write(&source_path, source).expect("write test source");
    let output = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args([
            "build",
            "--bytecode",
            source_path.to_str().expect("UTF-8 source path"),
            "-o",
            bytecode_path.to_str().expect("UTF-8 bytecode path"),
        ])
        .output()
        .expect("run mora build --bytecode");
    assert!(
        output.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::read(bytecode_path).expect("read v7 bytecode")
}

fn run_bytecode(path: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mora"))
        .arg(path)
        .output()
        .expect("run bytecode")
}

#[test]
fn v8_roundtrips_and_v6_v7_are_rejected_before_decode() {
    let guard = include_str!("core_architecture_guard.rs");
    assert!(
        guard.contains("const BYTECODE_VERSION: u16 = 8;"),
        "the architecture guard must pin the same bytecode version as the codec"
    );

    let directory = TempDir::new("bytecode_v8_roundtrip");
    let source_path = directory.path().join("program.mora");
    let bytecode_path = directory.path().join("program.morac");
    let bytes = build_bytecode(
        r#"
struct Pair {
  left: int
  right: string
}

enum Choice {
  Some(int)
  None
}

fn read_pair(p: Pair) -> int {
  let base = match p {
    Pair { left: l, right: r } -> l + r.byte_len()
  }
  let bonus = match Choice::Some(2) {
    Choice::Some(v) -> v
    Choice::None -> 0
  }
  return base + bonus
}

let n = int(2.0)
let result = read_pair(Pair(left = 28 + n, right = "twelve"))
print(result)
result
"#,
        &directory,
    );
    assert_eq!(&bytes[..8], b"MORABC02");
    assert_eq!(u16::from_le_bytes([bytes[8], bytes[9]]), 8);
    assert_eq!(
        u64::from_le_bytes(bytes[bytes.len() - 8..].try_into().expect("checksum")),
        fnv1a_64(&bytes[..bytes.len() - 8]),
        "the complete v8 payload must be checksummed"
    );
    std::fs::remove_file(source_path).expect("remove source before execution");
    let output = run_bytecode(&bytecode_path);
    assert!(
        output.status.success(),
        "decoded v8 execution failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "38");

    for (version, fixture, rel_path) in [
        (
            6u16,
            V6_FIXTURE,
            "tests/fixtures/r2_3_ssa_equivalence_v6.morac",
        ),
        (
            7u16,
            V7_FIXTURE,
            "tests/fixtures/r5_ssa_equivalence_v7.morac",
        ),
    ] {
        let body_end = fixture.len() - 8;
        assert_eq!(&fixture[..8], b"MORABC02");
        assert_eq!(u16::from_le_bytes([fixture[8], fixture[9]]), version);
        assert_eq!(
            u64::from_le_bytes(fixture[body_end..].try_into().expect("fixture checksum")),
            fnv1a_64(&fixture[..body_end]),
            "the rejection test must use a checksum-valid v{version} artifact"
        );
        let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel_path);
        let rejected = run_bytecode(&fixture_path);
        assert!(!rejected.status.success(), "v{version} must not execute");
        let stderr = String::from_utf8_lossy(&rejected.stderr);
        assert!(
            stderr.contains(&format!(
                "unsupported bytecode version {version} (expected 8)"
            )),
            "v{version} must fail at the version gate before payload decoding: {stderr}"
        );
        assert!(!stderr.contains("checksum mismatch"), "{stderr}");
    }
}

#[test]
fn v7_checksum_valid_layout_corruption_is_rejected() {
    let directory = TempDir::new("bytecode_v8_layout");
    let bytes = build_bytecode("let x = 1 + 2\nx\n", &directory);
    let body = &bytes[..bytes.len() - 8];

    let truncated_path = directory.path().join("truncated.morac");
    std::fs::write(&truncated_path, resign(&body[..body.len() - 1]))
        .expect("write checksum-valid truncated payload");
    let truncated = run_bytecode(&truncated_path);
    assert!(!truncated.status.success());
    assert!(
        String::from_utf8_lossy(&truncated.stderr).contains("unexpected EOF"),
        "truncated v8 payload must fail structural decoding: {}",
        String::from_utf8_lossy(&truncated.stderr)
    );

    let mut with_trailing_byte = body.to_vec();
    with_trailing_byte.push(0);
    let trailing_path = directory.path().join("trailing.morac");
    std::fs::write(&trailing_path, resign(&with_trailing_byte))
        .expect("write checksum-valid payload with trailing byte");
    let trailing = run_bytecode(&trailing_path);
    assert!(!trailing.status.success());
    assert!(
        String::from_utf8_lossy(&trailing.stderr).contains("trailing 1 unread bytes"),
        "v8 must consume the exact payload layout: {}",
        String::from_utf8_lossy(&trailing.stderr)
    );
}
