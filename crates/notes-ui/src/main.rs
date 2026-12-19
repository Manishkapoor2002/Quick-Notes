mod appearance;
mod dialogs;
mod formatting_bar;
mod hub;
mod rich_codec;

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::prelude::*;
use libadwaita as adw;
use notes_core::AppTheme;
use notes_db::DbActor;
use notes_desktop::paths;

const APP_ID: &str = "io.github.quicknotes.QuickNotes";

fn main() -> anyhow::Result<()> {
    let data_dir = paths::data_dir();
    let db_path = data_dir.join("notes.db");
    let backup_dir = data_dir.join("backups");

    let db_actor = Rc::new(RefCell::new(Some(DbActor::spawn(&db_path, &backup_dir)?)));
    let db_handle = db_actor
        .borrow()
        .as_ref()
        .expect("DbActor just spawned")
        .handle();

    let app = adw::Application::builder().application_id(APP_ID).build();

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

    let main_window: Rc<RefCell<Option<adw::ApplicationWindow>>> = Rc::new(RefCell::new(None));
    let activate_win = main_window.clone();
    let activate_db = db_handle.clone();
    app.connect_activate(move |app| {
        if let Some(win) = activate_win.borrow().as_ref() {
            win.present();
            return;
        }
        let win = hub::build_main_hub(app, activate_db.clone());
        win.present();
        *activate_win.borrow_mut() = Some(win);
    });

    let shutdown_actor = db_actor.clone();
    app.connect_shutdown(move |_| {
        if let Some(actor) = shutdown_actor.borrow_mut().take() {
            let _ = actor.shutdown();
        }
    });

    app.run();
    Ok(())
}
