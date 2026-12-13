//! A10 guard for the frontend rewrite's passed-test migration ledger.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::Path;

use mora::common::json::{self, JsonValue};
use mora::test_support::TempDir;

const BASELINE_PASSED: u64 = 2_173;
const EXPECTED_NEW_PASSED: u64 = 2_687;
const LEDGER_PATH: &str = "tests/frontend_rewrite_test_migration.json";
const CATEGORIES: [&str; 5] = [
    "eval_removed",
    "repl_removed",
    "migrated_to_new_frontend",
    "semantic_change_replacement",
    "added",
];
const ADDED_KINDS: [&str; 3] = ["new_coverage", "migration_test", "regression_test"];

type MigrationResult<T> = Result<T, Box<dyn Error>>;

#[derive(Debug, Clone)]
struct TestMigrationEntry {
    test_name: String,
    category: String,
    reason: String,
    related_item: String,
    added_kind: Option<String>,
}

#[derive(Debug, Clone)]
struct TestMigrationLedger {
    entries: Vec<TestMigrationEntry>,
}

impl TestMigrationLedger {
    fn load(path: &str) -> MigrationResult<Self> {
        let path = Path::new(path);
        let resolved = if path.is_absolute() {
            path.to_path_buf()
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
        };
        let source = std::fs::read_to_string(&resolved)?;
        let root = json::parse(&source)?;
        let object = root
            .as_object()
            .ok_or("migration ledger root must be an object")?;
        if object.get("schema_version").and_then(json_i64) != Some(1) {
            return Err("unsupported migration ledger schema".into());
        }
        let values = object
            .get("entries")
            .and_then(JsonValue::as_array)
            .ok_or("migration ledger must contain an entries array")?;
        let mut entries = Vec::with_capacity(values.len());
        for (index, value) in values.iter().enumerate() {
            let entry = TestMigrationEntry::parse(value)
                .map_err(|error| format!("migration entry {index}: {error}"))?;
            entries.push(entry);
        }
        let ledger = Self { entries };
        ledger.validate_schema()?;
        Ok(ledger)
    }

    fn validate_schema(&self) -> Result<(), String> {
        let mut test_names = BTreeSet::new();
        for entry in &self.entries {
            if entry.test_name.trim().is_empty() {
                return Err(format!("entry has an empty test_name: {entry:?}"));
            }
            if !test_names.insert(entry.test_name.as_str()) {
                return Err(format!("duplicate test_name {:?}", entry.test_name));
            }
            if !CATEGORIES.contains(&entry.category.as_str()) {
                return Err(format!(
                    "{}: invalid category {:?}",
                    entry.test_name, entry.category
                ));
            }
            if entry.reason.trim().is_empty() {
                return Err(format!("{}: reason must not be empty", entry.test_name));
            }
            if entry.related_item.trim().is_empty() {
                return Err(format!(
                    "{}: related_item must not be empty",
                    entry.test_name
                ));
            }
            match (entry.category.as_str(), entry.added_kind.as_deref()) {
                ("added", Some(kind)) if ADDED_KINDS.contains(&kind) => {}
                ("added", _) => {
                    return Err(format!(
                        "{}: added entry must declare a valid added_kind",
                        entry.test_name
                    ));
                }
                (_, None) => {}
                (_, Some(_)) => {
                    return Err(format!(
                        "{}: only added entries may declare added_kind",
                        entry.test_name
                    ));
                }
            }
        }
        Ok(())
    }

    fn validate(&self, baseline_passed: u64, new_passed: u64) -> Result<(), String> {
        if baseline_passed != BASELINE_PASSED {
            return Err(format!(
                "baseline passed count must remain {BASELINE_PASSED} before R5, got {baseline_passed}"
            ));
        }
        self.validate_schema()?;

        let removed = self
            .entries
            .iter()
            .filter(|entry| matches!(entry.category.as_str(), "eval_removed" | "repl_removed"))
            .count() as u64;
        let added = self
            .entries
            .iter()
            .filter(|entry| entry.category == "added")
            .count() as u64;
        let expected = baseline_passed
            .checked_sub(removed)
            .and_then(|count| count.checked_add(added))
            .ok_or_else(|| {
                format!("migration count underflow: {baseline_passed} - {removed} + {added}")
            })?;
        if expected != new_passed {
            return Err(format!(
                "migration count mismatch: expected {expected} ({baseline_passed} - {removed} + {added}), got {new_passed}"
            ));
        }
        Ok(())
    }
}

impl TestMigrationEntry {
    fn parse(value: &JsonValue) -> Result<Self, String> {
        let object = value.as_object().ok_or("entry must be an object")?;
        require_keys(object, &["test_name", "category", "reason", "related_item"])?;
        let added_kind = match object.get("added_kind") {
            None | Some(JsonValue::Null) => Ok(None),
            Some(JsonValue::String_(kind)) => Ok(Some(kind.clone())),
            Some(_) => Err("field \"added_kind\" must be a string or null".to_string()),
        }?;
        Ok(Self {
            test_name: string_field(object, "test_name")?,
            category: string_field(object, "category")?,
            reason: string_field(object, "reason")?,
            related_item: string_field(object, "related_item")?,
            added_kind,
        })
    }
}

fn require_keys(object: &BTreeMap<String, JsonValue>, keys: &[&str]) -> Result<(), String> {
    for key in keys {
        if !object.contains_key(*key) {
            return Err(format!("missing field {key:?}"));
        }
    }
    Ok(())
}

fn string_field(object: &BTreeMap<String, JsonValue>, key: &str) -> Result<String, String> {
    object
        .get(key)
        .and_then(JsonValue::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("field {key:?} must be a string"))
}

fn json_i64(value: &JsonValue) -> Option<i64> {
    let JsonValue::Number(number) = value else {
        return None;
    };
    if !number.is_finite()
        || number.fract() != 0.0
        || *number < i64::MIN as f64
        || *number >= 9_223_372_036_854_775_808.0
    {
        return None;
    }
    Some(*number as i64)
}

#[test]
fn migration_ledger_matches_baseline_delta() {
    let ledger = TestMigrationLedger::load(LEDGER_PATH).unwrap();
    assert!(ledger.validate(2_173, 2_173).is_err());
    assert!(ledger.validate(2_173, 2_172).is_err());
    assert!(ledger.validate(2_173, EXPECTED_NEW_PASSED).is_ok());
}

#[test]
fn ledger_backfills_all_post_baseline_passed_additions() {
    let ledger = TestMigrationLedger::load(LEDGER_PATH).expect("load migration ledger");
    assert_eq!(ledger.entries.len(), 587);
    let additions: Vec<&TestMigrationEntry> = ledger
        .entries
        .iter()
        .filter(|entry| entry.category == "added")
        .collect();
    assert_eq!(additions.len(), 548);
    assert!(additions.iter().all(|entry| entry.added_kind.is_some()));

    let mut actual: Vec<&str> = additions
        .iter()
        .map(|entry| entry.test_name.as_str())
        .collect();
    actual.sort();
    let mut expected = [
        "tests/doc_link_hygiene.rs::docs_do_not_advertise_removed_runtime_features",
        "tests/w2_5_closure_and_safety.rs::junction_security_probe_is_deterministic_across_repeated_runs",
        "tests/defect_probe_gates.rs::probe_manifest_has_exactly_seventy_classified_entries",
        "tests/defect_probe_gates.rs::manifest_covers_exactly_the_fixture_files",
        "tests/defect_probe_gates.rs::manifest_rejects_missing_required_fields",
        "tests/defect_probe_gates.rs::manifest_rejects_fractional_numeric_fields",
        "tests/defect_probe_gates.rs::diagnostic_records_keep_category_span_and_message_together",
        "tests/defect_probe_gates.rs::manifest_rejects_non_repository_relative_probe_paths",
        "tests/defect_probe_gates.rs::diagnostic_matching_requires_single_stderr_record",
        "tests/defect_probe_gates.rs::adr_superseded_probes_are_not_contracts",
        "tests/defect_probe_gates.rs::v3_08_is_static_only",
        "tests/defect_probe_gates.rs::platform_gate_matches_current_target",
        "tests/defect_probe_gates.rs::windows_job_descendant_is_assigned_before_resume_and_terminated",
        "tests/defect_probe_gates.rs::timeout_covers_descendant_pipe_drain",
        "tests/defect_probe_gates.rs::contract_and_regression_probes_match_declared_expectations",
        "tests/defect_probe_gates.rs::characterization_probes_match_declared_expectations",
        "tests/defect_probe_gates.rs::known_defect_probes_match_declared_expectations",
        "tests/frontend_rewrite_test_migration.rs::migration_ledger_matches_baseline_delta",
        "tests/frontend_rewrite_test_migration.rs::ledger_backfills_all_post_baseline_passed_additions",
        "tests/core_architecture_guard.rs::bytecode_version_matches_codec",
        "tests/core_architecture_guard.rs::dependency_scanner_detects_fully_qualified_paths",
        "tests/core_architecture_guard.rs::dependency_scanner_ignores_comments_and_string_literals",
        "tests/bytecode_v7.rs::v7_roundtrips_and_v6_is_rejected_before_decode",
        "tests/bytecode_v7.rs::v7_checksum_valid_layout_corruption_is_rejected",
        "tests/migrate_v2_skeleton.rs::migrates_task_keyword",
        "tests/migrate_v2_skeleton.rs::migrates_import_keyword",
        "tests/migrate_v2_skeleton.rs::migrates_export_keyword",
        "tests/migrate_v2_skeleton.rs::migrates_assign_to_place_assignment",
        "tests/migrate_v2_skeleton.rs::migrates_tag_attributes",
        "tests/migrate_v2_skeleton.rs::migrates_line_comments",
        "tests/migrate_v2_skeleton.rs::migrates_labels",
        "tests/migrate_v2_skeleton.rs::migrates_for_block_delimiters",
        "tests/migrate_v2_skeleton.rs::unsupported_construct_returns_structured_diagnostic",
        "tests/migrate_v2_skeleton.rs::diagnostic_spans_map_through_prior_edits",
        "tests/migrate_v2_skeleton.rs::migration_does_not_rewrite_string_or_comment_contents",
        "tests/migrate_v2_skeleton.rs::rejects_malformed_task_header",
        "tests/migrate_v2_skeleton.rs::rejects_malformed_for_header",
        "tests/migrate_v2_skeleton.rs::rejects_unsupported_assignment_rhs_tokens",
        "tests/migrate_v2_skeleton.rs::migrates_task_header_with_trailing_comment",
        "tests/migrate_v2_skeleton.rs::migrates_for_header_with_trailing_comment",
        "tests/migrate_v2_skeleton.rs::migrates_labeled_for_header_with_trailing_comment",
        "tests/migrate_v2_skeleton.rs::migrates_exported_task_header_with_trailing_comment",
        "tests/migrate_v2_skeleton.rs::rejects_task_parameter_list_with_missing_operand",
        "tests/migrate_v2_skeleton.rs::rejects_task_parameter_with_missing_type",
        "tests/migrate_v2_skeleton.rs::rejects_for_header_with_trailing_as",
        "tests/migrate_v2_skeleton.rs::rejects_assignment_rhs_with_trailing_as",
        "tests/migrate_v2_skeleton.rs::rejects_assignment_rhs_if_expression",
        "tests/migrate_v2_skeleton.rs::rejects_for_header_if_expression",
        "tests/migrate_v2_skeleton.rs::rejects_contextual_constructs_in_assignment_rhs",
        "tests/migrate_v2_skeleton.rs::rejects_nested_contextual_constructs_in_assignment_rhs",
        "tests/migrate_v2_skeleton.rs::rejects_contextual_constructs_in_for_headers",
        "tests/migrate_v2_skeleton.rs::rejects_nested_contextual_constructs_in_for_headers",
        "tests/migrate_v2_skeleton.rs::rejects_invalid_literal_spellings_in_assignment_rhs",
        "tests/migrate_v2_skeleton.rs::rejects_invalid_literal_spellings_in_for_headers",
        "tests/migrate_v2_skeleton.rs::rejects_invalid_literal_spellings_in_nested_expressions",
        "tests/migrate_v2_skeleton.rs::rejects_invalid_literal_spellings_in_tag_arguments",
        "tests/migrate_v2_skeleton.rs::migrates_supported_literal_spellings",
        "tests/migrate_v2_skeleton.rs::deeply_nested_expression_returns_diagnostic_in_subprocess",
        "tests/migrate_v2_skeleton.rs::rejects_cross_newline_select_in_assignment_rhs",
        "tests/migrate_v2_skeleton.rs::rejects_cross_newline_select_in_for_header_iterables",
        "tests/migrate_v2_skeleton.rs::migrates_valid_import_strings",
        "tests/migrate_v2_skeleton.rs::rejects_invalid_import_strings",
        "tests/frontend_rewrite_test_migration.rs::ledger_validation_rejects_missing_reasons_and_duplicate_names",
        "tests/frontend_rewrite_test_migration.rs::ledger_validation_enforces_categories_and_added_kinds",
        "tests/frontend_rewrite_test_migration.rs::ledger_validation_accounts_for_removals_additions_and_replacements",
        "tests/frontend_rewrite_test_migration.rs::ledger_validation_requires_the_fixed_baseline",
        "tests/frontend_rewrite_test_migration.rs::ledger_loader_rejects_invalid_schema_and_entries",
        "tests/build_artifact_cleanup.rs::what_if_preserves_artifacts_and_logs_the_intended_command",
        "tests/build_artifact_cleanup.rs::real_invocation_removes_target_and_logs_cargo_output",
        "tests/build_artifact_cleanup.rs::missing_manifest_fails_without_deleting_anything",
        "tests/build_artifact_cleanup.rs::zero_argument_what_if_uses_the_current_execution_worktree",
        "tests/build_artifact_cleanup.rs::process_guard_matches_canonical_and_alternate_absolute_paths",
        "tests/build_artifact_cleanup.rs::process_guard_fails_closed_for_relative_path_references",
        "tests/build_artifact_cleanup.rs::process_guard_classifies_rustc_output_path_options",
        "tests/build_artifact_cleanup.rs::process_guard_tracks_end_of_options_positional_paths",
        "tests/build_artifact_cleanup.rs::process_guard_treats_rustc_test_as_boolean",
        "tests/build_artifact_cleanup.rs::process_guard_fails_closed_unless_a_process_is_proven_unrelated",
        "tests/common_contracts.rs::identities_are_distinct_and_diagnostics_are_structured",
        "tests/common_contracts.rs::source_text_indexes_line_starts_in_bytes",
        "tests/common_contracts.rs::source_text_maps_byte_offsets_to_zero_based_spans",
        "tests/common_contracts.rs::source_provider_resolves_only_registered_modules",
        "tests/common_contracts.rs::diagnostics_preserve_structured_labels_notes_and_suggestions",
        "tests/common_contracts.rs::source_spans_preserve_byte_ranges_and_validate_order",
        "tests/common_contracts.rs::source_span_new_rejects_reversed_ranges",
        "tests/common_contracts.rs::source_text_rejects_invalid_source_spans",
        "tests/common_contracts.rs::source_text_maps_utf8_ranges_at_scalar_boundaries",
        "tests/common_contracts.rs::neutral_contracts_use_source_aware_ranges",
        "tests/common_contracts.rs::diagnostics_map_cross_file_label_and_suggestion_ranges",
        "tests/type_arena.rs::equal_types_share_a_stable_id",
        "tests/lexer_v2.rs::double_minus_is_two_unary_tokens_and_comments_are_removed",
        "tests/lexer_v2.rs::lexemes_keep_source_ids_and_utf8_byte_spans",
        "tests/lexer_v2.rs::operators_use_longest_match_and_respect_identifier_boundaries",
        "tests/lexer_v2.rs::keywords_follow_v2_and_removed_keywords_become_identifiers",
        "tests/lexer_v2.rs::malformed_input_emits_error_tokens_without_losing_bytes",
        "tests/lexer_v2.rs::reserved_effect_labels_have_dedicated_token_kinds",
        "tests/cst_v2.rs::parser_never_silently_discards_unexpected_tokens",
        "tests/cst_v2.rs::diagnostics_match_error_node_spans",
        "tests/cst_v2.rs::match_arm_without_arrow_is_not_silently_accepted",
        "tests/cst_v2.rs::red_tree_diagnostics_use_absolute_offsets",
        "tests/cst_incremental.rs::malformed_statement_edit_reuses_unchanged_siblings",
        "tests/cst_v2.rs::parser_consumes_lossless_lexemes_and_public_parse_forwards_source_id",
        "tests/cst_v2.rs::match_missing_arrow_diagnostic_has_context_and_arm_end_span",
        "tests/cst_v2.rs::select_missing_arrow_and_trailing_tokens_are_visible",
        "tests/cst_v2.rs::error_token_diagnostic_uses_exact_invalid_character_span",
        "tests/cst_incremental.rs::incremental_reparse_preserves_nonzero_source_id",
        "tests/pipeline_e2e.rs::cst_diagnostics_keep_nonzero_source_id",
        "tests/pipeline_e2e.rs::pipeline_missing_arrow_message_is_contextual",
        "tests/lsp_syntax_diagnostics.rs::lsp_cst_diagnostics_keep_nonzero_source_id",
        "tests/hir_identity_v2.rs::hir_node_ids_are_unique_and_types_cannot_use_recovery_values",
        "tests/hir_identity_v2.rs::type_ast_rejects_recovery_and_malformed_syntax",
        "tests/hir_identity_v2.rs::type_ast_preserves_valid_syntax_text_span_and_type",
        "tests/hir_identity_v2.rs::node_ids_from_independent_generators_do_not_collide",
        "tests/hir_identity_v2.rs::walk_preserves_macro_scopes_and_expansion_provenance",
        "tests/hir_identity_v2.rs::typed_hir_rejects_production_diagnostics_even_with_full_coverage",
        "hir::id::tests::independent_generators_share_one_monotonic_identity_space",
        "tests/hir_identity_v2.rs::dyn_trait_names_reject_recovery_values_case_insensitively",
        "tests/hir_identity_v2.rs::malformed_tensor_argument_lists_are_rejected",
        "tests/hir_identity_v2.rs::nested_generic_call_arguments_are_lowered",
        "tests/hir_identity_v2.rs::nested_generic_header_arguments_preserve_trivia",
        "tests/hir_identity_v2.rs::generic_argument_diagnostic_span_includes_source_trivia",
        "src/lsp/server.rs::tests::hir_diagnostic_uses_source_span_for_lsp_range",
        "tests/hir_identity_v2.rs::as_dyn_coercion_rejects_recovery_trait_names",
        "src/lsp/server.rs::tests::invalid_as_dyn_trait_diagnostic_is_published_with_source_range",
        "src/lsp/server.rs::tests::hir_diagnostic_span_mapping_handles_multiple_unicode_prefixes",
        "tests/cst_v2.rs::empty_match_arm_body_has_contextual_message_and_span",
        "tests/cst_v2.rs::empty_select_arm_body_has_contextual_message_and_span",
        "tests/cst_v2.rs::has_error_node_includes_invalid_tokens",
        "tests/cst_v2.rs::malformed_impl_header_is_visible",
        "tests/cst_v2.rs::for_without_in_is_visible",
        "tests/cst_v2.rs::malformed_struct_field_is_visible",
        "tests/cst_v2.rs::unclosed_generic_parameters_are_visible",
        "tests/cst_v2.rs::invalid_effect_row_token_is_visible",
        "tests/cst_v2.rs::unclosed_field_tag_decorator_is_visible",
        "tests/cst_v2.rs::param_list_no_progress_recovery_is_visible",
        "tests/cst_v2.rs::enum_def_no_progress_recovery_is_visible",
        "tests/pipeline_e2e.rs::pipeline_unexpected_token_messages_have_exactly_one_position",
        "tests/pipeline_e2e.rs::pipeline_empty_match_arm_body_message_is_exact",
        "tests/pipeline_e2e.rs::malformed_recovery_families_are_pipeline_syntax_errors",
        "tests/lsp_syntax_diagnostics.rs::lsp_publishes_structured_cst_diagnostic_for_missing_match_arrow",
        "tests/lsp_syntax_diagnostics.rs::lsp_publishes_structured_cst_diagnostic_for_invalid_token",
        "common::ids::tests::source_id_allocator_exhaustion_is_fail_closed",
        "hir::lower::tests::hir_lowering_reuses_supplied_cst",
        "lsp::document::tests::from_cst_reuses_supplied_tree_identity",
        "pipeline::tests::pipeline_hir_lowering_reuses_supplied_cst",
        "tests/cst_v2.rs::assign_missing_target_has_contextual_message_and_span",
        "tests/cst_v2.rs::assign_missing_equals_has_contextual_message_and_span",
        "tests/cst_v2.rs::field_tag_decorator_requires_parentheses",
        "tests/cst_v2.rs::malformed_impl_where_clause_is_visible",
        "tests/cst_v2.rs::valid_impl_where_clause_is_accepted",
        "tests/cst_v2.rs::effect_row_variable_rejects_trailing_tokens",
        "tests/cst_v2.rs::overclosed_generic_parameters_are_visible",
        "tests/cst_v2.rs::multiline_field_tag_decorator_is_valid",
        "tests/cst_v2.rs::unclosed_multiline_field_tag_decorator_is_visible",
        "tests/lsp_syntax_diagnostics.rs::lsp_keeps_unterminated_string_precheck_diagnostic",
        "tests/lsp_syntax_diagnostics.rs::lsp_keeps_nesting_precheck_diagnostic",
        "tests/lsp_syntax_diagnostics.rs::lsp_precheck_diagnostic_uses_utf16_columns_after_non_bmp",
        "src/lsp/server.rs::tests::hir_style_error_diagnostic_maps_byte_column_to_utf16",
        "tests/lsp_syntax_diagnostics.rs::lsp_hir_diagnostic_range_covers_bmp_duplicate_tag",
        "tests/lsp_syntax_diagnostics.rs::lsp_hir_diagnostic_range_covers_non_bmp_duplicate_tag",
        "tests/plan_task_gate.rs::valid_fixture_passes_validate_only_and_logs_success",
        "tests/plan_task_gate.rs::missing_task_fails_and_logs_failure",
        "tests/plan_task_gate.rs::missing_required_file_fails_and_logs_failure",
        "tests/plan_task_gate.rs::missing_plan_fails_and_logs_failure",
        "tests/plan_task_gate.rs::missing_report_fails_and_logs_failure",
        "tests/plan_task_gate.rs::incomplete_report_fails_and_logs_failure",
        "tests/plan_task_gate.rs::non_clean_review_verdict_fails_and_logs_failure",
        "tests/plan_task_gate.rs::full_mode_runs_required_commands_and_logs_exit_codes",
        "tests/plan_task_gate.rs::full_mode_rejects_dirty_worktree_without_running_cargo",
        "tests/plan_task_gate.rs::failed_cargo_command_fails_and_logs_exit_code",
        "tests/plan_task_gate.rs::incomplete_token_report_fails_and_logs_failure",
        "tests/plan_task_gate.rs::not_complete_report_fails_and_logs_failure",
        "tests/plan_task_gate.rs::supported_complete_report_formats_pass_validate_only",
        "tests/plan_task_gate.rs::implementation_plan_defines_task_61_gate_identity",
        "tests/plan_task_gate.rs::default_log_path_uses_target_directory",
        "tests/plan_task_gate.rs::worktree_controls_command_cwd_and_relative_paths",
        "tests/plan_task_gate.rs::post_r4_4_full_mode_runs_doc_link_hygiene",
        "tests/plan_task_gate.rs::post_r4_4_missing_doc_link_hygiene_fails_before_cargo",
        "tests/plan_task_gate.rs::full_mode_rejects_unignored_log_without_running_cargo",
        "tests/plan_task_gate.rs::full_mode_rechecks_cleanliness_after_pass_log",
        "tests/plan_task_gate.rs::annotated_file_entries_ignore_parenthetical_tokens_and_require_real_paths",
        "tests/plan_task_gate.rs::rooted_plan_path_fails_closed",
        "tests/plan_task_gate.rs::malformed_backtick_path_spec_fails_closed",
        "tests/plan_task_gate.rs::mixed_backticked_and_unbackticked_paths_are_all_required",
        "tests/plan_task_gate.rs::mixed_path_list_rejects_rooted_unbackticked_path",
        "tests/plan_task_gate.rs::mixed_path_list_rejects_empty_top_level_items",
        "tests/plan_task_gate.rs::empty_path_specs_fail_closed",
        "tests/plan_task_gate.rs::unbalanced_parenthetical_annotations_fail_closed",
        "tests/plan_task_gate.rs::annotation_only_payload_fails_structurally",
        "tests/plan_task_gate.rs::unbackticked_path_with_backticked_annotation_is_preserved",
        "tests/plan_task_gate.rs::nested_annotations_ignore_backticks_and_commas",
        "tests/plan_task_gate.rs::commas_inside_backticked_paths_are_not_list_separators",
        "tests/hir_identity_v2.rs::secondary_type_grammar_rejects_recovery_and_missing_operands",
        "tests/hir_identity_v2.rs::numeric_parse_failures_are_e2001_instead_of_zero",
        "tests/hir_identity_v2.rs::generic_call_and_header_lists_reject_empty_comma_items",
        "tests/hir_identity_v2.rs::tag_suffix_is_rejected_outside_field_metadata",
        "tests/hir_identity_v2.rs::field_tag_stripping_uses_decorator_token_offset",
        "tests/hir_identity_v2.rs::required_invalid_types_keep_specific_e2001_through_pipeline",
        "src/lsp/server.rs::tests::type_error_diagnostic_maps_byte_column_to_utf16",
        "src/lsp/server.rs::tests::required_invalid_field_type_keeps_structured_e2001_range",
        "tests/hir_identity_v2.rs::field_metadata_rejects_trailing_non_decorator_tokens",
        "tests/hir_identity_v2.rs::rank_zero_tensor_shape_is_valid",
        "tests/core_architecture_guard.rs::hir_lower_error_public_shape_matches_source_and_contract",
        "tests/hir_identity_v2.rs::cli_invalid_type_annotations_keep_e2001_in_optional_and_required_positions",
        "tests/cst_format_v2.rs::formatter_preserves_double_minus_and_is_idempotent",
        "tests/cst_format_v2.rs::formatter_keeps_v2_comments_and_separates_double_minus",
        "tests/cst_format_v2.rs::formatter_preserves_mutable_borrow_token_boundaries",
        "tests/cst_format_v2.rs::formatter_preserves_separated_punctuation_tokens",
        "tests/cst_format_v2.rs::formatter_preserves_line_and_block_comment_text",
        "tests/cst_format_v2.rs::formatter_preserves_compact_v2_comments",
        "tests/cst_format_v2.rs::formatter_does_not_reinterpret_comment_tokens_from_cst",
        "tests/cst_format_v2.rs::formatter_preserves_exact_token_text_and_boundaries",
        "tests/cst_format_v2.rs::formatter_output_preserves_stdout_and_exit_status",
        "tests/cst_format_v2.rs::formatter_drops_trailing_whitespace_from_line_comments",
        "tests/cst_format_v2.rs::formatter_drops_blank_line_indentation_inside_block_comments",
        "tests/cst_format_token_recording.rs::default_format_path_does_not_build_token_records",
        "tests/defect_probe_gates.rs::format_then_run_parity_rejects_stdout_and_exit_drift",
        "tests/defect_probe_gates.rs::manifest_rejects_unknown_probe_commands",
        "tests/cst_lsp_incremental.rs::full_document_formatting_uses_cached_v2_cst",
        "tests/cst_lsp_incremental.rs::incremental_edit_updates_v2_formatter_cache",
        "src/lsp/document.rs::formatter_cst_reuses_unchanged_subtrees",
        "src/lsp/server.rs::formatting_requests_do_not_rebuild_formatter_cst",
        "tests/bidirectional_typeck.rs::nil_checks_against_optional_int",
        "tests/bidirectional_typeck.rs::identity_inference_yields_forall",
        "tests/bidirectional_typeck.rs::expected_type_flows_into_literals",
        "tests/bidirectional_typeck.rs::expected_type_flows_into_collections",
        "tests/bidirectional_typeck.rs::expected_type_flows_into_branches",
        "tests/bidirectional_typeck.rs::expected_type_flows_into_calls",
        "tests/bidirectional_typeck.rs::let_binding_is_polymorphic",
        "tests/bidirectional_typeck.rs::generalization_quantifies_only_unbound_rigid_variables",
        "tests/bidirectional_typeck.rs::infer_allocates_fresh_metavariables_for_empty_collections",
        "tests/bidirectional_typeck.rs::unsupported_hir_fails_closed",
        "tests/bidirectional_typeck.rs::recovery_types_never_escape_as_successful_conclusions",
        "tests/bidirectional_typeck.rs::any_annotation_is_rejected_instead_of_disabling_checking",
        "tests/bidirectional_typeck.rs::any_from_checker_define_cannot_escape_as_a_conclusion",
        "tests/bidirectional_typeck.rs::numeric_constraint_over_any_operands_fails_closed",
        "tests/bidirectional_typeck.rs::if_then_branch_narrows_nil_from_the_condition",
        "tests/bidirectional_typeck.rs::if_else_branch_narrows_nil_from_the_condition",
        "tests/bidirectional_typeck.rs::if_without_else_uses_the_authoritative_nil_join",
        "tests/bidirectional_typeck.rs::foreign_metavariable_ids_cannot_alias_internal_metas",
        "tests/bidirectional_typeck.rs::recovery_type_error_carries_the_expression_span",
        "tests/bidirectional_typeck.rs::trailing_let_block_value_is_the_initializer_value_type",
        "tests/bidirectional_typeck.rs::trailing_let_without_initializer_yields_nil",
        "tests/bidirectional_typeck.rs::trailing_let_without_initializer_rejects_a_non_nullable_expected_type",
        "src/typeck/core/generalize.rs::tests::environment_free_variables_follow_the_substitution",
        "src/typeck/core/tests.rs::public_check_imports_preinterned_ids_even_after_internal_inference",
        "tests/typeck_results_contract.rs::every_typed_expression_has_a_result_and_missing_conclusions_fail_closed",
        "tests/typeck_results_contract.rs::producer_census_covers_every_table_with_real_callsite_evidence",
        "tests/typeck_results_contract.rs::common_results_are_neutral_and_hir_only_specializes_the_contract",
        "tests/typeck_results_contract.rs::real_producers_populate_every_required_conclusion_table",
        "tests/typeck_results_contract.rs::hir_specialization_refers_to_the_neutral_contract",
        "tests/typeck_results_contract.rs::census_is_derived_from_the_table_declaration_and_cannot_drift",
        "tests/typeck_results_contract.rs::node_id_ref_handle_is_not_forgeable_outside_hir",
        "tests/typeck_results_contract.rs::macro_provenance_carries_source_aware_spans",
        "tests/typeck_results_contract.rs::return_conclusions_apply_the_final_substitution_and_stay_usable",
        "tests/typeck_results_contract.rs::expr_effects_agree_with_function_and_method_effect_rows",
        "tests/typeck_results_contract.rs::cast_conclusions_require_resolution_evidence",
        "tests/typeck_results_contract.rs::lsp_projection_fails_closed_for_recovery_conclusions",
        "hir::typed::tests::lsp_projection_fails_closed_for_recovery_and_open_conclusions",
        "tests/typeck_results_contract.rs::return_contract_filter_rejects_nested_recovery_and_metavariables",
        "tests/typeck_results_contract.rs::effect_rows_resolve_every_receiver_form_and_closure_scope",
        "tests/typeck_results_contract.rs::builtin_free_function_casts_require_builtin_bindings",
        "tests/typeck_results_contract.rs::lsp_completion_filters_unpresentable_binding_types",
        "tests/effect_row_receiver_environments.rs::top_level_bindings_and_exports_feed_expression_effect_rows",
        "tests/effect_row_receiver_environments.rs::non_iife_closure_inside_handle_has_its_own_ambient_set",
        "tests/effect_row_receiver_environments.rs::unannotated_closure_parameter_shadows_outer_receiver",
        "tests/effect_row_receiver_environments.rs::self_shadowing_let_initializer_uses_the_previous_binding",
        "tests/effect_row_receiver_environments.rs::chained_unannotated_returns_and_closure_captures_use_inferred_receivers",
        "tests/effect_row_receiver_environments.rs::builtin_net_and_ext_method_chains_use_dispatch_return_types",
        "tests/effect_row_receiver_environments.rs::trait_object_self_and_unannotated_function_returns_feed_chains",
        "tests/lowering_typed_results.rs::resolved_method_call_uses_resolution_evidence_and_preserves_behavior",
        "tests/lowering_typed_results.rs::clearing_method_resolutions_fails_closed_without_name_fallback",
        "tests/lowering_typed_results.rs::module_method_name_does_not_replace_a_missing_resolution",
        "tests/lowering_typed_results.rs::missing_trait_resolution_fails_closed",
        "tests/lowering_typed_results.rs::missing_dyn_trait_cast_conclusion_fails_closed",
        "tests/lowering_typed_results.rs::missing_tensor_witness_fails_closed",
        "tests/lowering_typed_results.rs::missing_expression_effect_row_fails_closed",
        "tests/lowering_typed_results.rs::missing_constant_conclusion_fails_closed",
        "tests/lowering_typed_results.rs::missing_method_effect_row_reports_the_declaration",
        "tests/lowering_typed_results.rs::valid_specialized_conclusions_lower_and_execute",
        "tests/lowering_typed_results.rs::field_and_method_name_collision_uses_checked_member_resolution",
        "tests/lowering_typed_results.rs::dynamic_any_field_collision_projects_field_without_static_slot",
        "tests/lowering_typed_results.rs::clearing_spawn_expression_effect_row_fails_closed",
        "tests/lowering_typed_results.rs::clearing_spawned_method_effect_row_fails_at_the_spawn_node",
        "tests/lowering_typed_results.rs::clearing_trait_default_method_effect_row_fails_closed",
        "tests/lowering_typed_results.rs::spawn_uses_trait_default_method_effect_row",
        "tests/lowering_typed_results.rs::spawn_uses_supertrait_default_method_effect_row",
        "tests/lowering_typed_results.rs::imported_supertrait_default_method_effect_rows_feed_spawn_lowering",
        "tests/lowering_typed_results.rs::imported_supertrait_default_effect_rows_project_to_local_impls_without_overriding_explicit_methods",
        "tests/lowering_typed_results.rs::imported_method_effect_rows_feed_spawn_lowering",
        "tests/lowering_typed_results.rs::spawn_effect_lookup_requires_the_selected_generic_impl_identity",
        "tests/lowering_typed_results.rs::required_dyn_trait_method_spawn_uses_declaration_effect_row",
        "tests/lowering_typed_results.rs::required_dyn_trait_method_spawn_fails_closed_without_declaration_row",
        "tests/lowering_typed_results.rs::diamond_supertrait_default_spawn_uses_shared_parent_key",
        "tests/lowering_typed_results.rs::pre_change_control_program_golden_matches_current_lowering",
        "tests/numeric_cast_result.rs::checked_cast_has_result_type_and_constants_fail_statically",
        "tests/numeric_cast_result.rs::scalar_matrix_distinguishes_total_and_checked_conversions",
        "tests/numeric_cast_result.rs::float_to_int_truncates_and_reports_all_cast_errors",
        "tests/numeric_cast_result.rs::constant_folding_to_ok_preserves_result_type",
        "tests/numeric_cast_result.rs::to_dtype_and_to_use_round_to_nearest_even",
        "tests/numeric_cast_result.rs::to_int_and_to_float_keep_pure_types_runtime_errors_and_l3001",
        "tests/numeric_cast_result.rs::missing_cast_conclusion_fails_closed_in_lowering",
        "tests/numeric_cast_result.rs::vm_aot_and_optimizer_preserve_cast_parity",
        "tests/numeric_cast_result.rs::u64_constant_folding_preserves_full_payload",
        "tests/numeric_cast_result.rs::user_defined_conversion_methods_keep_authoritative_dispatch",
        "tests/numeric_cast_result.rs::user_defined_conversion_named_arguments_are_validated",
        "tests/numeric_cast_result.rs::total_float_widening_preserves_runtime_non_finite_values",
        "tests/numeric_cast_result.rs::total_float_widening_preserves_constant_non_finite_values",
        "tests/numeric_cast_result.rs::rne_overflow_is_source_independent_at_float_boundaries",
        "tests/numeric_cast_result.rs::l3001_method_results_are_untrusted",
        "tests/numeric_cast_result.rs::l3001_pattern_bindings_shadow_outer_trust",
        "tests/numeric_cast_result.rs::spurious_cast_conclusion_on_user_method_fails_closed",
        "tests/numeric_cast_result.rs::spurious_cast_conclusion_on_non_cast_expression_fails_closed",
        "tests/numeric_cast_result.rs::scalar_trait_default_to_dtype_controls_type_and_runtime",
        "tests/numeric_cast_result.rs::scalar_trait_default_to_int_controls_type_and_runtime",
        "tests/numeric_cast_result.rs::builtin_scalar_conversion_named_arguments_are_validated",
        "tests/numeric_cast_result.rs::spurious_cast_plan_on_scalar_trait_default_fails_closed",
        "tests/numeric_cast_result.rs::builtin_scalar_conversions_remain_available_without_user_traits",
        "tests/numeric_cast_result.rs::supertrait_dispatch_prefers_the_most_derived_default",
        "tests/numeric_cast_result.rs::independent_trait_dispatch_is_an_explicit_ambiguity",
        "tests/numeric_cast_result.rs::number_builtin_conversion_keywords_are_validated",
        "tests/numeric_cast_result.rs::number_builtin_target_keyword_flattens_to_the_runtime_slot",
        "tests/numeric_cast_result.rs::number_user_trait_dispatch_precedes_builtin_fallback",
        "tests/numeric_cast_result.rs::dyn_child_dispatch_uses_static_child_contract",
        "tests/labeled_loops.rs::labeled_break_targets_nearest_visible_loop_and_cannot_cross_function",
        "tests/labeled_loops.rs::labeled_continue_targets_the_correct_loop",
        "tests/labeled_loops.rs::nested_labels_resolve_to_the_nearest_visible_loop",
        "tests/labeled_loops.rs::label_and_variable_namespaces_do_not_collide",
        "tests/labeled_loops.rs::cross_function_label_jumps_are_rejected",
        "tests/labeled_loops.rs::non_label_jump_suffixes_are_syntax_errors",
        "tests/labeled_loops.rs::unlabeled_break_and_continue_behavior_is_unchanged",
        "tests/labeled_loops.rs::labeled_infinite_loop_break_runs_following_statement",
        "tests/labeled_loops.rs::hir_accepts_labeled_loops_and_jumps",
        "tests/labeled_loops.rs::unresolved_labels_fail_during_hir_lowering",
        "tests/labeled_loops.rs::unsupported_kernel_labels_fail_visibly",
        "tests/labeled_loops.rs::parser_accepts_labels_only_on_loops",
        "tests/labeled_loops.rs::no_grad_label_jumps_are_rejected_at_hir_and_mir",
        "tests/labeled_loops.rs::defer_label_jumps_are_rejected_at_hir_and_mir",
        "tests/labeled_loops.rs::handle_label_jumps_are_rejected_at_hir_and_mir",
        "tests/labeled_loops.rs::select_label_jumps_are_rejected_at_hir_and_mir",
        "tests/labeled_loops.rs::worker_label_jumps_are_rejected_at_hir_and_mir",
        "tests/labeled_loops.rs::parallel_sequence_label_jumps_are_rejected_when_workers_are_present",
        "tests/labeled_loops.rs::transaction_label_jumps_are_rejected_at_hir_and_mir",
        "tests/labeled_loops.rs::pure_parallel_label_jumps_remain_inline",
        "tests/labeled_loops.rs::labels_inside_control_function_boundaries_resolve_locally",
        "tests/labeled_loops.rs::direct_hir_lowering_rejects_malformed_jump_suffixes",
        "src/lsp/document.rs::malformed_jump_suffix_clears_hir_and_snapshot",
        "tests/dict_index_nullable.rs::dict_index_is_nullable_and_invalid_dimensions_are_static_errors",
        "tests/dict_index_nullable.rs::dict_index_is_optional_for_representative_key_and_value_types",
        "tests/dict_index_nullable.rs::dict_index_annotation_requires_optional_value",
        "tests/dict_index_nullable.rs::unknown_dict_method_is_rejected_with_available_method_guidance",
        "tests/dict_index_nullable.rs::explicitly_dynamic_dict_key_dispatch_still_runs",
        "tests/dict_index_nullable.rs::static_dict_value_any_does_not_enable_key_dispatch",
        "tests/negative_dim.rs::negative_and_zero_constructor_dimensions_are_static_errors",
        "tests/negative_dim.rs::positive_constructor_dimensions_remain_accepted",
        "tests/negative_dim.rs::zero_dimension_annotations_are_static_errors",
        "tests/negative_dim.rs::negative_dimension_annotations_fail_at_hir_boundary",
        "tests/negative_dim.rs::reshape_rejects_non_positive_target_dimensions",
        "tests/negative_dim.rs::dynamic_dimensions_are_not_rejected_statically",
        "tests/negative_dim.rs::tensor_rule_never_synthesizes_a_zero_dimension_shape",
        "tests/dict_index_nullable.rs::nullable_dict_receiver_requires_explicit_narrowing",
        "tests/dict_index_nullable.rs::unknown_methods_on_optional_concrete_members_fail_statically",
        "tests/dict_index_nullable.rs::dict_index_and_get_share_the_nullable_read_rule",
        "tests/negative_dim.rs::constant_dimension_expressions_are_evaluated_across_boundaries",
        "tests/negative_dim.rs::float_dimensions_are_rejected_when_non_positive",
        "tests/negative_dim.rs::statically_empty_arange_forms_are_rejected",
        "tests/negative_dim.rs::non_empty_arange_forms_remain_accepted",
        "src/typeck/tensor_rules/tests.rs::assoc_arange_named_stop_uses_single_bound_layout",
        "tests/any_policy.rs::any_census_is_complete_and_density_lint_is_configurable",
        "tests/any_policy.rs::baseline_count_and_file_count_are_recorded_correctly",
        "tests/any_policy.rs::every_occurrence_is_classified_and_unclassified_drift_fails",
        "tests/any_policy.rs::new_implicit_any_insertion_fails_the_audit",
        "tests/any_policy.rs::explicit_contract_entries_remain_allowed",
        "tests/any_policy.rs::stale_reviewed_ledger_group_fails_the_audit",
        "tests/any_policy.rs::ledger_and_density_configuration_reject_invalid_baselines_and_paths",
        "tests/any_policy.rs::unknown_error_public_signatures_are_rejected",
        "tests/any_policy.rs::explicit_any_public_signatures_remain_allowed",
        "tests/any_policy.rs::lsp_snapshots_do_not_expose_unknown_error",
        "tests/any_policy.rs::default_and_custom_density_limits_emit_l3002_deterministically",
        "tests/any_policy.rs::any_tensor_insertion_fails_closed_with_empty_ledger",
        "tests/any_policy.rs::device_any_cannot_borrow_a_type_any_ledger_entry",
        "tests/any_policy.rs::reviewed_constructor_families_are_counted_independently",
        "tests/any_policy.rs::builtin_dynamic_contracts_and_analogous_guards_are_explicit",
        "hir::typed::tests::lsp_projection_filters_recovery_from_entries_and_bindings",
        "tests/r2_vertical_slice.rs::r2_slice_passes_static_numeric_label_dict_and_format_gates",
        "tests/module_graph.rs::module_graph_rejects_cycles_and_resolves_transitive_exports",
        "tests/module_graph.rs::file_embedded_std_virtual_and_test_sources_resolve_through_provider",
        "tests/module_graph.rs::module_ids_and_topological_order_are_stable_across_runs",
        "tests/module_graph.rs::duplicate_module_path_aliases_are_rejected",
        "tests/module_graph.rs::graph_rejects_conflicting_duplicate_module_path",
        "tests/module_graph.rs::graph_enforces_visibility_and_deterministic_import_shadowing",
        "tests/module_graph.rs::graph_rejects_export_signature_mismatches",
        "tests/module_graph.rs::transitive_exports_are_complete_and_deterministic",
        "tests/module_graph.rs::pipeline_rejects_invalid_imports_before_typechecking_or_lowering",
        "tests/module_graph.rs::pipeline_compiles_modules_in_deterministic_dependency_order",
        "tests/module_graph.rs::pipeline_check_rejects_cycles_before_typechecking",
        "tests/module_graph.rs::graph_exports_direct_and_transitive_impl_methods",
        "tests/module_graph.rs::pipeline_typechecks_transitive_graph_impl_exports",
        "tests/module_graph.rs::graph_rejects_conflicting_impl_signatures",
        "tests/module_graph.rs::source_provider_resolve_is_collision_safe",
        "tests/module_graph.rs::pipeline_preserves_imported_syntax_diagnostics",
        "tests/module_graph.rs::graph_detects_root_identity_and_path_collisions",
        "tests/module_graph.rs::pipeline_check_rejects_imported_module_body_type_errors",
        "tests/module_graph.rs::graph_projects_computed_imported_trait_default_effect_rows",
        "tests/module_graph.rs::pipeline_check_rejects_unhandled_imported_trait_default_effects",
        "tests/library_module_rules.rs::library_modules_allow_private_declarations_but_not_top_level_bindings",
        "tests/library_module_rules.rs::library_modules_allow_public_and_private_declaration_forms",
        "tests/library_module_rules.rs::library_modules_allow_public_compile_time_constants",
        "tests/library_module_rules.rs::library_modules_reject_private_bindings_with_spans_and_rule_ids",
        "tests/library_module_rules.rs::library_modules_reject_public_non_constants_with_clause_diagnostics",
        "tests/library_module_rules.rs::library_modules_reject_main_with_clause_diagnostics",
        "tests/library_module_rules.rs::library_modules_reject_other_top_level_executable_statements",
        "tests/library_module_rules.rs::root_executable_main_and_top_level_bindings_remain_valid",
        "tests/library_module_rules.rs::module_graph_enforces_library_rules_before_export_projection",
        "tests/library_module_rules.rs::imported_library_modules_are_validated_before_typechecking_or_lowering",
        "tests/library_module_rules.rs::standard_library_modules_pass_production_hir_rules",
        "tests/macro_hygiene.rs::macro_expansion_is_hygienic_and_preserves_call_site_backtrace",
        "tests/macro_hygiene.rs::parameter_substitution_and_fresh_node_id_allocation_are_deterministic",
        "tests/macro_hygiene.rs::caller_and_macro_binders_are_hygienic_in_both_directions",
        "tests/macro_hygiene.rs::nested_macro_expansion_propagates_scope_and_parent_frames",
        "tests/macro_hygiene.rs::definition_site_and_call_site_spans_form_a_nested_backtrace",
        "tests/macro_hygiene.rs::recursion_limit_failure_has_structured_diagnostics",
        "tests/macro_hygiene.rs::unknown_macro_arity_and_type_errors_fail_at_compile_time",
        "tests/macro_hygiene.rs::runtime_macro_symbols_remain_absent_from_compiled_programs",
        "tests/macro_hygiene.rs::non_macro_program_identity_and_diagnostics_are_preserved",
        "tests/macro_hygiene.rs::imported_macros_expand_across_transitive_module_graph",
        "tests/macro_hygiene.rs::macro_free_identifiers_use_the_definition_site_top_level_closure",
        "tests/macro_hygiene.rs::macro_builtin_callees_do_not_capture_caller_local_bindings",
        "tests/macro_hygiene.rs::imported_macro_free_identifiers_keep_their_definition_module_binding",
        "tests/macro_hygiene.rs::macro_diagnostics_keep_structure_and_traceability_in_production_boundaries",
        "tests/macro_hygiene.rs::spawn_target_macro_calls_expand_before_typechecking_and_lowering",
        "tests/macro_hygiene.rs::total_expansion_budget_fails_closed_with_structured_diagnostics",
        "tests/macro_hygiene.rs::exported_offset_name_survives_caller_deconfliction",
        "tests/macro_hygiene.rs::imported_macro_private_task_helper_remains_in_definition_closure",
        "tests/macro_hygiene.rs::imported_macro_private_value_producer_remains_in_definition_closure",
        "tests/macro_hygiene.rs::imported_macro_private_macro_helper_remains_in_definition_closure",
        "tests/macro_hygiene.rs::top_level_builtin_shadowing_does_not_capture_macro_callees",
        "tests/macro_hygiene.rs::caller_bindings_shadow_macro_names_without_expansion",
        "tests/macro_hygiene.rs::diamond_reexport_macro_shadowing_follows_import_order",
        "tests/macro_hygiene.rs::lsp_imported_macro_diagnostics_match_cli_structure",
        "tests/module_graph.rs::graph_expands_macros_before_export_symbol_inference",
        "tests/macro_hygiene.rs::nested_macro_environment_uses_later_import_wins",
        "tests/macro_hygiene.rs::top_level_len_shadowing_keeps_the_definition_binding",
        "tests/macro_hygiene.rs::macro_name_answer_shadowing_keeps_the_definition_value",
        "tests/macro_hygiene.rs::imported_macro_private_helpers_are_module_scoped",
        "tests/macro_hygiene.rs::imported_macro_private_len_closure_tracks_the_renamed_binding",
        "tests/macro_hygiene.rs::imported_macro_exported_binding_stays_in_its_definition_module",
        "tests/module_graph.rs::graph_projection_reverses_export_aliases_for_bindings_and_callables",
        "tests/module_graph.rs::diamond_macro_visibility_traversal_is_bounded",
        "tests/macro_hygiene.rs::exported_captured_callable_keeps_its_public_contract",
        "tests/macro_hygiene.rs::sequential_same_name_bindings_keep_definition_identity",
        "tests/macro_hygiene.rs::imported_definition_site_binding_gets_module_local_closure",
        "tests/macro_hygiene.rs::imported_definition_site_binding_is_captured_through_private_macro_helper",
        "tests/runtime_precompiled_only.rs::runtime_has_no_source_compiler_or_dynamic_code_entry",
        "tests/runtime_precompiled_only.rs::cli_has_no_repl_entrypoint",
        "tests/runtime_precompiled_only.rs::pipeline_and_lowering_have_no_dynamic_source_entrypoints",
        "tests/runtime_precompiled_only.rs::value_and_builtin_registries_have_no_runtime_code_values",
        "tests/runtime_precompiled_only.rs::control_program_and_codec_have_no_preserve_globals_switch",
        "tests/runtime_precompiled_only.rs::dynamic_code_builtins_are_not_resolvable",
        "tests/runtime_precompiled_only.rs::runtime_import_requires_a_precompiled_module",
        "tests/runtime_precompiled_only.rs::precompiled_module_execution_remains_the_single_runtime_path",
        "tests/control_quasiquote_and_match.rs::d366_runtime_quasiquote_is_rejected",
        "tests/hir_lowering_regression.rs::runtime_quote_is_rejected_during_hir_lowering",
        "tests/spec_ebnf_surface.rs::removed_runtime_homoiconicity_forms_are_rejected",
        "tests/trait_effect_v2.rs::duplicate_impl_coherence_is_rejected_locally_and_across_modules",
        "tests/trait_effect_v2.rs::function_effect_rows_infer_annotations_and_reject_pure_perform",
        "tests/trait_effect_v2.rs::effect_label_unification_is_unordered_deduplicated_and_residual",
        "tests/trait_effect_v2.rs::open_effect_row_tail_survives_inference_and_import",
        "tests/trait_effect_v2.rs::handlers_compute_the_unordered_residual_effect_row",
        "tests/trait_effect_v2.rs::effect_and_type_names_cannot_collide_locally_or_across_modules",
        "tests/trait_effect_v2.rs::concrete_method_effects_do_not_inherit_generic_number_effects",
        "tests/trait_effect_v2.rs::cross_module_signatures_and_dispatch_keep_their_effect_rows",
        "tests/trait_effect_v2.rs::effect_dispatch_uses_the_resolved_explicit_method_over_an_unrelated_default",
        "tests/trait_effect_v2.rs::local_supertrait_defaults_project_effects_before_caller_and_boundary_checks",
        "tests/trait_effect_v2.rs::effect_dispatch_does_not_merge_an_overridden_parent_impl",
        "tests/trait_effect_v2.rs::alpha_equivalent_blanket_impls_are_rejected_locally",
        "tests/trait_effect_v2.rs::alpha_equivalent_blanket_impls_are_rejected_across_modules",
        "tests/trait_effect_v2.rs::distinct_generic_impl_identities_survive_local_dispatch",
        "tests/trait_effect_v2.rs::distinct_generic_impl_identities_survive_imported_dispatch",
        "tests/trait_effect_v2.rs::local_impls_are_checked_against_visible_imports",
        "tests/trait_effect_v2.rs::duplicate_impls_inside_one_imported_module_remain_distinct",
        "tests/trait_effect_v2.rs::unrelated_open_effect_tails_get_a_fresh_non_user_identifier",
        "tests/trait_effect_v2.rs::alpha_equivalent_two_binder_impls_are_rejected_locally",
        "tests/trait_effect_v2.rs::alpha_equivalent_two_binder_default_only_impls_are_rejected_across_modules",
        "tests/trait_effect_v2.rs::generic_impl_effect_rows_follow_the_receiver_instantiation",
        "tests/trait_effect_v2.rs::generic_child_override_does_not_suppress_another_instantiations_default",
        "tests/trait_effect_v2.rs::imported_inherent_generic_impls_keep_distinct_signatures_and_effects",
        "tests/trait_effect_v2.rs::generic_trait_arguments_with_one_receiver_shape_are_ambiguous",
        "tests/trait_effect_v2.rs::dyn_trait_effects_combine_default_and_explicit_override_rows",
        "tests/trait_effect_v2.rs::overlapping_impl_binder_arities_are_rejected_locally",
        "tests/trait_effect_v2.rs::overlapping_impl_binder_arities_are_rejected_across_modules",
        "tests/trait_effect_v2.rs::explicit_impl_does_not_suppress_another_identitys_inherited_default",
        "tests/trait_effect_v2.rs::structurally_overlapping_generic_impls_are_rejected_locally",
        "tests/trait_effect_v2.rs::structurally_overlapping_generic_impls_are_rejected_across_modules",
        "tests/tensor_rules_v2.rs::tensor_rule_owner_is_the_only_public_domain_entrypoint",
        "tests/tensor_rules_v2.rs::tensor_rules_reject_non_positive_static_dimensions",
        "tests/tensor_rules_v2.rs::tensor_rules_reject_cross_device_arithmetic_and_matmul",
        "tests/tensor_rules_v2.rs::tensor_matmul_infers_static_shape_dtype_device_and_plan",
        "tests/tensor_rules_v2.rs::tensor_method_dispatch_is_dtype_and_device_sensitive",
        "tests/tensor_rules_v2.rs::tensor_witness_and_lowering_plan_are_produced_and_consumed",
        "tests/tensor_rules_v2.rs::missing_tensor_witness_fails_closed_in_lowering",
        "tests/tensor_rules_v2.rs::missing_tensor_lowering_plan_fails_closed_in_lowering",
        "tests/tensor_rules_v2.rs::tampered_tensor_witness_fails_closed_in_lowering",
        "tests/tensor_rules_v2.rs::tampered_tensor_lowering_plan_fails_closed_in_lowering",
        "tests/lsp_incremental.rs::did_change_reparses_only_changed_module_and_requests_do_not_retypecheck",
        "tests/lsp_incremental.rs::deterministic_snapshot_rebuild_matches_fresh_open",
        "tests/lsp_incremental.rs::did_change_reuses_unchanged_cst_subtrees_and_formatter_cache",
        "tests/lsp_incremental.rs::analysis_snapshot_exposes_all_provider_channels",
        "tests/lsp_incremental.rs::multiline_parameter_symbols_are_exact_and_deterministic_across_rebuild",
        "tests/lsp_no_reparse.rs::all_request_handlers_leave_parse_hirelaborate_and_formatter_counters_unchanged",
        "tests/lsp_no_reparse.rs::rename_and_references_are_scope_aware_for_shadowed_parameters",
        "tests/lsp_no_reparse.rs::hover_uses_the_binding_in_the_cursor_scope",
        "tests/lsp_no_reparse.rs::position_conversion_has_one_implementation_path",
        "tests/lsp_no_reparse.rs::snapshot_diagnostics_keep_structured_macro_provenance",
        "tests/lsp_no_reparse.rs::multiline_fn_parameters_support_rename_references_definition_and_hover",
        "tests/lsp_no_reparse.rs::multiline_method_parameters_support_rename_references_definition_and_hover",
        "tests/lsp_no_reparse.rs::multiline_closure_parameters_support_rename_references_definition_and_hover",
        "tests/lsp_no_reparse.rs::single_line_fn_parameter_navigation_is_unchanged",
        "tests/corpus_migration.rs::all_versioned_mora_files_parse_and_format_idempotently",
        "tests/corpus_migration.rs::migration_diagnostics_retain_old_and_new_spans",
        "tests/corpus_migration.rs::migration_never_silently_drops_unsupported_significant_tokens",
        "tests/corpus_migration.rs::mechanical_migration_covers_every_exported_declaration_kind",
        "tests/corpus_migration.rs::cli_migrate_check_and_apply_are_deterministic",
        "tests/corpus_migration.rs::v2_module_visibility_and_attribute_syntax_parses",
        "tests/corpus_migration.rs::v2_module_and_use_dependencies_close_in_module_graph",
        "tests/corpus_migration.rs::unpack_brace_block_is_followed_by_statements",
        "tests/let_mut_semantics.rs::immutable_local_assignment_is_a_structured_compile_error",
        "tests/let_mut_semantics.rs::mutable_local_field_and_index_assignment_execute",
        "tests/let_mut_semantics.rs::immutable_field_and_index_roots_are_rejected",
        "tests/let_mut_semantics.rs::index_and_field_assignment_enforce_projected_types",
        "tests/corpus_migration.rs::canonical_function_effect_forms_parse_and_lower",
        "tests/corpus_migration.rs::legacy_surface_is_rejected_by_the_v2_frontend",
        "tests/corpus_migration.rs::double_minus_is_two_unary_tokens_in_the_v2_frontend",
        "tests/corpus_migration.rs::migration_marks_reassigned_bindings_mutable",
        "tests/corpus_migration.rs::migration_emits_canonical_function_signatures",
        "tests/lexer_char_comment_blocks.rs::removed_double_minus_comment_is_two_unary_minuses",
        "tests/effect_row_spec.rs::omitted_effect_row_accepts_pure_body",
        "tests/effect_row_spec.rs::omitted_effect_row_rejects_effectful_body",
        "tests/lsp_no_reparse.rs::assignment_index_expression_supports_references_hover_and_rename",
        "tests/cutover_v2.rs::only_v2_pipeline_entrypoints_remain",
        "tests/cutover_v2.rs::removed_legacy_files_and_symbols_are_absent",
        "tests/cutover_v2.rs::production_lexer_treats_removed_keywords_as_identifiers",
        "tests/cutover_v2.rs::production_pipeline_rejects_legacy_block_forms",
        "tests/cutover_v2.rs::v2_block_syntax_compiles_and_runs",
        "tests/cutover_v2.rs::runtime_and_typed_results_remain_precompiled_and_fail_closed",
        "tests/core_architecture_guard.rs::production_module_graph_precedes_root_cst_hir",
        "tests/module_graph.rs::graph_discovery_uses_only_top_level_mod_and_use",
        "tests/module_graph.rs::graph_root_binding_accepts_bare_use_paths",
        "tests/w4_mora_build_single_binary.rs::w4_mora_build_resolves_import_cycles_before_invalid_root_syntax",
    ];
    expected.sort();
    assert_eq!(actual, expected);

    let mut removed: Vec<&str> = ledger
        .entries
        .iter()
        .filter(|entry| matches!(entry.category.as_str(), "eval_removed" | "repl_removed"))
        .map(|entry| entry.test_name.as_str())
        .collect();
    removed.sort();
    let mut expected_removed = [
        "tests/diag_eval.rs::diag_eval_simple_fn",
        "tests/diag_eval.rs::diag_eval_fn_and_call",
        "tests/diag_eval.rs::diag_eval_fn_inner_call",
        "tests/repl_eof_exit.rs::d190_repl_exits_on_eof",
        "tests/repl_eof_exit.rs::d190_repl_exits_on_eof_with_no_input_at_all",
        "tests/repl_eof_exit.rs::d190_repl_exits_on_eof_after_many_lines",
        "tests/repl_eof_exit.rs::d190_repl_still_honours_the_exit_word",
        "tests/repl_multiline.rs::repl_accepts_multiline_for_loop",
        "tests/repl_multiline.rs::repl_accepts_multiline_task_definition",
        "tests/repl_multiline.rs::repl_accepts_multiline_if_block",
        "tests/repl_multiline.rs::repl_single_line_and_state_carryover_still_work",
        "tests/repl_multiline.rs::repl_handle_index_works",
        "tests/repl_multiline.rs::repl_recovers_after_a_type_error",
        "tests/repl_multiline.rs::repl_blank_line_abandons_pending_input",
        "tests/repl_multiline.rs::repl_continuation_is_not_fooled_by_keywords_in_strings",
        "tests/repl_multiline.rs::repl_handle_brace_form_is_understood",
        "tests/bom_tolerance.rs::d191_bom_prefixed_repl_input_keeps_the_first_line",
        "tests/control_quasiquote_and_match.rs::d366_quote_captures_source_text_and_roundtrips",
        "tests/control_quasiquote_and_match.rs::d366_quasiquote_unquote_at_top_level",
        "tests/control_quasiquote_and_match.rs::d366_quasiquote_unquote_splice_with_double_comma",
        "tests/control_quasiquote_and_match.rs::d366_comma_inside_brackets_is_static",
        "tests/control_quasiquote_and_match.rs::d366_splice_on_non_list_errors_with_type_name",
        "tests/e2e.rs::e2e_eval_runs",
        "tests/e2e.rs::e2e_quasiquote_runs",
        "tests/e2e_builtins_v087.rs::v087_read_returns_code",
        "tests/e2e_builtins_v087.rs::v087_read_empty_string",
        "tests/e2e_builtins_v087.rs::v087_read_preserves_multiline",
        "tests/e2e_builtins_v087.rs::v087_read_rejects_non_string",
        "tests/e2e_builtins_v087.rs::v087_eval_read_roundtrip_arithmetic",
        "tests/e2e_builtins_v087.rs::v087_eval_read_conditional",
        "tests/e2e_builtins_v087.rs::v087_eval_read_task_definition",
        "tests/e2e_builtins_v087.rs::v087_eval_read_roundtrip_list",
        "tests/hir_lowering_regression.rs::quote_captures_source_text_as_a_quote_call",
        "tests/hir_lowering_regression.rs::legacy_homoiconicity_fixtures_still_translate",
    ];
    expected_removed.sort();
    assert_eq!(removed, expected_removed);

    let mut replacements: Vec<&str> = ledger
        .entries
        .iter()
        .filter(|entry| entry.category == "semantic_change_replacement")
        .map(|entry| entry.test_name.as_str())
        .collect();
    replacements.sort();
    let mut expected_replacements = [
        "tests/core_architecture_guard.rs::frontend_v2_structural_invariants_hold_without_phase_state",
        "tests/bom_tolerance.rs::d191_bomless_input_is_unaffected",
        "tests/p6_perceus_fbip_reuse.rs::p6_1_repl_chunk_keeps_main_globals_in_their_slots",
        "tests/p6_perceus_fbip_reuse.rs::p6_1_borrowed_param_survives_first_class_eval_snapshot",
        "tests/w2_5_closure_and_safety.rs::typeck_and_vm_import_both_reject_type_errors_in_imported_module",
    ];
    expected_replacements.sort();
    assert_eq!(replacements, expected_replacements);
}

#[test]
fn ledger_validation_rejects_missing_reasons_and_duplicate_names() {
    let ledger = TestMigrationLedger::load(LEDGER_PATH).expect("load migration ledger");

    let mut invalid = ledger.clone();
    invalid.entries[0].reason = " \t\n".to_string();
    let error = invalid
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect_err("blank reason must fail");
    assert!(error.contains("reason"), "{error}");

    let mut invalid = ledger.clone();
    let duplicate = invalid.entries[0].clone();
    invalid.entries.push(duplicate);
    let error = invalid
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect_err("duplicate test name must fail");
    assert!(error.contains("duplicate"), "{error}");
}

#[test]
fn ledger_validation_enforces_categories_and_added_kinds() {
    let ledger = TestMigrationLedger::load(LEDGER_PATH).expect("load migration ledger");

    let mut invalid = ledger.clone();
    invalid.entries[0].added_kind = None;
    let error = invalid
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect_err("added entry without added_kind must fail");
    assert!(error.contains("added_kind"), "{error}");

    let mut invalid = ledger.clone();
    invalid.entries[0].added_kind = Some("unknown".to_string());
    let error = invalid
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect_err("unknown added_kind must fail");
    assert!(error.contains("added_kind"), "{error}");

    let mut invalid = ledger.clone();
    invalid.entries[0].category = "unknown".to_string();
    let error = invalid
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect_err("unknown category must fail");
    assert!(error.contains("category"), "{error}");

    let mut non_added = entry("non-added");
    non_added.category = "migrated_to_new_frontend".to_string();
    non_added.added_kind = Some("migration_test".to_string());
    let mut invalid = ledger.clone();
    invalid.entries.push(non_added);
    let error = invalid
        .validate(BASELINE_PASSED, EXPECTED_NEW_PASSED)
        .expect_err("non-added entry must not declare added_kind");
    assert!(error.contains("added_kind"), "{error}");
}

#[test]
fn ledger_validation_accounts_for_removals_additions_and_replacements() {
    let mut eval = entry("eval-removed");
    eval.category = "eval_removed".to_string();
    eval.added_kind = None;
    let mut repl = entry("repl-removed");
    repl.category = "repl_removed".to_string();
    repl.added_kind = None;
    let mut migrated = entry("migrated");
    migrated.category = "migrated_to_new_frontend".to_string();
    migrated.added_kind = None;
    let mut replacement = entry("replacement");
    replacement.category = "semantic_change_replacement".to_string();
    replacement.added_kind = None;
    let added = entry("added");
    let ledger = TestMigrationLedger {
        entries: vec![eval, repl, migrated, replacement, added],
    };

    assert!(ledger.validate(BASELINE_PASSED, 2_172).is_ok());
    let error = ledger
        .validate(BASELINE_PASSED, BASELINE_PASSED)
        .expect_err("wrong new passed count must fail");
    assert!(error.contains("expected 2172"), "{error}");
}

#[test]
fn ledger_validation_requires_the_fixed_baseline() {
    let ledger = TestMigrationLedger::load(LEDGER_PATH).expect("load migration ledger");
    let error = ledger
        .validate(2_172, EXPECTED_NEW_PASSED)
        .expect_err("baseline must remain 2173 before R5");
    assert!(error.contains("baseline"), "{error}");
}

#[test]
fn ledger_loader_rejects_invalid_schema_and_entries() {
    for source in [
        r#"{}"#,
        r#"{"schema_version":1.5,"entries":[]}"#,
        r#"{"schema_version":1,"entries":{}}"#,
        r#"{"schema_version":1,"entries":[{}]}"#,
        r#"{"schema_version":1,"entries":[{"test_name":"added","category":"added","reason":"reason","related_item":"Task R0-4"}]}"#,
    ] {
        let directory = TempDir::new("frontend_migration_ledger_");
        let path = directory.path().join("ledger.json");
        std::fs::write(&path, source).expect("write invalid ledger");
        TestMigrationLedger::load(path.to_str().expect("ledger path"))
            .expect_err("invalid ledger must be rejected");
    }
}

fn entry(test_name: &str) -> TestMigrationEntry {
    TestMigrationEntry {
        test_name: test_name.to_string(),
        category: "added".to_string(),
        reason: "test migration reason".to_string(),
        related_item: "Task R0-4".to_string(),
        added_kind: Some("new_coverage".to_string()),
    }
}
