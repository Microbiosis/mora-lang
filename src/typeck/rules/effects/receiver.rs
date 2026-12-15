//! Receiver-type projection and ambient effect classification for effect-row walks.

use std::collections::{HashMap, HashSet};

use crate::common::Literal;
use crate::common::types::{EffectRow, Type, TypeHint, TypeVarId};
use crate::hir::{
    HirCallee, HirExpr, HirExprKind, HirParam, HirProgram, HirSpawnTarget, HirStmt, HirStmtKind,
    NodeIdRef,
};
use crate::typeck::core::type_util::{receiver_target_key, static_int_literal};
use crate::typeck::solver::HMInference;

use super::fixed_point::{RowTables, walk_stmts};
use super::row::{label_row, union_effect_rows};

/// Declarative and inferred receiver-type facts used during effect-row walks.
#[derive(Debug, Default)]
pub(crate) struct EffectReceiverTables {
    fn_returns: HashMap<String, Type>,
    method_returns: HashMap<(String, String), Type>,
    trait_returns: HashMap<(String, String), Type>,
    struct_fields: HashMap<String, HashMap<String, Type>>,
    struct_field_order: HashMap<String, Vec<String>>,
    struct_type_params: HashMap<String, Vec<String>>,
    /// Expression conclusions recorded by the checker; authoritative when present.
    pub(crate) expr_types: HashMap<NodeIdRef, Type>,
    /// `let` statement binding conclusions recorded by the checker.
    pub(crate) binding_types: HashMap<NodeIdRef, Type>,
}

/// Collect declarative receiver-type facts from top-level and nested declarations.
pub(crate) fn collect_effect_receiver_tables(program: &HirProgram) -> EffectReceiverTables {
    let mut tables = EffectReceiverTables::default();
    let mut trait_returns: HashMap<(String, String), Type> = HashMap::new();
    walk_stmts(program, &mut |stmt| match &stmt.kind {
        HirStmtKind::FnDef {
            name,
            return_type: Some(hint),
            ..
        } => {
            tables
                .fn_returns
                .insert(name.clone(), hint.to_type().clone());
        }
        HirStmtKind::StructDef {
            name,
            type_params,
            const_params,
            param_kinds,
            fields,
            ..
        } => {
            let field_types = fields
                .iter()
                .map(|field| (field.name.clone(), field.type_hint.to_type().clone()))
                .collect();
            tables.struct_fields.insert(name.clone(), field_types);
            tables.struct_field_order.insert(
                name.clone(),
                fields.iter().map(|field| field.name.clone()).collect(),
            );
            let params = if param_kinds.is_empty() {
                type_params.iter().chain(const_params).cloned().collect()
            } else {
                param_kinds.iter().map(|(name, _)| name.clone()).collect()
            };
            tables.struct_type_params.insert(name.clone(), params);
        }
        HirStmtKind::TraitDef {
            name,
            type_params,
            methods,
            ..
        } => {
            let self_ty = Type::TraitObject {
                trait_name: name.clone(),
                generics: type_params
                    .iter()
                    .map(|param| Type::TypeVar(TypeVarId::Rigid(param.clone())))
                    .collect(),
            };
            for method in methods {
                if let Some(hint) = &method.return_type {
                    trait_returns.insert(
                        (name.to_ascii_lowercase(), method.name.to_ascii_lowercase()),
                        HMInference::substitute_self_type(hint.to_type(), &self_ty),
                    );
                }
            }
        }
        _ => {}
    });
    walk_stmts(program, &mut |stmt| {
        let HirStmtKind::ImplDef {
            trait_name,
            target_type,
            target_generics,
            methods,
            ..
        } = &stmt.kind
        else {
            return;
        };
        let self_ty =
            crate::typeck::rules::traits::impl_receiver_type(target_type, target_generics);
        for method in methods {
            let ty = method
                .return_type
                .as_ref()
                .map(|hint| HMInference::substitute_self_type(hint.to_type(), &self_ty))
                .or_else(|| {
                    trait_name.as_ref().and_then(|trait_name| {
                        trait_returns
                            .get(&(
                                trait_name.to_ascii_lowercase(),
                                method.name.to_ascii_lowercase(),
                            ))
                            .cloned()
                    })
                });
            if let Some(ty) = ty {
                tables.method_returns.insert(
                    (
                        target_type.to_ascii_lowercase(),
                        method.name.to_ascii_lowercase(),
                    ),
                    ty,
                );
            }
        }
    });
    tables.trait_returns = trait_returns;
    tables
}

/// Collect nominal type names declared in `program` to identify constructor calls.
pub(crate) fn collect_nominal_names(program: &HirProgram) -> HashSet<String> {
    let mut names = HashSet::new();
    walk_stmts(program, &mut |stmt| match &stmt.kind {
        HirStmtKind::StructDef { name, .. }
        | HirStmtKind::EnumDef { name, .. }
        | HirStmtKind::TraitDef { name, .. } => {
            names.insert(name.clone());
        }
        _ => {}
    });
    names
}

/// Resolve the receiver type bound by a `let` statement, consulting final
/// binding conclusions when declaration-level projection cannot determine one.
pub(crate) fn let_binding_type(
    stmt: &HirStmt,
    locals: &HashMap<String, Type>,
    tables: &RowTables<'_>,
) -> Option<Type> {
    if let HirStmtKind::Let {
        mutable: _,
        type_hint,
        value,
        ..
    } = &stmt.kind
        && let Some(ty) = let_receiver_type(type_hint.as_ref(), value.as_ref(), locals, tables)
    {
        return Some(ty);
    }
    tables.receivers.binding_types.get(&stmt.id()).cloned()
}

/// Resolve a `let` binding's receiver type from its annotation or initializer.
fn let_receiver_type(
    type_hint: Option<&TypeHint>,
    value: Option<&HirExpr>,
    locals: &HashMap<String, Type>,
    tables: &RowTables<'_>,
) -> Option<Type> {
    if let Some(hint) = type_hint {
        return Some(hint.to_type().clone());
    }
    receiver_type_for_expr(value?, locals, tables)
}

/// Shared receiver-type lookup across all expression forms.
///
/// Recorded checker conclusions in `tables.receivers.expr_types` are
/// authoritative (available during post-inference refresh). During the
/// pre-inference pass, declarative return annotations, constructors, and spawn
/// target return types supply static receiver types without falling back to a
/// dynamic placeholder.
pub(super) fn receiver_type_for_expr(
    expr: &HirExpr,
    locals: &HashMap<String, Type>,
    tables: &RowTables<'_>,
) -> Option<Type> {
    if let Some(ty) = tables.receivers.expr_types.get(&expr.id()) {
        return Some(ty.clone());
    }
    match &expr.kind {
        HirExprKind::Literal(literal) => Some(match literal {
            Literal::String(_, _) => Type::String,
            Literal::Bytes(_, _) => Type::Bytes,
            Literal::Char(_, _) => Type::Char,
            Literal::Int(_, _) => Type::Int,
            Literal::Float(_, _) => Type::Float,
            Literal::TypedInt(_, dtype, _) => Type::from_dtype(*dtype),
            Literal::TypedFloat(_, dtype, _) => Type::from_dtype(*dtype),
            Literal::Bool(_, _) => Type::Bool,
            Literal::Nil(_) => Type::Nil,
        }),
        HirExprKind::Variable(name) => locals.get(name).cloned(),
        HirExprKind::Field { object, field } => {
            let object_ty = receiver_type_for_expr(object, locals, tables)?;
            let Type::Concrete { name, .. } = object_ty else {
                return None;
            };
            tables
                .receivers
                .struct_fields
                .get(&name)?
                .get(field)
                .cloned()
        }
        HirExprKind::Index { object, index } => {
            let object_ty = receiver_type_for_expr(object, locals, tables)?;
            match object_ty {
                Type::List(element) => Some(*element),
                Type::Dict(_, element) => {
                    Some(crate::typeck::rules::builtins::dict_index_type(&element))
                }
                Type::Tuple(items) => static_int_literal(index)
                    .and_then(|index| usize::try_from(index).ok())
                    .and_then(|index| items.get(index))
                    .map(|item| (**item).clone()),
                Type::String => Some(Type::Char),
                Type::Bytes => Some(Type::Int),
                _ => None,
            }
        }
        HirExprKind::Call {
            callee,
            args,
            named_args,
        } => call_return_receiver_type(callee, args, named_args, locals, tables),
        HirExprKind::MethodCall {
            receiver, method, ..
        } => method_return_receiver_type(receiver, method, locals, tables),
        HirExprKind::Spawn { target } => {
            let result_ty =
                spawn_target_result_type(target, locals, tables).unwrap_or(Type::Unknown);
            Some(Type::TaskHandle(Box::new(result_ty)))
        }
        _ => None,
    }
}

fn call_return_receiver_type(
    callee: &HirCallee,
    args: &[HirExpr],
    named_args: &[(String, HirExpr)],
    locals: &HashMap<String, Type>,
    tables: &RowTables<'_>,
) -> Option<Type> {
    let (HirCallee::Name(name) | HirCallee::GenericName { name, .. }) = callee else {
        return None;
    };
    tables
        .receivers
        .fn_returns
        .get(name)
        .cloned()
        .or_else(|| {
            tables
                .nominal_names
                .contains(name)
                .then(|| constructor_receiver_type(name, args, named_args, locals, tables))
        })
        .or_else(|| {
            crate::common::builtins::lookup_builtin(name).map(|signature| signature.return_type)
        })
}

fn method_return_receiver_type(
    receiver: &HirExpr,
    method: &str,
    locals: &HashMap<String, Type>,
    tables: &RowTables<'_>,
) -> Option<Type> {
    let receiver_ty = receiver_type_for_expr(receiver, locals, tables)?;
    if let Some(key) = tracked_receiver_key(&receiver_ty)
        && let Some(ty) = tables
            .receivers
            .method_returns
            .get(&(key.to_ascii_lowercase(), method.to_ascii_lowercase()))
    {
        return Some(ty.clone());
    }
    match &receiver_ty {
        Type::Trait { name, .. }
        | Type::TraitObject {
            trait_name: name, ..
        } => tables
            .receivers
            .trait_returns
            .get(&(name.to_ascii_lowercase(), method.to_ascii_lowercase()))
            .cloned(),
        _ => crate::typeck::methods::method_signature(&receiver_ty, method)
            .map(|signature| signature.return_type),
    }
}

fn spawn_target_result_type(
    target: &HirSpawnTarget,
    locals: &HashMap<String, Type>,
    tables: &RowTables<'_>,
) -> Option<Type> {
    match target {
        HirSpawnTarget::Call {
            callee,
            args,
            named_args,
        } => call_return_receiver_type(callee, args, named_args, locals, tables),
        HirSpawnTarget::MethodCall {
            receiver, method, ..
        } => method_return_receiver_type(receiver, method, locals, tables),
        HirSpawnTarget::Expr(inner) => {
            let ty = receiver_type_for_expr(inner, locals, tables)?;
            match unwrap_spawn_callable_return(&ty) {
                Some(ret) => Some(ret),
                None => Some(ty),
            }
        }
    }
}

fn unwrap_spawn_callable_return(ty: &Type) -> Option<Type> {
    match ty {
        Type::ForAll(_, inner) => unwrap_spawn_callable_return(inner),
        Type::Arrow(_, output, _) => Some((**output).clone()),
        _ => None,
    }
}

fn constructor_receiver_type(
    name: &str,
    args: &[HirExpr],
    named_args: &[(String, HirExpr)],
    locals: &HashMap<String, Type>,
    tables: &RowTables<'_>,
) -> Type {
    let mut mapping = HashMap::new();
    if let Some(order) = tables.receivers.struct_field_order.get(name) {
        for (index, arg) in args.iter().enumerate() {
            let Some(field) = order.get(index) else {
                continue;
            };
            let (Some(pattern), Some(actual)) = (
                tables
                    .receivers
                    .struct_fields
                    .get(name)
                    .and_then(|fields| fields.get(field)),
                receiver_type_for_expr(arg, locals, tables),
            ) else {
                continue;
            };
            bind_constructor_generics(pattern, &actual, &mut mapping);
        }
    }
    for (field, arg) in named_args {
        let (Some(pattern), Some(actual)) = (
            tables
                .receivers
                .struct_fields
                .get(name)
                .and_then(|fields| fields.get(field)),
            receiver_type_for_expr(arg, locals, tables),
        ) else {
            continue;
        };
        bind_constructor_generics(pattern, &actual, &mut mapping);
    }
    let generics = tables
        .receivers
        .struct_type_params
        .get(name)
        .map(|params| {
            params
                .iter()
                .map(|param| {
                    mapping
                        .get(param)
                        .cloned()
                        .unwrap_or_else(|| Type::TypeVar(TypeVarId::Rigid(param.clone())))
                })
                .collect()
        })
        .unwrap_or_default();
    Type::Concrete {
        name: name.to_string(),
        generics,
        traits: Vec::new(),
    }
}

fn bind_constructor_generics(pattern: &Type, actual: &Type, mapping: &mut HashMap<String, Type>) {
    match (pattern, actual) {
        (Type::TypeVar(TypeVarId::Rigid(name)), _) => {
            mapping
                .entry(name.clone())
                .or_insert_with(|| actual.clone());
        }
        (
            Type::Concrete {
                name: left,
                generics: left_generics,
                ..
            },
            Type::Concrete {
                name: right,
                generics: right_generics,
                ..
            },
        ) if left.eq_ignore_ascii_case(right) => {
            for (left, right) in left_generics.iter().zip(right_generics) {
                bind_constructor_generics(left, right, mapping);
            }
        }
        (Type::List(left), Type::List(right))
        | (Type::Channel(left), Type::Channel(right))
        | (Type::TaskHandle(left), Type::TaskHandle(right)) => {
            bind_constructor_generics(left, right, mapping);
        }
        (Type::Dict(lk, lv), Type::Dict(rk, rv)) => {
            bind_constructor_generics(lk, rk, mapping);
            bind_constructor_generics(lv, rv, mapping);
        }
        (Type::Tuple(left), Type::Tuple(right)) => {
            for (left, right) in left.iter().zip(right) {
                bind_constructor_generics(left, right, mapping);
            }
        }
        _ => {}
    }
}

/// Extract parameter receiver types from explicit annotations (excluding `self`).
pub(super) fn param_receiver_types(params: &[HirParam]) -> Vec<(String, Type)> {
    params
        .iter()
        .filter(|param| param.name != "self")
        .filter_map(|param| {
            param
                .type_hint
                .as_ref()
                .map(|hint| (param.name.clone(), hint.to_type().clone()))
        })
        .collect()
}

/// Shadow outer bindings with closure parameters before adding annotated parameter types.
pub(crate) fn closure_receiver_types(
    mut implicit: Vec<(String, Type)>,
    params: &[HirParam],
) -> Vec<(String, Type)> {
    implicit.retain(|(name, _)| !params.iter().any(|param| param.name == *name));
    implicit.extend(param_receiver_types(params));
    implicit
}

/// Canonical concrete receiver key used by observable dispatch conclusions.
pub(super) fn effect_receiver_key(ty: &Type) -> String {
    match ty {
        Type::Concrete { name, generics, .. } if !generics.is_empty() => format!(
            "{name}<{}>",
            generics
                .iter()
                .map(Type::name)
                .collect::<Vec<_>>()
                .join(",")
        )
        .to_ascii_lowercase(),
        _ => tracked_receiver_key(ty).unwrap_or_else(|| ty.name().to_ascii_lowercase()),
    }
}

/// Lowercased static receiver key when syntactically/type-wise determined.
pub(crate) fn tracked_receiver_key(ty: &Type) -> Option<String> {
    receiver_target_key(ty).map(|key| key.to_ascii_lowercase())
}

/// Ambient effects contributed by free builtin calls.
pub(crate) fn builtin_call_ambient_row(name: &str) -> EffectRow {
    use crate::common::types::ambient;
    let mut row = EffectRow::Empty;
    let label = match name {
        "tcp_listen" | "tls_listen" => Some(ambient::IO_LABEL),
        "tcp_connect" | "tls_connect" | "tcp_process_group" => {
            row = union_effect_rows(&row, &label_row(ambient::IO_LABEL));
            Some(ambient::ASYNC_LABEL)
        }
        "sleep" => Some(ambient::ASYNC_LABEL),
        _ => None,
    };
    if let Some(label) = label {
        row = union_effect_rows(&row, &label_row(label));
    }
    if name
        .strip_prefix("Tensor::")
        .or_else(|| name.strip_prefix("tensor::"))
        .is_some_and(|assoc| matches!(assoc, "randn" | "rand"))
    {
        row = union_effect_rows(
            &row,
            &label_row(ambient::random_label_for_method("rand").unwrap_or("random_random")),
        );
    }
    row
}

/// Ambient effects contributed by module object method calls (`file`, `exec`, `random`).
pub(crate) fn module_method_ambient_row(module: &str, method: &str) -> EffectRow {
    use crate::common::types::ambient;
    let mut row = EffectRow::Empty;
    if matches!(module, "file" | "exec") {
        row = union_effect_rows(&row, &label_row(ambient::IO_LABEL));
    }
    if module == "random"
        && let Some(label) = ambient::random_label_for_method(method)
    {
        row = union_effect_rows(&row, &label_row(label));
    }
    row
}

/// Ambient effects intrinsic to methods on resource/async receiver types.
pub(crate) fn ambient_method_row(receiver_key: Option<&str>, method: &str) -> EffectRow {
    use crate::common::types::ambient;
    let mut row = EffectRow::Empty;
    let mut add = |label: &str| {
        if !row.labels().contains(&label) {
            row = union_effect_rows(&row, &label_row(label));
        }
    };
    let Some(key) = receiver_key else {
        return row;
    };
    match key {
        "tcp_listener" | "tcp_stream" | "tls_listener" | "tls_stream" => {
            add(ambient::IO_LABEL);
            if matches!(
                method,
                "accept"
                    | "read"
                    | "read_bytes"
                    | "read_line"
                    | "write"
                    | "write_bytes"
                    | "shutdown"
            ) {
                add(ambient::ASYNC_LABEL);
            }
        }
        "checked_path" => {
            if !matches!(
                method,
                "as_str" | "to_str" | "basename" | "dirname" | "extname"
            ) {
                add(ambient::IO_LABEL);
            }
        }
        "channel" => {
            if matches!(method, "send" | "recv" | "send_ctx" | "recv_ctx") {
                add(ambient::ASYNC_LABEL);
            }
        }
        "task_handle" => {
            if method == "join" {
                add(ambient::ASYNC_LABEL);
            }
        }
        "process_group" => {
            if matches!(
                method,
                "all_reduce"
                    | "all_reduce_async"
                    | "all_gather"
                    | "broadcast"
                    | "reduce_scatter"
                    | "send"
                    | "recv"
                    | "split"
                    | "barrier"
            ) {
                add(ambient::ASYNC_LABEL);
            }
        }
        _ => {}
    }
    row
}
