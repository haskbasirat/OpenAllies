//! Morale loss under fire, the breakpoint, routing and regrouping,
//! entrenchment, attack efficiency and experience. Owner: combat.
//!
//! Plain `f32` rendition of the exact ports (read them for the native detail):
//! - aa_combat::morale: state `578140` (0 exhausted at morale 0, 1 wavering
//!   at or below the breakpoint, 2 steady), gain `5786D0`, loss `579660` and
//!   its transition reactions (`51F9F0` exhausted, `51F920` wavering, both
//!   in aa_mind::cai_reactions), slayer `578F10`, breaker `579010`, retreat
//!   penalty `579AB0`, the morale tick `57A0A0` (MoraleReplenish +
//!   MoraleSupplyBonus while the Mind state allows morale_replenish; the
//!   engagement loss `((FactorMax-1)*(1-living/slots)+1)*Loss*dt` while the
//!   organization is engaged by an enemy), attack efficiency `5785D0`,
//!   engagement experience `579600`, rout handler `4D3FA0`.
//! - aa_combat::organization: member removal `57CD70` (MoraleDeathFactor *
//!   member morale_value, called from combat.rs), the entrenchment check of
//!   `57C8E0` (entrenchment_time / ENTRENCHMENT_RATE in an entrenchable state).
//! - The rout (`51F190`, `521240`, `52B530`) and the exhausted state (`521AF0`, `51E260`)
//!   are on the regiment Mind (`crate::movement`'s fight, `aa_mind::cai_rout`,
//!   `aa_mind::rout_select`); here are the reactions that begin them, through
//!   `crate::movement::mind_morale_reaction` (`51F920`, `51F9F0`), and the rout handler
//!   `4D3FA0` its Enter calls ([`rout_handler`]).
//! - aa_body::experience_amounts (`571820/5718B0/5718E0`), aa_body::experience
//!   award routing `4CE770` and aa_body::promotion `571A60` (every crossed
//!   level in list order).
//!
//! The arithmetic follows the ports' x87 chains at PC53 with the original
//! binary32 stores (`combat::x87`).
use crate::combat::{
    self, CombatState, EPSILON, TargetRef,
    x87::{self, load as ld, store as fstp},
};
use crate::world::{Event, Order, OrgId, World};
use crate::DT;
use aa_body::{F32, damage::DamageRecord, experience::Request, properties::ModifierState};
use aa_combat::morale as exact;
use aa_numeric::{Binary, Precision};

pub fn tick(world: &mut World) {
    let mut st = std::mem::take(&mut world.combat);
    st.prepare(world);
    for id in 0..world.orgs.len() as OrgId {
        org_tick(world, &mut st, id);
    }
    world.combat = st;
    // 57C400 for the Mind states not on the hosted stack.
    for id in 0..world.orgs.len() as OrgId {
        if world.orgs[id as usize].alive {
            crate::movement::formation_follow(world, id);
        }
    }
}

/// The Mind state descriptor of actor state group 4 (actor_states.tgi /
/// actor_states_aa.tgi): morale_replenish, broken formation (the layout's
/// BrokenProperty, ATTACK_EFFICIENCY_DESIRED x0.5) and entrenchable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Descriptor {
    pub morale_replenish: bool,
    pub broken: bool,
    pub entrenchable: bool,
}

pub fn descriptor(world: &World, st: &CombatState, id: OrgId) -> Descriptor {
    let d = |morale_replenish, broken, entrenchable| Descriptor { morale_replenish, broken, entrenchable };
    // 4D49B0(4): the regiment's exclusive Mind state. Actor state 5
    // (mind_exhausted, set by the morale at zero) is outside group 4 (0x474270
    // gives it another group, 0x477FC0). The exhausted Mind state (Mind +270,
    // vtable 0xA32AEC) reports actor state 0xC at vtable +0x20 (0x7C5440):
    // mind_resting, so a regiment in it reads as resting below.
    match reported_state(world, st, id) {
        RegimentState::Rout => d(false, true, false), // mind_routing
        RegimentState::Engage => d(false, false, false), // mind_engaged
        RegimentState::Reform => d(true, false, false), // mind_reforming (DESIRED formation)
        // 51DC20: Guard reports Bombard, Kill, or Move (or GUARD_ACTION == 0) before mind_guarding.
        RegimentState::Guard => match crate::movement::org_guard_actor_state(world, id) {
            crate::movement::GuardActorState::Guarding => d(true, false, true), // mind_guarding (entrenchable)
            _ => d(false, false, false),
        },
        RegimentState::Sleep | RegimentState::Exhausted => d(true, false, true), // mind_resting
        // mind_unpacking, mind_moving, mind_attacking, mind_bombard, ...: none replenishes.
        _ => d(false, false, false),
    }
}

/// The regiment Mind's current state, as far as aa-play holds it: the states the
/// fight traces name by vtable (`ms=`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegimentState {
    Sleep,
    Move,
    Kill,
    Chasing,
    Engage,
    Guard,
    Explore,
    Rout,
    Reform,
    Exhausted,
    Unpack,
    Pack,
    Bombard,
    Repair,
    Construct,
    Siege,
    Join,
    Rampage,
    Regroup,
}

impl RegimentState {
    /// The state of a Mind state's vtable: `None` for one that is not a regiment's.
    pub fn from_vtable(vtable: u32) -> Option<Self> {
        Some(match vtable {
            0xA329F0 => Self::Sleep,
            0xA33804 => Self::Move,
            0xA32B5C => Self::Kill,
            0xA32B80 => Self::Chasing,
            0xA33140 => Self::Engage,
            0xA32BC8 => Self::Guard,
            0xA32BEC => Self::Explore,
            0xA32AC8 => Self::Rout,
            0xA32A80 => Self::Reform,
            0xA32AEC => Self::Exhausted,
            0xA32B10 => Self::Unpack,
            0xA32B34 => Self::Pack,
            0xA3348C => Self::Bombard,
            0xA32BA4 => Self::Repair,
            0xA32A38 => Self::Construct,
            0xA32CC8 => Self::Siege,
            0xA32EC4 => Self::Join,
            0xA32A14 => Self::Rampage,
            0xA32A5C => Self::Regroup,
            _ => return None,
        })
    }
}

/// The regiment's current Mind state, read from what holds it: `crate::combat`
/// (rout, reform, exhausted, engage, tasks), `crate::orders`, the hosted Mind.
pub fn regiment_state(world: &World, id: OrgId) -> RegimentState {
    state_in(world, world.combat.org(id), id)
}

/// 520250 reports mind_resting without leaving the Move Mind state.
pub(crate) fn reported_state(world: &World, st: &CombatState, id: OrgId) -> RegimentState {
    reported_row(world, st.org(id), id)
}

fn reported_row(world: &World, row: Option<&combat::OrgCombat>, id: OrgId) -> RegimentState {
    let state = state_in(world, row, id);
    if state == RegimentState::Move && world.books.org(id).is_some_and(|b| b.follow_resting) {
        RegimentState::Sleep
    } else {
        state
    }
}

/// [`regiment_state`] while the combat state is taken out of the world.
fn state_in(world: &World, row: Option<&combat::OrgCombat>, id: OrgId) -> RegimentState {
    let top = world.books.minds.top_offset(crate::minds::ORGANIZATION_MIND | id);
    if top == Some(aa_mind::cai_thinks::RAMPAGE_OFFSET) {
        return RegimentState::Rampage;
    }
    let Some(o) = row else { return RegimentState::Sleep };
    if o.routing.is_some() {
        return RegimentState::Rout;
    }
    if o.exhausted_state {
        return RegimentState::Exhausted;
    }
    if o.reform.is_some() {
        return RegimentState::Reform;
    }
    // The hosted stack cannot change during this read. Reuse the same
    // offset for the fighting states, Unpack and Move.
    match crate::movement::fight_state_at(top) {
        Some(crate::movement::FightState::Engage) => return RegimentState::Engage,
        Some(crate::movement::FightState::Chasing) => return RegimentState::Chasing,
        Some(crate::movement::FightState::Reform) => return RegimentState::Reform,
        Some(crate::movement::FightState::Kill) => return RegimentState::Kill,
        None => {}
    }
    if o.engaging() {
        return RegimentState::Engage;
    }
    if crate::orders::guarding(world, id) {
        return RegimentState::Guard;
    }
    match o.task {
        Some(combat::tasks::Task::Bombard(_)) => return RegimentState::Bombard,
        Some(combat::tasks::Task::Repair(_)) => return RegimentState::Repair,
        Some(combat::tasks::Task::Construct { .. }) => return RegimentState::Construct,
        None => {}
    }
    if crate::orders::exploring(world, id) {
        return RegimentState::Explore;
    }
    if top == Some(0x280) {
        return RegimentState::Unpack;
    }
    match world.orgs[id as usize].order {
        Order::Idle => RegimentState::Sleep,
        // 0x520250: a point attack can run in Move (+68). Its command
        // reports mind_attacking via move_is_kill, independently of the
        // previous target command in Kill (+C0).
        Order::Move { .. } if top == Some(aa_mind::cai_thinks::MOVE_OFFSET) => RegimentState::Move,
        Order::Attack { .. } | Order::Move { attack_move: true, .. } => RegimentState::Kill,
        // A retreat is the Move state too: its command's kind 7 makes it report
        // mind_retreating (0x520250).
        Order::Move { .. } => RegimentState::Move,
        Order::Deploy { .. } => RegimentState::Unpack,
    }
}

/// `578140`: at or below the breakpoint, 0 at no morale or with the Exhausted state on
/// the stack (Mind `+5C` `51D450`), else 1. (A busy Mind, +28 and +2C, is not modelled.)
pub fn state(o: &combat::OrgCombat, morale: f32) -> u8 {
    state_with_exhaustion(o, morale, o.exhausted_state)
}

/// Read-only 0x578140 for command delivery. Unlike a running Think, order
/// mapping normally has access to the hosted stack (including suspended states).
pub(crate) fn order_status(world: &World, id: OrgId, o: &combat::OrgCombat, morale: f32) -> u8 {
    let minds = &world.books.minds;
    let key = crate::minds::ORGANIZATION_MIND | id;
    let (Some(mind), Some(exhausted)) = (minds.arena.minds.get(&crate::minds::mind_id(key)), minds.state(key, MIND_EXHAUSTED)) else {
        return state(o, morale);
    };
    if mind.words_24_30[1] != 0 || mind.words_24_30[2] != 0 {
        return 2;
    }
    state_with_exhaustion(o, morale, mind.stack.contains(&Some(exhausted)))
}

fn state_with_exhaustion(o: &combat::OrgCombat, morale: f32, exhausted: bool) -> u8 {
    if o.morale_max <= 0.0 || morale > o.breakpoint {
        2
    } else if morale == 0.0 || exhausted {
        0
    } else {
        1
    }
}

pub(crate) fn level<'a>(world: &World, st: &'a CombatState, id: OrgId) -> Option<&'a combat::ExperienceLevel> {
    let s = &st.orgs[id as usize];
    st.extras().def(world.orgs[id as usize].def).levels.get(s.level)
}

fn morale_add(p: &crate::data::PropertyDef) -> f32 {
    p.modifiers.iter()
        .filter(|m| m.kind.eq_ignore_ascii_case("ADD") && m.attribute.as_deref().is_some_and(|a| a.eq_ignore_ascii_case("MORALE")))
        .map(|m| m.amount)
        .sum()
}

/// 0x5035E0 checks the members first. A vacant slot can qualify the
/// organization through its layout definition (0x503390), but has no
/// Properties component of its own to receive the bonus.
fn property_recipients(world: &World, id: OrgId, p: &crate::data::PropertyDef) -> (bool, usize) {
    let org = &world.orgs[id as usize];
    let def = world.data.def(org.def);
    let qualifies = |d: &crate::Def, extra: &[String]| {
        (d.components == 0 || d.components & (1 << crate::map::PROPERTIES_SLOT) != 0)
            && p.required_properties.iter().all(|r| d.properties.iter().chain(extra).any(|q| q.eq_ignore_ascii_case(r)))
    };
    let direct = qualifies(def, &[]);
    let member = combat::live_slots(world, org, combat::SlotLookup::Assigned);
    let mut inherited = false;
    let mut count = 0;
    for slot in 0..def.slots.len() {
        if let Some(a) = member(slot).map(|m| &world.actors[m as usize]) {
            let extra = world.books.actor(a.id).map_or(&[][..], |b| b.properties.as_slice());
            if qualifies(world.data.def(a.def), extra) {
                inherited = true;
                count += 1;
            }
        } else if let Some(d) = crate::production::slot_element(world, id, slot).filter(|&d| d != crate::data::NO_DEF) {
            inherited |= qualifies(world.data.def(d), &[]);
        }
    }
    // The first result excludes direct matches already included in the
    // organization's modifiers. A shared property applies only once to it.
    (!direct && inherited, count + usize::from(direct || inherited))
}

/// 57A181 -> 501510 divides the engagement loss by the organization's
/// modifier at +48. A shared property can qualify through any layout slot
/// (5035E0), including one temporarily vacant.
fn entrench_morale_rate(world: &World, st: &CombatState, id: OrgId) -> f32 {
    let def = world.orgs[id as usize].def;
    let mut amount = st.extras().def(def).entrench_morale_loss;
    if let Some(state) = world.data.actor_states.get(combat::ENTRENCHED_STATE) {
        for p in state.properties.iter().filter_map(|name| world.data.property(name)) {
            if !property_recipients(world, id, p).0 {
                continue;
            }
            for m in &p.modifiers {
                if m.kind.eq_ignore_ascii_case("MULTIPLY") && m.attribute.as_deref().is_some_and(|a| a.eq_ignore_ascii_case("MORALE_LOSS_RATE")) {
                    amount += m.amount;
                }
            }
        }
    }
    1.0 + amount
}

/// `578300` +60: over the layout's slots with a definition, `45D580` of the
/// slot's definition (+2C0), through the member's modifiers (`501C90`) when the slot
/// holds one; then the sum through the organization's own (the level's MORALE add
/// reaches both: a level 1 regiment of five members reads the plain sum plus six
/// times the add). The morale keeps its ratio to the maximum.
pub(crate) fn morale_maximum(world: &World, st: &CombatState, id: OrgId) -> f32 {
    maximum_with_training(world, st, id, true)
}

fn maximum_with_training(world: &World, st: &CombatState, id: OrgId, member_training: bool) -> f32 {
    let add = level(world, st, id).map_or(0.0, |l| l.morale);
    maximum_with_modifiers(world, st, id, member_training, || add)
}

/// 0x578300 visits occupied slots in layout order, then the organization.
/// A vacant slot contributes its base morale without a modifier lookup.
fn maximum_with_modifiers(world: &World, st: &CombatState, id: OrgId, member_training: bool, mut rank_add: impl FnMut() -> f32) -> f32 {
    let i = id as usize;
    let def = world.data.def(world.orgs[i].def);
    let clamp = st.rules().clamp_add;
    let mut through = |base: f32, extra: f32| crate::zones::clamp_add(base, rank_add() + extra, clamp);
    let own: f32 = def
        .properties
        .iter()
        .filter_map(|p| world.data.property(p))
        .map(morale_add)
        .sum();
    let mut max = 0.0f32;
    if def.slots.is_empty() {
        for &m in &world.orgs[i].members {
            max = fstp(x87::add(ld(through(world.data.def(world.actors[m as usize].def).morale_value, 0.0)), ld(max)));
        }
    } else {
        let member_at = combat::live_slots(world, &world.orgs[i], combat::SlotLookup::Assigned);
        for slot in 0..def.slots.len() {
            let Some(d) = crate::production::slot_element(world, id, slot).filter(|&d| d != crate::data::NO_DEF) else { continue };
            let member = member_at(slot);
            let value = world.data.def(d).morale_value;
            // The regiment's own properties are in its members' modifier state too:
            // a recon regiment (MORALE +3) reads 25 + 3 + 3 per living member.
            let v = match member {
                Some(m) => {
                    let key = crate::zones::Key::Actor(m);
                    let bonus = if member_training {
                        crate::zones::modifier_add(world, key, "MORALE")
                    } else {
                        crate::zones::modifier_add_before_technology(world, key, "MORALE")
                    };
                    through(value, bonus.unwrap_or(0.0) + own)
                }
                None => value,
            };
            max = fstp(x87::add(ld(v), ld(max)));
        }
    }
    let mut org_add = crate::zones::modifier_add(world, crate::zones::Key::Org(id), "MORALE").unwrap_or(0.0);
    if let Some(k) = world.books.kingdom(world.orgs[i].kingdom) {
        for p in k.technologies.iter().filter_map(|t| world.data.property(t)) {
            let amount = morale_add(p);
            if amount != 0.0 && property_recipients(world, id, p).0 {
                org_add += amount;
            }
        }
    }
    through(max, org_add)
}

/// 0x578300 stores the morale fraction before multiplying by the new maximum.
fn rescale_morale(world: &mut World, st: &mut CombatState, id: OrgId, new: f32) {
    let i = id as usize;
    let old = st.orgs[i].morale_max;
    if new.to_bits() == old.to_bits() {
        return;
    }
    let ratio = if old <= 0.0 { 0.0 } else { fstp(x87::div(ld(world.orgs[i].morale), ld(old))) };
    st.orgs[i].morale_max = new;
    world.orgs[i].morale = fstp(x87::mul(ld(ratio), ld(new)));
}

/// 0x57CD70 removes an organization's shared properties before it charges
/// the casualty penalty. 0x57CCC5 grants them again to a replacement. Only
/// a shared MORALE modifier triggers the corresponding 0x578300 refresh.
/// Recompute from the actual slots so initial population cannot grant twice.
pub(crate) fn refresh_member_morale(world: &mut World, st: &mut CombatState, id: OrgId) {
    let def = world.data.def(world.orgs[id as usize].def);
    let rank_bonus = level(world, st, id).is_some_and(|l| l.morale != 0.);
    if def.slots.is_empty() || (!rank_bonus && !def.properties.iter().filter_map(|p| world.data.property(p)).any(|p| morale_add(p) != 0.)) {
        return;
    }
    let maximum = morale_maximum(world, st, id);
    st.orgs[id as usize].saved_morale_living = None;
    rescale_morale(world, st, id, maximum);
}

/// 0x4E3AD0 visits every property recipient. Each changed MORALE modifier
/// runs 0x578300 separately, including its binary32 ratio store. The
/// kingdom already holds the final property set when this callback runs.
pub(crate) fn kingdom_property_changed(world: &mut World, st: &mut CombatState, kingdom: crate::KingdomId, property: &str, added: bool) {
    let data = world.data.clone();
    let Some(p) = data.property(property) else { return };
    let delta = if added { morale_add(p) } else { -morale_add(p) };
    if delta == 0.0 {
        return;
    }
    for id in 0..world.orgs.len() as OrgId {
        let org = &world.orgs[id as usize];
        if org.kingdom != kingdom || !org.alive || !st.org(id).is_some_and(|s| s.initialized && !s.destroyed) {
            continue;
        }
        let (_, count) = property_recipients(world, id, p);
        if count == 0 {
            continue;
        }
        let maximum = morale_maximum(world, st, id);
        st.orgs[id as usize].saved_morale_living = None;
        for remaining in (0..count).rev() {
            rescale_morale(world, st, id, maximum - delta * remaining as f32);
        }
    }
}

/// `578000` +88: `501530` of the organization's modifiers: a positive
/// ATTACK_EFFICIENCY_ACTUAL (the states mind_resting, mind_reforming, mind_chasing:
/// amount 0, so 1), else a positive ATTACK_EFFICIENCY_DESIRED (the current
/// formation's: `formation_required` of the state, `57BF50`), else 1. A state with a
/// BROKEN formation takes the layout's broken property.
fn is_actual_eff_state(state: RegimentState) -> bool {
    matches!(
        state,
        RegimentState::Sleep | RegimentState::Exhausted | RegimentState::Reform | RegimentState::Chasing
    )
}

fn formation_desired_efficiency(
    world: &World,
    modifiers: &combat::SharedModifiers,
    row: &combat::OrgCombat,
    id: OrgId,
    state: RegimentState,
) -> Option<f32> {
    let i = id as usize;
    let def = world.data.def(world.orgs[i].def);
    // What the state reports at its vtable +0x20 (`51D8F0`, `520250`, `51DC20`,
    // `51E2C0`, `51D9E0`), by its formation_required.
    let formation = match state {
        // mind_routing, mind_repairing, mind_building: BROKEN.
        RegimentState::Rout | RegimentState::Repair | RegimentState::Construct => return Some(0.5),
        // COMBAT: mind_engaged, mind_bombard, mind_guarding and mind_attacking.
        RegimentState::Engage | RegimentState::Bombard => def.combat_formation,
        RegimentState::Guard if crate::movement::org_guard_actor_state(world, id) != crate::movement::GuardActorState::Move => def.combat_formation,
        RegimentState::Kill if !row.kill_is_move => def.combat_formation,
        // 520250: the Move state's command kind 0 reports mind_attacking (COMBAT),
        // kind 7 reports mind_retreating (RETREAT).
        RegimentState::Move if row.move_is_kill => def.combat_formation,
        RegimentState::Move if crate::orders::retreating(world, id) => def.retreat_formation,
        // DESIRED: mind_moving (a move command's Kill state, `51D8F0` kind 5;
        // a Guard state walking), mind_exploring, mind_unpacking, mind_joining...
        _ => crate::player_orders::desired_formation(world, id),
    };
    modifiers.formation_efficiency(world, world.orgs[i].def, formation?)
}

pub(crate) fn formation_efficiency_from_data(data: &crate::data::GameData, name: &str) -> Option<f32> {
    let mods = if name.bytes().any(|b| b.is_ascii_uppercase()) {
        data.formation_modifiers.get(&name.to_ascii_lowercase())
    } else {
        data.formation_modifiers.get(name)
    }?;
    let mut found = false;
    let mut sum = 0.0f32;
    for m in mods {
        if m.kind.eq_ignore_ascii_case("MULTIPLY")
            && m.attribute
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case("ATTACK_EFFICIENCY_DESIRED"))
        {
            found = true;
            sum += m.amount;
        }
    }
    if !found {
        return None;
    }
    let value = 1.0 + sum;
    Some(if value > 0.0 { value } else { 1.0 })
}

fn desired_efficiency(world: &World, modifiers: &combat::SharedModifiers, o: &mut combat::OrgCombat, id: OrgId) -> f32 {
    let state = reported_row(world, Some(o), id);
    let active = is_actual_eff_state(state);
    if active {
        o.actual_eff_state = true;
        o.eff_actual_locked = true;
    } else if o.actual_eff_state {
        o.actual_eff_state = false;
        o.eff_actual_locked = false;
    }
    if o.eff_actual_locked {
        return 1.0;
    }
    match formation_desired_efficiency(world, modifiers, o, id, state) {
        Some(v) if v > 0.0 => v,
        _ => 1.0,
    }
}

/// State and formation changes publish a new target immediately. The
/// Organization's periodic update alone advances the actual efficiency.
/// The final Mind updates of a tick can still change the formation after
/// the periodic queues and the morale pass have run.
pub(crate) fn refresh_efficiency_targets(world: &mut World) {
    let mut st = std::mem::take(&mut world.combat);
    // Only the final target publication is independent. Timed maintenance
    // still advances the stored value in delivery order, including reactions.
    let modifiers = &st.shared_modifiers;
    let len = world.orgs.len().min(st.orgs.len());
    let rows = &mut st.orgs.as_mut_slice()[..len];
    let publish = |(i, row): (usize, &mut combat::OrgCombat)| {
        if world.orgs[i].alive && !row.destroyed {
            row.attack_efficiency_desired = desired_efficiency(world, modifiers, row, i as OrgId);
        }
    };
    if len >= 384 && rayon::current_num_threads() > 1 {
        use rayon::prelude::*;
        rows.par_iter_mut().enumerate().with_min_len(64).for_each(publish);
    } else {
        rows.iter_mut().enumerate().for_each(publish);
    }
    world.combat = st;
}

/// Native `0x502750` + `0x57D805` -> `0x57BFF0` -> `0x57BF50` on saved-game load:
/// `ModifierState` +0x58 (`ATTACK_EFFICIENCY_ACTUAL`) starts at `1.0f` and +0x5C at `1.0f`.
/// When the active formation's property adds a non-1.0 `ATTACK_EFFICIENCY_DESIRED`,
/// `0x5020A0` notifies `0x578000` -> `0x501530`, which returns `+0x58` (`1.0f`).
pub(crate) fn restore_saved_efficiency(world: &mut World) {
    let mut st = std::mem::take(&mut world.combat);
    for o in 0..world.orgs.len() as OrgId {
        let i = o as usize;
        if !world.orgs[i].alive || st.orgs[i].destroyed {
            continue;
        }
        let state = reported_state(world, &st, o);
        st.orgs[i].eff_actual_locked = true;
        st.orgs[i].actual_eff_state = is_actual_eff_state(state);
        if let Some(desired) = formation_desired_efficiency(world, &st.shared_modifiers, &st.orgs[i], o, state)
            && desired != 1.0
        {
            st.orgs[i].attack_efficiency_desired = 1.0;
        }
    }
    world.combat = st;
}

/// The breakpoint and the members' maximum health.
fn refresh_level_values(world: &mut World, st: &mut CombatState, id: OrgId) {
    let i = id as usize;
    let def = world.data.def(world.orgs[i].def);
    let breakpoint_add = level(world, st, id).map_or(0., |l| l.morale_breakpoint);
    st.orgs[i].breakpoint = def.morale_breakpoint - breakpoint_add;
    // The health refresh changes only the member and its combat state.
    for slot in 0..world.orgs[i].members.len() {
        let m = world.orgs[i].members[slot];
        // (core) 502A70: the level amount adds to the handicap/technology
        // HEALTH amounts (and the enchantments') in one multiplier.
        crate::combat::refresh_max_health(world, st, m);
    }
}

/// First sight of an organization: its level from its experience (e.g. a
/// StartingExperience set by production), its maximum morale, and full
/// morale (the value written by whoever created the organization is
/// replaced: a new OrganizationComponent starts at its maximum).
pub(crate) fn init_org(world: &mut World, st: &mut CombatState, id: OrgId) {
    let i = id as usize;
    let def = world.orgs[i].def;
    let levels = &st.extras().def(def).levels;
    let xp = world.orgs[i].experience;
    st.orgs[i].level = levels.iter().rposition(|l| l.required <= xp).unwrap_or(0);
    // 582E80 builds the organization first. A training property already
    // owned by the kingdom applies through the layout once. The members
    // arriving from the door do not reissue that property on attachment.
    let before_members = std::mem::take(&mut world.books.org_mut(id).morale_before_members);
    st.orgs[i].morale_max = maximum_with_training(world, st, id, !before_members);
    refresh_level_values(world, st, id);
    world.orgs[i].morale = st.orgs[i].morale_max;
    // 4D738E, 57CBF4: the creation pass can finish attaching the first
    // member before the combat table exists. Its own value is still the
    // one from before the shared properties arrived (57CCC5). The plane's
    // Think can release the first member after the combat pass, so the
    // first prepare sees an ongoing fall with an earlier creation time.
    let joining = world.orgs[i].members.last().copied().filter(|&a| {
        world.books.actor(a).is_some_and(|b| b.created_at == world.time || b.fall.is_some())
    });
    std::mem::swap(&mut world.combat, st);
    combat::refresh_org_value(world, id, joining);
    std::mem::swap(&mut world.combat, st);
}

/// `5786D0`: add, clamp to the maximum, clear `mind_exhausted` unless at 0.
pub(crate) fn gain(world: &mut World, st: &mut CombatState, id: OrgId, amount: f32) {
    gain_x87(world, st, id, ld(amount));
}

/// The shared tail of `5786D0`/`578F10`/`579010` (aa_combat::morale
/// `gain_amount`): the x87 `amount` plus the morale, stored, then clamped to
/// the maximum; state 5 is cleared unless the state is exhausted.
fn gain_x87(world: &mut World, st: &mut CombatState, id: OrgId, amount: f64) {
    let i = id as usize;
    if !world.orgs[i].alive {
        return;
    }
    let max = st.orgs[i].morale_max;
    let m = &mut world.orgs[i].morale;
    *m = fstp(x87::add(amount, ld(*m)));
    if max < *m {
        *m = max;
    }
    if state_exact(world, st, id) != 0 {
        st.orgs[i].exhausted = false;
    }
}

/// The x87 precision control the game runs at (PC53).
const PRECISION: Precision = Precision::Double53;

/// World +D8, the world's state: 6 suppresses every morale loss (`579660`,
/// `579AB0`, `57A0A0`, `57CD70`). Only the setter `4F65B0` writes it: the world's
/// Init (`4F27E0`) stores 0, the start (`4F9970`) passes 1, 4, 5 and leaves it at
/// 0, and the Uninit (`4F8690`) passes 6 while the world is torn down. A world
/// that ticks is in state 0; aa-play has no teardown that runs morale.
const SESSION_MODE: u32 = 0;

fn bits(value: f32) -> F32 {
    F32(value.to_bits())
}

/// The OrganizationComponent fields the exact morale port reads, from where aa-play
/// holds them: +5C the morale, +60 the maximum, +B8 the breakpoint, +64 the living
/// members, the +4C/+4D latches and the +84/+88 attack efficiency. The other fields
/// are not read by the routines called here.
fn record(world: &World, st: &CombatState, id: OrgId) -> exact::Organization {
    let o = &st.orgs[id as usize];
    exact::Organization {
        owner: id,
        morale: bits(world.orgs[id as usize].morale),
        maximum: bits(o.morale_max),
        breakpoint: bits(o.breakpoint),
        living: o.living,
        engaged_latch: o.engaged_latch,
        engage_latch: o.engage_latch,
        attack_efficiency: bits(o.attack_efficiency),
        attack_efficiency_desired: bits(o.attack_efficiency_desired),
        byte8d: false,
        last_damage: DamageRecord { source_id: 0, allegiance_id: 0, damage_type: 0, amount: F32::ZERO, time: F32::ZERO, event_kind: 0, reason: 0 },
        leader: None,
        primary: None,
        regroup_started: F32::ZERO,
        entrench_base: F32::ZERO,
        flare_pending: false,
        flare_word: 0,
        marker_pending: false,
        watched_target: 0,
        current_combat_value: bits(o.current_combat_value),
        maximum_combat_value: bits(o.maximum_combat_value),
        field_d8: F32::ZERO,
    }
}

/// The settings-cache values of the exact morale port, from the rules.
fn settings(world: &World, r: &combat::Rules) -> exact::Settings {
    exact::Settings {
        engagement_loss: bits(r.morale_engagement_loss),
        engagement_loss_factor_max: bits(r.morale_engagement_loss_factor_max),
        retreat_penalty: bits(r.morale_retreat_penalty),
        slayer_base: bits(r.morale_slayer_base),
        slayer_min: bits(r.morale_slayer_min),
        slayer_max: bits(r.morale_slayer_max),
        breaker_base: bits(r.morale_breaker_base),
        breaker_min: bits(r.morale_breaker_min),
        breaker_max: bits(r.morale_breaker_max),
        replenish: bits(r.morale_replenish),
        supply_bonus: bits(r.morale_supply_bonus),
        attack_efficiency_climbing: bits(r.attack_efficiency_climbing),
        attack_efficiency_falling: bits(r.attack_efficiency_falling),
        experience: aa_body::experience_amounts::Settings {
            minimum: bits(r.experience_minimum),
            maximum: bits(r.experience_maximum),
            kill: bits(r.experience_kill),
            capture: bits(world.data.rule_ci("ExperienceCaptureMultiplier").unwrap_or(0.0)),
            rout: bits(r.experience_rout),
            engagement: bits(r.experience_engage),
            default_value: bits(r.experience_default),
        },
    }
}

/// The world services of the exact morale port (`aa_combat::morale::World`) for one
/// organization: its owner actor's words, its Mind and its modifiers as aa-play
/// holds them.
struct Host<'a> {
    world: &'a mut World,
    st: &'a mut CombatState,
    id: OrgId,
    /// The Mind was asked while a think held the arena (see [`Host::hosted_mind`]).
    held: std::cell::Cell<bool>,
}

type ExactResult<T> = aa_combat::Result<T>;

impl Host<'_> {
    /// The Organization's fields back into the game.
    fn store(&mut self, organization: &exact::Organization) {
        self.world.orgs[self.id as usize].morale = f32::from_bits(organization.morale.0);
    }
    /// A Mind reaction with the live Organization: the game reads the morale the
    /// reaction is about, and what the reaction changes is read back.
    fn reaction(&mut self, organization: &mut exact::Organization, exhausted: bool) {
        self.store(organization);
        crate::movement::mind_morale_reaction(self.world, self.st, self.id, exhausted);
        let fresh = record(self.world, self.st, self.id);
        organization.morale = fresh.morale;
        organization.maximum = fresh.maximum;
        organization.breakpoint = fresh.breakpoint;
    }
    fn unbound<T>(&self, what: &'static str) -> ExactResult<T> {
        Err(aa_combat::Error::World(format!("morale host: {what} is not bound")))
    }
    /// The hosted regiment Mind of organization `actor` in the arena with its
    /// Exhausted state (Mind +270); none before aa-play has hosted the Mind. A
    /// hosted Mind that is not in the arena (a think holds the arena while it
    /// runs) cannot be read from here: none, with `held` set, which the caller
    /// reports ([`Host::report_held`]).
    fn hosted_mind(&self, actor: u32) -> Option<(&aa_mind::Mind, aa_mind::StateId)> {
        let key = crate::minds::ORGANIZATION_MIND | actor;
        let minds = &self.world.books.minds;
        if !minds.is_hosted(key, crate::minds::HostedKind::Regiment) {
            return None;
        }
        let (Some(mind), Some(exhausted)) = (minds.arena.minds.get(&crate::minds::mind_id(key)), minds.state(key, MIND_EXHAUSTED)) else {
            self.held.set(true);
            return None;
        };
        Some((mind, exhausted))
    }
    /// A Mind asked while a think held the arena is a binding gap, not a rule of
    /// the game: its +28/+2C read 0 and the Exhausted test is aa-play's flag. Kept
    /// among the Minds' notes.
    fn report_held(&mut self, what: &str) {
        if self.held.replace(false) {
            let note = format!("morale: {what} of organization {} asked its Mind while a think held the arena", self.id);
            self.world.books.minds.note(note);
        }
    }
}

/// The Exhausted state embedded in the regiment Mind (`51D450` adds 0x270).
const MIND_EXHAUSTED: u32 = 0x270;

/// A port error is not a rule of the game: it is kept among the Minds' notes
/// (`Minds::notes`, at most 64) and fails a debug build's tests when
/// `AA_PLAY_STRICT_PORTS` is set.
fn port_error(world: &mut World, what: &str, id: OrgId, error: &aa_combat::Error) {
    let note = format!("morale: {what} of organization {id}: {error}");
    debug_assert!(std::env::var_os("AA_PLAY_STRICT_PORTS").is_none(), "{note}");
    world.books.minds.note(note);
}

impl exact::World for Host<'_> {
    fn session_mode(&self) -> ExactResult<u32> {
        Ok(SESSION_MODE)
    }
    /// The owner actor's words: +8 bit 0 destructed; +100 bit 19 out of supply
    /// (organization state 19); +104 bit 2, state 34, which the filling of the
    /// leader slot copies from the leader (`57CBA0` -> `4D1080`): the leader is an
    /// unpacked unit.
    fn actor(&self, actor: u32) -> ExactResult<exact::Actor> {
        let i = actor as usize;
        let (Some(org), Some(s)) = (self.world.orgs.get(i), self.st.orgs.get(i)) else {
            return self.unbound("an actor that is not an organization");
        };
        let destructed = !org.alive || s.destroyed;
        let leader = crate::ids::target_actor(self.world, crate::world::Unit::Org(actor));
        let unpacked = !org.members.is_empty()
            && leader.and_then(|l| self.world.actors.get(l as usize)).is_some_and(|a| self.world.data.def(a.def).packs_to.is_some());
        let out_of_supply = self.world.books.org(actor).is_some_and(|b| b.out_of_supply);
        Ok(exact::Actor {
            flags8: u32::from(destructed),
            flags100: if out_of_supply { 0x80000 } else { 0 },
            flags104: if unpacked { 4 } else { 0 },
            engaged: s.is_engaged(),
            has_organization: true,
            membership: None,
        })
    }
    /// The regiment's Mind (actor +70) and its +28/+2C words. An organization
    /// actor always has its Mind (`4CF480` case 4 builds it with the actor), so
    /// this never reports none; a regiment whose Mind aa-play has not hosted yet
    /// has the words of a fresh Mind, 0.
    fn mind(&self, actor: u32) -> ExactResult<Option<exact::Mind>> {
        Ok(Some(match self.hosted_mind(actor) {
            Some((mind, _)) => exact::Mind { word28: mind.words_24_30[1], word2c: mind.words_24_30[2] },
            None => exact::Mind { word28: 0, word2c: 0 },
        }))
    }
    /// Mind virtual +5C, `51D450`: `52A8A0` on the state embedded at Mind +270
    /// (Exhausted), true when any entry of the Mind's state stack is that state,
    /// a suspended one too. A fresh Mind has an empty stack.
    fn mind_declines(&mut self, organization: &mut exact::Organization) -> ExactResult<bool> {
        Ok(match self.hosted_mind(organization.owner) {
            Some((mind, exhausted)) => mind.stack.contains(&Some(exhausted)),
            // Not readable from here: aa-play's own flag of the Exhausted state.
            None if self.held.get() => self.st.orgs[self.id as usize].exhausted_state,
            None => false,
        })
    }
    fn mind_exhausted(&mut self, organization: &mut exact::Organization) -> ExactResult<()> {
        self.reaction(organization, true);
        Ok(())
    }
    fn mind_wavering(&mut self, organization: &mut exact::Organization) -> ExactResult<()> {
        self.reaction(organization, false);
        Ok(())
    }
    /// `4D64F0`: the morale routines set and clear actor state 5, mind_exhausted.
    fn set_state(&mut self, _: &mut exact::Organization, state: u8, enabled: bool) -> ExactResult<()> {
        if state != 5 {
            return self.unbound("an actor state other than 5");
        }
        self.st.orgs[self.id as usize].exhausted = enabled;
        Ok(())
    }
    /// `4CF110`: the owner's modifiers. Only the flags are read here: bit 3 is the
    /// fourth registered FLAG modifier (`4C1110`), BERSERK.
    fn modifier(&mut self, _: &mut exact::Organization) -> ExactResult<Option<ModifierState>> {
        let mut modifier = ModifierState::new(0);
        if crate::special_ops::org_has_flag(self.world, self.id, "BERSERK") {
            modifier.flags |= 8;
        }
        Ok(Some(modifier))
    }
    fn state_group(&mut self, _: &mut exact::Organization, _: u32) -> ExactResult<Option<exact::StateDescriptor>> {
        self.unbound("4D49B0")
    }
    fn actor_value(&mut self, _: &mut exact::Organization, _: u32, _: Precision) -> ExactResult<Binary> {
        self.unbound("4D01E0")
    }
    fn definition4f4(&self, _: u32) -> ExactResult<F32> {
        self.unbound("definition +4F4")
    }
    fn organization_maximum(&self, _: u32) -> ExactResult<F32> {
        self.unbound("another organization's +60")
    }
    fn member_slots(&self, _: &exact::Organization) -> ExactResult<i32> {
        self.unbound("definition +4C")
    }
    fn engage_target(&mut self, _: &mut exact::Organization) -> ExactResult<Option<u32>> {
        self.unbound("Mind virtual +90")
    }
    fn target_eligible(&mut self, _: u32) -> ExactResult<bool> {
        self.unbound("4C8330")
    }
    fn award(&mut self, _: &mut exact::Organization, _: u32, _: Request) -> ExactResult<()> {
        self.unbound("4CE770")
    }
}

/// `578140` through the exact port: 2 with a busy Mind (+28 or +2C), without a
/// maximum or above the breakpoint; 0 at no morale or when the Mind declines; else 1.
fn state_exact(world: &mut World, st: &mut CombatState, id: OrgId) -> u8 {
    let mut organization = record(world, st, id);
    let mut host = Host { world, st, id, held: std::cell::Cell::new(false) };
    let result = exact::state(&mut organization, &mut host);
    host.report_held("state 578140");
    match result {
        Ok(state) => state,
        Err(e) => {
            port_error(world, "state 578140", id, &e);
            2
        }
    }
}

/// The morale loss without the BERSERK gate, through the exact port of `579660`
/// with kind 4: what the trigger's `579750` passes, and the gates of the member
/// removal `57CD70` (session mode 6, owner +8 bit 0, `4D1080`, a busy Mind; its
/// `4CF110` result is not tested), whose subtraction and reactions are the same.
pub(crate) fn lose(world: &mut World, st: &mut CombatState, id: OrgId, amount: f32) {
    lose_kind(world, st, id, amount, 4);
}

/// `579660(amount, kind)` through the exact port `aa_combat::morale::lose`: not in
/// session mode 6, not a destructed owner, not `4D1080` (an unpacked leader's
/// organization), not BERSERK unless the kind is 3 or 4, not with a busy Mind; then
/// any amount is subtracted (not below 0), a changed state calls the Mind reaction
/// (`51F9F0` exhausted, `51F920` wavering) and state 0 sets actor state 5.
pub(crate) fn lose_kind(world: &mut World, st: &mut CombatState, id: OrgId, amount: f32, kind: u32) {
    let i = id as usize;
    if world.orgs.get(i).is_none() || st.orgs.get(i).is_none() {
        return;
    }
    let mut organization = record(world, st, id);
    let mut host = Host { world, st, id, held: std::cell::Cell::new(false) };
    let result = exact::lose(&mut organization, bits(amount), kind, &mut host, PRECISION);
    host.store(&organization);
    host.report_held("loss 579660");
    if let Err(e) = result {
        port_error(world, "loss 579660", id, &e);
    }
}

/// `579AB0` on a retreat order out of an engagement (MoraleRetreatPenalty), through
/// the exact port: the gates of `579660` without the kind exception.
pub(crate) fn retreat_penalty(world: &mut World, st: &mut CombatState, id: OrgId) {
    let i = id as usize;
    if world.orgs.get(i).is_none() || st.orgs.get(i).is_none() {
        return;
    }
    let settings = settings(world, st.rules());
    let mut organization = record(world, st, id);
    let mut host = Host { world, st, id, held: std::cell::Cell::new(false) };
    let result = exact::retreat_penalty(&mut organization, &settings, &mut host, PRECISION);
    host.store(&organization);
    host.report_held("retreat penalty 579AB0");
    if let Err(e) = result {
        port_error(world, "retreat penalty 579AB0", id, &e);
    }
}

/// `578F10` slayer gain of the killer's organization:
/// `((victim/killer + 1) * 0.5)` clamped to [MoraleSlayerFactorMin,
/// MoraleSlayerFactorMax], times MoraleSlayerBase, all unstored.
pub(crate) fn slayer(world: &mut World, st: &mut CombatState, id: OrgId, killer_value: f32, victim_value: f32) {
    if killer_value == 0.0 {
        return;
    }
    let r = st.rules();
    let mut factor = x87::mul(x87::add(x87::div(ld(victim_value), ld(killer_value)), 1.0), 0.5);
    if factor < ld(r.morale_slayer_min) {
        factor = ld(r.morale_slayer_min);
    } else if factor > ld(r.morale_slayer_max) {
        factor = ld(r.morale_slayer_max);
    }
    let amount = x87::mul(factor, ld(r.morale_slayer_base));
    gain_x87(world, st, id, amount);
}

/// `579010` breaker gain of an attacker when its target routed: the routed
/// maximum over this maximum, clamped to [MoraleBreakerFactorMin,
/// MoraleBreakerFactorMax], times MoraleBreakerBase, unstored.
fn breaker(world: &mut World, st: &mut CombatState, id: OrgId, routed: OrgId) {
    let own = st.orgs[id as usize].morale_max;
    if own == 0.0 {
        return;
    }
    let r = st.rules();
    let mut ratio = x87::div(ld(st.orgs[routed as usize].morale_max), ld(own));
    if ratio < ld(r.morale_breaker_min) {
        ratio = ld(r.morale_breaker_min);
    } else if ratio > ld(r.morale_breaker_max) {
        ratio = ld(r.morale_breaker_max);
    }
    let amount = x87::mul(ratio, ld(r.morale_breaker_base));
    gain_x87(world, st, id, amount);
}

/// 0x5716B0 removes the old rank property and grants the next one.
/// Each recipient triggers 0x578300 separately, rounding the morale ratio
/// against the previous maximum before applying the new maximum.
fn change_rank_morale(world: &mut World, st: &mut CombatState, id: OrgId, old: f32, new: f32) {
    if old == new {
        return;
    }
    st.orgs[id as usize].saved_morale_living = None;
    for changed in 1..=world.orgs[id as usize].members.len() + 1 {
        let mut recipient = 0;
        let maximum = maximum_with_modifiers(world, st, id, true, || {
            recipient += 1;
            if recipient <= changed { new } else { old }
        });
        rescale_morale(world, st, id, maximum);
        if changed >= recipient {
            break;
        }
    }
}

/// `4CE770 -> 571A60`: add experience, cross every reached level.
pub(crate) fn award(world: &mut World, st: &mut CombatState, id: OrgId, amount: f32) {
    let i = id as usize;
    if amount < EPSILON || !world.orgs[i].alive {
        return;
    }
    world.orgs[i].experience = fstp(x87::add(ld(world.orgs[i].experience), ld(amount)));
    let levels_len = st.extras().def(world.orgs[i].def).levels.len();
    let mut changed = false;
    while st.orgs[i].level + 1 < levels_len {
        let next = &st.extras().def(world.orgs[i].def).levels[st.orgs[i].level + 1];
        if next.required > world.orgs[i].experience {
            break;
        }
        let old_morale = st.extras().def(world.orgs[i].def).levels[st.orgs[i].level].morale;
        let new_morale = next.morale;
        change_rank_morale(world, st, id, old_morale, 0.);
        st.orgs[i].level += 1;
        change_rank_morale(world, st, id, 0., new_morale);
        changed = true;
        world.events.push(Event::Promoted { org: id, level: st.orgs[i].level as u32 });
    }
    if changed {
        refresh_level_values(world, st, id);
    }
}

fn target_value(world: &mut World, st: &mut CombatState, t: TargetRef) -> (f32, f32) {
    match t {
        TargetRef::Org(o) => (combat::org_value(world, st, o), st.extras().def(world.orgs[o as usize].def).fake_cv_value),
        TargetRef::Actor(a) => {
            // 571820 reads 4D01E0(actor, 0), just like kill credit. A
            // standalone defender can have zero definition value and a
            // positive live Performer value. Restore the combat state for
            // the property, terrain and stance lookups used by 57E430.
            let fake = st.extras().def(world.actors[a as usize].def).fake_cv_value;
            std::mem::swap(&mut world.combat, st);
            let value = combat::credit_value(world, a);
            std::mem::swap(&mut world.combat, st);
            (value, fake)
        }
    }
}

/// `52A810(rout, 2)`, a rout command: the rout state replaces the Mind's states unless
/// the regiment is routing already.
pub(crate) fn begin_rout(world: &mut World, st: &mut CombatState, id: OrgId) {
    let i = id as usize;
    if st.orgs[i].routing.is_some() || !world.orgs[i].alive || st.orgs[i].destroyed {
        return;
    }
    crate::movement::mind_morale_reaction(world, st, id, false);
}

/// `4D3FA0` in the rout's Enter `51F190`: every live engaged-by attacker gets breaker
/// morale and the rout experience.
pub(crate) fn rout_handler(world: &mut World, st: &mut CombatState, id: OrgId) {
    let i = id as usize;
    let attackers = st.orgs[i].engaged_by.clone();
    let rules = st.rules.clone().expect("prepared");
    for a in attackers {
        if !world.orgs.get(a as usize).is_some_and(|o| o.alive) {
            continue;
        }
        breaker(world, st, a, id);
        let (victim, fake) = target_value(world, st, TargetRef::Org(id));
        let source = combat::org_value(world, st, a);
        let amount = combat::experience_clamped(combat::experience_ratio(victim, fake, source, &rules), rules.experience_rout, &rules);
        award(world, st, a, amount);
    }
}

/// The first steps of TickMaintenance `57C8E0` (queue 1, once a second in its
/// bucket), the scheduler's delivery: morale `57A0A0`, engagement experience
/// `579600`, attack efficiency `5785D0`.
pub(crate) fn maintenance_delivery(world: &mut World, id: OrgId, elapsed: f32, roster: Option<&crate::scheduler::MaintenanceActors>) {
    if !world.orgs.get(id as usize).is_some_and(|o| o.alive) {
        return;
    }
    let mut st = std::mem::take(&mut world.combat);
    st.prepare_in(world, roster);
    maintenance(world, &mut st, id, elapsed);
    world.combat = st;
}

/// See [`maintenance_delivery`]; an organization of a world built without the
/// native creation has no registration and runs it every update.
fn maintenance(world: &mut World, st: &mut CombatState, id: OrgId, dt: f32) {
    let i = id as usize;
    if !world.orgs[i].alive || st.orgs[i].destroyed {
        return;
    }
    let rules = st.rules.clone().expect("prepared");
    let desc = descriptor(world, st, id);
    // 57A0A0: replenish (the supply bonus unless out of supply, +100 bit19):
    // fstp(rate * dt), then fstp(that * MORALE_RECOVERY_RATE (+44)).
    if desc.morale_replenish {
        // Organization state 19 out_of_supply (+100 bit19), kept by supply.rs.
        let in_supply = world.books.org(id).is_none_or(|b| !b.out_of_supply);
        let mut rate = ld(rules.morale_replenish);
        if in_supply {
            rate = x87::add(rate, ld(rules.morale_supply_bonus));
        }
        let recovery = (1.0 + level(world, st, id).map_or(0.0, |lvl| lvl.morale_recovery)).max(rules.clamp_multiply);
        let amount = fstp(x87::mul(ld(fstp(x87::mul(rate, ld(dt)))), ld(recovery)));
        gain(world, st, id, amount);
    }
    // 57A0A0: engagement loss while targeted by an enemy (+118), from the
    // second consecutive tick: fstp(((FactorMax - 1) * (1 - living/slots)
    // + 1) * Loss * dt), then fstp(that / MORALE_LOSS_RATE (+48)).
    let engaged = st.orgs[i].is_engaged();
    if st.orgs[i].engaged_latch && engaged {
        let slots = st.orgs[i].slots.max(1);
        let fraction = x87::div(f64::from(st.orgs[i].living), f64::from(slots));
        let factor = x87::add(x87::mul(x87::sub(ld(rules.morale_engagement_loss_factor_max), 1.0), x87::sub(1.0, fraction)), 1.0);
        let mut loss = fstp(x87::mul(x87::mul(factor, ld(rules.morale_engagement_loss)), ld(dt)));
        if st.orgs[i].entrenched {
            let rate = entrench_morale_rate(world, st, id);
            loss = fstp(x87::div(ld(loss), ld(rate.max(rules.clamp_multiply))));
        }
        // The gates of 57A0A0 are those of 579660 without the kind exception.
        lose_kind(world, st, id, loss, 0);
    }
    st.orgs[i].engaged_latch = engaged;
    if !world.orgs[i].alive || st.orgs[i].destroyed {
        return;
    }
    // 579600: engagement experience from the second consecutive engaged
    // tick, fstp(5718B0 ratio * ExperienceEngageMultiplier * dt).
    if let Some(t) = st.orgs[i].current_target().filter(|_| st.orgs[i].routing.is_none()) {
        if st.orgs[i].engage_latch && combat::target_alive(world, t) {
            let (victim, fake) = target_value(world, st, t);
            let source = combat::org_value(world, st, id);
            let rate = x87::mul(combat::experience_ratio(victim, fake, source, &rules), ld(rules.experience_engage));
            award(world, st, id, fstp(x87::mul(rate, ld(dt))));
        }
        st.orgs[i].engage_latch = true;
    } else {
        st.orgs[i].engage_latch = false;
    }
    // 578000 desired (the organization's 501530) and 5785D0 approach:
    // fstp(actual - dt * falling) not below the desired value, or
    // fstp(dt * climbing + actual) not above it.
    // 0x57C8E0 updates +64 as members leave and rejoin, but it does not
    // reapply training to the new roster. A saved layout retains the
    // loader's maximum until its first change in living count.
    if st.orgs[i].saved_morale_living.is_some_and(|n| n != st.orgs[i].living) {
        st.orgs[i].saved_morale_living = None;
        let maximum = morale_maximum(world, st, id);
        rescale_morale(world, st, id, maximum);
    }
    let desired = desired_efficiency(world, &st.shared_modifiers, &mut st.orgs[i], id);
    let o = &mut st.orgs[i];
    o.attack_efficiency_desired = desired;
    if o.attack_efficiency > o.attack_efficiency_desired {
        o.attack_efficiency = fstp(x87::sub(ld(o.attack_efficiency), x87::mul(ld(dt), ld(rules.attack_efficiency_falling))));
        if o.attack_efficiency_desired > o.attack_efficiency {
            o.attack_efficiency = o.attack_efficiency_desired;
        }
    } else if o.attack_efficiency < o.attack_efficiency_desired {
        o.attack_efficiency = fstp(x87::add(x87::mul(ld(dt), ld(rules.attack_efficiency_climbing)), ld(o.attack_efficiency)));
        if o.attack_efficiency_desired < o.attack_efficiency {
            o.attack_efficiency = o.attack_efficiency_desired;
        }
    }
    // 57C915 comes after 579600. Engagement XP reads the previous +6C.
    std::mem::swap(&mut world.combat, st);
    combat::refresh_org_value(world, id, None);
    std::mem::swap(&mut world.combat, st);
    // 0x57CB8F: Organization::Update ends with GActor::RebuildActions (0x4D1350).
    st.orgs[i].action_mask_morale = Some(world.orgs[i].morale);
}

/// 57CAE4 checks entrenchment after the slot totals, regeneration and
/// zone rescan. A grant changes the next published value, not this one.
pub(crate) fn check_entrenchment(world: &World, st: &mut CombatState, id: OrgId) {
    let i = id as usize;
    let Some(org) = st.org(id) else { return };
    if !world.orgs[i].alive || org.destroyed || org.entrenched || !descriptor(world, st, id).entrenchable {
        return;
    }
    let Some(since) = org.rest_since else { return };
    let regiment = &world.orgs[i];
    let def = world.data.def(regiment.def);
    if def.entrenchment_time <= 0.0 {
        return;
    }
    // 57CAE4 uses the organization's rate, not a member's. The grant is
    // checked only on maintenance, and the next refresh publishes its DV.
    let rate = crate::production::multiply_factor(world, regiment.kingdom, &def.properties, "ENTRENCHMENT_RATE");
    let delay = x87::div(ld(def.entrenchment_time), ld(rate));
    if x87::add(delay, ld(since)) <= ld(world.time) {
        st.orgs[i].entrenched = true;
        // 581630 publishes the new modifier set before the Performer
        // refresh, superseding the last removal snapshot.
        for &m in &world.orgs[i].members {
            if st.extras().def(world.actors[m as usize].def).entrench_dv != 0.0
                && let Some(c) = st.actors.row_mut(m as usize)
            {
                c.reset_credit_snapshot();
            }
        }
    }
}

/// One organization's Mind reactions of an update: rout, entrenchment, the
/// engage/sleep Think reactions (and [`maintenance`] without a registration).
fn org_tick(world: &mut World, st: &mut CombatState, id: OrgId) {
    let i = id as usize;
    if !world.orgs[i].alive || st.orgs[i].destroyed {
        return;
    }
    let now = world.time;
    let synthetic = !world.is_scheduled(crate::scheduler::Owner::OrgComponent(id, crate::scheduler::ORGANIZATION_SLOT));
    if synthetic {
        maintenance(world, st, id, DT);
        if !world.orgs[i].alive || st.orgs[i].destroyed {
            return;
        }
    }
    // 57C8E0: +1E of the Mind descriptor gates earning entrenchment.
    // 57C400 restarts the +B4 timer on returning to an entrenchable
    // state. Existing trenches last until member paths dispatch (525770).
    let desc = descriptor(world, st, id);
    if desc.entrenchable {
        st.orgs[i].rest_since.get_or_insert(now);
        if synthetic {
            check_entrenchment(world, st, id);
        }
    } else {
        st.orgs[i].rest_since = None;
    }
    // A new order replaces the exhausted Mind state (52A420). The rout, the exhausted
    // state and the Thinks that begin them are the regiment Mind's.
    if st.orgs[i].exhausted_state && world.orgs[i].order != Order::Idle {
        st.orgs[i].exhausted_state = false;
    }
    st.orgs[i].previous_order = world.orgs[i].order.clone();
}

/// Morale state (0 exhausted, 1 wavering, 2 steady) of an organization.
pub fn morale_state(world: &World, org: OrgId) -> Option<u8> {
    let s = world.combat.org(org)?;
    Some(state(s, world.orgs.get(org as usize)?.morale))
}

#[cfg(test)]
mod tests {
    //! The morale host: what the exact port reads of the regiment's Mind.
    use super::*;
    use crate::data::{Def, DefClass, GameData};
    use crate::map::GameMap;
    use crate::minds::{HostedKind, ORGANIZATION_MIND, mind_id};
    use crate::world::Organization;
    use glam::{Vec2, Vec3};
    use std::sync::Arc;

    struct NoDraws;
    impl aa_mind::construct::World for NoDraws {
        fn random_word(&mut self) -> aa_mind::Result<u32> {
            Ok(0)
        }
        fn performer_ability_count(&self, _: u32) -> aa_mind::Result<usize> {
            Ok(0)
        }
        fn set_ability_jitter(&mut self, _: u32, _: usize, _: u32) -> aa_mind::Result<()> {
            Ok(())
        }
    }

    /// One regiment of one rifleman at morale 40 of 100, breakpoint 50: wavering.
    fn scene() -> (World, CombatState) {
        let rifleman = Def { id: "rifleman".into(), class: Some(DefClass::Member), health: 200.0, defense: 1.0, targetable: true, damage_factor: vec![1.0; 4], ..Default::default() };
        let regiment = Def { id: "regiment".into(), class: Some(DefClass::Organization), slots: vec![(0, [0.0, 0.0])], morale_breakpoint: 50.0, ..Default::default() };
        let data = GameData {
            by_id: [("rifleman".to_string(), 0), ("regiment".to_string(), 1)].into_iter().collect(),
            defs: vec![rifleman, regiment],
            damage_types: ["gunfire", "flame", "explosive", "armor_piercing"].map(String::from).to_vec(),
            ..Default::default()
        };
        let mut w = World::empty(Arc::new(data), Arc::new(GameMap::default()), 1);
        let a = w.spawn_actor(0, Some(0), Vec3::ZERO, 0.0);
        w.actors[a as usize].org = Some(0);
        w.actors[a as usize].slot = Some(0);
        w.orgs.push(Organization { id: 0, def: 1, kingdom: 0, members: vec![a], hq: None, order: Order::Idle, anchor: Vec2::ZERO, heading: 0.0, morale: 40.0, experience: 0.0, alive: true });
        let mut st = std::mem::take(&mut w.combat);
        st.prepare(&mut w);
        st.orgs[0].morale_max = 100.0;
        st.orgs[0].breakpoint = 50.0;
        w.orgs[0].morale = 40.0;
        (w, st)
    }

    #[test]
    fn final_efficiency_publication_matches_serial_across_same_tick_state_changes() {
        let (mut world, mut st) = scene();
        let template = world.orgs[0].clone();
        world.orgs.resize(581, template);
        st.orgs.resize_with(579, combat::OrgCombat::default);
        for (i, org) in world.orgs.iter_mut().enumerate() {
            org.id = i as OrgId;
            org.alive = i % 11 != 0;
            org.order = if i % 3 == 0 { Order::Move { to: Vec2::X, attack_move: false } } else { Order::Idle };
        }
        for (i, row) in st.orgs.iter_mut().enumerate() {
            row.destroyed = i % 7 == 0;
            row.actual_eff_state = i % 2 == 0;
            row.eff_actual_locked = i % 5 == 0;
            row.attack_efficiency = 0.73;
            row.attack_efficiency_desired = 0.81;
            row.task = (i % 3 == 1).then_some(combat::tasks::Task::Repair(0));
        }
        let serial = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
        let parallel = rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap();
        for pass in 0..3 {
            world.combat = st.clone();
            serial.install(|| refresh_efficiency_targets(&mut world));
            let reference = std::mem::replace(&mut world.combat, st);
            parallel.install(|| refresh_efficiency_targets(&mut world));
            st = std::mem::take(&mut world.combat);
            assert_eq!(st.orgs.len(), 579);
            for (i, (row, expected)) in st.orgs.iter_mut().zip(reference.orgs.iter()).enumerate() {
                assert_eq!(row.actual_eff_state, expected.actual_eff_state);
                assert_eq!(row.eff_actual_locked, expected.eff_actual_locked);
                assert_eq!(row.attack_efficiency_desired.to_bits(), expected.attack_efficiency_desired.to_bits());
                assert_eq!(row.attack_efficiency.to_bits(), 0.73f32.to_bits());
                row.task = ((i + pass) % 2 == 0).then_some(combat::tasks::Task::Repair(0));
                row.exhausted_state = (i + pass) % 13 == 0;
            }
        }
    }

    #[test]
    fn shared_efficiency_matches_direct_lookup_before_and_after_definition_edits() {
        use crate::data::{Formation, Modifier};
        let (mut w, mut st) = scene();
        let data = Arc::make_mut(&mut w.data);
        data.defs[1].formations = ["MiXeD", "unknown", "column"].map(|name| Formation {
            id: name.into(), ..Default::default()
        }).to_vec();
        for (name, amounts) in [("mixed", vec![16_777_216., -16_777_216., 0.25]), ("column", vec![-1.])] {
            data.formation_modifiers.insert(name.into(), amounts.into_iter().map(|amount| Modifier {
                kind: "multiply".into(), attribute: Some("attack_efficiency_desired".into()), amount, ..Default::default()
            }).collect());
        }
        let check = |w: &World, st: &CombatState| {
            for (i, f) in w.data.def(1).formations.iter().enumerate() {
                let direct = formation_efficiency_from_data(&w.data, &f.id);
                assert_eq!(st.shared_modifiers.formation_efficiency(w, 1, i).map(f32::to_bits), direct.map(f32::to_bits));
            }
            assert_eq!(st.shared_modifiers.formation_efficiency(w, 1, 4), None);
        };
        let _shared = w.data.clone();
        st.definition_tables(&w);
        check(&w, &st);
        assert_eq!(st.shared_modifiers.formation_efficiency(&w, 1, 0), Some(1.25));
        Arc::make_mut(&mut w.data).formation_modifiers.get_mut("mixed").unwrap()[2].amount = 0.5;
        check(&w, &st);
        let _new_shared = w.data.clone();
        st.definition_tables(&w);
        check(&w, &st);
        assert_eq!(st.shared_modifiers.formation_efficiency(&w, 1, 0), Some(1.5));
    }

    /// The regiment's Mind as `4CF480` case 4 builds it, in the arena.
    fn host_mind(w: &mut World) -> aa_mind::StateId {
        let key = ORGANIZATION_MIND;
        let built = aa_mind::construct::construct(aa_mind::construct::Kind::Regiment, key, &mut NoDraws, PRECISION).expect("regiment Mind");
        w.books.minds.install(key, HostedKind::Regiment, built).expect("installed");
        w.books.minds.state(key, MIND_EXHAUSTED).expect("the Exhausted state at +270")
    }

    fn training_scene(slots: usize, living: usize) -> (World, CombatState) {
        use crate::data::{Modifier, PropertyDef};
        let (mut w, mut st) = scene();
        let data = Arc::make_mut(&mut w.data);
        data.defs[0].morale_value = 5.0;
        data.defs[0].properties.push("infantry".into());
        data.defs[1].slots = vec![(0, [0.0; 2]); slots];
        data.properties.insert("training".into(), PropertyDef {
            id: "training".into(),
            required_properties: vec!["infantry".into()],
            modifiers: vec![Modifier { kind: "ADD".into(), attribute: Some("MORALE".into()), amount: 1.0, ..Default::default() }],
            ..Default::default()
        });
        for slot in 1..living {
            let m = w.spawn_actor_no_overlaps(0, Some(0), Vec3::ZERO, 0.0);
            w.actors[m as usize].org = Some(0);
            w.actors[m as usize].slot = Some(slot as u16);
            w.orgs[0].members.push(m);
        }
        st.prepare(&mut w);
        st.orgs[0].morale_max = slots as f32 * 5.0;
        (w, st)
    }

    #[test]
    fn entrenchment_rate_qualifies_through_the_layout_once() {
        use crate::data::{ActorStateDef, Modifier, PropertyDef};
        // Expanded v16.1, 2808 at 5495 and 5511. The regiment has
        // org_infantry, but the infantry_entrench requirement is infantry.
        for (entrenched, direct, member, expected) in [
            (true, false, true, 0x4232_aaab), // 45 - 0.5 / 1.5
            (true, true, true, 0x4232_aaab),
            (true, false, false, 44.5f32.to_bits()),
            (false, false, true, 44.5f32.to_bits()),
        ] {
            let (mut w, _) = training_scene(9, 9);
            let data = Arc::make_mut(&mut w.data);
            data.defs[1].properties.push("org_infantry".into());
            data.defs[1].morale_breakpoint = 20.0;
            if direct {
                data.defs[1].properties.push("infantry".into());
            }
            if !member {
                data.defs[0].properties.clear();
            }
            data.actor_states.insert(combat::ENTRENCHED_STATE.into(), ActorStateDef {
                properties: vec!["infantry_entrench".into()], ..Default::default()
            });
            data.properties.insert("infantry_entrench".into(), PropertyDef {
                id: "infantry_entrench".into(), required_properties: vec!["infantry".into()],
                modifiers: vec![Modifier { kind: "MULTIPLY".into(), attribute: Some("MORALE_LOSS_RATE".into()), amount: 0.5, ..Default::default() }],
                ..Default::default()
            });
            let mut st = CombatState::default();
            st.prepare(&mut w);
            st.orgs[0].entrenched = entrenched;
            st.orgs[0].engaged_by.push(1);
            w.books.org_mut(0).out_of_supply = true;
            maintenance(&mut w, &mut st, 0, 1.0);
            assert_eq!(w.orgs[0].morale, 45.0);
            maintenance(&mut w, &mut st, 0, 1.0);
            assert_eq!(w.orgs[0].morale.to_bits(), expected);
        }
    }

    #[test]
    fn entrenchment_technology_shortens_the_wait_for_a_resting_regiment() {
        use crate::data::{Modifier, PropertyDef};
        let (mut w, mut st) = scene();
        let data = Arc::make_mut(&mut w.data);
        data.defs[1].entrenchment_time = 30.;
        data.defs[1].properties.push("org_unit".into());
        data.properties.insert("tech_entrenchment".into(), PropertyDef {
            id: "tech_entrenchment".into(), required_properties: vec!["org_unit".into()],
            modifiers: vec![Modifier {
                kind: "MULTIPLY".into(), attribute: Some("ENTRENCHMENT_RATE".into()), amount: 0.25,
                ..Default::default()
            }],
            ..Default::default()
        });
        w.books.kingdom_mut(0, 0).technologies.push("tech_entrenchment".into());
        // Kursk T8977: 30 seconds at 1.25x takes 384 ticks. The next
        // maintenance check is T9375, after the one at T9359.
        st.orgs[0].rest_since = Some(8977. * DT);
        w.time = 9359. * DT;
        check_entrenchment(&w, &mut st, 0);
        assert!(!st.orgs[0].entrenched);
        w.time = 9375. * DT;
        check_entrenchment(&w, &mut st, 0);
        assert!(st.orgs[0].entrenched);
    }

    #[test]
    fn reform_keeps_existing_trenches_without_earning_new_ones() {
        use crate::data::{ActorStateDef, Modifier, PropertyDef};
        use crate::scheduler::{EVERY_SECOND, ORGANIZATION_SLOT, Owner};
        // Expanded 16.1, 2826 enters Reform at 5798. The next two
        // maintenance ticks replenish 2 and subtract 0.5 / 1.5.
        let (mut w, _) = training_scene(9, 9);
        let data = Arc::make_mut(&mut w.data);
        data.defs[1].morale_breakpoint = 20.0;
        data.defs[1].entrenchment_time = 30.0;
        data.actor_states.insert(combat::ENTRENCHED_STATE.into(), ActorStateDef {
            properties: vec!["infantry_entrench".into()], ..Default::default()
        });
        data.properties.insert("infantry_entrench".into(), PropertyDef {
            id: "infantry_entrench".into(), required_properties: vec!["infantry".into()],
            modifiers: vec![Modifier { kind: "MULTIPLY".into(), attribute: Some("MORALE_LOSS_RATE".into()), amount: 0.5, ..Default::default() }],
            ..Default::default()
        });
        let mut st = CombatState::default();
        st.prepare(&mut w);
        w.schedule_periodic(EVERY_SECOND, Owner::OrgComponent(0, ORGANIZATION_SLOT), 0);
        w.books.org_mut(0).out_of_supply = true;
        w.orgs[0].morale = f32::from_bits(0x4221_fb59);
        w.time = 5798.0 * DT;
        st.orgs[0].reform = Some(combat::Reform { since: w.time, next_think: w.time + 1.0 });
        st.orgs[0].entrenched = true;
        st.orgs[0].engaged_by.push(1);
        st.orgs[0].engaged_latch = true;
        org_tick(&mut w, &mut st, 0);
        assert!(st.orgs[0].entrenched);
        for (tick, expected) in [(5802, 0x4228_a604), (5818, 0x422f_50af)] {
            w.time = tick as f32 * DT;
            maintenance(&mut w, &mut st, 0, 1.0);
            assert_eq!(w.orgs[0].morale.to_bits(), expected);
        }
        st.orgs[0].entrenched = false;
        st.orgs[0].rest_since = Some(0.0);
        org_tick(&mut w, &mut st, 0);
        assert!(!st.orgs[0].entrenched);
        assert_eq!(st.orgs[0].rest_since, None);
    }

    #[test]
    fn experience_reads_the_last_published_value_of_an_occupied_hq() {
        use crate::data::Weapon;

        // Expanded 16.1: 2867 engages 2790 and 2786. Each layout names a
        // truck with no abilities. The deployed HQ has a Defender and
        // contributes a positive live value even at partial health.
        let (mut w, _) = scene();
        let data = Arc::make_mut(&mut w.data);
        data.defs[0].speed_max = 2.5;
        data.defs[0].morale_value = 5.0;
        data.defs[0].weapons = vec![Weapon { damage: 14.0, range: 12.0, recharge: 2.0, ..Default::default() }];
        data.defs.push(Def { class: Some(DefClass::Truck), health: 500.0, ..Default::default() });
        data.defs.push(Def {
            class: Some(DefClass::Building), components: 1 | (1 << 5), health: 2000.0, defense: 5.0,
            weapons: vec![Weapon { damage: 22.0, range: 20.0, recharge: 2.0, defender: true, ..Default::default() }],
            ..Default::default()
        });
        data.defs.push(Def { class: Some(DefClass::Organization), slots: vec![(2, [0.0; 2])], ..Default::default() });
        let hq = w.spawn_actor(3, Some(1), Vec3::ZERO, 0.0);
        w.actors[hq as usize].org = Some(1);
        w.actors[hq as usize].slot = Some(0);
        w.orgs.push(Organization {
            id: 1, def: 4, kingdom: 1, members: vec![hq], hq: None, order: Order::Idle,
            anchor: Vec2::ZERO, heading: 0.0, morale: 0.0, experience: 0.0, alive: true,
        });
        let mut st = CombatState::default();
        st.prepare(&mut w);
        w.books.actor_mut(hq).deploy = Some(crate::books::Deployment {
            kind: crate::books::DeployKind::Unpacking, into: 2, started: 0.0, done_at: 8.0,
        });
        maintenance(&mut w, &mut st, 1, 1.0);
        assert_eq!(st.orgs[1].maximum_combat_value, 0.0);
        w.books.actor_mut(hq).deploy = None;
        w.actors[hq as usize].health = 1000.0;
        maintenance(&mut w, &mut st, 1, 1.0);
        let source = st.orgs[0].maximum_combat_value;
        let target = st.orgs[1].maximum_combat_value;
        assert!(source > 0.0 && target > 0.0);
        assert_eq!(st.orgs[1].current_combat_value, target * 0.5);
        assert_eq!(st.extras().def(3).combat_value, 0.0);
        // A corps can be deployed outside any organization. Its Defender
        // still contributes even though the definition excludes it.
        let corps = w.spawn_actor(3, Some(1), Vec3::Y, 0.0);
        st.prepare(&mut w);
        assert_eq!(target_value(&mut w, &mut st, TargetRef::Actor(corps)).0, target);
        combat::insert_engage(&mut st, 0, TargetRef::Org(1), 1);
        st.orgs[0].engage_latch = true;
        maintenance(&mut w, &mut st, 0, 1.0);
        assert_eq!(w.orgs[0].experience, fstp(combat::experience_ratio(target, -1.0, source, st.rules())));
        // Removing a member does not erase the value used for kill credit.
        w.orgs[1].members.clear();
        assert_eq!(combat::org_value(&w, &st, 1), target);
        maintenance(&mut w, &mut st, 1, 1.0);
        assert_eq!(st.orgs[1].current_combat_value, 0.0);
        assert_eq!(st.orgs[1].maximum_combat_value, 0.0);
        // A vacant slot naming a combatant still counts toward +6C.
        w.books.org_mut(1).elements = Some(vec![0]);
        maintenance(&mut w, &mut st, 1, 1.0);
        assert_eq!(st.orgs[1].current_combat_value, 0.0);
        assert_eq!(st.orgs[1].maximum_combat_value, st.extras().def(0).combat_value);
    }

    #[test]
    fn promotion_rescales_morale_for_each_member_and_the_regiment() {
        use crate::data::{ExperienceLevel, Modifier};

        // Nine occupied slots worth 87 in total. At promotion, ten
        // separate +1 grants produce 0x42b5bc54. One rescale gives 0x42b5bc52.
        let (mut w, _) = training_scene(9, 9);
        let data = Arc::make_mut(&mut w.data);
        data.defs[0].morale_value = 9.;
        data.defs.push(Def { id: "leader".into(), morale_value: 15., ..data.defs[0].clone() });
        data.defs[1].slots[0].0 = 2;
        w.actors[0].def = 2;
        data.defs[1].experience_levels = vec![
            ExperienceLevel::default(),
            ExperienceLevel {
                required: 150.,
                modifiers: vec![Modifier { kind: "ADD".into(), attribute: Some("MORALE".into()), amount: 1., ..Default::default() }],
            },
        ];
        let mut st = CombatState::default();
        st.prepare(&mut w);
        assert_eq!(st.orgs[0].morale_max, 87.);
        w.orgs[0].morale = 81.5;
        award(&mut w, &mut st, 0, 150.);
        assert_eq!(st.orgs[0].morale_max, 97.);
        assert_eq!(w.orgs[0].morale.to_bits(), 0x42b5_bc54);

        // A vacancy keeps the slot's base value, losing only the rank bonus.
        let member = w.orgs[0].members.pop().unwrap();
        refresh_member_morale(&mut w, &mut st, 0);
        assert_eq!(st.orgs[0].morale_max, 96.);
        assert_eq!(w.orgs[0].morale.to_bits(), 0x42b3_dcb2);
        w.orgs[0].members.push(member);
        refresh_member_morale(&mut w, &mut st, 0);
        assert_eq!(st.orgs[0].morale_max, 97.);
        assert_eq!(w.orgs[0].morale.to_bits(), 0x42b5_bc54);
    }

    #[test]
    fn existing_training_applies_once_to_a_new_recruitment_layout() {
        // Kursk: the first soldier is already attached by the time the
        // late combat pass sees the newly produced regiment.
        let (mut w, mut st) = training_scene(9, 1);
        w.books.kingdom_mut(0, 0).technologies.push("training".into());
        w.books.org_mut(0).morale_before_members = true;
        init_org(&mut w, &mut st, 0);
        assert_eq!(st.orgs[0].morale_max, 46.);
        assert_eq!(w.orgs[0].morale, 46.);
        assert_eq!(morale_maximum(&w, &st, 0), 47.);
    }

    #[test]
    fn new_recon_regiment_keeps_its_innate_member_morale() {
        // LastFilm_0, regiment 2775: 25 base, 3 for the regiment,
        // and the same property on all five members.
        let (mut w, mut st) = training_scene(5, 5);
        let data = Arc::make_mut(&mut w.data);
        let mut recon = data.properties["training"].clone();
        recon.id = "recon".into();
        recon.required_properties.clear();
        recon.modifiers[0].amount = 3.;
        data.properties.insert("recon".into(), recon);
        data.defs[1].properties.push("recon".into());
        w.books.org_mut(0).morale_before_members = true;
        init_org(&mut w, &mut st, 0);
        assert_eq!(st.orgs[0].morale_max, 43.);
        assert_eq!(w.orgs[0].morale, 43.);

        // Each vacant slot loses only its copy of the regiment's +3.
        // Berlin's four casualties reduce +60 to 31 before restocking.
        w.orgs[0].morale = 21.5;
        let mut absent = Vec::new();
        for cap in [40., 37., 34., 31.] {
            absent.push(w.orgs[0].members.pop().unwrap());
            refresh_member_morale(&mut w, &mut st, 0);
            assert_eq!(st.orgs[0].morale_max, cap);
            assert_eq!(w.orgs[0].morale, cap * 0.5);
        }
        w.combat = st;
        for cap in [34., 37., 40., 43.] {
            let member = absent.pop().unwrap();
            w.orgs[0].members.push(member);
            combat::refresh_org_value(&mut w, 0, Some(member));
            combat::refresh_org_value(&mut w, 0, Some(member));
            assert_eq!(w.combat.orgs[0].morale_max, cap);
            assert_eq!(w.orgs[0].morale, cap * 0.5);
        }
    }

    #[test]
    fn training_refreshes_morale_immediately_per_recipient() {
        // Expanded 16.1, two regiments on the same research completion.
        // A single rescale of the first regiment loses one ULP.
        for (slots, living, before, maximum, after) in [
            (7, 7, 0x4209_1c72, 43.0, 0x4228_7369),
            (9, 5, 0x4130_0164, 51.0, 0x4147_790b),
        ] {
            let (mut w, mut st) = training_scene(slots, living);
            w.orgs[0].morale = f32::from_bits(before);
            combat::add_kingdom_technology_in(&mut w, &mut st, 0, "training".into(), None);
            assert_eq!(st.orgs[0].morale_max, maximum);
            assert_eq!(w.orgs[0].morale.to_bits(), after);
            // Ordinary losses and replacements do not reissue the technology.
            w.orgs[0].members.pop();
            st.prepare(&mut w);
            maintenance(&mut w, &mut st, 0, 0.0);
            assert_eq!(st.orgs[0].morale_max, maximum);
            combat::remove_kingdom_technology_in(&mut w, &mut st, 0, "training", None);
            assert_eq!(st.orgs[0].morale_max, slots as f32 * 5.0);
        }
    }

    #[test]
    fn vacant_slot_qualifies_regiment_only_and_direct_match_does_not_stack() {
        let (mut w, mut st) = training_scene(2, 1);
        let data = Arc::make_mut(&mut w.data);
        let infantry = data.defs[0].clone();
        data.defs.push(infantry);
        data.defs[0].properties.clear();
        w.books.org_mut(0).elements = Some(vec![0, 2]);
        combat::add_kingdom_technology_in(&mut w, &mut st, 0, "training".into(), None);
        assert_eq!(st.orgs[0].morale_max, 11.0);
        Arc::make_mut(&mut w.data).defs[1].properties.push("infantry".into());
        assert_eq!(morale_maximum(&w, &st, 0), 11.0);
    }

    #[test]
    fn a_fresh_mind_is_idle_578140() {
        let (mut w, mut st) = scene();
        assert_eq!(state_exact(&mut w, &mut st, 0), 1);
        lose_kind(&mut w, &mut st, 0, 10.0, 0);
        assert_eq!(w.orgs[0].morale, 30.0);
        assert!(w.books.minds.notes.is_empty(), "{:?}", w.books.minds.notes);
    }

    #[test]
    fn a_busy_mind_is_steady_and_loses_nothing_579660() {
        let (mut w, mut st) = scene();
        host_mind(&mut w);
        assert_eq!(state_exact(&mut w, &mut st, 0), 1);
        for (word, offset) in [(1usize, 0x28u32), (2, 0x2c)] {
            w.books.minds.arena.minds.get_mut(&mind_id(ORGANIZATION_MIND)).unwrap().words_24_30[word] = 1;
            assert_eq!(state_exact(&mut w, &mut st, 0), 2, "Mind +{offset:X}");
            lose_kind(&mut w, &mut st, 0, 10.0, 0);
            lose_kind(&mut w, &mut st, 0, 10.0, 4);
            assert_eq!(w.orgs[0].morale, 40.0, "Mind +{offset:X}");
            w.books.minds.arena.minds.get_mut(&mind_id(ORGANIZATION_MIND)).unwrap().words_24_30[word] = 0;
        }
        assert!(w.books.minds.notes.is_empty(), "{:?}", w.books.minds.notes);
    }

    /// `51D450` -> `52A8A0`: the Exhausted state anywhere on the Mind's stack, not
    /// aa-play's `exhausted_state` flag.
    #[test]
    fn the_exhausted_state_on_the_stack_declines_52a8a0() {
        let (mut w, mut st) = scene();
        let exhausted = host_mind(&mut w);
        st.orgs[0].exhausted_state = true;
        assert_eq!(state_exact(&mut w, &mut st, 0), 1, "the flag alone is not read");
        st.orgs[0].exhausted_state = false;
        let mind = w.books.minds.arena.minds.get_mut(&mind_id(ORGANIZATION_MIND)).unwrap();
        mind.stack.push_back(Some(exhausted));
        assert_eq!(state_exact(&mut w, &mut st, 0), 0, "a suspended Exhausted state counts");
    }

    #[test]
    fn reported_state_tracks_each_same_tick_change_to_the_hosted_stack() {
        let (mut w, st) = scene();
        host_mind(&mut w);
        w.combat = st;
        let tick = w.tick;
        for (offset, expected) in [
            (aa_mind::cai_thinks::KILL_OFFSET, RegimentState::Kill),
            (0x120, RegimentState::Chasing),
            (0x1cc, RegimentState::Engage),
            (0x1b8, RegimentState::Reform),
            (0x280, RegimentState::Unpack),
            (aa_mind::cai_thinks::SLEEP_OFFSET, RegimentState::Sleep),
        ] {
            let top = w.books.minds.state(ORGANIZATION_MIND, offset).unwrap();
            w.books.minds.arena.mind_mut(mind_id(ORGANIZATION_MIND)).unwrap().stack.push_front(Some(top));
            assert_eq!(crate::movement::fight_state_at(Some(offset)), crate::movement::fight_state(&w, 0));
            assert_eq!(reported_state(&w, &w.combat, 0), expected);
            assert_eq!(w.tick, tick);
        }
    }

    #[test]
    fn a_point_attack_uses_the_active_move_state_after_a_move_onto_a_target() {
        let (mut w, mut st) = scene();
        host_mind(&mut w);
        st.orgs[0].kill_is_move = true;
        st.orgs[0].move_is_kill = true;
        w.combat = st;
        w.orgs[0].order = Order::Move { to: Vec2::X, attack_move: true };
        let mv = w.books.minds.state(ORGANIZATION_MIND, aa_mind::cai_thinks::MOVE_OFFSET).unwrap();
        w.books.minds.arena.mind_mut(mind_id(ORGANIZATION_MIND)).unwrap().stack.push_front(Some(mv));
        assert_eq!(regiment_state(&w, 0), RegimentState::Move);
        let flags = crate::orders::mask::state_bits(&w, crate::world::Unit::Org(0));
        // Group 4 sets mind_attacking (bit 0) and clears mind_moving (bit 8).
        assert_eq!(flags & 0x101, 1);
    }

    #[test]
    fn retreat_mask_reads_busy_words_and_suspended_exhaustion() {
        let (mut w, st) = scene();
        let exhausted = host_mind(&mut w);
        w.combat = st;
        let takes = |w: &World| crate::orders::mask::takes(w, 0, crate::world::Unit::Org(0), 7);
        assert!(takes(&w));
        let id = mind_id(ORGANIZATION_MIND);
        let sleep = w.books.minds.state(ORGANIZATION_MIND, aa_mind::cai_thinks::SLEEP_OFFSET).unwrap();
        let mind = w.books.minds.arena.minds.get_mut(&id).unwrap();
        mind.stack.push_front(Some(sleep));
        mind.stack.push_back(Some(exhausted));
        assert!(!takes(&w));
        for offset in [0x28, 0x2c] {
            w.books.minds.set_word(ORGANIZATION_MIND, offset, 1);
            assert!(takes(&w));
            w.books.minds.set_word(ORGANIZATION_MIND, offset, 0);
            assert!(!takes(&w));
        }
    }

    #[test]
    fn retreat_penalty_reads_active_engage_and_both_attacker_lists() {
        let (mut w, st) = scene();
        host_mind(&mut w);
        w.combat = st;
        let key = ORGANIZATION_MIND;
        let engage = w.books.minds.state(key, 0x1cc).unwrap();
        let sleep = w.books.minds.state(key, aa_mind::cai_thinks::SLEEP_OFFSET).unwrap();
        let applies = |w: &World| crate::orders::retreat_penalty_applies(w, 0);
        let takes = |w: &World| crate::orders::mask::takes(w, 0, crate::world::Unit::Org(0), 7);
        w.books.minds.arena.minds.get_mut(&mind_id(key)).unwrap().stack.push_front(Some(engage));
        assert!(!takes(&w), "engaged below the retreat threshold");
        w.orgs[0].morale = 90.0;
        assert!(takes(&w), "engaged above the retreat threshold");
        assert!(!applies(&w), "no attacker");
        w.combat.orgs[0].defended_by.push(0);
        assert!(applies(&w), "defender alone");
        w.combat.orgs[0].defended_by.clear();
        w.combat.orgs[0].engaged_by.push(1);
        assert!(applies(&w), "regiment alone");
        w.orgs[0].morale = 40.0;
        w.combat.orgs[0].engage.push(combat::EngageTarget { target: TargetRef::Actor(0), priority: 1 });
        w.books.minds.arena.minds.get_mut(&mind_id(key)).unwrap().stack.push_front(Some(sleep));
        assert!(takes(&w), "a suspended Engage does not limit retreat");
        assert!(!applies(&w), "a target list alone does not activate Engage");
        let rout = w.books.minds.state(key, 0x20c).unwrap();
        w.books.minds.arena.minds.get_mut(&mind_id(key)).unwrap().stack.push_front(Some(rout));
        assert!(!takes(&w), "active Rout clears the command mask");
    }

    #[test]
    fn a_mind_out_of_the_arena_is_noted() {
        let (mut w, mut st) = scene();
        host_mind(&mut w);
        let arena = std::mem::take(&mut w.books.minds.arena);
        lose_kind(&mut w, &mut st, 0, 10.0, 0);
        assert_eq!(w.orgs[0].morale, 30.0);
        assert_eq!(w.books.minds.notes.len(), 1, "{:?}", w.books.minds.notes);
        assert!(w.books.minds.notes[0].contains("579660"), "{:?}", w.books.minds.notes);
        st.orgs[0].exhausted_state = true;
        assert_eq!(state_exact(&mut w, &mut st, 0), 0, "aa-play's flag stands in");
        w.books.minds.arena = arena;
        assert_eq!(state_exact(&mut w, &mut st, 0), 1);
        assert_eq!(w.books.minds.notes.len(), 2, "{:?}", w.books.minds.notes);
    }
}
