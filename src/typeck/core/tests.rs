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
fn field_access_records_inherent_member_evidence() {
    use crate::common::results::{MethodMember, MethodOwner};
    use crate::hir::NodeIdGen;

    let mut ids = NodeIdGen::new();
    let src = "struct Boxed { value: int }\nfn read(b: Boxed) -> int { b.value }\n";
    let program = crate::hir::parse_hir(src, &mut ids).expect("parse");
    let mut arena = TypeArena::new();
    let mut checker = Checker::new_program(&mut arena);
    checker.run_program_body(&program);
    assert!(checker.errors.is_empty(), "errors: {:?}", checker.errors);
    let field = checker
        .recorded_method_resolutions
        .iter()
        .find(|(_, resolution)| resolution.member == MethodMember::Field)
        .map(|(_, resolution)| resolution.clone())
        .expect("field access must record member evidence");
    assert_eq!(
        field.owner,
        MethodOwner::Inherent,
        "a declared struct field is an inherent member"
    );
    assert_eq!(field.method, "value");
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
