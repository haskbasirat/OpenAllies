//! Defeat when a kingdom has no buildings and no forces left; the
//! winning team. Owner: core.
//!
//! Each kingdom's economy tick runs the GKingdom victory checks
//! once world time (GWorld+0xE0) >= 1.0 (0x4E9C40, called
//! from `crate::economy`):
//! - 0x4E9960: a kingdom's counted actors (+0x2F4, predicate 0x4E1540) are
//!   its living organizations, its living actors that can recruit
//!   (RecruitComponent), and its trucks or packable buildings whose other
//!   form is an organization or can recruit. With TeamVictory (SVars.tgi:
//!   true) the whole team's count decides (0x4E64C0): when it is zero every
//!   kingdom of the team is defeated (0x4E9720 status 2, event 0x34);
//! - 0x4E9A40: with the CityVictoryRatio world rule above zero (default 0),
//!   a kingdom whose team owns at least that percentage of the cities
//!   (`owned / available * 100` at PC53) wins (event 0x39, 0x4E9720
//!   status 1);
//! - when only one team has undefeated kingdoms left it has won (status 1,
//!   event 0x35).
//! Independent kingdoms (+0x190) never lose and never win. A script's mission
//! results come through `crate::triggers` (4E9720 on the trigger path). Not
//! ported: the World+28 / mission-start / phase-6 guards (always open in a
//! custom battle).
use crate::world::{Event, KingdomId, World};

/// Native 0x4E1540 for a definition.
fn counts(world: &World, def: crate::data::DefId) -> bool {
    let d = world.data.def(def);
    d.has_component("OrganizationComponent") || d.has_component("RecruitComponent")
}

/// Number of counted actors of each kingdom (index = KingdomId).
pub fn counted(world: &World) -> Vec<u32> {
    let mut out = vec![0u32; world.kingdoms.len()];
    for org in &world.orgs {
        if org.alive && (org.kingdom as usize) < out.len() {
            out[org.kingdom as usize] += 1;
        }
    }
    for a in &world.actors {
        let Some(k) = a.kingdom.map(|k| k as usize).filter(|&k| k < out.len()) else { continue };
        if !a.alive || a.removed || a.org.is_some() {
            continue;
        }
        let d = world.data.def(a.def);
        if counts(world, a.def) || d.unpacks_to.or(d.packs_to).is_some_and(|other| counts(world, other)) {
            out[k] += 1;
        }
    }
    out
}

fn team_victory(world: &World) -> bool {
    world.data.rule_ci("TeamVictory").is_none_or(|v| v != 0.0)
}

/// The kingdom and, with TeamVictory, its team mates (World+0x154 order).
fn side(world: &World, k: KingdomId) -> Vec<usize> {
    let team = world.kingdoms[k as usize].team;
    let tv = team_victory(world);
    (0..world.kingdoms.len())
        .filter(|&i| !world.kingdoms[i].independent && (i == k as usize || (tv && world.kingdoms[i].team == team)))
        .collect()
}

/// A result is open: the kingdom plays, is not defeated (+0x19C) and the
/// battle is not over.
fn open(world: &World, k: KingdomId) -> bool {
    let kingdom = &world.kingdoms[k as usize];
    world.winner.is_none() && !kingdom.independent && !kingdom.defeated
}

/// 0x4E9960 for kingdom `k`. Its first test is Kingdom+238, the default
/// victory conditions (1 from the constructor 4E5370; a script turns them off
/// with kingdom_enable_default_victory_condition 114).
pub fn team_check(world: &mut World, k: KingdomId) {
    if (k as usize) >= world.kingdoms.len() || !open(world, k) || !crate::triggers::default_victory(world, k) {
        return;
    }
    // Every live organization contributes one to its owner's count, even
    // before its first member joins. Check the newest first to skip old
    // casualties. Never reuse this result across queue deliveries: the
    // last regiment can disappear before the next kingdom's check.
    if world.orgs.iter().rev().any(|org| org.alive && org.kingdom == k) {
        return;
    }
    let count = counted(world);
    let members = side(world, k);
    if members.iter().map(|&i| count[i]).sum::<u32>() > 0 {
        return;
    }
    for i in members {
        if !world.kingdoms[i].defeated {
            world.kingdoms[i].defeated = true;
            world.events.push(Event::KingdomDefeated { kingdom: i as u32 });
        }
    }
    resolve(world);
}

/// 0x4E9A40 for kingdom `k`.
pub fn city_check(world: &mut World, k: KingdomId) {
    if (k as usize) >= world.kingdoms.len() || !open(world, k) {
        return;
    }
    let ratio = world.data.rule_ci("CityVictoryRatio").map_or(0, |v| v as i32);
    if ratio <= 0 {
        return;
    }
    // 4F1B30: the cities of the world; 4E3AB0: those a kingdom owns.
    let cities: Vec<Option<KingdomId>> = world.actors.iter().filter(|a| a.alive && !a.removed && world.data.def(a.def).city).map(|a| a.kingdom).collect();
    let available = cities.len() as i32;
    if available <= 0 {
        return;
    }
    let members = side(world, k);
    let owned = cities.iter().filter(|c| c.is_some_and(|o| members.contains(&(o as usize)))).count() as i32;
    // fild owned; fidiv available; fmul 100.0f; fild ratio; fcompp (PC53).
    let percent = f64::from(owned) / f64::from(available) * 100.0;
    if f64::from(ratio) <= percent {
        let team = world.kingdoms[k as usize].team;
        world.winner = Some(team);
        world.events.push(Event::Victory { team });
    }
}

/// The city objective the objectives display adds (0x633430 ->
/// `objective_city_ratio|ddd`): cities needed, owned by the kingdom's team,
/// and in the world; `complete` stands for Kingdom+314 (0x4E9A40 set it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CityObjective {
    pub needed: i32,
    pub owned: i32,
    pub available: i32,
    pub complete: bool,
}

/// 0x633430: while the CityVictoryRatio rule is on and the world has cities
/// (0x4F1B50), ceil(ratio * 0.01 * cities) (the display's arithmetic, single
/// precision on the UI thread).
pub fn city_objective(world: &World, k: KingdomId) -> Option<CityObjective> {
    let ratio = world.data.rule_ci("CityVictoryRatio").map_or(0, |v| v as i32);
    let team = world.kingdoms.get(k as usize)?.team;
    if ratio <= 0 {
        return None;
    }
    let cities: Vec<Option<KingdomId>> = world.actors.iter().filter(|a| a.alive && !a.removed && world.data.def(a.def).city).map(|a| a.kingdom).collect();
    let available = cities.len() as i32;
    if available <= 0 {
        return None;
    }
    let members = side(world, k);
    let owned = cities.iter().filter(|c| c.is_some_and(|o| members.contains(&(o as usize)))).count() as i32;
    let needed = (ratio as f32 * 0.01 * available as f32).ceil() as i32;
    let complete = world.winner == Some(team) && f64::from(ratio) <= f64::from(owned) / f64::from(available) * 100.0;
    Some(CityObjective { needed, owned, available, complete })
}

/// 0x4E9720's end of battle: one team left wins; nobody left ends it.
fn resolve(world: &mut World) {
    let mut all: Vec<u32> = world.kingdoms.iter().filter(|k| !k.independent).map(|k| k.team).collect();
    all.sort_unstable();
    all.dedup();
    let mut teams: Vec<u32> = world.kingdoms.iter().filter(|k| !k.defeated && !k.independent).map(|k| k.team).collect();
    teams.sort_unstable();
    teams.dedup();
    if all.len() < 2 || world.winner.is_some() {
        // A battle of one team has nobody to win against.
        return;
    }
    if teams.len() == 1 {
        world.winner = Some(teams[0]);
        world.events.push(Event::Victory { team: teams[0] });
    } else if teams.is_empty() {
        // Everybody fell in the same tick: no winner, the battle is over.
        world.winner = Some(u32::MAX);
    }
}

/// Both checks for every kingdom, as the economy ticks run them (for callers
/// that step systems by hand).
pub fn tick(world: &mut World) {
    if f32::from_bits(world.clock.begin.0) < 1.0 {
        return;
    }
    for k in 0..world.kingdoms.len() as KingdomId {
        team_check(world, k);
        city_check(world, k);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Def, GameData};
    use crate::world::{Controller, Kingdom};

    fn battle(shared_victory: bool) -> World {
        let mut data = GameData::default();
        data.rules.insert("TeamVictory".into(), if shared_victory { 1.0 } else { 0.0 });
        data.defs.push(Def { health: 10., unpacks_to: Some(1), ..Default::default() });
        data.defs.push(Def { health: 10., components: 1 << 16, ..Default::default() }); // RecruitComponent
        let mut w = World::empty(data.into(), Default::default(), 1);
        for (id, team) in [(0, 0), (1, 0), (2, 1)] {
            w.kingdoms.push(Kingdom {
                id, team, name: String::new(), nation: String::new(), color: [0; 3], controller: Controller::Human,
                stockpile: [0.; 3], income: [0.; 3], unit_limit: 0., units_used: 0., defeated: false, independent: false,
            });
        }
        w
    }

    #[test]
    fn losing_the_last_regiment_is_visible_to_the_next_ally_check() {
        let mut w = battle(true);
        let org = crate::production::new_organization(&mut w, 0, 0, glam::Vec2::ZERO, 0., None);
        w.events.clear();
        assert_eq!(counted(&w), [1, 0, 0]);
        team_check(&mut w, 0);
        team_check(&mut w, 1);
        assert!(w.events.is_empty());
        w.orgs[org as usize].alive = false;
        team_check(&mut w, 1);
        assert_eq!(w.events, [
            Event::KingdomDefeated { kingdom: 0 },
            Event::KingdomDefeated { kingdom: 1 },
            Event::Victory { team: 1 },
        ]);
        assert_eq!(w.winner, Some(1));
    }

    #[test]
    fn without_shared_victory_only_own_forces_and_recruiting_forms_count() {
        let mut w = battle(false);
        crate::production::new_organization(&mut w, 0, 1, glam::Vec2::ZERO, 0., None);
        let truck = w.spawn_actor_no_overlaps(0, Some(0), glam::Vec3::ZERO, 0.);
        w.events.clear();
        team_check(&mut w, 0);
        assert!(w.events.is_empty());
        w.actors[truck as usize].removed = true;
        team_check(&mut w, 0);
        assert_eq!(w.events, [Event::KingdomDefeated { kingdom: 0 }]);
        assert!(!w.kingdoms[1].defeated);
        assert_eq!(w.winner, None);
    }
}
