//! `select` statement parsing, kept separate to preserve the parser file budget.

use crate::syntax::SyntaxKind;

impl super::Parser<'_> {
    /// `select`：Go 式公平多路复用语句。
    ///
    /// 臂条件必须是**结构化表达式**，而不是一段模式 token 文本：
    /// - `case binding = ch.recv() => body` → `Expr` + `=` + `Expr`；
    /// - `case ch.recv() => body` / `case ch.send(v) => body` → 单个 `Expr`；
    /// - `case timeout(ms) => body` → 单个调用 `Expr`；
    /// - `case default => body` → 单个路径 `Expr`。
    ///
    /// 臂体的两种历史形态都接受：表达式体（与 `->` / `=>` 同一行）与
    /// `do … end` 块体（对齐 旧前端 的 `emit_select_arm_body`）。
    /// 花括号形态无 `end`（`select { … }`）。
    pub(super) fn select_stmt(&mut self) {
        self.start(SyntaxKind::SelectStmt);
        self.bump(); // select
        let brace_form = self.at(SyntaxKind::LBrace);
        if brace_form {
            self.bump(); // {
        } else if self.legacy_mode() {
            self.eat(SyntaxKind::Newline);
        } else {
            self.empty_error_node_with_message("expected '{' after select");
            self.finish();
            return;
        }
        let stop = if brace_form {
            SyntaxKind::RBrace
        } else {
            SyntaxKind::EndKw
        };
        loop {
            self.flush_ws();
            match self.cur() {
                None => break,
                Some(kind) if kind == stop => break,
                Some(SyntaxKind::Newline) => self.bump(),
                Some(SyntaxKind::Comma) => self.bump(),
                _ => {
                    self.start(SyntaxKind::MatchArm);
                    let before = self.pos;
                    if self.at(SyntaxKind::Ident) && self.text_at(self.pos) == "case" {
                        self.bump(); // case
                    }
                    // 条件表达式：`v = ch.recv()` 的左部是绑定名，先按表达式读。
                    self.expr(0);
                    if self.eat(SyntaxKind::Assign) {
                        self.expr(0);
                    }
                    let mut has_arrow = false;
                    if self.eat(SyntaxKind::FatArrow) || self.eat(SyntaxKind::Arrow) {
                        has_arrow = true;
                        if self.at(SyntaxKind::LBrace) {
                            self.bump();
                            self.stmt_list(&[SyntaxKind::RBrace]);
                            self.eat(SyntaxKind::RBrace);
                        } else if self.legacy_mode() && self.at(SyntaxKind::DoKw) {
                            self.bump(); // do
                            self.eat(SyntaxKind::Newline);
                            self.stmt_list(&[SyntaxKind::EndKw]);
                            self.eat(SyntaxKind::EndKw);
                        } else {
                            self.flush_ws();
                            if self
                                .cur()
                                .is_none_or(|kind| kind == stop || kind == SyntaxKind::Newline)
                            {
                                self.empty_error_node_with_message(
                                    "expected a select arm body after '->' or '=>'",
                                );
                            } else {
                                self.expr(0);
                            }
                        }
                    }
                    if !has_arrow {
                        self.empty_error_node_with_message(
                            "expected '->' or '=>' after select arm condition",
                        );
                        while !self.at_stmt_end() && !self.at(stop) {
                            self.error_node();
                        }
                    }
                    if self.pos == before {
                        self.error_node();
                    }
                    self.finish();
                }
            }
        }
        self.eat(stop);
        self.finish();
    }
}
