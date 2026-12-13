//! Contract: the production frontend has one v2 path and no legacy fallback.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mora::mir::control::OptLevel;
use mora::mir::control::lower::lower_typed;
use mora::pipeline::compile_source;
use mora::runtime::CoreRuntime;
use mora::runtime::vm::execute_program;
use mora::syntax::tokenize;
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

#[test]
fn only_v2_pipeline_entrypoints_remain() {
    let lib = std::fs::read_to_string("src/lib.rs").expect("read lib.rs");
    assert!(
        lib.contains("pub mod syntax;"),
        "v2 syntax module must remain public"
    );
    assert!(
        !lib.contains("pub mod lexer;"),
        "legacy lexer module must be removed"
    );

    let pipeline = std::fs::read_to_string("src/pipeline.rs").expect("read pipeline.rs");
    assert!(pipeline.contains("parse_green_with_source_id"));
    assert!(pipeline.contains("lower_typed(&typed, typed.results())"));
    assert!(!pipeline.contains("compile_eval_source"));
    assert!(!pipeline.contains("compile_repl_chunk"));
    for path in ["src/pipeline.rs", "src/main.rs", "src/cli/mod.rs"] {
        let source = std::fs::read_to_string(path).expect("read production entrypoint");
        assert!(
            !source.contains("parse_legacy"),
            "{path} must not use migration-only parsing"
        );
    }

    let compiled = compile_source("let x = 1", None, OptLevel::None)
        .expect("let x = 1 must compile through the production pipeline");
    let mut runtime = CoreRuntime::default();
    let (value, _) = execute_program(Arc::new(compiled.control), &mut runtime)
        .expect("compiled ControlProgram must execute");
    assert_eq!(value.to_string(), "1");
}

#[test]
fn removed_legacy_files_and_symbols_are_absent() {
    for path in [
        "src/lexer.rs",
        "src/parser.rs",
        "src/parser_v3",
        "src/formatter.rs",
        "src/typeck/check.rs",
        "src/typeck/check_mir.rs",
        "src/typeck/hm",
        "src/runtime/macros.rs",
        "src/cli/repl.rs",
    ] {
        assert!(!Path::new(path).exists(), "legacy path remains: {path}");
    }

    let found = source_contains_any(&[
        "SourceCompiler",
        "compile_eval_source",
        "compile_repl_chunk",
        "Value::Code",
        "preserve_globals_at_exit",
        "crate::lexer",
        "mora::lexer",
        "BuiltinFnId::Eval",
        "BuiltinFnId::Quote",
        "BuiltinFnId::Read",
        "ControlInst::Quasiquote",
        "eval_quasiquote",
    ]);
    assert!(found.is_empty(), "legacy symbols remain: {found:#?}");
}

#[test]
fn production_lexer_treats_removed_keywords_as_identifiers() {
    for word in ["task", "import", "then", "end", "do"] {
        let tokens = tokenize(word);
        let significant: Vec<_> = tokens
            .iter()
            .filter(|token| !token.kind.is_trivia())
            .collect();
        assert_eq!(significant.len(), 1, "{word} must remain one token");
        assert_eq!(
            significant[0].kind,
            mora::syntax::SyntaxKind::Ident,
            "{word} must be an ordinary identifier after cutover"
        );
    }
}

#[test]
fn production_pipeline_rejects_legacy_block_forms() {
    let legacy = [
        "if true then\n  print(1)\nend\n",
        "fn f()\n  return 1\nend\nf()\n",
        "fn f() -> int\n",
        "if true\n",
        "match 1\n  1 -> 2\n",
        "for i in [1]\n  print(i)\nend\n",
        "defer do\n  print(1)\nend\n",
        "select\n  case ch.recv() ->\n    1\nend\n",
    ];
    let accepted: Vec<_> = legacy
        .iter()
        .filter(|source| compile_source(source, None, OptLevel::None).is_ok())
        .collect();
    assert!(
        accepted.is_empty(),
        "legacy block forms still compile: {accepted:#?}"
    );
}

#[test]
fn v2_block_syntax_compiles_and_runs() {
    let source = "fn add_one(x: int) -> int {\n  return x + 1\n}\nlet x = if true { add_one(1) } else { 0 }\nx\n";
    let compiled = compile_source(source, None, OptLevel::None)
        .expect("v2 function, branch, and block syntax must compile");
    let mut runtime = CoreRuntime::default();
    let (value, _) = execute_program(Arc::new(compiled.control), &mut runtime)
        .expect("v2 compiled program must execute");
    assert_eq!(value.to_string(), "2");
}

#[test]
fn runtime_and_typed_results_remain_precompiled_and_fail_closed() {
    let modules: VirtualModules = [(
        "cutover_child".to_string(),
        "pub fn value() -> int {\n  return 42\n}\n".to_string(),
    )]
    .into_iter()
    .collect();
    let compiled = compile_source(
        "mod \"cutover_child\"\nvalue()\n",
        Some(&modules),
        OptLevel::None,
    )
    .expect("module graph must compile the imported module");

    let mut runtime = CoreRuntime::default();
    let error = execute_program(Arc::new(compiled.control.clone()), &mut runtime)
        .expect_err("runtime must not compile or read a missing module");
    assert!(
        error.to_string().contains("precompiled module"),
        "unexpected missing-module error: {error}"
    );

    let mut runtime =
        CoreRuntime::default().with_precompiled_modules(compiled.precompiled_modules());
    let (value, _) = execute_program(Arc::new(compiled.control), &mut runtime)
        .expect("precompiled module must execute");
    assert_eq!(value.to_string(), "42");

    let mut literal =
        compile_source("let x = 1", None, OptLevel::None).expect("literal fixture must compile");
    mora::test_support::clear_lowering_conclusion(&mut literal.typed_hir, "constant_conclusions");
    let error = lower_typed(&literal.typed_hir, literal.typed_hir.results())
        .expect_err("lowering must fail closed when a required conclusion is missing");
    assert!(
        error.to_string().contains("constant_conclusions"),
        "{error}"
    );
}
