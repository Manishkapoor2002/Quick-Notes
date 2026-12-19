pub mod error;
pub mod fts;
pub mod models;
pub mod rich_doc;
pub mod utf8;

pub use error::CoreError;
pub use fts::sanitize_fts5_query;
pub use models::{
    AppTheme, BackupPolicy, Folder, NewNote, Note, NoteFilter, NoteStyle, SearchHit, Tag,
};
pub use rich_doc::{Block, BlockType, Mark, RICH_DOC_VERSION, RichDoc, Span};
pub use utf8::{
    byte_to_char_index, char_len, char_range_to_byte_range, char_to_byte_index, slice_chars,
};
