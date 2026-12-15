//! Domain rules for built-in container semantics.

use crate::common::types::Type;

/// Dict indexing has the same missing-key semantics as `dict.get`.
///
/// `Any` already includes `nil`; keeping it as a union would create a redundant
/// `Any | nil` that incorrectly rejects every dynamic method call.
pub(crate) fn dict_index_type(value: &Type) -> Type {
    match value {
        Type::Any => Type::Any,
        Type::Union(members) if members.is_empty() => Type::Any,
        // Flatten `(A | B) | nil` into `A | B | nil`: a nested union would make
        // membership tests (equality, ordering) fail on the inner union as a whole.
        Type::Union(members) => {
            let mut flattened = members.clone();
            if !flattened.contains(&Type::Nil) {
                flattened.push(Type::Nil);
            }
            Type::Union(flattened)
        }
        _ => Type::Union(vec![value.clone(), Type::Nil]),
    }
}

/// `any` is the explicit opt-in to runtime dict-key method dispatch.
///
/// The type-hint parser represents bare `any` as an empty union in nested
/// positions, so both spellings are part of the same dynamic boundary.
pub(crate) fn dict_key_dispatch_is_dynamic(key: &Type) -> bool {
    matches!(key, Type::Any) || matches!(key, Type::Union(members) if members.is_empty())
}

/// A dict has a closed method set unless its key type is explicitly dynamic.
pub(crate) fn dict_has_closed_method_set(key: &Type) -> bool {
    !dict_key_dispatch_is_dynamic(key)
}
