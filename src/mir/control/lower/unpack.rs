//! Foundation #4: 存在类型 `unpack` 的 Control SSA IR 降级。
//!
//! 无需任何新 VM opcode 或 `MORABC02` 字节码版本升级，直接复用既有 `ControlInst`
//! （`Call(IsInstance)` / `MethodCall("dtype"/"device"/"ndim"/"shape")` / `Index` / `Binary` /
//! `StoreLocal` / `FreshLocalCell` / `Call(Assert)`）与 `ControlTerminator::Branch`：
//! - 所有检查均为只读借用调用，绑定 `x = t_reg` 保持唯一所有权，100% 兼容 FBIP / Autograd / JVP / ComputeDag；
//! - 无 `else` 时 `fail_bb` 接收错误消息块参数并调用 `assert(false, msg)`；
//! - 有 `else` 时 `fail_bb` 降级 `else_branch` 并与 `body` 汇合到 `merge_bb`。

use std::collections::{HashMap, HashSet};

use crate::common::BinaryOp;
use crate::common::types::{DeviceType, DimExpr, DimOp, ShapeType, Type, TypeVarId};
use crate::hir::{HirStmt, HirUnpackBinding};
use crate::mir::control::error::{LoweringError, LoweringResult};
use crate::mir::control::ir::{
    BlockId, BuiltinFnId, CalleeTarget, ControlConst, ControlInst, ControlTerminator, LocalSlot,
    VReg,
};

use super::expr::lower_expr;
use super::state::{FlowState, ProgramLowerer, ScopeStack};

fn emit_guard(
    stack: &mut ScopeStack,
    cond_reg: VReg,
    fail_bb: BlockId,
    has_else: bool,
    msg: String,
) {
    let (ok_bb, _) = stack.current_mut().new_block(0);
    let else_args = if has_else {
        Vec::new()
    } else {
        vec![stack.current_mut().emit_const(ControlConst::String(msg))]
    };
    stack.current_mut().terminate(ControlTerminator::Branch {
        cond: cond_reg,
        then_bb: ok_bb,
        then_args: Vec::new(),
        else_bb: fail_bb,
        else_args,
    });
    stack.current_mut().switch_to(ok_bb);
}

fn emit_tensor_method0(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    receiver: VReg,
    method: &str,
) -> VReg {
    let dst = stack.current_mut().alloc_reg();
    let method_sym = prog.intern(method);
    stack.current_mut().emit(ControlInst::MethodCall {
        dst,
        receiver,
        method: method_sym,
        args: Vec::new(),
        named_args: Vec::new(),
    });
    dst
}

fn emit_eq(stack: &mut ScopeStack, lhs: VReg, rhs: VReg) -> VReg {
    let dst = stack.current_mut().alloc_reg();
    stack
        .current_mut()
        .emit(ControlInst::Binary(dst, lhs, BinaryOp::Equal, rhs));
    dst
}

fn bind_unpack_local(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    name: &str,
    val_reg: VReg,
    in_loop: bool,
) -> LocalSlot {
    let slot = stack.current_mut().bind_block_local(name, prog);
    if in_loop {
        stack.current_mut().emit(ControlInst::FreshLocalCell(slot));
    }
    stack
        .current_mut()
        .emit(ControlInst::StoreLocal(slot, val_reg));
    slot
}

struct DimEvalCtx<'a> {
    bound_dims: &'a HashMap<String, LocalSlot>,
    outer_consts: &'a HashSet<String>,
    fail_bb: BlockId,
    has_else: bool,
    binding_var: &'a str,
}

fn eval_dim_expr(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    dim: &DimExpr,
    ctx: &DimEvalCtx<'_>,
) -> LoweringResult<VReg> {
    match dim {
        DimExpr::Known(n) => Ok(stack.current_mut().emit_const(ControlConst::Int(*n as i64))),
        DimExpr::Symbolic(name) => {
            if let Some(&slot) = ctx.bound_dims.get(name) {
                let dst = stack.current_mut().alloc_reg();
                stack.current_mut().emit(ControlInst::LoadLocal(dst, slot));
                Ok(dst)
            } else if ctx.outer_consts.contains(name) {
                Ok(stack.emit_read_var(prog, name))
            } else {
                Err(LoweringError::Runtime(format!(
                    "unpack binding '{}' references unbound dimension '{name}'",
                    ctx.binding_var
                )))
            }
        }
        DimExpr::BinOp(op, lhs, rhs) => {
            let lv = eval_dim_expr(stack, prog, lhs, ctx)?;
            let rv = eval_dim_expr(stack, prog, rhs, ctx)?;
            if matches!(op, DimOp::Div) {
                let zero = stack.current_mut().emit_const(ControlConst::Int(0));
                let nz = stack.current_mut().alloc_reg();
                stack
                    .current_mut()
                    .emit(ControlInst::Binary(nz, rv, BinaryOp::NotEqual, zero));
                emit_guard(
                    stack,
                    nz,
                    ctx.fail_bb,
                    ctx.has_else,
                    format!(
                        "unpack failed: division by zero in dimension expression '{dim}' for binding '{}'",
                        ctx.binding_var
                    ),
                );
            }
            let bin_op = match op {
                DimOp::Add => BinaryOp::Add,
                DimOp::Sub => BinaryOp::Sub,
                DimOp::Mul => BinaryOp::Mul,
                DimOp::Div => BinaryOp::Div,
            };
            let dst = stack.current_mut().alloc_reg();
            stack
                .current_mut()
                .emit(ControlInst::Binary(dst, lv, bin_op, rv));
            Ok(dst)
        }
        DimExpr::Var(_) => Err(LoweringError::Runtime(format!(
            "unpack binding '{}' contains unresolved dimension variable",
            ctx.binding_var
        ))),
    }
}

pub(super) fn lower_unpack(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    bindings: &[HirUnpackBinding],
    body: &HirStmt,
    else_branch: Option<&HirStmt>,
    in_tail: bool,
) -> LoweringResult<FlowState> {
    // 1) 在进入 unpack 词法作用域前先求值全部 scrutinee（允许 `unpack x as x: ...` 遮蔽同名外层变量）。
    let mut scrut_regs: Vec<VReg> = Vec::with_capacity(bindings.len());
    for binding in bindings {
        match lower_expr(stack, prog, &binding.scrutinee, false)? {
            FlowState::Active(r) => scrut_regs.push(r),
            FlowState::Terminated => return Ok(FlowState::Terminated),
        }
    }

    let has_else = else_branch.is_some();
    let (fail_bb, fail_msg_reg) = if has_else {
        let (bb, _) = stack.current_mut().new_block(0);
        (bb, None)
    } else {
        let (bb, params) = stack.current_mut().new_block(1);
        (bb, Some(params[0]))
    };
    let (merge_bb, merge_params) = stack.current_mut().new_block(1);
    let merge_reg = merge_params[0];

    let outer_consts = stack.current_mut().const_param_names.clone();
    let in_loop = !stack.current_mut().loop_scope_bases.is_empty();
    stack.current_mut().branch_depth += 1;
    stack.current_mut().push_lexical_scope();

    let mut bound_dtypes: HashMap<String, LocalSlot> = HashMap::new();
    let mut bound_devices: HashMap<String, LocalSlot> = HashMap::new();
    let mut bound_shapes: HashMap<String, LocalSlot> = HashMap::new();
    let mut bound_dims: HashMap<String, LocalSlot> = HashMap::new();
    let mut pending_tensors: Vec<(String, VReg)> = Vec::with_capacity(bindings.len());

    let mut any_guard_emitted = false;

    for (binding, t_reg) in bindings.iter().zip(scrut_regs) {
        // 运行期类型确认：必须是 Tensor 值。
        let tensor_tag = stack
            .current_mut()
            .emit_const(ControlConst::String("tensor".to_string()));
        let is_t = stack.current_mut().alloc_reg();
        stack.current_mut().emit(ControlInst::Call {
            dst: is_t,
            target: CalleeTarget::Builtin(BuiltinFnId::IsInstance),
            args: vec![t_reg, tensor_tag],
            named_args: Vec::new(),
        });
        emit_guard(
            stack,
            is_t,
            fail_bb,
            has_else,
            format!(
                "unpack failed: binding '{}' expected a Tensor value",
                binding.var
            ),
        );
        any_guard_emitted = true;

        if let Type::Tensor {
            dtype,
            shape,
            device,
        } = binding.target_type.to_type()
        {
            // (a) DType 检查 / 绑定
            if let Some(concrete_dt) = dtype.as_dtype() {
                let dt_reg = emit_tensor_method0(stack, prog, t_reg, "dtype");
                let exp_reg = stack
                    .current_mut()
                    .emit_const(ControlConst::String(concrete_dt.short_name().to_string()));
                let ok = emit_eq(stack, dt_reg, exp_reg);
                emit_guard(
                    stack,
                    ok,
                    fail_bb,
                    has_else,
                    format!(
                        "unpack failed: binding '{}' expected dtype '{}'",
                        binding.var,
                        concrete_dt.short_name()
                    ),
                );
            } else {
                let dtype_var_name = match dtype.as_ref() {
                    Type::TypeVar(TypeVarId::Rigid(name)) if name != "_" => Some(name.as_str()),
                    Type::Concrete { name, generics, .. }
                        if generics.is_empty() && !Type::is_builtin_type_name(name) =>
                    {
                        Some(name.as_str())
                    }
                    _ => None,
                };
                if let Some(name) = dtype_var_name {
                    let dt_reg = emit_tensor_method0(stack, prog, t_reg, "dtype");
                    if let Some(&slot) = bound_dtypes.get(name) {
                        let exp_reg = stack.current_mut().alloc_reg();
                        stack
                            .current_mut()
                            .emit(ControlInst::LoadLocal(exp_reg, slot));
                        let ok = emit_eq(stack, dt_reg, exp_reg);
                        emit_guard(
                            stack,
                            ok,
                            fail_bb,
                            has_else,
                            format!(
                                "unpack failed: binding '{}' dtype does not match bound dtype variable '{name}'",
                                binding.var
                            ),
                        );
                    } else {
                        let slot = bind_unpack_local(stack, prog, name, dt_reg, in_loop);
                        bound_dtypes.insert(name.to_string(), slot);
                    }
                }
            }

            // (b) Device 检查 / 绑定
            match device {
                DeviceType::Concrete(dev) => {
                    let dev_reg = emit_tensor_method0(stack, prog, t_reg, "device");
                    let exp_reg = stack
                        .current_mut()
                        .emit_const(ControlConst::String(dev.to_string()));
                    let ok = emit_eq(stack, dev_reg, exp_reg);
                    emit_guard(
                        stack,
                        ok,
                        fail_bb,
                        has_else,
                        format!(
                            "unpack failed: binding '{}' expected device '{dev}'",
                            binding.var
                        ),
                    );
                }
                DeviceType::Var(TypeVarId::Rigid(name)) if name != "_" => {
                    let dev_reg = emit_tensor_method0(stack, prog, t_reg, "device");
                    if let Some(&slot) = bound_devices.get(name) {
                        let exp_reg = stack.current_mut().alloc_reg();
                        stack
                            .current_mut()
                            .emit(ControlInst::LoadLocal(exp_reg, slot));
                        let ok = emit_eq(stack, dev_reg, exp_reg);
                        emit_guard(
                            stack,
                            ok,
                            fail_bb,
                            has_else,
                            format!(
                                "unpack failed: binding '{}' device does not match bound device variable '{name}'",
                                binding.var
                            ),
                        );
                    } else {
                        let slot = bind_unpack_local(stack, prog, name, dev_reg, in_loop);
                        bound_devices.insert(name.clone(), slot);
                    }
                }
                _ => {}
            }

            // (c) Shape 检查 / 绑定
            match shape {
                ShapeType::Unranked(None) => {}
                ShapeType::Unranked(Some(TypeVarId::Rigid(name))) if name != "_" => {
                    let sh_reg = emit_tensor_method0(stack, prog, t_reg, "shape");
                    if let Some(&slot) = bound_shapes.get(name) {
                        let exp_reg = stack.current_mut().alloc_reg();
                        stack
                            .current_mut()
                            .emit(ControlInst::LoadLocal(exp_reg, slot));
                        let ok = emit_eq(stack, sh_reg, exp_reg);
                        emit_guard(
                            stack,
                            ok,
                            fail_bb,
                            has_else,
                            format!(
                                "unpack failed: binding '{}' shape does not match bound shape variable '{name}'",
                                binding.var
                            ),
                        );
                    } else {
                        let slot = bind_unpack_local(stack, prog, name, sh_reg, in_loop);
                        bound_shapes.insert(name.clone(), slot);
                    }
                }
                ShapeType::Ranked(dims) => {
                    let ndim_reg = emit_tensor_method0(stack, prog, t_reg, "ndim");
                    let exp_rank = stack
                        .current_mut()
                        .emit_const(ControlConst::Int(dims.len() as i64));
                    let rank_ok = emit_eq(stack, ndim_reg, exp_rank);
                    emit_guard(
                        stack,
                        rank_ok,
                        fail_bb,
                        has_else,
                        format!(
                            "unpack failed: binding '{}' expected rank {}",
                            binding.var,
                            dims.len()
                        ),
                    );

                    if dims
                        .iter()
                        .any(|d| !matches!(d, DimExpr::Symbolic(s) if s == "_"))
                    {
                        let sh_reg = emit_tensor_method0(stack, prog, t_reg, "shape");
                        for (axis, dim) in dims.iter().enumerate() {
                            if matches!(dim, DimExpr::Symbolic(s) if s == "_") {
                                continue;
                            }
                            let idx_reg = stack
                                .current_mut()
                                .emit_const(ControlConst::Int(axis as i64));
                            let actual_dim = stack.current_mut().alloc_reg();
                            stack
                                .current_mut()
                                .emit(ControlInst::Index(actual_dim, sh_reg, idx_reg));
                            match dim {
                                DimExpr::Known(n) => {
                                    let exp = stack
                                        .current_mut()
                                        .emit_const(ControlConst::Int(*n as i64));
                                    let ok = emit_eq(stack, actual_dim, exp);
                                    emit_guard(
                                        stack,
                                        ok,
                                        fail_bb,
                                        has_else,
                                        format!(
                                            "unpack failed: binding '{}' axis {axis} expected size {n}",
                                            binding.var
                                        ),
                                    );
                                }
                                DimExpr::Symbolic(name) => {
                                    if let Some(&slot) = bound_dims.get(name) {
                                        let exp = stack.current_mut().alloc_reg();
                                        stack.current_mut().emit(ControlInst::LoadLocal(exp, slot));
                                        let ok = emit_eq(stack, actual_dim, exp);
                                        emit_guard(
                                            stack,
                                            ok,
                                            fail_bb,
                                            has_else,
                                            format!(
                                                "unpack failed: binding '{}' axis {axis} does not match bound dimension '{name}'",
                                                binding.var
                                            ),
                                        );
                                    } else if outer_consts.contains(name) {
                                        let exp = stack.emit_read_var(prog, name);
                                        let ok = emit_eq(stack, actual_dim, exp);
                                        emit_guard(
                                            stack,
                                            ok,
                                            fail_bb,
                                            has_else,
                                            format!(
                                                "unpack failed: binding '{}' axis {axis} does not match const generic '{name}'",
                                                binding.var
                                            ),
                                        );
                                    } else {
                                        let slot = bind_unpack_local(
                                            stack, prog, name, actual_dim, in_loop,
                                        );
                                        bound_dims.insert(name.clone(), slot);
                                    }
                                }
                                DimExpr::BinOp(..) => {
                                    let ctx = DimEvalCtx {
                                        bound_dims: &bound_dims,
                                        outer_consts: &outer_consts,
                                        fail_bb,
                                        has_else,
                                        binding_var: &binding.var,
                                    };
                                    let exp = eval_dim_expr(stack, prog, dim, &ctx)?;
                                    let ok = emit_eq(stack, actual_dim, exp);
                                    emit_guard(
                                        stack,
                                        ok,
                                        fail_bb,
                                        has_else,
                                        format!(
                                            "unpack failed: binding '{}' axis {axis} does not match dimension expression '{dim}'",
                                            binding.var
                                        ),
                                    );
                                }
                                DimExpr::Var(_) => {}
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        pending_tensors.push((binding.var.clone(), t_reg));
    }

    // 2) 所有绑定校验通过后统一写入张量局部槽（确保绑定顺序不影响外层 const 读取）。
    for (var, t_reg) in pending_tensors {
        bind_unpack_local(stack, prog, &var, t_reg, in_loop);
    }

    // 3) 降级 `in` 体并汇合到 `merge_bb`。
    let mut reached_merge = false;
    if let FlowState::Active(body_reg) = super::stmt::lower_stmt(stack, prog, body, in_tail)? {
        reached_merge = true;
        stack.current_mut().terminate(ControlTerminator::Jump {
            target: merge_bb,
            args: vec![body_reg],
        });
    }
    stack.current_mut().pop_lexical_scope();

    // 4) 降级 `fail_bb`（有 `else` 走回退分支，无 `else` 调用 `assert(false, msg)`）。
    stack.current_mut().switch_to(fail_bb);
    if !any_guard_emitted {
        let nil_r = stack.current_mut().emit_nil();
        reached_merge = true;
        stack.current_mut().terminate(ControlTerminator::Jump {
            target: merge_bb,
            args: vec![nil_r],
        });
    } else if let Some(else_stmt) = else_branch {
        if let FlowState::Active(else_reg) =
            super::stmt::lower_stmt(stack, prog, else_stmt, in_tail)?
        {
            reached_merge = true;
            stack.current_mut().terminate(ControlTerminator::Jump {
                target: merge_bb,
                args: vec![else_reg],
            });
        }
    } else {
        let msg_reg = fail_msg_reg.expect("fail_bb carries message param when else is absent");
        let false_reg = stack.current_mut().emit_const(ControlConst::Bool(false));
        let dst = stack.current_mut().alloc_reg();
        stack.current_mut().emit(ControlInst::Call {
            dst,
            target: CalleeTarget::Builtin(BuiltinFnId::Assert),
            args: vec![false_reg, msg_reg],
            named_args: Vec::new(),
        });
        let nil_r = stack.current_mut().emit_nil();
        reached_merge = true;
        stack.current_mut().terminate(ControlTerminator::Jump {
            target: merge_bb,
            args: vec![nil_r],
        });
    }

    stack.current_mut().branch_depth -= 1;

    if !reached_merge {
        return Ok(FlowState::Terminated);
    }

    stack.current_mut().switch_to(merge_bb);
    Ok(FlowState::Active(merge_reg))
}
