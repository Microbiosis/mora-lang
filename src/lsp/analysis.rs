//! Read-only LSP analysis snapshots and the per-module document cache.
//!
//! Parsing, HIR lowering, macro expansion, and type inference run only when a
//! document is opened or changed. Providers consume the immutable projection
//! built here and never re-enter the frontend.

mod index;

use std::collections::HashMap;
use std::ops::Deref;

use crate::common::diagnostic::Diagnostic as StructuredDiagnostic;
use crate::common::ids::SourceId;
use crate::hir::program::HirProgram;
use crate::hir::typed::AnalysisSnapshot as TypeSnapshot;
use crate::lsp::document::DocumentTree;
use crate::lsp::providers::position::ByteRange;
use crate::lsp::server::DocumentState;

/// LSP diagnostic plus the structured compiler diagnostic it was projected from.
#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
    pub severity: u8,
    pub message: String,
    pub source: String,
    pub structured: Option<StructuredDiagnostic>,
}

/// A lexical declaration in the cached analysis.
#[derive(Debug, Clone)]
pub struct AnalysisSymbol {
    pub id: usize,
    pub name: String,
    pub kind: &'static str,
    pub range: ByteRange,
    /// Source-facing detail, including explicit annotations, used by hover.
    pub detail: Option<String>,
    /// Fail-closed type detail projected for completion.
    pub completion_detail: Option<String>,
}

/// Pre-rendered hover contents for one identifier occurrence.
#[derive(Debug, Clone)]
pub struct AnalysisHover {
    pub range: ByteRange,
    pub contents: String,
}

/// A declaration or use resolved to a lexical symbol.
#[derive(Debug, Clone)]
pub struct AnalysisReference {
    pub symbol_id: Option<usize>,
    pub name: String,
    pub range: ByteRange,
    pub declaration: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct AnalysisToken {
    pub line: usize,
    pub range: ByteRange,
    pub kind: f64,
}

/// The complete immutable provider input for one module.
pub struct AnalysisSnapshot {
    pub diagnostics: Vec<Diagnostic>,
    pub symbols: Vec<AnalysisSymbol>,
    pub types: TypeSnapshot,
    pub hover: Vec<AnalysisHover>,
    pub references: Vec<AnalysisReference>,
    folds: Vec<(usize, usize)>,
    semantic_tokens: Vec<AnalysisToken>,
    builtin_types: Vec<(String, String)>,
}

impl AnalysisSnapshot {
    pub(crate) fn build(
        hir: &HirProgram,
        types: TypeSnapshot,
        diagnostics: Vec<Diagnostic>,
        text: &str,
        source_id: SourceId,
    ) -> Self {
        let projection = index::project(hir, &types, text, source_id);
        Self {
            diagnostics,
            symbols: projection.symbols,
            types,
            hover: projection.hover,
            references: projection.references,
            folds: projection.folds,
            semantic_tokens: projection.semantic_tokens,
            builtin_types: projection.builtin_types,
        }
    }

    pub fn builtin_type(&self, name: &str) -> Option<&str> {
        self.builtin_types
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map(|(_, detail)| detail.as_str())
    }

    pub fn folds(&self) -> &[(usize, usize)] {
        &self.folds
    }

    pub fn semantic_tokens(&self) -> &[AnalysisToken] {
        &self.semantic_tokens
    }

    pub fn symbol(&self, id: usize) -> Option<&AnalysisSymbol> {
        self.symbols.get(id)
    }

    pub fn symbol_at(&self, offset: usize) -> Option<&AnalysisSymbol> {
        self.symbols
            .iter()
            .filter(|symbol| symbol.range.start <= offset && offset <= symbol.range.end)
            .min_by_key(|symbol| symbol.range.end - symbol.range.start)
    }

    pub fn reference_at(&self, offset: usize) -> Option<&AnalysisReference> {
        self.references
            .iter()
            .filter(|reference| reference.range.start <= offset && offset <= reference.range.end)
            .min_by_key(|reference| reference.range.end - reference.range.start)
    }

    pub fn references_for(&self, symbol_id: usize) -> impl Iterator<Item = &AnalysisReference> {
        self.references
            .iter()
            .filter(move |reference| reference.symbol_id == Some(symbol_id))
    }
}

/// Server-owned cache of independently analyzed modules.
///
/// The map view is retained for providers: every request still performs a pure
/// lookup by URI, while document mutations go through this cache's incremental
/// `did_change` entrypoint.
#[derive(Default)]
pub struct CachedDocumentTree {
    docs: HashMap<String, DocumentState>,
    typecheck_calls: u64,
}

impl CachedDocumentTree {
    pub fn open(uri: impl Into<String>, text: impl Into<String>) -> Self {
        let mut cache = Self::default();
        cache.open_document(uri, text.into(), 1);
        cache
    }

    pub fn open_document(&mut self, uri: impl Into<String>, text: String, version: i64) {
        let uri = uri.into();
        let tree = DocumentTree::build(&text);
        self.typecheck_calls += 1;
        self.docs.insert(
            uri.clone(),
            DocumentState {
                uri,
                text,
                version,
                parse_calls: 1,
                tree,
            },
        );
    }

    pub fn did_change(&mut self, uri: impl Into<String>, text: impl Into<String>) {
        let uri = uri.into();
        let version = self
            .docs
            .get(&uri)
            .map_or(1, |document| document.version + 1);
        self.did_change_with_version(uri, text.into(), version);
    }

    pub fn did_change_with_version(&mut self, uri: impl Into<String>, text: String, version: i64) {
        let uri = uri.into();
        let Some(previous) = self.docs.get(&uri) else {
            self.open_document(uri, text, version);
            return;
        };
        let tree = DocumentTree::rebuild(&previous.tree, &previous.text, &text);
        let parse_calls = previous.parse_calls + 1;
        self.typecheck_calls += 1;
        self.docs.insert(
            uri.clone(),
            DocumentState {
                uri,
                text,
                version,
                parse_calls,
                tree,
            },
        );
    }

    pub fn module(&self, uri: &str) -> Option<&DocumentState> {
        self.docs.get(uri)
    }

    pub fn parse_calls(&self, uri: &str) -> u64 {
        self.docs
            .get(uri)
            .map_or(0, |document| document.parse_calls)
    }

    pub fn typecheck_calls(&self) -> u64 {
        self.typecheck_calls
    }

    pub fn remove(&mut self, uri: &str) -> Option<DocumentState> {
        self.docs.remove(uri)
    }
}

impl Deref for CachedDocumentTree {
    type Target = HashMap<String, DocumentState>;

    fn deref(&self) -> &Self::Target {
        &self.docs
    }
}
