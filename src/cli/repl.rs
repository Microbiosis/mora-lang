//! Interactive REPL runner backed directly by `CoreRuntime`、单一编译管线与 Control SSA VM。
//!
//! 每一轮：全量 `pipeline::check_source`（发现类型/语法错误就丢弃输入）→
//! `pipeline::compile_repl_chunk`（会话环境名按动态名解析）→ VM 执行 →
//! 把片段声明的全局写进会话环境，供后续轮次引用。

use crate::runtime::CoreRuntime;
use crate::value::Value;

/// Decide whether accumulated REPL input forms a complete block/statement before parsing.
///
/// Tracks two balances simultaneously so incomplete blocks continue reading lines instead of
/// failing early on the opening header line:
/// 1. Line-leading block keywords balanced by `end` (`task`, `for`, `while`, `if`, `match`,
///    `worker`, `transaction`, `macro`, `parallel`).
/// 2. Brace balance (`{` / `}`) for inline handler syntax such as `handle E { body } { handler }`.
pub(crate) fn repl_input_is_complete(src: &str) -> bool {
    const OPENERS: &[&str] = &[
        "task",
        "for",
        "while",
        "if",
        "match",
        "select",
        "worker",
        "transaction",
        "macro",
        "parallel",
    ];
    let mut end_depth: i64 = 0;
    let mut brace_depth: i64 = 0;
    for raw in src.lines() {
        let line = strip_repl_literals(raw);
        let line = match line.find("--") {
            Some(i) => line[..i].to_string(),
            None => line,
        };
        let head = line.trim_start();
        let head = head.split_whitespace().next().unwrap_or("");
        let head: String = head
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if head == "end" {
            end_depth -= 1;
        } else if head == "else" {
            // `else` / `else if` keep the enclosing block depth unchanged.
        } else if OPENERS.contains(&head.as_str())
            || (head == "spawn" && line.split_whitespace().last() == Some("do"))
        {
            end_depth += 1;
        }
        for c in line.chars() {
            match c {
                '{' => brace_depth += 1,
                '}' => brace_depth -= 1,
                _ => {}
            }
        }
    }
    end_depth <= 0 && brace_depth <= 0
}

fn strip_repl_literals(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' | '\'' => {
                let quote = c;
                out.push(c);
                while let Some(&n) = chars.peek() {
                    chars.next();
                    out.push(n);
                    if n == '\\' {
                        if let Some(&e) = chars.peek() {
                            chars.next();
                            out.push(e);
                        }
                        continue;
                    }
                    if n == quote {
                        break;
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// Start an interactive REPL session with a fresh [`CoreRuntime`].
pub fn run_repl() {
    let mut core = crate::test_support::pipeline::runtime();
    run_repl_with(&mut core);
}

/// Run the interactive REPL loop against an existing [`CoreRuntime`].
#[allow(clippy::too_many_lines)]
pub fn run_repl_with(core: &mut CoreRuntime) {
    use std::io::{self, BufRead, Write};

    println!("Mora v{} REPL — type 'exit' to quit", crate::VERSION);
    println!();

    let stdin = io::stdin();
    let mut handle = stdin.lock();
    let mut line = String::new();
    let mut accepted_source = String::new();
    let mut stripped_first_bom = false;
    let mut pending = String::new();

    loop {
        if pending.is_empty() {
            print!("mora> ");
        } else {
            print!("  ...> ");
        }
        let _ = io::stdout().flush();
        line.clear();
        match handle.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        if !stripped_first_bom {
            stripped_first_bom = true;
            line = crate::cli::strip_bom(&line).to_string();
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !pending.is_empty() {
                eprintln!("parse error: 放弃未完成的输入");
                pending.clear();
            }
            continue;
        }
        if trimmed == "exit" || trimmed == "quit" {
            println!("Bye!");
            break;
        }

        pending.push_str(line.as_str());
        if !repl_input_is_complete(&pending) {
            continue;
        }

        // 1) 全量检查（已接受片段 + 本次输入）：有诊断就丢弃本次输入，不进会话。
        let mut candidate = accepted_source.clone();
        candidate.push_str(&pending);
        match crate::pipeline::check_source(&candidate, None) {
            Ok(_) => {}
            Err(crate::pipeline::PipelineError::Typeck(type_errs)) => {
                for e in &type_errs {
                    eprintln!("type error: {}", e.message);
                }
                pending.clear();
                continue;
            }
            Err(other) => {
                eprintln!("{}", other);
                pending.clear();
                continue;
            }
        }
        accepted_source.push_str(&pending);
        let chunk = std::mem::take(&mut pending);

        // 2) 编译并执行增量片段：会话环境里的名字按动态名解析。
        let dyn_names = crate::runtime::vm::collect_env_names(&core.environment);
        let opt_level = crate::mir::control::OptLevel::default();
        let prog = match crate::pipeline::compile_repl_chunk(&chunk, &dyn_names, opt_level) {
            Ok(prog) => std::sync::Arc::new(prog),
            Err(e) => {
                eprintln!("type error: {}", e.message());
                continue;
            }
        };
        match crate::runtime::vm::execute_program(std::sync::Arc::clone(&prog), core) {
            Ok((value, globals)) => {
                for (idx, meta) in prog.globals.iter().enumerate() {
                    let guard = globals[idx].lock();
                    core.environment
                        .define(meta.name.clone(), guard.0.clone(), guard.1);
                }
                if !matches!(value, Value::Nil) {
                    println!("= {}", value);
                }
            }
            Err(e) => eprintln!("Error: {}", e),
        }
    }
}
