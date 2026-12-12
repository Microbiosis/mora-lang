//! Field and variant `#[tag(...)]` decorator parsing and recovery.

use crate::syntax::SyntaxKind;

impl super::Parser<'_> {
    /// 当前位置是否是 `#[tag(...)]` 装饰器的起点。
    pub(super) fn at_tag_decorator(&mut self) -> bool {
        if !self.at(SyntaxKind::Hash) {
            return false;
        }
        let Some(bracket) = self.next_sig_same_line(self.pos + 1) else {
            return false;
        };
        if self.kind_at(bracket) != Some(SyntaxKind::LBracket) {
            return false;
        }
        self.next_sig_same_line(bracket + 1).is_some_and(|index| {
            self.kind_at(index) == Some(SyntaxKind::Ident) && self.text_at(index) == "tag"
        })
    }

    /// 结构体字段的 tag 装饰器：把整段 token 收进当前 FieldDef。
    pub(super) fn field_tag_decorators(&mut self) {
        while self.at(SyntaxKind::At) || self.at(SyntaxKind::Hash) {
            if self.at(SyntaxKind::At) {
                self.error_node_with_message("expected '#[tag]' decorator; '@tag' was removed");
                self.bump();
                continue;
            }
            if !self.at_tag_decorator() {
                self.error_node_with_message("expected '#[tag]' decorator");
                self.bump();
                continue;
            }
            self.bump(); // #
            self.bump(); // [
            self.bump(); // tag
            if !self.at(SyntaxKind::LParen) {
                let message = "expected '(' after '#[tag]' decorator";
                if self.at_stmt_end() {
                    self.empty_error_node_with_message(message);
                } else {
                    self.error_node_with_message(message);
                }
                continue;
            }
            let mut depth = 0i32;
            while let Some(kind) = self.cur() {
                if matches!(kind, SyntaxKind::EndKw | SyntaxKind::RBrace)
                    || (depth == 0 && kind == SyntaxKind::Newline)
                {
                    break;
                }
                self.bump();
                match kind {
                    SyntaxKind::LParen => depth += 1,
                    SyntaxKind::RParen => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if depth != 0 {
                self.empty_error_node_with_message("expected ')' to close #[tag] decorator");
            }
            if self.at(SyntaxKind::RBrace) {
                self.error_node_with_message("expected ']' to close #[tag] decorator");
            } else if !self.eat(SyntaxKind::RBracket) {
                self.empty_error_node_with_message("expected ']' to close #[tag] decorator");
            }
        }
    }
}
