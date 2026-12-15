//! 效果行分析：函数/方法效果行不动点、dispatch 行、闭包体效果行。

use std::cell::RefCell;

use super::*;
use crate::typeck::rules::effects as effect_rules;
use crate::typeck::rules::traits::{ImplMethodKey, ImplRecord, MethodEffectKey};

impl Inferencer {
    /// 当前词法环境里可用于效果行接收者解析的绑定类型。
    pub(crate) fn effect_locals(&self) -> Vec<(String, Type)> {
        let mut locals: HashMap<String, Type> = HashMap::new();
        for scope in &self.scopes {
            for (name, binding) in scope {
                let ty = self.hm.subst.apply(&binding.ty);
                if matches!(ty, Type::Any | Type::Unknown | Type::Error) {
                    locals.remove(name);
                } else {
                    locals.insert(name.clone(), ty);
                }
            }
        }
        locals.into_iter().collect()
    }

    /// 计算全程序 FnDef（含嵌套定义）的效果行不动点，登记到本推断器。
    ///
    /// 导入模块的已推断行作为初始表：跨模块调用的效果由此传播。第一遍只提供
    /// 声明层事实，供函数签名与推断期查询使用；注解诊断在推断完成后用已求解的
    /// 表达式/绑定类型重算，避免把声明层的不完整接收者信息固化成错误。
    pub(crate) fn compute_effect_rows(&mut self, program: &HirProgram) {
        self.effect_receiver_tables = collect_effect_receiver_tables(program);
        let analysis = precompute_fn_effect_rows(
            program,
            &self.imported_effect_rows,
            &self.imported_method_effect_rows,
            &self.imported_effect_methods,
            &self.trait_parents,
            &self.effect_receiver_tables,
            &self.imported_impl_records,
        );
        self.effect_rows = analysis.fn_rows;
        self.method_effect_rows = analysis.method_rows;
        self.trait_default_effect_rows = analysis.trait_default_rows;
        self.effect_impl_methods = analysis.impl_methods;
        self.method_dispatch_rows = RefCell::new(analysis.dispatch_rows);
        self.expr_effect_rows = analysis.expr_rows;
    }

    /// 用最终 HM 结论重算效果行。
    ///
    /// 方法/自由调用的接收者与返回类型直接取推断器实际记录的表达式结论，因而
    /// builtin/net/ext、trait object、`Self` 代换和未注解返回都沿用同一条方法
    /// 分派/签名应用路径，不在效果分析里重建第二套返回类型规则。
    pub(crate) fn refresh_effect_rows(&mut self, program: &HirProgram) {
        self.effect_receiver_tables.expr_types = self
            .recorded_exprs
            .iter()
            .map(|(id, ty)| (*id, self.hm.subst.apply(ty)))
            .collect();
        self.effect_receiver_tables.binding_types = self
            .recorded_bindings
            .iter()
            .map(|(id, ty)| (*id, self.hm.subst.apply(ty)))
            .collect();
        let analysis = precompute_fn_effect_rows(
            program,
            &self.imported_effect_rows,
            &self.imported_method_effect_rows,
            &self.imported_effect_methods,
            &self.trait_parents,
            &self.effect_receiver_tables,
            &self.imported_impl_records,
        );
        self.effect_rows = analysis.fn_rows;
        self.method_effect_rows = analysis.method_rows;
        self.trait_default_effect_rows = analysis.trait_default_rows;
        self.effect_impl_methods = analysis.impl_methods;
        self.method_dispatch_rows = RefCell::new(analysis.dispatch_rows);
        self.expr_effect_rows = analysis.expr_rows;
        self.errors.extend(analysis.errors);
        self.refresh_fn_effect_bindings(program);
    }

    /// 函数绑定里的箭头行与最终不动点同步，但不重新泛化或改变参数/返回类型。
    fn refresh_fn_effect_bindings(&mut self, program: &HirProgram) {
        for def in collect_effect_defs(program) {
            let Some(row) = self.effect_rows.get(def.name).cloned() else {
                continue;
            };
            if let Some(signature) = self.fn_signatures.get_mut(def.name) {
                signature.effect_row = row.clone();
            }
            if let Some(binding) = self
                .scopes
                .first_mut()
                .and_then(|scope| scope.get_mut(def.name))
                && let Some(updated) =
                    replace_arrow_effect_rows(&binding.ty, &row, def.params.len().max(1))
            {
                binding.ty = updated;
            }
        }
    }

    /// 程序边界的效果行检查：顶层语句的残差行不得含非 ambient 标签。
    ///
    /// 与旧 HM 的 `infer_program` 同口径：每个顶层语句的最终行里只要出现未处理
    /// 效果标签（ambient 的 random / tensor 原地写除外），就是编译期错误 ——
    /// 报 `EffectRowMismatch`，与旧管线文案一致（`h_perform` 消息里承诺的契约）。
    pub(crate) fn check_program_effect_boundary(&mut self, program: &HirProgram) {
        let mut errors: Vec<TypeError> = Vec::new();
        {
            let tables = self.row_tables();
            let mut locals: HashMap<String, Type> = HashMap::new();
            for stmt in &program.stmts {
                let target = top_level_decl(stmt);
                let implicit: Vec<(String, Type)> = locals
                    .iter()
                    .map(|(name, ty)| (name.clone(), ty.clone()))
                    .collect();
                let mut ambient: HashSet<String> = HashSet::new();
                let row = effect_row_only(target, &mut ambient, &tables, &implicit);
                if let HirStmtKind::Let { name, .. } = &target.kind {
                    match let_binding_type(target, &locals, &tables) {
                        Some(ty) => {
                            locals.insert(name.clone(), ty);
                        }
                        None => {
                            locals.remove(name);
                        }
                    }
                }
                let offending = row
                    .labels()
                    .into_iter()
                    .find(|label| !crate::common::types::ambient::is_ambient_label(label))
                    .map(|label| label.to_string());
                let Some(label) = offending else {
                    continue;
                };
                errors.push(to_external(externalize_hm_error(
                    HmTypeError::EffectRowMismatch {
                        expected: "no unhandled effects — wrap in a matching `handle` block"
                            .to_string(),
                        got: format!("{{ {label} }}"),
                        span: Some(stmt.span.span),
                    },
                )));
            }
        }
        self.errors.extend(errors);
    }
}

// ----------------------------------------------------------------------
// 效果行推断（HIR 树，纯数据；不跑 HM 约束求解）
// ----------------------------------------------------------------------

/// 效果行树行走可用的两张表。
///
/// 直接调用按名字查 `fn_rows`；方法调用按「接收者可静态确定的类型 + 方法名」
/// 查 `dispatch_rows`（行的并集）。表在不动点每轮重建，行走只读。
pub(crate) struct RowTables<'a> {
    pub(crate) fn_rows: &'a HashMap<String, EffectRow>,
    /// Explicit/inherent method rows retain their canonical impl identity.
    pub(crate) impl_methods: &'a [EffectImplMethod],
    pub(crate) trait_defaults: &'a HashMap<(String, String), EffectRow>,
    pub(crate) impl_records: &'a [ImplRecord],
    pub(crate) trait_parents: &'a HashMap<String, Vec<String>>,
    /// Observable dispatch conclusions, recorded from the same identity-aware lookup.
    pub(crate) dispatch_rows: &'a RefCell<HashMap<(String, String), EffectRow>>,
    /// 程序内名义类型名：识别 `let 绑定 = 构造(...)` 的接收者类型。
    pub(crate) nominal_names: &'a HashSet<String>,
    /// 声明头里的接收者类型事实；所有接收者形态共用这一份投影。
    pub(crate) receivers: &'a EffectReceiverTables,
}

#[derive(Debug, Clone)]
pub(crate) struct EffectImplMethod {
    pub(crate) key: ImplMethodKey,
    pub(crate) receiver_ty: Type,
    pub(crate) row: EffectRow,
}

/// 效果行接收者解析所需的声明类型事实。
#[derive(Debug, Default)]
pub(crate) struct EffectReceiverTables {
    fn_returns: HashMap<String, Type>,
    method_returns: HashMap<(String, String), Type>,
    trait_returns: HashMap<(String, String), Type>,
    struct_fields: HashMap<String, HashMap<String, Type>>,
    struct_field_order: HashMap<String, Vec<String>>,
    struct_type_params: HashMap<String, Vec<String>>,
    /// 推断器实际记录的表达式类型；存在即权威，包括开放/未知类型。
    expr_types: HashMap<NodeIdRef, Type>,
    /// `let` 语句 id → 推断后的绑定类型，供词法环境按求值顺序绑定。
    binding_types: HashMap<NodeIdRef, Type>,
}

/// HIR 侧效果行不动点结果。
#[derive(Debug, Default)]
pub(crate) struct EffectAnalysis {
    /// FnDef 名 → 最终效果行。
    fn_rows: HashMap<String, EffectRow>,
    /// impl 方法与 trait 默认方法最终行；impl 键保留规范泛型身份。
    method_rows: HashMap<MethodEffectKey, EffectRow>,
    /// trait 默认方法体最终行：键 (trait 名, 方法名)。
    trait_default_rows: HashMap<(String, String), EffectRow>,
    /// Final identity-aware method rows used by boundary and conclusion walks.
    impl_methods: Vec<EffectImplMethod>,
    /// 方法分派对表：(目标类型键小写, 方法名小写) → 行并集。
    dispatch_rows: HashMap<(String, String), EffectRow>,
    /// 每个表达式节点的直接效果贡献（与 fn/impl 行同一遍推导）。
    expr_rows: HashMap<NodeIdRef, EffectRow>,
    /// 注解声明行不接受体推断行时产生的诊断。
    errors: Vec<TypeError>,
}

/// 参与效果行不动点的一个函数定义（HIR 纯数据投影）。
pub(crate) struct EffectDef<'a> {
    name: &'a str,
    /// 形参表（按注解投影接收者键，供体里方法调用的 ambient 效果归属）。
    params: &'a [HirParam],
    /// 定义语句的 span（旧管线把注解诊断定位在定义处，这里取同一位置）。
    span: Span,
    body: &'a HirStmt,
    annotation: Option<&'a EffectRow>,
}

/// 参与效果行不动点的一个 impl 方法体 / trait 默认体。
pub(crate) struct MethodEffectDef<'a> {
    /// 方法形参表（含 self 位；按注解投影接收者键）。
    params: &'a [HirParam],
    /// impl 时为 trait 名；trait 默认体时为 trait 自身名。
    trait_name: Option<&'a str>,
    /// 目标类型名（impl 的 target_type；trait 默认体为 trait 名）。
    target_type: &'a str,
    /// impl 声明的规范泛型身份；trait 默认体为空。
    impl_key: String,
    method: &'a str,
    /// 是否是 trait 声明方法（行落到 trait 声明表，而不是 impl 表）。
    is_trait_declaration: bool,
    /// 定义语句的 span（HIR 的方法节点没有独立 span，定位到所属声明头）。
    span: Span,
    /// 默认方法体；required 方法只有声明行，没有可推断的体。
    body: Option<&'a HirStmt>,
    annotation: Option<&'a EffectRow>,
    /// 方法体根作用域里 `self` 的接收者类型。
    self_ty: Type,
}

impl MethodEffectDef<'_> {
    fn method_key(&self) -> ImplMethodKey {
        match self.trait_name {
            Some(trait_name) => {
                ImplMethodKey::trait_impl(trait_name, self.target_type, self.method, &self.impl_key)
            }
            None => ImplMethodKey::inherent(self.target_type, self.method, &self.impl_key),
        }
    }
}

/// 不动点的一轮更新（按三类表分开，避免在只读表借用期间写表）。
pub(crate) enum RowUpdate {
    Fn(String, EffectRow),
    Impl(ImplMethodKey, EffectRow),
    TraitDefault((String, String), EffectRow),
}

/// 效果行树行走任务：显式栈，避免深层嵌套打爆调用栈。
pub(crate) enum RowTask<'a> {
    Stmt(&'a HirStmt),
    Expr(&'a HirExpr),
    /// handle 的收尾：吸收 body 行里的被捕获标签，再并入 handler 行。
    FinishHandle {
        saved: EffectRow,
        effect: String,
        handler: &'a HirStmt,
        expr: &'a HirExpr,
        was_present: bool,
    },
    /// 退出一个词法块：恢复进入前的「变量名 → 接收者类型」表。
    RestoreLocals(HashMap<String, Type>),
    /// 初始值与初始化块求值后，按新绑定更新词法环境。
    BindLet {
        name: String,
        ty: Option<Type>,
    },
    /// 进入闭包体：绑定形参，并按是否立即调用决定是否隔离效果行。
    ClosureBody {
        body: &'a HirStmt,
        params: &'a [HirParam],
        isolate: bool,
    },
    /// 退出非立即调用的闭包体，恢复外层效果行与 handler ambient 集。
    FinishClosure {
        saved: EffectRow,
        saved_ambient: HashSet<String>,
    },
}

/// 把 HIR 子节点按原顺序压栈（栈后进先出，因此倒序压入）。
pub(crate) fn push_row_children<'a>(
    stack: &mut Vec<RowTask<'a>>,
    children: &mut Vec<HirChildRef<'a>>,
) {
    for child in children.drain(..).rev() {
        stack.push(match child {
            HirChildRef::Stmt(stmt) => RowTask::Stmt(stmt),
            HirChildRef::Expr(expr) => RowTask::Expr(expr),
        });
    }
}

/// 计算一个函数体的效果行。
///
/// 算法与 witness 管线 `precompute_fn_effect_rows` / `tree_effect_row` 同语义，
/// 但遍历对象是 HIR 节点：
/// - `Perform`：不在外层 handle 的已处理集里时产生标签；
/// - `Handle`：body 行去掉被捕获标签后，并入同层的 handler 行；
/// - 直接调用：并入被调 FnDef 在登记表里的行；立即调用的闭包内联其体；
/// - 方法调用：接收者能静态确定类型时（`self` 按 impl/trait 目标类型、`let`
///   绑定按构造名或注解），并入该类型上同名方法的派发行并集；无法确定接收者
///   类型的方法调用不贡献标签（与旧管线体行同向，避免误报）；
/// - `random` 与张量原地写方法：并入 ambient 标签（旧管线在推断期同样产生）；
/// - 闭包与函数定义节点本身视为纯（行在调用时发生，不并入定义处）。
///
/// `implicit_locals` 给出体根作用域里已绑定的「变量名 → 接收者类型键」，
/// impl/trait 方法体用它在 `self.method()` 上做方法分派。词法块进入 / 退出
/// 各保存 / 恢复一次局部表；`let` 的类型键来自构造名、注解或变量别名。
///
/// `sink` 收到每个表达式节点的**直接**效果贡献（子节点各自贡献自己的行）。这条
/// 行走是效果推导的唯一规则：`expr_effects`、`fn_effect_rows` 与
/// `method_effect_rows` 全部来自它，因此三者不可能出现接收者键分歧。
pub(crate) fn effect_row_of_body(
    root: &HirStmt,
    ambient: &mut HashSet<String>,
    tables: &RowTables<'_>,
    implicit_locals: &[(String, Type)],
    sink: &mut dyn FnMut(&HirExpr, EffectRow),
) -> EffectRow {
    let mut stack: Vec<RowTask<'_>> = vec![RowTask::Stmt(root)];
    let mut cur = EffectRow::Empty;
    let mut children: Vec<HirChildRef<'_>> = Vec::new();
    let mut locals: HashMap<String, Type> = implicit_locals
        .iter()
        .map(|(name, ty)| ((*name).to_string(), ty.clone()))
        .collect();
    while let Some(task) = stack.pop() {
        match task {
            RowTask::RestoreLocals(saved) => locals = saved,
            RowTask::BindLet { name, ty } => match ty {
                Some(ty) => {
                    locals.insert(name, ty);
                }
                None => {
                    locals.remove(&name);
                }
            },
            RowTask::FinishClosure {
                saved,
                saved_ambient,
            } => {
                cur = saved;
                *ambient = saved_ambient;
            }
            RowTask::ClosureBody {
                body,
                params,
                isolate,
            } => {
                let saved_locals = locals.clone();
                for param in params {
                    locals.remove(&param.name);
                }
                for (name, ty) in param_receiver_types(params) {
                    locals.insert(name, ty);
                }
                if isolate {
                    let saved = std::mem::take(&mut cur);
                    let saved_ambient = std::mem::take(ambient);
                    stack.push(RowTask::FinishClosure {
                        saved,
                        saved_ambient,
                    });
                }
                stack.push(RowTask::RestoreLocals(saved_locals));
                stack.push(RowTask::Stmt(body));
            }
            RowTask::FinishHandle {
                saved,
                effect,
                handler,
                expr,
                was_present,
            } => {
                let absorbed = effect_rules::residual(
                    &cur,
                    &std::collections::BTreeSet::from([effect.clone()]),
                );
                if !was_present {
                    ambient.remove(&effect);
                }
                sink(expr, absorbed.clone());
                cur = union_effect_rows(&saved, &absorbed);
                stack.push(RowTask::Stmt(handler));
            }
            RowTask::Stmt(stmt) => match &stmt.kind {
                // 声明容器本身纯：体的行在调用/默认方法发生时归属各自定义。
                HirStmtKind::FnDef { .. }
                | HirStmtKind::ImplDef { .. }
                | HirStmtKind::TraitDef { .. }
                | HirStmtKind::KernelDef { .. }
                | HirStmtKind::MacroDef { .. } => {}
                // 块：进入时保存局部表，子语句按原顺序处理，退出时恢复。
                HirStmtKind::Block(stmts) => {
                    stack.push(RowTask::RestoreLocals(locals.clone()));
                    for child in stmts.iter().rev() {
                        stack.push(RowTask::Stmt(child));
                    }
                }
                HirStmtKind::Let {
                    mutable: _,
                    name,
                    value,
                    init_body,
                    ..
                } => {
                    let ty = let_binding_type(stmt, &locals, tables);
                    stack.push(RowTask::BindLet {
                        name: name.clone(),
                        ty,
                    });
                    if let Some(body) = init_body {
                        stack.push(RowTask::Stmt(body));
                    }
                    if let Some(value) = value {
                        stack.push(RowTask::Expr(value));
                    }
                }
                _ => {
                    children.clear();
                    children_of_stmt(stmt, &mut children);
                    push_row_children(&mut stack, &mut children);
                }
            },
            RowTask::Expr(expr) => {
                // 本节点的直接贡献先收集到 `direct`，分支结束后再并入 `cur`：子节点
                // 只压栈不求值，因此并入时机不影响既有语义。
                let mut direct = EffectRow::Empty;
                let mut defer_sink = false;
                match &expr.kind {
                    HirExprKind::Perform { effect, args } => {
                        if !ambient.contains(effect) {
                            direct = union_effect_rows(&direct, &label_row(effect));
                        }
                        for arg in args.iter().rev() {
                            stack.push(RowTask::Expr(arg));
                        }
                    }
                    HirExprKind::Handle {
                        effect,
                        body,
                        handler,
                        ..
                    } => {
                        let was_present = !ambient.insert(effect.clone());
                        let saved = std::mem::take(&mut cur);
                        defer_sink = true;
                        stack.push(RowTask::FinishHandle {
                            saved,
                            effect: effect.clone(),
                            handler,
                            expr,
                            was_present,
                        });
                        stack.push(RowTask::Stmt(body));
                    }
                    HirExprKind::Call {
                        callee,
                        args,
                        named_args,
                    } => {
                        for (_name, arg) in named_args.iter().rev() {
                            stack.push(RowTask::Expr(arg));
                        }
                        for arg in args.iter().rev() {
                            stack.push(RowTask::Expr(arg));
                        }
                        match callee {
                            HirCallee::Name(name)
                            | HirCallee::Var(name)
                            | HirCallee::GenericName { name, .. } => {
                                if let Some(row) = tables.fn_rows.get(name) {
                                    direct = union_effect_rows(&direct, row);
                                }
                                direct =
                                    union_effect_rows(&direct, &builtin_call_ambient_row(name));
                            }
                            HirCallee::Evaluated(evaluated) => match &evaluated.kind {
                                HirExprKind::Closure { params, body, .. } => {
                                    for param in params {
                                        if let Some(default) = &param.default {
                                            stack.push(RowTask::Expr(default));
                                        }
                                    }
                                    stack.push(RowTask::ClosureBody {
                                        body,
                                        params,
                                        isolate: false,
                                    });
                                }
                                _ => stack.push(RowTask::Expr(evaluated)),
                            },
                            HirCallee::Builtin(_) | HirCallee::Method(_, _) => {}
                        }
                    }
                    HirExprKind::MethodCall {
                        receiver,
                        method,
                        args,
                        named_args,
                    } => {
                        for (_name, arg) in named_args.iter().rev() {
                            stack.push(RowTask::Expr(arg));
                        }
                        for arg in args.iter().rev() {
                            stack.push(RowTask::Expr(arg));
                        }
                        if matches!(method.as_str(), "fill_" | "add_" | "mul_") {
                            direct = union_effect_rows(
                                &direct,
                                &label_row(crate::common::types::ambient::TENSOR_MUTATE_LABEL),
                            );
                        }
                        let module = match &receiver.kind {
                            HirExprKind::Variable(name) if name == "random" => Some("random"),
                            HirExprKind::Variable(name)
                                if crate::common::builtins::MODULE_OBJECTS
                                    .iter()
                                    .any(|(module, _)| *module == name.as_str()) =>
                            {
                                Some(name.as_str())
                            }
                            _ => None,
                        };
                        if let Some(module) = module {
                            direct = union_effect_rows(
                                &direct,
                                &module_method_ambient_row(module, method),
                            );
                            stack.push(RowTask::Expr(receiver));
                        } else {
                            // 方法分派：接收者能静态确定类型时并入该方法的派发行与
                            // 接收者类型自带的 ambient 效果（io / async）。
                            let receiver_ty = receiver_type_for_expr(receiver, &locals, tables);
                            if let Some(ty) = &receiver_ty
                                && let Some(row) = effect_method_row(tables, ty, method)
                            {
                                direct = union_effect_rows(&direct, &row);
                            }
                            let receiver_key = receiver_ty.as_ref().and_then(tracked_receiver_key);
                            direct = union_effect_rows(
                                &direct,
                                &ambient_method_row(receiver_key.as_deref(), method),
                            );
                            stack.push(RowTask::Expr(receiver));
                        }
                    }
                    // 闭包定义节点本身纯，但体仍需记录逐节点结论；立即调用另外内联。
                    HirExprKind::Closure { params, body, .. } => {
                        for param in params {
                            if let Some(default) = &param.default {
                                stack.push(RowTask::Expr(default));
                            }
                        }
                        stack.push(RowTask::ClosureBody {
                            body,
                            params,
                            isolate: true,
                        });
                    }
                    _ => {
                        children.clear();
                        children_of_expr(expr, &mut children);
                        push_row_children(&mut stack, &mut children);
                    }
                }
                cur = union_effect_rows(&cur, &direct);
                if !defer_sink {
                    sink(expr, direct);
                }
            }
        }
    }
    cur
}

/// 不记录逐节点行的行走（边界检查与注解检查只需要聚合行）。
pub(crate) fn effect_row_only(
    root: &HirStmt,
    ambient: &mut HashSet<String>,
    tables: &RowTables<'_>,
    implicit_locals: &[(String, Type)],
) -> EffectRow {
    effect_row_of_body(
        root,
        ambient,
        tables,
        implicit_locals,
        &mut |_expr, _row| {},
    )
}

/// 收敛后的一遍记录：把每个表达式节点的直接效果贡献写进 `expr_rows`。
///
/// 覆盖范围与结论一致：顶层语句（非定义容器）+ 全部 FnDef 体 + 全部 impl/trait
/// 方法体。定义容器的体由各自的定义条目覆盖，因此顶层遍历跳过它们，避免同一节点
/// 被记录两次。
fn record_expr_effect_rows(
    program: &HirProgram,
    tables: &RowTables<'_>,
    defs: &[EffectDef<'_>],
    method_defs: &[MethodEffectDef<'_>],
) -> HashMap<NodeIdRef, EffectRow> {
    let mut rows: HashMap<NodeIdRef, EffectRow> = HashMap::new();
    let mut sink = |expr: &HirExpr, row: EffectRow| {
        rows.entry(expr.id()).or_insert(row);
    };
    let mut locals: HashMap<String, Type> = HashMap::new();
    for stmt in &program.stmts {
        let target = top_level_decl(stmt);
        if is_effect_definition_container(target) {
            continue;
        }
        let implicit: Vec<(String, Type)> = locals
            .iter()
            .map(|(name, ty)| (name.clone(), ty.clone()))
            .collect();
        let _ = effect_row_of_body(target, &mut HashSet::new(), tables, &implicit, &mut sink);
        if let HirStmtKind::Let { name, .. } = &target.kind {
            match let_binding_type(target, &locals, tables) {
                Some(ty) => {
                    locals.insert(name.clone(), ty);
                }
                None => {
                    locals.remove(name);
                }
            }
        }
    }
    // 隐式局部表与不动点轮次完全一致：FnDef 使用形参注解，方法体再叠加 self。
    for def in defs {
        let implicit = param_receiver_types(def.params);
        let _ = effect_row_of_body(def.body, &mut HashSet::new(), tables, &implicit, &mut sink);
    }
    for def in method_defs {
        let Some(body) = def.body else {
            continue;
        };
        let mut implicit = param_receiver_types(def.params);
        implicit.push(("self".to_string(), def.self_ty.clone()));
        let _ = effect_row_of_body(body, &mut HashSet::new(), tables, &implicit, &mut sink);
    }
    rows
}

fn top_level_decl(stmt: &HirStmt) -> &HirStmt {
    match &stmt.kind {
        HirStmtKind::Public { decl, .. } => decl.as_ref(),
        _ => stmt,
    }
}

fn is_effect_definition_container(stmt: &HirStmt) -> bool {
    matches!(
        stmt.kind,
        HirStmtKind::FnDef { .. }
            | HirStmtKind::ImplDef { .. }
            | HirStmtKind::TraitDef { .. }
            | HirStmtKind::KernelDef { .. }
            | HirStmtKind::MacroDef { .. }
    )
}

/// `let` 的接收者类型：优先最终推断结论，否则用声明层事实。
fn let_binding_type(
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

/// `let` 绑定的接收者类型：注解 → 表达式声明类型 → 变量别名。
pub(crate) fn let_receiver_type(
    type_hint: Option<&TypeHint>,
    value: Option<&HirExpr>,
    locals: &HashMap<String, Type>,
    tables: &RowTables<'_>,
) -> Option<Type> {
    if let Some(hint) = type_hint {
        return Some(hint.to_type().clone());
    }
    let value = value?;
    if matches!(value.kind, HirExprKind::Spawn { .. }) {
        // 声明层尚无表达式结论：载荷未知；刷新后经 recorded expr_types 取回精确类型。
        return receiver_type_for_expr(value, locals, tables)
            .or_else(|| Some(Type::TaskHandle(Box::new(Type::Unknown))));
    }
    receiver_type_for_expr(value, locals, tables)
}

/// 所有接收者形态共用的类型解析规则。
fn receiver_type_for_expr(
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
            callee: HirCallee::Name(name) | HirCallee::GenericName { name, .. },
            args,
            named_args,
        } => tables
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
            }),
        HirExprKind::MethodCall {
            receiver, method, ..
        } => {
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

/// 形参类型注解 → 接收者类型（供效果行树行走识别 `p.read_text()` 这类调用）。
pub(crate) fn param_receiver_types(params: &[HirParam]) -> Vec<(String, Type)> {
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

/// 闭包词法环境：所有形参先遮蔽外层同名绑定，再插入可解析的注解类型。
pub(crate) fn closure_receiver_types(
    mut implicit: Vec<(String, Type)>,
    params: &[HirParam],
) -> Vec<(String, Type)> {
    implicit.retain(|(name, _)| !params.iter().any(|param| param.name == *name));
    implicit.extend(param_receiver_types(params));
    implicit
}

/// 内建自由调用的 ambient 效果（类型检查与结论投影共用）。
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

/// 模块方法调用的 ambient 效果（类型检查与结论投影共用）。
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

/// 接收者类型自带的方法 ambient 效果（旧 HM `attach_method_ambient_effects` 同口径）。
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

/// Effect dispatch uses the same canonical impl identities as coherence and
/// signature lookup. The concrete receiver shape selects applicable impls;
/// target/method strings are used only for the observable conclusion key.
fn effect_method_row(tables: &RowTables<'_>, receiver: &Type, method: &str) -> Option<EffectRow> {
    receiver_target_key(receiver)?;
    let selected = match receiver {
        Type::Trait { name, generics }
        | Type::TraitObject {
            trait_name: name,
            generics,
        } => {
            let default = tables
                .trait_defaults
                .iter()
                .find(|((trait_name, candidate), _)| {
                    trait_name.eq_ignore_ascii_case(name) && candidate.eq_ignore_ascii_case(method)
                })
                .map(|(_, row)| row.clone());
            let implied = tables
                .impl_methods
                .iter()
                .filter(|entry| {
                    effect_impl_matches_trait_object(tables, entry, name, generics, method)
                })
                .map(|entry| entry.row.clone())
                .reduce(|left, right| union_effect_rows(&left, &right));
            match (default, implied) {
                (Some(default), Some(implied)) => Some(union_effect_rows(&default, &implied)),
                (default, implied) => default.or(implied),
            }
        }
        _ => {
            let inherent = crate::typeck::rules::traits::most_specific_matches(
                tables.impl_methods.iter().filter(|entry| {
                    entry.key.trait_name.is_empty()
                        && entry.key.method.eq_ignore_ascii_case(method)
                        && crate::typeck::rules::traits::impl_type_matches(
                            &entry.receiver_ty,
                            receiver,
                        )
                }),
                receiver,
                |entry| &entry.receiver_ty,
                |entry| entry.key.impl_key.as_str(),
            );
            if !inherent.is_empty() {
                Some(
                    inherent
                        .iter()
                        .map(|entry| entry.row.clone())
                        .reduce(|left, right| union_effect_rows(&left, &right))
                        .expect("non-empty inherent candidates"),
                )
            } else {
                let dispatch = crate::typeck::rules::traits::resolve_concrete_trait_method(
                    receiver,
                    method,
                    tables.impl_records,
                    |trait_name| {
                        tables
                            .trait_parents
                            .get(trait_name)
                            .cloned()
                            .unwrap_or_default()
                    },
                    |record, trait_name| {
                        tables
                            .impl_methods
                            .iter()
                            .filter(|entry| {
                                entry.key.impl_key == record.key
                                    && entry.key.trait_name.eq_ignore_ascii_case(trait_name)
                                    && entry.key.method.eq_ignore_ascii_case(method)
                                    && crate::typeck::rules::traits::impl_type_matches(
                                        &entry.receiver_ty,
                                        receiver,
                                    )
                            })
                            .map(|entry| entry.row.clone())
                            .collect()
                    },
                    |trait_name| {
                        tables
                            .trait_defaults
                            .iter()
                            .find_map(|((candidate, name), row)| {
                                (candidate.eq_ignore_ascii_case(trait_name)
                                    && name.eq_ignore_ascii_case(method))
                                .then(|| row.clone())
                            })
                    },
                );
                match dispatch {
                    crate::common::method_dispatch::TraitMethodDispatch::Explicit {
                        method: row,
                        ..
                    }
                    | crate::common::method_dispatch::TraitMethodDispatch::Default {
                        method: row,
                        ..
                    } => Some(row),
                    crate::common::method_dispatch::TraitMethodDispatch::Ambiguous { .. }
                    | crate::common::method_dispatch::TraitMethodDispatch::Missing => None,
                }
            }
        }
    };
    if let Some(row) = &selected {
        let key = (effect_receiver_key(receiver), method.to_ascii_lowercase());
        merge_dispatch_row(&mut tables.dispatch_rows.borrow_mut(), key, row);
    }
    selected
}

fn effect_impl_matches_trait_object(
    tables: &RowTables<'_>,
    entry: &EffectImplMethod,
    trait_name: &str,
    generics: &[Type],
    method: &str,
) -> bool {
    if !entry.key.trait_name.eq_ignore_ascii_case(trait_name)
        || !entry.key.method.eq_ignore_ascii_case(method)
    {
        return false;
    }
    if generics.is_empty() {
        return true;
    }
    let Some(record) = tables
        .impl_records
        .iter()
        .find(|record| record.key == entry.key.impl_key)
    else {
        return true;
    };
    record.trait_generics.len() == generics.len()
        && record
            .trait_generics
            .iter()
            .zip(generics)
            .all(|(registered, actual)| {
                crate::typeck::rules::traits::impl_type_matches(registered, actual)
            })
}

/// Canonical concrete receiver key used by observable dispatch conclusions.
fn effect_receiver_key(ty: &Type) -> String {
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

/// 能作为方法接收者使用的类型键（小写）。只在语法上确定时返回，避免猜测。
pub(crate) fn tracked_receiver_key(ty: &Type) -> Option<String> {
    receiver_target_key(ty).map(|key| key.to_ascii_lowercase())
}

/// 效果行不动点预计算（HIR 版本）。
///
/// 顺序推断看不到后定义函数的体行，互递归与前向引用会漏标签。这里用纯树
/// 行走把全部 FnDef（含嵌套定义）与 impl/trait 方法体各自的行迭代到不动点：
/// - 行单调增长（标签只增不减），标签来源是有限的 Perform 节点与登记表行，
///   迭代必然终止（另设 64 轮防御上限）；
/// - 定义节点本身是纯的（行在调用时发生），但全部定义各自计算行 ——
///   前向引用与互递归由此可见；
/// - 方法调用按接收者可静态确定的类型查派发行（`self` 按目标类型、`let` 绑定
///   按构造名/注解），无法确定接收者类型时不贡献标签（避免误报）；
/// - 有注解时以注解为声明行：闭注解直接用声明行（体行另外检查），
///   开注解取声明与体行的并集；省略注解按 ADR §7 视为显式 `pure`；
/// - 迭代收敛后，逐个检查「体推断行 ⊆ 注解声明行」。
pub(crate) fn precompute_fn_effect_rows(
    program: &HirProgram,
    seed: &HashMap<String, EffectRow>,
    imported_method_rows: &HashMap<MethodEffectKey, EffectRow>,
    imported_effect_methods: &[EffectImplMethod],
    imported_trait_parents: &HashMap<String, Vec<String>>,
    receivers: &EffectReceiverTables,
    imported_impl_records: &[ImplRecord],
) -> EffectAnalysis {
    let defs = collect_effect_defs(program);
    let method_defs = collect_method_effect_defs(program);
    let nominal_names = collect_nominal_names(program);
    let mut impl_records = imported_impl_records.to_vec();
    impl_records.extend(crate::typeck::rules::traits::local_impl_records(program));
    let mut trait_parents = imported_trait_parents.clone();
    walk_stmts(program, &mut |stmt| {
        if let HirStmtKind::TraitDef { name, parents, .. } = &stmt.kind {
            trait_parents.insert(name.clone(), parents.clone());
        }
    });
    let imported_trait_defaults = imported_method_rows
        .iter()
        .filter_map(|(key, row)| match key {
            MethodEffectKey::TraitDefault { trait_name, method } => {
                Some(((trait_name.clone(), method.clone()), row.clone()))
            }
            MethodEffectKey::Impl(_) => None,
        })
        .collect::<HashMap<_, _>>();
    let mut fn_table: HashMap<String, EffectRow> = seed.clone();
    let mut impl_rows: HashMap<ImplMethodKey, EffectRow> = HashMap::new();
    let mut trait_default_rows: HashMap<(String, String), EffectRow> = HashMap::new();
    let dispatch_rows = RefCell::new(HashMap::new());
    const MAX_ROUNDS: usize = 64;
    for _round in 0..MAX_ROUNDS {
        let mut round_impl_methods = imported_effect_methods.to_vec();
        for def in method_defs.iter().filter(|def| !def.is_trait_declaration) {
            if let Some(row) = impl_rows.get(&def.method_key()) {
                round_impl_methods.push(EffectImplMethod {
                    key: def.method_key(),
                    receiver_ty: def.self_ty.clone(),
                    row: row.clone(),
                });
            }
        }
        let mut round_trait_defaults = imported_trait_defaults.clone();
        round_trait_defaults.extend(trait_default_rows.clone());
        let mut updates: Vec<RowUpdate> = Vec::new();
        {
            let tables = RowTables {
                fn_rows: &fn_table,
                impl_methods: &round_impl_methods,
                trait_defaults: &round_trait_defaults,
                impl_records: &impl_records,
                trait_parents: &trait_parents,
                dispatch_rows: &dispatch_rows,
                nominal_names: &nominal_names,
                receivers,
            };
            for def in &defs {
                let implicit = param_receiver_types(def.params);
                let body_row = effect_row_only(def.body, &mut HashSet::new(), &tables, &implicit);
                let row = effective_effect_row(def.annotation, &body_row);
                let merged = match fn_table.get(def.name) {
                    Some(previous) => union_effect_rows(previous, &row),
                    None => row,
                };
                if fn_table.get(def.name) != Some(&merged) {
                    updates.push(RowUpdate::Fn(def.name.to_string(), merged));
                }
            }
            for def in &method_defs {
                let mut implicit = param_receiver_types(def.params);
                implicit.push(("self".to_string(), def.self_ty.clone()));
                let body_row = def.body.map_or(EffectRow::Empty, |body| {
                    effect_row_only(body, &mut HashSet::new(), &tables, &implicit)
                });
                let row = effective_effect_row(def.annotation, &body_row);
                if def.is_trait_declaration {
                    let key = (def.target_type.to_string(), def.method.to_string());
                    let merged = match trait_default_rows.get(&key) {
                        Some(previous) => union_effect_rows(previous, &row),
                        None => row,
                    };
                    if trait_default_rows.get(&key) != Some(&merged) {
                        updates.push(RowUpdate::TraitDefault(key, merged));
                    }
                } else {
                    let key = def.method_key();
                    let merged = match impl_rows.get(&key) {
                        Some(previous) => union_effect_rows(previous, &row),
                        None => row,
                    };
                    if impl_rows.get(&key) != Some(&merged) {
                        updates.push(RowUpdate::Impl(key, merged));
                    }
                }
            }
        }
        let mut changed = false;
        for update in updates {
            changed = true;
            match update {
                RowUpdate::Fn(key, row) => merge_row_into(&mut fn_table, key, row),
                RowUpdate::Impl(key, row) => merge_row_into(&mut impl_rows, key, row),
                RowUpdate::TraitDefault(key, row) => {
                    merge_row_into(&mut trait_default_rows, key, row);
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut final_impl_methods = imported_effect_methods.to_vec();
    for def in method_defs.iter().filter(|def| !def.is_trait_declaration) {
        if let Some(row) = impl_rows.get(&def.method_key()) {
            final_impl_methods.push(EffectImplMethod {
                key: def.method_key(),
                receiver_ty: def.self_ty.clone(),
                row: row.clone(),
            });
        }
    }
    let mut final_trait_defaults = imported_trait_defaults.clone();
    final_trait_defaults.extend(trait_default_rows.clone());
    let mut errors = Vec::new();
    {
        let tables = RowTables {
            fn_rows: &fn_table,
            impl_methods: &final_impl_methods,
            trait_defaults: &final_trait_defaults,
            impl_records: &impl_records,
            trait_parents: &trait_parents,
            dispatch_rows: &dispatch_rows,
            nominal_names: &nominal_names,
            receivers,
        };
        let implicit_pure = EffectRow::Empty;
        for def in &defs {
            let annotation = def.annotation.unwrap_or(&implicit_pure);
            let context = format!("fn '{}'", def.name);
            let implicit = param_receiver_types(def.params);
            if let Some(error) = check_body_row_against_annotation(
                annotation, def.body, &context, def.span, &tables, &implicit,
            ) {
                errors.push(error);
            }
        }
        for def in &method_defs {
            let Some(body) = def.body else {
                continue;
            };
            let annotation = def.annotation.unwrap_or(&implicit_pure);
            let context = if def.is_trait_declaration {
                format!("trait method '{}::{}'", def.target_type, def.method)
            } else {
                format!("method '{}::{}'", def.target_type, def.method)
            };
            let mut implicit = param_receiver_types(def.params);
            implicit.push(("self".to_string(), def.self_ty.clone()));
            if let Some(error) = check_body_row_against_annotation(
                annotation, body, &context, def.span, &tables, &implicit,
            ) {
                errors.push(error);
            }
        }
    }
    // 收敛后记录逐节点直接贡献：与 fn_rows / impl_rows 出自同一遍行走规则。
    let expr_rows = {
        let tables = RowTables {
            fn_rows: &fn_table,
            impl_methods: &final_impl_methods,
            trait_defaults: &final_trait_defaults,
            impl_records: &impl_records,
            trait_parents: &trait_parents,
            dispatch_rows: &dispatch_rows,
            nominal_names: &nominal_names,
            receivers,
        };
        record_expr_effect_rows(program, &tables, &defs, &method_defs)
    };
    // 对外只暴露本模块定义的函数行；导入行仅作为不动点初始表参与调用点合并。
    let defined: HashSet<&str> = defs.iter().map(|def| def.name).collect();
    let fn_rows = fn_table
        .into_iter()
        .filter(|(name, _row)| defined.contains(name.as_str()))
        .collect();
    let mut method_rows = impl_rows
        .into_iter()
        .map(|(key, row)| (MethodEffectKey::Impl(key), row))
        .collect::<HashMap<_, _>>();
    for ((trait_name, method), row) in trait_default_rows {
        method_rows.insert(MethodEffectKey::trait_default(&trait_name, &method), row);
    }
    EffectAnalysis {
        fn_rows,
        method_rows,
        trait_default_rows: final_trait_defaults,
        impl_methods: final_impl_methods,
        dispatch_rows: dispatch_rows.into_inner(),
        expr_rows,
        errors,
    }
}

/// 注解声明行与体行的合成：闭注解取声明行，开注解取并集，无注解按 pure。
pub(crate) fn effective_effect_row(
    annotation: Option<&EffectRow>,
    body_row: &EffectRow,
) -> EffectRow {
    effect_rules::effective_row(annotation, body_row)
}

/// 把一行并入表的既有行（键已存在时取并集）。
pub(crate) fn merge_row_into<K: std::hash::Hash + Eq>(
    table: &mut HashMap<K, EffectRow>,
    key: K,
    row: EffectRow,
) {
    let merged = match table.get(&key) {
        Some(previous) => union_effect_rows(previous, &row),
        None => row,
    };
    table.insert(key, merged);
}

/// 派发行的并集写入。
pub(crate) fn merge_dispatch_row(
    rows: &mut HashMap<(String, String), EffectRow>,
    key: (String, String),
    row: &EffectRow,
) {
    let merged = match rows.get(&key) {
        Some(previous) => union_effect_rows(previous, row),
        None => row.clone(),
    };
    rows.insert(key, merged);
}

/// 收集全部 FnDef（含嵌套定义）的效果行计算输入。
pub(crate) fn collect_effect_defs(program: &HirProgram) -> Vec<EffectDef<'_>> {
    let mut defs = Vec::new();
    walk_stmts(program, &mut |stmt| {
        if let HirStmtKind::FnDef {
            name,
            params,
            effect_annotation,
            body,
            ..
        } = &stmt.kind
        {
            defs.push(EffectDef {
                name,
                params,
                span: stmt.span.span,
                body,
                annotation: effect_annotation.as_ref(),
            });
        }
    });
    defs
}

/// 收集全部 impl 方法体与 trait 默认体（效果行不动点的定义集合）。
///
/// HIR 的 trait/impl 方法节点没有独立 span，诊断定位到所属声明头（与旧管线
/// 的方法级 span 存在位置差异，文案口径一致）。`self_ty` 是方法体里 `self`
/// 的接收者类型，供所有接收者形态共用分派键投影。
pub(crate) fn collect_method_effect_defs(program: &HirProgram) -> Vec<MethodEffectDef<'_>> {
    let mut out = Vec::new();
    walk_stmts(program, &mut |stmt| match &stmt.kind {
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
                out.push(MethodEffectDef {
                    params: &method.params,
                    trait_name: Some(name),
                    target_type: name,
                    impl_key: String::new(),
                    method: &method.name,
                    is_trait_declaration: true,
                    span: stmt.span.span,
                    body: method.default_body.as_deref(),
                    annotation: method.effect_annotation.as_ref(),
                    self_ty: self_ty.clone(),
                });
            }
        }
        HirStmtKind::ImplDef {
            type_params,
            const_params,
            param_kinds,
            trait_name,
            trait_generics,
            target_type,
            target_generics,
            methods,
            ..
        } => {
            let binders =
                crate::typeck::rules::traits::impl_binders(type_params, const_params, param_kinds);
            let impl_key = crate::typeck::rules::traits::impl_key(
                trait_name.as_deref().unwrap_or_default(),
                target_type,
                trait_generics,
                target_generics,
                &binders,
            );
            let self_ty =
                crate::typeck::rules::traits::impl_receiver_type(target_type, target_generics);
            for method in methods {
                out.push(MethodEffectDef {
                    params: &method.params,
                    trait_name: trait_name.as_deref(),
                    target_type,
                    impl_key: impl_key.clone(),
                    method: &method.name,
                    is_trait_declaration: false,
                    span: stmt.span.span,
                    body: Some(&method.body),
                    annotation: method.effect_annotation.as_ref(),
                    self_ty: self_ty.clone(),
                });
            }
        }
        _ => {}
    });
    out
}

/// 收集效果行接收者解析所需的声明类型事实。
fn collect_effect_receiver_tables(program: &HirProgram) -> EffectReceiverTables {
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

/// 收集程序内的名义类型名（struct / enum / trait），用于识别构造表达式。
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

/// 检查体推断行是否被闭注解声明行接受；不满足时返回与旧管线同文案的诊断。
///
/// 旧管线（`check_declared_effect_row`）的口径：闭注解的标签集必须覆盖体行的
/// 全部标签，否则报 `body performs forbidden effect(s): ...`；开注解（`..r`）
/// 不检查。HIR 版本沿用同一判定与文案。
pub(crate) fn check_body_row_against_annotation(
    annotation: &EffectRow,
    body: &HirStmt,
    context: &str,
    span: Span,
    tables: &RowTables<'_>,
    implicit_locals: &[(String, Type)],
) -> Option<TypeError> {
    if annotation.is_open() {
        return None;
    }
    let body_row = effect_row_only(body, &mut HashSet::new(), tables, implicit_locals);
    let forbidden = effect_rules::forbidden_labels(annotation, &body_row);
    if forbidden.is_empty() {
        return None;
    }
    Some(to_external(externalize_hm_error(
        HmTypeError::EffectRowMismatch {
            expected: format!("{context} declared effect row `! {annotation}`"),
            got: format!(
                "body performs forbidden effect(s): {}",
                forbidden.join(", ")
            ),
            span: Some(span),
        },
    )))
}

/// 替换函数方案参数层箭头的效果行，保留返回函数自身的效果行。
fn replace_arrow_effect_rows(ty: &Type, row: &EffectRow, layers: usize) -> Option<Type> {
    match ty {
        Type::ForAll(vars, inner) => replace_arrow_effect_rows(inner, row, layers)
            .map(|inner| Type::ForAll(vars.clone(), Box::new(inner))),
        Type::Arrow(input, output, _) if layers > 0 => {
            let output = if layers == 1 {
                (**output).clone()
            } else {
                replace_arrow_effect_rows(output, row, layers - 1)
                    .unwrap_or_else(|| (**output).clone())
            };
            Some(Type::Arrow(input.clone(), Box::new(output), row.clone()))
        }
        _ => None,
    }
}

/// 效果行并集：具名标签保序去重，开放尾变量由效果规则所有者保留。
pub(crate) fn union_effect_rows(left: &EffectRow, right: &EffectRow) -> EffectRow {
    effect_rules::union(left, right)
}

/// 单个具名标签的效果行。
pub(crate) fn label_row(label: &str) -> EffectRow {
    let mut row = EffectRow::Empty;
    row.extend(label);
    row
}

// ----------------------------------------------------------------------
// 纯函数辅助
// ----------------------------------------------------------------------

/// 先序访问全部语句节点（不推断，只做签名预扫描/结构发现）。
pub(crate) fn walk_stmts<'a>(program: &'a HirProgram, visit: &mut impl FnMut(&'a HirStmt)) {
    let mut stack: Vec<HirChildRef<'a>> =
        program.stmts.iter().rev().map(HirChildRef::Stmt).collect();
    let mut buffer = Vec::new();
    while let Some(node) = stack.pop() {
        match node {
            HirChildRef::Stmt(stmt) => {
                visit(stmt);
                children_of_stmt(stmt, &mut buffer);
            }
            HirChildRef::Expr(expr) => children_of_expr(expr, &mut buffer),
        }
        for child in buffer.drain(..).rev() {
            stack.push(child);
        }
    }
}
