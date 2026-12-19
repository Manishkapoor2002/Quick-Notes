use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;

use crate::rich_codec::{
    TAG_BOLD, TAG_CODE, TAG_ITALIC, TAG_STRIKETHROUGH, TAG_UNDERLINE, adjust_indent,
    clear_selection_formatting, get_or_create_color_tag, insert_checklist_at_cursor,
    set_current_line_heading, toggle_inline_tag, toggle_list_prefix,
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
    add_inline_btn("code-context-symbolic", "Inline Code", TAG_CODE);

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
        .icon_name("format-text-highlight-symbolic")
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

/// Attaches editor keyboard shortcuts (`Ctrl+B/I/U`, `Ctrl+Shift+X/C`, `Tab`/`Shift+Tab`).
pub fn attach_editor_shortcuts(
    text_view: &gtk4::TextView,
    on_checklist_toggled: Rc<dyn Fn()>,
) {
    let ctrl = gtk4::EventControllerKey::new();
    let tv = text_view.clone();

    ctrl.connect_key_pressed(move |_, key, _, mods| {
        let has_ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
        let has_shift = mods.contains(gdk::ModifierType::SHIFT_MASK);

        if has_ctrl && has_shift {
            match key {
                gdk::Key::X | gdk::Key::x => {
                    toggle_inline_tag(&tv.buffer(), TAG_STRIKETHROUGH);
                    return glib::Propagation::Stop;
                }
                gdk::Key::C | gdk::Key::c => {
                    insert_checklist_at_cursor(&tv, on_checklist_toggled.clone());
                    return glib::Propagation::Stop;
                }
                _ => {}
            }
        } else if has_ctrl {
            match key {
                gdk::Key::b | gdk::Key::B => {
                    toggle_inline_tag(&tv.buffer(), TAG_BOLD);
                    return glib::Propagation::Stop;
                }
                gdk::Key::i | gdk::Key::I => {
                    toggle_inline_tag(&tv.buffer(), TAG_ITALIC);
                    return glib::Propagation::Stop;
                }
                gdk::Key::u | gdk::Key::U => {
                    toggle_inline_tag(&tv.buffer(), TAG_UNDERLINE);
                    return glib::Propagation::Stop;
                }
                _ => {}
            }
        } else if key == gdk::Key::Tab {
            adjust_indent(&tv.buffer(), 1);
            return glib::Propagation::Stop;
        } else if key == gdk::Key::ISO_Left_Tab {
            adjust_indent(&tv.buffer(), -1);
            return glib::Propagation::Stop;
        }

        glib::Propagation::Proceed
    });

    text_view.add_controller(ctrl);
}
