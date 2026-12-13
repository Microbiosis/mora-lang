//! Statement forms whose bodies are structural blocks.

use super::Parser;
use crate::syntax::SyntaxKind;

impl Parser<'_> {
    /// 上下文关键字块语句：`parallel` / `worker` / `defer` / `no_grad`。
    ///
    /// `worker <name> [do] … end` 的名字是 `worker` 之后的直属标识符 token，
    /// HIR `Worker.name` 直接取它。`defer` / `no_grad` 接受 `{ … }` 与迁移器
    /// 专用的历史块形态；`parallel` 在 v2 中同样要求花括号体。
    pub(super) fn block_stmt(&mut self) {
        let keyword = self.text_at(self.pos).to_string();
        self.start(SyntaxKind::BlockStmt);
        self.bump(); // 关键字
        match keyword.as_str() {
            "worker" => {
                if self.at(SyntaxKind::Ident) {
                    self.bump(); // worker 名
                }
                self.eat(SyntaxKind::DoKw);
            }
            "defer" => {
                if self.at(SyntaxKind::DoKw) {
                    self.bump();
                } else if self.at(SyntaxKind::LBrace) {
                    self.bump();
                    self.stmt_list(&[SyntaxKind::RBrace]);
                    self.eat(SyntaxKind::RBrace);
                    self.finish();
                    return;
                } else if !self.at(SyntaxKind::Newline) {
                    // 内联单语句形态：`defer stream.close()`。
                    let before = self.pos;
                    self.stmt();
                    if self.pos == before {
                        self.error_node();
                    }
                    self.finish();
                    return;
                }
            }
            "no_grad" => {
                if self.at(SyntaxKind::DoKw) {
                    self.bump();
                } else if self.at(SyntaxKind::LBrace) {
                    self.bump();
                    self.stmt_list(&[SyntaxKind::RBrace]);
                    self.eat(SyntaxKind::RBrace);
                    self.finish();
                    return;
                }
            }
            _ => {}
        }
        if self.at(SyntaxKind::LBrace) {
            self.bump();
            self.stmt_list(&[SyntaxKind::RBrace]);
            self.eat(SyntaxKind::RBrace);
            self.finish();
            return;
        }
        if self.at(SyntaxKind::LParen) {
            self.call_args();
        }
        if !self.legacy_mode() {
            self.empty_error_node_with_message("expected '{' for block body");
            self.finish();
            return;
        }
        self.eat(SyntaxKind::Newline);
        self.stmt_list(&[SyntaxKind::EndKw]);
        self.eat(SyntaxKind::EndKw);
        self.finish();
    }

    /// `transaction … [compensation …] end`：事务块（spec §9.3）。
    ///
    /// `compensation` 是上下文关键字（Ident token），编译期即可确定体与补偿的边界；
    /// 两段各自的语句都是本节点的直属子节点，由 HIR lowering 分成两个块。
    pub(super) fn transaction_stmt(&mut self) {
        self.start(SyntaxKind::TransactionStmt);
        self.bump(); // transaction
        if self.at(SyntaxKind::LBrace) {
            self.bump();
            loop {
                self.flush_ws();
                match self.cur() {
                    None | Some(SyntaxKind::RBrace) => break,
                    Some(SyntaxKind::Newline) => {
                        self.bump();
                    }
                    Some(SyntaxKind::Ident) if self.text_at(self.pos) == "compensation" => {
                        break;
                    }
                    _ => {
                        let before = self.pos;
                        self.stmt();
                        if self.pos == before {
                            self.error_node();
                        }
                    }
                }
            }
            if self.at(SyntaxKind::Ident) && self.text_at(self.pos) == "compensation" {
                self.bump();
                if self.at(SyntaxKind::LBrace) {
                    self.bump();
                    self.stmt_list(&[SyntaxKind::RBrace]);
                    self.eat(SyntaxKind::RBrace);
                    while self.at(SyntaxKind::Newline) {
                        self.bump();
                    }
                    self.eat(SyntaxKind::RBrace);
                } else {
                    self.stmt_list(&[SyntaxKind::RBrace]);
                    self.eat(SyntaxKind::RBrace);
                }
            } else {
                self.eat(SyntaxKind::RBrace);
            }
            self.finish();
            return;
        }
        if !self.legacy_mode() {
            self.empty_error_node_with_message("expected '{' after transaction");
            self.finish();
            return;
        }
        self.eat(SyntaxKind::Newline);
        loop {
            self.flush_ws();
            match self.cur() {
                None | Some(SyntaxKind::EndKw) => break,
                Some(SyntaxKind::Newline) => {
                    self.bump();
                }
                Some(SyntaxKind::Ident) if self.text_at(self.pos) == "compensation" => break,
                _ => {
                    let before = self.pos;
                    self.stmt();
                    if self.pos == before {
                        self.error_node();
                    }
                }
            }
        }
        if self.at(SyntaxKind::Ident) && self.text_at(self.pos) == "compensation" {
            self.bump(); // compensation
            self.eat(SyntaxKind::Newline);
            self.stmt_list(&[SyntaxKind::EndKw]);
        }
        self.eat(SyntaxKind::EndKw);
        self.finish();
    }

    /// `shared name: [dtype; len]`：kernel 体的工作组共享内存声明。
    pub(super) fn kernel_shared_decl(&mut self) {
        self.start(SyntaxKind::KernelSharedDecl);
        self.bump(); // shared
        if self.at(SyntaxKind::Ident) {
            self.bump();
        }
        self.eat(SyntaxKind::Colon);
        self.type_ref();
        self.finish();
    }

    /// ADR §7 effect row: comma-separated registered labels after the return type.
    pub(super) fn effect_row_spec(&mut self) {
        self.start(SyntaxKind::EffectRowSpec);
        loop {
            if self.at_stmt_end() || self.at(SyntaxKind::LBrace) || self.eof() {
                break;
            }
            if !self.at(SyntaxKind::Ident) {
                self.error_node_with_message("expected an effect row label");
                continue;
            }
            self.bump();
            if !self.eat(SyntaxKind::Comma) {
                break;
            }
            if self.at_stmt_end() || self.at(SyntaxKind::LBrace) || self.eof() {
                self.empty_error_node_with_message("expected an effect row label after ','");
                break;
            }
        }
        self.finish();
    }
}
