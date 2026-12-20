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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlockType {
    Paragraph,
    Heading,
    Checklist,
    Bullet,
    Ordered,
    Code,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    #[serde(rename = "type")]
    pub block_type: BlockType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    #[serde(default)]
    pub indent: u8,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<Span>,
}

impl Block {
    /// Creates a plain paragraph block with no inline spans.
    pub fn paragraph(text: impl Into<String>) -> Self {
        Self {
            block_type: BlockType::Paragraph,
            level: None,
            checked: None,
            indent: 0,
            text: text.into(),
            spans: Vec::new(),
        }
    }

    /// Creates a checklist item block.
    pub fn checklist(text: impl Into<String>, checked: bool) -> Self {
        Self {
            block_type: BlockType::Checklist,
            level: None,
            checked: Some(checked),
            indent: 0,
            text: text.into(),
            spans: Vec::new(),
        }
    }
}

impl RichDoc {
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
        let mut out = String::new();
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
