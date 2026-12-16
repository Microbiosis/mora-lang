//! Neutral JSON AST, parser, serializer, and error contracts.

use std::collections::BTreeMap;

use mora::common::json::{
    JsonBuilder, JsonError, JsonParser, JsonValue, MAX_JSON_DEPTH, escape_json_string, parse,
    parse_json_with, to_string,
};
use mora::typeck::lint::any_density::{AnyDensityConfig, AnyLedger};

#[test]
fn parser_preserves_primitives_numbers_and_accessors() {
    assert_eq!(parse("null").unwrap(), JsonValue::Null);
    assert_eq!(parse("true").unwrap(), JsonValue::Bool(true));
    assert_eq!(parse("false").unwrap(), JsonValue::Bool(false));
    assert_eq!(parse("42").unwrap(), JsonValue::Int(42));
    assert_eq!(parse("-1.5e2").unwrap(), JsonValue::Float(-150.0));
    assert_eq!(
        parse("9007199254740993").unwrap(),
        JsonValue::Int(9_007_199_254_740_993)
    );
    assert_eq!(
        parse("9223372036854775808").unwrap(),
        JsonValue::Float(9_223_372_036_854_775_808.0)
    );
    assert_eq!(parse("42").unwrap().as_i64(), Some(42));
    assert_eq!(parse("42.0").unwrap().as_i64(), None);
    assert_eq!(parse("42.0").unwrap().as_f64(), Some(42.0));
    assert_eq!(parse("42").unwrap().as_f64(), None);

    let value = JsonParser::new(r#"{"a":[1,"x"]}"#).parse_value().unwrap();
    assert_eq!(
        value.get("a").and_then(JsonValue::as_array).unwrap().len(),
        2
    );
    assert_eq!(
        value.get("a").and_then(JsonValue::as_array).unwrap()[1].as_str(),
        Some("x")
    );
    assert_eq!(value.get("a").and_then(JsonValue::as_i64), None);
    assert!(value.as_object().is_some());
}

#[test]
fn serializer_preserves_order_numbers_and_escaping() {
    let mut object = BTreeMap::new();
    object.insert(
        "z".to_string(),
        JsonValue::String_("\"\\\u{8}\u{c}\n\r\t\u{1}".into()),
    );
    object.insert(
        "a".to_string(),
        JsonValue::Array(vec![
            JsonValue::Bool(true),
            JsonValue::Null,
            JsonValue::Float(1.5),
        ]),
    );
    assert_eq!(
        to_string(&JsonValue::Object(object)),
        r#"{"a":[true,null,1.5],"z":"\"\\\b\f\n\r\t\u0001"}"#
    );
    assert_eq!(escape_json_string("😀/"), "😀/");
    assert_eq!(to_string(&JsonValue::Int(42)), "42");
    assert_eq!(to_string(&JsonValue::Float(42.0)), "42.0");
    assert_eq!(to_string(&JsonValue::Float(1.25)), "1.25");
    assert_eq!(to_string(&JsonValue::Float(f64::NAN)), "null");
    assert_eq!(to_string(&JsonValue::Float(f64::INFINITY)), "null");
    let big = JsonValue::Int(9_007_199_254_740_993);
    assert_eq!(to_string(&big), "9007199254740993");
    assert_eq!(parse(&to_string(&big)).unwrap(), big);
    let float = JsonValue::Float(6.0);
    assert_eq!(to_string(&float), "6.0");
    assert_eq!(parse(&to_string(&float)).unwrap(), float);
    assert_eq!(
        parse(r#"{"b":1,"a":2}"#).unwrap().to_string(),
        r#"{"a":2,"b":1}"#
    );
}

#[test]
fn parser_preserves_exact_error_messages() {
    let cases = [
        ("", "Empty JSON"),
        ("   ", "Empty JSON"),
        ("[", "Unterminated JSON container"),
        ("[1", "Unterminated JSON array"),
        (r#"{"a":1"#, "Unterminated JSON object"),
        (r#"{"a"}"#, "Expected ':' in JSON object"),
        ("[1,]", "Unexpected character in JSON: ']'"),
        (r#"{"a":1,}"#, "Expected '\"'"),
        ("007", "Leading zero in JSON number"),
        ("1.", "Missing digits after decimal point in JSON number"),
        ("1e+", "Missing digits in JSON number exponent"),
        (r#""\x""#, "Invalid escape: \\x"),
        (r#""\ud800""#, "Invalid escape: unpaired surrogate \\uD800"),
        (
            r#""\udc00""#,
            "Invalid escape: unpaired low surrogate \\uDC00",
        ),
        ("\"abc", "Unterminated string"),
        ("\"\n\"", "Unescaped control character 0x0A in JSON string"),
        ("truex", "Unexpected trailing JSON data at byte 4"),
        ("1 2", "Unexpected trailing JSON data at byte 2"),
        ("1e9999", "Number literal overflow: 1e9999"),
    ];
    for (input, expected) in cases {
        let error = parse(input).expect_err(input);
        assert_eq!(error.to_string(), expected, "input: {input:?}");
        let _: &dyn std::error::Error = &error;
    }
}

#[test]
fn parser_enforces_depth_limit_and_serializer_remains_iterative() {
    let accepted = format!(
        "{}1{}",
        "[".repeat(MAX_JSON_DEPTH),
        "]".repeat(MAX_JSON_DEPTH)
    );
    assert_eq!(to_string(&parse(&accepted).unwrap()), accepted);

    let rejected = format!(
        "{}1{}",
        "[".repeat(MAX_JSON_DEPTH + 1),
        "]".repeat(MAX_JSON_DEPTH + 1)
    );
    assert_eq!(
        parse(&rejected).unwrap_err().to_string(),
        format!("JSON nesting depth exceeds maximum of {MAX_JSON_DEPTH}")
    );

    let mut deep = JsonValue::Null;
    for _ in 0..4096 {
        deep = JsonValue::Array(vec![deep]);
    }
    let serialized = to_string(&deep);
    assert_eq!(serialized.len(), 4096 * 2 + 4);
    assert!(serialized.starts_with(&"[".repeat(4096)));
    assert!(serialized.ends_with(&"]".repeat(4096)));
}

#[test]
fn typeck_json_errors_keep_legacy_context_and_category() {
    assert_eq!(
        AnyLedger::from_json("").unwrap_err().to_string(),
        "parse any ledger: serialization error: Empty JSON"
    );
    assert_eq!(
        AnyDensityConfig::from_json("").unwrap_err().to_string(),
        "parse density config: serialization error: Empty JSON"
    );
}

#[derive(Default)]
struct TextBuilder;

impl JsonBuilder for TextBuilder {
    type Output = String;
    type ArrayAcc = Vec<String>;
    type ObjectAcc = BTreeMap<String, String>;

    fn null() -> Self::Output {
        "null".to_string()
    }

    fn bool(value: bool) -> Self::Output {
        value.to_string()
    }

    fn number(raw: &str, _has_decimal_or_exp: bool) -> Result<Self::Output, JsonError> {
        Ok(raw.to_string())
    }

    fn string(value: String) -> Self::Output {
        format!("\"{value}\"")
    }

    fn begin_array() -> Self::ArrayAcc {
        Vec::new()
    }

    fn push_array(array: &mut Self::ArrayAcc, value: Self::Output) {
        array.push(value);
    }

    fn finish_array(array: Self::ArrayAcc) -> Self::Output {
        format!("[{}]", array.join(","))
    }

    fn begin_object() -> Self::ObjectAcc {
        BTreeMap::new()
    }

    fn insert_object(object: &mut Self::ObjectAcc, key: String, value: Self::Output) {
        object.insert(key, value);
    }

    fn finish_object(object: Self::ObjectAcc) -> Self::Output {
        let fields = object
            .into_iter()
            .map(|(key, value)| format!("\"{key}\":{value}"))
            .collect::<Vec<_>>()
            .join(",");
        format!("{{{fields}}}")
    }
}

#[test]
fn generic_builder_uses_the_shared_explicit_stack_engine() {
    assert_eq!(
        parse_json_with::<TextBuilder>(r#"{"b":[2],"a":1}"#).unwrap(),
        r#"{"a":1,"b":[2]}"#
    );
}
