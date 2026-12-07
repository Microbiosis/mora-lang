//! Neutral identities shared by frontend producers and consumers.

use std::num::NonZeroU32;

/// Identifies a source text independently of its module or backing storage.
///
/// Manually constructed IDs share the allocator's numeric space. Callers that mix
/// [`SourceId::new`] with [`SourceId::fresh`] must avoid choosing the same raw ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceId(u32);

impl SourceId {
    pub fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// Allocates a process-local nonzero source identity for an in-memory source.
    ///
    /// Panics after the numeric space is exhausted instead of wrapping and
    /// silently reusing an identity.
    pub(crate) fn fresh() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};

        static NEXT: AtomicU32 = AtomicU32::new(1);
        let raw = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                advance_source_id(current)
            })
            .expect("source id space exhausted");
        Self(raw)
    }

    pub fn get(self) -> u32 {
        self.0
    }
}

fn advance_source_id(current: u32) -> Option<u32> {
    match current {
        0 | u32::MAX => None,
        current => Some(current + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::advance_source_id;

    #[test]
    fn source_id_allocator_exhaustion_is_fail_closed() {
        assert_eq!(advance_source_id(1), Some(2));
        assert_eq!(advance_source_id(u32::MAX - 1), Some(u32::MAX));
        assert_eq!(advance_source_id(u32::MAX), None);
        assert_eq!(advance_source_id(0), None);
    }
}

/// Identifies a module independently of its source path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModuleId(u32);

impl ModuleId {
    pub fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub fn get(self) -> u32 {
        self.0
    }
}

/// Identifies a symbol in a compilation's symbol table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SymbolId(u32);

impl SymbolId {
    pub fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub fn get(self) -> u32 {
        self.0
    }
}

/// Copyable query handle for an owned HIR node identity.
///
/// The owned `NodeId` remains private to `hir`; this handle only supports side-table
/// lookup and cannot construct or clone a tree node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeIdRef(NonZeroU32);

impl NodeIdRef {
    pub(crate) fn from_nonzero(raw: NonZeroU32) -> Self {
        Self(raw)
    }

    pub fn get(self) -> u32 {
        self.0.get()
    }
}
