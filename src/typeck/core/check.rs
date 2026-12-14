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
            return Err(CoreError::malformed(
                expr.span.span,
                "expression nesting exceeds the HIR limit",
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
        match &expr.kind {
            HirExprKind::Literal(literal) => {
                self.constrain_subtype(literal_type(literal), expected.clone(), expr.span.span)?;
                Ok(expected.clone())
            }
            HirExprKind::Variable(name) => {
                let actual = self.lookup_type(name, expr.span.span)?;
                self.constrain_subtype(actual, expected.clone(), expr.span.span)?;
                Ok(expected.clone())
            }
            HirExprKind::List(items) => match expected {
                Type::List(element) => {
                    for item in items {
                        self.check_expr(item, element)?;
                    }
                    Ok(expected.clone())
                }
                _ => {
                    let actual = self.infer_expr(expr)?;
                    self.constrain_subtype(actual, expected.clone(), expr.span.span)?;
                    Ok(expected.clone())
                }
            },
            HirExprKind::Dict(entries) => match expected {
                Type::Dict(key, value) => {
                    for (entry_key, entry_value) in entries {
                        self.check_expr(entry_key, key)?;
                        self.check_expr(entry_value, value)?;
                    }
                    Ok(expected.clone())
                }
                _ => {
                    let actual = self.infer_expr(expr)?;
                    self.constrain_subtype(actual, expected.clone(), expr.span.span)?;
                    Ok(expected.clone())
                }
            },
            HirExprKind::Tuple(items) => match expected {
                Type::Tuple(elements) if elements.len() == items.len() => {
                    for (item, element) in items.iter().zip(elements) {
                        self.check_expr(item, element)?;
                    }
                    Ok(expected.clone())
                }
                _ => {
                    let actual = self.infer_expr(expr)?;
                    self.constrain_subtype(actual, expected.clone(), expr.span.span)?;
                    Ok(expected.clone())
                }
            },
            HirExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let cond_ty = self.infer_expr(cond)?;
                self.constrain_subtype(cond_ty, Type::Bool, cond.span.span)?;
                self.check_branch(cond, then_branch, BranchSide::Then, expected)?;
                match else_branch {
                    Some(branch) => {
                        self.check_branch(cond, branch, BranchSide::Else, expected)?;
                    }
                    None => self.constrain_subtype(Type::Nil, expected.clone(), expr.span.span)?,
                }
                Ok(expected.clone())
            }
            HirExprKind::Call {
                callee,
                args,
                named_args,
            } => self.check_call(callee, args, named_args, Some(expected), expr.span.span),
            HirExprKind::Closure { .. } => {
                let actual = self.infer_expr(expr)?;
                let actual = self.instantiate(&actual);
                self.constrain_subtype(actual, expected.clone(), expr.span.span)?;
                Ok(expected.clone())
            }
            HirExprKind::Block(body) => self.check_stmt(body, expected),
            HirExprKind::And { .. } | HirExprKind::Or { .. } | HirExprKind::Binary { .. } => {
                let actual = self.infer_expr(expr)?;
                self.constrain_subtype(actual, expected.clone(), expr.span.span)?;
                Ok(expected.clone())
            }
            _ => Err(CoreError::unsupported_expr(
                expr.span.span,
                "expression variant is not supported by the bidirectional core",
            )),
        }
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
                        self.constrain_subtype(Type::Nil, expected.clone(), stmt.span.span)?;
                        return Ok(expected.clone());
                    }
                    for stmt in &stmts[..stmts.len() - 1] {
                        self.infer_stmt(stmt)?;
                    }
                    self.check_stmt(&stmts[stmts.len() - 1], expected)
                })();
                self.env.pop_scope();
                result
            }
            // A `let` statement evaluates to its initializer value (or `nil` when
            // there is no initializer), so the block value is that type — never
            // the expected type by fiat. `infer_let` constrains it to `expected`.
            HirStmtKind::Let { .. } => self.infer_let(stmt, Some(expected)),
            HirStmtKind::Expr(expr) => self.check_expr(expr, expected),
            HirStmtKind::Public { decl, .. } => self.check_stmt(decl, expected),
            HirStmtKind::FnDef { .. } => {
                let actual = self.infer_fn_def(stmt)?;
                let actual = self.instantiate(&actual);
                self.constrain_subtype(actual, expected.clone(), stmt.span.span)?;
                Ok(expected.clone())
            }
            _ => {
                let actual = self.infer_stmt(stmt)?;
                let actual = self.instantiate(&actual);
                self.constrain_subtype(actual, expected.clone(), stmt.span.span)?;
                Ok(expected.clone())
            }
        }
    }
}
