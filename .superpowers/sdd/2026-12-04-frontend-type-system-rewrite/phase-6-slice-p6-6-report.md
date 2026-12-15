# Phase 6 — Slice P6-6 Report

## Scope

Finished `core` bidirectional expression rules and closed the remaining gaps of the slice.

## What changed per file

- `src/typeck/core/infer.rs`: `infer_index` now checks the subscript operand against the container's
  index type (`list`/`string`/`bytes`/`tuple` → `int`; `dict<K, V>` → `K` unless the key is the
  explicit dynamic boundary) instead of discarding the subscript type; keeps `list<T>[int] -> T`,
  `dict<K, V>[K] -> V | nil`, `string[int] -> char`, `bytes[int] -> int`, `tuple[const_i] -> Ti`.
- `src/typeck/core/mod.rs`: `record_field_resolution` records `MethodOwner::Inherent` when the
  receiver is a declared struct (field evidence comes from the same layout table as the field type),
  `MethodOwner::External` for builtin/module/dynamic receivers.
- `src/typeck/core/tests.rs`: new unit test `field_access_records_inherent_member_evidence`.
- `tests/bidirectional_typeck.rs`: new tests
  `core_checks_numeric_cast_dict_index_struct_field_and_pipe` and
  `core_rejects_non_int_list_subscript_and_mismatched_dict_key`.
- `tests/frontend_rewrite_test_migration.{json,rs}`: three `added` entries; `EXPECTED_NEW_PASSED`
  2801 → 2804.
- `tests/test_classification.json`: `src/typeck/core/tests.rs` note updated.

## Red/Green

- Red: the index rule did not exist (subscript types were inferred and dropped) and field evidence
  was always `External`.
- Green: bidirectional_typeck 27 passed at commit time; lib 561; any_policy 16;
  core_architecture_guard 44; frontend_rewrite_test_migration 8.

## Notes

- The plan's P6-6 test source uses `Boxed(value = 41)` (named struct construction), which is P6-7
  scope. Ruling: the P6-6 test covers the same rules through a function parameter (`fn read(b: Boxed)
  → `b.value`), a dict literal/index, a numeric cast and a pipe; named construction is covered by
  P6-7's test.
- `cargo clippy --all-targets --all-features -- -D warnings` still fails on the pre-existing
  planned dead-code set (fields reserved for P6-7..P6-11); no other lint fires.

