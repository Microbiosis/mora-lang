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
