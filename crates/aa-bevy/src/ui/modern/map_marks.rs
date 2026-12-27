//! What stands on the Modern battle map: a diamond for each regiment, a square
//! for each headquarters and building, a small flag for each city, all in their
//! owner's colour. The map picture is shown turned by 45 degrees, so what is
//! upright on the screen is turned in the picture.

use crate::session::Battle;
use aa_play::fog::{Sighting, memories, sighting};
use aa_play::{ActorId, DefClass, Order, Unit};
use bevy::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shape {
    City,
    Building,
    Truck,
    Regiment,
    Headquarters,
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

const RIM: [u8; 3] = [0xF6, 0xEE, 0xDE];
const ALARM: [u8; 3] = [0xFF, 0xFA, 0xEC];
const HUNGER: [u8; 3] = [0xF0, 0xA0, 0x30];
const NOBODY: [u8; 3] = [0x8C, 0x82, 0x70];

/// Everything the viewing player may see, lowest first.
pub fn marks(b: &Battle, no_fog: bool) -> Vec<Mark> {
    let w = &b.world;
    let view = b.view_kingdom();
    let mut out: Vec<Mark> = Vec::new();
    let mut regiments: std::collections::HashMap<u32, (Vec2, f32, usize, bool)> = std::collections::HashMap::new();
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
        if let Some(org) = a.org.filter(|_| mobile && !hq && d.class != Some(DefClass::Truck)) {
            // One mark a regiment, in the middle of the men who can be seen.
            let e = regiments.entry(org).or_insert_with(|| {
                out.push(Mark { shape: Shape::Regiment, at: Vec2::ZERO, ink: ink_of(owner), selected: own && chosen(Some(org), a.id), flash: None });
                (Vec2::ZERO, 0.0, out.len() - 1, own)
            });
            e.0 += pos.truncate();
            e.1 += 1.0;
            if own && out[e.2].flash.is_none() {
                out[e.2].flash = alarm(a.id);
            }
            continue;
        }
        let shape = if d.city {
            Shape::City
        } else if mobile {
            Shape::Truck
        } else if hq {
            Shape::Headquarters
        } else {
            Shape::Building
        };
        let ink = ink_of(owner);
        if ink == NOBODY && shape != Shape::City && view.is_some() {
            continue;
        }
        out.push(Mark { shape, at: pos.truncate(), ink, selected: own && chosen(a.org, a.id), flash: alarm(a.id).filter(|_| own) });
    }
    for (sum, n, i, _) in regiments.into_values() {
        out[i].at = sum / n;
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

fn flag(p: Vec2, k: f32) -> f32 {
    let q = (p / k - Vec2::new(-6.6, 3.0)).abs() - Vec2::new(1.0, 8.6);
    let pole = (q.max(Vec2::ZERO).length() + q.max_element().min(0.0)) * k;
    cloth(p, k).min(pole)
}

/// Paints `marks` into `px`, an RGBA picture `t` pixels square with row 0 at
/// the map's top; what is empty has no alpha.
pub fn paint(px: &mut Vec<u8>, t: usize, map: Vec2, marks: &[Mark], flash: bool) {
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
        let size = match m.shape {
            Shape::City => 8.0,
            Shape::Building => 3.6,
            Shape::Truck => 3.0,
            Shape::Regiment => 4.4,
            Shape::Headquarters => 7.0,
            Shape::Target => 4.4,
            Shape::Ping => 9.0,
        };
        let r = (size + if m.selected { 1.0 } else { 0.0 }) * k;
        let rim = if m.selected { 2.0 } else { 1.3 } * k;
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
                    Shape::Regiment | Shape::Truck => dx.max(dy) - r,
                    Shape::Headquarters | Shape::Building => (dx + dy) * std::f32::consts::FRAC_1_SQRT_2 - r,
                    // Upright on the screen, where the picture is turned.
                    Shape::City => flag(Vec2::new(px - py, px + py) * std::f32::consts::FRAC_1_SQRT_2, r / size),
                    _ => dx.hypot(dy) - r,
                };
                let cover = |d: f32| (0.5 - d).clamp(0.0, 1.0);
                dab(x, y, [0x14, 0x10, 0x0B], cover(d - 1.1 * k) * 0.55);
                if hollow {
                    dab(x, y, ink, (cover(d) - cover(d + 1.8 * k)).max(0.0));
                } else {
                    dab(x, y, RIM, cover(d));
                    let d = if m.shape == Shape::City { cloth(Vec2::new(px - py, px + py) * std::f32::consts::FRAC_1_SQRT_2, r / size) } else { d };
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
    fn a_mark_keeps_its_colour_inside_a_light_rim() {
        let mut px = Vec::new();
        let mark = |shape, selected| Mark { shape, at: Vec2::splat(50.0), ink: [10, 60, 220], selected, flash: Some(ALARM) };
        for shape in [Shape::City, Shape::Building, Shape::Truck, Shape::Regiment, Shape::Headquarters] {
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
        paint(&mut px, 382, Vec2::splat(100.0), &[mark(Shape::Regiment, false)], true);
        assert_eq!(px[(190 * 382 + 191) * 4..][..3], ALARM);
        // One at the very edge does not leave the picture.
        paint(&mut px, 64, Vec2::splat(100.0), &[Mark { at: Vec2::ZERO, ..mark(Shape::Headquarters, true) }], false);
    }
}
