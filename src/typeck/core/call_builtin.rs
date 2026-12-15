//! 静态资源/衍生类内建表达式：资源配额、memory_pool 方法配额、自动微分衍生内建。

use super::prelude::*;
use super::*;

impl Checker<'_> {
    /// 静态资源配额内建（`memory_pool` / `kv_allocator`）：字面量参数越界在编译期拒绝。
    pub(super) fn infer_static_resource_builtin(
        &mut self,
        name: &str,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Type {
        let values: Vec<Option<i64>> = args.iter().map(static_int_literal).collect();
        match name {
            "memory_pool" => {
                if let Some(Some(max_bytes)) = values.first()
                    && *max_bytes <= 0
                {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: "positive static resource quota max_bytes (> 0) for memory_pool"
                            .to_string(),
                        got: format!("{max_bytes} bytes"),
                        span: Some(args[0].span.span),
                    });
                    self.infer_call_arguments(args, named_args);
                    return Type::Unknown;
                }
            }
            "kv_allocator" => {
                let names = ["total_pages", "page_tokens", "num_heads", "head_dim"];
                let mut geometry: [Option<usize>; 4] = [None; 4];
                for index in 0..4 {
                    if let Some(Some(value)) = values.get(index) {
                        if *value <= 0 {
                            self.push_hm_error(HmTypeError::UnificationFailure {
                                expected: format!(
                                    "positive static KV geometry '{}' (> 0)",
                                    names[index]
                                ),
                                got: format!("{value}"),
                                span: Some(args[index].span.span),
                            });
                            self.infer_call_arguments(args, named_args);
                            return Type::Unknown;
                        }
                        geometry[index] = Some(*value as usize);
                    }
                }
                if let Some(Some(max_bytes)) = values.get(6) {
                    if *max_bytes <= 0 {
                        self.push_hm_error(HmTypeError::UnificationFailure {
                            expected:
                                "positive static resource quota max_bytes (> 0) for kv_allocator"
                                    .to_string(),
                            got: format!("{max_bytes} bytes"),
                            span: Some(args[6].span.span),
                        });
                        self.infer_call_arguments(args, named_args);
                        return Type::Unknown;
                    }
                    if let [
                        Some(_pages),
                        Some(page_tokens),
                        Some(num_heads),
                        Some(head_dim),
                    ] = geometry
                    {
                        let dtype = args
                            .get(4)
                            .and_then(static_string_literal)
                            .and_then(|name| crate::common::DType::from_name(&name))
                            .unwrap_or(crate::common::DType::F64);
                        let elems_per_page = page_tokens
                            .saturating_mul(num_heads)
                            .saturating_mul(head_dim);
                        let one_page_bytes = dtype.storage_bytes(elems_per_page).saturating_mul(2);
                        if (*max_bytes as usize) < one_page_bytes {
                            self.push_hm_error(HmTypeError::UnificationFailure {
                                expected: format!(
                                    "static resource quota max_bytes >= 1 physical KV page ({one_page_bytes} bytes)"
                                ),
                                got: format!("{max_bytes} bytes"),
                                span: Some(span),
                            });
                            self.infer_call_arguments(args, named_args);
                            return Type::Unknown;
                        }
                    }
                }
            }
            _ => {}
        }
        // 形参静态类型：整数几何/配额 + 字符串 dtype/device。
        let expected_kinds: Vec<&str> = match name {
            "memory_pool" => vec!["int"],
            "kv_allocator" => vec!["int", "int", "int", "int", "dtype", "device", "int"],
            _ => Vec::new(),
        };
        for (index, expected) in expected_kinds.iter().enumerate() {
            let Some(arg) = args.get(index) else {
                continue;
            };
            let arg_ty = self.infer_or_recover(arg);
            let resolved = self.inference.subst.apply(&arg_ty);
            let ok = match *expected {
                "int" => matches!(
                    resolved,
                    Type::Int
                        | Type::Float
                        | Type::Any
                        | Type::Unknown
                        | Type::TypeVar(_)
                        | Type::Error
                ),
                "dtype" => {
                    matches!(
                        resolved,
                        Type::String | Type::Any | Type::Unknown | Type::TypeVar(_)
                    ) || static_string_literal(arg)
                        .and_then(|name| crate::common::DType::from_name(&name))
                        .is_some()
                }
                "device" => matches!(
                    resolved,
                    Type::String | Type::Nil | Type::Any | Type::Unknown | Type::TypeVar(_)
                ),
                _ => true,
            };
            if !ok {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!("{name} argument #{index} ({expected})"),
                    got: resolved.name(),
                    span: Some(arg.span.span),
                });
                return Type::Unknown;
            }
        }
        self.infer_call_arguments(args, named_args);
        match name {
            "memory_pool" => Type::MemoryPool,
            "kv_allocator" => Type::KVAllocator,
            _ => Type::Unknown,
        }
    }

    /// memory_pool 方法上的静态配额检查（alloc/zeros/full/set_quota）。
    pub(super) fn check_memory_pool_method_quota(
        &mut self,
        receiver: &HirExpr,
        method: &str,
        args: &[HirExpr],
        span: Span,
    ) {
        let HirExprKind::Variable(pool_name) = &receiver.kind else {
            return;
        };
        match method {
            "set_quota" => {
                let Some(Some(value)) = args.first().map(static_int_literal) else {
                    self.pool_byte_quotas.remove(pool_name);
                    return;
                };
                if value <= 0 {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: "positive static resource quota max_bytes (> 0) for set_quota"
                            .to_string(),
                        got: format!("{value} bytes"),
                        span: Some(args[0].span.span),
                    });
                    return;
                }
                self.pool_byte_quotas
                    .insert(pool_name.clone(), value as usize);
            }
            "alloc" | "zeros" | "full" => {
                let Some(quota) = self.pool_byte_quotas.get(pool_name).copied() else {
                    return;
                };
                let Some(shape) = args.first() else {
                    return;
                };
                let Some(numel) = static_shape_numel(shape) else {
                    return;
                };
                let dtype_index = if method == "full" { 2 } else { 1 };
                let dtype = args
                    .get(dtype_index)
                    .and_then(static_string_literal)
                    .and_then(|name| crate::common::DType::from_name(&name))
                    .unwrap_or(crate::common::DType::F64);
                let raw_bytes = dtype.storage_bytes(numel);
                let aligned_bytes = if raw_bytes == 0 {
                    0
                } else {
                    raw_bytes.div_ceil(64) * 64
                };
                if aligned_bytes > quota {
                    self.push_hm_error(HmTypeError::UnificationFailure {
                        expected: format!(
                            "static resource allocation within memory_pool '{pool_name}' quota ({quota} bytes)"
                        ),
                        got: format!(
                            "{aligned_bytes} bytes (64B-aligned {numel} elements of '{}')",
                            dtype.short_name()
                        ),
                        span: Some(span),
                    });
                }
            }
            _ => {}
        }
    }

    /// 自动微分/追踪内建：检查被微分函数的纯度（禁止 tensor_mutate 原地写），
    /// 返回与运行期一致的静态结果类型。
    pub(super) fn infer_derivative_builtin(
        &mut self,
        name: &str,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        span: Span,
    ) -> Type {
        use crate::common::types::ambient;
        let Some(target) = args.first() else {
            self.push_hm_error(HmTypeError::ArityMismatch {
                expected: 1,
                actual: 0,
                span,
            });
            return Type::Unknown;
        };
        // 目标表达式本身也要登记类型结论（覆盖率门禁要求每个表达式节点有结论）。
        let target_ty = self.infer_or_recover(target);
        // 先把体内延迟的数值约束解掉，函数签名才是可判定的。
        self.flush_numerics();
        let row = self.callee_effect_row(target);
        for (_key, arg) in named_args {
            let _ = self.infer_or_recover(arg);
        }
        for arg in args.iter().skip(1) {
            let _ = self.infer_or_recover(arg);
        }
        if row.labels().contains(&ambient::TENSOR_MUTATE_LABEL) {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: format!(
                    "pure/out-of-place differentiable function for {name}(f) (no in-place tensor mutation)"
                ),
                got: format!(
                    "function performs in-place tensor mutation ('{}' effect), which invalidates reverse-mode autograd tape",
                    ambient::TENSOR_MUTATE_LABEL
                ),
                span: Some(target.span.span),
            });
            return Type::Unknown;
        }
        // 被微分函数的输入/输出必须可微（float 或 Tensor；输出为标量/Tensor）。
        let resolved_target_ty = self.inference.subst.apply(&target_ty);
        let instantiated = match &resolved_target_ty {
            Type::ForAll(..) => self.inference.instantiate_type(&resolved_target_ty),
            _ => resolved_target_ty.clone(),
        };
        let (params, ret) = match arrow_signature(&instantiated, 0) {
            Some((params, ret)) => (params, ret),
            None => {
                let arrows = arrow_chain_info(&instantiated).0;
                match arrow_signature(&instantiated, arrows) {
                    Some(pair) => pair,
                    None => (Vec::new(), instantiated.clone()),
                }
            }
        };
        let derivative_target_known = !matches!(
            resolved_target_ty,
            Type::Closure
                | Type::Task
                | Type::Builtin
                | Type::Any
                | Type::Unknown
                | Type::TypeVar(_)
        );
        let differentiable = matches!(name, "grad" | "value_and_grad" | "jvp");
        for param in params
            .iter()
            .filter(|_| derivative_target_known && differentiable)
        {
            if matches!(
                param,
                Type::Int | Type::Bool | Type::String | Type::Bytes | Type::Char | Type::Nil
            ) || matches!(param, Type::Scalar(dtype) if !dtype.is_float())
            {
                self.push_hm_error(HmTypeError::UnificationFailure {
                    expected: format!(
                        "floating-point (float or Tensor) differentiable input for {name}(f)"
                    ),
                    got: param.name(),
                    span: Some(target.span.span),
                });
                return Type::Unknown;
            }
        }
        if matches!(name, "grad" | "value_and_grad")
            && derivative_target_known
            && is_covered_type(&ret)
            && !is_float_scalar_or_tensor(&ret)
        {
            self.push_hm_error(HmTypeError::UnificationFailure {
                expected: format!("scalar float or 0-D tensor return type for {name}(f)"),
                got: ret.name(),
                span: Some(target.span.span),
            });
            return Type::Unknown;
        }
        // `jvp(f, primal, tangent)`：切向量必须与主值同型（形状不一致静态拒绝）。
        if name == "jvp" && args.len() >= 3 {
            let primal_ty = self.infer_or_recover(&args[1]);
            let tangent_ty = self.infer_or_recover(&args[2]);
            let primal_ty = self.inference.subst.apply(&primal_ty);
            let tangent_ty = self.inference.subst.apply(&tangent_ty);
            if !is_unknown_like(&primal_ty)
                && !is_unknown_like(&tangent_ty)
                && is_covered_type(&primal_ty)
                && is_covered_type(&tangent_ty)
            {
                let _ = self.constrain_subtype_hm(
                    tangent_ty,
                    primal_ty,
                    args[2].span.span,
                    Some("jvp 切向量必须与主值类型一致".to_string()),
                );
            }
        }
        match name {
            "grad" | "value_and_grad" | "jvp" => Type::Closure,
            "trace_dag" | "trace_value_and_grad_dag" => Type::ComputeDag,
            // `try_call(f)` turns the callee's own result into the Ok payload; the
            // error channel is the runtime string message.
            "try_call" => Type::Result_(Box::new(ret), Box::new(Type::String)),
            other => {
                self.push_hm_error(HmTypeError::UnboundVariable {
                    name: other.to_string(),
                    span,
                });
                Type::Unknown
            }
        }
    }
}
