//! Reactive AI response to incoming bombardment (7B6810).
use super::{Assignment, Command, Ctx, Key, OrgId, Player, SaiRng, moving, to_recover};
use crate::ai::{data, goals, view};
use crate::combat::{self, TargetRef};
use crate::orders::ActorOrder;
use crate::world::{ActorId, Unit, World};
use glam::Vec2;
use std::collections::HashMap;

/// 4A7100 and 4A9A60 both index the active assignment by goal type.
pub(super) fn kind(assignment: &Assignment) -> Option<usize> {
    Some(match assignment.key {
        Key::Attack(_) => data::ATTACK_REGION,
        Key::Defend(_) => data::DEFEND_REGION,
        Key::Explore(..) => data::EXPLORE,
        Key::Bombard(_) => data::BOMBARD,
        Key::Recover(_) => data::RECOVER,
        Key::Repair(_) => data::REPAIR,
        Key::Unpack(_) => data::UNPACK,
        Key::Construct(..) => data::CONSTRUCT,
        Key::AirAttack(_) | Key::AirAttackOrg(_) => data::AIR_ATTACK,
        Key::Attach(_) => data::ATTACH,
        Key::Research(..) => data::RESEARCH,
        Key::Recruit(..) => data::RECRUIT,
        Key::Destroy(_) => data::DESTROY,
        Key::AttackThing(_) => return None,
    })
}

#[derive(Default)]
struct Record {
    attackers: Vec<TargetRef>,
    garrisons: Vec<ActorId>,
}

impl Record {
    /// 7AE950 walks the incoming +128 links. Aircraft identify their
    /// airfield, and multiple guns of a single regiment are one attacker.
    fn incoming(&mut self, w: &World, links: &[TargetRef]) {
        for &link in links {
            if !combat::target_alive(w, link) {
                continue;
            }
            let target = match link {
                TargetRef::Org(_) => link,
                TargetRef::Actor(a) => {
                    if combat::air::is_aircraft(w, a)
                        && let Some(home) = combat::air::home(w, a)
                    {
                        TargetRef::Actor(home)
                    } else if let Some(city) = w.books.actor(a).and_then(|b| b.block_of) {
                        TargetRef::Actor(city)
                    } else {
                        combat::target_ref(w, a)
                    }
                }
            };
            if combat::target_alive(w, target) && !self.attackers.contains(&target) {
                self.attackers.push(target);
            }
        }
    }

    fn observe(&mut self, w: &World, id: ActorId) {
        if !w.actor(id).is_some_and(|x| x.alive && !x.removed) {
            return;
        }
        if let Some(state) = w.combat.actor(id) {
            self.incoming(w, &state.attacked_by);
        }
        if let Some(d) = w.books.actor(id).and_then(|b| b.denizen.as_ref()) {
            self.garrisons.push(id);
            for a in d.slots.iter().filter_map(|s| s.occupant) {
                if let Some(state) = w
                    .combat
                    .actor(a)
                    .filter(|_| combat::target_alive(w, TargetRef::Actor(a)))
                {
                    self.incoming(w, &state.attacked_by);
                }
            }
        }
    }

    /// Compare all available defenders against the home region, combined
    /// attacker CV and each distinct enemy destination. Equality holds fire.
    fn sally(&self, c: &Ctx<'_, '_>, index: &HashMap<OrgId, usize>, pos: Vec2) -> bool {
        let w = c.view.world;
        if self.attackers.is_empty() {
            return false;
        }
        let available: f32 = self
            .garrisons
            .iter()
            .rev()
            .filter_map(|&id| w.books.actor(id)?.denizen.as_ref())
            .map(|d| d.value)
            .sum();
        if available <= c.hostile(c.region_of(pos), false) {
            return false;
        }
        let mut enemy = 0.;
        let mut destination = false;
        for &attacker in self.attackers.iter().rev() {
            let (p, cv) = match attacker {
                TargetRef::Org(o) => {
                    let Some(&i) = index.get(&o) else {
                        return false;
                    };
                    let ov = &c.view.orgs[i];
                    (ov.pos, ov.cv)
                }
                TargetRef::Actor(a) => {
                    let x = &w.actors[a as usize];
                    (x.pos.truncate(), view::actor_cv(w, a, c.cv(x.def)))
                }
            };
            enemy += cv;
            if self
                .garrisons
                .iter()
                .any(|&id| w.actors[id as usize].pos.truncate() != p)
            {
                if available <= c.hostile(c.region_of(p), false) {
                    return false;
                }
                destination = true;
            }
        }
        destination && available > enemy
    }

    fn respond(
        &self,
        c: &Ctx<'_, '_>,
        player: &mut Player,
        index: &HashMap<OrgId, usize>,
        pos: Vec2,
        kind: Option<usize>,
        commands: &mut Vec<Command>,
    ) {
        let w = c.view.world;
        let f = &c.ego.flares;
        let priority = kind
            .and_then(|k| f.attack_bombarder_goal_priority.get(&k).copied())
            .unwrap_or(f.attack_bombarder_default_priority);
        // 7AE950 prepends distinct targets. 7B0610 combines internal
        // non-additive flares in this order, respecting value and expiry.
        for &attacker in self.attackers.iter().rev() {
            let id = match attacker {
                TargetRef::Actor(a) => w.ids.actor(a),
                TargetRef::Org(o) => w.ids.org(o),
            };
            if let Some(id) = id {
                goals::add_flare(
                    player,
                    Key::AttackThing(id.raw()),
                    priority,
                    c.now + f.attack_bombarder_duration,
                );
            }
        }
        if self.garrisons.is_empty() {
            return;
        }
        let forth = self.sally(c, index, pos);
        for &id in self.garrisons.iter().rev() {
            if w.books
                .actor(id)
                .and_then(|b| b.denizen.as_ref())
                .is_some_and(|d| d.sally != forth)
            {
                commands.push(Command::Order {
                    kingdom: c.view.kingdom,
                    units: vec![Unit::Actor(id)],
                    order: ActorOrder::Sally { forth },
                });
            }
        }
    }
}

pub(super) fn think(
    c: &Ctx<'_, '_>,
    player: &mut Player,
    index: &HashMap<OrgId, usize>,
    rng: &mut SaiRng,
    commands: &mut Vec<Command>,
) {
    let w = c.view.world;
    for (i, ov) in c
        .view
        .orgs
        .iter()
        .enumerate()
        .filter(|(_, o)| o.owner == c.view.me && !o.routing)
    {
        let mut record = Record::default();
        if let Some(s) = w.combat.org(ov.id) {
            record.incoming(w, &s.attacked_by);
        }
        let members = &w.orgs[ov.id as usize].members;
        for &m in members {
            record.observe(w, m);
        }
        let goal = player.memory.assigned.get(&ov.id).and_then(kind);
        record.respond(c, player, index, ov.pos, goal, commands);
        // 79F390 checks 4D12C0 on the regiment and its members. An
        // immobile, unengaged regiment can enter its recovery goal only
        // while being bombarded and with no order pending (+20).
        if record.attackers.is_empty()
            || !ov.military
            || moving(c, ov)
            || w.combat.org(ov.id).is_some_and(|s| s.mind_engaged())
            || player.pending(ov.id, c.now)
        {
            continue;
        }
        let mut ordered = false;
        for command in commands.iter() {
            crate::ai::for_each_sender_org(command, |o| ordered |= o == ov.id);
        }
        if !ordered
            && (crate::orders::mask::is_immobile(w, Unit::Org(ov.id))
                || members.iter().any(|&m| {
                    combat::target_alive(w, TargetRef::Actor(m))
                        && crate::orders::mask::is_immobile(w, Unit::Actor(m))
                }))
        {
            to_recover(c, player, i, rng, commands);
        }
    }
    for b in c
        .view
        .buildings
        .iter()
        .filter(|b| b.owner == Some(c.view.me))
    {
        let books = w.books.actor(b.id);
        if w.actors[b.id as usize].org.is_some() || books.is_some_and(|b| b.block_of.is_some()) {
            continue;
        }
        let mut record = Record::default();
        record.observe(w, b.id);
        if let Some(books) = books {
            for &block in &books.city_blocks {
                record.observe(w, block);
            }
        }
        record.respond(c, player, index, b.pos, None, commands);
    }
}
