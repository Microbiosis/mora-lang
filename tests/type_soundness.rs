//! Soundness contracts for union subtyping, nullable branches, and match exhaustiveness.

use mora::common::types::Type;
use mora::test_support::pipeline::type_errors;

fn errors(source: &str) -> Vec<String> {
    type_errors(source)
        .expect("source must parse and lower")
        .into_iter()
        .map(|error| error.message)
        .collect()
}

#[test]
fn union_on_the_left_requires_every_member_to_be_a_subtype() {
    let nullable_int = Type::Union(vec![Type::Int, Type::Nil]);
    assert!(!nullable_int.subtype_of(&Type::Int));
    assert!(!nullable_int.subtype_of(&Type::Float));
    assert!(Type::Int.subtype_of(&nullable_int));
}

#[test]
fn nullable_if_branch_cannot_escape_into_a_non_nullable_annotation() {
    let source = r#"
let y = if true then (if false then 1 end) else 2.5 end
let z: float = y
z
"#;
    let diagnostics = errors(source);
    assert!(
        !diagnostics.is_empty(),
        "a statically non-nullable annotation must reject a value that may be nil"
    );
}

#[test]
fn non_exhaustive_enum_match_is_rejected() {
    let source = r#"
enum Color
  Red
  Green
end
let c = Color::Green
let r = match c with
  Color::Red => 1
end
r
"#;
    let diagnostics = errors(source);
    assert!(
        diagnostics
            .iter()
            .any(|message| message.contains("non-exhaustive")),
        "expected a non-exhaustive match diagnostic, got {diagnostics:?}"
    );
}

#[test]
fn guarded_enum_arm_does_not_count_as_exhaustive() {
    let source = r#"
enum Color
  Red
  Green
end
let c = Color::Green
let r = match c with
  Color::Red when true => 1
  Color::Green => 2
end
r
"#;
    let diagnostics = errors(source);
    assert!(
        diagnostics
            .iter()
            .any(|message| message.contains("non-exhaustive")),
        "a guarded arm may fail its guard, so it cannot prove exhaustiveness: {diagnostics:?}"
    );
}

#[test]
fn exhaustive_enum_match_is_accepted() {
    let source = r#"
enum Color
  Red
  Green
end
let c = Color::Green
let r = match c with
  Color::Red => 1
  Color::Green => 2
end
r
"#;
    assert!(
        errors(source).is_empty(),
        "exhaustive enum match must typecheck"
    );
}

#[test]
fn wildcard_match_is_exhaustive() {
    let source = r#"
let value = 42
let result = match value with
  0 => "zero"
  _ => "other"
end
result
"#;
    assert!(errors(source).is_empty(), "wildcard match must typecheck");
}

#[test]
fn bool_match_with_both_literals_is_exhaustive() {
    let source = r#"
let value = true
let result = match value with
  true => 1
  false => 0
end
result
"#;
    assert!(errors(source).is_empty(), "true/false match must typecheck");
}

#[test]
fn result_match_with_ok_and_err_is_exhaustive() {
    let source = r#"
let value: result<int, string> = Ok(1)
let result = match value with
  Ok(v) => v
  Err(_) => 0
end
result
"#;
    assert!(errors(source).is_empty(), "Ok/Err match must typecheck");
}

#[test]
fn assign_rejects_indexed_target_instead_of_dropping_it() {
    let source = "let a = [1, 2, 3]\nassign a[0] = [9, 9, 9]\na\n";
    if let Ok((_, diagnostics)) = mora::test_support::pipeline::compile(source) {
        assert!(
            !diagnostics.is_empty(),
            "indexed assign target must be rejected, not silently lowered to `assign a = ...`"
        );
    }
}

#[test]
fn assign_to_a_bare_name_remains_valid() {
    let source = "let a = [1, 2, 3]\nassign a = [9, 9, 9]\na\n";
    assert!(
        errors(source).is_empty(),
        "bare-name assign must remain valid"
    );
}

#[test]
fn trait_impl_signature_mismatch_is_rejected() {
    let source = r#"
trait Adder
  task add(self, x: int): int
end
struct S
  x: int
end
impl Adder for S
  task add(self, x: string): string
    return x
  end
end
"#;
    let diagnostics = errors(source);
    assert!(
        !diagnostics.is_empty(),
        "impl method signature must conform to the trait declaration"
    );
}

#[test]
fn trait_impl_without_annotations_inherits_the_trait_contract() {
    let source = r#"
trait Adder
  task add(self, x: int): int
end
struct S
  x: int
end
impl Adder for S
  task add(self, x)
    return x + 1
  end
end
let s = S(x = 1)
s.add("bad")
"#;
    let diagnostics = errors(source);
    assert!(
        !diagnostics.is_empty(),
        "an unannotated impl parameter must still obey the trait's annotated parameter type"
    );
}

#[test]
fn trait_impl_return_type_mismatch_is_rejected() {
    let source = r#"
trait Producer
  task produce(self): int
end
struct S
  x: int
end
impl Producer for S
  task produce(self): string
    return "bad"
  end
end
"#;
    let diagnostics = errors(source);
    assert!(
        !diagnostics.is_empty(),
        "impl return type must be a subtype of the trait return type"
    );
}

#[test]
fn duplicate_trait_impl_is_rejected() {
    let source = r#"
trait Producer
  task produce(self): int
end
struct S
  x: int
end
impl Producer for S
  task produce(self): int
    return 1
  end
end
impl Producer for S
  task produce(self): int
    return 2
  end
end
"#;
    let diagnostics = errors(source);
    assert!(
        diagnostics
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "duplicate trait impl must be rejected, got {diagnostics:?}"
    );
}

#[test]
fn duplicate_inherent_method_is_rejected() {
    let source = r#"
struct S
  x: int
end
impl S
  task value(self): int
    return 1
  end
end
impl S
  task value(self): int
    return 2
  end
end
"#;
    let diagnostics = errors(source);
    assert!(
        diagnostics
            .iter()
            .any(|message| message.contains("duplicate") || message.contains("conflicting")),
        "duplicate inherent method must be rejected, got {diagnostics:?}"
    );
}

#[test]
fn matching_trait_impl_is_accepted() {
    let source = r#"
trait Adder
  task add(self, x: int): int
end
struct S
  x: int
end
impl Adder for S
  task add(self, x: int): int
    return self.x + x
  end
end
let s = S(x = 1)
s.add(2)
"#;
    assert!(
        errors(source).is_empty(),
        "matching trait impl must typecheck"
    );
}

fn imported_symbols(module_source: &str) -> mora::typeck::modules::ImportedModuleSymbols {
    let mut ids = mora::hir::NodeIdGen::new();
    let root = mora::hir::parse_hir("import \"m\"\n", &mut ids).expect("parse root");
    let modules = std::collections::HashMap::from([("m".to_string(), module_source.to_string())]);
    let (symbols, diagnostics) =
        mora::typeck::modules::hir::collect_imported_symbols_hir(&root, Some(&modules));
    assert!(
        diagnostics.is_empty(),
        "module diagnostics: {diagnostics:?}"
    );
    symbols
}

#[test]
fn cross_module_export_preserves_effect_row_variables() {
    let symbols = imported_symbols("export task open_row(): int ! ..e\n  return 1\nend\n");
    let row = symbols
        .fn_effect_rows
        .get("open_row")
        .expect("exported effect row");
    assert!(
        matches!(row, mora::common::types::EffectRow::Var(_)),
        "row variables must remain polymorphic across module boundaries, got {row:?}"
    );
}

#[test]
fn forall_on_the_left_is_not_silently_instantiated_by_boolean_checks() {
    let bound = mora::common::types::TypeVarId::Meta(7);
    let polymorphic = Type::ForAll(vec![bound.clone()], Box::new(Type::TypeVar(bound)));
    assert!(!polymorphic.subtype_of(&Type::Int));
    assert!(!polymorphic.compatible_with(&Type::Int));
}

#[test]
fn forall_on_the_right_does_not_capture_free_rigid_variables() {
    let bound = mora::common::types::TypeVarId::Rigid("T".to_string());
    let polymorphic = Type::ForAll(vec![bound.clone()], Box::new(Type::TypeVar(bound.clone())));
    assert!(
        !Type::TypeVar(bound).subtype_of(&polymorphic),
        "a free rigid variable must not be captured by a same-named quantifier"
    );
    let unused = Type::ForAll(
        vec![mora::common::types::TypeVarId::Rigid("T".to_string())],
        Box::new(Type::Int),
    );
    assert!(Type::Int.subtype_of(&unused));
}

#[test]
fn non_nil_guard_narrows_optional_struct_for_field_access() {
    let source = r#"
struct Item
  value: int
end
let items: dict<string, Item> = {}
let item = items.get("key")
if item != nil then
  item.value
end
"#;
    assert!(
        errors(source).is_empty(),
        "a non-nil guard must narrow Item | nil to Item before field access"
    );
}

#[test]
fn forall_on_the_right_skolemizes_meta_bound_variables() {
    let bound = mora::common::types::TypeVarId::Meta(11);
    let polymorphic = Type::ForAll(vec![bound.clone()], Box::new(Type::TypeVar(bound)));
    assert!(
        !Type::Int.subtype_of(&polymorphic),
        "a concrete type must not satisfy a polymorphic type by instantiating it"
    );
    assert!(
        !Type::Int.compatible_with(&polymorphic),
        "compatibility must apply the same Skolem discipline as subtyping"
    );
}

#[test]
fn low_level_unification_rejects_uninstantiated_forall() {
    use mora::common::Span;
    use mora::typeck::solver::unify::{Constraint, SpannedConstraint, solve_spanned};

    let bound = mora::common::types::TypeVarId::Meta(9);
    let polymorphic = Type::ForAll(vec![bound.clone()], Box::new(Type::TypeVar(bound)));
    let equality = SpannedConstraint::new(
        Constraint::Eq(Box::new(polymorphic.clone()), Box::new(Type::Int)),
        Span::default(),
    );
    assert!(solve_spanned(&equality, &Default::default()).is_err());

    let subtyping = SpannedConstraint::new(
        Constraint::Subtype {
            sub: Box::new(polymorphic),
            sup: Box::new(Type::Int),
        },
        Span::default(),
    );
    assert!(solve_spanned(&subtyping, &Default::default()).is_err());
}
