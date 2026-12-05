//! Deterministic interning for structural frontend types.

use std::collections::HashMap;

use super::Type;

/// Stable identity of a type interned in a [`TypeArena`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeId(u32);

/// Stores each distinct type once and assigns IDs in first-insertion order.
#[derive(Default)]
pub struct TypeArena {
    types: Vec<Type>,
    ids: HashMap<Type, TypeId>,
}

impl TypeArena {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn intern(&mut self, ty: Type) -> TypeId {
        if let Some(&id) = self.ids.get(&ty) {
            return id;
        }

        let raw = u32::try_from(self.types.len()).expect("type arena exceeded u32 ID capacity");
        let id = TypeId(raw);
        self.types.push(ty.clone());
        self.ids.insert(ty, id);
        id
    }

    pub fn resolve(&self, id: TypeId) -> &Type {
        self.types
            .get(id.0 as usize)
            .expect("type ID does not belong to this arena")
    }

    pub fn len(&self) -> usize {
        self.types.len()
    }

    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }
}
