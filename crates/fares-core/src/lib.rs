//! Shared building blocks for every tool in the suite.
//! Tools never depend on the CLI or GUI; both frontends depend on tools.

use thiserror::Error;

/// Common error type returned by all tools.
#[derive(Debug, Error)]
pub enum ToolError {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, ToolError>;

/// Metadata every tool exposes. A future GUI can use this to list tools.
pub trait Tool {
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str;
}
