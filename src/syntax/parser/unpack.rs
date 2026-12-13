//! 存在类型解包表达式 `unpack` 的容错解析与前瞻判定。
//!
//! 语法：
//! ```text
//! unpack <expr> as <ident>: <type> [, <expr> as <ident>: <type>]* in
//!   <stmts>
//! [else
//!   <stmts>]
//! end
//! ```
//! 与主解析器拆开以守住 `src/syntax/parser.rs` 的 2000 行单文件预算。

use crate::syntax::SyntaxKind;

impl super::Parser<'_> {
    /// `unpack <expr> as <ident>: <type> ... in ... end` 前瞻判定。
    ///
    /// `unpack` 是上下文关键字：只有向后扫描（尊重括号配对、不跨 `end`/`in`）
    /// 能见到顶层 `as <ident> :` 时才按存在类型解包解析，否则退回普通标识符。
    pub(super) fn is_unpack_form(&self) -> bool {
        let mut idx = self.pos + 1;
        let mut paren = 0i32;
        let mut bracket = 0i32;
        let mut brace = 0i32;
        let mut saw_first = false;
        while let Some(tok) = self.toks.get(idx) {
            if tok.kind.is_trivia() {
                idx += 1;
                continue;
            }
            if !saw_first {
                saw_first = true;
                if matches!(
                    tok.kind,
                    SyntaxKind::Assign
                        | SyntaxKind::LParen
                        | SyntaxKind::Dot
                        | SyntaxKind::Comma
                        | SyntaxKind::Colon
                        | SyntaxKind::InKw
                        | SyntaxKind::EndKw
                ) {
                    return false;
                }
            }
            match tok.kind {
                SyntaxKind::EndKw | SyntaxKind::InKw => return false,
                SyntaxKind::LParen => paren += 1,
                SyntaxKind::RParen => paren -= 1,
                SyntaxKind::LBracket => bracket += 1,
                SyntaxKind::RBracket => bracket -= 1,
                SyntaxKind::LBrace => brace += 1,
                SyntaxKind::RBrace => brace -= 1,
                SyntaxKind::AsKw if paren == 0 && bracket == 0 && brace == 0 => {
                    let mut k = idx + 1;
                    while self.toks.get(k).is_some_and(|t| t.kind.is_trivia()) {
                        k += 1;
                    }
                    if self.kind_at(k) != Some(SyntaxKind::Ident) {
                        return false;
                    }
                    k += 1;
                    while self.toks.get(k).is_some_and(|t| t.kind.is_trivia()) {
                        k += 1;
                    }
                    return self.kind_at(k) == Some(SyntaxKind::Colon);
                }
                _ => {}
            }
            idx += 1;
        }
        false
    }

    pub(super) fn unpack_expr(&mut self) {
        self.start(SyntaxKind::UnpackExpr);
        self.bump(); // unpack
        loop {
            self.flush_all();
            if self.at(SyntaxKind::InKw)
                || self.at(SyntaxKind::LBrace)
                || self.at(SyntaxKind::EndKw)
                || self.eof()
            {
                break;
            }
            let before = self.pos;
            self.unpack_binding();
            self.flush_all();
            if self.eat(SyntaxKind::Comma) {
                continue;
            }
            if self.pos == before {
                self.error_node();
            }
            break;
        }
        self.flush_all();
        if self.at(SyntaxKind::LBrace) {
            self.bump();
            self.stmt_list(&[SyntaxKind::RBrace, SyntaxKind::ElseKw]);
            if self.at(SyntaxKind::RBrace) {
                self.bump();
                if self.at(SyntaxKind::ElseKw) {
                    self.start(SyntaxKind::ElseBranch);
                    self.bump();
                    if self.at(SyntaxKind::LBrace) {
                        self.bump();
                        self.stmt_list(&[SyntaxKind::RBrace]);
                        self.eat(SyntaxKind::RBrace);
                    } else {
                        self.expr(0);
                    }
                    self.finish();
                }
            } else if self.at(SyntaxKind::ElseKw) {
                self.start(SyntaxKind::ElseBranch);
                self.bump();
                if self.at(SyntaxKind::LBrace) {
                    self.bump();
                    self.stmt_list(&[SyntaxKind::RBrace]);
                    self.eat(SyntaxKind::RBrace);
                } else {
                    self.eat(SyntaxKind::Newline);
                    self.stmt_list(&[SyntaxKind::RBrace]);
                }
                self.finish();
                self.eat(SyntaxKind::RBrace);
            }
            self.finish();
            return;
        }
        if !self.legacy_mode() {
            self.empty_error_node_with_message("expected '{' after unpack bindings");
            self.finish();
            return;
        }
        self.eat(SyntaxKind::InKw);
        self.eat(SyntaxKind::Newline);
        self.stmt_list(&[SyntaxKind::ElseKw, SyntaxKind::EndKw]);
        if self.at(SyntaxKind::ElseKw) {
            self.start(SyntaxKind::ElseBranch);
            self.bump(); // else
            self.eat(SyntaxKind::Newline);
            self.stmt_list(&[SyntaxKind::EndKw]);
            self.finish();
        }
        self.eat(SyntaxKind::EndKw);
        self.finish();
    }

    fn unpack_binding(&mut self) {
        self.start(SyntaxKind::UnpackBinding);
        let saved = self.in_unpack_head;
        self.in_unpack_head = true;
        self.expr(0);
        self.in_unpack_head = saved;
        if self.eat(SyntaxKind::AsKw) {
            if self.at(SyntaxKind::Ident) {
                self.bump();
            } else {
                self.error_node();
            }
            if self.eat(SyntaxKind::Colon) {
                self.type_ref();
            }
        }
        self.finish();
    }
}
