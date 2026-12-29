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
    clear_selection_formatting, get_or_create_color_tag, handle_editor_enter,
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
    undo_stack.borrow_mut().rendering = true;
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
    let buf = tv.buffer();
    restore_cursor_offset(&buf, entry.cursor_offset);
    if entry.selection_bound != entry.cursor_offset {
        let bound = buf.iter_at_offset(entry.selection_bound.clamp(0, buf.char_count()));
        buf.select_range(&buf.iter_at_mark(&buf.get_insert()), &bound);
    }
    undo_stack.borrow_mut().rendering = false;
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
    add_inline_btn("qn-code-symbolic", "Inline Code", TAG_CODE);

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
            if let Some((start, end)) = buf.selection_bounds()
                && let Some(tag) = get_or_create_color_tag(&buf.tag_table(), false, hex) {
                    buf.apply_tag(&tag, &start, &end);
                    cb();
                }
            pop.popdown();
            tv.grab_focus();
        });
        hl_box.append(&b);
    }
    let hl_btn = gtk4::MenuButton::builder()
        .icon_name("qn-highlight-symbolic")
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
        .icon_name("qn-text-color-symbolic")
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
        .icon_name("qn-wrap-text-symbolic")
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
                if let Ok(file) = res
                    && let Some(src_path) = file.path()
                        && let Ok(saved) = notes_desktop::screenshot::import_image_to_media(&src_path) {
                            insert_image_at_cursor(&tv_c, &saved);
                            cb_c();
                            tv_c.grab_focus();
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
        .icon_name("qn-table-symbolic")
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

    // Independent section-level Markdown editor tool
    let md_btn = gtk4::Button::builder()
        .icon_name("qn-markdown-symbolic")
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

    // Clear formatting
    let clear_btn = gtk4::Button::builder()
        .icon_name("qn-clear-format-symbolic")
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
        if matches_shortcut(key, mods, &cfg.hyperlink)
            && tv.is_editable() {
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
        if matches_shortcut(key, mods, &cfg.cut)
            && tv.is_editable() {
                tv.emit_cut_clipboard();
                on_checklist_toggled();
                return glib::Propagation::Stop;
            }
        if has_ctrl && !has_shift && matches!(key, gdk::Key::v | gdk::Key::V)
            && tv.is_editable()
                && let Some(display) = gdk::Display::default() {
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
                            if let Ok(Some(texture)) = res
                                && let Ok(dest) = notes_desktop::screenshot::new_media_png_path()
                                    && texture.save_to_png(&dest).is_ok() {
                                        let _ = notes_desktop::screenshot::lock_media_file_perms(&dest);
                                        insert_image_at_cursor(&tv_c, &dest);
                                        cb_c();
                                        tv_c.grab_focus();
                                    }
                        });
                        return glib::Propagation::Stop;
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
            if tv.is_focus() && tv.is_editable() {
                adjust_indent(&tv.buffer(), -1);
                on_checklist_toggled();
                return glib::Propagation::Stop;
            }
        } else if key == gdk::Key::Tab {
            if tv.is_focus() && tv.is_editable() {
                adjust_indent(&tv.buffer(), 1);
                on_checklist_toggled();
                return glib::Propagation::Stop;
            }
        } else if (key == gdk::Key::Return || key == gdk::Key::KP_Enter)
            && !has_ctrl
            && !has_shift
            && tv.is_editable()
            && handle_editor_enter(&tv, on_checklist_toggled.clone()) {
                on_checklist_toggled();
                return glib::Propagation::Stop;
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

/// Opens a section-level Markdown editor dialog with live rendered preview.
/// Applies only the edited Markdown snippet at the cursor/selection without converting
/// the entire note out of Rich mode.
pub fn show_markdown_section_dialog(
    target_view: &gtk4::TextView,
    on_applied: Rc<dyn Fn()>,
) {
    use libadwaita as adw;
    use adw::prelude::*;

    let initial_md = target_view
        .buffer()
        .selection_bounds()
        .map(|(s, e)| target_view.buffer().text(&s, &e, false).to_string())
        .unwrap_or_default();

    let parent = target_view
        .root()
        .and_then(|r| r.downcast::<gtk4::Window>().ok());

    let win = adw::Window::builder()
        .title("Markdown Section Tool")
        .default_width(980)
        .default_height(600)
        .modal(true)
        .build();
    if let Some(p) = &parent {
        win.set_transient_for(Some(p));
    }

    let header = adw::HeaderBar::new();
    header.set_show_end_title_buttons(false);
    header.set_show_start_title_buttons(false);

    let cancel_btn = gtk4::Button::with_label("Cancel");
    let apply_btn = gtk4::Button::builder()
        .label(if initial_md.is_empty() {
            "Insert Section"
        } else {
            "Apply to Selection"
        })
        .css_classes(["suggested-action"])
        .build();
    header.pack_start(&cancel_btn);
    header.pack_end(&apply_btn);

    let md_buf = gtk4::TextBuffer::new(Some(&crate::rich_codec::create_tag_table()));
    md_buf.set_enable_undo(true);
    let md_view = gtk4::TextView::builder()
        .buffer(&md_buf)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .monospace(true)
        .left_margin(12)
        .right_margin(12)
        .top_margin(10)
        .bottom_margin(10)
        .hexpand(true)
        .vexpand(true)
        .css_classes(["md-raw-editor"])
        .build();
    md_view.buffer().set_text(&initial_md);
    apply_markdown_syntax_highlighting(&md_view.buffer());

    let md_scroll = gtk4::ScrolledWindow::builder()
        .child(&md_view)
        .hexpand(true)
        .vexpand(true)
        .build();
    let md_col = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .build();
    md_col.append(
        &gtk4::Label::builder()
            .label("Markdown Source")
            .halign(gtk4::Align::Start)
            .margin_start(12)
            .margin_top(6)
            .css_classes(["dim-label", "caption"])
            .build(),
    );
    md_col.append(&md_scroll);

    let pv_buf = gtk4::TextBuffer::new(Some(&crate::rich_codec::create_tag_table()));
    let preview_view = gtk4::TextView::builder()
        .buffer(&pv_buf)
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .left_margin(12)
        .right_margin(12)
        .top_margin(10)
        .bottom_margin(10)
        .hexpand(true)
        .vexpand(true)
        .build();
    let init_doc = notes_core::markdown_to_rich_doc(&initial_md).1;
    load_rich_doc(&preview_view, &init_doc, Rc::new(|| {}));

    let prev_scroll = gtk4::ScrolledWindow::builder()
        .child(&preview_view)
        .hexpand(true)
        .vexpand(true)
        .build();
    let prev_col = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .build();
    prev_col.append(
        &gtk4::Label::builder()
            .label("Live Preview")
            .halign(gtk4::Align::Start)
            .margin_start(12)
            .margin_top(6)
            .css_classes(["dim-label", "caption"])
            .build(),
    );
    prev_col.append(&prev_scroll);

    let paned = gtk4::Paned::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .start_child(&md_col)
        .end_child(&prev_col)
        .position(480)
        .wide_handle(true)
        .vexpand(true)
        .build();

    // Compact Markdown helper toolbar (reusing bundled symbolic icons)
    let md_bar = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(2)
        .margin_start(8)
        .margin_end(8)
        .margin_top(4)
        .margin_bottom(4)
        .build();

    let wrap_sel = |tv: &gtk4::TextView, before: &str, after: &str| {
        let buf = tv.buffer();
        buf.begin_user_action();
        if let Some((mut s, mut e)) = buf.selection_bounds() {
            let sel = buf.text(&s, &e, false).to_string();
            buf.delete(&mut s, &mut e);
            let mut ins = buf.iter_at_mark(&buf.get_insert());
            buf.insert(&mut ins, &format!("{before}{sel}{after}"));
        } else {
            let mut ins = buf.iter_at_mark(&buf.get_insert());
            buf.insert(&mut ins, &format!("{before}{after}"));
            let mut back = buf.iter_at_mark(&buf.get_insert());
            back.backward_chars(after.chars().count() as i32);
            buf.place_cursor(&back);
        }
        buf.end_user_action();
        tv.grab_focus();
    };
    let insert_prefix = |tv: &gtk4::TextView, prefix: &str| {
        let buf = tv.buffer();
        let line = buf.iter_at_mark(&buf.get_insert()).line();
        if let Some(mut start) = buf.iter_at_line(line) {
            buf.begin_user_action();
            buf.insert(&mut start, prefix);
            buf.end_user_action();
        }
        tv.grab_focus();
    };

    // Undo / Redo
    let undo_b = gtk4::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text("Undo (Ctrl+Z)")
        .css_classes(["flat"])
        .build();
    {
        let mv = md_view.clone();
        undo_b.connect_clicked(move |_| {
            mv.buffer().undo();
            mv.grab_focus();
        });
    }
    let redo_b = gtk4::Button::builder()
        .icon_name("edit-redo-symbolic")
        .tooltip_text("Redo (Ctrl+Y)")
        .css_classes(["flat"])
        .build();
    {
        let mv = md_view.clone();
        redo_b.connect_clicked(move |_| {
            mv.buffer().redo();
            mv.grab_focus();
        });
    }
    md_bar.append(&undo_b);
    md_bar.append(&redo_b);
    md_bar.append(&gtk4::Separator::new(gtk4::Orientation::Vertical));

    let add_wrap_btn = |icon: &str, tip: &str, before: &'static str, after: &'static str| {
        let b = gtk4::Button::builder()
            .icon_name(icon)
            .tooltip_text(tip)
            .css_classes(["flat"])
            .build();
        let mv = md_view.clone();
        b.connect_clicked(move |_| wrap_sel(&mv, before, after));
        md_bar.append(&b);
    };
    add_wrap_btn("format-text-bold-symbolic", "Bold (**text**)", "**", "**");
    add_wrap_btn("format-text-italic-symbolic", "Italic (*text*)", "*", "*");
    add_wrap_btn("format-text-underline-symbolic", "Underline (<u>text</u>)", "<u>", "</u>");
    add_wrap_btn("format-text-strikethrough-symbolic", "Strikethrough (~~text~~)", "~~", "~~");
    add_wrap_btn("qn-code-symbolic", "Inline Code (`code`)", "`", "`");
    md_bar.append(&gtk4::Separator::new(gtk4::Orientation::Vertical));

    let add_prefix_btn = |icon: Option<&str>, label: Option<&str>, tip: &str, prefix: &'static str| {
        let mut builder = gtk4::Button::builder().tooltip_text(tip).css_classes(["flat"]);
        if let Some(i) = icon {
            builder = builder.icon_name(i);
        } else if let Some(l) = label {
            builder = builder.label(l);
        }
        let b = builder.build();
        let mv = md_view.clone();
        b.connect_clicked(move |_| insert_prefix(&mv, prefix));
        md_bar.append(&b);
    };
    add_prefix_btn(None, Some("H1"), "Heading 1 (# )", "# ");
    add_prefix_btn(None, Some("H2"), "Heading 2 (## )", "## ");
    add_prefix_btn(Some("checkbox-checked-symbolic"), None, "Checklist (- [ ] )", "- [ ] ");
    add_prefix_btn(Some("view-list-bullet-symbolic"), None, "Bullet List (- )", "- ");
    add_prefix_btn(Some("view-list-ordered-symbolic"), None, "Numbered List (1. )", "1. ");
    md_bar.append(&gtk4::Separator::new(gtk4::Orientation::Vertical));

    add_wrap_btn("qn-highlight-symbolic", "Highlight (<mark>)", "<mark style=\"background:#fff3b0\">", "</mark>");
    add_wrap_btn("qn-text-color-symbolic", "Font Color (<span>)", "<span style=\"color:#e95420\">", "</span>");
    add_wrap_btn("insert-link-symbolic", "Hyperlink ([text](url))", "[", "](https://)");

    let code_blk_btn = gtk4::Button::builder()
        .label("```")
        .tooltip_text("Insert Fenced Code Block")
        .css_classes(["flat"])
        .build();
    {
        let mv = md_view.clone();
        code_blk_btn.connect_clicked(move |_| wrap_sel(&mv, "\n```\n", "\n```\n"));
    }
    md_bar.append(&code_blk_btn);

    let tbl_btn = gtk4::Button::builder()
        .icon_name("qn-table-symbolic")
        .tooltip_text("Insert Markdown Table")
        .css_classes(["flat"])
        .build();
    {
        let mv = md_view.clone();
        tbl_btn.connect_clicked(move |_| {
            let mut ins = mv.buffer().iter_at_mark(&mv.buffer().get_insert());
            mv.buffer().insert(&mut ins, "\n| Column 1 | Column 2 |\n| --- | --- |\n| Cell 1 | Cell 2 |\n");
            mv.grab_focus();
        });
    }
    md_bar.append(&tbl_btn);

    let img_btn = gtk4::Button::builder()
        .icon_name("insert-image-symbolic")
        .tooltip_text("Insert Image Reference (![image](path))")
        .css_classes(["flat"])
        .build();
    {
        let mv = md_view.clone();
        let w_parent = win.clone();
        img_btn.connect_clicked(move |_| {
            let dialog = gtk4::FileDialog::builder().title("Select Image").build();
            let mv_c = mv.clone();
            dialog.open(Some(&w_parent), None::<&gtk4::gio::Cancellable>, move |res| {
                if let Ok(file) = res
                    && let Some(src_path) = file.path()
                {
                    let media_dir = notes_desktop::paths::media_dir();
                    let _ = std::fs::create_dir_all(&media_dir);
                    let ext = src_path.extension().and_then(|e| e.to_str()).unwrap_or("png");
                    let dest = media_dir.join(format!("md-{}.{ext}", chrono::Utc::now().timestamp_micros()));
                    if std::fs::copy(&src_path, &dest).is_ok() {
                        let mut ins = mv_c.buffer().iter_at_mark(&mv_c.buffer().get_insert());
                        mv_c.buffer()
                            .insert(&mut ins, &format!("\n![image]({})\n", dest.display()));
                    }
                }
            });
        });
    }
    md_bar.append(&img_btn);

    let wrap_toggle = gtk4::ToggleButton::builder()
        .icon_name("qn-wrap-text-symbolic")
        .tooltip_text("Toggle Text Wrapping")
        .active(true)
        .css_classes(["flat"])
        .build();
    {
        let mv = md_view.clone();
        let pv = preview_view.clone();
        wrap_toggle.connect_toggled(move |btn| {
            let mode = if btn.is_active() {
                gtk4::WrapMode::WordChar
            } else {
                gtk4::WrapMode::None
            };
            mv.set_wrap_mode(mode);
            pv.set_wrap_mode(mode);
        });
    }
    md_bar.append(&wrap_toggle);

    // Built-in Find & Replace bar (Ctrl+F / Ctrl+H)
    let find_bar = crate::find_bar::build_find_bar(&md_view, Rc::new(|| {}));
    let find_btn = gtk4::Button::builder()
        .icon_name("edit-find-symbolic")
        .tooltip_text("Find & Replace (Ctrl+F)")
        .css_classes(["flat"])
        .build();
    {
        let fb = find_bar.clone();
        find_btn.connect_clicked(move |_| fb.open());
    }
    md_bar.append(&find_btn);

    // Live stats status bar
    let stats_lbl = gtk4::Label::builder()
        .xalign(1.0)
        .css_classes(["editor-stats-bar"])
        .build();
    let update_stats = |lbl: &gtk4::Label, txt: &str| {
        let words = txt.split_whitespace().count();
        let chars = txt.chars().count();
        let mins = (words / 200).max(1);
        lbl.set_label(&format!("{words} words • {chars} chars • {mins} min read"));
    };
    update_stats(&stats_lbl, &initial_md);

    let outer = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .build();
    outer.append(&header);
    outer.append(&md_bar);
    outer.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    outer.append(&find_bar.revealer);
    outer.append(&paned);
    outer.append(&stats_lbl);
    win.set_content(Some(&outer));

    // Keyboard shortcut Ctrl+F / Ctrl+H / Esc inside MD dialog
    {
        let key_ctrl = gtk4::EventControllerKey::new();
        let fb = find_bar.clone();
        let w = win.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            if mods.contains(gdk::ModifierType::CONTROL_MASK)
                && matches!(key, gdk::Key::f | gdk::Key::F | gdk::Key::h | gdk::Key::H)
            {
                fb.open();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Escape {
                w.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        win.add_controller(key_ctrl);
    }

    // Proportional scroll synchronization from Markdown Source -> Live Preview
    {
        let pv_adj = prev_scroll.vadjustment();
        md_scroll.vadjustment().connect_value_changed(move |adj| {
            let max_src = (adj.upper() - adj.page_size()).max(1.0);
            let ratio = (adj.value() / max_src).clamp(0.0, 1.0);
            let max_dst = (pv_adj.upper() - pv_adj.page_size()).max(0.0);
            pv_adj.set_value(ratio * max_dst);
        });
    }

    // Live syntax highlighting + rendered preview + stats updates
    {
        let pv = preview_view.clone();
        let st = stats_lbl.clone();
        md_view.buffer().connect_changed(move |buf| {
            apply_markdown_syntax_highlighting(buf);
            let txt = buf.text(&buf.start_iter(), &buf.end_iter(), false);
            let doc = notes_core::markdown_to_rich_doc(&txt).1;
            load_rich_doc(&pv, &doc, Rc::new(|| {}));
            update_stats(&st, &txt);
        });
    }

    {
        let w = win.clone();
        cancel_btn.connect_clicked(move |_| {
            w.close();
        });
    }
    {
        let w = win.clone();
        let mv = md_view.clone();
        let tv = target_view.clone();
        let cb = on_applied.clone();
        apply_btn.connect_clicked(move |_| {
            let buf = mv.buffer();
            let txt = buf.text(&buf.start_iter(), &buf.end_iter(), false);
            let doc = notes_core::markdown_to_rich_doc(&txt).1;
            insert_rich_doc_at_cursor(&tv, &doc, cb.clone());
            w.close();
            tv.grab_focus();
        });
    }

    win.present();
    md_view.grab_focus();
}
