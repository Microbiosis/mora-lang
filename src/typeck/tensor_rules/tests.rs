//! `tensor_rules` 单元测试。
//!
//! 两类用例：
//!
//! - **静态入口**：成功形态断言完整结果类型，不相容或需要求解的形态断言 `None`；
//! - **约束入口**：含推断元变量的操作数断言规则给出 `RuleOutcome::Constrained`
//!   以及约束的内容与顺序（约束由 `hm::infer` 的求解器应用，求解器侧用例在
//!   `hm::infer` 的单元测试里）。

use crate::common::types::{DeviceType, DimExpr, DimOp, ShapeType, Type, TypeVarId};
use crate::common::{BinaryOp, DType, Device};

use super::{
    CallArg, MethodOutcome, RuleConstraint, RuleOutcome, RuleViolation, SliceAxisRule, StaticValue,
    binary_numeric_type, is_known_tensor_assoc, matmul_type, tensor_assoc_violation,
    tensor_binary_rule, tensor_matmul_rule, tensor_slice_rule,
};

/// 静态关联规则入口：每次调用用独立的 `HMInference`（fresh_counter 从 0 开始）。
fn tensor_assoc_type(
    name: &str,
    positional: &[CallArg],
    named: &[(String, CallArg)],
) -> Option<Type> {
    super::tensor_assoc_type(
        name,
        positional,
        named,
        &mut crate::typeck::solver::HMInference::new(),
    )
}

// ---------------------------------------------------------------------------
// 测试辅助：构造静态 Tensor 类型
// ---------------------------------------------------------------------------

/// 具体维度序列 → 静态 `Ranked` shape。
fn dims(values: &[usize]) -> ShapeType {
    ShapeType::Ranked(values.iter().map(|value| DimExpr::Known(*value)).collect())
}

/// 按名字构造 device（测试输入固定，解析失败即用例数据写错）。
fn dev(name: &str) -> DeviceType {
    DeviceType::Concrete(Device::parse(name).expect("测试 device 名合法"))
}

/// 构造一个 dtype 具体、shape/device 显式给出的 Tensor 类型。
fn tensor(dtype: DType, shape: ShapeType, device: DeviceType) -> Type {
    Type::Tensor {
        dtype: Box::new(Type::from_dtype(dtype)),
        shape,
        device,
    }
}

/// f32 张量（默认 cpu）。
fn f32_tensor(shape: ShapeType) -> Type {
    tensor(DType::F32, shape, dev("cpu"))
}

// ---------------------------------------------------------------------------
// matmul_type：Tensor 规则
// ---------------------------------------------------------------------------

#[test]
fn matmul_2d_same_contract_produces_result_shape() {
    let lhs = f32_tensor(dims(&[2, 3]));
    let rhs = f32_tensor(dims(&[3, 4]));
    assert_eq!(matmul_type(&lhs, &rhs), Some(f32_tensor(dims(&[2, 4]))));
}

#[test]
fn matmul_vector_and_matrix_vector_forms() {
    let row = f32_tensor(dims(&[3]));
    let col = f32_tensor(dims(&[3]));
    let matrix = f32_tensor(dims(&[2, 3]));
    let matrix_t = f32_tensor(dims(&[3, 4]));

    // 1D · 1D：点积直接得到标量 dtype（f32 张量的元素类型是 `Scalar(F32)`）。
    assert_eq!(matmul_type(&row, &col), Some(Type::Scalar(DType::F32)));
    // 2D · 1D：矩阵乘向量得到 [m]。
    assert_eq!(matmul_type(&matrix, &col), Some(f32_tensor(dims(&[2]))));
    // 1D · 2D：向量乘矩阵得到 [n]。
    assert_eq!(matmul_type(&row, &matrix_t), Some(f32_tensor(dims(&[4]))));
}

#[test]
fn matmul_batched_broadcast_merges_batch_dims() {
    let lhs = f32_tensor(dims(&[2, 2, 3]));
    let rhs = f32_tensor(dims(&[1, 3, 2]));
    assert_eq!(matmul_type(&lhs, &rhs), Some(f32_tensor(dims(&[2, 2, 2]))));

    // 批量维一侧缺失时按广播补齐。
    let lhs = f32_tensor(dims(&[5, 2, 3]));
    let rhs = f32_tensor(dims(&[3, 4]));
    assert_eq!(matmul_type(&lhs, &rhs), Some(f32_tensor(dims(&[5, 2, 4]))));
}

#[test]
fn matmul_contract_dim_mismatch_returns_none() {
    let lhs = f32_tensor(dims(&[2, 3]));
    let rhs = f32_tensor(dims(&[4, 2]));
    assert_eq!(matmul_type(&lhs, &rhs), None);

    // 批量形态下内维也按最后两维判定。
    let lhs = f32_tensor(dims(&[2, 2, 3]));
    let rhs = f32_tensor(dims(&[2, 5, 2]));
    assert_eq!(matmul_type(&lhs, &rhs), None);
}

#[test]
fn matmul_rank_mismatch_returns_none() {
    // 3D · 1D 不在现有实现的秩组合表里（1D/2D/批量 ≥2D 两侧都要 ≥2D）。
    let lhs = f32_tensor(dims(&[2, 2, 3]));
    let rhs = f32_tensor(dims(&[3]));
    assert_eq!(matmul_type(&lhs, &rhs), None);

    // 空秩也不是合法的缩并操作数。
    let empty = f32_tensor(ShapeType::Ranked(Vec::new()));
    let vector = f32_tensor(dims(&[3]));
    assert_eq!(matmul_type(&empty, &vector), None);
}

#[test]
fn matmul_dtype_mismatch_returns_none() {
    let lhs = f32_tensor(dims(&[2, 3]));
    let rhs = tensor(DType::F16, dims(&[3, 4]), dev("cpu"));
    assert_eq!(matmul_type(&lhs, &rhs), None);
}

#[test]
fn matmul_bool_dtype_returns_none() {
    let lhs = tensor(DType::Bool, dims(&[2, 3]), dev("cpu"));
    let rhs = tensor(DType::Bool, dims(&[3, 4]), dev("cpu"));
    assert_eq!(matmul_type(&lhs, &rhs), None);
}

#[test]
fn matmul_device_mismatch_returns_none() {
    let lhs = f32_tensor(dims(&[2, 3]));
    let rhs = tensor(DType::F32, dims(&[3, 4]), dev("cuda:0"));
    assert_eq!(matmul_type(&lhs, &rhs), None);
}

#[test]
fn matmul_unranked_shape_falls_back_to_unranked_result() {
    let lhs = f32_tensor(ShapeType::Unranked(None));
    let rhs = f32_tensor(dims(&[3, 4]));
    assert_eq!(
        matmul_type(&lhs, &rhs),
        Some(f32_tensor(ShapeType::Unranked(None)))
    );
}

#[test]
fn matmul_symbolic_contract_dims_are_static() {
    let symbolic = |name: &str| DimExpr::Symbolic(name.to_string());
    let lhs = f32_tensor(ShapeType::Ranked(vec![symbolic("M"), symbolic("K")]));
    let rhs = f32_tensor(ShapeType::Ranked(vec![symbolic("K"), symbolic("N")]));
    assert_eq!(
        matmul_type(&lhs, &rhs),
        Some(f32_tensor(ShapeType::Ranked(vec![
            symbolic("M"),
            symbolic("N"),
        ])))
    );

    // 符号名不同则内维不相容。
    let lhs = f32_tensor(ShapeType::Ranked(vec![symbolic("M"), symbolic("K")]));
    let rhs = f32_tensor(ShapeType::Ranked(vec![symbolic("J"), symbolic("N")]));
    assert_eq!(matmul_type(&lhs, &rhs), None);
}

#[test]
fn matmul_meta_dimension_returns_none() {
    // 缩并维是推断维度变量时必须由合一绑定，纯规则不接单。
    let lhs = f32_tensor(ShapeType::Ranked(vec![DimExpr::Known(2), DimExpr::Var(7)]));
    let rhs = f32_tensor(dims(&[3, 4]));
    assert_eq!(matmul_type(&lhs, &rhs), None);

    // 非缩并维上的推断变量不参与合一，现有实现原样带到结果 shape 里。
    let lhs = f32_tensor(ShapeType::Ranked(vec![DimExpr::Var(7), DimExpr::Known(3)]));
    let rhs = f32_tensor(dims(&[3, 4]));
    assert_eq!(
        matmul_type(&lhs, &rhs),
        Some(f32_tensor(ShapeType::Ranked(vec![
            DimExpr::Var(7),
            DimExpr::Known(4),
        ])))
    );

    // dtype 是推断元变量时同样不接单。
    let lhs = Type::Tensor {
        dtype: Box::new(Type::TypeVar(TypeVarId::Meta(1))),
        shape: dims(&[2, 3]),
        device: dev("cpu"),
    };
    let rhs = f32_tensor(dims(&[3, 4]));
    assert_eq!(matmul_type(&lhs, &rhs), None);
}

#[test]
fn matmul_list_legacy_forms() {
    let vector = Type::List(Box::new(Type::Int));
    let matrix = Type::List(Box::new(Type::List(Box::new(Type::Int))));

    // list<list<int>> @ list<list<int>>
    assert_eq!(
        matmul_type(&matrix, &matrix),
        Some(Type::List(Box::new(Type::List(Box::new(Type::Int)))))
    );
    // list<int> @ list<int> → int（点积）
    assert_eq!(matmul_type(&vector, &vector), Some(Type::Int));
    // 混合：list<list<number>> @ list<number> → list<number>
    let float_matrix = Type::List(Box::new(Type::List(Box::new(Type::Float))));
    let float_vector = Type::List(Box::new(Type::Float));
    assert_eq!(
        matmul_type(&float_matrix, &float_vector),
        Some(Type::List(Box::new(Type::Float)))
    );

    // 非数值元素与秩不相容都返回 None。
    let strings = Type::List(Box::new(Type::String));
    assert_eq!(matmul_type(&strings, &strings), None);
    assert_eq!(
        matmul_type(&matrix, &vector),
        Some(Type::List(Box::new(Type::Int)))
    );
    let nested = Type::List(Box::new(Type::List(Box::new(Type::List(Box::new(
        Type::Int,
    ))))));
    assert_eq!(matmul_type(&nested, &matrix), None);
}

#[test]
fn matmul_non_tensor_non_list_operands_return_none() {
    assert_eq!(matmul_type(&Type::Int, &Type::Int), None);
    assert_eq!(matmul_type(&f32_tensor(dims(&[2, 2])), &Type::Int), None);
    assert_eq!(matmul_type(&Type::Any, &f32_tensor(dims(&[2, 2]))), None);
}

// ---------------------------------------------------------------------------
// binary_numeric_type：Tensor 逐元素规则
// ---------------------------------------------------------------------------

#[test]
fn elementwise_same_shape_success() {
    let lhs = f32_tensor(dims(&[2, 3]));
    let rhs = f32_tensor(dims(&[2, 3]));
    assert_eq!(
        binary_numeric_type(BinaryOp::Add, &lhs, &rhs),
        Some(f32_tensor(dims(&[2, 3])))
    );
    assert_eq!(
        binary_numeric_type(BinaryOp::Mul, &lhs, &rhs),
        Some(f32_tensor(dims(&[2, 3])))
    );
}

#[test]
fn elementwise_broadcast_success() {
    let column = f32_tensor(dims(&[2, 1]));
    let row = f32_tensor(dims(&[1, 3]));
    assert_eq!(
        binary_numeric_type(BinaryOp::Add, &column, &row),
        Some(f32_tensor(dims(&[2, 3])))
    );

    // 秩不同时按广播补齐前导维。
    let matrix = f32_tensor(dims(&[2, 3]));
    let vector = f32_tensor(dims(&[3]));
    assert_eq!(
        binary_numeric_type(BinaryOp::Sub, &matrix, &vector),
        Some(f32_tensor(dims(&[2, 3])))
    );
}

#[test]
fn elementwise_non_broadcastable_returns_none() {
    let lhs = f32_tensor(dims(&[2, 3]));
    let rhs = f32_tensor(dims(&[2, 4]));
    assert_eq!(binary_numeric_type(BinaryOp::Add, &lhs, &rhs), None);

    let lhs = f32_tensor(dims(&[2, 3]));
    let rhs = f32_tensor(dims(&[3, 2]));
    assert_eq!(binary_numeric_type(BinaryOp::Add, &lhs, &rhs), None);
}

#[test]
fn elementwise_dtype_and_device_mismatch_returns_none() {
    let lhs = f32_tensor(dims(&[2, 2]));
    let rhs = tensor(DType::F16, dims(&[2, 2]), dev("cpu"));
    assert_eq!(binary_numeric_type(BinaryOp::Add, &lhs, &rhs), None);

    let rhs = tensor(DType::F32, dims(&[2, 2]), dev("metal:0"));
    assert_eq!(binary_numeric_type(BinaryOp::Add, &lhs, &rhs), None);
}

#[test]
fn elementwise_bool_dtype_returns_none() {
    let lhs = tensor(DType::Bool, dims(&[2, 2]), dev("cpu"));
    let rhs = tensor(DType::Bool, dims(&[2, 2]), dev("cpu"));
    assert_eq!(binary_numeric_type(BinaryOp::Add, &lhs, &rhs), None);
}

#[test]
fn tensor_scalar_operations_keep_tensor_shape_and_device() {
    let lhs = tensor(DType::F16, dims(&[2, 3]), dev("cuda:0"));
    // Tensor<f16> * float → 现有实现要求 dtype 与标量精确一致，这里不相容。
    assert_eq!(binary_numeric_type(BinaryOp::Mul, &lhs, &Type::Float), None);
    // Tensor<int> * int → 保持 shape/device。
    let int_tensor = Type::Tensor {
        dtype: Box::new(Type::Int),
        shape: dims(&[2, 3]),
        device: dev("cuda:0"),
    };
    assert_eq!(
        binary_numeric_type(BinaryOp::Mul, &int_tensor, &Type::Int),
        Some(int_tensor.clone())
    );
    // 标量在左侧同样成立。
    assert_eq!(
        binary_numeric_type(BinaryOp::Add, &Type::Int, &int_tensor),
        Some(int_tensor)
    );
}

#[test]
fn tensor_scalar_non_numeric_operand_returns_none() {
    let int_tensor = Type::Tensor {
        dtype: Box::new(Type::Int),
        shape: dims(&[2]),
        device: dev("cpu"),
    };
    assert_eq!(
        binary_numeric_type(BinaryOp::Add, &int_tensor, &Type::String),
        None
    );
    assert_eq!(
        binary_numeric_type(BinaryOp::Add, &int_tensor, &Type::Bool),
        None
    );
}

#[test]
fn elementwise_symbolic_and_dim_arithmetic_broadcast() {
    let symbolic = |name: &str| DimExpr::Symbolic(name.to_string());
    // S1 + S2 与 S2 + S1 等价（omega 交换律），静态判定为可广播。
    let sum_left = DimExpr::BinOp(
        DimOp::Add,
        Box::new(symbolic("S1")),
        Box::new(symbolic("S2")),
    );
    let sum_right = DimExpr::BinOp(
        DimOp::Add,
        Box::new(symbolic("S2")),
        Box::new(symbolic("S1")),
    );
    let lhs = f32_tensor(ShapeType::Ranked(vec![symbolic("B"), sum_left.clone()]));
    let rhs = f32_tensor(ShapeType::Ranked(vec![DimExpr::Known(1), sum_right]));
    assert_eq!(
        binary_numeric_type(BinaryOp::Add, &lhs, &rhs),
        Some(f32_tensor(ShapeType::Ranked(
            vec![symbolic("B"), sum_left,]
        )))
    );
}

#[test]
fn elementwise_meta_dimension_returns_none() {
    let lhs = f32_tensor(ShapeType::Ranked(vec![DimExpr::Var(3)]));
    let rhs = f32_tensor(ShapeType::Ranked(vec![DimExpr::Known(3)]));
    assert_eq!(binary_numeric_type(BinaryOp::Add, &lhs, &rhs), None);
}

// ---------------------------------------------------------------------------
// binary_numeric_type：标量规则
// ---------------------------------------------------------------------------

#[test]
fn plain_scalar_numeric_promotion() {
    assert_eq!(
        binary_numeric_type(BinaryOp::Add, &Type::Int, &Type::Int),
        Some(Type::Int)
    );
    assert_eq!(
        binary_numeric_type(BinaryOp::Div, &Type::Int, &Type::Float),
        Some(Type::Float)
    );
    assert_eq!(
        binary_numeric_type(BinaryOp::Mul, &Type::Float, &Type::Float),
        Some(Type::Float)
    );
    assert_eq!(
        binary_numeric_type(BinaryOp::Sub, &Type::Int, &Type::String),
        None
    );
}

#[test]
fn add_string_concat_only_for_add() {
    assert_eq!(
        binary_numeric_type(BinaryOp::Add, &Type::String, &Type::String),
        Some(Type::String)
    );
    assert_eq!(
        binary_numeric_type(BinaryOp::Sub, &Type::String, &Type::String),
        None
    );
}

#[test]
fn low_bit_scalar_requires_exact_dtype_match() {
    let f16 = Type::Scalar(DType::F16);
    let bf16 = Type::Scalar(DType::BF16);
    assert_eq!(
        binary_numeric_type(BinaryOp::Add, &f16, &f16),
        Some(Type::Scalar(DType::F16))
    );
    assert_eq!(binary_numeric_type(BinaryOp::Add, &f16, &bf16), None);
    // 低位宽标量不与非显式位宽的 int/float 混算。
    assert_eq!(binary_numeric_type(BinaryOp::Add, &f16, &Type::Float), None);
    // Scalar 与 any 保持 dtype。
    assert_eq!(
        binary_numeric_type(BinaryOp::Add, &f16, &Type::Any),
        Some(Type::Scalar(DType::F16))
    );
}

#[test]
fn non_arithmetic_operators_return_none() {
    assert_eq!(
        binary_numeric_type(BinaryOp::Equal, &Type::Int, &Type::Int),
        None
    );
    assert_eq!(
        binary_numeric_type(BinaryOp::MatMul, &Type::Int, &Type::Int),
        None
    );
    assert_eq!(
        binary_numeric_type(BinaryOp::BitAnd, &Type::Int, &Type::Int),
        None
    );
}

/// 构造 dtype 具体、shape/device 显式给出的 Tensor 类型（与 `tensor` 同义，便于测试阅读）。
fn tensor_of(dtype: DType, shape: ShapeType, device: DeviceType) -> Type {
    tensor(dtype, shape, device)
}

// ---------------------------------------------------------------------------
// tensor_assoc_type：`Tensor::*` 关联函数规则
// ---------------------------------------------------------------------------

/// 静态字符串实参（dtype / device 名）。
fn str_arg(value: &str) -> CallArg {
    CallArg::literal(Type::String, StaticValue::String(value.to_string()))
}

/// 静态整数列表实参（形状）。
fn shape_list(dims: &[i64]) -> CallArg {
    CallArg::literal(
        Type::List(Box::new(Type::Int)),
        StaticValue::List(dims.iter().map(|dim| StaticValue::Int(*dim)).collect()),
    )
}

/// 动态实参（变量、调用结果）：只有类型，没有静态字面量。
fn dynamic_arg(ty: Type) -> CallArg {
    CallArg::new(ty)
}

#[test]
fn assoc_from_list_static_data_infers_shape_and_dtype() {
    // 嵌套整数列表 → 形状 [2, 2]，dtype 由叶子类型得到 int。
    let data = CallArg::literal(
        Type::List(Box::new(Type::List(Box::new(Type::Int)))),
        StaticValue::List(vec![
            StaticValue::List(vec![StaticValue::Int(1), StaticValue::Int(2)]),
            StaticValue::List(vec![StaticValue::Int(3), StaticValue::Int(4)]),
        ]),
    );
    assert_eq!(
        tensor_assoc_type("from_list", std::slice::from_ref(&data), &[]),
        Some(tensor(DType::I64, dims(&[2, 2]), dev("cpu")))
    );

    // int/float 混合列表按 HM 规则提升为 float。
    let mixed = CallArg::literal(
        Type::List(Box::new(Type::List(Box::new(Type::Float)))),
        StaticValue::List(vec![StaticValue::List(vec![
            StaticValue::Int(1),
            StaticValue::Float(2.5),
        ])]),
    );
    assert_eq!(
        tensor_assoc_type("from_list", &[mixed], &[]),
        Some(tensor(DType::F64, dims(&[1, 2]), dev("cpu")))
    );

    // 数据不是静态字面量：形状回落 Unranked，dtype 由实参类型推断。
    let dynamic = dynamic_arg(Type::List(Box::new(Type::Float)));
    assert_eq!(
        tensor_assoc_type("from_list", &[dynamic], &[]),
        Some(tensor(DType::F64, ShapeType::Unranked(None), dev("cpu")))
    );
}

#[test]
fn assoc_zeros_named_args_reorder_and_defaults() {
    // 位置实参 + 命名实参混合：dtype/device 按参数名归位。
    let args = vec![shape_list(&[2, 3])];
    let named = vec![
        ("device".to_string(), str_arg("cuda:0")),
        ("dtype".to_string(), str_arg("f16")),
    ];
    assert_eq!(
        tensor_assoc_type("zeros", &args, &named),
        Some(tensor(DType::F16, dims(&[2, 3]), dev("cuda:0")))
    );

    // 只给形状：HM 的默认值是 float dtype + cpu。
    assert_eq!(
        tensor_assoc_type("zeros", &[shape_list(&[4])], &[]),
        Some(tensor(DType::F64, dims(&[4]), dev("cpu")))
    );

    // dtype/device 是动态实参时各铸造一个新的推断元变量（形状保持）。
    let args = vec![
        shape_list(&[4]),
        dynamic_arg(Type::String),
        dynamic_arg(Type::String),
    ];
    assert_eq!(
        tensor_assoc_type("ones", &args, &[]),
        Some(Type::Tensor {
            dtype: Box::new(Type::TypeVar(TypeVarId::Meta(0))),
            shape: dims(&[4]),
            device: DeviceType::Var(TypeVarId::Meta(1)),
        })
    );

    // 形状不是静态列表：结果形状回落 Unranked。
    let args = vec![dynamic_arg(Type::List(Box::new(Type::Int)))];
    assert_eq!(
        tensor_assoc_type("zeros", &args, &[]),
        Some(tensor(DType::F64, ShapeType::Unranked(None), dev("cpu")))
    );
}

#[test]
fn assoc_full_derives_default_dtype_from_fill_value() {
    let shape = shape_list(&[1]);
    // int 填充值 → int dtype。
    let fill_int = CallArg::literal(Type::Int, StaticValue::Int(3));
    assert_eq!(
        tensor_assoc_type("full", &[shape.clone(), fill_int], &[]),
        Some(tensor(DType::I64, dims(&[1]), dev("cpu")))
    );
    // 显式 dtype 覆盖填充值推断。
    let fill_float = dynamic_arg(Type::Float);
    let args = vec![shape, fill_float, str_arg("f16")];
    assert_eq!(
        tensor_assoc_type("full", &args, &[]),
        Some(tensor(DType::F16, dims(&[1]), dev("cpu")))
    );
    // 缺 value 实参：HM 报 arity 错，纯规则不接单。
    assert_eq!(tensor_assoc_type("full", &[shape_list(&[1])], &[]), None);
}

#[test]
fn assoc_from_bytes_falls_back_to_any_dtype() {
    let buffer = dynamic_arg(Type::Bytes);
    // dtype 实参是动态变量：铸造新的 dtype 推断元变量（不是 float 默认值）。
    let args = vec![buffer.clone(), shape_list(&[1]), dynamic_arg(Type::String)];
    assert_eq!(
        tensor_assoc_type("from_bytes", &args, &[]),
        Some(Type::Tensor {
            dtype: Box::new(Type::TypeVar(TypeVarId::Meta(0))),
            shape: dims(&[1]),
            device: dev("cpu"),
        })
    );
    // 显式 dtype + device。
    let args = vec![buffer, shape_list(&[2]), str_arg("i8"), str_arg("metal:0")];
    assert_eq!(
        tensor_assoc_type("from_bytes", &args, &[]),
        Some(tensor(DType::I8, dims(&[2]), dev("metal:0")))
    );
    // 首参不是 bytes（如旧 Tensor<u8>）：HM 报首参类型不匹配，纯规则不接单。
    assert_eq!(
        tensor_assoc_type(
            "from_bytes",
            &[
                dynamic_arg(Type::any_tensor()),
                shape_list(&[1]),
                str_arg("f32")
            ],
            &[]
        ),
        None
    );
    // 字面量 dtype 非法：HM 报 InvalidLiteral，纯规则不接单。
    let args = vec![dynamic_arg(Type::Bytes), shape_list(&[1]), str_arg("f33")];
    assert_eq!(tensor_assoc_type("from_bytes", &args, &[]), None);
}

#[test]
fn assoc_randn_requires_float_dtype() {
    let shape = shape_list(&[2, 2]);
    // 默认 dtype 是 float。
    assert_eq!(
        tensor_assoc_type("randn", std::slice::from_ref(&shape), &[]),
        Some(tensor(DType::F64, dims(&[2, 2]), dev("cpu")))
    );
    // 显式浮点 dtype 可以。
    assert_eq!(
        tensor_assoc_type("randn", &[shape.clone(), str_arg("bf16")], &[]),
        Some(tensor(DType::BF16, dims(&[2, 2]), dev("cpu")))
    );
    // 显式整数 dtype：HM 报错，纯规则不接单。
    assert_eq!(
        tensor_assoc_type("rand", &[shape, str_arg("i32")], &[]),
        None
    );
    // 回归：不接单必须伴随可静态判定的违例，否则调用方只能静默回落。
    assert_eq!(
        tensor_assoc_violation("randn", &[shape_list(&[2, 2]), str_arg("i8")], &[]),
        Some(RuleViolation::RandomDType {
            constructor: "randn".to_string(),
            dtype: Box::new(Type::Scalar(DType::I8)),
        })
    );
    // 浮点 dtype / 非字面量 dtype 不构成违例。
    assert_eq!(
        tensor_assoc_violation("randn", &[shape_list(&[2, 2]), str_arg("f32")], &[]),
        None
    );
    assert_eq!(
        tensor_assoc_violation(
            "rand",
            &[shape_list(&[2, 2]), CallArg::new(Type::String)],
            &[]
        ),
        None
    );
}

#[test]
fn assoc_eye_and_arange_positional_forms() {
    // eye(n) → [n, n]。
    let n = CallArg::literal(Type::Int, StaticValue::Int(3));
    assert_eq!(
        tensor_assoc_type("eye", std::slice::from_ref(&n), &[]),
        Some(tensor(DType::F64, dims(&[3, 3]), dev("cpu")))
    );
    // eye(n, "f16")：第二个位置实参是 dtype 而不是 m。
    assert_eq!(
        tensor_assoc_type("eye", &[n.clone(), str_arg("f16")], &[]),
        Some(tensor(DType::F16, dims(&[3, 3]), dev("cpu")))
    );
    // eye(n, m, "f16")。
    let m = CallArg::literal(Type::Int, StaticValue::Int(2));
    assert_eq!(
        tensor_assoc_type("eye", &[n, m, str_arg("f16")], &[]),
        Some(tensor(DType::F16, dims(&[3, 2]), dev("cpu")))
    );

    // arange(stop) → [stop]；全部 int 实参默认 int dtype。
    let stop = CallArg::literal(Type::Int, StaticValue::Int(5));
    assert_eq!(
        tensor_assoc_type("arange", std::slice::from_ref(&stop), &[]),
        Some(tensor(DType::I64, dims(&[5]), dev("cpu")))
    );
    // arange(start, stop, step) → 长度按 ceil((stop-start)/step) 计算。
    let start = CallArg::literal(Type::Int, StaticValue::Int(1));
    let end = CallArg::literal(Type::Int, StaticValue::Int(10));
    let step = CallArg::literal(Type::Int, StaticValue::Int(3));
    assert_eq!(
        tensor_assoc_type("arange", &[start, end, step], &[]),
        Some(tensor(DType::I64, dims(&[3]), dev("cpu")))
    );
    // arange(1.0, 5.0)：浮点实参 → 默认 float dtype。
    let start = CallArg::literal(Type::Float, StaticValue::Float(1.0));
    let end = CallArg::literal(Type::Float, StaticValue::Float(5.0));
    assert_eq!(
        tensor_assoc_type("arange", &[start, end], &[]),
        None,
        "长度依赖运行时值，HM 用新推断维度变量占位，纯规则不接单"
    );
    // 静态整数区间仍然可以算出长度。
    let start = CallArg::literal(Type::Int, StaticValue::Int(1));
    let end = CallArg::literal(Type::Int, StaticValue::Int(5));
    assert_eq!(
        tensor_assoc_type("arange", &[start, end], &[]),
        Some(tensor(DType::I64, dims(&[4]), dev("cpu")))
    );
}

#[test]
fn assoc_arange_named_stop_uses_single_bound_layout() {
    let stop = CallArg::literal(Type::Int, StaticValue::Int(5));
    assert_eq!(
        tensor_assoc_type("arange", &[], &[("stop".to_string(), stop)]),
        Some(tensor(DType::I64, dims(&[5]), dev("cpu")))
    );
}

#[test]
fn assoc_cat_and_dynamic_dimension_fall_back_to_none() {
    // 列表字面量走 HM 的形状合并主路径，纯规则不镜像。
    let literal = CallArg::literal(
        Type::List(Box::new(Type::any_tensor())),
        StaticValue::List(vec![StaticValue::Dynamic]),
    );
    assert_eq!(tensor_assoc_type("cat", &[literal], &[]), None);

    // 非字面量列表变量：镜像 HM 的回落——保留元素 dtype/device、形状未知。
    let element = tensor_of(
        DType::U8,
        ShapeType::Ranked(vec![DimExpr::Symbolic("_".into())]),
        dev("cpu"),
    );
    let list = dynamic_arg(Type::List(Box::new(element)));
    assert_eq!(
        tensor_assoc_type("cat", &[list], &[]),
        Some(tensor(DType::U8, ShapeType::Unranked(None), dev("cpu")))
    );

    // from_utf8 / 动态尺寸 eye 需要新推断维度变量：不接单。
    assert_eq!(
        tensor_assoc_type("from_utf8", &[dynamic_arg(Type::String)], &[]),
        None
    );
    let dynamic_n = dynamic_arg(Type::Int);
    assert_eq!(tensor_assoc_type("eye", &[dynamic_n], &[]), None);
}

#[test]
fn assoc_devices_and_device_info() {
    assert_eq!(
        tensor_assoc_type("devices", &[], &[]),
        Some(Type::List(Box::new(Type::String)))
    );
    assert_eq!(
        tensor_assoc_type("device_info", &[], &[]),
        Some(Type::Dict(Box::new(Type::String), Box::new(Type::String)))
    );
    // 未知命名实参不是 device_info 的参数。
    let named = vec![("bogus".to_string(), str_arg("cpu"))];
    assert_eq!(tensor_assoc_type("device_info", &[], &named), None);

    // 登记表：只有真实存在的关联函数名。
    assert!(is_known_tensor_assoc("from_list"));
    assert!(is_known_tensor_assoc("embedding"));
    assert!(is_known_tensor_assoc("rope"));
    assert!(is_known_tensor_assoc("device_info"));
    assert!(!is_known_tensor_assoc("from_matrix"));
    assert!(!is_known_tensor_assoc("devices2"));
}

// ---------------------------------------------------------------------------
// 约束入口：规则给出的结果模板与待求解约束
// ---------------------------------------------------------------------------

/// 含 dtype 元变量的 Tensor。
fn meta_dtype_tensor(meta: u32, shape: ShapeType, device: DeviceType) -> Type {
    Type::Tensor {
        dtype: Box::new(Type::TypeVar(TypeVarId::Meta(meta))),
        shape,
        device,
    }
}

#[test]
fn tensor_binary_rule_defers_meta_dtype_to_solver() {
    let lhs = meta_dtype_tensor(1, dims(&[2, 3]), dev("cpu"));
    let rhs = f32_tensor(dims(&[2, 3]));
    let RuleOutcome::Constrained(rule) = tensor_binary_rule(&lhs, &rhs) else {
        panic!("dtype 元变量应由约束入口接单");
    };
    // 结果模板保留左侧 dtype；求解器应用约束后再求值。
    assert_eq!(rule.result, meta_dtype_tensor(1, dims(&[2, 3]), dev("cpu")));
    // 顺序：dtype 相等 → bool dtype 校验。
    assert_eq!(rule.constraints.len(), 2);
    assert!(matches!(rule.constraints[0], RuleConstraint::TypeEq { .. }));
    assert!(matches!(
        rule.constraints[1],
        RuleConstraint::RejectBoolArithmetic { .. }
    ));
}

#[test]
fn tensor_binary_rule_static_matches_static_entry() {
    let lhs = f32_tensor(dims(&[2, 1]));
    let rhs = f32_tensor(dims(&[1, 3]));
    let outcome = tensor_binary_rule(&lhs, &rhs);
    assert!(matches!(outcome, RuleOutcome::StaticallyKnown(_)));
    assert_eq!(
        outcome.static_type(),
        binary_numeric_type(BinaryOp::Add, &lhs, &rhs)
    );
}

#[test]
fn tensor_binary_rule_reports_static_mismatch() {
    let lhs = f32_tensor(dims(&[2, 3]));
    let rhs = tensor(DType::BF16, dims(&[2, 3]), dev("cpu"));
    assert!(matches!(
        tensor_binary_rule(&lhs, &rhs),
        RuleOutcome::Mismatch(_)
    ));
}

#[test]
fn tensor_matmul_rule_constraint_order_follows_branch_order() {
    // dtype/device 是元变量，缩并内维两侧是不同的维度元变量。
    let lhs = Type::Tensor {
        dtype: Box::new(Type::TypeVar(TypeVarId::Meta(1))),
        shape: ShapeType::Ranked(vec![DimExpr::Var(3), DimExpr::Var(4)]),
        device: DeviceType::Var(TypeVarId::Meta(5)),
    };
    let rhs = Type::Tensor {
        dtype: Box::new(Type::from_dtype(DType::F32)),
        shape: ShapeType::Ranked(vec![DimExpr::Var(6), DimExpr::Known(5)]),
        device: dev("cpu"),
    };
    let RuleOutcome::Constrained(rule) = tensor_matmul_rule(&lhs, &rhs) else {
        panic!("含元变量的缩并应由约束入口接单");
    };
    // 顺序：dtype 相等 → bool 校验 → device 相等 → 缩并内维。
    assert_eq!(rule.constraints.len(), 4);
    assert!(matches!(rule.constraints[0], RuleConstraint::TypeEq { .. }));
    assert!(matches!(
        rule.constraints[1],
        RuleConstraint::RejectBoolArithmetic { .. }
    ));
    assert!(matches!(rule.constraints[2], RuleConstraint::TypeEq { .. }));
    assert!(matches!(rule.constraints[3], RuleConstraint::TypeEq { .. }));
    // 结果模板：shape 是 [Var(3), Known(5)]，dtype 是左侧元变量。
    assert_eq!(
        rule.result,
        Type::Tensor {
            dtype: Box::new(Type::TypeVar(TypeVarId::Meta(1))),
            shape: ShapeType::Ranked(vec![DimExpr::Var(3), DimExpr::Known(5)]),
            device: DeviceType::Var(TypeVarId::Meta(5)),
        }
    );
}

#[test]
fn tensor_matmul_rule_static_matches_static_entry() {
    let lhs = f32_tensor(dims(&[2, 2, 3]));
    let rhs = f32_tensor(dims(&[1, 3, 2]));
    let outcome = tensor_matmul_rule(&lhs, &rhs);
    assert!(matches!(outcome, RuleOutcome::StaticallyKnown(_)));
    assert_eq!(outcome.static_type(), matmul_type(&lhs, &rhs));
}

#[test]
fn tensor_matmul_rule_not_applicable_outside_two_tensors() {
    assert!(matches!(
        tensor_matmul_rule(&Type::Int, &Type::Int),
        RuleOutcome::NotApplicable
    ));
}

// ---------------------------------------------------------------------------
// 切片规则：符号边界上的可证空区间/倒置区间拒绝
// ---------------------------------------------------------------------------

/// 符号维度名。
fn sym(name: &str) -> DimExpr {
    DimExpr::Symbolic(name.to_string())
}

/// `[B, S1 + S2, D]` 的 f32 张量。
fn symbolic_slice_receiver() -> Type {
    Type::Tensor {
        dtype: Box::new(Type::Float),
        shape: ShapeType::Ranked(vec![
            sym("B"),
            DimExpr::BinOp(DimOp::Add, Box::new(sym("S1")), Box::new(sym("S2"))),
            sym("D"),
        ]),
        device: dev("cpu"),
    }
}

#[test]
fn tensor_slice_rule_rejects_provably_empty_symbolic_ranges() {
    let span = crate::common::Span::default();
    let full = || SliceAxisRule::Range {
        start: None,
        stop: None,
        step: None,
    };
    // `x[:, S1:S1, :]`：stop 与 start 同一符号 → 可证空。
    let empty = vec![
        full(),
        SliceAxisRule::Range {
            start: Some(sym("S1")),
            stop: Some(sym("S1")),
            step: None,
        },
        full(),
    ];
    assert!(
        matches!(
            tensor_slice_rule(&symbolic_slice_receiver(), &empty, span),
            MethodOutcome::Invalid(
                crate::typeck::solver::error::TypeError::UnsatisfiedDimConstraint { .. }
            )
        ),
        "S1:S1 必须被静态拒绝"
    );
    // `x[:, (S1 + 1):S1, :]`：倒置区间 → 可证空。
    let inverted = vec![
        full(),
        SliceAxisRule::Range {
            start: Some(DimExpr::BinOp(
                DimOp::Add,
                Box::new(sym("S1")),
                Box::new(DimExpr::Known(1)),
            )),
            stop: Some(sym("S1")),
            step: None,
        },
        full(),
    ];
    assert!(
        matches!(
            tensor_slice_rule(&symbolic_slice_receiver(), &inverted, span),
            MethodOutcome::Invalid(
                crate::typeck::solver::error::TypeError::UnsatisfiedDimConstraint { .. }
            )
        ),
        "(S1+1):S1 必须被静态拒绝"
    );
    // `x[:, 0:S1, :]`：可证非空，不得误报；输出维度是 S1。
    let non_empty = vec![
        full(),
        SliceAxisRule::Range {
            start: Some(DimExpr::Known(0)),
            stop: Some(sym("S1")),
            step: None,
        },
        full(),
    ];
    match tensor_slice_rule(&symbolic_slice_receiver(), &non_empty, span) {
        MethodOutcome::Known(Type::Tensor { shape, .. }) => {
            assert_eq!(
                shape,
                ShapeType::Ranked(vec![sym("B"), sym("S1"), sym("D")]),
                "0:S1 的输出维度应为 S1"
            );
        }
        other => panic!("0:S1 不得被拒绝: {other:?}"),
    }
}

#[test]
fn tensor_like_assoc_and_into_dyn_rules_work() {
    let span = crate::common::Span::default();
    let src = tensor(DType::BF16, dims(&[2, 4]), dev("cuda:0"));
    for assoc in ["zeros_like", "ones_like"] {
        assert!(is_known_tensor_assoc(assoc));
        assert_eq!(
            tensor_assoc_type(assoc, &[CallArg::new(src.clone())], &[]),
            Some(src.clone()),
            "Tensor::{assoc} 应完整继承 dtype/shape/device"
        );
    }
    assert!(is_known_tensor_assoc("full_like"));
    assert_eq!(
        tensor_assoc_type(
            "full_like",
            &[CallArg::new(src.clone()), CallArg::new(Type::Float)],
            &[]
        ),
        Some(src.clone())
    );
    assert_eq!(
        tensor_assoc_type("zeros_like", &[CallArg::new(Type::DynTensor)], &[]),
        Some(Type::DynTensor)
    );
    match super::tensor_method_rule(
        &src,
        "into_dyn",
        &[],
        span,
        &mut crate::typeck::solver::HMInference::new(),
    ) {
        MethodOutcome::Known(Type::DynTensor) => {}
        other => panic!("into_dyn 应返回 DynTensor: {other:?}"),
    }
}
