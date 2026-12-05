//! `@tag(...)` decorator parsing and recovery.

use crate::syntax::SyntaxKind;

impl super::Parser<'_> {
    /// 当前位置是否是 `@tag(...)` 字段/变体装饰器的起点。
    pub(super) fn at_tag_decorator(&mut self) -> bool {
        if !self.at(SyntaxKind::At) {
            return false;
        }
        self.next_sig_same_line(self.pos + 1).is_some_and(|index| {
            self.kind_at(index) == Some(SyntaxKind::Ident) && self.text_at(index) == "tag"
        })
    }

    /// 结构体字段的 `@tag(...)` 装饰器：把整段 token 收进当前 FieldDef。
    ///
    /// 语法层只保证括号配平，键值语义由 HIR lowering 解出（与 旧前端 的
    /// `parse_struct_field_tags` 同口径：键为标识符，值可省略（默认 true）。
    pub(super) fn field_tag_decorators(&mut self) {
        while self.at(SyntaxKind::At) {
            if !self.at_tag_decorator() {
                self.error_node_with_message("expected '@tag' decorator");
                continue;
            }
            self.bump(); // @
            self.bump(); // tag
            if !self.at(SyntaxKind::LParen) {
                if self.at_stmt_end() {
                    self.empty_error_node_with_message("expected '(' after '@tag' decorator");
                } else {
                    self.error_node_with_message("expected '(' after '@tag' decorator");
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
                self.empty_error_node_with_message("expected ')' to close @tag decorator");
            }
        }
    }
}
