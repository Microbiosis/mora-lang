//! CST 语义格式化器：缩进由**结构**决定，而非源码行数。
//!
//! 与退役的 token 流格式化器（原 `lsp/providers/formatting.rs`，827 行）的本质区别：
//!
//! - 旧实现必须维持「输出换行数 == 输入换行数」，否则 LSP 区间编辑的行号会错位；
//!   因此它无法修正错误缩进、无法合并/拆分空行，只是逐 token 重排。
//! - 本实现按 CST 的块结构计算每个 token 的**嵌套深度**，缩进 = 深度 × 2 空格；
//!   空行按规则归一（连续空行压成一个空行），注释随所属结构缩进。
//!
//! 策略（显式声明，避免隐式语义）：
//! 1. **保留作者的行断**：不在 C3 引入自动折行决策；换行位置沿用源码中语句级换行。
//! 2. **重算行首缩进**：块体 +1 层，`end` / `else` 回到块起始层。
//! 3. **规范 token 间空白**：运算符两侧、逗号之后各一个空格；括号/下标/点号内侧不加空格。
//!    在应用紧凑间距之前，先检查相邻 token 的原文是否会合成更长 token 或注释起始符。
//! 4. **空行归一**：块内连续 ≥2 个换行收敛为一个空行（最多保留一个）。
//! 5. 幂等：`format(format(x)) == format(x)`。
//! 6. **CST token 种类是权威来源**：注释始终按注释渲染，不根据文本或位置重解释为运算符。

use super::green::{GreenChild, GreenNode};
use super::kind::SyntaxKind;

const INDENT: usize = 2;
const NEWLINE_MARKER: usize = usize::MAX;

/// 格式化产物中的一个非空白 token 及其精确字节边界。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedToken {
    pub kind: SyntaxKind,
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// 格式化文本与渲染过程中直接记录的非空白 token 序列。
///
/// token 边界来自渲染器写入文本时的实际位置，不要求重新词法化产物。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedDocument {
    pub text: String,
    pub tokens: Vec<FormattedToken>,
}

/// 整份文档格式化：以 v2 词法契约（`//`/`/* */` 注释，`--` 为两个一元负号）
/// 构建 CST 后渲染。生产 parse/execute 管线不受影响（R5-2 切换）。
pub fn format_document(src: &str) -> String {
    format_cst(&super::parse_green_v2(src))
}

/// 从已有的绿树格式化（LSP 复用缓存 CST，避免重复解析）。
///
/// 本路径只渲染文本：不构造 [`FormattedDocument`]，也不为任何 token
/// 分配逐 token 的 `String` 记录。需要精确 `(kind, text, start, end)`
/// 断言的测试走 [`format_cst_with_tokens`]。
pub fn format_cst(root: &GreenNode) -> String {
    let (tokens, depths, in_generics) = prepare(root);
    render(&tokens, &depths, &in_generics, None)
}

/// 从已有的绿树格式化，并返回渲染器直接记录的 token 序列。
pub fn format_cst_with_tokens(root: &GreenNode) -> FormattedDocument {
    let (tokens, depths, in_generics) = prepare(root);
    let mut recorded = Vec::new();
    let text = render(&tokens, &depths, &in_generics, Some(&mut recorded));
    FormattedDocument {
        text,
        tokens: recorded,
    }
}

/// 计算渲染所需的 token 流、缩进深度与泛型上下文，并核对三者同长。
fn prepare(root: &GreenNode) -> (Vec<(SyntaxKind, &str)>, Vec<usize>, Vec<bool>) {
    let mut depths = Vec::new();
    let mut in_generics = Vec::new();
    assign_depths(root, 0, &mut depths, &mut in_generics, false);
    let tokens: Vec<(SyntaxKind, &str)> = collect_tokens(root);
    debug_assert_eq!(tokens.len(), depths.len(), "token/depth stream mismatch");
    debug_assert_eq!(
        tokens.len(),
        in_generics.len(),
        "token/generic stream mismatch"
    );
    (tokens, depths, in_generics)
}

/// 区间格式化：返回 (起止字节, 替换文本)。
///
/// 定位**覆盖请求区间的最小语句/声明节点**，只重排该子树；前后缀逐字节不变，
/// 因此不依赖任何行数不变式。
pub fn format_range(
    src: &str,
    start_byte: usize,
    end_byte: usize,
) -> Option<(usize, usize, String)> {
    let root = super::parse_v2(src);
    format_range_cst(root.green(), src, start_byte, end_byte)
}

/// 从已有 v2 CST 格式化区间；LSP 请求期复用文档缓存，不重新解析源码。
pub(crate) fn format_range_cst(
    root: &GreenNode,
    src: &str,
    start_byte: usize,
    end_byte: usize,
) -> Option<(usize, usize, String)> {
    let (start_byte, end_byte) = if start_byte <= end_byte {
        (start_byte, end_byte)
    } else {
        (end_byte, start_byte)
    };
    if start_byte >= src.len() {
        return None;
    }
    let end_byte = end_byte.min(src.len());

    // 根级子节点中与请求区间相交的首尾项（trivia 不参与定位）。
    let children = root.children();
    let mut first: Option<usize> = None;
    let mut last: Option<usize> = None;
    let mut offset = 0usize;
    for (idx, child) in children.iter().enumerate() {
        let child_start = offset;
        let child_end = offset + child.text_len() as usize;
        if child_end > start_byte && child_start < end_byte.max(start_byte + 1) {
            first.get_or_insert(idx);
            last = Some(idx);
        }
        offset = child_end;
    }
    let (s, e) = match (first, last) {
        (Some(f), Some(l)) => {
            let s = children[..f]
                .iter()
                .map(|child| child.text_len() as usize)
                .sum::<usize>();
            // 跨度尾部吸收到下一个根级子节点之前，从而带上行尾注释与空行。
            let e = if l + 1 < children.len() {
                children[..=l]
                    .iter()
                    .map(|child| child.text_len() as usize)
                    .sum::<usize>()
            } else {
                src.len()
            };
            (s, e)
        }
        _ => return None,
    };
    if s >= e || s >= src.len() {
        return None;
    }
    let (first, last) = (first.expect("first child"), last.expect("last child"));
    let subtree = GreenNode::new(SyntaxKind::SourceFile, children[first..=last].to_vec());
    let mut replaced = String::new();
    let indent = " ".repeat(depth_of(root, s as u32) * INDENT);
    for (i, line) in format_cst(&subtree).lines().enumerate() {
        if i > 0 {
            replaced.push('\n');
        }
        if line.trim().is_empty() {
            continue;
        }
        replaced.push_str(&indent);
        replaced.push_str(line.trim_start());
    }
    Some((s, e, replaced))
}

fn depth_of(root: &GreenNode, start: u32) -> usize {
    let mut current = root;
    let mut base = 0usize;
    let mut depth = 0usize;
    loop {
        let mut next = None;
        let mut offset = base;
        for child in current.children() {
            let child_start = offset;
            let child_end = offset + child.text_len() as usize;
            if child_start <= start as usize && (start as usize) < child_end {
                if let GreenChild::Node(node) = child {
                    if is_block_kind(node.kind()) {
                        depth += 1;
                    }
                    next = Some((node.as_ref(), child_start));
                }
                break;
            }
            offset = child_end;
        }
        match next {
            Some((node, child_base)) => {
                current = node;
                base = child_base;
            }
            None => return depth,
        }
    }
}

fn is_block_kind(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::FnDef
            | SyntaxKind::StructDef
            | SyntaxKind::EnumDef
            | SyntaxKind::TraitDef
            | SyntaxKind::ImplDef
            | SyntaxKind::KernelDef
            | SyntaxKind::MacroDef
            | SyntaxKind::IfExpr
            | SyntaxKind::ElseBranch
            | SyntaxKind::ForStmt
            | SyntaxKind::WhileStmt
            | SyntaxKind::MatchExpr
            | SyntaxKind::UnpackExpr
            | SyntaxKind::SelectStmt
            | SyntaxKind::BlockStmt
            | SyntaxKind::HandleBody
            | SyntaxKind::HandleHandler
    )
}

fn collect_tokens(node: &GreenNode) -> Vec<(SyntaxKind, &str)> {
    let mut out = Vec::new();
    fn walk<'a>(node: &'a GreenNode, out: &mut Vec<(SyntaxKind, &'a str)>) {
        for child in node.children() {
            match child {
                GreenChild::Token(t) => out.push((t.kind(), t.text())),
                GreenChild::Node(n) => walk(n, out),
            }
        }
    }
    walk(node, &mut out);
    out
}

/// 为每个 token 计算缩进深度（相对索引，避免全局/相对混算）。
///
/// `in_generics` 标记该 token 是否位于泛型实参/形参内部，供渲染器对 `<`/`>` 采取
/// 无空格规则（与比较运算符区分开）。
fn assign_depths(
    node: &GreenNode,
    depth: usize,
    out: &mut Vec<usize>,
    in_generics: &mut Vec<bool>,
    generic_ctx: bool,
) {
    let block = is_block_kind(node.kind());
    let (body_start, body_end) = if block {
        body_range(node)
    } else {
        (usize::MAX, 0)
    };
    let node_generic = generic_ctx || matches!(node.kind(), SyntaxKind::GenericArgs);
    let mut idx = 0usize;
    for child in node.children() {
        match child {
            GreenChild::Token(t) => {
                let in_body = block
                    && idx >= body_start
                    && idx < body_end
                    && !(node.kind() == SyntaxKind::UnpackExpr && t.kind() == SyntaxKind::InKw);
                let line_depth = if in_body { depth + 1 } else { depth };
                if t.kind() == SyntaxKind::Newline {
                    out.push(NEWLINE_MARKER);
                } else {
                    out.push(line_depth);
                }
                in_generics.push(node_generic);
                idx += 1;
            }
            GreenChild::Node(n) => {
                let n_tokens = count_tokens(n);
                let in_body = block && idx >= body_start && idx < body_end;
                // else 分支是 parent 的兄弟层关键字，不能随 body 一起缩进。
                let child_depth = if in_body && n.kind() != SyntaxKind::ElseBranch {
                    depth + 1
                } else {
                    depth
                };
                assign_depths(n, child_depth, out, in_generics, node_generic);
                idx += n_tokens;
            }
        }
    }
}

/// 块体在本节点内的相对 token 区间：`[第一个换行之后, 最后一个 end 之前)`。
fn body_range(node: &GreenNode) -> (usize, usize) {
    let mut idx = 0usize;
    let mut start = usize::MAX;
    for child in node.children() {
        match child {
            GreenChild::Token(t) => {
                if t.kind() == SyntaxKind::Newline && start == usize::MAX {
                    start = idx + 1;
                }
                idx += 1;
            }
            GreenChild::Node(n) => idx += count_tokens(n),
        }
    }
    if start == usize::MAX {
        return (usize::MAX, 0);
    }
    let end = last_end_index(node)
        .or_else(|| last_rbrace_index(node))
        .unwrap_or(idx);
    (start, end)
}

/// 最后一个 end 关键词在「本节点 token 序列」中的下标（不存在返回 None）。
/// 最后一个 `}` 在本节点内的相对 token 下标（花括号体的闭合）。
fn last_rbrace_index(node: &GreenNode) -> Option<usize> {
    let mut idx = 0usize;
    let mut last = None;
    for child in node.children() {
        match child {
            GreenChild::Token(t) => {
                if t.kind() == SyntaxKind::RBrace {
                    last = Some(idx);
                }
                idx += 1;
            }
            GreenChild::Node(n) => idx += count_tokens(n),
        }
    }
    last
}

fn last_end_index(node: &GreenNode) -> Option<usize> {
    let mut idx = 0usize;
    let mut last = None;
    for child in node.children() {
        match child {
            GreenChild::Token(t) => {
                if t.kind() == SyntaxKind::EndKw {
                    last = Some(idx);
                }
                idx += 1;
            }
            GreenChild::Node(n) => idx += count_tokens(n),
        }
    }
    last
}

fn count_tokens(node: &GreenNode) -> usize {
    node.children()
        .iter()
        .map(|c| match c {
            GreenChild::Token(_) => 1,
            GreenChild::Node(n) => count_tokens(n),
        })
        .sum()
}

struct Renderer<'a> {
    out: String,
    /// 逐 token `(kind, text, start, end)` 的可选记录槽；文本渲染路径为 `None`，
    /// 因此不构造 [`FormattedDocument`]，也不产生任何逐 token 分配。
    record: Option<&'a mut Vec<FormattedToken>>,
    line_start: bool,
    prev: Option<SyntaxKind>,
    prev_text: &'a str,
    /// 当前处于「期待操作数」位置（决定下一个 -/!/& 是一元还是二元）。
    expect_operand: bool,
    /// 上一个 token 是否是前缀运算符（其后通常不加空格）。
    prev_unary: bool,
    /// 上一个 token 是否位于泛型实参内部。
    prev_generic: bool,
}

fn render(
    tokens: &[(SyntaxKind, &str)],
    depths: &[usize],
    in_generics: &[bool],
    record: Option<&mut Vec<FormattedToken>>,
) -> String {
    let mut r = Renderer {
        out: String::new(),
        record,
        line_start: true,
        prev: None,
        prev_text: "",
        expect_operand: true,
        prev_unary: false,
        prev_generic: false,
    };
    let mut i = 0usize;
    while i < tokens.len() {
        let (kind, text) = tokens[i];
        if depths[i] == NEWLINE_MARKER {
            // 连续换行归一：语句间最多保留一个空行。
            // 换行之间可能夹着纯空白 token（缩进/行尾空格），一并跨过。
            let mut count = 0usize;
            while i < tokens.len() {
                if depths[i] == NEWLINE_MARKER {
                    count += 1;
                    i += 1;
                } else if tokens[i].0 == SyntaxKind::Whitespace {
                    i += 1;
                } else {
                    break;
                }
            }
            r.newline(if count >= 2 { 2 } else { 1 });
            continue;
        }
        let depth = depths[i];
        if kind.is_trivia() && kind != SyntaxKind::Comment {
            i += 1;
            continue;
        }
        if kind == SyntaxKind::Comment {
            r.write_comment(text, depth);
            i += 1;
            continue;
        }
        let following = tokens[i + 1..]
            .iter()
            .find(|(kind, _)| *kind != SyntaxKind::Whitespace)
            .map(|(_, text)| *text);
        let suppress_space = r.prev == Some(SyntaxKind::At)
            && kind == SyntaxKind::Ident
            && tokens.get(i + 1).map(|(next, _)| *next) == Some(SyntaxKind::LParen);
        r.write_token(kind, text, depth, in_generics[i], following, suppress_space);
        i += 1;
    }
    if r.out.is_empty() {
        return String::new();
    }
    if !r.out.ends_with('\n') {
        r.out.push('\n');
    }
    r.out
}

impl<'a> Renderer<'a> {
    fn newline(&mut self, count: usize) {
        if self.out.is_empty() {
            return;
        }
        if !self.out.ends_with('\n') {
            self.out.push('\n');
        }
        if count >= 2 && !self.out.ends_with("\n\n") {
            self.out.push('\n');
        }
        self.line_start = true;
        self.prev = None;
        self.prev_text = "";
        self.expect_operand = true;
    }

    fn write_indent(&mut self, depth: usize) {
        for _ in 0..depth * INDENT {
            self.out.push(' ');
        }
        self.line_start = false;
    }

    fn push_char(&mut self, c: char) {
        self.out.push(c);
    }

    fn push_str(&mut self, s: &str) {
        self.out.push_str(s);
    }

    fn write_comment(&mut self, text: &str, depth: usize) {
        if self.line_start {
            self.write_indent(depth);
        } else {
            self.push_char(' ');
        }
        let start = self.out.len();
        // 注释是唯一可能携带行尾空白的原始文本（结构空白由渲染器生成）：
        // 逐行裁掉行尾空白，保证产物不含 trailing whitespace，同时保留
        // 注释正文与续行前导缩进。
        if text.lines().any(|line| line != line.trim_end()) {
            for (index, line) in text.split('\n').enumerate() {
                if index > 0 {
                    self.out.push('\n');
                }
                self.out.push_str(line.trim_end());
            }
        } else {
            self.push_str(text);
        }
        self.record_token(SyntaxKind::Comment, start);
        self.line_start = false;
    }

    fn write_token(
        &mut self,
        kind: SyntaxKind,
        text: &'a str,
        depth: usize,
        generic: bool,
        following_text: Option<&str>,
        suppress_space: bool,
    ) {
        if self.line_start {
            self.write_indent(depth);
        } else if !suppress_space && self.need_space(kind, text, generic, following_text) {
            self.push_char(' ');
        }
        let start = self.out.len();
        self.push_str(text);
        self.record_token(kind, start);
        self.after_token(kind, text, generic);
    }

    /// 记录刚写入输出的 token；文本与边界取自实际渲染结果（注释可能被裁行尾空白）。
    fn record_token(&mut self, kind: SyntaxKind, start: usize) {
        if matches!(kind, SyntaxKind::Whitespace | SyntaxKind::Newline) {
            return;
        }
        let Some(record) = self.record.as_mut() else {
            return;
        };
        record.push(FormattedToken {
            kind,
            text: self.out[start..].to_string(),
            start,
            end: self.out.len(),
        });
    }

    fn need_space(
        &self,
        next: SyntaxKind,
        next_text: &str,
        next_generic: bool,
        following_text: Option<&str>,
    ) -> bool {
        let Some(prev) = self.prev else {
            return false;
        };
        use SyntaxKind::*;
        if tokens_would_merge(self.prev_text, next_text)
            || (prev == AmpMut && starts_ident_continue(next_text))
            || (prev == IntLit
                && next == Dot
                && following_text.is_some_and(|text| {
                    text.as_bytes()
                        .first()
                        .is_some_and(|byte| byte.is_ascii_digit())
                }))
        {
            return true;
        }
        // 泛型实参：dict<string, any> / Tensor<f32, [B], cpu>
        if next_generic && matches!(next, Less | Greater | Shr) {
            return false;
        }
        if self.prev_generic && matches!(prev, Less) {
            return false;
        }
        // 紧贴左侧的 token
        if matches!(
            next,
            Comma | RParen | RBracket | RBrace | Colon | Semicolon | Dot | Question
        ) {
            return false;
        }
        // 紧贴右侧的 token
        if matches!(prev, LParen | LBracket | Dot | ColonColon | Backtick) {
            return false;
        }
        if next == LParen || next == LBracket {
            // 调用/下标紧贴；类型位置的 [ 前面已有空格（prev 为 Colon 等）
            return matches!(
                prev,
                Colon
                    | Assign
                    | Plus
                    | Minus
                    | Star
                    | Slash
                    | EqEq
                    | Less
                    | Greater
                    | Pipe
                    | Comma
                    | ReturnKw
            );
        }
        if prev == Comma {
            return true;
        }
        // 前缀运算符后不加空格，除非会与下一个 token 合并。
        if self.prev_unary && matches!(prev, Minus | Bang | Amp | AmpMut) {
            return false;
        }
        true
    }

    fn after_token(&mut self, kind: SyntaxKind, text: &'a str, generic: bool) {
        use SyntaxKind::*;
        self.prev_generic = generic;
        self.prev_text = text;
        if generic && matches!(kind, Greater | Shr) {
            // 泛型实参收尾：后面不是操作数位置（`Tensor<f32, [B]> ! io` 的 `!` 属于 effect row）。
            self.expect_operand = false;
            self.prev = Some(kind);
            return;
        }
        // 发出该 token 之前是否处于操作数位置，决定它是不是前缀运算符。
        self.prev_unary = self.expect_operand && matches!(kind, Minus | Bang | Amp | AmpMut);
        self.prev = Some(kind);
        self.expect_operand = matches!(
            kind,
            LParen
                | LBracket
                | LBrace
                | Comma
                | Colon
                | Assign
                | FatArrow
                | Arrow
                | ReturnKw
                | InKw
                | ThenKw
                | ElseKw
                | LetKw
                | Plus
                | Minus
                | Star
                | Slash
                | Percent
                | StarStar
                | At
                | Pipe
                | PipeArrow
                | Amp
                | AmpMut
                | Bang
                | EqEq
                | NotEq
                | Less
                | Greater
                | LessEq
                | GreaterEq
                | Shl
                | Shr
                | Caret
                | DotDot
                | DotDotDot
        );
    }
}

fn starts_ident_continue(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|ch| ch == '_' || ch.is_alphanumeric())
}

fn tokens_would_merge(prev_text: &str, next_text: &str) -> bool {
    const MERGED: [&str; 18] = [
        "...", "..", "**", "->", "=>", "==", "!=", ">>", ">=", "<<", "<=", "|>", "::", ",,",
        "&mut", "/*", "//", "--",
    ];
    MERGED.iter().any(|merged| {
        merged.len() > prev_text.len()
            && merged.as_bytes().starts_with(prev_text.as_bytes())
            && merged
                .get(prev_text.len()..)
                .is_some_and(|suffix| next_text.as_bytes().starts_with(suffix.as_bytes()))
    })
}
