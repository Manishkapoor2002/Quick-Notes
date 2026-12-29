use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk4::gdk;
use gtk4::pango;
use gtk4::prelude::*;
use libadwaita as adw;
use notes_core::{AppTheme, NoteStyle, ShortcutConfig};
use notes_db::DbHandle;
use notes_desktop::autostart;
use notes_desktop::shortcuts::HotkeyStatus;

use crate::backup_ui::build_backups_preferences_page;
use crate::formatting_bar::save_shortcut_config;
use crate::rich_codec::TAG_LINE_HEIGHT;

/// Curated light/dark-adaptive note surface presets: (Name, Light Hex, Dark Hex).
pub const NOTE_COLOR_PRESETS: &[(&str, &str, &str)] = &[
    ("Default", "", ""),
    ("Yellow", "#FEF9C3", "#423A1A"),
    ("Mint", "#DCFCE7", "#183B28"),
    ("Sky", "#E0F2FE", "#173347"),
    ("Lavender", "#F3E8FF", "#322245"),
    ("Rose", "#FFE4E6", "#451F26"),
    ("Sand", "#F5EFE6", "#38322A"),
    ("Graphite", "#E5E7EB", "#2B2D31"),
];

/// Computes relative luminance and picks `#1E1E1E` or `#F8FAFC` for legible foreground contrast.
pub fn contrast_fg_for_hex(hex: &str) -> &'static str {
    let Ok(rgba) = gdk::RGBA::parse(hex) else {
        return "#1E1E1E";
    };
    let lum = 0.2126 * rgba.red() + 0.7152 * rgba.green() + 0.0722 * rgba.blue();
    if lum > 0.45 { "#1E1E1E" } else { "#F8FAFC" }
}

/// Returns the static CSS class suffix for a built-in `NOTE_COLOR_PRESETS` hex value.
pub fn preset_class_for_bg(hex: &str) -> Option<&'static str> {
    match hex.to_ascii_uppercase().as_str() {
        "#FEF9C3" => Some("yellow"),
        "#DCFCE7" => Some("mint"),
        "#E0F2FE" => Some("sky"),
        "#F3E8FF" => Some("lavender"),
        "#FFE4E6" => Some("rose"),
        "#F5EFE6" => Some("sand"),
        "#E5E7EB" => Some("graphite"),
        _ => None,
    }
}

fn clear_preset_classes(widget: &impl IsA<gtk4::Widget>) {
    for suffix in [
        "yellow",
        "mint",
        "sky",
        "lavender",
        "rose",
        "sand",
        "graphite",
    ] {
        widget.remove_css_class(&format!("note-preset-{suffix}"));
    }
}

fn set_shared_style_rule(key: String, rule: Option<String>) {
    thread_local! {
        static SHARED_STYLE: std::cell::RefCell<(
            Option<gtk4::CssProvider>,
            std::collections::HashMap<String, String>,
        )> = std::cell::RefCell::new((None, std::collections::HashMap::new()));
    }
    SHARED_STYLE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let changed = match rule {
            Some(r) => guard.1.insert(key, r.clone()).as_deref() != Some(r.as_str()),
            None => guard.1.remove(&key).is_some(),
        };
        if !changed {
            return;
        }
        let combined: String = guard.1.values().map(String::as_str).collect();
        let provider = guard.0.get_or_insert_with(|| {
            let p = gtk4::CssProvider::new();
            if let Some(display) = gdk::Display::default() {
                gtk4::style_context_add_provider_for_display(
                    &display,
                    &p,
                    gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
                );
            }
            p
        });
        provider.load_from_string(&combined);
    });
}

/// Applies per-note surface color, font family/size, line-height, and paragraph spacing
/// to `surface_widget` and `text_view`.
pub fn apply_note_style(
    note_id: i64,
    style: &NoteStyle,
    surface_widget: &impl IsA<gtk4::Widget>,
    text_view: &gtk4::TextView,
) {
    clear_preset_classes(surface_widget);
    let class_name = format!("note-surface-{note_id}");
    surface_widget.add_css_class(&class_name);

    let mut css = String::new();
    if let Some(bg) = &style.bg_color
        && !bg.is_empty()
        && gdk::RGBA::parse(bg).is_ok()
    {
        if style.fg_color.is_none()
            && let Some(suffix) = preset_class_for_bg(bg)
        {
            surface_widget.add_css_class(&format!("note-preset-{suffix}"));
        } else {
            let dark_bg = NOTE_COLOR_PRESETS
                .iter()
                .find(|(_, l, _)| *l == bg.as_str())
                .map(|(_, _, d)| *d)
                .filter(|d| !d.is_empty() && gdk::RGBA::parse(*d).is_ok())
                .unwrap_or(bg.as_str());
            let fg_light = style
                .fg_color
                .as_deref()
                .filter(|c| gdk::RGBA::parse(*c).is_ok())
                .unwrap_or_else(|| contrast_fg_for_hex(bg));
            let fg_dark = style
                .fg_color
                .as_deref()
                .filter(|c| gdk::RGBA::parse(*c).is_ok())
                .unwrap_or_else(|| contrast_fg_for_hex(dark_bg));

            css.push_str(&format!(
                ".{class_name} {{ background-color: {bg}; color: {fg_light}; }}\n\
                 @media (prefers-color-scheme: dark) {{ .{class_name} {{ background-color: {dark_bg}; color: {fg_dark}; }} }}\n"
            ));
        }
    }

    if style.font_family.is_some() || style.font_size_pt.is_some() {
        let mut font_rules = String::new();
        if let Some(fam) = &style.font_family {
            let safe_fam: String = fam
                .chars()
                .filter(|c| !matches!(c, '"' | '\'' | ';' | '{' | '}' | '\\' | '\n' | '\r' | '\0'))
                .collect();
            if !safe_fam.trim().is_empty() {
                font_rules.push_str(&format!("font-family: \"{}\"; ", safe_fam.trim()));
            }
        }
        if let Some(sz) = style.font_size_pt {
            let clamped = sz.clamp(6.0, 96.0);
            font_rules.push_str(&format!("font-size: {clamped:.1}pt; "));
        }
        if !font_rules.is_empty() {
            css.push_str(&format!(".{class_name} textview {{ {font_rules} }}\n"));
        }
    }

    set_shared_style_rule(class_name, (!css.is_empty()).then_some(css));

    // Paragraph spacing & line height
    text_view.set_pixels_above_lines(style.pixels_above_lines.unwrap_or(2));
    text_view.set_pixels_below_lines(style.pixels_below_lines.unwrap_or(4));
    text_view.set_pixels_inside_wrap(2);

    let buf = text_view.buffer();
    let start = buf.start_iter();
    let end = buf.end_iter();
    if let Some(tag) = buf.tag_table().lookup(TAG_LINE_HEIGHT) {
        if let Some(lh) = style.line_height {
            tag.set_line_height(lh as f32);
            buf.apply_tag(&tag, &start, &end);
        } else {
            buf.remove_tag(&tag, &start, &end);
        }
    }
}

/// Builds the Note Appearance Popover (colors, font selector, size, line height, spacing).
pub fn build_appearance_popover(
    parent_window: &impl IsA<gtk4::Window>,
    get_style: Rc<dyn Fn() -> NoteStyle>,
    on_style_changed: Rc<dyn Fn(NoteStyle)>,
) -> gtk4::Popover {
    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .margin_start(12)
        .margin_end(12)
        .margin_top(12)
        .margin_bottom(12)
        .width_request(260)
        .build();

    vbox.append(
        &gtk4::Label::builder()
            .label("Note Color")
            .xalign(0.0)
            .css_classes(["heading"])
            .build(),
    );

    let color_grid = gtk4::FlowBox::builder()
        .max_children_per_line(4)
        .selection_mode(gtk4::SelectionMode::None)
        .row_spacing(6)
        .column_spacing(6)
        .build();

    for (name, light_hex, _) in NOTE_COLOR_PRESETS {
        let btn = gtk4::Button::builder()
            .label(*name)
            .css_classes(["flat"])
            .build();
        let get_s = get_style.clone();
        let on_c = on_style_changed.clone();
        let hex_owned = (*light_hex).to_string();
        btn.connect_clicked(move |_| {
            let mut style = get_s();
            style.bg_color = if hex_owned.is_empty() {
                None
            } else {
                Some(hex_owned.clone())
            };
            on_c(style);
        });
        color_grid.insert(&btn, -1);
    }
    vbox.append(&color_grid);

    // Custom RGBA color picker
    let custom_color_btn = gtk4::ColorDialogButton::new(Some(gtk4::ColorDialog::new()));
    let custom_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    custom_row.append(&gtk4::Label::builder().label("Custom Color").hexpand(true).xalign(0.0).build());
    custom_row.append(&custom_color_btn);
    {
        let get_s = get_style.clone();
        let on_c = on_style_changed.clone();
        custom_color_btn.connect_rgba_notify(move |btn| {
            let rgba = btn.rgba();
            let hex = format!(
                "#{:02X}{:02X}{:02X}",
                (rgba.red() * 255.0) as u8,
                (rgba.green() * 255.0) as u8,
                (rgba.blue() * 255.0) as u8
            );
            let mut style = get_s();
            style.bg_color = Some(hex);
            on_c(style);
        });
    }
    vbox.append(&custom_row);

    vbox.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    // Font selector via native gtk4::FontDialog
    let font_btn = gtk4::Button::builder().label("Choose Font…").build();
    {
        let win = parent_window.as_ref().clone();
        let get_s = get_style.clone();
        let on_c = on_style_changed.clone();
        font_btn.connect_clicked(move |_| {
            let dialog = gtk4::FontDialog::new();
            let style = get_s();
            let initial = style
                .font_family
                .as_deref()
                .map(pango::FontDescription::from_string);
            let get_s2 = get_s.clone();
            let on_c2 = on_c.clone();
            dialog.choose_font(
                Some(&win),
                initial.as_ref(),
                None::<&gtk4::gio::Cancellable>,
                move |res| {
                    if let Ok(desc) = res {
                        let mut s = get_s2();
                        s.font_family = desc.family().map(|g| g.to_string());
                        if desc.size() > 0 {
                            s.font_size_pt = Some(f64::from(desc.size()) / f64::from(pango::SCALE));
                        }
                        on_c2(s);
                    }
                },
            );
        });
    }
    vbox.append(&font_btn);

    // Font size stepper (10..32 pt)
    let size_spin = gtk4::SpinButton::with_range(10.0, 32.0, 1.0);
    size_spin.set_value(get_style().font_size_pt.unwrap_or(13.0));
    let size_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    size_row.append(&gtk4::Label::builder().label("Font Size (pt)").hexpand(true).xalign(0.0).build());
    size_row.append(&size_spin);
    {
        let get_s = get_style.clone();
        let on_c = on_style_changed.clone();
        size_spin.connect_value_changed(move |sp| {
            let mut s = get_s();
            s.font_size_pt = Some(sp.value());
            on_c(s);
        });
    }
    vbox.append(&size_row);

    // Line height multiplier (1.0..2.2)
    let lh_spin = gtk4::SpinButton::with_range(1.0, 2.2, 0.1);
    lh_spin.set_digits(1);
    lh_spin.set_value(get_style().line_height.unwrap_or(1.3));
    let lh_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    lh_row.append(&gtk4::Label::builder().label("Line Height").hexpand(true).xalign(0.0).build());
    lh_row.append(&lh_spin);
    {
        let get_s = get_style.clone();
        let on_c = on_style_changed.clone();
        lh_spin.connect_value_changed(move |sp| {
            let mut s = get_s();
            s.line_height = Some(sp.value());
            on_c(s);
        });
    }
    vbox.append(&lh_row);

    // Paragraph spacing (0..24 px)
    let gap_spin = gtk4::SpinButton::with_range(0.0, 24.0, 2.0);
    gap_spin.set_value(f64::from(get_style().pixels_below_lines.unwrap_or(4)));
    let gap_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    gap_row.append(&gtk4::Label::builder().label("Paragraph Gap (px)").hexpand(true).xalign(0.0).build());
    gap_row.append(&gap_spin);
    {
        let get_s = get_style.clone();
        let on_c = on_style_changed.clone();
        gap_spin.connect_value_changed(move |sp| {
            let mut s = get_s();
            let px = sp.value() as i32;
            s.pixels_above_lines = Some(px / 2);
            s.pixels_below_lines = Some(px);
            on_c(s);
        });
    }
    vbox.append(&gap_row);

    // Reset button
    let reset_btn = gtk4::Button::builder()
        .label("Reset to Default")
        .css_classes(["flat"])
        .build();
    {
        let on_c = on_style_changed;
        reset_btn.connect_clicked(move |_| {
            on_c(NoteStyle::default());
        });
    }
    vbox.append(&reset_btn);

    gtk4::Popover::builder().child(&vbox).build()
}

/// Presents the Global Preferences dialog (`AdwPreferencesDialog`).
pub fn show_preferences_dialog(
    parent: &gtk4::Window,
    db: DbHandle,
    app_id: &str,
    hotkey_status: &Rc<RefCell<HotkeyStatus>>,
    shortcuts: Rc<RefCell<ShortcutConfig>>,
    on_restored: crate::history_ui::RestoreHooks,
) {
    let dialog = adw::PreferencesDialog::builder()
        .title("Preferences")
        .build();

    let appearance_page = adw::PreferencesPage::builder()
        .title("Appearance")
        .icon_name("preferences-desktop-appearance-symbolic")
        .build();

    let theme_group = adw::PreferencesGroup::builder()
        .title("Theme & Readability")
        .build();

    let theme_model = gtk4::StringList::new(&["System", "Light", "Dark"]);
    let current_idx = match adw::StyleManager::default().color_scheme() {
        adw::ColorScheme::ForceLight => 1,
        adw::ColorScheme::ForceDark => 2,
        _ => 0,
    };
    let theme_row = adw::ComboRow::builder()
        .title("Color Scheme")
        .model(&theme_model)
        .selected(current_idx)
        .build();

    let db_theme = db.clone();
    theme_row.connect_selected_notify(move |row| {
        let (scheme, theme) = match row.selected() {
            1 => (adw::ColorScheme::ForceLight, AppTheme::Light),
            2 => (adw::ColorScheme::ForceDark, AppTheme::Dark),
            _ => (adw::ColorScheme::Default, AppTheme::System),
        };
        adw::StyleManager::default().set_color_scheme(scheme);
        let _ = db_theme.set_setting(
            "app_theme",
            serde_json::to_string(&theme).unwrap_or_default(),
        );
    });
    theme_group.add(&theme_row);

    #[cfg(feature = "spellcheck")]
    {
        let spell_row = adw::SwitchRow::builder()
            .title("Offline Spellcheck")
            .subtitle("Check spelling locally using Enchant/Hunspell")
            .active(
                db.get_setting("spellcheck_enabled")
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some("true"),
            )
            .build();
        let db_sp = db.clone();
        spell_row.connect_active_notify(move |r| {
            let _ = db_sp.set_setting(
                "spellcheck_enabled",
                if r.is_active() { "true" } else { "false" },
            );
        });
        theme_group.add(&spell_row);
    }

    appearance_page.add(&theme_group);
    dialog.add(&appearance_page);

    // Desktop & Wayland Behavior Page
    let desktop_page = adw::PreferencesPage::builder()
        .title("Desktop")
        .icon_name("preferences-system-symbolic")
        .build();

    let tray_group = adw::PreferencesGroup::builder()
        .title("System Tray & Startup")
        .build();

    let close_to_tray_enabled = db
        .get_setting("close_to_tray")
        .ok()
        .flatten()
        .as_deref()
        != Some("false");
    let close_tray_row = adw::SwitchRow::builder()
        .title("Close to System Tray")
        .subtitle("Keep Quick Notes running in the top bar when closing the hub window")
        .active(close_to_tray_enabled)
        .build();
    {
        let db_c = db.clone();
        close_tray_row.connect_active_notify(move |r| {
            let _ = db_c.set_setting(
                "close_to_tray",
                if r.is_active() { "true" } else { "false" },
            );
        });
    }
    tray_group.add(&close_tray_row);

    let autostart_row = adw::SwitchRow::builder()
        .title("Start Minimized on Login")
        .subtitle("Launch quietly into the system tray when logging into your desktop")
        .active(autostart::is_autostart_enabled(app_id))
        .build();
    {
        let app_id_owned = app_id.to_string();
        autostart_row.connect_active_notify(move |r| {
            let _ = autostart::set_autostart_enabled(&app_id_owned, r.is_active());
        });
    }
    tray_group.add(&autostart_row);

    let hotkey_subtitle = match &*hotkey_status.borrow() {
        HotkeyStatus::PendingConsent => {
            "Waiting for Desktop Portal GlobalShortcuts consent…".to_string()
        }
        HotkeyStatus::Bound(desc) => format!("Bound via Wayland portal: {desc}"),
        HotkeyStatus::DeniedOrUnavailable(msg) => msg.clone(),
    };
    let hotkey_row = adw::ActionRow::builder()
        .title("Quick Sticky Shortcut")
        .subtitle(&hotkey_subtitle)
        .use_markup(false)
        .build();
    tray_group.add(&hotkey_row);

    desktop_page.add(&tray_group);

    let distro_guidance = notes_desktop::distro::detect_current_guidance();
    let distro_group = adw::PreferencesGroup::builder()
        .title("Distribution & Installation")
        .description("Detected Linux environment and tailored package guidance")
        .build();

    let os_row = adw::ActionRow::builder()
        .title("Detected OS")
        .subtitle(format!(
            "{} ({:?})",
            distro_guidance.os.pretty_name, distro_guidance.ecosystem
        ))
        .use_markup(false)
        .build();
    distro_group.add(&os_row);

    let de_row = adw::ActionRow::builder()
        .title("Desktop Environment")
        .subtitle(&distro_guidance.desktop_env)
        .use_markup(false)
        .build();
    distro_group.add(&de_row);

    let method_row = adw::ActionRow::builder()
        .title("Recommended Package")
        .subtitle(distro_guidance.preferred_method)
        .use_markup(false)
        .build();
    distro_group.add(&method_row);

    let install_row = adw::ActionRow::builder()
        .title("Install Command")
        .subtitle(distro_guidance.install_command)
        .use_markup(false)
        .build();
    distro_group.add(&install_row);

    let deps_row = adw::ActionRow::builder()
        .title("Runtime Dependencies")
        .subtitle(distro_guidance.runtime_deps_command)
        .use_markup(false)
        .build();
    distro_group.add(&deps_row);

    let note_row = adw::ActionRow::builder()
        .title("Desktop Integration Note")
        .subtitle(&distro_guidance.desktop_note)
        .use_markup(false)
        .build();
    distro_group.add(&note_row);

    desktop_page.add(&distro_group);
    dialog.add(&desktop_page);

    let shortcuts_page = build_shortcuts_preferences_page(&db, shortcuts);
    dialog.add(&shortcuts_page);

    let backups_page = build_backups_preferences_page(parent, db, on_restored);
    dialog.add(&backups_page);

    dialog.present(Some(parent));
}

fn build_shortcuts_preferences_page(
    db: &DbHandle,
    shortcuts: Rc<RefCell<ShortcutConfig>>,
) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title("Shortcuts")
        .icon_name("input-keyboard-symbolic")
        .build();

    let group = adw::PreferencesGroup::builder()
        .title("Keyboard Shortcuts")
        .description("Use GTK accelerator syntax (e.g. <Ctrl>b, <Ctrl><Shift>x). Changes apply immediately.")
        .build();

    let reset_btn = gtk4::Button::builder()
        .label("Reset Defaults")
        .valign(gtk4::Align::Center)
        .build();
    group.set_header_suffix(Some(&reset_btn));

    let entries: Rc<RefCell<Vec<adw::EntryRow>>> = Rc::new(RefCell::new(Vec::new()));
    let fields: Vec<(&'static str, fn(&mut ShortcutConfig) -> &mut String)> = vec![
        ("New Note", |c| &mut c.new_note),
        ("Search All Notes", |c| &mut c.search),
        ("Find in Note", |c| &mut c.find_in_note),
        ("Bold", |c| &mut c.bold),
        ("Italic", |c| &mut c.italic),
        ("Underline", |c| &mut c.underline),
        ("Strikethrough", |c| &mut c.strikethrough),
        ("Checklist", |c| &mut c.checklist),
        ("Bulleted List", |c| &mut c.bullet_list),
        ("Numbered List", |c| &mut c.numbered_list),
        ("Cut", |c| &mut c.cut),
        ("Redo", |c| &mut c.redo),
        ("Hyperlink", |c| &mut c.hyperlink),
    ];

    for (title, accessor) in &fields {
        let current_val = {
            let mut cfg = shortcuts.borrow().clone();
            accessor(&mut cfg).clone()
        };
        let row = adw::EntryRow::builder()
            .title(*title)
            .text(&current_val)
            .build();
        let sc = shortcuts.clone();
        let db_c = db.clone();
        let acc = *accessor;
        row.connect_changed(move |r| {
            let val = r.text().trim().to_string();
            if gtk4::accelerator_parse(&val).is_some() {
                r.remove_css_class("error");
                let mut cfg = sc.borrow_mut();
                *acc(&mut cfg) = val;
                save_shortcut_config(&db_c, &cfg);
            } else {
                r.add_css_class("error");
            }
        });
        group.add(&row);
        entries.borrow_mut().push(row);
    }

    {
        let sc = shortcuts.clone();
        let db_c = db.clone();
        let entries_c = entries.clone();
        reset_btn.connect_clicked(move |_| {
            let defaults = ShortcutConfig::default();
            *sc.borrow_mut() = defaults.clone();
            save_shortcut_config(&db_c, &defaults);
            let default_vals = [
                defaults.new_note,
                defaults.search,
                defaults.find_in_note,
                defaults.bold,
                defaults.italic,
                defaults.underline,
                defaults.strikethrough,
                defaults.checklist,
                defaults.bullet_list,
                defaults.numbered_list,
                defaults.cut,
                defaults.redo,
                defaults.hyperlink,
            ];
            for (row, val) in entries_c.borrow().iter().zip(default_vals.iter()) {
                row.set_text(val);
            }
        });
    }

    page.add(&group);
    page
}
