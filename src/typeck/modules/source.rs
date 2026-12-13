//! Compile-time module source resolution.
//!
//! [`ModuleSourceProvider`] extends the neutral [`SourceProvider`] contract with
//! specifier resolution. Production graph construction is the only caller that
//! loads source text; the resulting graph snapshot is consumed by typechecking
//! and lowering without falling back to runtime source discovery.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use crate::common::ids::{ModuleId, SourceId};
use crate::common::source::{SourceProvider, SourceText};
use crate::common::type_error::TypeError;

use super::VirtualModules;

/// Backing storage selected by the compile-time source provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Root,
    File,
    EmbeddedStd,
    Virtual,
    Test,
}

/// A source module resolved from a compile-time specifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModuleSource {
    pub module_id: ModuleId,
    pub identity: String,
    pub path: String,
    pub kind: SourceKind,
    pub source: SourceText,
}

/// Failure to resolve a module specifier before graph construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceResolutionError {
    pub path: String,
    pub message: String,
}

impl SourceResolutionError {
    pub fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for SourceResolutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

/// Compile-time specifier resolution over the neutral source-provider API.
pub trait ModuleSourceProvider {
    fn resolve_module(&self, spec: &str) -> Result<ResolvedModuleSource, SourceResolutionError>;
}

/// Derives a process-independent module identity from a canonical identity.
///
/// FNV-1a is used only as a stable 32-bit handle. The graph treats collisions as
/// errors rather than silently merging distinct modules.
pub fn stable_module_id(identity: &str) -> ModuleId {
    let mut hash = 0x811c_9dc5u32;
    for byte in identity.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    ModuleId::new(hash)
}

/// Stable identity used for the synthetic or caller-supplied root module.
pub fn root_module_id() -> ModuleId {
    stable_module_id("root:<root>")
}

#[derive(Debug, Clone)]
struct RegisteredModule {
    path: String,
    kind: SourceKind,
    text: String,
}

/// Resolves virtual/test sources, embedded std modules, and filesystem modules.
///
/// In-memory registrations are validated up front. Resolved text is cached by
/// [`ModuleId`], so repeated imports observe one immutable source version for the
/// entire compilation.
#[derive(Debug)]
pub struct CompileTimeSourceProvider {
    modules: BTreeMap<String, RegisteredModule>,
    identities: Mutex<BTreeMap<String, ModuleId>>,
    cached: Mutex<BTreeMap<ModuleId, SourceText>>,
}

impl CompileTimeSourceProvider {
    pub fn from_virtual_modules(modules: Option<&VirtualModules>) -> Result<Self, Vec<TypeError>> {
        Self::with_test_sources(modules, &[])
    }

    pub fn with_test_sources(
        modules: Option<&VirtualModules>,
        test_sources: &[(&str, &str)],
    ) -> Result<Self, Vec<TypeError>> {
        let mut entries = Vec::new();
        if let Some(modules) = modules {
            entries.extend(
                modules
                    .iter()
                    .map(|(path, text)| (path.as_str(), text.as_str(), SourceKind::Virtual)),
            );
        }
        entries.extend(
            test_sources
                .iter()
                .map(|(path, text)| (*path, *text, SourceKind::Test)),
        );
        entries.sort_by(|left, right| left.0.cmp(right.0));

        let mut registered = BTreeMap::new();
        let mut errors = Vec::new();
        for (path, text, kind) in entries {
            let canonical = canonical_memory_spec(path);
            if canonical.is_empty() {
                errors.push(TypeError::new(0, "import error: invalid empty module path"));
                continue;
            }
            let identity = format!("memory:{canonical}");
            if let Some(previous) = registered.insert(
                identity,
                RegisteredModule {
                    path: canonical.clone(),
                    kind,
                    text: text.to_string(),
                },
            ) {
                errors.push(TypeError::new(
                    0,
                    format!(
                        "import error: duplicate module path '{canonical}' (already registered as '{}')",
                        previous.path
                    ),
                ));
            }
        }
        if errors.is_empty() {
            let identities = registered
                .keys()
                .map(|identity| (identity.clone(), stable_module_id(identity)))
                .collect();
            Ok(Self {
                modules: registered,
                identities: Mutex::new(identities),
                cached: Mutex::new(BTreeMap::new()),
            })
        } else {
            Err(errors)
        }
    }
}

impl ModuleSourceProvider for CompileTimeSourceProvider {
    fn resolve_module(&self, spec: &str) -> Result<ResolvedModuleSource, SourceResolutionError> {
        let canonical = canonical_memory_spec(spec);
        let identity = format!("memory:{canonical}");
        if let Some(module) = self.modules.get(&identity) {
            return Ok(self.resolved(
                identity,
                module.path.clone(),
                module.kind,
                module.text.clone(),
            ));
        }
        if let Some(source) = crate::common::source::resolve_std_module(&canonical) {
            return Ok(self.resolved(
                format!("std:{canonical}"),
                canonical,
                SourceKind::EmbeddedStd,
                source.to_string(),
            ));
        }
        let path = Path::new(spec);
        let text = std::fs::read_to_string(path)
            .map_err(|error| SourceResolutionError::new(spec, error.to_string()))?;
        Ok(self.resolved(
            format!("file:{}", canonical_file_path(path)),
            canonical,
            SourceKind::File,
            text,
        ))
    }
}

impl CompileTimeSourceProvider {
    fn resolved(
        &self,
        identity: String,
        path: String,
        kind: SourceKind,
        text: String,
    ) -> ResolvedModuleSource {
        let module_id = stable_module_id(&identity);
        self.identities
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(identity.clone(), module_id);
        let mut cached = self
            .cached
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let source = cached
            .entry(module_id)
            .or_insert_with(|| SourceText::new(SourceId::fresh(), text))
            .clone();
        ResolvedModuleSource {
            module_id,
            identity,
            path,
            kind,
            source,
        }
    }
}

impl SourceProvider for CompileTimeSourceProvider {
    fn resolve(&self, module: ModuleId) -> Option<SourceText> {
        let identity = {
            let identities = self
                .identities
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut matches = identities.iter().filter(|(_, id)| **id == module);
            let (identity, _) = matches.next()?;
            if matches.next().is_some() {
                return None;
            }
            identity.clone()
        };
        if let Some(source) = self
            .cached
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&module)
        {
            return Some(source.clone());
        }
        let spec = identity.strip_prefix("memory:")?;
        if !self.modules.contains_key(&identity) {
            return None;
        }
        self.resolve_module(spec)
            .ok()
            .map(|resolved| resolved.source)
    }
}

fn canonical_memory_spec(spec: &str) -> String {
    let mut canonical = spec.trim().replace('\\', "/");
    while let Some(stripped) = canonical.strip_prefix("./") {
        canonical = stripped.to_string();
    }
    if canonical.starts_with("std/") {
        canonical = canonical
            .strip_suffix(".mora")
            .unwrap_or(&canonical)
            .to_string();
    }
    canonical
}

fn canonical_file_path(path: &Path) -> String {
    let normalized = normalize_path(path);
    normalized.to_string_lossy().replace('\\', "/")
}

fn normalize_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    if normalized.is_relative()
        && let Ok(current) = std::env::current_dir()
    {
        normalized = current.join(normalized);
    }
    normalized
}
