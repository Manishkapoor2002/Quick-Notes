use std::process::Command;
use std::time::Duration;

use gtk4::glib;

/// Prompts the user for their Ubuntu system password via native Polkit (`pkexec`)
/// without ever reading `/etc/shadow` or storing passwords.
pub fn verify_system_password_async(on_result: impl FnOnce(Result<(), String>) + 'static) {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

    std::thread::Builder::new()
        .name("notes-polkit-auth".into())
        .spawn(move || {
            if ashpd::is_sandboxed() {
                let _ = tx.send(Err(
                    "System password authentication is not available inside the Flatpak sandbox. Use a native package for Polkit lock support.".into(),
                ));
                return;
            }

            let Some(user) = Command::new("/usr/bin/id")
                .arg("-un")
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            else {
                let _ = tx.send(Err(
                    "Failed to resolve current OS username via /usr/bin/id -un.".into(),
                ));
                return;
            };

            let pkexec_bin = "/usr/bin/pkexec";
            if !std::path::Path::new(pkexec_bin).exists() {
                let _ = tx.send(Err(
                    "Polkit helper /usr/bin/pkexec is not installed on this system.".into(),
                ));
                return;
            }
            let mut cmd = Command::new(pkexec_bin);
            cmd.arg("--user").arg(&user).arg("true");

            let res = match cmd.status() {
                Ok(status) if status.success() => Ok(()),
                Ok(status) => Err(format!(
                    "System authentication failed or was cancelled (exit {:?}).",
                    status.code()
                )),
                Err(err) => Err(format!("Failed to launch pkexec: {err}")),
            };
            let _ = tx.send(res);
        })
        .ok();

    let mut cb_opt = Some(on_result);
    glib::timeout_add_local(Duration::from_millis(50), move || match rx.try_recv() {
        Ok(res) => {
            if let Some(cb) = cb_opt.take() {
                cb(res);
            }
            glib::ControlFlow::Break
        }
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            if let Some(cb) = cb_opt.take() {
                cb(Err("Authentication worker disconnected.".into()));
            }
            glib::ControlFlow::Break
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
    });
}
