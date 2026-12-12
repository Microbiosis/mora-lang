//! Contract tests for the MORABC02 v7 wire format and its version gate.

use std::path::Path;
use std::process::Command;

use mora::test_support::TempDir;

const V6_FIXTURE: &[u8] = include_bytes!("fixtures/r2_3_ssa_equivalence_v6.morac");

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
fn v7_roundtrips_and_v6_is_rejected_before_decode() {
    let guard = include_str!("core_architecture_guard.rs");
    assert!(
        guard.contains("const BYTECODE_VERSION: u16 = 7;"),
        "the architecture guard must pin the same bytecode version as the codec"
    );

    let directory = TempDir::new("bytecode_v7_roundtrip");
    let source_path = directory.path().join("program.mora");
    let bytecode_path = directory.path().join("program.morac");
    let bytes = build_bytecode(
        r#"
struct Pair {
  left: int
  right: string
}

fn read_pair(p: Pair) -> int {
  return p.left + p.right.byte_len()
}

let n = int(2.0)
let result = read_pair(Pair(left = 30 + n, right = "twelve"))
print(result)
result
"#,
        &directory,
    );
    assert_eq!(&bytes[..8], b"MORABC02");
    assert_eq!(u16::from_le_bytes([bytes[8], bytes[9]]), 7);
    assert_eq!(
        u64::from_le_bytes(bytes[bytes.len() - 8..].try_into().expect("checksum")),
        fnv1a_64(&bytes[..bytes.len() - 8]),
        "the complete v7 payload must be checksummed"
    );
    std::fs::remove_file(source_path).expect("remove source before execution");
    let output = run_bytecode(&bytecode_path);
    assert!(
        output.status.success(),
        "decoded v7 execution failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "38");

    let body_end = V6_FIXTURE.len() - 8;
    assert_eq!(&V6_FIXTURE[..8], b"MORABC02");
    assert_eq!(u16::from_le_bytes([V6_FIXTURE[8], V6_FIXTURE[9]]), 6);
    assert_eq!(
        u64::from_le_bytes(V6_FIXTURE[body_end..].try_into().expect("v6 checksum")),
        fnv1a_64(&V6_FIXTURE[..body_end]),
        "the rejection test must use a checksum-valid v6 artifact"
    );
    let fixture_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/r2_3_ssa_equivalence_v6.morac");
    let rejected = run_bytecode(&fixture_path);
    assert!(!rejected.status.success(), "v6 must not execute");
    let stderr = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        stderr.contains("unsupported bytecode version 6 (expected 7)"),
        "v6 must fail at the version gate before payload decoding: {stderr}"
    );
    assert!(!stderr.contains("checksum mismatch"), "{stderr}");
}

#[test]
fn v7_checksum_valid_layout_corruption_is_rejected() {
    let directory = TempDir::new("bytecode_v7_layout");
    let bytes = build_bytecode("let x = 1 + 2\nx\n", &directory);
    let body = &bytes[..bytes.len() - 8];

    let truncated_path = directory.path().join("truncated.morac");
    std::fs::write(&truncated_path, resign(&body[..body.len() - 1]))
        .expect("write checksum-valid truncated payload");
    let truncated = run_bytecode(&truncated_path);
    assert!(!truncated.status.success());
    assert!(
        String::from_utf8_lossy(&truncated.stderr).contains("unexpected EOF"),
        "truncated v7 payload must fail structural decoding: {}",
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
        "v7 must consume the exact payload layout: {}",
        String::from_utf8_lossy(&trailing.stderr)
    );
}
