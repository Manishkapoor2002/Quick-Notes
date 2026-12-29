pub mod error;
pub mod export;
pub mod fts;
pub mod models;
pub mod rich_doc;
pub mod utf8;

pub use error::CoreError;
pub use export::{
    export_notes_to_zip, markdown_body_to_rich_doc, markdown_to_rich_doc, rich_doc_to_markdown,
    rich_doc_to_plain_text,
};
pub use fts::sanitize_fts5_query;
pub use models::{
    AppTheme, BackupPolicy, Folder, FolderRevision, NewNote, Note, NoteFilter, NoteRevision,
    NoteStyle, SearchHit, ShortcutConfig, Tag,
};
pub use rich_doc::{
    Block, BlockMove, BlockType, CellAlign, Mark, MoveResult, RICH_DOC_VERSION, RichDoc, Span,
    TableCell, TableData,
};
pub use utf8::{
    byte_to_char_index, char_len, char_range_to_byte_range, char_to_byte_index, slice_chars,
};
