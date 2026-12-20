//! Command-line argument parsing for the OpenAllies launcher.

use std::path::PathBuf;

/// Top-level launcher pages (shared by the launcher and its screenshot runner).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Play,
    Updates,
    Editor,
    Settings,
    Online,
    Friends,
    Profile,
    Files,
    About,
    Setup,
}

impl Page {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "play" | "home" => Some(Self::Play),
            "settings" | "graphics" => Some(Self::Settings),
            "updates" => Some(Self::Updates),
            "editor" => Some(Self::Editor),
            "online" | "multiplayer" => Some(Self::Online),
            "friends" => Some(Self::Friends),
            "profile" => Some(Self::Profile),
            "files" => Some(Self::Files),
            "about" => Some(Self::About),
            "setup" => Some(Self::Setup),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Play => "Home",
            Self::Updates => "Updates",
            Self::Editor => "Scenario editor",
            Self::Settings => "Settings",
            Self::Online => "Multiplayer",
            Self::Friends => "Friends",
            Self::Profile => "Player profile",
            Self::Files => "Game files",
            Self::About => "About",
            Self::Setup => "Setup",
        }
    }
}

/// Arguments for `--apply-update`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyUpdateArgs {
    pub zip_path: PathBuf,
    pub target_dir: PathBuf,
    pub wait_pid: Option<u32>,
    pub from_version: Option<String>,
    pub to_version: Option<String>,
    pub restart: bool,
}

/// Arguments for headless `--setup`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadlessSetupArgs {
    pub source_dir: PathBuf,
    pub target_dir: PathBuf,
    pub quiet: bool,
}

/// Options for off-screen / automated GUI screenshot capture (`--screenshot`).
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenshotArgs {
    pub output_path: PathBuf,
    pub width: f32,
    pub height: f32,
    pub demo_update: bool,
}

/// Options controlling interactive GUI startup.
#[derive(Debug, Clone, PartialEq)]
pub struct GuiLaunchOptions {
    pub initial_page: Option<Page>,
    pub install_dir: Option<PathBuf>,
    pub update_now: bool,
    pub wait_pid: Option<u32>,
    pub screenshot: Option<ScreenshotArgs>,
}

impl Default for GuiLaunchOptions {
    fn default() -> Self {
        Self {
            initial_page: None,
            install_dir: None,
            update_now: false,
            wait_pid: None,
            screenshot: None,
        }
    }
}

/// Parsed command-line action.
#[derive(Debug, Clone, PartialEq)]
pub enum CliAction {
    Help,
    Version,
    CheckUpdate,
    ApplyUpdate(ApplyUpdateArgs),
    Setup(HeadlessSetupArgs),
    Gui(GuiLaunchOptions),
}

pub fn help_text() -> &'static str {
    concat!(
        "OpenAllies Launcher\n\n",
        "Usage:\n",
        "  OpenAllies [options]\n\n",
        "Modes:\n",
        "  (default)                           Open the OpenAllies launcher window\n",
        "  --check-update                      Check the signed update feed and print status\n",
        "  --update-now [--wait-pid <pid>]     Wait for game exit, open Play, and start update\n",
        "  --apply-update <zip> --target <dir> Apply a verified update archive atomically\n",
        "      [--wait-pid <pid>] [--from <ver>] [--to <ver>] [--restart]\n",
        "  --setup --source <dir> --target <dir> [--quiet]\n",
        "                                      Prepare game data without opening the launcher.\n",
        "                                      Use the Axis & Allies (2004) folder containing Data.rwd as --source.\n",
        "  --screenshot <png_path> [--page play|updates|settings|online|friends|profile|files|about|setup|editor]\n",
        "      [--width <px>] [--height <px>] [--demo-update]\n",
        "                                      Render a page screenshot and exit\n\n",
        "Options:\n",
        "  --page <name>                       Start GUI on play, updates, settings, online, friends, profile, files, about, setup or editor\n",
        "  --install-dir <dir>                 Override detected installation folder\n",
        "  -V, --version                       Print launcher build version\n",
        "  -h, --help                          Show this help message\n",
    )
}

/// Parses CLI arguments (excluding `argv[0]`).
pub fn parse_args<I, S>(args: I) -> Result<CliAction, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let items: Vec<String> = args.into_iter().map(Into::into).collect();
    let mut i = 0usize;

    let mut check_update = false;
    let mut update_now = false;
    let mut apply_zip: Option<PathBuf> = None;
    let mut setup_mode = false;
    let mut source_dir: Option<PathBuf> = None;
    let mut target_dir: Option<PathBuf> = None;
    let mut install_dir: Option<PathBuf> = None;
    let mut wait_pid: Option<u32> = None;
    let mut from_version: Option<String> = None;
    let mut to_version: Option<String> = None;
    let mut restart = false;
    let mut quiet = false;
    let mut page: Option<Page> = None;
    let mut screenshot_path: Option<PathBuf> = None;
    let mut width: f32 = 1120.0;
    let mut height: f32 = 760.0;
    let mut demo_update = false;

    while i < items.len() {
        let arg = items[i].as_str();
        let next_val = |idx: &mut usize, flag: &str| -> Result<String, String> {
            *idx += 1;
            items
                .get(*idx)
                .cloned()
                .ok_or_else(|| format!("missing value for {flag}"))
        };

        match arg {
            "-h" | "--help" => return Ok(CliAction::Help),
            "-V" | "--version" => return Ok(CliAction::Version),
            "--check-update" => check_update = true,
            "--update-now" => update_now = true,
            "--apply-update" => apply_zip = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--setup" => setup_mode = true,
            "--source" => source_dir = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--target" => target_dir = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--install-dir" => install_dir = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--wait-pid" => {
                let raw = next_val(&mut i, arg)?;
                let pid = raw
                    .parse::<u32>()
                    .map_err(|_| format!("invalid PID for --wait-pid: {raw}"))?;
                wait_pid = Some(pid);
            }
            "--from" => from_version = Some(next_val(&mut i, arg)?),
            "--to" => to_version = Some(next_val(&mut i, arg)?),
            "--restart" => restart = true,
            "--quiet" => quiet = true,
            "--demo-update" => demo_update = true,
            "--page" => {
                let raw = next_val(&mut i, arg)?;
                let parsed = Page::parse(&raw).ok_or_else(|| {
                    format!(
                        "unknown --page {raw:?} (expected play, updates, settings, online, friends, profile, files, about, setup or editor)"
                    )
                })?;
                page = Some(parsed);
            }
            "--screenshot" => screenshot_path = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--width" => {
                let raw = next_val(&mut i, arg)?;
                let v = raw
                    .parse::<f32>()
                    .ok()
                    .filter(|n| n.is_finite() && *n >= 640.0 && *n <= 3840.0)
                    .ok_or_else(|| format!("invalid --width: {raw}"))?;
                width = v;
            }
            "--height" => {
                let raw = next_val(&mut i, arg)?;
                let v = raw
                    .parse::<f32>()
                    .ok()
                    .filter(|n| n.is_finite() && *n >= 480.0 && *n <= 2160.0)
                    .ok_or_else(|| format!("invalid --height: {raw}"))?;
                height = v;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }

    let mode_count = usize::from(check_update)
        + usize::from(apply_zip.is_some())
        + usize::from(setup_mode)
        + usize::from(screenshot_path.is_some());
    if mode_count > 1 {
        return Err(
            "cannot combine --check-update, --apply-update, --setup, and --screenshot".to_string(),
        );
    }

    if check_update {
        return Ok(CliAction::CheckUpdate);
    }

    if let Some(zip_path) = apply_zip {
        let target_dir =
            target_dir.ok_or_else(|| "--apply-update requires --target <dir>".to_string())?;
        return Ok(CliAction::ApplyUpdate(ApplyUpdateArgs {
            zip_path,
            target_dir,
            wait_pid,
            from_version,
            to_version,
            restart,
        }));
    }

    if setup_mode {
        let source_dir = source_dir.ok_or_else(|| "--setup requires --source <dir>".to_string())?;
        let target_dir = target_dir.ok_or_else(|| "--setup requires --target <dir>".to_string())?;
        return Ok(CliAction::Setup(HeadlessSetupArgs {
            source_dir,
            target_dir,
            quiet,
        }));
    }

    let screenshot = screenshot_path.map(|output_path| ScreenshotArgs {
        output_path,
        width,
        height,
        demo_update,
    });

    Ok(CliAction::Gui(GuiLaunchOptions {
        initial_page: if update_now { Some(Page::Play) } else { page },
        install_dir,
        update_now,
        wait_pid,
        screenshot,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_gui_and_pages() {
        assert_eq!(
            parse_args(Vec::<String>::new()).unwrap(),
            CliAction::Gui(GuiLaunchOptions::default())
        );
        assert_eq!(
            parse_args(["--page", "online"]).unwrap(),
            CliAction::Gui(GuiLaunchOptions {
                initial_page: Some(Page::Online),
                ..GuiLaunchOptions::default()
            })
        );
        assert!(parse_args(["--page", "bogus"]).is_err());
    }

    #[test]
    fn parses_check_update_and_update_now() {
        assert_eq!(
            parse_args(["--check-update"]).unwrap(),
            CliAction::CheckUpdate
        );
        assert_eq!(
            parse_args(["--update-now", "--wait-pid", "4242"]).unwrap(),
            CliAction::Gui(GuiLaunchOptions {
                initial_page: Some(Page::Play),
                update_now: true,
                wait_pid: Some(4242),
                ..GuiLaunchOptions::default()
            })
        );
    }

    #[test]
    fn parses_apply_update_and_validates_required_target() {
        assert!(parse_args(["--apply-update", "pkg.zip"]).is_err());
        assert_eq!(
            parse_args([
                "--apply-update",
                "pkg.zip",
                "--target",
                "install",
                "--wait-pid",
                "123",
                "--from",
                "0.43.0",
                "--to",
                "0.44.0",
                "--restart",
            ])
            .unwrap(),
            CliAction::ApplyUpdate(ApplyUpdateArgs {
                zip_path: PathBuf::from("pkg.zip"),
                target_dir: PathBuf::from("install"),
                wait_pid: Some(123),
                from_version: Some("0.43.0".to_string()),
                to_version: Some("0.44.0".to_string()),
                restart: true,
            })
        );
    }

    #[test]
    fn parses_headless_setup_and_screenshot() {
        assert!(parse_args(["--setup", "--source", "src"]).is_err());
        assert_eq!(
            parse_args(["--setup", "--source", "src", "--target", "dst", "--quiet"]).unwrap(),
            CliAction::Setup(HeadlessSetupArgs {
                source_dir: PathBuf::from("src"),
                target_dir: PathBuf::from("dst"),
                quiet: true,
            })
        );
        assert_eq!(
            parse_args([
                "--screenshot",
                "out.png",
                "--page",
                "setup",
                "--width",
                "1200",
                "--height",
                "800",
                "--demo-update",
            ])
            .unwrap(),
            CliAction::Gui(GuiLaunchOptions {
                initial_page: Some(Page::Setup),
                screenshot: Some(ScreenshotArgs {
                    output_path: PathBuf::from("out.png"),
                    width: 1200.0,
                    height: 800.0,
                    demo_update: true,
                }),
                ..GuiLaunchOptions::default()
            })
        );
    }

    #[test]
    fn rejects_conflicting_modes() {
        assert!(
            parse_args([
                "--check-update",
                "--setup",
                "--source",
                "a",
                "--target",
                "b"
            ])
            .is_err()
        );
        assert!(parse_args(["--help"]).unwrap() == CliAction::Help);
        assert!(parse_args(["--version"]).unwrap() == CliAction::Version);
    }
}
