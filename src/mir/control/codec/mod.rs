//! `MORABC02` 确定性字节码编解码（本目录按方向拆分，纯移动）。
//!
//! - `mod.rs`：包结构与版本常量、FNV-1a 校验、顶层 `encode_package` /
//!   `decode_package` / `is_bytecode_bytes` 入口、单元测试；
//! - `encode.rs`：编码侧（ByteWriter + write_*）；
//! - `decode.rs`：解码侧（ByteReader + read_*）。
//!
//! 编码格式为 LEB128 + FNV-1a 64 位校验；两侧必须逐字段对称。

use std::collections::BTreeMap;

use crate::common::builtins::BuiltinKind;
use crate::common::{BinaryOp, ScalarValue};
use crate::mir::control::error::{CodecError, CodecResult};
use crate::mir::control::ir::{ControlProgram, verify_program};

/// File & payload magic header for Mora AOT SSA bytecode (`MORABC02`).
pub(crate) const BYTECODE_MAGIC: &[u8; 8] = b"MORABC02";
/// Binary wire format version.
///
/// `8` serializes the lowered [`ControlProgram`] with interned `SymbolId`s everywhere,
/// including [`GlobalMeta::name_sym`] and [`CompiledPattern`] symbol identities (OD-2 Option A).
/// Older artifacts (v6/v7 and earlier) are rejected by the version gate before payload decode
/// and must be rebuilt from source.
///
/// Type-checking conclusions have no post-decode consumer: lowering has already materialized
/// their runtime effects in this program (resolved callees and field slots, cast operations,
/// effect/handler CFGs, ownership annotations, and compiled kernels). Re-serializing the
/// source-keyed `TypeckResults` tables would therefore add unused payload, not preserve a
/// required plan.
pub const BYTECODE_VERSION: u16 = 8;

const MAX_COLLECTION_LEN: usize = 1_000_000;
const MAX_STR_LEN: usize = 64 * 1024 * 1024;
const MAX_PATTERN_DEPTH: usize = 128;

/// Complete AOT-compiled package: optimized entry [`ControlProgram`] + precompiled transitive modules.
#[derive(Debug, Clone)]
pub struct CompiledPackage {
    pub opt_level: u8,
    pub entry: ControlProgram,
    pub modules: BTreeMap<String, ControlProgram>,
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn corrupt(msg: impl Into<String>) -> CodecError {
    CodecError::serialization(format!("corrupt MORABC02 bytecode: {}", msg.into()))
}

mod decode;
mod encode;

use decode::{ByteReader, read_program};
use encode::{ByteWriter, write_program};

/// Serialize a verified [`CompiledPackage`] into deterministic `MORABC02` binary bytecode.
pub(crate) fn encode_package(pkg: &CompiledPackage) -> Result<Vec<u8>, CodecError> {
    verify_program(&pkg.entry).map_err(CodecError::Verify)?;
    for mod_prog in pkg.modules.values() {
        verify_program(mod_prog).map_err(CodecError::Verify)?;
    }

    let mut w = ByteWriter::new();
    w.buf.extend_from_slice(BYTECODE_MAGIC);
    w.write_u16(BYTECODE_VERSION);
    w.write_u8(pkg.opt_level);
    write_program(&mut w, &pkg.entry)?;

    w.write_len(pkg.modules.len())?;
    for (mod_path, mod_prog) in &pkg.modules {
        w.write_str(mod_path)?;
        write_program(&mut w, mod_prog)?;
    }

    let csum = fnv1a_64(&w.buf);
    w.write_u64(csum);
    Ok(w.buf)
}

/// Deserialize and structurally verify a `MORABC02` binary bytecode package.
pub(crate) fn decode_package(data: &[u8]) -> Result<CompiledPackage, CodecError> {
    // Minimum size: 8 magic + 2 version + 1 opt + 8 checksum = 19 bytes.
    if data.len() < 19 {
        return Err(corrupt("payload too short"));
    }
    if &data[..8] != BYTECODE_MAGIC {
        return Err(corrupt("invalid magic header (expected MORABC02)"));
    }
    let body_end = data.len() - 8;
    let expected_csum = u64::from_le_bytes(data[body_end..].try_into().expect("8-byte checksum"));
    let actual_csum = fnv1a_64(&data[..body_end]);
    if expected_csum != actual_csum {
        return Err(corrupt("FNV-1a checksum mismatch"));
    }

    let mut r = ByteReader::new(&data[8..body_end]);
    let version = r.read_u16()?;
    if version != BYTECODE_VERSION {
        return Err(corrupt(format!(
            "unsupported bytecode version {version} (expected {BYTECODE_VERSION})"
        )));
    }
    let opt_level = r.read_u8()?;
    let entry = read_program(&mut r)?;

    let n_mods = r.read_len(MAX_COLLECTION_LEN)?;
    let mut modules = BTreeMap::new();
    for _ in 0..n_mods {
        let mod_path = r.read_str()?;
        let mod_prog = read_program(&mut r)?;
        modules.insert(mod_path, mod_prog);
    }

    if r.pos != r.data.len() {
        return Err(corrupt(format!(
            "trailing {} unread bytes in bytecode payload",
            r.data.len() - r.pos
        )));
    }

    Ok(CompiledPackage {
        opt_level,
        entry,
        modules,
    })
}

/// Return true if `bytes` begins with the `MORABC02` AOT bytecode magic header.
pub(crate) fn is_bytecode_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= BYTECODE_MAGIC.len() && &bytes[..BYTECODE_MAGIC.len()] == BYTECODE_MAGIC
}
