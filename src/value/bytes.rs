//! 一等零拷贝字节序列与切片视图（`Value::Bytes`），支持 Perceus / FBIP 原地复用。
//!
//! 核心不变量：
//! - 底层持有 `Arc<Vec<u8>>` + 视图区间 `(offset, len)`，满足 `offset + len <= buf.len()`；
//! - 克隆（`Clone`）与子切片（[`Bytes::slice`]）均为严格 $O(1)$，零堆重分配、零字节复制；
//! - 空切片统一归一为默认空缓冲，避免短生命周期小切片钉住大块底层分配；
//! - 当 `offset == 0 && len == buf.len()` 且 `Arc::strong_count == 1` 时，[`Bytes::push_owned`]、
//!   [`Bytes::set_owned`] 与 [`Bytes::extend_owned`] 直接在原 `Vec<u8>` 上原地修改（FBIP）。

use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::error::{MoraError, MoraResult};

/// 不可变值语义、支持零拷贝子切片与唯一所有权原地修改的连续字节序列。
#[derive(Clone, Default)]
pub struct Bytes {
    buf: Arc<Vec<u8>>,
    offset: usize,
    len: usize,
}

impl Bytes {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn from_vec(vec: Vec<u8>) -> Self {
        let len = vec.len();
        if len == 0 {
            return Self::default();
        }
        Self {
            buf: Arc::new(vec),
            offset: 0,
            len,
        }
    }

    #[inline]
    pub fn from_slice(bytes: &[u8]) -> Self {
        if bytes.is_empty() {
            return Self::default();
        }
        Self::from_vec(bytes.to_vec())
    }

    #[inline]
    pub fn zeroed(len: usize) -> Self {
        if len == 0 {
            return Self::default();
        }
        Self::from_vec(vec![0u8; len])
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        &self.buf[self.offset..self.offset + self.len]
    }

    /// 底层缓冲区指针与偏移（供零拷贝测试断言共享同一块物理内存）。
    #[inline]
    pub fn raw_backing_ptr(&self) -> *const u8 {
        if self.len == 0 {
            std::ptr::null()
        } else {
            self.as_slice().as_ptr()
        }
    }

    #[inline]
    pub fn get(&self, idx: usize) -> Option<u8> {
        if idx < self.len {
            Some(self.buf[self.offset + idx])
        } else {
            None
        }
    }

    /// 零拷贝子切片 `self[start..end]`（调用方保证 `start <= end <= self.len`）。
    #[inline]
    pub fn slice(&self, start: usize, end: usize) -> Self {
        debug_assert!(start <= end && end <= self.len);
        let sub_len = end - start;
        if sub_len == 0 {
            return Self::default();
        }
        Self {
            buf: Arc::clone(&self.buf),
            offset: self.offset + start,
            len: sub_len,
        }
    }

    /// 提取独立 `Vec<u8>`：唯一持有完整缓冲时零拷贝拆出，否则复制有效视图区间。
    #[inline]
    pub fn into_vec(self) -> Vec<u8> {
        if self.len == 0 {
            return Vec::new();
        }
        if self.offset == 0 && self.len == self.buf.len() {
            match Arc::try_unwrap(self.buf) {
                Ok(vec) => return vec,
                Err(arc) => return arc[..self.len].to_vec(),
            }
        }
        self.as_slice().to_vec()
    }

    /// FBIP `.push(byte)`：唯一持有完整缓冲时 $O(1)$ 摊还原地追加。
    #[inline]
    pub fn push_owned(mut self, byte: u8) -> (Self, bool) {
        if self.offset == 0
            && self.len == self.buf.len()
            && let Some(vec) = Arc::get_mut(&mut self.buf)
        {
            vec.push(byte);
            self.len += 1;
            return (self, true);
        }
        let mut out = Vec::with_capacity(self.len + 1);
        out.extend_from_slice(self.as_slice());
        out.push(byte);
        (Self::from_vec(out), false)
    }

    /// FBIP `.set(idx, byte)`：唯一持有无偏移缓冲时 $O(1)$ 原地覆写单字节。
    #[inline]
    pub fn set_owned(mut self, idx: usize, byte: u8) -> (Self, bool) {
        debug_assert!(idx < self.len);
        if self.offset == 0
            && self.len == self.buf.len()
            && let Some(vec) = Arc::get_mut(&mut self.buf)
        {
            vec[idx] = byte;
            return (self, true);
        }
        let mut out = self.as_slice().to_vec();
        out[idx] = byte;
        (Self::from_vec(out), false)
    }

    /// FBIP 末尾追加字节切片（`b1 + b2` / `.concat` / `.push_*_le`）。
    #[inline]
    pub fn extend_owned(mut self, tail: &[u8]) -> (Self, bool) {
        if tail.is_empty() {
            return (self, true);
        }
        if self.offset == 0
            && self.len == self.buf.len()
            && let Some(vec) = Arc::get_mut(&mut self.buf)
        {
            vec.extend_from_slice(tail);
            self.len += tail.len();
            return (self, true);
        }
        let mut out = Vec::with_capacity(self.len + tail.len());
        out.extend_from_slice(self.as_slice());
        out.extend_from_slice(tail);
        (Self::from_vec(out), false)
    }

    /// 从字节偏移 `start` 起查找子序列 `needle`，返回绝对字节下标。
    pub fn find(&self, needle: &[u8], start: usize) -> Option<usize> {
        let hay = self.as_slice();
        if start > hay.len() {
            return None;
        }
        if needle.is_empty() {
            return Some(start);
        }
        let rest = &hay[start..];
        if needle.len() > rest.len() {
            return None;
        }
        let first = needle[0];
        let limit = rest.len() - needle.len();
        let mut pos = 0usize;
        while pos <= limit {
            if rest[pos] == first && &rest[pos..pos + needle.len()] == needle {
                return Some(start + pos);
            }
            pos += 1;
        }
        None
    }

    /// 按分隔字节序列切分为零拷贝子视图列表。
    pub fn split(&self, sep: &[u8]) -> Vec<Self> {
        if sep.is_empty() {
            return (0..self.len).map(|i| self.slice(i, i + 1)).collect();
        }
        let mut parts = Vec::new();
        let mut cursor = 0usize;
        while let Some(pos) = self.find(sep, cursor) {
            parts.push(self.slice(cursor, pos));
            cursor = pos + sep.len();
        }
        parts.push(self.slice(cursor, self.len));
        parts
    }

    #[inline]
    fn read_exact_at<const N: usize>(&self, offset: usize, op: &str) -> MoraResult<[u8; N]> {
        let end = offset
            .checked_add(N)
            .ok_or_else(|| MoraError::Runtime(format!("{op}: byte offset overflow")))?;
        if end > self.len {
            return Err(MoraError::Runtime(format!(
                "{op}: range [{offset}..{end}) out of bounds (len {})",
                self.len
            )));
        }
        let slice = &self.as_slice()[offset..end];
        Ok(slice.try_into().expect("fixed byte slice length"))
    }

    #[inline]
    pub fn read_u16_le(&self, offset: usize) -> MoraResult<i64> {
        Ok(i64::from(u16::from_le_bytes(
            self.read_exact_at::<2>(offset, "bytes.read_u16_le")?,
        )))
    }

    #[inline]
    pub fn read_i16_le(&self, offset: usize) -> MoraResult<i64> {
        Ok(i64::from(i16::from_le_bytes(
            self.read_exact_at::<2>(offset, "bytes.read_i16_le")?,
        )))
    }

    #[inline]
    pub fn read_u32_le(&self, offset: usize) -> MoraResult<i64> {
        Ok(i64::from(u32::from_le_bytes(
            self.read_exact_at::<4>(offset, "bytes.read_u32_le")?,
        )))
    }

    #[inline]
    pub fn read_i32_le(&self, offset: usize) -> MoraResult<i64> {
        Ok(i64::from(i32::from_le_bytes(
            self.read_exact_at::<4>(offset, "bytes.read_i32_le")?,
        )))
    }

    #[inline]
    pub fn read_i64_le(&self, offset: usize) -> MoraResult<i64> {
        Ok(i64::from_le_bytes(
            self.read_exact_at::<8>(offset, "bytes.read_i64_le")?,
        ))
    }

    #[inline]
    pub fn read_f32_le(&self, offset: usize) -> MoraResult<f64> {
        Ok(f64::from(f32::from_le_bytes(
            self.read_exact_at::<4>(offset, "bytes.read_f32_le")?,
        )))
    }

    #[inline]
    pub fn read_f64_le(&self, offset: usize) -> MoraResult<f64> {
        Ok(f64::from_le_bytes(
            self.read_exact_at::<8>(offset, "bytes.read_f64_le")?,
        ))
    }
}

impl PartialEq for Bytes {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        if self.len != other.len {
            return false;
        }
        if Arc::ptr_eq(&self.buf, &other.buf) && self.offset == other.offset {
            return true;
        }
        self.as_slice() == other.as_slice()
    }
}

impl Eq for Bytes {}

impl Hash for Bytes {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_slice().hash(state);
    }
}

impl fmt::Debug for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl fmt::Display for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("b\"")?;
        for &b in self.as_slice() {
            match b {
                b'\\' => f.write_str("\\\\")?,
                b'"' => f.write_str("\\\"")?,
                b'\n' => f.write_str("\\n")?,
                b'\r' => f.write_str("\\r")?,
                b'\t' => f.write_str("\\t")?,
                0x20..=0x7e => write!(f, "{}", b as char)?,
                other => write!(f, "\\x{other:02x}")?,
            }
        }
        f.write_str("\"")
    }
}
