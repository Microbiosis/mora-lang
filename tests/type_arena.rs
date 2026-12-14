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
