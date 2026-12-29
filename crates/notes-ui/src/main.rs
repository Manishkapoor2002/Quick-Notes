mod appearance;
mod backup_ui;
mod block_move;
mod dialogs;
mod find_bar;
mod formatting_bar;
mod history_ui;
mod hub;
mod pdf_export;
mod rich_codec;
mod sticky;
mod table_widget;

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::gio;
use gtk4::prelude::*;
use libadwaita as adw;
use notes_core::AppTheme;
use notes_db::DbActor;
use notes_ui::sync_bus;
use notes_desktop::paths;
use notes_desktop::shortcuts::{HotkeyStatus, register_quick_add_shortcut};
use notes_desktop::tray::{TrayAction, spawn_tray};

use crate::sticky::StickyManager;
use crate::sync_bus::SyncBus;

const APP_ID: &str = "io.github.quicknotes.QuickNotes";

/// Writes bundled 16×16 symbolic SVGs into `$XDG_DATA_HOME/quicknotes/icons/` and registers
/// the path with GTK 4's `IconTheme` so icons recolor cleanly for both Light and Dark themes
/// across every Linux desktop environment.
fn register_bundled_symbolic_icons(display: &gdk::Display) {
    const ICONS: &[(&str, &str)] = &[
        (
            "qn-code-symbolic.svg",
            include_str!("../data/icons/hicolor/scalable/actions/qn-code-symbolic.svg"),
        ),
        (
            "qn-highlight-symbolic.svg",
            include_str!("../data/icons/hicolor/scalable/actions/qn-highlight-symbolic.svg"),
        ),
        (
            "qn-text-color-symbolic.svg",
            include_str!("../data/icons/hicolor/scalable/actions/qn-text-color-symbolic.svg"),
        ),
        (
            "qn-wrap-text-symbolic.svg",
            include_str!("../data/icons/hicolor/scalable/actions/qn-wrap-text-symbolic.svg"),
        ),
        (
            "qn-table-symbolic.svg",
            include_str!("../data/icons/hicolor/scalable/actions/qn-table-symbolic.svg"),
        ),
        (
            "qn-markdown-symbolic.svg",
            include_str!("../data/icons/hicolor/scalable/actions/qn-markdown-symbolic.svg"),
        ),
        (
            "qn-clear-format-symbolic.svg",
            include_str!("../data/icons/hicolor/scalable/actions/qn-clear-format-symbolic.svg"),
        ),
    ];

    let icons_root = paths::data_dir().join("icons");
    let actions_dir = icons_root.join("hicolor/scalable/actions");
    let stamp_path = actions_dir.join(".stamp");
    let stamp = concat!(env!("CARGO_PKG_VERSION"), "-7");
    let already_installed = std::fs::read_to_string(&stamp_path)
        .ok()
        .is_some_and(|s| s == stamp)
        && ICONS.iter().all(|(name, _)| actions_dir.join(name).exists());
    if !already_installed && std::fs::create_dir_all(&actions_dir).is_ok() {
        for (name, svg) in ICONS {
            let _ = std::fs::write(actions_dir.join(name), svg);
        }
        let _ = std::fs::write(&stamp_path, stamp);
    }
    if actions_dir.is_dir() {
        let theme = gtk4::IconTheme::for_display(display);
        theme.add_search_path(&icons_root);
    }
}

fn show_startup_error(db_path: &std::path::Path, error_msg: &str) {
    let app = adw::Application::builder()
        .application_id(format!("{APP_ID}.StartupError"))
        .build();

    let path_str = db_path.display().to_string();
    let details = format!("Database: {path_str}\n\n{error_msg}");

    app.connect_activate(move |app| {
        let header = adw::HeaderBar::new();

        let body = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(12)
            .margin_top(20)
            .margin_bottom(20)
            .margin_start(24)
            .margin_end(24)
            .build();

        let heading = gtk4::Label::builder()
            .label("Quick Notes could not open your database")
            .halign(gtk4::Align::Start)
            .wrap(true)
            .css_classes(["title-2"])
            .build();
        body.append(&heading);

        let desc = gtk4::Label::builder()
            .label(&details)
            .halign(gtk4::Align::Start)
            .selectable(true)
            .wrap(true)
            .build();
        body.append(&desc);

        let actions = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .halign(gtk4::Align::End)
            .margin_top(8)
            .build();

        let copy_btn = gtk4::Button::with_label("Copy Details");
        let details_for_copy = details.clone();
        copy_btn.connect_clicked(move |btn| {
            if let Some(display) = gdk::Display::default() {
                display.clipboard().set_text(&details_for_copy);
                btn.set_label("Copied");
            }
        });
        actions.append(&copy_btn);

        let close_btn = gtk4::Button::builder()
            .label("Close")
            .css_classes(["suggested-action"])
            .build();
        let app_c = app.clone();
        close_btn.connect_clicked(move |_| {
            app_c.quit();
        });
        actions.append(&close_btn);
        body.append(&actions);

        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        content.append(&header);
        content.append(&body);

        let win = adw::ApplicationWindow::builder()
            .application(app)
            .title("Quick Notes — Startup Error")
            .default_width(500)
            .default_height(240)
            .content(&content)
            .build();
        win.present();
    });

    app.run();
}

fn main() -> anyhow::Result<()> {
    if std::env::args().any(|a| a == "--distro-info") {
        let guidance = notes_desktop::distro::detect_current_guidance();
        print!("{}", notes_desktop::distro::format_distro_report(&guidance));
        return Ok(());
    }

    let data_dir = paths::data_dir();
    let db_path = data_dir.join("notes.db");
    let backup_dir = data_dir.join("backups");

    let spawned = match DbActor::spawn(&db_path, &backup_dir) {
        Ok(actor) => actor,
        Err(err) => {
            let msg = err.to_string();
            eprintln!("Error: {msg}");
            show_startup_error(&db_path, &msg);
            std::process::exit(1);
        }
    };
    let db_actor = Rc::new(RefCell::new(Some(spawned)));
    let db_handle = db_actor
        .borrow()
        .as_ref()
        .expect("DbActor just spawned")
        .handle();

    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();

    let bus = SyncBus::new(db_handle.clone());
    let sticky_mgr = StickyManager::new();
    let hotkey_status = Rc::new(RefCell::new(HotkeyStatus::PendingConsent));
    let is_quitting = Rc::new(RefCell::new(false));
    let main_window: Rc<RefCell<Option<adw::ApplicationWindow>>> = Rc::new(RefCell::new(None));
    let desktop_initialized = Rc::new(RefCell::new(false));
    let _tray_guard: Rc<RefCell<Option<Box<dyn std::any::Any>>>> = Rc::new(RefCell::new(None));
    let _hold_guard: Rc<RefCell<Option<gio::ApplicationHoldGuard>>> = Rc::new(RefCell::new(None));

    let startup_db = db_handle.clone();
    app.connect_startup(move |_| {
        // Initialize AdwStyleManager strictly inside GApplication::startup (after adw::init).
        let saved_theme = startup_db
            .get_setting("app_theme")
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<AppTheme>(&raw).ok())
            .unwrap_or_default();

        let scheme = match saved_theme {
            AppTheme::System => adw::ColorScheme::Default,
            AppTheme::Light => adw::ColorScheme::ForceLight,
            AppTheme::Dark => adw::ColorScheme::ForceDark,
        };
        adw::StyleManager::default().set_color_scheme(scheme);

        if let Some(display) = gdk::Display::default() {
            register_bundled_symbolic_icons(&display);
            let provider = gtk4::CssProvider::new();
            provider.load_from_string(include_str!("../data/style.css"));
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });

    let ensure_hub = {
        let main_window = main_window.clone();
        let db_handle = db_handle.clone();
        let bus = bus.clone();
        let sticky_mgr = sticky_mgr.clone();
        let hotkey_status = hotkey_status.clone();
        let is_quitting = is_quitting.clone();
        move |app: &adw::Application| -> adw::ApplicationWindow {
            if let Some(win) = main_window.borrow().as_ref() {
                return win.clone();
            }
            let win = hub::build_main_hub(
                app,
                db_handle.clone(),
                bus.clone(),
                sticky_mgr.clone(),
                APP_ID,
                hotkey_status.clone(),
                is_quitting.clone(),
            );
            *main_window.borrow_mut() = Some(win.clone());
            win
        }
    };

    {
        let ensure_hub = ensure_hub.clone();
        app.connect_activate(move |app| {
            let win = ensure_hub(app);
            win.present();
        });
    }

    {
        let ensure_hub = ensure_hub.clone();
        let db_handle = db_handle.clone();
        let bus = bus.clone();
        let sticky_mgr = sticky_mgr.clone();
        let hotkey_status = hotkey_status.clone();
        let is_quitting = is_quitting.clone();
        let desktop_initialized = desktop_initialized.clone();
        let tray_guard = _tray_guard.clone();
        let hold_guard = _hold_guard.clone();
        let main_window = main_window.clone();

        app.connect_command_line(move |app, cmdline| {
            let args: Vec<String> = cmdline
                .arguments()
                .into_iter()
                .filter_map(|a| a.into_string().ok())
                .collect();
            let quick_add = args.iter().any(|a| a == "--quick-add");
            let start_minimized = args.iter().any(|a| a == "--start-minimized");

            // Initialize background tray, Wayland global shortcuts, and saved stickies once.
            if !*desktop_initialized.borrow() {
                *desktop_initialized.borrow_mut() = true;

                // Keep application alive even when Main Hub is hidden to tray
                *hold_guard.borrow_mut() = Some(app.hold());

                sticky_mgr.reopen_saved_stickies(app, &db_handle, &bus);

                // Defer D-Bus tray and GlobalShortcuts portal registration until after first frame.
                let app_d = app.clone();
                let db_d = db_handle.clone();
                let bus_d = bus.clone();
                let sticky_d = sticky_mgr.clone();
                let ensure_d = ensure_hub.clone();
                let quit_d = is_quitting.clone();
                let mw_d = main_window.clone();
                let tray_d = tray_guard.clone();
                let hk_d = hotkey_status.clone();
                gtk4::glib::idle_add_local_once(move || {
                    // Pure-Rust ksni D-Bus system tray
                    let app_t = app_d.clone();
                    let db_t = db_d.clone();
                    let bus_t = bus_d.clone();
                    let sticky_t = sticky_d.clone();
                    let ensure_t = ensure_d.clone();
                    let quit_t = quit_d.clone();
                    let mw_t = mw_d.clone();
                    if let Some(handle) = spawn_tray(APP_ID, move |action| match action {
                        TrayAction::NewStickyNote => {
                            sticky_t.create_and_open_new(&app_t, &db_t, &bus_t);
                        }
                        TrayAction::OpenHub => {
                            let win = ensure_t(&app_t);
                            win.present();
                        }
                        TrayAction::BackupNow => {
                            let db_b = db_t.clone();
                            let policy = backup_ui::load_backup_policy(&db_b);
                            let run_backup = move || {
                                std::thread::spawn(move || {
                                    let _ = db_b.backup_interval_now(policy);
                                });
                            };
                            if backup_ui::db_has_locked_items(&db_t) {
                                notes_desktop::auth::verify_system_password_async(move |res| {
                                    if res.is_ok() {
                                        run_backup();
                                    }
                                });
                            } else {
                                run_backup();
                            }
                        }
                        TrayAction::Quit => {
                            if !bus_t.flush_all() {
                                return;
                            }
                            *quit_t.borrow_mut() = true;
                            if let Some(win) = mw_t.borrow().as_ref() {
                                win.close();
                            }
                            app_t.quit();
                        }
                    }) {
                        *tray_d.borrow_mut() = Some(Box::new(handle));
                    }

                    // Wayland GlobalShortcuts portal (Super+Shift+N)
                    register_quick_add_shortcut(
                        APP_ID,
                        move || {
                            sticky_d.create_and_open_new(&app_d, &db_d, &bus_d);
                        },
                        move |status| {
                            *hk_d.borrow_mut() = status;
                        },
                    );
                });
            }

            if quick_add {
                sticky_mgr.create_and_open_new(app, &db_handle, &bus);
            } else if !start_minimized {
                let win = ensure_hub(app);
                win.present();
            }

            0.into()
        });
    }

    let shutdown_actor = db_actor.clone();
    app.connect_shutdown(move |_| {
        if let Some(actor) = shutdown_actor.borrow_mut().take() {
            let _ = actor.shutdown();
        }
    });

    app.run();
    Ok(())
}
