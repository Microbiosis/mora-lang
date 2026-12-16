//! Explicit-stack RFC 8259 parser shared by neutral and runtime adapters.

use std::collections::BTreeMap;

use super::value::JsonValue;
use super::{JsonBuilder, JsonError};

/// Maximum permitted JSON container nesting depth.
pub const MAX_JSON_DEPTH: usize = 256;

enum OpenContainer<B: JsonBuilder> {
    Array(B::ArrayAcc),
    Object {
        accumulator: B::ObjectAcc,
        pending_key: Option<String>,
    },
}

fn attach_or_set<B: JsonBuilder>(
    stack: &mut [OpenContainer<B>],
    root: &mut Option<B::Output>,
    value: B::Output,
) {
    match stack.last_mut() {
        Some(OpenContainer::Array(array)) => B::push_array(array, value),
        Some(OpenContainer::Object {
            accumulator,
            pending_key,
        }) => {
            if let Some(key) = pending_key.take() {
                B::insert_object(accumulator, key, value);
            }
        }
        None => *root = Some(value),
    }
}

/// Parse one root JSON value with strict RFC 8259 rules and an explicit stack.
pub fn parse_json_with<B: JsonBuilder>(input: &str) -> Result<B::Output, JsonError> {
    let bytes = input.as_bytes();
    let mut position = skip_ws(bytes, 0);
    if position >= bytes.len() {
        return Err(JsonError::from("Empty JSON"));
    }

    enum Phase {
        ExpectValue,
        AfterValue,
    }

    let mut stack: Vec<OpenContainer<B>> = Vec::new();
    let mut root: Option<B::Output> = None;
    let mut phase = Phase::ExpectValue;

    loop {
        match phase {
            Phase::ExpectValue => {
                position = skip_ws(bytes, position);
                if position >= bytes.len() {
                    return Err(JsonError::from(if stack.is_empty() {
                        "Unexpected end of JSON input"
                    } else {
                        "Unterminated JSON container"
                    }));
                }
                match bytes[position] {
                    b'[' => {
                        if stack.len() >= MAX_JSON_DEPTH {
                            return Err(JsonError::from(format!(
                                "JSON nesting depth exceeds maximum of {MAX_JSON_DEPTH}"
                            )));
                        }
                        position += 1;
                        position = skip_ws(bytes, position);
                        if position < bytes.len() && bytes[position] == b']' {
                            position += 1;
                            attach_or_set::<B>(
                                &mut stack,
                                &mut root,
                                B::finish_array(B::begin_array()),
                            );
                            phase = Phase::AfterValue;
                        } else {
                            stack.push(OpenContainer::Array(B::begin_array()));
                        }
                    }
                    b'{' => {
                        if stack.len() >= MAX_JSON_DEPTH {
                            return Err(JsonError::from(format!(
                                "JSON nesting depth exceeds maximum of {MAX_JSON_DEPTH}"
                            )));
                        }
                        position += 1;
                        position = skip_ws(bytes, position);
                        if position < bytes.len() && bytes[position] == b'}' {
                            position += 1;
                            attach_or_set::<B>(
                                &mut stack,
                                &mut root,
                                B::finish_object(B::begin_object()),
                            );
                            phase = Phase::AfterValue;
                        } else {
                            let key = parse_string_at(bytes, &mut position)?;
                            position = skip_ws(bytes, position);
                            if position >= bytes.len() || bytes[position] != b':' {
                                return Err(JsonError::from("Expected ':' in JSON object"));
                            }
                            position += 1;
                            stack.push(OpenContainer::Object {
                                accumulator: B::begin_object(),
                                pending_key: Some(key),
                            });
                        }
                    }
                    _ => {
                        let value = parse_scalar_at::<B>(bytes, &mut position)?;
                        attach_or_set::<B>(&mut stack, &mut root, value);
                        phase = Phase::AfterValue;
                    }
                }
            }
            Phase::AfterValue => {
                position = skip_ws(bytes, position);
                match stack.pop() {
                    None => {
                        if position < bytes.len() {
                            return Err(JsonError::from(format!(
                                "Unexpected trailing JSON data at byte {position}"
                            )));
                        }
                        return root.ok_or_else(|| JsonError::from("Empty JSON"));
                    }
                    Some(OpenContainer::Array(array)) => {
                        if position >= bytes.len() {
                            return Err(JsonError::from("Unterminated JSON array"));
                        }
                        match bytes[position] {
                            b',' => {
                                position += 1;
                                stack.push(OpenContainer::Array(array));
                                phase = Phase::ExpectValue;
                            }
                            b']' => {
                                position += 1;
                                attach_or_set::<B>(&mut stack, &mut root, B::finish_array(array));
                            }
                            other => {
                                return Err(JsonError::from(format!(
                                    "Expected ',' or ']' in JSON array, found '{}'",
                                    other as char
                                )));
                            }
                        }
                    }
                    Some(OpenContainer::Object { accumulator, .. }) => {
                        if position >= bytes.len() {
                            return Err(JsonError::from("Unterminated JSON object"));
                        }
                        match bytes[position] {
                            b',' => {
                                position += 1;
                                position = skip_ws(bytes, position);
                                let key = parse_string_at(bytes, &mut position)?;
                                position = skip_ws(bytes, position);
                                if position >= bytes.len() || bytes[position] != b':' {
                                    return Err(JsonError::from("Expected ':' in JSON object"));
                                }
                                position += 1;
                                stack.push(OpenContainer::Object {
                                    accumulator,
                                    pending_key: Some(key),
                                });
                                phase = Phase::ExpectValue;
                            }
                            b'}' => {
                                position += 1;
                                attach_or_set::<B>(
                                    &mut stack,
                                    &mut root,
                                    B::finish_object(accumulator),
                                );
                            }
                            other => {
                                return Err(JsonError::from(format!(
                                    "Expected ',' or '}}' in JSON object, found '{}'",
                                    other as char
                                )));
                            }
                        }
                    }
                }
            }
        }
    }
}

fn parse_scalar_at<B: JsonBuilder>(
    bytes: &[u8],
    position: &mut usize,
) -> Result<B::Output, JsonError> {
    match bytes[*position] {
        b'"' => parse_string_at(bytes, position).map(B::string),
        b't' => {
            if bytes[*position..].starts_with(b"true") {
                *position += 4;
                Ok(B::bool(true))
            } else {
                Err(JsonError::from("Expected 'true'"))
            }
        }
        b'f' => {
            if bytes[*position..].starts_with(b"false") {
                *position += 5;
                Ok(B::bool(false))
            } else {
                Err(JsonError::from("Expected 'false'"))
            }
        }
        b'n' => {
            if bytes[*position..].starts_with(b"null") {
                *position += 4;
                Ok(B::null())
            } else {
                Err(JsonError::from("Expected 'null'"))
            }
        }
        b'-' | b'0'..=b'9' => parse_number_at::<B>(bytes, position),
        other => Err(JsonError::from(format!(
            "Unexpected character in JSON: '{}'",
            other as char
        ))),
    }
}

fn parse_string_at(bytes: &[u8], position: &mut usize) -> Result<String, JsonError> {
    if *position >= bytes.len() || bytes[*position] != b'"' {
        return Err(JsonError::from("Expected '\"'"));
    }
    *position += 1;
    let mut output = String::new();
    while *position < bytes.len() {
        match bytes[*position] {
            b'"' => {
                *position += 1;
                return Ok(output);
            }
            b'\\' => {
                *position += 1;
                if *position >= bytes.len() {
                    return Err(JsonError::from("Unterminated string escape"));
                }
                let escape = bytes[*position];
                *position += 1;
                match escape {
                    b'"' => output.push('"'),
                    b'\\' => output.push('\\'),
                    b'/' => output.push('/'),
                    b'b' => output.push('\u{0008}'),
                    b'f' => output.push('\u{000C}'),
                    b'n' => output.push('\n'),
                    b'r' => output.push('\r'),
                    b't' => output.push('\t'),
                    b'u' => {
                        let code = parse_hex4(bytes, position)?;
                        if (0xD800..0xDC00).contains(&code) {
                            if *position + 6 > bytes.len()
                                || bytes[*position] != b'\\'
                                || bytes[*position + 1] != b'u'
                            {
                                return Err(JsonError::from(format!(
                                    "Invalid escape: unpaired surrogate \\u{:04X}",
                                    code
                                )));
                            }
                            *position += 2;
                            let low = parse_hex4(bytes, position)?;
                            if !(0xDC00..0xE000).contains(&low) {
                                return Err(JsonError::from(format!(
                                    "Invalid escape: \\u{:04X} is not followed by a low surrogate",
                                    code
                                )));
                            }
                            let combined = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                            let character = char::from_u32(combined).ok_or_else(|| {
                                JsonError::from("Invalid escape: bad surrogate pair")
                            })?;
                            output.push(character);
                        } else if (0xDC00..0xE000).contains(&code) {
                            return Err(JsonError::from(format!(
                                "Invalid escape: unpaired low surrogate \\u{:04X}",
                                code
                            )));
                        } else {
                            let character = char::from_u32(code).ok_or_else(|| {
                                JsonError::from(format!("Invalid escape: \\u{:04X}", code))
                            })?;
                            output.push(character);
                        }
                    }
                    other => {
                        return Err(JsonError::from(format!(
                            "Invalid escape: \\{}",
                            other as char
                        )));
                    }
                }
            }
            byte if byte < 0x20 => {
                return Err(JsonError::from(format!(
                    "Unescaped control character 0x{:02X} in JSON string",
                    byte
                )));
            }
            _ => {
                let start = *position;
                while *position < bytes.len()
                    && bytes[*position] != b'"'
                    && bytes[*position] != b'\\'
                    && bytes[*position] >= 0x20
                {
                    *position += 1;
                }
                let chunk = std::str::from_utf8(&bytes[start..*position]).map_err(|error| {
                    JsonError::from(format!("Invalid UTF-8 in JSON string: {}", error))
                })?;
                output.push_str(chunk);
            }
        }
    }
    Err(JsonError::from("Unterminated string"))
}

fn parse_hex4(bytes: &[u8], position: &mut usize) -> Result<u32, JsonError> {
    if *position + 4 > bytes.len() {
        return Err(JsonError::from("Truncated \\u escape"));
    }
    let hex = std::str::from_utf8(&bytes[*position..*position + 4])
        .map_err(|error| JsonError::from(format!("Invalid \\u escape: {}", error)))?;
    *position += 4;
    u32::from_str_radix(hex, 16)
        .map_err(|_| JsonError::from(format!("Invalid \\u escape: \\u{}", hex)))
}

fn parse_number_at<B: JsonBuilder>(
    bytes: &[u8],
    position: &mut usize,
) -> Result<B::Output, JsonError> {
    let start = *position;
    if bytes.get(*position) == Some(&b'-') {
        *position += 1;
    }
    match bytes.get(*position) {
        Some(b'0') => {
            *position += 1;
            if bytes.get(*position).is_some_and(u8::is_ascii_digit) {
                return Err(JsonError::from("Leading zero in JSON number"));
            }
        }
        Some(b'1'..=b'9') => {
            *position += 1;
            while *position < bytes.len() && bytes[*position].is_ascii_digit() {
                *position += 1;
            }
        }
        _ => {
            return Err(JsonError::from("Expected digit in JSON number"));
        }
    }

    let mut has_decimal_or_exp = false;
    if bytes.get(*position) == Some(&b'.') {
        has_decimal_or_exp = true;
        *position += 1;
        if !bytes.get(*position).is_some_and(u8::is_ascii_digit) {
            return Err(JsonError::from(
                "Missing digits after decimal point in JSON number",
            ));
        }
        while *position < bytes.len() && bytes[*position].is_ascii_digit() {
            *position += 1;
        }
    }

    if matches!(bytes.get(*position), Some(b'e' | b'E')) {
        has_decimal_or_exp = true;
        *position += 1;
        if matches!(bytes.get(*position), Some(b'+' | b'-')) {
            *position += 1;
        }
        if !bytes.get(*position).is_some_and(u8::is_ascii_digit) {
            return Err(JsonError::from("Missing digits in JSON number exponent"));
        }
        while *position < bytes.len() && bytes[*position].is_ascii_digit() {
            *position += 1;
        }
    }

    let raw = std::str::from_utf8(&bytes[start..*position])
        .map_err(|error| JsonError::from(format!("Invalid number encoding: {}", error)))?;
    B::number(raw, has_decimal_or_exp)
}

fn skip_ws(bytes: &[u8], mut position: usize) -> usize {
    while position < bytes.len() {
        match bytes[position] {
            b' ' | b'\t' | b'\n' | b'\r' => position += 1,
            _ => break,
        }
    }
    position
}

struct NeutralJsonBuilder;

impl JsonBuilder for NeutralJsonBuilder {
    type Output = JsonValue;
    type ArrayAcc = Vec<JsonValue>;
    type ObjectAcc = BTreeMap<String, JsonValue>;

    fn null() -> Self::Output {
        JsonValue::Null
    }

    fn bool(value: bool) -> Self::Output {
        JsonValue::Bool(value)
    }

    fn number(raw: &str, has_decimal_or_exp: bool) -> Result<Self::Output, JsonError> {
        // Integers without a decimal point/exponent stay exact in `Int(i64)`.
        // Integer literals outside the i64 range fall back to a finite `Float`
        // (lossy), while anything outside finite f64 range is rejected as overflow.
        if !has_decimal_or_exp && let Ok(value) = raw.parse::<i64>() {
            return Ok(JsonValue::Int(value));
        }
        let number: f64 = raw
            .parse()
            .map_err(|_| JsonError::from(format!("Invalid number: {}", raw)))?;
        if !number.is_finite() {
            return Err(JsonError::from(format!("Number literal overflow: {}", raw)));
        }
        Ok(JsonValue::Float(number))
    }

    fn string(value: String) -> Self::Output {
        JsonValue::String_(value)
    }

    fn begin_array() -> Self::ArrayAcc {
        Vec::new()
    }

    fn push_array(array: &mut Self::ArrayAcc, value: Self::Output) {
        array.push(value);
    }

    fn finish_array(array: Self::ArrayAcc) -> Self::Output {
        JsonValue::Array(array)
    }

    fn begin_object() -> Self::ObjectAcc {
        BTreeMap::new()
    }

    fn insert_object(object: &mut Self::ObjectAcc, key: String, value: Self::Output) {
        object.insert(key, value);
    }

    fn finish_object(object: Self::ObjectAcc) -> Self::Output {
        JsonValue::Object(object)
    }
}

/// Parser wrapper over the shared explicit-stack engine.
pub struct JsonParser<'a> {
    source: &'a str,
}

impl<'a> JsonParser<'a> {
    pub fn new(source: &'a str) -> Self {
        Self { source }
    }

    pub fn parse_value(&mut self) -> Result<JsonValue, JsonError> {
        parse(self.source)
    }
}

/// Parse an RFC 8259 JSON string into a deterministic [`JsonValue`] tree.
pub fn parse(source: &str) -> Result<JsonValue, JsonError> {
    parse_json_with::<NeutralJsonBuilder>(source)
}
