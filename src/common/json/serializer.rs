//! Deterministic iterative JSON serialization and escaping.

use std::fmt::Write as _;

use super::value::JsonValue;

/// Serialize a [`JsonValue`] deterministically via an explicit stack.
pub fn to_string(value: &JsonValue) -> String {
    enum Step<'a> {
        Value(&'a JsonValue),
        Raw(&'static str),
        Key(&'a str),
    }

    let mut output = String::new();
    let mut stack = vec![Step::Value(value)];

    while let Some(step) = stack.pop() {
        match step {
            Step::Raw(raw) => output.push_str(raw),
            Step::Key(key) => {
                output.push('"');
                write_escaped_json_string(&mut output, key);
                output.push_str("\":");
            }
            Step::Value(current) => match current {
                JsonValue::Null => output.push_str("null"),
                JsonValue::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
                JsonValue::Int(value) => {
                    let _ = write!(output, "{value}");
                }
                JsonValue::Float(number) => {
                    if number.is_finite() {
                        // Rust's Debug formatting always keeps a decimal point or an
                        // exponent for finite floats, so `6.0` round-trips as Float.
                        let _ = write!(output, "{number:?}");
                    } else {
                        output.push_str("null");
                    }
                }
                JsonValue::String_(value) => {
                    output.push('"');
                    write_escaped_json_string(&mut output, value);
                    output.push('"');
                }
                JsonValue::Array(items) => {
                    output.push('[');
                    stack.push(Step::Raw("]"));
                    for (index, item) in items.iter().enumerate().rev() {
                        stack.push(Step::Value(item));
                        if index > 0 {
                            stack.push(Step::Raw(","));
                        }
                    }
                }
                JsonValue::Object(object) => {
                    output.push('{');
                    stack.push(Step::Raw("}"));
                    for (index, (key, value)) in object.iter().enumerate().rev() {
                        stack.push(Step::Value(value));
                        stack.push(Step::Key(key.as_str()));
                        if index > 0 {
                            stack.push(Step::Raw(","));
                        }
                    }
                }
            },
        }
    }

    output
}

/// Escape a JSON string without adding outer quotes.
pub fn escape_json_string(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    write_escaped_json_string(&mut output, value);
    output
}

/// Append an RFC 8259 escaped string to an existing buffer.
pub fn write_escaped_json_string(output: &mut String, value: &str) {
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{0008}' => output.push_str("\\b"),
            '\u{000C}' => output.push_str("\\f"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            character if (character as u32) < 0x20 => {
                let _ = write!(output, "\\u{:04x}", character as u32);
            }
            character => output.push(character),
        }
    }
}
