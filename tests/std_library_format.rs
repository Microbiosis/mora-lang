//! 标准库**格式门禁**：所有 `std/**.mora` 必须按 `mora fmt` 的规范格式编写。
//!
//! 库是公共契约，写法必须**规范化**：缩进、空白、换行一律以 `mora fmt` 的输出为准，
//! 否则同一份库会在不同人手里长成不同样子（历史上 `std/` 15 个文件里有 14 个不合规）。
//!
//! 本门禁直接调用 [`mora::syntax::format::format_document`] 比对，不起进程；
//! 修法就是跑一次 `mora fmt std`。
//!
//! 范围只限 `std/`：测试夹具（`tests/fixtures/`、`tests/conformance/`）与 `examples/`
//! 不属于「库」，其中部分夹具刻意写成边界样例，不在本门禁范围内。

use std::path::{Path, PathBuf};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// `std/` 下的全部 `.mora` 库文件（按路径排序，报告稳定）。
fn std_library_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            std_library_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("mora") {
            out.push(path);
        }
    }
}

/// 第一处差异的行号（1 基），用于把错误报到具体位置。
fn first_diff_line(a: &str, b: &str) -> usize {
    a.lines()
        .zip(b.lines())
        .position(|(x, y)| x != y)
        .map(|i| i + 1)
        .unwrap_or_else(|| a.lines().count().min(b.lines().count()) + 1)
}

#[test]
fn every_std_library_is_written_in_canonical_format() {
    let root = manifest_dir().join("std");
    let mut files = Vec::new();
    std_library_files(&root, &mut files);
    files.sort();
    assert!(!files.is_empty(), "std/ 下应当有 .mora 库文件");

    let mut problems = Vec::new();
    for file in &files {
        let src = std::fs::read_to_string(file).expect("读 .mora 库文件");
        let formatted = mora::syntax::format::format_document(&src);
        if src != formatted {
            let rel = file
                .strip_prefix(manifest_dir())
                .unwrap_or(file)
                .to_string_lossy();
            problems.push(format!(
                "{rel}:{} 格式不符合规范（跑 `mora fmt std` 修正）",
                first_diff_line(&src, &formatted)
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "标准库格式门禁失败 {} 项：\n{}",
        problems.len(),
        problems.join("\n")
    );
}
