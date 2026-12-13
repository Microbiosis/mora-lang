//! Mechanical migration from legacy Mora syntax to the v2 surface.
//!
//! The strict rule table handles the original migration skeleton. The CST-guided
//! corpus pass adds the complete block/declaration grammar without weakening the
//! skeleton's fail-closed diagnostics.

mod corpus;
mod diagnostic;
mod projection;
mod rules;

pub use diagnostic::{MigrationDiagnostic, MigrationSpan};

/// Migrate the supported legacy syntax subset to its v2 spelling.
///
/// Unsupported significant tokens are never dropped: they produce diagnostics
/// containing half-open byte spans in both the old and partially migrated
/// source.
pub fn migrate_source(source: &str) -> Result<String, Vec<MigrationDiagnostic>> {
    match rules::migrate(source) {
        Ok(migrated) => Ok(migrated),
        Err(rule_diagnostics) => match corpus::migrate(source) {
            Ok(migrated) => Ok(migrated),
            Err(_) => Err(rule_diagnostics),
        },
    }
}
