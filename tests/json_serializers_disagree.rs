//! D292 收口契约：`JsonValue::{Int(i64), Float(f64)}` 与统一浮点线格式。
//!
//! 历史缺陷：`common::json` 的数字只有 `Number(f64)`，整值 Float 被写成无小数点形式
//! （`6.0 -> "6"`），而 `flow::json::value_to_json` 遵循 D84 输出 `"6.0"`，导致同一
//! 个 Mora `Float(6.0)` 在 HTTP/MCP 与 LSP 两条路径给出不同类型降级（读回变 Int）。
//!
//! 修复后：Float 有限值序列化始终带小数点或指数；Int 独立保存为 i64 并精确往返。
//! 本文件从 Known-defect 现状钉转为 Contract/Regression 断言。

use mora::common::json::{JsonValue, parse, to_string};
use mora::runtime::value::Value;
use mora::runtime::value::json::value_to_json;

/// 对照：`flow` 侧遵守 D84（整值 Float 仍带小数点）。
#[test]
fn d292_flow_serializer_keeps_the_decimal_point() {
    for f in [6.0f64, 42.0, -3.0, 0.0] {
        let j = value_to_json(&Value::Float(f));
        assert!(
            j.contains('.'),
            "flow 侧应给 Float({f}) 保留小数点（D84），实得 {j}"
        );
    }
}

/// `common::json` 侧（原 `lsp::json`）对 Float 保留小数点，Int 输出十进制整数。
#[test]
fn d292_lsp_serializer_keeps_the_decimal_point() {
    for f in [6.0f64, 42.0, -3.0, 0.0] {
        let serialized = to_string(&JsonValue::Float(f));
        assert!(
            serialized.contains('.'),
            "common::json 应给 Float({f}) 保留小数点，实得 {serialized}"
        );
        assert_eq!(
            parse(&serialized).unwrap(),
            JsonValue::Float(f),
            "Float 序列化后往返仍必须是 Float，不得降级为 Int"
        );
    }
    assert_eq!(to_string(&JsonValue::Int(6)), "6");
}

/// 两个序列化器对同一个 Mora `Float(6.0)` 给出一致线格式。
#[test]
fn d292_the_two_serializers_agree_on_integral_float() {
    let v = Value::Float(6.0);
    let flow_side = value_to_json(&v);
    let lsp_side = to_string(&JsonValue::Float(6.0));
    assert_eq!(flow_side, "6.0", "flow 侧应给 6.0（D84）");
    assert_eq!(lsp_side, "6.0", "common::json 侧应与 flow 侧一致");
    assert_eq!(flow_side, lsp_side);
}

/// Int/Float 类型不互换：大整数精确往返，非有限 Float 仍输出 null。
#[test]
fn d292_int_and_float_round_trip_without_type_downgrade() {
    let big = parse("9007199254740993").unwrap();
    assert_eq!(big, JsonValue::Int(9_007_199_254_740_993));
    assert_eq!(to_string(&big), "9007199254740993");
    assert_eq!(parse(&to_string(&big)).unwrap(), big);
    assert_eq!(to_string(&JsonValue::Float(f64::NAN)), "null");
    assert_eq!(to_string(&JsonValue::Float(f64::INFINITY)), "null");
}
