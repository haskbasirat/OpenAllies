//! DynamicDoodad deferred updates (their Updatable at component +0xC, deferred
//! +18 on GWorld+1E8). Owner: core.
//!
//! Exact steps, proven against the original by research/phase8-doodad
//! (`disturbable_step`, `breakable_step`; `tests/doodad_native.rs`):
//!
//! - Disturbable 0x5902C0: 0x5901F0 scans the circle of `affect_radius` at the
//!   doodad for a moving thing (4CEDE0); only when one is found it runs its
//!   action list if its time has come (vf+0xC 0x590380 -> 0x42A590) and always
//!   takes a new time, `now + min + u * (max - min)`, one world draw (getter
//!   0x590323). Then it re-arms with `update_time` through 0x50ACC0.
//! - Breakable 0x58FA30: state 0 and 1 cancel its events (0x50B250), the others
//!   walk the topple and regrow states (no draw) and re-arm 0x50ACC0 with what
//!   is left of the state they stop in.
//!
//! The action lists and the topple are presentation: aa-play runs no doodad
//! effect in the simulation and tells the view with [`crate::books::Notice`].
//! Ground movers deliver their impulse on entry to a tile (0x4D6446).
//! Area impulses use a separate radius query. The oracle covers the
//! subsequent state machine.
use crate::data::{BreakableDef, DefId};
use crate::scheduler::{DEFERRED, Owner};
use crate::trace::{native_unit_f64, sites};
use crate::world::{ActorId, World};
use aa_numeric::math;
use aa_spatial::geometry::TileRect;
use glam::Vec2;

/// What one 0x5902C0 delivery does, from the words it reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisturbableOut {
    /// vf+0xC ran (the action list).
    pub acted: bool,
    /// Component +0x18 after the delivery.
    pub next: f32,
    /// The world draws taken (0 or 1).
    pub draws: u32,
    /// The 0x50ACC0 delay.
    pub rearm: f32,
}

/// 0x5902C0 with the scan's result as input. `draw` is called at most once.
/// `next` is component +0x18; `now` GWorld+E0. PC53: `fild`, `fmul` the
/// constant 0x3DF0000000100000, `fld max`, `fsub min`, `fmulp`, `fadd min`,
/// `fadd now`, `fstp` binary32. `fcomp` takes the action branch unless
/// `now < next` or a NaN.
pub fn disturbable_step(disturbed: bool, next: f32, now: f32, d: &crate::data::DisturbableDef, draw: impl FnOnce() -> u32) -> DisturbableOut {
    if !disturbed {
        return DisturbableOut { acted: false, next, draws: 0, rearm: d.update_time };
    }
    let acted = !(now < next || now.is_nan() || next.is_nan());
    let u = native_unit_f64(draw());
    let v = (f64::from(d.recharge_time_max) - f64::from(d.recharge_time_min)) * u;
    let v = v + f64::from(d.recharge_time_min);
    let v = v + f64::from(now);
    DisturbableOut { acted, next: v as f32, draws: 1, rearm: d.update_time }
}

/// The words of a Breakable's Updatable (component +0x18 state, +0x1C time,
/// +0x20 grow start, +0x2C scale).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BreakableWords {
    pub state: u32,
    pub time: f32,
    pub grow_start: f32,
    pub scale: f32,
    /// Direction of the impulse on the map, in ground coordinates.
    pub direction: [f32; 2],
}

impl BreakableWords {
    pub(crate) fn from_saved(w: [u32; 6]) -> Self {
        Self {
            state: w[0],
            time: f32::from_bits(w[1]),
            grow_start: f32::from_bits(w[2]),
            direction: [f32::from_bits(w[3]), f32::from_bits(w[4])],
            scale: f32::from_bits(w[5]),
        }
    }
}

/// Sparse rows of tree and fence contacts. Only permanent clearance removes
/// an entry. The broad-phase radius is an upper bound even after removal.
#[derive(Clone, Debug, Default)]
pub struct BreakableCells {
    bins: std::collections::BTreeMap<(i32, i32), Vec<(u32, DefId)>>,
    /// Only boundary-straddling objects need a removal range.
    multiple: std::collections::BTreeMap<usize, TileRect>,
    cell_size: f32,
    largest: f32,
}

impl BreakableCells {
    fn cell(&self, x: f32) -> i32 {
        (x / self.cell_size).floor() as i32
    }

    fn new(world: &World) -> Self {
        let mut index = Self { cell_size: world.map.cell_size, ..Self::default() };
        let grid = aa_spatial::collision::Grid {
            dimensions: [world.map.width as i32, world.map.height as i32],
            coordinate_shift: (world.map.cell_size as u32).trailing_zeros(),
            cell_size_bits: world.map.cell_size.to_bits(),
        };
        for &i in &world.books.scenery {
            let Some(p) = world.map.placed.get(i) else { continue };
            let Some(id) = world.data.find(&p.thing_id) else { continue };
            let d = world.data.def(id);
            if d.doodad.as_ref().and_then(|d| d.breakable).is_none() {
                continue;
            }
            index.largest = index.largest.max(d.soft_radius);
            // 0x5536B0 inserts each doodad into the +8 list of every tile
            // touched by its soft rectangle. Movers query just their own tile.
            let center = [index.cell(p.position[0]), index.cell(p.position[1])];
            let mut placement = crate::combat::soft_placement(d, Vec2::new(p.position[0], p.position[1]), p.yaw);
            placement.facing = [p.facing[0].to_bits(), p.facing[1].to_bits()];
            let rect = aa_spatial::geometry::tile_rectangle(&grid, &placement, aa_numeric::Precision::Double53)
                .unwrap_or(TileRect { min: center, max: center });
            if rect.min != center || rect.max != center {
                index.multiple.insert(i, rect);
            }
            for y in rect.min[1]..=rect.max[1] {
                for x in rect.min[0]..=rect.max[0] {
                    index.bins.entry((y, x)).or_default().push((i as u32, id));
                }
            }
        }
        index
    }

    pub(crate) fn remove(&mut self, placed: usize, pos: [f32; 3]) {
        let center = [self.cell(pos[0]), self.cell(pos[1])];
        let rect = self.multiple.remove(&placed).unwrap_or(TileRect { min: center, max: center });
        for y in rect.min[1]..=rect.max[1] {
            for x in rect.min[0]..=rect.max[0] {
                if let Some(entries) = self.bins.get_mut(&(y, x)) {
                    entries.retain(|&(i, _)| i as usize != placed);
                }
            }
        }
    }
}

/// A committed ground move (0x4EB879 -> 0x4D6350).
pub(crate) fn moved(world: &mut World, actor: ActorId, from: Vec2) {
    let a = &world.actors[actor as usize];
    let def = world.data.def(a.def);
    let impulse = def.collision_impulse;
    let center = a.pos.truncate();
    if impulse <= 0.0 || center == from || !a.alive || a.removed || def.flying {
        return;
    }
    entered_tile(world, from, center, impulse);
}

/// 0x4D6446..0x4D6488 walks the new tile's +8 list, head first. Each
/// dynamic doodad passes the actor and impulse to its components (0x4DC8A0).
/// The tree takes its fall direction from the actor's new position (0x5900C0).
fn entered_tile(world: &mut World, from: Vec2, center: Vec2, impulse: f32) {
    let Some((x, y)) = world.map.cell_of(center) else { return };
    if !impulse.is_finite() || impulse <= 0.0 || world.map.cell_of(from) == Some((x, y)) {
        return;
    }
    if world.books.breakable_cells.is_none() {
        world.books.breakable_cells = Some(BreakableCells::new(world));
    }
    let cells = world.books.breakable_cells.as_ref().unwrap();
    let Some(entries) = cells.bins.get(&(y as i32, x as i32)) else { return };
    let mut hits = Vec::new();
    for &(index, id) in entries.iter().rev() {
        let Some(d) = world.data.def(id).doodad.as_ref().and_then(|d| d.breakable) else { continue };
        if impulse < d.break_impulse {
            continue;
        }
        let p = &world.map.placed[index as usize];
        let delta = Vec2::new(p.position[0], p.position[1]) - center;
        let direction = delta.try_normalize().unwrap_or_else(|| (center - from).normalize_or_zero());
        hits.push((index, d, direction));
    }
    for (index, d, direction) in hits {
        start_break(world, index, d, direction);
    }
}

/// The area impulse delivered after the area query, even when the query
/// found no actors (aa_combat::execution::use_ability, phase 3).
pub fn impact(world: &mut World, center: Vec2, impulse: f32, radius: f32) {
    if !center.is_finite() || !radius.is_finite() || !impulse.is_finite() || radius <= 0.0 || impulse <= 0.0 {
        return;
    }
    if world.books.breakable_cells.is_none() {
        world.books.breakable_cells = Some(BreakableCells::new(world));
    }
    let cells = world.books.breakable_cells.as_ref().unwrap();
    let Some((&(first, _), _)) = cells.bins.first_key_value() else { return };
    let last = cells.bins.last_key_value().unwrap().0.0;
    let reach = radius + cells.largest;
    let mut hits = Vec::new();
    let left = cells.cell(center.x - reach);
    let right = cells.cell(center.x + reach);
    for y in first.max(cells.cell(center.y - reach))..=last.min(cells.cell(center.y + reach)) {
        for (&(_, x), entries) in cells.bins.range((y, left)..=(y, right)) {
            for &(index, id) in entries {
                let p = &world.map.placed[index as usize];
                let pos = Vec2::new(p.position[0], p.position[1]);
                // Process the radius query once per placement, as before.
                if cells.cell(pos.x) != x || cells.cell(pos.y) != y {
                    continue;
                }
                let def = world.data.def(id);
                let distance = radius + def.soft_radius;
                if (pos - center).length_squared() > distance * distance {
                    continue;
                }
                let Some(b) = def.doodad.as_ref().and_then(|d| d.breakable) else { continue };
                if impulse < b.break_impulse {
                    continue;
                }
                let direction = (pos - center).try_normalize().unwrap_or_else(|| Vec2::from(math::direction(p.yaw)));
                hits.push((index, b, direction));
            }
        }
    }
    for (index, definition, direction) in hits {
        start_break(world, index, definition, direction);
    }
}

fn start_break(world: &mut World, index: u32, d: BreakableDef, direction: Vec2) {
    // 0x58FF70 accepts upright and regrowing trees. On a second fall it
    // stores the current growth fraction (0x58FEE0) before changing state.
    let now = f32::from_bits(world.clock.begin.0);
    let scale = match world.books.doodad_breakable.get(&index) {
        Some(w) if w.state == 7 => growth(now, w.grow_start, d.regrow_grow_duration),
        Some(w) if w.state != 0 => return,
        _ => 1.0,
    };
    let owner = Owner::Doodad(index, 1);
    world.unschedule(owner);
    world.books.doodad_breakable.insert(index, BreakableWords {
        state: if d.toppled { 2 } else { 1 },
        time: now,
        grow_start: 0.0,
        scale,
        direction: direction.to_array(),
    });
    world.books.notices.push(crate::books::Notice::DoodadBroken { placed: index as usize });
    if d.toppled {
        world.schedule_after(DEFERRED, owner, 0, d.topple_duration);
    }
}

fn growth(now: f32, start: f32, duration: f32) -> f32 {
    if duration > 0.0 {
        ((f64::from(now) - f64::from(start)) / f64::from(duration)).clamp(0.0, 1.0) as f32
    } else {
        1.0
    }
}

/// Presentation of a breakable, relative to its original transform.
#[derive(Clone, Copy, Debug)]
pub struct BreakableVisual {
    pub direction: [f32; 2],
    pub angle: f32,
    pub scale: f32,
    pub sink: f32,
    pub trampled: bool,
}

pub fn visual(world: &World, index: u32) -> Option<BreakableVisual> {
    visual_at(world, index, 0.0)
}

/// Interpolate only presentation between simulation ticks. Angle is radians
/// from the vertical, and sink is a fraction of the object's original height.
pub fn visual_at(world: &World, index: u32, subtick: f32) -> Option<BreakableVisual> {
    use std::f32::consts::FRAC_PI_2;
    let w = world.books.doodad_breakable.get(&index)?;
    let p = world.map.placed.get(index as usize)?;
    let d = world.data.def(world.data.find(&p.thing_id)?).doodad.as_ref()?.breakable?;
    let now = f32::from_bits(world.clock.begin.0) + subtick.clamp(0.0, crate::DT);
    let progress = |start: f32, duration: f32| if duration > 0.0 { ((now - start) / duration).clamp(0.0, 1.0) } else { 1.0 };
    let scale = if d.regrow { w.scale } else { 1.0 };
    let mut v = BreakableVisual { direction: w.direction, angle: 0.0, scale, sink: 0.0, trampled: false };
    match w.state {
        1 => v.trampled = true,
        2 => v.angle = FRAC_PI_2 * progress(w.time, d.topple_duration).powi(2),
        3 => v.angle = FRAC_PI_2,
        4 => {
            let t = progress(w.time, d.bounce_duration);
            v.angle = FRAC_PI_2 * (1.0 - (d.bounce_percentage * 0.01) * 4.0 * t * (1.0 - t));
        }
        5 => {
            v.angle = FRAC_PI_2;
            v.sink = progress(w.time, d.regrow_sink_duration);
        }
        6 => v.scale = 0.0,
        7 => v.scale = growth(now, w.grow_start, d.regrow_grow_duration),
        _ => return None,
    }
    Some(v)
}

/// What one 0x58FA30 delivery does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BreakableOut {
    pub words: BreakableWords,
    /// 0x50B250: its events leave the queue.
    pub cancelled: bool,
    /// 0x42A590 ran on the topple action list (state 2 left).
    pub toppled: bool,
    /// The 0x50ACC0 delay, when it re-arms.
    pub rearm: Option<f32>,
}

/// 0x58FA30, PC53. `left` stays on the x87 stack (binary64 at PC53), stored and
/// reloaded as binary32 only around the 0x42A590 call of state 2. The loop walks
/// the states with what is left of the elapsed time, at most ten times (then
/// a delay of exactly 1), while the delay is exactly 0 (a NaN leaves it: `jnp`
/// after `fucompp`). State 4's "not yet" branch loads +0x1C, the topple
/// duration, not its own +0x20 (0x58FACF jumps to 0x58FAEF). Reaching state 0
/// from state 7 goes round once more and cancels. An unknown state runs the
/// loop out.
pub fn breakable_step(words: BreakableWords, now: f32, d: &crate::data::BreakableDef) -> BreakableOut {
    let mut w = words;
    let mut toppled = false;
    if w.state == 0 || w.state == 1 {
        return BreakableOut { words: w, cancelled: true, toppled, rearm: None };
    }
    let mut left = f64::from(now) - f64::from(w.time);
    let mut delay = 0.0f32;
    let remaining = |duration: f32, left: f64| (f64::from(duration) - left) as f32;
    let mut i = 0;
    loop {
        i += 1;
        if i > 10 {
            delay = 1.0;
            break;
        }
        match w.state {
            0 => return BreakableOut { words: w, cancelled: true, toppled, rearm: None },
            2 => {
                if left < f64::from(d.topple_duration) || left.is_nan() {
                    delay = remaining(d.topple_duration, left);
                } else {
                    left = f64::from((left - f64::from(d.topple_duration)) as f32);
                    w.state = 4;
                    w.time = now;
                    toppled = true;
                }
            }
            3 => {
                if !d.regrow {
                    return BreakableOut { words: w, cancelled: true, toppled, rearm: None };
                }
                w.state = 5;
                w.time = now;
            }
            4 => {
                if left < f64::from(d.bounce_duration) || left.is_nan() {
                    delay = remaining(d.topple_duration, left);
                } else {
                    left -= f64::from(d.bounce_duration);
                    w.state = 3;
                    w.time = now;
                }
            }
            5 => {
                if left < f64::from(d.regrow_sink_duration) || left.is_nan() {
                    delay = remaining(d.regrow_sink_duration, left);
                } else {
                    left -= f64::from(d.regrow_sink_duration);
                    w.state = 6;
                    w.time = now;
                }
            }
            6 => {
                if left < f64::from(d.regrow_dead_duration) || left.is_nan() {
                    delay = remaining(d.regrow_dead_duration, left);
                } else {
                    left -= f64::from(d.regrow_dead_duration);
                    w.state = 7;
                    w.time = now;
                    w.grow_start = (f64::from(now) - left) as f32;
                }
            }
            7 => {
                if left < f64::from(d.regrow_grow_duration) || left.is_nan() {
                    delay = remaining(d.regrow_grow_duration, left);
                } else {
                    left -= f64::from(d.regrow_grow_duration);
                    w.state = 0;
                    w.time = now;
                    w.scale = 1.0;
                }
            }
            _ => {}
        }
        if delay != 0.0 {
            break;
        }
    }
    let rearm = (w.state != 0).then_some(delay);
    BreakableOut { words: w, cancelled: false, toppled, rearm }
}

/// 0x5901F0 at `at` with `radius`: is a moving thing in the circle? The scan's
/// tile order and its marks do not matter: the first find ends it and no draw
/// depends on which it is. The per-thing test is 0x558450: `(vf+0 + radius)^2
/// >= dx^2 + dy^2`, `dx` stored binary32, the rest PC53 (`aa_spatial::
/// circle_actors`). Required flag 0x4000 is Thing `targetable`, cleared at death
/// (0x4D7960 -> 0x4EE8E0). Organizations are things in the tile lists too, with
/// their own 4CEDE0 (`crate::movement::org_moving`).
fn disturbed(world: &World, at: [f32; 2], radius: f32) -> bool {
    // 0x558280 only visits things listed on the query tiles. A long
    // vehicle's bounding circle can reach grass across a tile boundary
    // even though its oriented footprint occupies none of those tiles.
    let area = crate::combat::AbilityArea::new(world, at.into(), radius);
    let actor = |a: &crate::world::Actor| {
        if !a.alive || a.removed {
            return false;
        }
        let d = world.data.def(a.def);
        // Reject distant things before looking up books, mover state or
        // an organization's Mind. All predicates read this same snapshot.
        if !d.targetable || !area.contains(d, a.pos.truncate(), a.facing) {
            return false;
        }
        // 0x5583F8 -> 0x4EE700 + 0x4D04B0: hidden/off-map aircraft are unlisted.
        let listed = !world
            .books
            .actor(a.id)
            .is_some_and(|b| b.aircraft.as_ref().is_some_and(|x| x.hidden) || b.flight_mover.as_ref().is_some_and(|m| m.outside_map));
        listed && crate::movement::actor_moving(world, a.id)
    };
    let org = |o: &crate::world::Organization| {
        let d = world.data.def(o.def);
        o.alive && d.targetable && area.contains(d, o.anchor, o.heading) && crate::movement::org_moving(world, o.id)
    };
    world.actors.iter().any(actor) || world.orgs.iter().any(org)
}

/// The Disturbable delivery of `GameMap::placed[index]`.
pub fn disturbable(world: &mut World, index: u32) {
    let Some(p) = world.map.placed.get(index as usize) else { return };
    let at = [p.position[0], p.position[1]];
    let Some(d) = world.data.find(&p.thing_id).and_then(|d| world.data.def(d).doodad.as_ref()).and_then(|d| d.disturbable) else {
        return;
    };
    let scan = disturbed(world, at, d.affect_radius);
    let now = f32::from_bits(world.clock.begin.0);
    let next = world.books.doodad_next.get(&index).copied().unwrap_or(0.0);
    let mut drawn = None;
    if scan {
        drawn = Some(world.random_u32_at(sites::DISTURBABLE));
    }
    let out = disturbable_step(scan, next, now, &d, || drawn.unwrap_or(0));
    if scan {
        world.books.doodad_next.insert(index, out.next);
    }
    if out.acted && d.actions > 0 {
        world.books.notices.push(crate::books::Notice::DoodadDisturbed { placed: index as usize });
    }
    world.schedule_after(DEFERRED, Owner::Doodad(index, 0), 0, out.rearm);
}

/// The Breakable delivery of `GameMap::placed[index]`.
pub fn breakable(world: &mut World, index: u32) {
    let Some(p) = world.map.placed.get(index as usize) else { return };
    let Some(d) = world.data.find(&p.thing_id).and_then(|d| world.data.def(d).doodad.as_ref()).and_then(|d| d.breakable) else {
        return;
    };
    let words = world.books.doodad_breakable.get(&index).copied().or_else(|| p.breakable.map(BreakableWords::from_saved)).unwrap_or_default();
    let now = f32::from_bits(world.clock.begin.0);
    let out = breakable_step(words, now, &d);
    if out.words.state == 0 {
        world.books.doodad_breakable.remove(&index);
    } else {
        world.books.doodad_breakable.insert(index, out.words);
    }
    if out.cancelled {
        world.unschedule(Owner::Doodad(index, 1));
    } else if let Some(delay) = out.rearm {
        world.schedule_after(DEFERRED, Owner::Doodad(index, 1), 0, delay);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Def, DoodadDef, GameData};
    use crate::map::{GameMap, PlacedThing};
    use std::sync::Arc;

    fn trees(positions: &[[f32; 2]]) -> World {
        let mut data = GameData::default();
        data.by_id.insert("tree".into(), 0);
        data.defs.push(Def {
            id: "tree".into(),
            doodad: Some(DoodadDef {
                breakable: Some(BreakableDef {
                    break_impulse: 100., toppled: true, topple_duration: 1., bounce_duration: 0.75,
                    regrow: true, regrow_sink_duration: 4., regrow_dead_duration: 10., regrow_grow_duration: 30.,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        });
        let placed = positions.iter().enumerate().map(|(index, &[x, y])| {
            serde_json::from_value::<PlacedThing>(serde_json::json!({
                "thing_id":"tree", "position":[x,y,0.], "yaw":0., "scale":1.,
                "owner_slot":null, "serialized_id":index+1, "class_code":9
            })).unwrap()
        }).collect();
        let map = GameMap { width: 192, height: 192, cell_size: 2., placed, ..Default::default() };
        let mut world = World::empty(Arc::new(data), Arc::new(map), 7);
        world.books.scenery = (0..positions.len()).collect();
        world
    }

    fn advance(world: &mut World, ticks: u32) {
        for _ in 0..ticks {
            world.clock.advance_fragment();
            crate::scheduler::sync_clock(world);
            crate::scheduler::deferred(world);
        }
    }

    #[test]
    fn truck_enters_both_tree_tiles_before_the_recorded_view() {
        // Southern Europe film, terrain placements 672 and 677. Truck 2569
        // passes the pine 1.447 m off its centre line, outside its soft box.
        let mut world = trees(&[[355.21988, 147.37375], [352.31873, 149.69746], [350.3703, 152.67899]]);
        entered_tile(&mut world, Vec2::new(354.80096, 145.96455), Vec2::new(354.76904, 146.0854), 5000.);
        assert!(visual(&world, 0).is_some());
        assert!(visual(&world, 1).is_none());
        advance(&mut world, 2501 - 2476);
        entered_tile(&mut world, Vec2::new(354.00293, 148.9858), Vec2::new(353.971, 149.10664), 5000.);
        let pine = visual(&world, 1).unwrap();
        assert!(pine.direction[0] < -0.9 && pine.direction[1] > 0.);
        advance(&mut world, 2893 - 2501);
        let cedar = visual(&world, 0).unwrap().scale;
        let pine = visual(&world, 1).unwrap().scale;
        assert!((cedar - 0.34).abs() < 0.01, "{cedar}");
        assert!((pine - 0.29).abs() < 0.01, "{pine}");
        assert!(visual(&world, 2).is_none());
    }

    #[test]
    fn straddling_tree_is_listed_on_both_tiles_until_permanent_clearance() {
        let mut world = trees(&[[4.1, 3.]]);
        Arc::make_mut(&mut world.data).defs[0].soft_shape = [1, 0.2f32.to_bits(), 0, 0, 0, 0];
        let mut cells = BreakableCells::new(&world);
        assert_eq!(cells.bins[&(1, 1)], [(0, 0)]);
        assert_eq!(cells.bins[&(1, 2)], [(0, 0)]);
        cells.remove(0, world.map.placed[0].position);
        assert!(cells.bins.values().all(Vec::is_empty));
    }

    #[test]
    fn tile_contacts_skip_neighbors_and_retopple_at_the_current_scale() {
        let mut world = trees(&[[2.01, 3.9], [4.01, 2.1], [3.9, 3.9]]);
        let from = Vec2::new(4.01, 2.1);
        let to = Vec2::new(3.99, 2.1);
        entered_tile(&mut world, from, to, 99.);
        entered_tile(&mut world, to, Vec2::new(3., 3.), 5000.);
        assert!(world.books.doodad_breakable.is_empty());
        entered_tile(&mut world, from, to, 5000.);
        assert!(visual(&world, 1).is_none());
        assert!(visual(&world, 2).is_some());
        advance(&mut world, 16);
        let first = world.books.doodad_breakable[&0];
        entered_tile(&mut world, from, to, 5000.);
        assert_eq!(world.books.doodad_breakable[&0], first);
        advance(&mut world, 24 * 16);
        let scale = visual(&world, 0).unwrap().scale;
        assert!(scale > 0. && scale < 1.);
        entered_tile(&mut world, from, to, 5000.);
        assert_eq!(world.books.doodad_breakable[&0].state, 2);
        assert_eq!(visual(&world, 0).unwrap().scale, scale);
        assert!(visual(&world, 1).is_none());
    }
}
