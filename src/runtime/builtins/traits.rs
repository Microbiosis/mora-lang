//! v0.110.0: Trait 分发机制。
//!
//! - `resolve_trait_method_call`: dyn dispatch，沿 trait 继承链找 impl 调用
//! - `resolve_concrete_impl_method`: 具体类型上的 inherent / trait impl 方法查找
//! - `construct_trait_instance_core`: `Trait::new("ForType")` 构造 trait instance
//! - `collect_required_methods`: trait 继承链辅助

use crate::common::Span;
use crate::common::trait_info::{TraitInfo, default_impl_method_key, impl_method_key};
use crate::error::{MoraError, MoraResult};
use crate::runtime::value::Value;

/// 收集 trait 继承链上所有必需方法名
pub(crate) fn collect_required_methods<'a>(
    registry: &'a std::collections::HashMap<String, TraitInfo>,
    trait_name: &str,
) -> Vec<&'a str> {
    let mut methods = Vec::new();
    if let Some(info) = registry.get(trait_name) {
        for m in &info.methods {
            methods.push(m.name.as_str());
        }
        for parent in &info.parents {
            for m in collect_required_methods(registry, parent) {
                if !methods.contains(&m) {
                    methods.push(m);
                }
            }
        }
    }
    methods
}

/// Result of resolving a trait method dispatch: either an immediate `Value` (`Nil`) or `(callee, args)`.
pub(crate) enum TraitMethodTarget {
    Immediate(Value),
    Call(Value, Vec<Value>),
}

/// Pure lookup for `TraitObject.method(args...)` without performing the call itself.
pub(crate) fn resolve_trait_method_call(
    core: &crate::runtime::CoreRuntime,
    receiver: &Value,
    method: &str,
    args: Vec<Value>,
    call_site: Span,
) -> MoraResult<TraitMethodTarget> {
    let (for_type, for_generics, trait_name, trait_generics, underlying_data) = match receiver {
        Value::TraitObject {
            for_type,
            for_generics,
            trait_name,
            trait_generics,
            data,
        } => (
            for_type.clone(),
            for_generics.clone(),
            trait_name.clone(),
            trait_generics.clone(),
            (**data).clone(),
        ),
        Value::Nil => return Ok(TraitMethodTarget::Immediate(Value::Nil)),
        _ => {
            return Err(MoraError::Runtime(format!(
                "trait dispatch at line {}: receiver must be trait object or nil, got {:?}",
                call_site.line, receiver
            )));
        }
    };

    let mut parents = |trait_name: &str| {
        core.registry
            .trait_registry
            .get(trait_name)
            .map(|info| info.parents.clone())
            .unwrap_or_default()
    };
    let roots = vec![trait_name.clone()];
    let search_chain = crate::common::method_dispatch::trait_dispatch_order(&roots, &mut parents);
    let method_has_self = |trait_name: &str| {
        core.registry
            .trait_registry
            .get(trait_name)
            .and_then(|info| {
                info.methods
                    .iter()
                    .find(|candidate| candidate.name == method)
            })
            .map(|candidate| candidate.has_self)
    };
    let dispatch = crate::common::method_dispatch::resolve_trait_object_method(
        &roots,
        &mut parents,
        |trait_name| method_has_self(trait_name).is_some(),
        |trait_name| {
            lookup_trait_impl(core, trait_name, &for_type, method)
                .map(|(task, has_self)| (task, has_self, true))
                .or_else(|| {
                    let key = impl_method_key(
                        trait_name,
                        &trait_generics,
                        &for_type,
                        &for_generics,
                        method,
                    );
                    core.environment
                        .get(&key)
                        .map(|task| (task, method_has_self(trait_name).unwrap_or(true), false))
                })
        },
        |trait_name| {
            core.registry
                .trait_defaults
                .get(&(trait_name.to_string(), method.to_string()))
                .cloned()
                .map(|(task, has_self)| (task, has_self, true))
                .or_else(|| {
                    let key = default_impl_method_key(trait_name, &trait_generics, method);
                    core.environment
                        .get(&key)
                        .map(|task| (task, method_has_self(trait_name).unwrap_or(true), false))
                })
        },
    );
    let (task, method_has_self, use_underlying) = match dispatch {
        crate::common::method_dispatch::TraitMethodDispatch::Explicit {
            method: target, ..
        }
        | crate::common::method_dispatch::TraitMethodDispatch::Default { method: target, .. } => {
            target
        }
        crate::common::method_dispatch::TraitMethodDispatch::Ambiguous { traits } => {
            return Err(MoraError::Runtime(format!(
                "ambiguous method '{method}' on trait object '{}': applicable traits {}",
                trait_name,
                traits.join(", ")
            )));
        }
        crate::common::method_dispatch::TraitMethodDispatch::Missing => {
            return Err(MoraError::Runtime(format!(
                "trait dispatch at line {}: no impl for type '{}' method '{}' (searched: {})",
                call_site.line,
                for_type,
                method,
                search_chain.join(" → "),
            )));
        }
    };
    let mut all_args = if method_has_self {
        vec![if use_underlying {
            underlying_data.clone()
        } else {
            receiver.clone()
        }]
    } else {
        Vec::new()
    };
    all_args.extend(args);
    Ok(TraitMethodTarget::Call(task, all_args))
}

/// Pure lookup returning `(callee_fn, has_self)` for an inherent or trait `impl` method on `receiver`
/// without cloning `receiver` or arguments, allowing `RegSlot`-based dispatch to pass borrowed `self`
/// directly into `materialize_frame_slots_named`.
pub(crate) fn lookup_concrete_impl_callee(
    core: &crate::runtime::CoreRuntime,
    receiver: &Value,
    method: &str,
) -> MoraResult<Option<(Value, bool)>> {
    let type_key = crate::runtime::value_ops::dynamic_type_name(receiver);

    let target_matches =
        |tgt: &str| crate::common::method_dispatch::target_key_matches(tgt, &type_key);

    // 1. Inherent `impl TargetType` methods.
    let inherent = crate::common::method_dispatch::select_target_method(
        &type_key,
        core.registry
            .inherent_methods
            .iter()
            .filter(|((target, candidate), _)| candidate == method && target_matches(target))
            .map(|((target, _), value)| (target.as_str(), value.clone())),
    );
    if let Some(inherent) = inherent {
        return Ok(Some(inherent));
    }

    // 2–3. User trait methods use the same explicit-before-default and
    // most-derived-before-supertrait order as type checking.
    let roots: Vec<String> = core
        .registry
        .trait_impl_pairs
        .iter()
        .filter(|(_, target)| target_matches(target))
        .map(|(trait_name, _)| trait_name.clone())
        .collect();
    let dispatch = crate::common::method_dispatch::resolve_trait_method(
        &roots,
        |trait_name| {
            core.registry
                .trait_registry
                .get(trait_name)
                .map(|info| info.parents.clone())
                .unwrap_or_default()
        },
        |trait_name| lookup_trait_impl(core, trait_name, &type_key, method),
        |trait_name| {
            core.registry
                .trait_defaults
                .get(&(trait_name.to_string(), method.to_string()))
                .cloned()
        },
    );
    match dispatch {
        crate::common::method_dispatch::TraitMethodDispatch::Explicit { method: value, .. }
        | crate::common::method_dispatch::TraitMethodDispatch::Default { method: value, .. } => {
            Ok(Some(value))
        }
        crate::common::method_dispatch::TraitMethodDispatch::Ambiguous { traits } => {
            Err(MoraError::Runtime(format!(
                "ambiguous method '{method}' on '{type_key}': applicable traits {}",
                traits.join(", ")
            )))
        }
        crate::common::method_dispatch::TraitMethodDispatch::Missing => Ok(None),
    }
}

fn lookup_trait_impl(
    core: &crate::runtime::CoreRuntime,
    trait_name: &str,
    type_key: &str,
    method: &str,
) -> Option<(Value, bool)> {
    crate::common::method_dispatch::select_target_method(
        type_key,
        core.registry
            .trait_impls
            .iter()
            .filter(|((registered_trait, _, candidate), _)| {
                registered_trait == trait_name && candidate == method
            })
            .map(|((_, target, _), value)| (target.as_str(), value.clone())),
    )
}

/// Pure lookup for inherent or trait `impl` method on a concrete (unboxed) receiver value.
pub(crate) fn resolve_concrete_impl_method(
    core: &crate::runtime::CoreRuntime,
    receiver: &Value,
    method: &str,
    args: &[Value],
) -> MoraResult<Option<(Value, Vec<Value>)>> {
    let Some((func, has_self)) = lookup_concrete_impl_callee(core, receiver, method)? else {
        return Ok(None);
    };
    let mut all_args = Vec::with_capacity(usize::from(has_self) + args.len());
    if has_self {
        all_args.push(receiver.clone());
    }
    all_args.extend_from_slice(args);
    Ok(Some((func, all_args)))
}

/// Pure helper constructing a `TraitObject` instance for `Trait::new("ForType")`.
pub(crate) fn construct_trait_instance_core(
    core: &crate::runtime::CoreRuntime,
    trait_name: &str,
    trait_generics: &[String],
    for_type: &str,
    for_generics: &[String],
    call_site: Span,
) -> MoraResult<Value> {
    let method_names = collect_required_methods(&core.registry.trait_registry, trait_name);
    for m in method_names {
        let impl_name = impl_method_key(trait_name, trait_generics, for_type, for_generics, m);
        let default_name = default_impl_method_key(trait_name, trait_generics, m);
        let has_specific = core.environment.get(&impl_name).is_some();
        let has_default = core.environment.get(&default_name).is_some();
        if !has_specific && !has_default {
            return Err(MoraError::Runtime(format!(
                "trait {}<{}> method '{}' has no impl for type {}<{}> and no default (line {})",
                trait_name,
                trait_generics.join(","),
                m,
                for_type,
                for_generics.join(","),
                call_site.line
            )));
        }
    }

    Ok(Value::TraitObject {
        for_generics: for_generics.to_vec(),
        trait_generics: trait_generics.to_vec(),
        for_type: for_type.to_string(),
        trait_name: trait_name.to_string(),
        data: Box::new(Value::Dict(Default::default())),
    })
}
