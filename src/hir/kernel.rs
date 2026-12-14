//! GPU `kernel` 体降低：HIR kernel 定义到带类型的 [`KernelProgram`]（单次降级）。
//!
//! 降级只有这一份实现：类型检查（`typeck::kernel`，在 `typeck::core` 里接入）与 SSA 降低
//! （`mir::control::lower`）都消费本模块，不各自维护一套 kernel 类型规则。
//! 放在 `hir` 而不是 `mir` 的原因是依赖方向：`typeck` 可以依赖 `hir`，不能依赖
//! `mir`（执行层），否则 kernel 的静态检查会被迫下沉回 lowering。
//!
//! 降级期同时完成标量类型检查并分配值语义 [`SharedSiteId`]；后端代码生成仍留在
//! `runtime/gpu/kernel_compiler.rs`，只消费现成的 KernelProgram。

use std::collections::{HashMap, HashSet};

use crate::common::kernel_ir::{
    KernelBinOp, KernelExpr, KernelParam, KernelProgram, KernelScalarType, KernelSharedArray,
    KernelStmt, KernelUnaryOp, SharedSiteId,
};
use crate::common::{BinaryOp, DType, Literal};
use crate::hir::error::HirParseError;
use crate::hir::{HirBuiltinOp, HirCallee, HirExpr, HirExprKind, HirPlace, HirStmt, HirStmtKind};

struct KernelLowerCtx {
    kernel_name: String,
    scalar_params: HashMap<String, (usize, KernelScalarType)>,
    buf_params: HashMap<String, (usize, KernelScalarType)>,
    shared_arrays: HashMap<String, (usize, KernelScalarType)>,
    locals: HashMap<String, KernelScalarType>,
    mutable_locals: HashSet<String>,
    /// 本地单调分配的共享内存站点身份（随 MORABC02 v4 持久化）。
    /// 表达式降低走 &self（只读遍历），身份分配是唯一内部可变状态，故用 Cell。
    next_shared_site: std::cell::Cell<u32>,
}

impl KernelLowerCtx {
    fn new(name: &str, params: &[KernelParam], shared: &[KernelSharedArray]) -> Self {
        let mut scalar_params = HashMap::new();
        let mut buf_params = HashMap::new();
        for (idx, p) in params.iter().enumerate() {
            if let Some(st) = p.ty.scalar_type() {
                scalar_params.insert(p.name.clone(), (idx, st));
            } else if let Some(bst) = p.ty.buffer_scalar_type() {
                buf_params.insert(p.name.clone(), (idx, bst));
            }
        }
        let mut shared_arrays = HashMap::new();
        for (idx, s) in shared.iter().enumerate() {
            shared_arrays.insert(s.name.clone(), (idx, s.elem_ty));
        }
        Self {
            kernel_name: name.to_string(),
            scalar_params,
            buf_params,
            shared_arrays,
            locals: HashMap::new(),
            mutable_locals: HashSet::new(),
            next_shared_site: std::cell::Cell::new(0),
        }
    }

    /// 分配一个新的共享内存站点身份（单调递增、不复用）。
    fn alloc_shared_site(&self) -> SharedSiteId {
        let id = SharedSiteId(self.next_shared_site.get());
        self.next_shared_site.set(id.0 + 1);
        id
    }

    fn lower_block(&mut self, stmts: &[HirStmt]) -> Result<Vec<KernelStmt>, HirParseError> {
        let mut out = Vec::new();
        for stmt in stmts {
            self.lower_stmt(stmt, &mut out)?;
        }
        Ok(out)
    }

    fn lower_stmt(
        &mut self,
        stmt: &HirStmt,
        out: &mut Vec<KernelStmt>,
    ) -> Result<(), HirParseError> {
        match &stmt.kind {
            HirStmtKind::Block(items) => {
                for item in items {
                    self.lower_stmt(item, out)?;
                }
                Ok(())
            }
            HirStmtKind::Let {
                name,
                mutable,
                type_hint,
                value,
                ..
            } => {
                let Some(value) = value else {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': local '{}' has no initializer",
                        self.kernel_name, name
                    )));
                };
                let expected = match type_hint {
                    Some(h) => Some(hint_to_kernel_scalar(h.to_type(), &self.kernel_name, name)?),
                    None => None,
                };
                let expr = self.lower_expr(value, expected)?;
                let ty = expr.ty();
                if let Some(exp) = expected
                    && exp != ty
                {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': local '{}' annotated as {} but initialized with {}",
                        self.kernel_name,
                        name,
                        exp.canonical_name(),
                        ty.canonical_name()
                    )));
                }
                self.locals.insert(name.clone(), ty);
                if *mutable {
                    self.mutable_locals.insert(name.clone());
                } else {
                    self.mutable_locals.remove(name);
                }
                out.push(KernelStmt::Let {
                    name: name.clone(),
                    ty,
                    expr,
                });
                Ok(())
            }
            HirStmtKind::Assign { target, value } => match target {
                HirPlace::Local(target) => {
                    let Some(&target_ty) = self.locals.get(target) else {
                        return Err(HirParseError::new(format!(
                            "kernel '{}': cannot assign to undeclared local '{}' (parameters are read-only; declare with 'let mut')",
                            self.kernel_name, target
                        )));
                    };
                    if !self.mutable_locals.contains(target) {
                        return Err(HirParseError::new(format!(
                            "kernel '{}': cannot assign to immutable local '{}'; declare it with 'let mut'",
                            self.kernel_name, target
                        )));
                    }
                    let expr = self.lower_expr(value, Some(target_ty))?;
                    if expr.ty() != target_ty {
                        return Err(HirParseError::new(format!(
                            "kernel '{}': cannot assign {} to local '{}' of type {}",
                            self.kernel_name,
                            expr.ty().canonical_name(),
                            target,
                            target_ty.canonical_name()
                        )));
                    }
                    out.push(KernelStmt::Assign {
                        name: target.clone(),
                        expr,
                    });
                    Ok(())
                }
                HirPlace::Index { object, index } => {
                    let HirPlace::Local(buf_name) = object.as_ref() else {
                        return Err(HirParseError::new(format!(
                            "kernel '{}': store target must be a buffer parameter or shared array name",
                            self.kernel_name
                        )));
                    };
                    enum StoreTarget {
                        Global(usize, KernelScalarType),
                        Shared(usize, KernelScalarType),
                    }
                    let target = if let Some(&(buf_param, elem_ty)) = self.buf_params.get(buf_name)
                    {
                        StoreTarget::Global(buf_param, elem_ty)
                    } else if let Some(&(shared_idx, elem_ty)) = self.shared_arrays.get(buf_name) {
                        StoreTarget::Shared(shared_idx, elem_ty)
                    } else {
                        return Err(HirParseError::new(format!(
                            "kernel '{}': '{}' is not a buffer parameter or shared array",
                            self.kernel_name, buf_name
                        )));
                    };
                    let elem_ty = match target {
                        StoreTarget::Global(_, t) | StoreTarget::Shared(_, t) => t,
                    };
                    let idx_expr = self.lower_expr(index, Some(KernelScalarType::I32))?;
                    if idx_expr.ty() != KernelScalarType::I32 {
                        return Err(HirParseError::new(format!(
                            "kernel '{}': buffer index into '{}' must be i32, got {}",
                            self.kernel_name,
                            buf_name,
                            idx_expr.ty().canonical_name()
                        )));
                    }
                    let val_expr = self.lower_expr(value, Some(elem_ty))?;
                    if val_expr.ty() != elem_ty {
                        return Err(HirParseError::new(format!(
                            "kernel '{}': buffer '{}' expects {} elements, got {}",
                            self.kernel_name,
                            buf_name,
                            elem_ty.canonical_name(),
                            val_expr.ty().canonical_name()
                        )));
                    }
                    match target {
                        StoreTarget::Global(buf_param, _) => out.push(KernelStmt::Store {
                            buf_param,
                            index: idx_expr,
                            value: val_expr,
                        }),
                        StoreTarget::Shared(shared_idx, _) => out.push(KernelStmt::StoreShared {
                            site_id: self.alloc_shared_site(),
                            shared_idx,
                            index: idx_expr,
                            value: val_expr,
                        }),
                    }
                    Ok(())
                }
                HirPlace::Field { .. } => Err(HirParseError::new(format!(
                    "kernel '{}': field assignment is not supported in GPU kernels",
                    self.kernel_name
                ))),
            },
            HirStmtKind::While {
                cond, body, label, ..
            } => {
                if label.is_some() {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': labeled loops are not supported in GPU kernels",
                        self.kernel_name
                    )));
                }
                let cond_expr = self.lower_expr(cond, Some(KernelScalarType::Bool))?;
                if cond_expr.ty() != KernelScalarType::Bool {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': 'while' condition must be bool, got {}",
                        self.kernel_name,
                        cond_expr.ty().canonical_name()
                    )));
                }
                let saved = self.locals.clone();
                let mut loop_body = Vec::new();
                self.lower_stmt(body, &mut loop_body)?;
                self.locals = saved;
                out.push(KernelStmt::While {
                    cond: cond_expr,
                    body: loop_body,
                });
                Ok(())
            }
            HirStmtKind::Loop {
                var,
                iterable,
                body,
                label,
                ..
            } => {
                if label.is_some() {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': labeled loops are not supported in GPU kernels",
                        self.kernel_name
                    )));
                }
                // 只支持 for i in range(stop) 与 for i in range(start, stop)。
                let (start_expr, stop_expr) = match &iterable.kind {
                    HirExprKind::Call {
                        callee: HirCallee::Name(n) | HirCallee::Var(n),
                        args,
                        named_args,
                    } if n == "range"
                        && named_args.is_empty()
                        && (args.len() == 1 || args.len() == 2) =>
                    {
                        if args.len() == 1 {
                            (
                                KernelExpr::ConstI32(0),
                                self.lower_expr(&args[0], Some(KernelScalarType::I32))?,
                            )
                        } else {
                            (
                                self.lower_expr(&args[0], Some(KernelScalarType::I32))?,
                                self.lower_expr(&args[1], Some(KernelScalarType::I32))?,
                            )
                        }
                    }
                    _ => {
                        return Err(HirParseError::new(format!(
                            "kernel '{}': 'for' loops inside GPU kernels must iterate over range(stop) or range(start, stop)",
                            self.kernel_name
                        )));
                    }
                };
                if start_expr.ty() != KernelScalarType::I32
                    || stop_expr.ty() != KernelScalarType::I32
                {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': range bounds in 'for' loop must be i32",
                        self.kernel_name
                    )));
                }
                let end_var = format!("__k_end_{var}");
                out.push(KernelStmt::Let {
                    name: var.clone(),
                    ty: KernelScalarType::I32,
                    expr: start_expr,
                });
                out.push(KernelStmt::Let {
                    name: end_var.clone(),
                    ty: KernelScalarType::I32,
                    expr: stop_expr,
                });
                let saved = self.locals.clone();
                self.locals.insert(var.clone(), KernelScalarType::I32);
                self.locals.insert(end_var.clone(), KernelScalarType::I32);
                let mut loop_body = Vec::new();
                self.lower_stmt(body, &mut loop_body)?;
                loop_body.push(KernelStmt::Assign {
                    name: var.clone(),
                    expr: KernelExpr::Binary {
                        op: KernelBinOp::Add,
                        lhs: Box::new(KernelExpr::Var(var.clone(), KernelScalarType::I32)),
                        rhs: Box::new(KernelExpr::ConstI32(1)),
                        ty: KernelScalarType::I32,
                    },
                });
                self.locals = saved;
                out.push(KernelStmt::While {
                    cond: KernelExpr::Binary {
                        op: KernelBinOp::Lt,
                        lhs: Box::new(KernelExpr::Var(var.clone(), KernelScalarType::I32)),
                        rhs: Box::new(KernelExpr::Var(end_var, KernelScalarType::I32)),
                        ty: KernelScalarType::Bool,
                    },
                    body: loop_body,
                });
                Ok(())
            }
            // 语句位置的调用：sync_threads() 是唯一合法的语句形式调用。
            HirStmtKind::Expr(expr) => match &expr.kind {
                HirExprKind::Call {
                    callee: HirCallee::Name(n) | HirCallee::Var(n),
                    args,
                    named_args,
                } if n == "sync_threads" => {
                    if !args.is_empty() || !named_args.is_empty() {
                        return Err(HirParseError::new(format!(
                            "kernel '{}': sync_threads() takes 0 arguments",
                            self.kernel_name
                        )));
                    }
                    out.push(KernelStmt::SyncThreads);
                    Ok(())
                }
                HirExprKind::If {
                    cond,
                    then_branch,
                    else_branch,
                } => {
                    let cond_expr = self.lower_expr(cond, Some(KernelScalarType::Bool))?;
                    if cond_expr.ty() != KernelScalarType::Bool {
                        return Err(HirParseError::new(format!(
                            "kernel '{}': 'if' condition must be bool, got {}",
                            self.kernel_name,
                            cond_expr.ty().canonical_name()
                        )));
                    }
                    let saved = self.locals.clone();
                    let mut then_body = Vec::new();
                    self.lower_stmt(then_branch, &mut then_body)?;
                    self.locals = saved.clone();
                    let mut else_body = Vec::new();
                    if let Some(el) = else_branch {
                        self.lower_stmt(el, &mut else_body)?;
                    }
                    self.locals = saved;
                    out.push(KernelStmt::If {
                        cond: cond_expr,
                        then_body,
                        else_body,
                    });
                    Ok(())
                }
                _ => Err(HirParseError::new(format!(
                    "kernel '{}': unsupported statement form in GPU kernel body ({:?})",
                    self.kernel_name,
                    std::mem::discriminant(&expr.kind)
                ))),
            },
            other => Err(HirParseError::new(format!(
                "kernel '{}': unsupported statement form in GPU kernel body ({:?})",
                self.kernel_name,
                std::mem::discriminant(other)
            ))),
        }
    }

    fn lower_expr(
        &self,
        expr: &HirExpr,
        expected: Option<KernelScalarType>,
    ) -> Result<KernelExpr, HirParseError> {
        match &expr.kind {
            HirExprKind::Literal(lit) => match lit {
                Literal::Int(n, _) | Literal::TypedInt(n, _, _) => {
                    Ok(KernelExpr::ConstI32(*n as i32))
                }
                Literal::Float(v, _) => {
                    if expected == Some(KernelScalarType::F32) {
                        Ok(KernelExpr::ConstF32(*v as f32))
                    } else {
                        Ok(KernelExpr::ConstF64(*v))
                    }
                }
                Literal::TypedFloat(v, DType::F32, _) => Ok(KernelExpr::ConstF32(*v as f32)),
                Literal::TypedFloat(v, _, _) => Ok(KernelExpr::ConstF64(*v)),
                Literal::Bool(b, _) => Ok(KernelExpr::ConstBool(*b)),
                other => Err(HirParseError::new(format!(
                    "kernel '{}': unsupported literal '{other:?}' in GPU kernel",
                    self.kernel_name
                ))),
            },
            HirExprKind::Variable(name) => {
                if let Some(&ty) = self.locals.get(name) {
                    return Ok(KernelExpr::Var(name.clone(), ty));
                }
                if let Some(&(idx, ty)) = self.scalar_params.get(name) {
                    return Ok(KernelExpr::Param(idx, ty));
                }
                if self.buf_params.contains_key(name) || self.shared_arrays.contains_key(name) {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': buffer/shared array '{}' must be indexed as '{}[idx]'",
                        self.kernel_name, name, name
                    )));
                }
                Err(HirParseError::new(format!(
                    "kernel '{}': undefined variable '{}' in GPU kernel",
                    self.kernel_name, name
                )))
            }
            HirExprKind::Or { left, right } => {
                let l = self.lower_expr(left, Some(KernelScalarType::Bool))?;
                let r = self.lower_expr(right, Some(KernelScalarType::Bool))?;
                if l.ty() != KernelScalarType::Bool || r.ty() != KernelScalarType::Bool {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': 'or' requires bool operands",
                        self.kernel_name
                    )));
                }
                Ok(KernelExpr::Binary {
                    op: KernelBinOp::Or,
                    lhs: Box::new(l),
                    rhs: Box::new(r),
                    ty: KernelScalarType::Bool,
                })
            }
            HirExprKind::And { left, right } => {
                let l = self.lower_expr(left, Some(KernelScalarType::Bool))?;
                let r = self.lower_expr(right, Some(KernelScalarType::Bool))?;
                if l.ty() != KernelScalarType::Bool || r.ty() != KernelScalarType::Bool {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': 'and' requires bool operands",
                        self.kernel_name
                    )));
                }
                Ok(KernelExpr::Binary {
                    op: KernelBinOp::And,
                    lhs: Box::new(l),
                    rhs: Box::new(r),
                    ty: KernelScalarType::Bool,
                })
            }
            HirExprKind::Binary { left, op, right } => {
                self.lower_binary(left, *op, right, expected)
            }
            HirExprKind::Index { object, index } => {
                // HIR 里 obj[idx] 是独立 Index 表达式（旧前端编码为 "[]" 调用）。
                let HirExprKind::Variable(buf_name) = &object.kind else {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': index target must be a buffer parameter or shared array",
                        self.kernel_name
                    )));
                };
                let idx_expr = self.lower_expr(index, Some(KernelScalarType::I32))?;
                if idx_expr.ty() != KernelScalarType::I32 {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': buffer index into '{}' must be i32, got {}",
                        self.kernel_name,
                        buf_name,
                        idx_expr.ty().canonical_name()
                    )));
                }
                if let Some(&(buf_param, elem_ty)) = self.buf_params.get(buf_name) {
                    Ok(KernelExpr::Load {
                        buf_param,
                        index: Box::new(idx_expr),
                        elem_ty,
                    })
                } else if let Some(&(shared_idx, elem_ty)) = self.shared_arrays.get(buf_name) {
                    Ok(KernelExpr::LoadShared {
                        site_id: self.alloc_shared_site(),
                        shared_idx,
                        index: Box::new(idx_expr),
                        elem_ty,
                    })
                } else {
                    Err(HirParseError::new(format!(
                        "kernel '{}': '{}' is not a buffer parameter or shared array",
                        self.kernel_name, buf_name
                    )))
                }
            }
            HirExprKind::Call {
                callee,
                args,
                named_args,
            } => {
                if !named_args.is_empty() {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': keyword arguments are not supported inside GPU kernels",
                        self.kernel_name
                    )));
                }
                match callee {
                    HirCallee::Builtin(HirBuiltinOp::Neg) if args.len() == 1 => {
                        let inner = self.lower_expr(&args[0], expected)?;
                        let ty = inner.ty();
                        if ty == KernelScalarType::Bool {
                            return Err(HirParseError::new(format!(
                                "kernel '{}': unary '-' cannot negate bool",
                                self.kernel_name
                            )));
                        }
                        Ok(KernelExpr::Unary {
                            op: KernelUnaryOp::Neg,
                            arg: Box::new(inner),
                            ty,
                        })
                    }
                    HirCallee::Builtin(HirBuiltinOp::Not) if args.len() == 1 => {
                        let inner = self.lower_expr(&args[0], Some(KernelScalarType::Bool))?;
                        if inner.ty() != KernelScalarType::Bool {
                            return Err(HirParseError::new(format!(
                                "kernel '{}': unary '!' / 'not' requires bool operand",
                                self.kernel_name
                            )));
                        }
                        Ok(KernelExpr::Unary {
                            op: KernelUnaryOp::Not,
                            arg: Box::new(inner),
                            ty: KernelScalarType::Bool,
                        })
                    }
                    HirCallee::Name(n) | HirCallee::Var(n) => {
                        self.lower_intrinsic_call(n, args, expected)
                    }
                    _ => Err(HirParseError::new(format!(
                        "kernel '{}': dynamic function calls are not allowed inside GPU kernels",
                        self.kernel_name
                    ))),
                }
            }
            HirExprKind::MethodCall {
                receiver,
                method,
                args,
                named_args,
            } => {
                if !named_args.is_empty() {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': keyword arguments are not supported inside GPU kernels",
                        self.kernel_name
                    )));
                }
                if matches!(&receiver.kind, HirExprKind::Variable(m) if m == "math") {
                    return self.lower_intrinsic_call(method, args, expected);
                }
                Err(HirParseError::new(format!(
                    "kernel '{}': unsupported method call '.{}' in GPU kernel",
                    self.kernel_name, method
                )))
            }
            other => Err(HirParseError::new(format!(
                "kernel '{}': unsupported expression in GPU kernel ({:?})",
                self.kernel_name,
                std::mem::discriminant(other)
            ))),
        }
    }

    fn lower_intrinsic_call(
        &self,
        name: &str,
        args: &[HirExpr],
        expected: Option<KernelScalarType>,
    ) -> Result<KernelExpr, HirParseError> {
        match name {
            "global_id" | "global_id_x" if args.is_empty() => Ok(KernelExpr::GlobalId),
            "global_id_y" if args.is_empty() => Ok(KernelExpr::GlobalIdY),
            "global_id_z" if args.is_empty() => Ok(KernelExpr::GlobalIdZ),
            "block_idx" | "block_idx_x" if args.is_empty() => Ok(KernelExpr::BlockIdx),
            "block_idx_y" if args.is_empty() => Ok(KernelExpr::BlockIdxY),
            "block_idx_z" if args.is_empty() => Ok(KernelExpr::BlockIdxZ),
            "thread_idx" | "thread_idx_x" if args.is_empty() => Ok(KernelExpr::ThreadIdx),
            "thread_idx_y" if args.is_empty() => Ok(KernelExpr::ThreadIdxY),
            "thread_idx_z" if args.is_empty() => Ok(KernelExpr::ThreadIdxZ),
            "block_dim" | "block_dim_x" if args.is_empty() => Ok(KernelExpr::BlockDim),
            "block_dim_y" if args.is_empty() => Ok(KernelExpr::BlockDimY),
            "block_dim_z" if args.is_empty() => Ok(KernelExpr::BlockDimZ),
            "grid_dim" | "grid_dim_x" if args.is_empty() => Ok(KernelExpr::GridDim),
            "grid_dim_y" if args.is_empty() => Ok(KernelExpr::GridDimY),
            "grid_dim_z" if args.is_empty() => Ok(KernelExpr::GridDimZ),
            "exp" | "sqrt" | "tanh" if args.len() == 1 => {
                let inner = self.lower_expr(&args[0], expected)?;
                if !inner.ty().is_float() {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': '{name}(x)' requires f32 or f64 argument, got {}",
                        self.kernel_name,
                        inner.ty().canonical_name()
                    )));
                }
                let op = match name {
                    "exp" => KernelUnaryOp::Exp,
                    "sqrt" => KernelUnaryOp::Sqrt,
                    "tanh" => KernelUnaryOp::Tanh,
                    _ => unreachable!(),
                };
                let ty = inner.ty();
                Ok(KernelExpr::Unary {
                    op,
                    arg: Box::new(inner),
                    ty,
                })
            }
            "abs" if args.len() == 1 => {
                let inner = self.lower_expr(&args[0], expected)?;
                let ty = inner.ty();
                if ty == KernelScalarType::Bool {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': 'abs(x)' requires numeric argument",
                        self.kernel_name
                    )));
                }
                Ok(KernelExpr::Unary {
                    op: KernelUnaryOp::Abs,
                    arg: Box::new(inner),
                    ty,
                })
            }
            "f32" if args.len() == 1 => {
                let inner = self.lower_expr(&args[0], Some(KernelScalarType::F32))?;
                if inner.ty() == KernelScalarType::F32 {
                    Ok(inner)
                } else if inner.ty() == KernelScalarType::Bool {
                    Err(HirParseError::new(format!(
                        "kernel '{}': cannot cast bool to f32",
                        self.kernel_name
                    )))
                } else {
                    Ok(KernelExpr::Unary {
                        op: KernelUnaryOp::ToF32,
                        arg: Box::new(inner),
                        ty: KernelScalarType::F32,
                    })
                }
            }
            "f64" | "float" if args.len() == 1 => {
                let inner = self.lower_expr(&args[0], Some(KernelScalarType::F64))?;
                if inner.ty() == KernelScalarType::F64 {
                    Ok(inner)
                } else if inner.ty() == KernelScalarType::Bool {
                    Err(HirParseError::new(format!(
                        "kernel '{}': cannot cast bool to f64",
                        self.kernel_name
                    )))
                } else {
                    Ok(KernelExpr::Unary {
                        op: KernelUnaryOp::ToF64,
                        arg: Box::new(inner),
                        ty: KernelScalarType::F64,
                    })
                }
            }
            "i32" | "int" if args.len() == 1 => {
                let inner = self.lower_expr(&args[0], Some(KernelScalarType::I32))?;
                if inner.ty() == KernelScalarType::I32 {
                    Ok(inner)
                } else if inner.ty() == KernelScalarType::Bool {
                    Err(HirParseError::new(format!(
                        "kernel '{}': cannot cast bool to i32",
                        self.kernel_name
                    )))
                } else {
                    Ok(KernelExpr::Unary {
                        op: KernelUnaryOp::ToI32,
                        arg: Box::new(inner),
                        ty: KernelScalarType::I32,
                    })
                }
            }
            "max" | "min" if args.len() == 2 => {
                let (l, r) = self.lower_matched_pair(&args[0], &args[1], expected)?;
                if l.ty() == KernelScalarType::Bool {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': '{name}' requires numeric operands",
                        self.kernel_name
                    )));
                }
                let ty = l.ty();
                Ok(KernelExpr::Binary {
                    op: if name == "max" {
                        KernelBinOp::Max
                    } else {
                        KernelBinOp::Min
                    },
                    lhs: Box::new(l),
                    rhs: Box::new(r),
                    ty,
                })
            }
            other => Err(HirParseError::new(format!(
                "kernel '{}': unknown GPU kernel intrinsic '{other}' (arity {})",
                self.kernel_name,
                args.len()
            ))),
        }
    }

    fn lower_matched_pair(
        &self,
        left: &HirExpr,
        right: &HirExpr,
        expected: Option<KernelScalarType>,
    ) -> Result<(KernelExpr, KernelExpr), HirParseError> {
        let left_is_untyped_float = matches!(left.kind, HirExprKind::Literal(Literal::Float(_, _)));
        let right_is_untyped_float =
            matches!(right.kind, HirExprKind::Literal(Literal::Float(_, _)));

        if left_is_untyped_float && !right_is_untyped_float {
            let r = self.lower_expr(right, expected)?;
            let l = self.lower_expr(left, Some(r.ty()))?;
            if l.ty() != r.ty() {
                return Err(HirParseError::new(format!(
                    "kernel '{}': operand type mismatch ({} vs {})",
                    self.kernel_name,
                    l.ty().canonical_name(),
                    r.ty().canonical_name()
                )));
            }
            return Ok((l, r));
        }
        let l = self.lower_expr(left, expected)?;
        let r_expected = if right_is_untyped_float {
            Some(l.ty())
        } else {
            expected
        };
        let r = self.lower_expr(right, r_expected)?;
        if l.ty() != r.ty() {
            return Err(HirParseError::new(format!(
                "kernel '{}': operand type mismatch ({} vs {})",
                self.kernel_name,
                l.ty().canonical_name(),
                r.ty().canonical_name()
            )));
        }
        Ok((l, r))
    }

    fn lower_binary(
        &self,
        left: &HirExpr,
        op: BinaryOp,
        right: &HirExpr,
        expected: Option<KernelScalarType>,
    ) -> Result<KernelExpr, HirParseError> {
        let arith_hint = match op {
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => {
                expected
            }
            BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor
            | BinaryOp::Shl
            | BinaryOp::Shr => Some(KernelScalarType::I32),
            _ => None,
        };
        let (l, r) = self.lower_matched_pair(left, right, arith_hint)?;
        let operand_ty = l.ty();
        let (kop, out_ty) = match op {
            BinaryOp::Add => (KernelBinOp::Add, operand_ty),
            BinaryOp::Sub => (KernelBinOp::Sub, operand_ty),
            BinaryOp::Mul => (KernelBinOp::Mul, operand_ty),
            BinaryOp::Div => (KernelBinOp::Div, operand_ty),
            BinaryOp::Mod => {
                if operand_ty != KernelScalarType::I32 {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': '%' remainder requires i32 operands, got {}",
                        self.kernel_name,
                        operand_ty.canonical_name()
                    )));
                }
                (KernelBinOp::Rem, KernelScalarType::I32)
            }
            BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor
            | BinaryOp::Shl
            | BinaryOp::Shr => {
                if operand_ty != KernelScalarType::I32 {
                    return Err(HirParseError::new(format!(
                        "kernel '{}': bitwise operator '{op:?}' requires i32 operands, got {}",
                        self.kernel_name,
                        operand_ty.canonical_name()
                    )));
                }
                let bop = match op {
                    BinaryOp::BitAnd => KernelBinOp::BitAnd,
                    BinaryOp::BitOr => KernelBinOp::BitOr,
                    BinaryOp::BitXor => KernelBinOp::BitXor,
                    BinaryOp::Shl => KernelBinOp::Shl,
                    BinaryOp::Shr => KernelBinOp::Shr,
                    _ => unreachable!(),
                };
                (bop, KernelScalarType::I32)
            }
            BinaryOp::Less => (KernelBinOp::Lt, KernelScalarType::Bool),
            BinaryOp::LessEqual => (KernelBinOp::Le, KernelScalarType::Bool),
            BinaryOp::Greater => (KernelBinOp::Gt, KernelScalarType::Bool),
            BinaryOp::GreaterEqual => (KernelBinOp::Ge, KernelScalarType::Bool),
            BinaryOp::Equal => (KernelBinOp::Eq, KernelScalarType::Bool),
            BinaryOp::NotEqual => (KernelBinOp::Ne, KernelScalarType::Bool),
            other => {
                return Err(HirParseError::new(format!(
                    "kernel '{}': operator '{other:?}' is not supported inside GPU kernels",
                    self.kernel_name
                )));
            }
        };
        if matches!(
            kop,
            KernelBinOp::Add
                | KernelBinOp::Sub
                | KernelBinOp::Mul
                | KernelBinOp::Div
                | KernelBinOp::Lt
                | KernelBinOp::Le
                | KernelBinOp::Gt
                | KernelBinOp::Ge
        ) && operand_ty == KernelScalarType::Bool
        {
            return Err(HirParseError::new(format!(
                "kernel '{}': operator '{op:?}' requires numeric operands",
                self.kernel_name
            )));
        }
        Ok(KernelExpr::Binary {
            op: kop,
            lhs: Box::new(l),
            rhs: Box::new(r),
            ty: out_ty,
        })
    }
}

fn hint_to_kernel_scalar(
    ty: &crate::common::types::Type,
    kernel_name: &str,
    local_name: &str,
) -> Result<KernelScalarType, HirParseError> {
    match ty {
        crate::common::types::Type::Int | crate::common::types::Type::Scalar(DType::I32) => {
            Ok(KernelScalarType::I32)
        }
        crate::common::types::Type::Scalar(DType::F32) => Ok(KernelScalarType::F32),
        crate::common::types::Type::Float => Ok(KernelScalarType::F64),
        crate::common::types::Type::Bool => Ok(KernelScalarType::Bool),
        other => Err(HirParseError::new(format!(
            "kernel '{kernel_name}': local '{local_name}' type '{}' is not supported in GPU kernels (expected i32, f32, f64, or bool)",
            other.name()
        ))),
    }
}

/// 把 HIR kernel 定义降低为带类型与 SharedSiteId 的 KernelProgram。
///
/// 唯一的降级入口：`typeck::kernel` 用它做静态检查，`mir::control::lower`
/// 用它产出可执行 IR。
pub(crate) fn lower_hir_kernel(
    name: &str,
    params: &[KernelParam],
    shared: &[KernelSharedArray],
    body: &[HirStmt],
) -> Result<KernelProgram, HirParseError> {
    let mut ctx = KernelLowerCtx::new(name, params, shared);
    let stmts = ctx.lower_block(body)?;
    Ok(KernelProgram {
        name: name.to_string(),
        params: params.to_vec(),
        shared: shared.to_vec(),
        body: stmts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::{NodeIdGen, parse_hir};

    fn assert_kernel_error(source: &str, expected: &str) {
        let mut ids = NodeIdGen::new();
        let program = parse_hir(source, &mut ids).expect("kernel source must lower to HIR");
        let HirStmtKind::KernelDef {
            name,
            params,
            shared,
            body,
        } = &program.stmts[0].kind
        else {
            panic!("expected one kernel definition");
        };
        let error = lower_hir_kernel(name, params, shared, body)
            .expect_err("invalid kernel body must fail lowering");
        assert!(
            std::any::type_name_of_val(&error).contains("hir::error::HirParseError"),
            "kernel lowering must return the HIR-local error: {error:?}"
        );
        assert_eq!(error.message(), expected);
        assert_eq!(error.to_string(), format!("parse error: {expected}"));
    }

    #[test]
    fn kernel_errors_remain_hir_local_and_preserve_display_text() {
        let cases = [
            (
                "kernel k() { let x = missing }",
                "kernel 'k': undefined variable 'missing' in GPU kernel",
            ),
            (
                "kernel k() { let x: string = \"s\" }",
                "kernel 'k': local 'x' type 'string' is not supported in GPU kernels (expected i32, f32, f64, or bool)",
            ),
            (
                "kernel k() { sync_threads(1) }",
                "kernel 'k': sync_threads() takes 0 arguments",
            ),
            (
                "kernel k() { let x = true + false }",
                "kernel 'k': operator 'Add' requires numeric operands",
            ),
            (
                "kernel k(out: buf<f32>) { out[true] = 1.0 }",
                "kernel 'k': buffer index into 'out' must be i32, got bool",
            ),
        ];
        for (source, expected) in cases {
            assert_kernel_error(source, expected);
        }
    }
}
