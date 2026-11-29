//! Stage B / B3-3 验收：跨模块同名名义类型必须是**类型错误**，不能被合并静默覆盖。

use std::process::Command;

use mora::test_support::TempDir;

fn write_module(dir: &std::path::Path, name: &str, source: &str) {
    std::fs::write(dir.join(name), source).expect("写模块");
}

#[test]
fn duplicate_struct_across_modules_is_rejected() {
    let dir = TempDir::new("b3_dup_nominal");
    let root = dir.path();
    // 两个模块各自导出同名 struct P —— 合并时旧实现是 HashMap::extend（后者静默覆盖）。
    write_module(root, "mod_a.mora", "export struct P\nx: int\nend\n");
    write_module(root, "mod_b.mora", "export struct P\ny: string\nend\n");
    write_module(
        root,
        "main.mora",
        "import \"mod_a.mora\"\nimport \"mod_b.mora\"\nlet q = P(x = 1)\n",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["--check", "main.mora"])
        .current_dir(root)
        .output()
        .expect("跑 mora --check");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let combined = format!("{stdout}{stderr}");
    assert!(
        !output.status.success(),
        "跨模块同名 struct 必须报错，实际通过:\n{combined}"
    );
    assert!(
        combined.contains('P'),
        "错误信息应点名冲突的类型:\n{combined}"
    );
}

#[test]
fn distinct_structs_across_modules_are_accepted() {
    let dir = TempDir::new("b3_dup_ok");
    let root = dir.path();
    write_module(root, "mod_a.mora", "export struct P\nx: int\nend\n");
    write_module(root, "mod_b.mora", "export struct Q\ny: string\nend\n");
    write_module(
        root,
        "main.mora",
        "import \"mod_a.mora\"\nimport \"mod_b.mora\"\nlet p = P(x = 1)\nlet q = Q(y = \"s\")\n",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["--check", "main.mora"])
        .current_dir(root)
        .output()
        .expect("跑 mora --check");
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "不同名结构体不应冲突:\n{combined}");
}

#[test]
fn nested_import_nominal_conflict_is_reported() {
    let dir = TempDir::new("b3_nested_dup_nominal");
    let root = dir.path();
    // b 导出 P；a 自己声明 P 又 import b；main 只 import a。
    // 冲突发生在 a 的内部合并（自身声明 vs 嵌套 import），旧实现会在此丢记录。
    write_module(root, "mod_b.mora", "export struct P\ny: string\nend\n");
    write_module(
        root,
        "mod_a.mora",
        "import \"mod_b.mora\"\nexport struct P\nx: int\nend\n",
    );
    write_module(
        root,
        "main.mora",
        "import \"mod_a.mora\"\nlet q = P(x = 1)\n",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_mora"))
        .args(["--check", "main.mora"])
        .current_dir(root)
        .output()
        .expect("跑 mora --check");
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success(),
        "嵌套 import 的同名 struct 必须报错，实际通过:\n{combined}"
    );
    assert!(
        combined.contains('P'),
        "错误信息应点名冲突类型:\n{combined}"
    );
}
