//! HIR lowering 子模块（纯移动自原 `src/hir/lower.rs`，行为不变）。
//!
//! 表达式 lowering：表达式链/字面量/调用/索引/切片/模式解析，
//! 以及表达式侧的 quasiquote 与字面量辅助。

use super::*;

impl<'a> Lower<'a> {
    pub(super) fn lower_expr(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        // 显式深度上限：超过时按翻译错误上报（CLI exit 2），不依赖 OS 栈溢出。
        if self.expr_depth >= MAX_EXPR_NESTING {
            let offset = node.text_range().0;
            self.fail_at(
                offset,
                &format!("嵌套超过上限（nesting too deep，MAX_EXPR_NESTING={MAX_EXPR_NESTING}）"),
            );
            return None;
        }
        self.expr_depth += 1;
        let out = self.lower_expr_inner(node);
        self.expr_depth -= 1;
        out
    }

    pub(super) fn lower_expr_inner(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        match node.kind() {
            SyntaxKind::Expr => self.lower_chain(node),
            SyntaxKind::UnaryExpr => self.lower_unary(node),
            SyntaxKind::ParenExpr => self.lower_paren(node),
            SyntaxKind::IfExpr => self.lower_if(node),
            SyntaxKind::MatchExpr => self.lower_match(node),
            SyntaxKind::UnpackExpr => self.lower_unpack(node),
            SyntaxKind::ClosureExpr => self.lower_closure(node),
            SyntaxKind::SpawnExpr => self.lower_spawn(node),
            SyntaxKind::PerformExpr => self.lower_perform(node),
            SyntaxKind::HandleExpr => self.lower_handle(node),
            SyntaxKind::QuasiquoteExpr => self.lower_quasiquote(node),
            SyntaxKind::QuoteExpr => self.lower_quote(node),
            // 表达式位置的 select（let a = select … end）：HIR 只有语句变体
            // HirStmtKind::Select，用 HirExprKind::Block 包起来即可表达「该语句的值」。
            SyntaxKind::SelectStmt => self.lower_select_expr(node),
            // 表达式位置的块语句（let y = no_grad … end）。
            SyntaxKind::BlockStmt => self.lower_block_expr(node),
            _ => self.lower_primary(node),
        }
    }

    pub(super) fn lower_chain(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let elements: Vec<SyntaxElement> = node
            .children()
            .into_iter()
            .filter(|element| match element {
                SyntaxElement::Token(token) => !token.kind().is_trivia(),
                SyntaxElement::Node(_) => true,
            })
            .collect();
        let mut index = 0usize;
        // 名字之后的泛型实参子句（Name⟨A, B⟩(…)）先暂存，等紧跟的调用 / :: 路径
        // 把它落到 HirCallee::GenericName（HIR 已有该变体，执行侧按名+类型实参调用）。
        let mut pending_type_args: Option<Vec<TypeHint>> = None;
        let mut current = {
            let element = elements.get(index)?;
            let SyntaxElement::Node(child) = element else {
                return None;
            };
            index += 1;
            self.lower_expr(child)?
        };
        loop {
            let Some(element) = elements.get(index) else {
                break;
            };
            match element {
                SyntaxElement::Node(child) => {
                    let child = (*child).clone();
                    match child.kind() {
                        SyntaxKind::CallExpr => {
                            let (args, named_args) = self.lower_call_args(&child);
                            let offset = child.text_range().0;
                            let kind = take_expr_kind(&mut current);
                            let type_args = pending_type_args.take();
                            let callee = match kind {
                                HirExprKind::Variable(name) => match type_args {
                                    Some(type_args) => HirCallee::GenericName { name, type_args },
                                    None => HirCallee::Name(name),
                                },
                                other => {
                                    current.kind = other;
                                    HirCallee::Evaluated(Box::new(current))
                                }
                            };
                            current = self.expr_node(
                                offset,
                                HirExprKind::Call {
                                    callee,
                                    args,
                                    named_args,
                                },
                            );
                            index += 1;
                        }
                        SyntaxKind::FieldExpr => {
                            current = self.lower_field(&child, current);
                            index += 1;
                        }
                        SyntaxKind::IndexExpr => {
                            current = self.lower_index(&child, current)?;
                            index += 1;
                        }
                        // 名字之后的泛型实参子句：暂存给紧跟的调用或 :: 路径。
                        // 形如 Name⟨A, B⟩(…) / Type⟨A⟩::assoc(…)；比较运算的 < 不会
                        // 产出 GenericArgs 节点（CST 侧已按前瞻区分）。
                        SyntaxKind::GenericArgs => {
                            let HirExprKind::Variable(_) = &current.kind else {
                                self.fail(&child, "泛型实参子句只能紧跟名字");
                                return None;
                            };
                            let params = self.generic_params.clone();
                            pending_type_args = Some(self.lower_generic_args(&child, &params));
                            index += 1;
                        }
                        // `A::B` 的 `::B` 是 PathExpr 兄弟节点：并回名字，才能让后续调用
                        // 看到完整路径。
                        SyntaxKind::PathExpr => {
                            let suffix = child
                                .descendant_tokens()
                                .into_iter()
                                .map(|token| token.text().to_string())
                                .collect::<Vec<_>>()
                                .join("");
                            match &current.kind {
                                HirExprKind::Variable(name) => {
                                    let combined = format!("{name}{suffix}");
                                    let offset = child.text_range().0;
                                    current =
                                        self.expr_node(offset, HirExprKind::Variable(combined));
                                    index += 1;
                                    // `Type::Variant` 没有实参表时也要按**零参构造调用**
                                    // 求值（旧前端 emit_call_w 同口径）：零载荷枚举变体
                                    // 的值只能由这条路径产生；裸名字会被当成未绑定全局
                                    // 读成 nil。
                                    let followed_by_call = matches!(
                                        elements.get(index),
                                        Some(SyntaxElement::Node(next))
                                            if next.kind() == SyntaxKind::CallExpr
                                    );
                                    if !followed_by_call {
                                        let type_args = pending_type_args.take();
                                        let HirExprKind::Variable(name) =
                                            take_expr_kind(&mut current)
                                        else {
                                            self.fail(&child, "路径后缀必须接在名字之后");
                                            return None;
                                        };
                                        let callee = match type_args {
                                            Some(type_args) => {
                                                HirCallee::GenericName { name, type_args }
                                            }
                                            None => HirCallee::Name(name),
                                        };
                                        current = self.expr_node(
                                            offset,
                                            HirExprKind::Call {
                                                callee,
                                                args: Vec::new(),
                                                named_args: Vec::new(),
                                            },
                                        );
                                    }
                                }
                                _ => break,
                            }
                        }
                        _ => break,
                    }
                }
                // 后缀 `?`：错误传播（HIR Try）。
                SyntaxElement::Token(token) if token.kind() == SyntaxKind::Question => {
                    index += 1;
                    current = self.try_expr(current);
                }
                // 后缀 `as Type`：数值转换或 trait object 强制转换。
                SyntaxElement::Token(token) if token.kind() == SyntaxKind::AsKw => {
                    index += 1;
                    let Some(SyntaxElement::Node(type_node)) = elements.get(index) else {
                        break;
                    };
                    if type_node.kind() != SyntaxKind::TypeRef {
                        break;
                    }
                    let type_node = (*type_node).clone();
                    index += 1;
                    current = self.lower_as_coercion(&type_node, current)?;
                }
                SyntaxElement::Token(_) => break,
            }
        }
        loop {
            let Some(SyntaxElement::Token(token)) = elements.get(index) else {
                break;
            };
            // 数据管道 left |> right：右值是直接调用时按 旧前端 的折叠口径降成
            // 方法调用（x |> f(2) → x.f(2)），其余右值保留 Pipe 形态，由类型检查
            // 决定它能否作为单参数可调用值。
            if token.kind() == SyntaxKind::PipeArrow {
                index += 1;
                let Some(SyntaxElement::Node(right_node)) = elements.get(index) else {
                    break;
                };
                let right_node = (*right_node).clone();
                let right = self.lower_expr(&right_node)?;
                index += 1;
                current = self.build_pipe(current, right);
                continue;
            }
            let logical = match (token.kind(), token.text()) {
                (SyntaxKind::Ident, "and") => Some(true),
                (SyntaxKind::Ident, "or") => Some(false),
                _ => None,
            };
            let Some(op) = binary_op(token.kind(), token.text()) else {
                if let Some(is_and) = logical {
                    index += 1;
                    let Some(SyntaxElement::Node(right_node)) = elements.get(index) else {
                        break;
                    };
                    let right_node = (*right_node).clone();
                    let right = self.lower_expr(&right_node)?;
                    index += 1;
                    let offset = node.text_range().0;
                    current = if is_and {
                        self.expr_node(
                            offset,
                            HirExprKind::And {
                                left: Box::new(current),
                                right: Box::new(right),
                            },
                        )
                    } else {
                        self.expr_node(
                            offset,
                            HirExprKind::Or {
                                left: Box::new(current),
                                right: Box::new(right),
                            },
                        )
                    };
                    continue;
                }
                break;
            };
            index += 1;
            let Some(SyntaxElement::Node(right_node)) = elements.get(index) else {
                break;
            };
            let right_node = (*right_node).clone();
            let right = self.lower_expr(&right_node)?;
            index += 1;
            let offset = node.text_range().0;
            current = self.expr_node(
                offset,
                HirExprKind::Binary {
                    left: Box::new(current),
                    op,
                    right: Box::new(right),
                },
            );
        }
        Some(current)
    }

    /// 把 `expr?` 包装成 `HirExprKind::Try`（错误传播后缀）。
    pub(super) fn try_expr(&mut self, expr: HirExpr) -> HirExpr {
        let span = expr.span;
        HirExpr::new(
            self.ids.alloc(),
            span,
            MacroScopeSet::empty(),
            HirExprKind::Try {
                expr: Box::new(expr),
            },
        )
    }

    /// `expr as Type` 后缀。数值目标保留为显式 HIR 节点，交由类型规则解析；
    /// 非数值且非 dyn 的目标保持既有范围外行为。
    pub(super) fn lower_as_coercion(
        &mut self,
        type_node: &SyntaxNode,
        expr: HirExpr,
    ) -> Option<HirExpr> {
        let tokens = significant_tokens(type_node);
        if tokens.first().map(|token| token.kind()) != Some(SyntaxKind::DynKw) {
            let target = self.lower_type(type_node);
            if target
                .to_type()
                .as_dtype()
                .is_some_and(|dtype| dtype.is_int() || dtype.is_float())
            {
                let span = expr.span;
                return Some(HirExpr::new(
                    self.ids.alloc(),
                    span,
                    MacroScopeSet::empty(),
                    HirExprKind::NumericCast {
                        expr: Box::new(expr),
                        target,
                    },
                ));
            }
            return Some(expr);
        }
        let Some(name_token) = tokens.get(1) else {
            self.fail(type_node, "as dyn 缺少 trait 名");
            return None;
        };
        if name_token.kind() != SyntaxKind::Ident {
            self.fail(type_node, "as dyn 之后的 trait 名不合法");
            return None;
        }
        let trait_name = name_token.text().to_string();
        if let Some(message) = crate::hir::type_syntax::validate_trait_name(&trait_name) {
            let (start, end) = name_token.text_range();
            self.diagnostics.push(Diagnostic::new(
                "E2001",
                crate::common::diagnostic::Severity::Error,
                message,
                crate::common::span::SourceSpan::new(self.source_id, start as usize, end as usize),
            ));
            return Some(expr);
        }
        let generics = match self.direct_child(type_node, SyntaxKind::GenericArgs) {
            Some(args) => {
                let params = self.generic_params.clone();
                self.lower_generic_args(&args, &params)
            }
            None => Vec::new(),
        };
        Some(self.wrap_dyn_trait(expr, trait_name, generics))
    }

    /// 构造数据管道节点：右值是名字调用时折成方法调用，其余保留 Pipe。
    pub(super) fn build_pipe(&mut self, left: HirExpr, mut right: HirExpr) -> HirExpr {
        let span = right.span;
        match take_expr_kind(&mut right) {
            HirExprKind::Call {
                callee: HirCallee::Name(method),
                args,
                named_args,
            } => HirExpr::new(
                self.ids.alloc(),
                span,
                MacroScopeSet::empty(),
                HirExprKind::MethodCall {
                    receiver: Box::new(left),
                    method,
                    args,
                    named_args,
                },
            ),
            other => {
                right.kind = other;
                HirExpr::new(
                    self.ids.alloc(),
                    span,
                    MacroScopeSet::empty(),
                    HirExprKind::Pipe {
                        left: Box::new(left),
                        right: Box::new(right),
                    },
                )
            }
        }
    }

    pub(super) fn lower_unary(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let mut operator = SyntaxKind::Amp;
        let mut operand_node: Option<SyntaxNode> = None;
        for element in node.children() {
            match element {
                SyntaxElement::Token(token)
                    if matches!(
                        token.kind(),
                        SyntaxKind::Minus | SyntaxKind::Bang | SyntaxKind::Amp | SyntaxKind::AmpMut
                    ) =>
                {
                    operator = token.kind();
                }
                // `not expr` 与 `!expr` 同义：`not` 在词法层是标识符。
                SyntaxElement::Token(token)
                    if token.kind() == SyntaxKind::Ident && token.text() == "not" =>
                {
                    operator = SyntaxKind::Bang;
                }
                SyntaxElement::Node(child) => {
                    operand_node = Some((*child).clone());
                    break;
                }
                _ => {}
            }
        }
        let operand_node = operand_node?;
        // 负号 + 整数位宽字面量先在 token 上带符号折叠：`-8i4` 的正数部分 8
        // 超出 i4 的 +7，走常规解码会先报越界；而它正是 i4 的最小值。
        if operator == SyntaxKind::Minus
            && let Some(literal) = self.fold_negated_typed_int_literal(&operand_node)
        {
            return Some(self.expr_node(offset, HirExprKind::Literal(literal)));
        }
        let operand = self.lower_expr(&operand_node)?;
        match operator {
            SyntaxKind::Minus => {
                // 数值字面量上的负号**折叠进字面量**：与旧管线的一元负号语义一致
                // （`-1.5f32` 是 TypedFloat(-1.5) 而不是 `0 - 1.5f32` 的混合类型减法）。
                if let Some(negated) = negate_numeric_literal(&operand, self.span(offset)) {
                    return Some(self.expr_node(offset, HirExprKind::Literal(negated)));
                }
                // 其余操作数降成内建一元 Neg：hir_hm 有 Neg 规则（标量/张量/
                // 以及 `impl Neg for T` 重载），执行侧走 UnaryOp::Neg。
                // 不能降成 `0 - x` —— 那会把类型系统拖进混合类型减法（int⊗float、
                // int⊗Nominal），且绕过 Neg 重载。
                Some(self.expr_node(
                    offset,
                    HirExprKind::Call {
                        callee: HirCallee::Builtin(HirBuiltinOp::Neg),
                        args: vec![operand],
                        named_args: Vec::new(),
                    },
                ))
            }
            SyntaxKind::Bang => Some(self.expr_node(
                offset,
                HirExprKind::Call {
                    callee: HirCallee::Builtin(HirBuiltinOp::Not),
                    args: vec![operand],
                    named_args: Vec::new(),
                },
            )),
            _ => Some(operand),
        }
    }

    /// `-<TypedIntLit>` 的 token 级带符号折叠（对齐旧前端 `check_lex_int_magnitude`）。
    ///
    /// 字面量解码按**正数**范围校验，而 `-8i4` / `-128i8` 是合法的最小值；这里
    /// 取幅度、加负号、按带符号范围校验。幅度越界（如 `-9i4`）时返回 None，交给
    /// 常规解码给出「out of range」诊断。
    pub(super) fn fold_negated_typed_int_literal(
        &mut self,
        operand: &SyntaxNode,
    ) -> Option<Literal> {
        let tokens: Vec<std::sync::Arc<SyntaxToken>> = operand
            .descendant_tokens()
            .into_iter()
            .filter(|token| !token.kind().is_trivia())
            .collect();
        if tokens.len() != 1 || tokens[0].kind() != SyntaxKind::TypedIntLit {
            return None;
        }
        let token = &tokens[0];
        let text = token.text();
        let split = text
            .find(|c: char| c.is_ascii_alphabetic())
            .unwrap_or(text.len());
        let (digits, suffix) = text.split_at(split);
        if digits.is_empty() || suffix.is_empty() {
            return None;
        }
        let clean: String = digits.chars().filter(|c| *c != '_').collect();
        let magnitude: i64 = clean.parse().ok()?;
        let dtype = crate::common::DType::from_literal_suffix(suffix)?;
        if !dtype.is_int() || !dtype.check_lex_int_magnitude(magnitude) {
            return None;
        }
        let span = self.span(token.offset());
        let signed = -magnitude;
        match dtype.check_int_range(signed) {
            Ok(()) => Some(Literal::TypedInt(signed, dtype, span)),
            Err(error) => {
                self.fail_at(
                    token.offset(),
                    &format!("Invalid integer literal -{text}: {error}"),
                );
                None
            }
        }
    }

    pub(super) fn lower_paren(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let mut items = Vec::new();
        for element in node.children() {
            if let SyntaxElement::Node(child) = element {
                if let Some(expr) = self.lower_expr(&child) {
                    items.push(expr);
                }
            }
        }
        match items.len() {
            0 => Some(self.expr_node(
                offset,
                HirExprKind::Literal(Literal::Nil(self.span(offset))),
            )),
            1 => items.pop(),
            _ => Some(self.expr_node(offset, HirExprKind::Tuple(items))),
        }
    }

    pub(super) fn lower_primary(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        match node.kind() {
            SyntaxKind::PathExpr => self.lower_path(node),
            SyntaxKind::ListExpr => {
                let items = self.lower_sequence(node);
                Some(self.expr_node(offset, HirExprKind::List(items)))
            }
            SyntaxKind::DictExpr => {
                let items = self.lower_sequence(node);
                let mut entries = Vec::new();
                let mut iter = items.into_iter();
                while let (Some(key), Some(value)) = (iter.next(), iter.next()) {
                    entries.push((key, value));
                }
                Some(self.expr_node(offset, HirExprKind::Dict(entries)))
            }
            SyntaxKind::IfExpr => self.lower_if(node),
            SyntaxKind::MatchExpr => self.lower_match(node),
            SyntaxKind::UnpackExpr => self.lower_unpack(node),
            SyntaxKind::ClosureExpr => self.lower_closure(node),
            SyntaxKind::UnaryExpr => self.lower_unary(node),
            SyntaxKind::ParenExpr => self.lower_paren(node),
            SyntaxKind::Expr => self.lower_chain(node),
            _ if is_literal_token(node.kind()) => {
                let token = node.descendant_tokens().into_iter().into_iter().next()?;
                // 字面量解码失败（非法位宽后缀、越界、非法转义等）必须**报翻译错误**：
                // 静默返回 None 会让父节点把该实参/操作数悄悄丢掉（例如 `f(1n)` 变成
                // `f()`），程序仍以 exit 0 运行 —— 属于「装不下就报错」禁止的静默降级。
                let span = self.span(token.offset());
                match crate::hir::literal_syntax::parse_literal(token.kind(), token.text(), span) {
                    Ok(literal) => Some(self.expr_node(offset, HirExprKind::Literal(literal))),
                    Err(error) => {
                        self.fail_at(token.offset(), error.message());
                        None
                    }
                }
            }
            _ => {
                self.fail(node, "无法翻译的表达式节点");
                None
            }
        }
    }

    pub(super) fn lower_path(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let tokens: Vec<std::sync::Arc<SyntaxToken>> = node
            .descendant_tokens()
            .into_iter()
            .filter(|token| !token.kind().is_trivia())
            .collect();
        let first = tokens.first()?;
        if tokens.len() == 1 {
            if is_literal_token(first.kind()) {
                let span = self.span(offset);
                // 解码失败必须是翻译错误：静默 None 会让调用点丢实参（`f(1n)` → `f()`）。
                match crate::hir::literal_syntax::parse_literal(first.kind(), first.text(), span) {
                    Ok(literal) => {
                        return Some(self.expr_node(offset, HirExprKind::Literal(literal)));
                    }
                    Err(error) => {
                        self.fail_at(first.offset(), error.message());
                        return None;
                    }
                }
            }
            return Some(self.expr_node(offset, HirExprKind::Variable(first.text().to_string())));
        }
        let joined = tokens
            .iter()
            .map(|token| token.text())
            .collect::<Vec<_>>()
            .join("");
        Some(self.expr_node(offset, HirExprKind::Variable(joined)))
    }

    pub(super) fn lower_sequence(&mut self, node: &SyntaxNode) -> Vec<HirExpr> {
        let mut out = Vec::new();
        for element in node.children() {
            if let SyntaxElement::Node(child) = element {
                if let Some(expr) = self.lower_expr(&child) {
                    out.push(expr);
                }
            }
        }
        out
    }

    pub(super) fn lower_call_args(
        &mut self,
        node: &SyntaxNode,
    ) -> (Vec<HirExpr>, Vec<(String, HirExpr)>) {
        for element in node.children() {
            let SyntaxElement::Node(list) = element else {
                continue;
            };
            if list.kind() == SyntaxKind::ArgList {
                return self.lower_arg_list(&list);
            }
        }
        (Vec::new(), Vec::new())
    }

    pub(super) fn lower_arg_list(
        &mut self,
        arg_list: &SyntaxNode,
    ) -> (Vec<HirExpr>, Vec<(String, HirExpr)>) {
        let mut positional = Vec::new();
        let mut named = Vec::new();
        {
            let list = arg_list;
            for arg in list.children() {
                let SyntaxElement::Node(arg_node) = arg else {
                    continue;
                };
                if arg_node.kind() == SyntaxKind::NamedArg {
                    let name = arg_node
                        .descendant_tokens()
                        .into_iter()
                        .find(|token| token.kind() == SyntaxKind::Ident)
                        .map(|token| token.text().to_string())
                        .unwrap_or_default();
                    if let Some(expr) = self.first_expr_child(&arg_node) {
                        named.push((name, expr));
                    }
                } else if let Some(expr) = self.lower_expr(&arg_node) {
                    positional.push(expr);
                }
            }
        }
        (positional, named)
    }

    pub(super) fn lower_field(&mut self, node: &SyntaxNode, receiver: HirExpr) -> HirExpr {
        let offset = node.text_range().0;
        let mut name = String::new();
        let mut args = None;
        for element in node.children() {
            match element {
                SyntaxElement::Token(token) => {
                    if token.kind() == SyntaxKind::Ident && name.is_empty() {
                        name = token.text().to_string();
                    }
                }
                SyntaxElement::Node(child) if child.kind() == SyntaxKind::ArgList => {
                    args = Some(self.lower_arg_list(&child));
                }
                _ => {}
            }
        }
        match args {
            Some((positional, named)) => self.expr_node(
                offset,
                HirExprKind::MethodCall {
                    receiver: Box::new(receiver),
                    method: name,
                    args: positional,
                    named_args: named,
                },
            ),
            None => self.expr_node(
                offset,
                HirExprKind::Field {
                    object: Box::new(receiver),
                    field: name,
                },
            ),
        }
    }

    /// `object[...]` → 单下标 `Index` 或多轴张量切片 `TensorSlice`。
    ///
    /// 轴的判定与 旧前端 的 emit_index_or_slice_w 同一份文法：
    /// - 单轴且是纯下标 → `Index`（旧管线按 `[]` 调用降级，HIR 有专用变体）；
    /// - 任一轴带 `:` / `..` 区间、`...` 省略或 `None` 新轴，或存在多个轴 →
    ///   `TensorSlice`；
    /// - 空下标 `[]` 按翻译失败上报（旧解析器同样报错）。
    pub(super) fn lower_index(&mut self, node: &SyntaxNode, receiver: HirExpr) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let mut axes = self.lower_slice_axes(node)?;
        if axes.is_empty() {
            self.fail(node, "下标表达式不能为空");
            return None;
        }
        if axes.len() == 1 {
            let axis = axes.remove(0);
            if let HirSliceAxis::Index(index) = axis {
                return Some(self.expr_node(
                    offset,
                    HirExprKind::Index {
                        object: Box::new(receiver),
                        index,
                    },
                ));
            }
            return Some(self.expr_node(
                offset,
                HirExprKind::TensorSlice {
                    target: Box::new(receiver),
                    axes: vec![axis],
                },
            ));
        }
        Some(self.expr_node(
            offset,
            HirExprKind::TensorSlice {
                target: Box::new(receiver),
                axes,
            },
        ))
    }

    /// 解析 IndexExpr 的切片轴列表（文法见 旧前端::emit_index_or_slice_w）。
    ///
    /// 下标节点的直属子元素按源码顺序排列：`Expr` 是轴上的表达式，`,` 结束一个轴，
    /// `:` / `::` / `..` / `...` 决定这个轴是纯下标还是区间。
    pub(super) fn lower_slice_axes(&mut self, node: &SyntaxNode) -> Option<Vec<HirSliceAxis>> {
        let mut axes: Vec<HirSliceAxis> = Vec::new();
        let mut builder = SliceAxisBuilder::default();
        for element in node.children() {
            match element {
                // 空白 / 换行 / 注释与括号内的格式化无关，直接跳过。
                SyntaxElement::Token(token) if token.kind().is_trivia() => {}
                // 外层方括号不属于任何一个轴。
                SyntaxElement::Token(token)
                    if matches!(token.kind(), SyntaxKind::LBracket | SyntaxKind::RBracket) => {}
                SyntaxElement::Token(token) => match token.kind() {
                    SyntaxKind::Comma => {
                        let axis = self.finish_slice_axis(node, std::mem::take(&mut builder))?;
                        axes.push(axis);
                    }
                    SyntaxKind::Colon => builder.separators += 1,
                    // `::step`：一个 token 表示两个冒号，停止位缺省、步长位开始。
                    SyntaxKind::ColonColon => builder.separators += 2,
                    SyntaxKind::DotDot => builder.separators += 1,
                    SyntaxKind::DotDotDot => {
                        if builder.is_empty() {
                            builder.ellipsis = true;
                        } else {
                            builder.separators += 1;
                        }
                    }
                    other => {
                        self.fail(node, &format!("无法识别的切片轴片段: {:?}", other));
                        return None;
                    }
                },
                SyntaxElement::Node(child) => {
                    if !is_expr_kind(child.kind()) {
                        self.fail(&child, "无法识别的切片轴节点");
                        return None;
                    }
                    let expr = self.lower_expr(&child)?;
                    if builder.separators == 0 && builder.start.is_none() {
                        builder.start = Some(expr);
                    } else if builder.separators == 1 && builder.stop.is_none() {
                        builder.stop = Some(expr);
                    } else if builder.separators >= 2 && builder.step.is_none() {
                        builder.step = Some(expr);
                    } else {
                        self.fail(&child, "切片轴里的表达式过多");
                        return None;
                    }
                }
            }
        }
        // 没有闭合逗号的最后一个轴也要收口。
        if !builder.is_empty() {
            let axis = self.finish_slice_axis(node, builder)?;
            axes.push(axis);
        }
        Some(axes)
    }

    /// 把单个轴的中间状态收口成 `HirSliceAxis`；不合法形状按翻译失败上报。
    pub(super) fn finish_slice_axis(
        &mut self,
        node: &SyntaxNode,
        builder: SliceAxisBuilder,
    ) -> Option<HirSliceAxis> {
        let SliceAxisBuilder {
            start,
            stop,
            step,
            separators,
            ellipsis,
        } = builder;
        if ellipsis {
            if start.is_some() || separators != 0 {
                self.fail(node, "省略号轴不能与其它切片片段组合");
                return None;
            }
            return Some(HirSliceAxis::Ellipsis);
        }
        if separators == 0 {
            let Some(expr) = start else {
                self.fail(node, "下标或切片的轴不能为空");
                return None;
            };
            // 整轴为 `None` 表示插入新轴（与 旧前端 同一判定）。
            if matches!(&expr.kind, HirExprKind::Variable(name) if name == "None") {
                return Some(HirSliceAxis::NewAxis);
            }
            return Some(HirSliceAxis::Index(Box::new(expr)));
        }
        Some(HirSliceAxis::Range {
            start: start.map(Box::new),
            stop: stop.map(Box::new),
            step: step.map(Box::new),
        })
    }

    pub(super) fn lower_if(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let mut cond = None;
        let mut then_stmts = Vec::new();
        let mut else_branch = None;
        for element in node.children() {
            let SyntaxElement::Node(child) = element else {
                continue;
            };
            match child.kind() {
                SyntaxKind::Expr if cond.is_none() => cond = self.lower_expr(&child),
                SyntaxKind::ElseBranch => {
                    let stmts = self.lower_stmt_list(&child);
                    else_branch = Some(Box::new(self.block(child.text_range().0, stmts)));
                }
                _ => {
                    if let Some(stmt) = self.lower_stmt(&child) {
                        then_stmts.push(stmt);
                    }
                }
            }
        }
        let cond = cond?;
        let then_branch = Box::new(self.block(offset, then_stmts));
        Some(self.expr_node(
            offset,
            HirExprKind::If {
                cond: Box::new(cond),
                then_branch,
                else_branch,
            },
        ))
    }

    pub(super) fn lower_unpack(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let mut bindings = Vec::new();
        let mut body_stmts = Vec::new();
        let mut else_branch = None;
        let mut saw_in = false;
        for element in node.children() {
            match element {
                SyntaxElement::Token(token) => {
                    if token.kind() == SyntaxKind::InKw {
                        saw_in = true;
                    }
                }
                SyntaxElement::Node(child) => match child.kind() {
                    SyntaxKind::UnpackBinding => {
                        let mut scrutinee = None;
                        let mut saw_as = false;
                        let mut var = String::new();
                        let mut target_type = None;
                        for inner in child.children() {
                            match inner {
                                SyntaxElement::Token(tok) => {
                                    if tok.kind() == SyntaxKind::AsKw {
                                        saw_as = true;
                                    } else if saw_as
                                        && var.is_empty()
                                        && tok.kind() == SyntaxKind::Ident
                                    {
                                        var = tok.text().to_string();
                                    }
                                }
                                SyntaxElement::Node(inner_node) => match inner_node.kind() {
                                    SyntaxKind::Expr if scrutinee.is_none() => {
                                        scrutinee = self.lower_expr(&inner_node);
                                    }
                                    SyntaxKind::TypeRef if target_type.is_none() => {
                                        target_type = Some(self.lower_type(&inner_node));
                                    }
                                    SyntaxKind::ErrorNode => {
                                        self.fail(&inner_node, "unpack 绑定存在语法错误");
                                    }
                                    _ => {}
                                },
                            }
                        }
                        match (scrutinee, target_type) {
                            (Some(scrutinee), Some(target_type)) if !var.is_empty() => {
                                bindings.push(crate::hir::HirUnpackBinding {
                                    scrutinee,
                                    var,
                                    target_type,
                                });
                            }
                            _ => {
                                self.fail(
                                    &child,
                                    "unpack 绑定必须满足 `<expr> as <ident>: Tensor<...>` 形式",
                                );
                            }
                        }
                    }
                    SyntaxKind::ElseBranch => {
                        let stmts = self.lower_stmt_list(&child);
                        else_branch = Some(Box::new(self.block(child.text_range().0, stmts)));
                    }
                    SyntaxKind::Newline | SyntaxKind::Comment => {}
                    SyntaxKind::ErrorNode => {
                        self.fail(&child, "unpack 表达式存在语法错误");
                    }
                    _ if saw_in => {
                        if let Some(stmt) = self.lower_stmt(&child) {
                            body_stmts.push(stmt);
                        }
                    }
                    _ => {}
                },
            }
        }
        if bindings.is_empty() {
            self.fail(node, "unpack 缺少解包绑定");
            return None;
        }
        let body = Box::new(self.block(offset, body_stmts));
        Some(self.expr_node(
            offset,
            HirExprKind::Unpack {
                bindings,
                body,
                else_branch,
            },
        ))
    }

    pub(super) fn lower_match(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let mut scrutinee = None;
        let mut arms = Vec::new();
        for element in node.children() {
            let SyntaxElement::Node(child) = element else {
                continue;
            };
            match child.kind() {
                SyntaxKind::Expr if scrutinee.is_none() => scrutinee = self.lower_expr(&child),
                SyntaxKind::MatchArm => {
                    let mut pattern_node = None;
                    let mut guard: Option<HirExpr> = None;
                    let mut body_stmts: Vec<HirStmt> = Vec::new();
                    let mut saw_arrow = false;
                    for inner in child.children() {
                        match inner {
                            SyntaxElement::Token(token) => {
                                if matches!(token.kind(), SyntaxKind::FatArrow | SyntaxKind::Arrow)
                                {
                                    saw_arrow = true;
                                }
                            }
                            SyntaxElement::Node(inner) => match inner.kind() {
                                SyntaxKind::PatternRef if !saw_arrow => {
                                    pattern_node = Some((*inner).clone());
                                }
                                SyntaxKind::MatchGuard if !saw_arrow => {
                                    guard = self.first_expr_child(&inner);
                                }
                                _ if saw_arrow => {
                                    if let Some(stmt) = self.lower_stmt(&inner) {
                                        body_stmts.push(stmt);
                                    }
                                }
                                _ => {}
                            },
                        }
                    }
                    let pattern = match pattern_node {
                        Some(pattern_node) => self.lower_pattern(&pattern_node)?,
                        None => {
                            self.fail(&child, "match 分支缺少模式");
                            return None;
                        }
                    };
                    let body = self.block(child.text_range().0, body_stmts);
                    arms.push(HirMatchArm {
                        pattern,
                        guard,
                        body,
                    });
                }
                _ => {}
            }
        }
        Some(self.expr_node(
            offset,
            HirExprKind::Match {
                scrutinee: Box::new(scrutinee?),
                arms,
            },
        ))
    }

    /// 闭包表达式 → HirExprKind::Closure。
    ///
    /// 显式泛型参数 fn⟨T⟩(x: T) 与 task 声明同一套子句 lowering，并进入同名作用域：
    /// 形参类型注解里的 T 必须是刚性类型变量，而不是名为 T 的具名类型。
    /// 表达式位置的块语句（no_grad 等）：HIR 只有语句变体，用 Block 表达其值。
    pub(super) fn lower_block_expr(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let stmt = self.lower_block_stmt(node)?;
        Some(self.expr_node(offset, HirExprKind::Block(Box::new(stmt))))
    }

    /// 表达式位置的 `select`：语句变体包进 HirExprKind::Block。
    ///
    /// HirExprKind 没有 select 变体（类型检查与执行都只有 HirStmtKind::Select 一套
    /// 语义），Block(stmt) 的既有语义正是「语句的值」，因此不新增第二套 select 语义。
    pub(super) fn lower_select_expr(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let stmt = self.lower_select(node)?;
        Some(self.expr_node(offset, HirExprKind::Block(Box::new(stmt))))
    }

    pub(super) fn lower_closure(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let clause = self.generic_clause(node);
        let generics = clause
            .as_ref()
            .map(|clause| self.lower_generic_clause(clause))
            .unwrap_or_default();
        let saved = self.replace_generics(generics.all_names());
        let params = self.lower_params(node);
        let body = Box::new(self.body_block(node));
        self.restore_generics(saved);
        Some(self.expr_node(
            offset,
            HirExprKind::Closure {
                type_params: generics.all_names(),
                params,
                body,
            },
        ))
    }

    /// 反引号 quasiquote 模板 → `HirExprKind::Quasiquote`。
    ///
    /// 段编码与 旧前端 / typed lowering 一致：
    /// - 模板静态文本 → `Literal(String)`（按 token 偏移从源码切出，保留原始空白）；
    /// - 逗号后的表达式 → 该表达式节点（unquote）；
    /// - 双逗号再加一个 `Literal(Bool(true))` 标记位（unquote-splice）。
    ///
    /// CST 的 QuasiquoteExpr 直属子元素按源码顺序保留：开/闭引号是 Backtick token，
    /// 逗号是 Comma / CommaComma token，unquote 表达式是紧随其后的 Expr 节点；
    /// 其余直属 token 属于模板静态文本，不逐个建节点，统一从源码切片。
    pub(super) fn lower_quasiquote(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let elements = node.children();
        let is_backtick = |element: &SyntaxElement| matches!(element, SyntaxElement::Token(token) if token.kind() == SyntaxKind::Backtick);
        let Some(open) = elements.iter().position(is_backtick) else {
            self.fail(node, "quasiquote 缺少开引号");
            return None;
        };
        // 显式闭合写法以第二个反引号为界；行内模板写法（旧前端 的方言形态）
        // 没有闭合反引号，静态文本一直到节点末尾。
        let close = elements
            .iter()
            .rposition(is_backtick)
            .filter(|close| *close > open);
        let close_offset = match close {
            Some(close) => elements[close].offset(),
            None => node.text_range().1,
        };
        let end_index = close.unwrap_or(elements.len());
        let mut cursor = elements
            .get(open + 1)
            .map(SyntaxElement::offset)
            .unwrap_or(close_offset);
        let mut segments: Vec<HirExpr> = Vec::new();
        let mut index = open + 1;
        // 模板的括号深度：parser 只在深度 0 把逗号解析成 unquote，深度 > 0 的
        // 括号内部全部是静态文本（方言的既定设计），这里按同一口径跳过。
        let mut depth = 0i32;
        while index < end_index {
            let SyntaxElement::Token(token) = &elements[index] else {
                // 引号之间的直属节点只可能是深度 0 逗号后的表达式，已由逗号分支消费。
                index += 1;
                continue;
            };
            if token.kind().is_trivia() {
                index += 1;
                continue;
            }
            match token.kind() {
                SyntaxKind::LParen
                | SyntaxKind::LBracket
                | SyntaxKind::LBrace
                | SyntaxKind::Less => {
                    depth += 1;
                    index += 1;
                    continue;
                }
                SyntaxKind::RParen
                | SyntaxKind::RBracket
                | SyntaxKind::RBrace
                | SyntaxKind::Greater => {
                    depth = (depth - 1).max(0);
                    index += 1;
                    continue;
                }
                SyntaxKind::Comma | SyntaxKind::CommaComma if depth == 0 => {}
                // 静态文本 token：留到下一次切片时一并取出。
                _ => {
                    index += 1;
                    continue;
                }
            }
            // 先冻结逗号之前的一段静态文本。
            push_quasiquote_static(self, &mut segments, cursor, token.offset());
            if token.kind() == SyntaxKind::CommaComma {
                segments.push(self.expr_node(
                    token.offset(),
                    HirExprKind::Literal(Literal::Bool(true, self.span(token.offset()))),
                ));
            }
            // 逗号之后紧跟的表达式节点就是 unquote 的内容（中间只有 trivia token）。
            let mut next = index + 1;
            let mut expr = None;
            while next < end_index {
                if let SyntaxElement::Node(child) = &elements[next] {
                    expr = self.lower_expr(child);
                    // Expr 节点可能吞掉表达式之后的空白，静态文本要从最后一个
                    // 显著 token 的末尾继续，否则 unquote 后的空格会丢。
                    cursor = expression_end_offset(child);
                    next += 1;
                    break;
                }
                next += 1;
            }
            let Some(expr) = expr else {
                self.fail(node, "quasiquote 的 unquote 缺少表达式");
                return None;
            };
            segments.push(expr);
            index = next;
        }
        push_quasiquote_static(self, &mut segments, cursor, close_offset);
        Some(self.expr_node(offset, HirExprKind::Quasiquote { segments }))
    }

    /// `quote(<expr>)`：解析期把表达式来源文本冻结成字符串，再走内建 `quote` 调用。
    ///
    /// 与 旧前端::emit_quote_w 同一语义：HIR 是
    /// `Call("quote", [Literal(String(括号间源码原文))])`；运行期由内建 quote 把
    /// 字符串转成 Code，从而保持 eval(quote(expr)) == expr 的往返不变式。
    pub(super) fn lower_quote(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let tokens = significant_tokens(node);
        let open = tokens
            .iter()
            .position(|token| token.kind() == SyntaxKind::LParen);
        let close = tokens
            .iter()
            .rposition(|token| token.kind() == SyntaxKind::RParen);
        let (Some(open), Some(close)) = (open, close) else {
            self.fail(node, "quote 需要括号包住被冻结的表达式");
            return None;
        };
        if close <= open {
            self.fail(node, "quote 的括号不配对");
            return None;
        }
        let (start, end) = (tokens[open].text_range().1, tokens[close].text_range().0);
        let text = self
            .source
            .get(start as usize..end as usize)
            .unwrap_or_default()
            .to_string();
        let literal = self.expr_node(
            start,
            HirExprKind::Literal(Literal::String(text, self.span(start))),
        );
        Some(self.expr_node(
            offset,
            HirExprKind::Call {
                callee: HirCallee::Name("quote".to_string()),
                args: vec![literal],
                named_args: Vec::new(),
            },
        ))
    }

    /// `spawn <expr>` → `HirExprKind::Spawn`。
    ///
    /// 目标按解析后的 HIR 形状分成三态（与 `旧前端` 的 `WitnessSpawnTarget` 同口径）：
    /// 直接调用 → `Call`，方法调用 → `MethodCall`，其余（含闭包）→ `Expr`。
    pub(super) fn lower_spawn(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let target_node = node
            .children()
            .into_iter()
            .find_map(|element| match element {
                SyntaxElement::Node(child) if is_expr_kind(child.kind()) => Some((*child).clone()),
                _ => None,
            })?;
        let mut target = self.lower_expr(&target_node)?;
        let kind = std::mem::replace(&mut target.kind, HirExprKind::Variable(String::new()));
        let mapped = match kind {
            HirExprKind::Call {
                callee,
                args,
                named_args,
            } => HirSpawnTarget::Call {
                callee,
                args,
                named_args,
            },
            HirExprKind::MethodCall {
                receiver,
                method,
                args,
                named_args,
            } => HirSpawnTarget::MethodCall {
                receiver,
                method,
                args,
                named_args,
            },
            other => {
                target.kind = other;
                HirSpawnTarget::Expr(Box::new(target))
            }
        };
        Some(self.expr_node(offset, HirExprKind::Spawn { target: mapped }))
    }

    /// `perform Effect(args)` → `HirExprKind::Perform`。
    ///
    /// effect 名是 `handle` / `perform` 之后那个标识符；实参表可省略。
    /// `旧前端` 的 perform 实参只接受位置实参，具名实参在这里按翻译失败上报，
    /// 不猜一个默认顺序（猜出来的语义会是第二套）。
    pub(super) fn lower_perform(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let mut effect = String::new();
        let mut args: Vec<HirExpr> = Vec::new();
        for element in node.children() {
            let SyntaxElement::Node(child) = element else {
                continue;
            };
            match child.kind() {
                SyntaxKind::PathExpr => effect = path_text(&child),
                SyntaxKind::ArgList => {
                    let (positional, named) = self.lower_arg_list(&child);
                    if !named.is_empty() {
                        self.fail(&child, "perform 不接受具名实参");
                        return None;
                    }
                    args = positional;
                }
                _ => {}
            }
        }
        if effect.is_empty() {
            self.fail(node, "perform 缺少 effect 名");
            return None;
        }
        Some(self.expr_node(offset, HirExprKind::Perform { effect, args }))
    }

    /// `handle Effect { body } { handler }` → `HirExprKind::Handle`。
    ///
    /// body / handler 是两个花括号语句块，各自 lowering 成块语句；
    /// `k_param` 与 `旧前端::emit_handle_w` 一致固定为 `resume`。
    pub(super) fn lower_handle(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        let offset = node.text_range().0;
        let mut effect = String::new();
        let mut body: Option<Box<HirStmt>> = None;
        let mut handler: Option<Box<HirStmt>> = None;
        for element in node.children() {
            let SyntaxElement::Node(child) = element else {
                continue;
            };
            match child.kind() {
                SyntaxKind::PathExpr => effect = path_text(&child),
                SyntaxKind::HandleBody => body = Some(Box::new(self.body_block(&child))),
                SyntaxKind::HandleHandler => handler = Some(Box::new(self.body_block(&child))),
                _ => {}
            }
        }
        if effect.is_empty() {
            self.fail(node, "handle 缺少 effect 名");
            return None;
        }
        let (Some(body), Some(handler)) = (body, handler) else {
            self.fail(node, "handle 必须同时给出 body 与 handler 两个花括号块");
            return None;
        };
        Some(self.expr_node(
            offset,
            HirExprKind::Handle {
                effect,
                body,
                handler,
                k_param: "resume".to_string(),
            },
        ))
    }

    /// PatternRef 结构子树 → `HirPattern`。
    ///
    /// CST 把模式保留成一棵 token 完整的 `PatternRef` 子树（Parser 文件头声明的
    /// 「语义解析留给 Stage B」），这里按 旧前端::parse_pattern 的文法递归下降：
    /// 通配 / 绑定 / 字面量 / 元组 / 列表（含 `..rest`）/ dict / 类型标注 /
    /// 枚举变体 / 名义 struct 解构。token 必须恰好消费完，多余 token 按翻译失败上报。
    pub(super) fn lower_pattern(&mut self, node: &SyntaxNode) -> Option<HirPattern> {
        let tokens = significant_tokens(node);
        if tokens.is_empty() {
            self.fail(node, "match 分支缺少模式");
            return None;
        }
        let mut pos = 0usize;
        let pattern = self.parse_pattern_tokens(&tokens, &mut pos)?;
        if pos != tokens.len() {
            self.fail(
                node,
                &format!("模式末尾有多余 token: {}", tokens[pos].text()),
            );
            return None;
        }
        Some(pattern)
    }

    /// 模式文法递归下降的单步（token 游标由 `pos` 推进）。
    pub(super) fn parse_pattern_tokens(
        &mut self,
        tokens: &[std::sync::Arc<SyntaxToken>],
        pos: &mut usize,
    ) -> Option<HirPattern> {
        let token = tokens.get(*pos)?;
        match token.kind() {
            SyntaxKind::Ident => self.parse_ident_pattern(tokens, pos),
            SyntaxKind::DotDot | SyntaxKind::DotDotDot => {
                *pos += 1;
                if let Some(next) = tokens
                    .get(*pos)
                    .filter(|token| token.kind() == SyntaxKind::Ident)
                {
                    let name = next.text().to_string();
                    *pos += 1;
                    return Some(HirPattern::Variable(name));
                }
                Some(HirPattern::Wildcard)
            }
            kind if is_literal_token(kind) => {
                let span = self.span(token.offset());
                let Ok(literal) =
                    crate::hir::literal_syntax::parse_literal(kind, token.text(), span)
                else {
                    self.fail_at(token.offset(), "非法的模式字面量");
                    return None;
                };
                *pos += 1;
                Some(HirPattern::Literal(literal))
            }
            SyntaxKind::LParen => self.parse_tuple_pattern(tokens, pos),
            SyntaxKind::LBracket => self.parse_list_pattern(tokens, pos),
            SyntaxKind::LBrace => self.parse_dict_pattern(tokens, pos),
            _ => {
                self.fail_at(token.offset(), "无法识别的模式 token");
                None
            }
        }
    }

    /// 标识符开头的模式：绑定名、类型标注、枚举变体、struct 解构。
    pub(super) fn parse_ident_pattern(
        &mut self,
        tokens: &[std::sync::Arc<SyntaxToken>],
        pos: &mut usize,
    ) -> Option<HirPattern> {
        let name = tokens[*pos].text().to_string();
        // `_` 是通配模式，不是名为 `_` 的绑定。
        if name == "_" {
            *pos += 1;
            return Some(HirPattern::Wildcard);
        }
        match tokens.get(*pos + 1).map(|token| token.kind()) {
            Some(SyntaxKind::Colon) => {
                *pos += 2;
                let inner = self.parse_pattern_tokens(tokens, pos)?;
                Some(HirPattern::TypeAscription {
                    name,
                    pattern: Box::new(inner),
                })
            }
            Some(SyntaxKind::ColonColon) => {
                *pos += 2;
                let Some(variant_token) = tokens
                    .get(*pos)
                    .filter(|token| token.kind() == SyntaxKind::Ident)
                else {
                    self.fail_at(tokens[*pos - 1].offset(), "枚举变体模式缺少变体名");
                    return None;
                };
                let variant = variant_token.text().to_string();
                *pos += 1;
                let fields =
                    if tokens.get(*pos).map(|token| token.kind()) == Some(SyntaxKind::LParen) {
                        *pos += 1;
                        self.parse_pattern_list(tokens, pos, SyntaxKind::RParen, "变体模式")?
                    } else {
                        Vec::new()
                    };
                Some(HirPattern::Variant {
                    enum_name: Some(name),
                    variant,
                    fields,
                })
            }
            // 名义 struct 解构 `Point { x: a, y, .. }`。lowering 阶段没有已声明
            // 类型名表，按 旧前端 的「首字母大写」判定；小写名义类型的同名模式
            // 与 dict 模式不可区分，会按翻译失败上报。
            Some(SyntaxKind::LBrace) if starts_uppercase(&name) => {
                *pos += 2;
                self.parse_struct_pattern(tokens, pos, name)
            }
            // 无枚举限定的载荷变体模式 `Some(x)`。
            Some(SyntaxKind::LParen) if starts_uppercase(&name) => {
                *pos += 2;
                let fields =
                    self.parse_pattern_list(tokens, pos, SyntaxKind::RParen, "变体模式")?;
                Some(HirPattern::Variant {
                    enum_name: None,
                    variant: name,
                    fields,
                })
            }
            _ => {
                *pos += 1;
                Some(HirPattern::Variable(name))
            }
        }
    }

    /// 模式的括号列表 `(p1, p2, ...)`（开括号已消费，`close` 由本函数消费）。
    pub(super) fn parse_pattern_list(
        &mut self,
        tokens: &[std::sync::Arc<SyntaxToken>],
        pos: &mut usize,
        close: SyntaxKind,
        context: &str,
    ) -> Option<Vec<HirPattern>> {
        let mut out = Vec::new();
        loop {
            let Some(kind) = tokens.get(*pos).map(|token| token.kind()) else {
                self.fail_at(
                    tokens[*pos - 1].offset(),
                    &format!("{context} 缺少闭合括号"),
                );
                return None;
            };
            if kind == close {
                *pos += 1;
                return Some(out);
            }
            out.push(self.parse_pattern_tokens(tokens, pos)?);
            match tokens.get(*pos).map(|token| token.kind()) {
                Some(SyntaxKind::Comma) => *pos += 1,
                Some(kind) if kind == close => {
                    *pos += 1;
                    return Some(out);
                }
                _ => {
                    self.fail_at(
                        tokens.get(*pos).map(|token| token.offset()).unwrap_or(0),
                        &format!("{context} 的元素之间必须有逗号或闭合括号"),
                    );
                    return None;
                }
            }
        }
    }

    /// 元组模式 `(a, b)`；`(a)` 是括号分组，`()` 是空元组。
    pub(super) fn parse_tuple_pattern(
        &mut self,
        tokens: &[std::sync::Arc<SyntaxToken>],
        pos: &mut usize,
    ) -> Option<HirPattern> {
        *pos += 1; // (
        if tokens.get(*pos).map(|token| token.kind()) == Some(SyntaxKind::RParen) {
            *pos += 1;
            return Some(HirPattern::Tuple(Vec::new()));
        }
        let mut items = Vec::new();
        let mut saw_comma = false;
        loop {
            items.push(self.parse_pattern_tokens(tokens, pos)?);
            match tokens.get(*pos).map(|token| token.kind()) {
                Some(SyntaxKind::Comma) => {
                    saw_comma = true;
                    *pos += 1;
                    if tokens.get(*pos).map(|token| token.kind()) == Some(SyntaxKind::RParen) {
                        *pos += 1;
                        break;
                    }
                }
                Some(SyntaxKind::RParen) => {
                    *pos += 1;
                    break;
                }
                _ => {
                    self.fail_at(
                        tokens.get(*pos).map(|token| token.offset()).unwrap_or(0),
                        "元组模式的元素之间必须有逗号或闭合括号",
                    );
                    return None;
                }
            }
        }
        if items.len() == 1 && !saw_comma {
            return items.pop();
        }
        Some(HirPattern::Tuple(items))
    }

    /// 列表模式 `[a, b, ..rest]`。
    pub(super) fn parse_list_pattern(
        &mut self,
        tokens: &[std::sync::Arc<SyntaxToken>],
        pos: &mut usize,
    ) -> Option<HirPattern> {
        *pos += 1; // [
        let mut elements = Vec::new();
        let mut rest: Option<Box<HirPattern>> = None;
        loop {
            let Some(kind) = tokens.get(*pos).map(|token| token.kind()) else {
                self.fail_at(tokens[*pos - 1].offset(), "列表模式缺少 ]");
                return None;
            };
            if kind == SyntaxKind::RBracket {
                *pos += 1;
                break;
            }
            if matches!(kind, SyntaxKind::DotDot | SyntaxKind::DotDotDot) {
                *pos += 1;
                let rest_pattern = match tokens.get(*pos) {
                    Some(token) if token.kind() == SyntaxKind::Ident => {
                        let name = token.text().to_string();
                        *pos += 1;
                        HirPattern::Variable(name)
                    }
                    _ => HirPattern::Wildcard,
                };
                rest = Some(Box::new(rest_pattern));
                if tokens.get(*pos).map(|token| token.kind()) == Some(SyntaxKind::RBracket) {
                    *pos += 1;
                } else {
                    self.fail_at(
                        tokens.get(*pos).map(|token| token.offset()).unwrap_or(0),
                        "列表模式的 ..rest 之后必须立即闭合 ]",
                    );
                    return None;
                }
                break;
            }
            elements.push(self.parse_pattern_tokens(tokens, pos)?);
            match tokens.get(*pos).map(|token| token.kind()) {
                Some(SyntaxKind::Comma) => *pos += 1,
                Some(SyntaxKind::RBracket) => {
                    *pos += 1;
                    break;
                }
                _ => {
                    self.fail_at(
                        tokens.get(*pos).map(|token| token.offset()).unwrap_or(0),
                        "列表模式的元素之间必须有逗号或闭合括号",
                    );
                    return None;
                }
            }
        }
        Some(HirPattern::ListVec { elements, rest })
    }

    /// dict 模式 `{ key: pat, .. }`。
    pub(super) fn parse_dict_pattern(
        &mut self,
        tokens: &[std::sync::Arc<SyntaxToken>],
        pos: &mut usize,
    ) -> Option<HirPattern> {
        *pos += 1; // {
        let mut required = Vec::new();
        let mut rest = false;
        loop {
            let Some(kind) = tokens.get(*pos).map(|token| token.kind()) else {
                self.fail_at(tokens[*pos - 1].offset(), "dict 模式缺少 }");
                return None;
            };
            if kind == SyntaxKind::RBrace {
                *pos += 1;
                break;
            }
            if matches!(kind, SyntaxKind::DotDot | SyntaxKind::DotDotDot) {
                *pos += 1;
                rest = true;
                if tokens.get(*pos).map(|token| token.kind()) == Some(SyntaxKind::RBrace) {
                    *pos += 1;
                    break;
                }
                self.fail_at(
                    tokens.get(*pos).map(|token| token.offset()).unwrap_or(0),
                    "dict 模式的 .. 之后必须立即闭合 }",
                );
                return None;
            }
            let Some(key_token) = tokens
                .get(*pos)
                .filter(|token| token.kind() == SyntaxKind::Ident)
            else {
                self.fail_at(
                    tokens.get(*pos).map(|token| token.offset()).unwrap_or(0),
                    "dict 模式缺少键名",
                );
                return None;
            };
            let key = key_token.text().to_string();
            *pos += 1;
            if tokens.get(*pos).map(|token| token.kind()) != Some(SyntaxKind::Colon) {
                self.fail_at(
                    tokens.get(*pos).map(|token| token.offset()).unwrap_or(0),
                    "dict 模式的键后必须是 :",
                );
                return None;
            }
            *pos += 1;
            let value = self.parse_pattern_tokens(tokens, pos)?;
            required.push((key, value));
            match tokens.get(*pos).map(|token| token.kind()) {
                Some(SyntaxKind::Comma) => *pos += 1,
                Some(SyntaxKind::RBrace) => {
                    *pos += 1;
                    break;
                }
                _ => {
                    self.fail_at(
                        tokens.get(*pos).map(|token| token.offset()).unwrap_or(0),
                        "dict 模式的条目之间必须有逗号或闭合括号",
                    );
                    return None;
                }
            }
        }
        Some(HirPattern::Dict { required, rest })
    }

    /// 名义 struct 解构模式 `Point { x: a, y, .. }`（struct 名与 `{` 已消费）。
    pub(super) fn parse_struct_pattern(
        &mut self,
        tokens: &[std::sync::Arc<SyntaxToken>],
        pos: &mut usize,
        name: String,
    ) -> Option<HirPattern> {
        let mut fields = Vec::new();
        let mut rest = false;
        loop {
            let Some(kind) = tokens.get(*pos).map(|token| token.kind()) else {
                self.fail_at(tokens[*pos - 1].offset(), "struct 模式缺少 }");
                return None;
            };
            if kind == SyntaxKind::RBrace {
                *pos += 1;
                break;
            }
            if matches!(kind, SyntaxKind::DotDot | SyntaxKind::DotDotDot) {
                *pos += 1;
                rest = true;
                if tokens.get(*pos).map(|token| token.kind()) == Some(SyntaxKind::RBrace) {
                    *pos += 1;
                    break;
                }
                self.fail_at(
                    tokens.get(*pos).map(|token| token.offset()).unwrap_or(0),
                    "struct 模式的 .. 之后必须立即闭合 }",
                );
                return None;
            }
            let Some(field_token) = tokens
                .get(*pos)
                .filter(|token| token.kind() == SyntaxKind::Ident)
            else {
                self.fail_at(
                    tokens.get(*pos).map(|token| token.offset()).unwrap_or(0),
                    "struct 模式缺少字段名",
                );
                return None;
            };
            let field = field_token.text().to_string();
            *pos += 1;
            let pattern = if tokens.get(*pos).map(|token| token.kind()) == Some(SyntaxKind::Colon) {
                *pos += 1;
                self.parse_pattern_tokens(tokens, pos)?
            } else {
                HirPattern::Variable(field.clone())
            };
            fields.push((field, pattern));
            match tokens.get(*pos).map(|token| token.kind()) {
                Some(SyntaxKind::Comma) => *pos += 1,
                Some(SyntaxKind::RBrace) => {
                    *pos += 1;
                    break;
                }
                _ => {
                    self.fail_at(
                        tokens.get(*pos).map(|token| token.offset()).unwrap_or(0),
                        "struct 模式的字段之间必须有逗号或闭合括号",
                    );
                    return None;
                }
            }
        }
        Some(HirPattern::Struct { name, fields, rest })
    }
}

/// 一个切片轴的解析中间状态。
///
/// 表达式按已消费的分隔符个数落到 start / stop / step：0 个分隔符是纯下标，
/// 1 个是 `start:stop`，2 个是 `start:stop:step`（`start::step` 的停止位缺省）。
#[derive(Default)]
pub(super) struct SliceAxisBuilder {
    pub(super) start: Option<HirExpr>,
    pub(super) stop: Option<HirExpr>,
    pub(super) step: Option<HirExpr>,
    pub(super) separators: u8,
    pub(super) ellipsis: bool,
}

impl SliceAxisBuilder {
    /// 这个轴还没有任何内容（`t[]` 的最后一个空轴、以及尾逗号之后的空状态）。
    fn is_empty(&self) -> bool {
        self.start.is_none() && self.separators == 0 && !self.ellipsis
    }
}

/// 表达式节点最后一个显著 token 的结束偏移（节点本身可能包含尾部 trivia）。
pub(super) fn expression_end_offset(node: &SyntaxNode) -> u32 {
    node.descendant_tokens()
        .into_iter()
        .rev()
        .find(|token| !token.kind().is_trivia())
        .map(|token| token.text_range().1)
        .unwrap_or_else(|| node.text_range().1)
}

/// 把一段模板静态源码追加成 `Literal(String)` 段（空区间不产段）。
pub(super) fn push_quasiquote_static(
    lower: &mut Lower<'_>,
    segments: &mut Vec<HirExpr>,
    start: u32,
    end: u32,
) {
    if start >= end {
        return;
    }
    let (start, end) = (start as usize, end as usize);
    let Some(text) = lower.source.get(start..end) else {
        return;
    };
    if text.is_empty() {
        return;
    }
    let text = text.to_string();
    let offset = start as u32;
    let span = lower.span(offset);
    segments.push(lower.expr_node(offset, HirExprKind::Literal(Literal::String(text, span))));
}

/// 取出表达式节点的种类（`HirExpr` 实现了 `Drop`，不能按字段移动）。
pub(super) fn take_expr_kind(expr: &mut HirExpr) -> HirExprKind {
    std::mem::replace(&mut expr.kind, HirExprKind::Variable(String::new()))
}

/// 数值字面量的取负折叠：`-1.5f32` / `-1i32` / `-42.25` 得到一个负字面量。
///
/// 返回 `None` 表示操作数不是数值字面量（例如 `-x`），调用方回落到 `0 - x` 的
/// 二元减法形态。`i64::MIN` 无法用正的 i64 字面量表示，`checked_neg` 为 None 时
/// 同样回落（由类型检查/运行期处理）。
pub(super) fn negate_numeric_literal(
    operand: &HirExpr,
    span: crate::common::Span,
) -> Option<Literal> {
    match &operand.kind {
        HirExprKind::Literal(Literal::Int(value, _)) => {
            Some(Literal::Int(value.checked_neg()?, span))
        }
        HirExprKind::Literal(Literal::TypedInt(value, dtype, _)) => {
            Some(Literal::TypedInt(value.checked_neg()?, *dtype, span))
        }
        HirExprKind::Literal(Literal::Float(value, _)) => Some(Literal::Float(-*value, span)),
        HirExprKind::Literal(Literal::TypedFloat(value, dtype, _)) => {
            Some(Literal::TypedFloat(-*value, *dtype, span))
        }
        _ => None,
    }
}

pub(super) fn is_literal_token(kind: SyntaxKind) -> bool {
    crate::hir::literal_syntax::is_literal_token(kind)
}

/// 模式里的名字是否以大写字母开头（名义类型 / 构造器的启发式判据）。
///
/// 与 旧前端 的模式解析同一口径：lowering 阶段没有已声明类型名表，
/// 只能用首字母区分 struct 解构模式与 dict 模式。
pub(super) fn starts_uppercase(name: &str) -> bool {
    name.chars().next().is_some_and(|ch| ch.is_uppercase())
}

/// 路径节点的名字：拼接全部非 trivia token（单个名字或多段路径都按源码原样拼接）。
pub(super) fn path_text(node: &SyntaxNode) -> String {
    node.descendant_tokens()
        .into_iter()
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect::<Vec<_>>()
        .join("")
}

/// 节点直属的非 trivia token 序列。
pub(super) fn significant_tokens(node: &SyntaxNode) -> Vec<std::sync::Arc<SyntaxToken>> {
    node.descendant_tokens()
        .into_iter()
        .filter(|token| !token.kind().is_trivia())
        .collect()
}
