//! `MORABC02` 确定性字节码编解码（本目录按方向拆分，纯移动）。
//!
//! - `mod.rs`：包结构与版本常量、FNV-1a 校验、顶层 `encode_package` /
//!   `decode_package` / `is_bytecode_bytes` 入口、单元测试；
//! - `encode.rs`：编码侧（ByteWriter + write_*）；
//! - `decode.rs`：解码侧（ByteReader + read_*）。
//!
//! 编码格式为 LEB128 + FNV-1a 64 位校验；两侧必须逐字段对称。

use std::collections::BTreeMap;

use crate::common::builtins::BuiltinKind;
use crate::common::{BinaryOp, ScalarValue};
use crate::error::{MoraError, MoraResult};
use crate::mir::control::ir::{ControlProgram, verify_program};

/// File & payload magic header for Mora AOT SSA bytecode (`MORABC02`).
pub(crate) const BYTECODE_MAGIC: &[u8; 8] = b"MORABC02";
/// Binary wire format version.
///
/// `7` serializes the lowered [`ControlProgram`] only. It removes the global-preservation
/// policy and local-name metadata, making the layout incompatible with v6. Older artifacts
/// are rejected by the version gate and must be rebuilt from source.
///
/// Type-checking conclusions have no post-decode consumer: lowering has already materialized
/// their runtime effects in this program (resolved callees and field slots, cast operations,
/// effect/handler CFGs, ownership annotations, and compiled kernels). Re-serializing the
/// source-keyed `TypeckResults` tables would therefore add unused payload, not preserve a
/// required plan.
pub const BYTECODE_VERSION: u16 = 7;

const MAX_COLLECTION_LEN: usize = 1_000_000;
const MAX_STR_LEN: usize = 64 * 1024 * 1024;
const MAX_PATTERN_DEPTH: usize = 128;

/// Complete AOT-compiled package: optimized entry [`ControlProgram`] + precompiled transitive modules.
#[derive(Debug, Clone)]
pub struct CompiledPackage {
    pub opt_level: u8,
    pub entry: ControlProgram,
    pub modules: BTreeMap<String, ControlProgram>,
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn corrupt(msg: impl Into<String>) -> MoraError {
    MoraError::Serialization(format!("corrupt MORABC02 bytecode: {}", msg.into()))
}

mod decode;
mod encode;

use decode::{ByteReader, read_program};
use encode::{ByteWriter, write_program};

/// Serialize a verified [`CompiledPackage`] into deterministic `MORABC02` binary bytecode.
pub(crate) fn encode_package(pkg: &CompiledPackage) -> MoraResult<Vec<u8>> {
    verify_program(&pkg.entry)?;
    for mod_prog in pkg.modules.values() {
        verify_program(mod_prog)?;
    }

    let mut w = ByteWriter::new();
    w.buf.extend_from_slice(BYTECODE_MAGIC);
    w.write_u16(BYTECODE_VERSION);
    w.write_u8(pkg.opt_level);
    write_program(&mut w, &pkg.entry)?;

    w.write_len(pkg.modules.len())?;
    for (mod_path, mod_prog) in &pkg.modules {
        w.write_str(mod_path)?;
        write_program(&mut w, mod_prog)?;
    }

    let csum = fnv1a_64(&w.buf);
    w.write_u64(csum);
    Ok(w.buf)
}

/// Deserialize and structurally verify a `MORABC02` binary bytecode package.
pub(crate) fn decode_package(data: &[u8]) -> MoraResult<CompiledPackage> {
    // Minimum size: 8 magic + 2 version + 1 opt + 8 checksum = 19 bytes.
    if data.len() < 19 {
        return Err(corrupt("payload too short"));
    }
    if &data[..8] != BYTECODE_MAGIC {
        return Err(corrupt("invalid magic header (expected MORABC02)"));
    }
    let body_end = data.len() - 8;
    let expected_csum = u64::from_le_bytes(data[body_end..].try_into().expect("8-byte checksum"));
    let actual_csum = fnv1a_64(&data[..body_end]);
    if expected_csum != actual_csum {
        return Err(corrupt("FNV-1a checksum mismatch"));
    }

    let mut r = ByteReader::new(&data[8..body_end]);
    let version = r.read_u16()?;
    if version != BYTECODE_VERSION {
        return Err(corrupt(format!(
            "unsupported bytecode version {version} (expected {BYTECODE_VERSION})"
        )));
    }
    let opt_level = r.read_u8()?;
    let entry = read_program(&mut r)?;

    let n_mods = r.read_len(MAX_COLLECTION_LEN)?;
    let mut modules = BTreeMap::new();
    for _ in 0..n_mods {
        let mod_path = r.read_str()?;
        let mod_prog = read_program(&mut r)?;
        modules.insert(mod_path, mod_prog);
    }

    if r.pos != r.data.len() {
        return Err(corrupt(format!(
            "trailing {} unread bytes in bytecode payload",
            r.data.len() - r.pos
        )));
    }

    Ok(CompiledPackage {
        opt_level,
        entry,
        modules,
    })
}

/// Return true if `bytes` begins with the `MORABC02` AOT bytecode magic header.
pub(crate) fn is_bytecode_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= BYTECODE_MAGIC.len() && &bytes[..BYTECODE_MAGIC.len()] == BYTECODE_MAGIC
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::mir::control::ir::ControlInst;
    use crate::mir::control::{OptLevel, optimize_program};

    use crate::runtime::vm::execute_program;
    use crate::value::Value;

    /// 用测试侧单一管线辅助编译成 ControlProgram。
    ///
    /// codec 只关心「任意 ControlProgram 的字节码往返」，不关心类型诊断；类型错误
    /// 由宽松降低照常产出程序（与旧前端只解析+降低的测试口径一致）。
    fn compile_control(src: &str) -> ControlProgram {
        crate::test_support::pipeline::compile_with_opt(src, Some(OptLevel::Aggressive))
            .expect("compile program")
            .0
    }

    #[test]
    fn roundtrip_complex_control_program_preserves_semantics() {
        let src = r#"
struct Pair {
  a: int
  b: int = 10
}

enum Choice {
  Left(int)
  Right(string)
}

trait Scorable {
  fn score(self) -> int
}

impl Scorable for Pair {
  fn score(self) -> int {
    return self.a * 2 + self.b
  }
}

effect Ask(int): int

fn run_all(x: int = 3) -> int {
  let p = Pair(a=x)
  let c = Choice::Left(p.score())
  let base = match c {
    Choice::Left(n) -> n
    Choice::Right(_) -> 0
  }
  let eff_val = handle Ask {
    let v = perform Ask(base)
    v + 1
  } {
    resume(__arg0 + 5)
  }
  let ch = channel(2)
  ch.send(eff_val)
  select {
    case v = ch.recv() => print(v)
    default -> print(-1)
  }
  let got = eff_val
  let t = Tensor::full([2, 3], 2.0)
  let sl = t[0..1, 1..3]
  let mut n = 0
  no_grad {
    n = int(sl.sum())
  }
  return got + n
}

run_all(7)
"#;
        let mut prog = compile_control(src);
        optimize_program(&mut prog, OptLevel::Aggressive);
        let pkg = CompiledPackage {
            opt_level: 2,
            entry: prog,
            modules: BTreeMap::new(),
        };
        let encoded = encode_package(&pkg).expect("encode MORABC02");
        assert!(is_bytecode_bytes(&encoded));
        assert_eq!(&encoded[8..10], &7u16.to_le_bytes(), "expected v7 header");
        // Decoded program must verify and execute identically without re-parsing!
        let decoded = decode_package(&encoded).expect("decode MORABC02");
        assert_eq!(decoded.opt_level, 2);

        let mut core = crate::test_support::pipeline::runtime();
        let (val, _) = execute_program(Arc::new(decoded.entry), &mut core).expect("execute");
        // Pair(7, 10).score() = 24 -> Ask(+5) = 29 -> +1 = 30 -> sl has 2 elems of 2.0 => sum 4 -> 34
        assert_eq!(val, Value::Int(34));
    }

    #[test]
    fn corrupt_bytecode_is_rejected_cleanly() {
        let prog = compile_control("let x = 1 + 2\nx\n");
        let pkg = CompiledPackage {
            opt_level: 1,
            entry: prog,
            modules: BTreeMap::new(),
        };
        let encoded = encode_package(&pkg).expect("encode");

        // 1. Bit flip caught by FNV-1a checksum
        let mut flipped = encoded.clone();
        flipped[12] ^= 0xff;
        assert!(
            decode_package(&flipped)
                .expect_err("bitflip must fail")
                .to_string()
                .contains("checksum mismatch")
        );

        // 2. Bad magic caught immediately
        let mut bad_magic = encoded.clone();
        bad_magic[0] = b'X';
        assert!(
            decode_package(&bad_magic)
                .expect_err("bad magic must fail")
                .to_string()
                .contains("invalid magic")
        );

        // 3. Truncated buffer rejected cleanly
        assert!(decode_package(&encoded[..10]).is_err());
    }

    #[test]
    fn stale_bytecode_version_is_rejected_before_any_decode() {
        // This fixture was produced at fbda7ff with the real v6 payload, including the
        // global-preservation policy and local-name metadata. R3-4 removed both fields,
        // so v6 must fail at the version gate rather than decode an incompatible layout.
        let old_v6 = include_bytes!("../../../../tests/fixtures/r2_3_ssa_equivalence_v6.morac");
        assert_eq!(&old_v6[..8], BYTECODE_MAGIC.as_slice());
        assert_eq!(u16::from_le_bytes([old_v6[8], old_v6[9]]), 6);

        let err = decode_package(old_v6).expect_err("old v6 bytecode must be rejected");
        assert_eq!(
            err.to_string(),
            format!(
                "serialization error: corrupt MORABC02 bytecode: unsupported bytecode version 6 (expected {BYTECODE_VERSION})"
            ),
            "old v6 must be rejected by the version gate, not checksum or payload decoding"
        );
    }

    #[test]
    fn fresh_local_cell_morabc02_opcode_51_roundtrip() {
        let src = r#"
fn make_counters() -> list<int> {
  let mut fns: list<any> = []
  for base in [10, 20, 30] {
    let mut acc = base
    let f = fn() {
      acc = acc + 1
      return acc
    }
    fns = fns.push(f)
  }
  let mut out: list<int> = []
  for f in fns {
    out = out.push(f())
  }
  for f in fns {
    out = out.push(f())
  }
  return out
}
make_counters()
"#;
        let mut prog = compile_control(src);
        optimize_program(&mut prog, OptLevel::Aggressive);
        let has_fresh = prog.functions.iter().any(|f| {
            f.blocks.iter().any(|b| {
                b.insts
                    .iter()
                    .any(|i| matches!(i, ControlInst::FreshLocalCell(_)))
            })
        });
        assert!(
            has_fresh,
            "expected ControlInst::FreshLocalCell in lowered loop"
        );

        let pkg = CompiledPackage {
            opt_level: 2,
            entry: prog,
            modules: BTreeMap::new(),
        };
        let encoded = encode_package(&pkg).expect("encode MORABC02 with opcode 51");
        let decoded = decode_package(&encoded).expect("decode MORABC02 with opcode 51");
        let decoded_has_fresh = decoded.entry.functions.iter().any(|f| {
            f.blocks.iter().any(|b| {
                b.insts
                    .iter()
                    .any(|i| matches!(i, ControlInst::FreshLocalCell(_)))
            })
        });
        assert!(
            decoded_has_fresh,
            "decoded program must preserve FreshLocalCell"
        );

        let mut core = crate::test_support::pipeline::runtime();
        let (val, _) =
            execute_program(Arc::new(decoded.entry), &mut core).expect("execute decoded");
        assert_eq!(
            val,
            Value::List(
                vec![
                    Value::Int(11),
                    Value::Int(21),
                    Value::Int(31),
                    Value::Int(12),
                    Value::Int(22),
                    Value::Int(32),
                ]
                .into(),
            )
        );
    }

    #[test]
    fn roundtrip_try_and_defer_opcodes_52_53_54() {
        let src = r#"
enum Res<T, E> {
  Ok(T)
  Err(E)
}

let log = atom([])

fn step(x: int) -> Res<int, string> {
  if x < 0 {
    return Res::Err("neg")
  }
  return Res::Ok(x * 10)
}

fn run(a: int, b: int) -> Res<int, string> {
  defer swap(log, fn(xs) => xs.push("d1"))
  let v1 = step(a)?
  defer {
    swap(log, fn(xs) => xs.push("d2"))
  }
  let v2 = step(b)?
  return Res::Ok(v1 + v2)
}

let r1 = run(2, 3)
let r2 = run(2, -1)
let out_ok = match r1 {
  Res::Ok(v) -> v
  Res::Err(_) -> -1
}
let out_err = match r2 {
  Res::Ok(_) -> ""
  Res::Err(e) -> e
}
[out_ok, out_err, deref(log)]
"#;
        let mut prog = compile_control(src);
        optimize_program(&mut prog, OptLevel::Aggressive);

        let has_try_probe = prog.functions.iter().any(|f| {
            f.blocks.iter().any(|b| {
                b.insts
                    .iter()
                    .any(|i| matches!(i, ControlInst::TryProbe(_, _)))
            })
        });
        let has_try_unwrap = prog.functions.iter().any(|f| {
            f.blocks.iter().any(|b| {
                b.insts
                    .iter()
                    .any(|i| matches!(i, ControlInst::TryUnwrap(_, _)))
            })
        });
        let has_push_defer = prog.functions.iter().any(|f| {
            f.blocks.iter().any(|b| {
                b.insts
                    .iter()
                    .any(|i| matches!(i, ControlInst::PushDefer { .. }))
            })
        });
        assert!(has_try_probe && has_try_unwrap && has_push_defer);

        let pkg = CompiledPackage {
            opt_level: 2,
            entry: prog,
            modules: BTreeMap::new(),
        };
        let encoded = encode_package(&pkg).expect("encode MORABC02 with opcodes 52..54");
        let decoded = decode_package(&encoded).expect("decode MORABC02 with opcodes 52..54");

        let mut core = crate::test_support::pipeline::runtime();
        let (val, _) =
            execute_program(Arc::new(decoded.entry), &mut core).expect("execute decoded try+defer");
        assert_eq!(
            val,
            Value::List(
                vec![
                    Value::Int(50),
                    Value::String("neg".to_string()),
                    Value::List(
                        vec![
                            Value::String("d2".to_string()),
                            Value::String("d1".to_string()),
                            Value::String("d2".to_string()),
                            Value::String("d1".to_string()),
                        ]
                        .into(),
                    ),
                ]
                .into(),
            )
        );
    }

    #[test]
    fn roundtrip_perceus_opcodes_55_to_60_and_kill_masks() {
        let src = r#"
fbip_reset_stats()

struct Pair {
  a: dict<string, int>
  b: int
}

fn inspect_len(d: dict<string, int>) -> int {
  return d.len()
}

fn rebuild(p: Pair) -> Pair {
  return Pair(a = p.a.set("x", 9), b = p.b + 1)
}

fn branch_use(cond: bool, x: dict<string, int>) -> int {
  let tmp = {"unused": 1}
  let n0 = inspect_len(x)
  if cond {
    return x.set("k", n0).len()
  } else {
    return n0
  }
}

let mut g = {"a": 1}
g = g.set("b", 2)
let p = rebuild(Pair(a = {"m": 1}, b = 4))
let n1 = inspect_len(g)
let n2 = branch_use(false, g)
let st = fbip_stats()
[n1, n2, p.a.len(), p.b, st.get("dict_inplace_reuses"), st.get("borrowed_call_elisions")]
"#;
        let mut prog = compile_control(src);
        optimize_program(&mut prog, OptLevel::Aggressive);

        let has_move_local = prog.functions.iter().any(|f| {
            f.blocks.iter().any(|b| {
                b.insts
                    .iter()
                    .any(|i| matches!(i, ControlInst::MoveLocal(_, _)))
            })
        });
        let has_borrow_local = prog.functions.iter().any(|f| {
            f.blocks.iter().any(|b| {
                b.insts
                    .iter()
                    .any(|i| matches!(i, ControlInst::BorrowLocal(_, _)))
            })
        });
        let has_proj_field = prog.functions.iter().any(|f| {
            f.blocks.iter().any(|b| {
                b.insts
                    .iter()
                    .any(|i| matches!(i, ControlInst::ProjectField { .. }))
            })
        });
        let has_move_global = prog.functions.iter().any(|f| {
            f.blocks.iter().any(|b| {
                b.insts
                    .iter()
                    .any(|i| matches!(i, ControlInst::MoveGlobal(_, _)))
            })
        });
        let has_drop = prog.functions.iter().any(|f| {
            f.blocks.iter().any(|b| {
                b.insts
                    .iter()
                    .any(|i| matches!(i, ControlInst::DropLocal(_) | ControlInst::DropReg(_)))
            })
        });
        let has_borrow = prog
            .functions
            .iter()
            .any(|f| f.param_borrows.contains(&true));
        let has_kill_mask = prog.functions.iter().any(|f| {
            f.blocks.iter().any(|b| {
                b.inst_kill_masks.iter().any(|m| !m.is_empty()) || !b.term_kill_mask.is_empty()
            })
        });
        assert!(has_move_local, "expected MoveLocal in Perceus IR");
        assert!(has_borrow_local, "expected BorrowLocal in Perceus IR");
        assert!(has_proj_field, "expected ProjectField in Perceus IR");
        assert!(has_move_global, "expected MoveGlobal in Perceus IR");
        assert!(has_drop, "expected DropLocal/DropReg in Perceus IR");
        assert!(has_borrow, "expected inferred borrowed parameter");
        assert!(has_kill_mask, "expected non-zero Perceus kill masks");

        let pkg = CompiledPackage {
            opt_level: 2,
            entry: prog,
            modules: BTreeMap::new(),
        };
        let encoded = encode_package(&pkg).expect("encode MORABC02 with Perceus opcodes 55..60");
        let decoded =
            decode_package(&encoded).expect("decode MORABC02 with Perceus opcodes 55..60");

        let mut core = crate::test_support::pipeline::runtime();
        let (val, _) =
            execute_program(Arc::new(decoded.entry), &mut core).expect("execute decoded Perceus");
        let Value::List(items) = val else {
            panic!("expected list result");
        };
        assert_eq!(items.get(0), Some(&Value::Int(2)));
        assert_eq!(items.get(1), Some(&Value::Int(2)));
        assert_eq!(items.get(2), Some(&Value::Int(2)));
        assert_eq!(items.get(3), Some(&Value::Int(5)));
        match items.get(4) {
            Some(Value::Int(reuses)) => {
                assert!(
                    *reuses >= 2,
                    "expected dict_inplace_reuses >= 2, got {reuses}"
                )
            }
            other => panic!("expected int reuse count, got {other:?}"),
        }
        match items.get(5) {
            Some(Value::Int(borrows)) => {
                assert!(
                    *borrows >= 1,
                    "expected borrowed_call_elisions >= 1, got {borrows}"
                )
            }
            other => panic!("expected int borrowed call count, got {other:?}"),
        }
    }

    #[test]
    fn morabc02_roundtrips_trace_value_and_grad_dag_builtin_tag_53() {
        let src = r#"
let x = tensor([1.0, -2.0, 3.0])
let dag = trace_value_and_grad_dag(fn(a) { (a * a + a.relu()).sum() }, x)
let out = dag.run_multi(x)
[out.len(), float(out[0].item()), float(out[1][0]), float(out[1][1]), float(out[1][2])]
"#;
        let prog = compile_control(src);
        let pkg = CompiledPackage {
            opt_level: 2,
            entry: prog,
            modules: BTreeMap::new(),
        };
        let encoded = encode_package(&pkg).expect("encode MORABC02 with tag 53");
        let decoded = decode_package(&encoded).expect("decode MORABC02 with tag 53");
        let mut core = crate::test_support::pipeline::runtime();
        let (val, _) =
            execute_program(Arc::new(decoded.entry), &mut core).expect("execute decoded tag 53");
        let Value::List(items) = val else {
            panic!("expected list result");
        };
        assert_eq!(items.get(0), Some(&Value::Int(2)));
        assert_eq!(items.get(1), Some(&Value::Float(18.0)));
        assert_eq!(items.get(2), Some(&Value::Float(3.0)));
        assert_eq!(items.get(3), Some(&Value::Float(-4.0)));
        assert_eq!(items.get(4), Some(&Value::Float(7.0)));
    }

    #[test]
    fn morabc02_v7_roundtrips_project_field_slots() {
        let src = r#"
struct Pair {
  left: int
  right: string
}

fn score(p: Pair) -> int {
  return p.left + p.right.byte_len()
}

score(Pair(left = 30, right = "twelve"))
"#;
        let prog = compile_control(src);
        let pkg = CompiledPackage {
            opt_level: 2,
            entry: prog,
            modules: BTreeMap::new(),
        };
        let encoded = encode_package(&pkg).expect("encode MORABC02 v7");
        let decoded = decode_package(&encoded).expect("decode MORABC02 v7");
        let score_fn = decoded
            .entry
            .functions
            .iter()
            .find(|f| f.name.map(|s| decoded.entry.symbols.resolve(s)) == Some("score"))
            .expect("decoded score fn");
        let slots: Vec<(String, Option<u32>)> = score_fn
            .blocks
            .iter()
            .flat_map(|b| b.insts.iter())
            .filter_map(|inst| match inst {
                crate::mir::control::ir::ControlInst::ProjectField { field, slot, .. } => {
                    Some((decoded.entry.symbols.resolve(*field).to_string(), *slot))
                }
                _ => None,
            })
            .collect();
        assert!(
            slots.contains(&("left".to_string(), Some(0)))
                && slots.contains(&("right".to_string(), Some(1))),
            "expected preserved static slots in decoded v7 IR: {slots:?}"
        );
        let mut core = crate::test_support::pipeline::runtime();
        let (val, _) =
            execute_program(Arc::new(decoded.entry), &mut core).expect("execute decoded v7");
        assert_eq!(val, Value::Int(36));
    }
}
