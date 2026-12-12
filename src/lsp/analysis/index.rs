//! Lexical symbol/reference projection built during document updates.

use std::collections::HashMap;

use crate::common::ids::SourceId;
use crate::hir::id::NodeIdRef;
use crate::hir::typed::{AnalysisSnapshot as TypeSnapshot, is_user_presentable};
use crate::hir::walk::{HirChildRef, children_of_expr, children_of_stmt};
use crate::hir::{
    HirBuiltinOp, HirCallee, HirExpr, HirExprKind, HirMatchArm, HirParam, HirPattern, HirProgram,
    HirSelectArm, HirSpawnTarget, HirStmt, HirStmtKind,
};
use crate::lsp::analysis::{AnalysisHover, AnalysisReference, AnalysisSymbol, AnalysisToken};
use crate::lsp::providers::hir_tree;
use crate::lsp::providers::position::{ByteRange, LspPositionIndex, format_type};

pub(super) struct Projection {
    pub symbols: Vec<AnalysisSymbol>,
    pub hover: Vec<AnalysisHover>,
    pub references: Vec<AnalysisReference>,
    pub folds: Vec<(usize, usize)>,
    pub semantic_tokens: Vec<AnalysisToken>,
    pub builtin_types: Vec<(String, String)>,
}

pub(super) fn project(
    program: &HirProgram,
    types: &TypeSnapshot,
    text: &str,
    source_id: SourceId,
) -> Projection {
    let mut builder = SymbolBuilder::new(types, text, source_id);
    builder.predeclare_functions(program.stmts.as_slice());
    let mut work = Vec::new();
    push_stmts(program.stmts.as_slice(), &mut work);
    while let Some(item) = work.pop() {
        builder.step(item, &mut work);
    }
    builder.finish(program)
}

struct SymbolBuilder<'a> {
    types: &'a TypeSnapshot,
    text: &'a str,
    source_id: SourceId,
    symbols: Vec<AnalysisSymbol>,
    references: Vec<AnalysisReference>,
    scopes: Vec<HashMap<String, usize>>,
    symbol_by_node: HashMap<NodeIdRef, usize>,
}

struct Declaration<'a> {
    name: &'a str,
    kind: &'static str,
    range: ByteRange,
    detail: Option<String>,
    completion_detail: Option<String>,
    node: Option<NodeIdRef>,
}

enum Work<'a> {
    Stmt(&'a HirStmt),
    Expr(&'a HirExpr),
    Block(&'a [HirStmt]),
    EnterScope,
    ExitScope,
    Declare(Declaration<'a>),
    Reference {
        name: &'a str,
        range: ByteRange,
    },
    MatchArm(&'a HirMatchArm),
    Method {
        name: &'a str,
        params: &'a [HirParam],
        body: &'a HirStmt,
        anchor: usize,
        limit: usize,
    },
}

impl<'a> SymbolBuilder<'a> {
    fn new(types: &'a TypeSnapshot, text: &'a str, source_id: SourceId) -> Self {
        Self {
            types,
            text,
            source_id,
            symbols: Vec::new(),
            references: Vec::new(),
            scopes: vec![HashMap::new()],
            symbol_by_node: HashMap::new(),
        }
    }

    fn step(&mut self, work: Work<'a>, out: &mut Vec<Work<'a>>) {
        match work {
            Work::EnterScope => self.scopes.push(HashMap::new()),
            Work::ExitScope => {
                self.scopes.pop();
            }
            Work::Declare(declaration) => {
                self.declare(declaration);
            }
            Work::Reference { name, range } => self.reference(name, range, false),
            Work::Block(stmts) => {
                self.scopes.push(HashMap::new());
                self.predeclare_functions(stmts);
                out.push(Work::ExitScope);
                push_stmts(stmts, out);
            }
            Work::Stmt(stmt) => self.stmt(stmt, out),
            Work::Expr(expr) => self.expr(expr, out),
            Work::MatchArm(arm) => {
                out.push(Work::ExitScope);
                out.push(Work::Stmt(&arm.body));
                if let Some(guard) = &arm.guard {
                    out.push(Work::Expr(guard));
                }
                for (name, range) in
                    pattern_bindings(self.text, &arm.pattern, arm.body.span.source_span.start())
                {
                    out.push(Work::Declare(Declaration {
                        name,
                        kind: "pattern",
                        range,
                        detail: None,
                        completion_detail: None,
                        node: None,
                    }));
                }
                out.push(Work::EnterScope);
            }
            Work::Method {
                name,
                params,
                body,
                anchor,
                limit,
            } => {
                let method_range = identifier_in(
                    self.text,
                    name,
                    anchor,
                    header_limit(self.text, anchor, limit),
                );
                if let Some(range) = method_range {
                    self.declare(Declaration {
                        name,
                        kind: "method",
                        range,
                        detail: None,
                        completion_detail: None,
                        node: None,
                    });
                }
                let param_anchor = method_range.map_or(anchor, |range| range.end);
                out.push(Work::ExitScope);
                out.push(Work::Stmt(body));
                push_params(
                    params,
                    param_anchor,
                    header_limit(self.text, param_anchor, body.span.source_span.start()),
                    self.text,
                    out,
                );
                out.push(Work::EnterScope);
            }
        }
    }

    fn predeclare_functions(&mut self, stmts: &'a [HirStmt]) {
        for stmt in stmts {
            let target = match &stmt.kind {
                HirStmtKind::Export { decl, .. } => decl.as_ref(),
                _ => stmt,
            };
            if let HirStmtKind::FnDef { name, .. } = &target.kind
                && !self.symbol_by_node.contains_key(&target.id())
                && let Some(range) = self.node_identifier(target, name, None)
            {
                let detail = self.binding_detail(target, name);
                let id = self.declare(Declaration {
                    name,
                    kind: "fn",
                    range,
                    detail: detail.clone(),
                    completion_detail: detail,
                    node: Some(target.id()),
                });
                self.symbol_by_node.insert(target.id(), id);
            }
        }
    }

    fn declare(&mut self, declaration: Declaration<'a>) -> usize {
        let id = self.symbols.len();
        self.symbols.push(AnalysisSymbol {
            id,
            name: declaration.name.to_string(),
            kind: declaration.kind,
            range: declaration.range,
            detail: declaration.detail,
            completion_detail: declaration.completion_detail,
        });
        self.references.push(AnalysisReference {
            symbol_id: Some(id),
            name: declaration.name.to_string(),
            range: declaration.range,
            declaration: true,
        });
        if let Some(node) = declaration.node {
            self.symbol_by_node.insert(node, id);
        }
        if declaration.kind != "method"
            && let Some(scope) = self.scopes.last_mut()
        {
            scope.insert(declaration.name.to_string(), id);
        }
        id
    }

    fn resolve(&self, name: &str) -> Option<usize> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
    }

    fn reference(&mut self, name: &'a str, range: ByteRange, declaration: bool) {
        let symbol_id = self.resolve(name);
        self.references.push(AnalysisReference {
            symbol_id,
            name: name.to_string(),
            range,
            declaration,
        });
    }

    fn binding_detail(&self, stmt: &HirStmt, name: &str) -> Option<String> {
        self.types
            .bindings()
            .iter()
            .find(|binding| {
                binding.name == name
                    && binding.line == stmt.span.span.line
                    && binding.column == stmt.span.span.column
            })
            .and_then(|binding| format_type(&binding.ty))
            .or_else(|| self.types.fn_return_type(name).and_then(format_type))
    }

    fn node_identifier(
        &self,
        node: &HirStmt,
        name: &str,
        limit: Option<usize>,
    ) -> Option<ByteRange> {
        let span = node.span.source_span;
        (span.source_id() == self.source_id)
            .then(|| identifier_in(self.text, name, span.start(), limit.unwrap_or(usize::MAX)))
            .flatten()
    }
}

impl<'a> SymbolBuilder<'a> {
    fn stmt(&mut self, stmt: &'a HirStmt, out: &mut Vec<Work<'a>>) {
        match &stmt.kind {
            HirStmtKind::Block(items) => out.push(Work::Block(items)),
            HirStmtKind::Let {
                name,
                type_hint,
                value,
                init_body,
            } => {
                if let Some(body) = init_body {
                    out.push(Work::Stmt(body));
                }
                if let Some(range) = self.node_identifier(stmt, name, None) {
                    let completion_detail = self.binding_detail(stmt, name);
                    // Explicit annotations are user-facing; only synthesized fallbacks are gated.
                    let detail = type_hint
                        .as_ref()
                        .and_then(|ty| {
                            source_annotation(self.text, range).or_else(|| {
                                is_user_presentable(ty.to_type()).then(|| ty.to_string())
                            })
                        })
                        .or_else(|| completion_detail.clone());
                    out.push(Work::Declare(Declaration {
                        name,
                        kind: "let",
                        range,
                        detail,
                        completion_detail,
                        node: Some(stmt.id()),
                    }));
                }
                if let Some(value) = value {
                    out.push(Work::Expr(value));
                }
            }
            HirStmtKind::FnDef {
                name, params, body, ..
            } => {
                if !self.symbol_by_node.contains_key(&stmt.id())
                    && let Some(range) = self.node_identifier(stmt, name, None)
                {
                    let detail = self.binding_detail(stmt, name);
                    self.declare(Declaration {
                        name,
                        kind: "fn",
                        range,
                        detail: detail.clone(),
                        completion_detail: detail,
                        node: Some(stmt.id()),
                    });
                }
                let limit = header_limit(
                    self.text,
                    stmt.span.source_span.start(),
                    body.span.source_span.start(),
                );
                let param_anchor = self
                    .symbol_by_node
                    .get(&stmt.id())
                    .and_then(|id| self.symbols.get(*id))
                    .map_or(stmt.span.source_span.start(), |symbol| symbol.range.end);
                out.push(Work::ExitScope);
                out.push(Work::Stmt(body));
                push_params(params, param_anchor, limit, self.text, out);
                out.push(Work::EnterScope);
            }
            HirStmtKind::Loop {
                var,
                iterable,
                body,
                ..
            } => {
                out.push(Work::ExitScope);
                out.push(Work::Stmt(body));
                if let Some(range) = identifier_in(
                    self.text,
                    var,
                    stmt.span.source_span.start(),
                    iterable.span.source_span.start(),
                ) {
                    out.push(Work::Declare(Declaration {
                        name: var,
                        kind: "loop",
                        range,
                        detail: None,
                        completion_detail: None,
                        node: None,
                    }));
                }
                out.push(Work::EnterScope);
                out.push(Work::Expr(iterable));
            }
            HirStmtKind::While { cond, body, .. } => {
                out.push(Work::ExitScope);
                out.push(Work::Stmt(body));
                out.push(Work::EnterScope);
                out.push(Work::Expr(cond));
            }
            HirStmtKind::Assign { target, value } => {
                out.push(Work::Expr(value));
                if let Some(range) = self.node_identifier(stmt, target, None) {
                    out.push(Work::Reference {
                        name: target,
                        range,
                    });
                }
            }
            HirStmtKind::Return(value) => {
                if let Some(value) = value {
                    out.push(Work::Expr(value));
                }
            }
            HirStmtKind::TraitDef { methods, .. } => {
                for method in methods.iter().rev() {
                    if let Some(body) = &method.default_body {
                        out.push(Work::Method {
                            name: &method.name,
                            params: &method.params,
                            body,
                            anchor: stmt.span.source_span.start(),
                            limit: body.span.source_span.start(),
                        });
                    }
                }
            }
            HirStmtKind::ImplDef { methods, .. } => {
                for method in methods.iter().rev() {
                    out.push(Work::Method {
                        name: &method.name,
                        params: &method.params,
                        body: &method.body,
                        anchor: stmt.span.source_span.start(),
                        limit: method.body.span.source_span.start(),
                    });
                }
            }
            HirStmtKind::MacroDef { name, params, body } => {
                if let Some(range) = self.node_identifier(stmt, name, None) {
                    self.declare(Declaration {
                        name,
                        kind: "macro",
                        range,
                        detail: None,
                        completion_detail: None,
                        node: Some(stmt.id()),
                    });
                }
                out.push(Work::ExitScope);
                out.push(Work::Stmt(body));
                let mut params_work = Vec::new();
                let mut cursor = stmt.span.source_span.start();
                for param in params {
                    if let Some(range) = identifier_in(
                        self.text,
                        param,
                        cursor,
                        header_limit(
                            self.text,
                            stmt.span.source_span.start(),
                            body.span.source_span.start(),
                        ),
                    ) {
                        params_work.push(Work::Declare(Declaration {
                            name: param,
                            kind: "param",
                            range,
                            detail: None,
                            completion_detail: None,
                            node: None,
                        }));
                        cursor = range.end;
                    }
                }
                out.extend(params_work.into_iter().rev());
                out.push(Work::EnterScope);
            }
            HirStmtKind::Select { arms } => {
                for arm in arms.iter().rev() {
                    match arm {
                        HirSelectArm::Recv {
                            binding,
                            channel,
                            body,
                        } => {
                            out.push(Work::ExitScope);
                            out.push(Work::Stmt(body));
                            if let Some(binding) = binding
                                && let Some(range) = identifier_in(
                                    self.text,
                                    binding,
                                    channel.span.source_span.end(),
                                    body.span.source_span.start(),
                                )
                            {
                                out.push(Work::Declare(Declaration {
                                    name: binding,
                                    kind: "select",
                                    range,
                                    detail: None,
                                    completion_detail: None,
                                    node: None,
                                }));
                            }
                            out.push(Work::EnterScope);
                            out.push(Work::Expr(channel));
                        }
                        HirSelectArm::Send {
                            channel,
                            value,
                            body,
                        } => {
                            out.push(Work::Stmt(body));
                            out.push(Work::Expr(value));
                            out.push(Work::Expr(channel));
                        }
                        HirSelectArm::Timeout { ms, body } => {
                            out.push(Work::Stmt(body));
                            out.push(Work::Expr(ms));
                        }
                        HirSelectArm::Default { body } => out.push(Work::Stmt(body)),
                    }
                }
            }
            HirStmtKind::Expr(expr) => out.push(Work::Expr(expr)),
            _ => push_stmt_children(stmt, out),
        }
    }

    fn expr(&mut self, expr: &'a HirExpr, out: &mut Vec<Work<'a>>) {
        match &expr.kind {
            HirExprKind::Variable(name) => {
                if let Some(range) = self.expr_identifier(expr, name) {
                    out.push(Work::Reference { name, range });
                }
            }
            HirExprKind::Call {
                callee,
                args,
                named_args,
            } => {
                push_exprs(named_args.iter().map(|(_, expr)| expr), out);
                push_exprs(args.iter(), out);
                match callee {
                    HirCallee::Evaluated(callee) => out.push(Work::Expr(callee)),
                    HirCallee::Name(name)
                    | HirCallee::GenericName { name, .. }
                    | HirCallee::Var(name) => {
                        if let Some(range) = self.expr_identifier(expr, name) {
                            out.push(Work::Reference { name, range });
                        }
                    }
                    HirCallee::Method(_, _) => {}
                    HirCallee::Builtin(op) => {
                        if let Some(name) = builtin_call_name(op)
                            && let Some(range) = self.expr_identifier(expr, name)
                        {
                            out.push(Work::Reference { name, range });
                        }
                    }
                }
            }
            HirExprKind::Closure { params, body, .. } => {
                out.push(Work::ExitScope);
                out.push(Work::Stmt(body));
                push_params(
                    params,
                    expr.span.source_span.start(),
                    header_limit(
                        self.text,
                        expr.span.source_span.start(),
                        body.span.source_span.start(),
                    ),
                    self.text,
                    out,
                );
                out.push(Work::EnterScope);
            }
            HirExprKind::Match { scrutinee, arms } => {
                for arm in arms.iter().rev() {
                    out.push(Work::MatchArm(arm));
                }
                out.push(Work::Expr(scrutinee));
            }
            HirExprKind::Unpack {
                bindings,
                body,
                else_branch,
            } => {
                if let Some(else_branch) = else_branch {
                    out.push(Work::Stmt(else_branch));
                }
                out.push(Work::ExitScope);
                out.push(Work::Stmt(body));
                for binding in bindings.iter().rev() {
                    if let Some(range) = identifier_in(
                        self.text,
                        &binding.var,
                        binding.scrutinee.span.source_span.end(),
                        body.span.source_span.start(),
                    ) {
                        out.push(Work::Declare(Declaration {
                            name: &binding.var,
                            kind: "unpack",
                            range,
                            detail: Some(binding.target_type.to_string()),
                            completion_detail: None,
                            node: None,
                        }));
                    }
                }
                out.push(Work::EnterScope);
                push_exprs(bindings.iter().map(|binding| &binding.scrutinee), out);
            }
            HirExprKind::Handle {
                body,
                handler,
                k_param,
                ..
            } => {
                out.push(Work::ExitScope);
                out.push(Work::Stmt(handler));
                if let Some(range) = identifier_in(
                    self.text,
                    k_param,
                    expr.span.source_span.start(),
                    handler.span.source_span.start(),
                ) {
                    out.push(Work::Declare(Declaration {
                        name: k_param,
                        kind: "param",
                        range,
                        detail: None,
                        completion_detail: None,
                        node: None,
                    }));
                }
                out.push(Work::EnterScope);
                out.push(Work::Stmt(body));
            }
            HirExprKind::Spawn { target } => {
                push_expr_children(expr, out);
                match target {
                    HirSpawnTarget::Call { callee, .. } => match callee {
                        HirCallee::Name(name)
                        | HirCallee::GenericName { name, .. }
                        | HirCallee::Var(name) => {
                            if let Some(range) = self.expr_identifier(expr, name) {
                                out.push(Work::Reference { name, range });
                            }
                        }
                        HirCallee::Evaluated(_)
                        | HirCallee::Method(_, _)
                        | HirCallee::Builtin(_) => {}
                    },
                    HirSpawnTarget::MethodCall { .. } | HirSpawnTarget::Expr(_) => {}
                }
            }
            _ => push_expr_children(expr, out),
        }
    }

    fn expr_identifier(&self, expr: &HirExpr, name: &str) -> Option<ByteRange> {
        let span = expr.span.source_span;
        if span.source_id() != self.source_id {
            return None;
        }
        let start = span.start();
        if start > self.text.len() || !self.text.is_char_boundary(start) {
            return None;
        }
        if self.text[start..].starts_with(name) {
            let end = start + name.len();
            if end <= self.text.len()
                && self.text.is_char_boundary(end)
                && !self.text[..start].chars().next_back().is_some_and(is_word)
                && !self.text[end..].chars().next().is_some_and(is_word)
            {
                return Some(ByteRange::new(start, end));
            }
        }
        identifier_near(self.text, name, start, usize::MAX)
    }
}

fn push_stmt_children<'a>(stmt: &'a HirStmt, out: &mut Vec<Work<'a>>) {
    let mut children = Vec::new();
    children_of_stmt(stmt, &mut children);
    for child in children.into_iter().rev() {
        push_children(child, out);
    }
}

fn push_expr_children<'a>(expr: &'a HirExpr, out: &mut Vec<Work<'a>>) {
    let mut children = Vec::new();
    children_of_expr(expr, &mut children);
    for child in children.into_iter().rev() {
        push_children(child, out);
    }
}

fn push_exprs<'a>(exprs: impl Iterator<Item = &'a HirExpr>, out: &mut Vec<Work<'a>>) {
    let exprs: Vec<&HirExpr> = exprs.collect();
    for expr in exprs.into_iter().rev() {
        out.push(Work::Expr(expr));
    }
}

fn push_params<'a>(
    params: &'a [HirParam],
    anchor: usize,
    limit: usize,
    text: &str,
    out: &mut Vec<Work<'a>>,
) {
    let mut sequential = Vec::new();
    let mut cursor = anchor;
    for param in params {
        if let Some(range) = identifier_in(text, &param.name, cursor, limit) {
            sequential.push(Work::Declare(Declaration {
                name: &param.name,
                kind: "param",
                range,
                detail: param.type_hint.as_ref().map(ToString::to_string),
                completion_detail: None,
                node: None,
            }));
            cursor = range.end;
        }
        if let Some(default) = &param.default {
            sequential.push(Work::Expr(default));
        }
    }
    out.extend(sequential.into_iter().rev());
}

fn push_stmts<'a>(stmts: &'a [HirStmt], out: &mut Vec<Work<'a>>) {
    for stmt in stmts.iter().rev() {
        out.push(Work::Stmt(stmt));
    }
}

fn push_children<'a>(node: HirChildRef<'a>, out: &mut Vec<Work<'a>>) {
    match node {
        HirChildRef::Stmt(stmt) => out.push(Work::Stmt(stmt)),
        HirChildRef::Expr(expr) => out.push(Work::Expr(expr)),
    }
}

fn source_annotation(text: &str, range: ByteRange) -> Option<String> {
    let rest = text.get(range.end..)?;
    let line = rest.split(['\n', '\r']).next().unwrap_or("");
    let colon = line.find(':')?;
    let annotation = line[colon + 1..]
        .split(['=', ';'])
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches('{')
        .trim();
    (!annotation.is_empty()).then(|| annotation.to_string())
}

fn header_limit(text: &str, anchor: usize, body_limit: usize) -> usize {
    let anchor = anchor.min(text.len());
    let line_end = text[anchor..]
        .find('\n')
        .map_or(text.len(), |offset| anchor + offset);
    if body_limit > anchor && body_limit <= line_end {
        body_limit
    } else {
        line_end
    }
}

fn identifier_in(text: &str, name: &str, anchor: usize, limit: usize) -> Option<ByteRange> {
    if name.is_empty() {
        return None;
    }
    let anchor = anchor.min(text.len());
    let limit = limit.clamp(anchor, text.len());
    let mut candidates = Vec::new();
    for (index, _) in text.char_indices() {
        if index < anchor || index >= limit || !text.is_char_boundary(index) {
            continue;
        }
        if !text[index..limit].starts_with(name) {
            continue;
        }
        let end = index + name.len();
        if !text.is_char_boundary(end) {
            continue;
        }
        let before = text[..index].chars().next_back();
        let after = text[end..limit].chars().next();
        if before.is_some_and(is_word) || after.is_some_and(is_word) {
            continue;
        }
        candidates.push(ByteRange::new(index, end));
    }
    candidates
        .into_iter()
        .min_by_key(|range| (range.start.abs_diff(anchor), range.start))
}

fn identifier_near(text: &str, name: &str, anchor: usize, limit: usize) -> Option<ByteRange> {
    if let Some(range) = identifier_in(text, name, anchor, limit) {
        return Some(range);
    }
    let anchor = anchor.min(text.len());
    let mut before = None;
    for (index, _) in text[..anchor].char_indices() {
        if !text[index..].starts_with(name) {
            continue;
        }
        let end = index + name.len();
        if end > anchor || !text.is_char_boundary(end) {
            continue;
        }
        if text[..index].chars().next_back().is_some_and(is_word)
            || text[end..].chars().next().is_some_and(is_word)
        {
            continue;
        }
        before = Some(ByteRange::new(index, end));
    }
    before
}

fn identifier_before(text: &str, name: &str, limit: usize) -> Option<ByteRange> {
    let limit = limit.min(text.len());
    let line_start = text[..limit].rfind('\n').map_or(0, |index| index + 1);
    identifier_in(text, name, line_start, limit).or_else(|| identifier_in(text, name, 0, limit))
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

impl<'a> SymbolBuilder<'a> {
    fn finish(self, program: &HirProgram) -> Projection {
        let positions = LspPositionIndex::new(self.text);
        let mut hover = Vec::new();
        for symbol in &self.symbols {
            hover.push(AnalysisHover {
                range: symbol.range,
                contents: hover_contents(symbol.kind, &symbol.name, symbol.detail.as_deref()),
            });
        }
        for reference in &self.references {
            let symbol = reference.symbol_id.and_then(|id| self.symbols.get(id));
            let (kind, detail) = if let Some(symbol) = symbol {
                (symbol.kind, symbol.detail.as_deref())
            } else {
                (
                    if crate::runtime::builtins::RUNTIME_BUILTIN_NAMES
                        .contains(&reference.name.as_str())
                    {
                        "builtin"
                    } else if reference.name == "random"
                        || crate::flow::is_builtin_object(&reference.name)
                    {
                        "module"
                    } else {
                        "variable"
                    },
                    None,
                )
            };
            let mut detail = detail.map(str::to_string);
            if detail.is_none() {
                let (line, column) = positions.position(reference.range.start);
                detail = self.types.type_at(line, column).and_then(format_type);
            }
            if detail.is_none()
                && let Some(ty) = hir_tree::builtin_or_module_type(&reference.name)
            {
                detail = format_type(&ty);
            }
            hover.push(AnalysisHover {
                range: reference.range,
                contents: hover_contents(kind, &reference.name, detail.as_deref()),
            });
        }
        hover.sort_by_key(|entry| (entry.range.start, entry.range.end, entry.contents.clone()));

        let mut semantic_tokens: Vec<AnalysisToken> = self
            .symbols
            .iter()
            .map(|symbol| AnalysisToken {
                line: positions.position(symbol.range.start).0,
                range: symbol.range,
                kind: if matches!(symbol.kind, "fn" | "method") {
                    1.0
                } else {
                    2.0
                },
            })
            .collect();
        for reference in &self.references {
            if reference.declaration {
                continue;
            }
            let function = reference.symbol_id.is_some_and(|id| {
                self.symbols
                    .get(id)
                    .is_some_and(|symbol| matches!(symbol.kind, "fn" | "method"))
            }) || self.text[reference.range.end..]
                .trim_start()
                .starts_with('(');
            semantic_tokens.push(AnalysisToken {
                line: positions.position(reference.range.start).0,
                range: reference.range,
                kind: if function { 1.0 } else { 2.0 },
            });
        }
        hir_tree::walk_program(
            program,
            |_| {},
            |expr| {
                if let Some((text, kind)) = literal_token(expr)
                    && let Some(range) =
                        identifier_near(self.text, &text, expr.span.source_span.start(), usize::MAX)
                {
                    semantic_tokens.push(AnalysisToken {
                        line: positions.position(range.start).0,
                        range,
                        kind,
                    });
                }
                if let HirExprKind::Call { callee, .. } = &expr.kind {
                    let name = match callee {
                        HirCallee::Name(name)
                        | HirCallee::GenericName { name, .. }
                        | HirCallee::Var(name) => Some(name.as_str()),
                        HirCallee::Builtin(op) => builtin_call_name(op),
                        HirCallee::Evaluated(_) | HirCallee::Method(_, _) => None,
                    };
                    if let Some(name) = name
                        && let Some(range) = identifier_near(
                            self.text,
                            name,
                            expr.span.source_span.start(),
                            usize::MAX,
                        )
                    {
                        semantic_tokens.push(AnalysisToken {
                            line: positions.position(range.start).0,
                            range,
                            kind: 1.0,
                        });
                    }
                }
                if let HirExprKind::MethodCall { method, .. } = &expr.kind
                    && let Some(range) = identifier_near(
                        self.text,
                        method,
                        expr.span.source_span.start(),
                        usize::MAX,
                    )
                {
                    semantic_tokens.push(AnalysisToken {
                        line: positions.position(range.start).0,
                        range,
                        kind: 1.0,
                    });
                }
            },
        );
        semantic_tokens.sort_by_key(|token| (token.line, token.range.start, token.range.end));
        semantic_tokens.dedup_by_key(|token| {
            (
                token.line,
                token.range.start,
                token.range.end,
                token.kind as u64,
            )
        });

        let builtin_types = crate::runtime::builtins::RUNTIME_BUILTIN_NAMES
            .iter()
            .filter_map(|name| {
                hir_tree::builtin_or_module_type(name)
                    .and_then(|ty| format_type(&ty))
                    .map(|detail| (name.to_string(), detail))
            })
            .collect();

        Projection {
            symbols: self.symbols,
            hover,
            references: self.references,
            folds: crate::lsp::providers::fold_ranges(program),
            semantic_tokens,
            builtin_types,
        }
    }
}

fn hover_contents(kind: &str, name: &str, detail: Option<&str>) -> String {
    let kind = match kind {
        "let" | "fn" | "method" => kind,
        _ => "variable",
    };
    format!(
        "```mora\n{} {}: {}\n```",
        kind,
        name,
        detail.unwrap_or("<inferred>")
    )
}

fn builtin_call_name(op: &HirBuiltinOp) -> Option<&'static str> {
    match op {
        HirBuiltinOp::Print => Some("print"),
        HirBuiltinOp::Assert => Some("assert"),
        HirBuiltinOp::Not => Some("not"),
        HirBuiltinOp::Neg => Some("neg"),
        HirBuiltinOp::Length => Some("len"),
    }
}

fn literal_token(expr: &HirExpr) -> Option<(String, f64)> {
    use crate::common::Literal;
    match &expr.kind {
        HirExprKind::Literal(Literal::String(value, _)) => Some((value.clone(), 3.0)),
        HirExprKind::Literal(Literal::Bytes(value, _)) => {
            Some((String::from_utf8_lossy(value).into_owned(), 3.0))
        }
        HirExprKind::Literal(Literal::Int(value, _))
        | HirExprKind::Literal(Literal::TypedInt(value, _, _)) => Some((value.to_string(), 4.0)),
        HirExprKind::Literal(Literal::Float(value, _))
        | HirExprKind::Literal(Literal::TypedFloat(value, _, _)) => Some((value.to_string(), 4.0)),
        _ => None,
    }
}

fn pattern_bindings<'a>(
    text: &str,
    pattern: &'a HirPattern,
    limit: usize,
) -> Vec<(&'a str, ByteRange)> {
    let mut out = Vec::new();
    let mut stack = vec![pattern];
    while let Some(pattern) = stack.pop() {
        match pattern {
            HirPattern::Variable(name) => {
                if let Some(range) = identifier_before(text, name, limit) {
                    out.push((name.as_str(), range));
                }
            }
            HirPattern::TypeAscription { name, pattern } => {
                if let Some(range) = identifier_before(text, name, limit) {
                    out.push((name.as_str(), range));
                }
                stack.push(pattern);
            }
            HirPattern::Tuple(patterns) => stack.extend(patterns.iter()),
            HirPattern::List { head, tail } => {
                stack.push(head);
                stack.push(tail);
            }
            HirPattern::ListVec { elements, rest } => {
                stack.extend(elements.iter());
                if let Some(rest) = rest {
                    stack.push(rest);
                }
            }
            HirPattern::Dict { required, .. } => {
                stack.extend(required.iter().map(|(_, pattern)| pattern));
            }
            HirPattern::Variant { fields, .. } => stack.extend(fields.iter()),
            HirPattern::Struct { fields, .. } => {
                stack.extend(fields.iter().map(|(_, pattern)| pattern));
            }
            HirPattern::Wildcard | HirPattern::Literal(_) => {}
        }
    }
    out
}
