//! Contract tests for the real-HIR bidirectional type checker core.

use mora::common::types::{EffectRow, Type, TypeArena, TypeVarId};
use mora::common::{Literal, Span};
use mora::hir::{
    HirCallee, HirExpr, HirExprKind, HirParam, HirProgram, HirSpan, HirStmt, HirStmtKind,
    MacroScopeSet, NodeIdGen,
};
use mora::typeck::core::{Checker, CoreErrorKind, Env, generalize};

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
        HirExpr::new(
            self.ids.alloc(),
            HirSpan::new(Span::new(1, 1)),
            MacroScopeSet::empty(),
            kind,
        )
    }

    fn stmt(&mut self, kind: HirStmtKind) -> HirStmt {
        HirStmt::new(
            self.ids.alloc(),
            HirSpan::new(Span::new(1, 1)),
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
        }],
        body: Box::new(body),
    });
    let bind_identity = builder.stmt(HirStmtKind::Let {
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

    let generalized = generalize(&env, &ty);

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
    let receiver = int_literal(&mut builder, 1);
    let method_call = builder.expr(HirExprKind::MethodCall {
        receiver: Box::new(receiver),
        method: "unsupported".to_string(),
        args: Vec::new(),
        named_args: Vec::new(),
    });
    let mut checker = Checker::new(&mut arena);

    let error = checker
        .infer(&method_call)
        .expect_err("unsupported HIR must not invent a type");

    assert!(
        matches!(&error.kind, CoreErrorKind::UnsupportedHir(_)),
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
