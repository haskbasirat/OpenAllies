//! Fog of war on synthetic worlds: the detection rules and the per-tick
//! cost for 2000 moving actors (run with `--release -- --nocapture` for
//! the cost numbers).
use aa_play::data::DefClass;
use aa_play::fog::{self, FogMode, Sighting, TileView};
use aa_play::{Controller, Def, GameData, GameMap, Kingdom, Order, Organization, World};
use glam::{Vec2, Vec3};
use std::sync::Arc;

struct Ids {
    soldier: u32,
    regiment: u32,
    corps: u32,
}

fn data() -> (GameData, Ids) {
    let mut data = GameData::default();
    let mut push = |d: Def| -> u32 {
        let id = data.defs.len() as u32;
        data.by_id.insert(d.id.clone(), id);
        data.defs.push(d);
        id
    };
    let soldier = push(Def { id: "soldier".into(), class: Some(DefClass::Member), health: 10.0, detection_range: 18.0, remote_detection_range: 10.0, speed_max: 4.0, ..Default::default() });
    let regiment = push(Def { id: "regiment".into(), class: Some(DefClass::Organization), detection_range: 26.0, remote_detection_range: 12.0, control_range: 18.0, ..Default::default() });
    let corps = push(Def {
        id: "corps".into(),
        class: Some(DefClass::Building),
        health: 1000.0,
        detection_range: 65.0,
        remote_detection_range: 20.0,
        supply_range: 60.0,
        structure: true,
        blocking_size: Some([10.0, 10.0]),
        actor_data: true,
        ..Default::default()
    });
    (data, Ids { soldier, regiment, corps })
}

fn map(cells: u32) -> GameMap {
    GameMap { id: "fog-test".into(), width: cells, height: cells, cell_size: 4.0, ..Default::default() }
}

fn kingdom(id: u32, team: u32) -> Kingdom {
    Kingdom {
        id,
        name: format!("k{id}"),
        nation: "rus".into(),
        team,
        color: [255, 0, 0],
        controller: Controller::Human,
        stockpile: [0.0; 3],
        income: [0.0; 3],
        unit_limit: 0.0,
        units_used: 0.0,
        defeated: false,
        independent: false,
    }
}

fn world(cells: u32, mode: FogMode) -> (World, Ids) {
    let (data, ids) = data();
    let mut w = World::empty(Arc::new(data), Arc::new(map(cells)), 7);
    w.kingdoms.push(kingdom(0, 0));
    w.kingdoms.push(kingdom(1, 1));
    fog::set_mode(&mut w, mode);
    (w, ids)
}

#[test]
fn large_fog_shading_matches_individual_tiles_for_each_viewer() {
    let (mut w, _) = world(385, FogMode::Full);
    fog::ensure(&mut w);
    let engine = w.fog.engine.as_mut().unwrap();
    for (t, tile) in engine.map.tiles.iter_mut().enumerate() {
        tile.fog = ((t % 4) | ((t / 4 % 4) << 16)) as u32;
    }
    let mut result = Vec::new();
    for viewer in [Some(0), Some(1), None] {
        fog::shade(&w, viewer, 128, &mut result);
        assert_eq!(result.len(), 385 * 385);
        for (i, &actual) in result.iter().enumerate() {
            let expected = match fog::tile_view(&w, viewer, (i % 385) as i32, (i / 385) as i32) {
                TileView::Explored => 128,
                TileView::Visible => 0,
                TileView::Unexplored => 255,
            };
            assert_eq!(actual, expected);
        }
    }
}

fn org(w: &mut World, def: u32, kingdom: u32, members: Vec<u32>, at: Vec2) -> u32 {
    let id = w.orgs.len() as u32;
    for &m in &members {
        w.actors[m as usize].org = Some(id);
    }
    w.orgs.push(Organization { id, def, kingdom, members, hq: None, order: Order::Idle, anchor: at, heading: 0.0, morale: 1.0, experience: 0.0, alive: true });
    id
}

#[test]
fn a_soldier_sees_within_its_range_only() {
    let (mut w, ids) = world(128, FogMode::Full);
    let me = w.spawn_actor(ids.soldier, Some(0), Vec3::new(200.0, 200.0, 0.0), 0.0);
    let near = w.spawn_actor(ids.soldier, Some(1), Vec3::new(212.0, 200.0, 0.0), 0.0);
    let far = w.spawn_actor(ids.soldier, Some(1), Vec3::new(250.0, 200.0, 0.0), 0.0);
    fog::tick(&mut w);
    assert!(fog::actor_visible(&w, near, Some(0)));
    assert!(!fog::actor_visible(&w, far, Some(0)));
    assert!(fog::actor_visible(&w, me, Some(0)));
    assert_eq!(fog::point_view(&w, Some(0), Vec2::new(200.0, 200.0)), TileView::Visible);
    assert_eq!(fog::point_view(&w, Some(0), Vec2::new(300.0, 300.0)), TileView::Unexplored);
    // walk away: the tile stays explored (grey), not visible
    w.actors[me as usize].pos = Vec3::new(400.0, 400.0, 0.0);
    fog::tick(&mut w);
    assert_eq!(fog::point_view(&w, Some(0), Vec2::new(200.0, 200.0)), TileView::Explored);
    assert!(!fog::actor_visible(&w, near, Some(0)));
    // the enemy sees nothing of ours far away
    assert!(!fog::actor_visible(&w, me, Some(1)));
}

#[test]
fn explored_start_remembers_static_actors_and_none_sees_all() {
    let (mut w, ids) = world(128, FogMode::Explored);
    let hq = w.spawn_actor(ids.corps, Some(1), Vec3::new(400.0, 400.0, 0.0), 0.0);
    let unit = w.spawn_actor(ids.soldier, Some(1), Vec3::new(380.0, 380.0, 0.0), 0.0);
    let _me = w.spawn_actor(ids.soldier, Some(0), Vec3::new(40.0, 40.0, 0.0), 0.0);
    fog::tick(&mut w);
    assert_eq!(fog::point_view(&w, Some(0), Vec2::new(300.0, 300.0)), TileView::Explored);
    // another side's base is not explored at the start; once seen it is
    // remembered
    assert_eq!(fog::sighting(&w, hq, Some(0)), Sighting::Hidden);
    assert_eq!(fog::sighting(&w, unit, Some(0)), Sighting::Hidden);
    let scout = w.spawn_actor(ids.soldier, Some(0), Vec3::new(380.0, 400.0, 0.0), 0.0);
    fog::tick(&mut w);
    assert_eq!(fog::sighting(&w, hq, Some(0)), Sighting::Visible);
    w.actors[scout as usize].pos = Vec3::new(40.0, 400.0, 0.0);
    fog::tick(&mut w);
    assert!(matches!(fog::sighting(&w, hq, Some(0)), Sighting::Remembered(_)));
    let (mut w, ids) = world(128, FogMode::None);
    let unit = w.spawn_actor(ids.soldier, Some(1), Vec3::new(380.0, 380.0, 0.0), 0.0);
    fog::tick(&mut w);
    assert_eq!(fog::sighting(&w, unit, Some(0)), Sighting::Visible);
}

#[test]
fn a_remembered_corpse_keeps_only_its_identity_until_the_last_scout_returns() {
    use aa_play::ids::{self, Thing};
    use aa_play::scheduler::{EVERY_SECOND, Owner};
    use aa_play::{Command, Unit, combat, movement, saved_world, saved_write};

    let (mut w, defs) = world(128, FogMode::Full);
    w.kingdoms.push(kingdom(2, 2));
    let def = &mut Arc::make_mut(&mut w.data).defs[defs.corps as usize];
    def.rot_time = 2.0;
    def.has_supply = true;
    let site = Vec3::new(200.0, 200.0, 0.0);
    let hq = w.spawn_actor(defs.corps, Some(1), site, 1.25);
    let gtid = w.ids.actor(hq).unwrap();
    let scouts = [0, 2].map(|k| w.spawn_actor(defs.soldier, Some(k), site + Vec3::X * 8.0, 0.0));
    fog::tick(&mut w);
    aa_play::supply::supplier_tick(&mut w, hq, 0.0);
    assert_eq!(w.books.kingdom(1).unwrap().supply_sources.len(), 1);
    for scout in scouts {
        w.actors[scout as usize].pos.x = 400.0;
    }
    fog::tick(&mut w);
    for viewer in [0, 2] {
        assert_eq!(fog::memory(&w, hq, Some(viewer)).unwrap().health, 1000.0);
    }

    combat::aid_kill(&mut w, hq, scouts[0]);
    combat::tick(&mut w);
    assert!(!w.actor_on_map(hq).unwrap().alive);
    let owner = Owner::Component(hq, 0);
    w.schedule_periodic(EVERY_SECOND, owner, 0);
    assert!(w.is_scheduled(owner));
    w.time = w.combat.actors[hq as usize].remove_at;
    combat::tick(&mut w);
    fog::tick(&mut w);
    ids::sweep(&mut w);
    assert!(!w.is_scheduled(owner));
    aa_play::supply::supplier_tick(&mut w, hq, 1.0);
    assert!(w.books.kingdom(1).unwrap().supply_sources.is_empty());
    let slot = &fog::engine(&w).unwrap().parts.actors[hq as usize];
    assert!(slot.gone && slot.tiles.is_empty() && slot.comp.is_none());
    assert!(!slot.zone(6).unwrap().active());
    assert_eq!(ids::target_actor(&w, Unit::Actor(hq)), None);
    for cmd in [
        Command::Follow { kingdom: 0, units: vec![Unit::Actor(scouts[0])], target: hq },
        Command::Attack { kingdom: 0, units: vec![Unit::Actor(scouts[0])], target: hq },
    ] {
        assert!(movement::command(&mut w, &cmd).is_err());
    }

    let bytes = saved_write::save_rsg_minimal(&w).unwrap();
    let loaded = saved_world::restore(&bytes, w.data.clone(), Default::default(), w.map.clone(), &|_| Controller::Human).unwrap();
    for mut battle in [w, loaded.world] {
        let actor = battle.actor(hq).unwrap();
        assert!(actor.retained && !actor.alive);
        assert_eq!((actor.pos, actor.facing, actor.health), (site, 1.25, 0.0));
        assert!(battle.actor_on_map(hq).is_none() && battle.actor_mut(hq).is_none());
        assert_eq!(battle.ids.actor(hq), Some(gtid));
        assert_eq!(battle.ids.thing(gtid.raw()), Some(Thing::Actor(hq)));
        assert_eq!(fog::sighting(&battle, hq, Some(1)), Sighting::Hidden);
        assert_eq!(fog::sighting(&battle, hq, None), Sighting::Hidden);
        for (scout, viewer) in scouts.into_iter().zip([0, 2]) {
            assert!(!fog::actor_visible(&battle, hq, Some(viewer)));
            assert!(fog::actor_seen(&battle, hq, Some(viewer)));
            let Sighting::Remembered(m) = fog::sighting(&battle, hq, Some(viewer)) else { panic!("lost viewer {viewer}") };
            assert_eq!((m.pos, m.health), (site, 1000.0));
            battle.actors[scout as usize].pos = site;
            fog::tick(&mut battle);
            assert_eq!(fog::sighting(&battle, hq, Some(viewer)), Sighting::Hidden);
            assert_eq!(battle.ids.actor(hq), Some(gtid));
            ids::sweep(&mut battle);
            assert_eq!(battle.ids.actor(hq).is_some(), viewer == 0);
        }
        ids::sweep(&mut battle);
        assert!(battle.actor(hq).is_none());
        assert!(battle.ids.thing(gtid.raw()).is_none());
        assert_eq!(battle.ids.generation_at(gtid.slot()), gtid.generation().wrapping_add(1));
    }
}

#[test]
fn an_unseen_structure_has_no_memory_to_hold_its_identity() {
    let (mut w, defs) = world(128, FogMode::Full);
    let target = w.spawn_actor(defs.corps, Some(1), Vec3::splat(200.0), 0.0);
    let by = w.spawn_actor(defs.soldier, Some(0), Vec3::splat(400.0), 0.0);
    fog::tick(&mut w);
    aa_play::combat::aid_kill(&mut w, target, by);
    aa_play::combat::tick(&mut w);
    w.time = w.combat.actors[target as usize].remove_at;
    aa_play::combat::tick(&mut w);
    assert!(w.actors[target as usize].removed);
    aa_play::ids::sweep(&mut w);
    assert!(w.ids.actor(target).is_none());
}

#[test]
fn an_engaged_target_is_revealed_to_the_attacker() {
    use aa_play::combat::{EngageTarget, TargetRef};
    let (mut w, ids) = world(128, FogMode::Full);
    let target = w.spawn_actor(ids.soldier, Some(1), Vec3::new(200.0, 200.0, 0.0), 0.0);
    let shooter = w.spawn_actor(ids.soldier, Some(0), Vec3::new(260.0, 200.0, 0.0), 0.0);
    let o = org(&mut w, ids.regiment, 0, vec![shooter], Vec2::new(260.0, 200.0)) as usize;
    fog::tick(&mut w);
    assert!(!fog::actor_visible(&w, target, Some(0)));
    // 0x524C10 -> 0x4D3990: the target's +0x118 holds the organization
    w.combat.orgs.resize_with(o + 1, Default::default);
    w.combat.orgs[o].engage.push(EngageTarget { target: TargetRef::Actor(target), priority: 0 });
    fog::tick(&mut w);
    assert!(fog::actor_visible(&w, target, Some(0)));
    // the RZOD reveals without exploring
    w.combat.orgs[o].engage.clear();
    fog::tick(&mut w);
    assert_eq!(fog::point_view(&w, Some(0), Vec2::new(200.0, 200.0)), TileView::Unexplored);
}

#[test]
fn per_tick_cost_for_2000_moving_actors() {
    let (mean, _) = fog_cost(12.0);
    if !cfg!(debug_assertions) {
        assert!(mean < 1000.0, "mean fog tick {mean} us is over 1 ms");
    }
}

/// The same with every member far from its regiment: all of them detached, so each
/// keeps its own ZOD and asks `0x5709D0` on its own. Measured and printed; the
/// budget is the moving test's.
#[test]
#[ignore = "a measure"]
fn per_tick_cost_for_2000_detached_members() {
    let (mean, observe) = fog_cost(240.0);
    println!("detached: mean {mean:.0} us, observe {observe:.0} us per tick");
}

/// One run of the 2000 moving actors, members within `spread` metres of the regiment.
/// Mean fog tick and mean observe step, in microseconds.
fn fog_cost(spread: f32) -> (f32, f32) {
    let (mut w, ids) = world(256, FogMode::Explored);
    let mut rng = 12345u64;
    let mut rand = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng >> 11) as f32 / (1u64 << 53) as f32
    };
    let mut velocity = Vec::new();
    for o in 0..250 {
        let k = (o % 2) as u32;
        let centre = Vec2::new(40.0 + rand() * 940.0, 40.0 + rand() * 940.0);
        let mut members = Vec::new();
        for _ in 0..8 {
            let p = (centre + Vec2::new(rand() * spread - spread / 2.0, rand() * spread - spread / 2.0)).clamp(Vec2::splat(8.0), Vec2::splat(1016.0));
            members.push(w.spawn_actor(ids.soldier, Some(k), p.extend(0.0), 0.0));
        }
        let heading = rand() * std::f32::consts::TAU;
        let v = Vec2::new(heading.cos(), heading.sin()) * 4.0 * aa_play::DT;
        for _ in 0..8 {
            velocity.push(v);
        }
        org(&mut w, ids.regiment, k, members, centre);
    }
    for k in 0..2 {
        w.spawn_actor(ids.corps, Some(k), Vec3::new(100.0 + 800.0 * k as f32, 100.0 + 800.0 * k as f32, 0.0), 0.0);
    }
    assert!(w.actors.len() >= 2000);
    // warm-up tick: every zone is created
    fog::tick(&mut w);
    let first = w.fog.stats.last_us;
    let mut total = 0.0;
    let mut max = 0.0f32;
    let (mut observe, mut detection, mut moves, mut bits) = (0.0f32, 0.0f32, 0u64, 0u64);
    let ticks = 320;
    for t in 0..ticks {
        for (i, v) in velocity.iter().enumerate() {
            let a = &mut w.actors[i];
            let mut p = a.pos.truncate() + *v;
            p = p.clamp(Vec2::splat(8.0), Vec2::splat(1016.0));
            a.pos = p.extend(0.0);
        }
        // a few engagements change every second
        if t % 16 == 0 {
            for i in 0..velocity.len() {
                let target = (i * 7919 + t) % velocity.len();
                w.actors[i].combat.target = (i % 10 == 0 && w.actors[target].kingdom != w.actors[i].kingdom).then_some(target as u32);
            }
        }
        fog::tick(&mut w);
        total += w.fog.stats.last_us;
        max = max.max(w.fog.stats.last_us);
        let s = &fog::engine(&w).expect("engine").parts.stats;
        observe += s.observe_us;
        detection += s.detection_us;
        moves += u64::from(w.fog.stats.zone_moves);
        bits += u64::from(w.fog.stats.tile_ops);
    }
    let mean = total / ticks as f32;
    let s = &fog::engine(&w).unwrap().parts.stats;
    println!("fog cost, {} actors, {} organizations, 256x256 tiles: first tick {first:.0} us, mean {mean:.0} us, max {max:.0} us", w.actors.len(), w.orgs.len());
    println!(
        "  observe {:.0} us, detection {:.0} us per tick; {:.1} actor tile changes, {:.1} fog bit changes per tick; refusals {:?}",
        observe / ticks as f32,
        detection / ticks as f32,
        moves as f32 / ticks as f32,
        bits as f32 / ticks as f32,
        s.refusals
    );
    assert!(s.refusals.is_empty(), "{:?}", s.refusals);
    (mean, observe / ticks as f32)
}
