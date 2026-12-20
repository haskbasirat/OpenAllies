//! Axis & Allies on Bevy: app wiring. Owner: UI (menus, HUD, camera, input).
//! The battle scene (lead) is added as `scene::ScenePlugin`.
mod activity;
mod window_icon;
mod audio;
mod battle_view;
mod camera;
mod campaign;
mod debug_battle;
mod effects;
mod film_record;
mod model_fixes;
mod net;
mod frame_profile;
mod look;
mod input;
mod preload;
mod scene;
mod screenshot;
mod session;
mod terrain;
mod textures;
mod tracks;
mod ui;
mod units;
mod water;

use bevy::prelude::*;

fn main() -> anyhow::Result<()> {
    // The packager checks this exact string even when cross-compiling.
    // Keep a contiguous copy instead of optimized, separate inline stores.
    let title = std::hint::black_box(scene::TITLE);
    if matches!(std::env::args().nth(1).as_deref(), Some("--version" | "-V")) {
        println!("{title}");
        return Ok(());
    }
    if let Some(finish) = ui::update::parse_finish_update_args(std::env::args().skip(1))? {
        return ui::update::run_finish_update(&finish);
    }
    let scene = scene::prepare()?;
    let mut app = App::new();
    let mut plugins = DefaultPlugins
        .set(WindowPlugin {
            // the UI ends the process when the window closes (ui::Quit: the
            // 2560x1440 exit crash)
            exit_condition: bevy::window::ExitCondition::DontExit,
            primary_window: Some(Window {
                title: title.into(),
                // AA_BEVY_WINDOW=2560x1440 opens a window of that many pixels
                // (for side-by-side checks with the original's screenshots)
                resolution: match std::env::var("AA_BEVY_WINDOW").ok().and_then(|s| {
                    let (w, h) = s.split_once('x')?;
                    Some((w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?))
                }) {
                    Some((w, h)) => bevy::window::WindowResolution::new(w, h).with_scale_factor_override(1.0),
                    None => (1600u32, 900u32).into(),
                },
                present_mode: if std::env::var_os("AA_BEVY_VSYNC").is_some() {
                    bevy::window::PresentMode::AutoVsync
                } else {
                    bevy::window::PresentMode::AutoNoVsync
                },
                ..default()
            }),
            ..default()
        })
        // Trim unused built-in Bevy plugins so PreUpdate/PostUpdate do not run
        // gamepad polling, picking, scene/gltf, animation, gizmos, or a11y every frame.
        // Disable deferred lighting, glTF StandardMaterial hooks, and the GPU
        // compute instance-buffer builder (CPU batching via GpuPreprocessingMode::None
        // is dramatically faster for ~150 visible meshes while rendering identically).
        .set(bevy::pbr::PbrPlugin {
            add_default_deferred_lighting_plugin: false,
            gltf_enable_standard_materials: false,
            use_gpu_instance_buffer_builder: false,
            ..default()
        })
        .disable::<bevy::gilrs::GilrsPlugin>()
        .disable::<bevy::gizmos_render::GizmoRenderPlugin>()
        .disable::<bevy::animation::AnimationPlugin>()
        .disable::<bevy::scene::ScenePlugin>()
        .disable::<bevy::input_focus::InputFocusPlugin>()
        .disable::<bevy::input_focus::InputDispatchPlugin>()
        .disable::<bevy::input_focus::pointer_focus::PointerFocusPlugin>()
        .disable::<bevy::picking::input::PointerInputPlugin>()
        .disable::<bevy::picking::InteractionPlugin>()
        .disable::<bevy::ui_widgets::popover::PopoverPlugin>()
        .disable::<bevy::ui_widgets::ButtonPlugin>()
        .disable::<bevy::ui_widgets::CheckboxPlugin>()
        .disable::<bevy::ui_widgets::ListBoxPlugin>()
        .disable::<bevy::ui_widgets::MenuPlugin>()
        .disable::<bevy::ui_widgets::DialogPlugin>()
        .disable::<bevy::ui_widgets::ModalDialogPlugin>()
        .disable::<bevy::ui_widgets::RadioGroupPlugin>()
        .disable::<bevy::ui_widgets::ScrollAreaPlugin>()
        .disable::<bevy::ui_widgets::ScrollbarPlugin>()
        .disable::<bevy::ui_widgets::SliderPlugin>()
        .disable::<bevy::ui_widgets::TabPlugin>()
        .disable::<bevy::ui_widgets::TextInputPlugin>();
    if std::env::var_os("AA_BEVY_DEBUG").is_none() {
        plugins = plugins.disable::<bevy::ui::UiPlugin>().disable::<bevy::ui_render::UiRenderPlugin>();
    }
    app.add_plugins(plugins)
        .add_systems(Startup, window_icon::install)
        .add_plugins(CpuBatchingPlugin)
        .insert_resource(bevy::picking::PickingSettings {
            is_enabled: false,
            is_window_picking_enabled: false,
            is_hover_enabled: false,
            is_input_enabled: false,
            ..default()
        })
    .add_plugins(scene)
    .add_plugins(activity::ActivityPlugin)
    .add_plugins(ui::UiPlugin)
    // The original front end first; AA_BEVY_START=loading starts straight
    // in the loader (display tests).
    .insert_state(match std::env::var("AA_BEVY_START").as_deref() {
        Ok("loading") => session::AppState::Loading,
        _ => session::AppState::Menu,
    })
    .add_systems(Update, session::step_battle)
    // the intro movies before the main menu (ui/video.rs)
    .add_systems(Update, ui::video::intro.after(ui::front::frame))
    // the original camera, selection and orders (after the UI took its input)
    .add_plugins(input::InputPlugin)
    // original effects and sound (effects.rs adds the sound plugin)
    .add_plugins(effects::EffectsPlugin)
    // the World War II campaign's strategic map (campaign/)
    .add_plugins(campaign::CampaignPlugin)
    .add_plugins(tracks::TracksPlugin);
    app.add_plugins(screenshot::ScreenshotPlugin);
    frame_profile::install(&mut app);
    // Keep PipelinedRenderingPlugin so Main and Render execute concurrently on
    // two threads, while avoiding 24-core MultiThreadedExecutor dispatch/barrier
    // overhead across lightweight per-frame schedules (~350-450 us/frame).
    {
        use bevy::ecs::schedule::{ScheduleLabel, SingleThreadedExecutor};
        for label in [
            First.intern(),
            PreUpdate.intern(),
            Update.intern(),
            PostUpdate.intern(),
            Last.intern(),
        ] {
            app.edit_schedule(label, |s| {
                s.set_executor(SingleThreadedExecutor::new());
            });
        }
        if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render_app.edit_schedule(bevy::render::ExtractSchedule, |s| {
                s.set_executor(SingleThreadedExecutor::new());
            });
            render_app.edit_schedule(bevy::render::Render, |s| {
                s.set_executor(SingleThreadedExecutor::new());
            });
        }
    }
    app.run();
    Ok(())
}

/// Keeps `GpuPreprocessingSupport` aligned with `PbrPlugin { use_gpu_instance_buffer_builder: false }`
/// so `BinnedRenderPhase` (`Opaque3d`, `AlphaMask3d`, `Shadow`) uses direct CPU
/// `DynamicUniforms` batching instead of empty GPU indirect-draw buffers.
struct CpuBatchingPlugin;

impl Plugin for CpuBatchingPlugin {
    fn build(&self, app: &mut App) {
        use bevy::render::batching::gpu_preprocessing::{GpuPreprocessingMode, GpuPreprocessingSupport};
        if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render_app.add_systems(
                bevy::render::RenderStartup,
                (|mut support: ResMut<GpuPreprocessingSupport>| {
                    support.max_supported_mode = GpuPreprocessingMode::None;
                })
                .after(bevy::render::init_gpu_resource::<GpuPreprocessingSupport>),
            );
        }
    }

    fn finish(&self, app: &mut App) {
        use bevy::render::batching::gpu_preprocessing::{GpuPreprocessingMode, GpuPreprocessingSupport};
        if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render_app.insert_resource(GpuPreprocessingSupport {
                max_supported_mode: GpuPreprocessingMode::None,
            });
        }
    }
}
