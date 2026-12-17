//! CST → HIR 翻译：表达式 / 语句 / 声明。
//!
//! 结构来源是 Red-Green CST（crate::syntax）。翻译显式失败而不是猜测：
//! 无法确定语义的构造返回错误字符串，由 parse_hir 汇总，绝不产出假结构。
//!
//! 表达式三层：前缀链（主表达式 + 后缀调用/字段/下标）→ 同层二元左结合折叠 → 一元前缀。
//! 优先级体现在「右操作数被包成新的 Expr 节点」上，因此左结合与幂运算右结合共用同一段折叠代码。

// 翻译器是机械的节点分派：嵌套 if 让「先判类型、再判内容」的层次显式可读，
// 折叠成 let-chain 反而把两个不同性质的判断压进一行；标量转换处的 into_iter
// 是为了对 Vec 与迭代器两种形状保持同一调用写法。
#![allow(
    clippy::collapsible_if,
    clippy::while_let_loop,
    clippy::useless_conversion
)]

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use crate::common::diagnostic::Diagnostic;
use crate::common::ids::SourceId;
use crate::common::kernel_ir::{KernelParam, KernelParamType, KernelScalarType, KernelSharedArray};
use crate::common::types::EffectRow;
use crate::common::types::TypeHint;
use crate::common::{BinaryOp, Literal, Span};
use crate::hir::error::HirLowerError;
use crate::hir::id::NodeIdGen;
use crate::hir::node::{
    HirBuiltinOp, HirCallee, HirEnumVariant, HirExpr, HirExprKind, HirImplMethod, HirMatchArm,
    HirParam, HirPattern, HirPlace, HirSelectArm, HirSliceAxis, HirSpawnTarget, HirStmt,
    HirStmtKind, HirStructField, HirTraitMethod, LabelId,
};
use crate::hir::program::HirProgram;
use crate::hir::scope::MacroScopeSet;
use crate::hir::span::HirSpan;
use crate::hir::type_syntax::TypeCtx;
use crate::hir::where_clause::WherePredicate;
use crate::syntax::SyntaxKind;
use crate::syntax::green::GreenNode;
use crate::syntax::red::{SyntaxElement, SyntaxNode, SyntaxToken};

/// HIR 表达式的递归深度上限。
///
/// 依据：HIR 比源码多一层 `Expr` 包装（`UnaryExpr -> Expr -> UnaryExpr ...`，
/// 左结合二元/Pipe 链同理），实测**每个源码层约合 2 层 HIR 递归**。既有实现把
/// 450 层一元表达式与 450 层加法链判为合法（`w2_3_continuations_and_tco`，
/// 历史 `MAX_NESTING_DEPTH = 512` 只数括号/token 层），而 2000 层
/// `|>` 管道必须得到清晰的编译期诊断（exit 2）。取 1200（实测：450 层一元≈900 HIR 层、450 层加法≈900 层；2000 层管道≈2000+ 层）：450 层（≈900 HIR
/// 层）通过；2000 层（≈4000 HIR 层）在上限处报错。递归 HIR 翻译在该深度内需要
/// 足够 OS 栈，CLI 因此在显式 16 MiB 栈工作线程上运行（见 `src/main.rs`）。
pub const MAX_EXPR_NESTING: usize = 1200;

pub struct Lower<'a> {
    pub ids: &'a mut NodeIdGen,
    pub source: &'a str,
    /// 翻译错误；位置为 HIR 的 0 基行列（[HirLowerError::span]）。
    pub errors: Vec<HirLowerError>,
    /// 可恢复的生产诊断；HIR 保留结构，但 TypedHirProgram 必须拒绝。
    pub diagnostics: Vec<Diagnostic>,
    source_id: SourceId,
    /// 当前表达式递归深度（见 [`MAX_EXPR_NESTING`]）。
    expr_depth: usize,
    /// 当前作用域内可用的泛型参数名（声明头声明的 + 外层 impl/trait 继承的）。
    ///
    /// 类型注解里的裸名只有在作用域内才会被解析成刚性类型变量
    /// （`Type::TypeVar(TypeVarId::Rigid(name))`），否则保留为具名类型。作用域随
    /// 声明进入/退出显式保存与恢复，不做隐式全局推断。
    generic_params: Vec<String>,
    /// 本程序已声明的 effect 标签；函数类型效果行解析据此区分标签与元组分隔符。
    effect_names: HashSet<String>,
    /// P6-3C declaration-keyed `where` dimension guards.
    where_predicates: BTreeMap<String, Vec<WherePredicate>>,
    /// P6-4: trait name -> `out` generic parameter names in declaration order.
    trait_out_params: BTreeMap<String, Vec<String>>,
    /// M1-1: synthetic binding counter for tuple destructuring desugaring.
    desugar_counter: usize,
}

mod expr;
mod stmt;
mod type_ref;
mod where_clause;

use stmt::is_expr_kind;

impl<'a> Lower<'a> {
    pub fn new(ids: &'a mut NodeIdGen, source: &'a str) -> Self {
        Self::with_source_id(ids, source, SourceId::fresh())
    }

    pub(crate) fn with_source_id(
        ids: &'a mut NodeIdGen,
        source: &'a str,
        source_id: SourceId,
    ) -> Self {
        Self {
            ids,
            source,
            errors: Vec::new(),
            diagnostics: Vec::new(),
            source_id,
            expr_depth: 0,
            generic_params: Vec::new(),
            effect_names: HashSet::new(),
            where_predicates: BTreeMap::new(),
            trait_out_params: BTreeMap::new(),
            desugar_counter: 0,
        }
    }

    fn span(&self, offset: u32) -> Span {
        offset_to_span(self.source, offset as usize)
    }

    fn fail(&mut self, node: &SyntaxNode, message: &str) {
        let span = self.span(node.text_range().0);
        self.errors.push(HirLowerError::new(Some(span), message));
    }

    /// 按字节偏移上报翻译错误（模式 / 切片这类只有 token、没有子节点可定位的位置）。
    fn fail_at(&mut self, offset: u32, message: &str) {
        let span = self.span(offset);
        self.errors.push(HirLowerError::new(Some(span), message));
    }

    fn char_end(&self, start: usize) -> usize {
        self.source[start..]
            .chars()
            .next()
            .map_or(start, |ch| start + ch.len_utf8())
    }

    fn expr_node(&mut self, offset: u32, kind: HirExprKind) -> HirExpr {
        let start = offset as usize;
        HirExpr::new(
            self.ids.alloc(),
            HirSpan::at_range(
                self.source_id,
                start,
                self.char_end(start),
                self.span(offset),
            ),
            MacroScopeSet::empty(),
            kind,
        )
    }

    fn stmt_node(&mut self, offset: u32, kind: HirStmtKind) -> HirStmt {
        let start = offset as usize;
        HirStmt::new(
            self.ids.alloc(),
            HirSpan::at_range(
                self.source_id,
                start,
                self.char_end(start),
                self.span(offset),
            ),
            MacroScopeSet::empty(),
            kind,
        )
    }

    fn block(&mut self, offset: u32, stmts: Vec<HirStmt>) -> HirStmt {
        self.stmt_node(offset, HirStmtKind::Block(stmts))
    }

    fn first_expr_child(&mut self, node: &SyntaxNode) -> Option<HirExpr> {
        for element in node.children() {
            if let SyntaxElement::Node(child) = element {
                if is_expr_kind(child.kind()) {
                    if let Some(expr) = self.lower_expr(&child) {
                        return Some(expr);
                    }
                }
            }
        }
        None
    }
}

impl<'a> Lower<'a> {
    /// 一个字段上的编译期 `#[tag(k=v, flag, ...)]` 元数据。
    fn lower_field_tags(&mut self, field: &SyntaxNode) -> Vec<(String, String)> {
        let tokens: Vec<std::sync::Arc<SyntaxToken>> = field
            .descendant_tokens()
            .into_iter()
            .filter(|token| !token.kind().is_trivia())
            .collect();
        let mut tags: Vec<(String, String)> = Vec::new();
        let mut index = 0usize;
        while index + 2 < tokens.len() {
            let hash_form = tokens[index].kind() == SyntaxKind::Hash
                && tokens[index + 1].kind() == SyntaxKind::LBracket
                && tokens[index + 2].kind() == SyntaxKind::Ident
                && tokens[index + 2].text() == "tag";
            if !hash_form {
                index += 1;
                continue;
            }
            index += 3;
            if tokens.get(index).map(|token| token.kind()) != Some(SyntaxKind::LParen) {
                continue;
            }
            index += 1;
            while index < tokens.len() && tokens[index].kind() != SyntaxKind::RParen {
                if tokens[index].kind() == SyntaxKind::Comma {
                    index += 1;
                    continue;
                }
                let key_token = tokens[index].clone();
                if key_token.kind() != SyntaxKind::Ident {
                    self.fail_at(key_token.offset(), "#[tag] 的键必须是标识符");
                    break;
                }
                let key = key_token.text().to_string();
                index += 1;
                let value = if tokens.get(index).map(|token| token.kind())
                    == Some(SyntaxKind::Assign)
                {
                    index += 1;
                    let Some(value_token) = tokens.get(index).cloned() else {
                        self.fail_at(key_token.offset(), "#[tag] 的值缺少 token");
                        break;
                    };
                    index += 1;
                    match self.tag_value_text(&value_token) {
                        Some(value) => value,
                        None => {
                            self.fail_at(value_token.offset(), "#[tag] 的值必须是字面量或标识符");
                            continue;
                        }
                    }
                } else {
                    "true".to_string()
                };
                if tags.iter().any(|(existing, _)| existing == &key) {
                    self.fail_at(key_token.offset(), &format!("#[tag] 的键 {key} 重复"));
                    continue;
                }
                tags.push((key, value));
            }
            if index < tokens.len() && tokens[index].kind() == SyntaxKind::RParen {
                index += 1;
            }
            if tokens.get(index).map(|token| token.kind()) == Some(SyntaxKind::RBracket) {
                index += 1;
            }
        }
        tags
    }

    /// `#[tag]` 值 token 的文本。
    fn tag_value_text(&mut self, token: &SyntaxToken) -> Option<String> {
        match token.kind() {
            SyntaxKind::StringLit
            | SyntaxKind::CharLit
            | SyntaxKind::IntLit
            | SyntaxKind::FloatLit
            | SyntaxKind::TypedIntLit
            | SyntaxKind::TypedFloatLit => {
                let literal = crate::hir::literal_syntax::parse_literal(
                    token.kind(),
                    token.text(),
                    self.span(token.offset()),
                )
                .ok()?;
                Some(match literal {
                    Literal::String(value, _) => value,
                    Literal::Char(value, _) => value.to_string(),
                    Literal::Int(value, _) | Literal::TypedInt(value, _, _) => value.to_string(),
                    Literal::Float(value, _) | Literal::TypedFloat(value, _, _) => {
                        value.to_string()
                    }
                    Literal::Bool(value, _) => value.to_string(),
                    _ => return None,
                })
            }
            SyntaxKind::TrueKw => Some("true".to_string()),
            SyntaxKind::FalseKw => Some("false".to_string()),
            SyntaxKind::Ident => Some(token.text().to_string()),
            _ => None,
        }
    }
}

/// 字节偏移 → （行, 列）。
pub fn offset_to_span(source: &str, offset: usize) -> Span {
    let offset = offset.min(source.len());
    let (mut line, mut line_start) = (0usize, 0usize);
    for (index, ch) in source.char_indices() {
        if index >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            line_start = index + 1;
        }
    }
    Span::new(line, offset - line_start)
}

/// 二元运算符映射（与解析器的 InfixOp 一致）。
pub fn binary_op(kind: SyntaxKind, _text: &str) -> Option<BinaryOp> {
    Some(match kind {
        SyntaxKind::Plus => BinaryOp::Add,
        SyntaxKind::Minus => BinaryOp::Sub,
        SyntaxKind::Star => BinaryOp::Mul,
        SyntaxKind::Slash => BinaryOp::Div,
        SyntaxKind::Percent => BinaryOp::Mod,
        SyntaxKind::StarStar => BinaryOp::Pow,
        SyntaxKind::At => BinaryOp::MatMul,
        SyntaxKind::EqEq => BinaryOp::Equal,
        SyntaxKind::NotEq => BinaryOp::NotEqual,
        SyntaxKind::Less => BinaryOp::Less,
        SyntaxKind::Greater => BinaryOp::Greater,
        SyntaxKind::LessEq => BinaryOp::LessEqual,
        SyntaxKind::GreaterEq => BinaryOp::GreaterEqual,
        SyntaxKind::Shl => BinaryOp::Shl,
        SyntaxKind::Shr => BinaryOp::Shr,
        SyntaxKind::Caret => BinaryOp::BitXor,
        SyntaxKind::Pipe => BinaryOp::BitOr,
        SyntaxKind::Amp => BinaryOp::BitAnd,
        _ => return None,
    })
}

/// 入口：解析源码并翻译为 HIR（已定稿签名）。
///
/// 成功时给出完整的 [`HirProgram`]；失败时给出全部 [`HirLowerError`]，**不返回
/// 半成品程序**——「有错误仍可继续使用部分 HIR」会让调用方在不可信的树上做
/// 类型检查/降低。调用方按需把错误排版成诊断（[Display](std::fmt::Display)
/// 已含 1 基行列，与 CLI 既有文本一致）。
///
/// 词法诊断与规模超限（深嵌套 / 超长单行）在构造 CST 之前由
/// [crate::syntax::precheck_errors] 给出：这些输入不应进入递归下降，
/// 也不应把「为什么错」降级成无信息量的通用信息；它们包装为 `span: None`
/// 的错误（消息本身已带 1 基行列）。
pub fn parse_hir(source: &str, ids: &mut NodeIdGen) -> Result<HirProgram, Vec<HirLowerError>> {
    parse_hir_with_source_id(SourceId::fresh(), source, ids)
}

/// 带真实来源身份的 HIR 构造入口；CST 与 HIR 诊断共享同一个 `SourceId`。
pub fn parse_hir_with_source_id(
    source_id: SourceId,
    source: &str,
    ids: &mut NodeIdGen,
) -> Result<HirProgram, Vec<HirLowerError>> {
    let cst = Arc::new(crate::syntax::parse_green_with_source_id(source_id, source));
    parse_hir_from_cst(&cst, source, ids)
}

/// Lowers the supplied CST without retokenizing or rebuilding it.
///
/// The red-tree root shares the exact green-tree allocation, so pipeline and LSP
/// consumers keep one CST identity from parsing through HIR construction.
pub(crate) fn parse_hir_from_cst(
    cst: &Arc<GreenNode>,
    source: &str,
    ids: &mut NodeIdGen,
) -> Result<HirProgram, Vec<HirLowerError>> {
    let precheck = crate::syntax::precheck_errors(source);
    if !precheck.is_empty() {
        return Err(precheck
            .into_iter()
            .map(|message| HirLowerError::new(None, message))
            .collect());
    }
    let root = SyntaxNode::new_root_arc(Arc::clone(cst));
    lower_hir_from_root(&root, source, ids)
}

impl Lower<'_> {
    fn record_where_clause(&mut self, node: &SyntaxNode, key: String) {
        let clause = node
            .children()
            .into_iter()
            .find_map(|element| match element {
                SyntaxElement::Node(child) if child.kind() == SyntaxKind::WhereClause => {
                    Some(child)
                }
                _ => None,
            });
        let Some(clause) = clause else {
            return;
        };
        match where_clause::parse_where_clause_node(clause.as_ref()) {
            Ok(predicates) if !predicates.is_empty() => {
                self.where_predicates.insert(key, predicates);
            }
            Ok(_) => {}
            Err(message) => self.fail(clause.as_ref(), message),
        }
    }

    fn seed_effect_names(&mut self, root: &Arc<SyntaxNode>) {
        let mut stack = vec![Arc::clone(root)];
        while let Some(node) = stack.pop() {
            if node.kind() == SyntaxKind::EffectSig {
                let name = self.declared_name(node.as_ref(), "effect");
                if !name.is_empty() {
                    self.effect_names.insert(name);
                }
            }
            for element in node.children() {
                if let SyntaxElement::Node(child) = element {
                    stack.push(child);
                }
            }
        }
    }
}

fn lower_hir_from_root(
    root: &Arc<SyntaxNode>,
    source: &str,
    ids: &mut NodeIdGen,
) -> Result<HirProgram, Vec<HirLowerError>> {
    let source_id = root.green().source_id();
    let mut lower = Lower::with_source_id(ids, source, source_id);
    lower.seed_effect_names(root);
    let stmts = lower.lower_stmt_list(root);
    if lower.errors.is_empty() {
        let mut program = HirProgram::new(stmts);
        program.where_predicates = lower.where_predicates;
        program.trait_out_params = lower.trait_out_params;
        for diagnostic in lower.diagnostics {
            program.push_diagnostic(diagnostic);
        }
        Ok(program)
    } else {
        Err(lower.errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::types::{Type, TypeVarId};
    use crate::hir::NodeIdGen;

    fn lower(source: &str) -> Vec<HirStmt> {
        let mut ids = NodeIdGen::new();
        parse_hir(source, &mut ids)
            .unwrap_or_else(|errors| panic!("HIR 翻译必须成功: {errors:?}"))
            .stmts
    }

    fn find(stmts: &[HirStmt], pred: impl Fn(&HirStmtKind) -> bool) -> &HirStmt {
        stmts
            .iter()
            .find(|stmt| pred(&stmt.kind))
            .expect("测试程序里必须有目标声明")
    }

    fn is_rigid(ty: Option<&Type>, expected: &str) -> bool {
        matches!(ty, Some(Type::TypeVar(TypeVarId::Rigid(name))) if name == expected)
    }

    #[test]
    fn enum_type_params_reach_hir_and_payload_vars_are_rigid() {
        let stmts = lower("enum R<T> {\nOk(T)\nErr(string)\n}\n");
        let enum_stmt = find(&stmts, |kind| matches!(kind, HirStmtKind::EnumDef { .. }));
        let HirStmtKind::EnumDef {
            type_params,
            variants,
            ..
        } = &enum_stmt.kind
        else {
            unreachable!("上面已按 EnumDef 过滤");
        };
        assert_eq!(type_params, &vec!["T".to_string()]);
        assert!(is_rigid(Some(variants[0].payload_types[0].to_type()), "T"));
    }

    #[test]
    fn struct_const_params_and_impl_header_are_structural() {
        let source = "struct L < const IN: int, const OUT: int > {\nx: int\n}\nimpl < const IN: int, const OUT: int > L < IN, OUT > {\nfn f(self) -> int {\nreturn 1\n}\n}\n";
        let stmts = lower(source);
        let struct_stmt = find(&stmts, |kind| matches!(kind, HirStmtKind::StructDef { .. }));
        let HirStmtKind::StructDef {
            type_params,
            const_params,
            ..
        } = &struct_stmt.kind
        else {
            unreachable!("上面已按 StructDef 过滤");
        };
        assert!(type_params.is_empty());
        assert_eq!(const_params, &vec!["IN".to_string(), "OUT".to_string()]);

        let impl_stmt = find(&stmts, |kind| matches!(kind, HirStmtKind::ImplDef { .. }));
        let HirStmtKind::ImplDef {
            target_type,
            target_generics,
            const_params,
            ..
        } = &impl_stmt.kind
        else {
            unreachable!("上面已按 ImplDef 过滤");
        };
        assert_eq!(const_params, &vec!["IN".to_string(), "OUT".to_string()]);
        // 头部按结构解析：目标类型只留名字，泛型实参逐项解析成刚性参数。
        assert_eq!(target_type, "L");
        assert_eq!(target_generics.len(), 2);
        assert!(is_rigid(Some(target_generics[0].to_type()), "IN"));
        assert!(is_rigid(Some(target_generics[1].to_type()), "OUT"));
    }

    #[test]
    fn generic_fn_params_and_return_types_are_rigid() {
        let stmts = lower("fn id<T>(x: T) -> T {\nreturn x\n}\n");
        let fn_stmt = find(&stmts, |kind| matches!(kind, HirStmtKind::FnDef { .. }));
        let HirStmtKind::FnDef {
            type_params,
            params,
            return_type,
            ..
        } = &fn_stmt.kind
        else {
            unreachable!("上面已按 FnDef 过滤");
        };
        assert_eq!(type_params, &vec!["T".to_string()]);
        assert!(is_rigid(
            params[0].type_hint.as_ref().map(|hint| hint.to_type()),
            "T"
        ));
        assert!(is_rigid(
            return_type.as_ref().map(|hint| hint.to_type()),
            "T"
        ));
    }

    #[test]
    fn trait_impl_header_separates_trait_name_and_target() {
        let source = "trait Concat {\nfn concat(self, other: any) -> any\n}\nstruct M {\n}\nimpl Concat for M {\nfn concat(self, other: any) -> any {\nreturn self\n}\n}\n";
        let stmts = lower(source);
        let impl_stmt = find(&stmts, |kind| matches!(kind, HirStmtKind::ImplDef { .. }));
        let HirStmtKind::ImplDef {
            trait_name,
            target_type,
            ..
        } = &impl_stmt.kind
        else {
            unreachable!("上面已按 ImplDef 过滤");
        };
        // `for` 是关键字 token：按结构解析时仍要识别，trait 名与目标类型不能互换。
        assert_eq!(trait_name.as_deref(), Some("Concat"));
        assert_eq!(target_type, "M");
    }

    #[test]
    fn trait_and_trait_method_type_params_are_recorded() {
        let stmts = lower("trait C<T> {\nfn run<U>(self, x: U) -> T\n}\n");
        let trait_stmt = find(&stmts, |kind| matches!(kind, HirStmtKind::TraitDef { .. }));
        let HirStmtKind::TraitDef {
            type_params,
            methods,
            ..
        } = &trait_stmt.kind
        else {
            unreachable!("上面已按 TraitDef 过滤");
        };
        assert_eq!(type_params, &vec!["T".to_string()]);
        assert_eq!(methods[0].type_params, vec!["U".to_string()]);
        assert!(is_rigid(
            methods[0].return_type.as_ref().map(|hint| hint.to_type()),
            "T"
        ));
        assert!(is_rigid(
            methods[0].params[1]
                .type_hint
                .as_ref()
                .map(|hint| hint.to_type()),
            "U"
        ));
    }

    #[test]
    fn hir_lowering_reuses_supplied_cst() {
        let source_id = SourceId::new(113);
        let cst = std::sync::Arc::new(crate::syntax::parse_green_with_source_id(
            source_id,
            "let y = 2",
        ));
        let mut ids = NodeIdGen::new();
        let hir = parse_hir_from_cst(&cst, "let x = 1", &mut ids)
            .expect("the supplied CST must lower without reparsing");
        let HirStmtKind::Let { name, .. } = &hir.stmts[0].kind else {
            panic!("fixture must lower to a let statement");
        };
        assert_eq!(name, "y");
        assert!(
            hir.walk()
                .all(|node| node.span().source_span.source_id() == source_id)
        );
    }
}
