//! Keyword classification shared by the v2 and lossless lexer views.

use super::{SyntaxKind, TokenKind};

pub(super) struct KeywordClassification {
    pub v2: Option<TokenKind>,
    pub legacy: Option<SyntaxKind>,
}

pub(super) fn classify(word: &str) -> KeywordClassification {
    let classification = match word {
        "let" => (Some(TokenKind::Let), Some(SyntaxKind::LetKw)),
        "fn" => (Some(TokenKind::Fn), Some(SyntaxKind::FnKw)),
        "if" => (Some(TokenKind::If), Some(SyntaxKind::IfKw)),
        "else" => (Some(TokenKind::Else), Some(SyntaxKind::ElseKw)),
        "for" => (Some(TokenKind::For), Some(SyntaxKind::ForKw)),
        "in" => (Some(TokenKind::In), Some(SyntaxKind::InKw)),
        "match" => (Some(TokenKind::Match), Some(SyntaxKind::MatchKw)),
        "return" => (Some(TokenKind::Return), Some(SyntaxKind::ReturnKw)),
        "break" => (Some(TokenKind::Break), Some(SyntaxKind::BreakKw)),
        "continue" => (Some(TokenKind::Continue), Some(SyntaxKind::ContinueKw)),
        "loop" => (Some(TokenKind::Loop), Some(SyntaxKind::LoopKw)),
        "true" => (Some(TokenKind::True), Some(SyntaxKind::TrueKw)),
        "false" => (Some(TokenKind::False), Some(SyntaxKind::FalseKw)),
        "nil" => (Some(TokenKind::Nil), Some(SyntaxKind::NilKw)),
        "struct" => (Some(TokenKind::Struct), Some(SyntaxKind::StructKw)),
        "enum" => (Some(TokenKind::Enum), Some(SyntaxKind::EnumKw)),
        "type" => (Some(TokenKind::Type), Some(SyntaxKind::TypeKw)),
        "dyn" => (Some(TokenKind::Dyn), Some(SyntaxKind::DynKw)),
        "Self" => (Some(TokenKind::Self_), Some(SyntaxKind::SelfKw)),
        "as" => (Some(TokenKind::As), Some(SyntaxKind::AsKw)),
        "with" => (Some(TokenKind::With), Some(SyntaxKind::WithKw)),
        "macro" => (Some(TokenKind::Macro), Some(SyntaxKind::MacroKw)),
        "quote" => (Some(TokenKind::Quote), Some(SyntaxKind::QuoteKw)),

        "mut" => (Some(TokenKind::Mut), Some(SyntaxKind::MutKw)),
        "mod" => (Some(TokenKind::Mod), Some(SyntaxKind::ModKw)),
        "use" => (Some(TokenKind::Use), Some(SyntaxKind::UseKw)),
        "pub" => (Some(TokenKind::Pub), Some(SyntaxKind::PubKw)),
        "const" => (Some(TokenKind::Const), None),
        "trait" => (Some(TokenKind::Trait), None),
        "impl" => (Some(TokenKind::Impl), None),
        "while" => (Some(TokenKind::While), None),
        "effect" => (Some(TokenKind::Effect), None),
        "pure" => (Some(TokenKind::Pure), None),
        "io" => (Some(TokenKind::Io), None),
        "async" => (Some(TokenKind::Async), None),
        "stm" => (Some(TokenKind::Stm), None),
        "perform" => (Some(TokenKind::Perform), None),
        "handle" => (Some(TokenKind::Handle), None),
        "spawn" => (Some(TokenKind::Spawn), None),
        "channel" => (Some(TokenKind::Channel), None),
        "select" => (Some(TokenKind::Select), None),
        "context" => (Some(TokenKind::Context), None),
        "sleep" => (Some(TokenKind::Sleep), None),
        "kernel" => (Some(TokenKind::Kernel), None),
        "shared" => (Some(TokenKind::Shared), None),
        "sync_threads" => (Some(TokenKind::SyncThreads), None),
        "launch" => (Some(TokenKind::Launch), None),
        "unpack" => (Some(TokenKind::Unpack), None),
        "quasiquote" => (Some(TokenKind::Quasiquote), None),
        "where" => (Some(TokenKind::Where), None),

        "task" => (None, Some(SyntaxKind::TaskKw)),
        "then" => (None, Some(SyntaxKind::ThenKw)),
        "end" => (None, Some(SyntaxKind::EndKw)),
        "do" => (None, Some(SyntaxKind::DoKw)),
        "import" => (None, Some(SyntaxKind::ImportKw)),
        _ => (None, None),
    };
    KeywordClassification {
        v2: classification.0,
        legacy: classification.1,
    }
}

/// Looks up a v2 keyword, returning `None` for identifiers.
pub fn keyword(word: &str) -> Option<TokenKind> {
    classify(word).v2
}

pub(crate) fn legacy_keyword(word: &str) -> Option<SyntaxKind> {
    classify(word).legacy
}

/// Keyword classification for the production lossless CST.
///
/// The migration scanner keeps the removed spellings classified so it can
/// project them to v2 before parsing. The production CST must not retain that
/// compatibility surface.
pub(crate) fn lossless_keyword(word: &str) -> Option<SyntaxKind> {
    match legacy_keyword(word) {
        Some(
            SyntaxKind::TaskKw
            | SyntaxKind::ImportKw
            | SyntaxKind::ThenKw
            | SyntaxKind::EndKw
            | SyntaxKind::DoKw,
        ) => None,
        kind => kind,
    }
}
