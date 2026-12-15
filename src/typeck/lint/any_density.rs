//! Auditable dynamic-type census and per-module density policy.
//!
//! The census scans Rust source text, not inferred runtime values. Its embedded
//! ledger is deliberately exact: a changed line, snippet, or occurrence count
//! requires an explicit review instead of being accepted as baseline drift.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use crate::common::diagnostic::{Diagnostic, Severity};
use crate::common::ids::SourceId;
use crate::common::json::{self, JsonValue};
use crate::common::span::SourceSpan;
use crate::common::types::{DeviceType, ShapeType, Type, TypeHint};
use crate::hir::{
    HirCallee, HirChildRef, HirExpr, HirExprKind, HirParam, HirProgram, HirSpawnTarget, HirStmt,
    HirStmtKind,
};

const TYPE_ANY_OCCURRENCE: &str = concat!("Type", "::", "Any");
const ANY_TENSOR_OCCURRENCE: &str = concat!("Type", "::", "any_tensor()");
const DEVICE_ANY_OCCURRENCE: &str = concat!("DeviceType", "::", "Any");
const LEDGER_JSON: &str = include_str!("any_census.json");
const DEFAULT_DENSITY_MAX: usize = 32;

/// Structured failure from census, ledger, or density-policy validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnyLintError {
    message: String,
}

impl AnyLintError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for AnyLintError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for AnyLintError {}

impl From<String> for AnyLintError {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}

impl From<&str> for AnyLintError {
    fn from(message: &str) -> Self {
        Self::new(message)
    }
}

/// Reviewed meaning of one dynamic-type source occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnyClassification {
    /// The occurrence implements an intentional dynamic interoperability boundary.
    ExplicitContract,
    /// The occurrence records a fallback or missing precision that remains open.
    RuleGap,
}

impl AnyClassification {
    fn parse(value: &str) -> Result<Self, AnyLintError> {
        match value {
            "explicit_contract" => Ok(Self::ExplicitContract),
            "rule_gap" => Ok(Self::RuleGap),
            _ => Err(AnyLintError::from(format!(
                "unknown any classification {value:?}"
            ))),
        }
    }
}

/// Source constructor that introduces a dynamic type or device component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnyConstructor {
    TypeAny,
    AnyTensor,
    DeviceAny,
}

impl AnyConstructor {
    fn parse(value: &str) -> Result<Self, AnyLintError> {
        match value {
            "type_any" => Ok(Self::TypeAny),
            "any_tensor" => Ok(Self::AnyTensor),
            "device_any" => Ok(Self::DeviceAny),
            _ => Err(AnyLintError::from(format!(
                "unknown any constructor {value:?}"
            ))),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::TypeAny => "type_any",
            Self::AnyTensor => "any_tensor",
            Self::DeviceAny => "device_any",
        }
    }
}

/// One literal dynamic-type occurrence in a repository-relative Rust source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnyOccurrence {
    pub path: String,
    pub line: usize,
    pub column: usize,
    pub snippet: String,
    pub constructor: AnyConstructor,
    pub classification: Option<AnyClassification>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerEntry {
    path: String,
    snippet: String,
    line: usize,
    count: usize,
    constructor: AnyConstructor,
    classification: AnyClassification,
    reason: String,
    baseline: bool,
}

type LedgerGroupKey = (String, usize, String, AnyConstructor);

impl LedgerEntry {
    fn key(&self) -> LedgerGroupKey {
        (
            self.path.clone(),
            self.line,
            self.snippet.clone(),
            self.constructor,
        )
    }
}

/// Reviewed source ledger, including the immutable clean-baseline census.
#[derive(Debug, Clone)]
pub struct AnyLedger {
    baseline_commit: String,
    baseline_occurrences: usize,
    baseline_files: usize,
    baseline_file_counts: BTreeMap<String, usize>,
    baseline_constructor_counts: BTreeMap<AnyConstructor, usize>,
    entries: Vec<LedgerEntry>,
}

impl AnyLedger {
    fn embedded() -> Self {
        Self::from_json(LEDGER_JSON).expect("embedded any census ledger must be valid")
    }

    pub fn from_json(source: &str) -> Result<Self, AnyLintError> {
        let root = json::parse(source)
            .map_err(|error| format!("parse any ledger: serialization error: {error}"))?;
        let object = json_object(&root, "any ledger")?;
        if json_usize(required(object, "schema_version")?, "schema_version")? != 2 {
            return Err(AnyLintError::from("unsupported any ledger schema_version"));
        }
        let baseline = json_object(required(object, "baseline")?, "baseline")?;
        let baseline_commit = json_string(required(baseline, "commit")?, "baseline.commit")?;
        if baseline_commit.trim().is_empty() {
            return Err(AnyLintError::from("baseline.commit must not be empty"));
        }
        let baseline_occurrences =
            json_usize(required(baseline, "occurrences")?, "baseline.occurrences")?;
        let baseline_files = json_usize(required(baseline, "files")?, "baseline.files")?;
        let file_counts = json_object(required(baseline, "file_counts")?, "baseline.file_counts")?;
        let mut baseline_file_counts = BTreeMap::new();
        for (path, value) in file_counts {
            validate_source_path(path)?;
            let count = json_usize(value, "baseline.file_counts value")?;
            if count == 0 {
                return Err(AnyLintError::from(format!(
                    "baseline file count for {path} must be positive"
                )));
            }
            baseline_file_counts.insert(path.clone(), count);
        }
        if baseline_file_counts.values().sum::<usize>() != baseline_occurrences {
            return Err(AnyLintError::from(
                "baseline occurrences do not match baseline file_counts",
            ));
        }
        if baseline_file_counts.len() != baseline_files {
            return Err(AnyLintError::from(
                "baseline files do not match baseline file_counts",
            ));
        }
        let constructor_values = json_object(
            required(baseline, "constructor_counts")?,
            "baseline.constructor_counts",
        )?;
        let mut baseline_constructor_counts = BTreeMap::new();
        for (name, value) in constructor_values {
            let constructor = AnyConstructor::parse(name)?;
            if baseline_constructor_counts
                .insert(
                    constructor,
                    json_usize(value, "baseline.constructor_counts value")?,
                )
                .is_some()
            {
                return Err(AnyLintError::from(format!(
                    "duplicate baseline constructor count for {name}"
                )));
            }
        }
        for constructor in [
            AnyConstructor::TypeAny,
            AnyConstructor::AnyTensor,
            AnyConstructor::DeviceAny,
        ] {
            if !baseline_constructor_counts.contains_key(&constructor) {
                return Err(AnyLintError::from(format!(
                    "missing baseline constructor count for {}",
                    constructor.as_str()
                )));
            }
        }
        if baseline_constructor_counts.values().sum::<usize>() != baseline_occurrences {
            return Err(AnyLintError::from(
                "baseline occurrences do not match baseline constructor_counts",
            ));
        }

        let values = json_array(required(object, "entries")?, "entries")?;
        let mut entries = Vec::with_capacity(values.len());
        let mut groups = BTreeSet::new();
        for (index, value) in values.iter().enumerate() {
            let entry =
                parse_ledger_entry(value).map_err(|error| format!("entry {index}: {error}"))?;
            if !groups.insert(entry.key()) {
                return Err(AnyLintError::from(format!(
                    "duplicate ledger group at {}:{}",
                    entry.path, entry.line
                )));
            }
            entries.push(entry);
        }
        Ok(Self {
            baseline_commit: baseline_commit.to_string(),
            baseline_occurrences,
            baseline_files,
            baseline_file_counts,
            baseline_constructor_counts,
            entries,
        })
    }

    fn groups(&self) -> BTreeMap<LedgerGroupKey, &LedgerEntry> {
        self.entries
            .iter()
            .map(|entry| (entry.key(), entry))
            .collect()
    }
}

/// Immutable clean-baseline metadata recorded by the reviewed ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnyBaseline {
    pub commit: String,
    pub occurrences: usize,
    pub files: usize,
    pub file_counts: BTreeMap<String, usize>,
    pub constructor_counts: BTreeMap<AnyConstructor, usize>,
}

/// Optional JSON inputs for one fail-closed dynamic-type policy audit.
#[derive(Debug, Clone, Default)]
pub struct AnyPolicyRequest<'a> {
    pub ledger_json: Option<&'a str>,
    pub density_json: Option<&'a str>,
}

/// Deterministic source census and density diagnostics from one policy audit.
#[derive(Debug, Clone)]
pub struct AnyCensus {
    pub occurrences: Vec<AnyOccurrence>,
    pub file_counts: BTreeMap<String, usize>,
    pub baseline: AnyBaseline,
    pub diagnostics: Vec<Diagnostic>,
    stale_ledger_groups: Vec<LedgerEntry>,
}

impl AnyCensus {
    /// Scan `<root>/src` (or `root` itself when it is already `src`).
    ///
    /// `None` selects the embedded reviewed ledger. The scan fails closed on
    /// unclassified source or stale ledger groups before returning a census.
    pub fn run(root: impl AsRef<Path>, ledger: Option<&AnyLedger>) -> Result<Self, AnyLintError> {
        let ledger = ledger.cloned().unwrap_or_else(AnyLedger::embedded);
        Self::scan_with_ledger(root, &ledger)
    }

    fn scan_with_ledger(root: impl AsRef<Path>, ledger: &AnyLedger) -> Result<Self, AnyLintError> {
        let root = root.as_ref();
        let (source_root, repository_root) = if root.file_name().is_some_and(|name| name == "src") {
            (
                root.to_path_buf(),
                root.parent()
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf(),
            )
        } else {
            (root.join("src"), root.to_path_buf())
        };
        let files = rust_sources(&source_root)?;
        let ledger_groups = ledger.groups();
        let mut actual_groups: BTreeMap<LedgerGroupKey, usize> = BTreeMap::new();
        let mut occurrences = Vec::new();
        let mut file_counts = BTreeMap::new();

        for path in files {
            let relative = path
                .strip_prefix(&repository_root)
                .map_err(|error| format!("census path {}: {error}", path.display()))?
                .to_string_lossy()
                .replace('\\', "/");
            let source = std::fs::read_to_string(&path)
                .map_err(|error| format!("read {}: {error}", path.display()))?;
            let mut count = 0usize;
            for (index, line) in source.lines().enumerate() {
                let snippet = line.trim().to_string();
                for (column, constructor) in any_constructors(line) {
                    let line_number = index + 1;
                    let key = (relative.clone(), line_number, snippet.clone(), constructor);
                    *actual_groups.entry(key.clone()).or_default() += 1;
                    let classification = ledger_groups.get(&key).map(|entry| entry.classification);
                    occurrences.push(AnyOccurrence {
                        path: relative.clone(),
                        line: line_number,
                        column: column + 1,
                        snippet: snippet.clone(),
                        constructor,
                        classification,
                    });
                    count += 1;
                }
            }
            if count > 0 {
                file_counts.insert(relative, count);
            }
        }
        occurrences.sort_by(|left, right| {
            (&left.path, left.line, left.column).cmp(&(&right.path, right.line, right.column))
        });
        let stale_ledger_groups = ledger_groups
            .iter()
            .filter(|(key, entry)| actual_groups.get(*key) != Some(&entry.count))
            .map(|(_, entry)| (*entry).clone())
            .collect();
        let census = Self {
            occurrences,
            file_counts,
            baseline: AnyBaseline {
                commit: ledger.baseline_commit.clone(),
                occurrences: ledger.baseline_occurrences,
                files: ledger.baseline_files,
                file_counts: ledger.baseline_file_counts.clone(),
                constructor_counts: ledger.baseline_constructor_counts.clone(),
            },
            diagnostics: Vec::new(),
            stale_ledger_groups,
        };
        census.audit()?;
        Ok(census)
    }

    /// Fail closed on both new unclassified source and stale reviewed entries.
    fn audit(&self) -> Result<(), AnyLintError> {
        let unclassified: Vec<&AnyOccurrence> = self
            .occurrences
            .iter()
            .filter(|occurrence| occurrence.classification.is_none())
            .collect();
        if !unclassified.is_empty() {
            let locations: Vec<String> = unclassified
                .iter()
                .map(|occurrence| format!("{}:{}", occurrence.path, occurrence.line))
                .collect();
            return Err(AnyLintError::from(format!(
                "unclassified dynamic-type occurrence(s): {}",
                locations.join(", ")
            )));
        }
        if !self.stale_ledger_groups.is_empty() {
            let locations: Vec<String> = self
                .stale_ledger_groups
                .iter()
                .map(|entry| format!("{}:{}", entry.path, entry.line))
                .collect();
            return Err(AnyLintError::from(format!(
                "stale any ledger group(s): {}",
                locations.join(", ")
            )));
        }
        Ok(())
    }

    pub fn lint(&self, config: &AnyDensityConfig) -> Vec<Diagnostic> {
        density_counts(&self.occurrences)
            .iter()
            .flat_map(|(path, count)| config.lint(path, *count))
            .collect()
    }
}

/// Deterministic per-module density limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnyDensityConfig {
    default_max: usize,
    module_limits: BTreeMap<String, usize>,
}

impl Default for AnyDensityConfig {
    fn default() -> Self {
        Self {
            default_max: DEFAULT_DENSITY_MAX,
            module_limits: BTreeMap::new(),
        }
    }
}

impl AnyDensityConfig {
    /// Load a per-module density policy from a UTF-8 JSON file.
    pub fn from_file(path: &Path) -> Result<Self, AnyLintError> {
        let source = std::fs::read_to_string(path).map_err(|error| {
            AnyLintError::from(format!("read density config '{}': {error}", path.display()))
        })?;
        Self::from_json(&source)
    }

    pub fn from_json(source: &str) -> Result<Self, AnyLintError> {
        let root = json::parse(source)
            .map_err(|error| format!("parse density config: serialization error: {error}"))?;
        let object = json_object(&root, "density config")?;
        if json_usize(required(object, "schema_version")?, "schema_version")? != 1 {
            return Err(AnyLintError::from(
                "unsupported density config schema_version",
            ));
        }
        let default_max = json_usize(required(object, "default_max")?, "default_max")?;
        let limits = json_object(required(object, "module_limits")?, "module_limits")?;
        let mut module_limits = BTreeMap::new();
        for (path, value) in limits {
            validate_repository_path(path)?;
            module_limits.insert(path.clone(), json_usize(value, "module limit")?);
        }
        Ok(Self {
            default_max,
            module_limits,
        })
    }

    fn limit_for(&self, path: &str) -> usize {
        self.module_limits
            .get(path)
            .copied()
            .unwrap_or(self.default_max)
    }

    /// Emit the stable density diagnostic for one module.
    pub fn lint(&self, path: &str, occurrences: usize) -> Vec<Diagnostic> {
        let limit = self.limit_for(path);
        if occurrences <= limit {
            return Vec::new();
        }
        vec![Diagnostic::new(
            "L3002",
            Severity::Warning,
            format!(
                "module '{path}' has {occurrences} dynamic-type occurrences, exceeding density limit {limit}"
            ),
            SourceSpan::new(SourceId::new(0), 0, 0),
        )]
    }
}

/// Count explicit dynamic-type nodes in every source type annotation of a HIR program.
///
/// Explicit dynamic markers are the source-level `any` type, bare `tensor` (the
/// dynamic tensor boundary), and explicit dynamic device annotations. Every type
/// hint attached to statements, declarations, and expressions is visited once by
/// the HIR structural walk.
pub(crate) fn count_hir_explicit_any(program: &HirProgram) -> usize {
    program
        .walk()
        .map(|node| match node {
            HirChildRef::Stmt(stmt) => count_stmt_any(stmt),
            HirChildRef::Expr(expr) => count_expr_any(expr),
        })
        .sum()
}

/// Apply the per-module `any` density policy to one HIR module.
pub(crate) fn lint_hir_any_density(
    module_path: &str,
    program: &HirProgram,
    config: &AnyDensityConfig,
) -> Vec<Diagnostic> {
    config.lint(module_path, count_hir_explicit_any(program))
}

fn count_stmt_any(stmt: &HirStmt) -> usize {
    match &stmt.kind {
        HirStmtKind::Let { type_hint, .. } => type_hint.as_ref().map_or(0, count_hint_any),
        HirStmtKind::FnDef {
            params,
            return_type,
            ..
        } => count_params_any(params) + return_type.as_ref().map_or(0, count_hint_any),
        HirStmtKind::TypeAlias { target, .. } => count_hint_any(target),
        HirStmtKind::EnumDef { variants, .. } => variants
            .iter()
            .flat_map(|variant| &variant.payload_types)
            .map(count_hint_any)
            .sum(),
        HirStmtKind::StructDef { fields, .. } => fields
            .iter()
            .map(|field| count_hint_any(&field.type_hint))
            .sum(),
        HirStmtKind::TraitDef { methods, .. } => methods
            .iter()
            .map(|method| {
                count_params_any(&method.params)
                    + method.return_type.as_ref().map_or(0, count_hint_any)
            })
            .sum(),
        HirStmtKind::ImplDef {
            trait_generics,
            target_generics,
            methods,
            ..
        } => {
            trait_generics.iter().map(count_hint_any).sum::<usize>()
                + target_generics.iter().map(count_hint_any).sum::<usize>()
                + methods
                    .iter()
                    .map(|method| {
                        count_params_any(&method.params)
                            + method.return_type.as_ref().map_or(0, count_hint_any)
                    })
                    .sum::<usize>()
        }
        HirStmtKind::EffectSig { params, result, .. } => {
            params.iter().map(count_hint_any).sum::<usize>()
                + result.as_ref().map_or(0, count_hint_any)
        }
        _ => 0,
    }
}

fn count_expr_any(expr: &HirExpr) -> usize {
    match &expr.kind {
        HirExprKind::Call { callee, .. } => count_callee_any(callee),
        HirExprKind::Spawn { target } => match target {
            HirSpawnTarget::Call { callee, .. } => count_callee_any(callee),
            HirSpawnTarget::MethodCall { .. } | HirSpawnTarget::Expr(_) => 0,
        },
        HirExprKind::Closure { params, .. } => count_params_any(params),
        HirExprKind::Unpack { bindings, .. } => bindings
            .iter()
            .map(|binding| count_hint_any(&binding.target_type))
            .sum(),
        HirExprKind::DynTrait { generics, .. } => generics.iter().map(count_hint_any).sum(),
        HirExprKind::NumericCast { target, .. } => count_hint_any(target),
        _ => 0,
    }
}

fn count_callee_any(callee: &HirCallee) -> usize {
    match callee {
        HirCallee::GenericName { type_args, .. } => type_args.iter().map(count_hint_any).sum(),
        _ => 0,
    }
}

fn count_params_any(params: &[HirParam]) -> usize {
    params
        .iter()
        .map(|param| param.type_hint.as_ref().map_or(0, count_hint_any))
        .sum()
}

fn count_hint_any(hint: &TypeHint) -> usize {
    count_type_any(&hint.0)
}

fn count_type_any(ty: &Type) -> usize {
    match ty {
        Type::Any => 1,
        Type::Tensor {
            dtype,
            shape,
            device,
        } => {
            if matches!(**dtype, Type::Any)
                && matches!(shape, ShapeType::Unranked(None))
                && matches!(device, DeviceType::Any)
            {
                1
            } else {
                count_type_any(dtype) + count_device_any(device)
            }
        }
        Type::List(inner) | Type::Channel(inner) | Type::TaskHandle(inner) => count_type_any(inner),
        Type::Dict(key, value) | Type::Result_(key, value) => {
            count_type_any(key) + count_type_any(value)
        }
        Type::Tuple(items) => items.iter().map(|item| count_type_any(item)).sum(),
        Type::Union(items) => items.iter().map(count_type_any).sum(),
        Type::Cons(head, tail) => count_type_any(head) + count_type_any(tail),
        Type::Arrow(input, output, _) => count_type_any(input) + count_type_any(output),
        Type::ForAll(_, inner) => count_type_any(inner),
        Type::Trait { generics, .. } | Type::TraitObject { generics, .. } => {
            generics.iter().map(count_type_any).sum()
        }
        Type::Concrete {
            generics, traits, ..
        } => {
            generics.iter().map(count_type_any).sum::<usize>()
                + traits.iter().map(count_type_any).sum::<usize>()
        }
        _ => 0,
    }
}

fn count_device_any(device: &DeviceType) -> usize {
    usize::from(matches!(device, DeviceType::Any))
}

fn density_counts(occurrences: &[AnyOccurrence]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for occurrence in occurrences {
        if occurrence.classification == Some(AnyClassification::RuleGap)
            && !is_comment_snippet(&occurrence.snippet)
        {
            *counts.entry(occurrence.path.clone()).or_default() += 1;
        }
    }
    counts
}

fn any_constructors(line: &str) -> Vec<(usize, AnyConstructor)> {
    let mut matches: Vec<(usize, usize, AnyConstructor)> = Vec::new();
    for (constructor, token) in [
        (AnyConstructor::DeviceAny, DEVICE_ANY_OCCURRENCE),
        (AnyConstructor::AnyTensor, ANY_TENSOR_OCCURRENCE),
        (AnyConstructor::TypeAny, TYPE_ANY_OCCURRENCE),
    ] {
        for (column, _) in line.match_indices(token) {
            let end = column + token.len();
            if matches
                .iter()
                .any(|(start, existing_end, _)| column < *existing_end && end > *start)
            {
                continue;
            }
            matches.push((column, end, constructor));
        }
    }
    matches.sort_by_key(|(column, _, _)| *column);
    matches
        .into_iter()
        .map(|(column, _, constructor)| (column, constructor))
        .collect()
}

fn rust_sources(root: &Path) -> Result<Vec<PathBuf>, AnyLintError> {
    let mut files = Vec::new();
    let mut directories = vec![root.to_path_buf()];
    while let Some(directory) = directories.pop() {
        let entries = std::fs::read_dir(&directory)
            .map_err(|error| format!("read {}: {error}", directory.display()))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("read {}: {error}", directory.display()))?;
            let path = entry.path();
            let file_type = entry
                .file_type()
                .map_err(|error| format!("inspect {}: {error}", path.display()))?;
            if file_type.is_dir() {
                directories.push(path);
            } else if file_type.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

fn parse_ledger_entry(value: &JsonValue) -> Result<LedgerEntry, AnyLintError> {
    let object = json_object(value, "ledger entry")?;
    let path = json_string(required(object, "path")?, "entry.path")?;
    validate_source_path(path)?;
    let constructor = AnyConstructor::parse(json_string(
        required(object, "constructor")?,
        "entry.constructor",
    )?)?;
    let snippet = json_string(required(object, "snippet")?, "entry.snippet")?;
    if snippet.is_empty() {
        return Err(AnyLintError::from("entry.snippet must not be empty"));
    }
    let line = json_usize(required(object, "line")?, "entry.line")?;
    if line == 0 {
        return Err(AnyLintError::from("entry.line must be one-based"));
    }
    let count = json_usize(required(object, "count")?, "entry.count")?;
    if count == 0 {
        return Err(AnyLintError::from("entry.count must be positive"));
    }
    let classification = AnyClassification::parse(json_string(
        required(object, "classification")?,
        "entry.classification",
    )?)?;
    let reason = json_string(required(object, "reason")?, "entry.reason")?;
    if reason.trim().is_empty() {
        return Err(AnyLintError::from("entry.reason must not be empty"));
    }
    let baseline = match object.get("baseline") {
        None => false,
        Some(value) => match value {
            JsonValue::Bool(value) => *value,
            _ => return Err(AnyLintError::from("entry.baseline must be a boolean")),
        },
    };
    Ok(LedgerEntry {
        path: path.to_string(),
        snippet: snippet.to_string(),
        line,
        count,
        constructor,
        classification,
        reason: reason.to_string(),
        baseline,
    })
}

fn json_object<'a>(
    value: &'a JsonValue,
    context: &str,
) -> Result<&'a BTreeMap<String, JsonValue>, AnyLintError> {
    value
        .as_object()
        .ok_or_else(|| AnyLintError::from(format!("{context} must be an object")))
}

fn json_array<'a>(value: &'a JsonValue, context: &str) -> Result<&'a Vec<JsonValue>, AnyLintError> {
    value
        .as_array()
        .ok_or_else(|| AnyLintError::from(format!("{context} must be an array")))
}

fn json_string<'a>(value: &'a JsonValue, context: &str) -> Result<&'a str, AnyLintError> {
    value
        .as_str()
        .ok_or_else(|| AnyLintError::from(format!("{context} must be a string")))
}

fn json_usize(value: &JsonValue, context: &str) -> Result<usize, AnyLintError> {
    let JsonValue::Number(number) = value else {
        return Err(AnyLintError::from(format!(
            "{context} must be a nonnegative integer"
        )));
    };
    if !number.is_finite() || number.fract() != 0.0 || *number < 0.0 || *number > usize::MAX as f64
    {
        return Err(AnyLintError::from(format!(
            "{context} must be a nonnegative integer"
        )));
    }
    Ok(*number as usize)
}

fn required<'a>(
    object: &'a BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<&'a JsonValue, AnyLintError> {
    object
        .get(key)
        .ok_or_else(|| AnyLintError::from(format!("missing required field {key:?}")))
}

fn is_comment_snippet(snippet: &str) -> bool {
    snippet.starts_with("//") || snippet.starts_with("/*") || snippet.starts_with('*')
}

fn validate_source_path(path: &str) -> Result<(), AnyLintError> {
    validate_repository_path(path)?;
    if !path.starts_with("src/") || !path.ends_with(".rs") {
        return Err(AnyLintError::from(format!(
            "source path must be a repository-relative src/*.rs path: {path:?}"
        )));
    }
    Ok(())
}

fn validate_repository_path(path: &str) -> Result<(), AnyLintError> {
    let invalid = path.is_empty()
        || path.contains('\\')
        || Path::new(path).is_absolute()
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        || path
            .split('/')
            .next()
            .is_some_and(|first| first.ends_with(':'));
    if invalid {
        return Err(AnyLintError::from(format!(
            "path must be repository-relative and normalized: {path:?}"
        )));
    }
    Ok(())
}
