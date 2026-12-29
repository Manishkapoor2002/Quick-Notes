use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::glib::translate::IntoGlib;
use gtk4::pango;
use gtk4::prelude::*;
use notes_core::{Block, BlockType, Mark, NoteStyle, RICH_DOC_VERSION, RichDoc, Span, char_len};

/// Snapshot entry in `DocUndoStack` preserving title, document, appearance style, and cursor offset.
#[derive(Clone, Debug, PartialEq)]
pub struct UndoEntry {
    pub title: String,
    pub doc: RichDoc,
    pub style: NoteStyle,
    pub cursor_offset: i32,
    pub selection_bound: i32,
}

/// Full-document `RichDoc` undo/redo stack covering text, tags, colors, images, screenshots,
/// tables, checklists, and links.
#[derive(Clone, Default)]
pub struct DocUndoStack {
    undo: VecDeque<UndoEntry>,
    redo: Vec<UndoEntry>,
    pub restoring: bool,
    // Buffer rebuilds emit many changed signals before their anchors are ready.
    pub rendering: bool,
    pub generation: u64,
    pub movement: Option<notes_core::BlockMove>,
    on_change: Option<Rc<dyn Fn(bool, bool)>>,
}

impl DocUndoStack {
    pub fn set_on_change(&mut self, cb: Rc<dyn Fn(bool, bool)>) {
        self.on_change = Some(cb);
        self.notify();
    }

    pub fn notify(&self) {
        if let Some(cb) = &self.on_change {
            cb(self.can_undo(), self.can_redo());
        }
    }

    pub fn can_undo(&self) -> bool {
        self.undo.len() > 1
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn reset(&mut self, initial: RichDoc) {
        self.reset_full(String::new(), initial, NoteStyle::default());
    }

    pub fn reset_full(&mut self, title: String, initial: RichDoc, style: NoteStyle) {
        self.generation += 1;
        self.movement = None;
        self.undo.clear();
        self.redo.clear();
        self.undo.push_back(UndoEntry {
            title,
            doc: initial,
            style,
            cursor_offset: 0,
            selection_bound: 0,
        });
    }

    pub fn push_full(&mut self, title: String, doc: RichDoc, style: NoteStyle, cursor_offset: i32) {
        self.generation += 1;
        if self.restoring {
            return;
        }
        if self
            .undo
            .back()
            .is_some_and(|e| e.title == title && e.doc == doc && e.style == style)
        {
            return;
        }
        self.undo.push_back(UndoEntry {
            title,
            doc,
            style,
            cursor_offset,
            selection_bound: cursor_offset,
        });
        if self.undo.len() > 100 {
            self.undo.pop_front();
        }
        self.redo.clear();
    }

    // Refuse to overwrite metadata that an older/partial renderer did not
    // reproduce. Table widgets and image resize handles own their live data.
    pub fn matches_source(&self, live: &RichDoc) -> bool {
        let Some(entry) = self.undo.back() else {
            return false;
        };
        entry.doc.blocks.len() == live.blocks.len()
            && entry.doc.blocks.iter().zip(&live.blocks).all(|(old, new)| {
                if old == new {
                    return true;
                }
                let mut copy = old.clone();
                match old.block_type {
                    BlockType::Table => copy.table = new.table.clone(),
                    BlockType::Image => copy.media_width = new.media_width,
                    _ => return false,
                }
                copy == *new
            })
    }

    pub fn remember_selection(&mut self, cursor: i32, bound: i32) {
        if let Some(entry) = self.undo.back_mut() {
            entry.cursor_offset = cursor;
            entry.selection_bound = bound;
        }
    }

    pub fn undo(&mut self) -> Option<UndoEntry> {
        if self.undo.len() <= 1 {
            return None;
        }
        let current = self.undo.pop_back()?;
        self.redo.push(current);
        self.undo.back().cloned()
    }

    pub fn redo(&mut self) -> Option<UndoEntry> {
        let next = self.redo.pop()?;
        self.undo.push_back(next.clone());
        Some(next)
    }
}

/// Returns the current insert cursor offset in Unicode characters.
pub fn cursor_char_offset(buf: &gtk4::TextBuffer) -> i32 {
    let mark = buf.get_insert();
    buf.iter_at_mark(&mark).offset()
}

/// Restores the insert cursor to `offset` (clamped to buffer length).
pub fn restore_cursor_offset(buf: &gtk4::TextBuffer, offset: i32) {
    let clamped = offset.clamp(0, buf.char_count());
    let iter = buf.iter_at_offset(clamped);
    buf.place_cursor(&iter);
}

/// Applies lightweight syntax highlighting tags to raw Markdown text in `buf`.
pub fn apply_markdown_syntax_highlighting(buf: &gtk4::TextBuffer) {
    let table = buf.tag_table();
    let ensure_tag = |name: &str, build: &dyn Fn(&str) -> gtk4::TextTag| -> gtk4::TextTag {
        if let Some(t) = table.lookup(name) {
            t
        } else {
            let t = build(name);
            table.add(&t);
            t
        }
    };

    let t_heading = ensure_tag("md-heading", &|n| {
        gtk4::TextTag::builder()
            .name(n)
            .weight(pango::Weight::Bold.into_glib())
            .foreground("#e95420")
            .build()
    });
    let t_bold = ensure_tag("md-bold", &|n| {
        gtk4::TextTag::builder()
            .name(n)
            .weight(pango::Weight::Bold.into_glib())
            .build()
    });
    let t_code = ensure_tag("md-code", &|n| {
        gtk4::TextTag::builder()
            .name(n)
            .family("monospace")
            .foreground("#0969da")
            .build()
    });
    let t_quote = ensure_tag("md-quote", &|n| {
        gtk4::TextTag::builder()
            .name(n)
            .style(pango::Style::Italic)
            .foreground("#6e7781")
            .build()
    });
    let t_link = ensure_tag("md-link", &|n| {
        gtk4::TextTag::builder()
            .name(n)
            .underline(pango::Underline::Single)
            .foreground("#0969da")
            .build()
    });

    let start = buf.start_iter();
    let end = buf.end_iter();
    for tag in [&t_heading, &t_bold, &t_code, &t_quote, &t_link] {
        buf.remove_tag(tag, &start, &end);
    }

    let text = buf.text(&start, &end, false).to_string();
    let mut in_fence = false;
    let mut char_offset = 0i32;

    for line in text.split('\n') {
        let line_chars = line.chars().count() as i32;
        let ls = buf.iter_at_offset(char_offset);
        let le = buf.iter_at_offset(char_offset + line_chars);
        let trimmed = line.trim_start();

        if trimmed.starts_with("```") {
            buf.apply_tag(&t_code, &ls, &le);
            in_fence = !in_fence;
        } else if in_fence {
            buf.apply_tag(&t_code, &ls, &le);
        } else if trimmed.starts_with('#') {
            buf.apply_tag(&t_heading, &ls, &le);
        } else if trimmed.starts_with('>') {
            buf.apply_tag(&t_quote, &ls, &le);
        } else {
            // Highlight inline **bold**, `code`, and [link](url)
            let mut idx = 0usize;
            let bytes = line.as_bytes();
            while idx < bytes.len() {
                if line[idx..].starts_with("**")
                    && let Some(end_rel) = line[idx + 2..].find("**")
                {
                    let c_start = char_offset + line[..idx].chars().count() as i32;
                    let span_len = line[idx..idx + 2 + end_rel + 2].chars().count() as i32;
                    buf.apply_tag(&t_bold, &buf.iter_at_offset(c_start), &buf.iter_at_offset(c_start + span_len));
                    idx += 2 + end_rel + 2;
                    continue;
                }
                if line[idx..].starts_with('`')
                    && let Some(end_rel) = line[idx + 1..].find('`')
                {
                    let c_start = char_offset + line[..idx].chars().count() as i32;
                    let span_len = line[idx..idx + 1 + end_rel + 1].chars().count() as i32;
                    buf.apply_tag(&t_code, &buf.iter_at_offset(c_start), &buf.iter_at_offset(c_start + span_len));
                    idx += 1 + end_rel + 1;
                    continue;
                }
                if line[idx..].starts_with('[')
                    && let Some(close_b) = line[idx + 1..].find("](")
                    && let Some(close_p) = line[idx + 1 + close_b + 2..].find(')')
                {
                    let c_start = char_offset + line[..idx].chars().count() as i32;
                    let total_bytes = 1 + close_b + 2 + close_p + 1;
                    let span_len = line[idx..idx + total_bytes].chars().count() as i32;
                    buf.apply_tag(&t_link, &buf.iter_at_offset(c_start), &buf.iter_at_offset(c_start + span_len));
                    idx += total_bytes;
                    continue;
                }
                let ch = line[idx..].chars().next().expect("valid char");
                idx += ch.len_utf8();
            }
        }
        char_offset += line_chars + 1;
    }
}

pub const TAG_BOLD: &str = "bold";
pub const TAG_ITALIC: &str = "italic";
pub const TAG_UNDERLINE: &str = "underline";
pub const TAG_STRIKETHROUGH: &str = "strikethrough";
pub const TAG_CODE: &str = "code";
pub const TAG_H1: &str = "heading-1";
pub const TAG_H2: &str = "heading-2";
pub const TAG_H3: &str = "heading-3";
pub const TAG_CODE_BLOCK: &str = "code-block";
pub const TAG_CHECKED_DIM: &str = "checked-dim";
pub const TAG_CHECK_ANCHOR: &str = "check-anchor";
pub const TAG_CHECK_LINE: &str = "check-line";
pub const TAG_LINE_HEIGHT: &str = "note-line-height";

// Non-visual tags travel with edits. Only newlines inside a block receive
// JOINED, so adjacent blocks of the same kind remain distinct.
const JOINED: &str = "qn-block-body";
const LITERAL: &str = "qn-literal-prefix";

fn mark_structure(
    buf: &gtk4::TextBuffer,
    block: &Block,
    start: &gtk4::TextIter,
    end: &gtk4::TextIter,
) {
    if block.text.contains('\n') {
        buf.apply_tag_by_name(JOINED, start, end);
    }
    if !matches!(block.block_type, BlockType::Bullet | BlockType::Ordered)
        && (block.text.starts_with("• ") || detect_ordered_prefix(&block.text).is_some())
    {
        buf.apply_tag_by_name(LITERAL, start, end);
    }
}

/// Inclusive logical line ranges shared by serialization and placement.
/// GTK soft wraps never create additional logical lines.
pub fn block_lines(buf: &gtk4::TextBuffer) -> Vec<(i32, i32)> {
    let joined = buf.tag_table().lookup(JOINED);
    let mut first = 0;
    let mut ranges = Vec::new();
    for next in 1..buf.line_count() {
        let mut newline = buf.iter_at_line(next).unwrap();
        newline.backward_char();
        if !joined.as_ref().is_some_and(|tag| newline.has_tag(tag)) {
            ranges.push((first, next - 1));
            first = next;
        }
    }
    ranges.push((first, buf.line_count() - 1));
    ranges
}

/// Creates a shared `GtkTextTagTable` pre-populated with all named rich-text tags.
pub fn create_tag_table() -> gtk4::TextTagTable {
    let table = gtk4::TextTagTable::new();
    for name in [JOINED, LITERAL] {
        table.add(&gtk4::TextTag::builder().name(name).build());
    }

    let bold = gtk4::TextTag::builder()
        .name(TAG_BOLD)
        .weight(pango::Weight::Bold.into_glib())
        .build();
    let italic = gtk4::TextTag::builder()
        .name(TAG_ITALIC)
        .style(pango::Style::Italic)
        .build();
    let underline = gtk4::TextTag::builder()
        .name(TAG_UNDERLINE)
        .underline(pango::Underline::Single)
        .build();
    let strike = gtk4::TextTag::builder()
        .name(TAG_STRIKETHROUGH)
        .strikethrough(true)
        .build();
    let code = gtk4::TextTag::builder()
        .name(TAG_CODE)
        .family("monospace")
        .build();

    let h1 = gtk4::TextTag::builder()
        .name(TAG_H1)
        .scale(1.6)
        .weight(pango::Weight::Bold.into_glib())
        .build();
    let h2 = gtk4::TextTag::builder()
        .name(TAG_H2)
        .scale(1.35)
        .weight(pango::Weight::Bold.into_glib())
        .build();
    let h3 = gtk4::TextTag::builder()
        .name(TAG_H3)
        .scale(1.15)
        .weight(pango::Weight::Semibold.into_glib())
        .build();
    let code_block = gtk4::TextTag::builder()
        .name(TAG_CODE_BLOCK)
        .family("monospace")
        .left_margin(12)
        .right_margin(12)
        .build();

    let checked_dim = gtk4::TextTag::builder()
        .name(TAG_CHECKED_DIM)
        .strikethrough(true)
        .foreground("#888888")
        .build();
    let check_anchor = gtk4::TextTag::builder()
        .name(TAG_CHECK_ANCHOR)
        .rise(-3 * pango::SCALE)
        .build();
    let check_line = gtk4::TextTag::builder()
        .name(TAG_CHECK_LINE)
        .pixels_above_lines(4)
        .pixels_below_lines(4)
        .build();

    let line_height = gtk4::TextTag::builder().name(TAG_LINE_HEIGHT).build();

    for tag in [
        &bold,
        &italic,
        &underline,
        &strike,
        &code,
        &h1,
        &h2,
        &h3,
        &code_block,
        &checked_dim,
        &check_anchor,
        &check_line,
        &line_height,
    ] {
        table.add(tag);
    }

    for level in 1..=4u8 {
        let name = format!("indent-{level}");
        let indent_tag = gtk4::TextTag::builder()
            .name(&name)
            .left_margin(i32::from(level) * 24)
            .build();
        table.add(&indent_tag);
    }

    table
}

/// Gets or creates a named `fg:#RRGGBB` or `bg:#RRGGBB` tag in `table`.
pub fn get_or_create_color_tag(
    table: &gtk4::TextTagTable,
    is_foreground: bool,
    hex: &str,
) -> Option<gtk4::TextTag> {
    let prefix = if is_foreground { "fg:" } else { "bg:" };
    let name = format!("{prefix}{hex}");
    if let Some(existing) = table.lookup(&name) {
        return Some(existing);
    }
    let rgba = gdk::RGBA::parse(hex).ok()?;
    let tag = if is_foreground {
        gtk4::TextTag::builder()
            .name(&name)
            .foreground_rgba(&rgba)
            .build()
    } else {
        gtk4::TextTag::builder()
            .name(&name)
            .background_rgba(&rgba)
            .build()
    };
    table.add(&tag);
    Some(tag)
}

/// Validates (`http://`, `https://`, `mailto:`) and looks up or creates a `link:<url>` `GtkTextTag`.
pub fn get_or_create_link_tag(table: &gtk4::TextTagTable, url: &str) -> Option<gtk4::TextTag> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("mailto:"))
    {
        return None;
    }
    let name = format!("link:{trimmed}");
    if let Some(existing) = table.lookup(&name) {
        return Some(existing);
    }
    let rgba = gdk::RGBA::parse("#2563EB").ok()?;
    let tag = gtk4::TextTag::builder()
        .name(&name)
        .foreground_rgba(&rgba)
        .underline(pango::Underline::Single)
        .build();
    table.add(&tag);
    Some(tag)
}

/// Applies a hyperlink to the current selection or inserts `[label]` with the link tag.
pub fn insert_or_apply_hyperlink(buf: &gtk4::TextBuffer, label: &str, url: &str) -> bool {
    let Some(tag) = get_or_create_link_tag(&buf.tag_table(), url) else {
        return false;
    };
    buf.begin_user_action();
    if let Some((start, end)) = buf.selection_bounds() {
        buf.apply_tag(&tag, &start, &end);
    } else {
        let display = if label.trim().is_empty() {
            url.trim()
        } else {
            label.trim()
        };
        let mark = buf.get_insert();
        let mut iter = buf.iter_at_mark(&mark);
        let start_offset = iter.offset();
        buf.insert(&mut iter, display);
        let s = buf.iter_at_offset(start_offset);
        let e = buf.iter_at_offset(start_offset + display.chars().count() as i32);
        buf.apply_tag(&tag, &s, &e);
    }
    buf.end_user_action();
    true
}

/// Removes all `fg:<hex>` foreground color tags from the current selection.
pub fn clear_selection_fg_color(buf: &gtk4::TextBuffer) {
    let Some((start, end)) = buf.selection_bounds() else {
        return;
    };
    let mut to_remove = Vec::new();
    let mut iter = start;
    while iter < end {
        for tag in iter.tags() {
            if tag.name().is_some_and(|n| n.starts_with("fg:")) {
                to_remove.push(tag);
            }
        }
        if !iter.forward_char() {
            break;
        }
    }
    for tag in to_remove {
        buf.remove_tag(&tag, &start, &end);
    }
}

/// Attaches a click handler on `text_view` to open `link:` tags in the default browser on Ctrl+Click
/// (or when the buffer is read-only / Preview mode).
pub fn attach_link_click_handler(text_view: &gtk4::TextView) {
    let gesture = gtk4::GestureClick::new();
    let tv = text_view.clone();
    gesture.connect_released(move |g, _, x, y| {
        let state = g.current_event_state();
        let is_ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        if tv.is_editable() && !is_ctrl {
            return;
        }
        let (bx, by) = tv.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
        if let Some(iter) = tv.iter_at_location(bx, by) {
            for tag in iter.tags() {
                if let Some(name) = tag.name()
                    && let Some(url) = name.strip_prefix("link:") {
                        let parent = tv.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
                        gtk4::UriLauncher::new(url).launch(
                            parent.as_ref(),
                            None::<&gtk4::gio::Cancellable>,
                            |_| {},
                        );
                        break;
                    }
            }
        }
    });
    text_view.add_controller(gesture);
}

/// Loads `doc` into `text_view`'s buffer as an irreversible undo action,
/// attaching interactive `GtkCheckButton` widgets for `Checklist` blocks.
pub fn load_rich_doc(
    text_view: &gtk4::TextView,
    doc: &RichDoc,
    on_checklist_toggled: Rc<dyn Fn()>,
) {
    let buf = text_view.buffer();
    let table = buf.tag_table();

    buf.begin_irreversible_action();
    buf.set_text("");

    let blocks = if doc.blocks.is_empty() {
        vec![Block::paragraph("")]
    } else {
        doc.blocks.clone()
    };

    let mut ordered_counter = 0usize;
    for (idx, block) in blocks.iter().enumerate() {
        if idx > 0 {
            let mut end = buf.end_iter();
            buf.insert(&mut end, "\n");
        }

        let line_start_offset = buf.end_iter().offset();
        let mut prefix_chars = 0i32;

        match block.block_type {
            BlockType::Checklist => {
                ordered_counter = 0;
                let checked = block.checked.unwrap_or(false);
                let mut iter = buf.end_iter();
                attach_check_button_with_state(
                    text_view,
                    &buf,
                    &mut iter,
                    checked,
                    on_checklist_toggled.clone(),
                );
                prefix_chars = 1; // \u{FFFC}
            }
            BlockType::Bullet => {
                ordered_counter = 0;
                let mut iter = buf.end_iter();
                buf.insert(&mut iter, "• ");
                prefix_chars = 2;
            }
            BlockType::Ordered => {
                ordered_counter += 1;
                let mut iter = buf.end_iter();
                let prefix = format!("{ordered_counter}. ");
                prefix_chars = char_len(&prefix) as i32;
                buf.insert(&mut iter, &prefix);
            }
            BlockType::Image => {
                ordered_counter = 0;
                if let Some(path) = &block.media_path {
                    let mut iter = buf.end_iter();
                    attach_image_widget(
                        text_view,
                        &buf,
                        &mut iter,
                        path,
                        block.media_width,
                        on_checklist_toggled.clone(),
                    );
                    prefix_chars = 1;
                }
            }
            BlockType::Table => {
                ordered_counter = 0;
                if let Some(tbl) = &block.table {
                    let mut iter = buf.end_iter();
                    let editable = text_view.is_editable();
                    attach_table_widget(
                        text_view,
                        &buf,
                        &mut iter,
                        tbl.clone(),
                        editable,
                        on_checklist_toggled.clone(),
                    );
                    prefix_chars = 1;
                }
            }
            _ => {
                ordered_counter = 0;
            }
        }

        let mut iter = buf.end_iter();
        buf.insert(&mut iter, &block.text);

        let text_start_iter = buf.iter_at_offset(line_start_offset + prefix_chars);
        let line_end_iter = buf.end_iter();

        // Block-level tags
        match block.block_type {
            BlockType::Heading => {
                let tag_name = match block.level.unwrap_or(1) {
                    1 => TAG_H1,
                    2 => TAG_H2,
                    _ => TAG_H3,
                };
                buf.apply_tag_by_name(tag_name, &text_start_iter, &line_end_iter);
            }
            BlockType::Code => {
                buf.apply_tag_by_name(TAG_CODE_BLOCK, &text_start_iter, &line_end_iter);
            }
            BlockType::Checklist if block.checked.unwrap_or(false) => {
                buf.apply_tag_by_name(TAG_CHECKED_DIM, &text_start_iter, &line_end_iter);
            }
            _ => {}
        }

        if block.indent > 0 {
            let clamped = block.indent.min(4);
            buf.apply_tag_by_name(
                &format!("indent-{clamped}"),
                &text_start_iter,
                &line_end_iter,
            );
        }

        // Inline spans (char offsets relative to block.text)
        mark_structure(&buf, block, &text_start_iter, &line_end_iter);
        let block_char_len = char_len(&block.text);
        for span in &block.spans {
            if span.start >= span.end || span.end > block_char_len {
                continue;
            }
            let s_iter = buf.iter_at_offset(line_start_offset + prefix_chars + span.start as i32);
            let e_iter = buf.iter_at_offset(line_start_offset + prefix_chars + span.end as i32);
            for mark in &span.marks {
                let name = match mark {
                    Mark::Bold => TAG_BOLD,
                    Mark::Italic => TAG_ITALIC,
                    Mark::Underline => TAG_UNDERLINE,
                    Mark::Strikethrough => TAG_STRIKETHROUGH,
                    Mark::Code => TAG_CODE,
                };
                buf.apply_tag_by_name(name, &s_iter, &e_iter);
            }
            if let Some(fg) = &span.fg
                && let Some(tag) = get_or_create_color_tag(&table, true, fg) {
                    buf.apply_tag(&tag, &s_iter, &e_iter);
                }
            if let Some(bg) = &span.bg
                && let Some(tag) = get_or_create_color_tag(&table, false, bg) {
                    buf.apply_tag(&tag, &s_iter, &e_iter);
                }
            if let Some(url) = &span.link
                && let Some(tag) = get_or_create_link_tag(&table, url) {
                    buf.apply_tag(&tag, &s_iter, &e_iter);
                }
        }
    }

    buf.end_irreversible_action();
}

/// Inserts a `RichDoc` snippet at the current cursor position (replacing any active selection)
/// without disturbing unrelated content elsewhere in the buffer.
pub fn insert_rich_doc_at_cursor(
    text_view: &gtk4::TextView,
    doc: &RichDoc,
    on_checklist_toggled: Rc<dyn Fn()>,
) {
    let buf = text_view.buffer();
    let table = buf.tag_table();
    let blocks = if doc.blocks.is_empty() {
        vec![Block::paragraph("")]
    } else {
        doc.blocks.clone()
    };

    buf.begin_user_action();
    if let Some((mut start, mut end)) = buf.selection_bounds() {
        buf.delete(&mut start, &mut end);
    }

    let mark = buf.create_mark(None, &buf.iter_at_mark(&buf.get_insert()), false);
    let mut ordered_counter = 0usize;

    for (idx, block) in blocks.iter().enumerate() {
        if idx > 0 {
            let mut at = buf.iter_at_mark(&mark);
            buf.insert(&mut at, "\n");
        }

        let line_start_offset = buf.iter_at_mark(&mark).offset();
        let mut prefix_chars = 0i32;

        match block.block_type {
            BlockType::Checklist => {
                ordered_counter = 0;
                let checked = block.checked.unwrap_or(false);
                let mut at = buf.iter_at_mark(&mark);
                attach_check_button_with_state(
                    text_view,
                    &buf,
                    &mut at,
                    checked,
                    on_checklist_toggled.clone(),
                );
                prefix_chars = 1;
            }
            BlockType::Bullet => {
                ordered_counter = 0;
                let mut at = buf.iter_at_mark(&mark);
                buf.insert(&mut at, "• ");
                prefix_chars = 2;
            }
            BlockType::Ordered => {
                ordered_counter += 1;
                let mut at = buf.iter_at_mark(&mark);
                let prefix = format!("{ordered_counter}. ");
                prefix_chars = char_len(&prefix) as i32;
                buf.insert(&mut at, &prefix);
            }
            BlockType::Image => {
                ordered_counter = 0;
                if let Some(path) = &block.media_path {
                    let mut at = buf.iter_at_mark(&mark);
                    attach_image_widget(
                        text_view,
                        &buf,
                        &mut at,
                        path,
                        block.media_width,
                        on_checklist_toggled.clone(),
                    );
                    prefix_chars = 1;
                }
            }
            BlockType::Table => {
                ordered_counter = 0;
                if let Some(tbl) = &block.table {
                    let mut at = buf.iter_at_mark(&mark);
                    let editable = text_view.is_editable();
                    attach_table_widget(
                        text_view,
                        &buf,
                        &mut at,
                        tbl.clone(),
                        editable,
                        on_checklist_toggled.clone(),
                    );
                    prefix_chars = 1;
                }
            }
            _ => {
                ordered_counter = 0;
            }
        }

        let mut at = buf.iter_at_mark(&mark);
        buf.insert(&mut at, &block.text);

        let text_start_iter = buf.iter_at_offset(line_start_offset + prefix_chars);
        let line_end_iter = buf.iter_at_mark(&mark);

        match block.block_type {
            BlockType::Heading => {
                let tag_name = match block.level.unwrap_or(1) {
                    1 => TAG_H1,
                    2 => TAG_H2,
                    _ => TAG_H3,
                };
                buf.apply_tag_by_name(tag_name, &text_start_iter, &line_end_iter);
            }
            BlockType::Code => {
                buf.apply_tag_by_name(TAG_CODE_BLOCK, &text_start_iter, &line_end_iter);
            }
            BlockType::Checklist if block.checked.unwrap_or(false) => {
                buf.apply_tag_by_name(TAG_CHECKED_DIM, &text_start_iter, &line_end_iter);
            }
            _ => {}
        }

        if block.indent > 0 {
            let clamped = block.indent.min(4);
            buf.apply_tag_by_name(
                &format!("indent-{clamped}"),
                &text_start_iter,
                &line_end_iter,
            );
        }

        mark_structure(&buf, block, &text_start_iter, &line_end_iter);
        let block_char_len = char_len(&block.text);
        for span in &block.spans {
            if span.start >= span.end || span.end > block_char_len {
                continue;
            }
            let s_iter = buf.iter_at_offset(line_start_offset + prefix_chars + span.start as i32);
            let e_iter = buf.iter_at_offset(line_start_offset + prefix_chars + span.end as i32);
            for mark_kind in &span.marks {
                let name = match mark_kind {
                    Mark::Bold => TAG_BOLD,
                    Mark::Italic => TAG_ITALIC,
                    Mark::Underline => TAG_UNDERLINE,
                    Mark::Strikethrough => TAG_STRIKETHROUGH,
                    Mark::Code => TAG_CODE,
                };
                buf.apply_tag_by_name(name, &s_iter, &e_iter);
            }
            if let Some(fg) = &span.fg
                && let Some(tag) = get_or_create_color_tag(&table, true, fg) {
                    buf.apply_tag(&tag, &s_iter, &e_iter);
                }
            if let Some(bg) = &span.bg
                && let Some(tag) = get_or_create_color_tag(&table, false, bg) {
                    buf.apply_tag(&tag, &s_iter, &e_iter);
                }
            if let Some(url) = &span.link
                && let Some(tag) = get_or_create_link_tag(&table, url) {
                    buf.apply_tag(&tag, &s_iter, &e_iter);
                }
        }
    }

    let final_iter = buf.iter_at_mark(&mark);
    buf.place_cursor(&final_iter);
    buf.delete_mark(&mark);
    buf.end_user_action();
    on_checklist_toggled();
}

/// Serializes `buf` back into a validated `RichDoc` AST using Unicode character offsets.
pub fn extract_rich_doc(buf: &gtk4::TextBuffer) -> RichDoc {
    let ranges = block_lines(buf);
    let mut blocks = Vec::with_capacity(ranges.len());
    let literal = buf.tag_table().lookup(LITERAL);

    for (first, last) in ranges {
        let line_start = buf.iter_at_line(first).unwrap();
        let mut line_end = buf.iter_at_line(last).unwrap();
        if !line_end.ends_line() {
            line_end.forward_to_line_end();
        }

        // Detect block type from anchor or line prefix
        let mut block_type = BlockType::Paragraph;
        let mut checked = None;
        let mut prefix_chars = 0i32;

        let mut media_path = None;
        let mut media_width = None;
        let mut table_data = None;
        if let Some(anchor) = line_start.child_anchor() {
            if let Some(widget) = anchor.widgets().first() {
                if let Some(raw_media) = widget.widget_name().strip_prefix("media:") {
                    block_type = BlockType::Image;
                    if let Some((w_str, path)) = raw_media.split_once('|') {
                        media_width = w_str.parse::<i32>().ok().map(|w| w.clamp(120, 1400));
                        media_path = Some(path.to_string());
                    } else {
                        media_path = Some(raw_media.to_string());
                    }
                    prefix_chars = 1;
                } else if let Some(tid) = widget.widget_name().strip_prefix("table:") {
                    block_type = BlockType::Table;
                    table_data = crate::table_widget::get_table_data(tid);
                    prefix_chars = 1;
                } else {
                    block_type = BlockType::Checklist;
                    let is_checked = widget
                        .downcast_ref::<gtk4::CheckButton>()
                        .map(|c| c.is_active())
                        .unwrap_or(false);
                    checked = Some(is_checked);
                    prefix_chars = 1;
                }
            }
        } else if !literal.as_ref().is_some_and(|tag| line_start.has_tag(tag)) {
            // Peek at most 16 chars to detect list prefixes without copying the whole line.
            let mut peek_end = line_start;
            peek_end.forward_chars(16);
            if peek_end.offset() > line_end.offset() {
                peek_end = line_end;
            }
            let prefix = buf.text(&line_start, &peek_end, false);
            if prefix.starts_with("• ") {
                block_type = BlockType::Bullet;
                prefix_chars = 2;
            } else if let Some(dot_pos) = prefix.find(". ")
                && dot_pos > 0
                && prefix[..dot_pos].bytes().all(|b| b.is_ascii_digit())
            {
                block_type = BlockType::Ordered;
                prefix_chars = (dot_pos + 2) as i32;
            }
        }

        let mut text_start = line_start;
        text_start.forward_chars(prefix_chars);
        let text = buf.text(&text_start, &line_end, false).to_string();
        let text_chars = char_len(&text);

        // Check block-level tags at text_start
        let mut level = None;
        let mut indent = 0u8;
        for tag in text_start.tags() {
            if let Some(name) = tag.name() {
                match name.as_str() {
                    TAG_H1 => {
                        block_type = BlockType::Heading;
                        level = Some(1);
                    }
                    TAG_H2 => {
                        block_type = BlockType::Heading;
                        level = Some(2);
                    }
                    TAG_H3 => {
                        block_type = BlockType::Heading;
                        level = Some(3);
                    }
                    TAG_CODE_BLOCK if block_type == BlockType::Paragraph => {
                        block_type = BlockType::Code;
                    }
                    "indent-1" => indent = indent.max(1),
                    "indent-2" => indent = indent.max(2),
                    "indent-3" => indent = indent.max(3),
                    "indent-4" => indent = indent.max(4),
                    _ => {}
                }
            }
        }

        let spans = extract_line_spans(&text_start, &line_end, text_chars);

        blocks.push(Block {
            block_type,
            level,
            checked,
            indent,
            text,
            spans,
            media_path,
            media_width,
            table: table_data,
        });
    }

    if blocks.is_empty() {
        RichDoc::empty()
    } else {
        RichDoc {
            version: RICH_DOC_VERSION,
            blocks,
        }
    }
}

fn extract_line_spans(
    text_start: &gtk4::TextIter,
    line_end: &gtk4::TextIter,
    text_chars: usize,
) -> Vec<Span> {
    if text_chars == 0 {
        return Vec::new();
    }

    let base_offset = text_start.offset();
    let mut pts = Vec::with_capacity(8);
    pts.push(0usize);
    pts.push(text_chars);

    let mut iter = *text_start;
    while iter.offset() < line_end.offset() {
        let rel = (iter.offset() - base_offset) as usize;
        // Transient search highlights must not split a saved formatting span.
        if rel <= text_chars
            && (rel == 0
                || [true, false].into_iter().any(|on| {
                    iter.toggled_tags(on).iter().any(|tag| {
                        !matches!(tag.name().as_deref(), Some("find-match" | "find-current"))
                    })
                }))
        {
            pts.push(rel);
        }
        if !iter.forward_to_tag_toggle(None::<&gtk4::TextTag>) || iter.offset() >= line_end.offset() {
            break;
        }
    }

    pts.sort_unstable();
    pts.dedup();
    let mut spans = Vec::new();

    for win in pts.windows(2) {
        let start = win[0];
        let end = win[1];
        if start >= end {
            continue;
        }
        let mut probe = *text_start;
        probe.forward_chars(start as i32);

        let mut marks = Vec::new();
        let mut fg = None;
        let mut bg = None;
        let mut link = None;

        for tag in probe.tags() {
            let Some(name) = tag.name() else { continue };
            match name.as_str() {
                TAG_BOLD => marks.push(Mark::Bold),
                TAG_ITALIC => marks.push(Mark::Italic),
                TAG_UNDERLINE => marks.push(Mark::Underline),
                TAG_STRIKETHROUGH => marks.push(Mark::Strikethrough),
                TAG_CODE => marks.push(Mark::Code),
                s if s.starts_with("fg:") => fg = Some(s[3..].to_string()),
                s if s.starts_with("bg:") => bg = Some(s[3..].to_string()),
                s if s.starts_with("link:") => link = Some(s[5..].to_string()),
                _ => {}
            }
        }

        if !marks.is_empty() || fg.is_some() || bg.is_some() || link.is_some() {
            spans.push(Span {
                start,
                end,
                marks,
                fg,
                bg,
                link,
            });
        }
    }

    spans
}

fn find_anchor_line_bounds(
    buf: &gtk4::TextBuffer,
    anchor: &gtk4::TextChildAnchor,
) -> Option<(gtk4::TextIter, gtk4::TextIter)> {
    let mut iter = buf.iter_at_child_anchor(anchor);
    iter.set_line_offset(0);
    iter.forward_chars(1);
    let mut end = iter;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    Some((iter, end))
}

/// Toggles an inline tag (`bold`, `italic`, `underline`, `strikethrough`, `code`) on the selection.
pub fn toggle_inline_tag(buf: &gtk4::TextBuffer, tag_name: &str) {
    let Some((start, end)) = buf.selection_bounds() else {
        return;
    };
    let Some(tag) = buf.tag_table().lookup(tag_name) else {
        return;
    };
    if start.has_tag(&tag) {
        buf.remove_tag(&tag, &start, &end);
    } else {
        buf.apply_tag(&tag, &start, &end);
    }
}

/// Applies or clears a heading tag (`1`, `2`, `3`, or `0` for paragraph) on the current line.
pub fn set_current_line_heading(buf: &gtk4::TextBuffer, level: u8) {
    let (mut start, mut end) = current_line_bounds(buf);
    for name in [TAG_H1, TAG_H2, TAG_H3] {
        buf.remove_tag_by_name(name, &start, &end);
    }
    match level {
        1 => buf.apply_tag_by_name(TAG_H1, &start, &end),
        2 => buf.apply_tag_by_name(TAG_H2, &start, &end),
        3 => buf.apply_tag_by_name(TAG_H3, &start, &end),
        _ => {}
    }
    let _ = (&mut start, &mut end);
}

fn selected_line_range(buf: &gtk4::TextBuffer) -> (i32, i32) {
    if let Some((sel_start, sel_end)) = buf.selection_bounds() {
        let s_line = sel_start.line();
        let mut e_line = sel_end.line();
        if e_line > s_line && sel_end.starts_line() {
            e_line -= 1;
        }
        (s_line, e_line)
    } else {
        let mark = buf.get_insert();
        let line = buf.iter_at_mark(&mark).line();
        (line, line)
    }
}

fn attach_check_button(
    text_view: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    line_start: &mut gtk4::TextIter,
    on_toggled: Rc<dyn Fn()>,
) {
    attach_check_button_with_state(text_view, buf, line_start, false, on_toggled);
}

fn attach_check_button_with_state(
    text_view: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    line_start: &mut gtk4::TextIter,
    active: bool,
    on_toggled: Rc<dyn Fn()>,
) {
    let anchor_offset = line_start.offset();
    let anchor = buf.create_child_anchor(line_start);
    let check = gtk4::CheckButton::builder()
        .active(active)
        .valign(gtk4::Align::Center)
        .halign(gtk4::Align::Center)
        .css_classes(["note-check"])
        .build();
    text_view.add_child_at_anchor(&check, &anchor);

    let a_start = buf.iter_at_offset(anchor_offset);
    let mut a_end = a_start;
    a_end.forward_char();
    buf.apply_tag_by_name(TAG_CHECK_ANCHOR, &a_start, &a_end);

    let mut line_end = a_start;
    if !line_end.ends_line() {
        line_end.forward_to_line_end();
    }
    buf.apply_tag_by_name(TAG_CHECK_LINE, &a_start, &line_end);

    let buf_clone = buf.clone();
    check.connect_toggled(move |btn| {
        if let Some((ls, le)) = find_anchor_line_bounds(&buf_clone, &anchor) {
            if btn.is_active() {
                buf_clone.apply_tag_by_name(TAG_CHECKED_DIM, &ls, &le);
            } else {
                buf_clone.remove_tag_by_name(TAG_CHECKED_DIM, &ls, &le);
            }
        }
        on_toggled();
    });
}

fn remove_checklist_from_line(buf: &gtk4::TextBuffer, line: i32) {
    let Some(mut line_start) = buf.iter_at_line(line) else {
        return;
    };
    let mut line_end = line_start;
    if !line_end.ends_line() {
        line_end.forward_to_line_end();
    }
    buf.remove_tag_by_name(TAG_CHECKED_DIM, &line_start, &line_end);
    buf.remove_tag_by_name(TAG_CHECK_LINE, &line_start, &line_end);
    if line_start.child_anchor().is_some() {
        let mut after_anchor = line_start;
        after_anchor.forward_char();
        buf.remove_tag_by_name(TAG_CHECK_ANCHOR, &line_start, &after_anchor);
        buf.delete(&mut line_start, &mut after_anchor);
    }
}

/// Inserts an interactive `rows x cols` table widget at the cursor.
pub fn insert_table_at_cursor(
    text_view: &gtk4::TextView,
    rows: usize,
    cols: usize,
    on_changed: Rc<dyn Fn()>,
) {
    let block = notes_core::Block::table(rows, cols);
    let Some(tbl) = block.table else { return };
    let buf = text_view.buffer();
    buf.begin_user_action();
    let mark = buf.get_insert();
    let mut iter = buf.iter_at_mark(&mark);
    if !iter.starts_line() {
        buf.insert(&mut iter, "\n");
    }
    let editable = text_view.is_editable();
    attach_table_widget(text_view, &buf, &mut iter, tbl, editable, on_changed.clone());
    buf.insert(&mut iter, "\n");
    buf.end_user_action();
    on_changed();
}

fn attach_table_widget(
    text_view: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    iter: &mut gtk4::TextIter,
    tbl: notes_core::TableData,
    editable: bool,
    on_changed: Rc<dyn Fn()>,
) {
    let anchor = buf.create_child_anchor(iter);
    let (_id, widget) = crate::table_widget::build_table_widget(tbl, editable, on_changed);
    text_view.add_child_at_anchor(&widget, &anchor);
}

/// Inserts an image widget at the cursor on its own line.
pub fn insert_image_at_cursor(text_view: &gtk4::TextView, path: &std::path::Path) {
    let buf = text_view.buffer();
    let path_str = path.to_string_lossy().to_string();
    buf.begin_user_action();
    let mark = buf.get_insert();
    let mut iter = buf.iter_at_mark(&mark);
    if !iter.starts_line() {
        buf.insert(&mut iter, "\n");
    }
    attach_image_widget(text_view, &buf, &mut iter, &path_str, None, Rc::new(|| {}));
    buf.insert(&mut iter, "\n");
    buf.end_user_action();
}

fn image_widget_name(width: Option<i32>, path: &str) -> String {
    format!(
        "media:{}|{path}",
        width.map(|w| w.to_string()).unwrap_or_default()
    )
}

fn is_confined_media_path(path: &str) -> bool {
    (|| {
        let base = std::fs::canonicalize(notes_desktop::paths::media_dir()).ok()?;
        let target = std::fs::canonicalize(path).ok()?;
        Some(target.starts_with(&base))
    })()
    .unwrap_or(false)
}

fn attach_image_widget(
    text_view: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    iter: &mut gtk4::TextIter,
    path: &str,
    saved_width: Option<i32>,
    on_changed: Rc<dyn Fn()>,
) {
    let anchor = buf.create_child_anchor(iter);
    if !is_confined_media_path(path) {
        let fallback = gtk4::Label::new(Some("[Blocked external image path]"));
        fallback.set_widget_name(&image_widget_name(saved_width, path));
        text_view.add_child_at_anchor(&fallback, &anchor);
        return;
    }

    let (nat_w, nat_h) = gdk::Texture::from_filename(path)
        .map(|t| (t.width().max(1), t.height().max(1)))
        .unwrap_or((360, 220));
    let aspect = nat_h as f64 / nat_w as f64;
    let initial_w = saved_width.unwrap_or(420).clamp(120, 1400);
    let width_cell = Rc::new(RefCell::new(initial_w));
    let dragging = Rc::new(RefCell::new(false));

    // Clean rounded image frame with zero permanent toolbar clutter at rest
    let overlay = gtk4::Overlay::builder()
        .halign(gtk4::Align::Start)
        .margin_top(8)
        .margin_bottom(8)
        .css_classes(["note-image-frame"])
        .build();
    overlay.set_overflow(gtk4::Overflow::Hidden);
    overlay.set_widget_name(&image_widget_name(saved_width, path));

    let pic = gtk4::Picture::for_filename(path);
    pic.set_can_shrink(true);
    pic.set_content_fit(gtk4::ContentFit::Contain);
    let initial_h = ((initial_w as f64) * aspect).round().clamp(60.0, 1200.0) as i32;
    pic.set_size_request(initial_w, initial_h);
    pic.set_tooltip_text(Some("Hover to resize • Double-click to view full screen"));
    overlay.set_child(Some(&pic));

    // Double-click opens full-screen lightbox without touching editor state
    let click_ctrl = gtk4::GestureClick::new();
    let tv_dbl = text_view.clone();
    let path_dbl = path.to_string();
    click_ctrl.connect_pressed(move |_, n_press, _, _| {
        if n_press == 2 {
            show_fullscreen_image_viewer(&tv_dbl, &path_dbl);
        }
    });
    pic.add_controller(click_ctrl);

    // Top-right floating action pill (revealed smoothly on hover)
    let action_pill = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(2)
        .css_classes(["note-image-overlay-pill"])
        .build();
    let pill_revealer = gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::Crossfade)
        .transition_duration(140)
        .reveal_child(false)
        .halign(gtk4::Align::End)
        .valign(gtk4::Align::Start)
        .margin_top(8)
        .margin_end(8)
        .child(&action_pill)
        .build();

    // Live width badge (revealed only while dragging to resize)
    let size_badge = gtk4::Label::builder()
        .label(format!("{initial_w} px"))
        .css_classes(["note-image-size-badge"])
        .build();
    let badge_revealer = gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::Crossfade)
        .transition_duration(120)
        .reveal_child(false)
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::End)
        .margin_start(8)
        .margin_bottom(8)
        .child(&size_badge)
        .build();

    // Sleek vertical edge resize grip (Notion / Craft / Linear style)
    let handle_bar = gtk4::Box::builder()
        .css_classes(["note-image-resize-bar"])
        .tooltip_text("Drag left/right to resize")
        .build();
    handle_bar.set_cursor_from_name(Some("ew-resize"));
    let handle_revealer = gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::Crossfade)
        .transition_duration(140)
        .reveal_child(false)
        .halign(gtk4::Align::End)
        .valign(gtk4::Align::Center)
        .margin_end(8)
        .child(&handle_bar)
        .build();

    let apply_width: Rc<dyn Fn(i32)> = {
        let p = pic.clone();
        let ov = overlay.clone();
        let wc = width_cell.clone();
        let lbl = size_badge.clone();
        let path_s = path.to_string();
        let cb = on_changed.clone();
        Rc::new(move |next_w: i32| {
            let clamped = next_w.clamp(120, 1400);
            *wc.borrow_mut() = clamped;
            let next_h = ((clamped as f64) * aspect).round().clamp(60.0, 1200.0) as i32;
            p.set_size_request(clamped, next_h);
            ov.set_widget_name(&image_widget_name(Some(clamped), &path_s));
            lbl.set_label(&format!("{clamped} px"));
            cb();
        })
    };

    let shrink_btn = gtk4::Button::builder()
        .icon_name("zoom-out-symbolic")
        .tooltip_text("Smaller")
        .build();
    {
        let wc = width_cell.clone();
        let aw = apply_width.clone();
        shrink_btn.connect_clicked(move |_| {
            let cur = *wc.borrow();
            aw(cur - 48);
        });
    }
    let grow_btn = gtk4::Button::builder()
        .icon_name("zoom-in-symbolic")
        .tooltip_text("Larger")
        .build();
    {
        let wc = width_cell.clone();
        let aw = apply_width.clone();
        grow_btn.connect_clicked(move |_| {
            let cur = *wc.borrow();
            aw(cur + 48);
        });
    }
    let fs_btn = gtk4::Button::builder()
        .icon_name("view-fullscreen-symbolic")
        .tooltip_text("View Full Screen")
        .build();
    {
        let tv_fs = text_view.clone();
        let path_fs = path.to_string();
        fs_btn.connect_clicked(move |_| {
            show_fullscreen_image_viewer(&tv_fs, &path_fs);
        });
    }

    action_pill.append(&shrink_btn);
    action_pill.append(&grow_btn);
    action_pill.append(&fs_btn);

    // Drag gesture on the vertical pill handle
    {
        let drag = gtk4::GestureDrag::new();
        let start_w = Rc::new(RefCell::new(initial_w));
        let wc_b = width_cell.clone();
        let sw_b = start_w.clone();
        let dr_b = dragging.clone();
        let br_b = badge_revealer.clone();
        drag.connect_drag_begin(move |_, _, _| {
            *sw_b.borrow_mut() = *wc_b.borrow();
            *dr_b.borrow_mut() = true;
            br_b.set_reveal_child(true);
        });
        let sw_u = start_w.clone();
        let aw_u = apply_width.clone();
        drag.connect_drag_update(move |_, dx, _| {
            let base = *sw_u.borrow();
            aw_u(base + dx.round() as i32);
        });
        let dr_e = dragging.clone();
        let br_e = badge_revealer.clone();
        drag.connect_drag_end(move |_, _, _| {
            *dr_e.borrow_mut() = false;
            br_e.set_reveal_child(false);
        });
        handle_bar.add_controller(drag);
    }

    // Hover motion controller reveals floating pill & right-edge resize handle
    {
        let motion = gtk4::EventControllerMotion::new();
        let pr_e = pill_revealer.clone();
        let hr_e = handle_revealer.clone();
        motion.connect_enter(move |_, _, _| {
            pr_e.set_reveal_child(true);
            hr_e.set_reveal_child(true);
        });
        let pr_l = pill_revealer.clone();
        let hr_l = handle_revealer.clone();
        let dr_l = dragging.clone();
        motion.connect_leave(move |_| {
            if !*dr_l.borrow() {
                pr_l.set_reveal_child(false);
                hr_l.set_reveal_child(false);
            }
        });
        overlay.add_controller(motion);
    }

    overlay.add_overlay(&pill_revealer);
    overlay.add_overlay(&handle_revealer);
    overlay.add_overlay(&badge_revealer);
    text_view.add_child_at_anchor(&overlay, &anchor);
}

/// Modern dark-scrim full-screen lightbox viewer with floating bottom zoom pill,
/// `Ctrl + Scroll` zooming, Fit-to-Screen toggle, top-right close button, and `Esc`.
/// Preserves all editor state (cursor, selection, unsaved edits).
fn show_fullscreen_image_viewer(anchor_view: &gtk4::TextView, path: &str) {
    if !is_confined_media_path(path) {
        return;
    }
    let parent = anchor_view
        .root()
        .and_then(|r| r.downcast::<gtk4::Window>().ok());
    let (nat_w, nat_h) = gdk::Texture::from_filename(path)
        .map(|t| (t.width().max(1), t.height().max(1)))
        .unwrap_or((800, 600));

    let viewer = gtk4::Window::builder()
        .title("Image Viewer")
        .modal(true)
        .decorated(false)
        .css_classes(["lightbox-window"])
        .build();
    if let Some(p) = &parent {
        viewer.set_transient_for(Some(p));
    }
    viewer.fullscreen();

    let zoom_pct = Rc::new(RefCell::new(100i32));
    let is_fit = Rc::new(RefCell::new(true));

    let pic = gtk4::Picture::for_filename(path);
    pic.set_can_shrink(true);
    pic.set_content_fit(gtk4::ContentFit::Contain);
    pic.set_halign(gtk4::Align::Center);
    pic.set_valign(gtk4::Align::Center);

    let scroll = gtk4::ScrolledWindow::builder()
        .child(&pic)
        .hexpand(true)
        .vexpand(true)
        .build();

    let zoom_lbl = gtk4::Button::builder()
        .label("Fit")
        .tooltip_text("Toggle Fit / 100%")
        .build();

    let apply_zoom: Rc<dyn Fn(Option<i32>)> = {
        let p = pic.clone();
        let lbl = zoom_lbl.clone();
        let zp = zoom_pct.clone();
        let fit = is_fit.clone();
        Rc::new(move |pct: Option<i32>| match pct {
            None => {
                *fit.borrow_mut() = true;
                p.set_size_request(-1, -1);
                p.set_content_fit(gtk4::ContentFit::Contain);
                lbl.set_label("Fit");
            }
            Some(raw) => {
                *fit.borrow_mut() = false;
                let clamped = raw.clamp(10, 500);
                *zp.borrow_mut() = clamped;
                let w = ((nat_w as f64) * (clamped as f64 / 100.0)).round() as i32;
                let h = ((nat_h as f64) * (clamped as f64 / 100.0)).round() as i32;
                p.set_size_request(w.max(16), h.max(16));
                lbl.set_label(&format!("{clamped}%"));
            }
        })
    };
    apply_zoom(None);

    // Floating bottom pill control bar
    let pill = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(4)
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::End)
        .margin_bottom(24)
        .css_classes(["lightbox-pill"])
        .build();

    let zoom_out = gtk4::Button::builder()
        .icon_name("zoom-out-symbolic")
        .tooltip_text("Zoom Out")
        .build();
    {
        let zp = zoom_pct.clone();
        let az = apply_zoom.clone();
        zoom_out.connect_clicked(move |_| {
            let cur = *zp.borrow();
            az(Some(cur - 25));
        });
    }
    {
        let fit = is_fit.clone();
        let az = apply_zoom.clone();
        zoom_lbl.connect_clicked(move |_| {
            if *fit.borrow() {
                az(Some(100));
            } else {
                az(None);
            }
        });
    }
    let zoom_in = gtk4::Button::builder()
        .icon_name("zoom-in-symbolic")
        .tooltip_text("Zoom In")
        .build();
    {
        let zp = zoom_pct.clone();
        let az = apply_zoom.clone();
        zoom_in.connect_clicked(move |_| {
            let cur = *zp.borrow();
            az(Some(cur + 25));
        });
    }
    let fit_btn = gtk4::Button::builder()
        .label("Fit to Screen")
        .tooltip_text("Fit image to window")
        .build();
    {
        let az = apply_zoom.clone();
        fit_btn.connect_clicked(move |_| az(None));
    }

    pill.append(&zoom_out);
    pill.append(&zoom_lbl);
    pill.append(&zoom_in);
    pill.append(&fit_btn);

    // Top-right floating circular close button
    let close_btn = gtk4::Button::builder()
        .icon_name("window-close-symbolic")
        .tooltip_text("Close (Esc)")
        .halign(gtk4::Align::End)
        .valign(gtk4::Align::Start)
        .margin_top(20)
        .margin_end(20)
        .css_classes(["lightbox-close-btn"])
        .build();
    {
        let v = viewer.clone();
        let av = anchor_view.clone();
        close_btn.connect_clicked(move |_| {
            v.close();
            av.grab_focus();
        });
    }

    // Ctrl + Mouse Wheel smooth zooming
    let scroll_ctrl = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
    {
        let zp = zoom_pct.clone();
        let az = apply_zoom.clone();
        scroll_ctrl.connect_scroll(move |ctrl, _, dy| {
            let mods = ctrl.current_event_state();
            if mods.contains(gdk::ModifierType::CONTROL_MASK) {
                let delta = if dy < 0.0 { 15 } else { -15 };
                let cur = *zp.borrow();
                az(Some(cur + delta));
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    viewer.add_controller(scroll_ctrl);

    let key_ctrl = gtk4::EventControllerKey::new();
    {
        let v = viewer.clone();
        let av = anchor_view.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                v.close();
                av.grab_focus();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    viewer.add_controller(key_ctrl);

    let overlay = gtk4::Overlay::builder()
        .child(&scroll)
        .build();
    overlay.add_overlay(&close_btn);
    overlay.add_overlay(&pill);
    viewer.set_child(Some(&overlay));
    viewer.present();
}

/// Inserts or removes interactive checklist items across the current line or all selected lines.
pub fn insert_checklist_at_cursor(
    text_view: &gtk4::TextView,
    on_toggled: Rc<dyn Fn()>,
) {
    let buf = text_view.buffer();
    let (start_line, end_line) = selected_line_range(&buf);
    let all_checked = (start_line..=end_line).all(|line| {
        buf.iter_at_line(line)
            .is_some_and(|it| it.child_anchor().is_some())
    });

    buf.begin_user_action();
    if all_checked {
        for line in start_line..=end_line {
            remove_checklist_from_line(&buf, line);
        }
    } else {
        for line in start_line..=end_line {
            let Some(mut line_start) = buf.iter_at_line(line) else {
                continue;
            };
            if line_start.child_anchor().is_none() {
                attach_check_button(text_view, &buf, &mut line_start, on_toggled.clone());
            }
        }
    }
    buf.end_user_action();
    on_toggled();
}

fn detect_ordered_prefix(text: &str) -> Option<(usize, u32)> {
    let dot_pos = text.find(". ")?;
    if dot_pos == 0 {
        return None;
    }
    let num_str = &text[..dot_pos];
    if !num_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let num = num_str.parse::<u32>().ok()?;
    Some((dot_pos + 2, num))
}

/// Toggles `"• "` bullet or `"1. "`/`"2. "` numbered prefixes across the current line or selection.
pub fn toggle_list_prefix(buf: &gtk4::TextBuffer, ordered: bool) {
    let (start_line, end_line) = selected_line_range(buf);
    let all_match_target = (start_line..=end_line).all(|line| {
        let Some(start) = buf.iter_at_line(line) else {
            return false;
        };
        let mut end = start;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        let text = buf.text(&start, &end, false);
        if ordered {
            detect_ordered_prefix(&text).is_some()
        } else {
            text.starts_with("• ")
        }
    });

    buf.begin_user_action();
    for (idx, line) in (start_line..=end_line).enumerate() {
        let Some(mut start) = buf.iter_at_line(line) else {
            continue;
        };
        let mut end = start;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        let text = buf.text(&start, &end, false).to_string();

        // Strip existing bullet or ordered prefix if present
        if text.starts_with("• ") {
            let mut prefix_end = start;
            prefix_end.forward_chars(2);
            buf.delete(&mut start, &mut prefix_end);
        } else if let Some((char_len, _)) = detect_ordered_prefix(&text) {
            let mut prefix_end = start;
            prefix_end.forward_chars(char_len as i32);
            buf.delete(&mut start, &mut prefix_end);
        }

        if !all_match_target
            && let Some(mut fresh_start) = buf.iter_at_line(line) {
                let prefix = if ordered {
                    format!("{}. ", idx + 1)
                } else {
                    "• ".to_string()
                };
                buf.insert(&mut fresh_start, &prefix);
            }
    }
    buf.end_user_action();
}

/// Continues or exits bulleted lists, numbered lists, and checklists when pressing Enter.
/// Returns `true` if handled (caller should stop propagation).
pub fn handle_editor_enter(
    text_view: &gtk4::TextView,
    on_toggled: Rc<dyn Fn()>,
) -> bool {
    let buf = text_view.buffer();
    if buf.has_selection() {
        return false;
    }
    let mark = buf.get_insert();
    let cursor = buf.iter_at_mark(&mark);
    let line = cursor.line();
    let Some(line_start) = buf.iter_at_line(line) else {
        return false;
    };
    let mut line_end = line_start;
    if !line_end.ends_line() {
        line_end.forward_to_line_end();
    }

    // 1. Checklist continuation / exit
    if line_start.child_anchor().is_some() {
        let mut after_anchor = line_start;
        after_anchor.forward_char();
        let rest = buf.text(&after_anchor, &line_end, false);
        buf.begin_user_action();
        if rest.trim().is_empty() {
            remove_checklist_from_line(&buf, line);
        } else {
            let mut ins = cursor;
            buf.insert(&mut ins, "\n");
            let new_line = line + 1;
            if let Some(mut new_start) = buf.iter_at_line(new_line) {
                attach_check_button(text_view, &buf, &mut new_start, on_toggled.clone());
                if let Some(mut after_new_anchor) = buf.iter_at_line(new_line) {
                    after_new_anchor.forward_char();
                    buf.place_cursor(&after_new_anchor);
                }
            }
        }
        buf.end_user_action();
        on_toggled();
        return true;
    }

    let text = buf.text(&line_start, &line_end, false).to_string();

    // 2. Bulleted list continuation / exit
    if let Some(rest) = text.strip_prefix("• ") {
        buf.begin_user_action();
        if rest.trim().is_empty() {
            let mut ls = line_start;
            let mut le = line_end;
            buf.delete(&mut ls, &mut le);
        } else {
            let mut ins = cursor;
            buf.insert(&mut ins, "\n• ");
        }
        buf.end_user_action();
        return true;
    }

    // 3. Numbered list continuation / exit
    if let Some((prefix_len, num)) = detect_ordered_prefix(&text) {
        let rest = &text[prefix_len..];
        buf.begin_user_action();
        if rest.trim().is_empty() {
            let mut ls = line_start;
            let mut le = line_end;
            buf.delete(&mut ls, &mut le);
        } else {
            let mut ins = cursor;
            buf.insert(&mut ins, &format!("\n{}. ", num + 1));
        }
        buf.end_user_action();
        return true;
    }

    false
}

/// Adjusts indentation by 4 spaces across the current line or all selected lines
/// (works on empty lines as well as multi-line selections).
pub fn adjust_indent(buf: &gtk4::TextBuffer, delta: i8) {
    let (start_line, end_line) = selected_line_range(buf);

    buf.begin_user_action();
    for line in start_line..=end_line {
        let Some(mut line_start) = buf.iter_at_line(line) else {
            continue;
        };
        let mut line_end = line_start;
        if !line_end.ends_line() {
            line_end.forward_to_line_end();
        }
        for lvl in 1..=4u8 {
            buf.remove_tag_by_name(&format!("indent-{lvl}"), &line_start, &line_end);
        }

        if delta > 0 {
            buf.insert(&mut line_start, "    ");
        } else if delta < 0 {
            let line_text = buf.text(&line_start, &line_end, false);
            let remove_chars = if line_text.starts_with('\t') {
                1
            } else {
                line_text.chars().take(4).take_while(|&c| c == ' ').count()
            };
            if remove_chars > 0 {
                let mut del_end = line_start;
                del_end.forward_chars(remove_chars as i32);
                buf.delete(&mut line_start, &mut del_end);
            }
        }
    }
    buf.end_user_action();
}

/// Clears all inline formatting tags on the current selection.
pub fn clear_selection_formatting(buf: &gtk4::TextBuffer) {
    let Some((start, end)) = buf.selection_bounds() else {
        return;
    };
    buf.tag_table().foreach(|tag| {
        if !matches!(tag.name().as_deref(), Some(JOINED | LITERAL)) {
            buf.remove_tag(tag, &start, &end);
        }
    });
}

fn current_line_bounds(buf: &gtk4::TextBuffer) -> (gtk4::TextIter, gtk4::TextIter) {
    let mark = buf.get_insert();
    let mut start = buf.iter_at_mark(&mark);
    start.set_line_offset(0);
    let mut end = start;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    (start, end)
}

/// Remote edits replace the buffer. Preserve both ends (including direction)
/// in GTK character offsets, clamping when the remote text became shorter.
pub fn sync_rich_doc(
    view: &gtk4::TextView,
    doc: &RichDoc,
    movement: Option<notes_core::BlockMove>,
    changed: Rc<dyn Fn()>,
) {
    let buf = view.buffer();
    let selection = movement.and_then(|m| crate::block_move::Selection::capture(&buf, m));
    let cursor = cursor_char_offset(&buf);
    let anchor = buf.iter_at_mark(&buf.selection_bound()).offset();
    load_rich_doc(view, doc, changed);
    if let Some(selection) = selection {
        selection.restore(&buf, doc);
        return;
    }
    let at = |offset: i32| buf.iter_at_offset(offset.min(buf.char_count()));
    buf.select_range(&at(cursor), &at(anchor));
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn mixed_doc() -> RichDoc {
        let mut table = Block::table(2, 2);
        let data = table.table.as_mut().unwrap();
        data.rows[0][0].colspan = 2;
        data.rows[0][0].bold = true;
        data.rows[0][0].text = "edited 界".into();
        data.rows[0][1].merged_hidden = true;
        data.col_widths[0] = 180;
        data.row_heights[1] = 50;
        let mut image = Block::image("/blocked/missing|image.png");
        image.media_width = Some(267);
        let mut heading = Block::paragraph("Wrapped heading ".repeat(12));
        heading.block_type = BlockType::Heading;
        heading.level = Some(2);
        let mut text = Block::paragraph("1. Literal 🙂 e\u{301}");
        text.spans.push(Span {
            start: 3,
            end: 14,
            marks: vec![Mark::Bold, Mark::Italic],
            fg: None,
            bg: Some("#FEF08A".into()),
            link: None,
        });
        let kind = |block_type, value| Block {
            block_type,
            ..Block::paragraph(value)
        };
        RichDoc {
            version: RICH_DOC_VERSION,
            blocks: vec![
                heading,
                text,
                Block::paragraph(""),
                Block::paragraph("• literal"),
                kind(BlockType::Code, "1. literal\n\nlast\n"),
                kind(BlockType::Code, "next\n• literal"),
                kind(BlockType::Bullet, "item"),
                kind(BlockType::Ordered, "ordered"),
                Block::checklist("done", true),
                image,
                table,
            ],
        }
    }

    #[test]
    fn rich_codec_roundtrip_when_display_available() {
        // Skip gracefully if no Wayland/X11 display is attached in CI/headless shell
        if let Err(error) = gtk4::init() {
            assert!(
                std::env::var_os("QUICKNOTES_REQUIRE_DISPLAY").is_none(),
                "GTK display required for this test run: {error}"
            );
            return;
        }
        let table = create_tag_table();
        let buf = gtk4::TextBuffer::new(Some(&table));
        let tv = gtk4::TextView::with_buffer(&buf);

        let mixed = mixed_doc();
        load_rich_doc(&tv, &mixed, Rc::new(|| {}));
        assert_eq!(block_lines(&buf).len(), mixed.blocks.len());
        assert_eq!(extract_rich_doc(&buf), mixed);
        let search = gtk4::TextTag::builder().name("find-match").build();
        buf.tag_table().add(&search);
        buf.apply_tag(
            &search,
            &buf.iter_at_line_offset(1, 5).unwrap(),
            &buf.iter_at_line_offset(1, 8).unwrap(),
        );
        assert_eq!(extract_rich_doc(&buf), mixed);
        let mut at = buf.iter_at_line(5).unwrap();
        buf.insert(&mut at, "edited");
        assert_eq!(
            extract_rich_doc(&buf).blocks[4].text,
            "1. literal\nedited\nlast\n"
        );

        let doc = RichDoc {
            version: RICH_DOC_VERSION,
            blocks: vec![
                Block {
                    block_type: BlockType::Heading,
                    level: Some(1),
                    checked: None,
                    indent: 0,
                    text: "Heading 🚀".into(),
                    spans: vec![],
                    ..Default::default()
                },
                Block {
                    block_type: BlockType::Paragraph,
                    level: None,
                    checked: None,
                    indent: 1,
                    text: "Hi 👨‍👩‍👧‍👦 नमस्ते 世界!".into(),
                    spans: vec![Span {
                        start: 11,
                        end: 17,
                        marks: vec![Mark::Bold, Mark::Italic],
                        fg: None,
                        bg: Some("#FEF08A".into()),
                        link: None,
                    }],
                    ..Default::default()
                },
            ],
        };

        load_rich_doc(&tv, &doc, Rc::new(|| {}));
        let extracted = extract_rich_doc(&tv.buffer());
        assert_eq!(extracted.blocks.len(), 2);
        assert_eq!(extracted.blocks[0].block_type, BlockType::Heading);
        assert_eq!(extracted.blocks[0].level, Some(1));
        assert_eq!(extracted.blocks[1].text, "Hi 👨‍👩‍👧‍👦 नमस्ते 世界!");
        assert_eq!(extracted.blocks[1].indent, 1);
        assert_eq!(extracted.blocks[1].spans[0].start, 11);
        assert_eq!(extracted.blocks[1].spans[0].end, 17);
        assert!(extracted.blocks[1].spans[0].marks.contains(&Mark::Bold));
        assert!(extracted.blocks[1].spans[0].marks.contains(&Mark::Italic));
    }
}
