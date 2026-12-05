//! Contextual parser recovery nodes.

use crate::syntax::SyntaxKind;

impl super::Parser<'_> {
    pub(super) fn start_with_message(&mut self, kind: SyntaxKind, message: &str) {
        if self.depth > 0 {
            self.flush_ws();
        }
        self.builder.start_node_with_message(kind, message);
        self.depth += 1;
        self.node_stack.push(kind);
    }

    /// 容错落点：把当前 token 包进 ErrorNode 并前进，保证解析器总在推进。
    pub(super) fn error_node(&mut self) {
        self.flush_ws();
        if self.eof() {
            self.empty_error_node_with_message("unexpected end of source");
        } else {
            self.start(SyntaxKind::ErrorNode);
            self.bump_all();
            self.finish();
        }
    }

    pub(super) fn error_node_with_message(&mut self, message: &str) {
        self.flush_ws();
        self.start_with_message(SyntaxKind::ErrorNode, message);
        if !self.eof() {
            self.bump_all();
        }
        self.finish();
    }

    /// Records a missing required construct without consuming a block delimiter.
    pub(super) fn empty_error_node_with_message(&mut self, message: &str) {
        self.start_with_message(SyntaxKind::ErrorNode, message);
        self.finish();
    }
}
