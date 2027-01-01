//! Axis & Allies on Bevy: app wiring. Owner: UI (menus, HUD, camera, input).
//! The battle scene (lead) is added as `scene::ScenePlugin`.
// Short-lived unit queries and the renderer allocate concurrently.
// Only Rust allocations in this executable use this heap.
#[cfg(all(windows, target_arch = "x86_64"))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod activity;
mod window_icon;
mod audio;
mod battle_view;
mod camera;
mod campaign;
mod debug_battle;
mod dots;
mod effects;
mod film_record;
mod model_fixes;
mod net;
mod playtest_mcp;
mod frame_profile;
mod gpu_stats;
mod graphics_modern;
mod look;
mod input;
mod preload;
mod render_mode;
mod scene;
mod screenshot;
mod session;
mod terrain;
mod textures;
mod tracks;
mod ui;
mod units;
mod visual_settings;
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
    // Keep simulation/input scheduling ordered. A bounded render pool can
    // help with visibility and transform propagation in very large scenes.
    let view_threads = std::env::var("AA_VIEW_THREADS").ok()
        .and_then(|x| x.parse::<usize>().ok()).unwrap_or(4)
        .clamp(1, std::thread::available_parallelism().map_or(1, |n| n.get().min(12)));
    let active_render_mode = render_mode::RenderMode::from_env();
    let render_debug_flags = gpu_stats::debug_flags();
    let wgpu_settings = render_mode::build_wgpu_settings();
    let mut app = App::new();
    let plugins = DefaultPlugins
        .set(bevy::render::RenderPlugin {
            render_creation: wgpu_settings.into(),
            debug_flags: render_debug_flags,
            ..default()
        })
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
        // Small scenes normally use inline per-frame ECS iterators.
        .set(bevy::app::TaskPoolPlugin {
            task_pool_options: bevy::app::TaskPoolOptions {
                compute: bevy::app::TaskPoolThreadAssignmentPolicy {
                    min_threads: view_threads,
                    max_threads: view_threads,
                    percent: 0.0,
                    on_thread_spawn: None,
                    on_thread_destroy: None,
                },
                ..default()
            },
        })
        // Trim unused built-in Bevy plugins so PreUpdate/PostUpdate do not run
        // gamepad polling, picking, scene/gltf, animation, gizmos, or a11y every frame.
        // Disable deferred lighting and glTF StandardMaterial hooks; select Bevy's
        // GPU instance-buffer builder according to AA_RENDER_MODE (Mode B uses GPU
        // preprocessing/culling/MDI; Modes A/C/D keep Bevy's own overhead minimal).
        .set(bevy::pbr::PbrPlugin {
            add_default_deferred_lighting_plugin: false,
            gltf_enable_standard_materials: false,
            use_gpu_instance_buffer_builder: active_render_mode.uses_bevy_gpu_preprocessing(),
            debug_flags: render_debug_flags,
            ..default()
        })
        .disable::<bevy::gilrs::GilrsPlugin>()
        .disable::<bevy::gizmos_render::GizmoRenderPlugin>()
        .disable::<bevy::animation::AnimationPlugin>()
        .disable::<bevy::scene::ScenePlugin>()
        .disable::<bevy::gltf::GltfPlugin>()
        .disable::<bevy::input_focus::InputFocusPlugin>()
        .disable::<bevy::input_focus::InputDispatchPlugin>()
        .disable::<bevy::input_focus::pointer_focus::PointerFocusPlugin>()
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
    app.add_plugins(plugins)
        .insert_resource(bevy::transform::systems::StaticTransformOptimizations::Disabled)
        .add_systems(Startup, window_icon::install)
        .add_plugins(visual_settings::VisualSettingsPlugin)
        .add_plugins((
            render_mode::RenderModePlugin {
                mode: active_render_mode,
                dots_registered: true,
            },
            gpu_stats::GpuStatsPlugin,
        ))
        .insert_resource(bevy::picking::PickingSettings {
            is_enabled: false,
            is_window_picking_enabled: false,
            is_hover_enabled: false,
            is_input_enabled: false,
            ..default()
        })
    .add_plugins(scene)
    .add_plugins(dots::DotsRenderPlugin)
    .add_plugins(graphics_modern::ModernGraphicsPlugin)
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
    app.add_plugins(playtest_mcp::PlaytestMcpPlugin);
    frame_profile::install(&mut app);
    session::install_worker(&mut app);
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
            if view_threads > 1 && label == PostUpdate.intern() {
                continue;
            }
            app.edit_schedule(label, |s| {
                s.set_executor(SingleThreadedExecutor::new());
            });
        }
        if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
            // Independent resource uploads and render preparation can share
            // the bounded view pool. Keep command recording ordered.
            let parallel_prepare = view_threads > 1 && std::env::var("AA_PARALLEL_PREP").as_deref() == Ok("1");
            configure_render_schedules(render_app, cfg!(target_os = "macos") || parallel_prepare);
        }
    }
    app.run();
    Ok(())
}

fn configure_render_schedules(render_app: &mut bevy::app::SubApp, keep_render_executor: bool) {
    use bevy::ecs::schedule::{ScheduleLabel, SingleThreadedExecutor};
    use bevy::render::Render;

    for label in [
        First.intern(),
        bevy::render::ExtractSchedule.intern(),
        Render.intern(),
        bevy::render::renderer::RenderGraph.intern(),
        bevy::core_pipeline::schedule::Core3d.intern(),
        bevy::core_pipeline::schedule::Core2d.intern(),
    ] {
        // On macOS, create_surfaces touches NSView. Keep Bevy's default
        // executor on Render so its NonSendMarker routes it to the app thread.
        if keep_render_executor && label == Render.intern() {
            continue;
        }
        render_app.edit_schedule(label, |s| {
            s.set_executor(SingleThreadedExecutor::new());
        });
    }
}

#[test]
fn macos_surface_system_runs_on_the_app_thread_with_pipelined_rendering() {
    use bevy::app::SubApp;
    use bevy::ecs::{schedule::ScheduleLabel, system::NonSendMarker};
    use bevy::render::{Render, RenderApp, pipelined_rendering::PipelinedRenderingPlugin};
    use std::{sync::mpsc, thread};

    // Exercise the macOS scheduling policy on any desktop without a Metal device.
    let (tx, rx) = mpsc::channel();
    let mut render = SubApp::new();
    render.update_schedule = Some(Render.intern());
    render.add_schedule(Render::base_schedule());
    render.add_systems(Render, move |_: NonSendMarker| {
        tx.send(thread::current().id()).unwrap();
    });
    configure_render_schedules(&mut render, true);
    let mut app = App::new();
    app.insert_sub_app(RenderApp, render);
    app.add_plugins((bevy::app::TaskPoolPlugin::default(), PipelinedRenderingPlugin));
    app.finish();
    app.cleanup();
    app.update(); // Start the first render frame.
    app.update(); // Wait for it, servicing main-thread tasks.
    assert_eq!(rx.try_recv().unwrap(), thread::current().id());
}
