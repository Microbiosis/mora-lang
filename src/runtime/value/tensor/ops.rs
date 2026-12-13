//! Foundation #3: First-class differentiable indexing (`index_select`, `Tensor::embedding`)
//! and Rotary Position Embeddings (`rope`) over 64-byte aligned hardware-packed [`Tensor`]s.
//!
//! Architectural guarantees:
//! - `index_select` and `Tensor::embedding` gather raw hardware bytes directly when contiguous
//!   (bit-exact across all DTypes with zero intermediate `f64` conversion and zero one-hot matrix),
//!   and emit exact logical `src_flat_indices` for `TapeOp::Gather` / `DagOp::Gather` only when an
//!   autograd tape is actively recording.
//! - `rope` precomputes the `(seq_len, head_dim / 2)` trigonometric table once per call and rotates
//!   all leading `[..., seq_len, head_dim]` slices in $O(\text{numel})$ time (eliminating the old
//!   $O(H \cdot S \cdot D^2)$ swap-matrix matmul), supports exact orthogonal transpose (`inverse`)
//!   for arbitrary-order AD and symbolic `ComputeDag::autodiff`, and reuses storage in-place under
//!   Perceus/FBIP single-owner execution.

use super::*;

/// Extract a single integer scalar (index / axis / offset) from a runtime [`Value`].
pub(super) fn parse_int_arg(val: &Value, op_name: &str, what: &str) -> MoraResult<i64> {
    match val {
        Value::Int(n) => Ok(*n),
        Value::Scalar(s) if s.dtype().is_int() => s.as_i64().ok_or_else(|| {
            MoraError::Runtime(format!("{op_name}: {what} exceeds signed 64-bit range"))
        }),
        other => Err(MoraError::Runtime(format!(
            "{op_name}: {what} must be an integer, got {}",
            crate::runtime::value_ops::type_name(other)
        ))),
    }
}

/// Extract a single integer index from a runtime [`Value`].
fn parse_int_index(val: &Value, op_name: &str) -> MoraResult<i64> {
    parse_int_arg(val, op_name, "index")
}

/// Recursively flatten a rectangular nested list of integer indices into `(shape, flat_indices)`.
fn flatten_int_list_nd(
    items: &[Value],
    op_name: &str,
    out_indices: &mut Vec<i64>,
) -> MoraResult<Vec<usize>> {
    if items.is_empty() {
        return Err(MoraError::Runtime(format!(
            "{op_name}: indices must not be empty"
        )));
    }
    if matches!(&items[0], Value::List(_)) {
        let mut expected_tail: Option<Vec<usize>> = None;
        for item in items {
            let Value::List(sub) = item else {
                return Err(MoraError::Runtime(format!(
                    "{op_name}: ragged nested index list (mixed list and scalar)"
                )));
            };
            let sub_vec = sub.to_vec();
            let tail = flatten_int_list_nd(&sub_vec, op_name, out_indices)?;
            if let Some(prev) = &expected_tail {
                if *prev != tail {
                    return Err(MoraError::Runtime(format!(
                        "{op_name}: ragged nested index list ({prev:?} vs {tail:?})"
                    )));
                }
            } else {
                expected_tail = Some(tail);
            }
        }
        let mut shape = Vec::with_capacity(1 + expected_tail.as_ref().map_or(0, Vec::len));
        shape.push(items.len());
        if let Some(tail) = expected_tail {
            shape.extend(tail);
        }
        Ok(shape)
    } else {
        for item in items {
            out_indices.push(parse_int_index(item, op_name)?);
        }
        Ok(vec![items.len()])
    }
}

/// Parse indices from a Mora `list<int>` (or rectangular nested int lists when `allow_nd`) or an
/// integer `Tensor` (`rank == 1` for `index_select`, `rank >= 1` for `Tensor::embedding`).
pub(super) fn parse_indices_arg(
    val: &Value,
    allow_nd: bool,
    op_name: &str,
) -> MoraResult<(Vec<usize>, Vec<i64>)> {
    match val {
        Value::Tensor(idx_t) => {
            if !idx_t.dtype.is_int() {
                return Err(MoraError::Runtime(format!(
                    "{op_name}: index tensor must have an integer dtype, got '{}'",
                    idx_t.dtype.short_name()
                )));
            }
            if allow_nd {
                if idx_t.shape.is_empty() {
                    return Err(MoraError::Runtime(format!(
                        "{op_name}: index tensor must have rank >= 1"
                    )));
                }
            } else if idx_t.shape.len() != 1 {
                return Err(MoraError::Runtime(format!(
                    "{op_name}: index tensor must be 1D, got rank {}",
                    idx_t.shape.len()
                )));
            }
            let contig = if idx_t.is_contiguous() {
                Arc::clone(idx_t)
            } else {
                idx_t.contiguous()?
            };
            let numel = contig.numel();
            if numel == 0 {
                return Err(MoraError::Runtime(format!(
                    "{op_name}: indices must not be empty"
                )));
            }
            let guard = contig.storage.read_host();
            let mut flat = Vec::with_capacity(numel);
            for i in 0..numel {
                let elem = guard.get_value(contig.offset + i);
                flat.push(parse_int_index(&elem, op_name)?);
            }
            Ok((contig.shape.clone(), flat))
        }
        Value::List(list) => {
            let items = list.to_vec();
            if items.is_empty() {
                return Err(MoraError::Runtime(format!(
                    "{op_name}: indices must not be empty"
                )));
            }
            if allow_nd {
                let mut flat = Vec::new();
                let shape = flatten_int_list_nd(&items, op_name, &mut flat)?;
                Ok((shape, flat))
            } else {
                let mut flat = Vec::with_capacity(items.len());
                for item in &items {
                    flat.push(parse_int_index(item, op_name)?);
                }
                Ok((vec![flat.len()], flat))
            }
        }
        other => Err(MoraError::Runtime(format!(
            "{op_name}: indices must be a list of integers or an integer Tensor, got {}",
            crate::runtime::value_ops::type_name(other)
        ))),
    }
}

/// Validate that every index lies in `0 <= idx < dim` and convert to `Vec<usize>`.
fn validate_indices(indices: &[i64], dim: usize, op_name: &str) -> MoraResult<Vec<usize>> {
    if indices.is_empty() {
        return Err(MoraError::Runtime(format!(
            "{op_name}: indices must not be empty"
        )));
    }
    let dim_i64 = dim as i64;
    let mut validated = Vec::with_capacity(indices.len());
    for &idx in indices {
        if idx < 0 || idx >= dim_i64 {
            return Err(MoraError::Runtime(format!(
                "{op_name}: index {idx} out of bounds for dimension of size {dim}"
            )));
        }
        validated.push(idx as usize);
    }
    Ok(validated)
}

/// Differentiable gather along an arbitrary axis: replaces `shape[axis]` with `indices.len()`.
///
/// Returns `(output_tensor, src_flat_indices)` where `src_flat_indices` is populated only when
/// `need_flat_indices == true` (for active autograd tape recording via `TapeOp::Gather`).
pub(super) fn index_select_with_flat_indices(
    t: &Arc<Tensor>,
    raw_axis: isize,
    indices: &[i64],
    need_flat_indices: bool,
) -> MoraResult<(Arc<Tensor>, Vec<usize>)> {
    let rank = t.shape.len();
    if rank == 0 {
        return Err(MoraError::Runtime(
            "Tensor.index_select requires a tensor with rank >= 1".to_string(),
        ));
    }
    let norm_axis = if raw_axis < 0 {
        raw_axis + rank as isize
    } else {
        raw_axis
    };
    if norm_axis < 0 || norm_axis >= rank as isize {
        return Err(MoraError::Runtime(format!(
            "Tensor.index_select: axis {raw_axis} out of bounds for rank {rank}"
        )));
    }
    let axis = norm_axis as usize;
    let axis_dim = t.shape[axis];
    let validated = validate_indices(indices, axis_dim, "Tensor.index_select")?;

    let mut out_shape = t.shape.clone();
    out_shape[axis] = validated.len();
    let out_numel = checked_numel(&out_shape)?;

    let outer: usize = t.shape[..axis].iter().product();
    let inner: usize = t.shape[axis + 1..].iter().product();
    let src_outer_stride = axis_dim * inner;

    let out_tensor = if t.dtype != DType::I4 {
        let src_bytes = t.to_raw_byte_vec()?;
        let elem_bytes = t.dtype.storage_bytes(1);
        let chunk_bytes = inner * elem_bytes;
        let outer_bytes = src_outer_stride * elem_bytes;
        let mut out_bytes = Vec::with_capacity(out_numel * elem_bytes);
        for o in 0..outer {
            let outer_base = o * outer_bytes;
            for &sel in &validated {
                let start = outer_base + sel * chunk_bytes;
                out_bytes.extend_from_slice(&src_bytes[start..start + chunk_bytes]);
            }
        }
        let aligned = AlignedByteBuffer::from_raw_bytes(&out_bytes, out_numel, t.dtype)?;
        Tensor::from_aligned_buffer(aligned, out_shape, t.device.clone(), t.requires_grad)?
    } else {
        let src_flat = t.to_flat_vec();
        let mut out_flat = Vec::with_capacity(out_numel);
        for o in 0..outer {
            let outer_base = o * src_outer_stride;
            for &sel in &validated {
                let start = outer_base + sel * inner;
                out_flat.extend_from_slice(&src_flat[start..start + inner]);
            }
        }
        Tensor::from_raw(
            out_flat,
            out_shape,
            t.dtype,
            t.device.clone(),
            t.requires_grad,
        )?
    };

    let mut src_flat_indices = Vec::new();
    if need_flat_indices {
        src_flat_indices.reserve(out_numel);
        for o in 0..outer {
            let outer_base = o * src_outer_stride;
            for &sel in &validated {
                let start = outer_base + sel * inner;
                for i in 0..inner {
                    src_flat_indices.push(start + i);
                }
            }
        }
    }

    Ok((out_tensor, src_flat_indices))
}

/// First-class differentiable embedding table lookup:
/// `weight: [vocab_size, embed_dim]`, `indices: [...idx_shape]` -> `[...idx_shape, embed_dim]`.
pub(super) fn embedding_with_flat_indices(
    weight: &Arc<Tensor>,
    idx_shape: &[usize],
    indices: &[i64],
    need_flat_indices: bool,
) -> MoraResult<(Arc<Tensor>, Vec<usize>)> {
    if weight.shape.len() != 2 {
        return Err(MoraError::Runtime(format!(
            "Tensor::embedding requires a 2D weight tensor [vocab_size, embed_dim], got rank {}",
            weight.shape.len()
        )));
    }
    let vocab_size = weight.shape[0];
    let embed_dim = weight.shape[1];
    let validated = validate_indices(indices, vocab_size, "Tensor::embedding")?;

    let mut out_shape = Vec::with_capacity(idx_shape.len() + 1);
    out_shape.extend_from_slice(idx_shape);
    out_shape.push(embed_dim);
    let out_numel = checked_numel(&out_shape)?;

    let out_tensor = if weight.dtype != DType::I4 {
        let src_bytes = weight.to_raw_byte_vec()?;
        let elem_bytes = weight.dtype.storage_bytes(1);
        let row_bytes = embed_dim * elem_bytes;
        let mut out_bytes = Vec::with_capacity(out_numel * elem_bytes);
        for &tok in &validated {
            let start = tok * row_bytes;
            out_bytes.extend_from_slice(&src_bytes[start..start + row_bytes]);
        }
        let aligned = AlignedByteBuffer::from_raw_bytes(&out_bytes, out_numel, weight.dtype)?;
        Tensor::from_aligned_buffer(
            aligned,
            out_shape,
            weight.device.clone(),
            weight.requires_grad,
        )?
    } else {
        let src_flat = weight.to_flat_vec();
        let mut out_flat = Vec::with_capacity(out_numel);
        for &tok in &validated {
            let start = tok * embed_dim;
            out_flat.extend_from_slice(&src_flat[start..start + embed_dim]);
        }
        Tensor::from_raw(
            out_flat,
            out_shape,
            weight.dtype,
            weight.device.clone(),
            weight.requires_grad,
        )?
    };

    let mut src_flat_indices = Vec::new();
    if need_flat_indices {
        src_flat_indices.reserve(out_numel);
        for &tok in &validated {
            let start = tok * embed_dim;
            for d in 0..embed_dim {
                src_flat_indices.push(start + d);
            }
        }
    }

    Ok((out_tensor, src_flat_indices))
}

/// Validate RoPE shape/theta parameters and return `(leading_slices, seq_len, head_dim)`.
fn validate_rope_params(shape: &[usize], theta: f64) -> MoraResult<(usize, usize, usize)> {
    if shape.len() < 2 {
        return Err(MoraError::Runtime(format!(
            "Tensor.rope requires a tensor with rank >= 2 ([..., seq_len, head_dim]), got rank {}",
            shape.len()
        )));
    }
    let rank = shape.len();
    let seq_len = shape[rank - 2];
    let head_dim = shape[rank - 1];
    if head_dim == 0 || !head_dim.is_multiple_of(2) {
        return Err(MoraError::Runtime(format!(
            "Tensor.rope requires a positive even head_dim (last dimension), got {head_dim}"
        )));
    }
    if !theta.is_finite() || theta <= 0.0 {
        return Err(MoraError::Runtime(format!(
            "Tensor.rope requires finite theta > 0, got {theta}"
        )));
    }
    let leading: usize = shape[..rank - 2].iter().product();
    Ok((leading, seq_len, head_dim))
}

/// Precompute interleaved `(cos, sin)` tables of length `seq_len * (head_dim / 2)`.
///
/// When `inverse == true`, negates `sin` to compute the exact orthogonal transpose $R(\theta)^T = R(-\theta)$.
fn build_rope_trig_tables(
    seq_len: usize,
    head_dim: usize,
    pos_offset: i64,
    theta: f64,
    inverse: bool,
) -> (Vec<f64>, Vec<f64>) {
    let half_dim = head_dim / 2;
    let head_dim_f = head_dim as f64;
    let mut inv_freqs = Vec::with_capacity(half_dim);
    for k in 0..half_dim {
        let exponent = (2 * k) as f64 / head_dim_f;
        inv_freqs.push(1.0 / theta.powf(exponent));
    }
    let table_len = seq_len * half_dim;
    let mut cos_tbl = Vec::with_capacity(table_len);
    let mut sin_tbl = Vec::with_capacity(table_len);
    for p in 0..seq_len {
        let pos = (pos_offset + p as i64) as f64;
        for &freq in &inv_freqs {
            let (s, c) = (pos * freq).sin_cos();
            cos_tbl.push(c);
            sin_tbl.push(if inverse { -s } else { s });
        }
    }
    (cos_tbl, sin_tbl)
}

/// Pure flat-slice RoPE kernel shared by eager execution, autograd VJP/JVP, higher-order AD,
/// and `TensorComputeDag` evaluation.
pub(crate) fn rope_flat(
    input: &[f64],
    shape: &[usize],
    pos_offset: i64,
    theta: f64,
    inverse: bool,
    dtype: DType,
) -> MoraResult<Vec<f64>> {
    let (leading, seq_len, head_dim) = validate_rope_params(shape, theta)?;
    let expected = leading * seq_len * head_dim;
    if input.len() != expected {
        return Err(MoraError::Runtime(format!(
            "Tensor.rope: element count mismatch ({} vs expected {expected} for shape {shape:?})",
            input.len()
        )));
    }
    let half_dim = head_dim / 2;
    let (cos_tbl, sin_tbl) = build_rope_trig_tables(seq_len, head_dim, pos_offset, theta, inverse);
    let mut out = vec![0.0_f64; expected];
    let slice_stride = seq_len * head_dim;
    for b in 0..leading {
        let slice_base = b * slice_stride;
        for p in 0..seq_len {
            let row_base = slice_base + p * head_dim;
            let trig_base = p * half_dim;
            for k in 0..half_dim {
                let c = cos_tbl[trig_base + k];
                let s = sin_tbl[trig_base + k];
                let i0 = row_base + 2 * k;
                let i1 = i0 + 1;
                let x0 = input[i0];
                let x1 = input[i1];
                out[i0] = quantize_for_dtype(x0 * c - x1 * s, dtype);
                out[i1] = quantize_for_dtype(x1 * c + x0 * s, dtype);
            }
        }
    }
    Ok(out)
}

/// Allocate a rotated copy of `t` preserving `dtype`, `shape`, `device`, and `requires_grad`.
pub(crate) fn rope_allocated(
    t: &Tensor,
    pos_offset: i64,
    theta: f64,
    inverse: bool,
) -> MoraResult<Arc<Tensor>> {
    if !t.dtype.is_float() {
        return Err(MoraError::Runtime(format!(
            "Tensor.rope requires a floating-point dtype, got '{}'",
            t.dtype.short_name()
        )));
    }
    let flat = t.to_flat_vec();
    let rotated = rope_flat(&flat, &t.shape, pos_offset, theta, inverse, t.dtype)?;
    Tensor::from_raw(
        rotated,
        t.shape.clone(),
        t.dtype,
        t.device.clone(),
        t.requires_grad,
    )
}

/// Perceus/FBIP in-place RoPE rotation for uniquely owned, contiguous, untracked tensors.
pub(super) fn rope_reuse(
    t: &Arc<Tensor>,
    pos_offset: i64,
    theta: f64,
    fbip_stats: Option<&crate::runtime::fbip::FbipCounters>,
) -> MoraResult<()> {
    if !t.dtype.is_float() {
        return Err(MoraError::Runtime(format!(
            "Tensor.rope requires a floating-point dtype, got '{}'",
            t.dtype.short_name()
        )));
    }
    let (leading, seq_len, head_dim) = validate_rope_params(&t.shape, theta)?;
    let half_dim = head_dim / 2;
    let (cos_tbl, sin_tbl) = build_rope_trig_tables(seq_len, head_dim, pos_offset, theta, false);
    let slice_stride = seq_len * head_dim;
    reuse_storage(
        t,
        fbip_stats,
        |_| Ok(false),
        |data| {
            for b in 0..leading {
                let slice_base = b * slice_stride;
                for p in 0..seq_len {
                    let row_base = slice_base + p * head_dim;
                    let trig_base = p * half_dim;
                    for k in 0..half_dim {
                        let c = cos_tbl[trig_base + k];
                        let s = sin_tbl[trig_base + k];
                        let i0 = row_base + 2 * k;
                        let i1 = i0 + 1;
                        let x0 = data.get_f64(i0);
                        let x1 = data.get_f64(i1);
                        data.set_f64(i0, x0 * c - x1 * s);
                        data.set_f64(i1, x1 * c + x0 * s);
                    }
                }
            }
            Ok(())
        },
    )
}
