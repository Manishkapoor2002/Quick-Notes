use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::rich_doc::RichDoc;

/// Folder for organizing notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub id: i64,
    pub name: String,
    pub color_hex: Option<String>,
    pub sort_order: i32,
    pub is_locked: bool,
    #[serde(default)]
    pub is_trashed: bool,
    pub created_at: i64,
}

/// Tag label attached to notes via `note_tags`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub note_count: i64,
}

/// Per-note visual and typographic overrides (`None` inherits global default).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NoteStyle {
    pub bg_color: Option<String>,
    pub fg_color: Option<String>,
    pub font_family: Option<String>,
    pub font_size_pt: Option<f64>,
    pub line_height: Option<f64>,
    pub pixels_above_lines: Option<i32>,
    pub pixels_below_lines: Option<i32>,
}

/// Full note record persisted in SQLite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: i64,
    pub uuid: String,
    pub folder_id: Option<i64>,
    pub title: String,
    pub body_json: String,
    pub plain_text: String,
    pub style: NoteStyle,
    pub is_pinned: bool,
    pub is_sticky_open: bool,
    pub sticky_width: i32,
    pub sticky_height: i32,
    pub is_trashed: bool,
    pub is_locked: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Note {
    /// Generates a new UUIDv4 string for a note.
    pub fn new_uuid() -> String {
        Uuid::new_v4().to_string()
    }
}

/// Input payload for creating a new note.
#[derive(Debug, Clone)]
pub struct NewNote {
    pub folder_id: Option<i64>,
    pub title: String,
    pub doc: RichDoc,
    pub style: NoteStyle,
    pub is_pinned: bool,
    pub is_sticky_open: bool,
    pub sticky_width: i32,
    pub sticky_height: i32,
    pub is_locked: bool,
}

impl Default for NewNote {
    fn default() -> Self {
        Self {
            folder_id: None,
            title: String::new(),
            doc: RichDoc::empty(),
            style: NoteStyle::default(),
            is_pinned: false,
            is_sticky_open: false,
            sticky_width: 320,
            sticky_height: 340,
            is_locked: false,
        }
    }
}

/// Filter view for querying notes in the Main Hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteFilter {
    All,
    Pinned,
    Checklists,
    Trash,
    Folder(i64),
    Tag(i64),
}

/// Ranked FTS5 search hit returned by `notes-db`.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub note_id: i64,
    pub title: String,
    pub snippet: String,
    pub rank: f64,
    pub is_pinned: bool,
    pub bg_color: Option<String>,
    pub updated_at: i64,
}

/// Grandfather-Father-Son (GFS) automated backup policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupPolicy {
    pub auto_backup_enabled: bool,
    pub interval_minutes: u32,
    pub keep_interval: usize,
    pub keep_daily: usize,
    pub keep_weekly: usize,
    pub compress_daily_gzip: bool,
    pub backup_dir: Option<String>,
}

impl Default for BackupPolicy {
    fn default() -> Self {
        Self {
            auto_backup_enabled: true,
            interval_minutes: 30,
            keep_interval: 12,
            keep_daily: 7,
            keep_weekly: 4,
            compress_daily_gzip: false,
            backup_dir: None,
        }
    }
}

/// Application-wide theme preference.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppTheme {
    #[default]
    System,
    Light,
    Dark,
}

/// Customizable keyboard shortcuts stored in `app_settings` (`"keyboard_shortcuts"`).
/// Uses GTK-style accelerator syntax such as `"<Ctrl>b"`, `"<Ctrl><Shift>x"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutConfig {
    pub new_note: String,
    pub search: String,
    pub find_in_note: String,
    pub bold: String,
    pub italic: String,
    pub underline: String,
    pub strikethrough: String,
    pub checklist: String,
    pub bullet_list: String,
    pub numbered_list: String,
    pub cut: String,
    pub redo: String,
    pub hyperlink: String,
}

impl Default for ShortcutConfig {
    fn default() -> Self {
        Self {
            new_note: "<Ctrl>n".into(),
            search: "<Ctrl><Shift>f".into(),
            find_in_note: "<Ctrl>f".into(),
            bold: "<Ctrl>b".into(),
            italic: "<Ctrl>i".into(),
            underline: "<Ctrl>u".into(),
            strikethrough: "<Ctrl><Shift>x".into(),
            checklist: "<Ctrl><Shift>c".into(),
            bullet_list: "<Ctrl><Shift>l".into(),
            numbered_list: "<Ctrl><Shift>o".into(),
            cut: "<Ctrl>x".into(),
            redo: "<Ctrl>y".into(),
            hyperlink: "<Ctrl>k".into(),
        }
    }
}

/// Immutable snapshot of a note at a point in time (Git-like version history).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteRevision {
    pub id: i64,
    pub note_id: i64,
    pub title: String,
    pub body_json: String,
    pub plain_text: String,
    pub change_summary: String,
    pub is_manual: bool,
    pub created_at: i64,
}

/// Immutable snapshot of a folder and its note membership at a point in time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderRevision {
    pub id: i64,
    pub folder_id: i64,
    pub name: String,
    pub snapshot_json: String,
    pub change_summary: String,
    pub is_manual: bool,
    pub created_at: i64,
}
