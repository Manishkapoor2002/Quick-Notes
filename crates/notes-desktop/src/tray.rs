use std::sync::mpsc::Sender;

use gtk4::glib;
use ksni::TrayMethods;

/// Actions triggered from the Ubuntu StatusNotifierItem system tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    NewStickyNote,
    OpenHub,
    BackupNow,
    Quit,
}

struct QuickNotesTray {
    app_id: String,
    tx: Sender<TrayAction>,
}

impl ksni::Tray for QuickNotesTray {
    fn id(&self) -> String {
        self.app_id.clone()
    }

    fn icon_name(&self) -> String {
        "accessories-text-editor".into()
    }

    fn title(&self) -> String {
        "Quick Notes".into()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(TrayAction::OpenHub);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        vec![
            StandardItem {
                label: "New Sticky Note".into(),
                icon_name: "list-add-symbolic".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayAction::NewStickyNote);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Open Notes Hub".into(),
                icon_name: "window-new-symbolic".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayAction::OpenHub);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Backup Now".into(),
                icon_name: "document-save-symbolic".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayAction::BackupNow);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                icon_name: "application-exit-symbolic".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayAction::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Spawns the pure-Rust `ksni` D-Bus system tray on a background thread and forwards
/// tray actions to `on_action` on the GTK4 main loop.
pub fn spawn_tray(
    app_id: &str,
    on_action: impl Fn(TrayAction) + 'static,
) -> Option<ksni::Handle<impl ksni::Tray>> {
    let (tx, rx) = std::sync::mpsc::channel::<TrayAction>();

    // Poll the lightweight tray action channel on the GTK main loop without blocking.
    glib::timeout_add_local(std::time::Duration::from_millis(80), move || {
        while let Ok(action) = rx.try_recv() {
            on_action(action);
        }
        glib::ControlFlow::Continue
    });

    let tray = QuickNotesTray {
        app_id: app_id.to_string(),
        tx,
    };

    // Spawn ksni over async-io executor on a dedicated background thread.
    let (handle_tx, handle_rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("notes-ksni-tray".into())
        .spawn(move || {
            let res = glib::MainContext::new().block_on(tray.spawn());
            match res {
                Ok(handle) => {
                    let _ = handle_tx.send(Some(handle));
                }
                Err(err) => {
                    tracing::warn!("Failed to start ksni system tray: {err}");
                    let _ = handle_tx.send(None);
                }
            }
        })
        .ok()?;

    handle_rx.recv().ok().flatten()
}
