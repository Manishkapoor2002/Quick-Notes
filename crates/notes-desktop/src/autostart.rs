use std::fs;
use std::path::PathBuf;

use crate::paths;

/// Returns the XDG autostart `.desktop` path for unsandboxed host installs.
pub fn autostart_desktop_path(app_id: &str) -> PathBuf {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            paths::config_dir()
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(".config"))
        });
    config_home
        .join("autostart")
        .join(format!("{app_id}.desktop"))
}

/// Checks if login autostart is currently enabled for unsandboxed installs.
pub fn is_autostart_enabled(app_id: &str) -> bool {
    autostart_desktop_path(app_id).exists()
}

/// Enables or disables login autostart.
///
/// Branches on `ashpd::is_sandboxed()` at runtime: inside Flatpak, requests the
/// Background portal; on native `.deb`/host installs, writes/removes the XDG
/// autostart `.desktop` file passing `--start-minimized`.
pub fn set_autostart_enabled(app_id: &str, enabled: bool) -> std::io::Result<()> {
    let app_id_owned = app_id.to_string();
    let is_sandboxed = ashpd::is_sandboxed();

    if is_sandboxed {
        std::thread::spawn(move || {
            let _ = gtk4::glib::MainContext::new().block_on(async move {
                let _ = ashpd::desktop::background::Background::request()
                    .reason("Start Quick Notes minimized in the background on login")
                    .auto_start(enabled)
                    .command(["quicknotes", "--start-minimized"])
                    .send()
                    .await;
            });
        });
        return Ok(());
    }

    let path = autostart_desktop_path(&app_id_owned);
    if enabled {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Quick Notes\n\
             Comment=Local-first sticky & rich notes\n\
             Exec=quicknotes --start-minimized\n\
             Icon={app_id_owned}\n\
             Terminal=false\n\
             X-GNOME-Autostart-enabled=true\n"
        );
        fs::write(&path, content)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        }
    } else if path.exists() {
        fs::remove_file(&path)?;
    }

    Ok(())
}
