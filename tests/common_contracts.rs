//! Contract tests for neutral frontend identities, sources, and diagnostics.

use std::collections::BTreeMap;

use mora::common::Span;
use mora::common::diagnostic::{Diagnostic, Label, Severity, Suggestion};
use mora::common::ids::{ModuleId, SourceId, SymbolId};
use mora::common::source::{SourceProvider, SourceText};

#[test]
fn identities_are_distinct_and_diagnostics_are_structured() {
    let source = SourceId::new(1);
    let module = ModuleId::new(1);
    let symbol = SymbolId::new(1);

    // Cross-type equality and substitution are rejected at compile time by the
    // distinct newtypes; each type still preserves its own raw identity value.
    assert_eq!(source.get(), 1);
    assert_eq!(module.get(), 1);
    assert_eq!(symbol.get(), 1);
    assert_ne!(source, SourceId::new(2));
    assert_ne!(module, ModuleId::new(2));
    assert_ne!(symbol, SymbolId::new(2));

    let diagnostic = Diagnostic::new("E0001", Severity::Error, "bad type", Span::default());
    assert_eq!(diagnostic.code, "E0001");
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(diagnostic.message, "bad type");
    assert_eq!(diagnostic.span, Span::default());
    assert!(diagnostic.labels.is_empty());
    assert!(diagnostic.notes.is_empty());
    assert!(diagnostic.suggestions.is_empty());
}

#[test]
fn source_text_indexes_line_starts_in_bytes() {
    let source = SourceText::new(SourceId::new(7), "α\r\nβ\n\nγ");

    assert_eq!(source.source_id, SourceId::new(7));
    assert_eq!(source.text, "α\r\nβ\n\nγ");
    assert_eq!(source.line_index, vec![0, 4, 7, 8]);
    assert_eq!(SourceText::new(SourceId::new(8), "").line_index, vec![0]);
    assert_eq!(
        SourceText::new(SourceId::new(9), "tail\n").line_index,
        vec![0, 5]
    );
}

#[test]
fn source_text_maps_byte_offsets_to_zero_based_spans() {
    let source = SourceText::new(SourceId::new(7), "α\r\nβ\n\nγ");

    assert_eq!(source.line_column(0), Some(Span::new(0, 0)));
    assert_eq!(source.line_column(2), Some(Span::new(0, 2)));
    assert_eq!(source.line_column(4), Some(Span::new(1, 0)));
    assert_eq!(source.line_column(6), Some(Span::new(1, 2)));
    assert_eq!(source.line_column(7), Some(Span::new(2, 0)));
    assert_eq!(source.line_column(8), Some(Span::new(3, 0)));
    assert_eq!(source.line_column(10), Some(Span::new(3, 2)));
    assert_eq!(source.line_column(1), None);
    assert_eq!(source.line_column(11), None);
}

#[derive(Default)]
struct MemorySourceProvider {
    modules: BTreeMap<ModuleId, SourceText>,
}

impl SourceProvider for MemorySourceProvider {
    fn resolve(&self, module: ModuleId) -> Option<SourceText> {
        self.modules.get(&module).cloned()
    }
}

#[test]
fn source_provider_resolves_only_registered_modules() {
    let mut provider = MemorySourceProvider::default();
    let module = ModuleId::new(3);
    let source = SourceText::new(SourceId::new(11), "let x = 1");
    provider.modules.insert(module, source.clone());

    assert_eq!(provider.resolve(module), Some(source));
    assert_eq!(provider.resolve(ModuleId::new(4)), None);
}

#[test]
fn diagnostics_preserve_structured_labels_notes_and_suggestions() {
    let source = SourceId::new(12);
    let related_source = SourceId::new(13);
    let primary = Label::primary(source, Span::new(2, 4), "expected a type");
    let secondary = Label::secondary(related_source, Span::new(8, 0), "binding defined here");
    let suggestion = Suggestion::new(source, Span::new(2, 4), "Int", "use an explicit type");
    let mut diagnostic = Diagnostic::new(
        "E0002",
        Severity::Error,
        "missing type annotation",
        Span::new(2, 4),
    );
    diagnostic.labels.push(primary.clone());
    diagnostic.labels.push(secondary.clone());
    diagnostic
        .notes
        .push("type inference cannot continue".to_string());
    diagnostic.suggestions.push(suggestion.clone());

    assert_eq!(diagnostic.labels, vec![primary, secondary]);
    assert_eq!(diagnostic.notes, vec!["type inference cannot continue"]);
    assert_eq!(diagnostic.suggestions, vec![suggestion]);
    assert!(diagnostic.labels[0].primary);
    assert!(!diagnostic.labels[1].primary);
    for severity in [Severity::Warning, Severity::Information, Severity::Hint] {
        let diagnostic = Diagnostic::new("W0001", severity, "warning", Span::default());
        assert_eq!(diagnostic.severity, severity);
    }
}
