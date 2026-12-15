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
    ConstantConclusion, ConstantValue, ExportKind, MacroProvenance, ModuleExportConclusion,
    TensorWitness,
};
use crate::common::type_error::TypeError;
use crate::common::types::Type;
use crate::common::types::TypeHint;
use crate::hir::program::HirProgram;
use crate::hir::results::TypeckResults;
use crate::hir::typed::{AnalysisSnapshot, TypedHirProgram, expression_nodes, has_recovery_type};
use crate::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use crate::hir::{HirExpr, HirExprKind, HirStmt, HirStmtKind, NodeIdRef};
use crate::typeck::hir_hm;
use crate::typeck::lint::any_density::{AnyDensityConfig, lint_hir_any_density};
use crate::typeck::modules::graph::ModuleGraph;
use crate::typeck::modules::{ImportedModuleSymbols, VirtualModules};

/// 唯一检查/装配入口：把已展开宏的 HIR 精化为「每个表达式都有类型结论」的 `TypedHirProgram`。
///
/// 宏准备与展开由 pipeline/LSP 在调用本入口前完成；typeck 不依赖宏算法层。
/// 失败时返回全部类型诊断（import 阶段诊断在前，根程序诊断在后）；覆盖门禁失败
/// 转化为一条内部错误（附缺失节点数与首个位置），因为那是编译器自身的缺陷，
/// 不应伪装成用户程序错误。
pub fn elaborate(
    hir: HirProgram,
    modules: Option<&VirtualModules>,
) -> Result<TypedHirProgram, Vec<TypeError>> {
    elaborate_with_density_config(hir, modules, "<root>", &AnyDensityConfig::default())
}

/// Elaborate with an explicit per-module `any` density policy (L3002).
///
/// L3002 diagnostics are warnings recorded on the typed program; they never block
/// lowering or change the error channel.
pub(crate) fn elaborate_with_density_config(
    hir: HirProgram,
    modules: Option<&VirtualModules>,
    module_path: &str,
    density: &AnyDensityConfig,
) -> Result<TypedHirProgram, Vec<TypeError>> {
    let output = hir_hm::infer_program_with_modules(&hir, modules);
    finish_elaborate(hir, output, module_path, density)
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
    elaborate_with_density_config(hir, modules, "<imported>", &AnyDensityConfig::default())
}

/// Elaborate the root program from the module graph's resolved symbol table.
pub fn elaborate_with_graph(
    hir: HirProgram,
    graph: &ModuleGraph,
    module: crate::common::ids::ModuleId,
) -> Result<TypedHirProgram, Vec<TypeError>> {
    elaborate_graph_module(hir, graph, module, "<root>", &AnyDensityConfig::default())
}

/// Graph-resolved elaboration with an explicit per-module `any` density policy.
pub(crate) fn elaborate_with_graph_and_density_config(
    hir: HirProgram,
    graph: &ModuleGraph,
    module: crate::common::ids::ModuleId,
    module_path: &str,
    density: &AnyDensityConfig,
) -> Result<TypedHirProgram, Vec<TypeError>> {
    elaborate_graph_module(hir, graph, module, module_path, density)
}

/// Elaborate an imported module from the module graph's resolved symbol table.
pub fn elaborate_imported_with_graph(
    hir: HirProgram,
    graph: &ModuleGraph,
    module: crate::common::ids::ModuleId,
) -> Result<TypedHirProgram, Vec<TypeError>> {
    elaborate_graph_module(
        hir,
        graph,
        module,
        "<imported>",
        &AnyDensityConfig::default(),
    )
}

fn elaborate_graph_module(
    hir: HirProgram,
    graph: &ModuleGraph,
    module: crate::common::ids::ModuleId,
    module_path: &str,
    density: &AnyDensityConfig,
) -> Result<TypedHirProgram, Vec<TypeError>> {
    let empty = ImportedModuleSymbols::default();
    let imported = graph.imported_symbols(module).unwrap_or(&empty);
    let mut output = hir_hm::infer_program_with_imported(&hir, imported);
    output.imported_infos = graph.imported_infos(module).unwrap_or_default().to_vec();
    finish_elaborate(hir, output, module_path, density)
}

/// elaborate / elaborate_imported 的公共收尾（注解校验 + 覆盖门禁）。
fn finish_elaborate(
    mut hir: HirProgram,
    mut output: crate::typeck::hir_hm::HirInferOutput,
    module_path: &str,
    density: &AnyDensityConfig,
) -> Result<TypedHirProgram, Vec<TypeError>> {
    populate_result_tables(&hir, &mut output);
    output
        .diagnostics
        .extend(lint_hir_any_density(module_path, &hir, density));
    let mut errors = output.errors;
    // 类型注解校验（在 HIR 上做，不另造类型解析器）：标注里的具名类型必须是
    // 本程序声明、导入模块导出，或内置类型名。幽灵类型（Tuple/HttpResponse/Task
    // 等既不可构造也没有运行时值）在这里被拒，与旧前端的标注白名单同一边界。
    errors.extend(validate_annotations(&hir, &output.known_named_types));
    errors.extend(validate_public_signatures(&hir, &output.results));
    if !errors.is_empty() {
        return Err(errors);
    }
    for diagnostic in output.diagnostics {
        hir.push_diagnostic(diagnostic);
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
    errors.extend(validate_public_signatures(hir, &output.results));
    let snapshot = AnalysisSnapshot::from_results(hir, &output.results);
    let mut diagnostics = hir.diagnostics().to_vec();
    diagnostics.extend(output.diagnostics);
    diagnostics.extend(lint_hir_any_density(
        "<root>",
        hir,
        &AnyDensityConfig::default(),
    ));
    (snapshot, errors, diagnostics)
}

/// LSP analysis for an already macro-expanded graph-resolved module. The
/// snapshot and diagnostics retain the LSP channel's partial-result behavior.
pub(crate) fn analyze_graph_module_for_lsp(
    hir: HirProgram,
    graph: &ModuleGraph,
    module: crate::common::ids::ModuleId,
) -> (
    HirProgram,
    AnalysisSnapshot,
    Vec<TypeError>,
    Vec<Diagnostic>,
) {
    let empty = ImportedModuleSymbols::default();
    let imported = graph.imported_symbols(module).unwrap_or(&empty);
    let mut output = hir_hm::infer_program_with_imported(&hir, imported);
    output.imported_infos = graph.imported_infos(module).unwrap_or_default().to_vec();
    populate_result_tables(&hir, &mut output);
    let mut errors = output.errors;
    errors.extend(validate_annotations(&hir, &output.known_named_types));
    errors.extend(validate_public_signatures(&hir, &output.results));
    let snapshot = AnalysisSnapshot::from_results(&hir, &output.results);
    let mut diagnostics = hir.diagnostics().to_vec();
    diagnostics.extend(output.diagnostics);
    let module_path = graph
        .module(module)
        .map(|info| info.path.clone())
        .unwrap_or_else(|| "<root>".to_string());
    diagnostics.extend(lint_hir_any_density(
        &module_path,
        &hir,
        &AnyDensityConfig::default(),
    ));
    (hir, snapshot, errors, diagnostics)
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
pub(crate) fn populate_result_tables(program: &HirProgram, output: &mut hir_hm::HirInferOutput) {
    let results = &mut output.results;
    for node in program.walk() {
        match node {
            HirChildRef::Expr(expr) => {
                record_macro_provenance(program, expr.id(), expr.span, results);
                let Some(ty_id) = results.expr_type_id(expr.id()) else {
                    continue;
                };
                if let Type::Tensor {
                    dtype,
                    shape,
                    device,
                } = results.resolve_type(ty_id)
                {
                    let (dtype, shape, device) = ((**dtype).clone(), shape.clone(), device.clone());
                    let dtype = results.arena_mut().intern(dtype);
                    let shape = results.arena_mut().intern_shape(shape);
                    let device = results.arena_mut().intern_device(device);
                    let _ = results.insert_tensor_witness(
                        expr.id(),
                        TensorWitness {
                            dtype,
                            shape,
                            device,
                        },
                    );
                    crate::typeck::rules::tensor::emit_lowering_plan(expr, results);
                }
                if let HirExprKind::Literal(literal) = &expr.kind {
                    let _ = results.insert_constant_conclusion(
                        expr.id(),
                        ConstantConclusion {
                            value: constant_value(literal),
                            ty: ty_id,
                        },
                    );
                }
                if let HirExprKind::NumericCast { expr: source, .. } = &expr.kind
                    && let Some(cast) = results.cast_conclusion(expr.id())
                    && let Some(plan) = cast.plan
                    && let Some(value) = crate::typeck::rules::numeric::constant_value(source)
                {
                    match crate::typeck::rules::numeric::fold_constant(plan, &value) {
                        Ok(value) => {
                            let _ = results.insert_constant_conclusion(
                                expr.id(),
                                ConstantConclusion { value, ty: ty_id },
                            );
                        }
                        Err(error) => {
                            output.errors.push(TypeError::new(
                                expr.span.span.line + 1,
                                format!(
                                    "constant numeric cast failed with CastError::{error} at column {}",
                                    expr.span.span.column + 1
                                ),
                            ));
                        }
                    }
                }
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
                        let sym = results.symbols_mut().intern(name);
                        for field in fields {
                            let _ = results.symbols_mut().intern(&field.name);
                        }
                        let _ = results.arena_mut().intern_nominal(sym);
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
                        let sym = results.symbols_mut().intern(name);
                        for variant in variants {
                            let _ = results.symbols_mut().intern(&variant.name);
                        }
                        let _ = results.arena_mut().intern_nominal(sym);
                        let _ = results.enum_defs.insert(
                            name.clone(),
                            "<local>".to_string(),
                            definition,
                        );
                    }
                    HirStmtKind::Let { name, .. }
                    | HirStmtKind::TypeAlias { name, .. }
                    | HirStmtKind::KernelDef { name, .. }
                    | HirStmtKind::EffectSig { name, .. }
                    | HirStmtKind::Worker { name, .. } => {
                        let _ = results.symbols_mut().intern(name);
                    }
                    HirStmtKind::Loop { var, .. } => {
                        let _ = results.symbols_mut().intern(var);
                    }
                    HirStmtKind::FnDef { name, params, .. } => {
                        let _ = results.symbols_mut().intern(name);
                        for param in params {
                            let _ = results.symbols_mut().intern(&param.name);
                        }
                    }
                    HirStmtKind::TraitDef { name, methods, .. } => {
                        let _ = results.symbols_mut().intern(name);
                        for method in methods {
                            let _ = results.symbols_mut().intern(&method.name);
                        }
                    }
                    HirStmtKind::ImplDef { methods, .. } => {
                        for method in methods {
                            let _ = results.symbols_mut().intern(&method.name);
                        }
                    }
                    HirStmtKind::Public { names, decl } => {
                        let interned_names = names
                            .iter()
                            .map(|name| results.symbols_mut().intern(name))
                            .collect();
                        let _ = results.insert_module_export(
                            stmt.id(),
                            ModuleExportConclusion {
                                node: decl.id(),
                                names: interned_names,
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
    node: NodeIdRef,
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

/// 把 HIR 边界诊断映射到旧类型诊断通道，并保留完整结构化载荷。
fn hir_diagnostic_to_type_error(diagnostic: &Diagnostic) -> TypeError {
    TypeError::from_diagnostic(diagnostic.clone())
}

fn constant_value(literal: &crate::common::Literal) -> ConstantValue {
    match literal {
        crate::common::Literal::String(value, _) => ConstantValue::String(value.clone()),
        crate::common::Literal::Bytes(value, _) => ConstantValue::Bytes(value.clone()),
        crate::common::Literal::Char(value, _) => ConstantValue::Char(*value),
        crate::common::Literal::Int(value, _) => ConstantValue::Int(*value),
        crate::common::Literal::Float(value, _) => ConstantValue::Float(*value),
        crate::common::Literal::TypedInt(value, dtype, _) => {
            ConstantValue::TypedInt(i128::from(*value), *dtype)
        }
        crate::common::Literal::TypedFloat(value, dtype, _) => {
            ConstantValue::TypedFloat(*value, *dtype)
        }
        crate::common::Literal::Bool(value, _) => ConstantValue::Bool(*value),
        crate::common::Literal::Nil(_) => ConstantValue::Nil,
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
                // 注解与构造/方法规则共用同一个正整数域判定，常量表达式也必须先求值。
                if let Some(violation) = crate::typeck::rules::tensor::shape_violation(shape) {
                    out.push(crate::typeck::solver::error::to_external(
                        violation.into_type_error(span),
                    ));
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

/// Exported values and functions must expose checked, recovery-free contracts.
///
/// Explicit annotations are already checked by `validate_annotations`; this
/// boundary additionally rejects inferred exports whose final conclusion is
/// missing or poisoned, including nested recovery sentinels.
fn validate_public_signatures(program: &HirProgram, results: &TypeckResults) -> Vec<TypeError> {
    let mut errors = Vec::new();
    for stmt in &program.stmts {
        let HirStmtKind::Public { decl, .. } = &stmt.kind else {
            continue;
        };
        match &decl.kind {
            HirStmtKind::FnDef {
                name,
                params,
                return_type,
                ..
            } => {
                for param in params {
                    if let Some(hint) = &param.type_hint {
                        validate_public_hint(decl, name, hint, &mut errors);
                    }
                }
                if let Some(hint) = return_type {
                    validate_public_hint(decl, name, hint, &mut errors);
                }
                if let Some(ty) = results.binding(decl.id())
                    && has_recovery_type(ty)
                {
                    errors.push(public_signature_error(
                        decl,
                        format!(
                            "public signature for '{name}' contains recovery type '{}'",
                            ty.name()
                        ),
                    ));
                }
                match results.fn_return_type(name) {
                    Some(ty) if !has_recovery_type(ty) => {}
                    Some(ty) => errors.push(public_signature_error(
                        decl,
                        format!(
                            "public signature for '{name}' contains recovery type '{}'",
                            ty.name()
                        ),
                    )),
                    None if return_type.is_some() => {}
                    None => errors.push(public_signature_error(
                        decl,
                        format!(
                            "public signature for '{name}' has no checked return type (inferred recovery type)"
                        ),
                    )),
                }
            }
            HirStmtKind::Let {
                mutable: _,
                name,
                type_hint,
                ..
            } => {
                if let Some(hint) = type_hint {
                    validate_public_hint(decl, name, hint, &mut errors);
                }
                match results.binding(decl.id()) {
                    Some(ty) if !has_recovery_type(ty) => {}
                    Some(ty) => errors.push(public_signature_error(
                        decl,
                        format!(
                            "public signature for '{name}' contains recovery type '{}'",
                            ty.name()
                        ),
                    )),
                    None => errors.push(public_signature_error(
                        decl,
                        format!(
                            "public signature for '{name}' has no checked type (inferred recovery type)"
                        ),
                    )),
                }
            }
            _ => {}
        }
    }
    errors
}

fn validate_public_hint(
    stmt: &HirStmt,
    name: &str,
    hint: &crate::common::types::TypeHint,
    errors: &mut Vec<TypeError>,
) {
    let ty = hint.to_type();
    if has_recovery_type(ty) {
        errors.push(public_signature_error(
            stmt,
            format!(
                "public signature for '{name}' contains recovery type '{}'",
                ty.name()
            ),
        ));
    }
}

fn public_signature_error(stmt: &HirStmt, message: String) -> TypeError {
    let mut error = TypeError::new(stmt.span.span.line + 1, message);
    error.column = stmt.span.span.column + 1;
    error
}

/// 遍历整棵程序，校验全部类型注解（声明头 / 形参 / 返回 / 字段 / 变体载荷 / 闭包形参）。
fn validate_annotations(program: &HirProgram, known: &HashSet<String>) -> Vec<TypeError> {
    let mut out: Vec<TypeError> = Vec::new();
    let mut stmt_stack: Vec<&HirStmt> = program.stmts.iter().collect();
    while let Some(stmt) = stmt_stack.pop() {
        let span = stmt.span.span;
        match &stmt.kind {
            HirStmtKind::Let {
                mutable: _,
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
