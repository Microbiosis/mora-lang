//! Runtime materialization adapter for neutral Control SSA constants.

use crate::common::builtins::BuiltinKind;
use crate::mir::control::{BuiltinFnId, ControlConst};

use super::Value;

/// Materialize a neutral [`ControlConst`] into the runtime value representation.
pub fn control_const_to_value(constant: &ControlConst) -> Value {
    match constant {
        ControlConst::Nil => Value::Nil,
        ControlConst::Bool(value) => Value::Bool(*value),
        ControlConst::Int(value) => Value::Int(*value),
        ControlConst::Float(value) => Value::Float(*value),
        ControlConst::Scalar(value) => Value::Scalar(*value),
        ControlConst::String(value) => Value::String(value.clone()),
        ControlConst::Bytes(value) => Value::Bytes(super::bytes::Bytes::from_slice(value)),
        ControlConst::Char(value) => Value::Char(*value),
        ControlConst::BuiltinFn(id) => Value::Builtin(builtin_kind(*id)),
        ControlConst::BuiltinModule(kind) => Value::Builtin(*kind),
        ControlConst::MissingArg => Value::MissingArg,
    }
}

fn builtin_kind(id: BuiltinFnId) -> BuiltinKind {
    match id {
        BuiltinFnId::Print => BuiltinKind::Print,
        BuiltinFnId::Range => BuiltinKind::Range,
        BuiltinFnId::Len => BuiltinKind::Len,
        BuiltinFnId::Tail => BuiltinKind::Tail,
        _ => BuiltinKind::FreeFn(id.name()),
    }
}
