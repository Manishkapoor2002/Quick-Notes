use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use gtk4::gio::prelude::FileExt;
use gtk4::glib;

use crate::paths::media_dir;

/// Ensures `media_dir()` exists with `0700` permissions and returns a fresh unique `.png` path
/// with `0600` permissions ready for writing.
pub fn new_media_png_path() -> std::io::Result<PathBuf> {
    let dir = media_dir();
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }
    let dest = dir.join(format!("img-{}.png", glib::uuid_string_random()));
    Ok(dest)
}

/// Sets `0600` permissions on a newly created media file on Unix.
pub fn lock_media_file_perms(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if path.exists() {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

/// Ensures `media_dir()` exists with `0700` permissions and copies `src` into a unique
/// private file with `0600` permissions.
pub fn import_image_to_media(src: &Path) -> std::io::Result<PathBuf> {
    let dir = media_dir();
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }

    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg"
            )
        })
        .unwrap_or("png");

    let unique = format!(
        "img-{}.{}",
        glib::uuid_string_random(),
        ext
    );
    let dest = dir.join(unique);
    fs::copy(src, &dest)?;
    lock_media_file_perms(&dest)?;
    Ok(dest)
}

/// Captures an interactive screenshot via the XDG Desktop Portal (`ashpd`) off the main thread,
/// copies it into `media_dir()`, and invokes `on_done` on the GTK main loop.
pub fn capture_screenshot_async(on_done: impl FnOnce(Result<PathBuf, String>) + 'static) {
    let (tx, rx) = mpsc::sync_channel::<Result<PathBuf, String>>(1);
    std::thread::spawn(move || {
        let res = glib::MainContext::new().block_on(async {
            let resp = ashpd::desktop::screenshot::Screenshot::request()
                .interactive(true)
                .send()
                .await
                .map_err(|e| e.to_string())?
                .response()
                .map_err(|e| e.to_string())?;
            let src_path = gtk4::gio::File::for_uri(resp.uri().as_str())
                .path()
                .ok_or_else(|| format!("Invalid screenshot URI: {}", resp.uri().as_str()))?;
            import_image_to_media(&src_path).map_err(|e| e.to_string())
        });
        let _ = tx.send(res);
    });

    let mut cb_opt = Some(on_done);
    glib::timeout_add_local(Duration::from_millis(50), move || match rx.try_recv() {
        Ok(res) => {
            if let Some(cb) = cb_opt.take() {
                cb(res);
            }
            glib::ControlFlow::Break
        }
        Err(mpsc::TryRecvError::Disconnected) => {
            if let Some(cb) = cb_opt.take() {
                cb(Err("Screenshot worker disconnected".into()));
            }
            glib::ControlFlow::Break
        }
        Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
    });
}
