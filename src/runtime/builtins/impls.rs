//! v0.110.0: `call_builtin_*` — 运行期自由函数（builtin）的具体实现。
//!
//! 按 concern 拆分：本模块只承载各 `call_builtin_*` 的实现，运行期路由
//! （`BuiltinFnId` → 实现）由 `src/runtime/vm/builtins.rs` 承担。无法在此
//! 直接求值的 builtin（`apply` / `swap` / `into` /
//! `tcp_connect` / `tcp_listen` / `jvp` / `trace_dag` / `kv_allocator` /
//! `memory_pool`）在此返回 `None`，交回 VM 自行分派。
//! `testcase!` 宏定义在本模块根（`builtins/mod.rs`）。

use std::sync::Arc;

use crate::common::sync::Mutex;

use super::*;
use crate::error::{MoraError, MoraResult};
use crate::runtime::value::Value;

/// D327：取一元内建的**唯一**实参入口。
///
/// 修前 `str` / `int` / `float` / `bool` / `atom` 五处都是
/// `args.first().cloned().unwrap_or(Value::Nil)` —— 少传参数时**静默**
/// 当成 `nil` 继续算：`str()` → `"nil"`、`bool()` → `false`、
/// `atom()` → `Atom(Nil)`，而 `int()` / `float()` 因为随后撞上
/// 「nil 不可转换」才**碰巧**报错（且文案误导，说「does not accept nil」，
/// 真实原因是「没给参数」）。
///
/// 方向由既有证据钉死，不需要另作选择：`typeck/hm/builtin.rs` 把这五个
/// 全部登记成**一元**箭头（`str: α → String` 等），同族的
/// `type_of()` / `deref()` / `methods_of()` / `len()` / `compose()`
/// 也全都对缺参报错。所以「缺参报错」是既有契约，本条只是让实现回到契约上。
fn require_1<T>(name: &str, first: Option<T>) -> MoraResult<T> {
    first.ok_or_else(|| MoraError::Runtime(format!("{name}() requires 1 argument")))
}

use crate::mir::control::BuiltinFnId;
use crate::runtime::CoreRuntime;

/// Dispatch stateless/core-only built-in functions; returns `None` for VM callback/eval builtins.
pub(crate) fn eval_pure_builtin(
    id: BuiltinFnId,
    core: &mut CoreRuntime,
    args: &mut Vec<Value>,
) -> Option<MoraResult<Value>> {
    match id {
        BuiltinFnId::Assert => Some(call_builtin_assert(args)),
        BuiltinFnId::AssertEq => Some(call_builtin_assert_eq(args)),
        BuiltinFnId::Print => Some(call_builtin_print(args)),
        BuiltinFnId::Range => Some(call_builtin_range(args)),
        BuiltinFnId::Len => Some(call_builtin_len(args)),
        BuiltinFnId::Str => Some(call_builtin_str(args)),
        BuiltinFnId::Int => Some(call_builtin_int(args)),
        BuiltinFnId::Float => Some(call_builtin_float(args)),
        BuiltinFnId::Bool => Some(call_builtin_bool(args)),
        BuiltinFnId::Bytes => Some(super::bytes::builtin_bytes_new(args)),
        BuiltinFnId::BytesConcat => Some(super::bytes::builtin_bytes_concat(args)),
        BuiltinFnId::BytesFromHex => Some(super::bytes::builtin_bytes_from_hex(args)),
        BuiltinFnId::TryBytesFromHex => Some(super::bytes::builtin_try_bytes_from_hex(args)),
        BuiltinFnId::Compose => Some(call_builtin_compose(args)),
        BuiltinFnId::Partial => Some(call_builtin_partial(args)),
        BuiltinFnId::Atom => Some(call_builtin_atom(args)),
        BuiltinFnId::Deref => Some(call_builtin_deref(args)),
        BuiltinFnId::TypeOf => Some(call_builtin_type_of(args)),
        BuiltinFnId::IsInstance => Some(call_builtin_is_instance(args)),
        BuiltinFnId::MethodsOf => Some(call_builtin_methods_of(args)),
        BuiltinFnId::Tail => Some(call_builtin_tail(args)),
        BuiltinFnId::Curry => Some(call_builtin_curry(args)),
        BuiltinFnId::Uncurry => Some(call_builtin_uncurry(args)),
        BuiltinFnId::Cons => Some(call_builtin_cons_owned(args)),
        BuiltinFnId::Car => Some(call_builtin_car(args)),
        BuiltinFnId::Cdr => Some(call_builtin_cdr(args)),
        BuiltinFnId::Channel => Some(call_builtin_channel(args)),
        BuiltinFnId::Context => Some(call_builtin_context(args)),
        BuiltinFnId::Sleep => Some(call_builtin_sleep_core(core, args)),
        BuiltinFnId::MergeWith => Some(call_builtin_merge_with_core(core, args)),
        BuiltinFnId::Gensym => Some(call_builtin_gensym_core(core, args)),
        BuiltinFnId::Tensor => Some(crate::runtime::value::tensor::call_builtin_tensor(args)),
        BuiltinFnId::Einsum => Some(call_builtin_einsum(args)),
        BuiltinFnId::Grad => Some(call_builtin_grad(args, false)),
        BuiltinFnId::ValueAndGrad => Some(call_builtin_grad(args, true)),
        BuiltinFnId::Ok => Some(call_builtin_result_variant_owned("Ok", args)),
        BuiltinFnId::Err => Some(call_builtin_result_variant_owned("Err", args)),
        BuiltinFnId::Swap
        | BuiltinFnId::Into
        | BuiltinFnId::Apply
        | BuiltinFnId::TcpConnect
        | BuiltinFnId::TcpListen
        | BuiltinFnId::TlsConnect
        | BuiltinFnId::TlsListen
        | BuiltinFnId::Jvp
        | BuiltinFnId::TraceDag
        | BuiltinFnId::TraceValueAndGradDag
        | BuiltinFnId::KvAllocator
        | BuiltinFnId::MemoryPool
        | BuiltinFnId::ProcessGroup
        | BuiltinFnId::TcpProcessGroup
        | BuiltinFnId::Profiler
        | BuiltinFnId::FbipStats
        | BuiltinFnId::FbipResetStats
        | BuiltinFnId::TryCall => None,
    }
}

/// P6-1: Zero-clone borrowed evaluation for read-only built-in functions (`is_borrowing_builtin`),
/// inspecting `RegSlot::Heap` payloads in place so borrowed arguments never bump inner `Arc` counts.
pub(crate) fn eval_borrowing_builtin_slots(
    id: BuiltinFnId,
    args: &[crate::runtime::vm::loans::CallArg<'_>],
) -> Option<MoraResult<crate::runtime::vm::RegSlot>> {
    use crate::runtime::vm::RegSlot;
    match id {
        BuiltinFnId::Len if args.len() == 1 => {
            if let Some(vref) = args[0].as_heap() {
                Some(call_builtin_len_ref(Some(vref)).map(RegSlot::Int))
            } else {
                let v = args[0].to_value();
                Some(call_builtin_len_ref(Some(&v)).map(RegSlot::Int))
            }
        }
        BuiltinFnId::TypeOf if args.len() == 1 => {
            let s = match args[0].as_heap() {
                Some(v) => crate::runtime::value_ops::dynamic_type_name(v),
                None => crate::runtime::value_ops::dynamic_type_name(&args[0].to_value()),
            };
            Some(Ok(RegSlot::from_value(Value::String(s))))
        }
        BuiltinFnId::IsInstance if args.len() == 2 => {
            let Some(Value::String(target)) = args[1].as_heap() else {
                return None;
            };
            let matched = match args[0].as_heap() {
                Some(v) => {
                    crate::runtime::value_ops::dynamic_type_name(v) == *target
                        || value_type_name(v) == target
                }
                None => {
                    let v = args[0].to_value();
                    crate::runtime::value_ops::dynamic_type_name(&v) == *target
                        || value_type_name(&v) == target
                }
            };
            Some(Ok(RegSlot::Bool(matched)))
        }
        BuiltinFnId::MethodsOf if args.len() == 1 => {
            let methods = match args[0].as_heap() {
                Some(v) => v.methods(),
                None => args[0].to_value().methods(),
            };
            Some(Ok(RegSlot::from_value(Value::List(
                methods.into_iter().map(Value::String).collect(),
            ))))
        }
        BuiltinFnId::Bool if args.len() == 1 => Some(Ok(RegSlot::Bool(args[0].is_truthy()))),
        BuiltinFnId::Str if args.len() == 1 => {
            let s = match args[0].as_heap() {
                Some(v) => v.to_string(),
                None => args[0].to_value().to_string(),
            };
            Some(Ok(RegSlot::from_value(Value::String(s))))
        }
        BuiltinFnId::BytesFromHex | BuiltinFnId::TryBytesFromHex => {
            super::bytes::eval_borrowing_bytes_builtin_slots(id, args)
        }
        _ => None,
    }
}

fn call_builtin_result_variant_owned(variant: &str, args: &mut Vec<Value>) -> MoraResult<Value> {
    if args.len() != 1 {
        return Err(MoraError::Runtime(format!(
            "{variant}() expects 1 argument, got {}",
            args.len()
        )));
    }
    let payload = std::mem::take(args);
    Ok(Value::EnumVariant {
        enum_name: "result".to_string(),
        variant: variant.to_string(),
        payload,
        const_args: Vec::new(),
    })
}

pub(crate) fn call_builtin_merge_with_core(
    core: &mut CoreRuntime,
    args: &[Value],
) -> MoraResult<Value> {
    let key = match args.first() {
        Some(Value::String(s)) => {
            testcase!(true, "merge_with: string key");
            s.clone()
        }
        _ => {
            return Err(MoraError::Runtime(
                "merge_with(key, strategy) expects string key".to_string(),
            ));
        }
    };
    let strat = match args.get(1) {
        Some(Value::String(s)) => {
            testcase!(true, "merge_with: string strategy");
            s.as_str()
        }
        _ => {
            return Err(MoraError::Runtime(
                "merge_with(key, strategy) expects string strategy".to_string(),
            ));
        }
    };
    let ms = match crate::common::builtins::MergeStrategy::from_name(strat) {
        Some(s) => s,
        None => {
            return Err(MoraError::Runtime(format!(
                "merge_with: unknown strategy '{}' (append/add/dict_union/grow_only_set/lww)",
                strat
            )));
        }
    };
    core.environment.set_merge_strategy(key, ms);
    Ok(Value::Nil)
}

pub(crate) fn call_builtin_print(args: &[Value]) -> MoraResult<Value> {
    let msg = args
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\t");
    println!("{}", msg);
    Ok(Value::Nil)
}

pub(crate) fn call_builtin_range(args: &[Value]) -> MoraResult<Value> {
    fn as_i64(v: &Value, which: &str) -> MoraResult<Option<i64>> {
        match v {
            Value::Float(n) => {
                if !n.is_finite() {
                    return Err(MoraError::Runtime(format!(
                        "range() {which} must be finite, got {n}"
                    )));
                }
                Ok(Some(*n as i64))
            }
            Value::Int(n) => Ok(Some(*n)),
            other => Err(MoraError::Runtime(format!(
                "range() {which} must be a number, got {}",
                crate::runtime::value_ops::type_name(other)
            ))),
        }
    }

    let (start, end) = match args.len() {
        0 => (0, 0),
        1 => (0, as_i64(&args[0], "end")?.unwrap_or(0)),
        _ => (
            as_i64(&args[0], "start")?.unwrap_or(0),
            as_i64(&args[1], "end")?.unwrap_or(0),
        ),
    };
    let step = match args.get(2) {
        Some(v) => as_i64(v, "step")?.unwrap_or(1),
        None => 1,
    };
    if step == 0 {
        return Err(MoraError::Runtime(
            "range() step must not be 0 (would never terminate)".to_string(),
        ));
    }
    let mut items = Vec::new();
    if step > 0 {
        let mut i = start;
        while i < end {
            items.push(Value::Int(i));
            i += step;
        }
    } else {
        let mut i = start;
        while i > end {
            items.push(Value::Int(i));
            i += step;
        }
    }
    Ok(Value::List(items.into()))
}

pub(crate) fn call_builtin_len_ref(arg: Option<&Value>) -> MoraResult<i64> {
    let len = match arg {
        Some(Value::List(list)) => {
            testcase!(true, "len: list");
            list.len()
        }
        Some(Value::String(s)) => {
            testcase!(true, "len: string");
            s.chars().count()
        }
        Some(Value::Bytes(b)) => {
            testcase!(true, "len: bytes");
            b.len()
        }
        Some(Value::Dict(map)) => {
            testcase!(true, "len: dict");
            map.len()
        }
        Some(Value::Channel(ch)) => {
            testcase!(true, "len: channel");
            ch.len()
        }
        Some(Value::Tensor(t)) => {
            testcase!(true, "len: tensor");
            t.shape.first().copied().unwrap_or(0)
        }
        _ => {
            return Err(MoraError::Runtime(
                "len() expects a list, string, dict, channel, or tensor".to_string(),
            ));
        }
    };
    Ok(len as i64)
}

pub(crate) fn call_builtin_len(args: &[Value]) -> MoraResult<Value> {
    call_builtin_len_ref(args.first()).map(Value::Int)
}

pub(crate) fn call_builtin_str(args: &[Value]) -> MoraResult<Value> {
    let v = require_1("str", args.first())?;
    testcase!(true, "str: any");
    Ok(Value::String(v.to_string()))
}

pub(crate) fn call_builtin_int(args: &[Value]) -> MoraResult<Value> {
    let v = require_1("int", args.first())?;
    let out = match v {
        Value::String(s) => {
            let t = s.trim();
            if let Ok(n) = t.parse::<i64>() {
                n
            } else {
                t.parse::<f64>()
                    .map(|f| f as i64)
                    .map_err(|_| MoraError::Runtime(format!("int() cannot parse string: {s:?}")))?
            }
        }
        Value::Float(f) => {
            if !f.is_finite() {
                return Err(MoraError::Runtime(format!(
                    "int() cannot convert non-finite float: {f}"
                )));
            }
            *f as i64
        }
        Value::Int(n) => *n,
        Value::Scalar(s) => {
            if let Some(n) = s.as_i64() {
                n
            } else {
                let f = s.as_f64();
                if !f.is_finite() {
                    return Err(MoraError::Runtime(format!(
                        "int() cannot convert non-finite scalar: {f}"
                    )));
                }
                f as i64
            }
        }
        Value::Bool(b) => {
            if *b {
                1
            } else {
                0
            }
        }
        other => {
            return Err(MoraError::Runtime(format!(
                "int() does not accept {}",
                crate::runtime::value_ops::type_name(other)
            )));
        }
    };
    testcase!(true, "int: coercion");
    Ok(Value::Int(out))
}

pub(crate) fn call_builtin_float(args: &[Value]) -> MoraResult<Value> {
    let v = require_1("float", args.first())?;
    let out = match v {
        Value::String(s) => s
            .trim()
            .parse::<f64>()
            .map_err(|_| MoraError::Runtime(format!("float() cannot parse string: {s:?}")))?,
        Value::Float(f) => *f,
        Value::Int(n) => *n as f64,
        Value::Scalar(s) => s.as_f64(),
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        other => {
            return Err(MoraError::Runtime(format!(
                "float() does not accept {}",
                crate::runtime::value_ops::type_name(other)
            )));
        }
    };
    testcase!(true, "float: coercion");
    Ok(Value::Float(out))
}

pub(crate) fn call_builtin_bool(args: &[Value]) -> MoraResult<Value> {
    let v = require_1("bool", args.first())?;
    testcase!(true, "bool: coercion");
    Ok(Value::Bool(crate::runtime::value_ops::is_truthy(v)))
}

pub(crate) fn call_builtin_compose(args: &[Value]) -> MoraResult<Value> {
    if args.is_empty() {
        return Err(MoraError::Runtime(
            "compose() requires at least 1 argument".to_string(),
        ));
    }
    Ok(Value::Compose(args.to_vec()))
}

pub(crate) fn call_builtin_partial(args: &[Value]) -> MoraResult<Value> {
    if args.is_empty() {
        return Err(MoraError::Runtime(
            "partial() requires at least 1 argument (the function)".to_string(),
        ));
    }
    let func = args[0].clone();
    let partial_args: Vec<Value> = args[1..].to_vec();
    Ok(Value::Partial(Box::new(func), partial_args))
}

fn call_builtin_atom(args: &mut [Value]) -> MoraResult<Value> {
    let first = require_1("atom", args.first_mut())?;
    let value = std::mem::replace(first, Value::Nil);
    Ok(Value::Atom(Arc::new(Mutex::new(value))))
}

pub(crate) fn call_builtin_deref(args: &[Value]) -> MoraResult<Value> {
    let value = args
        .first()
        .ok_or_else(|| MoraError::Runtime("deref() requires 1 argument".to_string()))?;
    match value {
        Value::Atom(arc) => Ok(arc.lock().clone()),
        _ => Err(MoraError::Runtime(
            "deref() argument must be an atom".to_string(),
        )),
    }
}

pub(crate) fn call_builtin_grad(args: &[Value], return_value: bool) -> MoraResult<Value> {
    let fname = if return_value {
        "value_and_grad"
    } else {
        "grad"
    };
    let func = args.first().cloned().ok_or_else(|| {
        MoraError::Runtime(format!(
            "{fname}(fn, argnums?) requires a callable function as first argument"
        ))
    })?;
    let is_callable = matches!(
        func,
        Value::Task { .. }
            | Value::Closure { .. }
            | Value::Compose(_)
            | Value::Partial(_, _)
            | Value::Curry { .. }
            | Value::Builtin(_)
            | Value::GradFn { .. }
    );
    if !is_callable {
        return Err(MoraError::Runtime(format!(
            "{fname}() expects a callable function, got {}",
            crate::runtime::value_ops::dynamic_type_name(&func)
        )));
    }
    let argnums = match args.get(1) {
        None | Some(Value::Nil) => vec![0usize],
        Some(Value::Int(i)) if *i >= 0 => vec![*i as usize],
        Some(Value::Float(f)) if f.is_finite() && *f >= 0.0 && f.fract() == 0.0 => {
            vec![*f as usize]
        }
        Some(Value::List(items)) => {
            if items.is_empty() {
                return Err(MoraError::Runtime(format!(
                    "{fname}() argnums list cannot be empty"
                )));
            }
            let mut out = Vec::with_capacity(items.len());
            for item in items.iter() {
                let idx = match item {
                    Value::Int(i) if *i >= 0 => *i as usize,
                    Value::Float(f) if f.is_finite() && *f >= 0.0 && f.fract() == 0.0 => {
                        *f as usize
                    }
                    other => {
                        return Err(MoraError::Runtime(format!(
                            "{fname}() argnums entries must be non-negative integers, got {}",
                            crate::runtime::value_ops::dynamic_type_name(other)
                        )));
                    }
                };
                if out.contains(&idx) {
                    return Err(MoraError::Runtime(format!(
                        "{fname}() duplicate argnum index {idx}"
                    )));
                }
                out.push(idx);
            }
            out
        }
        Some(other) => {
            return Err(MoraError::Runtime(format!(
                "{fname}() second argument `argnums` must be a non-negative integer or list of integers, got {}",
                crate::runtime::value_ops::dynamic_type_name(other)
            )));
        }
    };
    Ok(Value::GradFn {
        func: Box::new(func),
        argnums,
        return_value,
    })
}

pub(crate) fn call_builtin_type_of(args: &[Value]) -> MoraResult<Value> {
    let value = args
        .first()
        .ok_or_else(|| MoraError::Runtime("type_of() requires 1 argument".to_string()))?;
    Ok(Value::String(crate::runtime::value_ops::dynamic_type_name(
        value,
    )))
}

pub(crate) fn call_builtin_is_instance(args: &[Value]) -> MoraResult<Value> {
    if args.len() < 2 {
        return Err(MoraError::Runtime(
            "is_instance() requires 2 arguments".to_string(),
        ));
    }
    let value = &args[0];
    let target = match &args[1] {
        Value::String(s) => s.as_str(),
        _ => {
            return Err(MoraError::Runtime(
                "is_instance() second argument must be a string".to_string(),
            ));
        }
    };
    Ok(Value::Bool(
        crate::runtime::value_ops::dynamic_type_name(value) == target
            || value_type_name(value) == target,
    ))
}

pub(crate) fn call_builtin_methods_of(args: &[Value]) -> MoraResult<Value> {
    let value = args
        .first()
        .ok_or_else(|| MoraError::Runtime("methods_of() requires 1 argument".to_string()))?;
    let methods = value.methods();
    Ok(Value::List(
        methods.into_iter().map(Value::String).collect(),
    ))
}

pub(crate) fn call_builtin_tail(args: &[Value]) -> MoraResult<Value> {
    if args.len() < 2 {
        return Err(MoraError::Runtime(
            "tail() requires 2 arguments: path and max".to_string(),
        ));
    }
    let path = match &args[0] {
        Value::String(s) => s.clone(),
        other => {
            return Err(MoraError::Runtime(format!(
                "tail() first argument must be a string path, got {:?}",
                other
            )));
        }
    };
    let max =
        crate::runtime::builtins::required_num_arg(args, 1, "tail()", "second argument 'max'")?;
    if max < 0.0 {
        return Err(MoraError::Runtime(
            "tail() max must be non-negative".to_string(),
        ));
    }
    let max = max as usize;
    let content = std::fs::read_to_string(&path)
        .map_err(|e| MoraError::Io(format!("tail() cannot read '{}': {}", path, e)))?;
    let lines: Vec<&str> = content.lines().collect();
    let start = if lines.len() > max {
        lines.len() - max
    } else {
        0
    };
    Ok(Value::String(lines[start..].join("\n")))
}

pub(crate) fn call_builtin_curry(args: &[Value]) -> MoraResult<Value> {
    if args.len() < 2 {
        return Err(MoraError::Runtime(
            "curry(fn, arity) expects fn and arity".to_string(),
        ));
    }
    let fn_val = args[0].clone();
    let arity = match &args[1] {
        Value::Int(n) if *n < 0 => {
            return Err(MoraError::Runtime(format!(
                "curry: arity 不能为负数（得到 {n}）"
            )));
        }
        Value::Float(n) if *n < 0.0 => {
            return Err(MoraError::Runtime(format!(
                "curry: arity 不能为负数（得到 {n}）"
            )));
        }
        Value::Int(n) => *n as usize,
        Value::Float(n) => *n as usize,
        _ => {
            return Err(MoraError::Runtime(
                "curry: arity must be an integer".to_string(),
            ));
        }
    };
    if arity == 0 {
        return Err(MoraError::Runtime("curry: arity must be > 0".to_string()));
    }
    Ok(Value::Curry {
        func: Box::new(fn_val),
        arity,
        bound_args: Vec::new(),
    })
}

pub(crate) fn call_builtin_uncurry(args: &[Value]) -> MoraResult<Value> {
    if args.is_empty() {
        return Err(MoraError::Runtime(
            "uncurry(fn) expects a function argument".to_string(),
        ));
    }
    match &args[0] {
        Value::Curry { func, .. } => Ok((**func).clone()),
        _ => Ok(args[0].clone()),
    }
}

fn call_builtin_cons_owned(args: &mut Vec<Value>) -> MoraResult<Value> {
    if args.len() < 2 {
        return Err(MoraError::Runtime(
            "cons(car, cdr) expects 2 arguments".to_string(),
        ));
    }
    let mut it = args.drain(..2);
    let car = it.next().unwrap_or(Value::Nil);
    let cdr = it.next().unwrap_or(Value::Nil);
    Ok(Value::Cons {
        car: Box::new(car),
        cdr: Box::new(cdr),
    })
}

pub(crate) fn call_builtin_car(args: &[Value]) -> MoraResult<Value> {
    if args.is_empty() {
        return Err(MoraError::Runtime(
            "car(cell) expects a cons cell or list".to_string(),
        ));
    }
    match &args[0] {
        Value::Cons { car, .. } => Ok((**car).clone()),
        Value::List(items) => items
            .first()
            .cloned()
            .ok_or_else(|| MoraError::Runtime("car: empty list has no first element".to_string())),
        Value::Nil => Err(MoraError::Runtime(
            "car: cannot take car of Nil".to_string(),
        )),
        _ => Err(MoraError::Runtime(format!(
            "car: expected cons cell or list, got {}",
            args[0]
        ))),
    }
}

pub(crate) fn call_builtin_cdr(args: &[Value]) -> MoraResult<Value> {
    if args.is_empty() {
        return Err(MoraError::Runtime(
            "cdr(cell) expects a cons cell or list".to_string(),
        ));
    }
    match &args[0] {
        Value::Cons { cdr, .. } => Ok((**cdr).clone()),
        Value::List(items) => Ok(Value::List(items.slice(1, items.len()))),
        Value::Nil => Err(MoraError::Runtime(
            "cdr: cannot take cdr of Nil".to_string(),
        )),
        _ => Err(MoraError::Runtime(format!(
            "cdr: expected cons cell or list, got {}",
            args[0]
        ))),
    }
}

pub(crate) fn call_builtin_gensym_core(
    core: &mut CoreRuntime,
    args: &[Value],
) -> MoraResult<Value> {
    if !args.is_empty() {
        return Err(MoraError::Runtime(
            "gensym() expects no arguments".to_string(),
        ));
    }
    let n = core.session.gensym_counter;
    core.session.gensym_counter += 1;
    Ok(Value::String(format!("g{n}")))
}

pub(crate) fn call_builtin_channel(args: &[Value]) -> MoraResult<Value> {
    let cap = match args.first() {
        None | Some(Value::Nil) => 0usize,
        Some(v) => crate::runtime::value_ops::value_as_usize(v).ok_or_else(|| {
            MoraError::Runtime(format!(
                "channel(): capacity must be a non-negative integer, got {}",
                v
            ))
        })?,
    };
    Ok(Value::Channel(Arc::new(
        crate::runtime::scheduler::MoraChannel::new(cap),
    )))
}

pub(crate) fn call_builtin_context(args: &[Value]) -> MoraResult<Value> {
    if !args.is_empty() {
        return Err(MoraError::Runtime(
            "context() expects no arguments".to_string(),
        ));
    }
    Ok(Value::Context(
        crate::runtime::scheduler::TaskContext::root(),
    ))
}

pub(crate) fn call_builtin_sleep_core(core: &mut CoreRuntime, args: &[Value]) -> MoraResult<Value> {
    let Some(ms_val) = args.first() else {
        return Err(MoraError::Runtime(
            "sleep(ms) requires 1 numeric argument".to_string(),
        ));
    };
    let duration = crate::runtime::builtins::duration_from_ms(ms_val, "sleep")?;
    core.scheduler().block_on(
        core.reactor()
            .sleep(duration, core.session.task_context.as_ref()),
    )?;
    Ok(Value::Nil)
}

pub(crate) fn call_builtin_assert(args: &[Value]) -> MoraResult<Value> {
    if args.is_empty() || args.len() > 2 {
        return Err(MoraError::Runtime(format!(
            "assert(cond, msg?) expects 1 or 2 arguments, got {}",
            args.len()
        )));
    }
    let Value::Bool(cond) = args[0] else {
        return Err(MoraError::Runtime(format!(
            "assert(cond, msg?) expects bool as first argument, got {}",
            crate::runtime::value_ops::type_name(&args[0])
        )));
    };
    if let Some(msg_val) = args.get(1)
        && !matches!(msg_val, Value::String(_))
    {
        return Err(MoraError::Runtime(format!(
            "assert(cond, msg?) expects string as optional message, got {}",
            crate::runtime::value_ops::type_name(msg_val)
        )));
    }
    if cond {
        return Ok(Value::Nil);
    }
    match args.get(1) {
        Some(Value::String(msg)) if !msg.is_empty() => {
            Err(MoraError::Runtime(format!("Assertion failed: {msg}")))
        }
        _ => Err(MoraError::Runtime("Assertion failed".to_string())),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EinsumSub {
    Index(char),
    Ellipsis,
}

pub(crate) fn call_builtin_einsum(args: &[Value]) -> MoraResult<Value> {
    use crate::runtime::value::tensor::Tensor;
    use std::collections::HashMap;

    let spec = match args.first() {
        Some(Value::String(text)) => text.clone(),
        _ => {
            return Err(MoraError::Runtime(
                "einsum(spec, tensors...) expects a string literal specification".to_string(),
            ));
        }
    };
    let compact: String = spec.chars().filter(|ch| !ch.is_whitespace()).collect();
    if compact.matches("->").count() != 1 {
        return Err(MoraError::Runtime(format!(
            "InvalidEinsumSpec '{spec}': expected exactly one '->'"
        )));
    }
    let (lhs, rhs) = compact.split_once("->").expect("arrow counted above");
    let parse_side = |text: &str, output: bool| -> MoraResult<Vec<EinsumSub>> {
        let mut out = Vec::new();
        let bytes = text.as_bytes();
        let mut i = 0usize;
        let mut ellipsis = false;
        let mut seen = std::collections::HashSet::new();
        while i < bytes.len() {
            let byte = bytes[i];
            if byte == b'.' {
                if bytes.get(i..i + 3) != Some(b"...") {
                    return Err(MoraError::Runtime(format!(
                        "InvalidEinsumSpec '{spec}': malformed ellipsis"
                    )));
                }
                if ellipsis {
                    return Err(MoraError::Runtime(format!(
                        "InvalidEinsumSpec '{spec}': repeated ellipsis"
                    )));
                }
                ellipsis = true;
                out.push(EinsumSub::Ellipsis);
                i += 3;
                if bytes.get(i) == Some(&b'.') {
                    return Err(MoraError::Runtime(format!(
                        "InvalidEinsumSpec '{spec}': malformed ellipsis"
                    )));
                }
                continue;
            }
            if !byte.is_ascii_alphabetic() {
                return Err(MoraError::Runtime(format!(
                    "InvalidEinsumSpec '{spec}': invalid subscript '{}'",
                    byte as char
                )));
            }
            let ch = byte as char;
            if output && !seen.insert(ch) {
                return Err(MoraError::Runtime(format!(
                    "InvalidEinsumSpec '{spec}': repeated output index '{ch}'"
                )));
            }
            out.push(EinsumSub::Index(ch));
            i += 1;
        }
        Ok(out)
    };
    if lhs.is_empty() {
        return Err(MoraError::Runtime(format!(
            "InvalidEinsumSpec '{spec}': at least one operand required"
        )));
    }
    let inputs: Vec<Vec<EinsumSub>> = lhs
        .split(',')
        .map(|part| parse_side(part, false))
        .collect::<MoraResult<_>>()?;
    let output = parse_side(rhs, true)?;
    if inputs.len() != args.len().saturating_sub(1) {
        return Err(MoraError::Runtime(format!(
            "InvalidEinsumSpec '{spec}': operand count mismatch: expected {}, got {}",
            inputs.len(),
            args.len().saturating_sub(1)
        )));
    }
    let mut tensors: Vec<&Arc<Tensor>> = Vec::with_capacity(inputs.len());
    for value in &args[1..] {
        match value {
            Value::Tensor(tensor) => tensors.push(tensor),
            _ => {
                return Err(MoraError::Runtime(format!(
                    "InvalidEinsumSpec '{spec}': operand must be a Tensor, got {}",
                    crate::runtime::value_ops::type_name(value)
                )));
            }
        }
    }
    let first = tensors[0];
    let dtype = first.dtype;
    let device = first.device.clone();
    for tensor in &tensors[1..] {
        if tensor.dtype != dtype || tensor.device != device {
            return Err(MoraError::Runtime(format!(
                "InvalidEinsumSpec '{spec}': operand dtype/device mismatch"
            )));
        }
    }
    let mut expanded: Vec<Vec<String>> = Vec::with_capacity(inputs.len());
    let mut ellipsis_rank: Option<usize> = None;
    for (operand_index, (subs, tensor)) in inputs.iter().zip(&tensors).enumerate() {
        let named = subs
            .iter()
            .filter(|sub| matches!(sub, EinsumSub::Index(_)))
            .count();
        let has_ellipsis = subs.contains(&EinsumSub::Ellipsis);
        if has_ellipsis {
            if tensor.shape.len() < named {
                return Err(MoraError::Runtime(format!(
                    "InvalidEinsumSpec '{spec}': operand {} rank {} smaller than {named} indices",
                    operand_index + 1,
                    tensor.shape.len()
                )));
            }
            let extra = tensor.shape.len() - named;
            if let Some(expected) = ellipsis_rank {
                if expected != extra {
                    return Err(MoraError::Runtime(format!(
                        "InvalidEinsumSpec '{spec}': ellipsis rank mismatch"
                    )));
                }
            } else {
                ellipsis_rank = Some(extra);
            }
        } else if tensor.shape.len() != named {
            return Err(MoraError::Runtime(format!(
                "InvalidEinsumSpec '{spec}': operand {} rank {} does not match {named} indices",
                operand_index + 1,
                tensor.shape.len()
            )));
        }
        let extra = if has_ellipsis {
            tensor.shape.len() - named
        } else {
            0
        };
        let mut labels = Vec::with_capacity(tensor.shape.len());
        for sub in subs {
            match sub {
                EinsumSub::Index(ch) => labels.push(ch.to_string()),
                EinsumSub::Ellipsis => {
                    for position in 0..extra {
                        labels.push(format!("@{position}"));
                    }
                }
            }
        }
        expanded.push(labels);
    }
    let mut dims: HashMap<String, usize> = HashMap::new();
    for (labels, tensor) in expanded.iter().zip(&tensors) {
        for (label, &dim) in labels.iter().zip(&tensor.shape) {
            if let Some(existing) = dims.get(label) {
                if *existing != dim {
                    return Err(MoraError::Runtime(format!(
                        "Unsatisfied dimension constraint 'einsum index {label}': {existing} vs {dim}"
                    )));
                }
            } else {
                dims.insert(label.clone(), dim);
            }
        }
    }
    let mut output_labels: Vec<String> = Vec::new();
    for sub in &output {
        match sub {
            EinsumSub::Index(ch) => {
                if !dims.contains_key(&ch.to_string()) {
                    return Err(MoraError::Runtime(format!(
                        "InvalidEinsumSpec '{spec}': output index '{ch}' is not bound"
                    )));
                }
                output_labels.push(ch.to_string());
            }
            EinsumSub::Ellipsis => {
                let Some(rank) = ellipsis_rank else {
                    return Err(MoraError::Runtime(format!(
                        "InvalidEinsumSpec '{spec}': output ellipsis is not bound"
                    )));
                };
                for position in 0..rank {
                    output_labels.push(format!("@{position}"));
                }
            }
        }
    }
    let mut sum_labels: Vec<String> = Vec::new();
    for labels in &expanded {
        for label in labels {
            if !output_labels.contains(label) && !sum_labels.contains(label) {
                sum_labels.push(label.clone());
            }
        }
    }
    let output_shape: Vec<usize> = output_labels.iter().map(|label| dims[label]).collect();
    let out_numel: usize = output_shape.iter().product::<usize>().max(1);
    let sum_shape: Vec<usize> = sum_labels.iter().map(|label| dims[label]).collect();
    let sum_numel: usize = sum_shape.iter().product::<usize>().max(1);
    let unravel = |mut index: usize, shape: &[usize]| -> Vec<usize> {
        let mut coords = vec![0usize; shape.len()];
        for position in (0..shape.len()).rev() {
            let dim = shape[position].max(1);
            coords[position] = index % dim;
            index /= dim;
        }
        coords
    };
    let mut output_data = Vec::with_capacity(out_numel);
    for out_linear in 0..out_numel {
        let out_coords = unravel(out_linear, &output_shape);
        let mut acc = 0.0f64;
        for sum_linear in 0..sum_numel {
            let sum_coords = unravel(sum_linear, &sum_shape);
            let mut map: HashMap<&str, usize> =
                HashMap::with_capacity(output_labels.len() + sum_labels.len());
            for (label, coord) in output_labels.iter().zip(&out_coords) {
                map.insert(label.as_str(), *coord);
            }
            for (label, coord) in sum_labels.iter().zip(&sum_coords) {
                map.insert(label.as_str(), *coord);
            }
            let mut product = 1.0f64;
            for (labels, tensor) in expanded.iter().zip(&tensors) {
                let coords: Vec<usize> = labels.iter().map(|label| map[label.as_str()]).collect();
                product *= tensor.get_at(&coords);
            }
            acc += product;
        }
        output_data.push(acc);
    }
    let result = Tensor::from_raw(output_data, output_shape, dtype, device, false)?;
    Ok(Value::Tensor(result))
}

pub(crate) fn call_builtin_assert_eq(args: &[Value]) -> MoraResult<Value> {
    if args.len() < 2 || args.len() > 3 {
        return Err(MoraError::Runtime(format!(
            "assert_eq(left, right, msg?) expects 2 or 3 arguments, got {}",
            args.len()
        )));
    }
    if let Some(msg_val) = args.get(2)
        && !matches!(msg_val, Value::String(_))
    {
        return Err(MoraError::Runtime(format!(
            "assert_eq(left, right, msg?) expects string as optional message, got {}",
            crate::runtime::value_ops::type_name(msg_val)
        )));
    }
    if crate::runtime::value_ops::values_equal(&args[0], &args[1]) {
        return Ok(Value::Nil);
    }
    match args.get(2) {
        Some(Value::String(msg)) if !msg.is_empty() => Err(MoraError::Runtime(format!(
            "Assertion failed: {msg} (left: {}, right: {})",
            args[0], args[1]
        ))),
        _ => Err(MoraError::Runtime(format!(
            "Assertion failed: left ({}) != right ({})",
            args[0], args[1]
        ))),
    }
}
