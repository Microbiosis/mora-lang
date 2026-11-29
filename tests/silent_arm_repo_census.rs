//! v0.104.6 D381 —— 全仓 **`_ => {}` 静默兜底**普查（v0.113.0 架构下重写）
//!
//! D380 在 `main.rs` 找到 flag 解析的静默兜底，并总结「普查要跨层」。
//! 本文件把普查推到全仓，回答一个具体问题：
//! **`_ => {}` 里有多少是真正「用户输入非法 ⇒ 静默无效果」的？**
//!
//! ## 类别不变，判据换成「按路径扫描」
//!
//! | 类别 | 性质 |
//! |---|---|
//! | **CLI flag 解析**（`main.rs`）| ⚠️ **用户可达**，D380 已钉 |
//! | **中途检查**（match 失败就 `continue` 往下走）| ✅ 安全 |
//! | **最终兜底**（分派失败处）| ✅ **必须明确报错** |
//!
//! 旧判据写死了 10 个文件路径（`dispatch.rs` / `typeck/hm/infer.rs` /
//! `mir/control/lower.rs` / `旧前端/emit.rs` 等）。v0.113.0 单一切换阶段删除了
//! 旧栈（旧解析器目录与 witness 管线），这些路径已不存在 —— 固定清单会把
//! 「文件被移动」误报成普查失败。故改为**递归扫描当前 `src/`**：
//! 文件数下界证明扫描真的覆盖到代码，总数区间防止静默兜底大规模增长。
//!
//! ## 判据形态：**钉住「哪几处真危险」**，而不是逐个数字
//!
//! - 源码层：`main.rs` 的 `_ => {}` **恰好 1 处**（`--version`/`--help` 预扫描）
//! - 源码层：`runtime/vm/builtins.rs` 的最终兜底**含 `Err(`**
//! - 行为层：错拼 flag 静默回落（D380 的结论仍然成立）

/// 统计某文件里**独立成行的** `_ => {}` 数量。
fn count_silent_arms(src: &str) -> usize {
    src.lines()
        .map(str::trim)
        .filter(|l| *l == "_ => {}" || *l == "_ => {},")
        .count()
}

fn read(rel: &str) -> String {
    // ⚠ `CARGO_MANIFEST_DIR` **没有**尾部分隔符，直接拼接会得到
    // `D:\Github\mora-langsrc/main.rs`。首版就这么写 ⇒ 三条源码断言
    // 全部 panic 在「读源文件」上，而行为层的两条照常通过。
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读 {} 失败: {e}", p.display()))
}

/// **全仓兜底总数**：钉住普查规模，防止「悄悄新增了一堆」。
///
/// 改为递归扫描当前 `src/`（旧栈删除后固定文件清单已失效）：
/// - 文件数下界证明扫描真的覆盖到代码，而不是扫到 0 个静默通过；
/// - 总数区间只防「大规模新增」，不逐文件钉数字 —— 路径迁移不再误报。
#[test]
fn d381_repo_wide_silent_arm_census() {
    let src_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (files, total) = count_silent_arms_in_tree(&src_root);
    eprintln!("D381 全仓 `_ => {{}}` 静默兜底普查：{total} 处 / {files} 个文件");
    assert!(
        files >= 20,
        "src/ 中带 `_ => {{}}` 的文件数 {files} 过低 —— 扫描是否失效或代码被搬走？"
    );
    assert!(
        total >= 40,
        "全仓 `_ => {{}}` 兜底数 {total} 过低 —— 扫描是否失效？（当前基线约 90 处）"
    );
    assert!(
        total <= 200,
        "全仓 `_ => {{}}` 兜底数 {total} 超过上限 200 —— \
         新增了大量静默兜底，必须重新普查并分类（中途检查 / 最终兜底 / 解析层）"
    );
}

/// 递归统计 `dir` 下全部 `.rs` 中独立成行的 `_ => {}` / `_ => {},`。
fn count_silent_arms_in_tree(dir: &std::path::Path) -> (usize, usize) {
    let mut files = 0usize;
    let mut total = 0usize;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                let Ok(src) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let count = count_silent_arms(&src);
                if count > 0 {
                    files += 1;
                    total += count;
                }
            }
        }
    }
    (files, total)
}

/// **`main.rs` 只剩 1 处**（`--version`/`--help` 预扫描）。
#[test]
fn d381_only_the_help_prescan_keeps_its_silent_arm() {
    let main = read("src/main.rs");
    assert_eq!(
        count_silent_arms(&main),
        1,
        "`main.rs` 应只剩 1 处 `_ => {{}}`（`--version`/`--help` 预扫描）; 实得 {}",
        count_silent_arms(&main)
    );
    for flag in ["--version", "--help"] {
        assert!(main.contains(flag), "flag 解析区应仍含 `{flag}`");
    }
}

/// **函数分派的最终兜底**必须**明确报错**，不能静默。
#[test]
fn d381_call_dispatch_final_fallback_errors() {
    let b = read("src/runtime/vm/builtins.rs");
    let idx = b.find("Cannot call value of type {}").unwrap_or_else(|| {
        panic!("`runtime/vm/builtins.rs` 的最终兜底应报错 *Cannot call value of type*")
    });
    let window = &b[idx.saturating_sub(80)..idx];
    assert!(
        window.contains("return Err("),
        "最终兜底必须**返回 Err**（而不是 `_ => {{}}`）; 实得: {window}"
    );
}
