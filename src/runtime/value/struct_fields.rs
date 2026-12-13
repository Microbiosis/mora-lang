//! Foundation #2: Fixed-slot indexed storage for nominal `Value::StructInstance`.
//!
//! Architectural guarantees:
//! - Eliminates per-instance `HashMap<String, Value>` and field-name `String` clones:
//!   fields live contiguously in declaration order inside a single `Arc<Vec<Value>>`.
//! - Cloning a [`StructFields`] handle is **$O(1)$** (`Arc::clone`).
//! - Field lookup by compile-time slot index is a direct array read (`slots[idx]`),
//!   and lookup by name delegates to the shared [`StructDefRuntime::field_index`] table.
//! - Perceus/FBIP destructive `ProjectField` replaces an extracted slot with
//!   [`Value::MissingArg`] (distinct from [`Value::Nil`]) in **$O(1)$** when uniquely owned
//!   (`Arc::strong_count == 1`), preserving exact slot indices for sibling projections in any order.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use crate::runtime::value::dict::Dict;
use crate::runtime::value::{StructDefRuntime, Value};

/// Contiguous fixed-slot field storage for a nominal `Value::StructInstance`.
#[derive(Clone, Default)]
pub struct StructFields(Arc<Vec<Value>>);

impl StructFields {
    /// Wrap a pre-populated declaration-ordered slot vector without copying.
    #[inline]
    pub fn from_slots(slots: Vec<Value>) -> Self {
        Self(Arc::new(slots))
    }

    /// Borrow the raw contiguous slot slice.
    #[inline]
    pub fn as_slots(&self) -> &[Value] {
        &self.0
    }

    /// Total number of declared field slots.
    #[inline]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the struct has zero fields.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Count of live (non-moved-out) field slots.
    #[inline]
    pub(crate) fn live_len(&self) -> usize {
        self.0
            .iter()
            .filter(|v| !matches!(v, Value::MissingArg))
            .count()
    }

    /// Read field by declaration slot index (returns `None` if out of bounds or moved out).
    #[inline]
    pub fn get_slot(&self, slot: usize) -> Option<&Value> {
        self.0.get(slot).filter(|v| !matches!(v, Value::MissingArg))
    }

    /// Read field by name using the struct definition's slot index table.
    #[inline]
    pub fn get_by_name(&self, def: &StructDefRuntime, name: &str) -> Option<&Value> {
        let slot = def.field_index(name)?;
        self.get_slot(slot)
    }

    /// Destructively extract slot `slot` in $O(1)$ **only** when uniquely owned
    /// (`Arc::strong_count == 1`) and not yet moved out, leaving a zero-cost
    /// [`Value::MissingArg`] tombstone so sibling `ProjectField` slots stay intact.
    #[inline]
    pub(crate) fn take_slot_if_unique(&mut self, slot: usize) -> Option<Value> {
        let slots = Arc::get_mut(&mut self.0)?;
        let cell = slots.get_mut(slot)?;
        if matches!(cell, Value::MissingArg) {
            return None;
        }
        Some(std::mem::replace(cell, Value::MissingArg))
    }

    /// Destructively extract a named field in $O(1)$ when uniquely owned.
    #[inline]
    pub(crate) fn take_by_name_if_unique(
        &mut self,
        def: &StructDefRuntime,
        name: &str,
    ) -> Option<Value> {
        let slot = def.field_index(name)?;
        self.take_slot_if_unique(slot)
    }

    /// Exclusively borrow a named field slot for in-place pattern-match moves when uniquely owned.
    #[inline]
    pub(crate) fn get_mut_by_name_if_unique(
        &mut self,
        def: &StructDefRuntime,
        name: &str,
    ) -> Option<&mut Value> {
        let slot = def.field_index(name)?;
        let cell = Arc::get_mut(&mut self.0)?.get_mut(slot)?;
        if matches!(cell, Value::MissingArg) {
            return None;
        }
        Some(cell)
    }

    /// Update slot `slot` via Copy-on-Write (`Arc::make_mut`).
    #[inline]
    pub(crate) fn set_slot_cow(&mut self, slot: usize, val: Value) {
        let slots = Arc::make_mut(&mut self.0);
        if let Some(cell) = slots.get_mut(slot) {
            *cell = val;
        }
    }

    /// Materialize a `Dict` snapshot of all live fields (used only by explicit `.to_dict()`).
    pub fn to_dict(&self, def: &StructDefRuntime) -> Dict {
        let mut map = HashMap::with_capacity(self.0.len());
        for (idx, fdef) in def.fields.iter().enumerate() {
            if let Some(v) = self.get_slot(idx) {
                map.insert(fdef.name.clone(), v.clone());
            }
        }
        map.into()
    }
}

impl PartialEq for StructFields {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || *self.0 == *other.0
    }
}

impl fmt::Debug for StructFields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.0.iter()).finish()
    }
}
