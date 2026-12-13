//! 一等 `Value::Bytes` 方法分派与 `bytes` 构造内建函数（支持零拷贝视图与 Perceus/FBIP 原地复用）。

use crate::error::{MoraError, MoraResult};
use crate::runtime::fbip::FbipCounters;
use crate::runtime::value::Value;
use crate::runtime::value::bytes::Bytes;
use crate::runtime::value_ops::{hex_decode, hex_encode, type_name, value_as_f64};
use crate::runtime::vm::RegSlot;
use crate::runtime::vm::loans::CallArg;

/// `Value::Bytes` 支持的方法名单一事实源（与 `Value::methods()` 及 `typeck` 方法表严格对齐）。
pub const BYTES_METHOD_NAMES: &[&str] = &[
    "len",
    "is_empty",
    "get",
    "at",
    "slice",
    "push",
    "set",
    "concat",
    "find",
    "starts_with",
    "ends_with",
    "contains",
    "split",
    "to_utf8",
    "try_to_utf8",
    "to_utf8_lossy",
    "to_hex",
    "to_list",
    "read_u16_le",
    "read_i16_le",
    "read_u32_le",
    "read_i32_le",
    "read_i64_le",
    "read_f32_le",
    "read_f64_le",
    "push_u16_le",
    "push_i16_le",
    "push_u32_le",
    "push_i32_le",
    "push_i64_le",
    "push_f32_le",
    "push_f64_le",
];

fn expect_byte_u8(val: Option<&Value>, op: &str) -> MoraResult<u8> {
    match val {
        Some(Value::Int(n)) if (0..=255).contains(n) => Ok(*n as u8),
        Some(Value::Int(n)) => Err(MoraError::Runtime(format!(
            "{op}: byte value {n} out of range 0..=255"
        ))),
        Some(Value::Scalar(s)) => {
            let n = s.as_f64() as i64;
            if (0..=255).contains(&n) && s.as_f64().fract() == 0.0 {
                Ok(n as u8)
            } else {
                Err(MoraError::Runtime(format!(
                    "{op}: byte value {} out of range 0..=255",
                    s
                )))
            }
        }
        Some(other) => Err(MoraError::Runtime(format!(
            "{op}: expected int byte 0..=255, got {}",
            type_name(other)
        ))),
        None => Err(MoraError::Runtime(format!("{op}: missing byte argument"))),
    }
}

fn expect_nonneg_usize(val: Option<&Value>, op: &str, name: &str) -> MoraResult<usize> {
    match val {
        Some(Value::Int(n)) if *n >= 0 => Ok(*n as usize),
        Some(Value::Int(n)) => Err(MoraError::Runtime(format!(
            "{op}: {name} must be non-negative, got {n}"
        ))),
        Some(Value::Float(f)) if f.is_finite() && *f >= 0.0 && f.fract() == 0.0 => Ok(*f as usize),
        Some(other) => Err(MoraError::Runtime(format!(
            "{op}: {name} must be a non-negative int, got {}",
            type_name(other)
        ))),
        None => Err(MoraError::Runtime(format!("{op}: missing argument {name}"))),
    }
}

fn expect_bytes_arg<'a>(val: Option<&'a Value>, op: &str, name: &str) -> MoraResult<&'a Bytes> {
    match val {
        Some(Value::Bytes(b)) => Ok(b),
        Some(other) => Err(MoraError::Runtime(format!(
            "{op}: {name} must be bytes, got {}",
            type_name(other)
        ))),
        None => Err(MoraError::Runtime(format!("{op}: missing argument {name}"))),
    }
}

fn make_result_ok(v: Value) -> Value {
    Value::EnumVariant {
        enum_name: "result".to_string(),
        variant: "Ok".to_string(),
        payload: vec![v],
        const_args: Vec::new(),
    }
}

fn make_result_err(msg: String) -> Value {
    Value::EnumVariant {
        enum_name: "result".to_string(),
        variant: "Err".to_string(),
        payload: vec![Value::String(msg)],
        const_args: Vec::new(),
    }
}

/// 自由内建 `bytes(arg?)`：
/// - `bytes()` -> 空 `b""`
/// - `bytes(b: bytes)` -> 原样 $O(1)$ 克隆
/// - `bytes(s: string)` -> UTF-8 原始字节
/// - `bytes(xs: list<int>)` -> 校验 `0..=255` 打包为紧凑字节序列
/// - `bytes(n: int)` -> 长度为 `n` 的全零字节序列
pub(crate) fn builtin_bytes_new(args: &[Value]) -> MoraResult<Value> {
    match args {
        [] => Ok(Value::Bytes(Bytes::new())),
        [Value::Bytes(b)] => Ok(Value::Bytes(b.clone())),
        [Value::String(s)] => Ok(Value::Bytes(Bytes::from_slice(s.as_bytes()))),
        [Value::Int(n)] => {
            if *n < 0 {
                return Err(MoraError::Runtime(format!(
                    "bytes(len): length must be non-negative, got {n}"
                )));
            }
            Ok(Value::Bytes(Bytes::zeroed(*n as usize)))
        }
        [Value::List(xs)] => {
            let mut out = Vec::with_capacity(xs.len());
            for item in xs.iter() {
                out.push(expect_byte_u8(Some(item), "bytes(list)")?);
            }
            Ok(Value::Bytes(Bytes::from_vec(out)))
        }
        [other] => Err(MoraError::Runtime(format!(
            "bytes(): expected string, list<int>, non-negative int, or bytes, got {}",
            type_name(other)
        ))),
        _ => Err(MoraError::Runtime(format!(
            "bytes() expects 0 or 1 argument, got {}",
            args.len()
        ))),
    }
}

/// 自由内建 `bytes_concat(chunks: list<bytes>) -> bytes`：单次预分配合并多段字节块。
pub(crate) fn builtin_bytes_concat(args: &[Value]) -> MoraResult<Value> {
    if args.len() != 1 {
        return Err(MoraError::Runtime(format!(
            "bytes_concat(chunks) expects 1 argument, got {}",
            args.len()
        )));
    }
    let Value::List(chunks) = &args[0] else {
        return Err(MoraError::Runtime(format!(
            "bytes_concat(chunks): expected list<bytes>, got {}",
            type_name(&args[0])
        )));
    };
    let mut total = 0usize;
    for item in chunks.iter() {
        let Value::Bytes(b) = item else {
            return Err(MoraError::Runtime(format!(
                "bytes_concat(chunks): element must be bytes, got {}",
                type_name(item)
            )));
        };
        total = total
            .checked_add(b.len())
            .ok_or_else(|| MoraError::Runtime("bytes_concat: total byte length overflow".into()))?;
    }
    if chunks.len() == 1
        && let Some(Value::Bytes(single)) = chunks.get(0)
    {
        return Ok(Value::Bytes(single.clone()));
    }
    let mut out = Vec::with_capacity(total);
    for item in chunks.iter() {
        if let Value::Bytes(b) = item {
            out.extend_from_slice(b.as_slice());
        }
    }
    Ok(Value::Bytes(Bytes::from_vec(out)))
}

/// 自由内建 `bytes_from_hex(hex: string) -> bytes`。
pub(crate) fn builtin_bytes_from_hex(args: &[Value]) -> MoraResult<Value> {
    if args.len() != 1 {
        return Err(MoraError::Runtime(format!(
            "bytes_from_hex(hex) expects 1 argument, got {}",
            args.len()
        )));
    }
    let Value::String(s) = &args[0] else {
        return Err(MoraError::Runtime(format!(
            "bytes_from_hex(hex): expected string, got {}",
            type_name(&args[0])
        )));
    };
    let decoded = hex_decode(s).map_err(|e| e.with_prefix("bytes_from_hex: "))?;
    Ok(Value::Bytes(Bytes::from_vec(decoded)))
}

/// 自由内建 `try_bytes_from_hex(hex: string) -> result<bytes, string>`。
pub(crate) fn builtin_try_bytes_from_hex(args: &[Value]) -> MoraResult<Value> {
    if args.len() != 1 {
        return Err(MoraError::Runtime(format!(
            "try_bytes_from_hex(hex) expects 1 argument, got {}",
            args.len()
        )));
    }
    let Value::String(s) = &args[0] else {
        return Err(MoraError::Runtime(format!(
            "try_bytes_from_hex(hex): expected string, got {}",
            type_name(&args[0])
        )));
    };
    match hex_decode(s) {
        Ok(decoded) => Ok(make_result_ok(Value::Bytes(Bytes::from_vec(decoded)))),
        Err(e) => Ok(make_result_err(e.message().to_string())),
    }
}

/// 零堆分配借用快速路径：`bytes_from_hex` / `try_bytes_from_hex` 直接借用调用者栈槽上的 `&String`。
pub(crate) fn eval_borrowing_bytes_builtin_slots(
    id: crate::mir::control::BuiltinFnId,
    args: &[CallArg<'_>],
) -> Option<MoraResult<RegSlot>> {
    use crate::mir::control::BuiltinFnId;
    match id {
        BuiltinFnId::BytesFromHex if args.len() == 1 => {
            let Some(Value::String(s)) = args[0].as_heap() else {
                return None;
            };
            Some(
                hex_decode(s)
                    .map(|decoded| RegSlot::from_value(Value::Bytes(Bytes::from_vec(decoded))))
                    .map_err(|e| e.with_prefix("bytes_from_hex: ")),
            )
        }
        BuiltinFnId::TryBytesFromHex if args.len() == 1 => {
            let Some(Value::String(s)) = args[0].as_heap() else {
                return None;
            };
            Some(Ok(RegSlot::from_value(match hex_decode(s) {
                Ok(decoded) => make_result_ok(Value::Bytes(Bytes::from_vec(decoded))),
                Err(e) => make_result_err(e.message().to_string()),
            })))
        }
        _ => None,
    }
}

fn slot_nonneg_usize(arg: Option<&CallArg<'_>>, op: &str, name: &str) -> MoraResult<usize> {
    let Some(arg) = arg else {
        return Err(MoraError::Runtime(format!("{op}: missing argument {name}")));
    };
    if let RegSlot::Int(n) = **arg {
        if n >= 0 {
            return Ok(n as usize);
        }
        return Err(MoraError::Runtime(format!(
            "{op}: {name} must be non-negative, got {n}"
        )));
    }
    let v = arg.to_value();
    expect_nonneg_usize(Some(&v), op, name)
}

fn slot_byte_u8(arg: Option<&CallArg<'_>>, op: &str) -> MoraResult<u8> {
    let Some(arg) = arg else {
        return Err(MoraError::Runtime(format!("{op}: missing byte argument")));
    };
    if let RegSlot::Int(n) = **arg {
        if (0..=255).contains(&n) {
            return Ok(n as u8);
        }
        return Err(MoraError::Runtime(format!(
            "{op}: byte value {n} out of range 0..=255"
        )));
    }
    let v = arg.to_value();
    expect_byte_u8(Some(&v), op)
}

fn slot_bytes_ref<'a>(arg: Option<&'a CallArg<'a>>, op: &str, name: &str) -> MoraResult<&'a Bytes> {
    let Some(arg) = arg else {
        return Err(MoraError::Runtime(format!("{op}: missing argument {name}")));
    };
    match arg.as_heap() {
        Some(Value::Bytes(b)) => Ok(b),
        Some(other) => Err(MoraError::Runtime(format!(
            "{op}: {name} must be bytes, got {}",
            type_name(other)
        ))),
        None => {
            let v = arg.to_value();
            Err(MoraError::Runtime(format!(
                "{op}: {name} must be bytes, got {}",
                type_name(&v)
            )))
        }
    }
}

/// $O(1)$ 字节级 `string` 方法求值（`byte_len`, `byte_at`, `byte_slice`, `find_byte`, `to_bytes`）。
pub(crate) fn call_method_string_byte_op(
    s: &str,
    method: &str,
    args: &[Value],
) -> Option<MoraResult<Value>> {
    Some(match method {
        "byte_len" => {
            if !args.is_empty() {
                return Some(Err(MoraError::Runtime(format!(
                    "string.byte_len() expects 0 arguments, got {}",
                    args.len()
                ))));
            }
            Ok(Value::Int(s.len() as i64))
        }
        "byte_at" => {
            if args.len() != 1 {
                return Some(Err(MoraError::Runtime(format!(
                    "string.byte_at(index) expects 1 argument, got {}",
                    args.len()
                ))));
            }
            expect_nonneg_usize(args.first(), "string.byte_at", "index").and_then(|idx| {
                s.as_bytes()
                    .get(idx)
                    .map(|&b| Value::Int(i64::from(b)))
                    .ok_or_else(|| {
                        MoraError::Runtime(format!(
                            "string byte index {idx} out of bounds (byte_len {})",
                            s.len()
                        ))
                    })
            })
        }
        "byte_slice" => {
            if args.len() != 2 {
                return Some(Err(MoraError::Runtime(format!(
                    "string.byte_slice(start, end) expects 2 arguments, got {}",
                    args.len()
                ))));
            }
            let eval = || -> MoraResult<Value> {
                let start = expect_nonneg_usize(args.first(), "string.byte_slice", "start")?;
                let end = expect_nonneg_usize(args.get(1), "string.byte_slice", "end")?;
                string_byte_slice(s, start, end).map(Value::String)
            };
            eval()
        }
        "find_byte" => {
            if args.is_empty() || args.len() > 2 {
                return Some(Err(MoraError::Runtime(format!(
                    "string.find_byte(byte, start?) expects 1 or 2 arguments, got {}",
                    args.len()
                ))));
            }
            let eval = || -> MoraResult<Value> {
                let needle = expect_byte_u8(args.first(), "string.find_byte")?;
                let start = match args.get(1) {
                    None | Some(Value::Nil) => 0,
                    Some(v) => expect_nonneg_usize(Some(v), "string.find_byte", "start")?,
                };
                Ok(Value::Int(string_find_byte(s, needle, start)))
            };
            eval()
        }
        "to_bytes" => {
            if !args.is_empty() {
                return Some(Err(MoraError::Runtime(format!(
                    "string.to_bytes() expects 0 arguments, got {}",
                    args.len()
                ))));
            }
            Ok(Value::Bytes(Bytes::from_slice(s.as_bytes())))
        }
        _ => return None,
    })
}

fn string_byte_slice(s: &str, start: usize, end: usize) -> MoraResult<String> {
    if start > end || end > s.len() {
        return Err(MoraError::Runtime(format!(
            "string.byte_slice: byte range [{start}..{end}) out of bounds (byte_len {})",
            s.len()
        )));
    }
    if !s.is_char_boundary(start) || !s.is_char_boundary(end) {
        return Err(MoraError::Runtime(format!(
            "string.byte_slice: byte range [{start}..{end}) is not on a UTF-8 char boundary"
        )));
    }
    Ok(s[start..end].to_string())
}

#[inline]
fn string_find_byte(s: &str, needle: u8, start: usize) -> i64 {
    let raw = s.as_bytes();
    if start >= raw.len() {
        return -1;
    }
    raw[start..]
        .iter()
        .position(|&b| b == needle)
        .map(|rel| (start + rel) as i64)
        .unwrap_or(-1)
}

/// 零堆分配借用快速路径：`string` 字节级只读方法直接借用 `&str` 并读写未装箱 `RegSlot::Int`。
pub(crate) fn eval_string_byte_borrowing_slots(
    s: &str,
    method: &str,
    args: &[CallArg<'_>],
) -> Option<MoraResult<RegSlot>> {
    Some(match method {
        "byte_len" => {
            if !args.is_empty() {
                Err(MoraError::Runtime(format!(
                    "string.byte_len() expects 0 arguments, got {}",
                    args.len()
                )))
            } else {
                Ok(RegSlot::Int(s.len() as i64))
            }
        }
        "byte_at" => {
            if args.len() != 1 {
                Err(MoraError::Runtime(format!(
                    "string.byte_at(index) expects 1 argument, got {}",
                    args.len()
                )))
            } else {
                slot_nonneg_usize(args.first(), "string.byte_at", "index").and_then(|idx| {
                    s.as_bytes()
                        .get(idx)
                        .map(|&b| RegSlot::Int(i64::from(b)))
                        .ok_or_else(|| {
                            MoraError::Runtime(format!(
                                "string byte index {idx} out of bounds (byte_len {})",
                                s.len()
                            ))
                        })
                })
            }
        }
        "byte_slice" => {
            if args.len() != 2 {
                Err(MoraError::Runtime(format!(
                    "string.byte_slice(start, end) expects 2 arguments, got {}",
                    args.len()
                )))
            } else {
                let eval = || -> MoraResult<RegSlot> {
                    let start = slot_nonneg_usize(args.first(), "string.byte_slice", "start")?;
                    let end = slot_nonneg_usize(args.get(1), "string.byte_slice", "end")?;
                    string_byte_slice(s, start, end)
                        .map(|sub| RegSlot::from_value(Value::String(sub)))
                };
                eval()
            }
        }
        "find_byte" => {
            if args.is_empty() || args.len() > 2 {
                Err(MoraError::Runtime(format!(
                    "string.find_byte(byte, start?) expects 1 or 2 arguments, got {}",
                    args.len()
                )))
            } else {
                let eval = || -> MoraResult<RegSlot> {
                    let needle = slot_byte_u8(args.first(), "string.find_byte")?;
                    let start = match args.get(1) {
                        None => 0,
                        Some(arg) if matches!(**arg, RegSlot::Nil) => 0,
                        Some(arg) => slot_nonneg_usize(Some(arg), "string.find_byte", "start")?,
                    };
                    Ok(RegSlot::Int(string_find_byte(s, needle, start)))
                };
                eval()
            }
        }
        "to_bytes" => {
            if !args.is_empty() {
                Err(MoraError::Runtime(format!(
                    "string.to_bytes() expects 0 arguments, got {}",
                    args.len()
                )))
            } else {
                Ok(RegSlot::from_value(Value::Bytes(Bytes::from_slice(
                    s.as_bytes(),
                ))))
            }
        }
        _ => return None,
    })
}

/// 零堆分配借用快速路径：只读 `Bytes` 方法直接从调用者栈槽借用接收者与实参并返回 `RegSlot`。
pub(crate) fn eval_bytes_borrowing_slots(
    b: &Bytes,
    method: &str,
    args: &[CallArg<'_>],
) -> Option<MoraResult<RegSlot>> {
    Some(match method {
        "len" if args.is_empty() => Ok(RegSlot::Int(b.len() as i64)),
        "is_empty" if args.is_empty() => Ok(RegSlot::Bool(b.is_empty())),
        "at" if args.len() == 1 => {
            slot_nonneg_usize(args.first(), "bytes.at", "index").and_then(|idx| {
                b.get(idx)
                    .map(|byte| RegSlot::Int(i64::from(byte)))
                    .ok_or_else(|| {
                        MoraError::Runtime(format!(
                            "bytes index {idx} out of bounds (len {})",
                            b.len()
                        ))
                    })
            })
        }
        "get" if args.len() == 1 => {
            slot_nonneg_usize(args.first(), "bytes.get", "index").map(|idx| match b.get(idx) {
                Some(byte) => RegSlot::Int(i64::from(byte)),
                None => RegSlot::Nil,
            })
        }
        "slice" if args.len() == 2 => {
            let eval = || -> MoraResult<RegSlot> {
                let start = slot_nonneg_usize(args.first(), "bytes.slice", "start")?;
                let end = slot_nonneg_usize(args.get(1), "bytes.slice", "end")?;
                if start > end || end > b.len() {
                    return Err(MoraError::Runtime(format!(
                        "bytes.slice: invalid range [{start}..{end}) for len {}",
                        b.len()
                    )));
                }
                Ok(RegSlot::from_value(Value::Bytes(b.slice(start, end))))
            };
            eval()
        }
        "find" if (1..=2).contains(&args.len()) => {
            let eval = || -> MoraResult<RegSlot> {
                let needle = slot_bytes_ref(args.first(), "bytes.find", "needle")?;
                let start = match args.get(1) {
                    None => 0,
                    Some(arg) if matches!(**arg, RegSlot::Nil) => 0,
                    Some(arg) => slot_nonneg_usize(Some(arg), "bytes.find", "start")?,
                };
                Ok(RegSlot::Int(
                    b.find(needle.as_slice(), start)
                        .map(|p| p as i64)
                        .unwrap_or(-1),
                ))
            };
            eval()
        }
        "starts_with" if args.len() == 1 => {
            slot_bytes_ref(args.first(), "bytes.starts_with", "prefix")
                .map(|p| RegSlot::Bool(b.as_slice().starts_with(p.as_slice())))
        }
        "ends_with" if args.len() == 1 => slot_bytes_ref(args.first(), "bytes.ends_with", "suffix")
            .map(|s| RegSlot::Bool(b.as_slice().ends_with(s.as_slice()))),
        "contains" if args.len() == 1 => slot_bytes_ref(args.first(), "bytes.contains", "sub")
            .map(|sub| RegSlot::Bool(b.find(sub.as_slice(), 0).is_some())),
        "split" if args.len() == 1 => {
            slot_bytes_ref(args.first(), "bytes.split", "sep").map(|sep| {
                let parts: Vec<Value> = b
                    .split(sep.as_slice())
                    .into_iter()
                    .map(Value::Bytes)
                    .collect();
                RegSlot::from_value(Value::List(parts.into()))
            })
        }
        "to_utf8" if args.is_empty() => std::str::from_utf8(b.as_slice())
            .map(|s| RegSlot::from_value(Value::String(s.to_string())))
            .map_err(|e| MoraError::Runtime(format!("bytes.to_utf8: invalid UTF-8 sequence: {e}"))),
        "try_to_utf8" if args.is_empty() => Ok(RegSlot::from_value(
            match std::str::from_utf8(b.as_slice()) {
                Ok(s) => make_result_ok(Value::String(s.to_string())),
                Err(e) => make_result_err(format!("invalid UTF-8 sequence: {e}")),
            },
        )),
        "to_utf8_lossy" if args.is_empty() => Ok(RegSlot::from_value(Value::String(
            String::from_utf8_lossy(b.as_slice()).into_owned(),
        ))),
        "to_hex" if args.is_empty() => {
            Ok(RegSlot::from_value(Value::String(hex_encode(b.as_slice()))))
        }
        "to_list" if args.is_empty() => {
            let items: Vec<Value> = b
                .as_slice()
                .iter()
                .map(|&byte| Value::Int(i64::from(byte)))
                .collect();
            Ok(RegSlot::from_value(Value::List(items.into())))
        }
        "read_u16_le" if args.len() == 1 => {
            slot_nonneg_usize(args.first(), "bytes.read_u16_le", "offset")
                .and_then(|o| b.read_u16_le(o).map(RegSlot::Int))
        }
        "read_i16_le" if args.len() == 1 => {
            slot_nonneg_usize(args.first(), "bytes.read_i16_le", "offset")
                .and_then(|o| b.read_i16_le(o).map(RegSlot::Int))
        }
        "read_u32_le" if args.len() == 1 => {
            slot_nonneg_usize(args.first(), "bytes.read_u32_le", "offset")
                .and_then(|o| b.read_u32_le(o).map(RegSlot::Int))
        }
        "read_i32_le" if args.len() == 1 => {
            slot_nonneg_usize(args.first(), "bytes.read_i32_le", "offset")
                .and_then(|o| b.read_i32_le(o).map(RegSlot::Int))
        }
        "read_i64_le" if args.len() == 1 => {
            slot_nonneg_usize(args.first(), "bytes.read_i64_le", "offset")
                .and_then(|o| b.read_i64_le(o).map(RegSlot::Int))
        }
        "read_f32_le" if args.len() == 1 => {
            slot_nonneg_usize(args.first(), "bytes.read_f32_le", "offset")
                .and_then(|o| b.read_f32_le(o).map(RegSlot::Float))
        }
        "read_f64_le" if args.len() == 1 => {
            slot_nonneg_usize(args.first(), "bytes.read_f64_le", "offset")
                .and_then(|o| b.read_f64_le(o).map(RegSlot::Float))
        }
        _ => return None,
    })
}

/// 下标读取 `b[idx] -> int (0..=255)`。
pub(crate) fn index_bytes_value(b: &Bytes, idx: &Value) -> MoraResult<Value> {
    let n = match idx {
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        Value::Scalar(s) => s.as_f64(),
        other => {
            return Err(MoraError::Runtime(format!(
                "cannot index bytes with {}",
                type_name(other)
            )));
        }
    };
    if n.is_nan() {
        return Err(MoraError::Runtime(
            "bytes index: NaN is not a valid index".to_string(),
        ));
    }
    if n < 0.0 {
        return Err(MoraError::Runtime(format!("negative bytes index: {n}")));
    }
    let i = n as usize;
    b.get(i)
        .map(|byte| Value::Int(i64::from(byte)))
        .ok_or_else(|| {
            MoraError::Runtime(format!("bytes index {i} out of bounds (len {})", b.len()))
        })
}

/// Perceus/FBIP 下标更新 `b[idx] = val`。
pub(crate) fn index_assign_bytes_fbip(
    b: &mut Bytes,
    idx: &Value,
    val: Value,
    fbip_stats: Option<&FbipCounters>,
) -> MoraResult<()> {
    let n = match idx {
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        Value::Scalar(s) => s.as_f64(),
        other => {
            return Err(MoraError::Runtime(format!(
                "cannot index assign bytes with {}",
                type_name(other)
            )));
        }
    };
    if n.is_nan() || n < 0.0 {
        return Err(MoraError::Runtime(format!("invalid bytes index: {n}")));
    }
    let i = n as usize;
    if i >= b.len() {
        return Err(MoraError::Runtime(format!(
            "bytes index {i} out of bounds (len {})",
            b.len()
        )));
    }
    let byte = expect_byte_u8(Some(&val), "bytes index assign")?;
    let owned = std::mem::take(b);
    let (updated, reused) = owned.set_owned(i, byte);
    if reused && let Some(stats) = fbip_stats {
        stats.on_bytes_reuse();
    }
    *b = updated;
    Ok(())
}

/// 切片 `b[start..stop:step]`：`step == 1` 时零拷贝共享底层 `Arc<Vec<u8>>`，其余步长分配新紧凑缓冲区。
pub(crate) fn slice_bytes_range(
    b: &Bytes,
    start: Option<isize>,
    stop: Option<isize>,
    step: Option<isize>,
) -> MoraResult<Value> {
    let st = step.unwrap_or(1);
    if st == 0 {
        return Err(MoraError::Runtime("slice step cannot be zero".to_string()));
    }
    let n = b.len() as isize;
    if st == 1 {
        let mut s = start.unwrap_or(0);
        let mut e = stop.unwrap_or(n);
        if s < 0 {
            s += n;
        }
        if e < 0 {
            e += n;
        }
        let s = s.clamp(0, n) as usize;
        let e = e.clamp(0, n) as usize;
        if s >= e {
            return Ok(Value::Bytes(Bytes::new()));
        }
        return Ok(Value::Bytes(b.slice(s, e)));
    }
    let mut out = Vec::new();
    let raw = b.as_slice();
    if st > 0 {
        let mut s = start.unwrap_or(0);
        let mut e = stop.unwrap_or(n);
        if s < 0 {
            s += n;
        }
        if e < 0 {
            e += n;
        }
        let s = s.clamp(0, n);
        let e = e.clamp(0, n);
        let mut cur = s;
        while cur < e {
            out.push(raw[cur as usize]);
            cur += st;
        }
    } else {
        let mut s = start.unwrap_or(n - 1);
        let mut e = stop.unwrap_or(-n - 1);
        if s < 0 {
            s += n;
        }
        if stop.is_some() && e < 0 {
            e += n;
        }
        let s = s.clamp(-1, n - 1);
        let e = e.clamp(-1, n - 1);
        let mut cur = s;
        while cur > e {
            out.push(raw[cur as usize]);
            cur += st;
        }
    }
    Ok(Value::Bytes(Bytes::from_vec(out)))
}

/// 完整 `Value::Bytes` 方法求值（消费 `bytes` 所有权以支持 Perceus/FBIP 原地修改）。
pub(crate) fn call_method_bytes_fbip(
    bytes: Bytes,
    method: &str,
    args: &[Value],
    fbip_stats: Option<&FbipCounters>,
) -> MoraResult<Value> {
    let record_reuse = |reused: bool| {
        if reused && let Some(stats) = fbip_stats {
            stats.on_bytes_reuse();
        }
    };
    match method {
        "len" => Ok(Value::Int(bytes.len() as i64)),
        "is_empty" => Ok(Value::Bool(bytes.is_empty())),
        "get" => {
            let idx = expect_nonneg_usize(args.first(), "bytes.get", "index")?;
            Ok(match bytes.get(idx) {
                Some(b) => Value::Int(i64::from(b)),
                None => Value::Nil,
            })
        }
        "at" => {
            let idx = expect_nonneg_usize(args.first(), "bytes.at", "index")?;
            bytes
                .get(idx)
                .map(|b| Value::Int(i64::from(b)))
                .ok_or_else(|| {
                    MoraError::Runtime(format!(
                        "bytes index {idx} out of bounds (len {})",
                        bytes.len()
                    ))
                })
        }
        "slice" => {
            if args.len() != 2 {
                return Err(MoraError::Runtime(format!(
                    "bytes.slice(start, end) expects 2 arguments, got {}",
                    args.len()
                )));
            }
            let start = expect_nonneg_usize(args.first(), "bytes.slice", "start")?;
            let end = expect_nonneg_usize(args.get(1), "bytes.slice", "end")?;
            if start > end || end > bytes.len() {
                return Err(MoraError::Runtime(format!(
                    "bytes.slice: invalid range [{start}..{end}) for len {}",
                    bytes.len()
                )));
            }
            Ok(Value::Bytes(bytes.slice(start, end)))
        }
        "push" => {
            let b = expect_byte_u8(args.first(), "bytes.push")?;
            let (updated, reused) = bytes.push_owned(b);
            record_reuse(reused);
            Ok(Value::Bytes(updated))
        }
        "set" => {
            if args.len() != 2 {
                return Err(MoraError::Runtime(format!(
                    "bytes.set(index, byte) expects 2 arguments, got {}",
                    args.len()
                )));
            }
            let idx = expect_nonneg_usize(args.first(), "bytes.set", "index")?;
            if idx >= bytes.len() {
                return Err(MoraError::Runtime(format!(
                    "bytes index {idx} out of bounds (len {})",
                    bytes.len()
                )));
            }
            let b = expect_byte_u8(args.get(1), "bytes.set")?;
            let (updated, reused) = bytes.set_owned(idx, b);
            record_reuse(reused);
            Ok(Value::Bytes(updated))
        }
        "concat" => {
            let other = expect_bytes_arg(args.first(), "bytes.concat", "other")?;
            let (updated, reused) = bytes.extend_owned(other.as_slice());
            record_reuse(reused);
            Ok(Value::Bytes(updated))
        }
        "find" => {
            if args.is_empty() || args.len() > 2 {
                return Err(MoraError::Runtime(format!(
                    "bytes.find(needle, start?) expects 1 or 2 arguments, got {}",
                    args.len()
                )));
            }
            let needle = expect_bytes_arg(args.first(), "bytes.find", "needle")?;
            let start = match args.get(1) {
                None | Some(Value::Nil) => 0,
                Some(v) => expect_nonneg_usize(Some(v), "bytes.find", "start")?,
            };
            Ok(Value::Int(
                bytes
                    .find(needle.as_slice(), start)
                    .map(|p| p as i64)
                    .unwrap_or(-1),
            ))
        }
        "starts_with" => {
            let prefix = expect_bytes_arg(args.first(), "bytes.starts_with", "prefix")?;
            Ok(Value::Bool(bytes.as_slice().starts_with(prefix.as_slice())))
        }
        "ends_with" => {
            let suffix = expect_bytes_arg(args.first(), "bytes.ends_with", "suffix")?;
            Ok(Value::Bool(bytes.as_slice().ends_with(suffix.as_slice())))
        }
        "contains" => {
            let sub = expect_bytes_arg(args.first(), "bytes.contains", "sub")?;
            Ok(Value::Bool(bytes.find(sub.as_slice(), 0).is_some()))
        }
        "split" => {
            let sep = expect_bytes_arg(args.first(), "bytes.split", "sep")?;
            let parts: Vec<Value> = bytes
                .split(sep.as_slice())
                .into_iter()
                .map(Value::Bytes)
                .collect();
            Ok(Value::List(parts.into()))
        }
        "to_utf8" => std::str::from_utf8(bytes.as_slice())
            .map(|s| Value::String(s.to_string()))
            .map_err(|e| MoraError::Runtime(format!("bytes.to_utf8: invalid UTF-8 sequence: {e}"))),
        "try_to_utf8" => Ok(match std::str::from_utf8(bytes.as_slice()) {
            Ok(s) => make_result_ok(Value::String(s.to_string())),
            Err(e) => make_result_err(format!("invalid UTF-8 sequence: {e}")),
        }),
        "to_utf8_lossy" => Ok(Value::String(
            String::from_utf8_lossy(bytes.as_slice()).into_owned(),
        )),
        "to_hex" => Ok(Value::String(hex_encode(bytes.as_slice()))),
        "to_list" => {
            let items: Vec<Value> = bytes
                .as_slice()
                .iter()
                .map(|&b| Value::Int(i64::from(b)))
                .collect();
            Ok(Value::List(items.into()))
        }
        "read_u16_le" => {
            let offset = expect_nonneg_usize(args.first(), "bytes.read_u16_le", "offset")?;
            Ok(Value::Int(bytes.read_u16_le(offset)?))
        }
        "read_i16_le" => {
            let offset = expect_nonneg_usize(args.first(), "bytes.read_i16_le", "offset")?;
            Ok(Value::Int(bytes.read_i16_le(offset)?))
        }
        "read_u32_le" => {
            let offset = expect_nonneg_usize(args.first(), "bytes.read_u32_le", "offset")?;
            Ok(Value::Int(bytes.read_u32_le(offset)?))
        }
        "read_i32_le" => {
            let offset = expect_nonneg_usize(args.first(), "bytes.read_i32_le", "offset")?;
            Ok(Value::Int(bytes.read_i32_le(offset)?))
        }
        "read_i64_le" => {
            let offset = expect_nonneg_usize(args.first(), "bytes.read_i64_le", "offset")?;
            Ok(Value::Int(bytes.read_i64_le(offset)?))
        }
        "read_f32_le" => {
            let offset = expect_nonneg_usize(args.first(), "bytes.read_f32_le", "offset")?;
            Ok(Value::Float(bytes.read_f32_le(offset)?))
        }
        "read_f64_le" => {
            let offset = expect_nonneg_usize(args.first(), "bytes.read_f64_le", "offset")?;
            Ok(Value::Float(bytes.read_f64_le(offset)?))
        }
        "push_u16_le" => {
            let Some(Value::Int(n)) = args.first() else {
                return Err(MoraError::Runtime("bytes.push_u16_le: expected int".into()));
            };
            let val = u16::try_from(*n).map_err(|_| {
                MoraError::Runtime(format!("bytes.push_u16_le: {n} out of range 0..=65535"))
            })?;
            let (updated, reused) = bytes.extend_owned(&val.to_le_bytes());
            record_reuse(reused);
            Ok(Value::Bytes(updated))
        }
        "push_i16_le" => {
            let Some(Value::Int(n)) = args.first() else {
                return Err(MoraError::Runtime("bytes.push_i16_le: expected int".into()));
            };
            let val = i16::try_from(*n).map_err(|_| {
                MoraError::Runtime(format!(
                    "bytes.push_i16_le: {n} out of range -32768..=32767"
                ))
            })?;
            let (updated, reused) = bytes.extend_owned(&val.to_le_bytes());
            record_reuse(reused);
            Ok(Value::Bytes(updated))
        }
        "push_u32_le" => {
            let Some(Value::Int(n)) = args.first() else {
                return Err(MoraError::Runtime("bytes.push_u32_le: expected int".into()));
            };
            let val = u32::try_from(*n).map_err(|_| {
                MoraError::Runtime(format!(
                    "bytes.push_u32_le: {n} out of range 0..=4294967295"
                ))
            })?;
            let (updated, reused) = bytes.extend_owned(&val.to_le_bytes());
            record_reuse(reused);
            Ok(Value::Bytes(updated))
        }
        "push_i32_le" => {
            let Some(Value::Int(n)) = args.first() else {
                return Err(MoraError::Runtime("bytes.push_i32_le: expected int".into()));
            };
            let val = i32::try_from(*n).map_err(|_| {
                MoraError::Runtime(format!("bytes.push_i32_le: {n} out of i32 range"))
            })?;
            let (updated, reused) = bytes.extend_owned(&val.to_le_bytes());
            record_reuse(reused);
            Ok(Value::Bytes(updated))
        }
        "push_i64_le" => {
            let Some(Value::Int(n)) = args.first() else {
                return Err(MoraError::Runtime("bytes.push_i64_le: expected int".into()));
            };
            let (updated, reused) = bytes.extend_owned(&n.to_le_bytes());
            record_reuse(reused);
            Ok(Value::Bytes(updated))
        }
        "push_f32_le" => {
            let Some(v) = args.first().and_then(value_as_f64) else {
                return Err(MoraError::Runtime(
                    "bytes.push_f32_le: expected numeric value".into(),
                ));
            };
            let (updated, reused) = bytes.extend_owned(&(v as f32).to_le_bytes());
            record_reuse(reused);
            Ok(Value::Bytes(updated))
        }
        "push_f64_le" => {
            let Some(v) = args.first().and_then(value_as_f64) else {
                return Err(MoraError::Runtime(
                    "bytes.push_f64_le: expected numeric value".into(),
                ));
            };
            let (updated, reused) = bytes.extend_owned(&v.to_le_bytes());
            record_reuse(reused);
            Ok(Value::Bytes(updated))
        }
        _ => Err(MoraError::Runtime(format!("Bytes has no method: {method}"))),
    }
}
