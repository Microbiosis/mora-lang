//! Checking rules that push an expected type into real owned HIR.

use crate::common::Span;
use crate::common::types::{Type, TypeId};
use crate::hir::{HirExpr, HirExprKind, HirProgram, HirStmt, HirStmtKind};

use super::type_util::literal_type;
use super::{BranchSide, Checker, CoreError};

impl Checker<'_> {
    /// Check an expression against a caller-supplied arena type.
    ///
    /// `TypeId` records structural arena identity, not checker provenance: the
    /// same id may have been interned by the caller before an internally
    /// inferred type hash-consed to it. Every public expected type therefore
    /// crosses the foreign import boundary. Checker-internal bidirectional flow
    /// uses [`Self::check_expr`] with an already-internal `Type` instead.
    pub fn check(&mut self, expr: &HirExpr, expected: TypeId) -> Result<TypeId, CoreError> {
        let expected_ty = self.arena.resolve(expected).clone();
        let expected_ty = self.import_foreign_type(&expected_ty);
        self.validate_success_type(&expected_ty, expr.span.span)?;
        let checked = self.check_expr(expr, &expected_ty)?;
        self.intern_success(checked, expr.span.span)
    }

    pub fn check_program(&mut self, program: &HirProgram) -> Result<TypeId, CoreError> {
        self.predeclare_program(program)?;
        let mut last = Type::Nil;
        let mut span = Span::default();
        for stmt in &program.stmts {
            span = stmt.span.span;
            last = self.infer_stmt(stmt)?;
        }
        self.intern_success(last, span)
    }

    /// Check with an expected type already in the checker's internal meta space.
    ///
    /// This is the internal bidirectional entry point. Public callers must use
    /// [`Self::check`], which imports arena ids because structural interning
    /// cannot prove where a type originated.
    pub(super) fn check_expr(
        &mut self,
        expr: &HirExpr,
        expected: &Type,
    ) -> Result<Type, CoreError> {
        if self.expr_depth >= crate::hir::MAX_EXPR_NESTING {
            if self.recovery_mode {
                if !self.depth_error_reported {
                    self.depth_error_reported = true;
                    self.push_hm_error(
                        crate::typeck::solver::error::TypeError::UnificationFailure {
                            expected: format!(
                                "expression nesting <= {} (MAX_NESTING_DEPTH)",
                                crate::hir::MAX_EXPR_NESTING
                            ),
                            got: "nesting too deep".to_string(),
                            span: Some(expr.span.span),
                        },
                    );
                }
                return Ok(self.record_expr_ty(expr.id(), Type::Unknown));
            }
            return Err(self.core_error(
                CoreError::malformed(expr.span.span, "expression nesting exceeds the HIR limit"),
                expr.span.span,
            ));
        }
        self.expr_depth += 1;
        let result = self.check_expr_inner(expr, expected);
        self.expr_depth -= 1;
        if let Ok(ref ty) = result {
            let id = self.arena.intern(ty.clone());
            self.record_expr(expr.id(), id);
        }
        result
    }

    fn check_expr_inner(&mut self, expr: &HirExpr, expected: &Type) -> Result<Type, CoreError> {
        let expected_resolved = self.apply(expected);
        match &expr.kind {
            HirExprKind::Literal(literal) => {
                self.constrain_subtype_or_recover(
                    literal_type(literal),
                    expected_resolved.clone(),
                    expr.span.span,
                    None,
                )?;
                Ok(self.apply(&expected_resolved))
            }
            HirExprKind::Variable(name) => {
                let actual = self.infer_variable(name, expr.span.span)?;
                self.constrain_subtype_or_recover(
                    actual,
                    expected_resolved.clone(),
                    expr.span.span,
                    None,
                )?;
                Ok(self.apply(&expected_resolved))
            }
            HirExprKind::List(items) => match &expected_resolved {
                Type::List(element)
                    if items
                        .iter()
                        .any(|item| matches!(item.kind, HirExprKind::Closure { .. })) =>
                {
                    for item in items {
                        self.check_expr(item, element)?;
                    }
                    Ok(self.apply(&expected_resolved))
                }
                Type::List(_) => {
                    let (element, mismatch) = self.infer_homogeneous_elements(items.iter())?;
                    if let Some(mismatch) = mismatch {
                        self.report_homogeneity_mismatch(mismatch, None);
                        return Ok(Type::Unknown);
                    }
                    if super::type_util::is_unknown_like(&element) {
                        return Ok(Type::Unknown);
                    }
                    let actual = Type::List(Box::new(element));
                    self.constrain_subtype_or_recover(
                        actual,
                        expected_resolved.clone(),
                        expr.span.span,
                        None,
                    )?;
                    Ok(self.apply(&expected_resolved))
                }
                _ => self.check_via_infer(expr, &expected_resolved),
            },
            HirExprKind::Dict(entries) => match &expected_resolved {
                Type::Dict(key, value) => {
                    self.constrain_subtype_or_recover(
                        Type::String,
                        (**key).clone(),
                        expr.span.span,
                        None,
                    )?;
                    for (entry_key, _) in entries {
                        self.record_dict_key(entry_key);
                    }
                    if entries
                        .iter()
                        .any(|(_, value)| matches!(value.kind, HirExprKind::Closure { .. }))
                    {
                        for (_, entry_value) in entries {
                            self.check_expr(entry_value, value)?;
                        }
                        return Ok(self.apply(&expected_resolved));
                    }
                    let (value_ty, mismatch) =
                        self.infer_homogeneous_elements(entries.iter().map(|(_, value)| value))?;
                    if let Some(mismatch) = mismatch {
                        let index = mismatch.index;
                        let key = entries
                            .get(index)
                            .map(|(key, _)| super::type_util::dict_key_text(key))
                            .unwrap_or_else(|| "<key>".to_string());
                        self.report_homogeneity_mismatch(mismatch, Some(key));
                        return Ok(Type::Unknown);
                    }
                    if super::type_util::is_unknown_like(&value_ty) {
                        return Ok(Type::Unknown);
                    }
                    let actual = Type::Dict(Box::new(Type::String), Box::new(value_ty));
                    self.constrain_subtype_or_recover(
                        actual,
                        expected_resolved.clone(),
                        expr.span.span,
                        None,
                    )?;
                    Ok(self.apply(&expected_resolved))
                }
                _ => self.check_via_infer(expr, &expected_resolved),
            },
            HirExprKind::Tuple(items) => match &expected_resolved {
                Type::Tuple(elements) if elements.len() == items.len() => {
                    for (item, element) in items.iter().zip(elements) {
                        self.check_expr(item, element)?;
                    }
                    Ok(self.apply(&expected_resolved))
                }
                _ => self.check_via_infer(expr, &expected_resolved),
            },
            HirExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let cond_ty = self.infer_expr(cond)?;
                self.constrain_subtype_or_recover(
                    cond_ty,
                    Type::Bool,
                    cond.span.span,
                    Some("if 条件必须是 bool".to_string()),
                )?;
                self.check_branch(cond, then_branch, BranchSide::Then, &expected_resolved)?;
                match else_branch {
                    Some(branch) => {
                        self.check_branch(cond, branch, BranchSide::Else, &expected_resolved)?;
                    }
                    None => {
                        self.constrain_subtype_or_recover(
                            Type::Nil,
                            expected_resolved.clone(),
                            expr.span.span,
                            None,
                        )?;
                    }
                }
                Ok(self.apply(&expected_resolved))
            }
            HirExprKind::Call {
                callee,
                args,
                named_args,
            } => self.check_call(
                callee,
                args,
                named_args,
                Some(&expected_resolved),
                expr.span.span,
            ),
            HirExprKind::Closure {
                type_params,
                params,
                body,
            } => self.check_closure(
                type_params,
                params,
                body,
                Some(&expected_resolved),
                expr.span.span,
            ),
            HirExprKind::Match { scrutinee, arms } => {
                self.check_match(scrutinee, arms, Some(&expected_resolved), expr.span.span)
            }
            HirExprKind::Spawn { target } => {
                self.check_spawn(expr.id(), target, Some(&expected_resolved), expr.span.span)
            }
            HirExprKind::Handle {
                effect,
                body,
                handler,
                k_param,
            } => self.check_handle(
                effect,
                body,
                handler,
                k_param,
                Some(&expected_resolved),
                expr.span.span,
            ),
            HirExprKind::Perform { effect, args } => {
                self.check_perform(effect, args, Some(&expected_resolved), expr.span.span)
            }
            HirExprKind::Block(body) => self.check_stmt(body, &expected_resolved),
            HirExprKind::And { .. }
            | HirExprKind::Or { .. }
            | HirExprKind::Binary { .. }
            | HirExprKind::Index { .. }
            | HirExprKind::Field { .. }
            | HirExprKind::MethodCall { .. }
            | HirExprKind::DynTrait { .. }
            | HirExprKind::NumericCast { .. }
            | HirExprKind::TensorSlice { .. }
            | HirExprKind::Try { .. }
            | HirExprKind::Unpack { .. }
            | HirExprKind::Pipe { .. }
            | HirExprKind::Quasiquote { .. } => self.check_via_infer(expr, &expected_resolved),
        }
    }

    pub(super) fn check_via_infer(
        &mut self,
        expr: &HirExpr,
        expected: &Type,
    ) -> Result<Type, CoreError> {
        let actual = self.infer_expr_inner(expr)?;
        let actual = self.instantiate(&actual);
        self.constrain_subtype_or_recover(actual, expected.clone(), expr.span.span, None)?;
        Ok(self.apply(expected))
    }

    /// Check one `if` branch under the condition's `nil` narrowing.
    pub(super) fn check_branch(
        &mut self,
        cond: &HirExpr,
        branch: &HirStmt,
        side: BranchSide,
        expected: &Type,
    ) -> Result<Type, CoreError> {
        let narrowed = self.narrowed_bindings(cond, branch, side);
        if narrowed.is_empty() {
            return self.check_stmt(branch, expected);
        }
        self.env.push_scope();
        for (name, ty) in narrowed {
            self.env.define(name, ty);
        }
        let result = self.check_stmt(branch, expected);
        self.env.pop_scope();
        result
    }

    pub(super) fn check_stmt(
        &mut self,
        stmt: &HirStmt,
        expected: &Type,
    ) -> Result<Type, CoreError> {
        match &stmt.kind {
            HirStmtKind::Block(stmts) => {
                self.env.push_scope();
                let result = (|| {
                    if stmts.is_empty() {
                        self.constrain_subtype_or_recover(
                            Type::Nil,
                            expected.clone(),
                            stmt.span.span,
                            None,
                        )?;
                        return Ok(self.apply(expected));
                    }
                    for stmt in &stmts[..stmts.len() - 1] {
                        self.infer_stmt(stmt)?;
                    }
                    self.check_stmt(&stmts[stmts.len() - 1], expected)
                })();
                self.env.pop_scope();
                result
            }
            HirStmtKind::Let { .. } => self.infer_let(stmt, Some(expected)),
            HirStmtKind::Expr(expr) => self.check_expr(expr, expected),
            HirStmtKind::Public { decl, .. } => self.check_stmt(decl, expected),
            HirStmtKind::FnDef { .. } => {
                let actual = self.infer_fn_def(stmt)?;
                let actual = self.instantiate(&actual);
                self.constrain_subtype_or_recover(actual, expected.clone(), stmt.span.span, None)?;
                Ok(self.apply(expected))
            }
            _ => {
                let actual = self.infer_stmt(stmt)?;
                let actual = self.instantiate(&actual);
                self.constrain_subtype_or_recover(actual, expected.clone(), stmt.span.span, None)?;
                Ok(self.apply(expected))
            }
        }
    }
}
