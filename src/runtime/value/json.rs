//! Runtime `Value` adapter for the neutral JSON parser and serializer.

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::common::json::{
    JsonBuilder, JsonError, MAX_JSON_DEPTH, parse_json_with, write_escaped_json_string,
};
use crate::error::{MoraError, MoraResult};
use crate::runtime::value::Value;

/// Builds runtime [`Value`] nodes with the neutral explicit-stack JSON parser.
pub struct FlowJsonBuilder;

impl JsonBuilder for FlowJsonBuilder {
    type Output = Value;
    type ArrayAcc = Vec<Value>;
    type ObjectAcc = HashMap<String, Value>;

    fn null() -> Self::Output {
        Value::Nil
    }

    fn bool(value: bool) -> Self::Output {
        Value::Bool(value)
    }

    fn number(raw: &str, has_decimal_or_exp: bool) -> Result<Self::Output, JsonError> {
        if !has_decimal_or_exp {
            if let Ok(number) = raw.parse::<i64>() {
                Ok(Value::Int(number))
            } else {
                Err(JsonError::from(format!(
                    "Integer literal out of i64 range: {}",
                    raw
                )))
            }
        } else {
            let number: f64 = raw
                .parse()
                .map_err(|_| JsonError::from(format!("Invalid number: {}", raw)))?;
            if !number.is_finite() {
                return Err(JsonError::from(format!("Number literal overflow: {}", raw)));
            }
            Ok(Value::Float(number))
        }
    }

    fn string(value: String) -> Self::Output {
        Value::String(value)
    }

    fn begin_array() -> Self::ArrayAcc {
        Vec::new()
    }

    fn push_array(array: &mut Self::ArrayAcc, value: Self::Output) {
        array.push(value);
    }

    fn finish_array(array: Self::ArrayAcc) -> Self::Output {
        Value::List(array.into())
    }

    fn begin_object() -> Self::ObjectAcc {
        HashMap::new()
    }

    fn insert_object(object: &mut Self::ObjectAcc, key: String, value: Self::Output) {
        object.insert(key, value);
    }

    fn finish_object(object: Self::ObjectAcc) -> Self::Output {
        Value::Dict(object.into())
    }
}

impl From<JsonError> for MoraError {
    fn from(error: JsonError) -> Self {
        Self::Serialization(error.to_string())
    }
}

/// Parse JSON into runtime [`Value`], projecting neutral errors at this boundary.
pub fn json_to_value(json: &str) -> MoraResult<Value> {
    parse_json_with::<FlowJsonBuilder>(json).map_err(MoraError::from)
}

/// Serialize a runtime [`Value`] with an explicit stack.
pub fn value_to_json(value: &Value) -> String {
    use std::borrow::Cow;

    enum SerStep<'a> {
        Val(Cow<'a, Value>, usize),
        Raw(&'static str),
        KeyQuoted(String),
    }

    let mut out = String::new();
    let mut stack = vec![SerStep::Val(Cow::Borrowed(value), 0)];

    while let Some(step) = stack.pop() {
        match step {
            SerStep::Raw(s) => out.push_str(s),
            SerStep::KeyQuoted(k) => {
                out.push('"');
                write_escaped_json_string(&mut out, &k);
                out.push_str("\":");
            }
            SerStep::Val(cow, atom_depth) => match cow.as_ref() {
                Value::String(s) => {
                    out.push('"');
                    write_escaped_json_string(&mut out, s);
                    out.push('"');
                }
                Value::Bytes(b) => {
                    out.push('[');
                    for (idx, &byte) in b.as_slice().iter().enumerate() {
                        if idx > 0 {
                            out.push(',');
                        }
                        let _ = write!(out, "{}", byte);
                    }
                    out.push(']');
                }
                Value::Char(c) => {
                    let mut buf = [0u8; 4];
                    let s = c.encode_utf8(&mut buf);
                    out.push('"');
                    write_escaped_json_string(&mut out, s);
                    out.push('"');
                }
                Value::Int(i) => {
                    let _ = write!(out, "{}", i);
                }
                Value::Scalar(s) => {
                    if s.dtype().is_float() {
                        let f = s.as_f64();
                        if !f.is_finite() {
                            out.push_str("null");
                        } else if f.fract() == 0.0 {
                            let _ = write!(out, "{:.1}", f);
                        } else {
                            let _ = write!(out, "{}", f);
                        }
                    } else {
                        let _ = write!(out, "{}", s);
                    }
                }
                Value::Float(f) => {
                    if !f.is_finite() {
                        out.push_str("null");
                    } else if f.fract() == 0.0 {
                        let _ = write!(out, "{:.1}", f);
                    } else {
                        let _ = write!(out, "{}", f);
                    }
                }
                Value::Bool(true) => out.push_str("true"),
                Value::Bool(false) => out.push_str("false"),
                Value::Nil
                | Value::Compose(_)
                | Value::Partial(_, _)
                | Value::Curry { .. }
                | Value::Cons { .. } => out.push_str("null"),
                Value::Task { name, .. } => {
                    out.push_str("\"<task ");
                    write_escaped_json_string(&mut out, name);
                    out.push_str(">\"");
                }
                Value::Closure { .. } => out.push_str("\"<closure>\""),
                Value::Builtin(name) => {
                    let _ = write!(out, "\"<builtin {}>\"", name);
                }
                Value::TraitObject { .. } => out.push_str("\"<trait_object>\""),
                Value::Continuation(_) => out.push_str("\"<continuation>\""),
                Value::Channel(_) => out.push_str("\"<channel>\""),
                Value::TaskHandle(_) => out.push_str("\"<task_handle>\""),
                Value::Context(_) => out.push_str("\"<context>\""),
                Value::TcpListener(_) => out.push_str("\"<tcp_listener>\""),
                Value::TcpStream(_) => out.push_str("\"<tcp_stream>\""),
                Value::TlsListener(_) => out.push_str("\"<tls_listener>\""),
                Value::TlsStream(_) => out.push_str("\"<tls_stream>\""),
                Value::ComputeDag(_) => out.push_str("\"<compute_dag>\""),
                Value::KVAllocator(_) => out.push_str("\"<kv_allocator>\""),
                Value::MemoryPool(_) => out.push_str("\"<memory_pool>\""),
                Value::GpuKernel(k) => {
                    out.push_str("\"<gpu_kernel:");
                    out.push_str(k.name());
                    out.push_str(">\"");
                }
                Value::ProcessGroup(_) => out.push_str("\"<process_group>\""),
                Value::TraceProfiler(_) => out.push_str("\"<trace_profiler>\""),
                Value::External(obj) => match obj.to_json() {
                    Some(v) if atom_depth < MAX_JSON_DEPTH => {
                        stack.push(SerStep::Val(Cow::Owned(v), atom_depth + 1));
                    }
                    Some(_) => out.push_str("null"),
                    None => {
                        out.push_str("\"<external:");
                        write_escaped_json_string(&mut out, obj.type_name());
                        out.push_str(">\"");
                    }
                },
                Value::Atom(arc) => {
                    if atom_depth >= MAX_JSON_DEPTH {
                        out.push_str("null");
                    } else {
                        let inner = arc.lock().clone();
                        stack.push(SerStep::Val(Cow::Owned(inner), atom_depth + 1));
                    }
                }
                Value::List(_) => {
                    out.push('[');
                    stack.push(SerStep::Raw("]"));
                    let children: Vec<_> = match cow {
                        Cow::Borrowed(Value::List(items)) => {
                            items.iter().map(Cow::Borrowed).collect()
                        }
                        Cow::Owned(Value::List(items)) => {
                            items.iter().cloned().map(Cow::Owned).collect()
                        }
                        _ => unreachable!(),
                    };
                    for (idx, item) in children.into_iter().enumerate().rev() {
                        stack.push(SerStep::Val(item, atom_depth));
                        if idx > 0 {
                            stack.push(SerStep::Raw(","));
                        }
                    }
                }
                Value::Tensor(t) => {
                    stack.push(SerStep::Val(Cow::Owned(t.to_nested_list()), atom_depth));
                }
                Value::StructType(def) => {
                    stack.push(SerStep::Val(Cow::Owned(def.to_schema_value()), atom_depth));
                }
                Value::StructInstance { fields, def, .. } => {
                    out.push('{');
                    stack.push(SerStep::Raw("}"));
                    let mut projected: Vec<(String, Value)> = Vec::new();
                    for (idx, fdef) in def.fields.iter().enumerate() {
                        let fname = &fdef.name;
                        let Some(val) = fields.get_slot(idx) else {
                            continue;
                        };
                        let json_tag = fdef
                            .tags
                            .iter()
                            .find(|(k, _)| k == "json")
                            .map(|(_, v)| v.as_str());
                        let mut key = fname.clone();
                        let mut omit_empty = false;
                        if let Some(tag) = json_tag {
                            if tag == "-" {
                                continue;
                            }
                            let mut parts = tag.split(',');
                            if let Some(alias) = parts.next()
                                && !alias.is_empty()
                            {
                                key = alias.to_string();
                            }
                            for opt in parts {
                                if opt.trim() == "omitempty" {
                                    omit_empty = true;
                                }
                            }
                        }
                        if omit_empty && is_json_empty_value(val) {
                            continue;
                        }
                        projected.push((key, val.clone()));
                    }
                    for (idx, (k, val)) in projected.into_iter().enumerate().rev() {
                        stack.push(SerStep::Val(Cow::Owned(val), atom_depth));
                        stack.push(SerStep::KeyQuoted(k));
                        if idx > 0 {
                            stack.push(SerStep::Raw(","));
                        }
                    }
                }
                Value::EnumType(def) => {
                    out.push_str("\"<enum ");
                    write_escaped_json_string(&mut out, &def.name);
                    out.push_str(">\"");
                }
                Value::EnumVariant {
                    variant, payload, ..
                } => {
                    if payload.is_empty() {
                        out.push('"');
                        write_escaped_json_string(&mut out, variant);
                        out.push('"');
                    } else {
                        out.push('{');
                        stack.push(SerStep::Raw("}"));
                        let inner = if payload.len() == 1 {
                            payload[0].clone()
                        } else {
                            Value::List(payload.clone().into())
                        };
                        stack.push(SerStep::Val(Cow::Owned(inner), atom_depth));
                        stack.push(SerStep::KeyQuoted(variant.clone()));
                    }
                }
                Value::GradFn { .. } => out.push_str("\"<grad>\""),
                Value::MissingArg => out.push_str("null"),
                Value::Dict(_) => {
                    out.push('{');
                    stack.push(SerStep::Raw("}"));
                    let mut entries: Vec<_> = match cow {
                        Cow::Borrowed(Value::Dict(map)) => map
                            .iter()
                            .map(|(k, v)| (k.clone(), Cow::Borrowed(v)))
                            .collect(),
                        Cow::Owned(Value::Dict(map)) => {
                            map.into_iter().map(|(k, v)| (k, Cow::Owned(v))).collect()
                        }
                        _ => unreachable!(),
                    };
                    entries.sort_by(|a, b| a.0.cmp(&b.0));
                    for (idx, (k, val)) in entries.into_iter().enumerate().rev() {
                        stack.push(SerStep::Val(val, atom_depth));
                        stack.push(SerStep::KeyQuoted(k));
                        if idx > 0 {
                            stack.push(SerStep::Raw(","));
                        }
                    }
                }
            },
        }
    }

    out
}

fn is_json_empty_value(value: &Value) -> bool {
    match value {
        Value::Nil | Value::MissingArg => true,
        Value::Bool(false) => true,
        Value::Int(0) => true,
        Value::Float(number) if *number == 0.0 => true,
        Value::String(string) => string.is_empty(),
        Value::Bytes(bytes) => bytes.is_empty(),
        Value::List(list) => list.is_empty(),
        Value::Dict(dict) => dict.is_empty(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn int_roundtrip_symmetry() {
        let value = Value::Int(42);
        let json = value_to_json(&value);
        assert_eq!(json, "42");
        let value = json_to_value(&json).unwrap();
        assert_eq!(value, Value::Int(42));
    }

    #[test]
    fn float_with_fraction_roundtrip_symmetry() {
        let value = Value::Float(1.5);
        let json = value_to_json(&value);
        assert!(json.starts_with("1.5"));
        let value = json_to_value(&json).unwrap();
        match value {
            Value::Float(number) => assert!((number - 1.5).abs() < 1e-9),
            other => panic!("expected Float, got {:?}", other),
        }
    }

    #[test]
    fn float_integer_value_uses_decimal_point() {
        let value = Value::Float(42.0);
        let json = value_to_json(&value);
        assert_eq!(json, "42.0");
        let value = json_to_value(&json).unwrap();
        match value {
            Value::Float(number) => assert!((number - 42.0).abs() < 1e-9),
            other => panic!("expected Float, got {:?}", other),
        }
    }

    #[test]
    fn negative_int_roundtrip() {
        let value = Value::Int(-42);
        let json = value_to_json(&value);
        assert_eq!(json, "-42");
        let value = json_to_value(&json).unwrap();
        assert_eq!(value, Value::Int(-42));
    }

    #[test]
    fn negative_float_roundtrip() {
        let value = Value::Float(-1.5);
        let json = value_to_json(&value);
        assert!(json.starts_with("-1.5"));
        let value = json_to_value(&json).unwrap();
        match value {
            Value::Float(number) => assert!((number - (-1.5)).abs() < 1e-9),
            other => panic!("expected Float, got {:?}", other),
        }
    }

    #[test]
    fn zero_int_vs_zero_float_distinct() {
        let int_json = value_to_json(&Value::Int(0));
        let float_json = value_to_json(&Value::Float(0.0));
        assert_eq!(int_json, "0");
        assert_eq!(float_json, "0.0");
        assert_eq!(json_to_value(&int_json).unwrap(), Value::Int(0));
        match json_to_value(&float_json).unwrap() {
            Value::Float(number) => assert!((number - 0.0).abs() < 1e-9),
            other => panic!("expected Float, got {:?}", other),
        }
    }

    #[test]
    fn scientific_notation_parsing_yields_float() {
        let value = json_to_value("1e5").unwrap();
        match value {
            Value::Float(number) => assert!((number - 100000.0).abs() < 1e-6),
            other => panic!("expected Float, got {:?}", other),
        }
    }

    #[test]
    fn large_integer_overflow_returns_explicit_error() {
        let error = json_to_value("999999999999999999999")
            .expect_err("out-of-i64 integer should return explicit range error");
        assert!(
            error.to_string().contains("out of i64 range"),
            "got: {error}"
        );
    }

    #[test]
    fn rejects_trailing_data_and_malformed_numbers() {
        for bad in [
            "007",
            "0x1F",
            "1.2.3",
            "5.",
            ".5",
            "+7",
            "1e",
            "1e+",
            r#"{"a":1}xyz"#,
            "1 2",
            "truefalse",
            "\"\n\"",
        ] {
            assert!(json_to_value(bad).is_err(), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn enforces_max_json_depth_iteratively() {
        let ok = format!(
            "{}1{}",
            "[".repeat(MAX_JSON_DEPTH),
            "]".repeat(MAX_JSON_DEPTH)
        );
        assert!(json_to_value(&ok).is_ok());

        let too_deep = format!(
            "{}1{}",
            "[".repeat(MAX_JSON_DEPTH + 1),
            "]".repeat(MAX_JSON_DEPTH + 1)
        );
        let error = json_to_value(&too_deep).expect_err("depth > MAX_JSON_DEPTH must fail");
        assert!(error.to_string().contains("depth"), "got: {error}");
    }

    #[test]
    fn dict_int_value_roundtrip() {
        let mut map = HashMap::new();
        map.insert("x".to_string(), Value::Int(42));
        map.insert("y".to_string(), Value::Float(1.5));
        let value = Value::Dict(map.into());
        let json = value_to_json(&value);
        let value = json_to_value(&json).unwrap();
        match value {
            Value::Dict(map) => {
                assert_eq!(map.get("x"), Some(&Value::Int(42)));
                match map.get("y") {
                    Some(Value::Float(number)) => assert!((number - 1.5).abs() < 1e-9),
                    other => panic!("expected Float(1.5), got {:?}", other),
                }
            }
            other => panic!("expected Dict, got {:?}", other),
        }
    }

    #[test]
    fn json_errors_keep_exact_serialization_messages() {
        let cases = [
            ("", "Empty JSON"),
            ("007", "Leading zero in JSON number"),
            (
                "999999999999999999999",
                "Integer literal out of i64 range: 999999999999999999999",
            ),
            ("1e9999", "Number literal overflow: 1e9999"),
        ];
        for (input, expected) in cases {
            assert_eq!(
                json_to_value(input),
                Err(MoraError::Serialization(expected.to_string())),
                "input: {input:?}"
            );
        }
    }
}
