//! Opt-in wall-clock timings. The clocks are independent of simulation speed,
//! pauses and Bevy's cap on virtual time. Spans on different workers overlap.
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
static ENABLED: AtomicBool = AtomicBool::new(false);
static COSTS: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];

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

pub fn install(app: &mut App) {
    let Some(path) = std::env::var_os("AA_FRAME_PROFILE") else { return };
    let Ok(file) = std::fs::File::create(&path) else {
        warn!("Unable to write frame profile {path:?}");
        return;
    };
    let mut out = BufWriter::with_capacity(64 * 1024, file);
    let _ = writeln!(out, "frame,page,click,elapsed_us,update_us,front_us,hud_us,draw_us,paint_us,map_us,input_us,sim_us,views_us,effects_us");
    ENABLED.store(true, Relaxed);
    let mut last = Instant::now();
    let first = std::sync::Arc::new(std::sync::OnceLock::new());
    let clock = first.clone();
    app.add_systems(First, move || {
        let epoch = clock.get_or_init(Instant::now);
        START.store(epoch.elapsed().as_micros() as u64, Relaxed);
    });
    let mut frame = 0u64;
    app.add_systems(Last, (move |front: Res<crate::ui::front::Front>, quit: Res<crate::ui::Quit>| {
        let now = Instant::now();
        let dt = now.duration_since(last).as_micros();
        last = now;
        let update = first.get().map_or(0, |epoch| epoch.elapsed().as_micros() as u64 - START.load(Relaxed));
        frame += 1;
        let click = if front.pointer.left_released { "up" } else if front.pointer.left_pressed { "down" } else { "" };
        let _ = write!(out, "{frame},{:?},{click},{dt},{update}", front.page);
        for c in &COSTS {
            let _ = write!(out, ",{}", c.swap(0, Relaxed));
        }
        let _ = writeln!(out);
        if quit.requested || frame.is_multiple_of(256) {
            let _ = out.flush();
        }
    }).before(crate::ui::quit));
}
static START: AtomicU64 = AtomicU64::new(0);
