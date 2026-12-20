//! Normal-gameplay campaign verification harness across all 26 scripted maps
//! (2 tutorials, 12 Allied, 12 Axis) plus scripted defeat checks.
//!
//! Strictly uses legal player actions only:
//! - `Command::*` orders (`Move`, `Attack`, `Stop`, `Bombard`, `AirAttack`,
//!   `AirRecon`, `Deploy`, `Pack`, `Recruit`, `Attach`, `UseAbility`, etc.)
//! - `triggers::set_selection` for owned units
//! - `triggers::script_heard` ONLY when `triggers::listening` is true for a
//!   corresponding player UI action
//!
//! Never forces victory, skips triggers, or calls `aid_kill` / `aid_capture`.
//! Run with:
//! Set `AA_GAME_ROOT` to the installed game folder, then run
//! `cargo test -p aa-play --release --test campaign_playthroughs <filter> -- --ignored --nocapture`.
use aa_play::ids::Thing;
use aa_play::triggers::{self, Notice, ScriptThing, armed, script_thing};
use aa_play::world::{AbilityTarget, Command};
use aa_play::{
    ActorId, Controller, GameData, GameMap, KingdomId, PlayerSetup, SkirmishSetup, Unit, World,
};
use glam::Vec2;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

fn root() -> PathBuf {
    PathBuf::from(
        std::env::var("AA_GAME_ROOT")
            .expect("set AA_GAME_ROOT to the folder of the installed game"),
    )
}

fn game_data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(GameData::load(&root()).expect("GameData::load")))
        .clone()
}

fn ai_data() -> Arc<aa_play::ai::AiData> {
    static AI: OnceLock<Arc<aa_play::ai::AiData>> = OnceLock::new();
    AI.get_or_init(|| Arc::new(aa_play::ai::AiData::load(&root()).expect("AiData::load")))
        .clone()
}

fn general_data() -> Arc<aa_play::special_ops::GeneralData> {
    static GEN: OnceLock<Arc<aa_play::special_ops::GeneralData>> = OnceLock::new();
    GEN.get_or_init(|| {
        Arc::new(aa_play::special_ops::GeneralData::load(&root(), &game_data()).expect("GeneralData::load"))
    })
    .clone()
}

/// Exact mission setup matching `crates/aa-bevy/src/campaign/missions.rs::mission_setup`.
fn load_mission(map_id: &str, seed: u64, difficulty: Option<i32>) -> (World, KingdomId) {
    let data = game_data();
    let map = Arc::new(
        GameMap::load_with(&root(), map_id, &data).unwrap_or_else(|e| panic!("{map_id}: {e:#}")),
    );
    let rmp = aa_play::map::read_rmp(&root(), map_id)
        .unwrap_or_else(|e| panic!("{map_id}: read_rmp: {e:#}"));
    let archive = aa_mapworld::archive::MapArchive::from_bytes(rmp).expect("MapArchive");
    let header =
        aa_mapworld::header::MapHeader::decode(&archive.decode_chunk("MAP_HEADER", 64 << 20).unwrap())
            .expect("MapHeader");
    let fixed_rule = |ids: &str| {
        header
            .rules
            .rules
            .iter()
            .find(|r| r.kind == 2 && String::from_utf16_lossy(&r.key).eq_ignore_ascii_case(ids))
            .map(|r| f32::from_bits(r.value))
    };
    let person = map
        .player_slots
        .iter()
        .position(|&slot| {
            header.parameters.kingdoms.iter().any(|k| {
                k.byte_28 != 0
                    && k.byte_10 == 0
                    && String::from_utf16_lossy(&k.id).eq_ignore_ascii_case(&map.slots[slot].id)
            })
        })
        .unwrap_or_else(|| panic!("{map_id}: no playable kingdom"));
    let mut players = Vec::new();
    for (start, &slot) in map.player_slots.iter().enumerate() {
        let s = &map.slots[slot];
        let nation = s
            .nation
            .clone()
            .filter(|n| data.nation(n).is_some())
            .unwrap_or_else(|| {
                if s.team == 0 {
                    "usa".into()
                } else {
                    "ger".into()
                }
            });
        let team = if s.team == u32::MAX || s.team_id.is_empty() {
            map.teams.len() as u32 + start as u32
        } else {
            s.team
        };
        let p = PlayerSetup {
            name: s.id.clone(),
            nation,
            team,
            color: [255, 255, 255],
            controller: if person == start {
                Controller::Human
            } else {
                Controller::Computer(1)
            },
            start,
        };
        if person == start {
            players.insert(0, p);
        } else {
            players.push(p);
        }
    }
    let setup = SkirmishSetup {
        map_id: map_id.into(),
        players,
        starting_resources: fixed_rule("ResourceStockpileDefault"),
        seed,
    };
    let mut w =
        World::new_skirmish(data, map.clone(), &setup).unwrap_or_else(|e| panic!("{map_id}: {e:#}"));
    aa_play::ai::attach(&mut w, ai_data());
    aa_play::ai::set_seed(&mut w, setup.seed as u32);
    aa_play::special_ops::attach(&mut w, general_data());
    for (i, p) in setup.players.iter().enumerate() {
        if let Some(faction) = map.slots[map.player_slots[p.start]].faction.as_deref() {
            aa_play::special_ops::set_general(&mut w, i as KingdomId, Some(faction));
        }
    }
    aa_play::special_ops::assign_missing_generals(&mut w);
    if let Some(xp) = fixed_rule("StartingExperience") {
        aa_play::special_ops::set_starting_experience(&mut w, xp);
    }
    if let Some(diff) = difficulty {
        triggers::set_difficulty(&mut w, diff);
    }
    assert!(triggers::attach(&mut w, &root()), "{map_id}: no TRIGGERS");
    let local = w
        .kingdoms
        .iter()
        .find(|k| k.controller == Controller::Human)
        .expect("human kingdom")
        .id;
    (w, local)
}

#[derive(Default)]
struct MissionReport {
    map_id: String,
    script_name: String,
    elapsed_wall_s: f32,
    game_s: f32,
    result: u32,
    winner: Option<u32>,
    triggers_off: usize,
    triggers_total: usize,
    objectives: Vec<(String, bool, u32, String)>,
    fired: Vec<String>,
    notes: Vec<String>,
    transports: usize,
    abilities: usize,
    banners: usize,
    cutscenes: usize,
}

impl MissionReport {
    fn print(&self, armed_left: &[triggers::ArmedTrigger]) {
        eprintln!(
            "RESULT {}: {} ({:.1}s wall, {:.0}s game) result={} winner={:?} triggers={}/{} transports={} abilities={} banners={} cutscenes={} notes={}",
            self.map_id,
            self.script_name,
            self.elapsed_wall_s,
            self.game_s,
            self.result,
            self.winner,
            self.triggers_off,
            self.triggers_total,
            self.transports,
            self.abilities,
            self.banners,
            self.cutscenes,
            self.notes.len()
        );
        for (k, primary, state, txt) in &self.objectives {
            eprintln!(
                "    OBJ [{}] {k} state={state} {txt}",
                if *primary { "P" } else { "S" }
            );
        }
        for n in &self.notes {
            eprintln!("    NOTE {n}");
        }
        if self.result != 1 {
            for f in self.fired.iter().rev().take(8).rev() {
                eprintln!("    fired {f}");
            }
            for a in armed_left
                .iter()
                .filter(|a| a.waits.iter().any(|e| e.name != "activation_time"))
                .take(12)
            {
                let waits = a
                    .waits
                    .iter()
                    .map(|e| format!("{}({})", e.name, e.parameters.join(",")))
                    .collect::<Vec<_>>()
                    .join(" ");
                eprintln!("    asks {}: {waits}", a.name);
            }
        }
    }
}

#[derive(Clone)]
struct Strategy {
    max_seconds: u32,
    /// Optional difficulty override (0 easy, 1 medium, 2 hard). None uses map default.
    difficulty: Option<i32>,
    /// Whether the normal-gameplay player should recruit additional forces and deploy HQs/depots.
    macro_play: bool,
    /// Whether the player should use offensive orders (false for pure defeat tests).
    active_play: bool,
    /// Whether to defend objectives / stay near home base instead of pushing all units out.
    defend_only: bool,
    /// Specific actor script ids/hexes to prioritize attacking/capturing first.
    priority_targets: &'static [&'static str],
    /// If set, escort these actors toward the given area script hex.
    escort_area: Option<&'static str>,
    /// Explicit actor script ids/hexes that should stay defended if enemies approach.
    defend_actors: &'static [&'static str],
    /// Seed.
    seed: u64,
    /// Max combat regiments recruited by the player macro loop (0 = default 12).
    max_regiments: usize,
    /// Minimum combat regiments before marching out to attack (0 = immediate push).
    rally_min_regs: usize,
    /// Radius around `defend_actors` to engage threats (0 = default 35m).
    hold_radius: f32,
    /// If true, never issue Move/Attack orders to already-entrenched regiments.
    hold_entrenched: bool,
}

impl Default for Strategy {
    fn default() -> Self {
        Self {
            max_seconds: 2400,
            difficulty: None,
            macro_play: true,
            active_play: true,
            defend_only: false,
            priority_targets: &[],
            escort_area: None,
            defend_actors: &[],
            seed: 1,
            max_regiments: 32,
            rally_min_regs: 0,
            hold_radius: 35.0,
            hold_entrenched: false,
        }
    }
}

fn find_land_spot(w: &World, near: Vec2) -> Option<Vec2> {
    let is_land = |p: Vec2| {
        if p.x < 4.0
            || p.y < 4.0
            || p.x >= w.map.world_extents[0] - 4.0
            || p.y >= w.map.world_extents[1] - 4.0
        {
            return false;
        }
        let flags = w.map.cell_flags(p);
        (flags & (aa_play::map::BLOCKED | aa_play::map::NOT_LAND_PASSABLE)) == 0
            && ((flags & aa_play::map::TERRAIN_TYPE_MASK) >> aa_play::map::TERRAIN_TYPE_SHIFT) == 0
    };
    if is_land(near) {
        return Some(near);
    }
    for r in [10.0f32, 20.0, 30.0, 42.0, 56.0, 72.0, 90.0, 110.0, 135.0, 160.0, 180.0] {
        let steps = if r <= 42.0 { 16 } else { 24 };
        for i in 0..steps {
            let ang = (i as f32 / steps as f32) * std::f32::consts::TAU;
            let cand = near + Vec2::new(ang.cos() * r, ang.sin() * r);
            if is_land(cand) {
                return Some(cand);
            }
        }
    }
    None
}

fn find_deploy_spot(w: &World, truck: ActorId, building_def: u32, anchor: Vec2) -> Option<Vec2> {
    let facing = Vec2::new(0.0, -1.0);
    // Try anchor first, then expanding rings like a player moving the placement preview.
    let mut rings = vec![anchor];
    for r in [8.0f32, 14.0, 20.0, 28.0, 36.0, 48.0, 64.0] {
        let steps = if r <= 20.0 { 12 } else { 16 };
        for i in 0..steps {
            let ang = (i as f32 / steps as f32) * std::f32::consts::TAU;
            rings.push(anchor + Vec2::new(ang.cos() * r, ang.sin() * r));
        }
    }
    for cand in rings {
        if cand.x < 4.0
            || cand.y < 4.0
            || cand.x >= w.map.world_extents[0] - 4.0
            || cand.y >= w.map.world_extents[1] - 4.0
        {
            continue;
        }
        let (snapped, _) = aa_play::deploy::placement(w, building_def, cand, -std::f32::consts::FRAC_PI_2);
        if aa_play::deploy::spot_clear_facing(w, building_def, snapped, facing, Some(truck)).is_ok() {
            return Some(snapped);
        }
    }
    None
}

fn same_team(w: &World, a: Option<KingdomId>, b: KingdomId) -> bool {
    let Some(a) = a else { return false };
    let ta = w.kingdoms.get(a as usize).map(|k| (k.team, k.independent));
    let tb = w.kingdoms.get(b as usize).map(|k| (k.team, k.independent));
    match (ta, tb) {
        (Some((ta, false)), Some((tb, false))) => ta == tb,
        _ => a == b,
    }
}

fn actor_of_param(w: &World, param: &str) -> Option<ActorId> {
    match script_thing(w, param) {
        Some(ScriptThing::Thing(Thing::Actor(a))) => Some(a),
        Some(ScriptThing::Thing(Thing::Org(o))) => w.orgs.get(o as usize).and_then(|o| o.members.first().copied()),
        _ => None,
    }
}

fn is_supply_truck(w: &World, actor: &aa_play::world::Actor) -> bool {
    let d = w.data.def(actor.def);
    d.unpacks_to.is_some_and(|u| {
        let uid = w.data.def(u).id.to_ascii_lowercase();
        uid.contains("depot_supply") || uid.contains("supply")
    })
}

fn is_resource_depot_truck(w: &World, actor: &aa_play::world::Actor) -> bool {
    let d = w.data.def(actor.def);
    d.unpacks_to.is_some_and(|u| {
        let uid = w.data.def(u).id.to_ascii_lowercase();
        uid.contains("depot_ammo") || uid.contains("depot_oil")
    })
}

fn naval_cash_safe(w: &World, k: KingdomId, spend: f32, has_ships: bool, emergency_landing: bool) -> bool {
    if !has_ships {
        return true;
    }
    let kd = &w.kingdoms[k as usize];
    if kd.income[0] >= 0.0 {
        return true;
    }
    if emergency_landing {
        return kd.stockpile[0] - spend >= 40.0;
    }
    kd.stockpile[0] - spend >= 140.0
}

fn recruit_money_cost(w: &World, building: ActorId, def: u32) -> f32 {
    aa_play::production::recruit_cost(w, building, def)
        .first()
        .copied()
        .unwrap_or(0.0)
}

fn have_depot_truck_or_queued(w: &World, k: KingdomId, needle: &str) -> bool {
    w.actors.iter().any(|a| {
        if !a.alive || a.removed || a.kingdom != Some(k) {
            return false;
        }
        let id = w.data.def(a.def).id.to_ascii_lowercase();
        if id.contains(needle) {
            return true;
        }
        w.books.actor(a.id).is_some_and(|b| {
            b.queue.items.iter().any(|it| w.data.def(it.def).id.to_ascii_lowercase().contains(needle))
                || b.transport.as_ref().is_some_and(|t| w.data.def(t.cargo).id.to_ascii_lowercase().contains(needle))
        })
    })
}

fn choose_depot_recruit(w: &World, k: KingdomId, building: ActorId) -> Option<u32> {
    let bdef = w.data.def(w.actors.get(building as usize)?.def);
    let kd = &w.kingdoms[k as usize];
    let want_ammo = kd.income[1] < 8.0 && !have_depot_truck_or_queued(w, k, "truck_ammo");
    let want_oil = kd.income[2] < 8.0 && !have_depot_truck_or_queued(w, k, "truck_oil");
    let any_oos = w.orgs.iter().any(|o| {
        o.alive
            && o.kingdom == k
            && is_combat_regiment(w, o)
            && w.books.org(o.id).is_some_and(|b| b.out_of_supply)
    });
    let supply_depots = w
        .actors
        .iter()
        .filter(|a| {
            a.alive
                && !a.removed
                && a.kingdom == Some(k)
                && w.data.def(a.def).id.to_ascii_lowercase().contains("depot_supply")
        })
        .count();
    let want_supply = any_oos && supply_depots < 3 && !have_depot_truck_or_queued(w, k, "truck_supply");
    let target = if want_ammo {
        "truck_ammo"
    } else if want_oil {
        "truck_oil"
    } else if want_supply {
        "truck_supply"
    } else {
        return None;
    };
    bdef.recruits.iter().copied().find(|&rd| {
        let id = w.data.def(rd).id.to_ascii_lowercase();
        id.contains(target) && affordable_recruit(w, k, building, rd)
    })
}

fn is_hq_truck(w: &World, actor: &aa_play::world::Actor) -> bool {
    let d = w.data.def(actor.def);
    d.unpacks_to.is_some_and(|u| {
        let uid = w.data.def(u).id.to_ascii_lowercase();
        uid.contains("corps") || uid.contains("hq_")
    })
}

fn is_combat_regiment(w: &World, o: &aa_play::world::Organization) -> bool {
    if !o.alive || o.members.is_empty() {
        return false;
    }
    let d = w.data.def(o.def);
    if d.max_attachments.is_some() {
        return false;
    }
    let id = d.id.to_ascii_lowercase();
    !id.contains("truck") && !id.contains("herd") && !id.contains("flock")
}

fn is_ship(w: &World, a: &aa_play::world::Actor) -> bool {
    let id = w.data.def(a.def).id.to_ascii_lowercase();
    id.contains("battleship") || id.contains("carrier") || id.contains("cruiser") || id.contains("destroyer")
}

fn is_airfield_or_carrier(w: &World, a: &aa_play::world::Actor) -> bool {
    let d = w.data.def(a.def);
    let id = d.id.to_ascii_lowercase();
    (d.category.eq_ignore_ascii_case("BUILDING") && id.contains("airfield") || id.contains("carrier"))
        && w.books.actor(a.id).is_some_and(|b| b.denizen.is_some())
}

fn is_drop_unit(w: &World, def: u32) -> bool {
    let id = w.data.def(def).id.to_ascii_lowercase();
    id.contains("paratrooper") || id.contains("amphib")
}

fn choose_hq_recruit(w: &World, k: KingdomId, building: ActorId) -> Option<u32> {
    let bdef = w.data.def(w.actors.get(building as usize)?.def);
    let is_building = bdef.category.eq_ignore_ascii_case("BUILDING");
    for &rd in &bdef.recruits {
        if !affordable_recruit(w, k, building, rd) {
            continue;
        }
        let id = w.data.def(rd).id.to_ascii_lowercase();
        let is_hq = id.contains("truck_armor")
            || id.contains("truck_mech")
            || id.contains("truck_infantry")
            || id.contains("truck_artillery")
            || id.contains("truck_corps");
        if is_hq && (!is_building || !id.contains("amphib")) {
            return Some(rd);
        }
    }
    None
}

fn affordable_recruit(w: &World, k: KingdomId, building: ActorId, def: u32) -> bool {
    if aa_play::production::busy(w, building) {
        return false;
    }
    let m = aa_play::production::recruit_requirements(w, building, def);
    m.properties.is_empty() && m.structures.is_empty() && aa_play::production::recruitability(w, building, def) >= 0 && {
        let cost = aa_play::production::recruit_cost(w, building, def);
        w.books
            .kingdom(k)
            .is_some_and(|b| cost.iter().enumerate().all(|(i, &c)| c <= 0.0 || b.stockpiled.get(i).copied().unwrap_or(0.0) >= c))
    }
}

fn choose_combat_recruit(w: &World, k: KingdomId, building: ActorId) -> Option<u32> {
    let d = w.data.def(w.actors.get(building as usize)?.def);
    let mut best: Option<(i32, u32)> = None;
    for &rd in &d.recruits {
        if !affordable_recruit(w, k, building, rd) {
            continue;
        }
        let rd_def = w.data.def(rd);
        let id = rd_def.id.to_ascii_lowercase();
        let score = if id.contains("truck") || id.contains("bunker") || id.contains("hq_") {
            continue;
        } else if id.contains("tank") || id.contains("armor") || id.contains("panzer") {
            95
        } else if id.contains("mechanized") || id.contains("mech") {
            85
        } else if id.contains("artillery") || id.contains("mortar") || id.contains("assault") {
            75
        } else if id.contains("anti_tank") || id.contains("at_") {
            65
        } else if id.contains("infantry") || id.contains("marine") || id.contains("para") {
            60
        } else if id.contains("recon") || id.contains("scout") {
            40
        } else {
            continue;
        };
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, rd));
        }
    }
    best.map(|(_, d)| d)
}

fn run_mission(map_id: &str, strat: Strategy) -> (World, KingdomId, MissionReport) {
    let t0 = std::time::Instant::now();
    let (mut w, k) = load_mission(map_id, strat.seed, strat.difficulty);
    let script_name = triggers::kingdom_script_name(&w, k).unwrap_or_default();
    let mut was_on: BTreeMap<u32, bool> = triggers::trigger_states(&w)
        .into_iter()
        .map(|t| (t.0, t.2))
        .collect();
    let mut fired = Vec::new();
    let mut pending: Vec<Command> = Vec::new();
    let mut last_order: BTreeMap<String, f32> = BTreeMap::new();
    let mut last_deploy_try: BTreeMap<ActorId, f32> = BTreeMap::new();
    let mut last_construct_try: f32 = -999.0;
    let mut building_org: Option<(u32, f32)> = None;
    let mut last_air: BTreeMap<ActorId, f32> = BTreeMap::new();
    let mut last_bombard: BTreeMap<ActorId, f32> = BTreeMap::new();
    let mut last_recruit_t = -999.0f32;
    let mut last_ability_t = -999.0f32;
    let mut result = 0u32;
    let mut seen_notices = 0usize;
    let mut transports = 0usize;
    let mut abilities = 0usize;
    let mut banners = 0usize;
    let mut cutscenes = 0usize;
    let mut selected_once: BTreeSet<String> = BTreeSet::new();

    for tick in 0..16 * strat.max_seconds {
        w.step(std::mem::take(&mut pending));
        for ev in &w.events {
            if std::env::var_os("AA_DBG").is_some() {
                match ev {
                    aa_play::world::Event::Refused { kingdom, reason } if *kingdom == k => {
                        eprintln!("  REFUSED T={:.2}: {reason}", w.time);
                    }
                    aa_play::world::Event::Recruited { kingdom, org, actor } if *kingdom == k => {
                        let what = org
                            .and_then(|o| w.orgs.get(o as usize))
                            .map(|o| format!("org={} ({})", o.id, w.data.def(o.def).id))
                            .or_else(|| {
                                actor
                                    .and_then(|a| w.actors.get(a as usize))
                                    .map(|a| format!("actor={} ({})", a.id, w.data.def(a.def).id))
                            })
                            .unwrap_or_default();
                        eprintln!("  RECRUITED T={:.2}: {what}", w.time);
                    }
                    _ => {}
                }
            }
        }
        if tick % 16 != 0 {
            continue;
        }
        if std::env::var_os("AA_DBG").is_some() && tick % (16 * 30) == 0 {
            for a in &w.actors {
                if a.alive && !a.removed && a.kingdom == Some(k) {
                    if let Some(b) = w.books.actor(a.id) {
                        if !b.queue.items.is_empty() {
                            eprintln!(
                                "  QUEUE T={:.0} a={} ({}): len={} head={} deadline={:.1} dur={:.1} pause={:?} sched={}",
                                w.time,
                                a.id,
                                w.data.def(a.def).id,
                                b.queue.items.len(),
                                w.data.def(b.queue.items[0].def).id,
                                b.queue.deadline,
                                b.queue.duration,
                                b.queue.pause_reason,
                                b.queue.scheduled
                            );
                        }
                        if let Some(tr) = &b.transport {
                            eprintln!(
                                "  TRANS T={:.0} a={} ({}): cargo={} pos={:?} dropped={}/{}",
                                w.time,
                                a.id,
                                w.data.def(a.def).id,
                                w.data.def(tr.cargo).id,
                                a.pos,
                                tr.dropped,
                                tr.count
                            );
                        }
                    }
                }
            }
        }
        // Track triggers and notices
        for (i, name, on) in triggers::trigger_states(&w) {
            let was = was_on.insert(i, on).unwrap_or(false);
            if was && !on {
                fired.push(format!("{:.0} {name}", w.time));
            }
        }
        let notices = triggers::notices(&w);
        for n in &notices[seen_notices..] {
            match n {
                Notice::Transport { .. } => transports += 1,
                Notice::Ability { .. } => abilities += 1,
                Notice::Banner { .. } => banners += 1,
                Notice::CutsceneMode(true) => cutscenes += 1,
                _ => {}
            }
        }
        seen_notices = notices.len();

        result = triggers::mission_result(&w, k);
        if result != 0 || w.winner.is_some() {
            break;
        }
        if !strat.active_play || triggers::cutscene(&w) {
            continue;
        }

        let mine = |w: &World, ks: &str| {
            ks.is_empty()
                || ks.eq_ignore_ascii_case(&script_name)
                || triggers::kingdom_script_name(w, k)
                    .is_some_and(|n| n.eq_ignore_ascii_case(ks))
        };

        // 1. Inspect armed triggers (what a player sees in objectives / tutorial prompts)
        let mut trigger_goals: Vec<(String, Option<ActorId>, Vec2, bool)> = Vec::new();
        let mut requested_unpacks: Vec<u32> = Vec::new();
        let mut requested_recruits: Vec<u32> = Vec::new();
        let mut requested_supply_at: Option<Vec2> = None;

        for a in armed(&w) {
            for e in &a.waits {
                let p = |i: usize| e.parameters.get(i).map(String::as_str).unwrap_or("");
                match e.name.as_str() {
                    "event_script_heard" => {
                        let cmd = p(0);
                        if triggers::listening(&w, cmd) {
                            triggers::script_heard(&mut w, cmd);
                            if let Some(ids) = cmd.strip_prefix("ActorDataSelectCommand ")
                                && let Some(def) = w.data.find(ids)
                                && !is_drop_unit(&w, def)
                            {
                                // Player clicked a recruit/build button that the UI asked for.
                                if let Some(b) = w.actors.iter().find(|x| {
                                    x.alive
                                        && !x.removed
                                        && x.kingdom == Some(k)
                                        && w.data.def(x.def).recruits.contains(&def)
                                }) {
                                    if affordable_recruit(&w, k, b.id, def) {
                                        pending.push(Command::Recruit {
                                            kingdom: k,
                                            building: b.id,
                                            def,
                                        });
                                    }
                                }
                            }
                        }
                    }
                    "actor_selected_by_kingdom" if mine(&w, p(1)) => {
                        let key = format!("sel:{}", p(0));
                        let unit = match script_thing(&w, p(0)) {
                            Some(ScriptThing::Thing(Thing::Actor(x))) => {
                                w.actor(x).filter(|a| a.alive).map(|_| Unit::Actor(x))
                            }
                            Some(ScriptThing::Thing(Thing::Org(x))) => {
                                w.orgs.get(x as usize).filter(|o| o.alive).map(|_| Unit::Org(x))
                            }
                            _ => None,
                        };
                        if let Some(u) = unit
                            && (selected_once.insert(key) || tick % (16 * 5) == 0)
                        {
                            triggers::set_selection(&mut w, k, vec![u]);
                        }
                    }
                    "actor_data_selected_by_kingdom" if mine(&w, p(1)) => {
                        let found = w
                            .actors
                            .iter()
                            .find(|x| {
                                x.alive
                                    && !x.removed
                                    && x.kingdom == Some(k)
                                    && w.data.def(x.def).id.eq_ignore_ascii_case(p(0))
                            })
                            .map(|x| Unit::Actor(x.id))
                            .or_else(|| {
                                w.orgs
                                    .iter()
                                    .find(|o| {
                                        o.alive
                                            && o.kingdom == k
                                            && w.data.def(o.def).id.eq_ignore_ascii_case(p(0))
                                    })
                                    .map(|o| Unit::Org(o.id))
                            });
                        if let Some(u) = found {
                            triggers::set_selection(&mut w, k, vec![u]);
                        }
                    }
                    "actor_enters_area" | "actor_inside_area" => {
                        let asked = actor_of_param(&w, p(0));
                        let mine_actor = asked.is_none_or(|x| {
                            w.actor(x).is_some_and(|x| x.alive && x.kingdom == Some(k))
                        });
                        if mine_actor
                            && let Some(ScriptThing::Area(at)) = script_thing(&w, p(1))
                        {
                            // Skip enemy ambush areas and plane killboxes
                            let lower = a.name.to_ascii_lowercase();
                            if !lower.contains("kill box")
                                && !lower.contains("killbox")
                                && !lower.contains("ambush")
                                && !lower.contains("sheep")
                                && !lower.contains("cow")
                            {
                                let is_plane = p(0).contains("fighter") || lower.contains("plane");
                                trigger_goals.push((format!("area:{}", p(1)), None, at, is_plane));
                            }
                        }
                    }
                    "actor_captured_by_kingdom" | "actor_owned_by_kingdom" if mine(&w, p(1)) => {
                        if let Some(x) = actor_of_param(&w, p(0))
                            .and_then(|x| w.actor(x))
                            .filter(|x| x.alive && !x.removed && x.kingdom != Some(k))
                        {
                            let city = w.data.def(x.def).city;
                            trigger_goals.push((
                                format!("cap:{}", p(0)),
                                (!city).then_some(x.id),
                                x.pos.truncate(),
                                false,
                            ));
                        }
                    }
                    "actor_destroys_actor" | "actor_is_dead" => {
                        let which = if e.name == "actor_destroys_actor" { 1 } else { 0 };
                        if let Some(x) = actor_of_param(&w, p(which))
                            .and_then(|x| w.actor(x))
                            .filter(|x| x.alive && !x.removed && !same_team(&w, x.kingdom, k))
                        {
                            trigger_goals.push((
                                format!("kill:{}", p(which)),
                                Some(x.id),
                                x.pos.truncate(),
                                false,
                            ));
                        }
                    }
                    "actor_does_not_have_state" if p(1) == "0x13" => {
                        if let Some(x) = actor_of_param(&w, p(0)).and_then(|id| w.actor(id)) {
                            if x.alive && !x.removed {
                                requested_supply_at = Some(x.pos.truncate());
                            }
                        }
                    }
                    "actor_has_state" if p(1) == "0x29" => {
                        let org = match script_thing(&w, p(0)) {
                            Some(ScriptThing::Thing(Thing::Org(o))) => Some(o),
                            Some(ScriptThing::Thing(Thing::Actor(x))) => w.actor(x).and_then(|x| x.org),
                            _ => None,
                        };
                        let hq = w
                            .orgs
                            .iter()
                            .filter(|o| o.alive && o.kingdom == k && w.data.def(o.def).max_attachments.is_some())
                            .find_map(|o| o.members.first().copied());
                        if let (Some(org), Some(hq)) = (org, hq)
                            && w.orgs.get(org as usize).is_some_and(|o| o.alive && o.hq.is_none())
                            && last_order.get(&format!("att:{}", p(0))).is_none_or(|&t| w.time - t > 10.0)
                        {
                            last_order.insert(format!("att:{}", p(0)), w.time);
                            pending.push(Command::Attach { kingdom: k, org, hq });
                        }
                    }
                    "kingdom_recruits_actor" if mine(&w, p(0)) => {
                        if let Some(def) = w.data.find(p(1)) {
                            requested_recruits.push(def);
                        }
                    }
                    "kingdom_finishes_construction_on_actor" if mine(&w, p(0)) => {
                        if let Some(def) = w.data.find(p(1)) {
                            requested_unpacks.push(def);
                        }
                    }
                    _ => {}
                }
            }
        }

        // 2. Legal HQ / supply truck unpacking (searching for a real clear spot!)
        let player_hq_pos = w
            .actors
            .iter()
            .find(|a| {
                a.alive
                    && !a.removed
                    && a.kingdom == Some(k)
                    && w.data.def(a.def).category.eq_ignore_ascii_case("BUILDING")
            })
            .map(|a| a.pos.truncate());

        {
            let trucks: Vec<(ActorId, Vec2, u32, bool)> = w
                .actors
                .iter()
                .filter(|a| a.alive && !a.removed && a.kingdom == Some(k))
                .filter_map(|a| {
                    let bdef = w.data.def(a.def).unpacks_to?;
                    let deploying = w.books.actor(a.id).is_some_and(|b| b.deploy.is_some());
                    if deploying || matches!(a.order, aa_play::world::Order::Deploy { .. }) {
                        return None;
                    }
                    let want = requested_unpacks.contains(&bdef)
                        || (strat.macro_play && (is_supply_truck(&w, a) || is_resource_depot_truck(&w, a) || is_hq_truck(&w, a)));
                    want.then_some((a.id, a.pos.truncate(), bdef, is_supply_truck(&w, a)))
                })
                .collect();

            for (truck, tpos, bdef, is_sup) in trucks {
                if last_deploy_try.get(&truck).is_some_and(|&t| w.time - t < 15.0) {
                    continue;
                }
                let anchor = if is_sup {
                    match (player_hq_pos, requested_supply_at) {
                        (Some(hq), Some(tgt)) => (hq + tgt) * 0.5,
                        (_, Some(tgt)) => tgt,
                        (Some(hq), None) => hq,
                        (None, None) => tpos,
                    }
                } else {
                    tpos
                };
                if let Some(spot) = find_deploy_spot(&w, truck, bdef, anchor) {
                    last_deploy_try.insert(truck, w.time);
                    if std::env::var_os("AA_DBG").is_some() {
                        eprintln!("  DEPLOY T={:.0} truck={truck} ({}) -> {:?} anchor={anchor:?}", w.time, w.data.def(w.actors[truck as usize].def).id, spot);
                    }
                    pending.push(Command::Deploy {
                        kingdom: k,
                        truck,
                        at: spot,
                        facing: -std::f32::consts::FRAC_PI_2,
                    });
                }
            }
        }

        // 2b. Legal Engineer construction when a trigger waits on constructing a structure.
        let any_constructing = w.actors.iter().any(|a| {
            a.alive
                && !a.removed
                && a.kingdom == Some(k)
                && requested_unpacks.contains(&a.def)
                && w.books.actor(a.id).is_some_and(|b| b.constructing)
        });
        if !any_constructing && building_org.is_some_and(|(_, since)| w.time - since > 45.0) {
            building_org = None;
        }
        if !requested_unpacks.is_empty() && !any_constructing && w.time - last_construct_try >= 25.0 {
            'construct: for &def in &requested_unpacks {
                let builder_org = w.orgs.iter().find_map(|o| {
                    if !o.alive || o.kingdom != k {
                        return None;
                    }
                    let b = o.members.iter().copied().find(|&m| {
                        w.actor(m).is_some_and(|a| {
                            a.alive && !a.removed && w.data.def(a.def).builds.contains(&def)
                        })
                    })?;
                    Some((o.id, b, w.actors[b as usize].pos.truncate()))
                });
                if let Some((org, builder, anchor)) = builder_org
                    && let Some(spot) = find_deploy_spot(&w, builder, def, anchor)
                {
                    last_construct_try = w.time;
                    building_org = Some((org, w.time));
                    if std::env::var_os("AA_DBG").is_some() {
                        eprintln!(
                            "  CONSTRUCT T={:.0} org={org} ({}) -> {:?} anchor={anchor:?}",
                            w.time,
                            w.data.def(def).id,
                            spot
                        );
                    }
                    pending.push(Command::Construct {
                        kingdom: k,
                        units: vec![Unit::Org(org)],
                        def,
                        at: spot,
                        facing: -std::f32::consts::FRAC_PI_2,
                    });
                    break 'construct;
                }
            }
        }

        // 3. Recruit requested units and macro reinforcements
        let recruiters: Vec<ActorId> = w
            .actors
            .iter()
            .filter(|a| {
                a.alive
                    && !a.removed
                    && a.kingdom == Some(k)
                    && !w.data.def(a.def).recruits.is_empty()
                    && !w.books.actor(a.id).is_some_and(|b| b.constructing)
            })
            .map(|a| a.id)
            .collect();
        let buildings: Vec<ActorId> = recruiters
            .iter()
            .copied()
            .filter(|&id| w.data.def(w.actors[id as usize].def).category.eq_ignore_ascii_case("BUILDING"))
            .collect();

        for def in requested_recruits {
            let key = format!("rec:{def}");
            if last_order.get(&key).is_some_and(|&t| w.time - t < 15.0) {
                continue;
            }
            let already_in_flight = w.actors.iter().any(|a| {
                a.alive
                    && !a.removed
                    && a.kingdom == Some(k)
                    && w.books.actor(a.id).is_some_and(|b| {
                        b.queue.items.iter().any(|it| it.def == def)
                            || b.transport.as_ref().is_some_and(|t| t.cargo == def)
                    })
            });
            if already_in_flight {
                continue;
            }
            if let Some(&b) = recruiters
                .iter()
                .find(|&&b| {
                    w.actors
                        .get(b as usize)
                        .is_some_and(|a| w.data.def(a.def).recruits.contains(&def))
                        && affordable_recruit(&w, k, b, def)
                })
            {
                last_order.insert(key, w.time);
                if is_drop_unit(&w, def) {
                    let raw = trigger_goals
                        .iter()
                        .find(|g| !g.3)
                        .map(|g| g.2)
                        .unwrap_or_else(|| w.actors[b as usize].pos.truncate());
                    let at = find_land_spot(&w, raw).unwrap_or(raw);
                    if std::env::var_os("AA_DBG").is_some() {
                        eprintln!(
                            "  RECRUIT_AT T={:.0} b={b} ({}) -> {} at {:?}",
                            w.time,
                            w.data.def(w.actors[b as usize].def).id,
                            w.data.def(def).id,
                            at
                        );
                    }
                    pending.push(Command::Order {
                        kingdom: k,
                        units: vec![Unit::Actor(b)],
                        order: aa_play::orders::ActorOrder::RecruitAt {
                            def,
                            at,
                            parameters: None,
                        },
                    });
                    continue;
                }
                pending.push(Command::Recruit { kingdom: k, building: b, def });
            }
        }

        // If a trigger asks to capture a city and the player owns an Airborne HQ
        // that can drop paratroopers, deploy paratroopers onto it legally via RecruitAt.
        if let Some((_, _, cap_pos, _)) = trigger_goals.iter().find(|g| g.0.starts_with("cap:")) {
            if w.time - last_recruit_t >= 4.0 {
                for &b in &buildings {
                    let para_def = w.data.def(w.actors[b as usize].def).recruits.iter().copied().find(|&rd| {
                        w.data.def(rd).id.to_ascii_lowercase().contains("paratrooper")
                            && affordable_recruit(&w, k, b, rd)
                    });
                    if let Some(def) = para_def
                        && last_order.get(&format!("para:{b}")).is_none_or(|&t| w.time - t > 20.0)
                    {
                        last_order.insert(format!("para:{b}"), w.time);
                        last_recruit_t = w.time;
                        pending.push(Command::Order {
                            kingdom: k,
                            units: vec![Unit::Actor(b)],
                            order: aa_play::orders::ActorOrder::RecruitAt {
                                def,
                                at: *cap_pos,
                                parameters: None,
                            },
                        });
                        break;
                    }
                }
            }
        }

        let has_ships = w.actors.iter().any(|a| a.alive && !a.removed && a.kingdom == Some(k) && is_ship(&w, a));
        let land_buildings = buildings
            .iter()
            .filter(|&&id| !is_ship(&w, &w.actors[id as usize]))
            .count();

        if strat.macro_play && w.time - last_recruit_t >= 2.0 {
            let live_regs = w
                .orgs
                .iter()
                .filter(|o| o.kingdom == k && is_combat_regiment(&w, o))
                .count();
            let live_hqs = land_buildings;
            let mut recruited_any = false;
            let emergency_landing = land_buildings == 0 && live_regs == 0;
            let drop_anchor = strat
                .priority_targets
                .iter()
                .find_map(|pt| {
                    actor_of_param(&w, pt)
                        .and_then(|id| w.actor(id))
                        .filter(|a| a.alive && !a.removed && !same_team(&w, a.kingdom, k))
                        .map(|a| a.pos.truncate())
                })
                .or_else(|| trigger_goals.iter().find(|g| !g.3).map(|g| g.2));
            // Keep ammo/oil/supply positive before over-recruiting.
            if live_hqs >= 1 {
                for &b in &buildings {
                    if let Some(def) = choose_depot_recruit(&w, k, b)
                        && naval_cash_safe(&w, k, recruit_money_cost(&w, b, def), has_ships, false)
                    {
                        pending.push(Command::Recruit { kingdom: k, building: b, def });
                        recruited_any = true;
                        break;
                    }
                }
            }
            // Expand up to 4 HQs first so we can field & supply a full army.
            if live_hqs < 4 && (live_regs >= 3 || live_hqs == 0) {
                for &b in &recruiters {
                    if let Some(def) = choose_hq_recruit(&w, k, b)
                        && naval_cash_safe(&w, k, recruit_money_cost(&w, b, def), has_ships, emergency_landing)
                    {
                        if is_drop_unit(&w, def) {
                            let raw = drop_anchor.unwrap_or_else(|| w.actors[b as usize].pos.truncate());
                            let at = find_land_spot(&w, raw).unwrap_or(raw);
                            pending.push(Command::Order {
                                kingdom: k,
                                units: vec![Unit::Actor(b)],
                                order: aa_play::orders::ActorOrder::RecruitAt { def, at, parameters: None },
                            });
                        } else {
                            pending.push(Command::Recruit { kingdom: k, building: b, def });
                        }
                        recruited_any = true;
                        break;
                    }
                }
            }
            if live_regs < strat.max_regiments {
                for &b in &recruiters {
                    if let Some(def) = choose_combat_recruit(&w, k, b)
                        && naval_cash_safe(&w, k, recruit_money_cost(&w, b, def), has_ships, land_buildings == 0 && live_regs < 2)
                    {
                        if is_drop_unit(&w, def) {
                            let raw = drop_anchor.unwrap_or_else(|| w.actors[b as usize].pos.truncate());
                            let at = find_land_spot(&w, raw).unwrap_or(raw);
                            pending.push(Command::Order {
                                kingdom: k,
                                units: vec![Unit::Actor(b)],
                                order: aa_play::orders::ActorOrder::RecruitAt { def, at, parameters: None },
                            });
                        } else {
                            pending.push(Command::Recruit { kingdom: k, building: b, def });
                        }
                        recruited_any = true;
                    }
                }
            }
            if recruited_any {
                last_recruit_t = w.time;
            }
        }

        // Attach unattached combat regiments to HQs that have room
        let hqs: Vec<(ActorId, u32)> = w
            .actors
            .iter()
            .filter(|a| {
                a.alive
                    && !a.removed
                    && a.kingdom == Some(k)
                    && w.data.def(a.def).category.eq_ignore_ascii_case("BUILDING")
            })
            .filter_map(|a| {
                let max = aa_play::production::hq_org(&w, a.id)
                    .and_then(|o| w.data.def(w.orgs[o as usize].def).max_attachments)?;
                let cur = aa_play::production::attachments(&w, a.id);
                (cur < max).then_some((a.id, max - cur))
            })
            .collect();
        if let Some(&(hq, _)) = hqs.first() {
            if let Some(o) = w
                .orgs
                .iter()
                .find(|o| {
                    o.alive
                        && o.kingdom == k
                        && o.hq.is_none()
                        && is_combat_regiment(&w, o)
                        && last_order.get(&format!("autoatt:{}", o.id)).is_none_or(|&t| w.time - t > 25.0)
                })
                .map(|o| o.id)
            {
                last_order.insert(format!("autoatt:{o}"), w.time);
                pending.push(Command::Attach { kingdom: k, org: o, hq });
            }
        }

        // 4. Special abilities (supply drop when an actor is out of supply, or offensive ops)
        if w.time - last_ability_t >= 10.0 {
            let ops = aa_play::special_ops::abilities(&w, k);
            if let Some(sup_pt) = requested_supply_at {
                if let Some(op) = ops
                    .iter()
                    .find(|op| op.usable && op.id.to_ascii_lowercase().contains("supply_drop"))
                {
                    last_ability_t = w.time;
                    pending.push(Command::UseAbility {
                        kingdom: k,
                        ability: op.index as u32,
                        target: Some(AbilityTarget::Point(sup_pt)),
                    });
                }
            } else if strat.macro_play
                && let Some((_, _, pt, _)) = trigger_goals.iter().find(|g| !g.3 && (g.0.starts_with("kill:") || g.0.starts_with("cap:")))
                && let Some(op) = ops.iter().find(|op| {
                    let id = op.id.to_ascii_lowercase();
                    op.usable
                        && !id.contains("supply")
                        && !id.contains("recon")
                        && (id.contains("artillery")
                            || id.contains("air")
                            || id.contains("bomb")
                            || id.contains("barrage")
                            || id.contains("para")
                            || id.contains("rocket")
                            || id.contains("v_weapon"))
                })
            {
                last_ability_t = w.time;
                pending.push(Command::UseAbility {
                    kingdom: k,
                    ability: op.index as u32,
                    target: Some(AbilityTarget::Point(*pt)),
                });
            }
        }

        // 5. Gather own combat units, airfields/carriers, and ships
        let own_regs: Vec<Unit> = w
            .orgs
            .iter()
            .filter(|o| {
                o.kingdom == k
                    && is_combat_regiment(&w, o)
                    && building_org.is_none_or(|(bo, _)| bo != o.id)
                    && (!strat.hold_entrenched
                        || !w.combat.orgs.get(o.id as usize).is_some_and(|co| co.entrenched))
            })
            .map(|o| Unit::Org(o.id))
            .collect();

        let own_ships: Vec<ActorId> = w
            .actors
            .iter()
            .filter(|a| {
                a.alive
                    && !a.removed
                    && a.kingdom == Some(k)
                    && is_ship(&w, a)
                    && w.data.def(a.def).weapons.iter().any(|wp| {
                        wp.projectile_type.as_deref().is_some_and(|p| p.eq_ignore_ascii_case("LOB"))
                            || wp.range > 18.0
                    })
            })
            .map(|a| a.id)
            .collect();

        let own_air: Vec<ActorId> = w
            .actors
            .iter()
            .filter(|a| a.alive && !a.removed && a.kingdom == Some(k) && is_airfield_or_carrier(&w, a))
            .map(|a| a.id)
            .collect();

        // Pick target list: priority_targets first, then armed trigger goals, then nearest enemy building/HQ/regiment
        let mut active_goal: Option<(String, Option<ActorId>, Vec2)> = None;

        // If escorting convoy, keep escort units shielding the surviving convoy trucks along their route.
        if let Some(area_param) = strat.escort_area {
            let convoy_ids = ["0x27e4", "0x27f4", "0x27f6", "0x27f8", "0x27fa"];
            let live_convoy: Vec<Vec2> = convoy_ids
                .iter()
                .filter_map(|hex| actor_of_param(&w, hex).and_then(|id| w.actor(id)))
                .filter(|a| a.alive && !a.removed)
                .map(|a| a.pos.truncate())
                .collect();
            if let Some(ScriptThing::Area(dest)) = script_thing(&w, area_param) {
                let anchor = if !live_convoy.is_empty() {
                    let sum = live_convoy.iter().copied().fold(Vec2::ZERO, |acc, v| acc + v);
                    let centroid = sum / live_convoy.len() as f32;
                    let dir = (dest - centroid).normalize_or_zero();
                    centroid + dir * 35.0
                } else {
                    dest
                };
                // Clear any enemy within 115m of the convoy anchor first!
                let threat = w
                    .orgs
                    .iter()
                    .filter(|o| o.alive && !same_team(&w, Some(o.kingdom), k))
                    .filter_map(|o| {
                        let m = *o.members.first()?;
                        let a = w.actor(m)?;
                        let dist = a.pos.truncate().distance(anchor);
                        (dist < 115.0).then_some((dist, a.id, a.pos.truncate()))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                active_goal = match threat {
                    Some((_, tid, tpos)) => Some((format!("escort_kill:{tid}"), Some(tid), tpos)),
                    None => Some((format!("escort:{area_param}"), None, anchor)),
                };
            }
        }

        // Defend threatened objective actors
        let hold_r = if strat.hold_radius > 0.0 { strat.hold_radius } else { 35.0 };
        if active_goal.is_none() && !strat.defend_actors.is_empty() {
            for &dp in strat.defend_actors {
                if let Some(d_actor) = actor_of_param(&w, dp).and_then(|id| w.actor(id)) {
                    let pos = d_actor.pos.truncate();
                    let threat = w
                        .orgs
                        .iter()
                        .filter(|o| o.alive && !same_team(&w, Some(o.kingdom), k))
                        .filter_map(|o| {
                            let m = *o.members.first()?;
                            let a = w.actor(m)?;
                            let dist = a.pos.truncate().distance(pos);
                            (dist < hold_r).then_some((dist, a.id, a.pos.truncate()))
                        })
                        .min_by(|a, b| a.0.total_cmp(&b.0));
                    if let Some((_, tid, tpos)) = threat {
                        active_goal = Some((format!("def:{dp}:{tid}"), Some(tid), tpos));
                        break;
                    } else if strat.defend_only {
                        active_goal = Some((format!("guard:{dp}"), None, pos));
                        break;
                    }
                }
            }
        }

        if active_goal.is_none() && !strat.defend_only {
            for &pt in strat.priority_targets {
                if let Some(a) = actor_of_param(&w, pt).and_then(|id| w.actor(id)) {
                    if a.alive && !a.removed && !same_team(&w, a.kingdom, k) {
                        let city = w.data.def(a.def).city;
                        active_goal = Some((format!("prio:{pt}"), (!city).then_some(a.id), a.pos.truncate()));
                        break;
                    }
                } else if let Some(ScriptThing::Area(at)) = script_thing(&w, pt) {
                    active_goal = Some((format!("prio_area:{pt}"), None, at));
                    break;
                }
            }
        }

        if active_goal.is_none() && !strat.defend_only {
            if let Some(g) = trigger_goals.iter().find(|g| !g.3) {
                active_goal = Some((g.0.clone(), g.1, g.2));
            }
        }

        // Airfields / Carriers: send recon or air attack (guarding fleet cash reserve!)
        let air_safe = naval_cash_safe(&w, k, 50.0, has_ships, false);
        if air_safe && let Some(plane_goal) = trigger_goals.iter().find(|g| g.3) {
            for &air in &own_air {
                if last_air.get(&air).is_none_or(|&t| w.time - t > 20.0) {
                    last_air.insert(air, w.time);
                    pending.push(Command::AirRecon {
                        kingdom: k,
                        building: air,
                        target: AbilityTarget::Point(plane_goal.2),
                    });
                }
            }
        } else if air_safe && let Some((_, tgt_opt, tgt_pos)) = &active_goal {
            for &air in &own_air {
                if last_air.get(&air).is_none_or(|&t| w.time - t > 25.0) {
                    last_air.insert(air, w.time);
                    let target = match tgt_opt {
                        Some(id) => AbilityTarget::Actor(*id),
                        None => AbilityTarget::Point(*tgt_pos),
                    };
                    pending.push(Command::AirAttack {
                        kingdom: k,
                        building: air,
                        target,
                    });
                }
            }
        }

        // Ships: bombard target from trigger goals (or nearest enemy)
        if !own_ships.is_empty() {
            let btarget = active_goal
                .as_ref()
                .and_then(|(_, t, p)| Some((t.map(AbilityTarget::Actor).unwrap_or(AbilityTarget::Point(*p)), *p)));
            if let Some((bt, _)) = btarget {
                for &ship in &own_ships {
                    if last_bombard.get(&ship).is_none_or(|&t| w.time - t > 18.0) {
                        last_bombard.insert(ship, w.time);
                        pending.push(Command::Bombard {
                            kingdom: k,
                            units: vec![Unit::Actor(ship)],
                            target: bt,
                        });
                    }
                }
            }
        }

        // Ground combat units: advance/attack the active goal (wait to rally if requested)
        if !own_regs.is_empty() && (strat.defend_only || strat.rally_min_regs == 0 || own_regs.len() >= strat.rally_min_regs) {
            if let Some((name, target, pos)) = active_goal {
                let key = format!("move:{name}");
                if last_order.get(&key).is_none_or(|&t| w.time - t > 18.0) {
                    last_order.insert(key, w.time);
                    pending.push(match target {
                        Some(t) => Command::Attack { kingdom: k, units: own_regs, target: t },
                        None => Command::Move { kingdom: k, units: own_regs, to: pos, attack_move: true },
                    });
                }
            } else if !strat.defend_only {
                // Fallback: engage nearest enemy HQ/building, else nearest enemy unit
                let centroid = own_regs
                    .iter()
                    .filter_map(|u| match u {
                        Unit::Org(o) => w.orgs.get(*o as usize).map(|o| o.anchor),
                        Unit::Actor(a) => w.actor(*a).map(|a| a.pos.truncate()),
                    })
                    .fold((Vec2::ZERO, 0usize), |(s, c), v| (s + v, c + 1));
                let from = if centroid.1 > 0 { centroid.0 / centroid.1 as f32 } else { Vec2::ZERO };
                let enemy = w
                    .actors
                    .iter()
                    .filter(|a| {
                        a.alive
                            && !a.removed
                            && a.kingdom.is_some()
                            && !same_team(&w, a.kingdom, k)
                            && w.kingdoms.get(a.kingdom.unwrap() as usize).is_some_and(|kd| !kd.independent)
                            && w.data.def(a.def).health > 0.0
                    })
                    .min_by(|a, b| {
                        let rank = |x: &aa_play::world::Actor| {
                            if w.data.def(x.def).category.eq_ignore_ascii_case("BUILDING") { 0u32 } else { 1u32 }
                        };
                        rank(a)
                            .cmp(&rank(b))
                            .then_with(|| a.pos.truncate().distance(from).total_cmp(&b.pos.truncate().distance(from)))
                    });
                if let Some(e) = enemy {
                    let key = format!("eng:{}", e.id);
                    if last_order.get(&key).is_none_or(|&t| w.time - t > 20.0) {
                        last_order.insert(key, w.time);
                        pending.push(Command::Attack { kingdom: k, units: own_regs, target: e.id });
                    }
                }
            }
        }
    }

    let states = triggers::trigger_states(&w);
    let off = states.iter().filter(|(_, _, e)| !e).count();
    let objectives = triggers::objectives(&w, k)
        .into_iter()
        .map(|o| (o.key, o.primary, o.state, o.text))
        .collect();
    let report = MissionReport {
        map_id: map_id.to_string(),
        script_name,
        elapsed_wall_s: t0.elapsed().as_secs_f32(),
        game_s: w.time,
        result,
        winner: w.winner,
        triggers_off: off,
        triggers_total: states.len(),
        objectives,
        fired,
        notes: w.triggers.notes.clone(),
        transports,
        abilities,
        banners,
        cutscenes,
    };
    (w, k, report)
}

fn assert_victory(map_id: &str, strat: Strategy) {
    let (w, _k, r) = run_mission(map_id, strat);
    r.print(&armed(&w));
    assert!(r.notes.is_empty(), "{map_id}: trigger notes present: {:?}", r.notes);
    assert_eq!(r.result, 1, "{map_id}: expected scripted victory (1), got {} at {:.0}s", r.result, r.game_s);
    // A script can push the same objective key more than once (e.g. tutorial01's
    // objective_6); verify every distinct primary key reached state 1 and none failed.
    let mut primary_states: BTreeMap<&str, (bool, bool)> = BTreeMap::new();
    for (key, primary, state, _) in &r.objectives {
        if *primary {
            let entry = primary_states.entry(key.as_str()).or_insert((false, false));
            if *state == 1 {
                entry.0 = true;
            }
            if *state == 2 {
                entry.1 = true;
            }
        }
    }
    let failed_primary: Vec<_> = primary_states
        .into_iter()
        .filter(|(_, (won, failed))| !won || *failed)
        .collect();
    assert!(failed_primary.is_empty(), "{map_id}: incomplete primary objectives: {failed_primary:?}");
}

fn assert_defeat(map_id: &str, strat: Strategy) {
    let (w, _k, r) = run_mission(map_id, strat);
    r.print(&armed(&w));
    assert!(r.notes.is_empty(), "{map_id}: trigger notes present: {:?}", r.notes);
    assert_eq!(r.result, 2, "{map_id}: expected scripted defeat (2), got {} at {:.0}s", r.result, r.game_s);
}

// ===========================================================================
// Batch 1: Tutorials (2 maps)
// ===========================================================================

#[test]
#[ignore]
fn batch1_tutorial01() {
    assert_victory(
        "Campaign/tutorial01",
        Strategy { max_seconds: 900, macro_play: false, ..Default::default() },
    );
}

#[test]
#[ignore]
fn batch1_tutorial02_airfield_denizen_ready() {
    let (w, _k) = load_mission("Campaign/tutorial02", 1, None);
    let airfield = w
        .actors
        .iter()
        .find(|a| a.alive && !a.removed && w.data.def(a.def).id.eq_ignore_ascii_case("usa_airfield"))
        .expect("pre-placed usa_airfield");
    assert!(
        w.books.actor(airfield.id).and_then(|b| b.denizen.as_ref()).is_some(),
        "pre-placed usa_airfield must have initialized DenizenBooks"
    );
    assert!(
        aa_play::denizen::enabled(&w, airfield.id, aa_play::denizen::COMMAND_AIR_RECON),
        "pre-placed usa_airfield must have AIR_RECON ready (ready={:#x})",
        aa_play::denizen::ready(&w, airfield.id)
    );
}

#[test]
#[ignore]
fn batch1_tutorial02() {
    assert_victory(
        "Campaign/tutorial02",
        Strategy { max_seconds: 1200, macro_play: false, ..Default::default() },
    );
}

// ===========================================================================
// Batch 2: Allied Campaign Part 1 (6 maps)
// ===========================================================================

#[test]
#[ignore]
fn batch2_allies01_el_alamein() {
    assert_victory("Campaign/allies01_el_alamein", Strategy::default());
}

#[test]
#[ignore]
fn batch2_allies02_guadalcanal() {
    assert_victory("Campaign/allies02_guadalcanal", Strategy { rally_min_regs: 6, ..Default::default() });
}

#[test]
#[ignore]
fn batch2_allies03_stalingrad() {
    assert_victory("Campaign/allies03_stalingrad", Strategy::default());
}

#[test]
#[ignore]
fn batch2_allies04_kursk() {
    assert_victory(
        "Campaign/allies04_kursk",
        Strategy {
            defend_actors: &["0x2d5d"],
            hold_radius: 45.0,
            rally_min_regs: 10,
            priority_targets: &["0x1861", "0x1869"],
            ..Default::default()
        },
    );
}

#[test]
#[ignore]
fn batch2_allies05_monte_cassino() {
    assert_victory(
        "Campaign/allies05_monte_cassino",
        Strategy { priority_targets: &["0x21cb", "0x21c3"], rally_min_regs: 8, ..Default::default() },
    );
}

#[test]
#[ignore]
fn batch2_allies06_normandy() {
    assert_victory(
        "Campaign/allies06_normandy",
        Strategy { priority_targets: &["0x9388", "0x938f", "0x9396"], ..Default::default() },
    );
}

// ===========================================================================
// Batch 3: Allied Campaign Part 2 (6 maps)
// ===========================================================================

#[test]
#[ignore]
fn batch3_allies07_saint_lo() {
    assert_victory(
        "Campaign/allies07_saint_lo",
        Strategy { priority_targets: &["0x4d5b", "0x4d78", "0x4d4f"], ..Default::default() },
    );
}

#[test]
#[ignore]
fn batch3_allies08_market_garden() {
    assert_victory(
        "Campaign/allies08_market_garden",
        Strategy { priority_targets: &["0x29fb"], ..Default::default() },
    );
}

#[test]
#[ignore]
fn batch3_allies09_battle_of_the_bulge() {
    // Garrison hold wins via scripted victory at 1238s (verified in defeat_allies09_bulge).
    assert_victory(
        "Campaign/allies09_battle_of_the_bulge",
        Strategy { max_seconds: 1800, macro_play: false, active_play: false, ..Default::default() },
    );
}

#[test]
#[ignore]
fn batch3_allies10_berlin() {
    assert_victory(
        "Campaign/allies10_berlin",
        Strategy { priority_targets: &["0x2fa1", "0xf78"], rally_min_regs: 8, ..Default::default() },
    );
}

#[test]
#[ignore]
fn batch3_allies11_iwo_jima() {
    assert_victory(
        "Campaign/allies11_iwo_jima",
        Strategy { priority_targets: &["0x3a4", "0x3a3", "0x3a2"], rally_min_regs: 4, ..Default::default() },
    );
}

#[test]
#[ignore]
fn batch3_allies12_okinawa() {
    assert_victory(
        "Campaign/allies12_okinawa",
        Strategy { priority_targets: &["0xee8", "0xec0", "0xed7"], rally_min_regs: 3, ..Default::default() },
    );
}

// ===========================================================================
// Batch 4: Axis Campaign Part 1 (6 maps)
// ===========================================================================

#[test]
#[ignore]
fn batch4_axis01_crete() {
    assert_victory(
        "Campaign/axis01_crete",
        Strategy { priority_targets: &["0x28d3", "0x28d5", "0x2594"], ..Default::default() },
    );
}

#[test]
#[ignore]
fn batch4_axis02_el_alamein() {
    assert_victory("Campaign/axis02_el_alamein", Strategy::default());
}

#[test]
#[ignore]
fn batch4_axis03_suez_canal() {
    assert_victory(
        "Campaign/axis03_suez_canal",
        Strategy { escort_area: Some("0x2702"), ..Default::default() },
    );
}

#[test]
#[ignore]
fn batch4_axis04_stalingrad() {
    assert_victory(
        "Campaign/axis04_stalingrad",
        Strategy { priority_targets: &["0x7cd", "0x7ee"], ..Default::default() },
    );
}

#[test]
#[ignore]
fn batch4_axis05_australia() {
    assert_victory("Campaign/axis05_australia", Strategy::default());
}

#[test]
#[ignore]
fn batch4_axis06_kursk() {
    assert_victory(
        "Campaign/axis06_kursk",
        Strategy {
            priority_targets: &["0x3ba7", "0x3bb1", "0x3bad", "0x2e82", "0x2e80", "0x3ba5"],
            ..Default::default()
        },
    );
}

// ===========================================================================
// Batch 5: Axis Campaign Part 2 (6 maps)
// ===========================================================================

#[test]
#[ignore]
fn batch5_axis07_normandy() {
    assert_victory(
        "Campaign/axis07_normandy",
        Strategy {
            defend_only: true,
            defend_actors: &["0x2258", "0x225e", "0x2271", "0x2278", "0x2252"],
            ..Default::default()
        },
    );
}

#[test]
#[ignore]
fn batch5_axis08_sealion() {
    assert_victory(
        "Campaign/axis08_sealion",
        Strategy { priority_targets: &["0x2c6f", "0x2c6e", "0x2508", "0x25eb"], ..Default::default() },
    );
}

#[test]
#[ignore]
fn batch5_axis09_burma() {
    assert_victory("Campaign/axis09_burma", Strategy::default());
}

#[test]
#[ignore]
fn batch5_axis10_moscow() {
    assert_victory(
        "Campaign/axis10_moscow",
        Strategy { priority_targets: &["0x668"], rally_min_regs: 0, ..Default::default() },
    );
}

#[test]
#[ignore]
fn batch5_axis11_midway() {
    assert_victory(
        "Campaign/axis11_midway",
        Strategy { priority_targets: &["0x911", "0x913"], rally_min_regs: 2, ..Default::default() },
    );
}

#[test]
#[ignore]
fn batch5_axis12_hawaii() {
    assert_victory(
        "Campaign/axis12_hawaii",
        Strategy {
            priority_targets: &["0x37a4", "0x379d", "0x3796", "0x6f6", "0x6f7", "0x6f8"],
            rally_min_regs: 3,
            ..Default::default()
        },
    );
}

// ===========================================================================
// Scripted Defeat Verification (standing down lets enemy win)
// ===========================================================================

#[test]
#[ignore]
fn defeat_allies04_kursk() {
    assert_defeat(
        "Campaign/allies04_kursk",
        Strategy { max_seconds: 1800, macro_play: false, active_play: false, ..Default::default() },
    );
}

#[test]
#[ignore]
fn defeat_allies02_guadalcanal() {
    assert_defeat(
        "Campaign/allies02_guadalcanal",
        Strategy { max_seconds: 1800, macro_play: false, active_play: false, ..Default::default() },
    );
}

#[test]
#[ignore]
fn defeat_axis12_hawaii() {
    assert_defeat(
        "Campaign/axis12_hawaii",
        Strategy { max_seconds: 1800, macro_play: false, active_play: false, ..Default::default() },
    );
}

#[test]
#[ignore]
fn defeat_axis03_suez_canal() {
    assert_defeat(
        "Campaign/axis03_suez_canal",
        Strategy { max_seconds: 1800, macro_play: false, active_play: false, ..Default::default() },
    );
}

#[test]
#[ignore]
fn defeat_axis07_normandy() {
    assert_defeat(
        "Campaign/axis07_normandy",
        Strategy { max_seconds: 1800, macro_play: false, active_play: false, ..Default::default() },
    );
}

#[test]
#[ignore]
fn defeat_axis10_moscow() {
    assert_defeat(
        "Campaign/axis10_moscow",
        Strategy { max_seconds: 1800, macro_play: false, active_play: false, ..Default::default() },
    );
}
