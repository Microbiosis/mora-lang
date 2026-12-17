//! Wave 4 P2-1: `mora build` AOT `ControlProgram` SSA Bytecode Compilation (`MORABC02`)
//! and Self-Contained Single-Binary Execution.
//!
//! Architecture (`AGENTS.md §0`):
//! - Compiles the entry module and its entire transitive `import` closure (local `.mora` + `std/*`)
//!   through full HM type checking, SSA lowering, SSA verification, and SSA optimization at build time.
//! - Serializes ONLY verified `ControlProgram` SSA binary bytecode (`MORABC02`) — zero `.mora`
//!   source text is embedded in the produced executable or `.morac` bytecode artifact.
//! - At runtime, standalone executables and `.morac` artifacts deserialize, verify, and execute
//!   directly on the stackful VM with O(1) precompiled `import` dispatch (zero lexing, parsing,
//!   typechecking, or optimization overhead on cold start).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use crate::cli::read_source;
use crate::error::{MoraError, MoraResult};
use crate::pipeline::{
    CodecError, CompiledPackage, ControlProgram, OptLevel, PipelineError, VirtualModules,
    decode_package, discover_module_imports, encode_package, is_bytecode_bytes,
};

/// Standalone executable trailer magic identifying an appended `MORABC02` bytecode payload.
pub(crate) const BUNDLE_FOOTER_MAGIC: &[u8; 12] = b"MORABC02TAIL";
const FOOTER_LEN: usize = 20; // u64 payload_len (8) + magic (12)

fn pipeline_error_to_mora(error: PipelineError) -> MoraError {
    match error {
        PipelineError::Syntax(message) => MoraError::Parse(message),
        PipelineError::Typeck(errors) => MoraError::from_type_errors(&errors),
        PipelineError::Lowering(error) => match error {
            crate::pipeline::LoweringError::Parse(message) => MoraError::Parse(message),
            crate::pipeline::LoweringError::Runtime(message) => MoraError::Runtime(message),
            crate::pipeline::LoweringError::Other(message) => MoraError::Other(message),
        },
        PipelineError::Verify(error) => MoraError::Verify(error.message().to_string()),
    }
}

fn codec_error_to_mora(error: CodecError) -> MoraError {
    match error {
        CodecError::Serialization(message) => MoraError::Serialization(message),
        CodecError::Verify(error) => MoraError::Verify(error.message().to_string()),
    }
}

fn encode_opt_level(opt: Option<OptLevel>) -> u8 {
    match opt.unwrap_or_default() {
        OptLevel::None => 0,
        OptLevel::Basic => 1,
        OptLevel::Aggressive => 2,
    }
}

/// 解析一个 import 路径为源码：内嵌 std → cwd 相对路径 → 入口文件所在目录相对路径。
fn load_import_source(path: &str, base_dir: Option<&Path>) -> MoraResult<String> {
    if let Some(std_src) = crate::common::source::resolve_std_module(path) {
        return Ok(std_src.to_string());
    }
    let direct = Path::new(path);
    if direct.exists() {
        return read_source(direct);
    }
    if let Some(dir) = base_dir {
        let nested = dir.join(direct);
        if nested.exists() {
            return read_source(&nested);
        }
    }
    Err(MoraError::Io(format!(
        "mora build: cannot resolve imported module '{path}'"
    )))
}

/// 使用同一 v2 lexer 的顶层 `mod`/`use` 投影，深度优先收集 import 闭包源码。
/// 该阶段只发现模块，不构造根 CST/HIR；完整语法与模块校验仍由生产管线负责。
fn collect_import_sources(
    source: &str,
    base_dir: Option<&Path>,
    visited: &mut HashSet<String>,
    out_modules: &mut VirtualModules,
) -> MoraResult<()> {
    for path in discover_module_imports(source) {
        if !visited.insert(path.clone()) {
            continue;
        }
        let module_source = load_import_source(&path, base_dir)?;
        out_modules.insert(path.clone(), module_source.clone());
        collect_import_sources(&module_source, base_dir, visited, out_modules)?;
    }
    Ok(())
}

/// Compile `entry_path` and all transitive `import`s into a verified, optimized [`CompiledPackage`]
/// containing pure `ControlProgram` SSA bytecode with zero source text.
pub(crate) fn compile_package(
    entry_path: &Path,
    opt_level: Option<OptLevel>,
) -> MoraResult<CompiledPackage> {
    let entry_source = read_source(entry_path)?;
    let base_dir = entry_path.parent();
    let opt = opt_level.unwrap_or_default();

    // 1. 深度优先收集 import 闭包源码（本地文件 + stdlib 模块），作为虚拟模块表。
    let mut visited = HashSet::new();
    let mut source_modules: VirtualModules = HashMap::new();
    collect_import_sources(&entry_source, base_dir, &mut visited, &mut source_modules)?;
    let mods_opt = if source_modules.is_empty() {
        None
    } else {
        Some(&source_modules)
    };

    // 2. 单一管线编译入口与全部递归导入模块（类型检查、SSA 降低、优化、校验各一次）。
    let compiled = crate::pipeline::compile_source(&entry_source, mods_opt, opt)
        .map_err(pipeline_error_to_mora)?;
    let modules = compiled.module_map();

    Ok(CompiledPackage {
        opt_level: encode_opt_level(opt_level),
        entry: compiled.control,
        modules,
    })
}

/// Compile `entry_path` into a standalone portable `MORABC02` AOT bytecode file (`.morac`).
pub fn build_bytecode_file(
    entry_path: &Path,
    output_path: &Path,
    opt_level: Option<OptLevel>,
) -> MoraResult<()> {
    let pkg = compile_package(entry_path, opt_level)?;
    let payload = encode_package(&pkg).map_err(codec_error_to_mora)?;
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(MoraError::from)?;
    }
    fs::write(output_path, &payload).map_err(MoraError::from)?;
    Ok(())
}

/// Compile `entry_path` into verified `MORABC02` SSA bytecode (entry + transitive imports) and write
/// a standalone self-contained single-binary executable to `output_path`.
pub fn build_single_binary(
    entry_path: &Path,
    output_path: &Path,
    opt_level: Option<OptLevel>,
) -> MoraResult<()> {
    let pkg = compile_package(entry_path, opt_level)?;
    let payload = encode_package(&pkg).map_err(codec_error_to_mora)?;

    // Clone current mora runtime executable (stripping any existing MORABC02TAIL trailer if present).
    let exe_path = std::env::current_exe().map_err(MoraError::from)?;
    let mut exe_bytes = fs::read(&exe_path).map_err(MoraError::from)?;
    if exe_bytes.len() >= FOOTER_LEN && &exe_bytes[exe_bytes.len() - 12..] == BUNDLE_FOOTER_MAGIC {
        let len_start = exe_bytes.len() - FOOTER_LEN;
        let payload_len = u64::from_le_bytes(
            exe_bytes[len_start..len_start + 8]
                .try_into()
                .expect("8 bytes"),
        ) as usize;
        if let Some(orig_end) = len_start.checked_sub(payload_len) {
            exe_bytes.truncate(orig_end);
        }
    }

    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(MoraError::from)?;
    }

    let mut out_bytes = exe_bytes;
    let payload_len = payload.len() as u64;
    out_bytes.extend_from_slice(&payload);
    out_bytes.extend_from_slice(&payload_len.to_le_bytes());
    out_bytes.extend_from_slice(BUNDLE_FOOTER_MAGIC);

    fs::write(output_path, &out_bytes).map_err(MoraError::from)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(output_path)
            .map_err(MoraError::from)?
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(output_path, perms).map_err(MoraError::from)?;
    }

    Ok(())
}

/// Inspect the running executable for an appended `MORABC02` precompiled bytecode payload.
pub fn try_load_embedded_bundle() -> Option<CompiledPackage> {
    let exe_path = std::env::current_exe().ok()?;
    let mut file = fs::File::open(exe_path).ok()?;
    let file_len = file.metadata().ok()?.len();
    if file_len < FOOTER_LEN as u64 {
        return None;
    }
    file.seek(SeekFrom::End(-(FOOTER_LEN as i64))).ok()?;
    let mut footer = [0u8; FOOTER_LEN];
    file.read_exact(&mut footer).ok()?;
    if &footer[8..20] != BUNDLE_FOOTER_MAGIC {
        return None;
    }
    let payload_len = u64::from_le_bytes(footer[0..8].try_into().ok()?);
    if payload_len + (FOOTER_LEN as u64) > file_len {
        return None;
    }
    file.seek(SeekFrom::End(-(FOOTER_LEN as i64) - (payload_len as i64)))
        .ok()?;
    let mut payload = vec![0u8; payload_len as usize];
    file.read_exact(&mut payload).ok()?;
    decode_package(&payload).ok()
}

/// If `path` is a `.morac` AOT bytecode artifact (or starts with `MORABC02` magic), load, verify,
/// and execute it directly on the stackful VM with zero source parsing.
pub fn try_run_bytecode_file(path: &Path) -> Option<i32> {
    let bytes = fs::read(path).ok()?;
    let is_morac_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("morac"));
    if !is_bytecode_bytes(&bytes) && !is_morac_ext {
        return None;
    }
    match decode_package(&bytes) {
        Ok(pkg) => Some(run_bundled_program(pkg)),
        Err(e) => {
            eprintln!("{}: {}", path.display(), e);
            Some(2)
        }
    }
}

/// Execute a precompiled [`CompiledPackage`] directly on the stackful VM with zero parsing,
/// zero HM typechecking, and O(1) precompiled `import` loading.
pub fn run_bundled_program(pkg: CompiledPackage) -> i32 {
    let precompiled: HashMap<String, Arc<ControlProgram>> = pkg
        .modules
        .into_iter()
        .map(|(k, v)| (k, Arc::new(v)))
        .collect();
    let mut core = crate::runtime::CoreRuntime::default().with_precompiled_modules(precompiled);
    let prog_arc = Arc::new(pkg.entry);
    let (_top, globals) =
        match crate::runtime::vm::execute_program(Arc::clone(&prog_arc), &mut core) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("Runtime error (VM): {e}");
                return 1;
            }
        };
    if let Err(e) = crate::runtime::vm::run_main_task(prog_arc, globals, &mut core) {
        eprintln!("Runtime error (VM main): {e}");
        return 1;
    }
    0
}
