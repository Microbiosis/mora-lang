//! Deterministic mechanical migration CLI for legacy Mora source files.

use std::fs;
use std::path::{Path, PathBuf};

use crate::pipeline::migrate::migrate_source;

const SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    ".venv",
    "target",
    "vendor",
    "node_modules",
];

fn print_usage() {
    println!("Usage: mora migrate [paths...] [--check | --apply]");
    println!();
    println!("Options:");
    println!(
        "  --check    Report whether files need migration without writing; exit 1 if any differ"
    );
    println!("  --apply    Write migrated files (default)");
    println!("  -h, --help Show this help");
    println!();
    println!(
        "When no paths are provided, recursively scans the current directory for *.mora files."
    );
}

fn collect_mora_files(paths: &[String]) -> crate::error::MoraResult<Vec<PathBuf>> {
    let roots: Vec<PathBuf> = if paths.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        paths.iter().map(PathBuf::from).collect()
    };
    let mut files = Vec::new();
    for root in roots {
        if !root.exists() {
            return Err(crate::error::MoraError::Io(format!(
                "path not found: {}",
                root.display()
            )));
        }
        if root.is_file() {
            files.push(root);
        } else if root.is_dir() {
            walk_dir(&root, &mut files)?;
        }
    }
    files.sort();
    files.dedup();
    Ok(files)
}

fn walk_dir(dir: &Path, out: &mut Vec<PathBuf>) -> crate::error::MoraResult<()> {
    let entries = fs::read_dir(dir).map_err(|error| {
        crate::error::MoraError::Io(format!(
            "failed to read directory {}: {error}",
            dir.display()
        ))
    })?;
    let mut children: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    children.sort();
    for path in children {
        if path.is_dir() {
            if let Some(name) = path.file_name().and_then(|name| name.to_str())
                && SKIP_DIRS.contains(&name)
            {
                continue;
            }
            walk_dir(&path, out)?;
        } else if path
            .extension()
            .is_some_and(|extension| extension == "mora")
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Entry point for `mora migrate [paths...] [--check | --apply]`.
pub fn run_migrate(args: &[String]) -> i32 {
    let mut check_only = false;
    let mut paths = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                print_usage();
                return 0;
            }
            "--check" => check_only = true,
            "--apply" => check_only = false,
            flag if flag.starts_with('-') => {
                eprintln!("mora migrate: unknown option `{flag}`. Try `mora migrate --help`.");
                return 2;
            }
            path => paths.push(path.to_string()),
        }
    }

    let files = match collect_mora_files(&paths) {
        Ok(files) => files,
        Err(error) => {
            eprintln!("mora migrate: {error}");
            return 1;
        }
    };
    let mut needs_migration = false;
    let mut failures = Vec::new();
    for path in files {
        let source = match crate::cli::read_source(&path) {
            Ok(source) => source,
            Err(error) => {
                failures.push(format!("{}: {error}", path.display()));
                continue;
            }
        };
        let migrated = match migrate_source(&source) {
            Ok(migrated) => migrated,
            Err(diagnostics) => {
                for diagnostic in diagnostics {
                    failures.push(format!("{}: {diagnostic}", path.display()));
                }
                continue;
            }
        };
        if migrated == source {
            continue;
        }
        needs_migration = true;
        if check_only {
            continue;
        }
        if let Err(error) = fs::write(&path, migrated.as_bytes()) {
            failures.push(format!("failed to write {}: {error}", path.display()));
            continue;
        }
        println!("migrated {}", path.display());
    }

    if !failures.is_empty() {
        for failure in failures {
            eprintln!("mora migrate: {failure}");
        }
        return 2;
    }
    if check_only && needs_migration { 1 } else { 0 }
}
