//! Order feedback the UI asks the effects system to play.
//!
//! The original's order dispatch (`0x6229F0`) sends a location order and,
//! when it is accepted (`0x621C70`) and the order is a point order (actor
//! command flag 0x20 clear) or was given on the minimap, calls VWorld
//! `0x43DB10`: the AVar `VFXMoveCommand` VFX (`move_vfx`, Effects/
//! game_vfx.tgi: VFXModelTemporary, model MoveEffect/MoveEffect.NIF) is
//! created at the order point, at the ground height (`0x43D050`, flags
//! 0x222) plus 0.1 (`[0x9FE0C0]`), unattached. A temporary model VFX plays
//! its NIF once and goes away.
//!
//! The UI pushes [`PointVfx`] requests here; the effects system (owner:
//! effects) consumes them every frame. [`Waypoints`] are the selected
//! units' order flags, which the effects system keeps on screen.
use crate::battle_view::ActorView;
use crate::session::Battle;
use aa_play::combat::TargetRef;
use aa_play::{Order, Unit};
use bevy::camera::primitives::Aabb;
use bevy::prelude::*;
use std::collections::HashMap;

/// One point VFX request.
#[derive(Clone, Debug, PartialEq)]
pub struct PointVfxRequest {
    /// VFX IDS (Effects/*.tgi), e.g. `move_vfx`.
    pub vfx_ids: String,
    /// Native ground point (x, y); z = ground height + `z_offset`.
    pub at: Vec2,
    pub z_offset: f32,
}

/// A transport of a trigger's transported creation (543BA0,
/// `aa_play::triggers::Notice::Transport`): its model on the way to the unload point.
#[derive(Clone, Debug, PartialEq)]
pub struct TransportRun {
    pub kingdom: u32,
    pub ids: String,
    /// Native point, with its height.
    pub from: [f32; 3],
    pub to: [f32; 2],
    pub seconds: f32,
    /// For scripted flares attached to a unit/regiment: keep following this unit.
    pub follow: Option<Unit>,
    /// Native offset added to the followed unit's position.
    pub offset: [f32; 3],
}

/// Requests of this frame (drained by the effects system).
#[derive(Resource, Default, Debug)]
pub struct PointVfx {
    pub requests: Vec<PointVfxRequest>,
    pub transports: Vec<TransportRun>,
}

/// `0x43DB10`: the move command VFX (AVar VFXMoveCommand) at a ground point.
pub fn move_command(marks: &mut PointVfx, at: Vec2) {
    marks.requests.push(PointVfxRequest { vfx_ids: "move_vfx".into(), at, z_offset: 0.1 });
}

/// One waypoint marker of a selected unit's order (`0x626F50` slot).
#[derive(Clone, Debug, PartialEq)]
pub struct WaypointMark {
    /// VFXModelPermanent IDS (Effects/waypoints.tgi), e.g.
    /// `waypoint_move_actor`.
    pub vfx_ids: String,
    /// Native position (x, y, z); z is already the ground height (or the
    /// target actor's height).
    pub at: Vec3,
}

/// The waypoint markers to show this frame, in slot order (`0x627D90`).
///
/// The original's unit panels (SimpleActorDisplay, SimpleActorMini,
/// CompanyMini: panel flag +0x92) keep a list of waypoint slots for their
/// actor. Every frame `0x627D90` walks the actor's current order, then its
/// queued orders, and `0x626F50` fills one slot per order.
/// - A slot whose order is unchanged only moves its VFX (vtable +0x68, the
///   new position from `0x624F80`).
/// - A new order recreates it (`0x6252A0`: the order's ActorCommand
///   `command_vfx_ids_actor`, resolved at +0x30, created at the point with
///   `0x43CCA0`, a permanent model VFX).
/// - Slots past the last order are emptied, so the marker lives exactly as
///   long as the order (and the selection).
///
/// The effects system keeps one VFX per index: it recreates the VFX when
/// `vfx_ids` changes, moves it to `at`, and removes the VFX of indices past
/// the end of the list.
#[derive(Resource, Default, Debug)]
pub struct Waypoints {
    pub marks: Vec<WaypointMark>,
}

/// Tactical ground order line category for Modern Visual Design (`ui/modern/flags.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderLineKind {
    Move,
    Attack,
    Rally,
}

/// One luminous tactical order line connecting a selected unit to its active target/waypoint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModernOrderLine {
    pub from: Vec3,
    pub to: Vec3,
    pub kind: OrderLineKind,
}

/// Active order lines for the current selection, drawn by `ui/modern/flags.rs`.
#[derive(Resource, Default, Debug)]
pub struct ModernOrderLines {
    pub lines: Vec<ModernOrderLine>,
}

/// Which actor command the UI gave a unit, so its waypoint shows that
/// command's VFX. The simulation folds move / run / guard / explore /
/// attack-move into one `Order::Move`.
#[derive(Resource, Default, Debug)]
pub struct Issued {
    orders: Vec<IssuedOrder>,
}

#[derive(Debug)]
struct IssuedOrder {
    unit: Unit,
    to: Vec2,
    vfx_ids: &'static str,
    /// A point move can wait for the next simulation tick (or for unpause).
    /// Once the command drains, always read the simulation's actual order.
    pending: Option<(u32, usize)>,
}

impl Issued {
    /// `vfx_ids` is the command's `command_vfx_ids_actor`
    /// (Game/actor_commands*.tgi).
    pub fn give(&mut self, units: &[Unit], to: Vec2, vfx_ids: &'static str) {
        self.orders.retain(|o| !units.contains(&o.unit));
        self.orders.extend(units.iter().map(|&unit| IssuedOrder { unit, to, vfx_ids, pending: None }));
    }

    /// Call just before pushing one move for this selection. Use the same
    /// ordered selection and facing as the simulation, once per click.
    pub fn give_move(&mut self, b: &Battle, marks: &mut PointVfx, units: &[Unit], to: Vec2, aux: Option<Vec2>) {
        let pending = Some((b.world.clock.tick, b.pending.len()));
        let goals = aa_play::movement::move_destinations_facing(&b.world, units, to, aux);
        self.orders.retain(|o| !units.contains(&o.unit));
        for (unit, to) in goals {
            move_command(marks, to);
            self.orders.push(IssuedOrder { unit, to, vfx_ids: "waypoint_move_location", pending });
        }
    }

    fn pending_move(&self, b: &Battle, u: Unit) -> Option<&IssuedOrder> {
        self.orders.iter().find(|o| {
            o.unit == u
                && o.pending.is_some_and(|(tick, slot)| {
                    tick == b.world.clock.tick
                        && slot < b.pending.len()
                        && !b.pending[slot + 1..].iter().any(|cmd| command_overrides(cmd, u))
                })
        })
    }

    fn of(&self, u: Unit, to: Vec2) -> Option<&'static str> {
        self.orders.iter().find(|o| o.unit == u && o.to.distance_squared(to) < 1e-4).map(|o| o.vfx_ids)
    }
}

fn command_overrides(cmd: &aa_play::Command, u: Unit) -> bool {
    use aa_play::Command;
    match cmd {
        Command::Move { units, .. }
        | Command::Attack { units, .. }
        | Command::Bombard { units, .. }
        | Command::Stop { units, .. }
        | Command::Follow { units, .. }
        | Command::Construct { units, .. }
        | Command::Repair { units, .. }
        | Command::Order { units, .. }
        | Command::Hot { units, .. } => units.contains(&u),
        Command::Deploy { truck, .. } => u == Unit::Actor(*truck),
        Command::Pack { building, .. } => u == Unit::Actor(*building),
        _ => false,
    }
}

/// `0x627D90` for every selected own unit: its current order's waypoint.
/// - Location orders (order flag 4) stand at the order point on the ground
///   (`0x624F80`: `0x4F0E50`, flags 0x122).
/// - Actor orders (order flag 1: attack `waypoint_attack_actor`, follow
///   `waypoint_move_actor`, guard `waypoint_defend_actor`, bombard
///   `waypoint_bombard_actor`, repair `waypoint_build_actor`) stand above the
///   target's view (`0x624F80`: banner top `banner_pos + camera_zoom * height`
///   for an organization, or above the model roof for a standalone building).
/// - Our orders have no queue, so there are no numbered queued waypoints
///   (VFXText, `UIWaypointNumberZOffset`).
#[allow(clippy::too_many_arguments)]
pub fn fill_waypoints(
    battle: Option<Res<Battle>>,
    issued: Res<Issued>,
    banners: Option<Res<super::banners::BannerArt>>,
    views: Query<(&ActorView, &GlobalTransform, Option<&Children>)>,
    parts: Query<(&Aabb, &GlobalTransform)>,
    mut marks: ResMut<Waypoints>,
    mut order_lines: Option<ResMut<ModernOrderLines>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::WAYPOINTS);
    let Some(b) = battle else {
        if !marks.marks.is_empty() {
            marks.marks.clear();
        }
        if let Some(ol) = order_lines.as_mut()
            && !ol.lines.is_empty()
        {
            ol.lines.clear();
        }
        return;
    };
    let w = &b.world;
    let mut out = Vec::new();
    let mut lines_out = Vec::new();
    let ground = |p: Vec2| Vec3::new(p.x, p.y, w.map.height_at(p));
    let unit_origin = |u: Unit| -> Option<Vec3> {
        match u {
            Unit::Org(o) => w.orgs.get(o as usize).filter(|g| g.alive).map(|g| ground(g.anchor)),
            Unit::Actor(a) => w.actor(a).filter(|x| x.alive && !x.removed).map(|x| ground(x.pos.truncate())),
        }
    };
    let banner_top: HashMap<u32, Vec3> = banners
        .as_deref()
        .map(|bn| {
            bn.placed
                .iter()
                .map(|&(o, centre, half)| {
                    // 0x624F80: organization VObject z + camera_zoom * model_height
                    // (in render space Y is native Z; half = banner_half_height * k).
                    let top_render = centre + Vec3::Y * half;
                    (o, Vec3::new(top_render.x, -top_render.z, top_render.y))
                })
                .collect()
        })
        .unwrap_or_default();
    let view_by_id: HashMap<u32, (GlobalTransform, Option<&Children>)> = views.iter().map(|(v, tf, c)| (v.id, (*tf, c))).collect();
    let actor_top = |id: u32| -> Option<Vec3> {
        let t = w.actor(id).filter(|t| t.alive && !t.removed && crate::ui::fog::drawn(&b, t.id))?;
        let mut max_y = f32::MIN;
        if let Some((_, children)) = view_by_id.get(&id) {
            for c in (*children).into_iter().flatten() {
                let Ok((aabb, ptf)) = parts.get(*c) else { continue };
                let (c0, e) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
                for sx in [-1.0, 1.0] {
                    for sy in [-1.0, 1.0] {
                        for sz in [-1.0, 1.0] {
                            max_y = max_y.max(ptf.transform_point(c0 + e * Vec3::new(sx, sy, sz)).y);
                        }
                    }
                }
            }
        }
        let z = if max_y > f32::MIN { max_y } else { w.map.height_at(t.pos.truncate()) + 2.0 };
        Some(Vec3::new(t.pos.x, t.pos.y, z))
    };
    let viewer = b.view_kingdom();
    let target_pos = |tref: TargetRef| -> Option<Vec3> {
        let org_id = match tref {
            TargetRef::Org(o) => Some(o),
            TargetRef::Actor(a) => w.actor(a).and_then(|x| x.org),
        };
        if let Some(o) = org_id {
            if let Some(org) = w.orgs.get(o as usize).filter(|g| g.alive && aa_play::fog::org_visible(w, g.id, viewer)) {
                if let Some(&p) = banner_top.get(&o) {
                    return Some(p);
                }
                let g = ground(org.anchor);
                return Some(Vec3::new(g.x, g.y, g.z + 6.2));
            }
        }
        match tref {
            TargetRef::Actor(a) => actor_top(a),
            TargetRef::Org(o) => w
                .orgs
                .get(o as usize)
                .filter(|g| g.alive && aa_play::fog::org_visible(w, g.id, viewer))
                .and_then(|g| g.members.iter().copied().find_map(&actor_top)),
        }
    };
    for u in &b.selection {
        // Selected recruiting buildings (including deployed HQ buildings inside a
        // selected HQ organization) show their waving rally flag (Markers/RecruitRallyPoint.nif).
        let rally_building = match u {
            Unit::Actor(a) => w
                .actor(*a)
                .filter(|x| x.alive && !x.removed && x.kingdom == Some(b.local) && !w.data.def(x.def).recruits.is_empty())
                .map(|x| x.id),
            Unit::Org(o) => w.orgs.get(*o as usize).filter(|g| g.alive && g.kingdom == b.local).and_then(|g| {
                g.members.iter().copied().find(|m| {
                    w.actor(*m).is_some_and(|a| {
                        a.alive && !a.removed && w.data.def(a.def).class == Some(aa_play::DefClass::Building) && !w.data.def(a.def).recruits.is_empty()
                    })
                })
            }),
        };
        if let Some(building) = rally_building {
            if let Some(pt) = aa_play::player_orders::rally_point(w, building) {
                let to = ground(pt);
                out.push(WaypointMark { vfx_ids: "recruit_marker_rally_point".into(), at: to });
                if let Some(from) = unit_origin(*u) {
                    lines_out.push(ModernOrderLine { from, to, kind: OrderLineKind::Rally });
                }
            }
            continue;
        }
        let owned = match u {
            Unit::Org(o) => w.orgs.get(*o as usize).is_some_and(|g| g.alive && g.kingdom == b.local),
            Unit::Actor(a) => w.actor(*a).is_some_and(|x| x.alive && !x.removed && x.kingdom == Some(b.local)),
        };
        if !owned {
            continue;
        }
        if let Some(order) = issued.pending_move(&b, *u) {
            let to = ground(order.to);
            out.push(WaypointMark { vfx_ids: order.vfx_ids.into(), at: to });
            if let Some(from) = unit_origin(*u) {
                lines_out.push(ModernOrderLine { from, to, kind: OrderLineKind::Move });
            }
            continue;
        }
        // Check active combat/ability task first (Bombard / Repair / Construct)
        let task = match u {
            Unit::Org(o) => aa_play::combat::org_state(w, *o).and_then(|c| c.task.clone()),
            Unit::Actor(a) => w.combat.actor(*a).and_then(|c| c.task.clone()),
        };
        if let Some(task) = task {
            match task {
                aa_play::combat::tasks::Task::Bombard(aa_play::AbilityTarget::Actor(target)) => {
                    if let Some(at) = target_pos(TargetRef::Actor(target)) {
                        out.push(WaypointMark { vfx_ids: "waypoint_bombard_actor".into(), at });
                        if let Some(from) = unit_origin(*u) {
                            lines_out.push(ModernOrderLine { from, to: ground(at.truncate()), kind: OrderLineKind::Attack });
                        }
                    }
                    continue;
                }
                aa_play::combat::tasks::Task::Bombard(aa_play::AbilityTarget::Point(pt)) => {
                    let to = ground(pt);
                    out.push(WaypointMark { vfx_ids: "waypoint_bombard_location".into(), at: to });
                    if let Some(from) = unit_origin(*u) {
                        lines_out.push(ModernOrderLine { from, to, kind: OrderLineKind::Attack });
                    }
                    continue;
                }
                aa_play::combat::tasks::Task::Repair(target) => {
                    if let Some(at) = target_pos(TargetRef::Actor(target)) {
                        out.push(WaypointMark { vfx_ids: "waypoint_build_actor".into(), at });
                        if let Some(from) = unit_origin(*u) {
                            lines_out.push(ModernOrderLine { from, to: ground(at.truncate()), kind: OrderLineKind::Rally });
                        }
                    }
                    continue;
                }
                aa_play::combat::tasks::Task::Construct { at, .. } => {
                    let to = ground(at);
                    out.push(WaypointMark { vfx_ids: "waypoint_build_location".into(), at: to });
                    if let Some(from) = unit_origin(*u) {
                        lines_out.push(ModernOrderLine { from, to, kind: OrderLineKind::Rally });
                    }
                    continue;
                }
            }
        }
        // Check active actor-targeted order (0x6252A0 / 0x624F80):
        // Attack -> `waypoint_attack_actor` (3D crossed rifles over enemy banner/building),
        // Follow -> `waypoint_move_actor` (3D team flag over friendly banner/building),
        // Guard  -> `waypoint_defend_actor`.
        if let Some((tref, vfx_ids)) = aa_play::movement::actor_waypoint_target(w, *u) {
            if let Some(at) = target_pos(tref) {
                out.push(WaypointMark { vfx_ids: vfx_ids.into(), at });
                if let Some(from) = unit_origin(*u) {
                    let kind = if vfx_ids.contains("attack") { OrderLineKind::Attack } else { OrderLineKind::Move };
                    lines_out.push(ModernOrderLine { from, to: ground(at.truncate()), kind });
                }
            }
            continue;
        }
        let order = match u {
            Unit::Org(o) => w.orgs[*o as usize].order.clone(),
            Unit::Actor(a) => w.actors[*a as usize].order.clone(),
        };
        match order {
            Order::Idle => {}
            Order::Move { to, attack_move } => {
                // the command the UI gave; kill (attack-move) / move otherwise
                let vfx = issued.of(*u, to).unwrap_or(if attack_move { "waypoint_attack_location" } else { "waypoint_move_location" });
                let dest = ground(to);
                out.push(WaypointMark { vfx_ids: vfx.into(), at: dest });
                if let Some(from) = unit_origin(*u) {
                    lines_out.push(ModernOrderLine {
                        from,
                        to: dest,
                        kind: if attack_move { OrderLineKind::Attack } else { OrderLineKind::Move },
                    });
                }
            }
            Order::Attack { target } => {
                if let Some(at) = target_pos(TargetRef::Actor(target)) {
                    out.push(WaypointMark { vfx_ids: "waypoint_attack_actor".into(), at });
                    if let Some(from) = unit_origin(*u) {
                        lines_out.push(ModernOrderLine { from, to: ground(at.truncate()), kind: OrderLineKind::Attack });
                    }
                }
            }
            Order::Deploy { at, .. } => {
                let dest = ground(at);
                out.push(WaypointMark { vfx_ids: "waypoint_unpack".into(), at: dest });
                if let Some(from) = unit_origin(*u) {
                    lines_out.push(ModernOrderLine { from, to: dest, kind: OrderLineKind::Rally });
                }
            }
        }
    }
    let out = once(out);
    if marks.marks != out {
        marks.marks = out;
    }
    if let Some(ol) = order_lines.as_mut()
        && ol.lines != lines_out
    {
        ol.lines = lines_out;
    }
}

/// Several units with one order show one mark. The original has a copy for each
/// unit, but its models all follow the game's clock (0x43CCA0), so the copies lie
/// exactly on each other; ours begin to turn when they are made.
fn once(marks: Vec<WaypointMark>) -> Vec<WaypointMark> {
    let mut out: Vec<WaypointMark> = Vec::with_capacity(marks.len());
    for m in marks {
        if !out.iter().any(|o| o.vfx_ids == m.vfx_ids && o.at.distance_squared(m.at) < 1e-2) {
            out.push(m);
        }
    }
    out
}

/// Requests nobody drained this frame (no battle view) are dropped so they
/// do not play late.
pub fn drop_stale(mut marks: ResMut<PointVfx>) {
    if !marks.requests.is_empty() {
        marks.requests.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aa_play::Command;

    #[test]
    fn units_with_one_target_show_one_mark() {
        let mark = |ids: &str, x: f32| WaypointMark { vfx_ids: ids.into(), at: Vec3::new(x, 2.0, 3.0) };
        let four = vec![mark("waypoint_attack_actor", 1.0), mark("waypoint_attack_actor", 1.0), mark("waypoint_move_actor", 1.0), mark("waypoint_attack_actor", 9.0), mark("waypoint_attack_actor", 1.0)];
        assert_eq!(once(four), vec![mark("waypoint_attack_actor", 1.0), mark("waypoint_move_actor", 1.0), mark("waypoint_attack_actor", 9.0)]);
    }

    #[test]
    fn later_queued_order_clears_stale_pending_move_flag_while_paused() {
        let mut world = aa_play::World::empty(Default::default(), Default::default(), 1);
        world.clock.tick = 5;
        let mut b = Battle::new(world, 0);
        let u = Unit::Org(1);
        let other = Unit::Org(2);
        let mut issued = Issued::default();
        b.pending.push(Command::Move { kingdom: 0, units: vec![u], to: Vec2::new(10.0, 10.0), attack_move: false });
        issued.orders.push(IssuedOrder { unit: u, to: Vec2::new(10.0, 10.0), vfx_ids: "waypoint_move_location", pending: Some((5, 0)) });
        assert!(issued.pending_move(&b, u).is_some());

        // Order for a different unit must not hide u's pending move flag.
        b.pending.push(Command::Stop { kingdom: 0, units: vec![other] });
        assert!(issued.pending_move(&b, u).is_some());

        // Later Stop for u immediately supersedes the pending move flag.
        b.pending.push(Command::Stop { kingdom: 0, units: vec![u] });
        assert!(issued.pending_move(&b, u).is_none());

        // After the tick advances, the old pending slot is ignored.
        b.pending.truncate(1);
        b.world.clock.tick = 6;
        assert!(issued.pending_move(&b, u).is_none());
    }
}
