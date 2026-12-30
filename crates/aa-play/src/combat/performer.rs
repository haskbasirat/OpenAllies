//! The PerformerComponent's ability lifecycle on the port (`aa_combat::performer`):
//! `0x57F290` start, `0x57ED20` begin (the animation draw `0x4C8170`), the use frame
//! `0x57E8C0`, the animation's end, the reload, and `0x57DC90` telling the Mind.
//!
//! An element in the Kill or Bombard state of its hosted Mind (`crate::movement`'s
//! element fight) and repair tasks use this scheduler. Lone-actor attacks and
//! Defender actions retain their separate paths.
//!
//! The timed events (`0x50ACC0`, `0x50AD20`, `0x50AC00`) run on `world.sched`
//! Queue 0 (`EVERY_TICK`, `0x57F8A0`) and Queue 3 (`DEFERRED`, `0x57F040`).
//! **Renditions:** the actor is taken to have no animator (the view reads the
//! events, not the cues). Ability timing uses the actor's current Character set.
use super::{CombatState, alive};
use crate::scheduler::{DEFERRED, EVERY_TICK, Owner};
use crate::world::{ActorId, World};
use aa_body::F32;
use aa_combat::performer::{self as port, Actor, Animation, Context, Start};
use aa_numeric::{Precision, math};

const PC: Precision = Precision::Double53;
/// Component slot of the PerformerComponent (`aa-rules` COMPONENTS bit 5).
pub const SLOT: u8 = 5;
/// Performer update +8, queue 0 data=1 (0x57F8A0 -> 0x57EF00).
const TURRETS: u32 = 1;
/// binary32 `+10`: nothing is running.
pub const DONE: i32 = 4;

/// One actor's Performer: the port's fields and active-component status.
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub state: Option<port::Performer>,
    /// The Performer is the actor's active component (`+E4`): from its start until the
    /// Mover or the Character takes over, past the end of the ability.
    pub current: bool,
    /// Performer `+0x34`: the last ability started (`0x57F3AF`), kept across
    /// completion/deactivation and restored by `Performer::Load` (`0x57FA2E`).
    pub last_ability: Option<usize>,
}

impl Run {
    /// `0x535257..0x53526E`: active component (`0x4DB0F0`) and `+10 != 4` (`0x535240` waits for it).
    pub fn running(&self) -> bool {
        self.current && self.state.as_ref().is_some_and(|s| s.stage != DONE)
    }
    /// The ability being used, for the view and the state tables.
    pub fn active(&self) -> Option<usize> {
        if !self.current {
            return None;
        }
        self.state.as_ref().filter(|s| s.stage != DONE).and_then(|s| s.active_ability).map(|a| a as usize)
    }
}

fn fresh(world: &World, id: ActorId) -> port::Performer {
    let def = world.data.def(world.actors[id as usize].def);
    port::Performer {
        owner: id,
        stage: DONE,
        abilities: def.weapons.iter().enumerate().filter(|(_, w)| !w.defender).map(|(i, _)| i as u32).collect(),
        mana: F32::ZERO,
        target_id: 0,
        target_position: [F32::ZERO; 2],
        active_ability: None,
        active_index: -1,
        started_at: F32::ZERO,
        animation_length: F32::ZERO,
        event_kind: 1,
        animation: None,
        turret_index: -1,
    }
}

fn invalid<T>(what: &'static str) -> aa_combat::Result<T> {
    Err(aa_combat::Error::Invalid(what))
}

struct Host<'a> {
    world: &'a mut World,
    st: &'a mut CombatState,
    id: ActorId,
    current: bool,
    flushed_stance: bool,
    variant: u32,
}

/// 0x4D0720 / 0x45E690. Resolve the stance while its organization and health
/// modifiers are available, before an ability can flush a deferred change.
fn actor_variant(world: &mut World, st: &mut CombatState, id: ActorId) -> u32 {
    let def = world.actors[id as usize].def;
    if world.data.def(def).character.as_ref().is_none_or(|c| c.aspect_ids.is_empty()) {
        return u32::MAX;
    }
    std::mem::swap(&mut world.combat, st);
    let variant = crate::movement::stance(world, id)
        .and_then(|stance| stance.aspect.as_ref())
        .and_then(|aspect| world.data.def(def).character.as_ref()?.aspect_ids.iter().position(|id| id == aspect));
    std::mem::swap(&mut world.combat, st);
    variant.map_or(u32::MAX, |i| i as u32)
}

impl Host<'_> {
    fn weapon(&self, ability: u32) -> aa_combat::Result<&crate::data::Weapon> {
        match self.world.data.def(self.world.actors[self.id as usize].def).weapons.get(ability as usize) {
            Some(w) => Ok(w),
            None => invalid("ability outside the definition's list"),
        }
    }
}

/// An animation handle: the ability and its clip.
fn clip_handle(ability: u32, clip: u32) -> u32 {
    (ability << 16) | (clip & 0xffff)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aa_combat::performer::World as _;
    use crate::data::{Def, GameData, Weapon};
    use glam::Vec3;
    use std::sync::Arc;

    #[test]
    fn aiming_preserves_the_direction_of_the_next_mover_turn() {
        // Farmhouses: a halftrack turns after changing infantry targets.
        // Reconstructing the aim from yaw displaced it on the next arc.
        let def = Def { health: 250., speed_max: 4.5, turn_type: 2, turn_radius: 2., ..Default::default() };
        let mut world = World::empty(Arc::new(GameData { defs: vec![def], ..Default::default() }), Arc::default(), 1);
        let id = world.spawn_actor(0, None, Vec3::ZERO, 0.);
        let mut st = CombatState::default();
        st.prepare(&mut world);
        let mut host = Host { world: &mut world, st: &mut st, id, current: false, flushed_stance: false, variant: u32::MAX };
        let direction = [-3.5843658_f32, -2.8245058].map(|n| F32(n.to_bits()));
        host.face_direction(id, direction).unwrap();
        world.combat = st;
        crate::movement::tick(&mut world);
        let got = crate::movement::member_facing(&world, id);
        assert_eq!(got.to_array().map(f32::to_bits), [0xbf49_12c5, 0xbf1e_727c]);
        world.actors[id as usize].facing = 0.;
        crate::movement::tick(&mut world);
        assert_eq!(crate::movement::member_facing(&world, id), glam::Vec2::X);
    }

    #[test]
    fn a_salvo_reenters_the_performer_with_one_live_turret_update() {
        use crate::trace::SKind;
        let def = Def { health: 100., turrets: vec![Default::default(); 2], ..Default::default() };
        let mut world = World::empty(Arc::new(GameData { defs: vec![def], ..Default::default() }), Arc::default(), 1);
        let id = world.spawn_actor(0, None, Vec3::ZERO, 0.);
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        st.actors[id as usize].turrets[0].active = true;
        let mut state = fresh(&world, id);
        let mut host = Host { world: &mut world, st: &mut st, id, current: false, flushed_stance: false, variant: u32::MAX };
        host.world.trace.record(true);
        assert!(host.activate(&mut state).unwrap());
        assert!(host.activate(&mut state).unwrap());
        let sites: Vec<_> = host.world.trace.entries().filter_map(|(_, k, _)| match k {
            SKind::RngGetter(site) => Some(site),
            _ => None,
        }).collect();
        assert_eq!(sites, ["queue 0 from 57dc7e", "queue 0 from 57dce2", "queue 0 from 57dc7e"]);
        let owner = Owner::Component(id, SLOT);
        assert_eq!(host.world.sched.entries(EVERY_TICK).into_iter().flatten().filter(|&o| o == owner).count(), 1);
    }

    #[test]
    fn completed_attack_holds_its_clip_until_the_next_component_takes_over() {
        let defs = vec![Def { health: 200.0, ..Default::default() }];
        let mut world = World::empty(Arc::new(GameData { defs, ..Default::default() }), Arc::default(), 1);
        let id = world.spawn_actor(0, None, Vec3::ZERO, 0.0);
        let mut state = fresh(&world, id);
        state.stage = DONE;
        let held = |w: &World| crate::movement::in_non_interruptible_anim(w, id);
        let run = &mut world.combat.actors[id as usize].performer;
        run.current = true;
        run.state = Some(state);
        assert!(!held(&world));
        world.combat.actors[id as usize].performer.state.as_mut().unwrap().animation = Some(1);
        assert!(held(&world));
        assert!(!world.combat.actors[id as usize].performer.running());
        left_current(&mut world, id);
        assert!(!held(&world));
    }

    #[test]
    fn area_use_after_target_death_uses_center_until_removal_then_saved_point() {
        let weapons = vec![
            Weapon { area: 2.0, ..Default::default() },
            Weapon { volley_area: 0.1, ..Default::default() },
            Weapon { flags: 0x20, ..Default::default() },
            Weapon::default(),
        ];
        let defs = vec![Def { weapons, health: 20.0, ..Default::default() }];
        let data = Arc::new(GameData { defs, ..Default::default() });
        let mut world = World::empty(data, Arc::default(), 1);
        let id = world.spawn_actor(0, None, Vec3::ZERO, 0.0);
        let target = world.spawn_actor(0, None, Vec3::new(6.0, 9.0, 2.0), 0.0);
        let mut state = fresh(&world, id);
        state.target_id = target + 1;
        state.target_position = [2.0f32, 7.0].map(|v| F32(v.to_bits()));
        let mut st = std::mem::take(&mut world.combat);
        world.actors[target as usize].alive = false;
        let mut host = Host { world: &mut world, st: &mut st, id, current: true, flushed_stance: false, variant: u32::MAX };
        for removed in [false, true] {
            host.world.actors[target as usize].removed = removed;
            for ability in 0..4 {
                let mut context = Context::new(1);
                port::fill_context(&state, &mut context, &host).unwrap();
                assert_eq!(context.target, (!removed).then_some(target));
                assert_ne!(host.can_use(ability, &mut context, true).unwrap(), 0);
                let result = host.can_use(ability, &mut context, false).unwrap();
                if ability == 3 {
                    assert_ne!(result, 0);
                } else {
                    assert_eq!(result, 0);
                    assert_eq!(context.target, None);
                    let xy = if removed { [2.0, 7.0] } else { [6.0, 9.0] };
                    assert_eq!(context.target_position.map(|f| f32::from_bits(f.0)), [xy[0], xy[1], 0.0]);
                }
            }
        }
    }
}

impl port::World for Host<'_> {
    fn enabled(&self, _: u32) -> aa_combat::Result<bool> {
        Ok(true)
    }
    fn actor(&self, handle: u32) -> aa_combat::Result<Actor> {
        let Some(a) = self.world.actors.get(handle as usize) else { return invalid("actor outside the world") };
        Ok(Actor { id: handle + 1, position: [F32(a.pos.x.to_bits()), F32(a.pos.y.to_bits()), F32(a.pos.z.to_bits())] })
    }
    fn resolve_id(&self, id: u32) -> aa_combat::Result<Option<u32>> {
        // A dying body still resolves until its removal. fill_context needs
        // the current center, falling back to the stored point after removal.
        Ok(id.checked_sub(1).filter(|&t| self.world.actors.get(t as usize).is_some_and(|a| !a.removed)))
    }
    /// 0x4C8F20 converts a dead target into a point for area abilities.
    fn can_use(&mut self, ability: u32, context: &mut Context, check_range: bool) -> aa_combat::Result<u32> {
        let w = self.weapon(ability)?;
        if check_range && context.event_kind == 3 && context.target.is_none() {
            let [x, y, _] = context.target_position.map(|v| f32::from_bits(v.0));
            let recharging = self.world.actors[self.id as usize].combat.recharge.get(ability as usize).is_some_and(|&r| r > 0.0);
            return Ok(u32::from(recharging || !super::tasks::bombard_at(self.world, self.id, w, glam::Vec2::new(x, y))));
        }
        if !check_range && context.target.is_none_or(|t| !alive(self.world, t)) {
            if !super::accepts_location(w) || super::tasks::heals(w) {
                return Ok(1);
            }
            context.target = None;
            return Ok(0);
        }
        let Some(target) = context.target else { return Ok(1) };
        if super::tasks::heals(w) {
            return Ok(u32::from(!super::tasks::repair_allowed(self.world, self.st, self.id, ability as usize, target, check_range)));
        }
        Ok(super::admission_with(self.world, self.st, self.id, ability as usize, target, check_range))
    }
    /// `0x4DB0E0` -> `0x4CFC10(Performer)` -> `0x4DB080` (Character leaves) and `0x57DC60`:
    /// with `+5C` on, its update registers again.
    fn activate(&mut self, _: &mut port::Performer) -> aa_combat::Result<bool> {
        let i = self.id as usize;
        crate::character::mover_started(self.world, self.id);
        self.world.set_activity(self.id, crate::world::Activity::Attacking);
        // 4CFC59 calls Leave even when this same component is starting
        // another ability. A salvo with pending turret updates therefore
        // registers once on Leave and again on Enter (4CFC70).
        let pending = super::turrets_pending(&self.st.actors[i]);
        if self.current {
            refresh_registration(self.world, self.id, pending, "queue 0 from 57dce2");
        }
        self.current = true;
        refresh_registration(self.world, self.id, pending, "queue 0 from 57dc7e");
        Ok(true)
    }
    /// `0x57DD90`.
    fn track_target(&mut self, _: &mut port::Performer, start: Start, point: [F32; 2]) -> aa_combat::Result<()> {
        let at = glam::Vec2::new(f32::from_bits(point[0].0), f32::from_bits(point[1].0));
        super::other_turrets_aim(self.world, self.st, self.id, Some(start.ability as usize), start.event_kind, start.target, at);
        Ok(())
    }
    fn ability_turret(&self, ability: u32) -> aa_combat::Result<i32> {
        Ok(self.weapon(ability)?.turret)
    }
    /// `0x4C81D0`.
    fn ability_uses_turret(&self, ability: u32) -> aa_combat::Result<bool> {
        Ok(self.weapon(ability)?.turret >= 0)
    }
    /// `0x45DC50`: the turret can turn (`0x4C7620`).
    fn turret_turn_required(&self, owner: u32, index: i32) -> aa_combat::Result<bool> {
        let def = self.world.data.def(self.world.actors[owner as usize].def);
        Ok(usize::try_from(index).ok().and_then(|i| def.turrets.get(i)).is_some_and(super::turret_can_turn))
    }
    fn clear_turret_pending(&mut self, _: &mut port::Performer, index: i32) -> aa_combat::Result<()> {
        // 0x57F443: the ability's own data=0 tick now aims this turret.
        if let Some(t) = self.st.actors[self.id as usize].turrets.get_mut(index as usize) {
            t.aim = None;
        }
        Ok(())
    }
    fn has_mover(&self, owner: u32) -> aa_combat::Result<bool> {
        Ok(self.world.data.def(self.world.actors[owner as usize].def).speed_max > 0.0)
    }
    /// `0x4EEBE0`.
    fn face_direction(&mut self, owner: u32, direction: [F32; 2]) -> aa_combat::Result<()> {
        let (x, y) = (f32::from_bits(direction[0].0), f32::from_bits(direction[1].0));
        let yaw = math::atan2(y, x);
        let unit = aa_combat::launch_point::normalize(direction, PC)?.map(|v| f32::from_bits(v.0));
        self.world.actors[owner as usize].facing = yaw;
        self.st.actors[owner as usize].pending_facing = Some((yaw, glam::Vec2::from_array(unit)));
        Ok(())
    }
    /// `0x57ED2C`: `GWorld + 0xE0` (begin of current tick).
    fn now(&self) -> aa_combat::Result<F32> {
        Ok(F32(self.world.clock.begin.0))
    }
    fn ability_event(&mut self, _: &mut port::Performer, _: u32, _: u32, _: &mut Context) -> aa_combat::Result<()> {
        Ok(())
    }
    fn model_variant(&self, _: u32) -> aa_combat::Result<u32> {
        Ok(self.variant)
    }
    /// The animation lookup gets the world RNG before checking the clip
    /// list. Only a nonempty list advances it. The saved-battle trace
    /// shows consecutive getters with the same seed for the empty case.
    fn select_animation(&mut self, ability: u32, variant: u32) -> aa_combat::Result<Option<u32>> {
        let w = self.weapon(ability)?;
        let count = w.aspect_clips.get(variant as usize).unwrap_or(&w.attack_clips).len() as u32;
        self.world.trace.log(crate::trace::SKind::RngGetter(crate::trace::sites::ABILITY_ANIMATION), self.world.native_rng.state);
        if count == 0 {
            return Ok(None);
        }
        let word = self.world.native_rng.next_u32();
        Ok(Some(clip_handle(ability, word % count)))
    }
    fn keep_previous_animation(&self, ability: u32) -> aa_combat::Result<bool> {
        let flags = self.weapon(ability)?.flags;
        Ok(aa_animation::runtime::AbilityAnimations::<u32> { flags, ..Default::default() }.keep_previous())
    }
    fn animation_belongs_to(&self, ability: u32, variant: u32, animation: u32) -> aa_combat::Result<bool> {
        let w = self.weapon(ability)?;
        let clips = w.aspect_clips.get(variant as usize).unwrap_or(&w.attack_clips);
        Ok(animation >> 16 == ability && ((animation & 0xffff) as usize) < clips.len())
    }
    fn animation(&self, animation: u32) -> aa_combat::Result<Animation> {
        let w = self.weapon(animation >> 16)?;
        let clips = w.aspect_clips.get(self.variant as usize).unwrap_or(&w.attack_clips);
        let Some(c) = clips.get((animation & 0xffff) as usize) else { return invalid("animation outside its set") };
        Ok(Animation { length: F32(c[0].to_bits()), use_fraction: F32(c[1].to_bits()), cues: Vec::new() })
    }
    fn has_animator(&self, _: u32) -> aa_combat::Result<bool> {
        Ok(false)
    }
    fn play_animation(&mut self, _: &mut port::Performer, _: u32) -> aa_combat::Result<()> {
        // `0x57EDC2` -> `0x563770`: commit any deferred stance when the attack clip begins.
        self.flushed_stance = true;
        Ok(())
    }
    fn animator_begin(&mut self, _: &mut port::Performer) -> aa_combat::Result<()> {
        Ok(())
    }
    fn animator_use(&mut self, _: &mut port::Performer) -> aa_combat::Result<()> {
        Ok(())
    }
    fn animator_cue(&mut self, _: &mut port::Performer, _: i32) -> aa_combat::Result<()> {
        Ok(())
    }
    /// `0x57E030`: the ability's `+10` is the Performer's start (`+3C`), and the use.
    fn use_ability(&mut self, state: &mut port::Performer, ability: u32, context: &mut Context, _: Precision) -> aa_combat::Result<()> {
        let point = context.target.is_none().then(|| glam::Vec2::new(
            f32::from_bits(context.target_position[0].0), f32::from_bits(context.target_position[1].0),
        ));
        super::use_performed(self.world, self.st, self.id, ability as usize, context.target, point, f32::from_bits(state.started_at.0), context.event_kind);
        Ok(())
    }
    fn reload_time(&self, ability: u32) -> aa_combat::Result<F32> {
        Ok(F32(self.weapon(ability)?.reload_time.to_bits()))
    }
    fn idle_animation(&self, _: u32, _: u32) -> aa_combat::Result<Option<u32>> {
        Ok(None)
    }
    fn play_idle(&mut self, _: &mut port::Performer, _: u32, _: F32) -> aa_combat::Result<()> {
        self.flushed_stance = true;
        Ok(())
    }
    /// `0x57F052`: `actor + 0xE4 == performer`.
    fn active_component_is_self(&self, _: &port::Performer) -> aa_combat::Result<bool> {
        Ok(self.current)
    }
    fn actor_paused(&self, _: u32) -> aa_combat::Result<bool> {
        Ok(false)
    }
    /// `0x57DC90` -> Mind `+0x138` `0x52D9B0`: the Mind's next update is now.
    fn notify_finished(&mut self, state: &mut port::Performer) -> aa_combat::Result<()> {
        crate::movement::think_mind_in(self.world, state.owner, 0.0);
        Ok(())
    }
    /// `0x50AC00(event)` at `0x57F43E` on Queue 0 (`EVERY_TICK`), one draw.
    fn schedule_immediate(&mut self, _: &mut port::Performer, event: i32) -> aa_combat::Result<()> {
        self.world.schedule_periodic_at("queue 0 from 57f443", EVERY_TICK, Owner::Component(self.id, SLOT), event as u32);
        Ok(())
    }
    /// `0x50ACC0(delay, event)` on Queue 3 (`DEFERRED`).
    fn schedule_after(&mut self, _: &mut port::Performer, delay: F32, event: i32) -> aa_combat::Result<()> {
        self.world.schedule_after(DEFERRED, Owner::Component(self.id, SLOT), event as u32, f32::from_bits(delay.0));
        Ok(())
    }
    /// `0x50AD20(time, event)` on Queue 3 (`DEFERRED`).
    fn schedule_at(&mut self, _: &mut port::Performer, time: F32, event: i32) -> aa_combat::Result<()> {
        self.world.schedule_at(DEFERRED, Owner::Component(self.id, SLOT), event as u32, time.0);
        Ok(())
    }
    /// `0x50B1C0`: `aa_combat::performer::timed_event` case 0 calls `cancel_event(state, 0, false)`
    /// for native `0x57F0BD` (`push 0; push 0; call 0x50b1c0`, Queue 0 `EVERY_TICK`).
    fn cancel_event(&mut self, _: &mut port::Performer, event: i32, deferred: bool) -> aa_combat::Result<()> {
        let queue = if deferred { DEFERRED } else { EVERY_TICK };
        self.world.cancel_matching(Owner::Component(self.id, SLOT), queue, event as u32);
        Ok(())
    }
}

/// `0x57F290(ability, 1, target, null)`. False when the ability could not start.
pub(crate) fn start(world: &mut World, st: &mut CombatState, id: ActorId, weapon: usize, target: ActorId) -> bool {
    start_request(world, st, id, Start { ability: weapon as u32, event_kind: 1, target: Some(target), point: None })
}

pub(crate) fn start_bombard(world: &mut World, st: &mut CombatState, id: ActorId, weapon: usize, target: Option<ActorId>, point: Option<[u32; 2]>) -> bool {
    start_request(world, st, id, Start { ability: weapon as u32, event_kind: 3, target, point: point.map(|xy| xy.map(F32)) })
}

fn start_request(world: &mut World, st: &mut CombatState, id: ActorId, request: Start) -> bool {
    let i = id as usize;
    let mut run = std::mem::take(&mut st.actors[i].performer);
    let mut state = run.state.take().unwrap_or_else(|| fresh(world, id));
    let variant = actor_variant(world, st, id);
    let mut host = Host { world, st, id, current: run.current, flushed_stance: false, variant };
    let result = port::start(&mut state, request, &mut host, PC);
    run.current = host.current;
    run.state = Some(state);
    if matches!(result, Ok(true)) {
        run.last_ability = Some(request.ability as usize);
    }
    st.actors[i].performer = run;
    match result {
        Ok(started) => started,
        Err(e) => {
            world.books.minds.note(format!("performer {id}: {e}"));
            false
        }
    }
}

/// +5C is one periodic update shared by every turret. Queue position matters:
/// an earlier callback can remove itself and skip its successor this tick.
pub(super) fn schedule_turrets(world: &mut World, id: ActorId, site: &'static str) {
    let owner = Owner::Component(id, SLOT);
    if alive(world, id) && !world.sched.queues.has(owner.key(), EVERY_TICK, TURRETS) {
        world.schedule_periodic_at(site, EVERY_TICK, owner, TURRETS);
    }
}

fn refresh_registration(world: &mut World, id: ActorId, pending: bool, site: &'static str) {
    world.unschedule(Owner::Component(id, SLOT));
    if pending {
        schedule_turrets(world, id, site);
    }
}

/// Virtual +0x40 `0x57DCB0` from `0x4CFC80` or a Mover's activation `0x4CFC10`: unschedule
/// Performer events (`0x50B250`), leave active component; with `+5C` on, register update again.
pub(crate) fn left_current(world: &mut World, id: ActorId) {
    let i = id as usize;
    let was_current = world.combat.actors.get_mut(i).is_some_and(|c| std::mem::take(&mut c.performer.current));
    if !was_current {
        return;
    }
    let pending = world.combat.actors.get(i).is_some_and(super::turrets_pending);
    refresh_registration(world, id, pending, "queue 0 from 57dce2");
}

/// Death: unschedule both Queue-0 updates and all deferred events.
pub(crate) fn cancel(world: &mut World, st: &mut CombatState, id: ActorId) {
    world.unschedule(Owner::Component(id, SLOT));
    if let Some(a) = st.actors.get_mut(id as usize) {
        a.performer.current = false;
        if let Some(s) = a.performer.state.as_mut() {
            s.stage = DONE;
        }
        a.turret_draws.clear();
        for t in &mut a.turrets {
            t.active = false;
            t.aim = None;
        }
    }
}

/// Switching to Sleep or StartDying interrupts the action, but pending turrets still reset.
pub(crate) fn cancel_world(world: &mut World, id: ActorId) {
    left_current(world, id);
    if let Some(a) = world.combat.actors.get_mut(id as usize)
        && let Some(s) = a.performer.state.as_mut()
    {
        s.stage = DONE;
    }
}

/// Queue-0 Updatable Tick `0x57F8A0`: `data == 0` runs `0x57EE40` (Stage-0 turret aim check,
/// queuing Queue-3 `DEFERRED` `data = stage` at delay `0.0` once aimed or target gone).
pub(crate) fn deliver_periodic(world: &mut World, id: ActorId, data: u32) {
    // A reset registered by StartDying still occupies a real queue slot
    // while the body is present. Never run ability updates after death.
    let resetting_body = data == TURRETS && world.actors.get(id as usize).is_some_and(|a| !a.alive && !a.removed);
    if !alive(world, id) && !resetting_body {
        world.unschedule(Owner::Component(id, SLOT));
        return;
    }
    // 0x57F8A0: 0x4D03D0 (Properties +0x1C bit 1, PARALYZE) suspends periodic updates.
    if crate::special_ops::is_paralyzed(world, id) {
        return;
    }
    if data != 0 && data != TURRETS {
        return;
    }
    let i = id as usize;
    let mut st = std::mem::take(&mut world.combat);
    if st.actors.len() < world.actors.len() || st.orgs.len() < world.orgs.len() || st.rules.is_none() {
        st.prepare(world);
    }
    // BeginDeath cancels these events after the queue has finished. Removing
    // the current callback here would also skip the next actor's update.
    if st.actors[i].queued_death && !resetting_body {
        world.combat = st;
        return;
    }
    if data == TURRETS {
        // This callback also runs while a Mover or Character is current.
        super::turret_reset_tick(world, &mut st, i);
        if !super::turrets_pending(&st.actors[i]) {
            // 0x50B1C0(0, 1) must leave the stage-0 aim and deferred events intact.
            world.cancel_matching(Owner::Component(id, SLOT), EVERY_TICK, TURRETS);
        }
        world.combat = st;
        return;
    }
    if !st.actors[i].performer.running() {
        world.combat = st;
        return;
    }
    let mut run = std::mem::take(&mut st.actors[i].performer);
    let state = run.state.take().unwrap_or_else(|| fresh(world, id));
    let ready_stage = if state.stage == 0 {
        let on_target = match (state.target_id.checked_sub(1).filter(|&t| alive(world, t)), state.active_ability) {
            (Some(t), Some(ability)) => super::turret_ready(world, &mut st, i, ability as usize, t),
            (None, Some(ability)) if state.target_id == 0 && state.event_kind == 3 => {
                let point = glam::Vec2::from(state.target_position.map(|v| f32::from_bits(v.0)));
                super::turret_ready_at(world, &mut st, i, ability as usize, point)
            }
            _ => true,
        };
        super::turret_draws(world, &mut st, i);
        on_target.then_some(state.stage as u32)
    } else {
        None
    };
    run.state = Some(state);
    st.actors[i].performer = run;
    world.combat = st;
    if let Some(stage) = ready_stage {
        world.schedule_after(DEFERRED, Owner::Component(id, SLOT), stage, 0.0);
    }
}

/// Queue-3 Deferred callback `0x57F040`: dispatches `aa_combat::performer::timed_event`.
pub(crate) fn deliver_deferred(world: &mut World, id: ActorId, event: i32) {
    if !alive(world, id) {
        return;
    }
    let i = id as usize;
    // 0x57F040: while Performer is the active component (+0xE4) and 0x4D03D0
    // (PARALYZE) holds, defer the event by 0x38D1B717 (0.0001 s) and return.
    if world.combat.actors.get(i).is_some_and(|c| c.performer.current) && crate::special_ops::is_paralyzed(world, id) {
        world.schedule_after(DEFERRED, Owner::Component(id, SLOT), event as u32, f32::from_bits(0x38d1_b717));
        return;
    }
    let mut st = std::mem::take(&mut world.combat);
    if st.actors.len() < world.actors.len() || st.orgs.len() < world.orgs.len() || st.rules.is_none() {
        st.prepare(world);
    }
    // Deferred use frames (0x57F040) precede the death pass (0x4F65E4).
    // An earlier hit on this same update can queue the performer to die
    // without cancelling the action already being delivered. BeginDeath
    // cancels any remaining callbacks, and the alive check covers later ticks.
    let mut run = std::mem::take(&mut st.actors[i].performer);
    let mut state = run.state.take().unwrap_or_else(|| fresh(world, id));
    let variant = if event == 0 { actor_variant(world, &mut st, id) } else { u32::MAX };
    let mut host = Host { world, st: &mut st, id, current: run.current, flushed_stance: false, variant };
    let r = port::timed_event(&mut state, event, &mut host, PC);
    run.current = host.current;
    let flushed_stance = host.flushed_stance;
    if let Err(e) = r {
        world.books.minds.note(format!("performer {id}: {e}"));
        state.stage = DONE;
    }
    run.state = Some(state);
    st.actors[i].performer = run;
    world.combat = st;
    // 0x57F146 finishes without setting an animation. Only an actual
    // transition to a new clip (0x57EDC2 or 0x57F17C) applies the stance.
    if flushed_stance {
        crate::movement::flush_deferred_stance(world, id);
    }
}
