//! Stress tests for strategic World War II mode (`aa_metagame::driver`) to
//! detect AI turn stalls, `Error::Unsupported` paths, `Note::AiFailed`, and
//! `busy` / battle-dialog deadlocks across all 5 campaigns, both `fast_mgai`
//! settings, all 5 human seats, and live Expanded 16.1 data.
use aa_metagame::battle::{KingdomActor, KingdomRelations};
use aa_metagame::data::MetaGameData;
use aa_metagame::driver::{Campaign, Note, Options};
use aa_metagame::launch::{LaunchEnv, PlayerId, RmcSliders, SessionPlayer};
use aa_metagame::mgai::controller::OrderEffect;
use aa_metagame::resolve::EngineCall;
use aa_metagame::state::ArmyId;
use aa_numeric::Precision;
use aa_rules::sources::{SourceLimits, V14Sources};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

fn oracle_data() -> Arc<MetaGameData> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../research/phase8-metagame");
    let bytes = std::fs::read(dir.join("metagame-data.json")).unwrap();
    Arc::new(serde_json::from_slice(&bytes).unwrap())
}

fn live_expanded16_data() -> Arc<MetaGameData> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let mut sources = V14Sources::open(
        root.join("../Data.rwd"),
        root.join("../reconstruction/native-game/runtime-expanded-v14"),
        SourceLimits { max_member_bytes: 64 << 20 },
    )
    .unwrap();
    Arc::new(MetaGameData::load_v14(&mut sources, Precision::Extended64).unwrap())
}

/// Simulates Bevy's 3D map mover keeping armies `busy` for `hold_ticks` after
/// each `MoveVisual`, and immediately freeing killed armies (matching our fix
/// in `aa-bevy/src/campaign/map.rs`).
#[derive(Default)]
struct BusySim {
    hold_ticks: u32,
    until: HashMap<ArmyId, u32>,
    tick: u32,
}

impl BusySim {
    fn new(hold_ticks: u32) -> Self {
        Self { hold_ticks, until: HashMap::new(), tick: 0 }
    }
    fn is_busy(&self, army: ArmyId) -> bool {
        self.until.get(&army).is_some_and(|&end| self.tick < end)
    }
    fn observe(&mut self, notes: &[Note]) {
        for n in notes {
            match n {
                Note::Engine(EngineCall::MoveVisual { army, .. }) if self.hold_ticks > 0 => {
                    self.until.insert(*army, self.tick + self.hold_ticks);
                }
                Note::Engine(EngineCall::KillArmy { army }) => {
                    self.until.remove(army);
                }
                _ => {}
            }
        }
        self.tick = self.tick.wrapping_add(1);
    }
}

#[derive(Debug, Default)]
struct Stats {
    ticks: usize,
    max_ticks_without_turn_change: usize,
    moves: usize,
    battles: usize,
    kills: usize,
    purchases: usize,
    end_turns: usize,
}

fn record_notes(notes: &[Note], stats: &mut Stats) {
    for n in notes {
        match n {
            Note::Engine(EngineCall::MoveVisual { .. }) => stats.moves += 1,
            Note::Engine(EngineCall::BattleMessages { .. }) => stats.battles += 1,
            Note::Engine(EngineCall::KillArmy { .. }) => stats.kills += 1,
            Note::Order { result, .. } => match &result.effect {
                Some(OrderEffect::Process(out)) if out.created.is_some() => stats.purchases += 1,
                Some(OrderEffect::EndTurn(_)) => stats.end_turns += 1,
                _ => {}
            },
            Note::AiFailed { kingdom, error } => {
                panic!("Note::AiFailed for kingdom {kingdom}: {error}");
            }
            _ => {}
        }
    }
}

fn run_all_ai(data: Arc<MetaGameData>, ci: usize, seed: u32, fast_mgai: bool, busy_ticks: u32, max_rounds: i32) -> (Campaign, Stats) {
    let options = Options { auto_quick_battle: true, fast_mgai, ..Options::default() };
    let mut c = Campaign::new(data, ci, None, None, seed, options).unwrap();
    let mut sim = BusySim::new(busy_ticks);
    let mut stats = Stats::default();
    let mut last_turn = (c.state.round, c.state.current);
    let mut stale_ticks = 0usize;
    let mut recent: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    while c.state.round <= max_rounds && !c.state.game_over {
        let busy_map = sim.until.clone();
        let tick_now = sim.tick;
        let busy = move |a: ArmyId| busy_map.get(&a).is_some_and(|&end| tick_now < end);
        if let Err(e) = c.tick(&busy) {
            panic!("campaign {ci} seed {seed} fast={fast_mgai} round {} cur {:?} tick {}: {e}", c.state.round, c.state.current, stats.ticks);
        }
        let notes = std::mem::take(&mut c.notes);
        for n in &notes {
            if recent.len() >= 40 {
                recent.pop_front();
            }
            recent.push_back(format!("t={} r={} cur={:?} {:?}", stats.ticks, c.state.round, c.state.current, n));
        }
        sim.observe(&notes);
        record_notes(&notes, &mut stats);
        stats.ticks += 1;
        let now_turn = (c.state.round, c.state.current);
        if now_turn != last_turn {
            last_turn = now_turn;
            stale_ticks = 0;
        } else {
            stale_ticks += 1;
            if stale_ticks > stats.max_ticks_without_turn_change {
                stats.max_ticks_without_turn_change = stale_ticks;
            }
            if stale_ticks >= 4_000 {
                for line in &recent {
                    eprintln!("  {line}");
                }
            }
            assert!(
                stale_ticks < 4_000,
                "STALL: campaign {ci} seed {seed} fast={fast_mgai} stuck in round {} cur {:?} battle_started={} battle_resolved={} pending={:?}",
                c.state.round,
                c.state.current,
                c.state.battle_started,
                c.state.battle_resolved,
                c.pending_battle().ok().flatten()
            );
        }
    }
    (c, stats)
}

#[test]
fn all_campaigns_multi_seed_ai_stress() {
    let data = oracle_data();
    let seeds: [u32; 10] = [1, 2, 7, 13, 42, 77, 101, 256, 1234, 9999];
    for ci in 0..5 {
        for (idx, &seed) in seeds.iter().enumerate() {
            let fast = idx >= 5;
            let (c, s) = run_all_ai(data.clone(), ci, seed, fast, 12, 60);
            assert!(c.state.round > 60 || c.state.game_over, "c{ci} seed={seed} fast={fast} ended early at r{}", c.state.round);
            assert!(c.stopped.is_none(), "c{ci} seed={seed} stopped: {:?}", c.stopped);
            assert!(s.end_turns > 0 && s.moves > 0, "c{ci} seed={seed} inactive: {s:?}");
            println!(
                "c{ci} seed={seed:>4} fast={fast:<5} -> r{:>2} over={:<5} ticks={:>5} stale_max={:>3} moves={:>4} battles={:>3} buys={:>3}",
                c.state.round, c.state.game_over, s.ticks, s.max_ticks_without_turn_change, s.moves, s.battles, s.purchases
            );
        }
    }
}

struct DummyEnv {
    players: Vec<SessionPlayer>,
    local: Option<PlayerId>,
}

impl LaunchEnv for DummyEnv {
    fn players(&self) -> &[SessionPlayer] {
        &self.players
    }
    fn local_player(&self) -> Option<PlayerId> {
        self.local
    }
    fn kingdom_actor_name(&self, actor: KingdomActor) -> aa_metagame::Result<String> {
        Ok(format!("kingdom_{}", actor.0))
    }
    fn resource_registry(&self) -> &[String] {
        &[]
    }
    fn rmc_sliders(&self, _rmc: &str) -> aa_metagame::Result<RmcSliders> {
        Ok(RmcSliders::default())
    }
}

fn try_human_actions(c: &mut Campaign, ci: usize, did_cancel: &mut bool, did_rts: &mut bool, sim: &mut BusySim, stats: &mut Stats) {
    let Some(local_k) = c.local else { return };
    let Some(me) = c.local_actor() else { return };
    let map = c.data.campaigns[ci].map.unwrap();

    // Helper: flush one tick with the busy simulator.
    let step = |c: &mut Campaign, sim: &mut BusySim, stats: &mut Stats| {
        let busy_map = sim.until.clone();
        let tick_now = sim.tick;
        let busy = move |a: ArmyId| busy_map.get(&a).is_some_and(|&end| tick_now < end);
        c.tick(&busy).unwrap();
        let notes = std::mem::take(&mut c.notes);
        sim.observe(&notes);
        record_notes(&notes, stats);
        stats.ticks += 1;
    };

    // 1. Try buying an affordable army or technology.
    let shop = c.data.campaigns[ci].kingdoms[c.state.kingdoms[local_k].data].shop.clone();
    let res = c.state.kingdoms[local_k].resources;
    let mut bought = false;
    for r in &shop.actors {
        if r.cost > 0 && r.cost <= res
            && let Some(ids) = r.ids.as_deref()
            && let Some(def) = c.data.armies.iter().position(|a| a.ids == ids)
            && let Some(mut cmd) = Campaign::command("purchaseactor")
        {
            cmd.actor_definition = Some(def);
            if c.validate_local(&cmd).unwrap() == 0 {
                c.send_local(cmd).unwrap();
                step(c, sim, stats);
                bought = true;
                break;
            }
        }
    }
    if !bought {
        let owned = &c.state.kingdoms[local_k].technologies;
        for r in &shop.technologies {
            if r.cost > 0 && r.cost <= res
                && let Some(ids) = r.ids.as_deref()
                && !owned.iter().any(|t| t == ids)
                && let Some(mut cmd) = Campaign::command("purchasetech")
            {
                cmd.technology = Some(ids.to_string());
                if c.validate_local(&cmd).unwrap() == 0 {
                    c.send_local(cmd).unwrap();
                    step(c, sim, stats);
                    break;
                }
            }
        }
    }

    // 2. Try moving one owned movable army into an adjacent hostile (or friendly) territory.
    let my_armies: Vec<ArmyId> = c
        .state
        .armies
        .iter()
        .enumerate()
        .filter_map(|(i, a)| {
            let a = a.as_ref()?;
            (a.owner == me && a.fought == 0 && c.data.armies[a.definition].movement > 0 && a.territory.is_some()).then_some(ArmyId(i as u32))
        })
        .collect();
    for army in my_armies {
        let Some(from_t) = c.state.army(army).territory else { continue };
        let from_def = c.state.territories[from_t].definition;
        let links: Vec<usize> = c.data.maps[map].territories[from_def].links.iter().map(|l| l.target).collect();
        let mut issued = false;
        for target_def in links {
            let Some(target_t) = c.state.territories.iter().position(|t| t.definition == target_def) else { continue };
            let hostile = c.state.owner_actor(target_t).is_none_or(|o| c.relations.enemy(o, me));
            let cmd_name = if hostile { "attack" } else { "move" };
            let mut cmd = Campaign::command(cmd_name).unwrap();
            cmd.army = Some(army);
            cmd.set_territory(&c.data, map, target_def);
            if c.validate_local(&cmd).unwrap() == 0 {
                c.send_local(cmd).unwrap();
                // Let the army finish stepping through waypoints.
                for _ in 0..32 {
                    step(c, sim, stats);
                    if c.state.armies[army.0 as usize].as_ref().is_none_or(|a| a.waypoints.is_empty()) && !sim.is_busy(army) {
                        break;
                    }
                }
                issued = true;
                break;
            }
        }
        if issued {
            break;
        }
    }

    // 3. If a battle is pending on our turn, exercise cancelbattle, rts_finished, and quickbattle.
    if let Ok(Some(pb)) = c.pending_battle() {
        let start = Campaign::command("startbattle").unwrap();
        if c.validate_local(&start).unwrap() == 0 {
            c.send_local(start).unwrap();
            step(c, sim, stats);
        }
        if c.battle_waiting().unwrap() {
            if !*did_cancel {
                *did_cancel = true;
                let cancel = Campaign::command("cancelbattle").unwrap();
                assert_eq!(c.validate_local(&cancel).unwrap(), 0);
                c.send_local(cancel).unwrap();
                step(c, sim, stats);
                assert!(!c.battle_waiting().unwrap());
                // Re-open the battle to resolve it.
                let start2 = Campaign::command("startbattle").unwrap();
                if c.validate_local(&start2).unwrap() == 0 {
                    c.send_local(start2).unwrap();
                    step(c, sim, stats);
                }
            }
            if c.battle_waiting().unwrap() && !*did_rts {
                *did_rts = true;
                let play = Campaign::command("playbattle").unwrap();
                assert_eq!(c.validate_local(&play).unwrap(), 0);
                c.send_local(play).unwrap();
                step(c, sim, stats);
                assert!(c.state.battle_play_requested);
                let def_id = c.data.maps[map].territories[c.state.territories[pb].definition].rmc_defender_ids.clone();
                let winner = format!("{def_id}_not_defender"); // attacker wins
                let players: Vec<SessionPlayer> = c
                    .state
                    .kingdoms
                    .iter()
                    .enumerate()
                    .map(|(k, kk)| SessionPlayer {
                        kingdom_name: format!("k{k}"),
                        ai: u8::from(Some(k) != c.local),
                        kingdom_actor: kk.actor,
                    })
                    .collect();
                let env = DummyEnv { players, local: c.local.map(|k| PlayerId(k as u32)) };
                let busy_map = sim.until.clone();
                let tick_now = sim.tick;
                let busy = move |a: ArmyId| busy_map.get(&a).is_some_and(|&end| tick_now < end);
                let res = c.rts_finished(&winner, &env, &busy).unwrap();
                assert_eq!(res, Some(true), "rts_finished did not resolve pending battle");
                assert!(!c.state.battle_play_requested);
                assert!(c.state.battle_resolved);
                let notes = std::mem::take(&mut c.notes);
                sim.observe(&notes);
                record_notes(&notes, stats);
            } else if c.battle_waiting().unwrap() {
                let quick = Campaign::command("quickbattle").unwrap();
                if c.validate_local(&quick).unwrap() == 0 {
                    c.send_local(quick).unwrap();
                    step(c, sim, stats);
                }
            }
        }
    }

    // 4. End turn if no pending battle blocks it.
    if !c.state.game_over && c.local_turn() {
        if c.pending_battle().unwrap().is_none() {
            let end = Campaign::command("endturn").unwrap();
            assert_eq!(c.validate_local(&end).unwrap(), 0, "c{ci} endturn rejected");
            c.send_local(end).unwrap();
            step(c, sim, stats);
        } else {
            // Pull out any remaining pending battle cleanly via quickbattle so our turn can end.
            let start = Campaign::command("startbattle").unwrap();
            if c.validate_local(&start).unwrap() == 0 {
                c.send_local(start).unwrap();
                step(c, sim, stats);
            }
            if c.battle_waiting().unwrap() {
                let quick = Campaign::command("quickbattle").unwrap();
                if c.validate_local(&quick).unwrap() == 0 {
                    c.send_local(quick).unwrap();
                    step(c, sim, stats);
                }
            }
            if c.pending_battle().unwrap().is_none() {
                let end = Campaign::command("endturn").unwrap();
                c.send_local(end).unwrap();
                step(c, sim, stats);
            }
        }
    }
}

#[test]
fn human_seat_all_five_factions_multi_round_stress() {
    let data = oracle_data();
    for ci in 0..5 {
        let local = data.campaigns[ci].default_kingdom;
        let computer_qb = ci % 2 == 0;
        let options = Options { computer_quick_battle: computer_qb, fast_mgai: ci % 2 == 1, ..Options::default() };
        let mut c = Campaign::new(data.clone(), ci, Some(local), None, 31 + ci as u32, options.clone()).unwrap();
        let mut sim = BusySim::new(8);
        let mut stats = Stats::default();
        let mut did_cancel = false;
        let mut did_rts = false;
        let mut human_turns = 0usize;
        let mut stale = 0usize;
        let mut last_turn = (c.state.round, c.state.current);

        while c.state.round <= 15 && !c.state.game_over {
            if c.battle_waiting().unwrap() {
                let auto = options.computer_quick_battle && !c.local_involved().unwrap();
                if !auto {
                    let q = Campaign::command("quickbattle").unwrap();
                    if !c.sent.iter().any(|(_, x)| x == &q) && c.validate_local(&q).unwrap() == 0 {
                        c.send_local(q).unwrap();
                    }
                }
            } else if c.local_turn() && c.sent.is_empty() {
                human_turns += 1;
                try_human_actions(&mut c, ci, &mut did_cancel, &mut did_rts, &mut sim, &mut stats);
                if c.state.game_over {
                    break;
                }
            }
            let busy_map = sim.until.clone();
            let tick_now = sim.tick;
            let busy = move |a: ArmyId| busy_map.get(&a).is_some_and(|&end| tick_now < end);
            if let Err(e) = c.tick(&busy) {
                panic!("human c{ci} cqb={computer_qb} r{} cur {:?}: {e}", c.state.round, c.state.current);
            }
            let notes = std::mem::take(&mut c.notes);
            sim.observe(&notes);
            record_notes(&notes, &mut stats);
            stats.ticks += 1;
            let cur_turn = (c.state.round, c.state.current);
            if cur_turn != last_turn {
                last_turn = cur_turn;
                stale = 0;
            } else {
                stale += 1;
                assert!(stale < 4_000, "STALL human c{ci} cqb={computer_qb} r{} cur {:?} pending={:?}", c.state.round, c.state.current, c.pending_battle().ok().flatten());
            }
        }
        assert!(human_turns > 0, "c{ci} never gave human a turn");
        println!(
            "human c{ci} cqb={computer_qb:<5} -> r{:>2} over={:<5} human_turns={:>2} cancel={did_cancel} rts={did_rts} buys={:>2} battles={:>3}",
            c.state.round, c.state.game_over, human_turns, stats.purchases, stats.battles
        );
    }
}

#[test]
fn startbattle_on_undefended_pending_battle_check() {
    // Verify whether any shipped campaign allows reaching commands.rs:581
    // (`startbattle` on a territory where all armies are attackers) through
    // a normal alias or pending_battle lookup.
    let data = oracle_data();
    let mut alias_pairs = 0usize;
    for map in &data.maps {
        for t in &map.territories {
            if t.kind == aa_metagame::data::TerritoryKind::Alias {
                alias_pairs += 1;
            }
        }
    }
    println!("shipped alias territories: {alias_pairs}");
    // Construct a minimal synthetic state where a territory has 1 attacker and 0 defenders
    // and check pending_battle() does not return it.
    let mut c = Campaign::new(data, 0, None, None, 1, Options::default()).unwrap();
    let me = c.actor(0).unwrap();
    let army = c.state.armies.iter().position(|a| a.as_ref().is_some_and(|a| a.owner == me)).map(|i| ArmyId(i as u32)).unwrap();
    let empty = (0..c.state.territories.len()).find(|&t| c.state.territories[t].armies.is_empty() && c.state.territories[t].owner != Some(0)).unwrap();
    c.state.enter_territory(army, empty, &c.relations).unwrap();
    assert_eq!(c.pending_battle().unwrap(), None, "undefended territory must not be a pending battle");
}

#[test]
#[ignore = "requires local Expanded 16.1 installation"]
fn live_expanded16_metagame_ai_stress() {
    let data = live_expanded16_data();
    let seeds: [u32; 4] = [1, 42, 777, 1234];
    for ci in 0..data.campaigns.len() {
        for (idx, &seed) in seeds.iter().enumerate() {
            let fast = idx >= 2;
            let (c, s) = run_all_ai(data.clone(), ci, seed, fast, 12, 40);
            assert!(c.state.round > 40 || c.state.game_over, "live c{ci} seed={seed}");
            assert!(c.stopped.is_none());
            println!(
                "live c{ci} seed={seed:>4} fast={fast:<5} -> r{:>2} over={:<5} ticks={:>5} stale_max={:>3} moves={:>4} battles={:>3}",
                c.state.round, c.state.game_over, s.ticks, s.max_ticks_without_turn_change, s.moves, s.battles
            );
        }
    }
}
