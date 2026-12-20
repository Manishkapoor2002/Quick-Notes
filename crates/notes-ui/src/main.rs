mod appearance;
mod backup_ui;
mod dialogs;
mod find_bar;
mod formatting_bar;
mod history_ui;
mod hub;
mod pdf_export;
mod rich_codec;
mod sticky;
mod sync_bus;
mod table_widget;

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::gio;
use gtk4::prelude::*;
use libadwaita as adw;
use notes_core::AppTheme;
use notes_db::DbActor;
use notes_desktop::paths;
use notes_desktop::shortcuts::{HotkeyStatus, register_quick_add_shortcut};
use notes_desktop::tray::{TrayAction, spawn_tray};

use crate::sticky::StickyManager;
use crate::sync_bus::SyncBus;

const APP_ID: &str = "io.github.quicknotes.QuickNotes";

fn main() -> anyhow::Result<()> {
    if std::env::args().any(|a| a == "--distro-info") {
        let guidance = notes_desktop::distro::detect_current_guidance();
        print!("{}", notes_desktop::distro::format_distro_report(&guidance));
        return Ok(());
    }

    let data_dir = paths::data_dir();
    let db_path = data_dir.join("notes.db");
    let backup_dir = data_dir.join("backups");

    let db_actor = Rc::new(RefCell::new(Some(DbActor::spawn(&db_path, &backup_dir)?)));
    let db_handle = db_actor
        .borrow()
        .as_ref()
        .expect("DbActor just spawned")
        .handle();

    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();

    let bus = SyncBus::new();
    let sticky_mgr = StickyManager::new();
    let hotkey_status = Rc::new(RefCell::new(HotkeyStatus::PendingConsent));
    let is_quitting = Rc::new(RefCell::new(false));
    let main_window: Rc<RefCell<Option<adw::ApplicationWindow>>> = Rc::new(RefCell::new(None));
    let desktop_initialized = Rc::new(RefCell::new(false));
    let _tray_guard: Rc<RefCell<Option<Box<dyn std::any::Any>>>> = Rc::new(RefCell::new(None));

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
                let _hold = app.hold();
                Box::leak(Box::new(_hold));

                sticky_mgr.reopen_saved_stickies(app, &db_handle, &bus);

                // Pure-Rust ksni D-Bus system tray
                let app_t = app.clone();
                let db_t = db_handle.clone();
                let bus_t = bus.clone();
                let sticky_t = sticky_mgr.clone();
                let ensure_t = ensure_hub.clone();
                let quit_t = is_quitting.clone();
                let mw_t = main_window.clone();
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
                        *quit_t.borrow_mut() = true;
                        if let Some(win) = mw_t.borrow().as_ref() {
                            win.close();
                        }
                        app_t.quit();
                    }
                }) {
                    *tray_guard.borrow_mut() = Some(Box::new(handle));
                }

                // Wayland GlobalShortcuts portal (Super+Shift+N)
                let app_s = app.clone();
                let db_s = db_handle.clone();
                let bus_s = bus.clone();
                let sticky_s = sticky_mgr.clone();
                let hk_s = hotkey_status.clone();
                register_quick_add_shortcut(
                    APP_ID,
                    move || {
                        sticky_s.create_and_open_new(&app_s, &db_s, &bus_s);
                    },
                    move |status| {
                        *hk_s.borrow_mut() = status;
                    },
                );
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
