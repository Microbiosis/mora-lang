//! P6-5: compile-time `einsum` subscript notation and wire plan.
//!
//! The type checker owns validation against static tensor shapes. MIR lowering
//! encodes the parsed notation into a flat integer plan so the runtime never
//! parses subscript strings, and expands implicit `...` labels from operand ranks.

use std::collections::{HashMap, HashSet};
use std::fmt;

/// Flat-plan token for an implicit ellipsis (`...`).
pub const ELLIPSIS_TOKEN: i64 = -1;

/// Error raised while parsing, encoding, or expanding an einsum plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EinsumError(pub String);

impl fmt::Display for EinsumError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for EinsumError {}

fn err(reason: impl Into<String>) -> EinsumError {
    EinsumError(reason.into())
}

/// Parsed subscript notation before operand-rank ellipsis expansion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSpec {
    pub inputs: Vec<Vec<i64>>,
    pub output: Vec<i64>,
}

/// Subscript notation expanded into concrete label ids for runtime execution.
///
/// Named letters use their ASCII codepoint; implicit ellipsis labels start at 256.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpandedPlan {
    pub inputs: Vec<Vec<usize>>,
    pub output: Vec<usize>,
}

/// Parse and validate a compile-time einsum specification into flat tokens.
pub fn parse_spec(spec: &str) -> Result<ParsedSpec, EinsumError> {
    let compact: String = spec.chars().filter(|ch| !ch.is_whitespace()).collect();
    if compact.matches("->").count() != 1 {
        return Err(err(format!(
            "expected exactly one '->' between inputs and output in '{spec}'"
        )));
    }
    let (lhs, rhs) = compact
        .split_once("->")
        .ok_or_else(|| err(format!("missing '->' in '{spec}'")))?;
    if lhs.is_empty() {
        return Err(err("einsum requires at least one input operand"));
    }
    let inputs = lhs
        .split(',')
        .map(|operand| parse_subscripts(operand, false, spec))
        .collect::<Result<Vec<_>, _>>()?;
    if inputs.iter().any(Vec::is_empty) {
        return Err(err("empty einsum operand"));
    }
    let output = parse_subscripts(rhs, true, spec)?;
    let mut input_indices = HashSet::new();
    let mut input_has_ellipsis = false;
    for operand in &inputs {
        for &token in operand {
            if token == ELLIPSIS_TOKEN {
                input_has_ellipsis = true;
            } else {
                input_indices.insert(token);
            }
        }
    }
    for &token in &output {
        if token == ELLIPSIS_TOKEN {
            if !input_has_ellipsis {
                return Err(err("output ellipsis '...' is not bound by any operand"));
            }
        } else if !input_indices.contains(&token) {
            return Err(err(format!(
                "output index '{}' is not bound by any operand",
                token as u8 as char
            )));
        }
    }
    Ok(ParsedSpec { inputs, output })
}

fn parse_subscripts(text: &str, is_output: bool, spec: &str) -> Result<Vec<i64>, EinsumError> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut seen_ellipsis = false;
    let mut seen_named = HashSet::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'.' {
            if bytes.get(index..index + 3) != Some(b"...") {
                return Err(err(format!("malformed ellipsis in '{spec}'")));
            }
            if seen_ellipsis {
                return Err(err(format!("repeated ellipsis in '{spec}'")));
            }
            seen_ellipsis = true;
            tokens.push(ELLIPSIS_TOKEN);
            index += 3;
            if bytes.get(index) == Some(&b'.') {
                return Err(err(format!("malformed ellipsis in '{spec}'")));
            }
            continue;
        }
        if !byte.is_ascii_alphabetic() {
            return Err(err(format!(
                "invalid subscript '{}' in '{spec}'",
                byte as char
            )));
        }
        let token = i64::from(byte);
        if is_output && !seen_named.insert(token) {
            return Err(err(format!(
                "output index '{}' is repeated in '{spec}'",
                byte as char
            )));
        }
        tokens.push(token);
        index += 1;
    }
    Ok(tokens)
}

/// Encode a specification into a flat integer plan for MIR constant emission.
///
/// Layout: `[n_inputs, len0, tokens..., len1, tokens..., out_len, out_tokens...]`.
pub fn encode_spec(spec: &str) -> Result<Vec<i64>, EinsumError> {
    let parsed = parse_spec(spec)?;
    let mut flat = Vec::with_capacity(
        2 + parsed.inputs.iter().map(Vec::len).sum::<usize>() + parsed.output.len(),
    );
    flat.push(parsed.inputs.len() as i64);
    for operand in &parsed.inputs {
        flat.push(operand.len() as i64);
        flat.extend_from_slice(operand);
    }
    flat.push(parsed.output.len() as i64);
    flat.extend_from_slice(&parsed.output);
    Ok(flat)
}

/// Decode the flat integer plan produced by [`encode_spec`].
pub fn decode_flat_plan(flat: &[i64]) -> Result<ParsedSpec, EinsumError> {
    let mut cursor = 0usize;
    let read_len = |cursor: &mut usize, flat: &[i64]| -> Result<usize, EinsumError> {
        let value = *flat
            .get(*cursor)
            .ok_or_else(|| err("truncated einsum plan"))?;
        *cursor += 1;
        usize::try_from(value).map_err(|_| err("negative length in einsum plan"))
    };
    let n_inputs = read_len(&mut cursor, flat)?;
    let mut inputs = Vec::with_capacity(n_inputs);
    for _ in 0..n_inputs {
        let len = read_len(&mut cursor, flat)?;
        let end = cursor
            .checked_add(len)
            .ok_or_else(|| err("einsum plan length overflow"))?;
        let tokens = flat
            .get(cursor..end)
            .ok_or_else(|| err("truncated einsum plan operand"))?;
        inputs.push(tokens.to_vec());
        cursor = end;
    }
    let out_len = read_len(&mut cursor, flat)?;
    let out_end = cursor
        .checked_add(out_len)
        .ok_or_else(|| err("einsum plan length overflow"))?;
    let output = flat
        .get(cursor..out_end)
        .ok_or_else(|| err("truncated einsum plan output"))?
        .to_vec();
    cursor = out_end;
    if cursor != flat.len() {
        return Err(err("trailing tokens in einsum plan"));
    }
    Ok(ParsedSpec { inputs, output })
}

/// Expand implicit ellipsis labels from concrete operand ranks.
pub fn expand_plan(
    parsed: &ParsedSpec,
    operand_ranks: &[usize],
) -> Result<ExpandedPlan, EinsumError> {
    if parsed.inputs.len() != operand_ranks.len() {
        return Err(err(format!(
            "operand count mismatch: plan expects {} operands, got {}",
            parsed.inputs.len(),
            operand_ranks.len()
        )));
    }
    let mut ellipsis_rank: Option<usize> = None;
    let mut inputs = Vec::with_capacity(parsed.inputs.len());
    for (operand_index, (tokens, &rank)) in
        parsed.inputs.iter().zip(operand_ranks.iter()).enumerate()
    {
        let named = tokens
            .iter()
            .filter(|&&token| token != ELLIPSIS_TOKEN)
            .count();
        let has_ellipsis = tokens.contains(&ELLIPSIS_TOKEN);
        let extra = if has_ellipsis {
            if rank < named {
                return Err(err(format!(
                    "operand {} rank {rank} is smaller than its {named} named indices",
                    operand_index + 1
                )));
            }
            let extra = rank - named;
            if let Some(expected) = ellipsis_rank {
                if expected != extra {
                    return Err(err(format!(
                        "ellipsis rank mismatch: expected {expected}, got {extra}"
                    )));
                }
            } else {
                ellipsis_rank = Some(extra);
            }
            extra
        } else {
            if rank != named {
                return Err(err(format!(
                    "operand {} rank {rank} does not match {named} subscript indices",
                    operand_index + 1
                )));
            }
            0
        };
        let mut labels = Vec::with_capacity(rank);
        for &token in tokens {
            if token == ELLIPSIS_TOKEN {
                labels.extend(256..256 + extra);
            } else {
                labels.push(usize::try_from(token).map_err(|_| err("bad label token"))?);
            }
        }
        inputs.push(labels);
    }
    let mut output = Vec::with_capacity(parsed.output.len() + ellipsis_rank.unwrap_or(0));
    for &token in &parsed.output {
        if token == ELLIPSIS_TOKEN {
            let rank =
                ellipsis_rank.ok_or_else(|| err("output ellipsis is not bound by any operand"))?;
            output.extend(256..256 + rank);
        } else {
            output.push(usize::try_from(token).map_err(|_| err("bad label token"))?);
        }
    }
    Ok(ExpandedPlan { inputs, output })
}

/// Display an expanded label for diagnostics.
pub fn label_name(label: usize) -> String {
    if label < 256 {
        char::from_u32(label as u32)
            .map(|ch| ch.to_string())
            .unwrap_or_else(|| format!("@{label}"))
    } else {
        format!("@{}", label - 256)
    }
}

/// Collect and validate the per-label extent shared by all operands.
pub fn collect_label_dims(
    operand_shapes: &[Vec<usize>],
    operand_labels: &[Vec<usize>],
) -> Result<HashMap<usize, usize>, EinsumError> {
    let mut dims: HashMap<usize, usize> = HashMap::new();
    for (shape, labels) in operand_shapes.iter().zip(operand_labels) {
        for (axis, &label) in labels.iter().enumerate() {
            let dim = *shape
                .get(axis)
                .ok_or_else(|| err("operand rank does not match expanded labels"))?;
            if let Some(existing) = dims.get(&label) {
                if *existing != dim {
                    return Err(err(format!(
                        "Unsatisfied dimension constraint 'einsum index {}': {} vs {}",
                        label_name(label),
                        existing,
                        dim
                    )));
                }
            } else {
                dims.insert(label, dim);
            }
        }
    }
    Ok(dims)
}

/// Product of the extents of `labels` (empty product is 1).
pub fn dims_product(labels: &[usize], dims: &HashMap<usize, usize>) -> usize {
    labels
        .iter()
        .map(|label| dims.get(label).copied().unwrap_or(1))
        .product()
}

/// `(out_shape, out_labels, flattened_source_indices)` for diagonal gather.
pub type DiagonalLayout = (Vec<usize>, Vec<usize>, Vec<usize>);

/// Compute diagonal gather layout for repeated labels within one operand.
///
/// Returns `Ok(None)` when every label occurs at most once.
pub fn diagonal_layout(
    shape: &[usize],
    labels: &[usize],
) -> Result<Option<DiagonalLayout>, EinsumError> {
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for (axis, &label) in labels.iter().enumerate() {
        groups.entry(label).or_default().push(axis);
    }
    if groups.values().all(|axes| axes.len() <= 1) {
        return Ok(None);
    }
    for axes in groups.values().filter(|axes| axes.len() > 1) {
        let dim = shape[axes[0]];
        for &axis in axes {
            if shape[axis] != dim {
                return Err(err(format!(
                    "diagonal axes have incompatible dimensions: {} vs {}",
                    dim, shape[axis]
                )));
            }
        }
    }
    let mut keep_axes = Vec::new();
    let mut out_labels = Vec::new();
    let mut label_to_out = HashMap::new();
    for (axis, &label) in labels.iter().enumerate() {
        if let std::collections::hash_map::Entry::Vacant(slot) = label_to_out.entry(label) {
            let position = keep_axes.len();
            slot.insert(position);
            keep_axes.push(axis);
            out_labels.push(label);
        }
    }
    let out_shape: Vec<usize> = keep_axes.iter().map(|&axis| shape[axis]).collect();
    let numel: usize = if out_shape.is_empty() {
        1
    } else {
        out_shape.iter().product()
    };
    let mut indices = Vec::with_capacity(numel);
    for flat in 0..numel {
        let out_coords = unravel(flat, &out_shape);
        let mut input_coords = vec![0usize; labels.len()];
        for (axis, &label) in labels.iter().enumerate() {
            input_coords[axis] = out_coords[label_to_out[&label]];
        }
        let mut flat_index = 0usize;
        for (&coord, &dim) in input_coords.iter().zip(shape.iter()) {
            flat_index = flat_index * dim + coord;
        }
        indices.push(flat_index);
    }
    Ok(Some((out_shape, out_labels, indices)))
}

fn unravel(mut index: usize, shape: &[usize]) -> Vec<usize> {
    let mut coords = vec![0usize; shape.len()];
    for position in (0..shape.len()).rev() {
        let dim = shape[position].max(1);
        coords[position] = index % dim;
        index /= dim;
    }
    coords
}

/// Compute adjacent axis swaps that permute `current` into `target`.
pub fn permutation_swaps(
    current: &[usize],
    target: &[usize],
) -> Result<Vec<(usize, usize)>, EinsumError> {
    if current.len() != target.len() {
        return Err(err(format!(
            "permutation rank mismatch: {} labels vs {} target labels",
            current.len(),
            target.len()
        )));
    }
    let mut order = current.to_vec();
    let mut swaps = Vec::new();
    for (target_position, &label) in target.iter().enumerate() {
        let Some(mut current_position) = order.iter().position(|&item| item == label) else {
            return Err(err(format!(
                "permutation target label '{}' is absent from operand",
                label_name(label)
            )));
        };
        while current_position > target_position {
            let left = current_position - 1;
            let right = current_position;
            swaps.push((left, right));
            order.swap(left, right);
            current_position -= 1;
        }
    }
    Ok(swaps)
}
