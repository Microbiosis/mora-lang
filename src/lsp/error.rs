//! LSP-local protocol errors projected into JSON-RPC responses.

use std::fmt;

/// A provider or routing failure that must be returned as a JSON-RPC error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspProtocolError(String);

impl LspProtocolError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub fn message(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for LspProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LspProtocolError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_error_preserves_runtime_style_message() {
        let error = LspProtocolError::new("document not found");
        assert_eq!(error.message(), "document not found");
        assert_eq!(error.to_string(), "document not found");
    }
}
