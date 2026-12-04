//! Mechanical migration from legacy Mora syntax to the v2 surface.
//!
//! This module intentionally implements a small rule table rather than a full
//! corpus migrator. Every significant token must be consumed by a rule or the
//! migration fails with a structured diagnostic. Full-corpus migration remains
//! Task R4-3.

mod diagnostic;
mod rules;

pub use diagnostic::{MigrationDiagnostic, MigrationSpan};

/// Migrate the supported legacy syntax subset to its v2 spelling.
///
/// Unsupported significant tokens are never dropped: they produce diagnostics
/// containing half-open byte spans in both the old and partially migrated
/// source.
pub fn migrate_source(source: &str) -> Result<String, Vec<MigrationDiagnostic>> {
    rules::migrate(source)
}
