//! 类型精化（elaborate）：HirProgram + 虚拟模块表 -> TypedHirProgram / AnalysisSnapshot。
//!
//! 这是唯一检查/装配入口（契约段 4）：
//! 1. [`crate::typeck::hir_hm::infer_program_with_modules`] 做 HIR 上的 HM 推断；
//!    导入模块的符号与 lowering 元信息在同一次递归里收集；
//! 2. 类型注解校验：标注里的具名类型必须是本程序声明、导入导出或内置类型名；
//! 3. 有诊断就整体失败（返回全部诊断，不是第一个）；
//! 4. [`TypedHirProgram::elaborate_with_imports`] 的覆盖门禁：每个表达式节点必须
//!    有类型结论，缺一个就报内部错误——不产出「部分有类型」的程序。
//!
//! LSP 通道（[`elaborate_for_lsp`]）不经过覆盖门禁：IDE 只需要已推出的结论，
//! 缺类型的位置保持无结论即可，不让一个未覆盖节点挡住整份文件的诊断/悬停。

use std::collections::HashSet;

use crate::common::Span;
use crate::common::diagnostic::Diagnostic;
use crate::common::results::{
    CastConclusion, CastKind, ConstantConclusion, ConstantValue, ExportKind, MacroProvenance,
    ModuleExportConclusion, TensorWitness, TypeckResults,
};
use crate::common::types::EffectRow;
use crate::common::types::TypeHint;
use crate::common::types::{DimExpr, ShapeType, Type};
use crate::hir::program::HirProgram;
use crate::hir::typed::{AnalysisSnapshot, TypedHirProgram, expression_nodes};
use crate::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use crate::hir::{HirCallee, HirExpr, HirExprKind, HirStmt, HirStmtKind};
use crate::typeck::TypeError;
use crate::typeck::hir_hm;
use crate::typeck::modules::VirtualModules;

/// 唯一检查/装配入口：把 HIR 精化为「每个表达式都有类型结论」的 `TypedHirProgram`。
///
/// 失败时返回全部类型诊断（import 阶段诊断在前，根程序诊断在后）；覆盖门禁失败
/// 转化为一条内部错误（附缺失节点数与首个位置），因为那是编译器自身的缺陷，
/// 不应伪装成用户程序错误。
pub fn elaborate(
    hir: HirProgram,
    modules: Option<&VirtualModules>,
) -> Result<TypedHirProgram, Vec<TypeError>> {
    let output = hir_hm::infer_program_with_modules(&hir, modules);
    finish_elaborate(hir, output)
}

/// 编译**导入模块体**的检查/装配入口。
///
/// 与 [`elaborate`] 的行为完全相同：导入模块体与根程序使用同一套推断规则与
/// 覆盖门禁。保留独立入口是因为 pipeline 的递归 import 编译在错误上要加
/// 「in imported module」前缀，与「模块体宽松」没有任何关系。
pub fn elaborate_imported(
    hir: HirProgram,
    modules: Option<&VirtualModules>,
) -> Result<TypedHirProgram, Vec<TypeError>> {
    let output = hir_hm::infer_program_with_modules(&hir, modules);
    finish_elaborate(hir, output)
}

/// elaborate / elaborate_imported 的公共收尾（注解校验 + 覆盖门禁）。
fn finish_elaborate(
    hir: HirProgram,
    mut output: crate::typeck::hir_hm::HirInferOutput,
) -> Result<TypedHirProgram, Vec<TypeError>> {
    populate_result_tables(&hir, &mut output);
    let mut errors = output.errors;
    // 类型注解校验（在 HIR 上做，不另造类型解析器）：标注里的具名类型必须是
    // 本程序声明、导入模块导出，或内置类型名。幽灵类型（Tuple/HttpResponse/Task
    // 等既不可构造也没有运行时值）在这里被拒，与旧前端的标注白名单同一边界。
    errors.extend(validate_annotations(&hir, &output.known_named_types));
    if !errors.is_empty() {
        return Err(errors);
    }
    match TypedHirProgram::elaborate_with_imports(hir, output.results, output.imported_infos) {
        Ok(typed) => Ok(typed),
        Err(error) => {
            if !error.diagnostics().is_empty() {
                Err(error
                    .diagnostics()
                    .iter()
                    .map(hir_diagnostic_to_type_error)
                    .collect())
            } else {
                let missing = error.missing_types();
                let first = missing
                    .first()
                    .map(|node| format!("line {}:{}", node.span.line, node.span.column))
                    .unwrap_or_else(|| "<未知位置>".to_string());
                errors.push(TypeError::new(
                    0,
                    format!(
                        "内部错误：类型检查未覆盖 {} 个表达式节点（首个在 {}）；请报告该程序",
                        missing.len(),
                        first,
                    ),
                ));
                Err(errors)
            }
        }
    }
}

/// LSP 通道：只读分析快照（按源码位置索引的类型结论）。
///
/// 不做覆盖门禁：缺失结论的节点不出现在快照里，其余节点照常可用。
pub fn elaborate_for_lsp(hir: &HirProgram, modules: Option<&VirtualModules>) -> AnalysisSnapshot {
    analyze_for_lsp(hir, modules).0
}

/// LSP 通道（树构建时调用一次）：一次推断同时产出只读快照与全部诊断。
///
/// 与编译器主入口的唯一差别：不要求表达式全覆盖，也不把诊断当作失败——IDE 需要
/// 在存在错误时仍然提供悬停 / 补全；诊断与快照必须来自同一次推断，否则请求期就要
/// 重新推断（本仓 LSP 的硬约束：请求期解析 / HIR / elaborate 计数为 0）。
pub fn analyze_for_lsp(
    hir: &HirProgram,
    modules: Option<&VirtualModules>,
) -> (AnalysisSnapshot, Vec<TypeError>, Vec<Diagnostic>) {
    let mut output = hir_hm::infer_program_with_modules(hir, modules);
    populate_result_tables(hir, &mut output);
    let mut errors = output.errors;
    errors.extend(validate_annotations(hir, &output.known_named_types));
    let snapshot = AnalysisSnapshot::from_results(hir, &output.results);
    (snapshot, errors, hir.diagnostics().to_vec())
}

/// 诊断计数辅助：elaborate 前先判断「有没有诊断」，供 CLI 选择错误通道。
pub fn has_diagnostics(errors: &[TypeError]) -> bool {
    !errors.is_empty()
}

/// 表达式节点数（`mora --check` 的通过行需要它作为规模指标）。
pub fn expression_count(hir: &HirProgram) -> usize {
    expression_nodes(hir).len()
}

/// Populate conclusions whose single owner is the HIR elaboration boundary.
///
/// Solver-owned tables (expression/binding/return types, method dispatch, method
/// effects, and compiled kernels) are already written by `hir_hm::Inferencer`.
fn populate_result_tables(program: &HirProgram, output: &mut hir_hm::HirInferOutput) {
    let dispatch_rows = &output.method_dispatch_rows;
    let results = &mut output.results;
    for node in program.walk() {
        match node {
            HirChildRef::Expr(expr) => {
                record_macro_provenance(program, expr.id(), expr.span, results);
                if results.expr_type(expr.id()).is_none() {
                    continue;
                }
                if let Some(ty) = results.expr_type(expr.id())
                    && let Type::Tensor {
                        dtype,
                        shape,
                        device,
                    } = ty
                {
                    let _ = results.insert_tensor_witness(
                        expr.id(),
                        TensorWitness {
                            dtype: (**dtype).clone(),
                            shape: shape.clone(),
                            device: device.clone(),
                        },
                    );
                }
                if let HirExprKind::Literal(literal) = &expr.kind {
                    let ty = results
                        .expr_type(expr.id())
                        .cloned()
                        .unwrap_or(Type::Unknown);
                    let _ = results.insert_constant_conclusion(
                        expr.id(),
                        ConstantConclusion {
                            value: constant_value(literal),
                            ty,
                        },
                    );
                }
                if let Some(conclusion) = cast_conclusion(expr, results) {
                    let _ = results.insert_cast_conclusion(expr.id(), conclusion);
                }
                let row = direct_effect_row(expr, results, &output.fn_effect_rows, dispatch_rows);
                let _ = results.insert_expr_effect(expr.id(), row);
            }
            HirChildRef::Stmt(stmt) => {
                record_macro_provenance(program, stmt.id(), stmt.span, results);
                match &stmt.kind {
                    HirStmtKind::StructDef {
                        name,
                        type_params,
                        const_params,
                        param_kinds,
                        fields,
                    } => {
                        let definition = crate::common::types::StructTypeDef {
                            name: name.clone(),
                            type_params: type_params.clone(),
                            const_params: const_params.clone(),
                            param_kinds: param_kinds.clone(),
                            fields: fields
                                .iter()
                                .map(|field| crate::common::types::StructFieldTypeDef {
                                    name: field.name.clone(),
                                    ty: field.type_hint.to_type().clone(),
                                    has_default: field.default.is_some(),
                                    tags: field.tags.clone(),
                                })
                                .collect(),
                        };
                        let _ = results.struct_defs.insert(
                            name.clone(),
                            "<local>".to_string(),
                            definition,
                        );
                    }
                    HirStmtKind::EnumDef {
                        name,
                        type_params,
                        const_params,
                        param_kinds,
                        variants,
                    } => {
                        let definition = crate::common::types::EnumTypeDef {
                            name: name.clone(),
                            type_params: type_params.clone(),
                            const_params: const_params.clone(),
                            param_kinds: param_kinds.clone(),
                            variants: variants
                                .iter()
                                .map(|variant| {
                                    (
                                        variant.name.clone(),
                                        variant
                                            .payload_types
                                            .iter()
                                            .map(|hint| hint.to_type().clone())
                                            .collect(),
                                    )
                                })
                                .collect(),
                        };
                        let _ = results.enum_defs.insert(
                            name.clone(),
                            "<local>".to_string(),
                            definition,
                        );
                    }
                    HirStmtKind::Export { names, decl } => {
                        let _ = results.insert_module_export(
                            stmt.id(),
                            ModuleExportConclusion {
                                node: decl.id(),
                                names: names.clone(),
                                kind: export_kind(decl),
                            },
                        );
                    }
                    _ => {}
                }
            }
        }
    }
}

fn record_macro_provenance(
    program: &HirProgram,
    node: crate::common::ids::NodeIdRef,
    span: crate::hir::HirSpan,
    results: &mut TypeckResults,
) {
    let Some(expansion) = span.expansion else {
        return;
    };
    let Some(frame) = program.expansions.get(expansion) else {
        return;
    };
    let _ = results.insert_macro_provenance(
        node,
        MacroProvenance {
            expansion: expansion.get(),
            macro_name: frame.macro_name.clone(),
            call_site: frame.call_site,
            def_site: frame.def_site,
            parent: frame.parent.map(|parent| parent.get()),
        },
    );
}

fn export_kind(stmt: &HirStmt) -> ExportKind {
    match &stmt.kind {
        HirStmtKind::Let { .. } => ExportKind::Value,
        HirStmtKind::FnDef { .. } => ExportKind::Function,
        HirStmtKind::StructDef { .. } => ExportKind::Struct,
        HirStmtKind::EnumDef { .. } => ExportKind::Enum,
        HirStmtKind::TraitDef { .. } => ExportKind::Trait,
        HirStmtKind::ImplDef { .. } => ExportKind::Impl,
        HirStmtKind::KernelDef { .. } => ExportKind::Kernel,
        HirStmtKind::MacroDef { .. } => ExportKind::Macro,
        HirStmtKind::EffectSig { .. } => ExportKind::Effect,
        HirStmtKind::TypeAlias { .. } => ExportKind::TypeAlias,
        _ => ExportKind::Value,
    }
}

/// 把 HIR 边界诊断映射到旧类型诊断通道；完整结构化诊断仍保留在 `HirProgram`。
fn hir_diagnostic_to_type_error(diagnostic: &Diagnostic) -> TypeError {
    let span = diagnostic.span;
    TypeError::new(
        0,
        format!(
            "{} at bytes {}..{}: {}",
            diagnostic.code,
            span.start(),
            span.end(),
            diagnostic.message
        ),
    )
}

fn constant_value(literal: &crate::common::Literal) -> ConstantValue {
    match literal {
        crate::common::Literal::String(value, _) => ConstantValue::String(value.clone()),
        crate::common::Literal::Bytes(value, _) => ConstantValue::Bytes(value.clone()),
        crate::common::Literal::Char(value, _) => ConstantValue::Char(*value),
        crate::common::Literal::Int(value, _) => ConstantValue::Int(*value),
        crate::common::Literal::Float(value, _) => ConstantValue::Float(*value),
        crate::common::Literal::TypedInt(value, dtype, _) => {
            ConstantValue::TypedInt(*value, *dtype)
        }
        crate::common::Literal::TypedFloat(value, dtype, _) => {
            ConstantValue::TypedFloat(*value, *dtype)
        }
        crate::common::Literal::Bool(value, _) => ConstantValue::Bool(*value),
        crate::common::Literal::Nil(_) => ConstantValue::Nil,
    }
}

fn cast_conclusion(expr: &HirExpr, results: &TypeckResults) -> Option<CastConclusion> {
    let (source, target, kind) = match &expr.kind {
        HirExprKind::MethodCall {
            receiver, method, ..
        } => {
            let kind = match method.as_str() {
                "to_int" => CastKind::ToInt,
                "to_float" => CastKind::ToFloat,
                "to_dtype" => CastKind::ToDType,
                "to_device" => CastKind::ToDevice,
                _ => return None,
            };
            (
                results.expr_type(receiver.id())?.clone(),
                results.expr_type(expr.id())?.clone(),
                kind,
            )
        }
        HirExprKind::DynTrait { expr: inner, .. } => (
            results.expr_type(inner.id())?.clone(),
            results.expr_type(expr.id())?.clone(),
            CastKind::DynTrait,
        ),
        HirExprKind::Call {
            callee: HirCallee::Name(name),
            args,
            ..
        } => {
            let kind = match name.as_str() {
                "int" => CastKind::ToInt,
                "float" => CastKind::ToFloat,
                _ => return None,
            };
            (
                results.expr_type(args.first()?.id())?.clone(),
                results.expr_type(expr.id())?.clone(),
                kind,
            )
        }
        _ => return None,
    };
    Some(CastConclusion {
        source,
        target,
        kind,
    })
}

/// Direct effect contribution of one expression.
///
/// Child expressions carry their own rows; evaluating a parent is the union of
/// its direct row and all child rows. Handle absorption remains a body-level
/// effect analysis and is therefore not folded into the child rows here.
fn direct_effect_row(
    expr: &HirExpr,
    results: &TypeckResults,
    fn_rows: &std::collections::HashMap<String, EffectRow>,
    dispatch_rows: &std::collections::HashMap<(String, String), EffectRow>,
) -> EffectRow {
    match &expr.kind {
        HirExprKind::Perform { effect, .. } => hir_hm::label_row(effect),
        HirExprKind::Call { callee, .. } => match callee {
            HirCallee::Name(name) | HirCallee::Var(name) | HirCallee::GenericName { name, .. } => {
                let mut row = fn_rows.get(name).cloned().unwrap_or(EffectRow::Empty);
                row = hir_hm::union_effect_rows(&row, &hir_hm::builtin_call_ambient_row(name));
                row
            }
            HirCallee::Evaluated(evaluated) => results
                .expr_type(evaluated.id())
                .and_then(|ty| match ty {
                    Type::Arrow(_, _, row) => Some(row.clone()),
                    _ => None,
                })
                .unwrap_or(EffectRow::Empty),
            HirCallee::Builtin(_) | HirCallee::Method(_, _) => EffectRow::Empty,
        },
        HirExprKind::MethodCall {
            receiver, method, ..
        } => {
            let mut row = EffectRow::Empty;
            if matches!(method.as_str(), "fill_" | "add_" | "mul_") {
                row = hir_hm::union_effect_rows(
                    &row,
                    &hir_hm::label_row(crate::common::types::ambient::TENSOR_MUTATE_LABEL),
                );
            }
            let module = match &receiver.kind {
                HirExprKind::Variable(name) if name == "random" => Some("random"),
                HirExprKind::Variable(name)
                    if crate::value::MODULE_OBJECTS
                        .iter()
                        .any(|(module, _)| *module == name.as_str()) =>
                {
                    Some(name.as_str())
                }
                _ => None,
            };
            if let Some(module) = module {
                row = hir_hm::union_effect_rows(
                    &row,
                    &hir_hm::module_method_ambient_row(module, method),
                );
            } else if let Some(receiver_ty) = results.expr_type(receiver.id())
                && let Some(key) = hir_hm::tracked_receiver_key(receiver_ty)
            {
                if let Some(method_row) = hir_hm::dispatch_row(dispatch_rows, &key, method) {
                    row = hir_hm::union_effect_rows(&row, method_row);
                }
                row = hir_hm::union_effect_rows(
                    &row,
                    &hir_hm::ambient_method_row(Some(&key), method),
                );
            }
            row
        }
        _ => EffectRow::Empty,
    }
}

/// 校验一个类型注解里的具名类型都「可写」。
///
/// `known` 是本程序声明 + 导入的名义类型名；内置类型名走 `typeck::is_known_type`。
/// 只对**大写开头**的名字报错：小写标识符是内置类型别名/推断占位（如 `number` /
/// `any`），不属「用户写了不存在的类型」这一类。
fn validate_type(hint: &TypeHint, span: Span, known: &HashSet<String>, out: &mut Vec<TypeError>) {
    let mut stack: Vec<&Type> = vec![hint.to_type()];
    while let Some(ty) = stack.pop() {
        match ty {
            Type::Concrete {
                name,
                generics,
                traits,
            } => {
                let starts_uppercase = name.chars().next().is_some_and(|ch| ch.is_uppercase());
                // 关键字别名（`task` / `macro` / `compose` / `partial` / `atom` /
                // `closure`）只是上下文关键字的名字，不是可写类型名：它们的大小写
                // 变体没有对应的运行时值种类，按幽灵类型处理。
                let keyword_alias = matches!(
                    name.as_str(),
                    "Task" | "Macro" | "Compose" | "Partial" | "Atom" | "Closure"
                );
                if starts_uppercase
                    && !known.contains(name)
                    && name != "Self"
                    && (keyword_alias || !crate::typeck::model::is_known_type(name))
                {
                    let mut error = TypeError::new(
                        span.line + 1,
                        format!("unsupported type annotation: '{name}'"),
                    );
                    error.column = span.column + 1;
                    out.push(error);
                }
                for generic in generics {
                    stack.push(generic);
                }
                for trait_ty in traits {
                    stack.push(trait_ty);
                }
            }
            Type::List(inner) | Type::Channel(inner) | Type::TaskHandle(inner) => stack.push(inner),
            Type::Dict(key, value) | Type::Result_(key, value) => {
                stack.push(key);
                stack.push(value);
            }
            Type::Tuple(items) => {
                for item in items {
                    stack.push(item);
                }
            }
            Type::Union(items) => {
                for item in items {
                    stack.push(item);
                }
            }
            Type::Cons(head, tail) => {
                stack.push(head);
                stack.push(tail);
            }
            Type::Arrow(input, output, _) => {
                stack.push(input);
                stack.push(output);
            }
            // `dyn T` 标注允许未登记的 trait（emit 侧做运行时强转，D77/D82 口径）。
            Type::TraitObject { generics, .. } => {
                for generic in generics {
                    stack.push(generic);
                }
            }
            Type::Tensor { dtype, shape, .. } => {
                // 维度域是 ℤ≥1（运行期 `checked_numel` 拒收 0 维：'Tensor shape dimensions must
                // be positive (> 0)'；切片到空维度同样被拒）→ 注解里写死 0 维的类型在运行期
                // 不可能有值，属于 uninhabited 类型，编译期直接拒绝。
                if let ShapeType::Ranked(dims) = shape
                    && dims.iter().any(|dim| matches!(dim, DimExpr::Known(0)))
                {
                    let mut error = TypeError::new(
                        span.line + 1,
                        "invalid tensor shape: dimension 0 is not a legal dimension (Mora dimensions must be >= 1)"
                            .to_string(),
                    );
                    error.column = span.column + 1;
                    out.push(error);
                }
                stack.push(dtype);
            }
            Type::ForAll(_, inner) => stack.push(inner),
            // 注解里的 Unknown 只来自 `unknown` 关键字或残缺类型语法（如 `list<>`）：
            // 它不是可写类型名，也不能当「跳过初始化值检查」的逃逸口。强类型收口后
            // 在注解校验阶段直接拒绝（ADR strong-typing-policy §2.3）。
            Type::Unknown | Type::Error => {
                let mut error = TypeError::new(
                    span.line + 1,
                    format!("unsupported type annotation: '{}'", ty.name()),
                );
                error.column = span.column + 1;
                out.push(error);
            }
            _ => {}
        }
    }
}

/// 遍历整棵程序，校验全部类型注解（声明头 / 形参 / 返回 / 字段 / 变体载荷 / 闭包形参）。
fn validate_annotations(program: &HirProgram, known: &HashSet<String>) -> Vec<TypeError> {
    let mut out: Vec<TypeError> = Vec::new();
    let mut stmt_stack: Vec<&HirStmt> = program.stmts.iter().collect();
    while let Some(stmt) = stmt_stack.pop() {
        let span = stmt.span.span;
        match &stmt.kind {
            HirStmtKind::Let {
                type_hint: Some(hint),
                ..
            } => validate_type(hint, span, known, &mut out),
            HirStmtKind::FnDef {
                params,
                return_type,
                ..
            } => {
                for param in params {
                    if let Some(hint) = &param.type_hint {
                        validate_type(hint, span, known, &mut out);
                    }
                }
                if let Some(hint) = return_type {
                    validate_type(hint, span, known, &mut out);
                }
            }
            HirStmtKind::TypeAlias { target, .. } => validate_type(target, span, known, &mut out),
            HirStmtKind::StructDef { fields, .. } => {
                for field in fields {
                    validate_type(&field.type_hint, span, known, &mut out);
                }
            }
            HirStmtKind::EnumDef { variants, .. } => {
                for variant in variants {
                    for hint in &variant.payload_types {
                        validate_type(hint, span, known, &mut out);
                    }
                }
            }
            HirStmtKind::TraitDef { methods, .. } => {
                for method in methods {
                    for param in &method.params {
                        if let Some(hint) = &param.type_hint {
                            validate_type(hint, span, known, &mut out);
                        }
                    }
                    if let Some(hint) = &method.return_type {
                        validate_type(hint, span, known, &mut out);
                    }
                }
            }
            HirStmtKind::ImplDef { methods, .. } => {
                for method in methods {
                    for param in &method.params {
                        if let Some(hint) = &param.type_hint {
                            validate_type(hint, span, known, &mut out);
                        }
                    }
                    if let Some(hint) = &method.return_type {
                        validate_type(hint, span, known, &mut out);
                    }
                }
            }
            HirStmtKind::EffectSig { params, result, .. } => {
                for hint in params {
                    validate_type(hint, span, known, &mut out);
                }
                if let Some(hint) = result {
                    validate_type(hint, span, known, &mut out);
                }
            }
            _ => {}
        }
        let mut children: Vec<HirChildRef<'_>> = Vec::new();
        children_of_stmt(stmt, &mut children);
        let mut expr_stack: Vec<&HirExpr> = Vec::new();
        for child in children {
            match child {
                HirChildRef::Stmt(inner) => stmt_stack.push(inner),
                HirChildRef::Expr(inner) => expr_stack.push(inner),
            }
        }
        while let Some(expr) = expr_stack.pop() {
            if let HirExprKind::Closure { params, .. } = &expr.kind {
                for param in params {
                    if let Some(hint) = &param.type_hint {
                        validate_type(hint, expr.span.span, known, &mut out);
                    }
                }
            }
            let mut buf: Vec<HirChildRef<'_>> = Vec::new();
            children_of_expr(expr, &mut buf);
            for child in buf {
                if let HirChildRef::Expr(inner) = child {
                    expr_stack.push(inner);
                }
            }
        }
    }
    out
}
