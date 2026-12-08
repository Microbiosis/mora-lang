//! Foundation #2 regression suite:
//! - Fixed-slot contiguous `StructFields` representation & compile-time `ProjectField { slot: Some(idx) }`
//! - Perceus/FBIP in-place struct field extraction + sibling order independence + multi-shot CoW safety
//! - First-class `result<T, E>` HM pattern typing, variant/arity validation, and strict `?` propagation
//! - Cross-stdlib `result<T, string>` composability (`std/math/bigint` + `std/nn/safetensors` + `std/nn/gguf`)
//! - `MORABC02` v6 bytecode serialization round-trip preserving compile-time struct field slots

use std::process::Command;
use std::sync::Arc;

use mora::mir::control::{ControlInst, OptLevel, optimize_program};
use mora::runtime::vm::execute_program;
use mora::test_support::TempDir;
use mora::test_support::pipeline::{compile, errors_of, runtime};
use mora::value::Value;

fn typecheck_errors(src: &str) -> Vec<String> {
    let (_, witnesses) =
        compile(src).unwrap_or_else(|e| panic!("compile failed:\n{src}\nerr: {e}"));
    errors_of(&witnesses)
        .into_iter()
        .map(|e| format!("{e:?}"))
        .collect()
}

fn check_and_run_with_opt(src: &str, opt: OptLevel) -> Value {
    let (mut prog, witnesses) =
        compile(src).unwrap_or_else(|e| panic!("compile failed:\n{src}\nerr: {e}"));
    let errs = errors_of(&witnesses);
    assert!(errs.is_empty(), "unexpected type errors:\n{src}\n{errs:?}");
    optimize_program(&mut prog, opt);
    let mut core = runtime();
    let (val, _) = execute_program(Arc::new(prog), &mut core)
        .unwrap_or_else(|e| panic!("unexpected runtime error:\n{src}\n{e}"));
    val
}

fn check_and_run(src: &str) -> Value {
    check_and_run_with_opt(src, OptLevel::Basic)
}

#[test]
fn struct_fields_fixed_slot_layout_and_compile_time_project_slot() {
    let src = r#"
import "std/math/bigint"

struct Record
  first: int
  second: string
  third: list<int>
end

task sum_fields(r: Record, b: BigInt): int
  return r.first + r.second.byte_len() + r.third.len() + b.sign + b.limbs.len()
end

let rec = Record(first = 10, second = "hello", third = [1, 2, 3])
let big = bigint_from_int(42)
let total = sum_fields(rec, big)
assert_eq(total, 20)
rec
"#;

    let (mut prog, witnesses) = compile(src).expect("compile struct program");
    let errs = errors_of(&witnesses);
    assert!(errs.is_empty(), "expected 0 type errors, got: {errs:?}");
    optimize_program(&mut prog, OptLevel::Basic);

    // Inspect IR: every `ProjectField` inside `sum_fields` must carry a compile-time `slot: Some(idx)`.
    let sum_fn = prog
        .functions
        .iter()
        .find(|f| f.name.map(|s| prog.symbols.resolve(s)) == Some("sum_fields"))
        .expect("compiled sum_fields function");
    let mut resolved_slots: Vec<(String, Option<u32>)> = Vec::new();
    for block in &sum_fn.blocks {
        for inst in &block.insts {
            if let ControlInst::ProjectField { field, slot, .. } = inst {
                resolved_slots.push((prog.symbols.resolve(*field).to_string(), *slot));
            }
        }
    }
    assert!(
        resolved_slots.contains(&("first".to_string(), Some(0))),
        "expected Record.first at slot 0: {resolved_slots:?}"
    );
    assert!(
        resolved_slots.contains(&("second".to_string(), Some(1))),
        "expected Record.second at slot 1: {resolved_slots:?}"
    );
    assert!(
        resolved_slots.contains(&("third".to_string(), Some(2))),
        "expected Record.third at slot 2: {resolved_slots:?}"
    );
    // Imported stdlib struct `BigInt` (`sign` = slot 0, `limbs` = slot 1) must also get static slots.
    assert!(
        resolved_slots.contains(&("sign".to_string(), Some(0))),
        "expected imported BigInt.sign at slot 0: {resolved_slots:?}"
    );
    assert!(
        resolved_slots.contains(&("limbs".to_string(), Some(1))),
        "expected imported BigInt.limbs at slot 1: {resolved_slots:?}"
    );

    // Inspect runtime `StructInstance`: contiguous slot slice matches declaration order.
    let mut core = runtime();
    let (val, _) = execute_program(Arc::new(prog), &mut core).expect("run struct program");
    let Value::StructInstance { def, fields, .. } = val else {
        panic!("expected StructInstance, got {val:?}");
    };
    assert_eq!(def.name, "Record");
    assert_eq!(def.field_index("first"), Some(0));
    assert_eq!(def.field_index("second"), Some(1));
    assert_eq!(def.field_index("third"), Some(2));
    assert_eq!(def.field_index("missing"), None);
    assert_eq!(fields.len(), 3);
    assert_eq!(fields.get_slot(0), Some(&Value::Int(10)));
    assert_eq!(
        fields.get_slot(1),
        Some(&Value::String("hello".to_string()))
    );
    assert_eq!(
        fields.get_slot(2),
        Some(&Value::List(
            vec![Value::Int(1), Value::Int(2), Value::Int(3)].into()
        ))
    );
}

#[test]
fn struct_perceus_inplace_projection_sibling_order_and_cow_isolation() {
    let src = r#"
struct Payload
  first: list<int>
  second: bytes
  third: string
end

task consume_reverse_order(): list<int>
  let p = Payload(first = [10, 20], second = b"abc", third = "ok")
  let c = p.third
  let b = p.second
  let a = p.first
  return [a.len(), b.len(), c.byte_len()]
end

-- Multi-shot algebraic effect over a shared struct must preserve Copy-on-Write isolation
task multi_shot_isolation(): list<int>
  let shared = Payload(first = [1, 2, 3], second = b"xy", third = "hi")
  let sum_out = handle Choice {
    let pick = perform Choice()
    let xs = shared.first.push(pick)
    xs.len() + shared.second.len() + pick
  } {
    resume(10) + resume(20)
  }
  return [sum_out, shared.first.len()]
end

fbip_reset_stats()
let rev = consume_reverse_order()
let stats_after_rev = fbip_stats()
let iso = multi_shot_isolation()
[rev[0], rev[1], rev[2], iso[0], iso[1], stats_after_rev.get("struct_inplace_projections")]
"#;

    let out = check_and_run_with_opt(src, OptLevel::Basic);
    let Value::List(xs) = out else {
        panic!("expected list, got {out:?}");
    };
    let v = xs.to_vec();
    assert_eq!(v[0], Value::Int(2));
    assert_eq!(v[1], Value::Int(3));
    assert_eq!(v[2], Value::Int(2));
    assert_eq!(v[3], Value::Int(42)); // (4 + 2 + 10) + (4 + 2 + 20)
    assert_eq!(v[4], Value::Int(3)); // original `shared.first` untouched
    let Value::Int(mora_hits) = v[5] else {
        panic!("expected int struct_inplace_projections, got {:?}", v[5]);
    };
    assert!(
        mora_hits >= 3,
        "expected >= 3 Perceus in-place struct projections in consume_reverse_order, got {mora_hits}"
    );
}

#[test]
fn struct_defaults_tags_json_eq_display_destructure_and_layer() {
    let src = r#"
struct Config
  name: string = "mini" @tag(json="model_name")
  note: string = "" @tag(json="hidden,omitempty")
  layers: int = 4
  weight: any = nil @tag(param="true")
end

let c1 = Config(weight = Tensor::ones([2, 2], "f32"))
let c2 = Config(name = "mini", note = "", layers = 4, weight = Tensor::ones([2, 2], "f32"))
assert(c1 == c2, "fixed-slot struct structural equality")
assert(str(c1).contains("Config {"), "struct display")

let d = c1.to_dict()
assert_eq(d.get("name"), "mini")
assert_eq(d.get("layers"), 4)

-- Struct pattern destructuring (including `..` rest pattern)
let extracted = match c1 with
  Config { layers: l, name: n, .. } -> n + ":" + str(l)
  _ -> "bad"
end
assert_eq(extracted, "mini:4")

-- JSON `@tag(json=...)` honoring field names and `omitempty`
struct WireItem
  id: int = 7 @tag(json="item_id")
  opt: string = "" @tag(json="opt,omitempty")
  secret: string = "skip_me" @tag(json="-")
end

let encoded = json.stringify(WireItem())
assert(encoded.contains("\"item_id\":7"), "custom json tag key")
assert(!encoded.contains("opt"), "omitempty skips empty string")
assert(!encoded.contains("secret"), "json=- omits field")

-- Layer parameters & state_dict roundtrip on slot-backed struct
let ps = c1.parameters()
assert_eq(ps.len(), 1)
let sd = c1.state_dict()
assert(sd.get("weight") != nil)
let c3 = c1.load_state_dict({"weight": Tensor::full([2, 2], 5.0, "f32")})
assert_eq(float(c3.weight[0, 0]), 5.0)
true
"#;

    assert_eq!(check_and_run(src), Value::Bool(true));
}

#[test]
fn builtin_result_typed_match_pattern_binding_and_static_rejection() {
    let valid_src = r#"
struct BoxVal
  score: int
  label: string
end

task make_box(ok: bool): result<BoxVal, string>
  if ok then
    return Ok(BoxVal(score = 41, label = "gold"))
  end
  return Err("failed: bad input")
end

let a = match make_box(true) with
  Ok(v) -> v.score + 1
  Err(e) -> e.byte_len()
end

let b = match make_box(false) with
  Ok(v) -> v.label
  Err(e) -> if e.contains("failed") then "caught" else "missed" end
end

[str(a), b]
"#;

    assert_eq!(
        check_and_run(valid_src),
        Value::List(
            vec![
                Value::String("42".to_string()),
                Value::String("caught".to_string()),
            ]
            .into()
        )
    );

    // 1. Ok(v) binds `v: int`, so `v - "bad"` MUST be rejected statically.
    let bad_ok_use = r#"
task f(r: result<int, string>): int
  return match r with
    Ok(v) -> v - "bad"
    Err(_) -> 0
  end
end
"#;
    assert!(
        !typecheck_errors(bad_ok_use).is_empty(),
        "Ok(v) payload type must propagate and reject int - string"
    );

    // 2. Err(e) binds `e: string`, so `e - 1` MUST be rejected statically.
    let bad_err_use = r#"
task f(r: result<int, string>): int
  return match r with
    Ok(v) -> v
    Err(e) -> e - 1
  end
end
"#;
    assert!(
        !typecheck_errors(bad_err_use).is_empty(),
        "Err(e) payload type must propagate and reject string - int"
    );

    // 3. Wrong arity on Ok(a, b) MUST be rejected statically.
    let bad_arity = r#"
task f(r: result<int, string>): int
  return match r with
    Ok(a, b) -> a + b
    Err(_) -> 0
  end
end
"#;
    assert!(
        !typecheck_errors(bad_arity).is_empty(),
        "Ok(a, b) arity mismatch on result<T, E> must fail statically"
    );

    // 4. Unknown variant name on result<T, E> MUST be rejected statically.
    let bad_variant = r#"
task f(r: result<int, string>): int
  return match r with
    Bogus(v) -> 1
    Err(_) -> 0
  end
end
"#;
    assert!(
        !typecheck_errors(bad_variant).is_empty(),
        "unknown variant on result<T, E> must fail statically"
    );

    // 5. Stale custom enum qualifier on result<T, E> MUST be rejected statically.
    let stale_qualifier = r#"
task f(r: result<int, string>): int
  return match r with
    SafetensorsResult::Ok(v) -> v
    Err(_) -> 0
  end
end
"#;
    assert!(
        !typecheck_errors(stale_qualifier).is_empty(),
        "mismatched enum qualifier on result<T, E> must fail statically"
    );
}

#[test]
fn builtin_result_try_propagation_cross_stdlib_and_static_rejection() {
    let valid_src = r#"
import "std/math/bigint"
import "std/nn/safetensors"
import "std/nn/gguf"

-- Single unified `?` pipeline composing all 3 migrated stdlib modules over `result<T, string>`!
task unified_pipeline(num_str: string, denom_str: string): result<int, string>
  let a = bigint_parse(num_str)?
  let b = bigint_parse(denom_str)?
  let q = a.checked_div(b)?
  let q_i64 = q.to_i64_checked()?

  let w = Tensor::from_list([float(q_i64), 2.0, 3.0, 4.0], "f32")
  let st_bytes = safetensors_encode({"w": w}, {"tag": "unified"})?
  let st_hdr = safetensors_inspect_bytes(st_bytes)?
  let g_bytes = gguf_encode({"w": w}, {"arch": meta_string("mora")}, 32)?
  let g_file = gguf_decode(g_bytes, "cpu")?
  let reloaded = g_file.tensors.get("w")
  if reloaded == nil then
    return Err("missing tensor w")
  else
    unpack reloaded as rw: Tensor<f32, [4], cpu> in
      Ok(int(float(rw[0])) + st_hdr.tensors.len())
    end
  end
end

let ok_out = unified_pipeline("100", "4")
let err_div = unified_pipeline("100", "0")
let err_parse = unified_pipeline("not_a_number", "2")
[str(ok_out.is_ok()), str(ok_out.unwrap_or(-1)), str(err_div.is_err()), str(err_div.unwrap_err().contains("division by zero")), str(err_parse.is_err()), str(err_parse.unwrap_err().contains("invalid bigint"))]
"#;

    assert_eq!(
        check_and_run(valid_src),
        Value::List(
            vec![
                Value::String("true".to_string()),
                Value::String("26".to_string()), // 25 + 1 tensor
                Value::String("true".to_string()),
                Value::String("true".to_string()),
                Value::String("true".to_string()),
                Value::String("true".to_string()),
            ]
            .into()
        )
    );

    // 1. Using `?` on `result<int, string>` inside a task returning plain `int` MUST fail statically.
    let bad_enclosing_ret = r#"
task get_r(): result<int, string>
  return Ok(7)
end

task caller(): int
  let v = get_r()?
  return v + 1
end
"#;
    assert!(
        !typecheck_errors(bad_enclosing_ret).is_empty(),
        "`?` on result<int, string> inside task returning int must fail statically"
    );

    // 2. Using `?` on `result<int, int>` inside a task returning `result<int, string>` MUST fail statically.
    let bad_err_mismatch = r#"
task inner(): result<int, int>
  return Err(404)
end

task outer(): result<int, string>
  let v = inner()?
  return Ok(v)
end
"#;
    assert!(
        !typecheck_errors(bad_err_mismatch).is_empty(),
        "`?` with incompatible error type (int vs string) must fail statically"
    );
}

#[test]
fn morabc02_v6_bytecode_roundtrip_preserves_struct_project_slots() {
    let src = r#"
struct Pair
  left: int
  right: string
end

task read_pair(p: Pair): int
  return p.left + p.right.byte_len()
end

let res = read_pair(Pair(left = 30, right = "twelve"))
print(res)
res
"#;

    // End-to-end CLI `mora build --bytecode` + header v6 check + zero-source `.morac` execution
    let tmp = TempDir::new("p6_struct_v6_morac");
    let src_path = tmp.path().join("pair.mora");
    let morac_path = tmp.path().join("pair.morac");
    std::fs::write(&src_path, src).expect("write pair.mora");

    let mora_bin = env!("CARGO_BIN_EXE_mora");
    let build_out = Command::new(mora_bin)
        .args([
            "build",
            "--bytecode",
            src_path.to_str().expect("utf8 path"),
            "-o",
            morac_path.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run mora build --bytecode");
    assert!(
        build_out.status.success(),
        "mora build --bytecode failed:\nstderr: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );

    let wire = std::fs::read(&morac_path).expect("read .morac wire bytes");
    assert_eq!(&wire[..8], b"MORABC02", "expected MORABC02 header");
    let ver = u16::from_le_bytes([wire[8], wire[9]]);
    assert_eq!(ver, 6, "expected MORABC02 version 6");

    std::fs::remove_file(&src_path).expect("remove source to prove zero-source execution");

    let run_out = Command::new(mora_bin)
        .args([morac_path.to_str().expect("utf8 path")])
        .output()
        .expect("run pair.morac");
    assert!(
        run_out.status.success(),
        "mora run .morac failed:\nstderr: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&run_out.stdout);
    assert!(
        stdout.contains("36"),
        "expected 36 from .morac execution, got: {stdout}"
    );
}
