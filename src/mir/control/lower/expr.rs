//! 表达式降低：表达式的 HIR 变体到 Control SSA 指令的映射。
//!
//! 二元、短路、管道、方法调用链走显式堆栈的迭代实现（任意深度不爆线程栈），
//! 其余表达式逐变体降低；调用目标解析、if、match、spawn、select、effects 按现有
//! HIR 语义处理。

use crate::common::BinaryOp;
use crate::common::results::{ConstantValue, MethodMember, TensorLoweringOperation};
use crate::common::types::Type;
use crate::hir::{
    HirBuiltinOp, HirCallee, HirExpr, HirExprKind, HirMatchArm, HirSelectArm, HirSliceAxis,
    HirSpawnTarget, HirStmt,
};
use crate::mir::control::error::{LoweringError, LoweringResult};
use crate::mir::control::ir::{
    BlockId, BuiltinFnId, CalleeTarget, ControlConst, ControlInst, ControlSelectArm,
    ControlSliceAxis, ControlSpawnTarget, ControlTerminator, FunctionKind, SymbolId, UnaryOp, VReg,
};

use super::analysis::{scan_max_handler_arg, uses_identifier};
use super::function_kind::expr_function_kind;
use super::pattern::compile_pattern;
use super::state::{
    ChildBody, FlowState, ProgramLowerer, ScopeStack, VarBinding, constant_to_const,
    module_object_by_name,
};
use super::validate::missing_conclusion;

/// 依据返回值类型做统一调度：链式构造走迭代实现，其余逐变体降低。
pub(super) fn lower_expr(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    expr: &HirExpr,
    in_tail: bool,
) -> LoweringResult<FlowState> {
    if matches!(
        &expr.kind,
        HirExprKind::Binary { .. }
            | HirExprKind::Or { .. }
            | HirExprKind::And { .. }
            | HirExprKind::Pipe { .. }
            | HirExprKind::MethodCall { .. }
            | HirExprKind::Field { .. }
    ) || matches!(
        &expr.kind,
        HirExprKind::Call {
            callee: HirCallee::Builtin(HirBuiltinOp::Neg | HirBuiltinOp::Not),
            args,
            named_args,
        } if args.len() == 1 && named_args.is_empty()
    ) {
        return lower_expr_chain(stack, prog, expr);
    }
    lower_expr_single(stack, prog, expr, in_tail)
}

/// 用显式堆栈迭代降低 Binary / Or / And / Pipe / MethodCall / Field 链，
/// 任意深度的运算符或一元链都不会溢出 OS 线程栈。
fn lower_expr_chain(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    root: &HirExpr,
) -> LoweringResult<FlowState> {
    use crate::common::builtins::BuiltinKind;

    enum ChainTask<'a> {
        Eval(&'a HirExpr),
        EmitUnary {
            op: UnaryOp,
        },
        EmitBinary {
            op: BinaryOp,
            tensor_operation: Option<TensorLoweringOperation>,
        },
        EmitValueCall,
        EmitModuleCall {
            kind: BuiltinKind,
            method: SymbolId,
            arg_count: usize,
            named_keys: Vec<&'a str>,
        },
        EmitMethodCall {
            method: &'a str,
            method_sym: Option<SymbolId>,
            arg_count: usize,
            named_keys: Vec<&'a str>,
            receiver_ty: Option<Type>,
            member: Option<MethodMember>,
            numeric_plan: Option<crate::common::CastPlan>,
            builtin_numeric_conversion: bool,
            tensor_method: Option<String>,
        },
        StartShortCircuit {
            right: &'a HirExpr,
            is_or: bool,
            prev_vals_len: usize,
        },
        EndShortCircuit {
            merge_bb: BlockId,
            merge_reg: VReg,
            prev_vals_len: usize,
        },
    }

    fn unwind_terminated(
        tasks: &mut Vec<ChainTask<'_>>,
        vals: &mut Vec<VReg>,
        stack: &mut ScopeStack,
    ) -> bool {
        while let Some(task) = tasks.pop() {
            if let ChainTask::EndShortCircuit {
                merge_bb,
                merge_reg,
                prev_vals_len,
            } = task
            {
                vals.truncate(prev_vals_len);
                vals.push(merge_reg);
                stack.current_mut().switch_to(merge_bb);
                return true;
            }
        }
        false
    }

    /// 把语法糖方法调用（模块对象或普通方法）压入迭代任务栈。
    fn push_method_call<'a>(
        tasks: &mut Vec<ChainTask<'a>>,
        prog: &mut ProgramLowerer<'_>,
        call: &HirExpr,
        receiver: &'a HirExpr,
        method: &'a str,
        args: &'a [HirExpr],
        named_args: &'a [(String, HirExpr)],
    ) -> LoweringResult<()> {
        let named_keys: Vec<&str> = named_args.iter().map(|(k, _)| k.as_str()).collect();
        let field_syntax = matches!(call.kind, HirExprKind::Field { .. });
        let resolution = prog.results.method_resolution(call.id());
        let resolved_method_sym = prog
            .results
            .trait_resolution(call.id())
            .map(|tr| tr.method)
            .or_else(|| resolution.map(|resolved| resolved.method));
        if !field_syntax
            && let Some(Type::BuiltinModule(module)) =
                resolution.map(|resolved| prog.results.resolve_type(resolved.receiver))
        {
            let kind = module_object_by_name(module).ok_or_else(|| {
                LoweringError::Other(format!(
                    "internal error: lowering cannot map checked module receiver '{module}' at node #{}",
                    call.id().get()
                ))
            })?;
            let method_sym = resolved_method_sym.unwrap_or_else(|| prog.intern(method));
            tasks.push(ChainTask::EmitModuleCall {
                kind,
                method: method_sym,
                arg_count: args.len(),
                named_keys,
            });
            for (_, value) in named_args.iter().rev() {
                tasks.push(ChainTask::Eval(value));
            }
            for arg in args.iter().rev() {
                tasks.push(ChainTask::Eval(arg));
            }
        } else {
            tasks.push(ChainTask::EmitMethodCall {
                method,
                method_sym: resolved_method_sym,
                arg_count: args.len(),
                named_keys,
                receiver_ty: resolution
                    .map(|resolved| prog.results.resolve_type(resolved.receiver).clone()),
                member: resolution.map(|resolved| resolved.member),
                numeric_plan: prog
                    .results
                    .cast_conclusion(call.id())
                    .and_then(|cast| cast.plan),
                builtin_numeric_conversion: resolution.is_some_and(|resolved| {
                    resolved.owner == crate::common::results::MethodOwner::External
                        && crate::common::numeric_cast::is_numeric_scalar_receiver(
                            prog.results.resolve_type(resolved.receiver),
                        )
                }),
                tensor_method: prog
                    .results
                    .tensor_lowering_plan(call.id())
                    .and_then(|plan| match &plan.operation {
                        TensorLoweringOperation::Method { method } => Some(method.clone()),
                        _ => None,
                    }),
            });
            for (_, value) in named_args.iter().rev() {
                tasks.push(ChainTask::Eval(value));
            }
            for arg in args.iter().rev() {
                tasks.push(ChainTask::Eval(arg));
            }
            tasks.push(ChainTask::Eval(receiver));
        }
        Ok(())
    }

    let mut tasks = vec![ChainTask::Eval(root)];
    let mut vals: Vec<VReg> = Vec::new();

    while let Some(task) = tasks.pop() {
        match task {
            ChainTask::Eval(expr) => {
                prog.validate_expr(expr)?;
                match &expr.kind {
                    HirExprKind::Call {
                        callee: HirCallee::Builtin(HirBuiltinOp::Neg),
                        args,
                        named_args,
                    } if args.len() == 1 && named_args.is_empty() => {
                        tasks.push(ChainTask::EmitUnary { op: UnaryOp::Neg });
                        tasks.push(ChainTask::Eval(&args[0]));
                    }
                    HirExprKind::Call {
                        callee: HirCallee::Builtin(HirBuiltinOp::Not),
                        args,
                        named_args,
                    } if args.len() == 1 && named_args.is_empty() => {
                        tasks.push(ChainTask::EmitUnary { op: UnaryOp::Not });
                        tasks.push(ChainTask::Eval(&args[0]));
                    }
                    HirExprKind::Binary { left, op, right } => {
                        let tensor_operation = prog
                            .results
                            .tensor_lowering_plan(expr.id())
                            .map(|plan| plan.operation.clone());
                        tasks.push(ChainTask::EmitBinary {
                            op: *op,
                            tensor_operation,
                        });
                        tasks.push(ChainTask::Eval(right));
                        tasks.push(ChainTask::Eval(left));
                    }
                    HirExprKind::Pipe { left, right } => {
                        tasks.push(ChainTask::EmitValueCall);
                        tasks.push(ChainTask::Eval(right));
                        tasks.push(ChainTask::Eval(left));
                    }
                    HirExprKind::Or { left, right } => {
                        tasks.push(ChainTask::StartShortCircuit {
                            right,
                            is_or: true,
                            prev_vals_len: vals.len(),
                        });
                        tasks.push(ChainTask::Eval(left));
                    }
                    HirExprKind::And { left, right } => {
                        tasks.push(ChainTask::StartShortCircuit {
                            right,
                            is_or: false,
                            prev_vals_len: vals.len(),
                        });
                        tasks.push(ChainTask::Eval(left));
                    }
                    HirExprKind::MethodCall {
                        receiver,
                        method,
                        args,
                        named_args,
                    } => {
                        push_method_call(
                            &mut tasks, prog, expr, receiver, method, args, named_args,
                        )?;
                    }
                    HirExprKind::Field { object, field } => {
                        push_method_call(&mut tasks, prog, expr, object, field, &[], &[])?;
                    }
                    _ => match lower_expr_single(stack, prog, expr, false)? {
                        FlowState::Active(r) => vals.push(r),
                        FlowState::Terminated => {
                            if !unwind_terminated(&mut tasks, &mut vals, stack) {
                                return Ok(FlowState::Terminated);
                            }
                        }
                    },
                }
            }
            ChainTask::EmitUnary { op } => {
                let src = vals.pop().expect("unary arg reg present");
                let dst = stack.current_mut().alloc_reg();
                stack.current_mut().emit(ControlInst::Unary(dst, op, src));
                vals.push(dst);
            }
            ChainTask::EmitBinary {
                op,
                tensor_operation,
            } => {
                let op = match tensor_operation {
                    Some(TensorLoweringOperation::Binary { op }) => op,
                    _ => op,
                };
                let rhs = vals.pop().expect("rhs reg present");
                let lhs = vals.pop().expect("lhs reg present");
                let dst = stack.current_mut().alloc_reg();
                stack
                    .current_mut()
                    .emit(ControlInst::Binary(dst, lhs, op, rhs));
                vals.push(dst);
            }
            ChainTask::EmitValueCall => {
                let rhs = vals.pop().expect("pipe rhs reg present");
                let lhs = vals.pop().expect("pipe lhs reg present");
                let dst = stack.current_mut().alloc_reg();
                stack.current_mut().emit(ControlInst::Call {
                    dst,
                    target: CalleeTarget::Value(rhs),
                    args: vec![lhs],
                    named_args: Vec::new(),
                });
                vals.push(dst);
            }
            ChainTask::EmitModuleCall {
                kind,
                method,
                arg_count,
                named_keys,
            } => {
                let named_start = vals.len() - named_keys.len();
                let named_vals: Vec<VReg> = vals.drain(named_start..).collect();
                let named_args: Vec<(SymbolId, VReg)> = named_keys
                    .into_iter()
                    .zip(named_vals)
                    .map(|(k, r)| (prog.intern(k), r))
                    .collect();
                let start = vals.len() - arg_count;
                let arg_regs: Vec<VReg> = vals.drain(start..).collect();
                let dst = stack.current_mut().alloc_reg();
                stack.current_mut().emit(ControlInst::ModuleCall {
                    dst,
                    module: kind,
                    method,
                    args: arg_regs,
                    named_args,
                });
                vals.push(dst);
            }
            ChainTask::EmitMethodCall {
                method,
                method_sym,
                arg_count,
                named_keys,
                receiver_ty,
                member,
                numeric_plan,
                builtin_numeric_conversion,
                tensor_method,
            } => {
                let method = tensor_method.as_deref().unwrap_or(method);
                let named_start = vals.len() - named_keys.len();
                let named_vals: Vec<VReg> = vals.drain(named_start..).collect();
                let mut named_args: Vec<(SymbolId, VReg)> = named_keys
                    .into_iter()
                    .zip(named_vals)
                    .map(|(k, r)| (prog.intern(k), r))
                    .collect();
                let start = vals.len() - arg_count;
                let mut arg_regs: Vec<VReg> = vals.drain(start..).collect();
                let recv_reg = vals.pop().expect("method receiver reg present");
                let dst = stack.current_mut().alloc_reg();
                normalize_numeric_conversion_args(
                    stack,
                    method,
                    numeric_plan,
                    builtin_numeric_conversion,
                    &mut arg_regs,
                    &mut named_args,
                );
                let method = numeric_method_name(numeric_plan, method);
                let method_sym = match method_sym {
                    Some(sym) if prog.symbols.resolve(sym) == method => sym,
                    _ => prog.intern(method),
                };
                let resolved_struct = match receiver_ty {
                    Some(Type::Concrete { name, .. }) => Some(name),
                    _ => None,
                };
                let field_layout =
                    field_projection_layout(prog, resolved_struct.as_deref(), method);
                if member == Some(MethodMember::Field)
                    && arg_regs.is_empty()
                    && named_args.is_empty()
                {
                    if let Some((_, Some(nested))) = &field_layout
                        && prog.struct_fields.contains_key(nested)
                    {
                        stack
                            .current_mut()
                            .reg_struct_ty
                            .insert(dst, nested.clone());
                    }
                    stack.current_mut().emit(ControlInst::ProjectField {
                        dst,
                        receiver: recv_reg,
                        field: method_sym,
                        slot: field_layout.map(|(slot, _)| slot),
                    });
                } else {
                    stack.current_mut().emit(ControlInst::MethodCall {
                        dst,
                        receiver: recv_reg,
                        method: method_sym,
                        args: arg_regs,
                        named_args,
                    });
                }
                vals.push(dst);
            }
            ChainTask::StartShortCircuit {
                right,
                is_or,
                prev_vals_len,
            } => {
                let lv = vals.pop().expect("short-circuit lhs reg present");
                let lb = stack.current_mut().alloc_reg();
                stack
                    .current_mut()
                    .emit(ControlInst::Unary(lb, UnaryOp::Truthy, lv));
                let (rhs_bb, _) = stack.current_mut().new_block(0);
                let (merge_bb, merge_params) = stack.current_mut().new_block(1);
                let merge_reg = merge_params[0];
                if is_or {
                    stack.current_mut().terminate(ControlTerminator::Branch {
                        cond: lb,
                        then_bb: merge_bb,
                        then_args: vec![lb],
                        else_bb: rhs_bb,
                        else_args: Vec::new(),
                    });
                } else {
                    stack.current_mut().terminate(ControlTerminator::Branch {
                        cond: lb,
                        then_bb: rhs_bb,
                        then_args: Vec::new(),
                        else_bb: merge_bb,
                        else_args: vec![lb],
                    });
                }
                stack.current_mut().switch_to(rhs_bb);
                tasks.push(ChainTask::EndShortCircuit {
                    merge_bb,
                    merge_reg,
                    prev_vals_len,
                });
                tasks.push(ChainTask::Eval(right));
            }
            ChainTask::EndShortCircuit {
                merge_bb,
                merge_reg,
                ..
            } => {
                let rv = vals.pop().expect("short-circuit rhs reg present");
                let rb = stack.current_mut().alloc_reg();
                stack
                    .current_mut()
                    .emit(ControlInst::Unary(rb, UnaryOp::Truthy, rv));
                stack.current_mut().terminate(ControlTerminator::Jump {
                    target: merge_bb,
                    args: vec![rb],
                });
                stack.current_mut().switch_to(merge_bb);
                vals.push(merge_reg);
            }
        }
    }

    Ok(vals
        .pop()
        .map(FlowState::Active)
        .unwrap_or(FlowState::Terminated))
}

/// 逐变体降低单个表达式（链式构造已在 lower_expr 分流，不在此处理）。
fn lower_expr_single(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    expr: &HirExpr,
    in_tail: bool,
) -> LoweringResult<FlowState> {
    prog.validate_expr(expr)?;
    match &expr.kind {
        HirExprKind::Literal(_) => {
            let conclusion = prog
                .results
                .constant_conclusion(expr.id())
                .ok_or_else(|| missing_conclusion(expr, "constant_conclusions", "literal value"))?;
            Ok(FlowState::Active(
                stack
                    .current_mut()
                    .emit_const(constant_to_const(&conclusion.value)?),
            ))
        }

        HirExprKind::Variable(name) => Ok(FlowState::Active(stack.emit_read_var(prog, name))),

        HirExprKind::Binary { .. }
        | HirExprKind::Or { .. }
        | HirExprKind::And { .. }
        | HirExprKind::Pipe { .. }
        | HirExprKind::MethodCall { .. }
        | HirExprKind::Field { .. } => unreachable!("routed via lower_expr_chain"),

        HirExprKind::Index { object, index } => {
            let obj = match lower_expr(stack, prog, object, false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            };
            let tuple_index = match prog
                .results
                .expr_type_id(object.id())
                .map(|ty_id| prog.results.resolve_type(ty_id))
            {
                Some(Type::Tuple(elements)) => match prog
                    .results
                    .constant_conclusion(index.id())
                    .map(|conclusion| &conclusion.value)
                {
                    Some(ConstantValue::Int(i)) if *i >= 0 && (*i as usize) < elements.len() => {
                        Some(*i as usize)
                    }
                    _ => None,
                },
                _ => None,
            };
            if let Some(index) = tuple_index {
                let dst = stack.current_mut().alloc_reg();
                stack
                    .current_mut()
                    .emit(ControlInst::TupleProj(dst, obj, index));
                return Ok(FlowState::Active(dst));
            }
            let idx = match lower_expr(stack, prog, index, false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            };
            let dst = stack.current_mut().alloc_reg();
            stack.current_mut().emit(ControlInst::Index(dst, obj, idx));
            Ok(FlowState::Active(dst))
        }

        HirExprKind::List(items) => {
            let mut regs = Vec::with_capacity(items.len());
            for item in items {
                match lower_expr(stack, prog, item, false)? {
                    FlowState::Active(r) => regs.push(r),
                    FlowState::Terminated => return Ok(FlowState::Terminated),
                }
            }
            let dst = stack.current_mut().alloc_reg();
            stack.current_mut().emit(ControlInst::ListLit(dst, regs));
            Ok(FlowState::Active(dst))
        }

        HirExprKind::Dict(entries) => {
            let mut pairs = Vec::with_capacity(entries.len());
            for (key, value) in entries {
                let key_sym = dict_key_symbol(prog, key)?;
                let vr = match lower_expr(stack, prog, value, false)? {
                    FlowState::Active(r) => r,
                    FlowState::Terminated => return Ok(FlowState::Terminated),
                };
                pairs.push((key_sym, vr));
            }
            let dst = stack.current_mut().alloc_reg();
            stack.current_mut().emit(ControlInst::DictLit(dst, pairs));
            Ok(FlowState::Active(dst))
        }

        HirExprKind::DynTrait { expr: inner, .. } => {
            let src = match lower_expr(stack, prog, inner, false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            };
            let cast = prog
                .results
                .cast_conclusion(expr.id())
                .ok_or_else(|| missing_conclusion(expr, "cast_conclusions", "dyn trait cast"))?;
            let Type::TraitObject {
                trait_name,
                generics,
            } = prog.results.resolve_type(cast.target)
            else {
                return Err(LoweringError::Other(format!(
                    "internal error: lowering expected a trait-object cast target at node #{}",
                    expr.id().get()
                )));
            };
            let dst = stack.current_mut().alloc_reg();
            let tsym = prog.intern(trait_name);
            let gen_strs = generics.iter().map(|ty| ty.name().to_string()).collect();
            stack.current_mut().emit(ControlInst::MakeDynTrait {
                dst,
                src,
                trait_name: tsym,
                generics: gen_strs,
            });
            Ok(FlowState::Active(dst))
        }

        HirExprKind::NumericCast { expr: inner, .. } => {
            let src = match lower_expr(stack, prog, inner, false)? {
                FlowState::Active(reg) => reg,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            };
            let cast = prog
                .results
                .cast_conclusion(expr.id())
                .ok_or_else(|| missing_conclusion(expr, "cast_conclusions", "numeric cast"))?;
            let plan = cast
                .plan
                .ok_or_else(|| missing_conclusion(expr, "cast_conclusions", "numeric CastPlan"))?;
            if let Some(constant) = prog.results.constant_conclusion(expr.id()) {
                let expected_ty_id = prog.results.expr_type_id(expr.id()).ok_or_else(|| {
                    missing_conclusion(expr, "expr_types", "folded numeric cast type")
                })?;
                if constant.ty != expected_ty_id {
                    return Err(LoweringError::Other(format!(
                        "internal error: folded numeric cast type '{}' mismatch '{}' at node #{}",
                        prog.results.resolve_type(constant.ty).name(),
                        prog.results.resolve_type(expected_ty_id).name(),
                        expr.id().get()
                    )));
                }
                let value = stack
                    .current_mut()
                    .emit_const(constant_to_const(&constant.value)?);
                let dst = if plan.is_checked() {
                    let dst = stack.current_mut().alloc_reg();
                    stack.current_mut().emit(ControlInst::Call {
                        dst,
                        target: CalleeTarget::Builtin(BuiltinFnId::Ok),
                        args: vec![value],
                        named_args: Vec::new(),
                    });
                    dst
                } else {
                    value
                };
                return Ok(FlowState::Active(dst));
            }
            let crate::common::CastPlan::As {
                source,
                target,
                checked,
            } = plan
            else {
                return Err(LoweringError::Other(format!(
                    "internal error: numeric 'as' node #{} has a non-As CastPlan",
                    expr.id().get()
                )));
            };
            if source == target && !checked {
                let dst = stack.current_mut().alloc_reg();
                stack.current_mut().emit(ControlInst::Copy(dst, src));
                return Ok(FlowState::Active(dst));
            }
            let target_name = stack
                .current_mut()
                .emit_const(ControlConst::String(target.short_name().to_string()));
            let method = if checked {
                "__checked_numeric_cast"
            } else {
                "__total_numeric_cast"
            };
            let dst = stack.current_mut().alloc_reg();
            stack.current_mut().emit(ControlInst::MethodCall {
                dst,
                receiver: src,
                method: prog.intern(method),
                args: vec![target_name],
                named_args: Vec::new(),
            });
            Ok(FlowState::Active(dst))
        }

        HirExprKind::Quasiquote { .. } => Err(LoweringError::Parse(
            "runtime quasiquote is not supported; quasiquote templates are compile-time macro data"
                .to_string(),
        )),

        HirExprKind::Call {
            callee,
            args,
            named_args,
        } => lower_call(stack, prog, expr, callee, args, named_args, in_tail),

        HirExprKind::Closure { params, body, .. } => {
            let kind = expr_function_kind(expr)?;
            let (fn_id, captures) = stack
                .lower_child_fn_with_params(prog, None, kind, None, params, body, None, true)?;
            let dst = stack.current_mut().alloc_reg();
            stack.current_mut().emit(ControlInst::MakeClosure {
                dst,
                fn_id,
                captures,
            });
            Ok(FlowState::Active(dst))
        }

        HirExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => lower_if(
            stack,
            prog,
            cond,
            then_branch,
            else_branch.as_deref(),
            in_tail,
        ),

        HirExprKind::Match { scrutinee, arms } => {
            lower_match(stack, prog, scrutinee, arms, in_tail)
        }

        HirExprKind::Perform { effect, args } => {
            let mut arg_regs = Vec::with_capacity(args.len());
            for a in args {
                match lower_expr(stack, prog, a, false)? {
                    FlowState::Active(r) => arg_regs.push(r),
                    FlowState::Terminated => return Ok(FlowState::Terminated),
                }
            }
            let esym = prog.intern(effect);
            let (resume_bb, params) = stack.current_mut().new_block(1);
            stack.current_mut().terminate(ControlTerminator::Perform {
                effect: esym,
                args: arg_regs,
                resume_bb,
            });
            stack.current_mut().switch_to(resume_bb);
            Ok(FlowState::Active(params[0]))
        }

        HirExprKind::Handle {
            effect,
            body,
            handler,
            k_param,
        } => {
            let kind = expr_function_kind(expr)?;
            let (body_fn, body_captures) =
                stack.lower_child_fn(prog, None, kind, None, &[], body, None, true)?;
            let arg_count = scan_max_handler_arg(handler);
            let auto_resume = !uses_identifier(&ChildBody::Stmt(handler), k_param);
            let (handler_fn, handler_captures) = stack.lower_child_fn(
                prog,
                None,
                FunctionKind::HandleHandler,
                None,
                &[],
                handler,
                Some((k_param, arg_count)),
                true,
            )?;
            let esym = prog.intern(effect);
            let dst = stack.current_mut().alloc_reg();
            stack.current_mut().emit(ControlInst::Handle {
                dst,
                effect: esym,
                body_fn,
                body_captures,
                handler_fn,
                handler_captures,
                auto_resume,
            });
            Ok(FlowState::Active(dst))
        }

        HirExprKind::TensorSlice { target, axes } => {
            let tgt_reg = match lower_expr(stack, prog, target, false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            };
            let mut compiled_axes = Vec::with_capacity(axes.len());
            for ax in axes {
                let c_ax = match ax {
                    HirSliceAxis::Index(e) => match lower_expr(stack, prog, e, false)? {
                        FlowState::Active(r) => ControlSliceAxis::Index(r),
                        FlowState::Terminated => return Ok(FlowState::Terminated),
                    },
                    HirSliceAxis::Range { start, stop, step } => {
                        let s_r = if let Some(e) = start {
                            match lower_expr(stack, prog, e, false)? {
                                FlowState::Active(r) => Some(r),
                                FlowState::Terminated => return Ok(FlowState::Terminated),
                            }
                        } else {
                            None
                        };
                        let e_r = if let Some(e) = stop {
                            match lower_expr(stack, prog, e, false)? {
                                FlowState::Active(r) => Some(r),
                                FlowState::Terminated => return Ok(FlowState::Terminated),
                            }
                        } else {
                            None
                        };
                        let st_r = if let Some(e) = step {
                            match lower_expr(stack, prog, e, false)? {
                                FlowState::Active(r) => Some(r),
                                FlowState::Terminated => return Ok(FlowState::Terminated),
                            }
                        } else {
                            None
                        };
                        ControlSliceAxis::Range {
                            start: s_r,
                            stop: e_r,
                            step: st_r,
                        }
                    }
                    HirSliceAxis::Ellipsis => ControlSliceAxis::Ellipsis,
                    HirSliceAxis::NewAxis => ControlSliceAxis::NewAxis,
                };
                compiled_axes.push(c_ax);
            }
            let dst = stack.current_mut().alloc_reg();
            stack.current_mut().emit(ControlInst::TensorSlice {
                dst,
                target: tgt_reg,
                axes: compiled_axes,
            });
            Ok(FlowState::Active(dst))
        }

        HirExprKind::Try { expr: inner } => {
            let src_reg = match lower_expr(stack, prog, inner, false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            };
            let is_ok = stack.current_mut().alloc_reg();
            stack
                .current_mut()
                .emit(ControlInst::TryProbe(is_ok, src_reg));
            let (ok_bb, _) = stack.current_mut().new_block(0);
            let (err_bb, _) = stack.current_mut().new_block(0);
            stack.current_mut().terminate(ControlTerminator::Branch {
                cond: is_ok,
                then_bb: ok_bb,
                then_args: Vec::new(),
                else_bb: err_bb,
                else_args: Vec::new(),
            });
            stack.current_mut().switch_to(err_bb);
            stack
                .current_mut()
                .terminate(ControlTerminator::Return(Some(src_reg)));
            stack.current_mut().switch_to(ok_bb);
            let val_reg = stack.current_mut().alloc_reg();
            stack
                .current_mut()
                .emit(ControlInst::TryUnwrap(val_reg, src_reg));
            Ok(FlowState::Active(val_reg))
        }

        HirExprKind::Unpack {
            bindings,
            body,
            else_branch,
        } => super::unpack::lower_unpack(
            stack,
            prog,
            bindings,
            body,
            else_branch.as_deref(),
            in_tail,
        ),

        HirExprKind::Block(stmt) => super::stmt::lower_stmt(stack, prog, stmt, in_tail),

        HirExprKind::Spawn { target } => lower_spawn(stack, prog, expr, target),

        HirExprKind::Tuple(items) => {
            let mut regs = Vec::with_capacity(items.len());
            for item in items {
                match lower_expr(stack, prog, item, false)? {
                    FlowState::Active(r) => regs.push(r),
                    FlowState::Terminated => return Ok(FlowState::Terminated),
                }
            }
            let dst = stack.current_mut().alloc_reg();
            stack.current_mut().emit(ControlInst::MakeTuple(dst, regs));
            Ok(FlowState::Active(dst))
        }
    }
}

/// 字典字面量键还原为静态符号：HIR 里键是表达式节点（早期实现里是名字/字符串）。
fn dict_key_symbol(prog: &mut ProgramLowerer<'_>, key: &HirExpr) -> LoweringResult<SymbolId> {
    match &key.kind {
        HirExprKind::Literal(crate::common::Literal::String(s, _)) => Ok(prog.intern(s)),
        HirExprKind::Variable(name) => Ok(prog.intern(name)),
        _ => Err(LoweringError::Parse(
            "字典字面量的键必须是标识符或字符串字面量".to_string(),
        )),
    }
}

enum ResolvedCallee {
    Target(CalleeTarget),
    NotOp,
    NegOp,
    AssertOp,
}

fn resolve_callee_target(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    callee: &HirCallee,
) -> LoweringResult<Option<ResolvedCallee>> {
    match callee {
        HirCallee::Evaluated(e) => {
            let creg = match lower_expr(stack, prog, e, false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(None),
            };
            Ok(Some(ResolvedCallee::Target(CalleeTarget::Value(creg))))
        }
        HirCallee::Name(name) | HirCallee::GenericName { name, .. } | HirCallee::Var(name) => {
            if let Some(binding) = stack.resolve_binding(prog, name, false) {
                match binding {
                    VarBinding::Global(g) => match prog.globals[g.0 as usize].kind {
                        crate::mir::control::ir::GlobalKind::Task(fn_id) => {
                            Ok(Some(ResolvedCallee::Target(CalleeTarget::Fn(fn_id))))
                        }
                        _ => {
                            let creg =
                                super::state::emit_load_binding(stack.current_mut(), prog, binding);
                            Ok(Some(ResolvedCallee::Target(CalleeTarget::Value(creg))))
                        }
                    },
                    _ => {
                        let creg =
                            super::state::emit_load_binding(stack.current_mut(), prog, binding);
                        Ok(Some(ResolvedCallee::Target(CalleeTarget::Value(creg))))
                    }
                }
            } else if let Some(bfn) = BuiltinFnId::from_name(name) {
                Ok(Some(ResolvedCallee::Target(CalleeTarget::Builtin(bfn))))
            } else {
                let sym = prog.intern(name);
                Ok(Some(ResolvedCallee::Target(CalleeTarget::DynGlobal(sym))))
            }
        }
        HirCallee::Builtin(op) => match op {
            HirBuiltinOp::Print => Ok(Some(ResolvedCallee::Target(CalleeTarget::Builtin(
                BuiltinFnId::Print,
            )))),
            HirBuiltinOp::Length => Ok(Some(ResolvedCallee::Target(CalleeTarget::Builtin(
                BuiltinFnId::Len,
            )))),
            HirBuiltinOp::Not => Ok(Some(ResolvedCallee::NotOp)),
            HirBuiltinOp::Neg => Ok(Some(ResolvedCallee::NegOp)),
            HirBuiltinOp::Assert => Ok(Some(ResolvedCallee::AssertOp)),
        },
        HirCallee::Method(..) => unreachable!("handled by caller"),
    }
}

fn lower_spawn(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    spawn: &HirExpr,
    target: &HirSpawnTarget,
) -> LoweringResult<FlowState> {
    prog.validate_spawn_target(spawn, target)?;
    let compiled_target = match target {
        HirSpawnTarget::MethodCall {
            receiver,
            method,
            args,
            named_args,
        } => {
            let recv_reg = match lower_expr(stack, prog, receiver, false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            };
            let mut arg_regs = Vec::with_capacity(args.len());
            for a in args {
                match lower_expr(stack, prog, a, false)? {
                    FlowState::Active(r) => arg_regs.push(r),
                    FlowState::Terminated => return Ok(FlowState::Terminated),
                }
            }
            let mut named_regs = Vec::with_capacity(named_args.len());
            for (k, v) in named_args {
                match lower_expr(stack, prog, v, false)? {
                    FlowState::Active(r) => named_regs.push((prog.intern(k), r)),
                    FlowState::Terminated => return Ok(FlowState::Terminated),
                }
            }
            let method_sym = match prog
                .results
                .trait_resolution(spawn.id())
                .map(|tr| tr.method)
                .or_else(|| {
                    prog.results
                        .method_resolution(spawn.id())
                        .map(|mr| mr.method)
                }) {
                Some(sym) if prog.symbols.resolve(sym) == method.as_str() => sym,
                _ => prog.intern(method),
            };
            ControlSpawnTarget::MethodCall {
                receiver: recv_reg,
                method: method_sym,
                args: arg_regs,
                named_args: named_regs,
            }
        }
        HirSpawnTarget::Call {
            callee,
            args,
            named_args,
        } => {
            if let HirCallee::Method(obj, method) = callee {
                let recv_reg = if args.is_empty() {
                    stack.emit_read_var(prog, obj)
                } else {
                    match lower_expr(stack, prog, &args[0], false)? {
                        FlowState::Active(r) => r,
                        FlowState::Terminated => return Ok(FlowState::Terminated),
                    }
                };
                let rest = if args.is_empty() { &[] } else { &args[1..] };
                let mut arg_regs = Vec::with_capacity(rest.len());
                for a in rest {
                    match lower_expr(stack, prog, a, false)? {
                        FlowState::Active(r) => arg_regs.push(r),
                        FlowState::Terminated => return Ok(FlowState::Terminated),
                    }
                }
                let mut named_regs = Vec::with_capacity(named_args.len());
                for (k, v) in named_args {
                    match lower_expr(stack, prog, v, false)? {
                        FlowState::Active(r) => named_regs.push((prog.intern(k), r)),
                        FlowState::Terminated => return Ok(FlowState::Terminated),
                    }
                }
                let method_sym = match prog
                    .results
                    .trait_resolution(spawn.id())
                    .map(|tr| tr.method)
                    .or_else(|| {
                        prog.results
                            .method_resolution(spawn.id())
                            .map(|mr| mr.method)
                    }) {
                    Some(sym) if prog.symbols.resolve(sym) == method.as_str() => sym,
                    _ => prog.intern(method),
                };
                ControlSpawnTarget::MethodCall {
                    receiver: recv_reg,
                    method: method_sym,
                    args: arg_regs,
                    named_args: named_regs,
                }
            } else {
                let Some(resolved) = resolve_callee_target(stack, prog, callee)? else {
                    return Ok(FlowState::Terminated);
                };
                let ResolvedCallee::Target(ct) = resolved else {
                    return Err(LoweringError::Runtime(
                        "spawn target must be a callable function or task".to_string(),
                    ));
                };
                let mut arg_regs = Vec::with_capacity(args.len());
                for a in args {
                    match lower_expr(stack, prog, a, false)? {
                        FlowState::Active(r) => arg_regs.push(r),
                        FlowState::Terminated => return Ok(FlowState::Terminated),
                    }
                }
                let mut named_regs = Vec::with_capacity(named_args.len());
                for (k, v) in named_args {
                    match lower_expr(stack, prog, v, false)? {
                        FlowState::Active(r) => named_regs.push((prog.intern(k), r)),
                        FlowState::Terminated => return Ok(FlowState::Terminated),
                    }
                }
                ControlSpawnTarget::Call {
                    target: ct,
                    args: arg_regs,
                    named_args: named_regs,
                }
            }
        }
        HirSpawnTarget::Expr(expr) => {
            let reg = match lower_expr(stack, prog, expr, false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            };
            ControlSpawnTarget::Callable(reg)
        }
    };
    let dst = stack.current_mut().alloc_reg();
    stack.current_mut().emit(ControlInst::Spawn {
        dst,
        target: compiled_target,
    });
    Ok(FlowState::Active(dst))
}

pub(super) fn lower_select(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    arms: &[HirSelectArm],
    kind: FunctionKind,
) -> LoweringResult<FlowState> {
    let mut compiled_arms = Vec::with_capacity(arms.len());
    for arm in arms {
        match arm {
            HirSelectArm::Recv {
                binding,
                channel,
                body,
            } => {
                let ch_reg = match lower_expr(stack, prog, channel, false)? {
                    FlowState::Active(r) => r,
                    FlowState::Terminated => return Ok(FlowState::Terminated),
                };
                let params: Vec<String> = binding.iter().cloned().collect();
                let (body_fn, captures) =
                    stack.lower_child_fn(prog, None, kind, None, &params, body, None, true)?;
                compiled_arms.push(ControlSelectArm::Recv {
                    channel: ch_reg,
                    has_binding: binding.is_some(),
                    body_fn,
                    captures,
                });
            }
            HirSelectArm::Send {
                channel,
                value,
                body,
            } => {
                let ch_reg = match lower_expr(stack, prog, channel, false)? {
                    FlowState::Active(r) => r,
                    FlowState::Terminated => return Ok(FlowState::Terminated),
                };
                let val_reg = match lower_expr(stack, prog, value, false)? {
                    FlowState::Active(r) => r,
                    FlowState::Terminated => return Ok(FlowState::Terminated),
                };
                let (body_fn, captures) =
                    stack.lower_child_fn(prog, None, kind, None, &[], body, None, true)?;
                compiled_arms.push(ControlSelectArm::Send {
                    channel: ch_reg,
                    value: val_reg,
                    body_fn,
                    captures,
                });
            }
            HirSelectArm::Timeout { ms, body } => {
                let ms_reg = match lower_expr(stack, prog, ms, false)? {
                    FlowState::Active(r) => r,
                    FlowState::Terminated => return Ok(FlowState::Terminated),
                };
                let (body_fn, captures) =
                    stack.lower_child_fn(prog, None, kind, None, &[], body, None, true)?;
                compiled_arms.push(ControlSelectArm::Timeout {
                    ms: ms_reg,
                    body_fn,
                    captures,
                });
            }
            HirSelectArm::Default { body } => {
                let (body_fn, captures) =
                    stack.lower_child_fn(prog, None, kind, None, &[], body, None, true)?;
                compiled_arms.push(ControlSelectArm::Default { body_fn, captures });
            }
        }
    }
    let dst = stack.current_mut().alloc_reg();
    stack.current_mut().emit(ControlInst::Select {
        dst,
        arms: compiled_arms,
    });
    Ok(FlowState::Active(dst))
}

fn numeric_method_name(plan: Option<crate::common::CastPlan>, fallback: &str) -> &str {
    match plan {
        Some(crate::common::CastPlan::ToInt { .. }) => "to_int",
        Some(crate::common::CastPlan::ToFloat { .. }) => "to_float",
        Some(crate::common::CastPlan::ToDType { .. }) => "to_dtype",
        _ => fallback,
    }
}

/// Builtin scalar conversions expose positional runtime slots. Typechecking has
/// already validated keyword names, so lowering can normalize the one `target`
/// keyword without discarding unchecked keys earlier in the pipeline.
fn normalize_numeric_conversion_args(
    stack: &mut ScopeStack,
    method: &str,
    numeric_plan: Option<crate::common::CastPlan>,
    builtin_numeric_conversion: bool,
    arg_regs: &mut Vec<VReg>,
    named_args: &mut Vec<(SymbolId, VReg)>,
) {
    if let Some(crate::common::CastPlan::ToDType {
        target: Some(target),
        ..
    }) = numeric_plan
    {
        *arg_regs = vec![
            stack
                .current_mut()
                .emit_const(ControlConst::String(target.short_name().to_string())),
        ];
        named_args.clear();
        return;
    }
    if builtin_numeric_conversion
        && matches!(method, "to_dtype" | "to")
        && arg_regs.is_empty()
        && named_args.len() == 1
    {
        let (_, target_reg) = named_args.remove(0);
        arg_regs.push(target_reg);
    }
}

fn field_projection_layout(
    prog: &ProgramLowerer<'_>,
    resolved_struct: Option<&str>,
    method: &str,
) -> Option<(u32, Option<String>)> {
    let struct_name = resolved_struct?;
    prog.struct_fields.get(struct_name)?.get(method).cloned()
}

fn lower_call(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    call: &HirExpr,
    callee: &HirCallee,
    args: &[HirExpr],
    named_args: &[(String, HirExpr)],
    in_tail: bool,
) -> LoweringResult<FlowState> {
    if let HirCallee::Name(name) = callee
        && name == "einsum"
        && named_args.is_empty()
    {
        return lower_einsum_call(stack, prog, call, args, in_tail);
    }
    // HirCallee::Method(obj, m)：args[0] 当接收者，或零实参时回落读取变量 obj
    //（与 typeck 侧口径一致）。
    if let HirCallee::Method(obj, method) = callee {
        let recv_reg = if args.is_empty() {
            stack.emit_read_var(prog, obj)
        } else {
            match lower_expr(stack, prog, &args[0], false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            }
        };
        let rest_args = if args.is_empty() { &[] } else { &args[1..] };
        let mut arg_regs = Vec::with_capacity(rest_args.len());
        for a in rest_args {
            match lower_expr(stack, prog, a, false)? {
                FlowState::Active(r) => arg_regs.push(r),
                FlowState::Terminated => return Ok(FlowState::Terminated),
            }
        }
        let mut named_regs = Vec::with_capacity(named_args.len());
        for (k, v) in named_args {
            match lower_expr(stack, prog, v, false)? {
                FlowState::Active(r) => named_regs.push((prog.intern(k), r)),
                FlowState::Terminated => return Ok(FlowState::Terminated),
            }
        }
        let resolution = prog.results.method_resolution(call.id()).ok_or_else(|| {
            missing_conclusion(call, "method_resolutions", format!("method '{method}'"))
        })?;
        let dst = stack.current_mut().alloc_reg();
        let numeric_plan = prog
            .results
            .cast_conclusion(call.id())
            .and_then(|cast| cast.plan);
        let receiver_ty = prog.results.resolve_type(resolution.receiver);
        let builtin_numeric_conversion = resolution.owner
            == crate::common::results::MethodOwner::External
            && crate::common::numeric_cast::is_numeric_scalar_receiver(receiver_ty)
            && matches!(method.as_str(), "to_dtype" | "to" | "to_int" | "to_float");
        normalize_numeric_conversion_args(
            stack,
            method,
            numeric_plan,
            builtin_numeric_conversion,
            &mut arg_regs,
            &mut named_regs,
        );
        let resolved_sym = prog
            .results
            .trait_resolution(call.id())
            .map(|tr| tr.method)
            .unwrap_or(resolution.method);
        let method = numeric_method_name(numeric_plan, method);
        let method_sym = if prog.symbols.resolve(resolved_sym) == method {
            resolved_sym
        } else {
            prog.intern(method)
        };
        if let Type::BuiltinModule(module) = receiver_ty {
            let kind = module_object_by_name(module).ok_or_else(|| {
                LoweringError::Other(format!(
                    "internal error: lowering cannot map checked module receiver '{module}' at node #{}",
                    call.id().get()
                ))
            })?;
            stack.current_mut().emit(ControlInst::ModuleCall {
                dst,
                module: kind,
                method: method_sym,
                args: arg_regs,
                named_args: named_regs,
            });
            return Ok(FlowState::Active(dst));
        }
        let resolved_struct = match receiver_ty {
            Type::Concrete { name, .. } => Some(name.as_str()),
            _ => None,
        };
        let field_layout = field_projection_layout(prog, resolved_struct, method);
        if resolution.member == MethodMember::Field && arg_regs.is_empty() && named_regs.is_empty()
        {
            if let Some((_, Some(nested))) = &field_layout
                && prog.struct_fields.contains_key(nested)
            {
                stack
                    .current_mut()
                    .reg_struct_ty
                    .insert(dst, nested.clone());
            }
            stack.current_mut().emit(ControlInst::ProjectField {
                dst,
                receiver: recv_reg,
                field: method_sym,
                slot: field_layout.map(|(slot, _)| slot),
            });
        } else {
            if let Some(Type::Concrete { name, .. }) = prog
                .results
                .expr_type_id(call.id())
                .map(|id| prog.results.resolve_type(id))
            {
                stack.current_mut().reg_struct_ty.insert(dst, name.clone());
            }
            stack.current_mut().emit(ControlInst::MethodCall {
                dst,
                receiver: recv_reg,
                method: method_sym,
                args: arg_regs,
                named_args: named_regs,
            });
        }
        return Ok(FlowState::Active(dst));
    }

    let callee_struct_out: Option<String> = match callee {
        HirCallee::Name(n) | HirCallee::GenericName { name: n, .. } | HirCallee::Var(n) => {
            let ctor_cand = match n.split_once("::") {
                Some((t, "new" | "from_dict")) => Some(t),
                None => Some(n.as_str()),
                _ => None,
            };
            ctor_cand
                .filter(|t| prog.struct_fields.contains_key(*t))
                .map(str::to_string)
                .or_else(|| {
                    prog.task_return_type
                        .get(n.as_str())
                        .filter(|t| prog.struct_fields.contains_key(*t))
                        .cloned()
                })
        }
        _ => None,
    };

    // 显式泛型/const 构造调用 Linear<4, 3>(w, b) 或 Linear<4, 3>::new(w, b)。
    if let HirCallee::GenericName { name, type_args } = callee {
        if name == "fin" {
            let Some(arg) = args.first() else {
                return Err(LoweringError::Parse(
                    "fin<N>(i) expects an integer argument".to_string(),
                ));
            };
            return lower_expr(stack, prog, arg, in_tail);
        }
        if name == "fin_range" {
            let Some(crate::common::types::Type::ConstInt(bound)) =
                type_args.first().map(|hint| hint.to_type())
            else {
                return Err(LoweringError::Parse(
                    "fin_range<N>() requires a compile-time integer bound".to_string(),
                ));
            };
            let zero = stack.current_mut().emit_const(ControlConst::Int(0));
            let end = stack.current_mut().emit_const(ControlConst::Int(*bound));
            let dst = stack.current_mut().alloc_reg();
            stack.current_mut().emit(ControlInst::Call {
                dst,
                target: CalleeTarget::Builtin(BuiltinFnId::Range),
                args: vec![zero, end],
                named_args: Vec::new(),
            });
            return Ok(FlowState::Active(dst));
        }
        let base_type = name.split_once("::").map_or(name.as_str(), |(t, _)| t);
        let mut const_args: Vec<(SymbolId, i64)> = Vec::new();
        let mut const_arg_regs: Vec<(SymbolId, VReg)> = Vec::new();
        if let Some((ordered_params, const_params)) = prog.struct_const_meta.get(base_type).cloned()
        {
            // 形参按声明头顺序排列（支持 `dtype` / `device` / `const` 任意交错）：
            // 整数字面量走静态 const_args；由外层 const 泛型参数绑定的名字走动态寄存器。
            for (param, arg_hint) in ordered_params.iter().zip(type_args.iter()) {
                if !const_params.contains(param) {
                    continue;
                }
                match arg_hint.to_type() {
                    crate::common::types::Type::ConstInt(n) => {
                        const_args.push((prog.intern(param), *n));
                    }
                    crate::common::types::Type::TypeVar(
                        crate::common::types::TypeVarId::Rigid(arg_name),
                    ) if stack.has_const_param(arg_name) => {
                        if let Some(binding) = stack.resolve_binding(prog, arg_name, false) {
                            let reg =
                                super::state::emit_load_binding(stack.current_mut(), prog, binding);
                            const_arg_regs.push((prog.intern(param), reg));
                        }
                    }
                    _ => {}
                }
            }
        }
        let Some(resolved) = resolve_callee_target(stack, prog, callee)? else {
            return Ok(FlowState::Terminated);
        };
        let mut arg_regs = Vec::with_capacity(args.len());
        for a in args {
            match lower_expr(stack, prog, a, false)? {
                FlowState::Active(r) => arg_regs.push(r),
                FlowState::Terminated => return Ok(FlowState::Terminated),
            }
        }
        let mut named_regs: Vec<(SymbolId, VReg)> = Vec::with_capacity(named_args.len());
        for (k, v) in named_args {
            match lower_expr(stack, prog, v, false)? {
                FlowState::Active(r) => named_regs.push((prog.intern(k), r)),
                FlowState::Terminated => return Ok(FlowState::Terminated),
            }
        }
        if let ResolvedCallee::Target(target) = resolved {
            let dst = stack.current_mut().alloc_reg();
            if let Some(st) = callee_struct_out {
                stack.current_mut().reg_struct_ty.insert(dst, st);
            }
            stack.current_mut().emit(ControlInst::CallGeneric {
                dst,
                target,
                const_args,
                const_arg_regs,
                args: arg_regs,
                named_args: named_regs,
            });
            return Ok(FlowState::Active(dst));
        }
    }

    let Some(resolved) = resolve_callee_target(stack, prog, callee)? else {
        return Ok(FlowState::Terminated);
    };

    let mut arg_regs = Vec::with_capacity(args.len());
    for a in args {
        match lower_expr(stack, prog, a, false)? {
            FlowState::Active(r) => arg_regs.push(r),
            FlowState::Terminated => return Ok(FlowState::Terminated),
        }
    }
    let mut named_regs: Vec<(String, VReg)> = Vec::with_capacity(named_args.len());
    for (k, v) in named_args {
        match lower_expr(stack, prog, v, false)? {
            FlowState::Active(r) => named_regs.push((k.clone(), r)),
            FlowState::Terminated => return Ok(FlowState::Terminated),
        }
    }

    match resolved {
        ResolvedCallee::NotOp => {
            let arg = arg_regs
                .into_iter()
                .next()
                .ok_or_else(|| LoweringError::Parse("Unary not expects 1 argument".to_string()))?;
            let dst = stack.current_mut().alloc_reg();
            stack
                .current_mut()
                .emit(ControlInst::Unary(dst, UnaryOp::Not, arg));
            Ok(FlowState::Active(dst))
        }
        ResolvedCallee::NegOp => {
            let arg = arg_regs
                .into_iter()
                .next()
                .ok_or_else(|| LoweringError::Parse("Unary - expects 1 argument".to_string()))?;
            let dst = stack.current_mut().alloc_reg();
            stack
                .current_mut()
                .emit(ControlInst::Unary(dst, UnaryOp::Neg, arg));
            Ok(FlowState::Active(dst))
        }
        ResolvedCallee::AssertOp => {
            let arg = arg_regs
                .into_iter()
                .next()
                .ok_or_else(|| LoweringError::Parse("assert expects 1 argument".to_string()))?;
            let dst = stack.current_mut().alloc_reg();
            stack.current_mut().emit(ControlInst::Assert(dst, arg));
            Ok(FlowState::Active(dst))
        }
        ResolvedCallee::Target(target) => {
            // 静态解析到 CalleeTarget::Fn(fn_id) 的调用做编译期关键字重排与默认槽填充。
            let (final_args, final_named) = if let CalleeTarget::Fn(fn_id) = target
                && let Some(param_specs) = prog.task_param_specs.get(&fn_id).cloned()
                && (!named_regs.is_empty()
                    || (arg_regs.len() < param_specs.len()
                        && param_specs[arg_regs.len()..]
                            .iter()
                            .all(|(_, has_def)| *has_def)))
            {
                let mut slots: Vec<Option<VReg>> = vec![None; param_specs.len()];
                if arg_regs.len() > param_specs.len() {
                    // 实参过多交给运行时 arity 诊断，保持错误口径一致。
                    let sym_named = named_regs
                        .into_iter()
                        .map(|(k, r)| (prog.intern(&k), r))
                        .collect();
                    (arg_regs, sym_named)
                } else {
                    for (i, r) in arg_regs.into_iter().enumerate() {
                        slots[i] = Some(r);
                    }
                    for (kw, r) in named_regs {
                        let Some(idx) = param_specs.iter().position(|(pname, _)| pname == &kw)
                        else {
                            return Err(LoweringError::Parse(format!(
                                "unknown keyword argument '{}' in call",
                                kw
                            )));
                        };
                        if slots[idx].is_some() {
                            return Err(LoweringError::Parse(format!(
                                "multiple values provided for parameter '{}'",
                                kw
                            )));
                        }
                        slots[idx] = Some(r);
                    }
                    let mut out_args = Vec::with_capacity(param_specs.len());
                    for (idx, (pname, has_def)) in param_specs.iter().enumerate() {
                        if let Some(r) = slots[idx] {
                            out_args.push(r);
                        } else if *has_def {
                            let missing = stack.current_mut().emit_const(ControlConst::MissingArg);
                            out_args.push(missing);
                        } else {
                            return Err(LoweringError::Parse(format!(
                                "missing required argument '{}'",
                                pname
                            )));
                        }
                    }
                    (out_args, Vec::new())
                }
            } else {
                let sym_named = named_regs
                    .into_iter()
                    .map(|(k, r)| (prog.intern(&k), r))
                    .collect();
                (arg_regs, sym_named)
            };

            let can_tail_call = in_tail
                && final_named.is_empty()
                && stack.current_mut().kind != FunctionKind::Main
                && !matches!(target, CalleeTarget::Builtin(_));
            if can_tail_call {
                stack.current_mut().terminate(ControlTerminator::TailCall {
                    target,
                    args: final_args,
                });
                return Ok(FlowState::Terminated);
            }
            let dst = stack.current_mut().alloc_reg();
            if let Some(st) = callee_struct_out {
                stack.current_mut().reg_struct_ty.insert(dst, st);
            }
            stack.current_mut().emit(ControlInst::Call {
                dst,
                target,
                args: final_args,
                named_args: final_named,
            });
            Ok(FlowState::Active(dst))
        }
    }
}

fn lower_einsum_call(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    _call: &HirExpr,
    args: &[HirExpr],
    _in_tail: bool,
) -> LoweringResult<FlowState> {
    let Some(first) = args.first() else {
        return Err(LoweringError::Parse(
            "einsum(spec, tensor...) requires a specification string".to_string(),
        ));
    };
    let HirExprKind::Literal(crate::common::Literal::String(spec, _)) = &first.kind else {
        return Err(LoweringError::Parse(
            "einsum first argument must be a string literal".to_string(),
        ));
    };
    let tokens = crate::common::einsum::encode_spec(spec)
        .map_err(|reason| LoweringError::Parse(format!("einsum: {reason}")))?;
    let mut operand_regs = Vec::with_capacity(args.len().saturating_sub(1));
    for arg in &args[1..] {
        match lower_expr(stack, prog, arg, false)? {
            FlowState::Active(reg) => operand_regs.push(reg),
            FlowState::Terminated => return Ok(FlowState::Terminated),
        }
    }
    let mut token_regs = Vec::with_capacity(tokens.len());
    for token in tokens {
        token_regs.push(stack.current_mut().emit_const(ControlConst::Int(token)));
    }
    let plan_reg = stack.current_mut().alloc_reg();
    stack
        .current_mut()
        .emit(ControlInst::ListLit(plan_reg, token_regs));
    let mut call_args = Vec::with_capacity(operand_regs.len() + 1);
    call_args.push(plan_reg);
    call_args.extend(operand_regs);
    let dst = stack.current_mut().alloc_reg();
    stack.current_mut().emit(ControlInst::Call {
        dst,
        target: CalleeTarget::Builtin(BuiltinFnId::Einsum),
        args: call_args,
        named_args: Vec::new(),
    });
    Ok(FlowState::Active(dst))
}

fn lower_if(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    cond: &HirExpr,
    then_branch: &HirStmt,
    else_branch: Option<&HirStmt>,
    in_tail: bool,
) -> LoweringResult<FlowState> {
    let cond_reg = match lower_expr(stack, prog, cond, false)? {
        FlowState::Active(r) => r,
        FlowState::Terminated => return Ok(FlowState::Terminated),
    };
    let cond_bool = stack.current_mut().alloc_reg();
    stack
        .current_mut()
        .emit(ControlInst::Unary(cond_bool, UnaryOp::Truthy, cond_reg));

    let (then_bb, _) = stack.current_mut().new_block(0);
    let (else_bb, _) = stack.current_mut().new_block(0);
    let (merge_bb, merge_params) = stack.current_mut().new_block(1);
    let merge_reg = merge_params[0];

    stack.current_mut().terminate(ControlTerminator::Branch {
        cond: cond_bool,
        then_bb,
        then_args: Vec::new(),
        else_bb,
        else_args: Vec::new(),
    });

    stack.current_mut().branch_depth += 1;
    let mut reached_merge = false;

    stack.current_mut().switch_to(then_bb);
    if let FlowState::Active(tr) = super::stmt::lower_stmt(stack, prog, then_branch, in_tail)? {
        reached_merge = true;
        stack.current_mut().terminate(ControlTerminator::Jump {
            target: merge_bb,
            args: vec![tr],
        });
    }

    stack.current_mut().switch_to(else_bb);
    match else_branch {
        Some(ew) => {
            if let FlowState::Active(er) = super::stmt::lower_stmt(stack, prog, ew, in_tail)? {
                reached_merge = true;
                stack.current_mut().terminate(ControlTerminator::Jump {
                    target: merge_bb,
                    args: vec![er],
                });
            }
        }
        None => {
            let nil_r = stack.current_mut().emit_nil();
            reached_merge = true;
            stack.current_mut().terminate(ControlTerminator::Jump {
                target: merge_bb,
                args: vec![nil_r],
            });
        }
    }
    stack.current_mut().branch_depth -= 1;

    if !reached_merge {
        return Ok(FlowState::Terminated);
    }

    stack.current_mut().switch_to(merge_bb);
    Ok(FlowState::Active(merge_reg))
}

fn lower_match(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    scrutinee: &HirExpr,
    arms: &[HirMatchArm],
    in_tail: bool,
) -> LoweringResult<FlowState> {
    let scrut_reg = match lower_expr(stack, prog, scrutinee, false)? {
        FlowState::Active(r) => r,
        FlowState::Terminated => return Ok(FlowState::Terminated),
    };

    let (merge_bb, merge_params) = stack.current_mut().new_block(1);
    let merge_reg = merge_params[0];

    stack.current_mut().branch_depth += 1;

    for arm in arms {
        stack.current_mut().push_lexical_scope();
        let compiled_pat = compile_pattern(stack, prog, &arm.pattern);
        if !stack.current_mut().loop_scope_bases.is_empty() {
            let mut pat_slots: Vec<crate::mir::control::ir::LocalSlot> = stack
                .current_mut()
                .local_scopes
                .last()
                .map(|m| m.values().copied().collect())
                .unwrap_or_default();
            pat_slots.sort_unstable_by_key(|s| s.0);
            for slot in pat_slots {
                stack.current_mut().emit(ControlInst::FreshLocalCell(slot));
            }
        }
        let ok_reg = stack.current_mut().alloc_reg();
        stack.current_mut().emit(ControlInst::MatchPattern {
            dst_ok: ok_reg,
            val: scrut_reg,
            pattern: compiled_pat,
        });

        let (matched_bb, _) = stack.current_mut().new_block(0);
        let (next_arm_bb, _) = stack.current_mut().new_block(0);
        stack.current_mut().terminate(ControlTerminator::Branch {
            cond: ok_reg,
            then_bb: matched_bb,
            then_args: Vec::new(),
            else_bb: next_arm_bb,
            else_args: Vec::new(),
        });

        stack.current_mut().switch_to(matched_bb);
        if let Some(guard_expr) = &arm.guard {
            match lower_expr(stack, prog, guard_expr, false)? {
                FlowState::Active(greg) => {
                    let gbool = stack.current_mut().alloc_reg();
                    stack
                        .current_mut()
                        .emit(ControlInst::Unary(gbool, UnaryOp::Truthy, greg));
                    let (body_bb, _) = stack.current_mut().new_block(0);
                    stack.current_mut().terminate(ControlTerminator::Branch {
                        cond: gbool,
                        then_bb: body_bb,
                        then_args: Vec::new(),
                        else_bb: next_arm_bb,
                        else_args: Vec::new(),
                    });
                    stack.current_mut().switch_to(body_bb);
                }
                FlowState::Terminated => {
                    stack.current_mut().pop_lexical_scope();
                    stack.current_mut().switch_to(next_arm_bb);
                    continue;
                }
            }
        }

        if let FlowState::Active(arm_val) =
            super::stmt::lower_stmt(stack, prog, &arm.body, in_tail)?
        {
            stack.current_mut().terminate(ControlTerminator::Jump {
                target: merge_bb,
                args: vec![arm_val],
            });
        }
        stack.current_mut().pop_lexical_scope();
        stack.current_mut().switch_to(next_arm_bb);
    }

    stack.current_mut().branch_depth -= 1;

    // 类型检查已保证 match 穷尽；所有臂都不匹配的死路直接终止为 Unreachable。
    stack
        .current_mut()
        .terminate(ControlTerminator::Unreachable);

    stack.current_mut().switch_to(merge_bb);
    Ok(FlowState::Active(merge_reg))
}
