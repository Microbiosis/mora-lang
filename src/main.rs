//! CLI 二进制入口 — dispatch + run_file / run_check + install / banner。
//! 共享编译与路径辅助位于 `mora::cli`，本文件保留顶层入口与命令分派。

use std::env;
use std::path::Path;
use std::process;

use mora::common::type_error::format_error;

/// 编译与优化管线入口位于 `mora::cli::compile_and_opt`；
/// 本文件提供 run_file / run_check 与 CLI dispatch。
fn main() {
    // 前端是递归树（CST -> HIR -> HM 推断），深度上限见 `hir::MAX_EXPR_NESTING = 512`。
    // Windows 主线程默认 OS 栈只有 1 MiB，450 层一元表达式的合法程序会在此超限；
    // 既有实现靠迭代式 Pratt/unary 解析规避，新 HIR 前端需要显式栈预算。因此把 CLI
    // 主体放到 16 MiB 栈的工作线程执行，深度上限仍由 HIR 层诊断兜底（超限 exit 2，
    // 不依赖栈溢出）。
    const CLI_STACK_BYTES: usize = 16 * 1024 * 1024;
    let code = std::thread::Builder::new()
        .name("mora-cli".to_string())
        .stack_size(CLI_STACK_BYTES)
        .spawn(cli_main)
        .and_then(|handle| {
            handle.join().map_err(|_| {
                std::io::Error::other("CLI worker thread panicked (stack overflow or abort)")
            })
        })
        .unwrap_or_else(|error| {
            eprintln!("mora: failed to run CLI worker thread: {error}");
            101
        });
    if code != 0 {
        process::exit(code);
    }
}

/// CLI 主体（在与 `hir::MAX_EXPR_NESTING` 匹配的显式栈预算线程上运行）。
fn cli_main() -> i32 {
    if let Some(bundle) = mora::cli::bundle::try_load_embedded_bundle() {
        return mora::cli::bundle::run_bundled_program(bundle);
    }
    dispatch()
}

fn dispatch() -> i32 {
    let args: Vec<String> = env::args().collect();

    // --version / --help 不显示 banner
    if args.len() >= 2 {
        match args[1].as_str() {
            "--version" | "-v" => {
                eprintln!("Mora v{}", mora::common::version::VERSION);
                return 0;
            }
            "--help" | "-h" => {
                println!(
                    "Mora v{} — AI-native statically-typed language for compute graphs, LLM systems, and cloud-native services",
                    mora::common::version::VERSION
                );
                println!();
                println!("Usage:");
                println!("  mora <file.mora>           Run a script");
                println!(
                    "  mora --opt=1 file.mora     Run with SSA optimization (0=off/1=basic/>=2=aggressive)"
                );
                println!("  mora --check <file>        Type check only");
                println!(
                    "  mora --any-density-config <json> <file.mora>  Apply per-module any density lint (L3002)"
                );
                println!("  mora run <file.mora>       Run a script (explicit form)");
                println!(
                    "  mora build <file.mora>     Compile a script into an AOT MORABC02 standalone binary [--emit-bc] [-o <out>]"
                );
                println!(
                    "  mora fmt [paths...]        Format Mora source files [--check] [--stdout]"
                );
                println!(
                    "  mora migrate [paths...]    Migrate legacy Mora syntax [--check | --apply]"
                );
                println!(
                    "  mora test [paths...]       Discover & run *_test.mora / test_*.mora [--filter <pat>] [--jobs <N>]"
                );
                println!(
                    "  mora profile <file.mora>   Profile script spans & export Chrome Trace JSON [--out <file.json>] [--summary]"
                );
                println!(
                    "  mora bench [paths...]      Discover & run *_bench.mora / bench_*.mora [--filter <pat>] [--iters <N>]"
                );
                println!("  mora install <url>         Install a package from a URL");
                println!("  mora install --clean       Remove stale/broken packages from vendor/");
                println!();
                println!("  mora --version             Show version");
                println!("  mora --help                Show this help");
                return 0;
            }
            // `fmt`, `migrate`, `test`, `profile`, and `bench` skip the interactive banner so stdout/stderr stay pipe-clean.
            "fmt" => {
                return mora::cli::fmt::run_fmt(&args[2..]);
            }
            "migrate" => {
                return mora::cli::migrate::run_migrate(&args[2..]);
            }
            "test" => {
                return mora::cli::test_runner::run_test(&args[2..], None);
            }
            "profile" => {
                return mora::cli::profile::run_profile(&args[2..], None);
            }
            "bench" => {
                return mora::cli::bench::run_bench(&args[2..], None);
            }
            // 仅看 `args[1]` 是否为 `--version` / `--help` / `fmt` / `test`；
            // 其余子命令（`run`、`build`、`install`、`--check`）和脚本路径继续正常分派。
            _ => {}
        }
    }

    // 启动横幅
    print_banner();

    if args.len() < 2 {
        eprintln!("Usage: mora <file.mora> | mora run <file.mora> | mora --help");
        return 1;
    }

    // v0.75.30: 显式编译选项 `--opt=N`（0=关/1=Basic/>=2=Aggressive）—
    // 从环境变量提升为 CLI 一等参数，供 run_file 编译入口使用。
    // 未指定 → None → 走 MORA_OPT env 兜底。
    // 同时剥离 `--any-density-config <path>` / `--any-density-config=<path>`：
    // 配置文件由 pipeline facade 解析，CLI 不直接依赖 typeck。
    // Only flags placed **before** the command/file token are global flags.
    // A flag written in the file slot (e.g. `mora --check --opt=1 file.mora`)
    // must stay in `args` so `reject_option_as_path` reports the real problem
    // instead of the CLI silently accepting it or blaming a missing file.
    let mut opt_level: Option<mora::pipeline::OptLevel> = None;
    let mut any_density_config: Option<mora::pipeline::AnyDensityConfig> = None;
    let mut args = args;
    while args.len() > 1 {
        let arg = args[1].clone();
        if let Some(value) = arg.strip_prefix("--opt=") {
            if let Some(level) = mora::pipeline::OptLevel::from_arg(value) {
                opt_level = Some(level);
                args.remove(1);
                continue;
            }
            break;
        }
        if let Some(value) = arg.strip_prefix("--any-density-config=") {
            if value.is_empty() {
                eprintln!("mora: --any-density-config requires a path");
                process::exit(2);
            }
            any_density_config = Some(load_any_density_config(value));
            args.remove(1);
            continue;
        }
        if arg == "--any-density-config" {
            let Some(value) = args.get(2).cloned() else {
                eprintln!("Usage: mora --any-density-config <path> <command> <file.mora>");
                process::exit(2);
            };
            if value.starts_with("--") {
                eprintln!("mora: --any-density-config requires a path");
                process::exit(2);
            }
            any_density_config = Some(load_any_density_config(&value));
            args.remove(1);
            args.remove(1);
            continue;
        }
        break;
    }

    if args.len() < 2 {
        eprintln!("Usage: mora <file.mora> | mora run <file.mora> | mora --help");
        return 1;
    }

    match args[1].as_str() {
        "--check" => {
            if args.len() < 3 {
                eprintln!("Usage: mora --check <file.mora>");
                process::exit(1);
            }
            run_check(&args[2], any_density_config.as_ref());
        }
        "install" => {
            if args.len() < 3 {
                eprintln!("Usage: mora install <url>");
                eprintln!(
                    "       mora install --clean   Remove stale/broken packages from vendor/"
                );
                process::exit(1);
            }
            // `--clean`：只清扫 vendor/ 的历史残留（旧版 install 留下的 HTTP 错误页），
            // 不安装任何东西。
            if args[2] == "--clean" {
                return mora::cli::install::clean_vendor();
            }
            // 安装失败必须以非 0 退出码结束（HTTP 4xx/5xx、传输失败、
            // 目标不可写……），否则脚本/CI 会把「装了个错误页」当成成功。
            return mora::cli::install::install_package(&args[2]);
        }
        // v0.08.5 fix: `mora run <file>` 子命令——之前 `run` 被当作文件名
        "run" => {
            if args.len() < 3 {
                eprintln!("Usage: mora run <file.mora>");
                process::exit(1);
            }
            run_file(&args[2], opt_level, any_density_config.as_ref());
        }
        "build" => {
            run_build(&args[2..], opt_level);
        }
        "fmt" => {
            return mora::cli::fmt::run_fmt(&args[2..]);
        }
        "test" => {
            return mora::cli::test_runner::run_test(&args[2..], opt_level);
        }
        "profile" => {
            return mora::cli::profile::run_profile(&args[2..], opt_level);
        }
        "bench" => {
            return mora::cli::bench::run_bench(&args[2..], opt_level);
        }
        _ => run_file(&args[1], opt_level, any_density_config.as_ref()),
    }
    0
}

fn load_any_density_config(path: &str) -> mora::pipeline::AnyDensityConfig {
    match mora::pipeline::AnyDensityConfig::from_file(Path::new(path)) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("mora: {error}");
            process::exit(2);
        }
    }
}

fn print_banner() {
    eprintln!(
        "Mora v{} — AI-native statically-typed language",
        mora::common::version::VERSION
    );
    eprintln!("  Built-in: json.* / file.* / exec.* / math.* / stats.* / linalg.* / random.*");
    eprintln!(
        "  并发与抽象: spawn / channel<T> / select / context / sleep | trait / impl / dyn / ::new()"
    );
    eprintln!(
        "  类型与执行: Span-tracked HM typeck + algebraic effects (perform/handle) + Control SSA IR / stackful VM"
    );
    eprintln!();
}

fn emit_non_blocking_diagnostics(
    path: &str,
    source: &str,
    diagnostics: &[mora::common::diagnostic::Diagnostic],
) {
    for diagnostic in diagnostics {
        let label = match diagnostic.severity {
            mora::common::diagnostic::Severity::Error => continue,
            mora::common::diagnostic::Severity::Warning => "warning",
            mora::common::diagnostic::Severity::Information => "info",
            mora::common::diagnostic::Severity::Hint => "hint",
        };
        let (line, column) = diagnostic_line_column(source, diagnostic.span.start());
        eprintln!(
            "{path}:{line}:{column}: {label}[{}]: {}",
            diagnostic.code, diagnostic.message
        );
    }
}

fn diagnostic_line_column(source: &str, offset: usize) -> (usize, usize) {
    let bound = offset.min(source.len());
    let mut line = 1usize;
    let mut column = 1usize;
    for ch in source[..bound].chars() {
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

fn run_file(
    path: &str,
    opt_level: Option<mora::pipeline::OptLevel>,
    any_density: Option<&mora::pipeline::AnyDensityConfig>,
) {
    // v0.104: I/O 失败以可读错误 + 退出码 1 报告（此前 `expect` panic ——
    // 路径不存在/无权限/是目录时打印 Rust panic 与回溯，退出码 101，
    // 与 typecheck 的 exit(2)、解析错误的 exit(2) 都不一致）。
    mora::cli::reject_option_as_path(path);
    // P2-1: Direct zero-parse execution for precompiled MORABC02 `.morac` bytecode packages.
    if let Some(code) = mora::cli::bundle::try_run_bytecode_file(Path::new(path)) {
        if code != 0 {
            process::exit(code);
        }
        return;
    }
    let source = match mora::cli::read_source(Path::new(path)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{}: {}", path, e);
            process::exit(1);
        }
    };

    // 单一编译管线：CST -> HIR -> elaborate -> lower_typed（错误按类型诊断通道输出）
    let options = mora::pipeline::CompileOptions {
        opt: opt_level.unwrap_or_default(),
        any_density: any_density.cloned().unwrap_or_default(),
        module_path: Some(path.to_string()),
    };
    let compiled = match mora::pipeline::compile_source_with_options(&source, None, &options) {
        Ok(compiled) => compiled,
        Err(mora::pipeline::PipelineError::Typeck(type_errors)) => {
            for err in &type_errors {
                eprintln!("{}", format_error(err));
            }
            eprintln!("\n{} type error(s) found.", type_errors.len());
            process::exit(2);
        }
        Err(mora::pipeline::PipelineError::Syntax(detail)) => {
            // 诊断单独一行（不粘在路径行上）：很多工具/测试按行过滤路径行，
            // 粘连会让位置信息随路径一起被过滤掉。
            eprintln!("{}: parse error", path);
            eprintln!("{}", detail);
            process::exit(2);
        }
        Err(other) => {
            eprintln!("{}: {}", path, other);
            process::exit(2);
        }
    };
    emit_non_blocking_diagnostics(path, &source, compiled.typed_hir.program().diagnostics());

    let (entry, modules) = compiled.into_runtime_parts();
    let mut core = mora::runtime::CoreRuntime::default().with_precompiled_modules(modules);
    let prog_arc = std::sync::Arc::new(entry);
    let (_top_val, globals) =
        match mora::runtime::vm::execute_program(std::sync::Arc::clone(&prog_arc), &mut core) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("Runtime error (VM): {}", e);
                process::exit(1);
            }
        };
    // 执行完顶层语句后查找并调用 main task
    if let Err(e) = mora::runtime::vm::run_main_task(prog_arc, globals, &mut core) {
        eprintln!("Runtime error (VM main): {}", e);
        process::exit(1);
    }
}

fn run_check(path: &str, any_density: Option<&mora::pipeline::AnyDensityConfig>) {
    mora::cli::reject_option_as_path(path);
    // v0.104: I/O 失败以可读错误 + 退出码 1 报告（此前 `expect` panic）。
    let source = match mora::cli::read_source(Path::new(path)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{}: {}", path, e);
            process::exit(1);
        }
    };

    let options = mora::pipeline::CompileOptions {
        opt: mora::pipeline::OptLevel::None,
        any_density: any_density.cloned().unwrap_or_default(),
        module_path: Some(path.to_string()),
    };
    match mora::pipeline::check_source_with_options(&source, None, &options) {
        Ok((typed, expressions)) => {
            emit_non_blocking_diagnostics(path, &source, typed.program().diagnostics());
            println!("No type errors found. ({} expressions)", expressions);
        }
        Err(mora::pipeline::PipelineError::Typeck(type_errors)) => {
            for err in &type_errors {
                eprintln!("{}", format_error(err));
            }
            eprintln!("\n{} type error(s) found.", type_errors.len());
            process::exit(2);
        }
        Err(mora::pipeline::PipelineError::Syntax(detail)) => {
            eprintln!("{}: parse error", path);
            eprintln!("{}", detail);
            process::exit(2);
        }
        Err(other) => {
            eprintln!("{}: {}", path, other);
            process::exit(2);
        }
    }
}

fn run_build(rest: &[String], opt_level: Option<mora::pipeline::OptLevel>) {
    if rest.is_empty() {
        eprintln!("Usage: mora build <file.mora> [--emit-bc] [-o <output>]");
        process::exit(1);
    }
    let mut entry: Option<&str> = None;
    let mut output: Option<&str> = None;
    let mut emit_bc = false;
    let mut i = 0usize;
    while i < rest.len() {
        let arg = &rest[i];
        if arg == "--emit-bc" || arg == "--bytecode" {
            emit_bc = true;
            i += 1;
            continue;
        }
        if arg == "-o" || arg == "--out" || arg == "--output" {
            let Some(val) = rest.get(i + 1) else {
                eprintln!("mora build: expected output path after '{arg}'");
                process::exit(1);
            };
            output = Some(val.as_str());
            i += 2;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--output=") {
            output = Some(val);
            i += 1;
            continue;
        }
        if arg.starts_with('-') {
            eprintln!("mora build: unknown option '{arg}'");
            process::exit(2);
        }
        if entry.is_some() {
            eprintln!("mora build: unexpected extra argument '{arg}'");
            process::exit(1);
        }
        entry = Some(arg.as_str());
        i += 1;
    }
    let Some(entry_str) = entry else {
        eprintln!("Usage: mora build <file.mora> [--emit-bc] [-o <output>]");
        process::exit(1);
    };
    let entry_path = Path::new(entry_str);
    let default_out = {
        let stem = entry_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("app");
        if emit_bc {
            format!("{stem}.morac")
        } else if cfg!(windows) {
            format!("{stem}.exe")
        } else {
            stem.to_string()
        }
    };
    let out_path = Path::new(output.unwrap_or(&default_out));
    let res = if emit_bc {
        mora::cli::bundle::build_bytecode_file(entry_path, out_path, opt_level)
    } else {
        mora::cli::bundle::build_single_binary(entry_path, out_path, opt_level)
    };
    match res {
        Ok(()) => {
            if emit_bc {
                println!("Built AOT MORABC02 bytecode -> {}", out_path.display());
            } else {
                println!(
                    "Built AOT MORABC02 standalone executable -> {}",
                    out_path.display()
                );
            }
        }
        Err(e) => {
            eprintln!("{}: {}", entry_str, e);
            process::exit(2);
        }
    }
}
