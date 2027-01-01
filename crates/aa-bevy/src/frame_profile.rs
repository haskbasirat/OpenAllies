//! Opt-in wall-clock timings. The clocks are independent of simulation speed,
//! pauses and Bevy's cap on virtual time. Spans on different workers overlap.
//!
//! Besides the per-system spans, marker schedules between the main phases
//! record the wall time of PreUpdate (with state transitions and the fixed
//! loop), Update and PostUpdate, so time outside the spans can be attributed.
use bevy::app::MainScheduleOrder;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::prelude::*;
use std::io::{BufWriter, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

pub const FRONT: usize = 0;
pub const HUD: usize = 1;
pub const DRAW: usize = 2;
pub const PAINT: usize = 3;
pub const MAP: usize = 4;
pub const INPUT: usize = 5;
pub const SIM: usize = 6;
pub const VIEWS: usize = 7;
pub const EFFECTS: usize = 8;
pub const AUDIO: usize = 9;
pub const SELECTION: usize = 10;
pub const TRACKS: usize = 11;
pub const BANNERS: usize = 12;
pub const OBJECTIVES: usize = 13;
pub const NAMES: usize = 14;
pub const PORTRAIT: usize = 15;
pub const CAMERA: usize = 16;
pub const FOG: usize = 17;
pub const ZONE: usize = 18;
pub const WAYPOINTS: usize = 19;
pub const GROUND: usize = 20;
pub const TINTS: usize = 21;
pub const CURSOR: usize = 22;
pub const SCENERY: usize = 23;
const SPANS: usize = 24;
/// Column names after `update_us`, in `COSTS` order, then the phases.
const NAMES_CSV: &str = "front_us,hud_us,draw_us,paint_us,map_us,input_us,sim_us,views_us,effects_us,\
audio_us,selection_us,tracks_us,banners_us,objectives_us,names_us,portrait_us,camera_us,fog_us,zone_us,\
waypoints_us,ground_us,tints_us,cursor_us,scenery_us,pre_phase_us,update_phase_us,post_phase_us,\
pu_xform_us,pu_cam_us,pu_vis_us,pu_light_us,pu_tail_us,\
r_prep_us,r_queue_us,r_prep_res_us,r_batch_us,r_bind_grp_us,r_draw_us,r_total_us,\
gpu_frame_us,direct_draws,indirect_draws,indirect_commands,mdi_active,visible_instances,\
culled_instances,gpu_preprocess_mode,render_mode,effective_path,dots_resident,dots_dirty_uploads,\
r_record_us,r_submit_us,r_finish_present_us";

static ENABLED: AtomicBool = AtomicBool::new(false);
static COSTS: [AtomicU64; SPANS] = [const { AtomicU64::new(0) }; SPANS];
static START: AtomicU64 = AtomicU64::new(0);
/// Microseconds since the epoch at the start of Update, PostUpdate and Last.
static MARKS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// PostUpdate sub-phase timestamps: [after_xform, after_cam, after_vis, after_light].
static PU_MARKS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Render-thread sub-phase timestamps and durations (us).
static R_MARKS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
static GRAPH_MARKS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static GRAPH_DURS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static R_DURS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];

pub struct Span(usize, Instant);

#[inline]
pub fn span(index: usize) -> Option<Span> {
    ENABLED.load(Relaxed).then(|| Span(index, Instant::now()))
}

impl Drop for Span {
    fn drop(&mut self) {
        COSTS[self.0].fetch_add(self.1.elapsed().as_micros() as u64, Relaxed);
    }
}

#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct MarkUpdate;
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct MarkPostUpdate;
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct MarkLast;

pub fn install(app: &mut App) {
    // Also honor --perf <file> / AA_PERF_LOG for per-subsystem tick JSONL logging.
    if let Some(perf_path) = parse_perf_cli_arg(std::env::args().skip(1)) {
        if let Err(e) = aa_play::perf_trace::enable_path(&perf_path) {
            warn!("Unable to enable perf log {perf_path:?}: {e}");
        }
    } else if let Err(e) = aa_play::perf_trace::enable_from_env() {
        warn!("Unable to enable perf log from AA_PERF_LOG: {e}");
    }
    let csv_path = std::env::var_os("AA_FRAME_PROFILE");
    let perf_active = aa_play::perf_trace::is_enabled();
    if csv_path.is_none() && !perf_active {
        return;
    }
    let mut csv_out = csv_path.and_then(|path| match std::fs::File::create(&path) {
        Ok(file) => {
            let mut w = BufWriter::with_capacity(64 * 1024, file);
            let _ = writeln!(w, "frame,page,click,elapsed_us,update_us,{NAMES_CSV}");
            Some(w)
        }
        Err(_) => {
            warn!("Unable to write frame profile {path:?}");
            None
        }
    });
    ENABLED.store(true, Relaxed);
    let mut last = Instant::now();
    let first = std::sync::Arc::new(std::sync::OnceLock::<Instant>::new());
    let clock = first.clone();
    app.add_systems(First, move || {
        let epoch = clock.get_or_init(Instant::now);
        START.store(epoch.elapsed().as_micros() as u64, Relaxed);
    });
    for (i, label) in [MarkUpdate.intern(), MarkPostUpdate.intern(), MarkLast.intern()].into_iter().enumerate() {
        let clock = first.clone();
        app.init_schedule(label);
        app.add_systems(label, move || {
            if let Some(epoch) = clock.get() {
                MARKS[i].store(epoch.elapsed().as_micros() as u64, Relaxed);
            }
        });
    }
    {
        let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
        order.insert_after(RunFixedMainLoop, MarkUpdate);
        order.insert_after(Update, MarkPostUpdate);
        order.insert_after(PostUpdate, MarkLast);
    }
    // PostUpdate sub-phase marks.
    {
        let c0 = first.clone();
        let c1 = first.clone();
        let c2 = first.clone();
        let c3 = first.clone();
        app.add_systems(
            PostUpdate,
            (
                (move || { if let Some(e) = c0.get() { PU_MARKS[0].store(e.elapsed().as_micros() as u64, Relaxed); } })
                    .after(bevy::transform::TransformSystems::Propagate)
                    .before(bevy::camera::CameraUpdateSystems),
                (move || { if let Some(e) = c1.get() { PU_MARKS[1].store(e.elapsed().as_micros() as u64, Relaxed); } })
                    .after(bevy::camera::CameraUpdateSystems)
                    .before(bevy::camera::visibility::VisibilitySystems::CheckVisibility),
                (move || { if let Some(e) = c2.get() { PU_MARKS[2].store(e.elapsed().as_micros() as u64, Relaxed); } })
                    .after(bevy::camera::visibility::VisibilitySystems::CheckVisibility)
                    .before(bevy::light::SimulationLightSystems::CheckLightVisibility),
                (move || { if let Some(e) = c3.get() { PU_MARKS[3].store(e.elapsed().as_micros() as u64, Relaxed); } })
                    .after(bevy::light::SimulationLightSystems::CheckLightVisibility)
                    .after(bevy::camera::visibility::VisibilitySystems::MarkNewlyHiddenEntitiesInvisible),
            ),
        );
    }
    // RenderApp sub-phase timings on the render thread.
    if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
        use bevy::render::{Render, RenderSystems};
        use bevy::render::renderer::{RenderGraph, RenderGraphSystems};
        // Split the CPU render span at queue submission. These are wall
        // times on the render thread, separate from device timestamps.
        let before = first.clone();
        let after = first.clone();
        render_app.add_systems(RenderGraph, (
            (move || {
                if let Some(t) = before.get() {
                    GRAPH_MARKS[0].store(t.elapsed().as_micros() as u64, Relaxed);
                }
            }).after(RenderGraphSystems::Render).before(RenderGraphSystems::Submit),
            (move || {
                if let Some(t) = after.get() {
                    GRAPH_MARKS[1].store(t.elapsed().as_micros() as u64, Relaxed);
                }
            }).after(RenderGraphSystems::Submit).before(RenderGraphSystems::Finish),
        ));
        let c0 = first.clone();
        let c1 = first.clone();
        let c2 = first.clone();
        let c3 = first.clone();
        let c4 = first.clone();
        let c5 = first.clone();
        let c6 = first.clone();
        let c7 = first.clone();
        render_app.add_systems(First, move || {
            if let Some(e) = c0.get() {
                R_MARKS[0].store(e.elapsed().as_micros() as u64, Relaxed);
            }
        });
        render_app.add_systems(
            Render,
            (
                (move || { if let Some(e) = c1.get() { R_MARKS[1].store(e.elapsed().as_micros() as u64, Relaxed); } })
                    .after(RenderSystems::PrepareViews)
                    .before(RenderSystems::Queue),
                (move || { if let Some(e) = c2.get() { R_MARKS[2].store(e.elapsed().as_micros() as u64, Relaxed); } })
                    .after(RenderSystems::PhaseSort)
                    .before(RenderSystems::Prepare),
                (move || { if let Some(e) = c3.get() { R_MARKS[3].store(e.elapsed().as_micros() as u64, Relaxed); } })
                    .after(RenderSystems::PrepareResources)
                    .before(RenderSystems::PrepareResourcesBatchPhases),
                (move || { if let Some(e) = c4.get() { R_MARKS[4].store(e.elapsed().as_micros() as u64, Relaxed); } })
                    .after(RenderSystems::PrepareResourcesFlush)
                    .before(RenderSystems::PrepareBindGroups),
                (move || { if let Some(e) = c5.get() { R_MARKS[5].store(e.elapsed().as_micros() as u64, Relaxed); } })
                    .after(RenderSystems::PrepareBindGroups)
                    .before(RenderSystems::Render),
                (move || { if let Some(e) = c6.get() { R_MARKS[6].store(e.elapsed().as_micros() as u64, Relaxed); } })
                    .after(RenderSystems::Render)
                    .before(RenderSystems::Cleanup),
                (move || {
                    if let Some(e) = c7.get() {
                        let t7 = e.elapsed().as_micros() as u64;
                        R_MARKS[7].store(t7, Relaxed);
                        let t0 = R_MARKS[0].load(Relaxed);
                        let t1 = R_MARKS[1].load(Relaxed);
                        let t2 = R_MARKS[2].load(Relaxed);
                        let t3 = R_MARKS[3].load(Relaxed);
                        let t4 = R_MARKS[4].load(Relaxed);
                        let t5 = R_MARKS[5].load(Relaxed);
                        let t6 = R_MARKS[6].load(Relaxed);
                        R_DURS[0].store(t1.saturating_sub(t0), Relaxed);
                        R_DURS[1].store(t2.saturating_sub(t1), Relaxed);
                        R_DURS[2].store(t3.saturating_sub(t2), Relaxed);
                        R_DURS[3].store(t4.saturating_sub(t3), Relaxed);
                        R_DURS[4].store(t5.saturating_sub(t4), Relaxed);
                        R_DURS[5].store(t6.saturating_sub(t5), Relaxed);
                        R_DURS[6].store(t7.saturating_sub(t0), Relaxed);
                        let a = GRAPH_MARKS[0].load(Relaxed).clamp(t5, t6.max(t5));
                        let b = GRAPH_MARKS[1].load(Relaxed).clamp(a, t6.max(a));
                        GRAPH_DURS[0].store(a - t5, Relaxed);
                        GRAPH_DURS[1].store(b - a, Relaxed);
                        GRAPH_DURS[2].store(t6.saturating_sub(b), Relaxed);
                    }
                })
                    .after(RenderSystems::PostCleanup),
            ),
        );
    }
    let mut frame = 0u64;
    let trace_motion = std::env::var_os("AA_TRACE_MOTION").is_some();
    app.add_systems(Last, (move |front: Res<crate::ui::front::Front>, quit: Res<crate::ui::Quit>,
                                 clock: Option<Res<crate::session::PresentationClock>>,
                                 watched: Option<Res<crate::battle_view::PendingActors>>,
                                 roots: Option<Res<crate::battle_view::ActorEntityMap>>,
                                 poses: Query<&Transform, With<crate::battle_view::ActorView>>,
                                 cameras: Query<&crate::camera::NativeCamera>| {
        let now = Instant::now();
        let dt = now.duration_since(last).as_micros();
        last = now;
        let start = START.load(Relaxed);
        let now_us = first.get().map_or(0, |epoch| epoch.elapsed().as_micros() as u64);
        let update = now_us.saturating_sub(start);
        frame += 1;
        let click = if clock.as_deref().is_some_and(|c| c.presented_this_frame) { "" }
            else if front.pointer.left_released { "up" } else if front.pointer.left_pressed { "down" } else { "" };
        if let Some(out) = csv_out.as_mut() {
            let _ = write!(out, "{frame},{:?},{click},{dt},{update}", front.page);
            for c in &COSTS {
                let _ = write!(out, ",{}", c.swap(0, Relaxed));
            }
            let [u, p, l] = [&MARKS[0], &MARKS[1], &MARKS[2]].map(|m| m.load(Relaxed));
            let [px, pc, pv, pl] = [&PU_MARKS[0], &PU_MARKS[1], &PU_MARKS[2], &PU_MARKS[3]].map(|m| m.load(Relaxed));
            let [r0, r1, r2, r3, r4, r5, r6] = [
                R_DURS[0].load(Relaxed),
                R_DURS[1].load(Relaxed),
                R_DURS[2].load(Relaxed),
                R_DURS[3].load(Relaxed),
                R_DURS[4].load(Relaxed),
                R_DURS[5].load(Relaxed),
                R_DURS[6].load(Relaxed),
            ];
            let gpu = crate::gpu_stats::snapshot();
            let _ = writeln!(
                out,
                ",{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                u.saturating_sub(start),
                p.saturating_sub(u),
                l.saturating_sub(p),
                px.saturating_sub(p),
                pc.saturating_sub(px),
                pv.saturating_sub(pc),
                pl.saturating_sub(pv),
                l.saturating_sub(pl),
                r0,
                r1,
                r2,
                r3,
                r4,
                r5,
                r6,
                gpu.gpu_frame_us,
                gpu.direct_draws,
                gpu.indirect_draws,
                gpu.indirect_commands,
                gpu.mdi_active,
                gpu.visible_instances,
                gpu.culled_instances,
                gpu.gpu_preprocess_mode,
                gpu.render_mode,
                gpu.effective_path,
                gpu.dots_resident,
                gpu.dots_dirty_uploads,
                GRAPH_DURS[0].load(Relaxed),
                GRAPH_DURS[1].load(Relaxed),
                GRAPH_DURS[2].load(Relaxed),
            );
            if quit.requested || frame.is_multiple_of(256) {
                let _ = out.flush();
            }
        } else {
            for c in &COSTS {
                c.store(0, Relaxed);
            }
        }
        if aa_play::perf_trace::is_enabled() {
            if trace_motion && let (Some(watched), Some(roots)) = (watched.as_deref(), roots.as_deref()) {
                let points: Vec<_> = watched.watched.iter().filter_map(|&id| {
                    let root = (*roots.0.get(id as usize)?)?;
                    let pos = poses.get(root).ok()?.translation;
                    Some((id, pos.x, pos.z))
                }).take(32).collect();
                if !points.is_empty() {
                    let sample = serde_json::json!({ "kind":"drawn_units", "frame":frame, "points":points });
                    aa_play::perf_trace::write_extra_json_line(&sample.to_string());
                }
            }
            let line = serde_json::json!({
                "kind": "frame",
                "frame": frame,
                "page": format!("{:?}", front.page),
                "frame_us": dt as u64,
                "camera_target": cameras.single().ok().map(|cam| cam.target.to_array()),
                "pan_active": cameras.single().is_ok_and(|cam| cam.pan_active()),
                "between_updates": clock.as_deref().is_some_and(|c| c.presented_this_frame),
                "alpha": clock.as_deref().map(|c| c.alpha),
                "motion_tick": clock.as_deref().map(|c| c.motion.tick),
                "motion_position": clock.as_deref().map(|c| c.motion.displayed_tick()),
                "motion_alpha": clock.as_deref().and_then(|c| c.motion_fraction()),
                "preview_units": clock.as_deref().and_then(|c| c.frame.as_ref()).map(|f| f.len()),
                "update_us": update,
            });
            aa_play::perf_trace::write_extra_json_line(&line.to_string());
            if quit.requested {
                aa_play::perf_trace::flush();
            }
        }
    }).before(crate::ui::quit));
}

/// Extract `--perf <file>` or `--perf=<file>` from CLI arguments.
pub fn parse_perf_cli_arg<I: IntoIterator<Item = String>>(args: I) -> Option<std::path::PathBuf> {
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--perf" {
            return iter.next().map(std::path::PathBuf::from);
        }
        if let Some(rest) = arg.strip_prefix("--perf=")
            && !rest.is_empty()
        {
            return Some(std::path::PathBuf::from(rest));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_perf_cli_flag_forms() {
        assert_eq!(
            parse_perf_cli_arg(["--perf", "out/tick_perf.jsonl"].into_iter().map(String::from)),
            Some(std::path::PathBuf::from("out/tick_perf.jsonl"))
        );
        assert_eq!(
            parse_perf_cli_arg(["--perf=perf.jsonl"].into_iter().map(String::from)),
            Some(std::path::PathBuf::from("perf.jsonl"))
        );
        assert_eq!(parse_perf_cli_arg(["--other"].into_iter().map(String::from)), None);
    }
}
