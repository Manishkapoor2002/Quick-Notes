use std::cell::RefCell;
use std::collections::BTreeSet;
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
}

/// Full-document `RichDoc` undo/redo stack covering text, tags, colors, images, screenshots,
/// tables, checklists, and links.
#[derive(Clone, Default)]
pub struct DocUndoStack {
    undo: Vec<UndoEntry>,
    redo: Vec<UndoEntry>,
    pub restoring: bool,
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
        self.undo.clear();
        self.redo.clear();
        self.undo.push(UndoEntry {
            title,
            doc: initial,
            style,
            cursor_offset: 0,
        });
    }

    pub fn push_full(&mut self, title: String, doc: RichDoc, style: NoteStyle, cursor_offset: i32) {
        if self.restoring {
            return;
        }
        if self
            .undo
            .last()
            .is_some_and(|e| e.title == title && e.doc == doc && e.style == style)
        {
            return;
        }
        self.undo.push(UndoEntry {
            title,
            doc,
            style,
            cursor_offset,
        });
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn undo(&mut self) -> Option<UndoEntry> {
        if self.undo.len() <= 1 {
            return None;
        }
        let current = self.undo.pop()?;
        self.redo.push(current);
        self.undo.last().cloned()
    }

    pub fn redo(&mut self) -> Option<UndoEntry> {
        let next = self.redo.pop()?;
        self.undo.push(next.clone());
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

/// Creates a shared `GtkTextTagTable` pre-populated with all named rich-text tags.
pub fn create_tag_table() -> gtk4::TextTagTable {
    let table = gtk4::TextTagTable::new();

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
                if let Some(name) = tag.name() {
                    if let Some(url) = name.strip_prefix("link:") {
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
            if let Some(fg) = &span.fg {
                if let Some(tag) = get_or_create_color_tag(&table, true, fg) {
                    buf.apply_tag(&tag, &s_iter, &e_iter);
                }
            }
            if let Some(bg) = &span.bg {
                if let Some(tag) = get_or_create_color_tag(&table, false, bg) {
                    buf.apply_tag(&tag, &s_iter, &e_iter);
                }
            }
            if let Some(url) = &span.link {
                if let Some(tag) = get_or_create_link_tag(&table, url) {
                    buf.apply_tag(&tag, &s_iter, &e_iter);
                }
            }
        }
    }

    buf.end_irreversible_action();
}

/// Inserts a `RichDoc` fragment at the current cursor (or replaces the active selection)
/// without disturbing unrelated content elsewhere in the buffer.
pub fn insert_rich_doc_at_cursor(
    text_view: &gtk4::TextView,
    doc: &RichDoc,
    on_checklist_toggled: Rc<dyn Fn()>,
) {
    if doc.blocks.is_empty() {
        return;
    }
    let buf = text_view.buffer();
    let table = buf.tag_table();

    if let Some((mut s, mut e)) = buf.selection_bounds() {
        buf.delete(&mut s, &mut e);
    }

    let insert_start = buf.iter_at_mark(&buf.get_insert());
    let mark = buf.create_mark(None, &insert_start, false);

    let mut ordered_counter = 0usize;
    for (idx, block) in doc.blocks.iter().enumerate() {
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
            if let Some(fg) = &span.fg {
                if let Some(tag) = get_or_create_color_tag(&table, true, fg) {
                    buf.apply_tag(&tag, &s_iter, &e_iter);
                }
            }
            if let Some(bg) = &span.bg {
                if let Some(tag) = get_or_create_color_tag(&table, false, bg) {
                    buf.apply_tag(&tag, &s_iter, &e_iter);
                }
            }
            if let Some(url) = &span.link {
                if let Some(tag) = get_or_create_link_tag(&table, url) {
                    buf.apply_tag(&tag, &s_iter, &e_iter);
                }
            }
        }
    }

    let final_iter = buf.iter_at_mark(&mark);
    buf.place_cursor(&final_iter);
    buf.delete_mark(&mark);
}

/// Serializes `buf` back into a validated `RichDoc` AST using Unicode character offsets.
pub fn extract_rich_doc(buf: &gtk4::TextBuffer) -> RichDoc {
    let line_count = buf.line_count();
    let mut blocks = Vec::with_capacity(line_count as usize);

    for line_idx in 0..line_count {
        let Some(line_start) = buf.iter_at_line(line_idx) else {
            continue;
        };
        let mut line_end = line_start;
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
                    if let Some((w_str, p)) = raw_media.split_once('|') {
                        media_width = w_str.parse::<i32>().ok().map(|v| v.clamp(120, 1400));
                        media_path = Some(p.to_string());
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
        } else {
            let raw_line = buf.text(&line_start, &line_end, false).to_string();
            if raw_line.starts_with("• ") {
                block_type = BlockType::Bullet;
                prefix_chars = 2;
            } else if let Some(dot_pos) = raw_line.find(". ") {
                if dot_pos > 0 && raw_line[..dot_pos].chars().all(|c| c.is_ascii_digit()) {
                    block_type = BlockType::Ordered;
                    prefix_chars = (dot_pos + 2) as i32;
                }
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
    let mut boundaries = BTreeSet::new();
    boundaries.insert(0usize);
    boundaries.insert(text_chars);

    let mut iter = *text_start;
    while iter.offset() < line_end.offset() {
        let rel = (iter.offset() - base_offset) as usize;
        if rel <= text_chars {
            boundaries.insert(rel);
        }
        if !iter.forward_to_tag_toggle(None::<&gtk4::TextTag>) || iter.offset() >= line_end.offset() {
            break;
        }
    }

    let pts: Vec<usize> = boundaries.into_iter().collect();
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

/// Opens a dedicated full-screen image viewer preserving aspect ratio with
/// Zoom In, Zoom Out, Fit to Screen, and Esc-to-close while keeping editor state intact.
pub fn show_fullscreen_image_viewer(text_view: &gtk4::TextView, path: &str) {
    let parent = text_view
        .root()
        .and_then(|r| r.downcast::<gtk4::Window>().ok());
    let Ok(texture) = gdk::Texture::from_filename(path) else {
        return;
    };
    let orig_w = texture.width().max(1);
    let orig_h = texture.height().max(1);

    let win = gtk4::Window::builder()
        .title("Image Viewer")
        .modal(true)
        .default_width(1100)
        .default_height(720)
        .build();
    if let Some(p) = &parent {
        win.set_transient_for(Some(p));
    }
    win.fullscreen();

    let root = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .build();

    let toolbar = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk4::Align::Center)
        .margin_top(8)
        .margin_bottom(8)
        .build();
    let zoom_out_btn = gtk4::Button::builder()
        .icon_name("zoom-out-symbolic")
        .tooltip_text("Zoom Out")
        .build();
    let fit_btn = gtk4::Button::builder()
        .icon_name("zoom-fit-best-symbolic")
        .label("Fit")
        .tooltip_text("Fit to Screen")
        .build();
    let zoom_in_btn = gtk4::Button::builder()
        .icon_name("zoom-in-symbolic")
        .tooltip_text("Zoom In")
        .build();
    let zoom_lbl = gtk4::Label::builder().label("Fit").build();
    let close_btn = gtk4::Button::builder()
        .icon_name("window-close-symbolic")
        .label("Close")
        .tooltip_text("Exit Full Screen (Esc)")
        .build();

    toolbar.append(&zoom_out_btn);
    toolbar.append(&fit_btn);
    toolbar.append(&zoom_in_btn);
    toolbar.append(&zoom_lbl);
    toolbar.append(&close_btn);
    root.append(&toolbar);

    let pic = gtk4::Picture::for_paintable(&texture);
    pic.set_content_fit(gtk4::ContentFit::Contain);
    pic.set_can_shrink(true);
    pic.set_halign(gtk4::Align::Center);
    pic.set_valign(gtk4::Align::Center);

    let scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .child(&pic)
        .build();
    root.append(&scroll);

    let zoom_factor = Rc::new(RefCell::new(None::<f64>)); // None = Fit to Screen
    let apply_zoom = {
        let pic = pic.clone();
        let zoom_lbl = zoom_lbl.clone();
        let zf = zoom_factor.clone();
        move || {
            match *zf.borrow() {
                None => {
                    pic.set_can_shrink(true);
                    pic.set_size_request(-1, -1);
                    zoom_lbl.set_label("Fit");
                }
                Some(z) => {
                    let w = ((orig_w as f64) * z).round().max(64.0) as i32;
                    let h = ((orig_h as f64) * z).round().max(64.0) as i32;
                    pic.set_can_shrink(false);
                    pic.set_size_request(w, h);
                    zoom_lbl.set_label(&format!("{}%", (z * 100.0).round() as i32));
                }
            }
        }
    };

    {
        let zf = zoom_factor.clone();
        let az = apply_zoom.clone();
        zoom_in_btn.connect_clicked(move |_| {
            let next = zf.borrow().unwrap_or(1.0) * 1.25;
            *zf.borrow_mut() = Some(next.min(5.0));
            az();
        });
    }
    {
        let zf = zoom_factor.clone();
        let az = apply_zoom.clone();
        zoom_out_btn.connect_clicked(move |_| {
            let next = zf.borrow().unwrap_or(1.0) / 1.25;
            *zf.borrow_mut() = Some(next.max(0.1));
            az();
        });
    }
    {
        let zf = zoom_factor.clone();
        let az = apply_zoom.clone();
        fit_btn.connect_clicked(move |_| {
            *zf.borrow_mut() = None;
            az();
        });
    }
    {
        let w = win.clone();
        let tv = text_view.clone();
        close_btn.connect_clicked(move |_| {
            w.close();
            tv.grab_focus();
        });
    }

    let key_ctrl = gtk4::EventControllerKey::new();
    {
        let w = win.clone();
        let tv = text_view.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                w.close();
                tv.grab_focus();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    win.add_controller(key_ctrl);

    win.set_child(Some(&root));
    win.present();
}

fn attach_image_widget(
    text_view: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    iter: &mut gtk4::TextIter,
    path: &str,
    initial_width: Option<i32>,
    on_changed: Rc<dyn Fn()>,
) {
    let anchor = buf.create_child_anchor(iter);
    let is_confined_media = (|| {
        let base = std::fs::canonicalize(notes_desktop::paths::media_dir()).ok()?;
        let target = std::fs::canonicalize(path).ok()?;
        Some(target.starts_with(&base))
    })()
    .unwrap_or(false);
    if !is_confined_media {
        let fallback = gtk4::Label::new(Some("[Blocked external image path]"));
        fallback.set_widget_name(&format!("media:{path}"));
        text_view.add_child_at_anchor(&fallback, &anchor);
        return;
    }

    let width_state = Rc::new(RefCell::new(initial_width.unwrap_or(340).clamp(120, 1400)));
    let aspect_ratio = gdk::Texture::from_filename(path)
        .ok()
        .filter(|t| t.width() > 0 && t.height() > 0)
        .map(|t| t.height() as f64 / t.width() as f64)
        .unwrap_or(0.6);

    let container = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(2)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    container.set_widget_name(&format!("media:{}|{path}", *width_state.borrow()));

    let controls = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(4)
        .halign(gtk4::Align::Start)
        .build();
    let shrink_btn = gtk4::Button::builder()
        .icon_name("list-remove-symbolic")
        .tooltip_text("Resize Smaller")
        .css_classes(["flat", "circular"])
        .build();
    let grow_btn = gtk4::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("Resize Larger")
        .css_classes(["flat", "circular"])
        .build();
    let fs_btn = gtk4::Button::builder()
        .icon_name("view-fullscreen-symbolic")
        .tooltip_text("View Full Screen")
        .css_classes(["flat", "circular"])
        .build();
    let drag_handle = gtk4::Label::builder()
        .label("⤡")
        .tooltip_text("Drag to resize image")
        .css_classes(["dim-label", "caption"])
        .build();

    controls.append(&shrink_btn);
    controls.append(&grow_btn);
    controls.append(&fs_btn);
    controls.append(&drag_handle);

    let pic = gtk4::Picture::for_filename(path);
    pic.set_can_shrink(true);
    pic.set_content_fit(gtk4::ContentFit::Contain);
    let init_w = *width_state.borrow();
    let init_h = ((init_w as f64) * aspect_ratio).round().max(60.0) as i32;
    pic.set_size_request(init_w, init_h);
    pic.set_tooltip_text(Some(path));

    let apply_size = {
        let pic = pic.clone();
        let container = container.clone();
        let path_owned = path.to_string();
        let on_changed = on_changed.clone();
        move |new_w: i32| {
            let w = new_w.clamp(120, 1400);
            let h = ((w as f64) * aspect_ratio).round().max(60.0) as i32;
            pic.set_size_request(w, h);
            container.set_widget_name(&format!("media:{w}|{path_owned}"));
            on_changed();
        }
    };

    {
        let ws = width_state.clone();
        let ap = apply_size.clone();
        shrink_btn.connect_clicked(move |_| {
            let next = (*ws.borrow() - 60).clamp(120, 1400);
            *ws.borrow_mut() = next;
            ap(next);
        });
    }
    {
        let ws = width_state.clone();
        let ap = apply_size.clone();
        grow_btn.connect_clicked(move |_| {
            let next = (*ws.borrow() + 60).clamp(120, 1400);
            *ws.borrow_mut() = next;
            ap(next);
        });
    }
    {
        let tv = text_view.clone();
        let path_owned = path.to_string();
        fs_btn.connect_clicked(move |_| {
            show_fullscreen_image_viewer(&tv, &path_owned);
        });
    }
    {
        let drag = gtk4::GestureDrag::new();
        let start_w = Rc::new(RefCell::new(init_w));
        let ws = width_state.clone();
        let sw = start_w.clone();
        drag.connect_drag_begin(move |_, _, _| {
            *sw.borrow_mut() = *ws.borrow();
        });
        let ws2 = width_state.clone();
        let sw2 = start_w.clone();
        let ap = apply_size.clone();
        drag.connect_drag_update(move |_, dx, _| {
            let next = (*sw2.borrow() + dx.round() as i32).clamp(120, 1400);
            *ws2.borrow_mut() = next;
            ap(next);
        });
        drag_handle.add_controller(drag);
    }

    container.append(&pic);
    container.append(&controls);
    text_view.add_child_at_anchor(&container, &anchor);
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

        if !all_match_target {
            if let Some(mut fresh_start) = buf.iter_at_line(line) {
                let prefix = if ordered {
                    format!("{}. ", idx + 1)
                } else {
                    "• ".to_string()
                };
                buf.insert(&mut fresh_start, &prefix);
            }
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
    buf.remove_all_tags(&start, &end);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_codec_roundtrip_when_display_available() {
        // Skip gracefully if no Wayland/X11 display is attached in CI/headless shell
        if gtk4::init().is_err() {
            return;
        }
        let table = create_tag_table();
        let buf = gtk4::TextBuffer::new(Some(&table));
        let tv = gtk4::TextView::with_buffer(&buf);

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
