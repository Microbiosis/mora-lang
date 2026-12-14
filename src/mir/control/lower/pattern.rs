//! 模式降低：HirPattern 到 CompiledPattern 的递归编译，并把模式变量绑定到当前臂的局部槽。

use crate::common::Literal;
use crate::hir::HirPattern;
use crate::mir::control::ir::{CompiledPattern, PatternTarget};

use super::state::{ProgramLowerer, ScopeStack};

/// 把模式递归编译为 CompiledPattern，模式变量绑定进当前词法作用域的局部槽。
pub(super) fn compile_pattern(
    stack: &mut ScopeStack,
    prog: &mut ProgramLowerer<'_>,
    pat: &HirPattern,
) -> CompiledPattern {
    match pat {
        HirPattern::Wildcard => CompiledPattern::Wildcard,
        HirPattern::Variable(name) => {
            let slot = if let Some(existing) = stack
                .current_mut()
                .local_scopes
                .last()
                .and_then(|top| top.get(name))
                .copied()
            {
                existing
            } else {
                stack.current_mut().bind_block_local(name, prog)
            };
            CompiledPattern::Bind(PatternTarget::Local(slot))
        }
        HirPattern::Literal(lit) => match lit {
            Literal::Nil(_) => CompiledPattern::Nil,
            Literal::Bool(b, _) => CompiledPattern::Bool(*b),
            Literal::Int(i, _) => CompiledPattern::Int(*i),
            Literal::TypedInt(i, dt, _) => {
                match crate::common::ScalarValue::from_i64_checked(*i, *dt) {
                    Ok(s) => CompiledPattern::Scalar(s),
                    Err(_) => CompiledPattern::Int(dt.quantize_i64(*i)),
                }
            }
            Literal::Float(f, _) => CompiledPattern::Float(*f),
            Literal::TypedFloat(f, dt, _) => {
                match crate::common::ScalarValue::from_f64_quantized(*f, *dt) {
                    Some(s) => CompiledPattern::Scalar(s),
                    None => CompiledPattern::Float(dt.quantize_f64(*f)),
                }
            }
            Literal::Char(c, _) => CompiledPattern::Char(*c),
            Literal::String(s, _) => CompiledPattern::String(s.clone()),
            Literal::Bytes(b, _) => CompiledPattern::Bytes(b.clone()),
        },
        HirPattern::Tuple(items) => CompiledPattern::Tuple(
            items
                .iter()
                .map(|p| compile_pattern(stack, prog, p))
                .collect(),
        ),
        HirPattern::List { head, tail } => CompiledPattern::ListCons {
            head: Box::new(compile_pattern(stack, prog, head)),
            tail: Box::new(compile_pattern(stack, prog, tail)),
        },
        HirPattern::ListVec { elements, rest } => CompiledPattern::ListVec {
            elements: elements
                .iter()
                .map(|p| compile_pattern(stack, prog, p))
                .collect(),
            rest: rest
                .as_ref()
                .map(|r| Box::new(compile_pattern(stack, prog, r))),
        },
        HirPattern::Dict { required, rest } => CompiledPattern::Dict {
            required: required
                .iter()
                .map(|(k, p)| (prog.intern(k), compile_pattern(stack, prog, p)))
                .collect(),
            rest: *rest,
        },
        HirPattern::TypeAscription { name, pattern } => CompiledPattern::TypeAscription {
            ty_sym: prog.intern(name),
            inner: Box::new(compile_pattern(stack, prog, pattern)),
        },
        HirPattern::Variant {
            enum_name,
            variant,
            fields,
        } => CompiledPattern::Variant {
            enum_sym: enum_name.as_deref().map(|n| prog.intern(n)),
            variant_sym: prog.intern(variant),
            fields: fields
                .iter()
                .map(|p| compile_pattern(stack, prog, p))
                .collect(),
        },
        HirPattern::Struct { name, fields, rest } => CompiledPattern::Struct {
            name_sym: prog.intern(name),
            fields: fields
                .iter()
                .map(|(k, p)| (prog.intern(k), compile_pattern(stack, prog, p)))
                .collect(),
            rest: *rest,
        },
    }
}
