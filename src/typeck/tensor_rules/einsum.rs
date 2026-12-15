//! P6-5: compile-time Einstein summation (`einsum("spec", t1, t2, ...)`) rule.
//!
//! Parses and validates the subscript specification at compile time, checks static
//! rank / dimension / dtype / device alignment through `omega`, and synthesizes the
//! exact output `Tensor<DType, [OutDims...], Device>` type.

use std::collections::{HashMap, HashSet};

use crate::common::Span;
use crate::common::omega::dims_equiv;
use crate::common::types::{DeviceType, DimExpr, ShapeType, Type};
use crate::typeck::solver::error::TypeError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Subscript {
    Index(char),
    Ellipsis,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Label {
    Index(char),
    Ellipsis(usize),
}

#[derive(Debug, Clone)]
struct ParsedEinsum {
    inputs: Vec<Vec<Subscript>>,
    output: Vec<Subscript>,
}

fn invalid_spec(spec: &str, reason: impl Into<String>, span: Span) -> TypeError {
    TypeError::InvalidEinsumSpec {
        spec: spec.to_string(),
        reason: reason.into(),
        span: Some(span),
    }
}

fn parse_einsum(spec: &str, span: Span) -> Result<ParsedEinsum, TypeError> {
    let compact: String = spec.chars().filter(|ch| !ch.is_whitespace()).collect();
    let arrows = compact.matches("->").count();
    if arrows != 1 {
        return Err(invalid_spec(
            spec,
            "expected exactly one '->' between inputs and output",
            span,
        ));
    }
    let (lhs, rhs) = compact
        .split_once("->")
        .ok_or_else(|| invalid_spec(spec, "missing '->'", span))?;
    if lhs.is_empty() {
        return Err(invalid_spec(
            spec,
            "einsum requires at least one input operand",
            span,
        ));
    }
    let inputs = lhs
        .split(',')
        .map(|operand| parse_subscript_list(operand, spec, false, span))
        .collect::<Result<Vec<_>, _>>()?;
    if inputs.iter().any(|operand| operand.is_empty()) {
        return Err(invalid_spec(spec, "empty einsum operand", span));
    }
    let output = parse_subscript_list(rhs, spec, true, span)?;

    let mut input_indices: HashSet<char> = HashSet::new();
    let mut input_has_ellipsis = false;
    for operand in &inputs {
        for sub in operand {
            match sub {
                Subscript::Index(index) => {
                    input_indices.insert(*index);
                }
                Subscript::Ellipsis => input_has_ellipsis = true,
            }
        }
    }
    let mut output_seen: HashSet<char> = HashSet::new();
    let mut output_has_ellipsis = false;
    for sub in &output {
        match sub {
            Subscript::Index(index) => {
                if !input_indices.contains(index) {
                    return Err(invalid_spec(
                        spec,
                        format!("output index '{index}' is not bound by any operand"),
                        span,
                    ));
                }
                if !output_seen.insert(*index) {
                    return Err(invalid_spec(
                        spec,
                        format!("output index '{index}' is repeated"),
                        span,
                    ));
                }
            }
            Subscript::Ellipsis => {
                if !input_has_ellipsis {
                    return Err(invalid_spec(
                        spec,
                        "output ellipsis '...' is not bound by any operand",
                        span,
                    ));
                }
                if output_has_ellipsis {
                    return Err(invalid_spec(spec, "repeated '...' in output", span));
                }
                output_has_ellipsis = true;
            }
        }
    }
    Ok(ParsedEinsum { inputs, output })
}

fn parse_subscript_list(
    text: &str,
    spec: &str,
    is_output: bool,
    span: Span,
) -> Result<Vec<Subscript>, TypeError> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut seen_ellipsis = false;
    let mut seen_named: HashSet<char> = HashSet::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'.' {
            if bytes.get(index..index + 3) != Some(b"...") {
                return Err(invalid_spec(
                    spec,
                    "malformed ellipsis: expected '...'",
                    span,
                ));
            }
            if seen_ellipsis {
                return Err(invalid_spec(
                    spec,
                    "repeated ellipsis in one subscript",
                    span,
                ));
            }
            seen_ellipsis = true;
            out.push(Subscript::Ellipsis);
            index += 3;
            if bytes.get(index) == Some(&b'.') {
                return Err(invalid_spec(spec, "malformed ellipsis: extra '.'", span));
            }
            continue;
        }
        if !byte.is_ascii_alphabetic() {
            return Err(invalid_spec(
                spec,
                format!("invalid subscript character '{}'", byte as char),
                span,
            ));
        }
        let index_char = byte as char;
        if is_output && !seen_named.insert(index_char) {
            return Err(invalid_spec(
                spec,
                format!("output index '{index_char}' is repeated"),
                span,
            ));
        }
        out.push(Subscript::Index(index_char));
        index += 1;
    }
    Ok(out)
}

fn dims_compatible(left: &DimExpr, right: &DimExpr) -> bool {
    let left = left.simplify();
    let right = right.simplify();
    left == right
        || dims_equiv(&left, &right)
        || matches!(left, DimExpr::Symbolic(ref name) if name == "_")
        || matches!(right, DimExpr::Symbolic(ref name) if name == "_")
}

fn dtype_compatible(left: &Type, right: &Type) -> bool {
    left.name() == right.name()
        || matches!(left, Type::Any | Type::Unknown)
        || matches!(right, Type::Any | Type::Unknown)
}

fn device_compatible(left: &DeviceType, right: &DeviceType) -> bool {
    left == right || matches!(left, DeviceType::Any) || matches!(right, DeviceType::Any)
}

/// Infer the exact static output type of `einsum(spec, operands...)`.
pub fn infer_einsum(spec: &str, operands: &[Type], span: Span) -> Result<Type, TypeError> {
    let parsed = parse_einsum(spec, span)?;
    if parsed.inputs.len() != operands.len() {
        return Err(invalid_spec(
            spec,
            format!(
                "operand count mismatch: spec expects {} operands, got {}",
                parsed.inputs.len(),
                operands.len()
            ),
            span,
        ));
    }
    let mut dtype: Option<Type> = None;
    let mut device: Option<DeviceType> = None;
    let mut label_dims: HashMap<Label, DimExpr> = HashMap::new();
    let mut ellipsis_rank: Option<usize> = None;

    for (operand_index, (subscript, operand_ty)) in parsed.inputs.iter().zip(operands).enumerate() {
        let (operand_dtype, shape, operand_device) = match operand_ty {
            Type::Tensor {
                dtype,
                shape,
                device,
            } => (dtype.as_ref(), shape, device),
            Type::Unknown | Type::Any => return Ok(Type::Unknown),
            other => {
                return Err(invalid_spec(
                    spec,
                    format!(
                        "operand {} must be a statically shaped Tensor, got {}",
                        operand_index + 1,
                        other.name()
                    ),
                    span,
                ));
            }
        };
        if let Some(first) = &dtype {
            if !dtype_compatible(first, operand_dtype) {
                return Err(TypeError::UnificationFailure {
                    expected: format!("matching einsum operand dtype (first: {})", first.name()),
                    got: operand_dtype.name(),
                    span: Some(span),
                });
            }
        } else {
            dtype = Some(operand_dtype.clone());
        }
        if let Some(first) = &device {
            if !device_compatible(first, operand_device) {
                return Err(TypeError::UnificationFailure {
                    expected: format!("matching einsum operand device (first: {first:?})"),
                    got: format!("{operand_device:?}"),
                    span: Some(span),
                });
            }
        } else {
            device = Some(operand_device.clone());
        }
        let ShapeType::Ranked(operand_dims) = shape else {
            return Err(invalid_spec(
                spec,
                format!(
                    "operand {} must have a statically known rank (unranked Tensor)",
                    operand_index + 1
                ),
                span,
            ));
        };
        let named_count = subscript
            .iter()
            .filter(|item| matches!(item, Subscript::Index(_)))
            .count();
        let ellipsis_count = if subscript.contains(&Subscript::Ellipsis) {
            if operand_dims.len() < named_count {
                return Err(invalid_spec(
                    spec,
                    format!(
                        "operand {} rank {} is smaller than its {} named indices",
                        operand_index + 1,
                        operand_dims.len(),
                        named_count
                    ),
                    span,
                ));
            }
            operand_dims.len() - named_count
        } else {
            if operand_dims.len() != named_count {
                return Err(invalid_spec(
                    spec,
                    format!(
                        "operand {} rank {} does not match {} subscript indices",
                        operand_index + 1,
                        operand_dims.len(),
                        named_count
                    ),
                    span,
                ));
            }
            0
        };
        if subscript.contains(&Subscript::Ellipsis) {
            if let Some(expected) = ellipsis_rank {
                if expected != ellipsis_count {
                    return Err(invalid_spec(
                        spec,
                        format!(
                            "ellipsis rank mismatch: operand 1 has {expected}, operand {} has {ellipsis_count}",
                            operand_index + 1
                        ),
                        span,
                    ));
                }
            } else {
                ellipsis_rank = Some(ellipsis_count);
            }
        }
        let mut dim_index = 0usize;
        for sub in subscript {
            match sub {
                Subscript::Index(index) => {
                    let dim = operand_dims[dim_index].clone();
                    dim_index += 1;
                    let label = Label::Index(*index);
                    if let Some(existing) = label_dims.get(&label) {
                        if !dims_compatible(existing, &dim) {
                            return Err(TypeError::UnsatisfiedDimConstraint {
                                constraint: format!("einsum index '{index}' dimension equality"),
                                context: format!(
                                    "index '{index}' has incompatible dimensions {} and {} in spec '{spec}'",
                                    existing, dim
                                ),
                                span: Some(span),
                            });
                        }
                    } else {
                        label_dims.insert(label, dim);
                    }
                }
                Subscript::Ellipsis => {
                    for position in 0..ellipsis_count {
                        let dim = operand_dims[dim_index].clone();
                        dim_index += 1;
                        let label = Label::Ellipsis(position);
                        if let Some(existing) = label_dims.get(&label) {
                            if !dims_compatible(existing, &dim) {
                                return Err(TypeError::UnsatisfiedDimConstraint {
                                    constraint: format!(
                                        "einsum ellipsis dimension {position} equality"
                                    ),
                                    context: format!(
                                        "ellipsis dimension {position} has incompatible dimensions {} and {} in spec '{spec}'",
                                        existing, dim
                                    ),
                                    span: Some(span),
                                });
                            }
                        } else {
                            label_dims.insert(label, dim);
                        }
                    }
                }
            }
        }
    }

    let mut output_dims = Vec::new();
    for sub in &parsed.output {
        match sub {
            Subscript::Index(index) => {
                let Some(dim) = label_dims.get(&Label::Index(*index)) else {
                    return Err(invalid_spec(
                        spec,
                        format!("output index '{index}' is not bound by any operand"),
                        span,
                    ));
                };
                output_dims.push(dim.clone());
            }
            Subscript::Ellipsis => {
                let Some(rank) = ellipsis_rank else {
                    return Err(invalid_spec(
                        spec,
                        "output ellipsis '...' is not bound by any operand",
                        span,
                    ));
                };
                for position in 0..rank {
                    let Some(dim) = label_dims.get(&Label::Ellipsis(position)) else {
                        return Err(invalid_spec(
                            spec,
                            format!("ellipsis dimension {position} is not bound by any operand"),
                            span,
                        ));
                    };
                    output_dims.push(dim.clone());
                }
            }
        }
    }

    let dtype = dtype.unwrap_or(Type::Unknown);
    let device = device.unwrap_or(DeviceType::Any);
    Ok(Type::Tensor {
        dtype: Box::new(dtype),
        shape: ShapeType::Ranked(output_dims),
        device,
    })
}
