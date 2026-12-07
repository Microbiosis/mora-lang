//! 效果行分析：函数/方法效果行不动点、dispatch 行、闭包体效果行。

use super::*;

impl Inferencer {
    /// 计算全程序 FnDef（含嵌套定义）的效果行不动点，登记到本推断器。
    ///
    /// 导入模块的已推断行作为初始表：跨模块调用的效果由此传播。注解声明的
    /// 检查也在这里完成（体推断行必须被闭注解接受），诊断并入 errors。
    pub(crate) fn compute_effect_rows(&mut self, program: &HirProgram) {
        let analysis = precompute_fn_effect_rows(program, &self.imported_effect_rows);
        self.effect_rows = analysis.fn_rows;
        self.method_effect_rows = analysis.impl_rows;
        self.method_dispatch_rows = analysis.dispatch_rows;
        self.expr_effect_rows = analysis.expr_rows;
        self.errors.extend(analysis.errors);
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
            for stmt in &program.stmts {
                let mut ambient: HashSet<String> = HashSet::new();
                let row = effect_row_only(stmt, &mut ambient, &tables, &[]);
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
    pub(crate) dispatch_rows: &'a HashMap<(String, String), EffectRow>,
    /// 程序内名义类型名：识别 `let 绑定 = 构造(...)` 的接收者类型。
    pub(crate) nominal_names: &'a HashSet<String>,
}

/// HIR 侧效果行不动点结果。
#[derive(Debug, Default)]
pub(crate) struct EffectAnalysis {
    /// FnDef 名 → 最终效果行。
    fn_rows: HashMap<String, EffectRow>,
    /// impl 方法体最终行：键 (trait 名或空串, 目标类型, 方法名)。
    impl_rows: HashMap<(String, String, String), EffectRow>,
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
    method: &'a str,
    /// 是否是 trait 默认体（行落到 trait 默认表，而不是 impl 表）。
    is_default: bool,
    /// 定义语句的 span（HIR 的方法节点没有独立 span，定位到所属声明头）。
    span: Span,
    body: &'a HirStmt,
    annotation: Option<&'a EffectRow>,
    /// 方法体根作用域里 `self` 的接收者类型键（小写）。
    self_key: String,
}

/// 不动点的一轮更新（按三类表分开，避免在只读表借用期间写表）。
pub(crate) enum RowUpdate {
    Fn(String, EffectRow),
    Impl((String, String, String), EffectRow),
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
        was_present: bool,
    },
    /// 退出一个词法块：恢复进入前的「变量名 → 接收者类型键」表。
    RestoreLocals(HashMap<String, String>),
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
    implicit_locals: &[(&str, &str)],
    sink: &mut dyn FnMut(&HirExpr, EffectRow),
) -> EffectRow {
    let mut stack: Vec<RowTask<'_>> = vec![RowTask::Stmt(root)];
    let mut cur = EffectRow::Empty;
    let mut children: Vec<HirChildRef<'_>> = Vec::new();
    let mut locals: HashMap<String, String> = implicit_locals
        .iter()
        .map(|(name, key)| ((*name).to_string(), (*key).to_string()))
        .collect();
    while let Some(task) = stack.pop() {
        match task {
            RowTask::RestoreLocals(saved) => locals = saved,
            RowTask::FinishHandle {
                saved,
                effect,
                handler,
                was_present,
            } => {
                let absorbed = cur.remove(&effect);
                if !was_present {
                    ambient.remove(&effect);
                }
                cur = union_effect_rows(&saved, &absorbed);
                stack.push(RowTask::Stmt(handler));
            }
            RowTask::Stmt(stmt) => match &stmt.kind {
                // 函数定义节点本身纯：体的行在被调用时发生。
                HirStmtKind::FnDef { .. } => {}
                // 块：进入时保存局部表，子语句按原顺序处理，退出时恢复。
                HirStmtKind::Block(stmts) => {
                    stack.push(RowTask::RestoreLocals(locals.clone()));
                    for child in stmts.iter().rev() {
                        stack.push(RowTask::Stmt(child));
                    }
                }
                HirStmtKind::Let {
                    name,
                    type_hint,
                    value,
                    init_body,
                } => {
                    match let_receiver_key(
                        type_hint.as_ref(),
                        value.as_ref(),
                        &locals,
                        tables.nominal_names,
                    ) {
                        Some(key) => {
                            locals.insert(name.clone(), key);
                        }
                        None => {
                            locals.remove(name);
                        }
                    }
                    if let Some(body) = init_body {
                        stack.push(RowTask::Stmt(body));
                    }
                    if let Some(value) = value
                        && !matches!(&value.kind, HirExprKind::Closure { .. })
                    {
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
                        stack.push(RowTask::FinishHandle {
                            saved,
                            effect: effect.clone(),
                            handler,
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
                                HirExprKind::Closure { body, .. } => {
                                    stack.push(RowTask::Stmt(body));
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
                                if crate::value::MODULE_OBJECTS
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
                            let receiver_key = match &receiver.kind {
                                HirExprKind::Variable(name) => locals.get(name).cloned(),
                                _ => None,
                            };
                            if let Some(key) = &receiver_key
                                && let Some(row) = dispatch_row(tables.dispatch_rows, key, method)
                            {
                                direct = union_effect_rows(&direct, row);
                            }
                            direct = union_effect_rows(
                                &direct,
                                &ambient_method_row(receiver_key.as_deref(), method),
                            );
                            stack.push(RowTask::Expr(receiver));
                        }
                    }
                    // 闭包定义节点本身纯。
                    HirExprKind::Closure { .. } => {}
                    _ => {
                        children.clear();
                        children_of_expr(expr, &mut children);
                        push_row_children(&mut stack, &mut children);
                    }
                }
                cur = union_effect_rows(&cur, &direct);
                sink(expr, direct);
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
    implicit_locals: &[(&str, &str)],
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
    for stmt in &program.stmts {
        if matches!(
            stmt.kind,
            HirStmtKind::FnDef { .. }
                | HirStmtKind::ImplDef { .. }
                | HirStmtKind::TraitDef { .. }
                | HirStmtKind::KernelDef { .. }
                | HirStmtKind::MacroDef { .. }
        ) {
            continue;
        }
        let _ = effect_row_of_body(stmt, &mut HashSet::new(), tables, &[], &mut sink);
    }
    // 隐式局部表与不动点轮次完全一致（FnDef 体用空表，方法体只有 `self`）：记录遍
    // 因此与 fn_rows / impl_rows 逐节点同源，不会因为形参键多算或少算而分歧。
    for def in defs {
        let _ = effect_row_of_body(def.body, &mut HashSet::new(), tables, &[], &mut sink);
    }
    for def in method_defs {
        let implicit = [("self", def.self_key.as_str())];
        let _ = effect_row_of_body(def.body, &mut HashSet::new(), tables, &implicit, &mut sink);
    }
    rows
}

/// `let` 绑定的接收者类型键：注解 → 构造名 → 变量别名，都取不到时返回 None。
pub(crate) fn let_receiver_key(
    type_hint: Option<&TypeHint>,
    value: Option<&HirExpr>,
    locals: &HashMap<String, String>,
    nominal_names: &HashSet<String>,
) -> Option<String> {
    if let Some(hint) = type_hint
        && let Some(key) = tracked_receiver_key(hint.to_type())
    {
        return Some(key);
    }
    let value = value?;
    match &value.kind {
        HirExprKind::Spawn { .. } => Some("task_handle".to_string()),
        HirExprKind::MethodCall {
            receiver, method, ..
        } => {
            // `file.check_path(...)` 等返回能力/句柄类型的方法：按方法名投影键。
            let key = match method.as_str() {
                "check_path" => Some("checked_path"),
                "read_bytes" | "read_bytes_range" => None,
                _ => None,
            };
            let _ = receiver;
            key.map(str::to_string)
        }
        HirExprKind::Call {
            callee: HirCallee::Name(name),
            ..
        } => {
            if nominal_names.contains(name) {
                Some(name.to_ascii_lowercase())
            } else {
                // 内建构造（`file.check_path` / `tcp_listen` / `channel`）按声明返回
                // 类型投影接收者键，供 ambient 效果（io/async）归属。
                crate::typeck::methods::lookup_builtin(name)
                    .and_then(|signature| tracked_receiver_key(&signature.return_type))
            }
        }
        HirExprKind::Variable(name) => locals.get(name).cloned(),
        _ => None,
    }
}

/// 形参类型注解 → 接收者键（供效果行树行走识别 `p.read_text()` 这类调用）。
pub(crate) fn param_receiver_keys(params: &[HirParam]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for param in params {
        if param.name == "self" {
            continue;
        }
        let Some(hint) = &param.type_hint else {
            continue;
        };
        if let Some(key) = receiver_target_key(hint.to_type()) {
            out.push((param.name.clone(), key));
        }
    }
    out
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

/// 查方法派发行；键统一小写，`number` 目标同时接受 `int` / `float` 接收者。
pub(crate) fn dispatch_row<'a>(
    dispatch_rows: &'a HashMap<(String, String), EffectRow>,
    receiver_key: &str,
    method: &str,
) -> Option<&'a EffectRow> {
    let method = method.to_ascii_lowercase();
    let receiver = receiver_key.to_ascii_lowercase();
    if let Some(row) = dispatch_rows.get(&(receiver.clone(), method.clone())) {
        return Some(row);
    }
    if receiver == "int" || receiver == "float" {
        return dispatch_rows.get(&("number".to_string(), method));
    }
    None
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
///   开注解取声明与体行的并集；
/// - 迭代收敛后，逐个检查「体推断行 ⊆ 注解声明行」。
pub(crate) fn precompute_fn_effect_rows(
    program: &HirProgram,
    seed: &HashMap<String, EffectRow>,
) -> EffectAnalysis {
    let defs = collect_effect_defs(program);
    let method_defs = collect_method_effect_defs(program);
    let nominal_names = collect_nominal_names(program);
    let impl_trait_pairs = collect_impl_trait_pairs(program);
    let mut fn_table: HashMap<String, EffectRow> = seed.clone();
    let mut impl_rows: HashMap<(String, String, String), EffectRow> = HashMap::new();
    let mut trait_default_rows: HashMap<(String, String), EffectRow> = HashMap::new();
    let mut dispatch_rows: HashMap<(String, String), EffectRow> = HashMap::new();
    const MAX_ROUNDS: usize = 64;
    for _round in 0..MAX_ROUNDS {
        let mut updates: Vec<RowUpdate> = Vec::new();
        {
            let tables = RowTables {
                fn_rows: &fn_table,
                dispatch_rows: &dispatch_rows,
                nominal_names: &nominal_names,
            };
            for def in &defs {
                let body_row = effect_row_only(def.body, &mut HashSet::new(), &tables, &[]);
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
                let implicit = [("self", def.self_key.as_str())];
                let body_row = effect_row_only(def.body, &mut HashSet::new(), &tables, &implicit);
                let row = effective_effect_row(def.annotation, &body_row);
                if def.is_default {
                    let key = (def.target_type.to_string(), def.method.to_string());
                    let merged = match trait_default_rows.get(&key) {
                        Some(previous) => union_effect_rows(previous, &row),
                        None => row,
                    };
                    if trait_default_rows.get(&key) != Some(&merged) {
                        updates.push(RowUpdate::TraitDefault(key, merged));
                    }
                } else {
                    let key = (
                        def.trait_name.unwrap_or_default().to_string(),
                        def.target_type.to_string(),
                        def.method.to_string(),
                    );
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
        let next_dispatch = build_dispatch_rows(&impl_rows, &trait_default_rows, &impl_trait_pairs);
        if next_dispatch != dispatch_rows {
            dispatch_rows = next_dispatch;
            changed = true;
        }
        if !changed {
            break;
        }
    }
    let mut errors = Vec::new();
    {
        let tables = RowTables {
            fn_rows: &fn_table,
            dispatch_rows: &dispatch_rows,
            nominal_names: &nominal_names,
        };
        for def in &defs {
            let Some(annotation) = def.annotation else {
                continue;
            };
            let context = format!("fn '{}'", def.name);
            let implicit_storage = param_receiver_keys(def.params);
            let implicit: Vec<(&str, &str)> = implicit_storage
                .iter()
                .map(|(name, key)| (name.as_str(), key.as_str()))
                .collect();
            if let Some(error) = check_body_row_against_annotation(
                annotation, def.body, &context, def.span, &tables, &implicit,
            ) {
                errors.push(error);
            }
        }
        for def in &method_defs {
            let Some(annotation) = def.annotation else {
                continue;
            };
            let context = if def.is_default {
                format!("trait method '{}::{}'", def.target_type, def.method)
            } else {
                format!("method '{}::{}'", def.target_type, def.method)
            };
            let mut implicit_storage: Vec<(String, String)> = param_receiver_keys(def.params);
            implicit_storage.push(("self".to_string(), def.self_key.to_string()));
            let implicit: Vec<(&str, &str)> = implicit_storage
                .iter()
                .map(|(name, key)| (name.as_str(), key.as_str()))
                .collect();
            if let Some(error) = check_body_row_against_annotation(
                annotation, def.body, &context, def.span, &tables, &implicit,
            ) {
                errors.push(error);
            }
        }
    }
    // 收敛后记录逐节点直接贡献：与 fn_rows / impl_rows 出自同一遍行走规则。
    let expr_rows = {
        let tables = RowTables {
            fn_rows: &fn_table,
            dispatch_rows: &dispatch_rows,
            nominal_names: &nominal_names,
        };
        record_expr_effect_rows(program, &tables, &defs, &method_defs)
    };
    // 对外只暴露本模块定义的函数行；导入行仅作为不动点初始表参与调用点合并。
    let defined: HashSet<&str> = defs.iter().map(|def| def.name).collect();
    let fn_rows = fn_table
        .into_iter()
        .filter(|(name, _row)| defined.contains(name.as_str()))
        .collect();
    EffectAnalysis {
        fn_rows,
        impl_rows,
        dispatch_rows,
        expr_rows,
        errors,
    }
}

/// 注解声明行与体行的合成：闭注解取声明行，开注解取并集，无注解取体行。
pub(crate) fn effective_effect_row(
    annotation: Option<&EffectRow>,
    body_row: &EffectRow,
) -> EffectRow {
    match annotation {
        Some(declaration) if !declaration.is_open() => declaration.clone(),
        Some(declaration) => union_effect_rows(declaration, body_row),
        None => body_row.clone(),
    }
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

/// 由 impl 行与 trait 默认行拼装方法分派对表。
///
/// 键统一小写（与接收者类型键同构）：impl 行按目标类型直接落键；trait 默认行
/// 落到 trait 名键（`dyn Trait` 的 `self` 用），并给每个实现类型补一份 ——
/// impl 自己的同名方法覆盖默认行时不并入（先查已有键）。
pub(crate) fn build_dispatch_rows(
    impl_rows: &HashMap<(String, String, String), EffectRow>,
    trait_default_rows: &HashMap<(String, String), EffectRow>,
    impl_trait_pairs: &[(String, String)],
) -> HashMap<(String, String), EffectRow> {
    let mut rows: HashMap<(String, String), EffectRow> = HashMap::new();
    for ((_trait, target, method), row) in impl_rows {
        let method = method.to_ascii_lowercase();
        merge_dispatch_row(
            &mut rows,
            (target.to_ascii_lowercase(), method.clone()),
            row,
        );
        if target.eq_ignore_ascii_case("number") {
            for numeric in ["int", "float"] {
                merge_dispatch_row(&mut rows, (numeric.to_string(), method.clone()), row);
            }
        }
    }
    for ((trait_name, method), row) in trait_default_rows {
        let method = method.to_ascii_lowercase();
        merge_dispatch_row(
            &mut rows,
            (trait_name.to_ascii_lowercase(), method.clone()),
            row,
        );
        for (implemented, target) in impl_trait_pairs {
            if !implemented.eq_ignore_ascii_case(trait_name) {
                continue;
            }
            let key = (target.to_ascii_lowercase(), method.clone());
            if rows.contains_key(&key) {
                continue;
            }
            merge_dispatch_row(&mut rows, key, row);
        }
    }
    rows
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
/// 的方法级 span 存在位置差异，文案口径一致）。`self_key` 是方法体里 `self`
/// 的接收者类型键（小写），供方法调用分派查表。
pub(crate) fn collect_method_effect_defs(program: &HirProgram) -> Vec<MethodEffectDef<'_>> {
    let mut out = Vec::new();
    walk_stmts(program, &mut |stmt| match &stmt.kind {
        HirStmtKind::TraitDef { name, methods, .. } => {
            for method in methods {
                let Some(body) = method.default_body.as_deref() else {
                    continue;
                };
                out.push(MethodEffectDef {
                    params: &method.params,
                    trait_name: Some(name),
                    target_type: name,
                    method: &method.name,
                    is_default: true,
                    span: stmt.span.span,
                    body,
                    annotation: method.effect_annotation.as_ref(),
                    self_key: name.to_ascii_lowercase(),
                });
            }
        }
        HirStmtKind::ImplDef {
            trait_name,
            target_type,
            methods,
            ..
        } => {
            for method in methods {
                out.push(MethodEffectDef {
                    params: &method.params,
                    trait_name: trait_name.as_deref(),
                    target_type,
                    method: &method.name,
                    is_default: false,
                    span: stmt.span.span,
                    body: &method.body,
                    annotation: method.effect_annotation.as_ref(),
                    self_key: target_type.to_ascii_lowercase(),
                });
            }
        }
        _ => {}
    });
    out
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

/// 收集 (trait, 目标类型) 的 impl 关系，供 trait 默认方法分派。
pub(crate) fn collect_impl_trait_pairs(program: &HirProgram) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    walk_stmts(program, &mut |stmt| {
        if let HirStmtKind::ImplDef {
            trait_name: Some(trait_name),
            target_type,
            ..
        } = &stmt.kind
        {
            pairs.push((trait_name.clone(), target_type.clone()));
        }
    });
    pairs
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
    implicit_locals: &[(&str, &str)],
) -> Option<TypeError> {
    if annotation.is_open() {
        return None;
    }
    let body_row = effect_row_only(body, &mut HashSet::new(), tables, implicit_locals);
    let allowed = annotation.labels();
    let forbidden: Vec<&str> = body_row
        .labels()
        .into_iter()
        .filter(|label| !allowed.contains(label))
        .collect();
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

/// 效果行并集：具名标签保序去重；未知行只在全空时保留（与 witness 管线同口径）。
pub(crate) fn union_effect_rows(left: &EffectRow, right: &EffectRow) -> EffectRow {
    let mut labels: Vec<String> = left.labels().into_iter().map(String::from).collect();
    for label in right.labels() {
        if !labels.iter().any(|existing| existing == label) {
            labels.push(label.to_string());
        }
    }
    let mut row = EffectRow::Empty;
    for label in labels {
        row.extend(&label);
    }
    if row.is_empty() && (matches!(left, EffectRow::Var(_)) || matches!(right, EffectRow::Var(_))) {
        row = EffectRow::Var("rho".to_string());
    }
    row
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
