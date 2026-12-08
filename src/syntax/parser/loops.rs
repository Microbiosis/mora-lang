//! Loop statement parsing, including compile-time label syntax.

use crate::syntax::SyntaxKind;

use super::Parser;

impl Parser<'_> {
    /// `break` / `continue` 只接受可选的 `'label` 后缀；其它表达式后缀必须可见地报错。
    pub(super) fn loop_jump_stmt(&mut self, kind: SyntaxKind) {
        let keyword = if kind == SyntaxKind::BreakStmt {
            "break"
        } else {
            "continue"
        };
        self.start(kind);
        self.bump();
        if self.at(SyntaxKind::Lifetime) {
            self.bump();
        }
        if !self.at_stmt_end() {
            let message = format!("{keyword} accepts only an optional loop label");
            self.start_with_message(SyntaxKind::ErrorNode, &message);
            while !self.at_stmt_end() {
                self.bump_all();
            }
            self.finish();
        }
        self.finish();
    }

    /// `'label:` 只能前缀 `for` / `while` / `loop`；标签 token 直属循环节点。
    pub(super) fn labeled_loop_stmt(&mut self) {
        let Some(colon) = self.next_sig_same_line(self.pos + 1) else {
            self.invalid_loop_label();
            return;
        };
        if self.kind_at(colon) != Some(SyntaxKind::Colon) {
            self.invalid_loop_label();
            return;
        }
        let Some(loop_keyword) = self.next_sig_same_line(colon + 1) else {
            self.invalid_loop_label();
            return;
        };
        let node_kind = match self.kind_at(loop_keyword) {
            Some(SyntaxKind::ForKw) => SyntaxKind::ForStmt,
            Some(SyntaxKind::LoopKw) | Some(SyntaxKind::Ident)
                if self.kind_at(loop_keyword) == Some(SyntaxKind::LoopKw)
                    || self.text_at(loop_keyword) == "while" =>
            {
                SyntaxKind::WhileStmt
            }
            _ => {
                self.invalid_loop_label();
                return;
            }
        };

        self.start(node_kind);
        self.bump(); // lifetime label
        self.eat(SyntaxKind::Colon);
        if self.kind_at(loop_keyword) == Some(SyntaxKind::LoopKw) {
            self.bump(); // loop
            self.loop_body();
        } else if node_kind == SyntaxKind::ForStmt {
            self.bump(); // for
            self.for_stmt_body();
        } else {
            self.bump(); // while
            self.while_stmt_body();
        }
        self.finish();
    }

    fn invalid_loop_label(&mut self) {
        self.start_with_message(
            SyntaxKind::ErrorNode,
            "labels may only prefix for, while, or loop statements",
        );
        while !self.at_stmt_end() {
            self.bump_all();
        }
        self.finish();
    }

    pub(super) fn for_stmt(&mut self) {
        self.start(SyntaxKind::ForStmt);
        self.bump(); // for
        self.for_stmt_body();
        self.finish();
    }

    fn for_stmt_body(&mut self) {
        // 循环变量必须是真正的标识符 token：关键字 token 落 ErrorNode，由管线按
        // 语法错误上报（关键字作声明名会产生永远引用不到的僵尸绑定）。
        if self.at(SyntaxKind::Ident) {
            self.bump();
        } else {
            self.error_node();
        }
        while !self.at_stmt_end() && !self.at(SyntaxKind::InKw) {
            self.error_node();
        }
        if self.eat(SyntaxKind::InKw) {
            self.expr(0);
            while !self.at_stmt_end() && !self.at(SyntaxKind::LBrace) {
                self.error_node();
            }
        } else {
            self.empty_error_node_with_message("expected 'in' after for-loop binding");
        }
        self.loop_body();
    }

    pub(super) fn while_stmt(&mut self) {
        self.start(SyntaxKind::WhileStmt);
        self.bump(); // while
        self.while_stmt_body();
        self.finish();
    }

    fn while_stmt_body(&mut self) {
        self.expr(0);
        self.loop_body();
    }

    /// `loop {}` 在 HIR 中降低为 `while true {}`，与 while 共用标签和目标解析。
    pub(super) fn loop_stmt(&mut self) {
        self.start(SyntaxKind::WhileStmt);
        self.bump(); // loop
        self.loop_body();
        self.finish();
    }
}
