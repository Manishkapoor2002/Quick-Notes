use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use notes_core::ShortcutConfig;
use notes_db::DbHandle;

use crate::dialogs::{show_insert_link_dialog, show_insert_table_dialog};
use crate::rich_codec::{
    DocUndoStack, TAG_BOLD, TAG_CODE, TAG_ITALIC, TAG_STRIKETHROUGH, TAG_UNDERLINE, UndoEntry,
    adjust_indent, apply_markdown_syntax_highlighting, clear_selection_fg_color,
    clear_selection_formatting, extract_rich_doc, get_or_create_color_tag, handle_editor_enter,
    insert_checklist_at_cursor, insert_image_at_cursor, insert_or_apply_hyperlink,
    insert_rich_doc_at_cursor, insert_table_at_cursor, load_rich_doc, restore_cursor_offset,
    set_current_line_heading, toggle_inline_tag, toggle_list_prefix,
};

fn restore_undo_entry(
    tv: &gtk4::TextView,
    undo_stack: &Rc<RefCell<DocUndoStack>>,
    entry: &UndoEntry,
    on_changed: &Rc<dyn Fn()>,
    on_restore_meta: Option<&Rc<dyn Fn(&UndoEntry)>>,
) {
    undo_stack.borrow_mut().restoring = true;
    if let Some(meta_cb) = on_restore_meta {
        meta_cb(entry);
    }
    if tv.has_css_class("md-raw-editor") {
        let md = notes_core::rich_doc_to_markdown("", &entry.doc);
        let raw_doc = notes_core::RichDoc::from_plain_text(md.trim_end_matches('\n'));
        load_rich_doc(tv, &raw_doc, on_changed.clone());
        apply_markdown_syntax_highlighting(&tv.buffer());
    } else {
        load_rich_doc(tv, &entry.doc, on_changed.clone());
    }
    restore_cursor_offset(&tv.buffer(), entry.cursor_offset);
    on_changed();
    undo_stack.borrow_mut().restoring = false;
    undo_stack.borrow().notify();
}

/// Performs undo on `text_view` without wiping the redo stack.
pub fn perform_undo(
    tv: &gtk4::TextView,
    undo_stack: &Rc<RefCell<DocUndoStack>>,
    on_changed: &Rc<dyn Fn()>,
    on_restore_meta: Option<&Rc<dyn Fn(&UndoEntry)>>,
) {
    if !tv.is_editable() {
        return;
    }
    let entry = undo_stack.borrow_mut().undo();
    if let Some(entry) = entry {
        restore_undo_entry(tv, undo_stack, &entry, on_changed, on_restore_meta);
    } else {
        undo_stack.borrow().notify();
    }
}

/// Performs redo on `text_view` without wiping the redo stack.
pub fn perform_redo(
    tv: &gtk4::TextView,
    undo_stack: &Rc<RefCell<DocUndoStack>>,
    on_changed: &Rc<dyn Fn()>,
    on_restore_meta: Option<&Rc<dyn Fn(&UndoEntry)>>,
) {
    if !tv.is_editable() {
        return;
    }
    let entry = undo_stack.borrow_mut().redo();
    if let Some(entry) = entry {
        restore_undo_entry(tv, undo_stack, &entry, on_changed, on_restore_meta);
    } else {
        undo_stack.borrow().notify();
    }
}

/// Builds the compact rich-text formatting toolbar for a `GtkTextView`.
pub fn build_formatting_bar(
    text_view: &gtk4::TextView,
    on_checklist_toggled: Rc<dyn Fn()>,
    undo_stack: Rc<RefCell<DocUndoStack>>,
    on_restore_meta: Option<Rc<dyn Fn(&UndoEntry)>>,
) -> gtk4::Box {
    let bar = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(4)
        .margin_start(8)
        .margin_end(8)
        .margin_top(4)
        .margin_bottom(4)
        .build();

    let undo_btn = gtk4::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text("Undo (Ctrl+Z)")
        .css_classes(["flat"])
        .sensitive(false)
        .build();
    {
        let tv = text_view.clone();
        let us = undo_stack.clone();
        let cb = on_checklist_toggled.clone();
        let rm = on_restore_meta.clone();
        undo_btn.connect_clicked(move |_| {
            perform_undo(&tv, &us, &cb, rm.as_ref());
            tv.grab_focus();
        });
    }
    bar.append(&undo_btn);

    let redo_btn = gtk4::Button::builder()
        .icon_name("edit-redo-symbolic")
        .tooltip_text("Redo (Ctrl+Y)")
        .css_classes(["flat"])
        .sensitive(false)
        .build();
    {
        let tv = text_view.clone();
        let us = undo_stack.clone();
        let cb = on_checklist_toggled.clone();
        let rm = on_restore_meta.clone();
        redo_btn.connect_clicked(move |_| {
            perform_redo(&tv, &us, &cb, rm.as_ref());
            tv.grab_focus();
        });
    }
    bar.append(&redo_btn);
    {
        let u_btn = undo_btn.clone();
        let r_btn = redo_btn.clone();
        undo_stack.borrow_mut().set_on_change(Rc::new(move |can_u, can_r| {
            u_btn.set_sensitive(can_u);
            r_btn.set_sensitive(can_r);
        }));
    }

    bar.append(&gtk4::Separator::new(gtk4::Orientation::Vertical));

    let add_inline_btn = |icon: &str, tooltip: &str, tag: &'static str| {
        let btn = gtk4::Button::builder()
            .icon_name(icon)
            .tooltip_text(tooltip)
            .css_classes(["flat"])
            .build();
        let tv = text_view.clone();
        let cb = on_checklist_toggled.clone();
        btn.connect_clicked(move |_| {
            toggle_inline_tag(&tv.buffer(), tag);
            cb();
            tv.grab_focus();
        });
        bar.append(&btn);
    };

    add_inline_btn("format-text-bold-symbolic", "Bold (Ctrl+B)", TAG_BOLD);
    add_inline_btn("format-text-italic-symbolic", "Italic (Ctrl+I)", TAG_ITALIC);
    add_inline_btn(
        "format-text-underline-symbolic",
        "Underline (Ctrl+U)",
        TAG_UNDERLINE,
    );
    add_inline_btn(
        "format-text-strikethrough-symbolic",
        "Strikethrough (Ctrl+Shift+X)",
        TAG_STRIKETHROUGH,
    );
    add_inline_btn("text-x-generic-symbolic", "Inline Code", TAG_CODE);

    bar.append(&gtk4::Separator::new(gtk4::Orientation::Vertical));

    // Headings popover
    let heading_pop_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    let heading_pop = gtk4::Popover::builder().child(&heading_pop_box).build();
    for (label, lvl) in [
        ("Heading 1", 1u8),
        ("Heading 2", 2u8),
        ("Heading 3", 3u8),
        ("Body Text", 0u8),
    ] {
        let b = gtk4::Button::builder()
            .label(label)
            .tooltip_text(format!("Apply {label}"))
            .css_classes(["flat"])
            .build();
        let tv = text_view.clone();
        let pop = heading_pop.clone();
        let cb = on_checklist_toggled.clone();
        b.connect_clicked(move |_| {
            set_current_line_heading(&tv.buffer(), lvl);
            cb();
            pop.popdown();
            tv.grab_focus();
        });
        heading_pop_box.append(&b);
    }
    let heading_btn = gtk4::MenuButton::builder()
        .label("H")
        .tooltip_text("Heading Style")
        .popover(&heading_pop)
        .css_classes(["flat"])
        .build();
    bar.append(&heading_btn);

    // Checklist button
    let check_btn = gtk4::Button::builder()
        .icon_name("checkbox-checked-symbolic")
        .tooltip_text("Toggle Checklist (Ctrl+Shift+C)")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        let cb = on_checklist_toggled.clone();
        check_btn.connect_clicked(move |_| {
            insert_checklist_at_cursor(&tv, cb.clone());
            tv.grab_focus();
        });
    }
    bar.append(&check_btn);

    // Bullet list
    let bullet_btn = gtk4::Button::builder()
        .icon_name("view-list-bullet-symbolic")
        .tooltip_text("Bulleted List (Ctrl+Shift+L)")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        let cb = on_checklist_toggled.clone();
        bullet_btn.connect_clicked(move |_| {
            toggle_list_prefix(&tv.buffer(), false);
            cb();
            tv.grab_focus();
        });
    }
    bar.append(&bullet_btn);

    // Ordered list
    let ordered_btn = gtk4::Button::builder()
        .icon_name("view-list-ordered-symbolic")
        .tooltip_text("Numbered List (Ctrl+Shift+O)")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        let cb = on_checklist_toggled.clone();
        ordered_btn.connect_clicked(move |_| {
            toggle_list_prefix(&tv.buffer(), true);
            cb();
            tv.grab_focus();
        });
    }
    bar.append(&ordered_btn);

    bar.append(&gtk4::Separator::new(gtk4::Orientation::Vertical));

    // Highlight color quick-picker
    let hl_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let hl_pop = gtk4::Popover::builder().child(&hl_box).build();
    for (name, hex) in [
        ("Yellow", "#FEF08A"),
        ("Mint", "#BBF7D0"),
        ("Sky", "#BAE6FD"),
        ("Rose", "#FECDD3"),
    ] {
        let b = gtk4::Button::builder()
            .label(name)
            .tooltip_text(format!("Highlight selection in {name}"))
            .css_classes(["flat"])
            .build();
        let tv = text_view.clone();
        let pop = hl_pop.clone();
        let cb = on_checklist_toggled.clone();
        b.connect_clicked(move |_| {
            let buf = tv.buffer();
            if let Some((start, end)) = buf.selection_bounds() {
                if let Some(tag) = get_or_create_color_tag(&buf.tag_table(), false, hex) {
                    buf.apply_tag(&tag, &start, &end);
                    cb();
                }
            }
            pop.popdown();
            tv.grab_focus();
        });
        hl_box.append(&b);
    }
    let hl_btn = gtk4::MenuButton::builder()
        .icon_name("applications-graphics-symbolic")
        .tooltip_text("Highlight Color")
        .popover(&hl_pop)
        .css_classes(["flat"])
        .build();
    bar.append(&hl_btn);

    // Font color quick-picker (supports multiple font colors in the same note)
    let fg_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let fg_pop = gtk4::Popover::builder().child(&fg_box).build();
    let fg_reset_btn = gtk4::Button::builder()
        .label("Default")
        .tooltip_text("Reset font color to default")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        let pop = fg_pop.clone();
        let cb = on_checklist_toggled.clone();
        fg_reset_btn.connect_clicked(move |_| {
            clear_selection_fg_color(&tv.buffer());
            cb();
            pop.popdown();
            tv.grab_focus();
        });
    }
    fg_box.append(&fg_reset_btn);
    for (name, hex) in [
        ("Red", "#DC2626"),
        ("Orange", "#EA580C"),
        ("Green", "#16A34A"),
        ("Blue", "#2563EB"),
        ("Purple", "#9333EA"),
        ("Gray", "#64748B"),
    ] {
        let b = gtk4::Button::builder()
            .label(name)
            .tooltip_text(format!("Set font color to {name}"))
            .css_classes(["flat"])
            .build();
        let tv = text_view.clone();
        let pop = fg_pop.clone();
        let cb = on_checklist_toggled.clone();
        b.connect_clicked(move |_| {
            let buf = tv.buffer();
            if let Some((start, end)) = buf.selection_bounds() {
                clear_selection_fg_color(&buf);
                if let Some(tag) = get_or_create_color_tag(&buf.tag_table(), true, hex) {
                    buf.apply_tag(&tag, &start, &end);
                    cb();
                }
            }
            pop.popdown();
            tv.grab_focus();
        });
        fg_box.append(&b);
    }
    let fg_btn = gtk4::MenuButton::builder()
        .icon_name("color-select-symbolic")
        .tooltip_text("Font Color (Multiple colors per note)")
        .popover(&fg_pop)
        .css_classes(["flat"])
        .build();
    bar.append(&fg_btn);

    // Hyperlink button (Ctrl+K)
    let link_btn = gtk4::Button::builder()
        .icon_name("insert-link-symbolic")
        .tooltip_text("Insert Hyperlink (Ctrl+K)")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        let cb = on_checklist_toggled.clone();
        link_btn.connect_clicked(move |_| {
            let buf = tv.buffer();
            let has_sel = buf.selection_bounds().is_some();
            let tv_c = tv.clone();
            let cb_c = cb.clone();
            show_insert_link_dialog(&tv, has_sel, move |label, url| {
                if insert_or_apply_hyperlink(&tv_c.buffer(), &label, &url) {
                    cb_c();
                }
                tv_c.grab_focus();
            });
        });
    }
    bar.append(&link_btn);

    // Text Wrapping toggle
    let wrap_btn = gtk4::ToggleButton::builder()
        .icon_name("view-wrapped-symbolic")
        .tooltip_text("Toggle Text Wrapping")
        .active(text_view.wrap_mode() != gtk4::WrapMode::None)
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        wrap_btn.connect_toggled(move |btn| {
            tv.set_wrap_mode(if btn.is_active() {
                gtk4::WrapMode::WordChar
            } else {
                gtk4::WrapMode::None
            });
            tv.grab_focus();
        });
    }
    bar.append(&wrap_btn);

    // Insert Image from file
    let img_btn = gtk4::Button::builder()
        .icon_name("insert-image-symbolic")
        .tooltip_text("Insert Image from File")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        let cb = on_checklist_toggled.clone();
        img_btn.connect_clicked(move |_| {
            let filter = gtk4::FileFilter::new();
            filter.set_name(Some("Images (PNG, JPEG, WebP, GIF, SVG)"));
            filter.add_mime_type("image/*");
            let filters = gtk4::gio::ListStore::new::<gtk4::FileFilter>();
            filters.append(&filter);
            let dialog = gtk4::FileDialog::builder()
                .title("Insert Image")
                .filters(&filters)
                .build();
            let parent = tv.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            let tv_c = tv.clone();
            let cb_c = cb.clone();
            dialog.open(parent.as_ref(), None::<&gtk4::gio::Cancellable>, move |res| {
                if let Ok(file) = res {
                    if let Some(src_path) = file.path() {
                        if let Ok(saved) = notes_desktop::screenshot::import_image_to_media(&src_path) {
                            insert_image_at_cursor(&tv_c, &saved);
                            cb_c();
                            tv_c.grab_focus();
                        }
                    }
                }
            });
        });
    }
    bar.append(&img_btn);

    // Capture & Insert Screenshot
    let shot_btn = gtk4::Button::builder()
        .icon_name("camera-photo-symbolic")
        .tooltip_text("Capture & Insert Screenshot")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        let cb = on_checklist_toggled.clone();
        shot_btn.connect_clicked(move |_| {
            let tv_c = tv.clone();
            let cb_c = cb.clone();
            notes_desktop::screenshot::capture_screenshot_async(move |res| {
                if let Ok(saved) = res {
                    insert_image_at_cursor(&tv_c, &saved);
                    cb_c();
                    tv_c.grab_focus();
                }
            });
        });
    }
    bar.append(&shot_btn);

    // Insert Table
    let table_btn = gtk4::Button::builder()
        .icon_name("view-grid-symbolic")
        .tooltip_text("Insert Table (Rows × Columns)")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        let cb = on_checklist_toggled.clone();
        table_btn.connect_clicked(move |_| {
            let tv_c = tv.clone();
            let cb_c = cb.clone();
            show_insert_table_dialog(&tv, move |rows, cols| {
                insert_table_at_cursor(&tv_c, rows, cols, cb_c.clone());
                tv_c.grab_focus();
            });
        });
    }
    bar.append(&table_btn);

    // Independent section-level Markdown tool
    let md_btn = gtk4::Button::builder()
        .label("MD")
        .tooltip_text("Insert / Edit Markdown Section (Ctrl+Shift+M)")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        let cb = on_checklist_toggled.clone();
        md_btn.connect_clicked(move |_| {
            show_markdown_section_dialog(&tv, cb.clone());
        });
    }
    bar.append(&md_btn);

    // Drag-and-drop content block reordering
    let reorder_btn = gtk4::Button::builder()
        .icon_name("view-sort-ascending-symbolic")
        .tooltip_text("Reorder / Drag-and-Drop Content Blocks")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        let cb = on_checklist_toggled.clone();
        reorder_btn.connect_clicked(move |_| {
            show_reorder_blocks_dialog(&tv, cb.clone());
        });
    }
    bar.append(&reorder_btn);

    // Clear formatting
    let clear_btn = gtk4::Button::builder()
        .icon_name("edit-clear-symbolic")
        .tooltip_text("Clear Formatting")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        let cb = on_checklist_toggled.clone();
        clear_btn.connect_clicked(move |_| {
            clear_selection_formatting(&tv.buffer());
            cb();
            tv.grab_focus();
        });
    }
    bar.append(&clear_btn);

    // Emoji chooser
    let emoji_btn = gtk4::Button::builder()
        .icon_name("face-smile-symbolic")
        .tooltip_text("Insert Emoji")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        emoji_btn.connect_clicked(move |_| {
            tv.emit_insert_emoji();
        });
    }
    bar.append(&emoji_btn);

    bar
}

/// Opens an independent section-level Markdown editor dialog with live preview.
/// Pre-fills with the current selection (if any) and inserts/replaces only that section.
pub fn show_markdown_section_dialog(text_view: &gtk4::TextView, on_changed: Rc<dyn Fn()>) {
    let parent = text_view
        .root()
        .and_then(|r| r.downcast::<gtk4::Window>().ok());
    let has_selection = text_view.buffer().selection_bounds().is_some();
    let initial_md = text_view
        .buffer()
        .selection_bounds()
        .map(|(s, e)| text_view.buffer().text(&s, &e, false).to_string())
        .unwrap_or_default();

    let dlg = gtk4::Window::builder()
        .title(if has_selection {
            "Edit Markdown Section"
        } else {
            "Insert Markdown Section"
        })
        .default_width(760)
        .default_height(460)
        .modal(true)
        .build();
    if let Some(win) = &parent {
        dlg.set_transient_for(Some(win));
    }

    let root = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(8)
        .margin_start(12)
        .margin_end(12)
        .margin_top(12)
        .margin_bottom(12)
        .build();

    let paned = gtk4::Paned::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .vexpand(true)
        .position(360)
        .build();

    let md_view = gtk4::TextView::builder()
        .wrap_mode(gtk4::WrapMode::WordChar)
        .monospace(true)
        .left_margin(10)
        .right_margin(10)
        .top_margin(10)
        .bottom_margin(10)
        .css_classes(["md-raw-editor"])
        .build();
    md_view.buffer().set_text(&initial_md);
    apply_markdown_syntax_highlighting(&md_view.buffer());
    let md_scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .child(&md_view)
        .build();

    let preview_view = gtk4::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .left_margin(10)
        .right_margin(10)
        .top_margin(10)
        .bottom_margin(10)
        .build();
    let preview_scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .child(&preview_view)
        .build();

    let initial_doc = notes_core::export::markdown_body_to_rich_doc(&initial_md);
    load_rich_doc(&preview_view, &initial_doc, Rc::new(|| {}));

    {
        let pv = preview_view.clone();
        md_view.buffer().connect_changed(move |buf| {
            apply_markdown_syntax_highlighting(buf);
            let raw = buf.text(&buf.start_iter(), &buf.end_iter(), false).to_string();
            let doc = notes_core::export::markdown_body_to_rich_doc(&raw);
            load_rich_doc(&pv, &doc, Rc::new(|| {}));
        });
    }

    paned.set_start_child(Some(&md_scroll));
    paned.set_end_child(Some(&preview_scroll));
    root.append(&paned);

    let actions = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .halign(gtk4::Align::End)
        .build();
    let cancel_btn = gtk4::Button::builder().label("Cancel").build();
    let apply_btn = gtk4::Button::builder()
        .label(if has_selection {
            "Replace Selection"
        } else {
            "Insert Section"
        })
        .css_classes(["suggested-action"])
        .build();

    {
        let d = dlg.clone();
        cancel_btn.connect_clicked(move |_| d.close());
    }
    {
        let d = dlg.clone();
        let mv = md_view.clone();
        let tv = text_view.clone();
        let cb = on_changed.clone();
        apply_btn.connect_clicked(move |_| {
            let b = mv.buffer();
            let raw = b.text(&b.start_iter(), &b.end_iter(), false).to_string();
            if !raw.trim().is_empty() {
                let doc = notes_core::export::markdown_body_to_rich_doc(&raw);
                insert_rich_doc_at_cursor(&tv, &doc, cb.clone());
                cb();
            }
            d.close();
            tv.grab_focus();
        });
    }

    actions.append(&cancel_btn);
    actions.append(&apply_btn);
    root.append(&actions);

    dlg.set_child(Some(&root));
    dlg.present();
    md_view.grab_focus();
}

/// Opens a drag-and-drop block reordering dialog preserving all formatting,
/// checklists, tables, and image sizes when applying the new order.
pub fn show_reorder_blocks_dialog(text_view: &gtk4::TextView, on_changed: Rc<dyn Fn()>) {
    let doc = extract_rich_doc(&text_view.buffer());
    if doc.blocks.len() <= 1 {
        return;
    }

    let parent = text_view
        .root()
        .and_then(|r| r.downcast::<gtk4::Window>().ok());
    let dlg = gtk4::Window::builder()
        .title("Reorder Content Blocks")
        .default_width(540)
        .default_height(420)
        .modal(true)
        .build();
    if let Some(win) = &parent {
        dlg.set_transient_for(Some(win));
    }

    let working_doc = Rc::new(RefCell::new(doc));
    let root = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(8)
        .margin_start(12)
        .margin_end(12)
        .margin_top(12)
        .margin_bottom(12)
        .build();

    let hint = gtk4::Label::builder()
        .label("Drag rows using the handle or click ↑ / ↓ to reposition content blocks.")
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();
    root.append(&hint);

    let list_box = gtk4::ListBox::builder()
        .selection_mode(gtk4::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    let scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .child(&list_box)
        .build();
    root.append(&scroll);

    let rebuild_rows: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let rebuild_impl = {
        let lb = list_box.clone();
        let wd = working_doc.clone();
        let rb_ref = rebuild_rows.clone();
        Rc::new(move || {
            while let Some(child) = lb.first_child() {
                lb.remove(&child);
            }
            let blocks = wd.borrow().blocks.clone();
            let count = blocks.len();
            for (idx, blk) in blocks.iter().enumerate() {
                let row_box = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Horizontal)
                    .spacing(8)
                    .margin_start(8)
                    .margin_end(8)
                    .margin_top(6)
                    .margin_bottom(6)
                    .build();

                let handle = gtk4::Image::from_icon_name("list-drag-handle-symbolic");
                handle.set_tooltip_text(Some("Drag to reorder"));
                handle.add_css_class("dim-label");
                row_box.append(&handle);

                let kind_label = match blk.block_type {
                    notes_core::BlockType::Heading => "Heading",
                    notes_core::BlockType::Checklist => "Checklist",
                    notes_core::BlockType::Bullet => "Bullet",
                    notes_core::BlockType::Ordered => "Numbered",
                    notes_core::BlockType::Code => "Code",
                    notes_core::BlockType::Image => "Image",
                    notes_core::BlockType::Table => "Table",
                    notes_core::BlockType::Paragraph => "Text",
                };
                let badge = gtk4::Label::builder()
                    .label(kind_label)
                    .css_classes(["dim-label", "caption"])
                    .width_chars(9)
                    .xalign(0.0)
                    .build();
                row_box.append(&badge);

                let preview = match blk.block_type {
                    notes_core::BlockType::Image => blk
                        .media_path
                        .as_deref()
                        .and_then(|p| std::path::Path::new(p).file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("Embedded image")
                        .to_string(),
                    notes_core::BlockType::Table => {
                        let r = blk.table.as_ref().map(|t| t.rows.len()).unwrap_or(0);
                        let c = blk
                            .table
                            .as_ref()
                            .and_then(|t| t.rows.first())
                            .map(|row| row.len())
                            .unwrap_or(0);
                        format!("Table ({r}×{c})")
                    }
                    _ => {
                        let t = blk.text.trim();
                        if t.is_empty() {
                            "(empty line)".to_string()
                        } else {
                            t.chars().take(60).collect()
                        }
                    }
                };
                let title_lbl = gtk4::Label::builder()
                    .label(&preview)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .build();
                row_box.append(&title_lbl);

                let up_btn = gtk4::Button::builder()
                    .icon_name("go-up-symbolic")
                    .tooltip_text("Move Up")
                    .sensitive(idx > 0)
                    .css_classes(["flat", "circular"])
                    .build();
                let down_btn = gtk4::Button::builder()
                    .icon_name("go-down-symbolic")
                    .tooltip_text("Move Down")
                    .sensitive(idx + 1 < count)
                    .css_classes(["flat", "circular"])
                    .build();
                {
                    let wd_c = wd.clone();
                    let rb_c = rb_ref.clone();
                    up_btn.connect_clicked(move |_| {
                        if wd_c.borrow_mut().move_block(idx, idx.saturating_sub(1)) {
                            if let Some(f) = rb_c.borrow().as_ref() {
                                f();
                            }
                        }
                    });
                }
                {
                    let wd_c = wd.clone();
                    let rb_c = rb_ref.clone();
                    down_btn.connect_clicked(move |_| {
                        if wd_c.borrow_mut().move_block(idx, idx + 1) {
                            if let Some(f) = rb_c.borrow().as_ref() {
                                f();
                            }
                        }
                    });
                }
                row_box.append(&up_btn);
                row_box.append(&down_btn);

                let row = gtk4::ListBoxRow::builder()
                    .child(&row_box)
                    .activatable(false)
                    .build();

                // Native GTK4 drag-and-drop source & drop target
                let drag_src = gtk4::DragSource::builder()
                    .actions(gdk::DragAction::MOVE)
                    .build();
                drag_src.connect_prepare(move |_, _, _| {
                    Some(gdk::ContentProvider::for_value(&(idx as i32).to_value()))
                });
                row.add_controller(drag_src);

                let drop_target = gtk4::DropTarget::new(i32::static_type(), gdk::DragAction::MOVE);
                {
                    let wd_c = wd.clone();
                    let rb_c = rb_ref.clone();
                    drop_target.connect_drop(move |_, val, _, _| {
                        let Ok(from_i32) = val.get::<i32>() else {
                            return false;
                        };
                        let from = from_i32.max(0) as usize;
                        if wd_c.borrow_mut().move_block(from, idx) {
                            if let Some(f) = rb_c.borrow().as_ref() {
                                f();
                            }
                            return true;
                        }
                        false
                    });
                }
                row.add_controller(drop_target);

                lb.append(&row);
            }
        })
    };
    *rebuild_rows.borrow_mut() = Some(rebuild_impl.clone());
    rebuild_impl();

    let actions = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .halign(gtk4::Align::End)
        .build();
    let cancel_btn = gtk4::Button::builder().label("Cancel").build();
    let apply_btn = gtk4::Button::builder()
        .label("Apply Order")
        .css_classes(["suggested-action"])
        .build();
    {
        let d = dlg.clone();
        cancel_btn.connect_clicked(move |_| d.close());
    }
    {
        let d = dlg.clone();
        let wd = working_doc.clone();
        let tv = text_view.clone();
        let cb = on_changed.clone();
        apply_btn.connect_clicked(move |_| {
            let reordered = wd.borrow().clone();
            load_rich_doc(&tv, &reordered, cb.clone());
            cb();
            d.close();
            tv.grab_focus();
        });
    }
    actions.append(&cancel_btn);
    actions.append(&apply_btn);
    root.append(&actions);

    dlg.set_child(Some(&root));
    dlg.present();
}

/// Loads customizable keyboard shortcuts from `app_settings`, falling back to defaults.
pub fn load_shortcut_config(db: &DbHandle) -> ShortcutConfig {
    db.get_setting("keyboard_shortcuts")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<ShortcutConfig>(&s).ok())
        .unwrap_or_default()
}

/// Persists customizable keyboard shortcuts into `app_settings`.
pub fn save_shortcut_config(db: &DbHandle, cfg: &ShortcutConfig) {
    if let Ok(json) = serde_json::to_string(cfg) {
        let _ = db.set_setting("keyboard_shortcuts", json);
    }
}

/// Returns `true` if `(key, mods)` matches a GTK accelerator string (e.g. `"<Ctrl><Shift>x"`).
pub fn matches_shortcut(key: gdk::Key, mods: gdk::ModifierType, accel: &str) -> bool {
    let Some((parsed_key, parsed_mods)) = gtk4::accelerator_parse(accel) else {
        return false;
    };
    let relevant = gdk::ModifierType::CONTROL_MASK
        | gdk::ModifierType::SHIFT_MASK
        | gdk::ModifierType::ALT_MASK
        | gdk::ModifierType::SUPER_MASK;
    (mods & relevant) == (parsed_mods & relevant) && key.to_lower() == parsed_key.to_lower()
}

/// Attaches `Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z` to any container (e.g., `editor_vbox`),
/// deferring widget reconstruction via `glib::idle_add_local_once` so GTK4 never destroys
/// anchored child widgets synchronously during key-event dispatch.
pub fn attach_undo_redo_shortcuts(
    container: &impl IsA<gtk4::Widget>,
    text_view: &gtk4::TextView,
    on_changed: Rc<dyn Fn()>,
    shortcuts: Rc<RefCell<ShortcutConfig>>,
    undo_stack: Rc<RefCell<DocUndoStack>>,
    on_restore_meta: Option<Rc<dyn Fn(&UndoEntry)>>,
) {
    let ctrl = gtk4::EventControllerKey::new();
    ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let tv = text_view.clone();
    ctrl.connect_key_pressed(move |_, key, _, mods| {
        if !tv.is_editable() {
            return glib::Propagation::Proceed;
        }
        let has_ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
        let has_shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        let cfg = shortcuts.borrow().clone();

        if has_ctrl && !has_shift && matches!(key, gdk::Key::z | gdk::Key::Z) {
            let tv_c = tv.clone();
            let us_c = undo_stack.clone();
            let cb_c = on_changed.clone();
            let rm_c = on_restore_meta.clone();
            glib::idle_add_local_once(move || {
                perform_undo(&tv_c, &us_c, &cb_c, rm_c.as_ref());
            });
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.redo)
            || (has_ctrl && has_shift && matches!(key, gdk::Key::z | gdk::Key::Z))
        {
            let tv_c = tv.clone();
            let us_c = undo_stack.clone();
            let cb_c = on_changed.clone();
            let rm_c = on_restore_meta.clone();
            glib::idle_add_local_once(move || {
                perform_redo(&tv_c, &us_c, &cb_c, rm_c.as_ref());
            });
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    container.add_controller(ctrl);
}

/// Attaches editor keyboard shortcuts (`Ctrl+B/I/U/K/X`, `Ctrl+Shift+X/C/L/O/Arrows`, `Tab`/`Shift+Tab`).
pub fn attach_editor_shortcuts(
    text_view: &gtk4::TextView,
    on_checklist_toggled: Rc<dyn Fn()>,
    shortcuts: Rc<RefCell<ShortcutConfig>>,
) {
    let ctrl = gtk4::EventControllerKey::new();
    ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let tv = text_view.clone();

    ctrl.connect_key_pressed(move |_, key, _, mods| {
        let has_ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
        let has_shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        let cfg = shortcuts.borrow().clone();

        if matches_shortcut(key, mods, &cfg.strikethrough) {
            toggle_inline_tag(&tv.buffer(), TAG_STRIKETHROUGH);
            on_checklist_toggled();
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.checklist) {
            insert_checklist_at_cursor(&tv, on_checklist_toggled.clone());
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.bullet_list) {
            toggle_list_prefix(&tv.buffer(), false);
            on_checklist_toggled();
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.numbered_list) {
            toggle_list_prefix(&tv.buffer(), true);
            on_checklist_toggled();
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.bold) {
            toggle_inline_tag(&tv.buffer(), TAG_BOLD);
            on_checklist_toggled();
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.italic) {
            toggle_inline_tag(&tv.buffer(), TAG_ITALIC);
            on_checklist_toggled();
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.underline) {
            toggle_inline_tag(&tv.buffer(), TAG_UNDERLINE);
            on_checklist_toggled();
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.hyperlink) {
            if tv.is_editable() {
                let has_sel = tv.buffer().selection_bounds().is_some();
                let tv_c = tv.clone();
                let cb_c = on_checklist_toggled.clone();
                show_insert_link_dialog(&tv, has_sel, move |label, url| {
                    if insert_or_apply_hyperlink(&tv_c.buffer(), &label, &url) {
                        cb_c();
                    }
                    tv_c.grab_focus();
                });
                return glib::Propagation::Stop;
            }
        }
        if matches_shortcut(key, mods, &cfg.cut) {
            if tv.is_editable() {
                tv.emit_cut_clipboard();
                on_checklist_toggled();
                return glib::Propagation::Stop;
            }
        }
        if has_ctrl && !has_shift && matches!(key, gdk::Key::v | gdk::Key::V) {
            if tv.is_editable() {
                if let Some(display) = gdk::Display::default() {
                    let clipboard = display.clipboard();
                    let formats = clipboard.formats();
                    let has_image = formats.contains_type(gdk::Texture::static_type())
                        || formats.contain_mime_type("image/png")
                        || formats.contain_mime_type("image/jpeg")
                        || formats.contain_mime_type("image/webp");
                    if has_image {
                        let tv_c = tv.clone();
                        let cb_c = on_checklist_toggled.clone();
                        clipboard.read_texture_async(None::<&gtk4::gio::Cancellable>, move |res| {
                            if let Ok(Some(texture)) = res {
                                if let Ok(dest) = notes_desktop::screenshot::new_media_png_path() {
                                    if texture.save_to_png(&dest).is_ok() {
                                        let _ = notes_desktop::screenshot::lock_media_file_perms(&dest);
                                        insert_image_at_cursor(&tv_c, &dest);
                                        cb_c();
                                        tv_c.grab_focus();
                                    }
                                }
                            }
                        });
                        return glib::Propagation::Stop;
                    }
                }
            }
        }

        if has_ctrl && has_shift {
            match key {
                gdk::Key::Left
                | gdk::Key::KP_Left
                | gdk::Key::Right
                | gdk::Key::KP_Right
                | gdk::Key::Up
                | gdk::Key::KP_Up
                | gdk::Key::Down
                | gdk::Key::KP_Down => {
                    extend_selection_by_key(&tv, key);
                    return glib::Propagation::Stop;
                }
                _ => {}
            }
        } else if key == gdk::Key::ISO_Left_Tab || (has_shift && key == gdk::Key::Tab) {
            if tv.is_editable() {
                adjust_indent(&tv.buffer(), -1);
                on_checklist_toggled();
                return glib::Propagation::Stop;
            }
        } else if key == gdk::Key::Tab {
            if tv.is_editable() {
                adjust_indent(&tv.buffer(), 1);
                on_checklist_toggled();
                return glib::Propagation::Stop;
            }
        } else if (key == gdk::Key::Return || key == gdk::Key::KP_Enter)
            && !has_ctrl
            && !has_shift
            && tv.is_editable()
        {
            if handle_editor_enter(&tv, on_checklist_toggled.clone()) {
                on_checklist_toggled();
                return glib::Propagation::Stop;
            }
        }

        glib::Propagation::Proceed
    });

    text_view.add_controller(ctrl);
}

fn extend_selection_by_key(tv: &gtk4::TextView, key: gdk::Key) {
    let buf = tv.buffer();
    let insert_mark = buf.get_insert();
    let mut iter = buf.iter_at_mark(&insert_mark);

    match key {
        gdk::Key::Left | gdk::Key::KP_Left => {
            iter.backward_word_start();
        }
        gdk::Key::Right | gdk::Key::KP_Right => {
            iter.forward_word_end();
        }
        gdk::Key::Up | gdk::Key::KP_Up => {
            let line_offset = iter.line_offset();
            if iter.backward_line() {
                let mut line_end = iter;
                if !line_end.ends_line() {
                    line_end.forward_to_line_end();
                }
                iter.set_line_offset(line_offset.min(line_end.line_offset()));
            } else {
                iter = buf.start_iter();
            }
        }
        gdk::Key::Down | gdk::Key::KP_Down => {
            let line_offset = iter.line_offset();
            if iter.forward_line() {
                let mut line_end = iter;
                if !line_end.ends_line() {
                    line_end.forward_to_line_end();
                }
                iter.set_line_offset(line_offset.min(line_end.line_offset()));
            } else {
                iter = buf.end_iter();
            }
        }
        _ => return,
    }

    buf.move_mark(&insert_mark, &iter);
    tv.scroll_mark_onscreen(&insert_mark);
}
