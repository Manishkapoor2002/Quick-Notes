use std::fs;
use std::path::Path;

use rusqlite::Connection;
use rusqlite_migration::{M, Migrations};

use crate::error::DbError;

pub const CURRENT_SCHEMA_VERSION: u32 = 6;

const SCHEMA_V1: &str = r#"
CREATE TABLE folders (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE,
    color_hex  TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

CREATE TABLE notes (
    id                 INTEGER PRIMARY KEY,
    uuid               TEXT NOT NULL UNIQUE,
    folder_id          INTEGER REFERENCES folders(id) ON DELETE SET NULL,
    title              TEXT NOT NULL DEFAULT '',
    body_json          TEXT NOT NULL,
    plain_text         TEXT NOT NULL DEFAULT '',
    bg_color           TEXT,
    fg_color           TEXT,
    font_family        TEXT,
    font_size_pt       REAL,
    line_height        REAL,
    pixels_above_lines INTEGER,
    pixels_below_lines INTEGER,
    is_pinned          INTEGER NOT NULL DEFAULT 0,
    is_sticky_open     INTEGER NOT NULL DEFAULT 0,
    sticky_width       INTEGER NOT NULL DEFAULT 320,
    sticky_height      INTEGER NOT NULL DEFAULT 340,
    is_trashed         INTEGER NOT NULL DEFAULT 0,
    created_at         INTEGER NOT NULL,
    updated_at         INTEGER NOT NULL
);

CREATE TABLE tags (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
);

CREATE TABLE note_tags (
    note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    tag_id  INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (note_id, tag_id)
);

CREATE TABLE app_settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE VIRTUAL TABLE notes_fts USING fts5(
    title,
    plain_text,
    content='notes',
    content_rowid='id',
    tokenize='porter unicode61'
);

CREATE TRIGGER notes_ai AFTER INSERT ON notes BEGIN
    INSERT INTO notes_fts(rowid, title, plain_text)
    VALUES (new.id, new.title, new.plain_text);
END;

CREATE TRIGGER notes_ad AFTER DELETE ON notes BEGIN
    INSERT INTO notes_fts(notes_fts, rowid, title, plain_text)
    VALUES ('delete', old.id, old.title, old.plain_text);
END;

CREATE TRIGGER notes_au AFTER UPDATE OF title, plain_text ON notes BEGIN
    INSERT INTO notes_fts(notes_fts, rowid, title, plain_text)
    VALUES ('delete', old.id, old.title, old.plain_text);
    INSERT INTO notes_fts(rowid, title, plain_text)
    VALUES (new.id, new.title, new.plain_text);
END;
"#;

const SCHEMA_V2: &str = r#"
ALTER TABLE folders ADD COLUMN is_locked INTEGER NOT NULL DEFAULT 0;
ALTER TABLE notes ADD COLUMN is_locked INTEGER NOT NULL DEFAULT 0;
"#;

const SCHEMA_V3: &str = r#"
CREATE TABLE note_revisions (
    id             INTEGER PRIMARY KEY,
    note_id        INTEGER NOT NULL,
    title          TEXT NOT NULL DEFAULT '',
    body_json      TEXT NOT NULL,
    plain_text     TEXT NOT NULL DEFAULT '',
    change_summary TEXT NOT NULL DEFAULT '',
    is_manual      INTEGER NOT NULL DEFAULT 0,
    created_at     INTEGER NOT NULL
);
CREATE INDEX idx_note_revisions_note ON note_revisions(note_id, created_at DESC, id DESC);

CREATE TABLE folder_revisions (
    id             INTEGER PRIMARY KEY,
    folder_id      INTEGER NOT NULL,
    name           TEXT NOT NULL DEFAULT '',
    snapshot_json  TEXT NOT NULL,
    change_summary TEXT NOT NULL DEFAULT '',
    is_manual      INTEGER NOT NULL DEFAULT 0,
    created_at     INTEGER NOT NULL
);
CREATE INDEX idx_folder_revisions_folder ON folder_revisions(folder_id, created_at DESC, id DESC);
"#;

const SCHEMA_V4: &str = r#"
ALTER TABLE folders ADD COLUMN is_trashed INTEGER NOT NULL DEFAULT 0;
"#;

// Older databases cannot distinguish individually trashed notes. Leave
// those in Trash until explicitly restored instead of guessing their origin.
const SCHEMA_V5: &str = r#"
ALTER TABLE notes ADD COLUMN trashed_by_folder INTEGER REFERENCES folders(id) ON DELETE SET NULL;
"#;

const SCHEMA_V6: &str = r#"
ALTER TABLE notes ADD COLUMN has_checklist INTEGER NOT NULL DEFAULT 0;
ALTER TABLE notes ADD COLUMN preview TEXT NOT NULL DEFAULT '';

UPDATE notes SET has_checklist = 1
WHERE EXISTS (
    SELECT 1 FROM json_each(CASE WHEN json_valid(body_json) THEN body_json END, '$.blocks')
    WHERE json_extract(value, '$.type') = 'checklist'
);

UPDATE notes SET preview = CASE
    WHEN instr(plain_text, char(10)) > 0
        THEN substr(plain_text, 1, min(240, instr(plain_text, char(10)) - 1))
    ELSE substr(plain_text, 1, 240)
END;

CREATE INDEX IF NOT EXISTS idx_notes_active_sort
    ON notes(is_trashed, is_pinned DESC, updated_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_notes_folder_sort
    ON notes(is_trashed, folder_id, is_pinned DESC, updated_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_notes_pinned
    ON notes(updated_at DESC, id DESC)
    WHERE is_trashed = 0 AND is_pinned = 1;
CREATE INDEX IF NOT EXISTS idx_notes_checklist
    ON notes(is_pinned DESC, updated_at DESC, id DESC)
    WHERE is_trashed = 0 AND has_checklist = 1;
CREATE INDEX IF NOT EXISTS idx_notes_sticky_open
    ON notes(id)
    WHERE is_trashed = 0 AND is_sticky_open = 1 AND is_locked = 0;
CREATE INDEX IF NOT EXISTS idx_notes_trashed_by_folder
    ON notes(trashed_by_folder)
    WHERE trashed_by_folder IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_note_tags_tag
    ON note_tags(tag_id, note_id);
"#;

pub fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up(SCHEMA_V1),
        M::up(SCHEMA_V2),
        M::up(SCHEMA_V3),
        M::up(SCHEMA_V4),
        M::up(SCHEMA_V5),
        M::up(SCHEMA_V6),
    ])
}

/// Ensures `dir` exists and is locked to `0700` on Unix.
pub fn ensure_private_dir(dir: &Path) -> Result<(), DbError> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Sets `0600` permissions on `file` on Unix.
pub fn set_private_file_perms(file: &Path) -> Result<(), DbError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if file.exists() {
            fs::set_permissions(file, fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

/// Opens the SQLite database at `db_path`, applies WAL/durability PRAGMAs,
/// enforces `0700`/`0600` permissions, and runs pending migrations.
pub fn open_configured_connection(db_path: &Path) -> Result<Connection, DbError> {
    if let Some(parent) = db_path.parent() {
        ensure_private_dir(parent)?;
    }

    let mut conn = Connection::open(db_path)?;
    #[cfg(feature = "encryption")]
    {
        crate::crypto::apply_db_key(&conn)?;
    }
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = FULL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA cache_size = -16384;
         PRAGMA mmap_size = 67108864;
         PRAGMA temp_store = MEMORY;
         PRAGMA wal_autocheckpoint = 1000;",
    )?;

    let user_version: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if user_version > CURRENT_SCHEMA_VERSION {
        return Err(DbError::SchemaTooNew {
            found: user_version,
            supported: CURRENT_SCHEMA_VERSION,
        });
    }

    migrations().to_latest(&mut conn)?;
    set_private_file_perms(db_path)?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_too_new_returns_structured_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("future.db");
        {
            let conn = Connection::open(&db_path).expect("open");
            conn.execute_batch("PRAGMA user_version = 7;")
                .expect("set user_version");
        }
        let err = open_configured_connection(&db_path).expect_err("should reject schema v7");
        assert!(matches!(
            err,
            DbError::SchemaTooNew {
                found: 7,
                supported: CURRENT_SCHEMA_VERSION,
            }
        ));
    }
}
