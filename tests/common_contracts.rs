//! Contract tests for neutral frontend identities, sources, and diagnostics.

use std::collections::BTreeMap;

use mora::common::diagnostic::{Diagnostic, Label, Severity, Suggestion};
use mora::common::ids::{ModuleId, SourceId, SymbolId};
use mora::common::source::{SourceProvider, SourceText};
use mora::common::span::{SourcePosition, SourceRange, SourceSpan};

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

    let span = SourceSpan::new(source, 4, 9);
    let diagnostic = Diagnostic::new("E0001", Severity::Error, "bad type", span);
    assert_eq!(diagnostic.code, "E0001");
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(diagnostic.message, "bad type");
    assert_eq!(diagnostic.span, span);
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

    assert_eq!(
        source.line_column(0),
        Some(SourcePosition { line: 0, column: 0 })
    );
    assert_eq!(
        source.line_column(2),
        Some(SourcePosition { line: 0, column: 2 })
    );
    assert_eq!(
        source.line_column(4),
        Some(SourcePosition { line: 1, column: 0 })
    );
    assert_eq!(
        source.line_column(6),
        Some(SourcePosition { line: 1, column: 2 })
    );
    assert_eq!(
        source.line_column(7),
        Some(SourcePosition { line: 2, column: 0 })
    );
    assert_eq!(
        source.line_column(8),
        Some(SourcePosition { line: 3, column: 0 })
    );
    assert_eq!(
        source.line_column(10),
        Some(SourcePosition { line: 3, column: 2 })
    );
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
    let primary_span = SourceSpan::new(source, 4, 8);
    let secondary_span = SourceSpan::new(related_source, 2, 6);
    let suggestion_span = SourceSpan::new(source, 4, 6);
    let primary = Label::primary(primary_span, "expected a type");
    let secondary = Label::secondary(secondary_span, "binding defined here");
    let suggestion = Suggestion::new(suggestion_span, "Int", "use an explicit type");
    let mut diagnostic = Diagnostic::new(
        "E0002",
        Severity::Error,
        "missing type annotation",
        primary_span,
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
        let diagnostic =
            Diagnostic::new("W0001", severity, "warning", SourceSpan::new(source, 0, 0));
        assert_eq!(diagnostic.severity, severity);
    }
}

#[test]
fn source_spans_preserve_byte_ranges_and_validate_order() {
    let source = SourceId::new(21);
    let span = SourceSpan::new(source, 3, 9);

    assert_eq!(span.source_id(), source);
    assert_eq!(span.start(), 3);
    assert_eq!(span.end(), 9);
    assert_eq!(
        SourceSpan::try_new(source, 9, 9),
        Some(SourceSpan::new(source, 9, 9))
    );
    assert_eq!(SourceSpan::try_new(source, 10, 9), None);
}

#[test]
#[should_panic(expected = "start must not exceed end")]
fn source_span_new_rejects_reversed_ranges() {
    let _ = SourceSpan::new(SourceId::new(21), 10, 9);
}

#[test]
fn source_text_rejects_invalid_source_spans() {
    let source_id = SourceId::new(22);
    let source = SourceText::new(source_id, "aα");

    assert_eq!(
        source.line_column_range(SourceSpan::new(source_id, 0, 3)),
        Some(SourceRange {
            start: SourcePosition { line: 0, column: 0 },
            end: SourcePosition { line: 0, column: 3 },
        })
    );
    assert_eq!(
        source.line_column_range(SourceSpan::new(SourceId::new(23), 0, 1)),
        None
    );
    assert_eq!(
        source.line_column_range(SourceSpan::new(source_id, 0, 4)),
        None
    );
    assert_eq!(
        source.line_column_range(SourceSpan::new(source_id, 2, 3)),
        None
    );
    assert_eq!(
        source.line_column_range(SourceSpan::new(source_id, 1, 2)),
        None
    );
}

#[test]
fn source_text_maps_utf8_ranges_at_scalar_boundaries() {
    let source_id = SourceId::new(24);
    let source = SourceText::new(source_id, "aα\r\nβ🙂z");

    assert_eq!(
        source.line_column_range(SourceSpan::new(source_id, 1, 3)),
        Some(SourceRange {
            start: SourcePosition { line: 0, column: 1 },
            end: SourcePosition { line: 0, column: 3 },
        })
    );
    assert_eq!(
        source.line_column_range(SourceSpan::new(source_id, 1, 7)),
        Some(SourceRange {
            start: SourcePosition { line: 0, column: 1 },
            end: SourcePosition { line: 1, column: 2 },
        })
    );
    assert_eq!(
        source.line_column_range(SourceSpan::new(source_id, 7, 11)),
        Some(SourceRange {
            start: SourcePosition { line: 1, column: 2 },
            end: SourcePosition { line: 1, column: 6 },
        })
    );
    assert_eq!(
        source.line_column_range(SourceSpan::new(source_id, 12, 12)),
        Some(SourceRange {
            start: SourcePosition { line: 1, column: 7 },
            end: SourcePosition { line: 1, column: 7 },
        })
    );
    assert_eq!(source.line_column(2), None);
    assert_eq!(source.line_column(6), None);
    assert_eq!(source.line_column(8), None);
}

#[test]
fn neutral_contracts_use_source_aware_ranges() {
    let source = SourceText::new(SourceId::new(25), "abc");
    let span = SourceSpan::new(source.source_id, 0, 2);
    let position: Option<SourcePosition> = source.line_column(0);
    let range: Option<SourceRange> = source.line_column_range(span);
    let label = Label::primary(span, "primary");
    let suggestion = Suggestion::new(span, "x", "replacement");
    let diagnostic = Diagnostic::new("E0003", Severity::Error, "bad range", span);
    let diagnostic_span: &SourceSpan = &diagnostic.span;
    let label_span: &SourceSpan = &label.span;
    let suggestion_span: &SourceSpan = &suggestion.span;

    assert_eq!(position, Some(SourcePosition { line: 0, column: 0 }));
    assert_eq!(
        range,
        Some(SourceRange {
            start: SourcePosition { line: 0, column: 0 },
            end: SourcePosition { line: 0, column: 2 },
        })
    );
    assert_eq!(diagnostic_span, &span);
    assert_eq!(label_span, &span);
    assert_eq!(suggestion_span, &span);
}

#[test]
fn diagnostics_map_cross_file_label_and_suggestion_ranges() {
    let primary_source_id = SourceId::new(26);
    let related_source_id = SourceId::new(27);
    let primary_source = SourceText::new(primary_source_id, "abcd\nef");
    let related_source = SourceText::new(related_source_id, "xy\nzz");
    let primary_span = SourceSpan::new(primary_source_id, 1, 3);
    let related_span = SourceSpan::new(related_source_id, 3, 5);
    let suggestion_span = SourceSpan::new(primary_source_id, 1, 2);
    let mut diagnostic = Diagnostic::new("E0004", Severity::Error, "cross-file", primary_span);
    diagnostic
        .labels
        .push(Label::primary(primary_span, "primary"));
    diagnostic
        .labels
        .push(Label::secondary(related_span, "related"));
    diagnostic
        .suggestions
        .push(Suggestion::new(suggestion_span, "Z", "replace"));

    assert_eq!(diagnostic.span.source_id(), primary_source_id);
    assert_eq!(diagnostic.labels[0].span.source_id(), primary_source_id);
    assert_eq!(diagnostic.labels[1].span.source_id(), related_source_id);
    assert_eq!(
        primary_source.line_column_range(diagnostic.labels[0].span),
        Some(SourceRange {
            start: SourcePosition { line: 0, column: 1 },
            end: SourcePosition { line: 0, column: 3 },
        })
    );
    assert_eq!(
        related_source.line_column_range(diagnostic.labels[1].span),
        Some(SourceRange {
            start: SourcePosition { line: 1, column: 0 },
            end: SourcePosition { line: 1, column: 2 },
        })
    );
    assert_eq!(
        primary_source.line_column_range(diagnostic.suggestions[0].span),
        Some(SourceRange {
            start: SourcePosition { line: 0, column: 1 },
            end: SourcePosition { line: 0, column: 2 },
        })
    );
}

#[test]
fn symbol_table_interns_deterministically_and_roundtrips() {
    let mut table = mora::common::ids::SymbolTable::new();
    assert!(table.is_empty());
    assert_eq!(table.len(), 0);

    let a = table.intern("alpha");
    let b = table.intern("beta");
    let a2 = table.intern("alpha");
    assert_eq!(a, a2);
    assert_ne!(a, b);
    assert_eq!(a.get(), 0);
    assert_eq!(b.get(), 1);
    assert_eq!(table.len(), 2);
    assert!(!table.is_empty());
    assert_eq!(table.lookup("beta"), Some(b));
    assert_eq!(table.lookup("missing"), None);
    assert_eq!(table.resolve(a), "alpha");
    assert_eq!(table.resolve(b), "beta");
    assert_eq!(table.resolve(SymbolId::new(999)), "<unknown>");

    let rebuilt = mora::common::ids::SymbolTable::from_names(table.as_slice().to_vec());
    assert_eq!(rebuilt, table);
    assert_eq!(rebuilt.lookup("alpha"), Some(a));
    assert_eq!(rebuilt.resolve(b), "beta");
}
