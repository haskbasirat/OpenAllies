//! Cross-platform OpenAllies launcher, first-run guided setup, and signed auto-updater.

#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod cli;
mod picker;
mod runtime;
mod theme;

use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use aa_setup::SetupStage;
use aa_updater::{
    ApplyOptions, CURRENT_BUILD, CURRENT_NAME, CURRENT_VERSION, FeedConfig, LauncherSettings,
    UpdateOutcome, apply_update_archive, check_for_updates, platform_id,
};

use crate::cli::{ApplyUpdateArgs, CliAction, GuiLaunchOptions, HeadlessSetupArgs};
use crate::runtime::{format_bytes, format_stage_label, spawn_restarted_launcher};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let action = match cli::parse_args(args) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("Error: {err}\n\n{}", cli::help_text());
            return ExitCode::from(2);
        }
    };

    match action {
        CliAction::Help => {
            print!("{}", cli::help_text());
            ExitCode::SUCCESS
        }
        CliAction::Version => {
            let name = std::hint::black_box(CURRENT_NAME);
            println!(
                "OpenAllies {name} ({CURRENT_VERSION}, build {CURRENT_BUILD}, {})",
                platform_id()
            );
            ExitCode::SUCCESS
        }
        CliAction::CheckUpdate => run_check_update(),
        CliAction::ApplyUpdate(opts) => run_apply_update(&opts),
        CliAction::Setup(opts) => run_headless_setup(&opts),
        CliAction::Gui(opts) => run_gui(opts, None),
    }
}

fn run_check_update() -> ExitCode {
    let config = FeedConfig::from_env();
    let outcome = check_for_updates(&config);
    match outcome {
        UpdateOutcome::NoUpdate => {
            println!(
                "Up to date: OpenAllies {CURRENT_NAME} ({CURRENT_VERSION}, build {CURRENT_BUILD}, {}).",
                config.platform
            );
        }
        UpdateOutcome::Available(info) => {
            println!(
                "Update available: {} ({}, build {}, released {})",
                info.name, info.version, info.build, info.released
            );
            if let Some(asset) = &info.asset {
                println!(
                    "Asset ({}): {} ({}, sha256 {})",
                    info.platform,
                    asset.name,
                    format_bytes(asset.size),
                    asset.sha256
                );
            }
            for note in &info.notes {
                println!("  - {note}");
            }
            if let Some(url) = &info.notes_url {
                println!("Release notes: {url}");
            }
        }
        UpdateOutcome::NoAssetForPlatform(info) => {
            println!(
                "Newer release found: {} ({}, build {}), but no download is listed for {}.",
                info.name, info.version, info.build, info.platform
            );
        }
        UpdateOutcome::NotVerified(reason) => {
            println!("Update feed not verified: {reason}");
        }
        UpdateOutcome::Failed(reason) => {
            println!("Update check failed: {reason}");
        }
    }
    ExitCode::SUCCESS
}

fn run_apply_update(args: &ApplyUpdateArgs) -> ExitCode {
    let opts = ApplyOptions {
        wait_pid: args.wait_pid,
        wait_timeout: Duration::from_secs(60),
        from_version: args.from_version.clone(),
        to_version: args.to_version.clone(),
        ..ApplyOptions::default()
    };

    match apply_update_archive(&args.zip_path, &args.target_dir, &opts) {
        Ok(report) => {
            println!(
                "Update applied: {} updated, {} added (manifest verified: {}, self-replaced: {})",
                report.updated_files.len(),
                report.added_files.len(),
                report.manifest_verified,
                report.self_replaced
            );
            println!("Report: {}", report.report_path.display());

            // Leave manually supplied archives intact. A successful automatic
            // install only owns the specific package it staged.
            let downloads = args.target_dir.join("update-temp/download");
            if args.zip_path.parent() == Some(downloads.as_path())
                && !downloads.is_symlink()
                && !args.target_dir.join("update-temp").is_symlink()
            {
                let _ = std::fs::remove_file(&args.zip_path);
            }

            if args.restart
                && let Err(err) = spawn_restarted_launcher(&args.target_dir)
            {
                eprintln!("Warning: could not restart launcher: {err}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("Update apply failed: {err}");
            if args.restart {
                let _ = run_gui(
                    GuiLaunchOptions {
                        initial_page: Some(cli::Page::Updates),
                        install_dir: Some(args.target_dir.clone()),
                        ..Default::default()
                    },
                    Some(format!(
                        "The update could not be installed. Try again, or get the full download. ({err})"
                    )),
                );
            }
            ExitCode::from(1)
        }
    }
}

fn run_headless_setup(args: &HeadlessSetupArgs) -> ExitCode {
    let cancel = AtomicBool::new(false);
    let last_stage = Mutex::new(None::<SetupStage>);
    let quiet = args.quiet;

    match aa_setup::prepare_install(
        &args.source_dir,
        &args.target_dir,
        |progress| {
            if quiet {
                return;
            }
            let mut guard = last_stage.lock().unwrap();
            let stage_changed = *guard != Some(progress.stage);
            if stage_changed || progress.current == progress.total {
                *guard = Some(progress.stage);
                println!(
                    "[{}/{}] {}: {}",
                    progress.current,
                    progress.total,
                    format_stage_label(progress.stage),
                    progress.message
                );
            }
        },
        &cancel,
    ) {
        Ok(report) => {
            // Persist target path in launcher-settings.txt when writable.
            let mut settings = LauncherSettings::load(&args.target_dir);
            settings.game_root = Some(report.target.to_string_lossy().into_owned());
            let _ = settings.save(&args.target_dir);

            if !quiet {
                println!(
                    "Setup complete ({:?}): {} models, {} textures, {} rigs, {} maps.",
                    report.source_kind,
                    report.models_converted + report.models_skipped,
                    report.textures_converted + report.textures_skipped,
                    report.rigs_generated,
                    report.maps_indexed
                );
                println!("Report: {}", report.report_path.display());
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("Setup failed: {err}");
            ExitCode::from(1)
        }
    }
}

fn run_gui(opts: GuiLaunchOptions, update_problem: Option<String>) -> ExitCode {
    let (win_w, win_h) = match &opts.screenshot {
        Some(sc) => (sc.width, sc.height),
        None => (1200.0, 720.0),
    };

    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("OpenAllies")
            .with_decorations(false)
            .with_resizable(true)
            .with_inner_size([win_w, win_h])
            .with_icon(theme::window_icon())
            .with_min_inner_size([720.0, 510.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };

    match eframe::run_native(
        "OpenAllies",
        native_options,
        Box::new(move |cc| Ok(Box::new(app::LauncherApp::new(cc, opts, update_problem)))),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Launcher window error: {err}");
            ExitCode::from(1)
        }
    }
}
