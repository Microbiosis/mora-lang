//! Contract tests for checker-internal type provenance.

use super::Checker;
use crate::common::types::{Type, TypeArena, TypeVarId};
use crate::common::{Literal, Span};
use crate::hir::{HirExpr, HirExprKind, HirSpan, MacroScopeSet, NodeIdGen};

fn expr(ids: &mut NodeIdGen, kind: HirExprKind) -> HirExpr {
    HirExpr::new(
        ids.alloc(),
        HirSpan::new(Span::new(1, 1)),
        MacroScopeSet::empty(),
        kind,
    )
}

fn int_list(ids: &mut NodeIdGen, value: i64) -> HirExpr {
    let item = expr(
        ids,
        HirExprKind::Literal(Literal::Int(value, Span::new(1, 1))),
    );
    expr(ids, HirExprKind::List(vec![item]))
}

#[test]
fn public_check_imports_preinterned_ids_even_after_internal_inference() {
    let foreign_list = Type::List(Box::new(Type::TypeVar(TypeVarId::Meta(0))));
    let mut arena = TypeArena::new();
    let preinterned = arena.intern(foreign_list.clone());
    let mut ids = NodeIdGen::new();
    let empty = expr(&mut ids, HirExprKind::List(Vec::new()));
    let foreign = expr(&mut ids, HirExprKind::Variable("x".to_string()));
    let ints = int_list(&mut ids, 1);
    let string_item = expr(
        &mut ids,
        HirExprKind::Literal(Literal::String("value".to_string(), Span::new(1, 1))),
    );
    let strings = expr(&mut ids, HirExprKind::List(vec![string_item]));
    let mut checker = Checker::new(&mut arena);

    let inferred = checker.infer(&empty).expect("empty list must infer");
    assert_eq!(
        inferred, preinterned,
        "arena interning must collide structurally"
    );
    checker.define("x".to_string(), foreign_list);
    checker
        .check(&foreign, preinterned)
        .expect("the caller variable and expected type must share the imported foreign meta");
    checker
        .check(&ints, preinterned)
        .expect("the imported foreign meta must accept an int list");

    let internal_list = checker.resolve(inferred).clone();
    checker
        .check_expr(&strings, &internal_list)
        .expect("the foreign import must not solve the checker-internal Meta(0)");
}
