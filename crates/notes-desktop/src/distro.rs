//! Cross-distribution Linux OS detection, package-manager identification,
//! and tailored installation/dependency guidance via `/etc/os-release`.

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistroEcosystem {
    DebianApt,
    FedoraDnf,
    OpenSuseZypper,
    ArchPacman,
    Universal,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OsReleaseInfo {
    pub id: String,
    pub id_like: Vec<String>,
    pub name: String,
    pub version_id: String,
    pub pretty_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistroGuidance {
    pub os: OsReleaseInfo,
    pub ecosystem: DistroEcosystem,
    pub desktop_env: String,
    pub detected_pkg_managers: Vec<&'static str>,
    pub preferred_method: &'static str,
    pub install_command: &'static str,
    pub upgrade_command: &'static str,
    pub uninstall_command: &'static str,
    pub runtime_deps_command: &'static str,
    pub build_deps_command: &'static str,
    pub desktop_note: String,
}

/// Parses `/etc/os-release` key-value content safely, stripping optional quotes.
pub fn parse_os_release(content: &str) -> OsReleaseInfo {
    let mut map: HashMap<String, String> = HashMap::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim().to_string();
        let mut val = v.trim();
        if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            val = &val[1..val.len() - 1];
        }
        let unescaped = val
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
            .replace("\\$", "$");
        map.insert(key, unescaped);
    }

    let id = map.get("ID").cloned().unwrap_or_default().to_lowercase();
    let id_like = map
        .get("ID_LIKE")
        .map(|s| {
            s.split_whitespace()
                .map(|t| t.to_lowercase())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let name = map
        .get("NAME")
        .cloned()
        .unwrap_or_else(|| "Linux".to_string());
    let version_id = map.get("VERSION_ID").cloned().unwrap_or_default();
    let pretty_name = map
        .get("PRETTY_NAME")
        .cloned()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if version_id.is_empty() {
                name.clone()
            } else {
                format!("{name} {version_id}")
            }
        });

    OsReleaseInfo {
        id,
        id_like,
        name,
        version_id,
        pretty_name,
    }
}

/// Reads `/etc/os-release` (falling back to `/usr/lib/os-release`).
pub fn read_system_os_release() -> OsReleaseInfo {
    for path in ["/etc/os-release", "/usr/lib/os-release"] {
        if let Ok(raw) = std::fs::read_to_string(path) {
            return parse_os_release(&raw);
        }
    }
    OsReleaseInfo {
        name: "Linux".into(),
        pretty_name: "Unknown Linux Distribution".into(),
        ..Default::default()
    }
}

/// Scans `PATH` for known package managers without executing external binaries.
pub fn detect_available_package_managers() -> Vec<&'static str> {
    let candidates = ["apt", "dnf", "zypper", "pacman", "flatpak"];
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<std::path::PathBuf> = std::env::split_paths(&path_var).collect();
    let mut found = Vec::new();
    for bin in candidates {
        if dirs.iter().any(|d| d.join(bin).is_file()) {
            found.push(bin);
        }
    }
    found
}

/// Classifies the distribution ecosystem from `ID`, `ID_LIKE`, and available package managers.
pub fn classify_ecosystem(os: &OsReleaseInfo, pkg_managers: &[&str]) -> DistroEcosystem {
    let id = os.id.as_str();
    let has_like = |needle: &str| os.id_like.iter().any(|t| t == needle);

    if matches!(
        id,
        "ubuntu" | "debian" | "linuxmint" | "pop" | "elementary" | "zorin" | "kali" | "neon"
    ) || has_like("ubuntu")
        || has_like("debian")
    {
        return DistroEcosystem::DebianApt;
    }

    if matches!(id, "fedora" | "rhel" | "centos" | "rocky" | "almalinux" | "nobara")
        || has_like("fedora")
        || has_like("rhel")
    {
        return DistroEcosystem::FedoraDnf;
    }

    if id.starts_with("opensuse")
        || matches!(id, "sles" | "sled")
        || has_like("opensuse")
        || has_like("suse")
    {
        return DistroEcosystem::OpenSuseZypper;
    }

    if matches!(
        id,
        "arch" | "manjaro" | "endeavouros" | "cachyos" | "garuda" | "artix"
    ) || has_like("arch")
    {
        return DistroEcosystem::ArchPacman;
    }

    if pkg_managers.contains(&"apt") {
        DistroEcosystem::DebianApt
    } else if pkg_managers.contains(&"dnf") {
        DistroEcosystem::FedoraDnf
    } else if pkg_managers.contains(&"zypper") {
        DistroEcosystem::OpenSuseZypper
    } else if pkg_managers.contains(&"pacman") {
        DistroEcosystem::ArchPacman
    } else {
        DistroEcosystem::Universal
    }
}

/// Detects the active desktop environment from `XDG_CURRENT_DESKTOP` / `DESKTOP_SESSION`.
pub fn detect_desktop_environment() -> String {
    std::env::var("XDG_CURRENT_DESKTOP")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            std::env::var("DESKTOP_SESSION")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| "Unknown Desktop".to_string())
}

/// Builds tailored installation, upgrade, uninstall, and dependency guidance.
pub fn guidance_for(
    os: OsReleaseInfo,
    pkg_managers: Vec<&'static str>,
    desktop_env: String,
) -> DistroGuidance {
    let ecosystem = classify_ecosystem(&os, &pkg_managers);
    let de_upper = desktop_env.to_uppercase();
    let desktop_note = if de_upper.contains("GNOME") {
        "GNOME detected: install the AppIndicator extension for system tray support; GlobalShortcuts & Screenshot portals use xdg-desktop-portal-gnome.".to_string()
    } else if de_upper.contains("KDE") || de_upper.contains("PLASMA") {
        "KDE Plasma detected: StatusNotifierItem tray and Polkit authentication are supported natively; portals use xdg-desktop-portal-kde.".to_string()
    } else if de_upper.contains("XFCE") || de_upper.contains("CINNAMON") {
        "XFCE/Cinnamon detected: tray icons and Polkit work natively; use your desktop's Keyboard Shortcuts settings for quick-add (`quicknotes --quick-add`) if GlobalShortcuts portal is unavailable.".to_string()
    } else {
        "Desktop environment note: ensure a Polkit agent (e.g. polkit-gnome or hyprpolkitagent) and xdg-desktop-portal backend are running for password-locked notes and screenshots.".to_string()
    };

    match ecosystem {
        DistroEcosystem::DebianApt => DistroGuidance {
            os,
            ecosystem,
            desktop_env,
            detected_pkg_managers: pkg_managers,
            preferred_method: ".deb package (APT)",
            install_command: "sudo apt install ./quicknotes_*.deb",
            upgrade_command: "sudo apt install ./quicknotes_*.deb",
            uninstall_command: "sudo apt remove notes-ui",
            runtime_deps_command: "sudo apt install libgtk-4-1 libadwaita-1-0 libcairo2 policykit-1",
            build_deps_command: "sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev libcairo2-dev",
            desktop_note,
        },
        DistroEcosystem::FedoraDnf => DistroGuidance {
            os,
            ecosystem,
            desktop_env,
            detected_pkg_managers: pkg_managers,
            preferred_method: ".rpm package (DNF)",
            install_command: "sudo dnf install ./quicknotes-*.rpm",
            upgrade_command: "sudo dnf upgrade ./quicknotes-*.rpm",
            uninstall_command: "sudo dnf remove quicknotes",
            runtime_deps_command: "sudo dnf install gtk4 libadwaita cairo polkit xdg-desktop-portal",
            build_deps_command: "sudo dnf install gcc pkgconf-pkg-config gtk4-devel libadwaita-devel cairo-devel rpm-build",
            desktop_note,
        },
        DistroEcosystem::OpenSuseZypper => DistroGuidance {
            os,
            ecosystem,
            desktop_env,
            detected_pkg_managers: pkg_managers,
            preferred_method: ".rpm package (Zypper)",
            install_command: "sudo zypper install --allow-unsigned-rpm ./quicknotes-*.rpm",
            upgrade_command: "sudo zypper install --allow-unsigned-rpm ./quicknotes-*.rpm",
            uninstall_command: "sudo zypper remove quicknotes",
            runtime_deps_command: "sudo zypper install libgtk-4-1 libadwaita-1-0 libcairo2 polkit xdg-desktop-portal",
            build_deps_command: "sudo zypper install gcc pkg-config gtk4-devel libadwaita-devel cairo-devel rpm-build",
            desktop_note,
        },
        DistroEcosystem::ArchPacman => DistroGuidance {
            os,
            ecosystem,
            desktop_env,
            detected_pkg_managers: pkg_managers,
            preferred_method: "Arch PKGBUILD / AUR (Pacman)",
            install_command: "cd packaging/arch && makepkg -si",
            upgrade_command: "cd packaging/arch && makepkg -si",
            uninstall_command: "sudo pacman -Rs quicknotes",
            runtime_deps_command: "sudo pacman -S --needed gtk4 libadwaita cairo polkit xdg-desktop-portal",
            build_deps_command: "sudo pacman -S --needed base-devel rust git gtk4 libadwaita cairo polkit",
            desktop_note,
        },
        DistroEcosystem::Universal => DistroGuidance {
            os,
            ecosystem,
            desktop_env,
            detected_pkg_managers: pkg_managers,
            preferred_method: "AppImage or Flatpak (Universal)",
            install_command: "chmod +x QuickNotes-*.AppImage && ./QuickNotes-*.AppImage",
            upgrade_command: "Replace the AppImage file or run: flatpak update io.github.quicknotes.QuickNotes",
            uninstall_command: "Delete the AppImage file or run: flatpak uninstall io.github.quicknotes.QuickNotes",
            runtime_deps_command: "Ensure gtk4 (>= 4.18), libadwaita (>= 1.7), cairo, polkit, and xdg-desktop-portal are installed, or use Flatpak/AppImage.",
            build_deps_command: "Install rustc, cargo, gcc, pkg-config, gtk4-dev, libadwaita-dev, and cairo-dev.",
            desktop_note,
        },
    }
}

/// Detects the current host distribution and returns tailored guidance.
pub fn detect_current_guidance() -> DistroGuidance {
    let os = read_system_os_release();
    let pkg_managers = detect_available_package_managers();
    let desktop_env = detect_desktop_environment();
    guidance_for(os, pkg_managers, desktop_env)
}

/// Formats a human-readable CLI report for `--distro-info`.
pub fn format_distro_report(g: &DistroGuidance) -> String {
    let pkg_list = if g.detected_pkg_managers.is_empty() {
        "none detected".to_string()
    } else {
        g.detected_pkg_managers.join(", ")
    };
    format!(
        "Quick Notes — Distribution & Environment Report\n\
         OS: {} (id={}, id_like=[{}])\n\
         Desktop Environment: {}\n\
         Detected Package Managers: {}\n\
         Recommended Install Method: {}\n\
         Install: {}\n\
         Upgrade: {}\n\
         Uninstall: {}\n\
         Runtime Dependencies: {}\n\
         Build Dependencies: {}\n\
         Desktop Note: {}\n",
        g.os.pretty_name,
        g.os.id,
        g.os.id_like.join(", "),
        g.desktop_env,
        pkg_list,
        g.preferred_method,
        g.install_command,
        g.upgrade_command,
        g.uninstall_command,
        g.runtime_deps_command,
        g.build_deps_command,
        g.desktop_note,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_classifies_major_distributions() {
        let ubuntu = parse_os_release(
            "NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"26.04\"\nPRETTY_NAME=\"Ubuntu 26.04 LTS\"\n",
        );
        assert_eq!(ubuntu.id, "ubuntu");
        assert_eq!(classify_ecosystem(&ubuntu, &[]), DistroEcosystem::DebianApt);

        let mint = parse_os_release(
            "NAME=\"Linux Mint\"\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\nVERSION_ID=\"22\"\n",
        );
        assert_eq!(classify_ecosystem(&mint, &[]), DistroEcosystem::DebianApt);

        let fedora = parse_os_release(
            "NAME=\"Fedora Linux\"\nID=fedora\nVERSION_ID=42\nPRETTY_NAME=\"Fedora Linux 42 (Workstation Edition)\"\n",
        );
        assert_eq!(classify_ecosystem(&fedora, &[]), DistroEcosystem::FedoraDnf);

        let opensuse = parse_os_release(
            "NAME=\"openSUSE Tumbleweed\"\nID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n",
        );
        assert_eq!(
            classify_ecosystem(&opensuse, &[]),
            DistroEcosystem::OpenSuseZypper
        );

        let arch = parse_os_release("NAME=\"Arch Linux\"\nID=arch\nPRETTY_NAME=\"Arch Linux\"\n");
        assert_eq!(classify_ecosystem(&arch, &[]), DistroEcosystem::ArchPacman);

        let unknown = parse_os_release("NAME=\"CustomOS\"\nID=customos\n");
        assert_eq!(
            classify_ecosystem(&unknown, &[]),
            DistroEcosystem::Universal
        );
        assert_eq!(
            classify_ecosystem(&unknown, &["dnf"]),
            DistroEcosystem::FedoraDnf
        );
    }
}
