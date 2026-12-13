use super::*;

#[test]
fn json_value_parse_primitives() {
    assert_eq!(
        JsonParser::new("null").parse_value().unwrap(),
        JsonValue::Null
    );
    assert_eq!(
        JsonParser::new("true").parse_value().unwrap(),
        JsonValue::Bool(true)
    );
    assert_eq!(
        JsonParser::new("false").parse_value().unwrap(),
        JsonValue::Bool(false)
    );
    assert_eq!(
        JsonParser::new("42").parse_value().unwrap(),
        JsonValue::Number(42.0)
    );
    assert_eq!(
        JsonParser::new("1.5").parse_value().unwrap(),
        JsonValue::Number(1.5)
    );
    assert_eq!(
        JsonParser::new("-1").parse_value().unwrap(),
        JsonValue::Number(-1.0)
    );
    assert_eq!(
        JsonParser::new("\"hi\"").parse_value().unwrap(),
        JsonValue::String_("hi".to_string())
    );
}

#[test]
fn json_value_parse_array_object_nested_and_roundtrip() {
    let array = JsonParser::new("[1, 2, 3]").parse_value().unwrap();
    assert_eq!(
        array,
        JsonValue::Array(vec![
            JsonValue::Number(1.0),
            JsonValue::Number(2.0),
            JsonValue::Number(3.0)
        ])
    );
    let object = JsonParser::new(r#"{"a": 1, "b": "x"}"#)
        .parse_value()
        .unwrap();
    if let JsonValue::Object(map) = object {
        assert_eq!(map.get("a"), Some(&JsonValue::Number(1.0)));
        assert_eq!(map.get("b"), Some(&JsonValue::String_("x".to_string())));
    } else {
        panic!("expected object");
    }
    let source = r#"{"jsonrpc":"2.0","id":1,"params":{"x":[1,2]}}"#;
    let nested = JsonParser::new(source).parse_value().unwrap();
    assert_eq!(
        nested.get("jsonrpc").and_then(|value| value.as_str()),
        Some("2.0")
    );
    assert_eq!(nested.get("id").and_then(|value| value.as_i64()), Some(1));
    let serialized = nested.to_string();
    assert_eq!(JsonParser::new(&serialized).parse_value().unwrap(), nested);
}
