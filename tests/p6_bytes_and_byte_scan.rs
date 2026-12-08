//! Foundation #1 (`v0.113.0` Phase P6): First-class zero-copy `bytes` primitive,
//! Perceus/FBIP in-place byte buffer reuse, `O(1)` UTF-8 byte-indexed `string` scanning,
//! `MORABC02` v5 bytecode serialization, and binary HTTP/1.1 framing.

use std::sync::Arc;

use mora::cli::bundle::{build_bytecode_file, try_run_bytecode_file};
use mora::mir::control::OptLevel;
use mora::runtime::vm::execute_program;
use mora::test_support::TempDir;
use mora::value::Value;

fn compile_check_and_run(src: &str) -> Value {
    let (prog, witnesses) = mora::test_support::pipeline::compile(src)
        .unwrap_or_else(|e| panic!("compile failed:\n{src}\nerr: {e}"));
    let errs = mora::test_support::pipeline::errors_of(&witnesses);
    assert!(
        errs.is_empty(),
        "unexpected static type errors for:\n{src}\ngot: {errs:?}"
    );
    let mut core = mora::test_support::pipeline::runtime();
    let (val, _) = execute_program(Arc::new(prog), &mut core)
        .unwrap_or_else(|e| panic!("runtime error for:\n{src}\nerr: {e}"));
    val
}

fn assert_compile_or_typecheck_fails(src: &str) {
    match mora::test_support::pipeline::compile(src) {
        Err(_) => {}
        Ok((_prog, witnesses)) => {
            let errs = mora::test_support::pipeline::errors_of(&witnesses);
            assert!(
                !errs.is_empty(),
                "expected static compile/type error for:\n{src}\nbut compilation succeeded"
            );
        }
    }
}

fn assert_runtime_fails(src: &str) -> String {
    let (prog, witnesses) = mora::test_support::pipeline::compile(src)
        .unwrap_or_else(|e| panic!("compile failed:\n{src}\nerr: {e}"));
    let errs = mora::test_support::pipeline::errors_of(&witnesses);
    assert!(errs.is_empty(), "unexpected static errors: {errs:?}");
    let mut core = mora::test_support::pipeline::runtime();
    execute_program(Arc::new(prog), &mut core)
        .expect_err("expected runtime failure")
        .to_string()
}

#[test]
fn p6_bytes_literal_escapes_indexing_iteration_and_pattern_matching() {
    let src = r#"
let raw: bytes = b"\0\r\n\t\\\"A\x00\x7f\xfe\xff"
let sum = 0
for b in raw
  assign sum = sum + b
end

task classify(frame: bytes): string
  return match frame with
    b"" -> "empty"
    b"GET " -> "http_get"
    b"\x00\xff" -> "binary_sync"
    _ -> "other"
  end
end

let c0 = classify(b"")
let c1 = classify(b"GET ")
let c2 = classify(bytes([0, 255]))
let c3 = classify(b"POST")

let n = raw.len()
[
  str(n),
  str(raw[0]),
  str(raw[1]),
  str(raw[2]),
  str(raw[3]),
  str(raw[4]),
  str(raw[5]),
  str(raw[6]),
  str(raw[n - 2]),
  str(raw[n - 1]),
  str(raw.get(99) == nil),
  str(raw.at(6)),
  str(sum),
  c0,
  c1,
  c2,
  c3,
  type_of(raw)
]
"#;
    let Value::List(items) = compile_check_and_run(src) else {
        panic!("expected list");
    };
    let v: Vec<String> = items
        .to_vec()
        .into_iter()
        .map(|x| match x {
            Value::String(s) => s,
            other => panic!("expected string item, got {other:?}"),
        })
        .collect();
    assert_eq!(v[0], "11");
    assert_eq!(v[1], "0");
    assert_eq!(v[2], "13");
    assert_eq!(v[3], "10");
    assert_eq!(v[4], "9");
    assert_eq!(v[5], "92");
    assert_eq!(v[6], "34");
    assert_eq!(v[7], "65");
    assert_eq!(v[8], "254");
    assert_eq!(v[9], "255");
    assert_eq!(v[10], "true");
    assert_eq!(v[11], "65");
    // 0 + 13 + 10 + 9 + 92 + 34 + 65 + 0 + 127 + 254 + 255 = 859
    assert_eq!(v[12], "859");
    assert_eq!(v[13], "empty");
    assert_eq!(v[14], "http_get");
    assert_eq!(v[15], "binary_sync");
    assert_eq!(v[16], "other");
    assert_eq!(v[17], "bytes");

    // Static HM & literal escape rejections (no implicit string <-> bytes coercion)
    assert_compile_or_typecheck_fails("let bad = b\"\\xGG\"\n");
    assert_compile_or_typecheck_fails("let bad = b\"\\x1\"\n");
    assert_compile_or_typecheck_fails("let s: string = b\"abc\"\n");
    assert_compile_or_typecheck_fails("let b: bytes = \"abc\"\n");
    assert_compile_or_typecheck_fails("let x = b\"abc\" + \"def\"\n");
    assert_compile_or_typecheck_fails("let b = b\"abc\"\nlet s: string = b[0]\n");
}

#[test]
fn p6_bytes_zero_copy_slice_split_hex_and_utf8_conversions() {
    let src = r#"
let wire = b"HDR\r\nalpha\r\nbeta\r\n"
let body = wire[5..16]
let slice2 = wire.slice(5, 10)
let parts = wire.split(b"\r\n")

-- Mutating a sliced view must isolate via Copy-on-Write without mutating `wire` or `body`
let mod_slice = slice2.push(33).set(0, 65)

let valid_u8 = b"Mora-\xe4\xbd\xa0\xe5\xa5\xbd".try_to_utf8()
let invalid_u8 = b"\xff\xfeA".try_to_utf8()
let lossy = b"ok\xffend".to_utf8_lossy()

let hx = b"\xde\xad\xbe\xef".to_hex()
let hx_back = bytes_from_hex("DEADBEEF")
let hx_ok = try_bytes_from_hex("0a1b")
let hx_bad = try_bytes_from_hex("0xzz")

[
  body.to_utf8(),
  slice2.to_utf8(),
  mod_slice.to_utf8(),
  wire.slice(5, 10).to_utf8(),
  str(parts.len()),
  parts[1].to_utf8(),
  str(wire.starts_with(b"HDR")),
  str(wire.ends_with(b"\r\n")),
  str(wire.contains(b"alpha")),
  str(wire.find(b"\r\n", 0)),
  str(wire.find(b"\r\n", 5)),
  valid_u8.unwrap(),
  str(invalid_u8.is_err()),
  str(lossy.contains("ok") and lossy.contains("end")),
  hx,
  str(hx_back == b"\xde\xad\xbe\xef"),
  str(hx_ok.is_ok() and hx_ok.unwrap() == b"\x0a\x1b"),
  str(hx_bad.is_err())
]
"#;
    let Value::List(items) = compile_check_and_run(src) else {
        panic!("expected list");
    };
    let v: Vec<String> = items
        .to_vec()
        .into_iter()
        .map(|x| match x {
            Value::String(s) => s,
            other => panic!("expected string, got {other:?}"),
        })
        .collect();
    assert_eq!(v[0], "alpha\r\nbeta");
    assert_eq!(v[1], "alpha");
    assert_eq!(v[2], "Alpha!");
    assert_eq!(v[3], "alpha");
    assert_eq!(v[4], "4");
    assert_eq!(v[5], "alpha");
    assert_eq!(v[6], "true");
    assert_eq!(v[7], "true");
    assert_eq!(v[8], "true");
    assert_eq!(v[9], "3");
    assert_eq!(v[10], "10");
    assert_eq!(v[11], "Mora-你好");
    assert_eq!(v[12], "true");
    assert_eq!(v[13], "true");
    assert_eq!(v[14], "deadbeef");
    assert_eq!(v[15], "true");
    assert_eq!(v[16], "true");
    assert_eq!(v[17], "true");
}

#[test]
fn p6_bytes_perceus_fbip_inplace_reuse_and_multishot_continuation_cow_safety() {
    let src = r#"
task required_stat(key: string): int
  let value = fbip_stats().get(key)
  if value == nil then
    assert(false, "missing FBIP stat: " + key)
    return 0
  else
    return value
  end
end

fbip_reset_stats()

-- 1. Linear single-owner chain: push / set / concat / `+` / push_*_le reuse backing Vec<u8> in place!
let buf = bytes(0)
let i = 0
while i < 32
  assign buf = buf.push(i)
  assign i = i + 1
end
assign buf = buf.set(0, 99)
assign buf = buf.set(1, 88)
assign buf = buf.concat(b"XY")
assign buf = buf + b"Z"
assign buf = buf.push_u32_le(305419896)
let reuses_linear = required_stat("bytes_inplace_reuses")

-- 2. Aliasing safety: keeping `snap` live forces Copy-on-Write so `snap` is never mutated
let snap = buf
assign buf = buf.set(0, 11)
let alias_isolated = snap[0] == 99 and buf[0] == 11

-- 3. Multi-shot algebraic effect continuation safety:
-- Resuming the same captured continuation twice must isolate `base` across replays!
let multishot_code = handle Eff {
  let base = bytes([10, 20, 30])
  let delta = perform Eff()
  assign base = base.push(delta)
  assign base = base.set(0, 100 + delta)
  base[0] * 1000 + base[3]
} {
  resume(1) * 1000000 + resume(2)
}
let copy_fallbacks = required_stat("continuation_copy_fallbacks")

[
  str(reuses_linear >= 34),
  str(alias_isolated),
  str(multishot_code == 101001102002),
  str(copy_fallbacks > 0)
]
"#;
    let Value::List(items) = compile_check_and_run(src) else {
        panic!("expected list");
    };
    for (idx, item) in items.to_vec().iter().enumerate() {
        assert_eq!(
            *item,
            Value::String("true".to_string()),
            "FBIP / CoW / multi-shot assertion #{idx} failed: {items:?}"
        );
    }
}

#[test]
fn p6_bytes_little_endian_binary_codecs_roundtrip_and_bounds_guard() {
    let src = r#"
let pkt = b""
assign pkt = pkt.push_u16_le(0).push_u16_le(65535)
assign pkt = pkt.push_i16_le(-32768).push_i16_le(32767)
assign pkt = pkt.push_u32_le(0).push_u32_le(4294967295)
assign pkt = pkt.push_i32_le(-2147483648).push_i32_le(2147483647)
assign pkt = pkt.push_i64_le(-9000000000000000000).push_i64_le(9000000000000000000)
assign pkt = pkt.push_f32_le(-3.5).push_f64_le(3.141592653589793)

-- Also verify codecs over a non-zero-offset zero-copy slice!
let padded = b"PREFIX!!".concat(pkt).concat(b"TAIL")
let view = padded[8..8 + pkt.len()]

[
  str(pkt.len()),
  str(view.read_u16_le(0)),
  str(view.read_u16_le(2)),
  str(view.read_i16_le(4)),
  str(view.read_i16_le(6)),
  str(view.read_u32_le(8)),
  str(view.read_u32_le(12)),
  str(view.read_i32_le(16)),
  str(view.read_i32_le(20)),
  str(view.read_i64_le(24)),
  str(view.read_i64_le(32)),
  str(view.read_f32_le(40) == -3.5),
  str((view.read_f64_le(44) - 3.141592653589793).abs() < 1e-15)
]
"#;
    let Value::List(items) = compile_check_and_run(src) else {
        panic!("expected list");
    };
    let v: Vec<String> = items
        .to_vec()
        .into_iter()
        .map(|x| match x {
            Value::String(s) => s,
            other => panic!("expected string, got {other:?}"),
        })
        .collect();
    // 2+2 + 2+2 + 4+4 + 4+4 + 8+8 + 4 + 8 = 52 bytes
    assert_eq!(v[0], "52");
    assert_eq!(v[1], "0");
    assert_eq!(v[2], "65535");
    assert_eq!(v[3], "-32768");
    assert_eq!(v[4], "32767");
    assert_eq!(v[5], "0");
    assert_eq!(v[6], "4294967295");
    assert_eq!(v[7], "-2147483648");
    assert_eq!(v[8], "2147483647");
    assert_eq!(v[9], "-9000000000000000000");
    assert_eq!(v[10], "9000000000000000000");
    assert_eq!(v[11], "true");
    assert_eq!(v[12], "true");

    let oob_err = assert_runtime_fails("let b = b\"\\x01\\x02\"\nb.read_u32_le(0)\n");
    assert!(
        oob_err.contains("out of bounds"),
        "expected out of bounds error, got: {oob_err}"
    );
}

#[test]
fn p6_string_o1_byte_scanning_and_utf8_boundary_safety() {
    let src = r#"
let s = "Hi 你好🚀!"
-- 'H'(1) 'i'(1) ' '(1) '你'(3) '好'(3) '🚀'(4) '!'(1) => 7 chars, 14 UTF-8 bytes
let bang_pos = s.find_byte(33, 0)
let cjk = s.byte_slice(3, 9)
let rocket = s.byte_slice(9, 13)
let raw = s.to_bytes()

-- Linear-time byte scanner over a 32 KiB structured line buffer
let chunk = "key_alpha=12345;key_beta=67890;\n"
let big = ""
let k = 0
while k < 1024
  assign big = big + chunk
  assign k = k + 1
end
let count_newlines = 0
let cursor = 0
let n = big.byte_len()
while cursor < n
  let nl = big.find_byte(10, cursor)
  if nl < 0 then
    break
  end
  assign count_newlines = count_newlines + 1
  assign cursor = nl + 1
end

[
  str(s.len()),
  str(s.byte_len()),
  str(s.byte_at(0)),
  str(bang_pos),
  cjk,
  rocket,
  str(raw.len()),
  str(count_newlines)
]
"#;
    let Value::List(items) = compile_check_and_run(src) else {
        panic!("expected list");
    };
    let v: Vec<String> = items
        .to_vec()
        .into_iter()
        .map(|x| match x {
            Value::String(s) => s,
            other => panic!("expected string, got {other:?}"),
        })
        .collect();
    assert_eq!(v[0], "7");
    assert_eq!(v[1], "14");
    assert_eq!(v[2], "72");
    assert_eq!(v[3], "13");
    assert_eq!(v[4], "你好");
    assert_eq!(v[5], "🚀");
    assert_eq!(v[6], "14");
    assert_eq!(v[7], "1024");

    // Slicing mid-codepoint must fail cleanly with UTF-8 boundary error
    let boundary_err = assert_runtime_fails("let s = \"你好\"\ns.byte_slice(0, 1)\n");
    assert!(
        boundary_err.contains("UTF-8") || boundary_err.contains("boundary"),
        "expected UTF-8 char boundary error, got: {boundary_err}"
    );
}

#[test]
fn p6_zero_byte_empty_file_io_and_morabc02_v5_aot_roundtrip() {
    let td = TempDir::new("p6_bytes_aot");
    let empty_bin = td.path().join("empty.bin");
    let empty_lit = empty_bin.to_string_lossy().replace('\\', "/");
    let out_txt = td.path().join("aot_result.txt");
    let out_lit = out_txt.to_string_lossy().replace('\\', "/");

    // 1. 0-byte file write_bytes / read_bytes / read_bytes_range(p, 0, 0) + checked_path parity
    let io_src = format!(
        r#"
let p = "{empty_lit}"
file.write_bytes(p, b"")
let b1 = file.read_bytes(p)
let b2 = file.read_bytes_range(p, 0, 0)
let cp = file.check_path(p)
let b3 = cp.read_bytes()
let b4 = cp.read_bytes_range(0, 0)
[str(b1 == b""), str(b2 == b""), str(b3 == b""), str(b4 == b""), str(b1.len())]
"#
    );
    let Value::List(io_items) = compile_check_and_run(&io_src) else {
        panic!("expected list");
    };
    assert_eq!(
        io_items.to_vec(),
        vec![
            Value::String("true".to_string()),
            Value::String("true".to_string()),
            Value::String("true".to_string()),
            Value::String("true".to_string()),
            Value::String("0".to_string()),
        ]
    );

    // 2. MORABC02 v5 AOT bytecode compile & zero-source execution with `b"..."`, byte patterns, and builtins
    let aot_entry = td.path().join("bytes_app.mora");
    let aot_morac = td.path().join("bytes_app.morac");
    let aot_src = format!(
        r#"
task decode_tag(pkt: bytes): string
  return match pkt[0..4] with
    b"MORA" -> str(pkt.read_u32_le(4))
    _ -> "bad"
  end
end

let hdr = bytes_concat([b"MO", bytes_from_hex("5241")]).push_u32_le(20261201)
let res = decode_tag(hdr)
file.write_text("{out_lit}", res)
"#
    );
    std::fs::write(&aot_entry, aot_src).expect("write aot_entry");
    build_bytecode_file(&aot_entry, &aot_morac, Some(OptLevel::Aggressive))
        .expect("build MORABC02 v5 .morac");
    // Delete the `.mora` source file to prove 100% zero-source execution!
    std::fs::remove_file(&aot_entry).expect("remove source before AOT run");
    let exit_code = try_run_bytecode_file(&aot_morac).expect("must recognize .morac v5");
    assert_eq!(exit_code, 0);
    let written = std::fs::read_to_string(&out_txt).expect("read AOT output");
    assert_eq!(written, "20261201");
}

#[test]
fn p6_http_multibyte_utf8_and_binary_bytes_response_roundtrip() {
    let src = r#"
import "std/net/http"

let app = router()
assign app = app.post("/echo-utf8", fn(req: HttpRequest, _s: any)
  return response(200, "ECHO:" + req.body)
end)
assign app = app.post("/raw-bin", fn(req: HttpRequest, _s: any)
  return bytes_response(200, req.body_bytes.concat(b"MORA"))
end)

let listener = tcp_listen("127.0.0.1:0")
let addr = listener.local_addr()
let srv = spawn app.serve_listener(listener, 2)

-- 1. Multi-byte UTF-8 body where byte_len (14) > codepoint len (8)
let utf8_msg = "你好🚀Mora!"
let r1 = post(addr, "/echo-utf8", utf8_msg)

-- 2. Non-UTF-8 raw binary request & response payload via `request_bytes` + `bytes_response` -> `resp.body_bytes`
let r2 = request_bytes("POST", addr, "/raw-bin", b"\x00\x01\xfe\xff")

let _done = srv.join()
listener.close()

[
  str(r1.status),
  r1.body,
  str(r2.status),
  str(r2.body_bytes == b"\x00\x01\xfe\xffMORA"),
  str(r2.body_bytes.len())
]
"#;
    let Value::List(items) = compile_check_and_run(src) else {
        panic!("expected list");
    };
    let v: Vec<String> = items
        .to_vec()
        .into_iter()
        .map(|x| match x {
            Value::String(s) => s,
            other => panic!("expected string, got {other:?}"),
        })
        .collect();
    assert_eq!(v[0], "200");
    assert_eq!(v[1], "ECHO:你好🚀Mora!");
    assert_eq!(v[2], "200");
    assert_eq!(v[3], "true");
    assert_eq!(v[4], "8");
}
