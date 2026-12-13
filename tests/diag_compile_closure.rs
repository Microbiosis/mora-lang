use mora::common::ids::SourceId;
use mora::syntax::lexer::lex;

#[test]
fn test_token_stream_inline_closure() {
    let src = "fn(f) f(21)";
    let tokens = lex(src, SourceId::new(0));
    for (i, token) in tokens.iter().enumerate() {
        println!(
            "[{} token={:?} text={:?} span={:?}]",
            i, token.kind, token.text, token.span
        );
    }

    match mora::test_support::pipeline::compile(src) {
        Ok((prog, _)) => {
            let func = prog.func(prog.entry);
            println!("SUCCESS: {} blocks", func.blocks.len());
            for block in &func.blocks {
                println!("  block {:?}: {:?}", block.id, block.insts);
            }
        }
        Err(e) => {
            println!("FAILED: {}", e);
        }
    }
}

#[test]
fn test_direct_compile_closure() {
    let src = "fn(f) f(21)";
    println!("Trying to compile: {:?}", src);
    let result = mora::test_support::pipeline::compile(src);
    match &result {
        Ok((prog, _)) => {
            let func = prog.func(prog.entry);
            println!("OK: {} blocks, n_regs={}", func.blocks.len(), func.n_regs);
            for block in &func.blocks {
                println!("  block {:?}: {:?}", block.id, block.insts);
            }
        }
        Err(e) => {
            println!("ERR: {}", e);
        }
    }
    assert!(
        result.is_ok(),
        "closure 'fn(f) f(21)' should compile but got error: {:?}",
        result.err()
    );
}

#[test]
fn test_compile_closure_with_end() {
    let src = "fn(f) {\n  f(21)\n}";
    let result = mora::test_support::pipeline::compile(src);
    match &result {
        Ok((prog, _)) => {
            let func = prog.func(prog.entry);
            println!("OK: {} blocks", func.blocks.len());
            for block in &func.blocks {
                println!("  block {:?}: {:?}", block.id, block.insts);
            }
        }
        Err(e) => {
            println!("ERR: {}", e);
        }
    }
    assert!(result.is_ok());
}

#[test]
fn test_compile_closure_with_braces() {
    let src = "fn(f) { f(21) }";
    let result = mora::test_support::pipeline::compile(src);
    match &result {
        Ok((prog, _)) => {
            let func = prog.func(prog.entry);
            println!("OK: {} blocks", func.blocks.len());
            for block in &func.blocks {
                println!("  block {:?}: {:?}", block.id, block.insts);
            }
        }
        Err(e) => {
            println!("ERR: {}", e);
        }
    }
    assert!(result.is_ok());
}
