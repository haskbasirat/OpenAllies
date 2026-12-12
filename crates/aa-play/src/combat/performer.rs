//! The PerformerComponent's ability lifecycle on the port (`aa_combat::performer`):
//! `0x57F290` start, `0x57ED20` begin (the animation draw `0x4C8170`), the use frame
//! `0x57E8C0`, the animation's end, the reload, and `0x57DC90` telling the Mind.
//!
//! An element in the Kill state of its hosted Mind (`crate::movement`'s element fight)
//! and repair tasks use this scheduler. Lone-actor attacks, bombard and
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
use aa_numeric::Precision;

const PC: Precision = Precision::Double53;
/// Component slot of the PerformerComponent (`aa-rules` COMPONENTS bit 5).
pub const SLOT: u8 = 5;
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

impl port::World for Host<'_> {
    fn enabled(&self, _: u32) -> aa_combat::Result<bool> {
        Ok(true)
    }
    fn actor(&self, handle: u32) -> aa_combat::Result<Actor> {
        let Some(a) = self.world.actors.get(handle as usize) else { return invalid("actor outside the world") };
        Ok(Actor { id: handle + 1, position: [F32(a.pos.x.to_bits()), F32(a.pos.y.to_bits()), F32(a.pos.z.to_bits())] })
    }
    fn resolve_id(&self, id: u32) -> aa_combat::Result<Option<u32>> {
        Ok(id.checked_sub(1).filter(|&t| alive(self.world, t)))
    }
    /// `0x4C8F20`; a target that has gone answers not eligible.
    fn can_use(&mut self, ability: u32, context: &mut Context, check_range: bool) -> aa_combat::Result<u32> {
        let Some(target) = context.target else { return Ok(1) };
        if super::tasks::heals(self.weapon(ability)?) {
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
        if !std::mem::replace(&mut self.current, true) && super::turrets_pending(&self.st.actors[i]) {
            self.world.random_u32_at("queue 0 from 57dc7e");
        }
        Ok(true)
    }
    /// `0x57DD90`.
    fn track_target(&mut self, _: &mut port::Performer, start: Start, point: [F32; 2]) -> aa_combat::Result<()> {
        let at = glam::Vec2::new(f32::from_bits(point[0].0), f32::from_bits(point[1].0));
        super::other_turrets_aim(self.world, self.st, self.id, Some(start.ability as usize), start.target, at);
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
    fn clear_turret_pending(&mut self, _: &mut port::Performer, _: i32) -> aa_combat::Result<()> {
        Ok(())
    }
    fn has_mover(&self, owner: u32) -> aa_combat::Result<bool> {
        Ok(self.world.data.def(self.world.actors[owner as usize].def).speed_max > 0.0)
    }
    /// `0x4EEBE0`.
    fn face_direction(&mut self, owner: u32, direction: [F32; 2]) -> aa_combat::Result<()> {
        let (x, y) = (f32::from_bits(direction[0].0), f32::from_bits(direction[1].0));
        self.world.actors[owner as usize].facing = y.atan2(x);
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
        let Some(target) = context.target else { return Ok(()) };
        super::use_performed(self.world, self.st, self.id, ability as usize, target, f32::from_bits(state.started_at.0));
        Ok(())
    }
    fn reload_time(&self, ability: u32) -> aa_combat::Result<F32> {
        Ok(F32(self.weapon(ability)?.reload_time.to_bits()))
    }
    fn idle_animation(&self, _: u32, _: u32) -> aa_combat::Result<Option<u32>> {
        Ok(None)
    }
    fn play_idle(&mut self, _: &mut port::Performer, _: u32, _: F32) -> aa_combat::Result<()> {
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
    let i = id as usize;
    let mut run = std::mem::take(&mut st.actors[i].performer);
    let mut state = run.state.take().unwrap_or_else(|| fresh(world, id));
    let variant = actor_variant(world, st, id);
    let mut host = Host { world, st, id, current: run.current, flushed_stance: false, variant };
    let result = port::start(&mut state, Start { ability: weapon as u32, event_kind: 1, target: Some(target), point: None }, &mut host, PC);
    run.current = host.current;
    run.state = Some(state);
    if matches!(result, Ok(true)) {
        run.last_ability = Some(weapon);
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

/// Virtual +0x40 `0x57DCB0` from `0x4CFC80` or a Mover's activation `0x4CFC10`: unschedule
/// Performer events (`0x50B250`), leave active component; with `+5C` on, register update again.
pub(crate) fn left_current(world: &mut World, id: ActorId) {
    let i = id as usize;
    let was_current = world.combat.actors.get_mut(i).is_some_and(|c| std::mem::take(&mut c.performer.current));
    if !was_current {
        return;
    }
    world.unschedule(Owner::Component(id, SLOT));
    if world.combat.actors.get(i).is_some_and(super::turrets_pending) {
        world.random_u32_at("queue 0 from 57dce2");
    }
}

/// The Performer leaves: unschedule Queue-0/3 events and mark done.
pub(crate) fn cancel(world: &mut World, st: &mut CombatState, id: ActorId) {
    world.unschedule(Owner::Component(id, SLOT));
    if let Some(a) = st.actors.get_mut(id as usize)
        && let Some(s) = a.performer.state.as_mut()
    {
        s.stage = DONE;
    }
}

/// [`cancel`] when `world.combat` is inside `world`.
pub(crate) fn cancel_world(world: &mut World, id: ActorId) {
    world.unschedule(Owner::Component(id, SLOT));
    if let Some(a) = world.combat.actors.get_mut(id as usize)
        && let Some(s) = a.performer.state.as_mut()
    {
        s.stage = DONE;
    }
}

/// Queue-0 Updatable Tick `0x57F8A0`: `data == 0` runs `0x57EE40` (Stage-0 turret aim check,
/// queuing Queue-3 `DEFERRED` `data = stage` at delay `0.0` once aimed or target gone).
pub(crate) fn deliver_periodic(world: &mut World, id: ActorId, data: u32) {
    if data != 0 || !alive(world, id) {
        return;
    }
    let i = id as usize;
    let mut st = std::mem::take(&mut world.combat);
    if st.actors.len() < world.actors.len() || st.orgs.len() < world.orgs.len() || st.rules.is_none() {
        st.prepare(world);
    }
    if st.actors[i].queued_death || !st.actors[i].performer.running() {
        world.combat = st;
        return;
    }
    let mut run = std::mem::take(&mut st.actors[i].performer);
    let state = run.state.take().unwrap_or_else(|| fresh(world, id));
    let ready_stage = if state.stage == 0 {
        let on_target = match (state.target_id.checked_sub(1).filter(|&t| alive(world, t)), state.active_ability) {
            (Some(t), Some(ability)) => super::turret_ready(world, &mut st, i, ability as usize, t),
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
    let mut st = std::mem::take(&mut world.combat);
    if st.actors.len() < world.actors.len() || st.orgs.len() < world.orgs.len() || st.rules.is_none() {
        st.prepare(world);
    }
    if st.actors[i].queued_death {
        world.combat = st;
        return;
    }
    let mut run = std::mem::take(&mut st.actors[i].performer);
    let mut state = run.state.take().unwrap_or_else(|| fresh(world, id));
    let prev_stage = state.stage;
    let variant = if event == 0 { actor_variant(world, &mut st, id) } else { u32::MAX };
    let mut host = Host { world, st: &mut st, id, current: run.current, flushed_stance: false, variant };
    let r = port::timed_event(&mut state, event, &mut host, PC);
    run.current = host.current;
    let flushed_stance = host.flushed_stance;
    if let Err(e) = r {
        world.books.minds.note(format!("performer {id}: {e}"));
        state.stage = DONE;
    }
    let clip_ended = matches!(prev_stage, 1 | 2) && !matches!(state.stage, 1 | 2);
    run.state = Some(state);
    st.actors[i].performer = run;
    world.combat = st;
    // `0x57EDC2` / `0x57F17C -> 0x4DB0A0 -> 0x4CE700 -> 0x563770`: flush deferred
    // stance after `world.combat` is restored.
    if flushed_stance || clip_ended {
        crate::movement::flush_deferred_stance(world, id);
    }
}
