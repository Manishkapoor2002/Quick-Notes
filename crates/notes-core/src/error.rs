use thiserror::Error;

/// Errors produced by `notes-core` domain logic, AST validation, and UTF-8 offset conversion.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CoreError {
    #[error("unsupported RichDoc version: {0}")]
    UnsupportedVersion(u32),

    #[error("invalid character range [{start}..{end}] for text of {char_len} chars")]
    InvalidCharRange {
        start: usize,
        end: usize,
        char_len: usize,
    },

    #[error("byte index {byte_idx} is not on a UTF-8 char boundary (len={byte_len})")]
    InvalidByteBoundary { byte_idx: usize, byte_len: usize },

    #[error("invalid heading level {0} (expected 1..=3)")]
    InvalidHeadingLevel(u8),

    #[error("JSON serialization error: {0}")]
    Json(String),
}

impl From<serde_json::Error> for CoreError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err.to_string())
    }
}
