//! CST 解析器的 token 前瞻判定。
//!
//! 这些函数只读 token 序列（`Parser::toks` / `Parser::pos`），不构造节点，
//! 用于区分「上下文关键字 vs 普通标识符」「泛型实参子句 vs 比较运算」等歧义。
//! 与主解析流程拆开是为了守住 src/syntax 的单文件行数预算（<= 2000 行）。

use crate::syntax::SyntaxKind;

impl super::Parser<'_> {
    /// `spawn` 形状的前瞻判定（对齐 旧前端 is_spawn_form）：
    ///
    /// `spawn` 在词法层只是标识符，只有后接一个表达式起点时才是上下文关键字。
    /// 后一个有效 token 若是赋值/后缀/中缀运算符或语句分隔符，`spawn` 退回普通标识符。
    pub(super) fn is_spawn_form(&self) -> bool {
        let mut idx = self.pos + 1;
        while let Some(token) = self.toks.get(idx) {
            if matches!(token.kind, SyntaxKind::Whitespace | SyntaxKind::Comment) {
                idx += 1;
            } else {
                break;
            }
        }
        let Some(token) = self.toks.get(idx) else {
            return false;
        };
        !matches!(
            token.kind,
            SyntaxKind::Assign
                | SyntaxKind::Dot
                | SyntaxKind::Comma
                | SyntaxKind::RParen
                | SyntaxKind::RBracket
                | SyntaxKind::RBrace
                | SyntaxKind::Newline
                | SyntaxKind::Plus
                | SyntaxKind::Minus
                | SyntaxKind::Star
                | SyntaxKind::StarStar
                | SyntaxKind::Slash
                | SyntaxKind::Percent
                | SyntaxKind::EqEq
                | SyntaxKind::NotEq
                | SyntaxKind::Greater
                | SyntaxKind::Less
                | SyntaxKind::GreaterEq
                | SyntaxKind::LessEq
                | SyntaxKind::Arrow
                | SyntaxKind::FatArrow
                | SyntaxKind::Colon
        )
    }

    /// `select` 形式的前瞻判定（对齐 旧前端 的 is_select_form）。
    ///
    /// `select` 在词法层只是标识符：只有后面（可跨换行）紧跟 `{`、标识符
    /// （arms 的 `case` 绑定 / `default`）或 `(` 时才是 select 构造，
    /// 否则退回普通标识符或普通调用。
    pub(super) fn is_select_form(&self) -> bool {
        let mut index = self.pos + 1;
        while let Some(SyntaxKind::Whitespace | SyntaxKind::Comment | SyntaxKind::Newline) =
            self.kind_at(index)
        {
            index += 1;
        }
        matches!(
            self.kind_at(index),
            Some(SyntaxKind::LBrace | SyntaxKind::Ident | SyntaxKind::LParen)
        )
    }

    /// `no_grad` 形式的前瞻判定（对齐 旧前端 is_no_grad_form）：
    /// 后面（跳过同一行的空白/注释）紧跟换行、`do` 或 `{` 才是块构造，
    /// 否则 `no_grad` 仍是普通标识符。
    pub(super) fn is_no_grad_form(&self) -> bool {
        let mut index = self.pos + 1;
        while let Some(SyntaxKind::Whitespace | SyntaxKind::Comment) = self.kind_at(index) {
            index += 1;
        }
        matches!(
            self.kind_at(index),
            Some(SyntaxKind::Newline | SyntaxKind::DoKw | SyntaxKind::LBrace)
        )
    }

    /// 当前位置之前的最后一个显著 token 是否是名字（标识符 / self）。
    ///
    /// 泛型实参子句 `Name<A, B>` 只允许出现在名字之后；其它位置的 `<` 一律是
    /// 比较运算符。
    pub(super) fn previous_significant_is_name(&self) -> bool {
        let mut index = self.pos;
        while index > 0 {
            index -= 1;
            let Some(token) = self.toks.get(index) else {
                return false;
            };
            if token.kind.is_trivia() {
                continue;
            }
            return matches!(token.kind, SyntaxKind::Ident | SyntaxKind::SelfKw);
        }
        false
    }

    /// 当前位置的 `<` 是否是泛型实参子句：配对到 `>`（或 `>>`）之后紧跟 `(` 或 `::`。
    ///
    /// 只做 token 前瞻，不构造节点；配平过程不跨换行与 `end`（声明头不会跨行）。
    pub(super) fn at_generic_call_form(&self) -> bool {
        let mut index = self.pos;
        let mut depth = 0i32;
        loop {
            let Some(kind) = self.kind_at(index) else {
                return false;
            };
            match kind {
                SyntaxKind::Less => depth += 1,
                SyntaxKind::Greater => {
                    depth -= 1;
                    if depth <= 0 {
                        index += 1;
                        break;
                    }
                }
                SyntaxKind::Shr => {
                    // 嵌套 list<list<int>> 的收尾：一个 >> token 关闭两层。
                    depth -= 2;
                    if depth <= 0 {
                        index += 1;
                        break;
                    }
                }
                SyntaxKind::Newline | SyntaxKind::EndKw => return false,
                _ => {}
            }
            index += 1;
        }
        if depth > 0 {
            return false;
        }
        while let Some(SyntaxKind::Whitespace | SyntaxKind::Comment) = self.kind_at(index) {
            index += 1;
        }
        matches!(
            self.kind_at(index),
            Some(SyntaxKind::LParen | SyntaxKind::ColonColon)
        )
    }

    /// `effect Name(` 形式的前瞻判定（对齐 旧前端 的 `effect` 守卫）。
    ///
    /// `effect` 在词法层只是标识符：只有后面紧跟「标识符 + 左括号」时才是
    /// 上下文关键字，否则退回普通标识符（`effect = 1` / `effect(x)`）。
    pub(super) fn is_effect_form(&self) -> bool {
        let Some(name) = self.next_sig_same_line(self.pos + 1) else {
            return false;
        };
        if self.kind_at(name) != Some(SyntaxKind::Ident) {
            return false;
        }
        let Some(paren) = self.next_sig_same_line(name + 1) else {
            return false;
        };
        self.kind_at(paren) == Some(SyntaxKind::LParen)
    }

    /// `trait Name` 形式的前瞻判定（对齐 旧前端 is_trait_form）。
    pub(super) fn is_trait_decl_form(&self) -> bool {
        self.next_sig_same_line(self.pos + 1)
            .is_some_and(|index| self.kind_at(index) == Some(SyntaxKind::Ident))
    }

    /// `kernel Name(` 形式的前瞻判定（对齐 旧前端 is_kernel_form）。
    pub(super) fn is_kernel_decl_form(&self) -> bool {
        let Some(name) = self.next_sig_same_line(self.pos + 1) else {
            return false;
        };
        if self.kind_at(name) != Some(SyntaxKind::Ident) {
            return false;
        }
        let Some(paren) = self.next_sig_same_line(name + 1) else {
            return false;
        };
        self.kind_at(paren) == Some(SyntaxKind::LParen)
    }

    /// `shared name:` 形式的前瞻判定（对齐 旧前端 的 is_shared_decl）：
    /// `shared` 后紧跟一个标识符、再紧跟冒号才是共享内存声明；否则
    /// `shared` 仍按普通标识符参与表达式语句。
    pub(super) fn is_shared_decl_form(&self) -> bool {
        let Some(name) = self.next_sig_same_line(self.pos + 1) else {
            return false;
        };
        if self.kind_at(name) != Some(SyntaxKind::Ident) {
            return false;
        }
        let Some(colon) = self.next_sig_same_line(name + 1) else {
            return false;
        };
        self.kind_at(colon) == Some(SyntaxKind::Colon)
    }

    /// 从 `idx` 起跳过空白与注释（不跨换行）后的下一个有效 token 下标。
    ///
    /// 换行是语句分隔符：跨过换行的前瞻会把下一条语句误当成同一个声明。
    pub(super) fn next_sig_same_line(&self, idx: usize) -> Option<usize> {
        let mut i = idx;
        while let Some(token) = self.toks.get(i) {
            match token.kind {
                SyntaxKind::Whitespace | SyntaxKind::Comment => i += 1,
                _ => return Some(i),
            }
        }
        None
    }

    /// 从当前位置起跳过 trivia/换行后的第一个有效 token 是否是 `|>`。
    pub(super) fn next_significant_is_pipe_arrow(&self) -> bool {
        let mut index = self.pos;
        while let Some(token) = self.toks.get(index) {
            if token.kind.is_trivia() {
                index += 1;
                continue;
            }
            return token.kind == SyntaxKind::PipeArrow;
        }
        false
    }

    /// ADR §5 place-assignment lookahead.
    ///
    /// The left side must start as a path and end at a local name, field name,
    /// or closed index expression. HIR lowering validates the complete place.
    pub(super) fn at_place_assignment_form(&self) -> bool {
        if self.kind_at(self.pos) != Some(SyntaxKind::Ident) {
            return false;
        }
        let mut depth = 0i32;
        let mut previous: Option<SyntaxKind> = None;
        let mut index = self.pos;
        while let Some(token) = self.toks.get(index) {
            let kind = token.kind;
            if matches!(kind, SyntaxKind::Whitespace | SyntaxKind::Comment) {
                index += 1;
                continue;
            }
            match kind {
                SyntaxKind::RBrace if depth > 0 => depth -= 1,
                SyntaxKind::Newline | SyntaxKind::EndKw | SyntaxKind::RBrace => return false,
                SyntaxKind::LParen | SyntaxKind::LBracket | SyntaxKind::LBrace => depth += 1,
                SyntaxKind::RParen | SyntaxKind::RBracket => {
                    if depth == 0 {
                        return false;
                    }
                    depth -= 1;
                }
                SyntaxKind::Assign if depth == 0 => {
                    return matches!(previous, Some(SyntaxKind::Ident | SyntaxKind::RBracket));
                }
                _ => {}
            }
            previous = Some(kind);
            index += 1;
        }
        false
    }

    /// `impl` 头部只接受声明泛型子句、trait/目标类型以及可选 `where` 子句。
    /// 未闭合的泛型交给 `generic_params` 给出更具体的缺失 `>` 诊断。
    pub(super) fn impl_header_is_valid(&self) -> bool {
        let mut index = self.skip_header_trivia(self.pos);
        if self.kind_at(index) == Some(SyntaxKind::Less) {
            let Some(next) = self.angle_group_end(index) else {
                return true;
            };
            index = self.skip_header_trivia(next);
        }
        if self.kind_at(index) != Some(SyntaxKind::Ident) {
            return false;
        }
        index = self.skip_header_trivia(index + 1);
        if self.kind_at(index) == Some(SyntaxKind::Less) {
            let Some(next) = self.angle_group_end(index) else {
                return true;
            };
            index = self.skip_header_trivia(next);
        }
        if self.kind_at(index) == Some(SyntaxKind::ForKw) {
            index = self.skip_header_trivia(index + 1);
            if self.kind_at(index) != Some(SyntaxKind::Ident) {
                return false;
            }
            index = self.skip_header_trivia(index + 1);
            if self.kind_at(index) == Some(SyntaxKind::Less) {
                let Some(next) = self.angle_group_end(index) else {
                    return true;
                };
                index = self.skip_header_trivia(next);
            }
        }
        if self.kind_at(index) == Some(SyntaxKind::Ident) && self.text_at(index) == "where" {
            return self.where_clause_is_valid(index + 1);
        }
        matches!(
            self.kind_at(index),
            None | Some(
                SyntaxKind::Newline | SyntaxKind::EndKw | SyntaxKind::RBrace | SyntaxKind::LBrace
            )
        )
    }

    fn where_clause_is_valid(&self, mut index: usize) -> bool {
        loop {
            index = self.skip_header_trivia(index);
            // Existing trait-bound predicate: `T: Bound + Other`.
            if let Some(type_end) = self.header_path_end(index) {
                let colon = self.skip_header_trivia(type_end);
                if self.kind_at(colon) == Some(SyntaxKind::Colon) {
                    index = self.skip_header_trivia(colon + 1);
                    if self.kind_at(index) == Some(SyntaxKind::Question) {
                        index = self.skip_header_trivia(index + 1);
                    }
                    let Some(mut bound_end) = self.header_path_end(index) else {
                        return false;
                    };
                    loop {
                        index = self.skip_header_trivia(bound_end);
                        if self.kind_at(index) != Some(SyntaxKind::Plus) {
                            break;
                        }
                        index = self.skip_header_trivia(index + 1);
                        let Some(next_end) = self.header_path_end(index) else {
                            return false;
                        };
                        bound_end = next_end;
                    }
                    index = self.skip_header_trivia(bound_end);
                    match self.kind_at(index) {
                        Some(SyntaxKind::Comma) => {
                            index = self.skip_header_trivia(index + 1);
                            continue;
                        }
                        None
                        | Some(
                            SyntaxKind::Newline
                            | SyntaxKind::EndKw
                            | SyntaxKind::RBrace
                            | SyntaxKind::LBrace,
                        ) => return true,
                        _ => return false,
                    }
                }
            }
            // Dimension predicate: `H % KV == 0`, `D_MODEL == H * DH`, `A <= B`, ...
            let Some((next, saw_operator)) = self.dim_predicate_end(index) else {
                return false;
            };
            if !saw_operator {
                return false;
            }
            index = self.skip_header_trivia(next);
            match self.kind_at(index) {
                Some(SyntaxKind::Comma) => index = self.skip_header_trivia(index + 1),
                None
                | Some(
                    SyntaxKind::Newline
                    | SyntaxKind::EndKw
                    | SyntaxKind::RBrace
                    | SyntaxKind::LBrace,
                ) => return true,
                _ => return false,
            }
        }
    }

    /// Scan one dimension predicate starting at `index`, stopping at a top-level comma or
    /// header terminator. Returns `(end_index, saw_operator)`.
    fn dim_predicate_end(&self, mut index: usize) -> Option<(usize, bool)> {
        let mut depth = 0i32;
        let mut saw_operator = false;
        let mut saw_operand = false;
        loop {
            let kind = self.kind_at(index)?;
            match kind {
                SyntaxKind::LParen | SyntaxKind::LBracket => {
                    depth += 1;
                    index += 1;
                }
                SyntaxKind::RParen | SyntaxKind::RBracket => {
                    if depth == 0 {
                        return None;
                    }
                    depth -= 1;
                    index += 1;
                }
                SyntaxKind::Whitespace | SyntaxKind::Comment => {
                    index += 1;
                }
                SyntaxKind::Ident | SyntaxKind::IntLit | SyntaxKind::TypedIntLit => {
                    saw_operand = true;
                    index += 1;
                }
                SyntaxKind::Plus
                | SyntaxKind::Minus
                | SyntaxKind::Star
                | SyntaxKind::Slash
                | SyntaxKind::Percent
                | SyntaxKind::EqEq
                | SyntaxKind::NotEq
                | SyntaxKind::Less
                | SyntaxKind::LessEq
                | SyntaxKind::Greater
                | SyntaxKind::GreaterEq => {
                    saw_operator = true;
                    index += 1;
                }
                SyntaxKind::Comma
                | SyntaxKind::Newline
                | SyntaxKind::EndKw
                | SyntaxKind::RBrace
                | SyntaxKind::LBrace
                    if depth == 0 =>
                {
                    return Some((index, saw_operator && saw_operand));
                }
                _ => return None,
            }
        }
    }

    fn header_path_end(&self, mut index: usize) -> Option<usize> {
        if self.kind_at(index) != Some(SyntaxKind::Ident) {
            return None;
        }
        index = self.skip_header_trivia(index + 1);
        while self.kind_at(index) == Some(SyntaxKind::ColonColon) {
            index = self.skip_header_trivia(index + 1);
            if self.kind_at(index) != Some(SyntaxKind::Ident) {
                return None;
            }
            index = self.skip_header_trivia(index + 1);
        }
        if self.kind_at(index) == Some(SyntaxKind::Less) {
            index = self.angle_group_end(index)?;
        }
        Some(index)
    }

    fn skip_header_trivia(&self, mut index: usize) -> usize {
        while matches!(
            self.kind_at(index),
            Some(SyntaxKind::Whitespace | SyntaxKind::Comment)
        ) {
            index += 1;
        }
        index
    }

    fn angle_group_end(&self, mut index: usize) -> Option<usize> {
        let mut depth = 0i32;
        loop {
            let kind = self.kind_at(index)?;
            match kind {
                SyntaxKind::Less => depth += 1,
                SyntaxKind::Greater => {
                    depth -= 1;
                    if depth <= 0 {
                        return Some(index + 1);
                    }
                }
                SyntaxKind::Shr => {
                    depth -= 2;
                    if depth <= 0 {
                        return Some(index + 1);
                    }
                }
                SyntaxKind::Newline | SyntaxKind::EndKw | SyntaxKind::RBrace => return None,
                _ => {}
            }
            index += 1;
        }
    }
}
