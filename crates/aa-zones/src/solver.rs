//! ZoneSolver (`.\Source\Sim\Solver\ZoneSolver.cpp`): tile coverage of a zone.
//!
//! Entry points: `0x540860` (add/move, `this` = GWorld+0x248 ZoneSolver,
//! vtable `0xA36954`), `0x540590` (remove, `this` = GWorld+0x244 flood solver,
//! vtable `0xA36048`), `0x5406D0` (reveal-mask change of a type-1 zone,
//! called by the detection component `0x56EFC0`).
//!
//! Fast circle builder (zones whose virtual `+8` is true, i.e. types 1, 2, 6,
//! when SVar `ZoneBuilderFastDetectionZones` is set): a stack object
//! `{moved +0, old centre +4/+8, new centre +0xC/+0x10, old r^2 +0x14,
//! new r^2 +0x18, map +0x1C, zone +0x20, kingdom +0x24, set +0x28}` filled by
//! `0x540020` / `0x5401A0` and a midpoint circle rasteriser `0x53F730` that
//! calls a span callback (`0x53FD30` add, `0x53FDE0` remove, `0x53FF00`
//! reveal/hide). Coverage is "tile centre within the (adjusted) radius":
//! `0x53F650` (old circle) / `0x53F6C0` (new circle).
//!
//! Native quirk kept: span callbacks clip the end column to `width - 1`
//! exclusively, so the last map column never receives a fast-built zone.
//!
//! The other zone types use the flood-fill solvers (`0x5402E0` with functor
//! `0xA36910`, `0x4F4050` with `0xA368C0`); see
//! [`crate::flood`].
use crate::fpu;
use crate::query::{kingdom_indices, tile_has_zone};
use crate::tile::{ZoneMap, ZoneWorld, hide, reveal};
use crate::flood;
use crate::zone::{Zone, ZoneObjectWorld, on_tile_added, on_tile_removed};
use crate::{Error, Result};
use aa_numeric::{Binary, Precision};

/// Span callback selected by the builder (`0x53FF90`, `0x53FFC0`, `0x53FFF0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Span {
    Add,
    Remove,
    Fog,
}

/// One circle of the fast builder: its stored binary32 centre and r^2, in
/// the Binary model or (PC53) as exact binary64 values ([`fpu::pc53`]).
#[derive(Clone, Debug)]
pub enum Circle {
    Exact { centre: [Binary; 2], r2: Binary },
    /// `half` is the register `tile * 0.5` of `0x53F650`/`0x53F6C0`.
    Pc53 { centre: [f64; 2], r2: f64, half: f64 },
}

/// The fast builder's stack object.
struct Builder {
    moved: bool,
    old: Circle,
    new: Circle,
    kingdom: u32,
    set: bool,
}

/// `0x53FE90(r)`: unless `r == -1`, raise the radius so that its remainder
/// modulo the integer tile size `q` is at least `q / 4`:
/// `c = fmod(r, q); c < q/4 ? (q/4 - c) + r : r` (register result at PC).
pub fn adjust_radius(map: &ZoneMap, r_bits: u32, p: Precision) -> Result<Binary> {
    let r = fpu::load(r_bits)?;
    if r_bits == fpu::MINUS_ONE_BITS || fpu::equal(&r, &fpu::load(fpu::MINUS_ONE_BITS)?) {
        return Ok(r);
    }
    let t = fpu::ftol(&fpu::load(map.geometry.tile_size_bits)?)?;
    let q32 = fpu::f32_store(&Binary::from_i32(t))?;
    let q = fpu::load(q32)?;
    let a32 = fpu::f32_store(&fpu::mul(&Binary::from_i32(t), &fpu::load(fpu::QUARTER_BITS)?, p)?)?;
    let a = fpu::load(a32)?;
    let c = fpu::fmod(&r, &q)?;
    if fpu::less(&c, &a) {
        fpu::add(&fpu::sub(&a, &c, p)?, &r, p)
    } else {
        Ok(r)
    }
}

/// [`adjust_radius`] at PC53 in binary64 (`None`: take the Binary model).
pub fn adjust_radius_pc53(map: &ZoneMap, r_bits: u32) -> Option<f64> {
    use fpu::pc53;
    let r = pc53::load(r_bits)?;
    if r_bits == fpu::MINUS_ONE_BITS || r == -1.0 {
        return Some(r);
    }
    let t = pc53::ftol(pc53::load(map.geometry.tile_size_bits)?)?;
    let q = pc53::load(pc53::store(pc53::int(t))?)?;
    let a = pc53::load(pc53::store(pc53::mul(pc53::int(t), pc53::load(fpu::QUARTER_BITS)?)?)?)?;
    let c = pc53::fmod(r, q)?;
    if c < a { pc53::add(pc53::sub(a, c)?, r) } else { Some(r) }
}

/// `0x53F650` (old circle, `moved` builders) / `0x53F6C0` (new circle):
/// squared distance from the tile centre, x term in registers, y centre
/// stored as binary32, compared with the stored binary32 r^2 (`<=`).
pub fn in_circle(map: &ZoneMap, c: &Circle, x: i32, y: i32, p: Precision) -> Result<bool> {
    let g = &map.geometry;
    match c {
        Circle::Exact { centre, r2 } => {
            let half = fpu::half_tile(g.tile_size_bits, p)?;
            let tx = fpu::cell_center(x, g.shift, &half, p)?;
            let ty32 = fpu::f32_store(&fpu::cell_center(y, g.shift, &half, p)?)?;
            let dx = fpu::sub(&centre[0], &tx, p)?;
            let dy = fpu::sub(&centre[1], &fpu::load(ty32)?, p)?;
            let d2 = fpu::add(&fpu::mul(&dy, &dy, p)?, &fpu::mul(&dx, &dx, p)?, p)?;
            Ok(!fpu::less(r2, &d2))
        }
        // The operands are binary32 values (the centre, r^2, tile * 0.5) and
        // fild integers, so every intermediate is a non-zero multiple of at
        // least 2^-150 below 2^133 or zero: inside the binary64 normal range
        // (see fpu::pc53), no fallback needed.
        Circle::Pc53 { centre, r2, half } => {
            let tx = f64::from(x.wrapping_shl(g.shift)) + half;
            let ty32 = f64::from((f64::from(y.wrapping_shl(g.shift)) + half) as f32);
            let dx = centre[0] - tx;
            let dy = centre[1] - ty32;
            let d2 = dy * dy + dx * dx;
            Ok(!(*r2 < d2))
        }
    }
}

fn centre(map: &ZoneMap, x: i32, y: i32, p: Precision) -> Result<[Binary; 2]> {
    let g = &map.geometry;
    let half32 = fpu::f32_store(&fpu::half_tile(g.tile_size_bits, p)?)?;
    let half = fpu::load(half32)?;
    let cx = fpu::f32_store(&fpu::cell_center(x, g.shift, &half, p)?)?;
    let cy = fpu::f32_store(&fpu::cell_center(y, g.shift, &half, p)?)?;
    Ok([fpu::load(cx)?, fpu::load(cy)?])
}

fn centre_pc53(map: &ZoneMap, x: i32, y: i32) -> Option<[f64; 2]> {
    use fpu::pc53;
    let g = &map.geometry;
    let half = pc53::load(pc53::store(pc53::half_tile(g.tile_size_bits)?)?)?;
    let cx = pc53::store(pc53::cell_center(x, g.shift, half)?)?;
    let cy = pc53::store(pc53::cell_center(y, g.shift, half)?)?;
    Some([pc53::load(cx)?, pc53::load(cy)?])
}

/// The binary32 bits of a PC53 circle value (for tests and reports).
pub fn circle_bits(c: &Circle) -> Result<([u32; 2], u32)> {
    Ok(match c {
        Circle::Exact { centre, r2 } => ([fpu::f32_store(&centre[0])?, fpu::f32_store(&centre[1])?], fpu::f32_store(r2)?),
        Circle::Pc53 { centre, r2, .. } => ([(centre[0] as f32).to_bits(), (centre[1] as f32).to_bits()], (*r2 as f32).to_bits()),
    })
}

/// `0x53F730(cx, cy, r_tiles, callback)`: midpoint circle spans
/// `(x, y, width)` in native order (pairs of rows `cy + dy`, `cy - dy` from
/// the outermost row inwards, then the centre row).
pub fn circle_spans(cx: i32, cy: i32, r_tiles_bits: u32, p: Precision) -> Result<Vec<(i32, i32, i32)>> {
    let mut out = Vec::new();
    visit_circle(cx, cy, r_tiles_bits, p, |row| {
        out.push(row);
        Ok(())
    })?;
    Ok(out)
}

/// Consume rows in builder order. A moving sight zone makes two passes
/// per cell crossing, neither of which needs to retain its rows.
fn visit_circle(
    cx: i32,
    cy: i32,
    r_tiles_bits: u32,
    p: Precision,
    visit: impl FnMut((i32, i32, i32)) -> Result<()>,
) -> Result<()> {
    let fast = (p == Precision::Double53)
        .then(|| {
            let r = fpu::pc53::load(r_tiles_bits)?;
            Some((fpu::pc53::ftol(r)?, fpu::pc53::ftol(fpu::pc53::mul(r, r)?)?))
        })
        .flatten();
    let (rad, rr) = match fast {
        Some(v) => v,
        None => {
            let r = fpu::load(r_tiles_bits)?;
            (fpu::ftol(&r)?, fpu::ftol(&fpu::mul(&r, &r, p)?)?)
        }
    };
    visit_spans(cx, cy, rad, rr, visit)
}

/// [`circle_spans`] in the Binary model.
pub fn circle_spans_exact(cx: i32, cy: i32, r_tiles_bits: u32, p: Precision) -> Result<Vec<(i32, i32, i32)>> {
    let r = fpu::load(r_tiles_bits)?;
    let (rad, rr) = (fpu::ftol(&r)?, fpu::ftol(&fpu::mul(&r, &r, p)?)?);
    let mut out = Vec::new();
    visit_spans(cx, cy, rad, rr, |row| {
        out.push(row);
        Ok(())
    })?;
    Ok(out)
}

fn visit_spans(cx: i32, cy: i32, rad: i32, rr: i32, mut visit: impl FnMut((i32, i32, i32)) -> Result<()>) -> Result<()> {
    let neg = rad.wrapping_neg();
    let mut err = neg.wrapping_mul(neg).wrapping_sub(1);
    let mut dx: i32 = 0;
    let mut dy = neg;
    if neg < 0 {
        loop {
            loop {
                let next = err.wrapping_sub(dx.wrapping_mul(2)).wrapping_add(1);
                if next > rr {
                    break;
                }
                err = next;
                dx = dx.wrapping_sub(1);
            }
            let w = 1i32.wrapping_sub(dx.wrapping_mul(2));
            visit((cx.wrapping_add(dx), cy.wrapping_add(dy), w))?;
            visit((cx.wrapping_add(dx), cy.wrapping_sub(dy), w))?;
            err = err.wrapping_add(dy.wrapping_mul(2)).wrapping_add(1);
            dy = dy.wrapping_add(1);
            if dy >= 0 {
                break;
            }
        }
    }
    visit((cx.wrapping_add(neg), cy.wrapping_add(dy), 1i32.wrapping_sub(neg.wrapping_mul(2))))
}

/// The Y term of the PC53 distance test is constant across a horizontal
/// span. Keep the same binary32 store, squaring order and inclusive edge.
#[derive(Clone, Copy)]
struct CircleRow {
    cx: f64,
    half: f64,
    dy2: f64,
    r2: f64,
}

impl CircleRow {
    #[inline]
    fn new(circle: &Circle, y: i32, shift: u32) -> Option<Self> {
        let Circle::Pc53 { centre, half, r2 } = *circle else { return None };
        let ty32 = f64::from((f64::from(y.wrapping_shl(shift)) + half) as f32);
        let dy = centre[1] - ty32;
        Some(Self { cx: centre[0], half, dy2: dy * dy, r2 })
    }

    #[inline]
    fn contains(self, shifted_x: f64) -> bool {
        let dx = self.cx - (shifted_x + self.half);
        !(self.r2 < self.dy2 + dx * dx)
    }

    /// Columns outside this circle, in increasing order. Before the first
    /// signed shift overflow, x centres are monotone. The same rounded
    /// distance predicate therefore covers one contiguous interval. Find
    /// both edges without a sqrt or rounding-sensitive radius inversion.
    #[inline]
    fn outside(self, start: i32, end: i32, shift: u32) -> Option<[std::ops::Range<i32>; 2]> {
        if start < 0 || start >= end || end - 1 > (i32::MAX >> (shift & 31)) {
            return None;
        }
        let inside = |x: i32| self.contains(f64::from(x.wrapping_shl(shift)));
        let mut left = start;
        while left < end && !inside(left) {
            left += 1;
        }
        let mut right = end;
        while right > left && !inside(right - 1) {
            right -= 1;
        }
        Some([start..left, right..end])
    }
}

fn span<W: ZoneWorld + ?Sized>(
    map: &mut ZoneMap,
    w: &mut W,
    b: &Builder,
    zone: &mut Zone,
    kind: Span,
    (x0, y, width): (i32, i32, i32),
    p: Precision,
) -> Result<()> {
    if y < 0 || y >= map.geometry.height {
        return Ok(());
    }
    let mut end = x0.wrapping_add(width);
    let mut x = x0.max(0);
    let last = map.geometry.width.wrapping_sub(1);
    if last < end {
        end = last;
    }
    let shift = map.geometry.shift;
    let old = CircleRow::new(&b.old, y, shift);
    let new = CircleRow::new(&b.new, y, shift);
    // Incremental sight moves normally change just the rim. The add
    // pass excludes the old circle, the remove pass excludes the new one.
    // A release (radius -1) never excludes anything during removal.
    if b.moved && kind != Span::Fog && zone.radius_bits != fpu::MINUS_ONE_BITS
        && end.saturating_sub(x) >= 8
        && let (Some(old), Some(new)) = (old, new)
    {
        let (include, exclude) = if kind == Span::Add { (new, old) } else { (old, new) };
        if let Some(ranges) = exclude.outside(x, end, shift) {
            for range in ranges {
                for col in range {
                    if include.contains(f64::from(col.wrapping_shl(shift))) {
                        let t = map.index(col, y).ok_or(Error::TileOutside(i64::from(col)))?;
                        if kind == Span::Add {
                            tile_add(map, w, zone, t)?;
                        } else {
                            tile_remove(map, w, zone, t)?;
                        }
                    }
                }
            }
            return Ok(());
        }
    }
    while x < end {
        let t = map.index(x, y).ok_or(Error::TileOutside(i64::from(x)))?;
        let shifted_x = f64::from(x.wrapping_shl(shift));
        let inside = |row: Option<CircleRow>, c: &Circle| match row {
            Some(row) => Ok(row.contains(shifted_x)),
            None => in_circle(map, c, x, y, p),
        };
        match kind {
            Span::Add => {
                let skip = b.moved && inside(old, &b.old)?;
                if !skip && inside(new, &b.new)? {
                    tile_add(map, w, zone, t)?;
                }
            }
            Span::Remove => {
                if b.moved && inside(old, &b.old)? {
                    let gone = zone.radius_bits == fpu::MINUS_ONE_BITS || !inside(new, &b.new)?;
                    if gone {
                        tile_remove(map, w, zone, t)?;
                    }
                }
            }
            Span::Fog => {
                if inside(new, &b.new)? {
                    if b.set {
                        reveal(map, w, t, b.kingdom, false, true)?;
                    } else {
                        hide(map, w, t, b.kingdom)?;
                    }
                }
            }
        }
        x += 1;
    }
    Ok(())
}

/// `0x54FA10(zone, zone.flags)` on tile `t`, then zone virtual `+0x14`.
pub fn tile_add<W: ZoneWorld + ?Sized>(map: &mut ZoneMap, w: &mut W, zone: &Zone, t: usize) -> Result<()> {
    let slot = &mut map.tiles.get_mut(t).ok_or(Error::TileOutside(t as i64))?.set;
    map.pool.tile_add(slot, zone.actor, zone.flags)?;
    on_tile_added(map, w, zone, t, zone.flags)
}

/// `0x54FA80(zone)` on tile `t` (XOR of the zone's flags), then zone virtual
/// `+0x10`.
pub fn tile_remove<W: ZoneWorld + ?Sized>(map: &mut ZoneMap, w: &mut W, zone: &Zone, t: usize) -> Result<()> {
    let slot = &mut map.tiles.get_mut(t).ok_or(Error::TileOutside(t as i64))?.set;
    map.pool.tile_remove(slot, zone.actor, zone.flags)?;
    on_tile_removed(map, w, zone, t)
}

/// The values `0x540020` computes before rasterising.
#[derive(Clone, Debug)]
pub struct MovePlan {
    pub old: Circle,
    pub new: Circle,
    /// Binary32 new / old radius in tiles (`0x53F730` argument).
    pub rn_tiles: u32,
    pub ro_tiles: u32,
    /// `-1 < adjusted new radius` (the add pass runs).
    pub add: bool,
}

/// [`MovePlan`] in the Binary model.
#[allow(clippy::too_many_arguments)]
pub fn move_plan(map: &ZoneMap, old_x: i32, old_y: i32, old_r: u32, x: i32, y: i32, radius_bits: u32, p: Precision) -> Result<MovePlan> {
    let rn32 = fpu::f32_store(&adjust_radius(map, radius_bits, p)?)?;
    let ro = adjust_radius(map, old_r, p)?;
    let old_r2 = fpu::load(fpu::f32_store(&fpu::mul(&ro, &ro, p)?)?)?;
    let rn = fpu::load(rn32)?;
    let new_r2 = fpu::load(fpu::f32_store(&fpu::mul(&rn, &rn, p)?)?)?;
    let old = Circle::Exact { centre: centre(map, old_x, old_y, p)?, r2: old_r2 };
    let new = Circle::Exact { centre: centre(map, x, y, p)?, r2: new_r2 };
    let t = fpu::ftol(&fpu::load(map.geometry.tile_size_bits)?)?;
    let inv = fpu::div(&fpu::load(fpu::ONE_BITS)?, &Binary::from_i32(t), p)?;
    let rn_tiles = fpu::f32_store(&fpu::mul(&rn, &inv, p)?)?;
    let ro_tiles = fpu::f32_store(&fpu::mul(&inv, &ro, p)?)?;
    let add = fpu::less(&fpu::load(fpu::MINUS_ONE_BITS)?, &rn);
    Ok(MovePlan { old, new, rn_tiles, ro_tiles, add })
}

/// [`move_plan`] at PC53 in binary64 (`None`: take the Binary model).
pub fn move_plan_pc53(map: &ZoneMap, old_x: i32, old_y: i32, old_r: u32, x: i32, y: i32, radius_bits: u32) -> Option<MovePlan> {
    use fpu::pc53;
    let rn32 = pc53::store(adjust_radius_pc53(map, radius_bits)?)?;
    let ro = adjust_radius_pc53(map, old_r)?;
    let old_r2 = pc53::load(pc53::store(pc53::mul(ro, ro)?)?)?;
    let rn = pc53::load(rn32)?;
    let new_r2 = pc53::load(pc53::store(pc53::mul(rn, rn)?)?)?;
    let half = pc53::half_tile(map.geometry.tile_size_bits)?;
    let old = Circle::Pc53 { centre: centre_pc53(map, old_x, old_y)?, r2: old_r2, half };
    let new = Circle::Pc53 { centre: centre_pc53(map, x, y)?, r2: new_r2, half };
    let t = pc53::ftol(pc53::load(map.geometry.tile_size_bits)?)?;
    let inv = pc53::div(pc53::load(fpu::ONE_BITS)?, pc53::int(t))?;
    let rn_tiles = pc53::store(pc53::mul(rn, inv)?)?;
    let ro_tiles = pc53::store(pc53::mul(inv, ro)?)?;
    let add = pc53::load(fpu::MINUS_ONE_BITS)? < rn;
    Some(MovePlan { old, new, rn_tiles, ro_tiles, add })
}

/// `0x540020(zone, x, y, radius, moved)`: store the new placement in the zone,
/// build both circles and run the add pass (new radius > -1) and, for an
/// incremental move, the remove pass over the old circle.
#[allow(clippy::too_many_arguments)]
fn fast_move<W: ZoneWorld + ?Sized>(
    map: &mut ZoneMap,
    w: &mut W,
    zone: &mut Zone,
    x: i32,
    y: i32,
    radius_bits: u32,
    moved: bool,
    p: Precision,
) -> Result<()> {
    let (old_x, old_y, old_r) = (zone.x, zone.y, zone.radius_bits);
    zone.x = x;
    zone.y = y;
    zone.radius_bits = radius_bits;
    let plan = match (p == Precision::Double53).then(|| move_plan_pc53(map, old_x, old_y, old_r, x, y, radius_bits)).flatten() {
        Some(plan) => plan,
        None => move_plan(map, old_x, old_y, old_r, x, y, radius_bits, p)?,
    };
    let MovePlan { old, new, rn_tiles, ro_tiles, add } = plan;
    let b = Builder { moved, old, new, kingdom: 0, set: false };
    if add {
        visit_circle(x, y, rn_tiles, p, |s| span(map, w, &b, zone, Span::Add, s, p))?;
    }
    if moved {
        visit_circle(old_x, old_y, ro_tiles, p, |s| span(map, w, &b, zone, Span::Remove, s, p))?;
    }
    Ok(())
}

/// `0x540860(zone, x, y, radius, moved)`: fast builder for eligible zones when
/// the SVar is set; otherwise the flood-fill path (service).
#[allow(clippy::too_many_arguments)]
pub fn add_zone<W: ZoneObjectWorld + ?Sized>(
    map: &mut ZoneMap,
    w: &mut W,
    zone: &mut Zone,
    x: i32,
    y: i32,
    radius_bits: u32,
    moved: bool,
    p: Precision,
) -> Result<()> {
    if zone.fast_eligible() && w.fast_detection_zones()? {
        return fast_move(map, w, zone, x, y, radius_bits, moved, p);
    }
    with_state(map, |map, st| flood::add(map, st, w, zone, x, y, radius_bits, moved, p)).map(|_| ())
}

/// Run a flood path with the map's solver state taken out for the call. The
/// placeholder left in the map has the busy byte set, so a re-entrant solve
/// from a zone callback returns 0 and clears it as the original does
/// (`0xB3D43D`); a second re-entry would run on the outer solve's open list
/// in the original and is rejected here ([`flood`] checks the scratch size).
fn with_state<R>(
    map: &mut ZoneMap,
    f: impl FnOnce(&mut ZoneMap, &mut flood::SolverState) -> Result<R>,
) -> Result<R> {
    let mut placeholder = flood::SolverState::new(0, None);
    placeholder.busy = true;
    let mut st = std::mem::replace(&mut map.solver, placeholder);
    let r = f(map, &mut st);
    map.solver = st;
    r
}

/// `0x540590(zone)`: fast builder with radius -1 at the current tile
/// (`moved` = true removes every tile of the old circle); otherwise the
/// flood-fill removal (service).
pub fn remove_zone<W: ZoneObjectWorld + ?Sized>(map: &mut ZoneMap, w: &mut W, zone: &mut Zone, p: Precision) -> Result<()> {
    if zone.fast_eligible() && w.fast_detection_zones()? {
        let (x, y) = (zone.x, zone.y);
        return fast_move(map, w, zone, x, y, fpu::MINUS_ONE_BITS, true, p);
    }
    with_state(map, |map, st| flood::remove(map, st, w, zone)).map(|_| ())
}

/// `0x5401A0(zone, kingdom, set)`: reveal (`set`, `0x54F670` = `0x54F4F0(k, 0,
/// 1)`) or hide (`0x54F690` = `0x54F5E0`) every tile of the zone's circle for
/// one kingdom. The radius in tiles is `adjust(r) / ftol(tile)` (a division
/// here, unlike `0x540020`).
pub fn fast_kingdom_pass<W: ZoneWorld + ?Sized>(
    map: &mut ZoneMap,
    w: &mut W,
    zone: &mut Zone,
    kingdom: u32,
    set: bool,
    p: Precision,
) -> Result<()> {
    let fast = (p == Precision::Double53)
        .then(|| {
            use fpu::pc53;
            let r = adjust_radius_pc53(map, zone.radius_bits)?;
            let new_r2 = pc53::load(pc53::store(pc53::mul(r, r)?)?)?;
            let c = centre_pc53(map, zone.x, zone.y)?;
            let half = pc53::half_tile(map.geometry.tile_size_bits)?;
            let old_r2 = pc53::load(fpu::MINUS_ONE_BITS)?;
            let t = pc53::ftol(pc53::load(map.geometry.tile_size_bits)?)?;
            let tiles = pc53::store(pc53::div(r, pc53::int(t))?)?;
            Some((Circle::Pc53 { centre: c, r2: old_r2, half }, Circle::Pc53 { centre: c, r2: new_r2, half }, tiles))
        })
        .flatten();
    let (old, new, tiles) = match fast {
        Some(v) => v,
        None => {
            let r = adjust_radius(map, zone.radius_bits, p)?;
            let new_r2 = fpu::load(fpu::f32_store(&fpu::mul(&r, &r, p)?)?)?;
            let c = centre(map, zone.x, zone.y, p)?;
            let old_r2 = fpu::load(fpu::MINUS_ONE_BITS)?;
            let t = fpu::ftol(&fpu::load(map.geometry.tile_size_bits)?)?;
            let tiles = fpu::f32_store(&fpu::div(&r, &Binary::from_i32(t), p)?)?;
            (Circle::Exact { centre: c.clone(), r2: old_r2 }, Circle::Exact { centre: c, r2: new_r2 }, tiles)
        }
    };
    let b = Builder { moved: false, old, new, kingdom, set };
    visit_circle(zone.x, zone.y, tiles, p, |s| span(map, w, &b, zone, Span::Fog, s, p))
}

/// `0x5406D0(zone, set_mask, changed_mask)`: for an active zone, every
/// kingdom bit `i < 16` of `changed` (lowest first): kingdom `GWorld+0x154[i]`
/// (0 past the count) revealed when bit `i` of `set_mask` is set, else hidden.
pub fn kingdom_mask_changed<W: ZoneObjectWorld + ?Sized>(
    map: &mut ZoneMap,
    w: &mut W,
    zone: &mut Zone,
    set_mask: u32,
    changed: u32,
    p: Precision,
) -> Result<()> {
    if changed == 0 || !zone.active() {
        return Ok(());
    }
    for i in kingdom_indices(changed) {
        let k = w.kingdom_slot(i)?;
        let on = set_mask & (1 << i) != 0;
        if zone.fast_eligible() && w.fast_detection_zones()? {
            fast_kingdom_pass(map, w, zone, k, on, p)?;
        } else {
            let z = *zone;
            with_state(map, |map, st| flood::kingdom_pass(map, st, w, &z, k, on))?;
        }
    }
    Ok(())
}

/// `0x54EF40(zone)` used by the slow add path on the start tile.
#[inline]
pub fn tile_has_zone_entry(map: &ZoneMap, t: usize, zone: &Zone) -> Result<bool> {
    tile_has_zone(&map.pool, map.tile(t)?.set, Some((zone.actor, zone.flags)))
}

/// `0x5147C0`: for an active zone, the effects walk `0x540690` (flood solver,
/// functor `0xA36820`: `0x54F7F0` on every tile holding the zone).
pub fn effects_pass<W: ZoneObjectWorld + ?Sized>(map: &mut ZoneMap, w: &mut W, zone: &Zone) -> Result<()> {
    if !zone.active() {
        return Ok(());
    }
    with_state(map, |map, st| flood::effects_pass(map, st, w, zone)).map(|_| ())
}

#[cfg(test)]
mod row_tests {
    use super::*;
    use crate::tile::MapGeometry;

    #[test]
    fn moving_rim_preserves_scalar_column_order_and_rounded_boundaries() {
        for shift in [0, 2, 5, 30, 31, 32] {
            for (start, end) in [(0, 21), (2, 17), (16_777_210, 16_777_228), (i32::MAX - 32, i32::MAX)] {
                for half in [0.5, 2., 3.75] {
                    let x0 = f64::from((start + 8_i32).wrapping_shl(shift)) + half;
                    for cx in [x0 - 1., x0, x0 + 4.] {
                        for r2 in [0., 1., 25., f64::from(f32::from_bits(25f32.to_bits() - 1)), 10000.] {
                            let row = CircleRow { cx, half, dy2: 0., r2 };
                            let Some(ranges) = row.outside(start, end, shift) else {
                                assert!(end - 1 > (i32::MAX >> (shift & 31)));
                                continue;
                            };
                            let full = (start..end).filter(|&x| !row.contains(f64::from(x.wrapping_shl(shift))));
                            assert!(ranges.into_iter().flatten().eq(full));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn row_membership_matches_scalar_at_edges_and_rounded_centres() {
        for (shift, half) in [(0, 0.5), (2, 2.0), (3, 3.75), (30, 1.0)] {
            let geometry = MapGeometry {
                width: 1, height: 1, shift,
                tile_size_bits: ((half * 2.0) as f32).to_bits(),
                extent_bits: [0; 2],
            };
            let map = ZoneMap::new(geometry).unwrap();
            for r2 in [-1., 0., 1., 4., 25., f64::from(f32::from_bits(25f32.to_bits() - 1))] {
                let circle = Circle::Pc53 { centre: [half, half], half, r2 };
                for y in [-1, 0, 3, 4, 5, 16_777_217, i32::MAX] {
                    let row = CircleRow::new(&circle, y, shift).unwrap();
                    for x in [-3_i32, -1, 0, 1, 3, 4, 5, 16_777_217, i32::MAX] {
                        let reference = in_circle(&map, &circle, x, y, Precision::Double53).unwrap();
                        assert_eq!(row.contains(f64::from(x.wrapping_shl(shift))), reference);
                    }
                }
            }
        }
    }
}
