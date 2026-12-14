//! Synthesis rules for real owned HIR expressions and statements.

use crate::common::types::{EffectRow, GenericParamKind, Type, TypeId, TypeVarId};
use crate::common::{BinaryOp, Span};
use crate::hir::{HirCallee, HirExpr, HirExprKind, HirParam, HirProgram, HirStmt, HirStmtKind};
use crate::typeck::solver::error::TypeError as SolverTypeError;
use crate::typeck::solver::unify::{
    BinaryConstraint, Constraint, SpannedConstraint, solve_spanned,
};

use super::branch::{BranchJoin, EqualityRule, decide_branch_join, decide_equality, join_branch_with_nil};
use super::generalize::generalize_scheme;
use super::type_util::{is_generalizable_value, literal_type};
use super::{BranchSide, Callable, Checker, CoreError, FnSignature};

impl Checker<'_> {
    /// Infer an expression and return its structural arena identity.
    ///
    /// The returned [`TypeId`] does not carry checker provenance. Passing it to
    /// [`Self::check`] imports it as caller-supplied; internal expected-type
    /// flow stays inside the checker through [`Self::check_expr`].
    pub fn infer(&mut self, expr: &HirExpr) -> Result<TypeId, CoreError> {
        let ty = self.infer_expr(expr)?;
        self.intern_success(ty, expr.span.span)
    }

    pub(super) fn infer_expr(&mut self, expr: &HirExpr) -> Result<Type, CoreError> {
        if self.expr_depth >= crate::hir::MAX_EXPR_NESTING {
            return Err(CoreError::malformed(
                expr.span.span,
                "expression nesting exceeds the HIR limit",
            ));
        }
        self.expr_depth += 1;
        let result = self.infer_expr_inner(expr);
        self.expr_depth -= 1;
        if let Ok(ref ty) = result {
            let id = self.arena.intern(ty.clone());
            self.record_expr(expr.id(), id);
        }
        result
    }

    fn infer_expr_inner(&mut self, expr: &HirExpr) -> Result<Type, CoreError> {
        match &expr.kind {
            HirExprKind::Literal(literal) => Ok(literal_type(literal)),
            HirExprKind::Variable(name) => self.lookup_type(name, expr.span.span),
            HirExprKind::List(items) => self.infer_list(items),
            HirExprKind::Dict(entries) => self.infer_dict(entries),
            HirExprKind::Tuple(items) => self.infer_tuple(items),
            HirExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => self.infer_if(cond, then_branch, else_branch.as_deref()),
            HirExprKind::Call {
                callee,
                args,
                named_args,
            } => self.infer_call(callee, args, named_args, None, expr.span.span),
            HirExprKind::Closure {
                type_params,
                params,
                body,
            } => self.infer_closure(type_params, params, body, expr.span.span),
            HirExprKind::Block(body) => self.infer_stmt(body),
            HirExprKind::And { left, right } | HirExprKind::Or { left, right } => {
                self.infer_logic(left, right)
            }
            HirExprKind::Binary { left, op, right } => {
                self.infer_binary(left, *op, right, expr.span.span)
            }
            _ => Err(CoreError::unsupported_expr(
                expr.span.span,
                "expression variant is not supported by the bidirectional core",
            )),
        }
    }

    fn infer_list(&mut self, items: &[HirExpr]) -> Result<Type, CoreError> {
        let element = self.fresh_meta();
        for item in items {
            self.check_expr(item, &element)?;
        }
        Ok(Type::List(Box::new(self.apply(&element))))
    }

    fn infer_dict(&mut self, entries: &[(HirExpr, HirExpr)]) -> Result<Type, CoreError> {
        let key = self.fresh_meta();
        let value = self.fresh_meta();
        for (entry_key, entry_value) in entries {
            self.check_expr(entry_key, &key)?;
            self.check_expr(entry_value, &value)?;
        }
        Ok(Type::Dict(
            Box::new(self.apply(&key)),
            Box::new(self.apply(&value)),
        ))
    }

    fn infer_tuple(&mut self, items: &[HirExpr]) -> Result<Type, CoreError> {
        let mut elements = Vec::with_capacity(items.len());
        for item in items {
            elements.push(Box::new(self.infer_expr(item)?));
        }
        Ok(Type::Tuple(elements))
    }

    fn infer_if(
        &mut self,
        cond: &HirExpr,
        then_branch: &HirStmt,
        else_branch: Option<&HirStmt>,
    ) -> Result<Type, CoreError> {
        let cond_ty = self.infer_expr(cond)?;
        self.constrain_subtype(cond_ty, Type::Bool, cond.span.span)?;
        let then_ty = self.infer_branch(cond, then_branch, BranchSide::Then)?;
        let Some(branch) = else_branch else {
            return Ok(join_branch_with_nil(self.apply(&then_ty)));
        };
        let else_ty = self.infer_branch(cond, branch, BranchSide::Else)?;
        let then_ty = self.apply(&then_ty);
        let else_ty = self.apply(&else_ty);
        // 分支合并与 nil 收窄复用 hir_hm 的权威规则（branch 模块，单一事实源）。
        match decide_branch_join(&then_ty, &else_ty) {
            BranchJoin::Promote(ty) | BranchJoin::Widen(ty) => Ok(ty),
            BranchJoin::ConstrainElseToThen => {
                self.constrain_subtype(else_ty, then_ty.clone(), branch.span.span)?;
                Ok(self.apply(&then_ty))
            }
        }
    }

    /// Infer one `if` branch under the condition's `nil` narrowing.
    fn infer_branch(
        &mut self,
        cond: &HirExpr,
        branch: &HirStmt,
        side: BranchSide,
    ) -> Result<Type, CoreError> {
        let narrowed = self.narrowed_bindings(cond, branch, side);
        if narrowed.is_empty() {
            return self.infer_stmt(branch);
        }
        self.env.push_scope();
        for (name, ty) in narrowed {
            self.env.define(name, ty);
        }
        let result = self.infer_stmt(branch);
        self.env.pop_scope();
        result
    }

    fn infer_logic(&mut self, left: &HirExpr, right: &HirExpr) -> Result<Type, CoreError> {
        let left_ty = self.infer_expr(left)?;
        let right_ty = self.infer_expr(right)?;
        self.constrain_subtype(left_ty, Type::Bool, left.span.span)?;
        self.constrain_subtype(right_ty, Type::Bool, right.span.span)?;
        Ok(Type::Bool)
    }

    fn infer_binary(
        &mut self,
        left: &HirExpr,
        op: BinaryOp,
        right: &HirExpr,
        span: Span,
    ) -> Result<Type, CoreError> {
        let left_ty = self.infer_expr(left)?;
        let left_ty = self.apply(&left_ty);
        let right_ty = self.infer_expr(right)?;
        let right_ty = self.apply(&right_ty);
        // 操作数必须先过成功边界：`any` 会让数值/相等约束静默通过。
        self.validate_success_type(&left_ty, left.span.span)?;
        self.validate_success_type(&right_ty, right.span.span)?;
        match op {
            BinaryOp::Equal | BinaryOp::NotEqual => self.infer_equality(left_ty, right_ty, span),
            BinaryOp::Greater | BinaryOp::Less | BinaryOp::GreaterEqual | BinaryOp::LessEqual => {
                self.constrain_eq(left_ty, right_ty, span)?;
                Ok(Type::Bool)
            }
            BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor
            | BinaryOp::Shl
            | BinaryOp::Shr => {
                self.constrain_subtype(left_ty, Type::Int, span)?;
                self.constrain_subtype(right_ty, Type::Int, span)?;
                Ok(Type::Int)
            }
            BinaryOp::Add
            | BinaryOp::Sub
            | BinaryOp::Mul
            | BinaryOp::Div
            | BinaryOp::Mod
            | BinaryOp::Pow
            | BinaryOp::MatMul => {
                let result = self.fresh_meta();
                let constraint = SpannedConstraint::new(
                    Constraint::Numeric(BinaryConstraint {
                        left: Box::new(left_ty),
                        right: Box::new(right_ty),
                        result: Some(Box::new(result.clone())),
                        allow_string: matches!(op, BinaryOp::Add),
                    }),
                    span,
                );
                self.inference.subst = solve_spanned(&constraint, &self.inference.subst)
                    .map_err(|error| CoreError::type_error(error, span))?;
                Ok(self.apply(&result))
            }
        }
    }

    /// `==` / `!=` uses the authoritative rule shared with `hir_hm`.
    fn infer_equality(&mut self, left: Type, right: Type, span: Span) -> Result<Type, CoreError> {
        match decide_equality(&left, &right) {
            EqualityRule::Numeric => {
                self.constrain_numeric(left, right, false, span)?;
                Ok(Type::Bool)
            }
            EqualityRule::Dynamic => Ok(Type::Bool),
            EqualityRule::Unify => {
                self.constrain_eq(left, right, span)?;
                Ok(Type::Bool)
            }
            EqualityRule::Incompatible => Err(CoreError::type_error(
                SolverTypeError::UnificationFailure {
                    expected: left.name(),
                    got: right.name(),
                    span: Some(span),
                },
                span,
            )),
        }
    }

    pub(super) fn infer_call(
        &mut self,
        callee: &HirCallee,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, CoreError> {
        self.check_call(callee, args, named_args, expected, span)
    }

    pub(super) fn check_call(
        &mut self,
        callee: &HirCallee,
        args: &[HirExpr],
        named_args: &[(String, HirExpr)],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, CoreError> {
        if !named_args.is_empty() {
            return Err(CoreError::unsupported_expr(
                span,
                "named call arguments are not supported by the bidirectional core",
            ));
        }
        let callee_ty = match callee {
            HirCallee::Var(name) | HirCallee::Name(name) => self.lookup_type(name, span)?,
            HirCallee::Evaluated(expr) => self.infer_expr(expr)?,
            _ => {
                return Err(CoreError::unsupported_expr(
                    span,
                    "callee variant is not supported by the bidirectional core",
                ));
            }
        };
        let mut current = self.ensure_callable(callee_ty, args.len(), span)?;
        for arg in args {
            current = self.apply(&current);
            match current {
                Type::Arrow(input, output, _) => {
                    self.check_expr(arg, &input)?;
                    current = *output;
                }
                other => {
                    return Err(CoreError::type_error(
                        SolverTypeError::NotAClosure {
                            found: other.name(),
                            span,
                        },
                        span,
                    ));
                }
            }
        }
        let result = self.apply(&current);
        if let Some(expected) = expected {
            self.constrain_subtype(result, expected.clone(), span)?;
            Ok(expected.clone())
        } else {
            Ok(result)
        }
    }

    fn ensure_callable(&mut self, ty: Type, arity: usize, span: Span) -> Result<Type, CoreError> {
        let ty = self.apply(&ty);
        match ty {
            Type::Arrow(..) => Ok(ty),
            Type::TypeVar(TypeVarId::Meta(_)) => {
                let params = (0..arity).map(|_| self.fresh_meta()).collect::<Vec<_>>();
                let ret = self.fresh_meta();
                let arrow = Type::curried_arrow(&params, ret, &EffectRow::Empty);
                self.constrain_eq(ty, arrow.clone(), span)?;
                Ok(arrow)
            }
            Type::ForAll(..) => {
                let instantiated = self.instantiate(&ty);
                self.ensure_callable(instantiated, arity, span)
            }
            other => Err(CoreError::type_error(
                SolverTypeError::NotAClosure {
                    found: other.name(),
                    span,
                },
                span,
            )),
        }
    }
}

impl Checker<'_> {
    fn infer_closure(
        &mut self,
        _type_params: &[String],
        params: &[HirParam],
        body: &HirStmt,
        span: Span,
    ) -> Result<Type, CoreError> {
        if params.iter().any(|param| param.default.is_some()) {
            return Err(CoreError::unsupported_stmt(
                span,
                "closure default parameters are not supported by the bidirectional core",
            ));
        }
        let mut param_types = Vec::with_capacity(params.len());
        for param in params {
            let ty = match &param.type_hint {
                Some(hint) => self.annotation_type(hint, span)?,
                None => self.fresh_meta(),
            };
            param_types.push(ty);
        }
        let ret = self.fresh_meta();
        self.env.push_scope();
        for (param, ty) in params.iter().zip(&param_types) {
            self.env.define(param.name.clone(), ty.clone());
        }
        self.return_targets.push(ret.clone());
        let body_result = self.check_stmt(body, &ret);
        self.return_targets.pop();
        self.env.pop_scope();
        body_result?;

        let arrow = Type::curried_arrow(&param_types, ret, &EffectRow::Empty);
        let arrow = self.apply(&arrow);
        let free = self.env_free_vars_excluding(None);
        Ok(generalize_scheme(&arrow, &free))
    }

    pub(super) fn infer_stmt(&mut self, stmt: &HirStmt) -> Result<Type, CoreError> {
        match &stmt.kind {
            HirStmtKind::Block(stmts) => self.infer_block(stmts),
            HirStmtKind::Let { .. } => self.infer_let(stmt, None),
            HirStmtKind::Expr(expr) => self.infer_expr(expr),
            HirStmtKind::FnDef { .. } => self.infer_fn_def(stmt),
            HirStmtKind::Public { decl, .. } => self.infer_stmt(decl),
            HirStmtKind::Return(value) => {
                let target = self.return_targets.last().cloned().ok_or_else(|| {
                    CoreError::unsupported_stmt(
                        stmt.span.span,
                        "return outside a callable body is not supported",
                    )
                })?;
                match value {
                    Some(expr) => {
                        let value_ty = self.infer_expr(expr)?;
                        self.constrain_subtype(value_ty, target.clone(), expr.span.span)?;
                    }
                    None => self.constrain_subtype(Type::Nil, target.clone(), stmt.span.span)?,
                }
                Ok(target)
            }
            HirStmtKind::Assign { target, value } => {
                let target_ty = self.lookup_type(target.root_name(), stmt.span.span)?;
                let value_ty = self.infer_expr(value)?;
                self.constrain_subtype(value_ty, target_ty, value.span.span)?;
                Ok(Type::Nil)
            }
            _ => Err(CoreError::unsupported_stmt(
                stmt.span.span,
                "statement variant is not supported by the bidirectional core",
            )),
        }
    }

    fn infer_block(&mut self, stmts: &[HirStmt]) -> Result<Type, CoreError> {
        self.env.push_scope();
        let result = (|| {
            let mut last = Type::Nil;
            for stmt in stmts {
                last = self.infer_stmt(stmt)?;
            }
            Ok(last)
        })();
        self.env.pop_scope();
        result
    }

    /// Infer a `let` statement and return the value the statement evaluates to.
    ///
    /// Control lowering evaluates a `let` statement to its initializer register
    /// (`mir::control::lower::stmt`), and to `nil` when there is no initializer.
    /// The statement value therefore follows the initializer, not the expected
    /// type; the binding type is the annotation when one is present.
    pub(super) fn infer_let(
        &mut self,
        stmt: &HirStmt,
        expected: Option<&Type>,
    ) -> Result<Type, CoreError> {
        let HirStmtKind::Let {
            name,
            mutable: _,
            type_hint,
            value,
            init_body,
        } = &stmt.kind
        else {
            return Err(CoreError::malformed(
                stmt.span.span,
                "let inference requires a let statement",
            ));
        };
        if init_body.is_some() {
            return Err(CoreError::unsupported_stmt(
                stmt.span.span,
                "let initialization blocks are not supported by the bidirectional core",
            ));
        }
        let annotation = match type_hint {
            Some(hint) => Some(self.annotation_type(hint, stmt.span.span)?),
            None => None,
        };
        let value_ty = match (value, annotation.as_ref(), expected) {
            (Some(expr), Some(ty), _) => {
                self.check_expr(expr, ty)?;
                ty.clone()
            }
            (Some(expr), None, Some(ty)) => {
                self.check_expr(expr, ty)?;
                ty.clone()
            }
            (Some(expr), None, None) => self.infer_expr(expr)?,
            (None, _, _) => Type::Nil,
        };
        let binding_ty = match annotation.as_ref() {
            Some(ty) => ty.clone(),
            None => value_ty.clone(),
        };
        let value_ty = self.apply(&value_ty);
        let resolved_binding = self.apply(&binding_ty);
        let scheme = if value.as_ref().is_some_and(is_generalizable_value) {
            let free = self.env_free_vars_excluding(None);
            generalize_scheme(&resolved_binding, &free)
        } else {
            resolved_binding
        };
        let binding_id = self.arena.intern(scheme.clone());
        self.record_binding(stmt.id(), binding_id);
        self.env.define(name.clone(), scheme);
        if let Some(expected) = expected {
            self.constrain_subtype(value_ty.clone(), expected.clone(), stmt.span.span)?;
        }
        Ok(value_ty)
    }

    pub(super) fn predeclare_program(&mut self, program: &HirProgram) -> Result<(), CoreError> {
        if program.has_diagnostics() {
            let span = program
                .stmts
                .first()
                .map_or_else(Span::default, |stmt| stmt.span.span);
            return Err(CoreError::malformed(
                span,
                "HirProgram contains production diagnostics",
            ));
        }
        for stmt in &program.stmts {
            match &stmt.kind {
                HirStmtKind::FnDef { .. } => self.prepare_fn_def(stmt)?,
                HirStmtKind::Public { decl, .. }
                    if matches!(decl.kind, HirStmtKind::FnDef { .. }) =>
                {
                    self.prepare_fn_def(decl)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn prepare_fn_def(&mut self, stmt: &HirStmt) -> Result<(), CoreError> {
        let HirStmtKind::FnDef {
            name,
            type_params: _,
            param_kinds,
            params,
            return_type,
            effect_annotation,
            ..
        } = &stmt.kind
        else {
            return Err(CoreError::malformed(
                stmt.span.span,
                "function preparation requires a function definition",
            ));
        };
        if self.fn_signatures.contains_key(name) {
            return Err(CoreError::malformed(
                stmt.span.span,
                format!("duplicate function definition `{name}`"),
            ));
        }
        if param_kinds
            .iter()
            .any(|(_, kind)| *kind != GenericParamKind::Type)
        {
            return Err(CoreError::unsupported_stmt(
                stmt.span.span,
                "non-type function generic parameters are not supported by the bidirectional core",
            ));
        }
        if params.iter().any(|param| param.default.is_some()) {
            return Err(CoreError::unsupported_stmt(
                stmt.span.span,
                "function default parameters are not supported by the bidirectional core",
            ));
        }
        let mut param_types = Vec::with_capacity(params.len());
        let mut checked_params = Vec::with_capacity(params.len());
        for param in params {
            let (ty, checked) = match &param.type_hint {
                Some(hint) => (self.annotation_type(hint, stmt.span.span)?, true),
                None => (self.fresh_meta(), false),
            };
            param_types.push(ty);
            checked_params.push(checked);
        }
        let (ret, checked_return) = match return_type {
            Some(hint) => (self.annotation_type(hint, stmt.span.span)?, true),
            None => (self.fresh_meta(), false),
        };
        let effect_row = crate::typeck::rules::effects::normalize(
            &effect_annotation.clone().unwrap_or(EffectRow::Empty),
        );
        let provisional = Type::curried_arrow(&param_types, ret.clone(), &effect_row);
        let callable = Callable {
            arity: params.len(),
            required: params.len(),
            checked_params,
            checked_return,
        };
        self.fn_signatures.insert(
            name.clone(),
            FnSignature {
                params: param_types,
                ret,
                type_params: Vec::new(),
                param_kinds: param_kinds.clone(),
                effect_row,
                callable: callable.clone(),
            },
        );
        self.bind_base(name.clone(), provisional, false, Some(callable));
        Ok(())
    }

    pub(super) fn infer_fn_def(&mut self, stmt: &HirStmt) -> Result<Type, CoreError> {
        let HirStmtKind::FnDef {
            name, params, body, ..
        } = &stmt.kind
        else {
            return Err(CoreError::malformed(
                stmt.span.span,
                "function inference requires a function definition",
            ));
        };
        if !self.fn_signatures.contains_key(name) {
            self.prepare_fn_def(stmt)?;
        }
        let signature = self
            .fn_signatures
            .get(name)
            .cloned()
            .expect("prepared function signature must exist");
        self.env.push_scope();
        for (param, ty) in params.iter().zip(&signature.params) {
            self.env.define(param.name.clone(), ty.clone());
        }
        self.return_targets.push(signature.ret.clone());
        let body_result = self.check_stmt(body, &signature.ret);
        self.return_targets.pop();
        self.env.pop_scope();
        body_result?;

        let arrow = Type::curried_arrow(&signature.params, signature.ret, &signature.effect_row);
        let arrow = self.apply(&arrow);
        let free = self.env_free_vars_excluding(Some(name));
        let scheme = generalize_scheme(&arrow, &free);
        self.env.define(name.clone(), scheme.clone());
        Ok(scheme)
    }
}
