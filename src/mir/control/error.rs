//! MIR-local neutral errors for verification, bytecode, and lowering.

use std::fmt;

/// Structural Control SSA verification failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyError(pub String);

/// Result alias for MIR verification helpers.
pub type VerifyResult<T> = Result<T, VerifyError>;

impl VerifyError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub fn message(&self) -> &str {
        &self.0
    }

    pub fn with_prefix(&self, prefix: &str) -> Self {
        Self(format!("{prefix}{}", self.0))
    }
}

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "verify error: {}", self.0)
    }
}

impl std::error::Error for VerifyError {}

/// Bytecode encode/decode failure, preserving the previous external category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodecError {
    Serialization(String),
    Verify(VerifyError),
}

/// Result alias for MORABC02 reader/writer helpers.
pub type CodecResult<T> = Result<T, CodecError>;

impl CodecError {
    pub fn serialization(message: impl Into<String>) -> Self {
        Self::Serialization(message.into())
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Serialization(message) => message,
            Self::Verify(error) => error.message(),
        }
    }

    pub fn with_prefix(&self, prefix: &str) -> Self {
        match self {
            Self::Serialization(message) => Self::Serialization(format!("{prefix}{message}")),
            Self::Verify(error) => Self::Verify(error.with_prefix(prefix)),
        }
    }
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Serialization(message) => write!(f, "serialization error: {message}"),
            Self::Verify(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for CodecError {}

/// HIR-to-Control lowering failure with its former external category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoweringError {
    Parse(String),
    Runtime(String),
    Other(String),
}

/// Result alias for HIR-to-Control lowering helpers.
pub type LoweringResult<T> = Result<T, LoweringError>;

impl LoweringError {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Parse(_) => "parse",
            Self::Runtime(_) => "runtime",
            Self::Other(_) => "other",
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Parse(message) | Self::Runtime(message) | Self::Other(message) => message,
        }
    }

    pub fn with_prefix(&self, prefix: &str) -> Self {
        match self {
            Self::Parse(message) => Self::Parse(format!("{prefix}{message}")),
            Self::Runtime(message) => Self::Runtime(format!("{prefix}{message}")),
            Self::Other(message) => Self::Other(format!("{prefix}{message}")),
        }
    }
}

impl fmt::Display for LoweringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(message) => write!(f, "parse error: {message}"),
            Self::Runtime(message) => write!(f, "{message}"),
            Self::Other(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for LoweringError {}

impl From<crate::common::dtype::ScalarError> for LoweringError {
    fn from(error: crate::common::dtype::ScalarError) -> Self {
        Self::Runtime(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mir_errors_preserve_messages_categories_and_prefixes() {
        let verify = VerifyError::new("bad CFG");
        assert_eq!(verify.message(), "bad CFG");
        assert_eq!(verify.to_string(), "verify error: bad CFG");
        assert_eq!(
            verify.with_prefix("ctx: ").to_string(),
            "verify error: ctx: bad CFG"
        );

        let codec = CodecError::serialization("corrupt payload");
        assert_eq!(codec.to_string(), "serialization error: corrupt payload");
        assert_eq!(
            codec.with_prefix("ctx: ").to_string(),
            "serialization error: ctx: corrupt payload"
        );
        assert_eq!(
            CodecError::Verify(verify.clone()).to_string(),
            "verify error: bad CFG"
        );

        for (error, expected, prefixed) in [
            (
                LoweringError::Parse("bad HIR".into()),
                "parse error: bad HIR",
                "parse error: ctx: bad HIR",
            ),
            (
                LoweringError::Runtime("bad runtime".into()),
                "bad runtime",
                "ctx: bad runtime",
            ),
            (
                LoweringError::Other("bad other".into()),
                "bad other",
                "ctx: bad other",
            ),
        ] {
            assert_eq!(error.to_string(), expected);
            assert_eq!(error.with_prefix("ctx: ").to_string(), prefixed);
        }
    }
}
