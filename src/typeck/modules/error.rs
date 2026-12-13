//! Typechecker-local errors for module source loading and parsing.

use std::fmt;

/// Neutral module source loading and parsing failure.
#[derive(Debug)]
pub enum ModuleError {
    Io(std::io::Error),
    Parse(String),
}

impl ModuleError {
    /// Return the underlying detail without an error-category prefix.
    pub fn message(&self) -> String {
        match self {
            Self::Io(error) => error.to_string(),
            Self::Parse(message) => message.clone(),
        }
    }
}

impl fmt::Display for ModuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "io error: {error}"),
            Self::Parse(message) => write!(f, "parse error: {message}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;
    use crate::test_support::TempFile;

    #[test]
    fn module_error_io_preserves_display_and_unprefixed_message() {
        let error = ModuleError::Io(io::Error::other("disk unavailable"));
        assert_eq!(error.to_string(), "io error: disk unavailable");
        assert_eq!(error.message(), "disk unavailable");
    }

    #[test]
    fn module_error_parse_preserves_display_and_unprefixed_message() {
        let error = ModuleError::Parse("unexpected token".to_string());
        assert_eq!(error.to_string(), "parse error: unexpected token");
        assert_eq!(error.message(), "unexpected token");
    }

    #[test]
    fn load_module_source_returns_local_io_error_without_display_prefix_in_message() {
        let file = TempFile::new("typeck_module_error", "missing.mora");
        let path = file.path().to_str().expect("temporary path is UTF-8");
        let error = crate::typeck::modules::load_module_source(path, None)
            .expect_err("missing module source must fail");
        let io_detail = std::fs::read_to_string(path)
            .expect_err("missing module source must fail")
            .to_string();

        assert!(matches!(error, ModuleError::Io(_)));
        assert_eq!(error.message(), io_detail);
        assert_eq!(error.to_string(), format!("io error: {io_detail}"));
    }
}
