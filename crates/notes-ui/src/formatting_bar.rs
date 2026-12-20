use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use notes_core::ShortcutConfig;
use notes_db::DbHandle;

use crate::rich_codec::{
    TAG_BOLD, TAG_CODE, TAG_ITALIC, TAG_STRIKETHROUGH, TAG_UNDERLINE, adjust_indent,
    clear_selection_formatting, get_or_create_color_tag, handle_editor_enter,
    insert_checklist_at_cursor, set_current_line_heading, toggle_inline_tag, toggle_list_prefix,
};

/// Builds the compact rich-text formatting toolbar for a `GtkTextView`.
pub fn build_formatting_bar(
    text_view: &gtk4::TextView,
    on_checklist_toggled: Rc<dyn Fn()>,
) -> gtk4::Box {
    let bar = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(4)
        .margin_start(8)
        .margin_end(8)
        .margin_top(4)
        .margin_bottom(4)
        .build();

    let add_inline_btn = |icon: &str, tooltip: &str, tag: &'static str| {
        let btn = gtk4::Button::builder()
            .icon_name(icon)
            .tooltip_text(tooltip)
            .css_classes(["flat"])
            .build();
        let tv = text_view.clone();
        btn.connect_clicked(move |_| {
            toggle_inline_tag(&tv.buffer(), tag);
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
        b.connect_clicked(move |_| {
            set_current_line_heading(&tv.buffer(), lvl);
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
        .tooltip_text("Insert Checklist (Ctrl+Shift+C)")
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
        .tooltip_text("Bulleted List")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        bullet_btn.connect_clicked(move |_| {
            toggle_list_prefix(&tv.buffer(), false);
            tv.grab_focus();
        });
    }
    bar.append(&bullet_btn);

    // Ordered list
    let ordered_btn = gtk4::Button::builder()
        .icon_name("view-list-ordered-symbolic")
        .tooltip_text("Numbered List")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        ordered_btn.connect_clicked(move |_| {
            toggle_list_prefix(&tv.buffer(), true);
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
        b.connect_clicked(move |_| {
            let buf = tv.buffer();
            if let Some((start, end)) = buf.selection_bounds() {
                if let Some(tag) = get_or_create_color_tag(&buf.tag_table(), false, hex) {
                    buf.apply_tag(&tag, &start, &end);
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

    // Clear formatting
    let clear_btn = gtk4::Button::builder()
        .icon_name("edit-clear-symbolic")
        .tooltip_text("Clear Formatting")
        .css_classes(["flat"])
        .build();
    {
        let tv = text_view.clone();
        clear_btn.connect_clicked(move |_| {
            clear_selection_formatting(&tv.buffer());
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

/// Attaches editor keyboard shortcuts (`Ctrl+B/I/U/X/Y`, `Ctrl+Shift+X/C/L/O/Arrows`, `Tab`/`Shift+Tab`).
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
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.checklist) {
            insert_checklist_at_cursor(&tv, on_checklist_toggled.clone());
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.bullet_list) {
            toggle_list_prefix(&tv.buffer(), false);
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.numbered_list) {
            toggle_list_prefix(&tv.buffer(), true);
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.bold) {
            toggle_inline_tag(&tv.buffer(), TAG_BOLD);
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.italic) {
            toggle_inline_tag(&tv.buffer(), TAG_ITALIC);
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.underline) {
            toggle_inline_tag(&tv.buffer(), TAG_UNDERLINE);
            return glib::Propagation::Stop;
        }
        if matches_shortcut(key, mods, &cfg.cut) {
            if tv.is_editable() {
                tv.emit_cut_clipboard();
                return glib::Propagation::Stop;
            }
        }
        if matches_shortcut(key, mods, &cfg.redo) {
            if tv.is_editable() {
                let buf = tv.buffer();
                if buf.can_redo() {
                    buf.redo();
                }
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
            if tv.is_editable() {
                adjust_indent(&tv.buffer(), -1);
                return glib::Propagation::Stop;
            }
        } else if key == gdk::Key::Tab {
            if tv.is_editable() {
                adjust_indent(&tv.buffer(), 1);
                return glib::Propagation::Stop;
            }
        } else if (key == gdk::Key::Return || key == gdk::Key::KP_Enter)
            && !has_ctrl
            && !has_shift
            && tv.is_editable()
        {
            if handle_editor_enter(&tv, on_checklist_toggled.clone()) {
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
