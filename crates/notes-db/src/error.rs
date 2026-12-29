use notes_core::CoreError;
use thiserror::Error;

/// Errors produced by the `notes-db` persistence, FTS5, and backup/restore layers.
#[derive(Debug, Error)]
pub enum DbError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("SQLite migration error: {0}")]
    Migration(#[from] rusqlite_migration::Error),

    #[error("core domain error: {0}")]
    Core(#[from] CoreError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("record not found: id {0}")]
    NotFound(i64),

    #[error("backup integrity check failed: {0}")]
    IntegrityCheckFailed(String),

    #[error("backup foreign key check failed ({0} violations)")]
    ForeignKeyCheckFailed(usize),

    #[error("backup note count mismatch: expected {expected}, found {actual}")]
    RowCountMismatch { expected: i64, actual: i64 },

    #[error("unsupported database schema version {0}")]
    UnsupportedSchemaVersion(u32),

    #[error(
        "database schema version {found} is newer than supported version {supported}; upgrade Quick Notes or restore a compatible backup"
    )]
    SchemaTooNew { found: u32, supported: u32 },

    #[error("Restore rollback failed. Preserve the live files and recovery directory {0:?}. {1}")]
    RollbackFailed(std::path::PathBuf, String),

    #[error("DB actor thread has stopped")]
    ActorStopped,
}
