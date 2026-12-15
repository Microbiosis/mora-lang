//! Deterministic interning for structural frontend types and sub-components.

use std::collections::HashMap;

use crate::common::ids::SymbolId;

use super::{DeviceType, EffectRow, ShapeType, Type};

/// Stable identity of a type interned in a [`TypeArena`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeId(u32);

impl TypeId {
    pub fn get(self) -> u32 {
        self.0
    }
}

/// Stable identity of a [`ShapeType`] interned in a [`TypeArena`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShapeId(u32);

impl ShapeId {
    pub fn get(self) -> u32 {
        self.0
    }
}

/// Stable identity of a [`DeviceType`] interned in a [`TypeArena`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId(u32);

impl DeviceId {
    pub fn get(self) -> u32 {
        self.0
    }
}

/// Stable identity of an [`EffectRow`] interned in a [`TypeArena`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EffectRowId(u32);

impl EffectRowId {
    pub fn get(self) -> u32 {
        self.0
    }
}

/// Stable identity of a nominal type name interned in a [`TypeArena`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NominalId(u32);

impl NominalId {
    pub fn get(self) -> u32 {
        self.0
    }
}

/// Stores each distinct type and structural component once and assigns IDs in first-insertion order.
#[derive(Debug, Clone, Default)]
pub struct TypeArena {
    types: Vec<Type>,
    ids: HashMap<Type, TypeId>,
    shapes: Vec<ShapeType>,
    shape_ids: HashMap<ShapeType, ShapeId>,
    devices: Vec<DeviceType>,
    device_ids: HashMap<DeviceType, DeviceId>,
    effect_rows: Vec<EffectRow>,
    effect_row_ids: HashMap<EffectRow, EffectRowId>,
    nominals: Vec<SymbolId>,
    nominal_ids: HashMap<SymbolId, NominalId>,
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

    pub fn intern_shape(&mut self, shape: ShapeType) -> ShapeId {
        if let Some(&id) = self.shape_ids.get(&shape) {
            return id;
        }

        let raw = u32::try_from(self.shapes.len()).expect("shape arena exceeded u32 ID capacity");
        let id = ShapeId(raw);
        self.shapes.push(shape.clone());
        self.shape_ids.insert(shape, id);
        id
    }

    pub fn resolve_shape(&self, id: ShapeId) -> &ShapeType {
        self.shapes
            .get(id.0 as usize)
            .expect("shape ID does not belong to this arena")
    }

    pub fn intern_device(&mut self, device: DeviceType) -> DeviceId {
        if let Some(&id) = self.device_ids.get(&device) {
            return id;
        }

        let raw = u32::try_from(self.devices.len()).expect("device arena exceeded u32 ID capacity");
        let id = DeviceId(raw);
        self.devices.push(device.clone());
        self.device_ids.insert(device, id);
        id
    }

    pub fn resolve_device(&self, id: DeviceId) -> &DeviceType {
        self.devices
            .get(id.0 as usize)
            .expect("device ID does not belong to this arena")
    }

    pub fn intern_effect_row(&mut self, row: EffectRow) -> EffectRowId {
        if let Some(&id) = self.effect_row_ids.get(&row) {
            return id;
        }

        let raw = u32::try_from(self.effect_rows.len())
            .expect("effect row arena exceeded u32 ID capacity");
        let id = EffectRowId(raw);
        self.effect_rows.push(row.clone());
        self.effect_row_ids.insert(row, id);
        id
    }

    pub fn resolve_effect_row(&self, id: EffectRowId) -> &EffectRow {
        self.effect_rows
            .get(id.0 as usize)
            .expect("effect row ID does not belong to this arena")
    }

    pub fn intern_nominal(&mut self, name: SymbolId) -> NominalId {
        if let Some(&id) = self.nominal_ids.get(&name) {
            return id;
        }

        let raw =
            u32::try_from(self.nominals.len()).expect("nominal arena exceeded u32 ID capacity");
        let id = NominalId(raw);
        self.nominals.push(name);
        self.nominal_ids.insert(name, id);
        id
    }

    pub fn resolve_nominal(&self, id: NominalId) -> SymbolId {
        *self
            .nominals
            .get(id.0 as usize)
            .expect("nominal ID does not belong to this arena")
    }

    /// Return the interned identity for an already-interned nominal symbol.
    pub fn nominal_id(&self, name: SymbolId) -> Option<NominalId> {
        self.nominal_ids.get(&name).copied()
    }

    pub fn len(&self) -> usize {
        self.types.len()
    }

    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }
}
