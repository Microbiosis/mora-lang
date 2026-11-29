//! spec 里 ```mora 代码块的**可解析性普查**（C2b 用新管线重写）。
//!
//! 与旧版（witness 前端）的区别：解析判定走单一管线的前端两段
//! （CST → HIR），不再经过已删除的旧解析器；「可解析」= CST 无损 + HIR
//! 翻译零缺口，与 `mora fmt` / LSP 看到的是同一棵树。
//!
//! 判据（与旧版同口径）：
//! 1. 必须从 spec 里**真的**提取到代码块（提取逻辑坏了要报，而不是空过）；
//! 2. 纯注释 / 纯空行块归为 inert，不参与可解析性普查；
//! 3. 可解析性清单只打印不断言全绿（spec 示例常是片段，普查结果是下一轮修
//!    spec 的依据）；
//! 4. `is_inert_block` 有反向对照，防止「全部坏块静默消失」。

use mora::hir::NodeIdGen;
use mora::hir::parse_hir;

/// 提取 spec 里所有 ```mora … ``` 代码块。
fn spec_mora_blocks() -> Vec<(usize, String)> {
    let text = std::fs::read_to_string("docs/mora-spec.md").expect("读 docs/mora-spec.md");
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim() == "```mora" {
            let start = i + 1;
            let mut j = start;
            while j < lines.len() && lines[j].trim() != "```" {
                j += 1;
            }
            out.push((start + 1, lines[start..j].join("\n")));
            i = j;
        }
        i += 1;
    }
    out
}

/// 纯注释 / 纯空行块：演示注释的块本来就没有可执行代码。
fn is_inert_block(src: &str) -> bool {
    src.lines()
        .map(|line| line.trim())
        .all(|line| line.is_empty() || line.starts_with("--"))
}

/// 新前端两段：CST 无损 + HIR 翻译零缺口 ⇒ 该代码块可解析。
fn parses_with_new_frontend(src: &str) -> Result<(), String> {
    let cst = mora::syntax::parse_green(src);
    if cst.to_text() != src {
        return Err("CST 无损性失败（to_text 与源码不一致）".to_string());
    }
    let mut ids = NodeIdGen::new();
    parse_hir(src, &mut ids).map(|_hir| ()).map_err(|errors| {
        errors
            .iter()
            .map(|error| error.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    })
}

#[test]
fn spec_mora_blocks_are_censused_with_the_single_pipeline() {
    let blocks = spec_mora_blocks();
    eprintln!("spec 中 ```mora 代码块数: {}", blocks.len());
    assert!(
        !blocks.is_empty(),
        "从 spec 里一个 ```mora 块都没提取到 —— 提取逻辑坏了（不是 spec 变了）"
    );

    let mut bad = Vec::new();
    let mut inert = Vec::new();
    for (line, src) in &blocks {
        if is_inert_block(src) {
            inert.push(*line);
            continue;
        }
        if let Err(message) = parses_with_new_frontend(src) {
            let first = message.lines().next().unwrap_or("").to_string();
            bad.push(format!("spec 行 {line}: {first}"));
            eprintln!("  spec:{line} 不可解析 — {first}");
        }
    }
    eprintln!(
        "纯注释块（预期空程序，{inert:?}）；不可解析清单（{}/{}）：\n  {}",
        bad.len(),
        blocks.len(),
        bad.join("\n  ")
    );
}

#[test]
fn inert_blocks_are_classified_not_reported_as_broken() {
    let blocks = spec_mora_blocks();
    assert!(!blocks.is_empty(), "spec 代码块提取失败");
    // 反向对照：真代码块绝不能判成 inert（否则 is_inert_block 一坏，
    // 全部坏块都会从普查清单里静默消失）。
    assert!(!is_inert_block("let x = 1\n"));
    assert!(!is_inert_block("-- 注释\nlet x = 1\n"));
    assert!(is_inert_block("-- 只有注释\n"));
    assert!(is_inert_block("\n\n"));
}
