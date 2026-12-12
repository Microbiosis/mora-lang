//! HIR lowering 子模块（纯移动自原 `src/hir/lower.rs`，行为不变）。
//!
//! 语句/声明 lowering：语句列表、函数/impl/trait/事务/kernel/effect 行注解、
//! let/assign/循环与 kernel 形参类型辅助。

use super::*;

use crate::hir::boundaries::syntax_boundary;

use super::expr::{path_text, significant_tokens, take_expr_kind};
use super::type_ref::{impl_header_shape, trait_header_shape};

impl<'a> Lower<'a> {
    pub(super) fn lower_stmt_list(&mut self, node: &SyntaxNode) -> Vec<HirStmt> {
        let elements: Vec<SyntaxElement> = node
            .children()
            .into_iter()
            .filter(|element| match element {
                SyntaxElement::Token(token) => !token.kind().is_trivia(),
                SyntaxElement::Node(_) => true,
            })
            .collect();
        self.lower_stmt_elements(&elements)
    }

    /// 语句元素序列 → HIR 语句序列。
    ///
    /// 与 [`Self::lower_stmt_list`] 的唯一差别是输入已经是过滤后的直接子元素：
    /// 事务语句要按 `compensation` 关键字把同一节点的子元素切成体/补偿两段，
    /// 两段复用同一份逐元素翻译逻辑（export 包裹、错误节点上报都只有一份）。
    pub(super) fn lower_stmt_elements(&mut self, elements: &[SyntaxElement]) -> Vec<HirStmt> {
        let mut out = Vec::new();
        let mut index = 0usize;
        while index < elements.len() {
            let SyntaxElement::Node(child) = &elements[index] else {
                index += 1;
                continue;
            };
            let child = (*child).clone();
            if child.kind() == SyntaxKind::Newline || child.kind() == SyntaxKind::Comment {
                index += 1;
                continue;
            }
            if child.kind() == SyntaxKind::ErrorNode {
                self.fail(&child, "CST 中存在错误节点");
                index += 1;
                continue;
            }
            // 声明头部（参数表 / 泛型 / 类型注解 / 模式）不是语句，跳过。
            if matches!(
                child.kind(),
                SyntaxKind::ParamList
                    | SyntaxKind::Param
                    | SyntaxKind::GenericArgs
                    | SyntaxKind::TypeRef
                    | SyntaxKind::TypeList
                    | SyntaxKind::PatternRef
                    | SyntaxKind::ArgList
                    // 签名里的 effect row 注解不是语句：它由声明 lowering 读取。
                    | SyntaxKind::EffectRowSpec
                    // kernel 的 shared 声明由 KernelDef lowering 单独收集。
                    | SyntaxKind::KernelSharedDecl
            ) {
                index += 1;
                continue;
            }
            // export 是独立节点：被导出的声明是它的下一个兄弟。
            if child.kind() == SyntaxKind::PublicDecl {
                let offset = child.text_range().0;
                if let Some(SyntaxElement::Node(decl)) = elements.get(index + 1) {
                    let decl = (*decl).clone();
                    if let Some(stmt) = self.lower_stmt(&decl) {
                        let names = export_names(&stmt);
                        out.push(self.stmt_node(
                            offset,
                            HirStmtKind::Public {
                                names,
                                decl: Box::new(stmt),
                            },
                        ));
                    }
                    index += 2;
                    continue;
                }
            }
            if let Some(stmt) = self.lower_stmt(&child) {
                out.push(stmt);
            }
            index += 1;
        }
        out
    }

    pub(super) fn body_block(&mut self, node: &SyntaxNode) -> HirStmt {
        let offset = node.text_range().0;
        let stmts = self.lower_stmt_list(node);
        self.block(offset, stmts)
    }

    /// 循环体块：`for`/`while` 节点里，头部（iterable / cond）是直属 `Expr`
    /// **子节点**，不是体内的语句；直接 `lower_stmt_list` 会把它当成一条表达式
    /// 语句重复求值（循环体多出一条语句）。这里在逐元素翻译前剔除头部。
    pub(super) fn loop_body_block(&mut self, node: &SyntaxNode) -> HirStmt {
        let offset = node.text_range().0;
        let mut elements: Vec<SyntaxElement> = node
            .children()
            .into_iter()
            .filter(|element| match element {
                SyntaxElement::Token(token) => !token.kind().is_trivia(),
                SyntaxElement::Node(_) => true,
            })
            .collect();
        let head = elements.iter().position(|element| {
            matches!(element, SyntaxElement::Node(child) if child.kind() == SyntaxKind::Expr)
        });
        if let Some(index) = head {
            elements.remove(index);
        }
        let stmts = self.lower_stmt_elements(&elements);
        self.block(offset, stmts)
    }

    pub(super) fn lower_stmt(&mut self, node: &SyntaxNode) -> Option<HirStmt> {
        let offset = node.text_range().0;
        match node.kind() {
            SyntaxKind::FnDef => self.lower_fn(node),
            SyntaxKind::LetStmt => {
                // let 的解构模式不在 HIR 的 Let 变体里（只有单个绑定名），CST 却接受
                // `let [a, b] = xs` 形态；报翻译失败，不能把第一个模式元素静默当成名字。
                if self.direct_child(node, SyntaxKind::PatternRef).is_some() {
                    self.fail(node, "let 不支持解构模式（HIR Let 只承载单个绑定名）");
                    return None;
                }
                let name = self.first_ident(node).unwrap_or_default();
                // 注解只取 `=` 之前那一个直属 TypeRef：右值内部的注解（闭包形参、
                // 嵌套调用里的类型）不是 let 的注解，不能抢先。
                let type_hint = self
                    .let_annotation(node)
                    .and_then(|ty| self.lower_type_opt(&ty));
                let value = self.first_expr_child(node);
                // `let x: dyn Trait = v`：与 旧前端 一致，值侧自动包一层 DynTrait
                // coercion，否则 dyn 分派在运行时拿不到 trait object。
                let value = match (value, type_hint.as_ref()) {
                    (Some(value), Some(hint)) => Some(self.coerce_dyn_from_hint(value, hint)),
                    (value, _) => value,
                };
                Some(self.stmt_node(
                    offset,
                    HirStmtKind::Let {
                        name,
                        type_hint,
                        value,
                        init_body: None,
                    },
                ))
            }
            SyntaxKind::AssignStmt => {
                if node.children().iter().any(|child| {
                    matches!(child, SyntaxElement::Node(inner) if inner.kind() == SyntaxKind::ErrorNode)
                }) {
                    self.fail(node, "assign 左值必须是裸标识符，不支持下标或字段目标");
                    return None;
                }
                let target = self
                    .first_ident_except_keyword(node, "assign")
                    .unwrap_or_default();
                let value = self.first_expr_child(node)?;
                Some(self.stmt_node(offset, HirStmtKind::Assign { target, value }))
            }
            SyntaxKind::IndexAssign => self.lower_index_assign(node),
            SyntaxKind::ReturnStmt => {
                let value = self.first_expr_child(node);
                Some(self.stmt_node(offset, HirStmtKind::Return(value)))
            }
            SyntaxKind::BreakStmt => {
                let label = self.lower_jump(node, "break");
                Some(self.stmt_node(offset, HirStmtKind::Break { label }))
            }
            SyntaxKind::ContinueStmt => {
                let label = self.lower_jump(node, "continue");
                Some(self.stmt_node(offset, HirStmtKind::Continue { label }))
            }
            SyntaxKind::TypeAliasDef => {
                let name = self.first_ident(node).unwrap_or_default();
                let target = self.type_refs(node).first().map(|ty| self.lower_type(ty))?;
                Some(self.stmt_node(offset, HirStmtKind::TypeAlias { name, target }))
            }
            SyntaxKind::StructDef => {
                let name = self.first_ident(node).unwrap_or_default();
                // 字段类型注解在结构体自己的泛型参数作用域内解析。
                let clause = self.generic_clause(node);
                let generics = clause
                    .as_ref()
                    .map(|clause| self.lower_generic_clause(clause))
                    .unwrap_or_default();
                let saved = self.replace_generics(generics.all_names());
                let mut fields = Vec::new();
                for element in node.children() {
                    let SyntaxElement::Node(child) = element else {
                        continue;
                    };
                    if child.kind() != SyntaxKind::FieldDef {
                        continue;
                    }
                    let field_name = self.first_ident(&child).unwrap_or_default();
                    let type_hint = match self.type_refs(&child).first() {
                        Some(ty) => self.lower_type(ty),
                        None => {
                            self.fail(&child, "结构体字段缺少类型注解");
                            TypeHint::from_type(crate::common::types::Type::Unknown)
                        }
                    };
                    let default = self.first_expr_child(&child);
                    fields.push(HirStructField {
                        name: field_name,
                        type_hint,
                        default,
                        tags: self.lower_field_tags(&child),
                    });
                }
                self.restore_generics(saved);
                Some(self.stmt_node(
                    offset,
                    HirStmtKind::StructDef {
                        name,
                        type_params: generics.type_params,
                        const_params: generics.const_params,
                        param_kinds: generics.param_kinds,
                        fields,
                    },
                ))
            }
            SyntaxKind::EnumDef => {
                let name = self.first_ident(node).unwrap_or_default();
                // 变体载荷类型在枚举自己的泛型参数作用域内解析：`Ok(T)` 里的 `T`
                // 必须是刚性类型变量，否则会被当成名为 T 的具名类型。
                let clause = self.generic_clause(node);
                let generics = clause
                    .as_ref()
                    .map(|clause| self.lower_generic_clause(clause))
                    .unwrap_or_default();
                let saved = self.replace_generics(generics.all_names());
                let mut variants = Vec::new();
                for element in node.children() {
                    let SyntaxElement::Node(child) = element else {
                        continue;
                    };
                    if child.kind() != SyntaxKind::VariantDef {
                        continue;
                    }
                    let variant_name = self.first_ident(&child).unwrap_or_default();
                    let payload_types = self
                        .type_refs(&child)
                        .iter()
                        .map(|ty| self.lower_type(ty))
                        .collect();
                    variants.push(HirEnumVariant {
                        name: variant_name,
                        payload_types,
                    });
                }
                self.restore_generics(saved);
                Some(self.stmt_node(
                    offset,
                    HirStmtKind::EnumDef {
                        name,
                        type_params: generics.type_params,
                        const_params: generics.const_params,
                        param_kinds: generics.param_kinds,
                        variants,
                    },
                ))
            }
            SyntaxKind::TraitDef => {
                // `trait` 在词法层是上下文关键字（Ident），不能直接取第一个标识符。
                let name = self.declared_name(node, "trait");
                // trait 头部（名字 / 泛型参数 / 父 trait）由 CST 的声明头 TypeRef 承载。
                let headers = self.type_refs(node);
                let shape = headers.first().map(trait_header_shape).unwrap_or_default();
                let generics = shape
                    .clause
                    .as_ref()
                    .map(|clause| self.lower_generic_clause(clause))
                    .unwrap_or_default();
                // 父 trait 链：supertrait 的默认方法在 dyn 分派/方法解析时可见。
                let parents = shape.parents.clone();
                let saved = self.replace_generics(generics.all_names());
                let mut methods = Vec::new();
                for element in node.children() {
                    let SyntaxElement::Node(child) = element else {
                        continue;
                    };
                    if child.kind() != SyntaxKind::FnDef {
                        continue;
                    }
                    // 方法签名与默认体同时看到 trait 参数与方法自有参数。
                    let method_clause = self.generic_clause(&child);
                    let method_generics = method_clause
                        .as_ref()
                        .map(|clause| self.lower_generic_clause(clause))
                        .unwrap_or_default();
                    let method_saved = self.extend_generics(&method_generics.all_names());
                    // effect row 注解不含类型名，与泛型作用域无关；失败时按逆序恢复
                    // 已进入的两层作用域再退出，避免把方法泛型泄漏给后续声明。
                    let effect_annotation = match self.lower_effect_row_annotation(&child) {
                        Some(row) => row,
                        None => {
                            self.restore_generics(method_saved);
                            self.restore_generics(saved);
                            return None;
                        }
                    };
                    let params = self.lower_params(&child);
                    let has_self = params.iter().any(|param| param.name == "self");
                    let return_type = self
                        .direct_signature_type(&child)
                        .and_then(|ty| self.lower_type_opt(&ty));
                    let body_statements = self.lower_stmt_list(&child);
                    self.restore_generics(method_saved);
                    let default_body = if body_statements.is_empty() {
                        None
                    } else {
                        Some(Box::new(self.block(child.text_range().0, body_statements)))
                    };
                    methods.push(HirTraitMethod {
                        name: self.first_ident(&child).unwrap_or_default(),
                        type_params: method_generics.all_names(),
                        param_kinds: method_generics.param_kinds,
                        params,
                        return_type,
                        effect_annotation,
                        default_body,
                        has_self,
                    });
                }
                self.restore_generics(saved);
                Some(self.stmt_node(
                    offset,
                    HirStmtKind::TraitDef {
                        name,
                        type_params: generics.all_names(),
                        parents,
                        methods,
                    },
                ))
            }
            SyntaxKind::ImplDef => self.lower_impl(node),
            SyntaxKind::KernelDef => {
                let name = self.declared_name(node, "kernel");
                // 形参按 KernelParam 语义落 HIR：名字 + 参数种类（标量 / 缓冲区）。
                // 无法归类的类型按翻译失败上报，不猜一个默认种类。
                let params = self.lower_kernel_params(node)?;
                // shared 声明不是语句：先把整条内核的共享数组收齐。
                // body 侧 lower_stmt_list 会跳过 KernelSharedDecl 节点。
                let shared = self.lower_kernel_shared(node, &params)?;
                let body = self.lower_stmt_list(node);
                Some(self.stmt_node(
                    offset,
                    HirStmtKind::KernelDef {
                        name,
                        params,
                        shared,
                        body,
                    },
                ))
            }
            SyntaxKind::MacroDef => {
                let name = self.declared_name(node, "macro");
                // 宏形参只有名字（HIR `MacroDef.params: Vec<String>`）。
                let params = self.lower_macro_params(node)?;
                let body = Box::new(self.body_block(node));
                Some(self.stmt_node(offset, HirStmtKind::MacroDef { name, params, body }))
            }
            SyntaxKind::ModuleDecl | SyntaxKind::UseDecl => {
                let path = import_path_text(node);
                if node.kind() == SyntaxKind::ModuleDecl {
                    Some(self.stmt_node(offset, HirStmtKind::Module(path)))
                } else {
                    Some(self.stmt_node(offset, HirStmtKind::Use(path)))
                }
            }
            SyntaxKind::EffectSig => self.lower_effect_sig(node),
            SyntaxKind::ForStmt => {
                let var = self.first_ident(node).unwrap_or_default();
                if var.is_empty() {
                    // 关键字 token 在声明位不能被当成变量名（否则得到永远引用不到的
                    // 僵尸绑定）：指回声明行的位置报翻译错误。
                    let line = self.span(offset).line + 1;
                    self.fail_at(offset, &format!("关键字不能作 for 循环变量（line {line}）"));
                    return None;
                }
                let iterable = self.first_expr_child(node)?;
                let label = self.loop_label_id(node);
                let body = Box::new(self.loop_body_block(node));
                Some(self.stmt_node(
                    offset,
                    HirStmtKind::Loop {
                        var,
                        iterable,
                        body,
                        label,
                    },
                ))
            }
            SyntaxKind::WhileStmt => {
                let label = self.loop_label_id(node);
                let cond = if self.has_direct_token(node, SyntaxKind::LoopKw) {
                    let span = self.span(offset);
                    self.expr_node(offset, HirExprKind::Literal(Literal::Bool(true, span)))
                } else {
                    self.first_expr_child(node)?
                };
                let body = Box::new(self.loop_body_block(node));
                Some(self.stmt_node(offset, HirStmtKind::While { cond, body, label }))
            }
            SyntaxKind::IfExpr => {
                let expr = self.lower_if(node)?;
                Some(self.stmt_node(offset, HirStmtKind::Expr(expr)))
            }
            SyntaxKind::BlockStmt => self.lower_block_stmt(node),
            SyntaxKind::SelectStmt => self.lower_select(node),
            SyntaxKind::EvalAssertStmt => self.lower_eval_assert(node),
            SyntaxKind::AggregateStmt => self.lower_aggregate(node),
            SyntaxKind::TransactionStmt => self.lower_transaction(node),
            _ => {
                let expr = self.lower_expr(node)?;
                // `commit` / `rollback` 是上下文关键字语句：语句位置的裸名字按事务
                // 控制语句解释（与 旧前端 的语句分派一致），其它名字仍是普通表达式。
                if let HirExprKind::Variable(name) = &expr.kind {
                    match name.as_str() {
                        "commit" => return Some(self.stmt_node(offset, HirStmtKind::Commit)),
                        "rollback" => return Some(self.stmt_node(offset, HirStmtKind::Rollback)),
                        _ => {}
                    }
                }
                Some(self.stmt_node(offset, HirStmtKind::Expr(expr)))
            }
        }
    }

    fn has_direct_token(&self, node: &SyntaxNode, kind: SyntaxKind) -> bool {
        node.children()
            .iter()
            .any(|element| matches!(element, SyntaxElement::Token(token) if token.kind() == kind))
    }

    /// 标签 token 必须是循环/跳转节点的直属子节点，不能从嵌套体里误取。
    fn direct_loop_label(&self, node: &SyntaxNode) -> Option<(u32, String)> {
        node.children()
            .into_iter()
            .find_map(|element| match element {
                SyntaxElement::Token(token) if token.kind() == SyntaxKind::Lifetime => {
                    let name = token
                        .text()
                        .strip_prefix('\'')
                        .unwrap_or(token.text())
                        .to_string();
                    Some((token.offset(), name))
                }
                _ => None,
            })
    }

    fn loop_label_id(&self, node: &SyntaxNode) -> Option<LabelId> {
        self.direct_loop_label(node)
            .map(|(offset, _)| LabelId::from_source_offset(offset))
    }

    /// Rejects CST recovery nodes and expression suffixes before they can be
    /// mistaken for an unlabeled or successfully resolved jump.
    fn lower_jump(&mut self, node: &SyntaxNode, keyword: &str) -> Option<LabelId> {
        let valid_suffix = node.children().into_iter().all(|element| match element {
            SyntaxElement::Token(token) => {
                token.kind().is_trivia()
                    || matches!(
                        token.kind(),
                        SyntaxKind::BreakKw | SyntaxKind::ContinueKw | SyntaxKind::Lifetime
                    )
            }
            SyntaxElement::Node(_) => false,
        });
        if !valid_suffix {
            self.fail(
                node,
                &format!("{keyword} accepts only an optional loop label"),
            );
            return None;
        }
        self.lower_jump_label(node)
    }

    /// 沿 CST 祖先链解析最近可见循环；遇到 MIR 控制函数边界后不再解析，
    /// 只继续检查是否存在跨边界同名标签以给出更准确的诊断。
    fn lower_jump_label(&mut self, node: &SyntaxNode) -> Option<LabelId> {
        let (jump_offset, jump_name) = self.direct_loop_label(node)?;
        let mut ancestor = node.parent().cloned();
        let mut crossed_boundary = false;
        let mut matching_label_outside_boundary = false;
        while let Some(current) = ancestor {
            if syntax_boundary(&current).is_some() {
                crossed_boundary = true;
            } else if matches!(current.kind(), SyntaxKind::ForStmt | SyntaxKind::WhileStmt)
                && let Some((label_offset, label_name)) = self.direct_loop_label(&current)
                && label_name == jump_name
            {
                if crossed_boundary {
                    matching_label_outside_boundary = true;
                    break;
                }
                return Some(LabelId::from_source_offset(label_offset));
            }
            ancestor = current.parent().cloned();
        }

        if matching_label_outside_boundary {
            self.fail_at(
                jump_offset,
                &format!("loop label '{jump_name} cannot cross a function boundary"),
            );
        } else {
            self.fail_at(jump_offset, &format!("unresolved loop label '{jump_name}"));
        }
        None
    }

    pub(super) fn lower_fn(&mut self, node: &SyntaxNode) -> Option<HirStmt> {
        let offset = node.text_range().0;
        let name = self.first_ident(node).unwrap_or_default();
        // effect row 注解在进入函数泛型作用域之前读出：失败时直接放弃该函数，
        // 不留下「已进入但未恢复」的作用域影响后续语句。
        let effect_annotation = self.lower_effect_row_annotation(node)?;
        // 函数自己的泛型参数对形参、返回类型与函数体可见（函数体里的 `let x: T`
        // 也必须看到 T）；离开函数时恢复外层作用域。
        let clause = self.generic_clause(node);
        let generics = clause
            .as_ref()
            .map(|clause| self.lower_generic_clause(clause))
            .unwrap_or_default();
        let saved = self.replace_generics(generics.all_names());
        let params = self.lower_params(node);
        let return_type = self
            .direct_signature_type(node)
            .and_then(|ty| self.lower_type_opt(&ty));
        let body = Box::new(self.body_block(node));
        self.restore_generics(saved);
        Some(self.stmt_node(
            offset,
            HirStmtKind::FnDef {
                name,
                type_params: generics.all_names(),
                param_kinds: generics.param_kinds,
                params,
                return_type,
                effect_annotation,
                body,
            },
        ))
    }

    pub(super) fn lower_params(&mut self, node: &SyntaxNode) -> Vec<HirParam> {
        let mut out = Vec::new();
        for element in node.children() {
            let SyntaxElement::Node(list) = element else {
                continue;
            };
            if list.kind() != SyntaxKind::ParamList {
                continue;
            }
            for param in list.children() {
                let SyntaxElement::Node(param_node) = param else {
                    continue;
                };
                if param_node.kind() != SyntaxKind::Param {
                    continue;
                }
                let Some(name_token) = param_node
                    .descendant_tokens()
                    .into_iter()
                    .find(|token| token.kind() == SyntaxKind::Ident)
                else {
                    // 关键字 token 在形参名位不能当名字：否则调用点永远引用不到。
                    let offset = param_node.text_range().0;
                    let line = self.span(offset).line + 1;
                    self.fail_at(offset, &format!("关键字不能作形参名（line {line}）"));
                    continue;
                };
                let name = name_token.text().to_string();
                let (start, end) = name_token.text_range();
                let span = HirSpan::at_range(
                    self.source_id,
                    start as usize,
                    end as usize,
                    self.span(start),
                );
                let type_hint = self
                    .type_refs(&param_node)
                    .first()
                    .and_then(|ty| self.lower_type_opt(ty));
                let default = self.first_expr_child(&param_node);
                out.push(HirParam {
                    name,
                    type_hint,
                    default,
                    span,
                });
            }
        }
        out
    }

    pub(super) fn lower_impl(&mut self, node: &SyntaxNode) -> Option<HirStmt> {
        let offset = node.text_range().0;
        // impl 头部（声明参数 / trait 名 / `for` / 目标类型名）由 CST 的声明头
        // TypeRef 承载；这里按元素结构解析，不再把头部 token 拼成一段文本再切。
        let headers = self.type_refs(node);
        let shape = headers.first().map(impl_header_shape).unwrap_or_default();
        let generics = shape
            .clause
            .as_ref()
            .map(|clause| self.lower_generic_clause(clause))
            .unwrap_or_default();
        // trait impl 的第一个名字是 trait，第二个是目标类型；固有 impl 第一个就是目标。
        let (trait_name, target_type) = if shape.saw_for {
            (
                shape.names.first().cloned(),
                shape.names.get(1).cloned().unwrap_or_default(),
            )
        } else {
            (None, shape.names.first().cloned().unwrap_or_default())
        };
        let params_ctx = generics.all_names();
        let trait_generics = shape
            .trait_arg_group
            .as_ref()
            .map(|clause| self.lower_generic_args(clause, &params_ctx))
            .unwrap_or_default();
        let target_generics = shape
            .target_arg_group
            .as_ref()
            .map(|clause| self.lower_generic_args(clause, &params_ctx))
            .unwrap_or_default();
        let saved = self.replace_generics(params_ctx);
        let mut methods = Vec::new();
        for element in node.children() {
            let SyntaxElement::Node(child) = element else {
                continue;
            };
            if child.kind() != SyntaxKind::FnDef {
                continue;
            }
            // 方法签名与函数体同时看到 impl 参数与方法自有参数。
            let method_clause = self.generic_clause(&child);
            let method_generics = method_clause
                .as_ref()
                .map(|clause| self.lower_generic_clause(clause))
                .unwrap_or_default();
            let method_saved = self.extend_generics(&method_generics.all_names());
            // effect row 注解不含类型名，与泛型作用域无关；失败时按逆序恢复
            // 已进入的两层作用域再退出，避免把方法泛型泄漏给后续声明。
            let effect_annotation = match self.lower_effect_row_annotation(&child) {
                Some(row) => row,
                None => {
                    self.restore_generics(method_saved);
                    self.restore_generics(saved);
                    return None;
                }
            };
            let params = self.lower_params(&child);
            let has_self = params.iter().any(|param| param.name == "self");
            let return_type = self
                .direct_signature_type(&child)
                .map(|ty| self.lower_type(&ty));
            let body = Box::new(self.body_block(&child));
            self.restore_generics(method_saved);
            methods.push(HirImplMethod {
                name: self.first_ident(&child).unwrap_or_default(),
                type_params: method_generics.all_names(),
                param_kinds: method_generics.param_kinds,
                params,
                return_type,
                effect_annotation,
                body,
                has_self,
            });
        }
        self.restore_generics(saved);
        Some(self.stmt_node(
            offset,
            HirStmtKind::ImplDef {
                type_params: generics.type_params,
                const_params: generics.const_params,
                param_kinds: generics.param_kinds,
                trait_name,
                trait_generics,
                target_type,
                target_generics,
                methods,
            },
        ))
    }

    pub(super) fn lower_block_stmt(&mut self, node: &SyntaxNode) -> Option<HirStmt> {
        let offset = node.text_range().0;
        let keyword = node
            .descendant_tokens()
            .into_iter()
            .next()
            .map(|token| token.text().to_string())
            .unwrap_or_default();
        let body = Box::new(self.body_block(node));
        let kind = match keyword.as_str() {
            "parallel" => HirStmtKind::Parallel { body },
            "no_grad" => HirStmtKind::NoGrad { body },
            "defer" => HirStmtKind::Defer { body },
            "worker" => {
                // 名字是关键字 worker 之后的第一个直属标识符 token（parser 侧已保证
                // 它不再落成体里的表达式语句）；缺失名字按翻译失败上报。
                let name = worker_name(node).unwrap_or_default();
                if name.is_empty() {
                    self.fail(node, "worker 缺少名字");
                    return None;
                }
                HirStmtKind::Worker { name, body }
            }
            other => {
                self.fail(node, &format!("未知的块语句 {}", other));
                return None;
            }
        };
        Some(self.stmt_node(offset, kind))
    }

    /// transaction 块 → `HirStmtKind::Transaction`。
    ///
    /// CST 的直属子元素按 compensation 关键字 token 切成两段：之前是事务体，
    /// 之后是补偿语句；两段各自 lowering 成块。没有 compensation 段时补偿为空块
    /// （与 旧前端 把空补偿序列包成块的结果一致）。
    pub(super) fn lower_transaction(&mut self, node: &SyntaxNode) -> Option<HirStmt> {
        let offset = node.text_range().0;
        let elements: Vec<SyntaxElement> = node
            .children()
            .into_iter()
            .filter(|element| match element {
                SyntaxElement::Token(token) => !token.kind().is_trivia(),
                SyntaxElement::Node(_) => true,
            })
            .collect();
        let split = elements.iter().position(|element| {
            matches!(
                element,
                SyntaxElement::Token(token)
                    if token.kind() == SyntaxKind::Ident && token.text() == "compensation"
            )
        });
        let (body_elements, compensation_elements, compensation_offset) = match split {
            Some(index) => (
                &elements[..index],
                &elements[index + 1..],
                elements[index].offset(),
            ),
            None => (&elements[..], &elements[elements.len()..], offset),
        };
        let body_stmts = self.lower_stmt_elements(body_elements);
        let body = Box::new(self.block(offset, body_stmts));
        let compensation_stmts = self.lower_stmt_elements(compensation_elements);
        let compensation = Box::new(self.block(compensation_offset, compensation_stmts));
        Some(self.stmt_node(offset, HirStmtKind::Transaction { body, compensation }))
    }

    /// let 的显式类型注解：`=` 之前的那个直属 TypeRef。
    ///
    /// 不能按后代序取第一个 TypeRef：右值内部（闭包形参、嵌套调用）的注解会排在
    /// 前面，导致绑定被错设成值内部的类型。
    pub(super) fn let_annotation(&self, node: &SyntaxNode) -> Option<SyntaxNode> {
        for element in node.children() {
            match element {
                SyntaxElement::Token(token) if token.kind() == SyntaxKind::Assign => return None,
                SyntaxElement::Node(child) if child.kind() == SyntaxKind::TypeRef => {
                    return Some((*child).clone());
                }
                _ => {}
            }
        }
        None
    }

    /// `let x: dyn Trait = v` 的旧管线语义：值侧包一层 DynTrait coercion。
    pub(super) fn coerce_dyn_from_hint(&mut self, value: HirExpr, hint: &TypeHint) -> HirExpr {
        if let crate::common::types::Type::TraitObject {
            trait_name,
            generics,
        } = hint.to_type()
        {
            let generics = generics.iter().cloned().map(TypeHint::from_type).collect();
            return self.wrap_dyn_trait(value, trait_name.clone(), generics);
        }
        value
    }

    /// 把值包装成 trait object 表达式（`HirExprKind::DynTrait`）。
    pub(super) fn wrap_dyn_trait(
        &mut self,
        expr: HirExpr,
        trait_name: String,
        generics: Vec<TypeHint>,
    ) -> HirExpr {
        let span = expr.span;
        HirExpr::new(
            self.ids.alloc(),
            span,
            MacroScopeSet::empty(),
            HirExprKind::DynTrait {
                expr: Box::new(expr),
                trait_name,
                generics,
            },
        )
    }

    /// select 语句 → `HirStmtKind::Select`。
    ///
    /// `eval ["name"] given[, expect...]` → `HirStmtKind::Eval`（旧 α.8 Eval 原语）。
    ///
    /// 断言名是**直属 StringLit token**（不是表达式）；given 与其后各 Expr 子节点
    /// 依次是 given 与 expects。语句值 = given（typed lowering 保证）。
    pub(super) fn lower_eval_assert(&mut self, node: &SyntaxNode) -> Option<HirStmt> {
        let offset = node.text_range().0;
        let mut name = String::new();
        let mut given: Option<HirExpr> = None;
        let mut expects: Vec<HirExpr> = Vec::new();
        for element in node.children() {
            match element {
                SyntaxElement::Token(token) if token.kind() == SyntaxKind::StringLit => {
                    let span = self.span(token.offset());
                    match crate::hir::literal_syntax::parse_literal(
                        token.kind(),
                        token.text(),
                        span,
                    ) {
                        Ok(Literal::String(value, _)) => name = value,
                        Ok(_) => {}
                        Err(error) => self.fail_at(token.offset(), error.message()),
                    }
                }
                SyntaxElement::Node(child) if child.kind() == SyntaxKind::Expr => {
                    let Some(expr) = self.lower_expr(&child) else {
                        continue;
                    };
                    if given.is_none() {
                        given = Some(expr);
                    } else {
                        expects.push(expr);
                    }
                }
                _ => {}
            }
        }
        let Some(given) = given else {
            self.fail(node, "eval 断言缺少 given 表达式");
            return None;
        };
        Some(self.stmt_node(
            offset,
            HirStmtKind::Eval {
                name,
                given,
                expects,
                tolerance: None,
                replay_path: None,
            },
        ))
    }

    /// `aggregate name, value` → `HirStmtKind::Aggregate`。
    ///
    /// 聚合器名是声明位上的标识符（不求值）；贡献值表达式是唯一的 Expr 子节点，
    /// typed lowering 求值它并以值为语句值（与旧 `WitnessKind::Aggregate` 同语义）。
    pub(super) fn lower_aggregate(&mut self, node: &SyntaxNode) -> Option<HirStmt> {
        let offset = node.text_range().0;
        let name = self.declared_name(node, "aggregate");
        if name.is_empty() {
            self.fail(node, "aggregate 缺少聚合器名");
            return None;
        }
        let value = self.first_expr_child(node)?;
        Some(self.stmt_node(offset, HirStmtKind::Aggregate { name, value }))
    }
    /// 每个 MatchArm 的直属子元素按箭头分成条件与臂体：条件侧按结构判定臂种类
    /// （绑定 recv / 无绑定 recv / send / timeout / default），臂体 lowering 成块。
    /// 无法归类的条件按翻译失败上报，不猜臂种类。
    pub(super) fn lower_select(&mut self, node: &SyntaxNode) -> Option<HirStmt> {
        let offset = node.text_range().0;
        let mut arms: Vec<HirSelectArm> = Vec::new();
        for element in node.children() {
            let SyntaxElement::Node(arm) = element else {
                continue;
            };
            if arm.kind() != SyntaxKind::MatchArm {
                continue;
            }
            let arm_offset = arm.text_range().0;
            let mut left: Option<HirExpr> = None;
            let mut bound_channel: Option<HirExpr> = None;
            let mut body_stmts: Vec<HirStmt> = Vec::new();
            let mut saw_assign = false;
            let mut saw_arrow = false;
            for child in arm.children() {
                match child {
                    SyntaxElement::Token(token) => match token.kind() {
                        SyntaxKind::Assign => saw_assign = true,
                        SyntaxKind::FatArrow | SyntaxKind::Arrow => saw_arrow = true,
                        _ => {}
                    },
                    SyntaxElement::Node(inner) => {
                        if saw_arrow {
                            if let Some(stmt) = self.lower_stmt(&inner) {
                                body_stmts.push(stmt);
                            }
                        } else if left.is_none() {
                            left = self.lower_expr(&inner);
                        } else {
                            bound_channel = self.lower_expr(&inner);
                        }
                    }
                }
            }
            let mut left = left?;
            if saw_assign {
                let Some(mut bound) = bound_channel else {
                    self.fail(&arm, "select 绑定臂缺少 = 右侧的通道表达式");
                    return None;
                };
                let HirExprKind::Variable(binding) = take_expr_kind(&mut left) else {
                    self.fail(&arm, "select 绑定臂的左侧必须是绑定名");
                    return None;
                };
                let HirExprKind::MethodCall {
                    receiver,
                    method,
                    args,
                    named_args,
                } = take_expr_kind(&mut bound)
                else {
                    self.fail(&arm, "select 绑定臂的右侧必须是 channel.recv()");
                    return None;
                };
                if method != "recv" || !args.is_empty() || !named_args.is_empty() {
                    self.fail(&arm, "select 绑定臂只能接收 channel.recv()");
                    return None;
                }
                arms.push(HirSelectArm::Recv {
                    binding: Some(binding),
                    channel: receiver,
                    body: Box::new(self.block(arm_offset, body_stmts)),
                });
                continue;
            }
            let kind = match take_expr_kind(&mut left) {
                HirExprKind::Variable(name) if name == "default" => HirSelectArm::Default {
                    body: Box::new(self.block(arm_offset, body_stmts)),
                },
                HirExprKind::Call {
                    callee,
                    args,
                    named_args,
                } => {
                    let HirCallee::Name(name) = callee else {
                        self.fail(&arm, "无法识别的 select 臂条件");
                        return None;
                    };
                    if name != "timeout" || args.len() != 1 || !named_args.is_empty() {
                        self.fail(&arm, "无法识别的 select 臂条件（只接受 timeout(ms) 调用）");
                        return None;
                    }
                    let mut args = args;
                    let ms = args.remove(0);
                    HirSelectArm::Timeout {
                        ms: Box::new(ms),
                        body: Box::new(self.block(arm_offset, body_stmts)),
                    }
                }
                HirExprKind::MethodCall {
                    receiver,
                    method,
                    args,
                    named_args,
                } => {
                    let body = Box::new(self.block(arm_offset, body_stmts));
                    if method == "recv" && args.is_empty() && named_args.is_empty() {
                        HirSelectArm::Recv {
                            binding: None,
                            channel: receiver,
                            body,
                        }
                    } else if method == "send" && args.len() == 1 && named_args.is_empty() {
                        let mut args = args;
                        HirSelectArm::Send {
                            channel: receiver,
                            value: Box::new(args.remove(0)),
                            body,
                        }
                    } else {
                        self.fail(
                            &arm,
                            "无法识别的 select 臂条件（只接受 channel.recv() / channel.send(v)）",
                        );
                        return None;
                    }
                }
                _ => {
                    self.fail(
                        &arm,
                        "无法识别的 select 臂条件（只接受 recv / send / timeout / default）",
                    );
                    return None;
                }
            };
            arms.push(kind);
        }
        Some(self.stmt_node(offset, HirStmtKind::Select { arms }))
    }

    /// `effect Name(Hint, ...): Hint` → `HirStmtKind::EffectSig`。
    ///
    /// 形参表是 `TypeList`，其中每个 `TypeRef` 是一项提示类型；结果类型是 `:`
    /// 之后的直接 `TypeRef`。省略结果类型时保留 `None`（与 旧前端 的
    /// 「缺省 = 结果多态」一致），不填 `Any` 假类型。
    pub(super) fn lower_effect_sig(&mut self, node: &SyntaxNode) -> Option<HirStmt> {
        let offset = node.text_range().0;
        // `effect` 本身也是 Ident：名字必须跳过关键字位。
        let name = self.declared_name(node, "effect");
        if name.is_empty() {
            self.fail(node, "effect 声明缺少名字");
            return None;
        }
        let mut params: Vec<TypeHint> = Vec::new();
        let mut result: Option<TypeHint> = None;
        for element in node.children() {
            let SyntaxElement::Node(child) = element else {
                continue;
            };
            match child.kind() {
                SyntaxKind::TypeList => {
                    for item in child.children() {
                        let SyntaxElement::Node(item) = item else {
                            continue;
                        };
                        if item.kind() == SyntaxKind::TypeRef {
                            params.push(self.lower_type(&item));
                        }
                    }
                }
                SyntaxKind::TypeRef => {
                    result = self.lower_type_opt(&child);
                }
                _ => {}
            }
        }
        Some(self.stmt_node(
            offset,
            HirStmtKind::EffectSig {
                name,
                params,
                result,
            },
        ))
    }

    /// 宏形参表 → 形参名列表（顺序与源码一致）。
    ///
    /// 宏形参只有名字（与 `旧前端::emit_macro_def_w` 一致的严格声明位），
    /// 因此这里不读类型注解；空名字按翻译失败上报。
    pub(super) fn lower_macro_params(&mut self, node: &SyntaxNode) -> Option<Vec<String>> {
        let mut params: Vec<String> = Vec::new();
        for list in param_lists(node) {
            for element in list.children() {
                let SyntaxElement::Node(param) = element else {
                    continue;
                };
                if param.kind() != SyntaxKind::Param {
                    continue;
                }
                let name = self.first_ident(&param).unwrap_or_default();
                if name.is_empty() {
                    self.fail(&param, "macro 形参缺少名字");
                    return None;
                }
                params.push(name);
            }
        }
        Some(params)
    }

    /// kernel 形参表 → `KernelParam` 列表（名字 + 参数种类）。
    ///
    /// 参数种类从形参的 `TypeRef` 结构子树读出，映射与
    /// `旧前端::parse_kernel_param_type` 同一份：标量 `f32/f64/i32`，
    /// 缓冲区 `buf<dtype>` / `tensor<dtype, ...>`。无法归类的类型按翻译失败
    /// 上报，不猜一个默认种类。
    pub(super) fn lower_kernel_params(&mut self, node: &SyntaxNode) -> Option<Vec<KernelParam>> {
        let mut params: Vec<KernelParam> = Vec::new();
        for list in param_lists(node) {
            for element in list.children() {
                let SyntaxElement::Node(param) = element else {
                    continue;
                };
                if param.kind() != SyntaxKind::Param {
                    continue;
                }
                let name = self.first_ident(&param).unwrap_or_default();
                if name.is_empty() {
                    self.fail(&param, "kernel 形参缺少名字");
                    return None;
                }
                let Some(type_ref) = self.type_refs(&param).into_iter().next() else {
                    self.fail(&param, &format!("kernel 形参 {name} 缺少类型注解"));
                    return None;
                };
                let Some(ty) = kernel_param_type(&type_ref) else {
                    self.fail(
                        &param,
                        &format!(
                            "不支持的 kernel 形参类型: {}: {}",
                            name,
                            path_text(&type_ref)
                        ),
                    );
                    return None;
                };
                params.push(KernelParam { name, ty });
            }
        }
        Some(params)
    }

    /// kernel 体内的 `shared name: [dtype; len]` 声明 → KernelSharedArray 列表。
    ///
    /// shared 声明只在内核体语句位置合法（CST 侧 stmt_list_with(shared_decls)
    /// 已经保证这一点）；这里按源码顺序收集直接子节点，并做与 旧前端 相同的
    /// 重名检查：不得与形参或其他 shared 数组同名。无法解析的 [dtype; len] 按
    /// 翻译失败上报，不猜一个默认 dtype / 长度。
    pub(super) fn lower_kernel_shared(
        &mut self,
        node: &SyntaxNode,
        params: &[KernelParam],
    ) -> Option<Vec<KernelSharedArray>> {
        let mut shared: Vec<KernelSharedArray> = Vec::new();
        for element in node.children() {
            let SyntaxElement::Node(decl) = element else {
                continue;
            };
            if decl.kind() != SyntaxKind::KernelSharedDecl {
                continue;
            }
            let Some(name) = shared_decl_name(&decl) else {
                self.fail(&decl, "shared 声明缺少数组名");
                return None;
            };
            if params.iter().any(|param| param.name == name)
                || shared.iter().any(|array| array.name == name)
            {
                self.fail(&decl, &format!("kernel 内重复的 shared 数组: {name}"));
                return None;
            }
            let Some(type_ref) = self.direct_child(&decl, SyntaxKind::TypeRef) else {
                self.fail(&decl, &format!("shared 数组 {name} 缺少类型注解"));
                return None;
            };
            let Some((elem_ty, len)) = kernel_shared_type(&type_ref) else {
                self.fail(
                    &decl,
                    &format!(
                        "shared 数组 {name} 的类型必须是 [dtype; len]（dtype 为 f32/f64/i32，len 为 1..=65536）"
                    ),
                );
                return None;
            };
            shared.push(KernelSharedArray { name, elem_ty, len });
        }
        Some(shared)
    }

    /// 签名 `!` 之后的 effect row 注解 → Option<EffectRow>。
    ///
    /// 返回三层：None 表示注解结点存在但语法不合法（已记翻译错误）；
    /// Some(None) 表示签名没有 `!` 注解；Some(Some(row)) 是注解语义。
    /// 语义与 旧前端::parse_effect_row_annotation 同一份：
    /// - `! pure` / `! {}` → EffectRow::Empty；
    /// - `! io, async` / `! {io, async}` → 标签按源码顺序挂成 Cons 链（同名去重）；
    /// - `! ..r` / `! {io, ..r}` → 行变量收尾，标签排在它前面。
    pub(super) fn lower_effect_row_annotation(
        &mut self,
        node: &SyntaxNode,
    ) -> Option<Option<EffectRow>> {
        let Some(spec) = self.direct_child(node, SyntaxKind::EffectRowSpec) else {
            return Some(None);
        };
        let tokens = significant_tokens(&spec);
        if tokens.is_empty() {
            self.fail(&spec, "effect row 注解缺少标签或行变量");
            return None;
        }
        let braced = tokens[0].kind() == SyntaxKind::LBrace;
        let mut index = usize::from(braced);
        // `! {}` 是显式的空行。
        if braced && tokens.len() == 2 && tokens[1].kind() == SyntaxKind::RBrace {
            return Some(Some(EffectRow::Empty));
        }
        let mut labels: Vec<String> = Vec::new();
        let mut tail: Option<String> = None;
        let mut closed = !braced;
        // 条目之间必须由逗号分隔（与 旧前端 同一份文法）；空条目与缺逗号
        // 都按翻译失败上报，不把两个相邻标识符读成两个标签。
        let mut expect_item = true;
        while index < tokens.len() {
            let token = &tokens[index];
            match token.kind() {
                SyntaxKind::RBrace => {
                    if !braced {
                        self.fail(&spec, "非花括号形式的 effect row 不允许 '}'");
                        return None;
                    }
                    closed = true;
                    index += 1;
                    if index != tokens.len() {
                        self.fail(&spec, "effect row 注解在 '}' 之后还有内容");
                        return None;
                    }
                    break;
                }
                SyntaxKind::Comma => {
                    if expect_item {
                        self.fail(&spec, "effect row 注解里有空条目");
                        return None;
                    }
                    expect_item = true;
                    index += 1;
                }
                SyntaxKind::DotDot | SyntaxKind::DotDotDot => {
                    if !expect_item {
                        self.fail(&spec, "effect row 标签之间缺少逗号");
                        return None;
                    }
                    let Some(var) = tokens.get(index + 1) else {
                        self.fail(&spec, "effect row 的 '..' 行变量缺少名字");
                        return None;
                    };
                    if var.kind() != SyntaxKind::Ident {
                        self.fail(&spec, &format!("effect row 行变量名不合法: {}", var.text()));
                        return None;
                    }
                    if tail.is_some() {
                        self.fail(&spec, "effect row 只能有一个行变量");
                        return None;
                    }
                    tail = Some(var.text().to_string());
                    expect_item = false;
                    index += 2;
                    // 行变量必须是最后一项（旧前端 在同一位置直接 break）。
                    if let Some(rest) = tokens.get(index) {
                        if !braced || rest.kind() != SyntaxKind::RBrace {
                            self.fail(&spec, "effect row 的 '..' 行变量必须是最后一项");
                            return None;
                        }
                    }
                }
                SyntaxKind::Ident => {
                    if !expect_item {
                        self.fail(&spec, "effect row 标签之间缺少逗号");
                        return None;
                    }
                    let label = token.text();
                    if label == "pure" {
                        let rest = &tokens[index + 1..];
                        let only_close =
                            braced && rest.len() == 1 && rest[0].kind() == SyntaxKind::RBrace;
                        if !labels.is_empty() || tail.is_some() || !(rest.is_empty() || only_close)
                        {
                            self.fail(&spec, "pure 不能与其他 effect 标签同时出现");
                            return None;
                        }
                        return Some(Some(EffectRow::Empty));
                    }
                    if !labels.iter().any(|seen| seen == label) {
                        labels.push(label.to_string());
                    }
                    expect_item = false;
                    index += 1;
                }
                other => {
                    self.fail(&spec, &format!("无法识别的 effect row 片段: {:?}", other));
                    return None;
                }
            }
        }
        if !closed {
            self.fail(&spec, "effect row 注解缺少 '}'");
            return None;
        }
        if labels.is_empty() && tail.is_none() {
            self.fail(&spec, "effect row 注解缺少标签或行变量");
            return None;
        }
        if !braced && expect_item {
            self.fail(&spec, "effect row 注解不能以逗号结尾");
            return None;
        }
        Some(Some(effect_row_from_parts(labels, tail)))
    }

    /// `object[index] = value` → HirStmtKind::IndexAssign。
    ///
    /// CST 形状是 IndexAssign[Expr(下标链), '=', Expr(右值)]：左值是普通表达式
    /// 链（a.b[i][j] 也是合法低形），因此先按表达式 lowering，再把链顶的
    /// Index 拆成 object / index 两半。非下标目标的形状按翻译失败上报。
    pub(super) fn lower_index_assign(&mut self, node: &SyntaxNode) -> Option<HirStmt> {
        let offset = node.text_range().0;
        let mut exprs: Vec<SyntaxNode> = Vec::new();
        for element in node.children() {
            if let SyntaxElement::Node(child) = element {
                if is_expr_kind(child.kind()) {
                    exprs.push((*child).clone());
                }
            }
        }
        let mut exprs = exprs.into_iter();
        let Some(lhs) = exprs.next() else {
            self.fail(node, "下标赋值缺少目标");
            return None;
        };
        let Some(rhs) = exprs.next() else {
            self.fail(node, "下标赋值缺少右值");
            return None;
        };
        let mut target = self.lower_expr(&lhs)?;
        let value = self.lower_expr(&rhs)?;
        let kind = std::mem::replace(&mut target.kind, HirExprKind::Variable(String::new()));
        match kind {
            HirExprKind::Index { object, index } => Some(self.stmt_node(
                offset,
                HirStmtKind::IndexAssign {
                    object: *object,
                    index: *index,
                    value,
                },
            )),
            _ => {
                self.fail(node, "下标赋值的目标必须是下标访问");
                None
            }
        }
    }
}

/// BlockStmt 的 worker 名：关键字 token 之后的第一个直属 Ident token。
pub(super) fn worker_name(node: &SyntaxNode) -> Option<String> {
    let mut seen_keyword = false;
    for element in node.children() {
        let SyntaxElement::Token(token) = element else {
            continue;
        };
        if token.kind() != SyntaxKind::Ident {
            continue;
        }
        if !seen_keyword {
            if token.text() == "worker" {
                seen_keyword = true;
                continue;
            }
            return None;
        }
        return Some(token.text().to_string());
    }
    None
}

/// 节点直属的形参表（`ParamList` 子节点，按源码顺序）。
pub(super) fn param_lists(node: &SyntaxNode) -> Vec<SyntaxNode> {
    let mut lists = Vec::new();
    for element in node.children() {
        if let SyntaxElement::Node(child) = element {
            if child.kind() == SyntaxKind::ParamList {
                lists.push((*child).clone());
            }
        }
    }
    lists
}

/// 从 kernel 形参的类型结构子树读出参数种类。
///
/// 与 `旧前端::parse_kernel_param_type` 同一份映射：标量名直接对应；
/// `buf<dtype>` / `tensor<dtype, ...>` 取泛型实参里的第一个标识符作为元素类型。
/// `tensor` 不带泛型实参时按 `buf<f32>` 处理（与旧解析器一致），其余一律不猜。
pub(super) fn kernel_param_type(type_ref: &SyntaxNode) -> Option<KernelParamType> {
    let base = type_ref
        .descendant_tokens()
        .into_iter()
        .find(|token| token.kind() == SyntaxKind::Ident)?
        .text()
        .to_lowercase();
    let element = || {
        type_ref
            .children()
            .into_iter()
            .find_map(|element| match element {
                SyntaxElement::Node(child) if child.kind() == SyntaxKind::GenericArgs => {
                    Some((*child).clone())
                }
                _ => None,
            })
            .and_then(|args| {
                args.descendant_tokens()
                    .into_iter()
                    .find(|token| token.kind() == SyntaxKind::Ident)
                    .map(|token| token.text().to_lowercase())
            })
    };
    match base.as_str() {
        "f32" => Some(KernelParamType::F32),
        "f64" | "float" => Some(KernelParamType::F64),
        "i32" | "int" => Some(KernelParamType::I32),
        "buf" | "buffer" => kernel_buffer_param_type(&element()?),
        "tensor" => match element() {
            Some(dtype) => kernel_buffer_param_type(&dtype),
            None => Some(KernelParamType::BufF32),
        },
        _ => None,
    }
}

/// 缓冲区元素类型名 → KernelParamType 的缓冲区变体。
pub(super) fn kernel_buffer_param_type(element: &str) -> Option<KernelParamType> {
    Some(match element {
        "f32" => KernelParamType::BufF32,
        "f64" | "float" => KernelParamType::BufF64,
        "f16" => KernelParamType::BufF16,
        "bf16" => KernelParamType::BufBF16,
        "u8" => KernelParamType::BufU8,
        "i32" => KernelParamType::BufI32,
        _ => return None,
    })
}

/// KernelSharedDecl 的共享数组名：关键字 shared 之后的第一个直属标识符 token。
///
/// 只扫直属 token，不进入 TypeRef 子树：名字缺失时不能把 dtype 当成名字。
pub(super) fn shared_decl_name(decl: &SyntaxNode) -> Option<String> {
    let mut seen_keyword = false;
    for element in decl.children() {
        let SyntaxElement::Token(token) = element else {
            continue;
        };
        if token.kind() != SyntaxKind::Ident {
            continue;
        }
        if !seen_keyword && token.text() == "shared" {
            seen_keyword = true;
            continue;
        }
        return Some(token.text().to_string());
    }
    None
}

/// 从 [dtype; len] 的类型结构子树读出元素类型与长度。
///
/// 与 旧前端 的 kernel shared 语法同一份：dtype 取 f32 / f64(float) /
/// i32(int)，长度是 1..=65536 的整数字面量。类型子树必须是恰好
/// [、dtype、;、整数、] 五个 token；其余形状一律不猜。
pub(super) fn kernel_shared_type(type_ref: &SyntaxNode) -> Option<(KernelScalarType, u32)> {
    let tokens = significant_tokens(type_ref);
    if tokens.len() != 5 {
        return None;
    }
    if tokens[0].kind() != SyntaxKind::LBracket || tokens[4].kind() != SyntaxKind::RBracket {
        return None;
    }
    if tokens[2].kind() != SyntaxKind::Semicolon {
        return None;
    }
    let elem_ty = match tokens[1].kind() {
        SyntaxKind::Ident => match tokens[1].text().to_lowercase().as_str() {
            "f32" => KernelScalarType::F32,
            "f64" | "float" => KernelScalarType::F64,
            "i32" | "int" => KernelScalarType::I32,
            _ => return None,
        },
        _ => return None,
    };
    let len = match crate::hir::literal_syntax::parse_literal(
        tokens[3].kind(),
        tokens[3].text(),
        Span::new(0, 0),
    )
    .ok()?
    {
        Literal::Int(value, _) | Literal::TypedInt(value, _, _) => u32::try_from(value).ok()?,
        _ => return None,
    };
    if !(1..=65_536).contains(&len) {
        return None;
    }
    Some((elem_ty, len))
}

/// 由标签序列与可选行变量构造 effect row。
///
/// 标签按源码顺序依次挂到行尾：io, async → Cons(io, Cons(async, 尾))。
/// 有行变量时显式构 Cons：EffectRow::extend 把 Var 尾视为「已包含任意标签」
/// 而拒绝追加，那是给封闭行用的 API。
pub(super) fn effect_row_from_parts(labels: Vec<String>, tail: Option<String>) -> EffectRow {
    let mut row = match tail {
        Some(name) => EffectRow::Var(name),
        None => EffectRow::Empty,
    };
    for label in labels.into_iter().rev() {
        row = EffectRow::Cons(label, Box::new(row));
    }
    row
}

/// `import` 路径文本：引号字符串优先，否则拼接裸路径 token（标识符 / `/` / `.`）。
///
/// 与 旧前端 的 emit_import_w 同一套三种形态；`import` 关键字本身不参与路径。
pub(super) fn import_path_text(node: &SyntaxNode) -> String {
    let mut raw = String::new();
    let mut quoted: Option<String> = None;
    for token in node.descendant_tokens() {
        if token.kind().is_trivia() || token.kind() == SyntaxKind::ImportKw {
            continue;
        }
        if token.kind() == SyntaxKind::StringLit {
            quoted = Some(token.text().trim_matches('"').to_string());
            continue;
        }
        if quoted.is_none() {
            raw.push_str(token.text());
        }
    }
    quoted.unwrap_or(raw)
}

pub(super) fn export_names(stmt: &HirStmt) -> Vec<String> {
    match &stmt.kind {
        HirStmtKind::FnDef { name, .. }
        | HirStmtKind::StructDef { name, .. }
        | HirStmtKind::EnumDef { name, .. }
        | HirStmtKind::TraitDef { name, .. }
        | HirStmtKind::TypeAlias { name, .. }
        | HirStmtKind::Let { name, .. }
        // 与 旧前端::exported_names_of 同一份可导出名字集合：impl 没有可引用名字。
        | HirStmtKind::MacroDef { name, .. }
        | HirStmtKind::KernelDef { name, .. } => vec![name.clone()],
        _ => Vec::new(),
    }
}

pub(super) fn is_expr_kind(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::Expr
            | SyntaxKind::UnaryExpr
            | SyntaxKind::ParenExpr
            | SyntaxKind::PathExpr
            | SyntaxKind::CallExpr
            | SyntaxKind::ListExpr
            | SyntaxKind::DictExpr
            | SyntaxKind::IfExpr
            | SyntaxKind::MatchExpr
            | SyntaxKind::UnpackExpr
            | SyntaxKind::ClosureExpr
            | SyntaxKind::SpawnExpr
            | SyntaxKind::PerformExpr
            | SyntaxKind::HandleExpr
            | SyntaxKind::QuasiquoteExpr
    )
}
