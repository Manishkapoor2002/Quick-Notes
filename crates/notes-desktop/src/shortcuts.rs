use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use futures_util::StreamExt;
use gtk4::glib;

/// Explicit state of the Wayland `GlobalShortcuts` portal registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyStatus {
    PendingConsent,
    Bound(String),
    DeniedOrUnavailable(String),
}

/// Registers the host `.desktop` app ID (required for unsandboxed `.deb` builds on GNOME 50)
/// and binds `Super+Shift+N` via `org.freedesktop.portal.GlobalShortcuts`.
pub fn register_quick_add_shortcut(
    app_id: &str,
    on_triggered: impl Fn() + 'static,
    on_status: impl Fn(HotkeyStatus) + 'static,
) {
    let app_id = app_id.to_string();
    let (trig_tx, trig_rx) = std::sync::mpsc::channel::<()>();
    let (stat_tx, stat_rx) = std::sync::mpsc::channel::<HotkeyStatus>();

    on_status(HotkeyStatus::PendingConsent);

    glib::timeout_add_local(std::time::Duration::from_millis(80), move || {
        while let Ok(st) = stat_rx.try_recv() {
            on_status(st);
        }
        while trig_rx.try_recv().is_ok() {
            on_triggered();
        }
        glib::ControlFlow::Continue
    });

    std::thread::Builder::new()
        .name("notes-global-shortcuts".into())
        .spawn(move || {
            glib::MainContext::new().block_on(async move {
                // Required for unsandboxed host apps on GNOME 50; ignore error if inside sandbox.
                if let Ok(id) = app_id.as_str().try_into() {
                    let _ = ashpd::register_host_app(id).await;
                }

                let proxy = match GlobalShortcuts::new().await {
                    Ok(p) => p,
                    Err(e) => {
                        let msg = format!(
                            "GlobalShortcuts portal unavailable ({e}). Bind `quicknotes --quick-add` in your desktop environment's Keyboard Shortcuts settings."
                        );
                        let _ = stat_tx.send(HotkeyStatus::DeniedOrUnavailable(msg));
                        return;
                    }
                };

                let session = match proxy.create_session(Default::default()).await {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = stat_tx.send(HotkeyStatus::DeniedOrUnavailable(format!(
                            "Session failed: {e}"
                        )));
                        return;
                    }
                };

                let shortcut = NewShortcut::new("quick-add", "New Quick Sticky Note")
                    .preferred_trigger(Some("<Super><Shift>n"));

                match proxy
                    .bind_shortcuts(&session, &[shortcut], None, Default::default())
                    .await
                {
                    Ok(req) => match req.response() {
                        Ok(resp) => {
                            let desc = resp
                                .shortcuts()
                                .first()
                                .map(|s| s.trigger_description().to_string())
                                .unwrap_or_else(|| "Super+Shift+N".to_string());
                            let _ = stat_tx.send(HotkeyStatus::Bound(desc));
                        }
                        Err(e) => {
                            let _ = stat_tx.send(HotkeyStatus::DeniedOrUnavailable(format!(
                                "Consent denied: {e}"
                            )));
                            return;
                        }
                    },
                    Err(e) => {
                        let _ = stat_tx.send(HotkeyStatus::DeniedOrUnavailable(format!(
                            "Bind failed: {e}"
                        )));
                        return;
                    }
                }

                if let Ok(mut stream) = proxy.receive_activated().await {
                    while let Some(event) = stream.next().await {
                        if event.shortcut_id() == "quick-add" {
                            let _ = trig_tx.send(());
                        }
                    }
                }
            });
        })
        .ok();
}
