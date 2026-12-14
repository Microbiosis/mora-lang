//! `builtin_methods` 的单元测试：覆盖 `string`/`list`/`dict`/`Tensor` 四类接收者、
//! 未知方法返回 `None`、方法名表的完整性与纯函数行为。

use super::{builtin_method_names, builtin_method_type};
use crate::common::types::{DeviceType, DimExpr, ShapeType, Type, TypeVarId};
use crate::common::{DType, Device};
use crate::typeck::solver::HMInference;

fn list(elem: Type) -> Type {
    Type::List(Box::new(elem))
}

fn dict(key: Type, value: Type) -> Type {
    Type::Dict(Box::new(key), Box::new(value))
}

fn tensor(dtype: Type, shape: ShapeType, device: DeviceType) -> Type {
    Type::Tensor {
        dtype: Box::new(dtype),
        shape,
        device,
    }
}

fn ranked_shape() -> ShapeType {
    ShapeType::Ranked(vec![DimExpr::Known(2), DimExpr::Known(3)])
}

fn cpu_ranked_tensor(dtype: Type) -> Type {
    tensor(dtype, ranked_shape(), DeviceType::Concrete(Device::Cpu))
}

fn method(receiver: &Type, name: &str) -> Option<Type> {
    builtin_method_type(receiver, name, &mut HMInference::new())
}

#[test]
fn string_methods_resolve() {
    assert_eq!(method(&Type::String, "len"), Some(Type::Int));
    assert_eq!(method(&Type::String, "byte_len"), Some(Type::Int));
    assert_eq!(method(&Type::String, "byte_at"), Some(Type::Int));
    assert_eq!(method(&Type::String, "byte_slice"), Some(Type::String));
    assert_eq!(method(&Type::String, "find_byte"), Some(Type::Int));
    assert_eq!(method(&Type::String, "to_bytes"), Some(Type::Bytes));
    assert_eq!(method(&Type::String, "split"), Some(list(Type::String)));
    assert_eq!(method(&Type::String, "upper"), Some(Type::String));
    assert_eq!(method(&Type::String, "lower"), Some(Type::String));
    assert_eq!(method(&Type::String, "trim"), Some(Type::String));
    assert_eq!(method(&Type::String, "replace"), Some(Type::String));
    assert_eq!(method(&Type::String, "starts_with"), Some(Type::Bool));
    assert_eq!(method(&Type::String, "ends_with"), Some(Type::Bool));
    assert_eq!(method(&Type::String, "contains"), Some(Type::Bool));
}

#[test]
fn bytes_methods_resolve_and_match_runtime_table() {
    for name in [
        "len",
        "at",
        "find",
        "read_u16_le",
        "read_i16_le",
        "read_u32_le",
        "read_i32_le",
        "read_i64_le",
    ] {
        assert_eq!(method(&Type::Bytes, name), Some(Type::Int), "bytes.{name}");
    }
    for name in ["read_f32_le", "read_f64_le"] {
        assert_eq!(
            method(&Type::Bytes, name),
            Some(Type::Float),
            "bytes.{name}"
        );
    }
    for name in ["is_empty", "starts_with", "ends_with", "contains"] {
        assert_eq!(method(&Type::Bytes, name), Some(Type::Bool), "bytes.{name}");
    }
    assert_eq!(
        method(&Type::Bytes, "get"),
        Some(Type::Union(vec![Type::Int, Type::Nil]))
    );
    for name in [
        "slice",
        "push",
        "set",
        "concat",
        "push_u16_le",
        "push_i16_le",
        "push_u32_le",
        "push_i32_le",
        "push_i64_le",
        "push_f32_le",
        "push_f64_le",
    ] {
        assert_eq!(
            method(&Type::Bytes, name),
            Some(Type::Bytes),
            "bytes.{name}"
        );
    }
    assert_eq!(method(&Type::Bytes, "split"), Some(list(Type::Bytes)));
    for name in ["to_utf8", "to_utf8_lossy", "to_hex"] {
        assert_eq!(
            method(&Type::Bytes, name),
            Some(Type::String),
            "bytes.{name}"
        );
    }
    assert_eq!(
        method(&Type::Bytes, "try_to_utf8"),
        Some(Type::Result_(
            Box::new(Type::String),
            Box::new(Type::String)
        ))
    );
    assert_eq!(method(&Type::Bytes, "to_list"), Some(list(Type::Int)));
    assert_eq!(
        builtin_method_names(&Type::Bytes),
        crate::runtime::builtins::bytes::BYTES_METHOD_NAMES
    );
}

#[test]
fn string_unknown_methods_are_none() {
    // HM 尚未登记返回类型的字符串方法一律走「方法解析缺口」。
    for name in [
        "to_string",
        "join",
        "concat",
        "slice",
        "sort",
        "insert",
        "remove",
        "clear",
        "iter",
        "map",
        "filter",
        "reduce",
        "Len",
        "no_such_method",
    ] {
        assert_eq!(
            method(&Type::String, name),
            None,
            "string.{name} 不应被登记"
        );
    }
}

#[test]
fn list_methods_preserve_element_type() {
    let ints = list(Type::Int);
    let strings = list(Type::String);
    assert_eq!(method(&ints, "len"), Some(Type::Int));
    assert_eq!(method(&ints, "pop"), Some(Type::Int));
    assert_eq!(method(&strings, "pop"), Some(Type::String));
    assert_eq!(method(&ints, "get"), Some(Type::Int));
    assert_eq!(method(&ints, "push"), Some(list(Type::Int)));
    assert_eq!(method(&ints, "set"), Some(list(Type::Int)));
    assert_eq!(method(&ints, "map"), Some(list(Type::Int)));
    assert_eq!(method(&ints, "filter"), Some(list(Type::Int)));
    assert_eq!(method(&ints, "take"), Some(list(Type::Int)));
    assert_eq!(method(&ints, "drop"), Some(list(Type::Int)));
    assert_eq!(method(&ints, "reduce"), Some(Type::Int));
    assert_eq!(method(&ints, "reshape"), Some(list(Type::Int)));
}

#[test]
fn list_methods_build_nested_types() {
    let ints = list(Type::Int);
    assert_eq!(method(&ints, "window"), Some(list(list(Type::Int))));
    assert_eq!(method(&ints, "batch"), Some(list(list(Type::Int))));
    assert_eq!(method(&ints, "transpose"), Some(list(list(Type::Int))));
    assert_eq!(method(&ints, "flatten"), Some(list(Type::Int)));
    assert_eq!(method(&ints, "shape"), Some(list(Type::Int)));
    let nested = list(list(Type::String));
    assert_eq!(method(&nested, "get"), Some(list(Type::String)));
}

#[test]
fn list_unknown_methods_are_none() {
    let ints = list(Type::Int);
    for name in [
        "join",
        "reverse",
        "concat",
        "insert",
        "remove",
        "clear",
        "iter",
        "to_string",
        "argmax",
        "Len",
        "no_such_method",
    ] {
        assert_eq!(method(&ints, name), None, "list.{name} 不应被登记");
    }
}

#[test]
fn list_statistical_and_sort_methods_match_runtime() {
    // 事实来源：runtime/builtins/method.rs 的 call_method_list_inner ——
    // "sum"|"mean"|"median"|"stddev"|"var"|"min"|"max" 复用 stats.*（结果 Float），
    // "sort" 返回同元素类型的列表。
    let ints = list(Type::Int);
    for name in ["sum", "mean", "median", "stddev", "var", "min", "max"] {
        assert_eq!(method(&ints, name), Some(Type::Float), "list.{name}");
    }
    assert_eq!(method(&ints, "sort"), Some(list(Type::Int)));
    let strings = list(Type::String);
    assert_eq!(method(&strings, "sort"), Some(list(Type::String)));
}

#[test]
fn dict_methods_use_key_and_value_types() {
    let d = dict(Type::String, Type::Int);
    assert_eq!(method(&d, "len"), Some(Type::Int));
    assert_eq!(
        method(&d, "get"),
        Some(Type::Union(vec![Type::Int, Type::Nil]))
    );
    assert_eq!(
        method(&d, "set"),
        Some(dict(
            Type::String,
            Type::Union(vec![Type::Int, Type::TypeVar(TypeVarId::Meta(0))])
        ))
    );
    assert_eq!(method(&d, "remove"), Some(dict(Type::String, Type::Int)));
    assert_eq!(method(&d, "keys"), Some(list(Type::String)));
    assert_eq!(method(&d, "values"), Some(list(Type::Int)));
    let nested = dict(Type::String, list(Type::Float));
    assert_eq!(method(&nested, "values"), Some(list(list(Type::Float))));
}

#[test]
fn dict_unknown_methods_are_none() {
    let d = dict(Type::String, Type::Int);
    for name in [
        "push",
        "pop",
        "map",
        "join",
        "iter",
        "to_string",
        "set_",
        "Len",
        "no_such_method",
    ] {
        assert_eq!(method(&d, name), None, "dict.{name} 不应被登记");
    }
}

#[test]
fn tensor_metadata_methods() {
    let x = cpu_ranked_tensor(Type::Float);
    assert_eq!(method(&x, "shape"), Some(list(Type::Int)));
    for name in [
        "ndim",
        "rank",
        "numel",
        "nbytes",
        "byte_len",
        "storage_id",
        "len",
    ] {
        assert_eq!(method(&x, name), Some(Type::Int), "Tensor.{name}");
    }
    assert_eq!(method(&x, "dtype"), Some(Type::String));
    assert_eq!(method(&x, "device"), Some(Type::String));
    for name in ["is_contiguous", "requires_grad", "is_vram_resident"] {
        assert_eq!(method(&x, name), Some(Type::Bool), "Tensor.{name}");
    }
}

#[test]
fn tensor_elementwise_methods_keep_receiver_type() {
    let x = cpu_ranked_tensor(Type::Scalar(DType::F16));
    for name in [
        "contiguous",
        "abs",
        "sqrt",
        "exp",
        "ln",
        "log",
        "sin",
        "cos",
        "relu",
        "gelu",
        "silu",
        "tanh",
        "sigmoid",
        "softmax",
        "log_softmax",
    ] {
        assert_eq!(
            method(&x, name),
            Some(x.clone()),
            "Tensor.{name} 应保持接收者 dtype/shape/device"
        );
    }
}

#[test]
fn tensor_norm_and_inplace_methods_keep_receiver_type() {
    let x = cpu_ranked_tensor(Type::Float);
    for name in [
        "rms_norm",
        "layer_norm",
        "with_grad",
        "fill_",
        "add_",
        "mul_",
    ] {
        assert_eq!(method(&x, name), Some(x.clone()), "Tensor.{name}");
    }
}

#[test]
fn tensor_reductions_follow_dtype() {
    let f32_tensor = cpu_ranked_tensor(Type::Scalar(DType::F32));
    for name in ["sum", "max", "min", "item"] {
        assert_eq!(
            method(&f32_tensor, name),
            Some(Type::Scalar(DType::F32)),
            "Tensor.{name} 应返回元素 dtype"
        );
    }
    assert_eq!(method(&f32_tensor, "mean"), Some(Type::Scalar(DType::F32)));
    let int_tensor = cpu_ranked_tensor(Type::Int);
    assert_eq!(method(&int_tensor, "sum"), Some(Type::Int));
    assert_eq!(method(&int_tensor, "mean"), Some(Type::Float));
    let float_tensor = cpu_ranked_tensor(Type::Float);
    assert_eq!(method(&float_tensor, "mean"), Some(Type::Float));
}

#[test]
fn tensor_conversion_methods() {
    let x = cpu_ranked_tensor(Type::Float);
    assert_eq!(method(&x, "to_list"), Some(list(list(Type::Float))));
    assert_eq!(method(&x, "to_bytes"), Some(Type::Bytes));
    assert_eq!(method(&x, "to_utf8"), Some(Type::String));
}

#[test]
fn tensor_argument_dependent_methods_use_conservative_fallback() {
    let x = cpu_ranked_tensor(Type::Float);
    let cpu = DeviceType::Concrete(Device::Cpu);
    // 形状由实参决定：dtype/device 保留，形状退化为 Unranked。
    let unranked = tensor(Type::Float, ShapeType::Unranked(None), cpu.clone());
    assert_eq!(method(&x, "reshape"), Some(unranked.clone()));
    assert_eq!(method(&x, "transpose"), Some(unranked));
    // dtype 由实参决定：形状/device 保留，dtype 铸造新鲜推断元变量。
    assert_eq!(
        method(&x, "to_dtype"),
        Some(tensor(
            Type::TypeVar(TypeVarId::Meta(0)),
            ranked_shape(),
            cpu.clone()
        ))
    );
    // device 由实参决定：dtype/形状保留，device 铸造新鲜推断变量。
    assert_eq!(
        method(&x, "to_device"),
        Some(tensor(
            Type::Float,
            ranked_shape(),
            DeviceType::Var(TypeVarId::Meta(0))
        ))
    );
    // to 同时可能改写 dtype 与 device：两者各自铸造新鲜推断变量。
    assert_eq!(
        method(&x, "to"),
        Some(tensor(
            Type::TypeVar(TypeVarId::Meta(0)),
            ranked_shape(),
            DeviceType::Var(TypeVarId::Meta(1))
        ))
    );
}

#[test]
fn tensor_unknown_methods_are_none() {
    let x = cpu_ranked_tensor(Type::Float);
    for name in [
        "matmul",
        "argmax",
        "to_f32",
        "apply",
        "squeeze",
        "unsqueeze",
        "Len",
        "no_such_method",
    ] {
        assert_eq!(method(&x, name), None, "Tensor.{name} 不应被登记");
    }
}

#[test]
fn same_method_name_depends_on_receiver_variant() {
    // len：四类接收者都返回 int，但登记来源各不相同。
    let ints = list(Type::Int);
    let d = dict(Type::String, Type::Int);
    let x = cpu_ranked_tensor(Type::Float);
    assert_eq!(method(&Type::String, "len"), Some(Type::Int));
    assert_eq!(method(&ints, "len"), Some(Type::Int));
    assert_eq!(method(&d, "len"), Some(Type::Int));
    assert_eq!(method(&x, "len"), Some(Type::Int));
    // reshape：list 保持元素类型；Tensor 变为形状未知的 Tensor。
    assert_eq!(method(&ints, "reshape"), Some(list(Type::Int)));
    assert_eq!(
        method(&x, "reshape"),
        Some(tensor(
            Type::Float,
            ShapeType::Unranked(None),
            DeviceType::Concrete(Device::Cpu)
        ))
    );
    // get：list 返回元素；dict 返回 值 | nil。
    assert_eq!(method(&ints, "get"), Some(Type::Int));
    assert_eq!(
        method(&d, "get"),
        Some(Type::Union(vec![Type::Int, Type::Nil]))
    );
    // shape：list 固定为 list<int>；Tensor 固定为 list<int>；两者规则各自独立。
    assert_eq!(method(&list(Type::String), "shape"), Some(list(Type::Int)));
    assert_eq!(method(&x, "shape"), Some(list(Type::Int)));
    // dtype 只在 Tensor 上有规则，字符串接收者必须返回 None。
    assert_eq!(method(&x, "dtype"), Some(Type::String));
    assert_eq!(method(&Type::String, "dtype"), None);
}

#[test]
fn unknown_receiver_variants_are_none() {
    // 数值标量（Int/Float/Scalar）已登记标量分支的三条方法，见下方 scalar_* 测试；
    // 其余接收者没有任何已登记规则。
    let receivers = [
        Type::Char,
        Type::Bool,
        Type::Nil,
        Type::Any,
        Type::Unknown,
        Type::Concrete {
            name: "Point".to_string(),
            generics: Vec::new(),
            traits: Vec::new(),
        },
        Type::TypeVar(TypeVarId::Meta(7)),
    ];
    for receiver in receivers {
        assert!(
            builtin_method_names(&receiver).is_empty(),
            "{} 不应有内置方法名",
            receiver.name()
        );
        assert_eq!(method(&receiver, "len"), None);
        assert_eq!(method(&receiver, "dtype"), None);
        assert_eq!(method(&receiver, "no_such_method"), None);
    }
}

#[test]
fn method_names_are_non_empty_and_resolvable() {
    let receivers = [
        Type::String,
        Type::Bytes,
        list(Type::Int),
        dict(Type::String, Type::Int),
        cpu_ranked_tensor(Type::Float),
    ];
    for receiver in receivers {
        let names = builtin_method_names(&receiver);
        assert!(!names.is_empty(), "{} 的方法名表不应为空", receiver.name());
        for (index, name) in names.iter().enumerate() {
            assert!(
                method(&receiver, name).is_some(),
                "{} 登记的名字 {name} 无法解析",
                receiver.name()
            );
            assert!(
                !names[..index].contains(name),
                "{} 的方法名表有重复项 {name}",
                receiver.name()
            );
        }
    }
    // 未登记的名字不得出现在名字表里。
    assert!(!builtin_method_names(&Type::String).contains(&"to_string"));
    let tensor_names = builtin_method_names(&cpu_ranked_tensor(Type::Float));
    assert!(!tensor_names.contains(&"argmax"));
    assert!(!tensor_names.contains(&"matmul"));
}

#[test]
fn method_type_is_pure_and_stable() {
    let x = cpu_ranked_tensor(Type::Float);
    let first = method(&x, "mean");
    let second = method(&x, "mean");
    assert_eq!(first, second);
    // 接收者按引用传入，调用后内容保持不变。
    assert_eq!(x, cpu_ranked_tensor(Type::Float));
    assert_eq!(
        builtin_method_names(&Type::String),
        builtin_method_names(&Type::String)
    );
}

#[test]
fn registered_types_match_hm_dispatch_table() {
    // 除依赖实参的 5 个 Tensor 方法外，本表必须与 HM 实际查询的规范化方法签名表
    // （`dispatch::method_return_type`）逐条一致；任何不一致都说明两处规则不再同步。
    let arg_dependent = [
        "reshape",
        "transpose",
        "index_select",
        "to",
        "to_dtype",
        "to_device",
    ];
    let receivers = [
        Type::String,
        Type::Bytes,
        list(Type::Int),
        dict(Type::String, Type::Int),
        cpu_ranked_tensor(Type::Float),
    ];
    for receiver in &receivers {
        for name in builtin_method_names(receiver) {
            let ours = builtin_method_type(receiver, name, &mut HMInference::new())
                .expect("名字表里的方法必须可解析");
            if arg_dependent.contains(&name) && matches!(receiver, Type::Tensor { .. }) {
                continue;
            }
            let mut dispatch_hm = HMInference::new();
            let hm = dispatch_hm
                .instantiate_if_forall(&crate::typeck::methods::method_return_type(receiver, name));
            assert_eq!(
                ours,
                hm,
                "{} 上的 {name} 与 HM dispatch 表不一致",
                receiver.name()
            );
        }
    }
}

// ── 数值标量接收者：事实来源是 HM 的标量分支（typeck/hm/infer.rs:1743-1769） ──

fn scalar(dtype: DType) -> Type {
    Type::Scalar(dtype)
}

#[test]
fn scalar_dtype_returns_string() {
    // HM：Int/Float/Scalar 的 dtype 返回 string；运行期返回 dtype 短名
    // （runtime/builtins/numeric.rs:30-38）。
    for receiver in [
        Type::Int,
        Type::Float,
        scalar(DType::F16),
        scalar(DType::BF16),
        scalar(DType::U8),
    ] {
        assert_eq!(
            method(&receiver, "dtype"),
            Some(Type::String),
            "{} 的 dtype 应返回 string",
            receiver.name()
        );
    }
}

#[test]
fn scalar_to_dtype_and_to_are_argument_dependent() {
    // HM 只在实参是静态 dtype 时给出目标 dtype，否则给新的类型变量；本表只有
    // 「接收者 + 方法名」两个输入，按同目录 Tensor.to_dtype/Tensor.to 的既有口径回落 any。
    for receiver in [Type::Int, Type::Float, scalar(DType::I32)] {
        assert_eq!(method(&receiver, "to_dtype"), Some(Type::Any));
        assert_eq!(method(&receiver, "to"), Some(Type::Any));
    }
}

#[test]
fn scalar_method_names_are_registered_and_unique() {
    for receiver in [Type::Int, Type::Float, scalar(DType::F32)] {
        let names = builtin_method_names(&receiver);
        for required in [
            "dtype",
            "to_dtype",
            "to",
            "to_float",
            "to_int",
            "abs",
            "sqrt",
            "sin",
            "exp",
            "is_nan",
            "is_finite",
            "pow",
        ] {
            assert!(
                names.contains(&required),
                "{} 的方法名表缺少 {required}",
                receiver.name()
            );
        }
        for (index, name) in names.iter().enumerate() {
            assert!(
                method(&receiver, name).is_some(),
                "{} 登记的名字 {name} 无法解析",
                receiver.name()
            );
            assert!(
                !names[..index].contains(name),
                "{} 的方法名表有重复项 {name}",
                receiver.name()
            );
        }
    }
}

#[test]
fn scalar_receiver_does_not_absorb_tensor_only_methods() {
    // 数值标量只吸收 math.* 里真实存在的方法（abs/sqrt/sin...，事实来源
    // runtime/builtins/math.rs）。Tensor 专属的 ln/gelu/softmax/sum/shape/to_bytes
    // 与 kernel 类方法仍不得登记 —— 换名不换语义的 Tensor 方法会把上游类型缺陷
    // 掩盖成表结论。
    for receiver in [Type::Int, Type::Float, scalar(DType::F16)] {
        for name in [
            "ln", "gelu", "softmax", "sum", "shape", "to_bytes", "matmul",
        ] {
            assert_eq!(
                method(&receiver, name),
                None,
                "{} 不应登记 Tensor 专属方法 {name}",
                receiver.name()
            );
        }
    }
}

#[test]
fn scalar_numeric_methods_follow_math_result_families() {
    // unary_preserve 族：保持接收者数值类型（Int 保持 Int、Float 保持 Float、
    // 低位宽 Scalar 保持自身 dtype）。
    for name in ["abs", "sign", "floor", "ceil", "round", "trunc"] {
        assert_eq!(method(&Type::Int, name), Some(Type::Int), "int.{name}");
        assert_eq!(
            method(&Type::Float, name),
            Some(Type::Float),
            "float.{name}"
        );
        assert_eq!(
            method(&scalar(DType::F16), name),
            Some(scalar(DType::F16)),
            "f16.{name}"
        );
    }
    // unary_float 族：Int 升级 Float；Float 保持 Float；浮点 Scalar 保持 dtype。
    for name in [
        "fract", "sqrt", "cbrt", "sin", "cos", "tan", "exp", "log", "log2",
    ] {
        assert_eq!(method(&Type::Int, name), Some(Type::Float), "int.{name}");
        assert_eq!(
            method(&Type::Float, name),
            Some(Type::Float),
            "float.{name}"
        );
        assert_eq!(
            method(&scalar(DType::F16), name),
            Some(scalar(DType::F16)),
            "f16.{name}"
        );
    }
    // 谓词与转换。
    for name in ["is_nan", "is_inf", "is_finite"] {
        assert_eq!(method(&Type::Float, name), Some(Type::Bool), "float.{name}");
        assert_eq!(method(&Type::Int, name), Some(Type::Bool), "int.{name}");
    }
    assert_eq!(method(&Type::Int, "to_float"), Some(Type::Float));
    assert_eq!(method(&Type::Float, "to_int"), Some(Type::Int));
    assert_eq!(method(&scalar(DType::F32), "to_float"), Some(Type::Float));
    // pow/hypot/atan2：Int/Float 结果 Float；浮点 Scalar 的结果 dtype 取决于第二实参，
    // 表只有接收者信息，回落 any。
    for name in ["pow", "hypot", "atan2"] {
        assert_eq!(method(&Type::Int, name), Some(Type::Float), "int.{name}");
        assert_eq!(
            method(&Type::Float, name),
            Some(Type::Float),
            "float.{name}"
        );
        assert_eq!(
            method(&scalar(DType::F32), name),
            Some(Type::Any),
            "f32.{name}"
        );
    }
}

#[test]
fn scalar_receiver_does_not_absorb_container_methods() {
    for name in [
        "map", "push", "pop", "take", "get", "set", "keys", "values", "split", "trim", "replace",
        "len",
    ] {
        assert_eq!(method(&Type::Int, name), None, "Int 不应登记 {name}");
        assert_eq!(method(&Type::Float, name), None, "Float 不应登记 {name}");
    }
}

#[test]
fn bool_receiver_has_no_builtin_methods() {
    // HM 标量分支只匹配 Int | Float | Scalar(_)（hm/infer.rs:1743），Bool 不经过它；
    // 运行期数值方法分派也只接 Value::Int/Float/Scalar（runtime/builtins/method.rs:694-711）。
    assert!(builtin_method_names(&Type::Bool).is_empty());
    for name in ["dtype", "to_dtype", "to", "len", "abs"] {
        assert_eq!(method(&Type::Bool, name), None, "Bool 不应登记 {name}");
    }
}

#[test]
fn scalar_does_not_take_generic_len_fallback() {
    // dispatch::method_signature 对任意接收者都有 len -> int 的通用兜底
    // （dispatch.rs:862-868），但它不是数值标量专属签名，且运行期 Value::Int 没有 len，
    // 故本表不投影这条兜底。这里同时钉住 dispatch 兜底仍然存在，避免兜底被误删。
    for receiver in [Type::Int, Type::Float, scalar(DType::F16)] {
        assert_eq!(
            crate::typeck::methods::method_return_type(&receiver, "len"),
            Type::Int,
            "dispatch 的通用 len 兜底仍在（本表刻意不投影）"
        );
        assert_eq!(
            method(&receiver, "len"),
            None,
            "{} 不应登记 len",
            receiver.name()
        );
    }
}

// ── 与 dispatch 签名表的一致性：反方向核对 ──

#[test]
fn dispatch_known_methods_are_all_registered_on_builtin_receivers() {
    // 候选表比本表宽：dispatch 对某方法给出具体返回类型时，本表必须登记同一类型，
    // 用于发现漏登记的 dispatch 签名（与 net_methods/tests.rs 同判据）。
    // Tensor 上依赖实参的 5 个方法在表里是精化投影（dispatch 一律 any_tensor），豁免。
    const ARG_DEPENDENT_TENSOR: &[&str] = &[
        "reshape",
        "transpose",
        "index_select",
        "to",
        "to_dtype",
        "to_device",
    ];
    const STRING_CANDIDATES: &[&str] = &[
        "len",
        "byte_len",
        "byte_at",
        "byte_slice",
        "find_byte",
        "to_bytes",
        "upper",
        "lower",
        "trim",
        "replace",
        "starts_with",
        "ends_with",
        "contains",
        "split",
        "to_string",
        "json",
        "join",
    ];
    const BYTES_CANDIDATES: &[&str] = &[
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
        "no_such_method",
    ];
    const LIST_CANDIDATES: &[&str] = &[
        "map",
        "filter",
        "push",
        "pop",
        "take",
        "drop",
        "window",
        "batch",
        "reduce",
        "reshape",
        "transpose",
        "flatten",
        "shape",
        "get",
        "set",
        "len",
        "sort",
        "sum",
        "join",
        "reverse",
    ];
    const DICT_CANDIDATES: &[&str] = &[
        "get", "set", "remove", "keys", "values", "len", "json", "push",
    ];
    const TENSOR_CANDIDATES: &[&str] = &[
        "shape",
        "ndim",
        "rank",
        "numel",
        "nbytes",
        "byte_len",
        "storage_id",
        "len",
        "dtype",
        "device",
        "is_contiguous",
        "requires_grad",
        "is_vram_resident",
        "contiguous",
        "abs",
        "sqrt",
        "exp",
        "ln",
        "log",
        "sin",
        "cos",
        "relu",
        "gelu",
        "silu",
        "tanh",
        "sigmoid",
        "softmax",
        "log_softmax",
        "with_grad",
        "rms_norm",
        "layer_norm",
        "rope",
        "sum",
        "max",
        "min",
        "item",
        "mean",
        "to_list",
        "to_bytes",
        "to_utf8",
        "reshape",
        "transpose",
        "index_select",
        "to",
        "to_dtype",
        "to_device",
        "fill_",
        "add_",
        "mul_",
        "matmul",
    ];
    let probes: &[(Type, &[&str])] = &[
        (Type::String, STRING_CANDIDATES),
        (Type::Bytes, BYTES_CANDIDATES),
        (list(Type::Int), LIST_CANDIDATES),
        (dict(Type::String, Type::Int), DICT_CANDIDATES),
        (cpu_ranked_tensor(Type::Float), TENSOR_CANDIDATES),
    ];
    for (receiver, candidates) in probes {
        for &name in *candidates {
            if matches!(receiver, Type::Tensor { .. }) && ARG_DEPENDENT_TENSOR.contains(&name) {
                continue;
            }
            let dispatched = {
                let mut dispatch_hm = HMInference::new();
                dispatch_hm.instantiate_if_forall(&crate::typeck::methods::method_return_type(
                    receiver, name,
                ))
            };
            if matches!(dispatched, Type::Unknown) {
                continue;
            }
            assert_eq!(
                method(receiver, name),
                Some(dispatched),
                "dispatch 已登记的 {}.{name} 未在本表登记",
                receiver.name()
            );
        }
    }
}

// ── 不属于内置表范围的接收者：如实返回 None，把职责边界写进测试 ──

#[test]
fn union_receiver_is_not_resolved_by_builtin_table() {
    // Union 接收者要逐成员解析（Any/Unknown 跳过、其余成员必须给出一致结果），
    // 这属于 hir_hm 的方法派发 的 Union 语义。
    // 表不能给 nil 发明方法，故这里一律 None。
    let nullable_string = Type::Union(vec![Type::String, Type::Nil]);
    let nullable_any = Type::Union(vec![Type::Any, Type::Nil]);
    let nullable_dict = Type::Union(vec![dict(Type::String, Type::String), Type::Nil]);
    assert!(builtin_method_names(&nullable_string).is_empty());
    assert_eq!(method(&nullable_string, "lower"), None);
    assert_eq!(method(&nullable_string, "trim"), None);
    assert_eq!(method(&nullable_any, "dtype"), None);
    assert_eq!(method(&nullable_any, "shape"), None);
    assert_eq!(method(&nullable_any, "to_bytes"), None);
    assert_eq!(method(&nullable_dict, "get"), None);
}

#[test]
fn concrete_receiver_is_not_resolved_by_builtin_table() {
    // 名义类型的方法来自 impl 表：hir_hm 只从当前程序收集 impl，
    // 跨模块 impl（Tokenizer 在 std/nn/tokenizer.mora、CausalLM 在 std/nn/layers.mora）
    // 属于 import/名义注册表问题，不由内置表解决。内置表对任意 Concrete 一律 None。
    let tokenizer = Type::Concrete {
        name: "Tokenizer".to_string(),
        generics: Vec::new(),
        traits: Vec::new(),
    };
    let causal_lm = Type::Concrete {
        name: "CausalLM".to_string(),
        generics: Vec::new(),
        traits: Vec::new(),
    };
    assert!(builtin_method_names(&tokenizer).is_empty());
    assert_eq!(method(&tokenizer, "encode"), None);
    assert_eq!(method(&tokenizer, "decode"), None);
    assert_eq!(method(&causal_lm, "generate_greedy"), None);
}

#[test]
fn runtime_methods_that_were_unregistered_are_now_registered_from_signatures() {
    // 强类型收口前，这三个方法运行期已实现（list.sort / list.sum 见
    // runtime/builtins/method.rs，string.json 见同文件）但签名表与纯函数表都没有
    // 事实 → 未知方法名与错标注都静默通过。现在先在签名表登记（唯一事实源），
    // 再由本表投影：两处必须给出同一结论。
    let strings = list(Type::String);
    assert_eq!(method(&strings, "sort"), Some(list(Type::String)));
    assert_eq!(
        crate::typeck::methods::method_return_type(&strings, "sort"),
        list(Type::String)
    );
    let ints = list(Type::Int);
    assert_eq!(method(&ints, "sum"), Some(Type::Float));
    assert_eq!(
        crate::typeck::methods::method_return_type(&ints, "sum"),
        Type::Float
    );
    let json_object = Type::Dict(Box::new(Type::String), Box::new(Type::Any));
    assert_eq!(method(&Type::String, "json"), Some(json_object.clone()));
    assert_eq!(
        crate::typeck::methods::method_return_type(&Type::String, "json"),
        json_object
    );
    assert_eq!(
        method(&dict(Type::String, Type::Int), "json"),
        Some(json_object)
    );
}

#[test]
fn list_string_matches_dispatch_signatures() {
    // 普查里 List(String) 的缺口只有 sort；dispatch 已登记的 list 方法换成 string 元素后
    // 必须逐条一致（规则来源是 dispatch 的 List(elem) 分支，不随元素类型变化）。
    let strings = list(Type::String);
    for name in [
        "map",
        "filter",
        "push",
        "pop",
        "take",
        "drop",
        "window",
        "batch",
        "reduce",
        "reshape",
        "transpose",
        "flatten",
        "shape",
        "get",
        "set",
        "len",
    ] {
        assert_eq!(
            method(&strings, name),
            Some(crate::typeck::methods::method_return_type(&strings, name)),
            "list<string>.{name} 与 dispatch 不一致"
        );
    }
}

#[test]
fn string_receiver_matches_dispatch_signatures() {
    for name in [
        "len",
        "byte_len",
        "byte_at",
        "byte_slice",
        "find_byte",
        "to_bytes",
        "upper",
        "lower",
        "trim",
        "replace",
        "starts_with",
        "ends_with",
        "contains",
        "split",
    ] {
        assert_eq!(
            method(&Type::String, name),
            Some(crate::typeck::methods::method_return_type(
                &Type::String,
                name
            )),
            "string.{name} 与 dispatch 不一致"
        );
    }
}

#[test]
fn scalar_table_is_pure_and_stable() {
    let receiver = Type::Float;
    assert_eq!(method(&receiver, "dtype"), method(&receiver, "dtype"));
    assert_eq!(method(&receiver, "to_dtype"), Some(Type::Any));
    assert_eq!(
        builtin_method_names(&receiver),
        builtin_method_names(&receiver)
    );
    assert_eq!(method(&receiver, "no_such_method"), None);
}

#[test]
fn dyn_tensor_exposes_only_safe_metadata_and_lifecycle_methods() {
    assert_eq!(method(&Type::DynTensor, "dtype"), Some(Type::String));
    assert_eq!(method(&Type::DynTensor, "device"), Some(Type::String));
    assert_eq!(method(&Type::DynTensor, "shape"), Some(list(Type::Int)));
    assert_eq!(method(&Type::DynTensor, "ndim"), Some(Type::Int));
    assert_eq!(method(&Type::DynTensor, "numel"), Some(Type::Int));
    assert_eq!(method(&Type::DynTensor, "with_grad"), Some(Type::DynTensor));
    assert_eq!(method(&Type::DynTensor, "to_dtype"), Some(Type::DynTensor));
    assert_eq!(method(&Type::DynTensor, "to_device"), Some(Type::DynTensor));
    assert_eq!(method(&Type::DynTensor, "into_dyn"), Some(Type::DynTensor));
    assert_eq!(
        method(&cpu_ranked_tensor(Type::Float), "into_dyn"),
        Some(Type::DynTensor)
    );
    // 形状/数学算子必须在 unpack 后对静态 Tensor 调用，DynTensor 上不可直接调用。
    for disallowed in [
        "reshape",
        "transpose",
        "softmax",
        "relu",
        "rope",
        "index_select",
    ] {
        assert_eq!(
            method(&Type::DynTensor, disallowed),
            None,
            "DynTensor.{disallowed} 不应直接可用"
        );
        assert!(
            super::is_tensor_only_method(disallowed),
            "{disallowed} 应标记为 tensor-only 方法"
        );
    }
}
