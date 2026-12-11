//! Runtime quasiquote removal and match exhaustiveness contracts.
//!
//! Quasiquote remains compile-time macro data, but it must not lower to a
//! runtime code value. Match exhaustiveness is still enforced before lowering.

use mora::test_support::TempDir;
use std::process::Command;

fn ev(body: &str) -> (i32, String) {
    let dir = TempDir::new("d366_");
    let p = dir.join("p.mora");
    std::fs::write(&p, body).expect("写探针");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).expect("建 home");
    let exe = env!("CARGO_BIN_EXE_mora");
    let out = Command::new(exe)
        .arg(&p)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .output()
        .expect("跑 mora");
    let _ = std::fs::remove_dir_all(&dir);
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    let path_str = p.to_string_lossy().into_owned();
    let kept: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| {
            !l.is_empty()
                && !l.starts_with("Mora v")
                && !l.starts_with("AI:")
                && !l.starts_with("AI 原语")
                && !l.starts_with("显式 API")
                && !l.starts_with("Trait 系统")
                && !l.starts_with("并发与抽象")
                && !l.starts_with("类型与执行")
                && !l.starts_with("Built-in")
                && !l.starts_with("v0.15 CLI")
                && !l.contains("不兼容 v0.03")
                && !l.starts_with("[9layer]")
                && !is_bare_path_line(l, &path_str)
        })
        .map(str::to_string)
        .collect();
    (out.status.code().unwrap_or(-1), kept.join(" | "))
}

fn is_bare_path_line(line: &&str, path: &str) -> bool {
    **line == *path
}

/// **装置自检**（D356 教训：先证装置有效，再看它测出的数据）。
#[test]
fn d366_harness_collects_print_output() {
    let (code, got) = ev("print(1)\n");
    assert_eq!(code, 0, "探针应正常退出; 实得 exit={code} out=[{got}]");
    assert_eq!(got.trim(), "1", "采集器失效（本文件全部断言依赖它）");
}

/// Runtime quasiquote is compile-time macro data only.
#[test]
fn d366_runtime_quasiquote_is_rejected() {
    let (code, got) = ev("let x = 3\nlet q = `,x\nprint(q)\n");
    assert_eq!(code, 2, "运行期 quasiquote 必须编译期拒绝; 实得: {got}");
    assert!(
        got.contains("runtime quasiquote is not supported"),
        "诊断应明确说明 quasiquote 仅保留为编译期 macro 数据: {got}"
    );
}

/// **`,@` 记号在本版不可用** —— 这**不是**缺陷，spec 承诺的是 `,,`。
///
/// 本条的作用是把这个事实**显式钉住**：将来若有人加上了 `,@` 支持，
/// 本条会红，提醒同步更新 spec §11.7。
#[test]
fn d366_comma_at_syntax_is_not_supported() {
    for (tag, body) in [
        ("no_space", "let xs = [1, 2]\nlet q = `,@[xs]\nprint(q)\n"),
        (
            "with_space",
            "let xs = [1, 2]\nlet q = `,@ [xs]\nprint(q)\n",
        ),
    ] {
        let (code, got) = ev(body);
        assert_eq!(
            code, 2,
            "`,@`（{tag}）在本版不可用 —— lexer 只切 `,,`; \
             若将来支持了，需同步更新 spec §11.7 与本判据。实得 out={got}"
        );
    }
}

/// **源码层断言**：lexer 只切 `,,` → `CommaComma`，没有 `,@` 分支。
#[test]
fn d366_lexer_only_tokenizes_double_comma() {
    let lexer = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lexer.rs"))
        .expect("读 lexer.rs");
    assert!(
        lexer.contains("TokenType::CommaComma"),
        "lexer 应有 `,,` → CommaComma 的分支"
    );
    assert!(
        lexer.contains("单 `,` → Comma"),
        "lexer 注释应说明单 `,` → Comma"
    );
    // spec 承诺的也是 `,,`
    let spec = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/mora-spec.md"))
        .expect("读 spec");
    assert!(
        spec.contains("unquote-splice"),
        "spec §11.7 应有 unquote-splice 章节"
    );
}

/// **静态已知 scrutinee 的非穷尽 `match` 必须编译期拒绝**。
///
/// 运行期落到 Nil 曾让 `int` 类型的 match 表达式产生 `nil`；现在由穷尽性
/// 检查在降低前拦截，避免把解析恢复契约泄漏成运行期语义。
#[test]
fn d366_non_exhaustive_match_is_rejected() {
    let (code, got) =
        ev("let v = 99\nlet r = match v {\n  1 => \"one\"\n}\nprint(r)\nprint(\"after\")\n");
    assert_eq!(
        code, 2,
        "非穷尽 match 应报类型错误; 实得 exit={code} out={got}"
    );
    assert!(
        got.contains("non-exhaustive match"),
        "诊断应明确说明非穷尽; 实得: {got}"
    );
}

/// **反向对照**：穷尽 match 命中时仍返回对应臂的值。
#[test]
fn d366_exhaustive_match_with_matching_arm_is_untouched() {
    let (code, got) = ev(
        "let v = 1\nlet r = match v {\n  1 => \"one\"\n  2 => \"two\"\n  _ => \"other\"\n}\nprint(r)\n",
    );
    assert_eq!(code, 0, "应正常; 实得 exit={code} out={got}");
    assert_eq!(got.trim(), "one", "应命中第一个 arm; 实得: {got}");
}
