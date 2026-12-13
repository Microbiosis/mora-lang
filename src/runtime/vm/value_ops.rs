//! v0.110.0: Pure value helpers for indexing, compiled pattern matching, trait boxing,
//! and `eval` assertions.
//!
//! These helpers never push VM frames and never touch the runtime environment: the only
//! optional side effect is recording onto the autograd tape the caller passes in.

mod pattern;

pub use pattern::match_pattern;
pub(crate) use pattern::match_pattern_slot;

use crate::error::{MoraError, MoraResult};
use crate::runtime::autograd::AutogradContext;
use crate::runtime::value::Value;
use crate::runtime::value_ops::{dynamic_type_name, type_name, values_equal};

/// Validate and truncate an index into `0..len` using exact source-facing error contracts.
fn checked_index(n: f64, len: usize, what: &str) -> MoraResult<usize> {
    if n.is_nan() {
        return Err(MoraError::Runtime(format!(
            "{what}: NaN is not a valid index"
        )));
    }
    if n < 0.0 {
        return Err(MoraError::Runtime(format!("negative {what}: {n}")));
    }
    if n >= len as f64 {
        return Err(MoraError::Runtime(format!(
            "{what} {n} out of bounds (len {len})"
        )));
    }
    Ok(n as usize)
}

fn char_at(s: &str, i: usize) -> MoraResult<Value> {
    s.chars().nth(i).map(Value::Char).ok_or_else(|| {
        MoraError::Runtime(format!(
            "string index {} out of bounds (len {})",
            i,
            s.chars().count()
        ))
    })
}

/// Evaluate `obj[idx]` for lists, strings (Unicode scalar indexing), dicts, and tensors.
pub fn index_value(obj: &Value, idx: &Value) -> MoraResult<Value> {
    index_value_tracked(obj, idx, None)
}

/// Evaluate `obj[idx]` with negative tensor indexing and optional reverse-mode autograd tracking.
pub fn index_value_tracked(
    obj: &Value,
    idx: &Value,
    autograd: Option<&mut AutogradContext>,
) -> MoraResult<Value> {
    match (obj, idx) {
        (Value::List(list), Value::Int(i)) => {
            let i = checked_index(*i as f64, list.len(), "index")?;
            list.get(i).cloned().ok_or_else(|| {
                MoraError::Runtime(format!("index {} out of bounds (len {})", i, list.len()))
            })
        }
        (Value::List(list), Value::Float(n)) => {
            let i = checked_index(*n, list.len(), "index")?;
            list.get(i).cloned().ok_or_else(|| {
                MoraError::Runtime(format!("index {} out of bounds (len {})", i, list.len()))
            })
        }
        (Value::List(list), Value::Scalar(s)) => {
            let i = checked_index(s.as_f64(), list.len(), "index")?;
            list.get(i).cloned().ok_or_else(|| {
                MoraError::Runtime(format!("index {} out of bounds (len {})", i, list.len()))
            })
        }
        (Value::Dict(map), Value::String(key)) => Ok(map.get(key).cloned().unwrap_or(Value::Nil)),
        (Value::String(s), Value::Int(i)) => {
            let i = checked_index(*i as f64, s.chars().count(), "string index")?;
            char_at(s, i)
        }
        (Value::String(s), Value::Float(n)) => {
            let i = checked_index(*n, s.chars().count(), "string index")?;
            char_at(s, i)
        }
        (Value::Bytes(b), idx) => crate::runtime::builtins::bytes::index_bytes_value(b, idx),
        (Value::Tensor(t), Value::Int(i)) => t.index_axis0_tracked(*i as isize, autograd),
        (Value::Tensor(t), Value::Float(n)) => {
            if n.is_nan() || !n.is_finite() {
                return Err(MoraError::Runtime(format!(
                    "tensor index: {n} is not a valid index"
                )));
            }
            t.index_axis0_tracked(*n as isize, autograd)
        }
        (Value::Tensor(t), Value::Scalar(s)) => {
            let n = s.as_f64();
            if n.is_nan() || !n.is_finite() {
                return Err(MoraError::Runtime(format!(
                    "tensor index: {n} is not a valid index"
                )));
            }
            t.index_axis0_tracked(n as isize, autograd)
        }
        _ => Err(MoraError::Runtime(format!(
            "cannot index {} with {}",
            type_name(obj),
            type_name(idx)
        ))),
    }
}

/// Update a nominal struct field by name using copy-on-write slot storage.
pub fn field_assign_value(obj: &mut Value, field: &Value, val: Value) -> MoraResult<()> {
    match (obj, field) {
        (Value::StructInstance { fields, def, .. }, Value::String(name)) => {
            let slot = def.field_index(name).ok_or_else(|| {
                MoraError::Runtime(format!("struct '{}' has no field '{name}'", def.name))
            })?;
            fields.set_slot_cow(slot, val);
            Ok(())
        }
        (other, _) => Err(MoraError::Runtime(format!(
            "cannot assign a field on {}",
            type_name(other)
        ))),
    }
}

/// Update `obj[idx] = val` in place for lists and dicts.
pub fn index_assign_value(obj: &mut Value, idx: &Value, val: &Value) -> MoraResult<()> {
    index_assign_value_fbip(obj, idx, val.clone(), None)
}

/// P6-1 Perceus/FBIP: Update `obj[idx] = val` reusing uniquely-owned `List` / `Dict` storage in place.
pub fn index_assign_value_fbip(
    obj: &mut Value,
    idx: &Value,
    val: Value,
    fbip_stats: Option<&crate::runtime::fbip::FbipCounters>,
) -> MoraResult<()> {
    match (obj, idx) {
        (Value::List(list), Value::Int(i)) => {
            let i = checked_index(*i as f64, list.len(), "index")?;
            if i >= list.len() {
                Err(MoraError::Runtime(format!(
                    "index {} out of bounds (len {})",
                    i,
                    list.len()
                )))
            } else {
                let owned = std::mem::take(list);
                let (updated, reused) = owned.set_owned(i, val);
                if reused && let Some(stats) = fbip_stats {
                    stats.on_list_reuse();
                }
                *list = updated;
                Ok(())
            }
        }
        (Value::List(list), Value::Float(n)) => {
            let i = checked_index(*n, list.len(), "index")?;
            if i >= list.len() {
                Err(MoraError::Runtime(format!(
                    "index {} out of bounds (len {})",
                    i,
                    list.len()
                )))
            } else {
                let owned = std::mem::take(list);
                let (updated, reused) = owned.set_owned(i, val);
                if reused && let Some(stats) = fbip_stats {
                    stats.on_list_reuse();
                }
                *list = updated;
                Ok(())
            }
        }
        (Value::Dict(map), Value::String(key)) => {
            let reused = map.insert_mut(key.clone(), val);
            if reused && let Some(stats) = fbip_stats {
                stats.on_dict_reuse();
            }
            Ok(())
        }
        (Value::Bytes(b), idx) => {
            crate::runtime::builtins::bytes::index_assign_bytes_fbip(b, idx, val, fbip_stats)
        }
        _ => Err(MoraError::Runtime(
            "cannot index assign with given object and index".to_string(),
        )),
    }
}

/// Box `val` into a `Value::TraitObject` with its concrete runtime type name.
pub fn make_dyn_trait(val: Value, trait_name: &str, generics: &[String]) -> Value {
    let for_type = dynamic_type_name(&val);
    Value::TraitObject {
        for_generics: Vec::new(),
        trait_generics: generics.to_vec(),
        for_type,
        trait_name: trait_name.to_string(),
        data: Box::new(val),
    }
}

/// Evaluate `eval "..." given: expr expect: expr1, ...` assertions.
pub fn eval_assert(
    name: &str,
    given_val: &Value,
    expect_vals: &[Value],
    tolerance: Option<f64>,
) -> MoraResult<()> {
    for expect_val in expect_vals {
        let pass = if let Some(tol) = tolerance {
            match (given_val, expect_val) {
                (Value::Float(g), Value::Float(e)) => (g - e).abs() <= tol,
                (Value::Int(g), Value::Int(e)) => (*g as f64 - *e as f64).abs() <= tol,
                (Value::Int(g), Value::Float(e)) => (*g as f64 - *e).abs() <= tol,
                (Value::Float(g), Value::Int(e)) => (*g - *e as f64).abs() <= tol,
                _ => values_equal(given_val, expect_val),
            }
        } else {
            values_equal(given_val, expect_val)
        };
        if !pass {
            return Err(MoraError::Runtime(format!(
                "eval '{}': assertion failed: given {:?}, expected {:?}",
                name, given_val, expect_val
            )));
        }
    }
    eprintln!("eval '{}': PASSED", name);
    Ok(())
}
