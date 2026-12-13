//! Compiler and tooling version identity.

/// Version injected by `build.rs` from the Cargo package version.
pub const VERSION: &str = env!("MORAGIT_VERSION");
