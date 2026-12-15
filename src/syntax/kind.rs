//! 无损词法分类：每一个源字节恰好属于一个 `SyntaxKind` token。

/// 词法层种类。所有 trivia（空白、换行、注释）与错误片段都是一等 token，
/// 因此 `SOURCE_FILE` 的全部子 token 文本拼接严格等于源码。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SyntaxKind {
    // ── 结构节点 ──
    SourceFile,
    /// 无法被任何构造消费的 token（容错恢复的落点）。
    ErrorNode,

    // 声明
    FnDef,
    ParamList,
    Param,
    StructDef,
    FieldDef,
    EnumDef,
    VariantDef,
    TraitDef,
    ImplDef,
    TypeAliasDef,
    ModuleDecl,
    UseDecl,
    MacroDef,
    KernelDef,
    /// `shared name: [dtype; len]`：kernel 体的工作组共享内存声明。
    KernelSharedDecl,
    PublicDecl,

    // 语句
    LetStmt,
    AssignStmt,
    /// `object[index] = value`：下标赋值（HIR 已有 `IndexAssign` 变体）。
    IndexAssign,
    IfExpr,
    ElseBranch,
    ForStmt,
    WhileStmt,
    MatchExpr,
    MatchArm,
    /// match 分支的 `when <expr>` 守卫（箭头之前的条件表达式）。
    MatchGuard,
    /// `unpack e as x: Tensor<D, S, Dev>, ... in body [else fallback] end`：存在类型解包。
    UnpackExpr,
    /// `unpack` 的单条绑定 `expr as ident: TypeRef`。
    UnpackBinding,
    ReturnStmt,
    BreakStmt,
    ContinueStmt,
    BlockStmt,
    SelectStmt,
    /// `eval ["name"] given[, expect...]` 断言语句（α.8 Eval 原语，语句值=given）。
    EvalAssertStmt,
    /// `aggregate name, value` 聚合贡献语句（贡献值表达式即语句值）。
    AggregateStmt,
    EffectSig,
    DeferStmt,
    NoGradStmt,
    TransactionStmt,

    // 表达式
    Expr,
    CallExpr,
    ArgList,
    NamedArg,
    MethodCallExpr,
    FieldExpr,
    IndexExpr,
    SliceExpr,
    BinaryExpr,
    UnaryExpr,
    ParenExpr,
    TupleExpr,
    ListExpr,
    DictExpr,
    StructLitExpr,
    ClosureExpr,
    /// `spawn <expr>`：表达式位置的并发任务构造（目标闭包/调用/任意表达式）。
    SpawnExpr,
    /// `perform Effect(args)`：代数效果请求。
    PerformExpr,
    /// `handle Effect { body } { handler }`：代数效果处理器。
    HandleExpr,
    /// `handle` 的 body 块（花括号形式，语句序列）。
    HandleBody,
    /// `handle` 的 handler 块（花括号形式，语句序列）。
    HandleHandler,
    PipelineExpr,
    PathExpr,
    IfCondExpr,
    QuoteExpr,
    QuasiquoteExpr,
    UnitExpr,

    // 类型与模式（结构子树；语义解析在 Stage B 的 HIR lowering）
    TypeRef,
    TypeList,
    GenericArgs,
    /// `where` declaration guard clause (`where H % KV == 0`).
    WhereClause,
    PatternList,
    PatternRef,
    /// 函数/方法签名 `!` 之后的显式 effect row：`pure`、标签集合、`..r` 行变量。
    EffectRowSpec,

    // ── trivia ──
    Whitespace,
    Newline,
    Comment,
    /// 无法归类的字节（至少消费一个字符，保证扫描前进）。
    Error,

    // ── 标识符与关键字 ──
    Ident,
    LetKw,
    TaskKw,
    IfKw,
    ThenKw,
    ElseKw,
    EndKw,
    ReturnKw,
    TrueKw,
    FalseKw,
    NilKw,
    ForKw,
    InKw,
    ImportKw,
    MatchKw,
    FnKw,
    ModKw,
    UseKw,
    PubKw,
    MutKw,
    AsKw,
    DoKw,
    BreakKw,
    ContinueKw,
    MacroKw,
    QuoteKw,
    LoopKw,
    WithKw,
    DynKw,
    SelfKw,
    TypeKw,
    EnumKw,
    StructKw,

    // ── 字面量 ──
    IntLit,
    FloatLit,
    TypedIntLit,
    TypedFloatLit,
    StringLit,
    BytesLit,
    CharLit,
    Lifetime,

    // ── 运算符与标点（最长匹配） ──
    Plus,
    Minus,
    Star,
    StarStar,
    Slash,
    Percent,
    Assign,
    EqEq,
    NotEq,
    Greater,
    Less,
    GreaterEq,
    LessEq,
    Shl,
    Shr,
    Caret,
    Pipe,
    PipeArrow,
    Or,
    Bang,
    At,
    Arrow,
    FatArrow,
    Question,
    ColonColon,
    Backtick,
    CommaComma,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Dot,
    DotDot,
    DotDotDot,
    Comma,
    Colon,
    Semicolon,
    Amp,
    AmpMut,
    Hash,
}

impl SyntaxKind {
    pub fn is_trivia(self) -> bool {
        matches!(
            self,
            SyntaxKind::Whitespace | SyntaxKind::Newline | SyntaxKind::Comment
        )
    }

    /// Production CST keyword classification (removed spellings return `None`).
    pub fn keyword(word: &str) -> Option<SyntaxKind> {
        crate::syntax::lexer::lossless_keyword(word)
    }
}
