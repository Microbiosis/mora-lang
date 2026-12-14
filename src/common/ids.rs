//! Neutral identities shared by frontend producers and consumers.

use std::collections::HashMap;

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

/// Deterministic neutral string interner mapping symbol names to compact [`SymbolId`]s.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SymbolTable {
    names: Vec<String>,
    index: HashMap<String, SymbolId>,
}

impl SymbolTable {
    /// Creates an empty symbol table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Interns `name` and returns its canonical first-insertion [`SymbolId`].
    pub fn intern(&mut self, name: &str) -> SymbolId {
        if let Some(&id) = self.index.get(name) {
            return id;
        }
        let raw = u32::try_from(self.names.len()).expect("symbol table exceeded u32 ID capacity");
        let id = SymbolId::new(raw);
        let owned = name.to_string();
        self.names.push(owned.clone());
        self.index.insert(owned, id);
        id
    }

    /// Looks up the canonical [`SymbolId`] for `name` without mutating the table.
    pub fn lookup(&self, name: &str) -> Option<SymbolId> {
        self.index.get(name).copied()
    }

    /// Resolves a [`SymbolId`] back to its interned name, returning `"<unknown>"` if out of range.
    pub fn resolve(&self, id: SymbolId) -> &str {
        self.names
            .get(id.0 as usize)
            .map(String::as_str)
            .unwrap_or("<unknown>")
    }

    /// Returns the number of interned symbols.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Returns whether no symbols have been interned.
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Borrows the ordered slice of interned symbol names for deterministic serialization.
    pub fn as_slice(&self) -> &[String] {
        &self.names
    }

    /// Reconstructs a [`SymbolTable`] preserving exact [`SymbolId`] ordering from serialized names.
    pub fn from_names(names: Vec<String>) -> Self {
        let mut index = HashMap::with_capacity(names.len());
        for (i, name) in names.iter().enumerate() {
            let raw = u32::try_from(i).expect("symbol table exceeded u32 ID capacity");
            index.entry(name.clone()).or_insert(SymbolId::new(raw));
        }
        Self { names, index }
    }
}

// Node identity handles are owned by `hir`: `common` deliberately has no way to mint
// one, so the neutral layer cannot forge a node identity that the tree never issued.
