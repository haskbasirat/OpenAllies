//! Regression & startup smoke tests for macOS window/surface creation (Issue #1).
//!
//! Mirrors `crates/aa-bevy/src/main.rs`'s exact `TaskPoolPlugin` (`compute.max_threads = 1`),
//! `PipelinedRenderingPlugin`, and render-schedule executor policy:
//! - On macOS, `Render` must keep Bevy's default executor so `create_surfaces` (`NonSendMarker`)
//!   is routed to the main app thread (`NSView` requires main-thread access).
//! - On Windows/Linux, `Render` keeps `SingleThreadedExecutor`.

use bevy::app::{App, AppExit, First, SubApp, TaskPoolOptions, TaskPoolPlugin, TaskPoolThreadAssignmentPolicy, Update};
use bevy::core_pipeline::schedule::{Core2d, Core3d};
use bevy::ecs::message::MessageWriter;
use bevy::ecs::schedule::{ScheduleLabel, SingleThreadedExecutor};
use bevy::ecs::system::NonSendMarker;
use bevy::prelude::*;
use bevy::render::pipelined_rendering::PipelinedRenderingPlugin;
use bevy::render::renderer::{RenderAdapterInfo, RenderGraph};
use bevy::render::{ExtractSchedule, Render, RenderApp};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

fn single_compute_task_pool() -> TaskPoolPlugin {
    TaskPoolPlugin {
        task_pool_options: TaskPoolOptions {
            compute: TaskPoolThreadAssignmentPolicy {
                min_threads: 1,
                max_threads: 1,
                percent: 0.0,
                on_thread_spawn: None,
                on_thread_destroy: None,
            },
            ..default()
        },
    }
}

fn configure_render_schedules_like_main(render_app: &mut SubApp, main_thread_surface: bool) {
    for label in [
        First.intern(),
        ExtractSchedule.intern(),
        Render.intern(),
        RenderGraph.intern(),
        Core3d.intern(),
        Core2d.intern(),
    ] {
        if main_thread_surface && label == Render.intern() {
            continue;
        }
        render_app.edit_schedule(label, |s| {
            s.set_executor(SingleThreadedExecutor::new());
        });
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--ignored" || a == "--window") {
        println!("running real_window_and_surface_startup_smoke (main thread)...");
        real_window_and_surface_startup_smoke();
        println!("test real_window_and_surface_startup_smoke ... ok");
    } else {
        println!("running macos_render_schedule_routes_non_send_with_single_compute_thread...");
        macos_render_schedule_routes_non_send_with_single_compute_thread();
        println!("test macos_render_schedule_routes_non_send_with_single_compute_thread ... ok");
    }
}

fn macos_render_schedule_routes_non_send_with_single_compute_thread() {
    let (tx, rx) = mpsc::channel();
    let mut render = SubApp::new();
    render.update_schedule = Some(Render.intern());
    render.add_schedule(Render::base_schedule());
    render.add_systems(Render, move |_: NonSendMarker| {
        tx.send(thread::current().id()).unwrap();
    });
    configure_render_schedules_like_main(&mut render, true);

    let mut app = App::new();
    app.insert_sub_app(RenderApp, render);
    app.add_plugins((single_compute_task_pool(), PipelinedRenderingPlugin));
    app.finish();
    app.cleanup();
    app.update(); // Start first render frame.
    app.update(); // Service main-thread tasks and wait for it.

    assert_eq!(
        rx.try_recv().expect("NonSendMarker system in Render did not execute"),
        thread::current().id(),
        "Render NonSendMarker system must run on the main app thread when main_thread_surface=true"
    );
}

fn real_window_and_surface_startup_smoke() {
    let app_thread_id = thread::current().id();
    let render_non_send_thread = Arc::new(Mutex::new(None));
    let render_non_send_out = Arc::clone(&render_non_send_thread);
    let adapter_out = Arc::new(Mutex::new(None::<String>));
    let adapter_sink = Arc::clone(&adapter_out);

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "OpenAllies macOS Smoke".into(),
                    resolution: (640, 480).into(),
                    ..default()
                }),
                ..default()
            })
            .set(single_compute_task_pool())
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
            .disable::<bevy::ui_widgets::TextInputPlugin>(),
    );

    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        configure_render_schedules_like_main(render_app, cfg!(target_os = "macos"));
        render_app.add_systems(Render, move |_: NonSendMarker, info: Option<Res<RenderAdapterInfo>>| {
            let mut slot = render_non_send_out.lock().unwrap();
            if slot.is_none() {
                *slot = Some(thread::current().id());
            }
            if let Some(info) = info {
                let mut a = adapter_sink.lock().unwrap();
                if a.is_none() {
                    *a = Some(format!("{} ({:?})", info.name, info.backend));
                }
            }
        });
    }

    let mut frames = 0u32;
    app.add_systems(Update, move |mut exit: MessageWriter<AppExit>| {
        frames += 1;
        if frames >= 5 {
            exit.write(AppExit::Success);
        }
    });

    app.run();

    let adapter = adapter_out.lock().unwrap().clone();
    println!("adapter={adapter:?}");
    let seen_thread = *render_non_send_thread.lock().unwrap();
    if cfg!(target_os = "macos") {
        assert_eq!(
            seen_thread,
            Some(app_thread_id),
            "on macOS, Render NonSendMarker systems must execute on the main app thread"
        );
    } else {
        assert!(seen_thread.is_some(), "Render NonSendMarker system never ran");
    }
    println!("real_window_and_surface_startup_smoke: OK ({} frames)", frames_label());
}

fn frames_label() -> &'static str {
    "5"
}
