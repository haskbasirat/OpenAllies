//! What stands on the Modern battle map: a small dot for each soldier and
//! vehicle, like the original's points, a square for each headquarters and
//! building, a small flag for each city, all in their owner's colour. The map picture is shown turned by 45 degrees, so what is
//! upright on the screen is turned in the picture.

use crate::session::Battle;
use aa_play::fog::{Sighting, memories, sighting};
use aa_play::{ActorId, DefClass, Order, Unit};
use bevy::prelude::*;
use rayon::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shape {
    City,
    Building,
    Headquarters,
    /// One soldier or vehicle, above the buildings it stands at.
    Dot,
    /// Where the selection is going, or where new regiments gather.
    Target,
    /// Something has happened here.
    Ping,
}

#[derive(Clone, Debug)]
pub struct Mark {
    pub shape: Shape,
    /// Native ground point.
    pub at: Vec2,
    pub ink: [u8; 3],
    pub selected: bool,
    /// What it turns to every other moment: under attack, or out of supply.
    pub flash: Option<[u8; 3]>,
}

impl Mark {
    fn colour(&self, flash: bool) -> [u8; 3] {
        if flash { self.flash.unwrap_or(self.ink) } else { self.ink }
    }
}

/// All inputs affecting the marks in a picture with the same projection.
/// Compare in draw order. A newly scheduled flash may still have the same
/// current colour; the caller keeps the new marks for the next toggle.
pub(crate) fn same_picture(old: &[Mark], flash: bool, new: &[Mark]) -> bool {
    old.len() == new.len() && old.iter().zip(new).all(|(a, b)| {
        a.shape == b.shape && a.selected == b.selected && a.colour(flash) == b.ink
            && a.at.x.to_bits() == b.at.x.to_bits() && a.at.y.to_bits() == b.at.y.to_bits()
    })
}

const RIM: [u8; 3] = [0xF6, 0xEE, 0xDE];
const DARK: [u8; 3] = [0x14, 0x10, 0x0B];
const ALARM: [u8; 3] = [0xFF, 0xFA, 0xEC];
const HUNGER: [u8; 3] = [0xF0, 0xA0, 0x30];
const NOBODY: [u8; 3] = [0x8C, 0x82, 0x70];

/// Everything the viewing player may see, lowest first.
pub fn marks(b: &Battle, no_fog: bool) -> Vec<Mark> {
    let w = &b.world;
    let view = b.view_kingdom();
    let mut out: Vec<Mark> = Vec::new();
    let ink_of = |k: Option<u32>| {
        k.and_then(|k| w.kingdoms.iter().find(|x| x.id == k)).filter(|k| !k.independent).map_or(NOBODY, |k| super::look::rgb8(k.color))
    };
    let chosen = |org: Option<u32>, id: ActorId| b.selection.iter().any(|u| *u == Unit::Actor(id) || org.is_some_and(|o| *u == Unit::Org(o)));
    let alarm = |id: ActorId| match crate::ui::minimap::trouble(w, id) {
        Some(crate::ui::minimap::Trouble::UnderAttack) => Some(ALARM),
        Some(crate::ui::minimap::Trouble::OutOfSupply) => Some(HUNGER),
        None => None,
    };
    for a in w.actors.iter().filter(|a| a.alive && !a.removed) {
        let d = w.data.def(a.def);
        if a.kingdom.is_none() || d.invisible || !d.radar {
            continue;
        }
        let sighting = if no_fog { Sighting::Visible } else { sighting(w, a.id, view) };
        let (pos, owner) = match sighting {
            Sighting::Visible => (a.pos, a.kingdom),
            Sighting::Remembered(m) => (m.pos, m.kingdom),
            Sighting::Hidden => continue,
        };
        let own = owner == Some(b.local);
        let mobile = d.speed_max > 0.0 || matches!(d.class, Some(DefClass::Member) | Some(DefClass::Truck));
        let hq = !d.recruits.is_empty() || aa_play::production::hq_org(w, a.id).is_some();
        // Every member moves on its own, so a marching or fighting regiment
        // is seen as such.
        let member = a.org.is_some() && mobile && !hq && d.class != Some(DefClass::Truck);
        let shape = if d.city {
            Shape::City
        } else if mobile {
            Shape::Dot
        } else if hq {
            Shape::Headquarters
        } else {
            Shape::Building
        };
        let ink = ink_of(owner);
        if ink == NOBODY && shape != Shape::City && !member && view.is_some() {
            continue;
        }
        out.push(Mark { shape, at: pos.truncate(), ink, selected: own && chosen(a.org, a.id), flash: if own { alarm(a.id) } else { None } });
    }
    if !no_fog {
        for (id, m) in memories(w, view) {
            let d = w.data.def(m.def);
            if w.actor(id).is_some_and(|a| a.alive) || !d.radar {
                continue;
            }
            let shape = if d.city { Shape::City } else if d.recruits.is_empty() { Shape::Building } else { Shape::Headquarters };
            out.push(Mark { shape, at: m.pos.truncate(), ink: ink_of(m.kingdom), selected: false, flash: None });
        }
    }
    for at in b.selection.iter().filter_map(|&u| goal(b, u)) {
        if !out.iter().any(|m| m.shape == Shape::Target && m.at.distance_squared(at) < 4.0) {
            out.push(Mark { shape: Shape::Target, at, ink: RIM, selected: false, flash: None });
        }
    }
    out.sort_by_key(|m| (m.selected, m.shape));
    out
}

/// Where the player sent this unit, or where its regiments gather.
fn goal(b: &Battle, u: Unit) -> Option<Vec2> {
    let w = &b.world;
    let order = match u {
        Unit::Org(o) => w.orgs.get(o as usize).filter(|o| o.alive && o.kingdom == b.local).map(|o| &o.order)?,
        Unit::Actor(a) => {
            let x = w.actor(a).filter(|x| x.alive && x.kingdom == Some(b.local))?;
            if w.data.def(x.def).speed_max <= 0.0 {
                return aa_play::player_orders::rally_point(w, a);
            }
            &x.order
        }
    };
    match order {
        Order::Move { to, .. } => Some(*to),
        Order::Deploy { at, .. } => Some(*at),
        Order::Attack { target } => w.actor(*target).filter(|t| t.alive).map(|t| t.pos.truncate()),
        Order::Idle => None,
    }
}

/// How far `p` lies outside a small waving flag's cloth, and outside the whole
/// flag with its pole. The cloth's middle stands on the city; y goes down.
fn cloth(p: Vec2, k: f32) -> f32 {
    let p = p / k;
    let wave = 0.9 * ((p.x + 6.0) * 0.52).sin();
    let q = (p - Vec2::new(1.1, -wave)).abs() - Vec2::new(7.2, 5.0);
    (q.max(Vec2::ZERO).length() + q.max_element().min(0.0)) * k
}

fn pole(p: Vec2, k: f32) -> f32 {
    let q = (p / k - Vec2::new(-6.6, 3.0)).abs() - Vec2::new(1.0, 8.6);
    (q.max(Vec2::ZERO).length() + q.max_element().min(0.0)) * k
}

/// Half a mark's size and the width of its rim, for a map 191 pixels a side.
fn size_of(m: &Mark) -> (f32, f32) {
    let size = match m.shape {
        Shape::City => 8.0,
        Shape::Building => 2.5,
        Shape::Headquarters => 4.6,
        Shape::Dot => 2.4,
        Shape::Target => 4.4,
        Shape::Ping => 9.0,
    };
    let (grown, rim) = match (m.shape, m.selected) {
        (Shape::Dot, false) => (0.0, 0.7),
        (Shape::Dot, true) => (0.5, 1.1),
        (Shape::City, false) => (0.0, 1.3),
        (_, false) => (0.0, 0.8),
        (_, true) => (1.0, 2.0),
    };
    (size + grown, rim)
}

/// The rim and the strength of the shadow around it. Dots are too small for
/// a light rim and a shadow; only the selected ones have them.
fn rim_of(m: &Mark) -> ([u8; 3], f32) {
    if m.shape == Shape::Dot && !m.selected { (DARK, 0.0) } else { (RIM, 0.55) }
}

/// Project once per mark. Each band of rows then visits the same marks in
/// the same order, including those whose soft edges cross a band boundary.
struct Stamp {
    shape: Shape,
    ink: [u8; 3],
    cx: f32,
    cy: f32,
    r: f32,
    rim: f32,
    edge: [u8; 3],
    shadow: f32,
    x: std::ops::Range<usize>,
    y: std::ops::Range<usize>,
}

impl Stamp {
    fn project(m: &Mark, t: usize, k: f32, map: Vec2, flash: bool) -> Option<Self> {
        let (size, rim) = size_of(m);
        let (r, rim) = (size * k, rim * k);
        let (edge, shadow) = rim_of(m);
        let cx = m.at.x / map.x.max(1e-3) * t as f32;
        let cy = t as f32 - 1.0 - m.at.y / map.y.max(1e-3) * t as f32;
        let reach = (r * 1.5 + 2.0) as i32;
        let clip = |c: i32| {
            let first = c.saturating_sub(reach).max(0) as usize;
            let end = c.saturating_add(reach + 1).clamp(0, t as i32) as usize;
            first..end
        };
        let (x, y) = (clip(cx as i32), clip(cy as i32));
        let ink = m.colour(flash);
        (!x.is_empty() && !y.is_empty()).then_some(Self { shape: m.shape, ink, cx, cy, r, rim, edge, shadow, x, y })
    }

    #[inline]
    fn pixel(&self, dst: &mut [u8], px: f32, py: f32, k: f32) {
        let (dx, dy) = (px.abs(), py.abs());
        // Signed distances to the outside and to the coloured fill. The
        // cloth's sine and distance are identical for both layers.
        let (d, fill) = match self.shape {
            Shape::City => {
                let p = Vec2::new(px - py, px + py) * std::f32::consts::FRAC_1_SQRT_2;
                let scale = self.r / 8.0;
                let f = cloth(p, scale);
                (f.min(pole(p, scale)), f)
            }
            Shape::Headquarters | Shape::Building => {
                let d = (dx + dy) * std::f32::consts::FRAC_1_SQRT_2 - self.r;
                (d, d)
            }
            Shape::Dot | Shape::Target | Shape::Ping => {
                let d = dx.hypot(dy) - self.r;
                (d, d)
            }
        };
        let cover = |d: f32| (0.5 - d).clamp(0.0, 1.0);
        let hollow = matches!(self.shape, Shape::Target | Shape::Ping);
        let ink = if hollow { (cover(d) - cover(d + 1.8 * k)).max(0.0) } else { cover(fill + self.rim) };
        let rim = if hollow { 0.0 } else { cover(d) };
        // A fully opaque dab writes the source bytes and erases everything
        // below. Keep all intermediate byte rounding on translucent edges.
        if ink == 1.0 {
            dst.copy_from_slice(&[self.ink[0], self.ink[1], self.ink[2], 255]);
            return;
        }
        if rim == 1.0 {
            dst.copy_from_slice(&[self.edge[0], self.edge[1], self.edge[2], 255]);
        } else {
            dab(dst, DARK, cover(d - 1.1 * k) * self.shadow);
            dab(dst, self.edge, rim);
        }
        dab(dst, self.ink, ink);
    }
}

#[inline]
fn dab(dst: &mut [u8], c: [u8; 3], a: f32) {
    if a <= 0.003 {
        return;
    }
    let under = dst[3] as f32 / 255.0;
    let all = a + under * (1.0 - a);
    for n in 0..3 {
        dst[n] = ((c[n] as f32 * a + dst[n] as f32 * under * (1.0 - a)) / all).round() as u8;
    }
    dst[3] = (all * 255.0).round() as u8;
}

/// Paints `marks` into `px`, an RGBA picture `t` pixels square with row 0 at
/// the map's top; what is empty has no alpha.
pub fn paint(px: &mut Vec<u8>, t: usize, map: Vec2, marks: &[Mark], flash: bool) {
    px.clear();
    px.resize(t * t * 4, 0);
    let k = t as f32 / 191.0;
    let stamps: Vec<_> = marks.iter().filter_map(|m| Stamp::project(m, t, k, map, flash)).collect();
    if stamps.is_empty() {
        return;
    }
    let band = |first: usize, dst: &mut [u8]| {
        let end = first + dst.len() / (t * 4);
        for stamp in &stamps {
            for y in stamp.y.start.max(first)..stamp.y.end.min(end) {
                let py = y as f32 - stamp.cy;
                let row = (y - first) * t;
                let span = &mut dst[(row + stamp.x.start) * 4..(row + stamp.x.end) * 4];
                for (x, pixel) in stamp.x.clone().zip(span.chunks_exact_mut(4)) {
                    stamp.pixel(pixel, x as f32 - stamp.cx, py, k);
                }
            }
        }
    };
    const ROWS: usize = 8;
    let area = stamps.iter().map(|s| s.x.len() * s.y.len()).sum::<usize>();
    if area >= 32 * 1024 {
        px.par_chunks_mut(ROWS * t * 4).enumerate().for_each(|(i, dst)| band(i * ROWS, dst));
    } else {
        band(0, px);
    }
}

/// Original serial rasterizer, retained for byte-for-byte comparisons.
#[cfg(test)]
fn paint_reference(px: &mut Vec<u8>, t: usize, map: Vec2, marks: &[Mark], flash: bool) {
    px.clear();
    px.resize(t * t * 4, 0);
    // The shapes are drawn for a map 191 pixels a side.
    let k = t as f32 / 191.0;
    let mut dab = |x: i32, y: i32, c: [u8; 3], a: f32| {
        if a <= 0.003 || x < 0 || y < 0 || x >= t as i32 || y >= t as i32 {
            return;
        }
        let i = (y as usize * t + x as usize) * 4;
        let under = px[i + 3] as f32 / 255.0;
        let all = a + under * (1.0 - a);
        for n in 0..3 {
            px[i + n] = ((c[n] as f32 * a + px[i + n] as f32 * under * (1.0 - a)) / all).round() as u8;
        }
        px[i + 3] = (all * 255.0).round() as u8;
    };
    for m in marks {
        let (size, rim) = size_of(m);
        let (r, rim) = (size * k, rim * k);
        let (edge, shadow) = rim_of(m);
        let (cx, cy) = (m.at.x / map.x.max(1e-3) * t as f32, t as f32 - 1.0 - m.at.y / map.y.max(1e-3) * t as f32);
        let ink = if flash { m.flash.unwrap_or(m.ink) } else { m.ink };
        let hollow = matches!(m.shape, Shape::Target | Shape::Ping);
        let reach = (r * 1.5 + 2.0) as i32;
        for y in cy as i32 - reach..=cy as i32 + reach {
            for x in cx as i32 - reach..=cx as i32 + reach {
                let (px, py) = (x as f32 - cx, y as f32 - cy);
                let (dx, dy) = (px.abs(), py.abs());
                // Inside is negative.
                let d = match m.shape {
                    Shape::Headquarters | Shape::Building => (dx + dy) * std::f32::consts::FRAC_1_SQRT_2 - r,
                    // Upright on the screen, where the picture is turned.
                    Shape::City => {
                        let p = Vec2::new(px - py, px + py) * std::f32::consts::FRAC_1_SQRT_2;
                        cloth(p, r / 8.0).min(pole(p, r / 8.0))
                    }
                    _ => dx.hypot(dy) - r,
                };
                let cover = |d: f32| (0.5 - d).clamp(0.0, 1.0);
                dab(x, y, DARK, cover(d - 1.1 * k) * shadow);
                if hollow {
                    dab(x, y, ink, (cover(d) - cover(d + 1.8 * k)).max(0.0));
                } else {
                    dab(x, y, edge, cover(d));
                    let d = if m.shape == Shape::City { cloth(Vec2::new(px - py, px + py) * std::f32::consts::FRAC_1_SQRT_2, r / 8.0) } else { d };
                    dab(x, y, ink, cover(d + rim));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_reuse_requires_identical_order_placement_selection_and_shown_ink() {
        let m = Mark { shape: Shape::City, at: Vec2::splat(32.0), ink: [0, 55, 150], selected: false, flash: Some(ALARM) };
        let second = Mark { shape: Shape::Building, ..m.clone() };
        let old = [m.clone(), second.clone()];
        assert!(same_picture(&old, false, &old));
        assert!(!same_picture(&old, true, &old));
        assert!(!same_picture(&old, false, &old[..1]));
        assert!(!same_picture(&old, false, &[second.clone(), m.clone()]));
        let mut next = old.clone();
        next[0].flash = Some(HUNGER);
        assert!(same_picture(&old, false, &next));
        next[0].selected = true;
        assert!(!same_picture(&old, false, &next));
        next[0] = m;
        next[0].at.y = f32::from_bits(next[0].at.y.to_bits() + 1);
        assert!(!same_picture(&old, false, &next));
        next[0] = old[0].clone();
        next[1].ink = HUNGER;
        assert!(!same_picture(&old, false, &next));
    }

    #[test]
    fn row_bands_match_serial_pixels_for_overlaps_clipping_and_flashes() {
        let map = Vec2::new(161.0, 129.0);
        let shapes = [Shape::City, Shape::Building, Shape::Dot, Shape::Headquarters, Shape::Target, Shape::Ping];
        let marks: Vec<_> = (0..112usize)
            .map(|i| {
                let at = match i % 8 {
                    0 => Vec2::ZERO,
                    1 => map,
                    2 => Vec2::new(-2.75, map.y * 0.41),
                    3 => map * 1.5,
                    4 | 5 => map * 0.5 + Vec2::new(i as f32 * 0.027, 0.25),
                    _ => Vec2::new((i * 13 % 161) as f32, (i * 7 % 129) as f32 + 0.63),
                };
                Mark {
                    shape: shapes[i % shapes.len()],
                    at,
                    ink: [(i * 47) as u8, (i * 3) as u8, 255],
                    selected: i % 3 == 0,
                    flash: (i % 4 != 0).then_some(ALARM),
                }
            })
            .collect();
        let (mut actual, mut expected) = (Vec::new(), Vec::new());
        // Include the single-band path, partial final bands and the largest
        // Modern map. Reuse the buffers so a stale pixel also fails here.
        for t in [1, 19, 192, 273, 382, 640] {
            for flash in [false, true] {
                paint_reference(&mut expected, t, map, &marks, flash);
                paint(&mut actual, t, map, &marks, flash);
                assert_eq!(actual.len(), expected.len());
                if let Some(i) = actual.iter().zip(&expected).position(|(a, e)| a != e) {
                    panic!("size {t}, flash {flash}, byte {i}: {} != {}", actual[i], expected[i]);
                }
            }
            paint(&mut actual, t, map, &[], false);
            assert!(actual.iter().all(|&v| v == 0));
        }
    }

    #[test]
    fn members_stay_separate_dots_and_a_selected_one_gets_a_light_rim() {
        let ink = [10, 60, 220];
        let dot = |x: f32, selected| Mark { shape: Shape::Dot, at: Vec2::new(x, 50.0), ink, selected, flash: None };
        let mut px = Vec::new();
        paint(&mut px, 382, Vec2::splat(100.0), &[dot(20.0, false), dot(25.0, false), dot(60.0, true)], false);
        let at = |x: usize| <[u8; 4]>::try_from(&px[(190 * 382 + x) * 4..(190 * 382 + x) * 4 + 4]).unwrap();
        for x in [76, 95, 229] {
            assert_eq!(at(x), [ink[0], ink[1], ink[2], 255], "dot at {x}");
        }
        assert_eq!(at(86)[3], 0, "the ground shows between two members");
        assert!((60..110).all(|x| at(x)[3] == 0 || at(x)[0] < 40), "no light rim on the others");
        assert!((229..245).any(|x| at(x)[0] > 200), "the selected one has it");
        // A dot takes less room than any building.
        let covered = |shape| {
            let mut px = Vec::new();
            paint(&mut px, 382, Vec2::splat(100.0), &[Mark { shape, ..dot(50.0, false) }], false);
            px.chunks_exact(4).filter(|p| p[3] != 0).count()
        };
        assert!(covered(Shape::Dot) < covered(Shape::Building));
        assert!(covered(Shape::Building) < covered(Shape::Headquarters));
    }

    /// `cargo test --release -- --ignored --nocapture the_cost_of_many_dots`
    #[test]
    #[ignore]
    fn the_cost_of_many_dots() {
        let at = |i: usize| Vec2::new((i * 7919 % 1000) as f32, (i * 104729 % 1000) as f32);
        let dots: Vec<_> = (0..1500).map(|i| Mark { shape: Shape::Dot, at: at(i), ink: [i as u8, 90, 200], selected: false, flash: None }).collect();
        let mut px = Vec::new();
        for t in [288, 384, 640] {
            let t0 = std::time::Instant::now();
            for _ in 0..200 {
                paint(&mut px, t, Vec2::splat(1000.0), &dots, false);
            }
            println!("{t} pixels: {:.3} ms", t0.elapsed().as_secs_f64() * 5.0);
        }
    }

    #[test]
    fn a_mark_keeps_its_colour_inside_a_light_rim() {
        let mut px = Vec::new();
        let mark = |shape, selected| Mark { shape, at: Vec2::splat(50.0), ink: [10, 60, 220], selected, flash: Some(ALARM) };
        for shape in [Shape::City, Shape::Building, Shape::Headquarters] {
            paint(&mut px, 382, Vec2::splat(100.0), &[mark(shape, false)], false);
            let at = |x: usize, y: usize| &px[(y * 382 + x) * 4..(y * 382 + x) * 4 + 4];
            assert_eq!(at(191, 190), [10, 60, 220, 255], "{shape:?}");
            assert_eq!(at(0, 0)[3], 0);
            // The rim is met on the way out.
            assert!((191..230).any(|x| at(x, 190)[0] > 200), "{shape:?}");
        }
        // A city's flag stands upright on the turned map: its pole goes down the
        // screen, right and down in the picture, from the cloth's left.
        paint(&mut px, 382, Vec2::splat(100.0), &[mark(Shape::City, false)], false);
        let screen = |x: f32, y: f32| {
            let at = Vec2::new(x + y, y - x) * std::f32::consts::FRAC_1_SQRT_2 * 2.0;
            let (x, y) = ((191.0 + at.x).round() as usize, (190.0 + at.y).round() as usize);
            <[u8; 4]>::try_from(&px[(y * 382 + x) * 4..(y * 382 + x) * 4 + 4]).unwrap()
        };
        assert_eq!(screen(5.0, 0.0), [10, 60, 220, 255], "the cloth");
        assert_eq!(screen(-6.6, 9.5), [RIM[0], RIM[1], RIM[2], 255], "the pole");
        assert_eq!(screen(5.0, 9.5)[3], 0, "nothing beside the pole");
        paint(&mut px, 382, Vec2::splat(100.0), &[mark(Shape::Dot, false)], true);
        assert_eq!(px[(190 * 382 + 191) * 4..][..3], ALARM);
        // One at the very edge does not leave the picture.
        paint(&mut px, 64, Vec2::splat(100.0), &[Mark { at: Vec2::ZERO, ..mark(Shape::Headquarters, true) }], false);
    }
}
