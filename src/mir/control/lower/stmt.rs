//! 语句降低：HIR 语句变体到 Control SSA 指令/终止符的映射。
//!
//! 由旧 lower.rs 的声明/控制流分支移植。语句的"值"口径与旧 lowering 一致：
//! Block 取最后一条语句的值，声明类语句取 Nil，if 语句取合并值。

use crate::error::{MoraError, MoraResult};
use crate::hir::{HirExpr, HirParam, HirStmt, HirStmtKind, LabelId};
use crate::mir::control::ir::{
    BlockId, CalleeTarget, ControlConst, ControlImplMethod, ControlInst, ControlStructField,
    ControlTerminator, ControlTraitMethod, GlobalKind, ParallelSegment, SymId,
};

use super::state::{
    FlowState, LoopTargets, ProgramLowerer, ScopeStack, VarBinding, collect_parallel_stmts,
    hint_base_type_name, stmt_has_worker,
};

/// 一组语句（模块体 / 块体）的降低：最后一条语句处在尾位时允许尾调用。
pub(super) fn lower_stmt_list(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    stmts: &[HirStmt],
    in_tail: bool,
) -> MoraResult<FlowState> {
    let refs: Vec<&HirStmt> = stmts.iter().collect();
    lower_stmt_refs(stack, prog, &refs, in_tail)
}

/// 同 lower_stmt_list，但输入是语句引用切片（parallel 合成顺序段使用）。
pub(super) fn lower_stmt_refs(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    stmts: &[&HirStmt],
    in_tail: bool,
) -> MoraResult<FlowState> {
    if stmts.is_empty() {
        return Ok(FlowState::Active(stack.current_mut().emit_nil()));
    }
    let last_idx = stmts.len() - 1;
    let mut last_reg = None;
    for (idx, stmt) in stmts.iter().enumerate() {
        let tail_here = in_tail && idx == last_idx;
        match lower_stmt(stack, prog, stmt, tail_here)? {
            FlowState::Active(r) => last_reg = Some(r),
            FlowState::Terminated => return Ok(FlowState::Terminated),
        }
    }
    match last_reg {
        Some(r) => Ok(FlowState::Active(r)),
        None => Ok(FlowState::Active(stack.current_mut().emit_nil())),
    }
}

fn resolve_loop_target(
    stack: &mut ScopeStack,
    label: Option<LabelId>,
    jump: &str,
) -> MoraResult<BlockId> {
    let loops = &stack.current_mut().loop_stack;
    let target = match label {
        None => loops.last().map(|target| {
            if jump == "break" {
                target.break_bb
            } else {
                target.continue_bb
            }
        }),
        Some(label) => loops
            .iter()
            .rev()
            .find(|target| target.label == Some(label))
            .map(|target| {
                if jump == "break" {
                    target.break_bb
                } else {
                    target.continue_bb
                }
            }),
    };
    target.ok_or_else(|| match label {
        None => MoraError::Parse(format!("Compile error: {jump} used outside of a loop")),
        Some(label) => MoraError::Parse(format!(
            "Compile error: {jump} label {label:?} does not resolve to a visible loop"
        )),
    })
}

/// 逐变体降低单条语句，返回该语句的值（声明类语句为 Nil）。
pub(super) fn lower_stmt(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    stmt: &HirStmt,
    in_tail: bool,
) -> MoraResult<FlowState> {
    match &stmt.kind {
        HirStmtKind::Block(items) => {
            let refs: Vec<&HirStmt> = items.iter().collect();
            lower_stmt_refs(stack, prog, &refs, in_tail)
        }

        HirStmtKind::Expr(expr) => super::expr::lower_expr(stack, prog, expr, in_tail),

        HirStmtKind::Let {
            name,
            type_hint,
            value,
            init_body,
        } => {
            let val_reg = match value {
                Some(v) => match super::expr::lower_expr(stack, prog, v, false)? {
                    FlowState::Active(r) => r,
                    FlowState::Terminated => return Ok(FlowState::Terminated),
                },
                None => stack.current_mut().emit_nil(),
            };
            let inferred_sty = type_hint
                .as_ref()
                .map(hint_base_type_name)
                .filter(|bt| prog.struct_fields.contains_key(bt))
                .or_else(|| stack.current_mut().reg_struct_ty.get(&val_reg).cloned());
            // P5-1A：Go-1.22 式每轮循环变量作用域。循环体里新声明的 let
            // 拿到循环作用域的 LocalSlot + FreshLocalCell，闭包/spawn 捕获的是隔离单元。
            let loop_local_slot =
                if let Some(&loop_base) = stack.current_mut().loop_scope_bases.last() {
                    let in_outer_local = stack.current_mut().local_scopes[..loop_base]
                        .iter()
                        .any(|m| m.contains_key(name));
                    let in_outer_global =
                        stack.is_module_top_level() && prog.global_by_name.contains_key(name);
                    if !in_outer_local && !in_outer_global {
                        let existing_in_loop = stack
                            .current_mut()
                            .local_scopes
                            .last()
                            .and_then(|m| m.get(name).copied());
                        let slot = existing_in_loop
                            .unwrap_or_else(|| stack.current_mut().bind_block_local(name, prog));
                        Some(slot)
                    } else {
                        None
                    }
                } else {
                    None
                };
            if let Some(slot) = loop_local_slot {
                if let Some(st) = inferred_sty {
                    stack.current_mut().local_struct_ty.insert(slot, st);
                } else {
                    stack.current_mut().local_struct_ty.remove(&slot);
                }
                stack.current_mut().emit(ControlInst::FreshLocalCell(slot));
                stack
                    .current_mut()
                    .emit(ControlInst::StoreLocal(slot, val_reg));
            } else if stack.is_module_top_level() {
                let g_slot = prog.alloc_global(name, GlobalKind::Var);
                if let Some(st) = inferred_sty {
                    prog.global_struct_ty.insert(g_slot, st);
                } else {
                    prog.global_struct_ty.remove(&g_slot);
                }
                stack
                    .current_mut()
                    .emit(ControlInst::StoreGlobal(g_slot, val_reg));
            } else {
                let slot = stack.current_mut().bind_let_local(name, prog);
                if let Some(st) = inferred_sty {
                    stack.current_mut().local_struct_ty.insert(slot, st);
                } else {
                    stack.current_mut().local_struct_ty.remove(&slot);
                }
                stack
                    .current_mut()
                    .emit(ControlInst::StoreLocal(slot, val_reg));
            }
            match init_body {
                None => Ok(FlowState::Active(val_reg)),
                Some(body) => lower_stmt(stack, prog, body, in_tail),
            }
        }

        HirStmtKind::Assign { target, value } => {
            // 防御断言：CST→HIR 翻译已保证 `assign x = v` 的目标是 x 而不是关键字；
            // 若将来前端回归成 target == "assign"，debug 构建立即暴露，
            // release 也不再静默写出名为 assign 的动态全局之外的行为。
            debug_assert_ne!(
                target, "assign",
                "HIR Assign.target 不能是关键字 assign（前端未保留赋值目标）"
            );
            let val_reg = match super::expr::lower_expr(stack, prog, value, false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            };
            if let Some(binding) = stack.resolve_binding(prog, target, true) {
                if let VarBinding::Local(slot) = binding {
                    stack.current_mut().mutated_local_slots.insert(slot);
                }
                super::state::emit_store_binding(stack.current_mut(), prog, binding, val_reg);
            } else {
                let sym = prog.intern(target);
                stack
                    .current_mut()
                    .emit(ControlInst::AssignDyn(sym, val_reg));
            }
            Ok(FlowState::Active(val_reg))
        }

        HirStmtKind::IndexAssign {
            object,
            index,
            value,
        } => {
            let obj = match super::expr::lower_expr(stack, prog, object, false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            };
            let idx = match super::expr::lower_expr(stack, prog, index, false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            };
            let val = match super::expr::lower_expr(stack, prog, value, false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            };
            let dst = stack.current_mut().alloc_reg();
            stack
                .current_mut()
                .emit(ControlInst::IndexAssign(dst, obj, idx, val));
            Ok(FlowState::Active(dst))
        }

        HirStmtKind::FnDef {
            name, params, body, ..
        } => lower_fn_def(stack, prog, name, params, body),

        HirStmtKind::While { cond, body, label } => lower_while(stack, prog, cond, body, *label),

        HirStmtKind::Loop {
            var,
            iterable,
            body,
            label,
        } => lower_for_loop(stack, prog, var, iterable, body, *label),

        HirStmtKind::Return(value) => {
            let ret_val = match value {
                Some(e) => match super::expr::lower_expr(stack, prog, e, true)? {
                    FlowState::Active(r) => Some(r),
                    FlowState::Terminated => return Ok(FlowState::Terminated),
                },
                None => None,
            };
            stack
                .current_mut()
                .terminate(ControlTerminator::Return(ret_val));
            Ok(FlowState::Terminated)
        }

        HirStmtKind::Break { label } => {
            let target = resolve_loop_target(stack, *label, "break")?;
            stack.current_mut().terminate(ControlTerminator::Jump {
                target,
                args: Vec::new(),
            });
            Ok(FlowState::Terminated)
        }

        HirStmtKind::Continue { label } => {
            let target = resolve_loop_target(stack, *label, "continue")?;
            stack.current_mut().terminate(ControlTerminator::Jump {
                target,
                args: Vec::new(),
            });
            Ok(FlowState::Terminated)
        }

        HirStmtKind::TypeAlias { name, target } => {
            let sym = prog.intern(name);
            let slot = if stack.current_mut().kind == crate::mir::control::ir::FunctionKind::Main {
                Some(prog.alloc_global(name, GlobalKind::TypeAlias))
            } else {
                None
            };
            let target_str = target.to_type().name().to_string();
            stack.current_mut().emit(ControlInst::RegisterTypeAlias {
                name: sym,
                target: target_str,
                dst: slot,
            });
            Ok(FlowState::Active(stack.current_mut().emit_nil()))
        }

        HirStmtKind::EnumDef {
            name,
            type_params,
            const_params,
            param_kinds,
            variants,
        } => {
            let ordered: Vec<String> = if !param_kinds.is_empty() {
                param_kinds.iter().map(|(n, _)| n.clone()).collect()
            } else {
                type_params
                    .iter()
                    .chain(const_params.iter())
                    .cloned()
                    .collect()
            };
            prog.struct_const_meta
                .insert(name.clone(), (ordered, const_params.clone()));
            let sym = prog.intern(name);
            let tp_syms = type_params.iter().map(|t| prog.intern(t)).collect();
            let cp_syms = const_params.iter().map(|c| prog.intern(c)).collect();
            let mut const_shape_bindings = Vec::new();
            let mut vdescs = Vec::with_capacity(variants.len());
            for v in variants {
                let vsym = prog.intern(&v.name);
                let mut payload_names = Vec::with_capacity(v.payload_types.len());
                for (pidx, h) in v.payload_types.iter().enumerate() {
                    let ty = h.to_type();
                    if !const_params.is_empty()
                        && let crate::common::types::Type::Tensor {
                            shape: crate::common::types::ShapeType::Ranked(dims),
                            ..
                        } = ty
                    {
                        for (aidx, dim) in dims.iter().enumerate() {
                            if let crate::common::types::DimExpr::Symbolic(sym_name) = dim
                                && const_params.contains(sym_name)
                            {
                                const_shape_bindings.push((
                                    vsym,
                                    prog.intern(sym_name),
                                    pidx,
                                    aidx,
                                ));
                            }
                        }
                    }
                    payload_names.push(ty.name().to_string());
                }
                vdescs.push((vsym, payload_names));
            }
            let slot = if stack.current_mut().kind == crate::mir::control::ir::FunctionKind::Main {
                Some(prog.alloc_global(name, GlobalKind::Enum))
            } else {
                None
            };
            stack.current_mut().emit(ControlInst::RegisterEnum {
                name: sym,
                type_params: tp_syms,
                const_params: cp_syms,
                const_shape_bindings,
                variants: vdescs,
                dst: slot,
            });
            Ok(FlowState::Active(stack.current_mut().emit_nil()))
        }

        HirStmtKind::StructDef {
            name,
            type_params,
            const_params,
            param_kinds,
            fields,
        } => {
            let ordered: Vec<String> = if !param_kinds.is_empty() {
                param_kinds.iter().map(|(n, _)| n.clone()).collect()
            } else {
                type_params
                    .iter()
                    .chain(const_params.iter())
                    .cloned()
                    .collect()
            };
            prog.struct_const_meta
                .insert(name.clone(), (ordered, const_params.clone()));
            let sym = prog.intern(name);
            let tp_syms = type_params.iter().map(|t| prog.intern(t)).collect();
            let cp_syms = const_params.iter().map(|c| prog.intern(c)).collect();
            let mut const_shape_bindings = Vec::new();
            let mut field_descs = Vec::with_capacity(fields.len());
            for (fidx, f) in fields.iter().enumerate() {
                if !const_params.is_empty()
                    && let crate::common::types::Type::Tensor {
                        shape: crate::common::types::ShapeType::Ranked(dims),
                        ..
                    } = f.type_hint.to_type()
                {
                    for (aidx, d) in dims.iter().enumerate() {
                        if let crate::common::types::DimExpr::Symbolic(sym_name) = d
                            && const_params.contains(sym_name)
                        {
                            const_shape_bindings.push((prog.intern(sym_name), fidx, aidx));
                        }
                    }
                }
                let default_fn = if let Some(default_expr) = &f.default {
                    let (df_id, _) = stack.lower_child_fn_with_expr_body(
                        prog,
                        crate::mir::control::ir::FunctionKind::DefaultArg,
                        Some(&format!("{name}::default_{}", f.name)),
                        default_expr,
                        false,
                    )?;
                    Some(df_id)
                } else {
                    None
                };
                field_descs.push(ControlStructField {
                    name: prog.intern(&f.name),
                    type_name: f.type_hint.to_type().name().to_string(),
                    default_fn,
                    tags: f.tags.clone(),
                });
            }
            let slot = if stack.current_mut().kind == crate::mir::control::ir::FunctionKind::Main {
                Some(prog.alloc_global(name, GlobalKind::Struct))
            } else {
                None
            };
            stack.current_mut().emit(ControlInst::RegisterStruct {
                name: sym,
                type_params: tp_syms,
                const_params: cp_syms,
                const_shape_bindings,
                fields: field_descs,
                dst: slot,
            });
            Ok(FlowState::Active(stack.current_mut().emit_nil()))
        }

        HirStmtKind::TraitDef {
            name,
            type_params,
            parents,
            methods,
        } => {
            let sym = prog.intern(name);
            let tp_syms = type_params.iter().map(|t| prog.intern(t)).collect();
            let parent_syms = parents.iter().map(|p| prog.intern(p)).collect();
            let mut compiled_methods = Vec::with_capacity(methods.len());
            for m in methods {
                let default_fn = if let Some(body_stmt) = &m.default_body {
                    prog.require_trait_default_effect_row(name, &m.name, stmt.span.span)?;
                    let (df_id, _) = stack.lower_child_fn_with_params(
                        prog,
                        None,
                        crate::mir::control::ir::FunctionKind::TraitDefault,
                        Some(&format!("{name}::{}", m.name)),
                        &m.params,
                        body_stmt,
                        None,
                        false,
                    )?;
                    Some(df_id)
                } else {
                    None
                };
                let params = m
                    .params
                    .iter()
                    .map(|p| {
                        (
                            prog.intern(&p.name),
                            p.type_hint.as_ref().map(|h| h.to_type().name()),
                        )
                    })
                    .collect();
                compiled_methods.push(ControlTraitMethod {
                    name: prog.intern(&m.name),
                    params,
                    return_type: m.return_type.as_ref().map(|h| h.to_type().name()),
                    has_self: m.has_self,
                    default_fn,
                });
            }
            let slot = if stack.current_mut().kind == crate::mir::control::ir::FunctionKind::Main {
                Some(prog.alloc_global(name, GlobalKind::Trait))
            } else {
                None
            };
            stack.current_mut().emit(ControlInst::RegisterTrait {
                name: sym,
                type_params: tp_syms,
                parents: parent_syms,
                methods: compiled_methods,
                dst: slot,
            });
            Ok(FlowState::Active(stack.current_mut().emit_nil()))
        }

        HirStmtKind::ImplDef {
            const_params,
            trait_name,
            trait_generics,
            target_type,
            target_generics,
            methods,
            ..
        } => {
            let trait_sym = trait_name.as_ref().map(|t| prog.intern(t));
            let target_sym = prog.intern(target_type);
            let t_gens: Vec<String> = trait_generics.iter().map(|g| g.to_type().name()).collect();
            let tgt_gens: Vec<String> =
                target_generics.iter().map(|g| g.to_type().name()).collect();
            let mut active_consts = const_params.clone();
            if let Some((stp, scp)) = prog.struct_const_meta.get(target_type).cloned() {
                for (idx, tg) in target_generics.iter().enumerate() {
                    if let Some(tp_name) = stp.get(idx)
                        && scp.contains(tp_name)
                        && let crate::common::types::Type::TypeVar(
                            crate::common::types::TypeVarId::Rigid(r),
                        ) = tg.to_type()
                        && !active_consts.contains(r)
                    {
                        active_consts.push(r.clone());
                    }
                }
            }
            let mut compiled_methods = Vec::with_capacity(methods.len());
            for m in methods {
                prog.require_method_effect_row(
                    trait_name.as_deref(),
                    target_type,
                    &m.name,
                    stmt.span.span,
                )?;
                let label = match trait_name {
                    Some(tr) => format!("impl<{tr} for {target_type}>::{}", m.name),
                    None => format!("impl<{target_type}>::{}", m.name),
                };
                let (fn_id, _) = stack.lower_child_fn_with_params_and_consts(
                    prog,
                    None,
                    crate::mir::control::ir::FunctionKind::ImplMethod,
                    Some(&label),
                    &m.params,
                    &active_consts,
                    m.has_self,
                    Some(target_type.as_str()),
                    &m.body,
                    None,
                    false,
                )?;
                compiled_methods.push(ControlImplMethod {
                    name: prog.intern(&m.name),
                    fn_id,
                    has_self: m.has_self,
                });
            }
            stack.current_mut().emit(ControlInst::RegisterImpl {
                trait_name: trait_sym,
                trait_generics: t_gens,
                target_type: target_sym,
                target_generics: tgt_gens,
                methods: compiled_methods,
            });
            Ok(FlowState::Active(stack.current_mut().emit_nil()))
        }

        HirStmtKind::KernelDef {
            name,
            params,
            shared,
            body,
        } => {
            // 单次降级：HIR kernel 体直接降为带 SharedSiteId 的 KernelProgram。
            let kprog = super::kernel::lower_hir_kernel(name, params, shared, body)?;
            let sym = prog.intern(name);
            let slot = if stack.current_mut().kind == crate::mir::control::ir::FunctionKind::Main {
                Some(prog.alloc_global(name, GlobalKind::Kernel))
            } else {
                None
            };
            stack.current_mut().emit(ControlInst::RegisterKernel {
                name: sym,
                program: Box::new(kprog),
                dst: slot,
            });
            Ok(FlowState::Active(stack.current_mut().emit_nil()))
        }

        HirStmtKind::NoGrad { body } => {
            let (body_fn, body_captures) = stack.lower_child_fn(
                prog,
                None,
                crate::mir::control::ir::FunctionKind::NoGradBody,
                None,
                &[],
                body,
                None,
                true,
            )?;
            let dst = stack.current_mut().alloc_reg();
            stack.current_mut().emit(ControlInst::NoGrad {
                dst,
                body_fn,
                body_captures,
            });
            Ok(FlowState::Active(dst))
        }

        HirStmtKind::Defer { body } => {
            let (fn_id, captures) = stack.lower_child_fn(
                prog,
                None,
                crate::mir::control::ir::FunctionKind::Closure,
                None,
                &[],
                body,
                None,
                true,
            )?;
            stack
                .current_mut()
                .emit(ControlInst::PushDefer { fn_id, captures });
            Ok(FlowState::Active(stack.current_mut().emit_nil()))
        }

        HirStmtKind::Import(path) => {
            stack
                .current_mut()
                .emit(ControlInst::Import { path: path.clone() });
            Ok(FlowState::Active(stack.current_mut().emit_nil()))
        }

        HirStmtKind::MacroDef { name, params, body } => {
            let is_top_level = stack.frames.len() == 1
                && stack.current_mut().kind == crate::mir::control::ir::FunctionKind::Main;
            let (existing_id, g_slot) = if is_top_level {
                let slot = prog.global_by_name.get(name).copied().unwrap_or_else(|| {
                    let id = prog.reserve_fn();
                    prog.alloc_global(name, GlobalKind::Macro(id))
                });
                let id = match prog.globals[slot.0 as usize].kind {
                    GlobalKind::Macro(id) => Some(id),
                    _ => None,
                };
                (id, Some(slot))
            } else {
                (None, None)
            };
            let (body_fn, _) = stack.lower_child_fn(
                prog,
                existing_id,
                crate::mir::control::ir::FunctionKind::Macro,
                Some(name),
                params,
                body,
                None,
                false,
            )?;
            let sym = prog.intern(name);
            let psyms = params.iter().map(|p| prog.intern(p)).collect();
            stack.current_mut().emit(ControlInst::RegisterMacro {
                name: sym,
                params: psyms,
                body_fn,
                dst: g_slot,
            });
            Ok(FlowState::Active(stack.current_mut().emit_nil()))
        }

        HirStmtKind::EffectSig { .. } => Ok(FlowState::Active(stack.current_mut().emit_nil())),

        HirStmtKind::Parallel { body } => lower_parallel(stack, prog, body),

        HirStmtKind::Export { names, decl } => {
            let outcome = lower_stmt(stack, prog, decl, false)?;
            for n in names {
                if let Some(&slot) = prog.global_by_name.get(n) {
                    prog.globals[slot.0 as usize].exported = true;
                    stack.current_mut().emit(ControlInst::ExportGlobal(slot));
                } else {
                    let sym = prog.intern(n);
                    stack.current_mut().emit(ControlInst::ExportDyn(sym));
                }
            }
            match outcome {
                FlowState::Active(_) => Ok(FlowState::Active(stack.current_mut().emit_nil())),
                FlowState::Terminated => Ok(FlowState::Terminated),
            }
        }

        HirStmtKind::Worker { name, body } => {
            let (fn_id, captures) = stack.lower_child_fn(
                prog,
                None,
                crate::mir::control::ir::FunctionKind::Worker,
                Some(name),
                &[],
                body,
                None,
                true,
            )?;
            let dst = stack.current_mut().alloc_reg();
            let wsym = prog.intern(name);
            stack.current_mut().emit(ControlInst::Parallel {
                dst,
                segments: vec![ParallelSegment::WorkerBatch(vec![(wsym, fn_id, captures)])],
            });
            Ok(FlowState::Active(dst))
        }

        HirStmtKind::Transaction { body, compensation } => {
            let (body_fn, body_captures) = stack.lower_child_fn(
                prog,
                None,
                crate::mir::control::ir::FunctionKind::TransactionBody,
                None,
                &[],
                body,
                None,
                true,
            )?;
            let (comp_fn, comp_captures) = stack.lower_child_fn(
                prog,
                None,
                crate::mir::control::ir::FunctionKind::TransactionComp,
                None,
                &[],
                compensation,
                None,
                true,
            )?;
            let dst = stack.current_mut().alloc_reg();
            stack.current_mut().emit(ControlInst::Transaction {
                dst,
                body_fn,
                body_captures,
                comp_fn,
                comp_captures,
            });
            Ok(FlowState::Active(dst))
        }

        HirStmtKind::Eval {
            name,
            given,
            expects,
            tolerance,
            replay_path,
        } => {
            let given_reg = match super::expr::lower_expr(stack, prog, given, false)? {
                FlowState::Active(r) => r,
                FlowState::Terminated => return Ok(FlowState::Terminated),
            };
            let mut expect_regs = Vec::with_capacity(expects.len());
            for e in expects {
                match super::expr::lower_expr(stack, prog, e, false)? {
                    FlowState::Active(r) => expect_regs.push(r),
                    FlowState::Terminated => return Ok(FlowState::Terminated),
                }
            }
            let sym = prog.intern(name);
            stack.current_mut().emit(ControlInst::EvalAssert {
                name: sym,
                given: given_reg,
                expects: expect_regs,
                tolerance: *tolerance,
                replay_path: replay_path.clone(),
            });
            // spec §14.2：eval 语句的值等于 given。
            Ok(FlowState::Active(given_reg))
        }

        HirStmtKind::Aggregate { name: _, value } => {
            super::expr::lower_expr(stack, prog, value, false)
        }

        HirStmtKind::Commit => {
            stack.current_mut().emit(ControlInst::Commit);
            Ok(FlowState::Active(stack.current_mut().emit_nil()))
        }

        HirStmtKind::Rollback => {
            stack.current_mut().emit(ControlInst::Rollback);
            Ok(FlowState::Active(stack.current_mut().emit_nil()))
        }

        HirStmtKind::Select { arms } => super::expr::lower_select(stack, prog, arms),
    }
}

fn lower_fn_def(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    name: &str,
    params: &[HirParam],
    body: &HirStmt,
) -> MoraResult<FlowState> {
    let param_names: Vec<String> = params.iter().map(|p| p.name.clone()).collect();
    let is_top_level = stack.frames.len() == 1
        && stack.current_mut().kind == crate::mir::control::ir::FunctionKind::Main
        && stack.current_mut().local_scopes.len() == 1;
    if is_top_level {
        let g_slot = prog.global_by_name.get(name).copied().unwrap_or_else(|| {
            let id = prog.reserve_fn();
            prog.alloc_global(name, GlobalKind::Task(id))
        });
        let existing_id = match prog.globals[g_slot.0 as usize].kind {
            GlobalKind::Task(id) => Some(id),
            _ => None,
        };
        if let Some(id) = existing_id {
            let specs = params
                .iter()
                .map(|p| (p.name.clone(), p.default.is_some()))
                .collect();
            prog.task_param_specs.insert(id, specs);
        }
        let (fn_id, _) = stack.lower_child_fn_with_params(
            prog,
            existing_id,
            crate::mir::control::ir::FunctionKind::Task,
            Some(name),
            params,
            body,
            None,
            false,
        )?;
        let name_sym = prog.intern(name);
        let param_syms = param_names.iter().map(|p| prog.intern(p)).collect();
        stack.current_mut().emit(ControlInst::RegisterTask {
            name: name_sym,
            params: param_syms,
            fn_id,
            dst: Some(g_slot),
        });
        Ok(FlowState::Active(stack.current_mut().emit_nil()))
    } else {
        // 嵌套 task 表现为被捕获的局部绑定。
        let (fn_id, captures) = stack.lower_child_fn_with_params(
            prog,
            None,
            crate::mir::control::ir::FunctionKind::Closure,
            Some(name),
            params,
            body,
            None,
            true,
        )?;
        let clos_reg = stack.current_mut().alloc_reg();
        stack.current_mut().emit(ControlInst::MakeClosure {
            dst: clos_reg,
            fn_id,
            captures,
        });
        let slot = stack.current_mut().bind_let_local(name, prog);
        stack
            .current_mut()
            .emit(ControlInst::StoreLocal(slot, clos_reg));
        Ok(FlowState::Active(stack.current_mut().emit_nil()))
    }
}

fn lower_while(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    cond: &HirExpr,
    body: &HirStmt,
    label: Option<LabelId>,
) -> MoraResult<FlowState> {
    let (header_bb, _) = stack.current_mut().new_block(0);
    let (body_bb, _) = stack.current_mut().new_block(0);
    let (exit_bb, _) = stack.current_mut().new_block(0);

    stack.current_mut().terminate(ControlTerminator::Jump {
        target: header_bb,
        args: Vec::new(),
    });

    stack.current_mut().switch_to(header_bb);
    match super::expr::lower_expr(stack, prog, cond, false)? {
        FlowState::Active(cond_reg) => {
            let cb = stack.current_mut().alloc_reg();
            stack.current_mut().emit(ControlInst::Unary(
                cb,
                crate::mir::control::ir::UnaryOp::Truthy,
                cond_reg,
            ));
            stack.current_mut().terminate(ControlTerminator::Branch {
                cond: cb,
                then_bb: body_bb,
                then_args: Vec::new(),
                else_bb: exit_bb,
                else_args: Vec::new(),
            });
        }
        FlowState::Terminated => {}
    }

    stack.current_mut().switch_to(body_bb);
    stack.current_mut().push_lexical_scope();
    let while_scope_base = stack.current_mut().local_scopes.len() - 1;
    stack.current_mut().loop_scope_bases.push(while_scope_base);
    stack.current_mut().loop_stack.push(LoopTargets {
        label,
        continue_bb: header_bb,
        break_bb: exit_bb,
    });
    stack.current_mut().loop_depth += 1;
    let body_res = lower_stmt(stack, prog, body, false);
    stack.current_mut().loop_depth -= 1;
    stack.current_mut().loop_stack.pop();
    stack.current_mut().loop_scope_bases.pop();
    stack.current_mut().pop_lexical_scope();

    if let FlowState::Active(_) = body_res? {
        stack.current_mut().terminate(ControlTerminator::Jump {
            target: header_bb,
            args: Vec::new(),
        });
    }

    stack.current_mut().switch_to(exit_bb);
    Ok(FlowState::Active(stack.current_mut().emit_nil()))
}

fn lower_for_loop(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    var: &str,
    iterable: &HirExpr,
    body: &HirStmt,
    label: Option<LabelId>,
) -> MoraResult<FlowState> {
    let iter_reg = match super::expr::lower_expr(stack, prog, iterable, false)? {
        FlowState::Active(r) => r,
        FlowState::Terminated => return Ok(FlowState::Terminated),
    };
    let len_reg = stack.current_mut().alloc_reg();
    stack.current_mut().emit(ControlInst::Call {
        dst: len_reg,
        target: CalleeTarget::Builtin(crate::mir::control::ir::BuiltinFnId::Len),
        args: vec![iter_reg],
        named_args: Vec::new(),
    });
    let zero_reg = stack.current_mut().emit_const(ControlConst::Int(0));
    let one_reg = stack.current_mut().emit_const(ControlConst::Int(1));

    let (header_bb, header_params) = stack.current_mut().new_block(1);
    let idx_reg = header_params[0];
    let (body_bb, _) = stack.current_mut().new_block(0);
    let (step_bb, _) = stack.current_mut().new_block(0);
    let (exit_bb, _) = stack.current_mut().new_block(0);

    stack.current_mut().terminate(ControlTerminator::Jump {
        target: header_bb,
        args: vec![zero_reg],
    });

    // header(idx): cond = idx < len
    stack.current_mut().switch_to(header_bb);
    let cmp_reg = stack.current_mut().alloc_reg();
    stack.current_mut().emit(ControlInst::Binary(
        cmp_reg,
        idx_reg,
        crate::common::BinaryOp::Less,
        len_reg,
    ));
    stack.current_mut().terminate(ControlTerminator::Branch {
        cond: cmp_reg,
        then_bb: body_bb,
        then_args: Vec::new(),
        else_bb: exit_bb,
        else_args: Vec::new(),
    });

    // step: next_idx = idx + 1; jump header(next_idx)
    stack.current_mut().switch_to(step_bb);
    let next_idx = stack.current_mut().alloc_reg();
    stack.current_mut().emit(ControlInst::Binary(
        next_idx,
        idx_reg,
        crate::common::BinaryOp::Add,
        one_reg,
    ));
    stack.current_mut().terminate(ControlTerminator::Jump {
        target: header_bb,
        args: vec![next_idx],
    });

    // body: 在独立词法作用域绑定 var = iter[idx]，不覆盖同名外层变量。
    stack.current_mut().switch_to(body_bb);
    stack.current_mut().push_lexical_scope();
    let for_scope_base = stack.current_mut().local_scopes.len() - 1;
    stack.current_mut().loop_scope_bases.push(for_scope_base);
    let var_slot = stack.current_mut().bind_block_local(var, prog);
    let elem_reg = stack.current_mut().alloc_reg();
    stack
        .current_mut()
        .emit(ControlInst::Index(elem_reg, iter_reg, idx_reg));
    stack
        .current_mut()
        .emit(ControlInst::FreshLocalCell(var_slot));
    stack
        .current_mut()
        .emit(ControlInst::StoreLocal(var_slot, elem_reg));

    stack.current_mut().loop_stack.push(LoopTargets {
        label,
        continue_bb: step_bb,
        break_bb: exit_bb,
    });
    stack.current_mut().loop_depth += 1;
    let body_res = lower_stmt(stack, prog, body, false);
    stack.current_mut().loop_depth -= 1;
    stack.current_mut().loop_stack.pop();
    stack.current_mut().loop_scope_bases.pop();
    stack.current_mut().pop_lexical_scope();

    if let FlowState::Active(_) = body_res? {
        stack.current_mut().terminate(ControlTerminator::Jump {
            target: step_bb,
            args: Vec::new(),
        });
    }

    stack.current_mut().switch_to(exit_bb);
    Ok(FlowState::Active(stack.current_mut().emit_nil()))
}

fn lower_parallel(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    body: &HirStmt,
) -> MoraResult<FlowState> {
    if !stmt_has_worker(body) {
        // 纯非 worker 的 parallel 块在包围作用域内联执行，let/assign 对外可见（D121、D166），值为 Nil。
        match lower_stmt(stack, prog, body, false)? {
            FlowState::Active(_) => return Ok(FlowState::Active(stack.current_mut().emit_nil())),
            FlowState::Terminated => return Ok(FlowState::Terminated),
        }
    }

    let mut items = Vec::new();
    collect_parallel_stmts(body, &mut items);

    let mut segments: Vec<ParallelSegment> = Vec::new();
    let mut pending_workers: Vec<(
        SymId,
        crate::mir::control::ir::FnId,
        Vec<crate::mir::control::ir::CaptureSource>,
    )> = Vec::new();
    let mut pending_seq: Vec<&HirStmt> = Vec::new();
    let empty_params: Vec<HirParam> = Vec::new();

    for item in items {
        if let HirStmtKind::Worker { name, body: wbody } = &item.kind {
            if !pending_seq.is_empty() {
                let seq = std::mem::take(&mut pending_seq);
                let (fn_id, caps) = stack.lower_child_fn_over_stmts(
                    prog,
                    crate::mir::control::ir::FunctionKind::ParallelSeq,
                    None,
                    &empty_params,
                    &seq,
                    true,
                )?;
                segments.push(ParallelSegment::Sequential(fn_id, caps));
            }
            let (fn_id, caps) = stack.lower_child_fn(
                prog,
                None,
                crate::mir::control::ir::FunctionKind::Worker,
                Some(name),
                &[],
                wbody,
                None,
                true,
            )?;
            let wsym = prog.intern(name);
            pending_workers.push((wsym, fn_id, caps));
        } else {
            if !pending_workers.is_empty() {
                segments.push(ParallelSegment::WorkerBatch(std::mem::take(
                    &mut pending_workers,
                )));
            }
            pending_seq.push(item);
        }
    }

    if !pending_workers.is_empty() {
        segments.push(ParallelSegment::WorkerBatch(pending_workers));
    }
    if !pending_seq.is_empty() {
        let seq = std::mem::take(&mut pending_seq);
        let (fn_id, caps) = stack.lower_child_fn_over_stmts(
            prog,
            crate::mir::control::ir::FunctionKind::ParallelSeq,
            None,
            &empty_params,
            &seq,
            true,
        )?;
        segments.push(ParallelSegment::Sequential(fn_id, caps));
    }

    let dst = stack.current_mut().alloc_reg();
    stack
        .current_mut()
        .emit(ControlInst::Parallel { dst, segments });
    Ok(FlowState::Active(dst))
}
