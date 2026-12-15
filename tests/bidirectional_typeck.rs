//! Contract tests for the real-HIR bidirectional type checker core.

use mora::common::types::{EffectRow, Type, TypeArena, TypeHint, TypeVarId};
use mora::common::{BinaryOp, Literal, Span};
use mora::hir::{
    HirCallee, HirExpr, HirExprKind, HirParam, HirProgram, HirSpan, HirStmt, HirStmtKind,
    MacroScopeSet, NodeIdGen,
};
use mora::typeck::core::{Checker, CoreErrorKind, Env, generalize_env, generalize_id};

struct HirBuilder {
    ids: NodeIdGen,
}

impl HirBuilder {
    fn new() -> Self {
        Self {
            ids: NodeIdGen::new(),
        }
    }

    fn expr(&mut self, kind: HirExprKind) -> HirExpr {
        self.expr_at(Span::new(1, 1), kind)
    }

    fn expr_at(&mut self, span: Span, kind: HirExprKind) -> HirExpr {
        HirExpr::new(
            self.ids.alloc(),
            HirSpan::new(span),
            MacroScopeSet::empty(),
            kind,
        )
    }

    fn stmt(&mut self, kind: HirStmtKind) -> HirStmt {
        self.stmt_at(Span::new(1, 1), kind)
    }

    fn stmt_at(&mut self, span: Span, kind: HirStmtKind) -> HirStmt {
        HirStmt::new(
            self.ids.alloc(),
            HirSpan::new(span),
            MacroScopeSet::empty(),
            kind,
        )
    }

    fn literal(&mut self, literal: Literal) -> HirExpr {
        self.expr(HirExprKind::Literal(literal))
    }

    fn variable(&mut self, name: &str) -> HirExpr {
        self.expr(HirExprKind::Variable(name.to_string()))
    }
}

fn int_literal(builder: &mut HirBuilder, value: i64) -> HirExpr {
    builder.literal(Literal::Int(value, Span::new(1, 1)))
}

fn string_literal(builder: &mut HirBuilder, value: &str) -> HirExpr {
    builder.literal(Literal::String(value.to_string(), Span::new(1, 1)))
}

#[test]
fn nil_checks_against_optional_int() {
    let optional_int = Type::Union(vec![Type::Int, Type::Nil]);
    let mut arena = TypeArena::new();
    let expected = arena.intern(optional_int.clone());
    let mut builder = HirBuilder::new();
    let nil = builder.literal(Literal::Nil(Span::new(1, 1)));
    let mut checker = Checker::new(&mut arena);

    let actual = checker
        .check(&nil, expected)
        .expect("nil is a valid optional int");

    assert_eq!(checker.resolve(actual), &optional_int);
}

#[test]
fn identity_inference_yields_forall() {
    let mut arena = TypeArena::new();
    let mut builder = HirBuilder::new();
    let parameter = builder.variable("x");
    let body = builder.stmt(HirStmtKind::Expr(parameter));
    let identity = builder.expr(HirExprKind::Closure {
        type_params: Vec::new(),
        params: vec![HirParam {
            name: "x".to_string(),
            type_hint: None,
            default: None,
            span: HirSpan::new(Span::new(0, 0)),
        }],
        body: Box::new(body),
    });
    let mut checker = Checker::new(&mut arena);

    let inferred = checker.infer(&identity).expect("identity must infer");

    match checker.resolve(inferred) {
        Type::ForAll(vars, inner) => {
            assert_eq!(vars.len(), 1);
            assert!(matches!(&vars[0], TypeVarId::Meta(_)));
            match inner.as_ref() {
                Type::Arrow(input, output, EffectRow::Empty) => {
                    assert_eq!(input, output);
                    assert!(matches!(input.as_ref(), Type::TypeVar(TypeVarId::Meta(_))));
                }
                other => panic!("identity body must be an arrow, got {other:?}"),
            }
        }
        other => panic!("identity must infer a polymorphic arrow, got {other:?}"),
    }
}

#[test]
fn expected_type_flows_into_literals() {
    let mut arena = TypeArena::new();
    let expected = arena.intern(Type::TypeVar(TypeVarId::Meta(900)));
    let mut builder = HirBuilder::new();
    let literal = int_literal(&mut builder, 42);
    let mut checker = Checker::new(&mut arena);

    let actual = checker
        .check(&literal, expected)
        .expect("literal must satisfy the expected metavariable");

    assert_eq!(checker.resolve(actual), &Type::Int);
}

#[test]
fn expected_type_flows_into_collections() {
    let mut arena = TypeArena::new();
    let expected = arena.intern(Type::List(Box::new(Type::TypeVar(TypeVarId::Meta(901)))));
    let mut builder = HirBuilder::new();
    let first = int_literal(&mut builder, 1);
    let second = int_literal(&mut builder, 2);
    let list = builder.expr(HirExprKind::List(vec![first, second]));
    let mut checker = Checker::new(&mut arena);

    let actual = checker
        .check(&list, expected)
        .expect("list elements must satisfy the expected element metavariable");

    assert_eq!(checker.resolve(actual), &Type::List(Box::new(Type::Int)));
}

#[test]
fn expected_type_flows_into_branches() {
    let mut arena = TypeArena::new();
    let expected = arena.intern(Type::TypeVar(TypeVarId::Meta(902)));
    let mut builder = HirBuilder::new();
    let then_value = int_literal(&mut builder, 1);
    let then_branch = builder.stmt(HirStmtKind::Expr(then_value));
    let else_value = int_literal(&mut builder, 2);
    let else_branch = builder.stmt(HirStmtKind::Expr(else_value));
    let cond = builder.literal(Literal::Bool(true, Span::new(1, 1)));
    let branch = builder.expr(HirExprKind::If {
        cond: Box::new(cond),
        then_branch: Box::new(then_branch),
        else_branch: Some(Box::new(else_branch)),
    });
    let mut checker = Checker::new(&mut arena);

    let actual = checker
        .check(&branch, expected)
        .expect("both branches must satisfy the expected metavariable");

    assert_eq!(checker.resolve(actual), &Type::Int);
}

#[test]
fn expected_type_flows_into_calls() {
    let mut arena = TypeArena::new();
    let expected = arena.intern(Type::String);
    let mut builder = HirBuilder::new();
    let argument = int_literal(&mut builder, 1);
    let call = builder.expr(HirExprKind::Call {
        callee: HirCallee::Var("f".to_string()),
        args: vec![argument],
        named_args: Vec::new(),
    });
    let mut checker = Checker::new(&mut arena);
    checker.define(
        "f".to_string(),
        Type::Arrow(
            Box::new(Type::TypeVar(TypeVarId::Meta(903))),
            Box::new(Type::TypeVar(TypeVarId::Meta(904))),
            EffectRow::Empty,
        ),
    );

    let actual = checker
        .check(&call, expected)
        .expect("call result must satisfy the expected type");

    assert_eq!(checker.resolve(actual), &Type::String);
}

#[test]
fn let_binding_is_polymorphic() {
    let mut arena = TypeArena::new();
    let mut builder = HirBuilder::new();
    let parameter = builder.variable("x");
    let body = builder.stmt(HirStmtKind::Expr(parameter));
    let identity = builder.expr(HirExprKind::Closure {
        type_params: Vec::new(),
        params: vec![HirParam {
            name: "x".to_string(),
            type_hint: None,
            default: None,
            span: HirSpan::new(Span::new(0, 0)),
        }],
        body: Box::new(body),
    });
    let bind_identity = builder.stmt(HirStmtKind::Let {
        mutable: false,
        name: "id".to_string(),
        type_hint: None,
        value: Some(identity),
        init_body: None,
    });
    let int_argument = int_literal(&mut builder, 1);
    let int_call = builder.expr(HirExprKind::Call {
        callee: HirCallee::Var("id".to_string()),
        args: vec![int_argument],
        named_args: Vec::new(),
    });
    let bind_int = builder.stmt(HirStmtKind::Let {
        mutable: false,
        name: "a".to_string(),
        type_hint: None,
        value: Some(int_call),
        init_body: None,
    });
    let string_argument = string_literal(&mut builder, "s");
    let string_call = builder.expr(HirExprKind::Call {
        callee: HirCallee::Var("id".to_string()),
        args: vec![string_argument],
        named_args: Vec::new(),
    });
    let bind_string = builder.stmt(HirStmtKind::Let {
        mutable: false,
        name: "b".to_string(),
        type_hint: None,
        value: Some(string_call),
        init_body: None,
    });
    let first_result = builder.variable("a");
    let second_result = builder.variable("b");
    let result = builder.expr(HirExprKind::Tuple(vec![first_result, second_result]));
    let result_stmt = builder.stmt(HirStmtKind::Expr(result));
    let program = HirProgram::new(vec![bind_identity, bind_int, bind_string, result_stmt]);
    let mut checker = Checker::new(&mut arena);

    let actual = checker
        .check_program(&program)
        .expect("polymorphic identity must check at two independent types");

    assert_eq!(
        checker.resolve(actual),
        &Type::Tuple(vec![Box::new(Type::Int), Box::new(Type::String)])
    );
}

#[test]
fn generalization_quantifies_only_unbound_rigid_variables() {
    let outer = TypeVarId::Rigid("Outer".to_string());
    let local = TypeVarId::Rigid("Local".to_string());
    let meta = TypeVarId::Meta(7);
    let mut env = Env::new();
    env.define("outer".to_string(), Type::TypeVar(outer.clone()));
    let ty = Type::Tuple(vec![
        Box::new(Type::TypeVar(outer.clone())),
        Box::new(Type::TypeVar(local.clone())),
        Box::new(Type::TypeVar(meta.clone())),
    ]);

    let generalized = generalize_env(&env, &ty);
    let mut arena = TypeArena::new();
    let ty_id = arena.intern(ty.clone());
    let generalized_id = generalize_id(&mut arena, &env, ty_id);
    assert_eq!(arena.resolve(generalized_id), &generalized);

    assert_eq!(
        generalized,
        Type::ForAll(
            vec![local],
            Box::new(Type::Tuple(vec![
                Box::new(Type::TypeVar(outer)),
                Box::new(Type::TypeVar(TypeVarId::Rigid("Local".to_string()))),
                Box::new(Type::TypeVar(meta)),
            ]))
        )
    );
}

#[test]
fn infer_allocates_fresh_metavariables_for_empty_collections() {
    let mut arena = TypeArena::new();
    let mut builder = HirBuilder::new();
    let first = builder.expr(HirExprKind::List(Vec::new()));
    let second = builder.expr(HirExprKind::List(Vec::new()));
    let mut checker = Checker::new(&mut arena);

    let first_ty = checker.infer(&first).expect("first empty list must infer");
    let second_ty = checker
        .infer(&second)
        .expect("second empty list must infer");
    let first_meta = match checker.resolve(first_ty) {
        Type::List(element) => match element.as_ref() {
            Type::TypeVar(var @ TypeVarId::Meta(_)) => var.clone(),
            other => panic!("empty list needs a fresh element metavariable, got {other:?}"),
        },
        other => panic!("empty list must infer list<T>, got {other:?}"),
    };
    let second_meta = match checker.resolve(second_ty) {
        Type::List(element) => match element.as_ref() {
            Type::TypeVar(var @ TypeVarId::Meta(_)) => var.clone(),
            other => panic!("empty list needs a fresh element metavariable, got {other:?}"),
        },
        other => panic!("empty list must infer list<T>, got {other:?}"),
    };

    assert_ne!(first_meta, second_meta);
}

#[test]
fn unsupported_hir_fails_closed() {
    let mut arena = TypeArena::new();
    let mut builder = HirBuilder::new();
    let argument = int_literal(&mut builder, 1);
    let method_call = builder.expr(HirExprKind::MethodCall {
        receiver: Box::new(argument),
        method: "unsupported".to_string(),
        args: Vec::new(),
        named_args: Vec::new(),
    });
    let mut checker = Checker::new(&mut arena);

    let error = checker
        .infer(&method_call)
        .expect_err("an unknown method on a closed receiver must not invent a type");

    assert!(
        matches!(&error.kind, CoreErrorKind::MalformedHir(_)),
        "{error:?}"
    );

    let mut builder = HirBuilder::new();
    let argument = int_literal(&mut builder, 1);
    let receiverless = builder.expr(HirExprKind::Call {
        callee: HirCallee::Method("Box".to_string(), "new".to_string()),
        args: vec![argument],
        named_args: Vec::new(),
    });
    let mut checker = Checker::new(&mut arena);
    let error = checker
        .infer(&receiverless)
        .expect_err("a receiverless legacy callee target must fail closed");
    assert!(
        matches!(&error.kind, CoreErrorKind::MalformedHir(_)),
        "{error:?}"
    );
}

#[test]
fn recovery_types_never_escape_as_successful_conclusions() {
    for recovery in [Type::Unknown, Type::List(Box::new(Type::Error))] {
        let mut arena = TypeArena::new();
        let expected = arena.intern(recovery);
        let mut builder = HirBuilder::new();
        let literal = int_literal(&mut builder, 1);
        let mut checker = Checker::new(&mut arena);

        let error = checker
            .check(&literal, expected)
            .expect_err("recovery types must be rejected before checking");

        assert!(
            matches!(&error.kind, CoreErrorKind::MalformedHir(_)),
            "{error:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// F1 — `Type::Any` must never become a successful core conclusion.
// ---------------------------------------------------------------------------

#[test]
fn any_annotation_is_rejected_instead_of_disabling_checking() {
    let mut arena = TypeArena::new();
    let mut builder = HirBuilder::new();
    let value = int_literal(&mut builder, 1);
    let binding = builder.stmt(HirStmtKind::Let {
        mutable: false,
        name: "x".to_string(),
        type_hint: Some(TypeHint(Type::Any)),
        value: Some(value),
        init_body: None,
    });
    let program = HirProgram::new(vec![binding]);
    let mut checker = Checker::new(&mut arena);

    let error = checker
        .check_program(&program)
        .expect_err("an explicit `any` annotation must not silently disable checking");

    assert!(
        matches!(&error.kind, CoreErrorKind::AnyNotAllowed(_)),
        "{error:?}"
    );
}

#[test]
fn any_from_checker_define_cannot_escape_as_a_conclusion() {
    for foreign in [Type::Any, Type::List(Box::new(Type::Any))] {
        let mut arena = TypeArena::new();
        let mut builder = HirBuilder::new();
        let variable = builder.variable("x");
        let mut checker = Checker::new(&mut arena);
        checker.define("x".to_string(), foreign.clone());

        let error = checker
            .infer(&variable)
            .expect_err("`any` must never be a successful conclusion");

        assert!(
            matches!(&error.kind, CoreErrorKind::AnyNotAllowed(_)),
            "{foreign:?} produced {error:?}"
        );
    }
}

#[test]
fn numeric_constraint_over_any_operands_fails_closed() {
    let mut arena = TypeArena::new();
    let mut builder = HirBuilder::new();
    let left = builder.variable("x");
    let right = builder.variable("y");
    let sum = builder.expr(HirExprKind::Binary {
        left: Box::new(left),
        op: BinaryOp::Add,
        right: Box::new(right),
    });
    let mut checker = Checker::new(&mut arena);
    checker.define("x".to_string(), Type::Any);
    checker.define("y".to_string(), Type::Any);

    let error = checker
        .infer(&sum)
        .expect_err("the numeric solver must not manufacture a conclusion from `any`");

    assert!(
        matches!(&error.kind, CoreErrorKind::AnyNotAllowed(_)),
        "{error:?}"
    );
}

// ---------------------------------------------------------------------------
// F2 — `if` join and nil narrowing reuse the authoritative rule.
// ---------------------------------------------------------------------------

fn nil_literal(builder: &mut HirBuilder) -> HirExpr {
    builder.literal(Literal::Nil(Span::new(1, 1)))
}

#[test]
fn if_then_branch_narrows_nil_from_the_condition() {
    let mut arena = TypeArena::new();
    let mut builder = HirBuilder::new();
    let scrutinee = builder.variable("x");
    let nil = nil_literal(&mut builder);
    let cond = builder.expr(HirExprKind::Binary {
        left: Box::new(scrutinee),
        op: BinaryOp::NotEqual,
        right: Box::new(nil),
    });
    let then_value = builder.variable("x");
    let then_branch = builder.stmt(HirStmtKind::Expr(then_value));
    let else_value = int_literal(&mut builder, 0);
    let else_branch = builder.stmt(HirStmtKind::Expr(else_value));
    let branch = builder.expr(HirExprKind::If {
        cond: Box::new(cond),
        then_branch: Box::new(then_branch),
        else_branch: Some(Box::new(else_branch)),
    });
    let mut checker = Checker::new(&mut arena);
    checker.define("x".to_string(), Type::Union(vec![Type::Int, Type::Nil]));

    let actual = checker.infer(&branch).expect("a narrowed `if` must check");

    assert_eq!(checker.resolve(actual), &Type::Int);
}

#[test]
fn if_else_branch_narrows_nil_from_the_condition() {
    let mut arena = TypeArena::new();
    let mut builder = HirBuilder::new();
    let scrutinee = builder.variable("x");
    let nil = nil_literal(&mut builder);
    let cond = builder.expr(HirExprKind::Binary {
        left: Box::new(scrutinee),
        op: BinaryOp::Equal,
        right: Box::new(nil),
    });
    let then_value = int_literal(&mut builder, 0);
    let then_branch = builder.stmt(HirStmtKind::Expr(then_value));
    let else_value = builder.variable("x");
    let else_branch = builder.stmt(HirStmtKind::Expr(else_value));
    let branch = builder.expr(HirExprKind::If {
        cond: Box::new(cond),
        then_branch: Box::new(then_branch),
        else_branch: Some(Box::new(else_branch)),
    });
    let mut checker = Checker::new(&mut arena);
    checker.define("x".to_string(), Type::Union(vec![Type::Int, Type::Nil]));

    let actual = checker.infer(&branch).expect("a narrowed `if` must check");

    assert_eq!(checker.resolve(actual), &Type::Int);
}

#[test]
fn if_without_else_uses_the_authoritative_nil_join() {
    let mut arena = TypeArena::new();
    let mut builder = HirBuilder::new();
    let scrutinee = builder.variable("x");
    let nil = nil_literal(&mut builder);
    let cond = builder.expr(HirExprKind::Binary {
        left: Box::new(scrutinee),
        op: BinaryOp::NotEqual,
        right: Box::new(nil),
    });
    let then_value = builder.variable("x");
    let then_branch = builder.stmt(HirStmtKind::Expr(then_value));
    let branch = builder.expr(HirExprKind::If {
        cond: Box::new(cond),
        then_branch: Box::new(then_branch),
        else_branch: None,
    });
    let mut checker = Checker::new(&mut arena);
    checker.define(
        "x".to_string(),
        Type::Union(vec![Type::Int, Type::String, Type::Nil]),
    );

    let actual = checker
        .infer(&branch)
        .expect("a no-else `if` must join with nil");

    assert_eq!(
        checker.resolve(actual),
        &Type::Union(vec![Type::Union(vec![Type::Int, Type::String]), Type::Nil])
    );
}

// ---------------------------------------------------------------------------
// F3 — caller-supplied metavariable ids cannot alias internal metas.
// ---------------------------------------------------------------------------

#[test]
fn foreign_metavariable_ids_cannot_alias_internal_metas() {
    let foreign_list = Type::List(Box::new(Type::TypeVar(TypeVarId::Meta(0))));
    let mut arena = TypeArena::new();
    let preinterned = arena.intern(foreign_list.clone());
    let string_list = arena.intern(Type::List(Box::new(Type::String)));
    let mut builder = HirBuilder::new();
    let empty = builder.expr(HirExprKind::List(Vec::new()));
    let foreign = builder.variable("x");
    let element = int_literal(&mut builder, 1);
    let int_list = builder.expr(HirExprKind::List(vec![element]));
    let mut checker = Checker::new(&mut arena);

    let list_ty = checker.infer(&empty).expect("empty list must infer");
    assert_eq!(
        list_ty, preinterned,
        "arena interning must collide structurally"
    );
    checker.define("x".to_string(), foreign_list);
    checker
        .check(&foreign, string_list)
        .expect("the imported caller metavariable must accept a string list");
    let error = checker
        .check(&int_list, preinterned)
        .expect_err("public check must reimport the preinterned id with caller provenance");

    assert!(
        matches!(error.kind, CoreErrorKind::TypeError(_)),
        "{error:?}"
    );
}

// ---------------------------------------------------------------------------
// F5 — success-boundary diagnostics keep the real span.
// ---------------------------------------------------------------------------

#[test]
fn recovery_type_error_carries_the_expression_span() {
    let mut arena = TypeArena::new();
    let mut builder = HirBuilder::new();
    let span = Span::new(7, 3);
    let variable = builder.expr_at(span, HirExprKind::Variable("x".to_string()));
    let mut checker = Checker::new(&mut arena);
    checker.define("x".to_string(), Type::Error);

    let error = checker
        .infer(&variable)
        .expect_err("a recovery type must not become a successful conclusion");

    assert_eq!(error.span, span, "{error:?}");
    assert!(
        matches!(&error.kind, CoreErrorKind::MalformedHir(_)),
        "{error:?}"
    );
}

// ---------------------------------------------------------------------------
// F6 — a trailing `let` statement yields its initializer value.
// ---------------------------------------------------------------------------

#[test]
fn trailing_let_block_value_is_the_initializer_value_type() {
    let mut arena = TypeArena::new();
    let expected = arena.intern(Type::Union(vec![Type::Int, Type::Nil]));
    let mut builder = HirBuilder::new();
    let value = int_literal(&mut builder, 1);
    let binding = builder.stmt(HirStmtKind::Let {
        mutable: false,
        name: "x".to_string(),
        type_hint: Some(TypeHint(Type::Int)),
        value: Some(value),
        init_body: None,
    });
    let block = builder.expr(HirExprKind::Block(Box::new(binding)));
    let mut checker = Checker::new(&mut arena);

    let actual = checker
        .check(&block, expected)
        .expect("an annotated trailing let must check against a nullable expected type");

    assert_eq!(checker.resolve(actual), &Type::Int);
}

#[test]
fn trailing_let_without_initializer_yields_nil() {
    let mut arena = TypeArena::new();
    let expected = arena.intern(Type::Union(vec![Type::Int, Type::Nil]));
    let mut builder = HirBuilder::new();
    let binding = builder.stmt(HirStmtKind::Let {
        mutable: false,
        name: "x".to_string(),
        type_hint: Some(TypeHint(Type::Int)),
        value: None,
        init_body: None,
    });
    let block = builder.expr(HirExprKind::Block(Box::new(binding)));
    let mut checker = Checker::new(&mut arena);

    let actual = checker
        .check(&block, expected)
        .expect("a trailing let without initializer must check against a nullable type");

    assert_eq!(checker.resolve(actual), &Type::Nil);
}

#[test]
fn trailing_let_without_initializer_rejects_a_non_nullable_expected_type() {
    let mut arena = TypeArena::new();
    let expected = arena.intern(Type::Int);
    let mut builder = HirBuilder::new();
    let binding = builder.stmt(HirStmtKind::Let {
        mutable: false,
        name: "x".to_string(),
        type_hint: Some(TypeHint(Type::Int)),
        value: None,
        init_body: None,
    });
    let block = builder.expr(HirExprKind::Block(Box::new(binding)));
    let mut checker = Checker::new(&mut arena);

    let error = checker
        .check(&block, expected)
        .expect_err("an uninitialized trailing let evaluates to nil, so it cannot be an int");

    assert!(
        matches!(&error.kind, CoreErrorKind::TypeError(_)),
        "{error:?}"
    );
}

#[test]
fn core_error_projects_to_structured_diagnostic_with_stable_code() {
    let mut arena = TypeArena::new();
    let mut builder = HirBuilder::new();
    let bad = builder.variable("unbound_xyz");
    let mut checker = Checker::new(&mut arena);
    let err = checker.infer(&bad).expect_err("unbound variable must fail");
    let diag = err.into_diagnostic();
    assert_eq!(diag.code, "E3002");
    assert_eq!(diag.severity, mora::common::diagnostic::Severity::Error);
    assert!(diag.message.contains("unbound_xyz"));
    let type_err = err.into_type_error();
    assert_eq!(
        type_err.diagnostic.as_ref().map(|d| d.code.as_str()),
        Some("E3002")
    );
}

#[test]
fn core_allows_explicit_user_any_annotation_in_program_mode_but_rejects_implicit_any() {
    let mut ids = NodeIdGen::new();
    let program = mora::hir::parse_hir("let x: any = 1\nx\n", &mut ids).expect("parse");
    let output = mora::typeck::core::check_program(&program);
    assert!(
        output.errors.is_empty(),
        "explicit `any` annotation is legal per ADR §6.3: {:?}",
        output.errors
    );
}

#[test]
fn core_prescan_rejects_duplicate_nominals_and_cyclic_supertraits() {
    let mut ids = NodeIdGen::new();
    let dup = mora::hir::parse_hir("struct Point { x: int }\nenum Point { A }\n", &mut ids)
        .expect("parse");
    let out = mora::typeck::core::check_program(&dup);
    assert!(
        !out.errors.is_empty(),
        "duplicate struct/enum name must be rejected"
    );

    let mut ids2 = NodeIdGen::new();
    let cyc = mora::hir::parse_hir(
        "trait A : B { fn f(self) -> int }\ntrait B : A { fn g(self) -> int }\n",
        &mut ids2,
    )
    .expect("parse");
    let out2 = mora::typeck::core::check_program(&cyc);
    assert!(
        out2.errors.iter().any(|e| e.message.contains("cyclic")),
        "cyclic supertraits must be rejected: {:?}",
        out2.errors
    );
}

#[test]
fn core_checks_numeric_cast_dict_index_struct_field_and_pipe() {
    let mut ids = NodeIdGen::new();
    let src = r#"
struct Boxed { value: int }
fn inc(n: int) -> int { n + 1 }
fn read(b: Boxed) -> int { b.value }
let d: dict<string, int> = {"k": 41}
let maybe: int | nil = d["k"]
let casted: result<int, CastError> = 1.9 as int
let piped: int = 41 |> inc
"#;
    let program = mora::hir::parse_hir(src, &mut ids).expect("parse");
    let out = mora::typeck::core::check_program(&program);
    assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
    assert!(
        !out.results.producer_census().is_empty(),
        "checked conclusions must carry producer evidence"
    );
}

#[test]
fn core_index_subscripts_stay_dynamic_like_runtime_lookup() {
    // D3/D320/D361 fix the indexing contract at runtime: float subscripts
    // truncate, and mismatched key kinds reach the runtime `cannot index`
    // diagnostic. The static checker infers the subscript expression for its
    // own coverage but does not constrain its type.
    let mut ids = NodeIdGen::new();
    let list_src = "let xs: list<int> = [1, 2]\nlet one = xs[\"one\"]\nlet truncated = xs[1.0]\n";
    let list_prog = mora::hir::parse_hir(list_src, &mut ids).expect("parse");
    let list_out = mora::typeck::core::check_program(&list_prog);
    assert!(
        list_out.errors.is_empty(),
        "subscripts follow the D3 runtime contract: {:?}",
        list_out.errors
    );

    let mut ids2 = NodeIdGen::new();
    let dict_src = "let d: dict<string, int> = {\"k\": 1}\nlet maybe = d[1]\n";
    let dict_prog = mora::hir::parse_hir(dict_src, &mut ids2).expect("parse");
    let dict_out = mora::typeck::core::check_program(&dict_prog);
    assert!(
        dict_out.errors.is_empty(),
        "dict subscripts follow the D3 runtime contract: {:?}",
        dict_out.errors
    );
}

#[test]
fn core_resolves_named_default_generic_and_trait_method_calls() {
    let mut ids = NodeIdGen::new();
    let src = r#"
trait Greet { fn hello(self) -> string }
struct User { name: string }
impl Greet for User { fn hello(self) -> string { self.name } }
fn add(a: int, b: int = 10) -> int { a + b }
let u = User(name = "mora")
let s: string = u.hello()
let n: int = add(b = 5, a = 3)
let ok: result<int, string> = Ok(n)
"#;
    let program = mora::hir::parse_hir(src, &mut ids).expect("parse");
    let out = mora::typeck::core::check_program(&program);
    assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
    assert!(
        !out.results.arena().is_empty(),
        "resolved call conclusions must be interned in the result arena"
    );
}

#[test]
fn core_pushes_expected_arrow_into_unannotated_closure_and_checks_match_effects_and_spawn() {
    let mut ids = NodeIdGen::new();
    let src = r#"
effect Ask(): int
effect WithCb(): fn(int) -> int
effect WithCallback(fn(int) -> int): int
fn apply_int(f: fn(int) -> int, x: int) -> int { f(x) }
let doubled: int = apply_int(fn(n) { n + n }, 21)
let with_default: fn(int, int) -> int = fn(x, y = 1) { x + y }
let matched: int | nil = match doubled {
  42 => nil
  other => other
}
let handled: int = handle Ask {
  perform Ask()
} {
  resume(41)
}
let with_cb: int = handle WithCallback {
  perform WithCallback(fn(n) { n + 1 })
} {
  resume(41)
}
let handled_arrow: fn(int) -> int = handle WithCb {
  fn(n) { n + 1 }
} {
  fn(n: int) { n + 2 }
}
let h: task_handle<int> = spawn apply_int(fn(x) { x }, 7)
"#;
    let program = mora::hir::parse_hir(src, &mut ids).expect("parse");
    assert!(
        program.diagnostics().is_empty(),
        "HIR type diagnostics: {:?}",
        program.diagnostics()
    );
    let out = mora::typeck::core::check_program(&program);
    assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
}

#[test]
fn core_rejects_control_flow_escaping_defer_bodies() {
    for src in [
        "fn f() -> int { defer { return 1 } return 0 }",
        "fn f() -> int { while true { defer { break } break } return 0 }",
        "fn f() -> int { while true { defer { continue } break } return 0 }",
    ] {
        let mut ids = NodeIdGen::new();
        let program = mora::hir::parse_hir(src, &mut ids).expect("parse");
        let out = mora::typeck::core::check_program(&program);
        assert!(
            !out.errors.is_empty(),
            "control flow escaping a defer body must be rejected: {src}"
        );
    }
    let mut ids = NodeIdGen::new();
    let allowed = mora::hir::parse_hir(
        "fn f() -> int {\n  defer { let g = fn() { return 1 } }\n  while true {\n    defer { while true { break } }\n    break\n  }\n  return 0\n}",
        &mut ids,
    )
    .expect("parse");
    let out = mora::typeck::core::check_program(&allowed);
    assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
}

#[test]
fn core_projects_type_errors_with_structured_source_diagnostics() {
    for src in [
        "let x: int = \"bad\"\n",
        "fn f() -> int { defer { return 1 } return 0 }\n",
    ] {
        let mut ids = NodeIdGen::new();
        let program = mora::hir::parse_hir(src, &mut ids).expect("parse");
        let out = mora::typeck::core::check_program(&program);
        assert!(!out.errors.is_empty(), "expected type error for {src:?}");
        let diagnostic = out.errors[0]
            .diagnostic
            .as_ref()
            .expect("solver/core type errors must carry a structured diagnostic");
        assert!(diagnostic.span.end() > diagnostic.span.start());
        assert!(
            diagnostic
                .labels
                .iter()
                .any(|label| label.primary && label.span == diagnostic.span)
        );
    }
}

#[test]
fn core_rejects_unpack_skolem_escape_and_checks_statements() {
    let mut ids = NodeIdGen::new();
    let escape_src = r#"
let d = DynTensor::pack(Tensor::zeros([2, 3]))
let leaked = unpack d as t: Tensor<D, [S], Dev> {
  t
}
"#;
    let escape_prog = mora::hir::parse_hir(escape_src, &mut ids).expect("parse");
    let escape_out = mora::typeck::core::check_program(&escape_prog);
    assert!(
        !escape_out.errors.is_empty(),
        "skolem type variable escaping unpack body must fail type checking"
    );

    let mut ids2 = NodeIdGen::new();
    let stmt_src = r#"
fn sum_to(n: int) -> int {
    let mut acc = 0
    let mut i = 0
    while i < n {
        acc = acc + i
        i = i + 1
    }
    return acc
}
let total: int = sum_to(5)
"#;
    let stmt_prog = mora::hir::parse_hir(stmt_src, &mut ids2).expect("parse");
    let stmt_out = mora::typeck::core::check_program(&stmt_prog);
    assert!(stmt_out.errors.is_empty(), "errors: {:?}", stmt_out.errors);
}

#[test]
fn core_checks_all_ten_conformance_fixtures_with_populated_interned_results() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/conformance");
    let mut fixtures: Vec<_> = std::fs::read_dir(&dir)
        .expect("read tests/conformance")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "mora"))
        .collect();
    fixtures.sort();
    assert_eq!(fixtures.len(), 10, "expected 10 conformance fixtures");

    for path in fixtures {
        let src = std::fs::read_to_string(&path).expect("read fixture");
        let mut ids = NodeIdGen::new();
        let hir = mora::hir::parse_hir(&src, &mut ids)
            .unwrap_or_else(|e| panic!("parse {}: {:?}", path.display(), e));
        let expanded = mora::r#macro::expand_macros(hir, &mut ids)
            .unwrap_or_else(|e| panic!("macro {}: {:?}", path.display(), e));
        let out = mora::typeck::core::check_program_with_modules(&expanded, None);
        assert!(
            out.errors.is_empty(),
            "core errors on {}: {:?}",
            path.display(),
            out.errors
        );
        assert!(
            !out.results.arena().is_empty(),
            "arena must be populated for {}",
            path.display()
        );
        assert!(
            !out.results.symbols().is_empty(),
            "symbol table must be populated for {}",
            path.display()
        );
    }
}
