//! UTF-8 BOM tolerance at the CLI source-file boundary.
//!
//! `cli::read_source()` strips one leading U+FEFF before parsing. A BOM in the
//! middle of the file remains source text and must still be rejected.

use mora::test_support::TempDir;
use std::path::{Path, PathBuf};
use std::process::Command;

/// 工作目录守卫。
struct WorkDir(TempDir);

impl WorkDir {
    fn new(tag: &str) -> Self {
        let d = TempDir::new(tag);
        WorkDir(d)
    }
    fn path(&self) -> &Path {
        &self.0
    }
    /// 按**精确字节**写文件：`bom` 决定是否加 UTF-8 BOM。
    fn script(&self, name: &str, body: &str, bom: bool) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, body.as_bytes()).expect("写字节");
        if bom {
            let mut b = vec![0xEF, 0xBB, 0xBF];
            b.extend_from_slice(body.as_bytes());
            std::fs::write(&p, &b).expect("写 BOM");
        }
        p
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn mora(dir: &Path, args: &[&str]) -> (String, i32) {
    let out = Command::new(env!("CARGO_BIN_EXE_mora"))
        .current_dir(dir)
        .args(args)
        .env_remove("OPENAI_API_KEY")
        .env_remove("MORA_AI_BASE_URL")
        .output()
        .expect("跑 mora");
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    (s, out.status.code().unwrap_or(-1))
}

/// **主判据**：带 BOM 的**文件**必须能跑（修前整份解析失败）。
#[test]
fn d191_bom_prefixed_file_runs() {
    let dir = WorkDir::new("file");
    let f = dir.script("b.mora", "print(42)\n", true);
    let bytes = std::fs::read(&f).expect("读");
    assert_eq!(
        &bytes[0..3],
        &[0xEF, 0xBB, 0xBF],
        "前提：文件确实带 BOM，否则本测试无意义"
    );

    let (out, code) = mora(dir.path(), &[f.to_str().unwrap()]);
    assert_eq!(
        code, 0,
        "带 BOM 的文件应能运行（修前报 Unexpected character + BOM 字符）:\n{}",
        out
    );
    assert!(
        out.contains("\n42\n") || out.contains("42\n"),
        "应正常输出:\n{}",
        out
    );
    assert!(!out.contains("feff"), "不应再报 BOM 字符错误:\n{}", out);
}

/// **负对照**：无 BOM 文件完全不受影响。
#[test]
fn d191_bomless_file_is_unaffected() {
    let dir = WorkDir::new("nobom");
    let f = dir.script("n.mora", "print(42)\n", false);
    let (out, code) = mora(dir.path(), &[f.to_str().unwrap()]);
    assert_eq!(code, 0, "无 BOM 文件应照常运行:\n{}", out);
    assert!(out.contains("42"), "应正常输出:\n{}", out);
}

/// 只剥**开头**一个 —— 源码中间的 U+FEFF 仍是真实字符，应被拒。
#[test]
fn d191_only_the_leading_bom_is_stripped() {
    let dir = WorkDir::new("mid");
    // 第一行正常，第二行开头放一个 U+FEFF（真正的内容）。
    let f = dir.script("m.mora", "print(1)\n\u{FEFF}print(2)\n", false);
    let (out, code) = mora(dir.path(), &[f.to_str().unwrap()]);
    assert_ne!(
        code, 0,
        "源码中间的真实 U+FEFF 应仍被拒 —— 剥的范围只限开头一个:\n{}",
        out
    );
    // 报错里印的是**原始** U+FEFF 字符（不可见），不是 `feff` 六个字母。
    assert!(
        out.contains('\u{FEFF}'),
        "应报出源码中间那个真实的 U+FEFF:\n{}",
        out
    );
}
