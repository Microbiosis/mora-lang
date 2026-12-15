//! Named-function and parameter parsing.

use crate::syntax::SyntaxKind;

impl super::Parser<'_> {
    pub(super) fn fn_def(&mut self) {
        self.start(SyntaxKind::FnDef);
        self.bump(); // fn
        if self.at(SyntaxKind::Ident) {
            self.bump();
        }
        if self.at(SyntaxKind::Less) {
            self.generic_params();
        }
        if self.at(SyntaxKind::LParen) {
            self.param_list();
        }
        if self.eat(SyntaxKind::Arrow) {
            let saved = self.stop_type_at_effect_label;
            self.stop_type_at_effect_label = true;
            self.type_ref();
            self.stop_type_at_effect_label = saved;
            if self.at(SyntaxKind::Ident) && self.text_at(self.pos) != "where" {
                self.effect_row_spec();
            }
        }
        if self.at(SyntaxKind::Ident) && self.text_at(self.pos) == "where" {
            self.where_clause();
        }
        if self.at(SyntaxKind::LBrace) {
            self.brace_stmt_block();
        } else if self.legacy_mode() {
            self.eat(SyntaxKind::Newline);
            self.stmt_list(&[SyntaxKind::EndKw]);
            self.eat(SyntaxKind::EndKw);
        } else {
            self.empty_error_node_with_message("expected '{' after function signature");
        }
        self.finish();
    }

    pub(super) fn param_list(&mut self) {
        self.start(SyntaxKind::ParamList);
        self.bump(); // (
        loop {
            self.flush_all();
            match self.cur() {
                None | Some(SyntaxKind::RParen) => break,
                Some(SyntaxKind::Comma) => self.bump(),
                Some(SyntaxKind::Newline) => self.bump_all(),
                _ => {
                    self.start(SyntaxKind::Param);
                    let before = self.pos;
                    self.param();
                    if self.pos == before {
                        self.error_node_with_message("expected a parameter name or pattern");
                    }
                    self.finish();
                    self.flush_all();
                    if !self.at(SyntaxKind::Comma) && !self.at(SyntaxKind::RParen) {
                        self.error_node();
                    }
                }
            }
        }
        self.eat(SyntaxKind::RParen);
        self.finish();
    }

    pub(super) fn param(&mut self) {
        self.flush_all();
        match self.cur() {
            Some(SyntaxKind::Ident | SyntaxKind::SelfKw) => self.bump_all(),
            Some(SyntaxKind::LParen | SyntaxKind::LBracket) => self.pattern_ref(),
            _ => return,
        }
        if self.eat(SyntaxKind::Colon) {
            self.type_ref();
        }
        if self.eat(SyntaxKind::Assign) {
            self.expr(0);
        }
    }
}
