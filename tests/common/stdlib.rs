#![allow(dead_code)]

//! 库体系门禁共用件：清单加载 + 仓库侧事实 + 声明/常量判定。：**清单完整性 + 字段校验政策 + 依赖方向 + 适配库版本矩阵**。
//!
//! 规范见 `docs/standard-library-tiers.md`。四条不可合并的轴：
//!
//! - `kind`（base / specialized / adapted）回答「谁属于哪一层、谁能依赖谁」；
//! - `stability`（experimental / stable）回答「现在敢承诺什么」，与 kind 正交；
//! - 字段校验政策回答「这个字段的值非法时，拒绝还是警告」；
//! - 身份（谁发的）由发布渠道决定。
//!
//! ## 字段校验政策（界线只有一条）
//!
//! **管理器要靠它做决定的字段 → 拒；只用来显示的 → 警告。**
//!
//! - 决策字段（非法一律拒绝）：`namespace` 命名空间冲突、`interface` 接口版本
//!   无法解析、`deps` 依赖范围语法错、`bridge` 桥接描述为空、`stability` 取值越界、
//!   适配库的版本矩阵缺失。
//! - 提示字段（非法只警告，警告后继续并在构建日志与 lockfile 里记 degraded）：
//!   `kind` 提示值越界、`platform` 目标平台写错、`license` 不是 SPDX。
//!
//! ## 发布到索引
//!
//! 全字段严格、缺一不可；**降级只对本地安装开放**——`publish: true` 的库必须字段
//! 齐全且未降级。
//!
//! ## kind 只是提示的代价
//!
//! 社区库可以把自己声明成 adapter 却被另一个 base 依赖，管理器**不报错**：kind 是
//! 社区侧的自述，只有提示效力。**官方库之间的反向依赖仍然严格校验**，放松只发生在
//! 官方这一侧之外（见 `reverse_dependency_severity`）。
//!
//! 唯一事实源是 `std/manifest.json`。门禁只校验**可机器判定**的部分；三问的第一问
//! （「删掉它程序就写不出来吗」）是设计判断，由清单里的 `why` 记录，不自动判定。

use mora::hir::node::{HirExpr, HirExprKind, HirStmt, HirStmtKind};
use mora::hir::{NodeIdGen, parse_hir};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

// ── 字段校验政策 ───────────────────────────────────────────────────────────

/// 字段值非法时的处置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// 管理器要靠它做决定 → 一律拒绝。
    Reject,
    /// 只用来显示 → 警告后继续，记 degraded。
    Warn,
}

/// 字段 → 处置。界线只有一条：**管理器要靠它做决定的字段，拒；只用来显示的，警告。**
pub fn field_severity(field: &str) -> Severity {
    match field {
        // 决策字段：管理器据此解析、解析依赖、决定承诺。
        "namespace" | "interface" | "deps" | "bridge" | "stability" | "publish" => Severity::Reject,
        // 适配库的版本矩阵：管理器据此判断「跟上没跟上」。
        "follows" | "supports" | "rejects" | "degrade" => Severity::Reject,
        // 提示字段：只影响显示与提示。
        "kind" | "platform" | "license" => Severity::Warn,
        _ => Severity::Reject,
    }
}

/// 反向依赖（基础库依赖特化/适配库）的处置。
///
/// **官方库之间严格校验**；只要有一侧在官方之外，就只剩提示效力——社区库可以把自己
/// 声明成 adapter 却被 base 依赖，管理器不报错。
pub fn reverse_dependency_severity(importer_official: bool, imported_official: bool) -> Severity {
    if importer_official && imported_official {
        Severity::Reject
    } else {
        Severity::Warn
    }
}

/// 索引发布要求的字段：全字段严格、缺一不可。
pub const REQUIRED_FIELDS: &[&str] = &[
    "id",
    "kind",
    "stability",
    "since",
    "modules",
    "why",
    "namespace",
    "interface",
    "deps",
    "bridge",
    "platform",
    "license",
    "publish",
];

/// 提示字段的合法取值集合。
pub const KINDS: &[&str] = &["base", "specialized", "adapted"];
pub const STABILITIES: &[&str] = &["experimental", "stable"];
/// 官方库默认**全平台**（`all`）；只有某个库确实做不到跨平台时才收窄。
pub const PLATFORMS: &[&str] = &[
    "all",
    "linux",
    "macos",
    "windows",
    "linux-aarch64",
    "linux-x86_64",
    "macos-aarch64",
    "macos-x86_64",
    "windows-aarch64",
    "windows-x86_64",
];
/// 内置 SPDX 名单（完整 SPDX 清单过长，只内置常用项；不在名单内只警告）。
pub const SPDX_IDS: &[&str] = &[
    "0BSD",
    "Apache-2.0",
    "AGPL-3.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "CC0-1.0",
    "GPL-2.0",
    "GPL-3.0",
    "ISC",
    "LGPL-2.1",
    "LGPL-3.0",
    "MIT",
    "MPL-2.0",
    "Unlicense",
    "Zlib",
];

// ── 版本与依赖范围 ─────────────────────────────────────────────────────────

/// 接口版本：`MAJOR.MINOR`。
pub fn parse_interface(text: &str) -> Option<(u32, u32)> {
    let (major, minor) = text.split_once('.')?;
    let major: u32 = major.parse().ok()?;
    let minor: u32 = minor.parse().ok()?;
    Some((major, minor))
}

/// 拆出比较符与其余部分（`>=` `<=` `>` `<` `=`）。
fn split_comparator(token: &str) -> Option<(&'static str, &str)> {
    if let Some(rest) = token.strip_prefix(">=") {
        Some((">=", rest))
    } else if let Some(rest) = token.strip_prefix("<=") {
        Some(("<=", rest))
    } else if let Some(rest) = token.strip_prefix('>') {
        Some((">", rest))
    } else if let Some(rest) = token.strip_prefix('<') {
        Some(("<", rest))
    } else if let Some(rest) = token.strip_prefix('=') {
        Some(("=", rest))
    } else {
        None
    }
}

/// 依赖范围：`*` 或若干以空格分隔的比较符（`>=` `>` `<=` `<` `=`）+ 版本。
pub fn parse_range(text: &str) -> Option<Vec<(&'static str, (u32, u32))>> {
    let text = text.trim();
    if text == "*" {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for token in text.split_whitespace() {
        let (op, rest) = split_comparator(token)?;
        out.push((op, parse_interface(rest)?));
    }
    if out.is_empty() {
        return None;
    }
    Some(out)
}

/// 版本是否落在范围内。
pub fn range_satisfies(range: &[(&'static str, (u32, u32))], version: (u32, u32)) -> bool {
    range.iter().all(|(op, bound)| match *op {
        ">=" => version >= *bound,
        ">" => version > *bound,
        "<=" => version <= *bound,
        "<" => version < *bound,
        "=" => version == *bound,
        _ => false,
    })
}

// ── 清单读取 ───────────────────────────────────────────────────────────────

/// 一个库在清单里的登记项。
#[derive(Clone, Debug)]
pub struct Library {
    pub id: String,
    pub namespace: String,
    pub kind: String,
    pub stability: String,
    pub platform: String,
    pub adapted_fields_ok: bool,
    pub interface: String,
    pub modules: Vec<String>,
    pub deps: BTreeMap<String, String>,
    pub publish: bool,
    /// 索引发布要求的字段里缺席的（发布即缺一不可）。
    pub missing: Vec<String>,
    /// 提示字段违规（只警告）。
    pub degraded: Vec<String>,
    /// 决策字段违规（拒绝）。
    pub rejected: Vec<String>,
    /// 符合性：所声明遵循的规范版本。
    pub conformance_spec: String,
    /// 符合性：需评审条款的签署记录（评审者, 日期）。
    pub conformance_review: Option<(String, String)>,
    /// 符合性：对「必须」条款的例外登记（条款号, 理由, 到期时间）。
    pub conformance_exceptions: Vec<(String, String, String)>,
}

pub fn load_manifest() -> (BTreeMap<String, (String, String)>, Vec<Library>) {
    let path = manifest_dir().join("std").join("manifest.json");
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("读不到 std/manifest.json: {e}"));
    let root = mora::common::json::parse(&text).expect("std/manifest.json 必须是合法 JSON");
    let libs = root
        .get("libraries")
        .and_then(|v| v.as_array())
        .expect("std/manifest.json 需要 libraries 数组");

    let mut by_spec: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut by_id: BTreeMap<String, String> = BTreeMap::new(); // id → interface
    let mut out = Vec::new();
    for lib in libs {
        let obj = lib.as_object().expect("library 必须是对象");
        let id = obj
            .get("id")
            .and_then(|v| v.as_str())
            .expect("library 需要 id")
            .to_string();
        let kind = obj
            .get("kind")
            .and_then(|v| v.as_str())
            .expect("library 需要 kind")
            .to_string();
        let stability = obj
            .get("stability")
            .and_then(|v| v.as_str())
            .expect("library 需要 stability")
            .to_string();
        let namespace = obj
            .get("namespace")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let interface = obj
            .get("interface")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let modules: Vec<String> = obj
            .get("modules")
            .and_then(|v| v.as_array())
            .expect("library 需要 modules 数组")
            .iter()
            .map(|m| m.as_str().expect("module 必须是字符串").to_string())
            .collect();
        let mut deps = BTreeMap::new();
        if let Some(obj_map) = obj.get("deps").and_then(|v| v.as_object()) {
            for (k, v) in obj_map {
                deps.insert(k.clone(), v.as_str().unwrap_or_default().to_string());
            }
        }
        let publish = matches!(
            obj.get("publish"),
            Some(mora::common::json::JsonValue::Bool(true))
        );
        let adapted_fields_ok = ["follows", "supports", "rejects", "degrade"]
            .iter()
            .all(|f| obj.get(*f).is_some());

        // ── 字段校验：决策字段非法 → 拒绝；提示字段非法 → 警告 + degraded ──
        let mut rejected = Vec::new();
        let mut degraded = Vec::new();

        // 决策字段：命名空间冲突（唯一性在库之间查）。
        if namespace.is_empty() {
            rejected.push(format!("库 {id} 缺少 namespace"));
        }
        // 决策字段：接口版本无法解析。
        if parse_interface(&interface).is_none() {
            rejected.push(format!("库 {id} 的 interface 无法解析: {interface}"));
        }
        // 决策字段：桥接描述为空。
        let bridge = obj.get("bridge").and_then(|v| v.as_str()).unwrap_or("");
        if bridge.trim().is_empty() {
            rejected.push(format!("库 {id} 的 bridge 描述为空"));
        }
        // 决策字段：stability 取值越界。
        if !STABILITIES.contains(&stability.as_str()) {
            rejected.push(format!("库 {id} 的 stability 越界: {stability}"));
        }
        // 提示字段：kind 提示值越界。
        if !KINDS.contains(&kind.as_str()) {
            degraded.push(format!("库 {id} 的 kind 提示值越界: {kind}"));
        }
        // 提示字段：目标平台写错 —— 警告后继续，并**按全平台回落**（官方默认）。
        let platform = obj.get("platform").and_then(|v| v.as_str()).unwrap_or("");
        if !PLATFORMS.contains(&platform) {
            degraded.push(format!(
                "库 {id} 的 platform 写错: {platform}（按全平台回落）"
            ));
        }
        // 决策字段：**只有适配库**的 platform 才可能收窄。
        //
        // 基础库与特化库均承诺全平台行为一致（无论是随编译器发版的跨平台宿主内建还是纯 Mora 模块），
        // 必须全平台；适配库跟随外部规范/二进制格式/驱动 ABI，外部侧本身可能有平台差异，故允许收窄。
        let effective_platform = if PLATFORMS.contains(&platform) {
            platform
        } else {
            "all"
        };
        if kind != "adapted" && effective_platform != "all" {
            rejected.push(format!(
                "{kind} 库 {id} 承诺全平台一致，platform 不得收窄（当前 {effective_platform}）；\
                 只有适配库可以收窄"
            ));
        }
        // 提示字段：许可证不是 SPDX。
        let license = obj.get("license").and_then(|v| v.as_str()).unwrap_or("");
        if !SPDX_IDS.contains(&license) {
            degraded.push(format!("库 {id} 的 license 不是 SPDX 标识: {license}"));
        }
        // 决策字段：适配库必须自备版本矩阵。
        if kind == "adapted" && !adapted_fields_ok {
            rejected.push(format!(
                "适配库 {id} 缺少版本矩阵字段（follows/supports/rejects/degrade 缺一不可）"
            ));
        }

        // 索引发布：全字段严格、缺一不可。
        let missing: Vec<String> = REQUIRED_FIELDS
            .iter()
            .filter(|f| !obj.contains_key(**f))
            .map(|f| f.to_string())
            .collect();

        by_id.insert(id.clone(), interface.clone());
        for spec in &modules {
            by_spec.insert(spec.clone(), (kind.clone(), id.clone()));
        }
        // 符合性块：规范版本 + 需评审条款的签署 + 例外登记。
        let conformance = obj.get("conformance").and_then(|v| v.as_object());
        let conformance_spec = conformance
            .and_then(|c| c.get("spec"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let conformance_review = conformance.and_then(|c| c.get("review")).and_then(|r| {
            let by = r.get("by").and_then(|v| v.as_str())?;
            let at = r.get("at").and_then(|v| v.as_str())?;
            Some((by.to_string(), at.to_string()))
        });
        let conformance_exceptions: Vec<(String, String, String)> = conformance
            .and_then(|c| c.get("exceptions"))
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| {
                        let o = i.as_object()?;
                        let clause = o.get("clause")?.as_str()?.to_string();
                        let reason = o.get("reason")?.as_str()?.to_string();
                        let expires = o.get("expires")?.as_str()?.to_string();
                        Some((clause, reason, expires))
                    })
                    .collect()
            })
            .unwrap_or_default();

        out.push(Library {
            id,
            namespace,
            kind: kind.clone(),
            stability: stability.clone(),
            platform: platform.to_string(),
            adapted_fields_ok,
            interface,
            modules,
            deps,
            publish,
            missing,
            degraded,
            rejected,
            conformance_spec,
            conformance_review,
            conformance_exceptions,
        });
    }
    (by_spec, out)
}

// ── 仓库侧事实 ─────────────────────────────────────────────────────────────

/// 磁盘上真实存在的纯 Mora 标准库模块（spec 形式，如 `std/nn/gguf`）。
pub fn std_modules_on_disk() -> BTreeSet<String> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeSet<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("mora") {
                let rel = path.strip_prefix(root).unwrap_or(&path);
                let mut spec = rel.to_string_lossy().replace('\\', "/");
                spec.truncate(spec.len().saturating_sub(".mora".len()));
                out.insert(format!("std/{spec}"));
            }
        }
    }
    let root = manifest_dir().join("std");
    let mut out = BTreeSet::new();
    walk(&root, &root, &mut out);
    out
}

/// 模块源码里的 v2 `mod "..."` / `use "..."` 依赖列表。
pub fn imports_of(spec: &str) -> Vec<String> {
    let rel = spec.strip_prefix("std/").unwrap_or(spec);
    let path = manifest_dir().join("std").join(format!("{rel}.mora"));
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let mut ids = NodeIdGen::new();
    let program = parse_hir(&text, &mut ids)
        .unwrap_or_else(|errors| panic!("parse {spec} for dependency scan: {errors:?}"));
    program
        .stmts
        .iter()
        .filter_map(|stmt| match &stmt.kind {
            HirStmtKind::Module(path) | HirStmtKind::Use(path) => Some(path.clone()),
            _ => None,
        })
        .collect()
}

// ── 声明/常量判定（库的顶层规则）──

/// 表达式是否是**编译期常量**（字面量，或元素全是常量的列表/字典/元组）。
///
/// 导出的常量必须是编译期常量：否则它的值要在 import 时求出来，库就有副作用了。
pub fn is_compile_time_constant(expr: &HirExpr) -> bool {
    match &expr.kind {
        HirExprKind::Literal(_) => true,
        HirExprKind::List(items) | HirExprKind::Tuple(items) => {
            items.iter().all(is_compile_time_constant)
        }
        HirExprKind::Dict(items) => items
            .iter()
            .all(|(k, v)| is_compile_time_constant(k) && is_compile_time_constant(v)),
        _ => false,
    }
}

/// 顶层项是否属于「声明或导出的常量」（库顶层只允许这些）。
pub fn is_declaration(stmt: &HirStmt) -> bool {
    match &stmt.kind {
        HirStmtKind::FnDef { .. }
        | HirStmtKind::TypeAlias { .. }
        | HirStmtKind::EnumDef { .. }
        | HirStmtKind::StructDef { .. }
        | HirStmtKind::TraitDef { .. }
        | HirStmtKind::ImplDef { .. }
        | HirStmtKind::KernelDef { .. }
        | HirStmtKind::Module(_)
        | HirStmtKind::Use(_)
        | HirStmtKind::MacroDef { .. }
        | HirStmtKind::EffectSig { .. } => true,
        // `export` 包着的必须本身也是声明，或是**导出的常量**（编译期常量）。
        HirStmtKind::Public { decl, .. } => {
            is_declaration(decl)
                || match &decl.kind {
                    HirStmtKind::Let { value, .. } => {
                        value.as_ref().is_some_and(is_compile_time_constant)
                    }
                    _ => false,
                }
        }
        _ => false,
    }
}

/// `std/` 下的全部 `.mora` 库文件（按路径排序，报告稳定）。
pub fn std_library_files(dir: &Path, out: &mut Vec<PathBuf>) {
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
