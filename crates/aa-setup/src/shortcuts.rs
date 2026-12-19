//! Optional Windows shortcut creation helper, gated by `OA_SHORTCUT_DIRS` in tests so
//! automated runs never touch the user's real Desktop or Start Menu.

use crate::{Result, SetupError};
use std::fs;
use std::path::{Path, PathBuf};

/// Environment variable overriding target shortcut directories (semicolon-separated on Windows,
/// colon-separated on Unix). When set, shortcuts are written ONLY to these directories.
pub const SHORTCUT_DIRS_ENV: &str = "OA_SHORTCUT_DIRS";

fn resolve_shortcut_dirs() -> Vec<PathBuf> {
    if let Some(override_val) = std::env::var_os(SHORTCUT_DIRS_ENV) {
        return std::env::split_paths(&override_val)
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
    }
    default_shortcut_dirs()
}

#[cfg(windows)]
fn default_shortcut_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        let desktop = profile.join("Desktop");
        if desktop.is_dir() {
            dirs.push(desktop);
        }
    }
    if let Some(roaming) = std::env::var_os("APPDATA").map(PathBuf::from) {
        let programs = roaming
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        if programs.is_dir() {
            dirs.push(programs);
        }
    }
    dirs
}

#[cfg(not(windows))]
fn default_shortcut_dirs() -> Vec<PathBuf> {
    Vec::new()
}

/// Create shortcuts pointing to `<install_dir>/<exe_name>` named `<shortcut_name>.lnk`
/// (on Windows) in each target shortcut directory (overridden by `OA_SHORTCUT_DIRS` in tests).
///
/// Returns the paths of created shortcuts.
pub fn create_shortcuts(
    install_dir: &Path,
    exe_name: &str,
    shortcut_name: &str,
) -> Result<Vec<PathBuf>> {
    let dirs = resolve_shortcut_dirs();
    create_shortcuts_in(&dirs, install_dir, exe_name, shortcut_name)
}

/// Create shortcuts pointing to `<install_dir>/<exe_name>` in the explicitly supplied directories.
pub fn create_shortcuts_in(
    dirs: &[PathBuf],
    install_dir: &Path,
    exe_name: &str,
    shortcut_name: &str,
) -> Result<Vec<PathBuf>> {
    if exe_name.is_empty()
        || shortcut_name.is_empty()
        || exe_name.contains(['/', '\\', '\0'])
        || shortcut_name.contains(['/', '\\', '\0', ':'])
    {
        return Err(SetupError::InvalidSource(
            "Invalid executable or shortcut name".into(),
        ));
    }

    let target_exe = install_dir.join(exe_name);
    let mut created = Vec::new();

    for dir in dirs {
        fs::create_dir_all(dir).map_err(|source| SetupError::Io {
            path: dir.clone(),
            source,
        })?;
        let link_path = create_single_shortcut(dir, install_dir, &target_exe, shortcut_name)?;
        created.push(link_path);
    }

    Ok(created)
}

#[cfg(windows)]
fn create_single_shortcut(
    dir: &Path,
    working_dir: &Path,
    target_exe: &Path,
    shortcut_name: &str,
) -> Result<PathBuf> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let file_name = if shortcut_name.to_ascii_lowercase().ends_with(".lnk") {
        shortcut_name.to_owned()
    } else {
        format!("{shortcut_name}.lnk")
    };
    let link_path = dir.join(file_name);

    // Pass all paths through environment variables so spaces, `&`, quotes, and special
    // characters in folder names can never cause shell injection or parsing errors.
    let script = concat!(
        "$ws = New-Object -ComObject WScript.Shell; ",
        "$sc = $ws.CreateShortcut($env:OA_SC_LINK); ",
        "$sc.TargetPath = $env:OA_SC_TARGET; ",
        "$sc.WorkingDirectory = $env:OA_SC_WORKDIR; ",
        "$sc.IconLocation = $env:OA_SC_TARGET + ',0'; ",
        "$sc.Save()"
    );
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script])
        .env("OA_SC_LINK", &link_path)
        .env("OA_SC_TARGET", target_exe)
        .env("OA_SC_WORKDIR", working_dir)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|source| SetupError::Io {
            path: link_path.clone(),
            source,
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(SetupError::Format(format!(
            "Failed to create shortcut {}: {}",
            link_path.display(),
            stderr.trim()
        )));
    }
    Ok(link_path)
}

#[cfg(not(windows))]
fn create_single_shortcut(
    dir: &Path,
    working_dir: &Path,
    target_exe: &Path,
    shortcut_name: &str,
) -> Result<PathBuf> {
    let file_name = if shortcut_name.to_ascii_lowercase().ends_with(".desktop") {
        shortcut_name.to_owned()
    } else {
        format!("{shortcut_name}.desktop")
    };
    let link_path = dir.join(file_name);
    let contents = format!(
        "[Desktop Entry]\nType=Application\nName={shortcut_name}\nExec=\"{}\"\nPath={}\nTerminal=false\n",
        target_exe.display(),
        working_dir.display()
    );
    fs::write(&link_path, contents).map_err(|source| SetupError::Io {
        path: link_path.clone(),
        source,
    })?;
    Ok(link_path)
}
