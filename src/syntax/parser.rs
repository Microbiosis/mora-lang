//! 容错解析器：把无损 token 流组织成结构化绿树。
//!
//! 原则：
//! - **与编译器同源**：语句分派与运算符优先级直接对齐 `旧前端/emit.rs` 的
//!   `emit_statement_w` 与 `InfixOp::precedence`，不另造一套文法。
//! - **永不失败**：无法识别的 token 落入 `ErrorNode` 并前进，树总是完整、源码总是可达。
//! - **结构先于语义**：类型与模式解析为保留全部 token 的结构子树（`TypeRef` / `PatternRef`），
//!   语义解析留给 Stage B 的 HIR lowering。

use crate::common::ids::SourceId;

use super::green::{GreenNode, GreenNodeBuilder};
use super::kind::SyntaxKind;
use super::lexer::{LosslessLexeme, tokenize};

mod decorators;
mod lookahead;
mod recovery;
mod select;
mod unpack;

pub fn parse_into_green(src: &str) -> GreenNode {
    parse_into_green_with_source_id(SourceId::new(0), src)
}

/// Parses lossless source text and tags every green node with its source identity.
pub(crate) fn parse_into_green_with_source_id(source_id: SourceId, src: &str) -> GreenNode {
    parse(source_id, tokenize(src))
}

/// Parses the shared scanner's trivia-preserving token stream into a green tree.
pub fn parse(source_id: SourceId, toks: Vec<LosslessLexeme<'_>>) -> GreenNode {
    // 递归下降前哨：深嵌套 / 超长单行语句在进入递归之前拦下，直接返回
    // 整份源码的单个 Error token 树（to_text 仍逐字节无损）；诊断文本由
    // syntax::precheck_errors 给出，不依赖这里的 Error token。
    if super::precheck::recursion_hazard(&toks) {
        let src: String = toks.iter().map(|token| token.text).collect();
        return super::precheck::whole_source_tree(&src).with_source_id(source_id);
    }
    let mut parser = Parser {
        toks,
        pos: 0,
        depth: 0,
        in_kernel_body: false,
        node_stack: Vec::new(),
        in_struct_field_default: false,
        in_unpack_head: false,
        builder: GreenNodeBuilder::new().with_source_id(source_id),
    };
    parser.source_file();
    parser.builder.finish()
}

struct Parser<'a> {
    toks: Vec<LosslessLexeme<'a>>,
    pos: usize,
    /// 节点嵌套深度；为 0 时还没有任何根节点，trivia 无处可挂。
    depth: usize,
    /// 是否位于 GPU `kernel` 体内部：下标赋值（`buf[i] = v`）只允许在这里出现。
    in_kernel_body: bool,
    /// 正在构造的节点种类栈（start/finish 维护；语句分派据此判断是否顶层）。
    node_stack: Vec<SyntaxKind>,
    /// 正在解析结构体字段的默认值表达式：此时 `@tag(...)` 是字段元数据，
    /// 不是矩阵乘运算符（旧前端 in_struct_field_default 的同一判据）。
    in_struct_field_default: bool,
    /// 正在解析 `unpack <expr> as <ident>: <type>` 的 scrutinee 表达式：
    /// 此时 `as` 属于 unpack 绑定语法，不由后缀类型转换消费。
    in_unpack_head: bool,
    builder: GreenNodeBuilder,
}

impl<'a> Parser<'a> {
    // ── 游标 ──────────────────────────────────────────────────────────

    fn eof(&self) -> bool {
        self.pos >= self.toks.len()
    }

    fn kind_at(&self, idx: usize) -> Option<SyntaxKind> {
        self.toks.get(idx).map(|t| t.kind)
    }

    /// 从 %B%idx%B% 起跳过 trivia 后的下一个有效 token 种类。
    fn next_sig(&self, idx: usize) -> Option<SyntaxKind> {
        let mut i = idx;
        while let Some(t) = self.toks.get(i) {
            if t.kind.is_trivia() {
                i += 1;
            } else {
                return Some(t.kind);
            }
        }
        None
    }

    fn text_at(&self, idx: usize) -> &'a str {
        self.toks.get(idx).map(|token| token.text).unwrap_or("")
    }

    /// 仅跳过空白与注释；换行是语句分隔符，必须保留。
    fn flush_ws(&mut self) {
        while let Some(t) = self.toks.get(self.pos) {
            if t.kind.is_trivia() && t.kind != SyntaxKind::Newline {
                self.builder.token(t.kind, t.text.as_ref());
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    /// 括号内部：换行不参与结构，一并作为 trivia 发出。
    fn flush_all(&mut self) {
        while let Some(t) = self.toks.get(self.pos) {
            if t.kind.is_trivia() {
                self.builder.token(t.kind, t.text.as_ref());
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn cur(&mut self) -> Option<SyntaxKind> {
        self.flush_ws();
        self.kind_at(self.pos)
    }

    fn bump(&mut self) {
        self.flush_ws();
        if let Some(t) = self.toks.get(self.pos) {
            self.builder.token(t.kind, t.text.as_ref());
            self.pos += 1;
        }
    }

    fn bump_all(&mut self) {
        self.flush_all();
        self.bump_raw();
    }

    fn bump_raw(&mut self) {
        if let Some(t) = self.toks.get(self.pos) {
            self.builder.token(t.kind, t.text.as_ref());
            self.pos += 1;
        }
    }

    fn at(&mut self, kind: SyntaxKind) -> bool {
        self.cur() == Some(kind)
    }

    fn eat(&mut self, kind: SyntaxKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn start(&mut self, kind: SyntaxKind) {
        if self.depth > 0 {
            self.flush_ws();
        }
        self.builder.start_node(kind);
        self.depth += 1;
        self.node_stack.push(kind);
    }

    fn finish(&mut self) {
        self.builder.finish_node();
        self.depth -= 1;
        self.node_stack.pop();
    }

    /// 当前语句位置是否允许声明类语句：只有顶层、impl 体、trait 体里允许。
    ///
    /// 规范明确规定具名定义不能嵌套在函数/控制流块体内；判定依据是
    /// 正在构造的节点栈（不含尚未开始的当前语句节点）。
    fn declarations_allowed(&self) -> bool {
        self.node_stack.iter().all(|kind| {
            matches!(
                kind,
                SyntaxKind::SourceFile | SyntaxKind::ImplDef | SyntaxKind::TraitDef
            )
        })
    }

    fn at_stmt_end(&mut self) -> bool {
        // 花括号块的语言形态（if c { continue }、while c { break }）里，
        // 语句与块结束的 } 同行：} 同样是语句终止符，否则 continue 之后
        // 会把 } 当表达式解析成 ErrorNode，整棵块结构随之错位。
        matches!(
            self.cur(),
            None | Some(SyntaxKind::Newline) | Some(SyntaxKind::EndKw) | Some(SyntaxKind::RBrace)
        )
    }

    // ── 顶层 ──────────────────────────────────────────────────────────

    fn source_file(&mut self) {
        self.start(SyntaxKind::SourceFile);
        self.stmt_list(&[]);
        self.finish();
    }

    /// 语句列表：遇到 `stops` 中的关键字即返回（由调用方消费该关键字）。
    fn stmt_list(&mut self, stops: &[SyntaxKind]) {
        self.stmt_list_with(stops, false);
    }

    /// 语句列表内核。`shared_decls` 为真时，语句位置额外接受 kernel 体的
    /// `shared name: [dtype; len]` 声明（旧前端 只在 kernel 体内识别该形式）。
    fn stmt_list_with(&mut self, stops: &[SyntaxKind], shared_decls: bool) {
        loop {
            self.flush_ws();
            let Some(kind) = self.cur() else { break };
            if stops.contains(&kind) {
                break;
            }
            if kind == SyntaxKind::Newline {
                self.bump();
                continue;
            }
            if kind == SyntaxKind::EndKw {
                // 游离的 end：容错，不吞掉后续结构。
                self.error_node();
                continue;
            }
            if shared_decls
                && kind == SyntaxKind::Ident
                && self.text_at(self.pos) == "shared"
                && self.is_shared_decl_form()
            {
                self.kernel_shared_decl();
                continue;
            }
            let before = self.pos;
            self.stmt();
            if self.pos == before {
                self.error_node();
            }
        }
    }

    fn stmt(&mut self) {
        let Some(kind) = self.cur() else { return };
        // 具名定义只能出现在顶层 / impl 体 / trait 体（spec：不得嵌套在函数体
        // 或控制流块体内）。嵌套位置落 ErrorNode，由管线报语法错误。
        if !self.declarations_allowed()
            && matches!(
                kind,
                SyntaxKind::TaskKw
                    | SyntaxKind::StructKw
                    | SyntaxKind::EnumKw
                    | SyntaxKind::TypeKw
                    | SyntaxKind::ImportKw
                    | SyntaxKind::MacroKw
            )
        {
            self.error_node();
            return;
        }
        match kind {
            SyntaxKind::TaskKw => self.fn_def(),
            SyntaxKind::LetKw => self.let_stmt(),
            SyntaxKind::IfKw => self.if_expr(),
            SyntaxKind::ForKw => self.for_stmt(),
            SyntaxKind::MatchKw => self.match_expr(),
            SyntaxKind::ReturnKw => self.jump_stmt(SyntaxKind::ReturnStmt),
            SyntaxKind::BreakKw => self.jump_stmt(SyntaxKind::BreakStmt),
            SyntaxKind::ContinueKw => self.jump_stmt(SyntaxKind::ContinueStmt),
            SyntaxKind::TypeKw => self.type_alias(),
            SyntaxKind::EnumKw => self.enum_def(),
            SyntaxKind::StructKw => self.struct_def(),
            SyntaxKind::ImportKw => self.import_decl(),
            SyntaxKind::MacroKw => self.macro_def(),
            SyntaxKind::Ident => self.ident_led_stmt(),
            _ => self.expr_stmt(),
        }
    }

    /// 上下文关键字语句（与 旧前端 的 identifier 分派一致）。
    fn ident_led_stmt(&mut self) {
        {
            let word = self.text_at(self.pos);
            // 嵌套位置上的声明类上下文关键字（与顶层同样的前瞻守卫）落 ErrorNode。
            if !self.declarations_allowed() {
                let is_declaration = match word {
                    "export" | "impl" => true,
                    "trait" => self.is_trait_decl_form(),
                    "kernel" => self.is_kernel_decl_form(),
                    "effect" => self.is_effect_form(),
                    _ => false,
                };
                if is_declaration {
                    self.error_node();
                    return;
                }
            }
            match word {
                "while" => return self.while_stmt(),
                "export" => return self.export_decl(),
                // trait / kernel 在词法层只是标识符；带前瞻守卫（对齐 旧前端 的
                // is_trait_form / is_kernel_form），名为 trait / kernel 的变量赋值
                // 仍走普通表达式语句。
                "trait" if self.is_trait_decl_form() => return self.trait_def(),
                "impl" => return self.impl_def(),
                "kernel" if self.is_kernel_decl_form() => return self.kernel_def(),
                // effect 签名声明：`effect Name(Hint, ...): Hint`。前瞻守卫与
                // 旧前端 相同（`effect Identifier(`），不抢名为 effect 的变量或调用。
                "effect" if self.is_effect_form() => return self.effect_sig(),
                // 三个上下文关键字与表达式位置共用同一实现（见 primary）。
                // spawn 需要前瞻守卫：它也可能就是一个普通标识符。
                "spawn" if self.is_spawn_form() => return self.spawn_expr(),
                "unpack" if self.is_unpack_form() => return self.unpack_expr(),
                "select" => return self.select_stmt(),
                "parallel" | "worker" | "defer" | "no_grad" => return self.block_stmt(),
                // transaction 需要把体与 compensation 段分开，走独立实现。
                "transaction" => return self.transaction_stmt(),
                // α.8 Eval 原语 / aggregate：语句位置的两个上下文关键字（旧 parser
                // 的 emit_statement_expr_w 同样无条件分派）。表达式位置的 `eval(...)`
                // 仍是普通内建调用（primary 走 PathExpr+CallExpr）。
                "eval" => return self.eval_assert_stmt(),
                "aggregate" => return self.aggregate_stmt(),
                "assign" => return self.assign_stmt(),
                "handle" => return self.handle_expr(),
                "perform" => return self.perform_expr(),
                _ => {}
            }
        }
        self.expr_stmt();
    }

    // ── 声明 ──────────────────────────────────────────────────────────

    fn fn_def(&mut self) {
        self.start(SyntaxKind::FnDef);
        self.bump(); // task
        if self.at(SyntaxKind::Ident) {
            self.bump();
        }
        if self.at(SyntaxKind::Less) {
            self.generic_params();
        }
        if self.at(SyntaxKind::LParen) {
            self.param_list();
        }
        if self.eat(SyntaxKind::Colon) {
            self.type_ref();
        }
        if self.eat(SyntaxKind::Bang) {
            // effect row: ! pure / ! io, async / ! {io, ..r}
            self.effect_row_spec();
        }
        self.eat(SyntaxKind::Newline);
        self.stmt_list(&[SyntaxKind::EndKw]);
        self.eat(SyntaxKind::EndKw);
        self.finish();
    }

    fn param_list(&mut self) {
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

    fn param(&mut self) {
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

    fn struct_def(&mut self) {
        self.start(SyntaxKind::StructDef);
        self.bump();
        if self.at(SyntaxKind::Ident) {
            self.bump();
        }
        if self.at(SyntaxKind::Less) {
            self.generic_params();
        }
        self.eat(SyntaxKind::Newline);
        loop {
            self.flush_ws();
            match self.cur() {
                None | Some(SyntaxKind::EndKw) | Some(SyntaxKind::Newline) => {
                    if matches!(self.cur(), Some(SyntaxKind::Newline)) {
                        self.bump();
                        continue;
                    }
                    break;
                }
                _ => {
                    self.start(SyntaxKind::FieldDef);
                    if self.at(SyntaxKind::Ident) {
                        self.bump();
                    } else {
                        self.error_node_with_message(
                            "expected a struct field name or '@tag' decorator",
                        );
                        self.finish();
                        continue;
                    }
                    if self.at(SyntaxKind::Colon) {
                        self.bump();
                        self.type_ref();
                        if self.eat(SyntaxKind::Assign) {
                            // 默认值表达式里 `@tag(...)` 是字段元数据而不是矩阵乘：
                            // 置位后 infix_op 在 `@ tag (` 处终止表达式，交给下面的
                            // field_tag_decorators 消费。旧前端用同一标志位。
                            let saved_default = self.in_struct_field_default;
                            self.in_struct_field_default = true;
                            self.expr(0);
                            self.in_struct_field_default = saved_default;
                        }
                        // 字段装饰器（@tag(...)）属于本字段：整段 token 留在
                        // FieldDef 内，HIR lowering 从中解出 tags。
                        self.field_tag_decorators();
                    } else {
                        self.error_node_with_message("expected ':' after struct field name");
                    }
                    self.finish();
                }
            }
        }
        self.eat(SyntaxKind::EndKw);
        self.finish();
    }

    fn enum_def(&mut self) {
        self.start(SyntaxKind::EnumDef);
        self.bump();
        if self.at(SyntaxKind::Ident) {
            self.bump();
        }
        if self.at(SyntaxKind::Less) {
            self.generic_params();
        }
        self.eat(SyntaxKind::Newline);
        loop {
            self.flush_ws();
            match self.cur() {
                None | Some(SyntaxKind::EndKw) => break,
                Some(SyntaxKind::Newline) => {
                    self.bump();
                }
                _ => {
                    self.start(SyntaxKind::VariantDef);
                    let before = self.pos;
                    // 变体名必须是标识符；`@tag(...)` 装饰器仍是合法变体注解，
                    // 其余 token 落 ErrorNode —— 否则 `@@@` 会被静默接受成无名变体。
                    if self.at(SyntaxKind::Ident) {
                        self.bump();
                    } else if self.at_tag_decorator() {
                        self.field_tag_decorators();
                    } else {
                        self.error_node_with_message(
                            "expected an enum variant name or '@tag' decorator",
                        );
                    }
                    if self.at(SyntaxKind::LParen) {
                        self.type_group(SyntaxKind::RParen);
                    }
                    if self.pos == before {
                        self.error_node_with_message(
                            "expected an enum variant name or '@tag' decorator",
                        );
                    }
                    self.finish();
                }
            }
        }
        self.eat(SyntaxKind::EndKw);
        self.finish();
    }

    fn trait_def(&mut self) {
        self.start(SyntaxKind::TraitDef);
        self.bump(); // trait
        self.skip_header_to_block();
        loop {
            self.flush_ws();
            match self.cur() {
                None | Some(SyntaxKind::EndKw) => break,
                Some(SyntaxKind::Newline) => self.bump(),
                Some(SyntaxKind::TaskKw) | Some(SyntaxKind::FnKw) => self.trait_method(),
                _ => {
                    let before = self.pos;
                    self.stmt();
                    if self.pos == before {
                        self.error_node();
                    }
                }
            }
        }
        self.eat(SyntaxKind::EndKw);
        self.finish();
    }

    /// trait 方法：签名后若是 task/fn/end 则为声明（无默认体），与 旧前端 一致。
    fn trait_method(&mut self) {
        self.start(SyntaxKind::FnDef);
        self.bump(); // task / fn
        if self.at(SyntaxKind::Ident) {
            self.bump();
        }
        if self.at(SyntaxKind::Less) {
            self.generic_params();
        }
        if self.at(SyntaxKind::LParen) {
            self.param_list();
        }
        if self.eat(SyntaxKind::Colon) {
            self.type_ref();
        }
        if self.eat(SyntaxKind::Bang) {
            self.effect_row_spec();
        }
        while self.at(SyntaxKind::Newline) {
            self.bump();
        }
        let has_body = !matches!(
            self.cur(),
            Some(SyntaxKind::TaskKw) | Some(SyntaxKind::FnKw) | Some(SyntaxKind::EndKw) | None
        );
        if has_body {
            self.stmt_list(&[SyntaxKind::EndKw]);
            self.eat(SyntaxKind::EndKw);
        }
        self.finish();
    }

    fn impl_def(&mut self) {
        self.start(SyntaxKind::ImplDef);
        self.bump(); // impl
        if self.impl_header_is_valid() {
            self.skip_header_to_block();
        } else {
            self.start_with_message(
                SyntaxKind::ErrorNode,
                "malformed impl header: expected a type, optional 'for' type, and no trailing tokens",
            );
            while !self.at_stmt_end() {
                self.bump();
            }
            self.finish();
        }
        self.stmt_list(&[SyntaxKind::EndKw]);
        self.eat(SyntaxKind::EndKw);
        self.finish();
    }

    /// `kernel name(p: f32, x: buf<f32>, ...) ... end`。
    ///
    /// 名字与形参表按结构解析（`Param` 里的 `TypeRef` 保留参数类型），
    /// 这样 HIR lowering 才能把形参按 `KernelParam` 语义读出来；
    /// `shared` 共享内存声明属于体语句，随 `stmt_list` 落到 KernelDef 内部。
    fn kernel_def(&mut self) {
        self.start(SyntaxKind::KernelDef);
        self.bump(); // kernel
        if self.at(SyntaxKind::Ident) {
            self.bump();
        }
        if self.at(SyntaxKind::LParen) {
            self.param_list();
        }
        self.eat(SyntaxKind::Newline);
        // kernel 体允许把 `shared` 声明放在任意语句位置（旧前端 的
        // emit_kernel_def_w 在语句循环里逐个识别，不要求集中在体首）。
        // 下标赋值（`buf[i] = v`）只允许出现在 kernel 体内：普通程序里 list 等
        // 值语义容器不可变，`xs[1] = 9` 必须仍是语法错误（与 旧前端 的
        // in_kernel_body 守卫同口径）。
        let saved_in_kernel_body = self.in_kernel_body;
        self.in_kernel_body = true;
        self.stmt_list_with(&[SyntaxKind::EndKw], true);
        self.in_kernel_body = saved_in_kernel_body;
        self.eat(SyntaxKind::EndKw);
        self.finish();
    }

    /// `macro name(a, b) ... end`。
    ///
    /// 形参表同样是结构子树：宏形参只有名字（与 旧前端 一致），
    /// HIR 侧用 `ParamList` 里的 `Param` 名字填充 `MacroDef.params`。
    fn macro_def(&mut self) {
        self.start(SyntaxKind::MacroDef);
        self.bump(); // macro
        if self.at(SyntaxKind::Ident) {
            self.bump();
        }
        if self.at(SyntaxKind::LParen) {
            self.param_list();
        }
        self.eat(SyntaxKind::Newline);
        self.stmt_list(&[SyntaxKind::EndKw]);
        self.eat(SyntaxKind::EndKw);
        self.finish();
    }

    /// 声明头（`impl ... for ... where ...` 等）整体作为类型结构子树保留，直到换行为止。
    fn skip_header_to_block(&mut self) {
        self.start(SyntaxKind::TypeRef);
        while !self.at_stmt_end() {
            if self.at(SyntaxKind::LParen) {
                self.type_group(SyntaxKind::RParen);
                continue;
            }
            if self.at(SyntaxKind::Less) {
                self.generic_args();
                continue;
            }
            if self.pos >= self.toks.len() {
                break;
            }
            self.bump();
        }
        self.finish();
    }

    fn export_decl(&mut self) {
        self.start(SyntaxKind::ExportDecl);
        self.bump(); // export
        match self.cur() {
            Some(SyntaxKind::TaskKw) => {
                self.finish();
                self.fn_def();
                return;
            }
            Some(SyntaxKind::StructKw) => {
                self.finish();
                self.struct_def();
                return;
            }
            Some(SyntaxKind::EnumKw) => {
                self.finish();
                self.enum_def();
                return;
            }
            Some(SyntaxKind::TypeKw) => {
                self.finish();
                self.type_alias();
                return;
            }
            Some(SyntaxKind::LetKw) => {
                self.finish();
                self.let_stmt();
                return;
            }
            Some(SyntaxKind::MacroKw) => {
                self.finish();
                self.macro_def();
                return;
            }
            Some(SyntaxKind::Ident) if self.text_at(self.pos) == "impl" => {
                self.finish();
                self.impl_def();
                return;
            }
            // trait / kernel 在词法层是上下文关键字（Ident），export 位置无需再前瞻：
            // export 后面只可能是声明，名字不可能是独立的 trait/kernel 标识符。
            Some(SyntaxKind::Ident) if self.text_at(self.pos) == "trait" => {
                self.finish();
                self.trait_def();
                return;
            }
            Some(SyntaxKind::Ident) if self.text_at(self.pos) == "kernel" => {
                self.finish();
                self.kernel_def();
                return;
            }
            _ => {}
        }
        self.expr(0);
        self.finish();
    }

    fn type_alias(&mut self) {
        self.start(SyntaxKind::TypeAliasDef);
        self.bump(); // type
        if self.at(SyntaxKind::Ident) {
            self.bump();
        }
        if self.at(SyntaxKind::Less) {
            self.generic_params();
        }
        if self.eat(SyntaxKind::Assign) {
            self.type_ref();
        }
        self.finish();
    }

    fn import_decl(&mut self) {
        self.start(SyntaxKind::ImportDecl);
        self.bump();
        self.expr(0);
        self.finish();
    }

    // ── 语句 ──────────────────────────────────────────────────────────

    fn let_stmt(&mut self) {
        // 缺失绑定名：整行（含 let）收进**一个语句级** ErrorNode。
        // 不能产出空 PatternRef 或空名字的 LetStmt：前者会让 HIR 再报一条
        // 「不支持解构模式」，后者会让 HIR 静默接受无名字绑定 —— 两者都让
        // 同一条语法错误在 LSP 里显示成 0 条或 2 条诊断（D101 计数判据）。
        // 绑定名判定看 let 之后的同一行 token：换行是语句分隔符，不能跨。
        let binding = self
            .next_sig_same_line(self.pos + 1)
            .and_then(|index| self.kind_at(index));
        if !matches!(
            binding,
            Some(SyntaxKind::Ident | SyntaxKind::LParen | SyntaxKind::LBracket)
        ) {
            self.start(SyntaxKind::ErrorNode);
            while !self.at_stmt_end() {
                self.bump();
            }
            self.finish();
            return;
        }
        self.start(SyntaxKind::LetStmt);
        self.bump(); // let
        // 名字或解构模式。
        if self.at(SyntaxKind::Ident) {
            self.bump();
        } else {
            self.pattern_ref();
        }
        if self.eat(SyntaxKind::Colon) {
            self.type_ref();
        }
        if self.eat(SyntaxKind::Assign) {
            self.expr(0);
        }
        self.finish();
    }

    fn jump_stmt(&mut self, kind: SyntaxKind) {
        self.start(kind);
        self.bump();
        if !self.at_stmt_end() {
            self.expr(0);
        }
        self.finish();
    }

    fn for_stmt(&mut self) {
        self.start(SyntaxKind::ForStmt);
        self.bump(); // for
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
        self.finish();
    }

    fn while_stmt(&mut self) {
        self.start(SyntaxKind::WhileStmt);
        self.bump(); // while
        self.expr(0);
        self.loop_body();
        self.finish();
    }

    /// 循环体两种形态（对齐 旧前端 的 `emit_block_w`）：
    ///
    /// - `{ … }`：花括号块，**不消费 `end`**（`for i in xs { … }`）；
    /// - 换行 + 语句序列 + `end`：无括号块（`for i in xs` … `end`）。
    fn loop_body(&mut self) {
        if self.at(SyntaxKind::LBrace) {
            self.brace_stmt_block();
        } else {
            self.eat(SyntaxKind::Newline);
            self.stmt_list(&[SyntaxKind::EndKw]);
            self.eat(SyntaxKind::EndKw);
        }
    }

    /// `if` 的三种分支形态（对齐 旧前端 `emit_if_w`）：
    ///
    /// 1. `if cond then <块|单语句> [else …] end`；
    /// 2. `if cond \n … end`（无 then 的无括号块，向后兼容形态）；
    /// 3. `if cond { … } [else if … | else { … }]`（**花括号形态，无 end**）。
    ///
    /// 花括号形态此前缺失：`else` 会在 `}` 之后成为孤立 token。
    fn if_expr(&mut self) {
        self.start(SyntaxKind::IfExpr);
        self.bump(); // if
        self.expr(0);
        if self.at(SyntaxKind::LBrace) {
            // 花括号形态：then 块是直属语句，不消费 end。
            self.brace_stmt_block();
            if self.at(SyntaxKind::ElseKw) {
                self.start(SyntaxKind::ElseBranch);
                self.bump();
                if self.at(SyntaxKind::IfKw) {
                    self.if_expr();
                } else if self.at(SyntaxKind::LBrace) {
                    self.brace_stmt_block();
                } else {
                    // 非花括号 else 体：换行 + 语句块 + end（由本分支消费）。
                    self.eat(SyntaxKind::Newline);
                    self.stmt_list(&[SyntaxKind::EndKw]);
                    self.eat(SyntaxKind::EndKw);
                }
                self.finish();
            }
            self.finish();
            return;
        }
        self.eat(SyntaxKind::ThenKw);
        if self.at(SyntaxKind::LBrace) {
            self.brace_stmt_block();
        } else {
            self.stmt_list(&[SyntaxKind::ElseKw, SyntaxKind::EndKw]);
        }
        if self.at(SyntaxKind::ElseKw) {
            self.start(SyntaxKind::ElseBranch);
            self.bump();
            if self.at(SyntaxKind::IfKw) {
                self.if_expr();
            } else {
                self.eat(SyntaxKind::Newline);
                self.stmt_list(&[SyntaxKind::EndKw]);
            }
            self.finish();
        }
        self.eat(SyntaxKind::EndKw);
        self.finish();
    }

    /// 花括号语句块：`{ … }`，语句作为当前节点的直属子节点（不产生新块节点）。
    ///
    /// 供 `if` / `match` / `select` 的花括号形态复用：HIR lowering 按节点种类识别
    /// 直属语句，大括号本身只是 token。
    fn brace_stmt_block(&mut self) {
        self.eat(SyntaxKind::LBrace);
        self.stmt_list(&[SyntaxKind::RBrace]);
        self.eat(SyntaxKind::RBrace);
    }

    /// `match` 的两种 arm 形态（对齐 旧前端 `emit_match_w`）：
    ///
    /// 1. `match expr with … arm … end`；
    /// 2. `match expr { … arm … }`（**花括号形态，全部旧 fixture 使用**）。
    ///
    /// arm 形如 `pattern [when <guard>] (=>|->) <body>`；花括号形态的 arm 体是
    /// 单个表达式，`with` 形态允许换行后的语句块。
    fn match_expr(&mut self) {
        self.start(SyntaxKind::MatchExpr);
        self.bump(); // match
        self.expr(0);
        let brace_form = !self.at(SyntaxKind::WithKw);
        if brace_form {
            self.eat(SyntaxKind::LBrace);
        } else {
            self.bump(); // with
            self.eat(SyntaxKind::Newline);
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
                Some(SyntaxKind::Newline) | Some(SyntaxKind::Comma) => {
                    self.bump();
                }
                _ => {
                    self.start(SyntaxKind::MatchArm);
                    let before = self.pos;
                    self.pattern_ref_until_guard();
                    // `when <expr>` 守卫：独立节点，HIR lowering 取出作为 arm.guard。
                    if self.at(SyntaxKind::Ident) && self.text_at(self.pos) == "when" {
                        self.start(SyntaxKind::MatchGuard);
                        self.bump(); // when
                        self.expr(0);
                        self.finish();
                    }
                    let mut has_arrow = false;
                    if self.eat(SyntaxKind::FatArrow) || self.eat(SyntaxKind::Arrow) {
                        has_arrow = true;
                        if self.at(SyntaxKind::Newline) {
                            self.eat(SyntaxKind::Newline);
                            // 只有 trivia 的“空臂体”（`1 ->` 后直接 end/}）：即使
                            // 块体形态也至少要有一条语句。这里先看语句列表是否立刻
                            // 终止——不能用位置比较（blank 前后会被 flush_ws 吃掉）。
                            self.flush_ws();
                            if self.cur().is_none_or(|kind| kind == stop) {
                                self.empty_error_node_with_message(
                                    "expected a match arm body after '->' or '=>'",
                                );
                            } else {
                                self.stmt_list(&[stop]);
                            }
                        } else {
                            self.flush_ws();
                            if self.cur().is_none_or(|kind| kind == stop) {
                                self.empty_error_node_with_message(
                                    "expected a match arm body after '->' or '=>'",
                                );
                            } else {
                                self.expr(0);
                            }
                        }
                    }
                    if !has_arrow {
                        self.empty_error_node_with_message(
                            "expected '->' or '=>' after match arm pattern",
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

    /// 模式 token 收集：在箭头 / `when` 守卫 / 行尾 / 块结束处停止。
    fn pattern_ref_until_guard(&mut self) {
        self.start(SyntaxKind::PatternRef);
        let mut depth = 0i32;
        while let Some(kind) = self.cur() {
            if depth == 0 {
                if matches!(
                    kind,
                    SyntaxKind::FatArrow | SyntaxKind::Arrow | SyntaxKind::RBrace
                ) {
                    break;
                }
                if kind == SyntaxKind::Ident && self.text_at(self.pos) == "when" {
                    break;
                }
            }
            match kind {
                SyntaxKind::Newline if depth == 0 => break,
                SyntaxKind::EndKw if depth == 0 => break,
                SyntaxKind::LParen | SyntaxKind::LBracket | SyntaxKind::LBrace => {
                    depth += 1;
                    self.bump();
                }
                SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::RBrace => {
                    depth -= 1;
                    self.bump();
                    if depth < 0 {
                        break;
                    }
                }
                _ => self.bump(),
            }
        }
        self.finish();
    }

    /// 上下文关键字块语句：`parallel` / `worker` / `defer` / `no_grad`。
    ///
    /// 形态对齐 旧前端 的 emit_parallel_w / emit_worker_w / emit_defer_w /
    /// emit_no_grad_w：
    /// - `worker <name> [do] … end`：名字是 `worker` 之后的直属标识符 token，
    ///   HIR `Worker.name` 直接取它（不再落成体里的一条表达式语句）；
    /// - `defer` / `no_grad`：`… end`、`do … end`、`{ … }` 三种形态都接受；
    /// - `parallel`：只有 `… end` 形态。
    ///
    /// 花括号形态没有 `end`：语句序列直接挂在本节点下，`{` / `}` 是直属 token。
    fn block_stmt(&mut self) {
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
                    // 内联单语句形态（对齐 旧前端 `emit_defer_w` 第三种形态）：
                    // `defer stream.close()`。体就是紧随其后的一条语句，不消费 `end`。
                    // 缺少本分支时 `defer` 会把后续声明全部当成体吞到 EOF（静默截断）。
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
        if self.at(SyntaxKind::LParen) {
            self.call_args();
        }
        self.eat(SyntaxKind::Newline);
        self.stmt_list(&[SyntaxKind::EndKw]);
        self.eat(SyntaxKind::EndKw);
        self.finish();
    }

    /// `transaction … [compensation …] end`：事务块（spec §9.3）。
    ///
    /// 形状：`TransactionStmt[transaction, 体语句…, compensation, 补偿语句…, end]`。
    /// `compensation` 是上下文关键字（Ident token），编译期即可确定体与补偿的边界；
    /// 两段各自的语句都是本节点的直属子节点，由 HIR lowering 分成两个块。
    fn transaction_stmt(&mut self) {
        self.start(SyntaxKind::TransactionStmt);
        self.bump(); // transaction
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
    ///
    /// 形状：`KernelSharedDecl[shared, Ident, :, TypeRef([dtype; len])]`。
    /// dtype 与长度属于语义，由 HIR lowering 解析；这里只保留结构，
    /// 使 `shared` 不再落成 `Variable("shared")` 加一串错误节点。
    fn kernel_shared_decl(&mut self) {
        self.start(SyntaxKind::KernelSharedDecl);
        self.bump(); // shared
        if self.at(SyntaxKind::Ident) {
            self.bump();
        }
        self.eat(SyntaxKind::Colon);
        // 类型注解整体保留为 TypeRef 子树（与其余声明头同一策略）。
        self.type_ref();
        self.finish();
    }

    /// `!` 之后的显式 effect row 注解。
    ///
    /// 形状对齐 `旧前端::parse_effect_row_annotation` 的文法：
    /// - `! pure` / `! {}` → 空行（`pure` 语义）；
    /// - `! io, async` / `! {io, async}` → 标签集合；
    /// - `! ..r` / `! {io, ..r}` → 行变量收尾。
    ///
    /// 标签、`pure`、`..r` 都以 token 的形式直接留在 `EffectRowSpec` 下，
    /// 不再是普通的 `TypeRef`，HIR lowering 据此区分三者。`!` 由调用方消费；
    /// 空节点表示 `!` 之后没有任何内容，由 lowering 报翻译错误。
    fn effect_row_spec(&mut self) {
        self.start(SyntaxKind::EffectRowSpec);
        if self.at(SyntaxKind::LBrace) {
            self.bump(); // {
            self.effect_row_items(SyntaxKind::RBrace);
            self.eat(SyntaxKind::RBrace);
        } else {
            self.effect_row_items(SyntaxKind::Newline);
        }
        self.finish();
    }

    /// effect row 的条目序列：标签 / `pure` / `..r`，逗号分隔。
    ///
    /// 以 `stop`、换行或 `end` 为界；无法归类的 token 落入带上下文的
    /// ErrorNode，不让它漏回语句层或成为静默接受的无结构 token。
    fn effect_row_items(&mut self, stop: SyntaxKind) {
        loop {
            if self.cur() == Some(stop) || self.at_stmt_end() {
                break;
            }
            match self.cur() {
                None => break,
                Some(SyntaxKind::Comma) => self.bump(),
                Some(SyntaxKind::Ident) => {
                    self.bump();
                    self.eat(SyntaxKind::Comma);
                }
                Some(SyntaxKind::DotDot | SyntaxKind::DotDotDot) => {
                    self.bump();
                    if self.at(SyntaxKind::Ident) {
                        self.bump();
                    } else {
                        self.error_node_with_message("expected an effect row variable after '..'");
                    }
                    // 行变量必须是最后一项；后续 token 不能漏回语句层。
                    if self.cur() != Some(stop) && !self.at_stmt_end() {
                        self.start_with_message(
                            SyntaxKind::ErrorNode,
                            "expected a delimiter after effect row variable",
                        );
                        while self.cur() != Some(stop) && !self.at_stmt_end() {
                            self.bump();
                        }
                        self.finish();
                    }
                    break;
                }
                _ => self.error_node_with_message("expected an effect row label, 'pure', or '..r'"),
            }
        }
    }

    /// `spawn <expr>`：表达式位置的并发任务构造（语句位置走同一实现）。
    ///
    /// 目标形状对齐 `旧前端::emit_spawn_w`：
    /// - `spawn do ... end` 与 `spawn { ... }` 在旧解析器里被包成零参闭包，
    ///   这里同样合成一个 `ClosureExpr` 目标（`do` / 花括号 token 属于该闭包节点）；
    /// - 其余形式解析完整表达式，调用/方法调用由 HIR lowering 再细分为三态目标。
    fn spawn_expr(&mut self) {
        self.start(SyntaxKind::SpawnExpr);
        self.bump(); // spawn
        if self.at(SyntaxKind::DoKw) {
            self.start(SyntaxKind::Expr);
            self.start(SyntaxKind::ClosureExpr);
            self.bump(); // do
            self.eat(SyntaxKind::Newline);
            self.stmt_list(&[SyntaxKind::EndKw]);
            self.eat(SyntaxKind::EndKw);
            self.finish();
            self.finish();
        } else if self.at(SyntaxKind::LBrace) {
            self.start(SyntaxKind::Expr);
            self.start(SyntaxKind::ClosureExpr);
            self.bump(); // {
            self.stmt_list(&[SyntaxKind::RBrace]);
            self.eat(SyntaxKind::RBrace);
            self.finish();
            self.finish();
        } else {
            self.expr(0);
        }
        self.finish();
    }

    /// `perform Effect(args)`：代数效果请求（对齐 `旧前端::emit_perform_w`）。
    ///
    /// 形状：`PerformExpr[perform, PathExpr(Effect), ArgList?]`。
    /// effect 名是单个标识符；实参表可省略。
    fn perform_expr(&mut self) {
        self.start(SyntaxKind::PerformExpr);
        self.bump(); // perform
        self.start(SyntaxKind::PathExpr);
        if self.at(SyntaxKind::Ident) {
            self.bump();
        }
        self.finish();
        if self.at(SyntaxKind::LParen) {
            self.call_args();
        }
        self.finish();
    }

    /// `eval ["name"] given[, expect...]` —— α.8 Eval 断言语句。
    ///
    /// 与 `旧前端::emit_eval_w` 同形：首 token 为字符串字面量时作为断言名；
    /// `given` 与各 `expect` 是表达式；语句值 = given 的值（spec §14.2）。
    fn eval_assert_stmt(&mut self) {
        self.start(SyntaxKind::EvalAssertStmt);
        self.bump(); // eval
        if self.at(SyntaxKind::StringLit) {
            self.bump(); // 断言名（HIR 侧解出字符串值）
        }
        self.expr(0);
        while self.eat(SyntaxKind::Comma) {
            self.expr(0);
        }
        self.finish();
    }

    /// `aggregate name, value` —— 聚合贡献语句。
    ///
    /// 与 `旧前端::emit_aggregate_w` 同形：聚合器名是标识符（不求值），
    /// 逗号后是贡献值表达式；语句值 = 贡献值。
    fn aggregate_stmt(&mut self) {
        self.start(SyntaxKind::AggregateStmt);
        self.bump(); // aggregate
        if self.at(SyntaxKind::Ident) {
            self.bump(); // 聚合器名
        } else {
            self.error_node();
        }
        self.eat(SyntaxKind::Comma);
        self.expr(0);
        self.finish();
    }

    /// `handle Effect { body } { handler }`：代数效果处理器。
    ///
    /// 形状：`HandleExpr[handle, PathExpr(Effect), HandleBody, HandleHandler]`。
    /// 与 `旧前端::emit_handle_w` 一致：effect 名是单个标识符，body / handler
    /// 都是花括号包住的语句序列（不是 `end` 终止的块）。
    fn handle_expr(&mut self) {
        self.start(SyntaxKind::HandleExpr);
        self.bump(); // handle
        self.start(SyntaxKind::PathExpr);
        if self.at(SyntaxKind::Ident) {
            self.bump();
        }
        self.finish();
        if self.at(SyntaxKind::LBrace) {
            self.start(SyntaxKind::HandleBody);
            self.bump(); // {
            self.stmt_list(&[SyntaxKind::RBrace]);
            self.eat(SyntaxKind::RBrace);
            self.finish();
        }
        if self.at(SyntaxKind::LBrace) {
            self.start(SyntaxKind::HandleHandler);
            self.bump(); // {
            self.stmt_list(&[SyntaxKind::RBrace]);
            self.eat(SyntaxKind::RBrace);
            self.finish();
        }
        self.finish();
    }

    /// `effect Name(Hint, ...): Hint`：显式 effect 签名声明。
    ///
    /// 形状对齐 `旧前端::emit_effect_sig_w`：`EffectSig[effect, Ident, TypeList?, Colon?, TypeRef?]`。
    /// 形参表是纯类型列表（没有形参名），因此用 `TypeList` 承载而不是 `ParamList`；
    /// 结果类型可省略（省略即结果多态）。
    fn effect_sig(&mut self) {
        self.start(SyntaxKind::EffectSig);
        self.bump(); // effect
        if self.at(SyntaxKind::Ident) {
            self.bump();
        }
        if self.at(SyntaxKind::LParen) {
            self.type_group(SyntaxKind::RParen);
        }
        if self.eat(SyntaxKind::Colon) {
            self.type_ref();
        }
        self.finish();
    }

    /// `assign name = expr`：与 `let` 同形，但作用于已绑定变量。
    ///
    /// 左值只接受裸标识符。下标/字段目标必须落 ErrorNode，禁止把
    /// `assign a[0] = v` 静默降成 `assign a = v`。
    fn assign_stmt(&mut self) {
        self.start(SyntaxKind::AssignStmt);
        self.bump(); // assign
        if self.at(SyntaxKind::Ident) {
            self.bump();
            if !self.at(SyntaxKind::Assign) {
                self.start_with_message(
                    SyntaxKind::ErrorNode,
                    "expected '=' after assignment target",
                );
                while !self.at_stmt_end() && !self.at(SyntaxKind::Assign) {
                    self.bump();
                }
                self.finish();
            }
        } else {
            self.start_with_message(
                SyntaxKind::ErrorNode,
                "expected an assignment target after 'assign'",
            );
            while !self.at_stmt_end() && !self.at(SyntaxKind::Assign) {
                self.bump();
            }
            self.finish();
        }
        if self.eat(SyntaxKind::Assign) {
            self.expr(0);
        }
        self.finish();
    }

    fn expr_stmt(&mut self) {
        // 赋值语句：ident = expr
        if self.at(SyntaxKind::Ident) && self.next_sig(self.pos + 1) == Some(SyntaxKind::Assign) {
            self.start(SyntaxKind::AssignStmt);
            self.bump();
            self.bump();
            self.expr(0);
            self.finish();
            return;
        }
        // 下标赋值：object[index] = value（旧前端 的 IndexAssign 低形）。
        // 只在 GPU `kernel` 体内可达：普通程序里的容器是值语义/不可变的，
        // `xs[1] = 9` 仍然是语法错误。普通赋值与比较（== / !=）不会命中该前瞻
        // 判定，分派互不干扰。
        if self.in_kernel_body && self.at_index_assign_form() {
            self.start(SyntaxKind::IndexAssign);
            self.expr(0); // 左值：下标访问表达式
            self.eat(SyntaxKind::Assign);
            self.expr(0); // 右值
            self.finish();
            return;
        }
        self.expr(0);
    }

    // ── 类型与模式（结构子树） ─────────────────────────────────────────

    fn type_ref(&mut self) {
        self.start(SyntaxKind::TypeRef);
        let mut depth = 0i32;
        while let Some(kind) = self.cur() {
            match kind {
                SyntaxKind::Newline | SyntaxKind::EndKw => break,
                SyntaxKind::Comma | SyntaxKind::Assign | SyntaxKind::Bang | SyntaxKind::InKw
                    if depth == 0 =>
                {
                    break;
                }
                SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::RBrace if depth == 0 => {
                    break;
                }
                SyntaxKind::LParen | SyntaxKind::LBracket => {
                    depth += 1;
                    self.bump();
                }
                SyntaxKind::RParen | SyntaxKind::RBracket => {
                    depth -= 1;
                    self.bump();
                }
                SyntaxKind::Less => {
                    self.generic_args();
                }
                // 字段/变体的 `@tag(...)` 装饰器整体仍落在 TypeRef 内（HIR 从
                // FieldDef 的后代 token 读取）；其余 `@` 不是类型语法的一部分：
                // `x: @@@` 必须落 ErrorNode，而不是被静默当成某个类型。
                SyntaxKind::At => {
                    if self.at_tag_decorator() {
                        self.field_tag_decorators();
                    } else {
                        self.error_node();
                    }
                }
                _ => self.bump(),
            }
            if depth < 0 {
                break;
            }
        }
        self.finish();
    }

    /// 形如 `(a: int, b: string)` 的括号组。
    fn type_group(&mut self, close: SyntaxKind) {
        self.start(SyntaxKind::TypeList);
        self.bump();
        loop {
            self.flush_all();
            match self.cur() {
                None | Some(SyntaxKind::Newline) => break,
                Some(k) if k == close => break,
                Some(SyntaxKind::Comma) => self.bump(),
                _ => {
                    self.type_ref();
                    self.flush_all();
                    if !self.at(close) && !self.at(SyntaxKind::Comma) {
                        self.error_node();
                    }
                }
            }
        }
        self.eat(close);
        self.finish();
    }

    fn generic_params(&mut self) {
        self.start(SyntaxKind::GenericArgs);
        self.bump(); // <
        let mut depth = 1i32;
        while depth > 0 {
            match self.cur() {
                None => break,
                Some(SyntaxKind::Less) => {
                    depth += 1;
                    self.bump();
                }
                Some(SyntaxKind::Greater) => {
                    depth -= 1;
                    self.bump();
                }
                Some(SyntaxKind::Shr) => {
                    // 嵌套泛型 list<list<int>> 的收尾：一个 >> token 关闭两层。
                    if depth < 2 {
                        self.start_with_message(
                            SyntaxKind::ErrorNode,
                            "unexpected '>' after generic parameters",
                        );
                        self.bump();
                        self.finish();
                        depth = 0;
                    } else {
                        depth -= 2;
                        self.bump();
                    }
                }
                Some(SyntaxKind::Newline) => self.bump_all(),
                Some(SyntaxKind::LBrace) => {
                    self.type_group(SyntaxKind::RBrace);
                }
                Some(SyntaxKind::LParen) => {
                    self.type_group(SyntaxKind::RParen);
                }
                Some(SyntaxKind::LBracket) => {
                    self.type_group(SyntaxKind::RBracket);
                }
                _ => self.bump(),
            }
        }
        while matches!(self.cur(), Some(SyntaxKind::Greater | SyntaxKind::Shr)) {
            self.start_with_message(
                SyntaxKind::ErrorNode,
                "unexpected '>' after generic parameters",
            );
            self.bump();
            self.finish();
        }
        if depth > 0 {
            self.empty_error_node_with_message("expected '>' to close generic parameters");
        }
        self.finish();
    }

    fn generic_args(&mut self) {
        self.generic_params();
    }

    fn pattern_ref(&mut self) {
        self.pattern_ref_until(SyntaxKind::Assign);
    }

    fn pattern_ref_until(&mut self, stop: SyntaxKind) {
        self.start(SyntaxKind::PatternRef);
        let mut depth = 0i32;
        while let Some(kind) = self.cur() {
            if (kind == stop || kind == SyntaxKind::Arrow) && depth == 0 {
                break;
            }
            match kind {
                SyntaxKind::Newline if depth == 0 => break,
                SyntaxKind::EndKw if depth == 0 => break,
                SyntaxKind::LParen | SyntaxKind::LBracket | SyntaxKind::LBrace => {
                    depth += 1;
                    self.bump();
                }
                SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::RBrace => {
                    depth -= 1;
                    self.bump();
                    if depth < 0 {
                        break;
                    }
                }
                _ => self.bump(),
            }
        }
        self.finish();
    }

    // ── 表达式（优先级攀升） ─────────────────────────────────────────

    fn expr(&mut self, min_prec: u8) {
        self.start(SyntaxKind::Expr);
        self.unary();
        loop {
            // D119：`|>` 允许跨行续写 —— 下一个有效 token 是 `|>` 时先吞掉换行，
            // 让多行管道（`let p = 0i` 后每行 `  |> inc`）成为同一个表达式。
            if self.at(SyntaxKind::Newline) && self.next_significant_is_pipe_arrow() {
                while self.at(SyntaxKind::Newline) {
                    self.bump();
                }
            }
            let Some((prec, right_assoc)) = self.infix_op() else {
                break;
            };
            if prec < min_prec {
                break;
            }
            self.bump();
            self.expr(if right_assoc { prec } else { prec + 1 });
        }
        self.finish();
    }

    /// 中缀运算符及其优先级（对齐 `旧前端% B% 的 `InfixOp::precedence`）。
    fn infix_op(&mut self) -> Option<(u8, bool)> {
        let kind = self.cur()?;
        // 结构体字段默认值表达式中的 `@tag(...)` 是元数据：表达式在此结束，
        // 由 struct_def 的 field_tag_decorators 消费（否则 `= 32 @tag(...)`
        // 会被解析成矩阵乘 `32 @ tag(...)`，typeck 报未绑定变量 tag）。
        if self.in_struct_field_default && kind == SyntaxKind::At && self.at_tag_decorator() {
            return None;
        }
        Some(match kind {
            SyntaxKind::PipeArrow => (4, false),
            SyntaxKind::EqEq | SyntaxKind::NotEq => (3, false),
            SyntaxKind::Less | SyntaxKind::Greater | SyntaxKind::LessEq | SyntaxKind::GreaterEq => {
                (5, false)
            }
            SyntaxKind::Pipe => (6, false),
            SyntaxKind::Caret => (7, false),
            SyntaxKind::Amp => (8, false),
            SyntaxKind::Shl | SyntaxKind::Shr => (9, false),
            SyntaxKind::Plus | SyntaxKind::Minus => (10, false),
            SyntaxKind::Star | SyntaxKind::Slash | SyntaxKind::Percent => (11, false),
            SyntaxKind::At => (12, false),
            SyntaxKind::StarStar => (13, true),
            SyntaxKind::Ident => match self.text_at(self.pos) {
                "or" => (1, false),
                "and" => (2, false),
                _ => return None,
            },
            _ => return None,
        })
    }

    /// 一元前缀：`-` / `!` / `not` / `&` / `&mut`。
    ///
    /// 操作数按**幂**的优先级解析（`expr(13)`）：语言规范里 `**` 高于一元负号，
    /// 因此 `-2 ** 2` 是 `-(2 ** 2) = -4`，`not a ** b` 是 `not (a ** b)`。
    /// `not` 在词法层是标识符（旧语法 `not expr` 的上下文关键字），这里与 `!` 同义。
    fn unary(&mut self) {
        match self.cur() {
            Some(SyntaxKind::Minus)
            | Some(SyntaxKind::Bang)
            | Some(SyntaxKind::Amp)
            | Some(SyntaxKind::AmpMut) => {
                self.start(SyntaxKind::UnaryExpr);
                self.bump();
                self.expr(13);
                self.finish();
            }
            Some(SyntaxKind::Ident) if self.text_at(self.pos) == "not" => {
                self.start(SyntaxKind::UnaryExpr);
                self.bump();
                self.expr(13);
                self.finish();
            }
            _ => self.postfix(),
        }
    }

    fn postfix(&mut self) {
        self.primary();
        loop {
            match self.cur() {
                // 泛型构造/关联调用：Name⟨A, B⟩(…) 与 Type⟨A⟩::assoc(…) 的实参子句。
                // 判定只依赖语法前瞻（⟨…⟩ 之后紧跟 ( 或 ::），不依赖类型名预扫描：
                // 导入来的名义类型同样可用。普通比较 a < b 之后不会出现该组合。
                Some(SyntaxKind::Less)
                    if self.previous_significant_is_name() && self.at_generic_call_form() =>
                {
                    self.generic_args();
                }
                Some(SyntaxKind::LParen) => {
                    self.start(SyntaxKind::CallExpr);
                    self.call_args();
                    self.finish();
                }
                Some(SyntaxKind::LBracket) => {
                    self.start(SyntaxKind::IndexExpr);
                    self.bracket_group();
                    self.finish();
                }
                Some(SyntaxKind::Dot) => {
                    self.start(SyntaxKind::FieldExpr);
                    self.bump();
                    if !self.eof() {
                        self.bump();
                    }
                    if self.at(SyntaxKind::LParen) {
                        self.call_args();
                    }
                    self.finish();
                }
                Some(SyntaxKind::ColonColon) => {
                    self.start(SyntaxKind::PathExpr);
                    self.bump();
                    if !self.eof() {
                        self.bump();
                    }
                    self.finish();
                }
                Some(SyntaxKind::Question) => {
                    self.bump();
                }
                Some(SyntaxKind::AsKw) if !self.in_unpack_head => {
                    self.bump();
                    self.type_ref();
                }
                _ => break,
            }
        }
    }

    fn primary(&mut self) {
        let Some(kind) = self.cur() else { return };
        match kind {
            // 表达式位置的三个上下文关键字。`spawn` 带前瞻守卫（它也可能是普通
            // 标识符）；`perform` / `handle` 与 `旧前端::emit_expr_w` 一样
            // 无条件按构造解析，因为词法层没有为它们分配关键字。
            SyntaxKind::Ident if self.text_at(self.pos) == "spawn" && self.is_spawn_form() => {
                self.spawn_expr()
            }
            SyntaxKind::Ident if self.text_at(self.pos) == "unpack" && self.is_unpack_form() => {
                self.unpack_expr()
            }
            SyntaxKind::Ident if self.text_at(self.pos) == "select" && self.is_select_form() => {
                self.select_stmt()
            }
            SyntaxKind::Ident if self.text_at(self.pos) == "perform" => self.perform_expr(),
            SyntaxKind::Ident if self.text_at(self.pos) == "handle" => self.handle_expr(),
            // 表达式位置的 no_grad 块（let y = no_grad \n … \n end）：与语句位置共用
            // block_stmt；HIR 侧包成 Block(NoGrad)。旧前端 emit_primary_w 同样在
            // 表达式分派里先识别 no_grad。
            SyntaxKind::Ident if self.text_at(self.pos) == "no_grad" && self.is_no_grad_form() => {
                self.block_stmt()
            }
            SyntaxKind::IntLit
            | SyntaxKind::FloatLit
            | SyntaxKind::TypedIntLit
            | SyntaxKind::TypedFloatLit
            | SyntaxKind::StringLit
            | SyntaxKind::BytesLit
            | SyntaxKind::CharLit
            | SyntaxKind::Lifetime
            | SyntaxKind::TrueKw
            | SyntaxKind::FalseKw
            | SyntaxKind::NilKw
            | SyntaxKind::Ident
            | SyntaxKind::SelfKw => {
                self.start(SyntaxKind::PathExpr);
                self.bump();
                self.finish();
            }
            SyntaxKind::LParen => self.paren_expr(),
            SyntaxKind::LBracket => {
                self.start(SyntaxKind::ListExpr);
                self.bracket_group();
                self.finish();
            }
            SyntaxKind::LBrace => {
                self.start(SyntaxKind::DictExpr);
                self.brace_group();
                self.finish();
            }
            SyntaxKind::IfKw => self.if_expr(),
            SyntaxKind::MatchKw => self.match_expr(),
            SyntaxKind::FnKw => self.closure_expr(),
            SyntaxKind::QuoteKw => {
                self.start(SyntaxKind::QuoteExpr);
                self.bump();
                self.expr(0);
                self.finish();
            }
            SyntaxKind::Backtick => self.quasiquote_expr(),
            _ => self.error_node(),
        }
    }

    fn paren_expr(&mut self) {
        self.start(SyntaxKind::ParenExpr);
        self.bump(); // (
        loop {
            self.flush_all();
            match self.cur() {
                None => break,
                Some(SyntaxKind::Newline) => self.bump_all(),
                Some(SyntaxKind::RParen) => break,
                Some(SyntaxKind::Comma) => self.bump(),
                _ => {
                    let before = self.pos;
                    self.expr(0);
                    if self.pos == before {
                        self.error_node();
                    }
                }
            }
        }
        self.eat(SyntaxKind::RParen);
        self.finish();
    }

    fn call_args(&mut self) {
        self.start(SyntaxKind::ArgList);
        self.bump(); // (
        loop {
            self.flush_all();
            match self.cur() {
                None => break,
                Some(SyntaxKind::Newline) => self.bump_all(),
                Some(SyntaxKind::RParen) => break,
                Some(SyntaxKind::Comma) => self.bump(),
                _ => {
                    let before = self.pos;
                    if self.at(SyntaxKind::Ident)
                        && self.next_sig(self.pos + 1) == Some(SyntaxKind::Assign)
                    {
                        self.start(SyntaxKind::NamedArg);
                        self.bump();
                        self.bump();
                        self.expr(0);
                        self.finish();
                    } else {
                        self.expr(0);
                    }
                    if self.pos == before {
                        self.error_node();
                    }
                }
            }
        }
        self.eat(SyntaxKind::RParen);
        self.finish();
    }

    fn bracket_group(&mut self) {
        self.bump(); // [
        loop {
            self.flush_all();
            match self.cur() {
                None => break,
                Some(SyntaxKind::Newline) => self.bump_all(),
                Some(SyntaxKind::RBracket) => break,
                Some(SyntaxKind::Comma) => self.bump(),
                Some(SyntaxKind::Colon) => self.bump(),
                // 切片步长的简写 `::`（`t[::2]`）与路径分隔符同形：它是合法的
                // 轴分隔符，必须留在下标节点内，不能落进 ErrorNode。
                Some(SyntaxKind::ColonColon) => self.bump(),
                Some(SyntaxKind::DotDot) | Some(SyntaxKind::DotDotDot) => self.bump(),
                _ => {
                    let before = self.pos;
                    self.expr(0);
                    if self.pos == before {
                        self.error_node();
                    }
                }
            }
        }
        self.eat(SyntaxKind::RBracket);
    }

    fn brace_group(&mut self) {
        self.bump(); // {
        loop {
            self.flush_all();
            match self.cur() {
                None => break,
                Some(SyntaxKind::Newline) => self.bump_all(),
                Some(SyntaxKind::RBrace) => break,
                Some(SyntaxKind::Comma) | Some(SyntaxKind::Colon) => self.bump(),
                _ => {
                    // dict 字面量的键可以是关键字词面（`{type: 1}`，spec §18.1 的
                    // schema 写法）：关键字 token 后紧跟 `:` 时按路径键处理。
                    if self.next_sig(self.pos + 1) == Some(SyntaxKind::Colon) {
                        self.start(SyntaxKind::PathExpr);
                        self.bump();
                        self.finish();
                        continue;
                    }
                    let before = self.pos;
                    self.expr(0);
                    if self.pos == before {
                        self.error_node();
                    }
                }
            }
        }
        self.eat(SyntaxKind::RBrace);
    }

    /// 闭包表达式：fn [⟨T, …⟩] (params) ⟨体⟩。
    ///
    /// 体有四种历史形态（对齐 旧前端 的 emit_primary_w 的 Fn 分支与 emit_block_w）：
    /// 1. `=> expr` —— 显式表达式体；
    /// 2. `expr [end]` —— 同行内联表达式体（旧前端 inline_closure_body_is_expr 白名单）；
    /// 3. 同行语句序列 + end —— 语句体，如 `fn(x) return x * 2 end`；
    /// 4. 换行 + 语句序列 + end（或 `{ … }` 花括号块体）—— 块体。
    ///
    /// 形态 2 与 3 的区别只在于体首 token 是否是表达式起点：语句起点（return / let /
    /// if / for / while / assign / handle / perform）必须走语句体，否则会被误当成
    /// 路径表达式（历史上 `fn(x) return … end` 就是这样拆错的）。
    fn closure_expr(&mut self) {
        // 语言里没有具名 fn 定义（具名函数只有 task）：闭包头必须是
        // fn [⟨T⟩] (params)。形如 fn d() 的输入不构成闭包，落 ErrorNode。
        if !self.at_closure_head() {
            self.error_node();
            return;
        }
        self.start(SyntaxKind::ClosureExpr);
        self.bump(); // fn
        if self.at(SyntaxKind::Less) {
            // 闭包显式泛型参数 fn⟨T⟩(x: T)：与 task 声明头同形，HIR 落成 ForAll。
            self.generic_params();
        }
        self.param_list();
        if self.eat(SyntaxKind::FatArrow) {
            self.expr(0);
        } else if self.at(SyntaxKind::LBrace) {
            // 花括号块体：语句直属 ClosureExpr 节点（与 旧前端 emit_block_w 同形）。
            self.brace_stmt_block();
        } else if self.inline_closure_body_is_expr() {
            // 行内表达式体：fn(f, x) f(f(x)) end（end 可有可无，两者都接受）。
            self.expr(0);
            self.eat(SyntaxKind::EndKw);
        } else {
            self.closure_block_body();
        }
        self.finish();
    }

    /// 当前位置是否是闭包头：fn 之后跳过可选的 ⟨…⟩ 泛型子句，必须紧跟形参表 (。
    fn at_closure_head(&self) -> bool {
        let mut index = self.pos + 1;
        while let Some(SyntaxKind::Whitespace | SyntaxKind::Comment) = self.kind_at(index) {
            index += 1;
        }
        if self.kind_at(index) == Some(SyntaxKind::Less) {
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
            while let Some(SyntaxKind::Whitespace | SyntaxKind::Comment) = self.kind_at(index) {
                index += 1;
            }
        }
        self.kind_at(index) == Some(SyntaxKind::LParen)
    }

    /// 闭包体首 token 是否是**表达式起点**（对齐 旧前端 inline_closure_body_is_expr）。
    ///
    /// 两个条件都必要：前一显著 token 是形参表的 `)`（同行），且体首 token 属于
    /// 表达式起点白名单。白名单方向是「漏一个只会退回语句体路径，行为不变」；
    /// handle / perform / assign 是 Identifier 却是语句分派，显式排除。
    fn inline_closure_body_is_expr(&self) -> bool {
        let mut previous = self.pos;
        while previous > 0 {
            previous -= 1;
            let Some(token) = self.toks.get(previous) else {
                return false;
            };
            if token.kind.is_trivia() && token.kind != SyntaxKind::Newline {
                continue;
            }
            if token.kind != SyntaxKind::RParen {
                return false;
            }
            break;
        }
        match self.kind_at(self.pos) {
            Some(SyntaxKind::Ident) => {
                !matches!(self.text_at(self.pos), "handle" | "perform" | "assign")
            }
            Some(
                SyntaxKind::StringLit
                | SyntaxKind::BytesLit
                | SyntaxKind::CharLit
                | SyntaxKind::IntLit
                | SyntaxKind::TypedIntLit
                | SyntaxKind::FloatLit
                | SyntaxKind::TypedFloatLit
                | SyntaxKind::TrueKw
                | SyntaxKind::FalseKw
                | SyntaxKind::NilKw
                | SyntaxKind::LParen
                | SyntaxKind::Minus
                | SyntaxKind::Bang
                | SyntaxKind::Backtick
                | SyntaxKind::QuoteKw
                | SyntaxKind::SelfKw
                | SyntaxKind::DynKw,
            ) => true,
            _ => false,
        }
    }

    /// 闭包块体：`{ … }` 花括号形式，或「语句序列 + end」形式（end 可省略）。
    ///
    /// 语句终止集合对齐 旧前端 emit_block_w：end / ) / } / , / EOF / else。
    /// 换行只作语句分隔，不结束块；因此同行语句体（fn(x) return x end）与
    /// 换行块体（fn(x) \n … \n end）走同一条循环。
    fn closure_block_body(&mut self) {
        if self.at(SyntaxKind::LBrace) {
            self.brace_stmt_block();
            return;
        }
        loop {
            self.flush_ws();
            while self.at(SyntaxKind::Newline) {
                self.bump();
            }
            match self.cur() {
                None
                | Some(SyntaxKind::EndKw)
                | Some(SyntaxKind::RParen)
                | Some(SyntaxKind::RBrace)
                | Some(SyntaxKind::Comma) => break,
                Some(SyntaxKind::Ident) if self.text_at(self.pos) == "else" => break,
                _ => {
                    let before = self.pos;
                    self.stmt();
                    if self.pos == before {
                        self.error_node();
                    }
                }
            }
        }
        self.eat(SyntaxKind::EndKw);
    }

    /// 反引号 quasiquote 模板。
    ///
    /// 形状：`QuasiquoteExpr[开引号, 静态 token…, (`,` | ``,``) Expr …]`。
    /// 模板里的静态文本逐 token 原样保留，只有顶层的 `,expr`（unquote）与
    /// ``,,expr``（unquote-splice）把后续表达式解析成结构子树。
    ///
    /// 终止符与 旧前端 的 emit_quasiquote_w 一致：**深度 0 的换行**结束模板
    /// （方言里 quasiquote 是行内模板，见 tests/control_quasiquote_and_match.rs）；
    /// 同时接受显式反引号闭合的 `` `…` `` 写法。括号/花括号/尖括号内的换行与
    /// 逗号都是静态文本 —— 这是方言的既定设计，不能放宽成 Lisp 的处处插值。
    fn quasiquote_expr(&mut self) {
        self.start(SyntaxKind::QuasiquoteExpr);
        self.bump(); // 开引号
        let mut depth = 0i32;
        loop {
            // 空白与注释属于模板文本；深度 0 的换行是终止符，不并入节点。
            while let Some(SyntaxKind::Whitespace) | Some(SyntaxKind::Comment) =
                self.kind_at(self.pos)
            {
                self.bump_raw();
            }
            let Some(kind) = self.kind_at(self.pos) else {
                break;
            };
            match kind {
                // 显式闭合写法：`…`。
                SyntaxKind::Backtick => {
                    self.bump_raw();
                    break;
                }
                // 旧语法的实际终止符：深度 0 的换行（留给语句层作为分隔符）。
                SyntaxKind::Newline if depth == 0 => break,
                SyntaxKind::LParen
                | SyntaxKind::LBracket
                | SyntaxKind::LBrace
                | SyntaxKind::Less => {
                    depth += 1;
                    self.bump_raw();
                }
                SyntaxKind::RParen
                | SyntaxKind::RBracket
                | SyntaxKind::RBrace
                | SyntaxKind::Greater => {
                    depth = (depth - 1).max(0);
                    self.bump_raw();
                }
                SyntaxKind::Comma | SyntaxKind::CommaComma if depth == 0 => {
                    self.bump_raw(); // unquote / unquote-splice 标记
                    self.flush_ws(); // 只吞空白/注释，不跨换行
                    self.expr(0); // 被插入的表达式
                }
                // 其余 token（含嵌套括号内的换行与逗号）都是静态文本。
                _ => self.bump_raw(),
            }
        }
        self.finish();
    }
}
