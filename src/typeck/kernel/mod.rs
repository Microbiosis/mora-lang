//! GPU `kernel` 声明的静态检查规则（单一事实源）。
//!
//! 本模块只放**规则**：kernel 定义的降级与体内类型检查（`hir::kernel` 的唯一降级
//! 入口）、`buf<...>` 形参种类到 HM Tensor 期望的映射、`.launch` / `.emit_*` 的
//! 元数与实参契约、以及共享内存边界的定义点/静态几何复验。
//!
//! 规则的使用方只有 `typeck::core` 与 `pipeline`：`typeck::core` 负责把返回的期望类型
//! 施加成 HM 约束（那是通用推断机制，不是 kernel 规则），pipeline 不再单独重复
//! 一份 kernel 校验。
//!
//! 依赖方向：本模块可以依赖 `hir` 与 `common`，不得依赖 `mir` / `runtime`。

use crate::common::kernel_bounds;
use crate::common::kernel_ir::{
    KernelBoundsViolation, KernelParam, KernelParamType, KernelProgram, KernelSharedArray,
    MAX_KERNEL_BLOCK_DIM,
};
use crate::common::types::Type;
use crate::common::{DType, Span};
use crate::hir::{HirExpr, HirExprKind, HirStmt};
use crate::typeck::solver::error::TypeError;

/// 一次 `kernel` 声明检查的结果。
pub(crate) struct KernelDefCheck {
    /// 降级成功的 KernelProgram；降级失败时为 None。
    /// `launch` / `emit_spirv_words` 站点的共享内存几何复验需要它。
    pub(crate) program: Option<KernelProgram>,
    pub(crate) errors: Vec<TypeError>,
}

/// 检查一条 `kernel` 声明：降级为 KernelProgram，并按「未知 launch 几何」验证
/// 共享内存访问。
///
/// 降级失败（体内标量类型/语句形式/内建名不合法）与边界违例都作为类型诊断返回；
/// 前者不产生 KernelProgram（运行期拿不到程序），后者仍保留程序供 launch 站点复验。
pub(crate) fn check_kernel_def(
    name: &str,
    params: &[KernelParam],
    shared: &[KernelSharedArray],
    body: &[HirStmt],
    span: Span,
) -> KernelDefCheck {
    let mut errors = Vec::new();
    match crate::hir::kernel::lower_hir_kernel(name, params, shared, body) {
        Ok(program) => {
            if let Err(violations) = kernel_bounds::verify_kernel_shared_bounds(&program, None) {
                errors.extend(bounds_errors(&violations, span));
            }
            KernelDefCheck {
                program: Some(program),
                errors,
            }
        }
        Err(error) => {
            // 降级期就是 kernel 体内的标量类型检查：消息里已带 kernel 名与具体
            // 违例，这里只补上「哪条声明不合法」的类别。
            errors.push(TypeError::UnificationFailure {
                expected: format!("valid GPU kernel definition '{name}'"),
                got: error.message().to_string(),
                span: Some(span),
            });
            KernelDefCheck {
                program: None,
                errors,
            }
        }
    }
}

/// 共享内存边界违例 → 类型诊断（位置由调用点给出）。
pub(crate) fn bounds_errors(violations: &[KernelBoundsViolation], span: Span) -> Vec<TypeError> {
    violations
        .iter()
        .map(|violation| TypeError::UnsatisfiedDimConstraint {
            constraint: violation.constraint.clone(),
            context: violation.context.clone(),
            span: Some(span),
        })
        .collect()
}

/// `kernel.launch(...)` / `kernel.emit_spirv_words(...)` 的实参期望。
pub(crate) enum KernelArgExpectation {
    /// 缓冲区实参：dtype 必须精确等于形参的 buffer DType；全部缓冲区实参
    /// 必须共享同一台设备（设备元变量由调用方铸造并复用）。
    ///
    /// 载荷是 HM 的 dtype 类型而非 `DType`：f64 在 HM 里是 `float`（与
    /// `Tensor<f64, …>` 的 dtype 表示一致），其余低位宽/整型是 `Scalar(dtype)`。
    Buffer(Type),
    /// 标量实参：可接受类型的并集（字面量 int 可进 f32/f64 槽，与旧 HM 同口径）。
    Scalar(Vec<Type>),
}

/// 一次 GPU kernel 方法调用的规则结论。
pub(crate) struct KernelMethodRule {
    /// 实参位置 → 期望类型（只含需要约束的槽位）。
    pub(crate) expected: Vec<(usize, KernelArgExpectation)>,
    /// 需要约束成 `int | list<int>` 的维度槽位（grid / block / local_size）。
    pub(crate) dimension_args: Vec<usize>,
    /// 静态几何（block 维度）所在的实参槽位：`launch` 是 block，
    /// `emit_spirv_words` 是 local_size。None 表示该方法不参与几何复验。
    pub(crate) geometry_arg: Option<usize>,
    /// 调用结果类型。
    pub(crate) result: Type,
}

/// 由 kernel 形参种类得到实参期望（`.launch` 的 kernel 实参部分）。
fn param_expectation(ty: KernelParamType) -> KernelArgExpectation {
    use KernelArgExpectation::{Buffer, Scalar};
    match ty {
        KernelParamType::BufF32 => Buffer(Type::Scalar(DType::F32)),
        // f64 的张量 dtype 在 HM 里是 `float`（Tensor<f64, …> 的 dtype 表示）。
        KernelParamType::BufF64 => Buffer(Type::Float),
        KernelParamType::BufF16 => Buffer(Type::Scalar(DType::F16)),
        KernelParamType::BufBF16 => Buffer(Type::Scalar(DType::BF16)),
        KernelParamType::BufU8 => Buffer(Type::Scalar(DType::U8)),
        KernelParamType::BufI32 => Buffer(Type::Scalar(DType::I32)),
        // 标量槽按数值塔放宽：kernel 内的 f32 槽接受 f32 / float / int 字面量
        // （与旧 HM 的 KernelParamType 期望并集一致）。
        KernelParamType::F32 => Scalar(vec![Type::Scalar(DType::F32), Type::Float, Type::Int]),
        KernelParamType::F64 => Scalar(vec![Type::Float, Type::Int]),
        KernelParamType::I32 => Scalar(vec![Type::Int, Type::Scalar(DType::I32)]),
    }
}

/// `kernel` 方法调用的规则表：元数、维度槽位、实参期望与结果类型。
pub(crate) fn gpu_kernel_method_rule(
    method: &str,
    signature: Option<&[KernelParamType]>,
    arg_count: usize,
    has_named_args: bool,
    span: Span,
) -> Result<KernelMethodRule, TypeError> {
    if has_named_args {
        return Err(TypeError::UnificationFailure {
            expected: format!("positional arguments for gpu_kernel.{method}"),
            got: "keyword arguments".to_string(),
            span: Some(span),
        });
    }
    let arity_error = |expected: usize| TypeError::ArityMismatch {
        expected,
        actual: arg_count,
        span,
    };
    let no_expected: Vec<(usize, KernelArgExpectation)> = Vec::new();
    match method {
        "emit_ptx" | "emit_msl" | "name" => {
            if arg_count != 0 {
                return Err(arity_error(0));
            }
            Ok(KernelMethodRule {
                expected: no_expected,
                dimension_args: Vec::new(),
                geometry_arg: None,
                result: Type::String,
            })
        }
        "params" => {
            if arg_count != 0 {
                return Err(arity_error(0));
            }
            Ok(KernelMethodRule {
                expected: no_expected,
                dimension_args: Vec::new(),
                geometry_arg: None,
                result: Type::List(Box::new(Type::String)),
            })
        }
        "emit_spirv_words" => {
            if arg_count > 1 {
                return Err(arity_error(1));
            }
            Ok(KernelMethodRule {
                expected: no_expected,
                dimension_args: if arg_count == 1 { vec![0] } else { Vec::new() },
                geometry_arg: if arg_count == 1 { Some(0) } else { None },
                result: Type::List(Box::new(Type::Int)),
            })
        }
        "launch" => {
            let Some(signature) = signature else {
                // 导入 kernel 的签名未知（只做了名字绑定）：只检查几何槽位；
                // kernel 实参的类型契约在导入模块内已校验、跨模块不做二次检查。
                if arg_count < 2 {
                    return Err(arity_error(2));
                }
                return Ok(KernelMethodRule {
                    expected: no_expected,
                    dimension_args: vec![0, 1],
                    geometry_arg: Some(1),
                    result: Type::Nil,
                });
            };
            if arg_count != 2 + signature.len() {
                return Err(arity_error(2 + signature.len()));
            }
            Ok(KernelMethodRule {
                expected: signature
                    .iter()
                    .enumerate()
                    .map(|(index, ty)| (2 + index, param_expectation(*ty)))
                    .collect(),
                dimension_args: vec![0, 1],
                geometry_arg: Some(1),
                result: Type::Nil,
            })
        }
        other => Err(TypeError::UnificationFailure {
            expected: "gpu_kernel method ('launch', 'emit_ptx', 'emit_spirv_words', 'emit_msl', 'name', 'params')"
                .to_string(),
            got: format!("gpu_kernel.{other}"),
            span: Some(span),
        }),
    }
}

/// `launch` / `emit_spirv_words` 的静态 block 几何（单个整数 = 1D；整数列表 = 1D/2D/3D）。
///
/// 只接受静态整数字面量：非字面量几何留给运行期的强制的坐标域检查。
pub(crate) fn static_block_dims(expr: &HirExpr) -> Option<[u32; 3]> {
    fn const_pos_u32(expr: &HirExpr) -> Option<u32> {
        match &expr.kind {
            HirExprKind::Literal(crate::common::Literal::Int(value, _))
                if *value >= 1 && *value <= i64::from(MAX_KERNEL_BLOCK_DIM) =>
            {
                u32::try_from(*value).ok()
            }
            _ => None,
        }
    }
    if let Some(x) = const_pos_u32(expr) {
        return Some([x, 1, 1]);
    }
    let HirExprKind::List(items) = &expr.kind else {
        return None;
    };
    match items.as_slice() {
        [x] => Some([const_pos_u32(x)?, 1, 1]),
        [x, y] => Some([const_pos_u32(x)?, const_pos_u32(y)?, 1]),
        [x, y, z] => Some([const_pos_u32(x)?, const_pos_u32(y)?, const_pos_u32(z)?]),
        _ => None,
    }
}

/// 按静态 launch 几何复验共享内存边界。
pub(crate) fn check_static_geometry(
    program: &KernelProgram,
    block_dims: [u32; 3],
    span: Span,
) -> Vec<TypeError> {
    match kernel_bounds::verify_kernel_shared_bounds(program, Some(block_dims)) {
        Ok(_) => Vec::new(),
        Err(violations) => bounds_errors(&violations, span),
    }
}
