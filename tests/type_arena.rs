//! Contract tests for stable interned frontend type identities.

use mora::common::types::{Type, TypeArena};

#[test]
fn equal_types_share_a_stable_id() {
    let mut arena = TypeArena::new();
    assert!(arena.is_empty());
    let a = arena.intern(Type::Int);
    let b = arena.intern(Type::Int);
    let c = arena.intern(Type::String);

    assert_eq!(a, b);
    assert_ne!(a, c);
    assert_eq!(arena.resolve(a), &Type::Int);
    assert_eq!(arena.resolve(c), &Type::String);
    assert_eq!(arena.len(), 2);
    assert!(!arena.is_empty());
}

#[test]
fn type_arena_interns_shapes_devices_effect_rows_and_nominals() {
    use mora::common::Device;
    use mora::common::ids::SymbolId;
    use mora::common::types::{
        DeviceId, DeviceType, DimExpr, EffectRow, EffectRowId, NominalId, ShapeId, ShapeType,
        TypeArena, TypeId,
    };

    let mut arena = TypeArena::new();
    let t1: TypeId = arena.intern(Type::Int);
    assert_eq!(t1.get(), 0);

    let s1: ShapeId = arena.intern_shape(ShapeType::Ranked(vec![DimExpr::Known(4)]));
    let s2 = arena.intern_shape(ShapeType::Ranked(vec![DimExpr::Known(4)]));
    let s3 = arena.intern_shape(ShapeType::Unranked(None));
    assert_eq!(s1, s2);
    assert_ne!(s1, s3);
    assert_eq!(s1.get(), 0);
    assert_eq!(s3.get(), 1);
    assert_eq!(
        arena.resolve_shape(s1),
        &ShapeType::Ranked(vec![DimExpr::Known(4)])
    );
    assert_eq!(arena.resolve_shape(s3), &ShapeType::Unranked(None));

    let d1: DeviceId = arena.intern_device(DeviceType::Concrete(Device::Cpu));
    let d2 = arena.intern_device(DeviceType::Concrete(Device::Cpu));
    let d3 = arena.intern_device(DeviceType::Concrete(Device::Cuda(0)));
    assert_eq!(d1, d2);
    assert_ne!(d1, d3);
    assert_eq!(d1.get(), 0);
    assert_eq!(d3.get(), 1);
    assert_eq!(arena.resolve_device(d1), &DeviceType::Concrete(Device::Cpu));
    assert_eq!(
        arena.resolve_device(d3),
        &DeviceType::Concrete(Device::Cuda(0))
    );

    let e1: EffectRowId = arena.intern_effect_row(EffectRow::Cons(
        "io".to_string(),
        Box::new(EffectRow::Empty),
    ));
    let e2 = arena.intern_effect_row(EffectRow::Cons(
        "io".to_string(),
        Box::new(EffectRow::Empty),
    ));
    let e3 = arena.intern_effect_row(EffectRow::Empty);
    assert_eq!(e1, e2);
    assert_ne!(e1, e3);
    assert_eq!(e1.get(), 0);
    assert_eq!(e3.get(), 1);
    assert_eq!(
        arena.resolve_effect_row(e1),
        &EffectRow::Cons("io".to_string(), Box::new(EffectRow::Empty))
    );
    assert_eq!(arena.resolve_effect_row(e3), &EffectRow::Empty);

    let n1: NominalId = arena.intern_nominal(SymbolId::new(3));
    let n2 = arena.intern_nominal(SymbolId::new(3));
    let n3 = arena.intern_nominal(SymbolId::new(7));
    assert_eq!(n1, n2);
    assert_ne!(n1, n3);
    assert_eq!(n1.get(), 0);
    assert_eq!(n3.get(), 1);
    assert_eq!(arena.resolve_nominal(n1), SymbolId::new(3));
    assert_eq!(arena.resolve_nominal(n3), SymbolId::new(7));

    let cloned = arena.clone();
    assert!(!format!("{cloned:?}").is_empty());
    assert_eq!(cloned.resolve(t1), &Type::Int);
    assert_eq!(cloned.resolve_nominal(n1), SymbolId::new(3));
}

#[test]
fn solver_substitution_applies_and_caches_interned_type_ids() {
    use mora::common::types::{
        DeviceType, DimExpr, EffectRow, ShapeType, Type, TypeArena, TypeVarId,
    };
    use mora::common::{Device, Span};
    use mora::typeck::solver::HMInference;
    use mora::typeck::solver::unify::{Constraint, SpannedConstraint, Substitution, solve_spanned};

    let mut arena = TypeArena::new();
    let v = TypeVarId::Meta(0);
    let list_v = arena.intern(Type::List(Box::new(Type::TypeVar(v.clone()))));
    let constraint = SpannedConstraint::new(
        Constraint::Eq(Box::new(Type::TypeVar(v)), Box::new(Type::Int)),
        Span::new(1, 1),
    );
    let mut subst = solve_spanned(&constraint, &Substitution::new()).expect("solves");
    let resolved_first = subst.apply_id(&mut arena, list_v);
    let resolved_second = subst.apply_id(&mut arena, list_v);
    assert_eq!(resolved_first, resolved_second);
    assert_eq!(
        arena.resolve(resolved_first),
        &Type::List(Box::new(Type::Int))
    );

    // Cache must invalidate whenever a row binding mutates the substitution in place.
    let open_fn = arena.intern(Type::Arrow(
        Box::new(Type::Int),
        Box::new(Type::Int),
        EffectRow::Var("r".to_string()),
    ));
    let before_row = subst.apply_id(&mut arena, open_fn);
    assert_eq!(before_row, open_fn);
    subst.bind_row(
        "r".to_string(),
        EffectRow::Cons("io".to_string(), Box::new(EffectRow::Empty)),
    );
    let after_row = subst.apply_id(&mut arena, open_fn);
    assert_ne!(after_row, before_row);
    assert_eq!(
        arena.resolve(after_row),
        &Type::Arrow(
            Box::new(Type::Int),
            Box::new(Type::Int),
            EffectRow::Cons("io".to_string(), Box::new(EffectRow::Empty)),
        )
    );

    // Shape and device variable bindings stored via ShapeId / DeviceId invalidate and resolve.
    let shape_var = TypeVarId::Meta(1);
    let dev_var = TypeVarId::Meta(2);
    let tensor_var = Type::Tensor {
        dtype: Box::new(Type::Float),
        shape: ShapeType::Unranked(Some(shape_var)),
        device: DeviceType::Var(dev_var),
    };
    let concrete_tensor = Type::Tensor {
        dtype: Box::new(Type::Float),
        shape: ShapeType::Ranked(vec![DimExpr::Known(8)]),
        device: DeviceType::Concrete(Device::Cpu),
    };
    let tensor_id = arena.intern(tensor_var.clone());
    let before_tensor = subst.apply_id(&mut arena, tensor_id);
    assert_eq!(before_tensor, tensor_id);
    let tensor_constraint = SpannedConstraint::new(
        Constraint::Eq(Box::new(tensor_var), Box::new(concrete_tensor.clone())),
        Span::new(1, 1),
    );
    let mut subst = solve_spanned(&tensor_constraint, &subst).expect("tensor unification solves");
    let after_tensor = subst.apply_id(&mut arena, tensor_id);
    assert_ne!(after_tensor, before_tensor);
    assert_eq!(arena.resolve(after_tensor), &concrete_tensor);

    // HMInference owns TypeArena + SymbolTable and interns fresh type variables and TypeEnv entries.
    let mut hm = HMInference::new();
    let fresh0 = hm.fresh_type_var_id_interned();
    let fresh1 = hm.fresh_type_var_id_interned();
    assert_ne!(fresh0, fresh1);
    assert_eq!(hm.arena.resolve(fresh0), &Type::TypeVar(TypeVarId::Meta(0)));
    assert_eq!(hm.arena.resolve(fresh1), &Type::TypeVar(TypeVarId::Meta(1)));

    let fresh0_ty = hm.arena.resolve(fresh0).clone();
    hm.env.add(
        &mut hm.symbols,
        &mut hm.arena,
        "x".to_string(),
        fresh0_ty.clone(),
    );
    assert!(hm.symbols.lookup("x").is_some());
    assert!(hm.env.contains(&hm.symbols, "x"));
    assert_eq!(hm.env.get(&hm.symbols, &hm.arena, "x"), Some(&fresh0_ty));
    assert_eq!(hm.env.free_variables(&hm.arena), vec![TypeVarId::Meta(0)]);
    assert_eq!(
        hm.env.all_bindings(&hm.symbols, &hm.arena),
        vec![("x".to_string(), fresh0_ty)]
    );
}
