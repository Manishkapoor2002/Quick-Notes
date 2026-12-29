use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::utf8::char_len;

/// Current schema version for the `RichDoc` JSON AST.
pub const RICH_DOC_VERSION: u32 = 1;

/// Versioned rich-text document AST stored in `notes.body_json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RichDoc {
    pub version: u32,
    pub blocks: Vec<Block>,
}

/// Structural block kind within a `RichDoc`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlockType {
    #[default]
    Paragraph,
    Heading,
    Checklist,
    Bullet,
    Ordered,
    Code,
    Image,
    Table,
}

/// Horizontal text alignment for a table cell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CellAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Single cell inside a `TableData` block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TableCell {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fg: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "is_left_align")]
    pub align: CellAlign,
    #[serde(default = "default_span_one", skip_serializing_if = "is_span_one")]
    pub rowspan: u16,
    #[serde(default = "default_span_one", skip_serializing_if = "is_span_one")]
    pub colspan: u16,
    #[serde(default, skip_serializing_if = "is_false")]
    pub merged_hidden: bool,
}

fn default_span_one() -> u16 {
    1
}

fn is_span_one(v: &u16) -> bool {
    *v == 1
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

fn is_left_align(v: &CellAlign) -> bool {
    *v == CellAlign::Left
}

/// Embedded spreadsheet-like table stored inside a `BlockType::Table` block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TableData {
    pub rows: Vec<Vec<TableCell>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub col_widths: Vec<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub row_heights: Vec<i32>,
}

/// Inline formatting mark applied to a character-offset `Span`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    Bold,
    Italic,
    Underline,
    Strikethrough,
    Code,
}

/// Inline formatting span using Unicode **character** (codepoint) offsets.
///
/// `start` and `end` MUST be character indices into `Block::text` (matching
/// `GtkTextBuffer`), never raw UTF-8 byte indices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

/// A single paragraph/heading/list/checklist/code block inside a `RichDoc`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    #[serde(rename = "type")]
    pub block_type: BlockType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub indent: u8,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<Span>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_width: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableData>,
}

impl Block {
    /// Creates a plain paragraph block with no inline spans.
    pub fn paragraph(text: impl Into<String>) -> Self {
        Self {
            block_type: BlockType::Paragraph,
            text: text.into(),
            ..Default::default()
        }
    }

    /// Creates a checklist item block.
    pub fn checklist(text: impl Into<String>, checked: bool) -> Self {
        Self {
            block_type: BlockType::Checklist,
            checked: Some(checked),
            text: text.into(),
            ..Default::default()
        }
    }

    /// Creates an embedded image block pointing to a private media file.
    pub fn image(path: impl Into<String>) -> Self {
        Self {
            block_type: BlockType::Image,
            media_path: Some(path.into()),
            ..Default::default()
        }
    }

    /// Creates a table block with `rows x cols` empty cells.
    pub fn table(rows: usize, cols: usize) -> Self {
        let r = rows.max(1);
        let c = cols.max(1);
        let grid = (0..r)
            .map(|_| {
                (0..c)
                    .map(|_| TableCell {
                        rowspan: 1,
                        colspan: 1,
                        ..Default::default()
                    })
                    .collect()
            })
            .collect();
        Self {
            block_type: BlockType::Table,
            table: Some(TableData {
                rows: grid,
                col_widths: vec![120; c],
                row_heights: vec![34; r],
            }),
            ..Default::default()
        }
    }
}

/// A completed move, expressed in block indices before and after removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockMove {
    pub from: usize,
    pub to: usize,
}

impl BlockMove {
    /// Follow a caret or selection endpoint through this permutation.
    pub fn map_index(self, index: usize) -> usize {
        if index == self.from {
            self.to
        } else if self.from < index && index <= self.to {
            index - 1
        } else if self.to <= index && index < self.from {
            index + 1
        } else {
            index
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveResult {
    Invalid,
    Unchanged,
    Moved(BlockMove),
}

impl RichDoc {
    /// Insert a complete block into a gap in the original sequence.
    /// Gap zero precedes the first block, and gap len follows the last.
    pub fn move_block(&mut self, source: usize, gap: usize) -> MoveResult {
        if source >= self.blocks.len() || gap > self.blocks.len() {
            return MoveResult::Invalid;
        }
        let to = if gap > source { gap - 1 } else { gap };
        if source == to {
            return MoveResult::Unchanged;
        }
        let block = self.blocks.remove(source);
        self.blocks.insert(to, block);
        MoveResult::Moved(BlockMove { from: source, to })
    }

    /// Creates an empty `RichDoc` containing a single empty paragraph.
    pub fn empty() -> Self {
        Self {
            version: RICH_DOC_VERSION,
            blocks: vec![Block::paragraph("")],
        }
    }

    /// Builds a `RichDoc` from plain text, splitting on `\n` into paragraph blocks.
    pub fn from_plain_text(text: &str) -> Self {
        if text.is_empty() {
            return Self::empty();
        }
        let blocks = text.split('\n').map(Block::paragraph).collect();
        Self {
            version: RICH_DOC_VERSION,
            blocks,
        }
    }

    /// Validates AST version, heading levels, and UTF-8 character-offset invariants.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.version != RICH_DOC_VERSION {
            return Err(CoreError::UnsupportedVersion(self.version));
        }
        for block in &self.blocks {
            if block.block_type == BlockType::Heading {
                if let Some(level) = block.level {
                    if !(1..=3).contains(&level) {
                        return Err(CoreError::InvalidHeadingLevel(level));
                    }
                }
            }
            if !block.spans.is_empty() {
                let total_chars = char_len(&block.text);
                for span in &block.spans {
                    if span.start > span.end || span.end > total_chars {
                        return Err(CoreError::InvalidCharRange {
                            start: span.start,
                            end: span.end,
                            char_len: total_chars,
                        });
                    }
                }
            }
        }
        Ok(())
    }

    /// Validates and serializes the `RichDoc` to JSON.
    pub fn to_json(&self) -> Result<String, CoreError> {
        self.validate()?;
        Ok(serde_json::to_string(self)?)
    }

    /// Deserializes and validates a `RichDoc` from JSON.
    pub fn from_json(json: &str) -> Result<Self, CoreError> {
        let doc: Self = serde_json::from_str(json)?;
        doc.validate()?;
        Ok(doc)
    }

    /// Extracts plain text across all blocks for FTS5 full-text indexing.
    pub fn to_plain_text(&self) -> String {
        let cap: usize = self
            .blocks
            .iter()
            .map(|b| b.text.len())
            .sum::<usize>()
            .saturating_add(self.blocks.len().saturating_sub(1));
        let mut out = String::with_capacity(cap);
        for (idx, block) in self.blocks.iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            out.push_str(&block.text);
        }
        out
    }

    /// Returns `true` if any block in the document is a checklist item.
    pub fn has_checklist(&self) -> bool {
        self.blocks
            .iter()
            .any(|b| b.block_type == BlockType::Checklist)
    }
}
