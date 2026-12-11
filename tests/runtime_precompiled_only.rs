//! Contract: runtime execution consumes only precompiled ControlProgram values.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mora::mir::control::OptLevel;
use mora::pipeline::compile_source_with_diagnostics;
use mora::runtime::vm::execute_program;
use mora::typeck::modules::VirtualModules;

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).expect("read source directory");
    for entry in entries {
        let entry = entry.expect("source directory entry");
        let path = entry.path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn source_contains_any(needles: &[&str]) -> Vec<(String, Vec<String>)> {
    let mut files = Vec::new();
    rust_sources(Path::new("src"), &mut files);
    let mut found = Vec::new();
    for path in files {
        let source = std::fs::read_to_string(&path).expect("read Rust source");
        let matches: Vec<String> = needles
            .iter()
            .filter(|needle| source.contains(**needle))
            .map(|needle| (*needle).to_string())
            .collect();
        if !matches.is_empty() {
            found.push((path.display().to_string(), matches));
        }
    }
    found
}

fn virtual_modules(entries: &[(&str, &str)]) -> VirtualModules {
    entries
        .iter()
        .map(|(path, source)| ((*path).to_string(), (*source).to_string()))
        .collect()
}

#[test]
fn runtime_has_no_source_compiler_or_dynamic_code_entry() {
    let found = source_contains_any(&[
        "SourceCompiler",
        "SourceCompileMode",
        "with_source_compiler",
        "execute_program_with_compiler",
        "run_main_task_with_compiler",
        "compile_eval_source",
        "compile_repl_chunk",
        "Value::Code",
        "preserve_globals_at_exit",
        "EvalSource",
        "eval_quasiquote",
    ]);
    assert!(
        found.is_empty(),
        "removed runtime symbols remain: {found:#?}"
    );
}

#[test]
fn cli_has_no_repl_entrypoint() {
    assert!(!Path::new("src/cli/repl.rs").exists());
    let found = source_contains_any(&["pub mod repl", "run_repl", "--repl"]);
    assert!(found.is_empty(), "REPL entry points remain: {found:#?}");
}

#[test]
fn pipeline_and_lowering_have_no_dynamic_source_entrypoints() {
    let found = source_contains_any(&[
        "compile_eval_source",
        "compile_repl_chunk",
        "lower_typed_with_dyn_globals",
        "new_with_dyn_globals",
    ]);
    assert!(
        found.is_empty(),
        "dynamic compilation APIs remain: {found:#?}"
    );
}

#[test]
fn value_and_builtin_registries_have_no_runtime_code_values() {
    let found = source_contains_any(&[
        "Value::Code",
        "BuiltinKind::Eval",
        "BuiltinFnId::Eval",
        "BuiltinFnId::Quote",
        "BuiltinFnId::Read",
        "ControlInst::Quasiquote",
        "ControlQqSegment",
    ]);
    assert!(
        found.is_empty(),
        "runtime code-value machinery remains: {found:#?}"
    );
}

#[test]
fn control_program_and_codec_have_no_preserve_globals_switch() {
    let found = source_contains_any(&["preserve_globals_at_exit", "PreserveGlobals"]);
    assert!(
        found.is_empty(),
        "global-preservation switch remains: {found:#?}"
    );
}

#[test]
fn dynamic_code_builtins_are_not_resolvable() {
    // Statement-position `eval(expr)` is the static eval-assertion primitive;
    // force expression position to probe the removed dynamic-code builtin.
    for source in [
        "let _ = eval(\"1\")",
        "let _ = read(\"1\")",
        "let _ = quote(\"1\")",
    ] {
        let error = compile_source_with_diagnostics(source, None, OptLevel::None)
            .expect_err("dynamic code builtins must not resolve");
        assert!(
            format!("{error:?}")
                .to_ascii_lowercase()
                .contains("unbound")
                || format!("{error:?}")
                    .to_ascii_lowercase()
                    .contains("not supported"),
            "{source} produced the wrong removal diagnostic: {error:?}"
        );
    }
}

#[test]
fn runtime_import_requires_a_precompiled_module() {
    let modules = virtual_modules(&[("missing_r3_4", "export task value(): int\n  return 1\nend")]);
    let compiled = compile_source_with_diagnostics(
        "import \"missing_r3_4\"\nvalue()",
        Some(&modules),
        OptLevel::None,
    )
    .expect("module graph must compile the imported module");
    let mut core = mora::runtime::CoreRuntime::default();
    let error = execute_program(Arc::new(compiled.control), &mut core)
        .expect_err("runtime must not compile or read an absent precompiled module");
    let message = error.to_string();
    assert!(
        message.contains("precompiled module") && message.contains("missing_r3_4"),
        "expected a fail-closed precompiled-module error, got: {message}"
    );
}

#[test]
fn precompiled_module_execution_remains_the_single_runtime_path() {
    let modules = virtual_modules(&[("child_r3_4", "export task value(): int\n  return 42\nend")]);
    let compiled = compile_source_with_diagnostics(
        "import \"child_r3_4\"\nvalue()",
        Some(&modules),
        OptLevel::None,
    )
    .expect("module graph must compile the imported module");
    let mut core = mora::runtime::CoreRuntime::default()
        .with_precompiled_modules(compiled.precompiled_modules());
    let (value, _) = execute_program(Arc::new(compiled.control), &mut core)
        .expect("precompiled module execution must remain available");
    assert_eq!(value.to_string(), "42");
}
