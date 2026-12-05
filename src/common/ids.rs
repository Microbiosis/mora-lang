//! Neutral identities shared by frontend producers and consumers.

/// Identifies a source text independently of its module or backing storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceId(u32);

impl SourceId {
    pub fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// Allocates a process-local nonzero source identity for an in-memory source.
    pub(crate) fn fresh() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};

        static NEXT: AtomicU32 = AtomicU32::new(1);
        let raw = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                Some(if current == u32::MAX { 1 } else { current + 1 })
            })
            .expect("source id atomic update must succeed");
        Self(raw)
    }

    pub fn get(self) -> u32 {
        self.0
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
