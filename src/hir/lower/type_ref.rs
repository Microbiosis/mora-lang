//! HIR lowering 子模块（纯移动自原 `src/hir/lower.rs`，行为不变）。
//!
//! 类型引用与声明头 lowering：类型注解、泛型子句/实参、impl/trait 头部结构。

use super::*;

impl<'a> Lower<'a> {
    pub(super) fn lower_type_opt(&mut self, node: &SyntaxNode) -> Option<TypeHint> {
        match self.parse_type_node(node) {
            Ok(ast) => Some(TypeHint::from_type(ast.into_type())),
            Err(error) => {
                self.diagnostics.push(Self::type_diagnostic(error));
                None
            }
        }
    }

    /// 必需类型位：边界失败时同时保留结构化诊断与翻译错误，避免返回带恢复值的程序。
    pub(super) fn lower_type(&mut self, node: &SyntaxNode) -> TypeHint {
        match self.parse_type_node(node) {
            Ok(ast) => TypeHint::from_type(ast.into_type()),
            Err(error) => {
                let diagnostic = Self::type_diagnostic(error);
                let span = self.span(node.offset());
                self.diagnostics.push(diagnostic.clone());
                self.errors
                    .push(HirLowerError::from_diagnostic(diagnostic, Some(span)));
                TypeHint::from_type(crate::common::types::Type::Unknown)
            }
        }
    }

    fn parse_type_node(
        &self,
        node: &SyntaxNode,
    ) -> Result<crate::hir::type_syntax::TypeAst, crate::hir::type_syntax::TypeSyntaxError> {
        // 注解里的泛型参数名按刚性类型变量解析（`T` → `TypeVar(Rigid("T"))`）。
        //
        // 已声明类型名集合暂不传入：`type_syntax` 把「已声明名字」归为 `Trait`
        // （约束位语义，与旧 旧前端 一致），而注解位置的 struct/enum 是名义类型
        // （`Concrete`）；传进来会让所有名义类型注解变成 `Trait`，与构造/字段访问得到的
        // `Concrete` 不再相等。该归类差异需要随 trait 约束语法一起迁移，不能靠这里改。
        let declared = std::collections::HashSet::new();
        let ctx = TypeCtx::new(&self.generic_params, &declared).with_effects(&self.effect_names);
        crate::hir::type_syntax::parse_type_ast_syntax(node, &ctx)
    }

    fn type_diagnostic(
        error: crate::hir::type_syntax::TypeSyntaxError,
    ) -> crate::common::diagnostic::Diagnostic {
        crate::common::diagnostic::Diagnostic::new(
            error.code,
            crate::common::diagnostic::Severity::Error,
            error.message,
            error.span,
        )
    }

    /// 直接子节点中的泛型参数子句（`task f<T>` / `struct S<T>` 的 `<T>`）。
    ///
    /// 形参表与返回类型里的泛型实参位于 `TypeRef` 子树内部，不是本节点的直接
    /// 子节点，因此这里不会误取。
    pub(super) fn generic_clause(&self, node: &SyntaxNode) -> Option<SyntaxNode> {
        self.direct_child(node, SyntaxKind::GenericArgs)
    }

    /// 按种类取一个直接子节点（不进入后代）。
    pub(super) fn direct_child(&self, node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxNode> {
        node.children()
            .into_iter()
            .find_map(|element| match element {
                SyntaxElement::Node(child) if child.kind() == kind => Some((*child).clone()),
                _ => None,
            })
    }

    /// 解析声明头的泛型参数子句：类型参数与常量参数分开返回。
    ///
    /// 与 `旧前端::parse_generic_clause_with_consts` 同一条语法：逗号分隔的条目，
    /// `const NAME: int` 记常量参数，其余记类型参数。无法解析的条目按翻译失败上报，
    /// 不猜名字（猜测会造出第二套语义）。
    pub(super) fn lower_generic_clause(&mut self, clause: &SyntaxNode) -> GenericClause {
        use crate::common::types::GenericParamKind;
        let mut parsed = GenericClause::default();
        let items = match split_generic_items(clause) {
            Ok(items) => items,
            Err(error) => {
                self.push_generic_split_diagnostic(error);
                return parsed;
            }
        };
        for item in items {
            let out = item
                .first()
                .is_some_and(|token| token.kind() == SyntaxKind::Ident && token.text() == "out");
            let body = if out { &item[1..] } else { &item[..] };
            let first_word = body
                .first()
                .filter(|token| token.kind() == SyntaxKind::Ident)
                .map(|token| token.text());
            let name = if first_word == Some("const") {
                match body
                    .iter()
                    .skip(1)
                    .find(|token| token.kind() == SyntaxKind::Ident)
                {
                    Some(token) => {
                        let name = token.text().to_string();
                        parsed.const_params.push(name.clone());
                        parsed
                            .param_kinds
                            .push((name.clone(), GenericParamKind::ConstInt));
                        name
                    }
                    None => {
                        self.fail(clause, "const 泛型参数缺少名字");
                        continue;
                    }
                }
            } else if first_word == Some("dtype")
                && let Some(token) = body
                    .iter()
                    .skip(1)
                    .find(|token| token.kind() == SyntaxKind::Ident)
            {
                let name = token.text().to_string();
                parsed.type_params.push(name.clone());
                parsed
                    .param_kinds
                    .push((name.clone(), GenericParamKind::DType));
                name
            } else if first_word == Some("device")
                && let Some(token) = body
                    .iter()
                    .skip(1)
                    .find(|token| token.kind() == SyntaxKind::Ident)
            {
                let name = token.text().to_string();
                parsed.type_params.push(name.clone());
                parsed
                    .param_kinds
                    .push((name.clone(), GenericParamKind::Device));
                name
            } else {
                match body.iter().find(|token| token.kind() == SyntaxKind::Ident) {
                    Some(token) => {
                        let name = token.text().to_string();
                        parsed.type_params.push(name.clone());
                        parsed
                            .param_kinds
                            .push((name.clone(), GenericParamKind::Type));
                        name
                    }
                    None => {
                        self.fail(clause, "泛型参数子句缺少参数名");
                        continue;
                    }
                }
            };
            if out {
                parsed.out_params.push(name);
            }
        }
        parsed
    }

    /// 把泛型实参子句（`<IN, 4, list<int>>`）解析成类型注解列表。
    ///
    /// 逐项复用类型语法解析器，并直接切取原始源码片段，
    /// 不另写一套类型名到 `Type` 的映射。
    pub(super) fn lower_generic_args(
        &mut self,
        clause: &SyntaxNode,
        generic_params: &[String],
    ) -> Vec<TypeHint> {
        let generic_params = generic_params.to_vec();
        let declared = std::collections::HashSet::new();
        let ctx = TypeCtx::new(&generic_params, &declared).with_effects(&self.effect_names);
        let items = match split_generic_items(clause) {
            Ok(items) => items,
            Err(error) => {
                self.push_generic_split_diagnostic(error);
                return Vec::new();
            }
        };
        items
            .into_iter()
            .filter_map(|item| {
                let base = item
                    .first()
                    .map(|token| token.offset() as usize)
                    .unwrap_or(clause.offset() as usize);
                let end = item
                    .last()
                    .map(|token| token.text_range().1 as usize)
                    .unwrap_or(base);
                let text = self.source[base..end].to_string();
                let tokens = item
                    .into_iter()
                    .map(|token| (token.kind(), token.text().to_string()))
                    .collect();
                match crate::hir::type_syntax::parse_type_ast_tokens(
                    tokens,
                    &ctx,
                    self.source_id,
                    base,
                    text,
                ) {
                    Ok(ast) => Some(TypeHint::from_type(ast.into_type())),
                    Err(error) => {
                        self.diagnostics
                            .push(crate::common::diagnostic::Diagnostic::new(
                                error.code,
                                crate::common::diagnostic::Severity::Error,
                                error.message,
                                error.span,
                            ));
                        None
                    }
                }
            })
            .collect()
    }

    fn push_generic_split_diagnostic(&mut self, error: GenericSplitError) {
        self.diagnostics
            .push(crate::common::diagnostic::Diagnostic::new(
                "E2001",
                crate::common::diagnostic::Severity::Error,
                error.message,
                crate::common::span::SourceSpan::new(
                    self.source_id,
                    error.start as usize,
                    error.end as usize,
                ),
            ));
    }

    /// 进入一层泛型作用域：替换外层参数（函数/结构体/枚举/方法体自有参数）。
    ///
    /// 返回进入前的参数列表，调用方在离开作用域时用它恢复。
    pub(super) fn replace_generics(&mut self, names: Vec<String>) -> Vec<String> {
        std::mem::replace(&mut self.generic_params, names)
    }

    /// 进入一层泛型作用域：外层参数 + 本层参数（impl/trait 方法继承声明头参数）。
    ///
    /// 返回进入前的参数列表，调用方在离开作用域时用它恢复。
    pub(super) fn extend_generics(&mut self, names: &[String]) -> Vec<String> {
        let saved = self.generic_params.clone();
        self.generic_params.extend(names.iter().cloned());
        saved
    }

    pub(super) fn restore_generics(&mut self, saved: Vec<String>) {
        self.generic_params = saved;
    }

    /// 签名返回类型：取 `->` 之后的**直接** TypeRef 子节点。
    ///
    /// 不能用 `type_refs().first()`：它按后代序返回，形参列表里的类型会排在最前，
    /// 于是返回类型被错设成第一个形参的类型（会让整个 HIR 签名错位）。
    pub(super) fn direct_signature_type(&self, node: &SyntaxNode) -> Option<SyntaxNode> {
        let mut seen_arrow = false;
        for element in node.children() {
            match &element {
                SyntaxElement::Token(token) => {
                    if token.kind() == SyntaxKind::Arrow {
                        seen_arrow = true;
                    }
                }
                SyntaxElement::Node(child) => {
                    if seen_arrow && child.kind() == SyntaxKind::TypeRef {
                        return Some((**child).clone());
                    }
                }
            }
        }
        None
    }

    pub(super) fn type_refs(&self, node: &SyntaxNode) -> Vec<SyntaxNode> {
        let mut out: Vec<SyntaxNode> = Vec::new();
        collect_type_refs(node, &mut out);
        out
    }

    /// 声明名：跳过开头的上下文关键字后第一个标识符。
    ///
    /// `trait` / `kernel` / `effect` 在词法层都是 `Ident`（上下文关键字），
    /// 直接取「第一个 Ident」会把关键字本身当成名字；`macro` 是 `MacroKw`，
    /// 但走同一入口可以让四类声明的取名规则一致。
    pub(super) fn declared_name(&self, node: &SyntaxNode, keyword: &str) -> String {
        let mut skipped_keyword = false;
        for token in node.descendant_tokens() {
            if token.kind() != SyntaxKind::Ident {
                continue;
            }
            if !skipped_keyword && token.text() == keyword {
                skipped_keyword = true;
                continue;
            }
            return token.text().to_string();
        }
        String::new()
    }

    pub(super) fn first_ident(&self, node: &SyntaxNode) -> Option<String> {
        node.descendant_tokens()
            .into_iter()
            .find(|token| token.kind() == SyntaxKind::Ident)
            .map(|token| token.text().to_string())
    }
}

pub(super) fn collect_type_refs(node: &SyntaxNode, out: &mut Vec<SyntaxNode>) {
    if node.kind() == SyntaxKind::TypeRef {
        out.push(node.clone());
        return;
    }
    for element in node.children() {
        if let SyntaxElement::Node(child) = element {
            collect_type_refs(&child, out);
        }
    }
}

/// 声明头的泛型参数子句解析结果。
#[derive(Debug, Default, Clone)]
pub(super) struct GenericClause {
    pub(super) type_params: Vec<String>,
    pub(super) const_params: Vec<String>,
    pub(super) out_params: Vec<String>,
    pub(super) param_kinds: Vec<(String, crate::common::types::GenericParamKind)>,
}

impl GenericClause {
    /// 全部参数名（按声明顺序），供类型注解作用域使用。
    pub(super) fn all_names(&self) -> Vec<String> {
        self.param_kinds.iter().map(|(n, _)| n.clone()).collect()
    }
}

/// 元素是否为 trivia（空白 / 换行 / 注释）。
pub(super) fn is_trivia_element(element: &SyntaxElement) -> bool {
    match element {
        SyntaxElement::Token(token) => token.kind().is_trivia(),
        SyntaxElement::Node(node) => node.kind() == SyntaxKind::Comment,
    }
}

/// 取泛型子句 `<...>` 的内部 token，并按顶层逗号切成条目。
///
/// 最外层尖括号是子句结构，不属于任何条目；条目内部的 `<` / `>` 按深度保留，
/// `>>`（`Shr`）一次关闭两层，同样按深度处理。括号组内的逗号不切分。
pub(super) fn split_generic_items(
    clause: &SyntaxNode,
) -> Result<Vec<Vec<GenericToken>>, GenericSplitError> {
    let mut tokens = Vec::new();
    for token in clause.descendant_tokens() {
        if token.kind().is_trivia() {
            continue;
        }
        let (start, end) = token.text_range();
        if token.kind() == SyntaxKind::Shr {
            tokens.push(GenericToken::new(
                SyntaxKind::Greater,
                ">",
                start,
                start + 1,
            ));
            tokens.push(GenericToken::new(SyntaxKind::Greater, ">", start + 1, end));
        } else if token.kind() == SyntaxKind::CommaComma {
            tokens.push(GenericToken::new(SyntaxKind::Comma, ",", start, start + 1));
            tokens.push(GenericToken::new(SyntaxKind::Comma, ",", start + 1, end));
        } else {
            tokens.push(GenericToken::new(token.kind(), token.text(), start, end));
        }
    }
    let (start, end) = clause.text_range();
    if tokens.len() < 2
        || tokens.first().map(|token| token.kind()) != Some(SyntaxKind::Less)
        || tokens.last().map(|token| token.kind()) != Some(SyntaxKind::Greater)
    {
        return Err(GenericSplitError {
            start,
            end,
            message: "expected a complete generic parameter list",
        });
    }
    let body = &tokens[1..tokens.len() - 1];
    if body.is_empty() {
        return Err(GenericSplitError {
            start: tokens[1].offset(),
            end: tokens[1].offset(),
            message: "generic parameter list must not be empty",
        });
    }
    let mut items: Vec<Vec<GenericToken>> = Vec::new();
    let mut current: Vec<GenericToken> = Vec::new();
    let mut angle = 0i32;
    let mut group = 0i32;
    let mut last_comma = None;
    for token in body {
        match token.kind() {
            SyntaxKind::Less => {
                angle += 1;
                current.push(token.clone());
            }
            SyntaxKind::Greater => {
                angle -= 1;
                current.push(token.clone());
            }
            SyntaxKind::LParen | SyntaxKind::LBracket | SyntaxKind::LBrace => {
                group += 1;
                current.push(token.clone());
            }
            SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::RBrace => {
                group -= 1;
                current.push(token.clone());
            }
            SyntaxKind::Comma if angle <= 0 && group <= 0 => {
                if current.is_empty() {
                    return Err(GenericSplitError {
                        start: token.offset(),
                        end: token.text_range().1,
                        message: "generic parameter list contains an empty item",
                    });
                }
                items.push(std::mem::take(&mut current));
                last_comma = Some(token.clone());
            }
            _ => current.push(token.clone()),
        }
    }
    if !current.is_empty() {
        items.push(current);
    } else if let Some(comma) = last_comma {
        return Err(GenericSplitError {
            start: comma.offset(),
            end: comma.text_range().1,
            message: "generic parameter list must not end with a comma",
        });
    }
    Ok(items)
}

#[derive(Debug)]
pub(super) struct GenericSplitError {
    pub start: u32,
    pub end: u32,
    pub message: &'static str,
}

/// 泛型条目中的逻辑 token；`>>` 拆成两个各自携带原始偏移的 `>`。
#[derive(Clone)]
pub(super) struct GenericToken {
    kind: SyntaxKind,
    text: String,
    range: (u32, u32),
}

impl GenericToken {
    fn new(kind: SyntaxKind, text: &str, start: u32, end: u32) -> Self {
        Self {
            kind,
            text: text.to_string(),
            range: (start, end),
        }
    }

    pub(super) fn kind(&self) -> SyntaxKind {
        self.kind
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn offset(&self) -> u32 {
        self.range.0
    }

    pub(super) fn text_range(&self) -> (u32, u32) {
        self.range
    }
}

/// `impl` / `trait` 头部的结构化分解结果。
#[derive(Debug, Default)]
pub(super) struct HeaderShape {
    /// 声明泛型参数子句（`impl<T>` / `trait Foo<T>` 的 `<T>`）。
    pub(super) clause: Option<SyntaxNode>,
    /// 头部出现的类型名（impl：trait 名、目标名；trait：trait 名）。
    pub(super) names: Vec<String>,
    /// trait 父链：`trait A: B, C` 的 `:` 之后的父 trait 名（按源码顺序）。
    pub(super) parents: Vec<String>,
    /// 名字后面的泛型实参子句，按出现顺序。
    pub(super) arg_groups: Vec<SyntaxNode>,
    /// impl trait 名后的泛型实参；固有 impl 为空。
    pub(super) trait_arg_group: Option<SyntaxNode>,
    /// impl 目标类型后的泛型实参。
    pub(super) target_arg_group: Option<SyntaxNode>,
    /// impl 头部是否出现 `for`。
    pub(super) saw_for: bool,
}

/// 分解 `impl` 头部：声明子句只可能出现在最前面（`impl<T> Trait<T> for Target<T>`）。
pub(super) fn impl_header_shape(header: &SyntaxNode) -> HeaderShape {
    let mut shape = HeaderShape::default();
    let mut first_element = true;
    let mut pre_for_groups = Vec::new();
    let mut post_for_groups = Vec::new();
    for element in header.children() {
        if is_trivia_element(&element) {
            continue;
        }
        match &element {
            SyntaxElement::Node(child) if child.kind() == SyntaxKind::GenericArgs => {
                if first_element {
                    shape.clause = Some((**child).clone());
                } else {
                    shape.arg_groups.push((**child).clone());
                    if shape.saw_for {
                        post_for_groups.push((**child).clone());
                    } else {
                        pre_for_groups.push((**child).clone());
                    }
                }
            }
            SyntaxElement::Token(token) => {
                // `for` 在词法层是关键字 token（ForKw），不能只按 Ident 判断。
                if token.text() == "for" {
                    shape.saw_for = true;
                } else if token.kind() == SyntaxKind::Ident {
                    shape.names.push(token.text().to_string());
                }
            }
            _ => {}
        }
        first_element = false;
    }
    if shape.saw_for {
        shape.trait_arg_group = pre_for_groups.into_iter().next();
        shape.target_arg_group = post_for_groups.into_iter().next();
    } else {
        shape.target_arg_group = pre_for_groups.into_iter().next();
    }
    shape
}

/// 分解 `trait` 头部：名字之后、`:` 之前的第一个泛型子句是声明子句；
/// `:` 之后的标识符序列（逗号分隔）是父 trait 链（对齐 旧前端 emit_trait_def_w）。
pub(super) fn trait_header_shape(header: &SyntaxNode) -> HeaderShape {
    let mut shape = HeaderShape::default();
    let mut seen_name = false;
    let mut seen_colon = false;
    for element in header.children() {
        if is_trivia_element(&element) {
            continue;
        }
        match &element {
            SyntaxElement::Token(token) => match token.kind() {
                SyntaxKind::Colon => seen_colon = true,
                SyntaxKind::Ident if !seen_name => {
                    shape.names.push(token.text().to_string());
                    seen_name = true;
                }
                SyntaxKind::Ident if seen_colon => {
                    shape.parents.push(token.text().to_string());
                }
                _ => {}
            },
            SyntaxElement::Node(child) if child.kind() == SyntaxKind::GenericArgs => {
                if seen_name && !seen_colon && shape.clause.is_none() {
                    shape.clause = Some((**child).clone());
                } else {
                    shape.arg_groups.push((**child).clone());
                }
            }
            _ => {}
        }
    }
    shape
}
