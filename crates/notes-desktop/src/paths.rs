use std::env;
use std::path::PathBuf;

/// Returns `$XDG_DATA_HOME/quicknotes` (falling back to `$HOME/.local/share/quicknotes`).
pub fn data_dir() -> PathBuf {
    let base = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".local/share"));
    base.join("quicknotes")
}

/// Returns `$XDG_DATA_HOME/quicknotes/media` for private note images and screenshots.
pub fn media_dir() -> PathBuf {
    data_dir().join("media")
}

/// Returns `$XDG_CONFIG_HOME/quicknotes` (falling back to `$HOME/.config/quicknotes`).
pub fn config_dir() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"));
    base.join("quicknotes")
}

fn home_dir() -> PathBuf {
    env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
}
