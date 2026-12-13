//! Neutral RFC 8259 JSON AST, iterative parser, serializer, and errors.

mod builder;
mod error;
mod parser;
mod serializer;
mod value;

pub use builder::JsonBuilder;
pub use error::JsonError;
pub use parser::{JsonParser, MAX_JSON_DEPTH, parse, parse_json_with};
pub use serializer::{escape_json_string, to_string, write_escaped_json_string};
pub use value::JsonValue;

#[cfg(test)]
mod tests;
