//! The aircraft attack: the kill handler's activations 0x51B790 (an actor)
//! and 0x517360 (a point), the attack state's Think 0x51B8C0 (aa-mind's
//! exact port) with its helpers, and the ability pick 0x51A260 that arms
//! the release MoveTick flies (flight +0x94..+0xA4).
//!
//! Ported for both bombers (Mind+0x1D0 clear: every ability drops a projectile,
//! 0x517C60) and dog-fighters (Mind+0x1D0 set: air-to-air pursuit and ground
//! strafe phases 0..4 with 0x516B30 breakaway/re-align turns).
//!
//! Compare against the original: the ability values are aa-play's (range,
//! recharge left, mana); 0x4C8F20 is reduced to its target filter, range,
//! mana (7) and recharge (8) outcomes for these abilities.
use super::*;
use aa_mind::uai_thinks::aai_attack;
use aa_movement::Result as MoveResult;

/// [9FBDB8] 0.5, [9FD47C] -0.5, [A326B8] 1.75, [A326BC] 0.9.
const HALF: f32 = 0.5;
const MINUS_HALF: f32 = -0.5;
const BACKOFF: f32 = 1.75;

impl Host<'_> {
    fn attack_word(&self, arena: &Arena, a: ActorId, k: u32) -> u32 {
        self.word(arena, a, off::ATTACK + k)
    }
    fn set_attack(&mut self, arena: &mut Arena, a: ActorId, k: u32, bits: u32) {
        self.set_word(arena, a, off::ATTACK + k, bits);
    }

    /// The live actor `a`'s attack state +0x18 names.
    fn attack_target(&self, arena: &Arena, a: ActorId) -> Option<ActorId> {
        self.lookup(self.attack_word(arena, a, 0x18)).filter(|&t| self.world.actor(t).is_some())
    }

    /// 0x4D4FF0(target, 1, 0) on an aircraft: 0 when one of its abilities
    /// may target it (its target filter), else 1.
    pub(super) fn relation_of(&self, a: ActorId, target: ActorId) -> i32 {
        // Bodies retain their GTID until removal. Reject an existing corpse
        // here so the attack Think can pick another member of the regiment
        // before trying to release a weapon.
        if !crate::combat::alive(self.world, target) {
            return 1;
        }
        let st = &self.world.combat;
        let def = self.def(a);
        let usable = st.extras.is_some() && def.weapons.iter().any(|w| {
            crate::production::ability_enabled(self.world, a, w) && crate::combat::admits(self.world, st, a, w, target)
        });
        i32::from(!usable)
    }

    /// Actor virtual +0 reads the soft shape, which may extend well beyond
    /// the blocking footprint. Test definitions may only supply the latter.
    fn radius(&self, a: ActorId) -> f32 {
        let d = self.def(a);
        if d.soft_shape[1] != 0 {
            return f(d.soft_shape[1]);
        }
        match (d.blocking_shape.as_deref(), d.blocking_size) {
            (Some(s), Some([w, h])) if s.eq_ignore_ascii_case("CIRCLE") => w.max(h),
            (Some(_), Some([w, h])) => (Vec2::new(w, h) * 0.5).length(),
            _ => 0.0,
        }
    }

    /// Actor virtual +0x18: its current speed.
    fn speed_now(&self, a: ActorId) -> f32 {
        // The ground pass can clear Actor::motion between scheduled
        // updates. The aircraft Mover keeps its own current speed.
        self.world.books.actor(a).and_then(|b| b.flight_mover.as_ref())
            .map_or_else(|| self.world.actors[a as usize].motion.speed, |m| m.speed)
    }

    /// The Think's +1C distance and +38 cruise are per actor, not part
    /// of the shared zero-initialized state created by the arena.
    fn init_attack(&mut self, arena: &mut Arena, a: ActorId) -> Result<()> {
        let range = self.def(a).weapons.iter().filter(|w| !w.defender).map(|w| w.range).fold(0.0f32, f32::max);
        let cruise = self.definition_word_of(a, 0x414)?;
        self.set_attack(arena, a, 0x1c, b(range));
        self.set_attack(arena, a, 0x38, cruise);
        Ok(())
    }

    /// 0x51B790(mode, target, formation): an actor with a Performer aims at
    /// `target` (+0x10, and +0x18 the target or, for an organization, its
    /// nearest usable member 0x518C40); a usable +0x18 sets +0x20, the move
    /// formation (0x516D70), the plan (0x51A920) and 0x52A810(mode).
    pub(super) fn attack_actor(&mut self, arena: &mut Arena, a: ActorId, mode: u32, gtid: u32, formation: bool) -> Result<bool> {
        if !self.def(a).has_component("PerformerComponent") {
            return Ok(false);
        }
        self.init_attack(arena, a)?;
        self.set_attack(arena, a, 0x10, gtid);
        self.set_attack(arena, a, 0x18, 0);
        match self.world.ids.thing(gtid) {
            Some(crate::ids::Thing::Org(_)) => self.retarget(arena, a)?,
            Some(crate::ids::Thing::Actor(_)) => self.set_attack(arena, a, 0x18, gtid),
            _ => return Ok(false),
        }
        let Some(t18) = self.lookup(self.attack_word(arena, a, 0x18)) else { return Ok(false) };
        if self.relation_of(a, t18) != 0 {
            return Ok(false);
        }
        self.set_byte(a, off::ATTACK + 0x20, 1);
        self.move_formation(arena, a, formation)?;
        self.plan(arena, a)?;
        self.activate(arena, a, off::ATTACK, mode)
    }

    /// 0x517360(mode, x, y, formation): an actor with a Performer aims at a
    /// map point (clamped to the map, 0x552640), its ground height, the
    /// move goal there (0x516BA0), +0x20 / +0x14 / +0x30 cleared, then
    /// 0x52A810(mode).
    pub(super) fn attack_point(&mut self, arena: &mut Arena, a: ActorId, mode: u32, point: [u32; 2], formation: bool) -> Result<bool> {
        if !self.def(a).has_component("PerformerComponent") {
            return Ok(false);
        }
        self.init_attack(arena, a)?;
        let mut p = Vec2::new(f(point[0]), f(point[1]));
        let size = Vec2::new(self.world.map.width as f32, self.world.map.height as f32) * self.world.map.cell_size;
        if !(p.x >= 0.0 && p.x < size.x && p.y >= 0.0 && p.y < size.y) {
            p = self.clamp_to_map(p);
        }
        self.set_attack(arena, a, 0x24, b(p.x));
        self.set_attack(arena, a, 0x28, b(p.y));
        self.set_attack(arena, a, 0x2c, 0);
        let ground = self.world.map.height_at(p);
        self.set_attack(arena, a, 0x2c, b(ground));
        self.set_attack(arena, a, 0x3c, b(p.x));
        self.set_attack(arena, a, 0x40, b(p.y));
        self.move_formation(arena, a, formation)?;
        self.move_goal(arena, a, b(p.x), b(p.y), None)?;
        self.set_byte(a, off::ATTACK + 0x20, 0);
        self.set_byte(a, off::ATTACK + 0x14, 0);
        self.set_attack(arena, a, 0x30, 0);
        self.activate(arena, a, off::ATTACK, mode)
    }

    /// 0x552640: each coordinate kept inside [margin, size - margin - 1e-4]
    /// (margin `[GWorld+0x30]+8`, one cell here).
    fn clamp_to_map(&self, p: Vec2) -> Vec2 {
        let m = &self.world.map;
        let margin = m.cell_size;
        let hi = Vec2::new(m.width as f32, m.height as f32) * m.cell_size - Vec2::splat(margin) - Vec2::splat(1e-4);
        Vec2::new(if p.x < margin { margin } else { p.x.min(hi.x) }, if p.y < margin { margin } else { p.y.min(hi.y) })
    }

    /// 0x518C40: the nearest live member of the +0x10 organization that the
    /// aircraft may attack (squared planar distance, strictly less wins)
    /// becomes +0x18.
    fn retarget(&mut self, arena: &mut Arena, a: ActorId) -> Result<()> {
        let Some(crate::ids::Thing::Org(org)) = self.world.ids.thing(self.attack_word(arena, a, 0x10)) else { return Ok(()) };
        let me = self.world.actors[a as usize].pos.truncate();
        let mut best: Option<(ActorId, f32)> = None;
        for &m in &self.world.orgs[org as usize].members {
            if !crate::combat::alive(self.world, m) || self.relation_of(a, m) != 0 {
                continue;
            }
            let d = self.world.actors[m as usize].pos.truncate() - me;
            let d2 = d.y * d.y + d.x * d.x;
            if best.is_none_or(|(_, bd)| d2 < bd) {
                best = Some((m, d2));
            }
        }
        let g = best.map_or(0, |(m, _)| self.gtid(m));
        self.set_attack(arena, a, 0x18, g);
        Ok(())
    }

    /// 0x51A920, the attack plan: +0x14 clears; with a live +0x18 the old
    /// point is kept (+0x3C / +0x40); a bomber follows the target object
    /// (0x51A670); a dog-fighter (Mind+0x1D0 set) pursues enemy aircraft in 3D
    /// or flies ground-strafe phases 0..4 (approach, dive, breakaway, re-align).
    pub(super) fn plan(&mut self, arena: &mut Arena, a: ActorId) -> Result<()> {
        self.set_byte(a, off::ATTACK + 0x14, 0);
        let Some(t) = self.attack_target(arena, a) else { return Ok(()) };
        let (px, py) = (self.attack_word(arena, a, 0x24), self.attack_word(arena, a, 0x28));
        self.set_attack(arena, a, 0x3c, px);
        self.set_attack(arena, a, 0x40, py);
        let cruise = self.attack_word(arena, a, 0x38);
        if self.byte(a, 0x1d0) != 0 {
            if self.byte(a, off::ATTACK + 0x20) != 0 && self.def(t).has_component("AircraftComponent") {
                // 0x51A9A5..0x51A9C6: only the move state follows the target.
                // Attack +24..+2C remains the aim point used by 0x51B8C0
                // for the next Think delay. Match the target's cruise height.
                let target_cruise = self.definition_word_of(t, 0x414)?;
                self.follow_object(arena, a, t)?;
                let fl = self.flight_mut(a)?;
                fl.set_word(0x18, target_cruise);
                fl.set_word(0x80, target_cruise);
                return Ok(());
            }
            // Mode 1 (dogfighter strafing ground target): phases 0..4.
            let phase = self.attack_word(arena, a, 0x30);
            let tp = self.world.actors[t as usize].pos;
            let me = self.world.actors[a as usize].pos;
            let cruise_val = f(cruise);
            let backoff = (self.def(a).turn_radius * BACKOFF).max(16.0);
            match phase {
                1 => {
                    // Diving strafe run toward target.
                    self.set_attack(arena, a, 0x24, b(tp.x));
                    self.set_attack(arena, a, 0x28, b(tp.y));
                    self.set_attack(arena, a, 0x2c, b(self.world.map.height_at(tp.truncate())));
                    self.move_goal(arena, a, b(tp.x), b(tp.y), None)?;
                    let dive = b(cruise_val * MINUS_HALF);
                    let fl = self.flight_mut(a)?;
                    fl.set_word(0x18, dive);
                    fl.set_word(0x80, dive);
                }
                2 => {
                    // Breakaway pull-up past the target along current heading.
                    let [hx, hy] = self.heading(a).map(f);
                    let dir = Vec2::new(hx, hy).normalize_or_zero();
                    let dir = if dir == Vec2::ZERO { Vec2::X } else { dir };
                    let break_pt = self.clamp_to_map(me.truncate() + dir * backoff);
                    self.move_goal(arena, a, b(break_pt.x), b(break_pt.y), None)?;
                    let fl = self.flight_mut(a)?;
                    fl.set_word(0x18, cruise);
                    fl.set_word(0x80, cruise);
                }
                3 => {
                    // Turn-around re-alignment leg perpendicular to target vector.
                    let away = (me.truncate() - tp.truncate()).normalize_or_zero();
                    let side = if away == Vec2::ZERO { Vec2::Y } else { Vec2::new(-away.y, away.x) };
                    let turn_pt = self.clamp_to_map(tp.truncate() + (away + side).normalize_or_zero() * backoff);
                    self.move_goal(arena, a, b(turn_pt.x), b(turn_pt.y), None)?;
                    let fl = self.flight_mut(a)?;
                    fl.set_word(0x18, cruise);
                    fl.set_word(0x80, cruise);
                }
                _ => {
                    // Phase 0 / 4: approach target at cruise altitude.
                    self.set_attack(arena, a, 0x24, b(tp.x));
                    self.set_attack(arena, a, 0x28, b(tp.y));
                    self.set_attack(arena, a, 0x2c, b(self.world.map.height_at(tp.truncate())));
                    self.follow_object(arena, a, t)?;
                    let fl = self.flight_mut(a)?;
                    fl.set_word(0x18, cruise);
                    fl.set_word(0x80, cruise);
                }
            }
            return Ok(());
        }
        self.follow_object(arena, a, t)?;
        let fl = self.flight_mut(a)?;
        fl.set_word(0x18, cruise);
        fl.set_word(0x80, cruise);
        Ok(())
    }

    /// 0x51A670(object) on the move state: activated in place unless
    /// running, +0x14 = the object, +0x18..+0x20 its position, 0x518A30(1),
    /// +0x30 = 0.
    fn follow_object(&mut self, arena: &mut Arena, a: ActorId, t: ActorId) -> Result<bool> {
        let state = self.state_at(a, off::MOVE)?;
        if arena.state(state)?.status != 2 && !aa_mind::activate(state, 0, arena, self)? {
            return Ok(false);
        }
        let g = self.gtid(t);
        self.set_word(arena, a, off::MOVE + 0x14, g);
        let [x, y, z] = self.position3(t);
        self.set_word(arena, a, off::MOVE + 0x18, x);
        self.set_word(arena, a, off::MOVE + 0x1c, y);
        self.set_word(arena, a, off::MOVE + 0x20, z);
        self.lead_target(arena, a, true)?;
        self.set_byte(a, off::MOVE + 0x30, 0);
        Ok(true)
    }

    /// 0x518A30: update the move goal with the moving target's lead.
    pub(super) fn lead_target(&mut self, arena: &mut Arena, a: ActorId, force: bool) -> Result<()> {
        aa_movement::aircraft_follow_target::follow_target(&mut Attack { host: self, arena, a }, force, PC)
            .map(|_| ())
            .map_err(|e| fail(format!("0x518A30: {e}")))
    }

    /// 0x51B4C0: the phase steps on (1 sets the retarget flag first); an
    /// idle result lands the flight (+0x10 = 0, 0x55E1B0), a busy one
    /// re-plans and lets the move state think; then the Mind thinks at once.
    fn phase_step(&mut self, arena: &mut Arena, a: ActorId) -> Result<()> {
        let phase = self.attack_word(arena, a, 0x30);
        if phase == 1 {
            self.set_byte(a, off::ATTACK + 0x14, 1);
        }
        if self.byte(a, off::ATTACK + 0x14) != 0 {
            self.set_byte(a, off::ATTACK + 0x14, 0);
            let next = match phase {
                0 | 4 => 1,
                1 | 2 => 3,
                3 => 4,
                _ => 0,
            };
            self.set_attack(arena, a, 0x30, next);
            if next == 0 || next == 4 {
                self.flight_mut(a)?.set_byte(0x10, 0);
                self.clear_path(a)?;
            } else {
                self.plan(arena, a)?;
            }
        }
        let phase = self.attack_word(arena, a, 0x30);
        if phase != 0 && phase != 4 {
            self.move_think(arena, a)?;
        }
        aa_mind::World::schedule(self, mind_id(a), 0x38d1_b717, 0, arena)
    }

    /// 0x51B290(&distance): the distance of the attack point ahead along
    /// the heading (planar for a bomber, 3D with the target otherwise),
    /// then the ability pick (0x51A260). A usable ability with the point at
    /// least 0.9 ahead arms the release: flight +0x98..+0xA0 (a point) or
    /// +0x94 (a target), and +0xA4 the ability. False when no ability can
    /// ever be used (code 3).
    fn release_check(&mut self, arena: &mut Arena, a: ActorId) -> Result<(bool, u32)> {
        aa_mind::aai_attack_release::release(&mut Attack { host: self, arena, a }, PC)
    }

    /// 0x51A260 GetValidAbility: every ability's 0x4C8F20 outcome as 0 use,
    /// 1 wait (recharging, or out of mana with mana regeneration), 2 move
    /// (out of range, with a Mover), 3 never; the best kept: a usable one
    /// beats the rest, a moving one a waiting one. Pursuit favors longer
    /// range. Other ties use ability priority, shorter range and a coin toss.
    pub(super) fn valid_ability(&mut self, a: ActorId, target: Option<ActorId>, point: Vec3, bombard_only: bool) -> (u32, Option<usize>) {
        let count = self.def(a).weapons.len();
        let mut best: Option<usize> = None;
        let mut best_status = 3u32;
        for i in 0..count {
            let w = self.def(a).weapons[i].clone();
            if bombard_only && w.flags & 0x8 == 0 {
                continue;
            }
            let s = match flight::ability_status(self.world, a, i, target, point) {
                0 => 0,
                5 if self.def(a).has_component("MoverComponent") => 2,
                6 | 8 => 1,
                7 => {
                    if self.def(a).mana_regeneration != 0.0 {
                        1
                    } else {
                        3
                    }
                }
                _ => continue,
            };
            let Some(b0) = best else {
                best = Some(i);
                best_status = s;
                continue;
            };
            let same_class = best_status == s || (best_status != 0 && s != 0 && best_status != 2 && s != 2);
            if !same_class {
                // A usable best stays; a usable new one wins; then a moving one.
                if best_status == 0 {
                    continue;
                }
                if s == 0 || (best_status != 2 && s == 2) {
                    best = Some(i);
                    best_status = s;
                }
                continue;
            }
            // 0x4C81C0 reads the local ability priority. Recharge has
            // already been considered in the admission status above.
            let previous = &self.def(a).weapons[b0];
            let rn = crate::combat::effective_range(self.world, a, &w);
            let rb = crate::combat::effective_range(self.world, a, previous);
            let pick_new = if s == 2 {
                rn > rb
            } else if w.priority != previous.priority {
                w.priority > previous.priority
            } else if rn != rb {
                rn < rb
            } else {
                self.world.random_u32_at(crate::trace::sites::AIRCRAFT_COIN) & 1 != 0
            };
            if pick_new {
                best = Some(i);
                best_status = s;
            }
        }
        (best_status, best)
    }
}

impl aai_attack::AirAttackThinkWorld for Host<'_> {
    fn is_organization(&mut self, gtid: u32) -> Result<Option<bool>> {
        Ok(match self.world.ids.thing(gtid) {
            Some(crate::ids::Thing::Org(_)) => Some(true),
            Some(crate::ids::Thing::Actor(_)) => Some(false),
            _ => None,
        })
    }
    fn attack_word(&mut self, state: StateId, offset: u32) -> Result<u32> {
        let (a, o) = self.owner(state)?;
        Ok(self.hosted.get(&a).and_then(|h| h.words.get(&(o + offset))).copied().unwrap_or(0))
    }
    fn set_attack_word(&mut self, state: StateId, offset: u32, bits: u32) -> Result<()> {
        let (a, o) = self.owner(state)?;
        if let Some(h) = self.hosted.get_mut(&a) {
            h.words.insert(o + offset, bits);
        }
        Ok(())
    }
    fn attack_byte(&mut self, state: StateId, offset: u32) -> Result<u8> {
        let (a, o) = self.owner(state)?;
        Ok(self.byte(a, o + offset))
    }
    fn set_attack_byte(&mut self, state: StateId, offset: u32, value: u8) -> Result<()> {
        let (a, o) = self.owner(state)?;
        self.set_byte(a, o + offset, value);
        Ok(())
    }
    fn mind_byte(&mut self, mind: MindId, offset: u32) -> Result<u8> {
        Ok(self.byte(mind.0, offset))
    }
    /// 0x55E660: a formation follower, excluding the leader itself.
    fn flight_airborne(&mut self, mind: MindId) -> Result<bool> {
        Ok(flight::following_leader(self.world, mind.0))
    }
    fn flight_reset_28(&mut self, mind: MindId) -> Result<()> {
        self.clear_path(mind.0)
    }
    /// 0x5685B0: the group's first member when it resolves.
    fn group_5685b0(&mut self, group: u32) -> Result<Option<u32>> {
        let first = self.world.books.groups.get(&group).and_then(|m| m.members.first().copied());
        Ok(first.filter(|&m| self.world.actors.get(m as usize).is_some_and(|x| !x.removed)))
    }
    /// The object's Mind virtual +0x4C (0x5189B0): its attack state's +0x18
    /// target while that state runs.
    fn object_mind_4c(&mut self, object: u32) -> Result<Option<u32>> {
        if !self.aircraft_status.get(&object).is_some_and(|s| s.attacking) {
            return Ok(None);
        }
        let g = self.hosted.get(&object).and_then(|h| h.words.get(&(off::ATTACK + 0x18))).copied().unwrap_or(0);
        Ok(self.lookup(g))
    }
    fn attack_518c40(&mut self, state: StateId, arena: &mut Arena) -> Result<()> {
        let (a, _) = self.owner(state)?;
        self.retarget(arena, a)
    }
    fn attack_51a920(&mut self, state: StateId, arena: &mut Arena) -> Result<()> {
        let (a, _) = self.owner(state)?;
        self.plan(arena, a)
    }
    fn attack_51b0c0(&mut self, state: StateId, arena: &mut Arena) -> Result<()> {
        let (a, _) = self.owner(state)?;
        aa_mind::aai_attack_aim::aim(&mut Attack { host: self, arena, a }, PC)
    }
    fn attack_51b4c0(&mut self, state: StateId, arena: &mut Arena) -> Result<()> {
        let (a, _) = self.owner(state)?;
        self.phase_step(arena, a)
    }
    fn attack_51b290(&mut self, state: StateId, arena: &mut Arena) -> Result<(bool, u32)> {
        let (a, _) = self.owner(state)?;
        self.release_check(arena, a)
    }
    /// 0x4F0E50(&xy, 0x123): the ground height.
    fn ground_height(&mut self, xy: [u32; 2], _flags: u32) -> Result<Binary> {
        num(self.world.map.height_at(Vec2::new(f(xy[0]), f(xy[1]))))
    }
    fn actor_virtual_18(&mut self, mind: MindId) -> Result<Binary> {
        num(self.speed_now(mind.0))
    }
    fn object_virtual_18(&mut self, object: u32) -> Result<Binary> {
        num(self.speed_now(object))
    }
    fn object_virtual_104(&mut self, object: u32) -> Result<Binary> {
        // 0x4CEEA0 reads Mover +0x28. The target's active formation,
        // stance and upgrades affect the delay between attack checks
        // even when the target is currently stationary.
        num(crate::movement::actor_max_speed(self.world, object))
    }
    /// 0x516BA0(x, y, 0) on the move state.
    fn move_to_point(&mut self, mind: MindId, point: [u32; 3], arena: &mut Arena) -> Result<()> {
        self.move_goal(arena, mind.0, point[0], point[1], None).map(|_| ())
    }
}

/// The cruise a Think writes when it reads the half-cruise floor
/// (kept for the dog-fight branches).
#[allow(dead_code)]
const CRUISE_SCALES: [f32; 3] = [HALF, MINUS_HALF, BACKOFF];

/// Adapter for the aircraft's pursuit, aim and release. The three routines
/// use the same mover and state, but store intermediate values differently.
struct Attack<'h, 'w> {
    host: &'h mut Host<'w>,
    arena: &'h mut Arena,
    a: ActorId,
}

impl Attack<'_, '_> {
    fn xy(&self, actor: ActorId) -> [u32; 2] {
        let [x, y, _] = self.host.position3(actor);
        [x, y]
    }
    fn move_word(&self, offset: u32) -> u32 {
        self.host.word(self.arena, self.a, off::MOVE + offset)
    }
}

impl aa_movement::aircraft_follow_target::FollowTargetWorld for Attack<'_, '_> {
    type Object = ActorId;
    fn followed(&mut self) -> MoveResult<ActorId> {
        self.host.lookup(self.move_word(0x14)).ok_or_else(|| aa_movement::Error::World("no aircraft follow target".into()))
    }
    fn object_position(&mut self, t: ActorId) -> MoveResult<[u32; 2]> {
        Ok(self.xy(t))
    }
    fn set_followed_position(&mut self, xy: [u32; 2]) -> MoveResult<()> {
        self.host.set_word(self.arena, self.a, off::MOVE + 0x38, xy[0]);
        self.host.set_word(self.arena, self.a, off::MOVE + 0x3c, xy[1]);
        Ok(())
    }
    fn destination(&mut self) -> MoveResult<[u32; 3]> {
        Ok([0x18, 0x1c, 0x20].map(|k| self.move_word(k)))
    }
    fn owner_position(&mut self) -> MoveResult<[u32; 2]> {
        Ok(self.xy(self.a))
    }
    fn owner_radius(&mut self) -> MoveResult<Binary> {
        Ok(Binary::from_f32_bits(b(self.host.radius(self.a)))?)
    }
    fn object_radius(&mut self, t: ActorId) -> MoveResult<Binary> {
        Ok(Binary::from_f32_bits(b(self.host.radius(t)))?)
    }
    fn object_speed(&mut self, t: ActorId) -> MoveResult<Binary> {
        // An order may arrive before takeoff. The queued aircraft has no
        // speed yet, so defer prediction until it resumes the order.
        let speed = if self.host.speed_now(self.a) == 0.0 { 0.0 } else { self.host.speed_now(t) };
        Ok(Binary::from_f32_bits(b(speed))?)
    }
    fn owner_speed(&mut self) -> MoveResult<Binary> {
        Ok(Binary::from_f32_bits(b(self.host.speed_now(self.a)))?)
    }
    fn object_heading(&mut self, t: ActorId) -> MoveResult<[u32; 2]> {
        Ok(self.host.heading(t))
    }
    fn commanded(&mut self) -> MoveResult<[u32; 2]> {
        Ok([self.move_word(0x40), self.move_word(0x44)])
    }
    fn retarget(&mut self, xy: [u32; 2]) -> MoveResult<()> {
        let t = self.host.lookup(self.move_word(0x14));
        self.host.move_goal(self.arena, self.a, xy[0], xy[1], t)
            .map(|_| ())
            .map_err(|e| aa_movement::Error::World(format!("{e:?}")))
    }
}

impl aa_mind::aai_attack_aim::AttackAimWorld for Attack<'_, '_> {
    type Object = ActorId;
    fn target(&mut self) -> Result<ActorId> {
        self.host.attack_target(self.arena, self.a).ok_or_else(|| fail("0x51B0C0 without a target"))
    }
    fn object_position(&mut self, t: ActorId) -> Result<[u32; 2]> {
        Ok(self.xy(t))
    }
    fn owner_position(&mut self) -> Result<[u32; 2]> {
        Ok(self.xy(self.a))
    }
    fn owner_speed(&mut self) -> Result<Binary> {
        num(self.host.speed_now(self.a))
    }
    fn object_speed(&mut self, t: ActorId) -> Result<Binary> {
        num(self.host.speed_now(t))
    }
    fn object_heading(&mut self, t: ActorId) -> Result<[u32; 2]> {
        Ok(self.host.heading(t))
    }
    fn set_aim_point(&mut self, point: [u32; 3]) -> Result<()> {
        for (k, word) in [0x24, 0x28, 0x2c].into_iter().zip(point) {
            self.host.set_attack(self.arena, self.a, k, word);
        }
        Ok(())
    }
    fn previous_point(&mut self) -> Result<[u32; 2]> {
        Ok([0x3c, 0x40].map(|k| self.host.attack_word(self.arena, self.a, k)))
    }
    fn owner_reach(&mut self) -> Result<Binary> {
        num(flight::top_speed(self.host.world, self.a))
    }
    fn flight_byte_90(&mut self) -> Result<u8> {
        Ok(self.host.flight(self.a)?.circling)
    }
    fn flight_word_34(&mut self) -> Result<u32> {
        Ok(self.host.flight(self.a)?.word(0x34).unwrap_or(0))
    }
    fn retarget_pending(&mut self) -> Result<u8> {
        Ok(self.host.byte(self.a, off::ATTACK + 0x14))
    }
    fn plan(&mut self) -> Result<()> {
        self.host.plan(self.arena, self.a)
    }
}

impl aa_mind::aai_attack_release::AttackReleaseWorld for Attack<'_, '_> {
    type Object = ActorId;
    type Ability = usize;
    fn dogfighter(&mut self) -> Result<u8> {
        Ok(self.host.byte(self.a, 0x1d0))
    }
    fn target_slot(&mut self) -> Result<Option<ActorId>> {
        Ok(self.host.attack_target(self.arena, self.a))
    }
    fn object_position(&mut self, object: Option<ActorId>) -> Result<[u32; 3]> {
        object.map(|t| self.host.position3(t)).ok_or_else(|| fail("0x51B290 without a target"))
    }
    fn owner_position(&mut self) -> Result<[u32; 3]> {
        Ok(self.host.position3(self.a))
    }
    /// The owner's +0x2C..+0x34 heading words as its flight Mover keeps them.
    fn owner_heading(&mut self) -> Result<[u32; 3]> {
        let mover = self.host.world.books.actor(self.a).and_then(|x| x.flight_mover.as_ref()).ok_or_else(|| fail("0x51B290 without a flight Mover"))?;
        Ok(mover.facing.map(b))
    }
    fn aim_point(&mut self) -> Result<[u32; 3]> {
        Ok([self.host.attack_word(self.arena, self.a, 0x24), self.host.attack_word(self.arena, self.a, 0x28), self.host.attack_word(self.arena, self.a, 0x2c)])
    }
    /// 0x4453A0 in place on the stored difference.
    fn normalize3(&mut self, v: [u32; 3]) -> Result<[u32; 3]> {
        let mut d = v.map(f);
        aa_movement::falling::normalize(&mut d, PC).map_err(|e| fail(format!("0x4453A0: {e:?}")))?;
        Ok(d.map(b))
    }
    /// 0x409230 in place on the stored difference.
    fn normalize2(&mut self, v: [u32; 2]) -> Result<[u32; 2]> {
        let mut d = [f(v[0]), f(v[1])];
        aa_movement::transport_drop::normalize2(&mut d, PC).map_err(|e| fail(format!("0x409230: {e:?}")))?;
        Ok([b(d[0]), b(d[1])])
    }
    fn pick_ability(&mut self, slot: Option<ActorId>, aim: [u32; 3]) -> Result<(u32, Option<usize>)> {
        Ok(self.host.valid_ability(self.a, slot, Vec3::new(f(aim[0]), f(aim[1]), f(aim[2])), false))
    }
    fn attack_object_byte(&mut self) -> Result<u8> {
        Ok(self.host.byte(self.a, off::ATTACK + 0x20))
    }
    fn target_gtid(&mut self) -> Result<u32> {
        Ok(self.host.attack_word(self.arena, self.a, 0x18))
    }
    fn arm_object(&mut self, gtid: u32) -> Result<()> {
        self.host.flight_mut(self.a)?.attack_target = gtid;
        Ok(())
    }
    fn arm_point(&mut self, point: [u32; 3]) -> Result<()> {
        self.host.flight_mut(self.a)?.attack_point = [f(point[0]), f(point[1]), f(point[2])];
        Ok(())
    }
    fn arm_ability(&mut self, ability: Option<usize>) -> Result<()> {
        self.host.flight_mut(self.a)?.pending_ability = ability.map(|i| aa_movement::aircraft::AbilityKey(i as u32));
        Ok(())
    }
}

#[test]
fn attack_delay_reads_a_stationary_targets_modified_speed_cap() {
    use crate::data::{Def, GameData, Modifier, PropertyDef, StanceDef};
    use aai_attack::AirAttackThinkWorld;

    let mut data = GameData::default();
    data.defs.push(Def {
        health: 100., speed_max: 3.,
        stances: vec![StanceDef { health: 1., property: Some("slow".into()), ..Default::default() }],
        ..Default::default()
    });
    data.properties.insert("slow".into(), PropertyDef {
        modifiers: vec![Modifier { kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount: -0.25, ..Default::default() }],
        ..Default::default()
    });
    let mut w = World::empty(data.into(), Default::default(), 1);
    let t = w.spawn_actor(0, None, Vec3::ZERO, 0.);
    assert_eq!(w.actors[t as usize].motion.speed, 0.);
    let speed = with_host(&mut w, |_, host| host.object_virtual_104(t)).unwrap();
    assert_eq!(speed.store_f32().unwrap(), 2.25f32.to_bits());
}
