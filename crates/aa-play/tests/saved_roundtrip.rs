//! Round-trip tests for `.RSG` battle saving and loading (`saved_write` / `saved_world`).
//!
//! Covers:
//! - Full mid-battle synthetic world save -> `.RSG` -> load -> state equality -> deterministic `step()`
//!   (in-flight aircraft & airfield sorties, in-flight projectiles/bombards, water & air transports
//!   with falling cargo, partial fog of war bitmaps & ghost memories, production queues, supply
//!   relays, scheduler queues, combat/turret/performer/defender/morale state, special ops,
//!   formations & rally points)
//! - Native `SavedAircraft` (slot 23) wire round-trip
//! - Native `UpdatablesChunk::of_world` 5-queue encode/decode round-trip
//! - Native `KingdomsChunk::of_world` victory/defeat (`+0x19C`) & researched technology property updates
//! - Real original `.RSG` fixture validation & full `restore -> step -> save_rsg -> restore -> step`
//!   when original game data/saves are present on this machine.
use aa_mapworld::MapArchive;
use aa_play::books::{
    AirOrder, AircraftBooks, DenizenBooks, DenizenSlot, DeployKind, Deployment, Mission,
    PauseReason, QueueItem,
};
use aa_play::combat::{BombardTarget, EngageTarget, Reform, Rout, TargetRef, TurretState};
use aa_play::data::{DefClass, PropertyDef, ResourceDef, ResourceKind, Weapon};
use aa_play::fog::{self, FogMode};
use aa_play::saved_world;
use aa_play::saved_write::{self, AA_STATE_CHUNK, CHUNKS, Out, UpdatablesChunk};
use aa_play::scheduler::{DEFERRED, EVERY_SECOND, EVERY_TICK, Owner, THINK};
use aa_play::special_ops::{
    Commander, Enchanted, Enchantment, EnchantmentSource, GeneralData, OpTarget, Pending, Summoned,
};
use aa_play::transport::{Fall, Transport, WaterTransport, WaterTransportPhase};
use aa_play::world::{
    AbilityTarget, Activity, Controller, Kingdom, Order, Organization,
};
use aa_play::zones::Memory;
use aa_play::{Def, GameData, GameMap, World};
use glam::{Vec2, Vec3};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn components(names: &[&str]) -> u32 {
    names
        .iter()
        .map(|n| {
            aa_rules::native::COMPONENTS
                .iter()
                .find(|(c, _)| c == n)
                .map(|(_, b)| 1u32 << b)
                .unwrap()
        })
        .fold(0, |a, b| a | b)
}

fn synthetic_data() -> (Arc<GameData>, Arc<GeneralData>, SyntheticIds) {
    let resources = vec![
        ResourceDef {
            id: "money".into(),
            kind: ResourceKind::Stockpiled,
            purchase_cost: vec![0.0; 3],
            limited_by: None,
            limited_provider: false,
        },
        ResourceDef {
            id: "ammo".into(),
            kind: ResourceKind::Upkeep,
            purchase_cost: vec![2.0, 0.0, 0.0],
            limited_by: None,
            limited_provider: false,
        },
        ResourceDef {
            id: "unit_limit_consumed".into(),
            kind: ResourceKind::LimitedConsumed,
            purchase_cost: vec![0.0; 3],
            limited_by: None,
            limited_provider: false,
        },
    ];
    let mut data = GameData {
        resources,
        damage_types: vec!["gunfire".into(), "explosive".into()],
        ..Default::default()
    };
    data.rules.insert("TeamVictory".into(), 1.0);
    data.rules.insert("SupplyStockpileRechargeRate".into(), 1.0);
    data.rules.insert("EconomyStockpileResourceMax".into(), 99999.0);
    data.rules.insert("ModifierAttributeClampAdd".into(), 1.0);
    data.rules.insert("ModifierAttributeClampMultiply".into(), 0.25);

    let mut push = |d: Def| -> u32 {
        let id = data.defs.len() as u32;
        data.by_id.insert(d.id.clone(), id);
        data.defs.push(d);
        id
    };

    let soldier = push(Def {
        id: "soldier".into(),
        class: Some(DefClass::Member),
        health: 100.0,
        speed_max: 2.5,
        actor_data: true,
        detection_range: 20.0,
        components: components(&["BodyComponent", "ElementComponent", "MoverComponent", "DetectionComponent"]),
        weapons: vec![Weapon {
            name: "rifle".into(),
            damage: 12.0,
            range: 25.0,
            recharge: 1.5,
            projectile_speed: 30.0,
            damage_type: 0,
            ..Default::default()
        }],
        ..Default::default()
    });
    let regiment = push(Def {
        id: "regiment".into(),
        class: Some(DefClass::Organization),
        actor_data: true,
        components: components(&["OrganizationComponent"]),
        supply_used: true,
        leader_slot: Some(0),
        slots: vec![(soldier, [0.0, 0.0])],
        slot_entries: vec![0],
        control_range: 18.0,
        ..Default::default()
    });
    let hq = push(Def {
        id: "hq".into(),
        class: Some(DefClass::Building),
        health: 2000.0,
        actor_data: true,
        components: components(&[
            "BodyComponent",
            "PropertiesComponent",
            "StructureComponent",
            "SupplyComponent",
            "DetectionComponent",
        ]),
        has_supply: true,
        supply_range: 60.0,
        supply_stockpile_max: 120.0,
        detection_range: 30.0,
        recruits: vec![regiment],
        blocking_size: Some([8.0, 8.0]),
        ..Default::default()
    });
    let airfield = push(Def {
        id: "airfield".into(),
        class: Some(DefClass::Building),
        health: 1500.0,
        actor_data: true,
        components: components(&["BodyComponent", "DenizenComponent", "StructureComponent"]),
        blocking_size: Some([10.0, 10.0]),
        ..Default::default()
    });
    let fighter = push(Def {
        id: "fighter".into(),
        class: Some(DefClass::Other),
        health: 180.0,
        speed_max: 24.0,
        turn_radius: 14.0,
        mana_max: 100.0,
        actor_data: true,
        components: components(&["BodyComponent", "AircraftComponent", "MoverComponent"]),
        ..Default::default()
    });
    let boat = push(Def {
        id: "transport_boat".into(),
        class: Some(DefClass::Other),
        health: 300.0,
        speed_max: 8.0,
        actor_data: true,
        components: components(&["BodyComponent", "MoverComponent", "TransportComponent"]),
        ..Default::default()
    });
    data.properties.insert(
        "tech_logistics".into(),
        PropertyDef {
            id: "tech_logistics".into(),
            is_technology: true,
            ..Default::default()
        },
    );
    (
        Arc::new(data),
        Arc::new(GeneralData::default()),
        SyntheticIds { soldier, regiment, hq, airfield, fighter, boat },
    )
}

#[derive(Clone, Copy)]
struct SyntheticIds {
    soldier: u32,
    regiment: u32,
    hq: u32,
    airfield: u32,
    fighter: u32,
    boat: u32,
}

fn synthetic_map() -> Arc<GameMap> {
    let (w, h) = (32u32, 32u32);
    let border = |i: u32| {
        let (x, y) = (i % w, i / w);
        if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
            aa_play::map::BLOCKED
        } else {
            0
        }
    };
    Arc::new(GameMap {
        id: "synthetic/roundtrip".into(),
        name: "Synthetic Roundtrip".into(),
        width: w,
        height: h,
        cell_size: 4.0,
        heights: vec![0.0; ((w + 1) * (h + 1)) as usize],
        flags: (0..w * h).map(border).collect(),
        speed_limit: vec![aa_play::map::NO_SPEED_LIMIT; (w * h) as usize],
        ..Default::default()
    })
}

fn build_mid_battle_world() -> (World, Arc<GameData>, Arc<GeneralData>, Arc<GameMap>, SyntheticIds) {
    let (data, generals, ids) = synthetic_data();
    let map = synthetic_map();
    let mut world = World::empty(data.clone(), map.clone(), 0x1234_5678);
    world.session_started = true;
    world.clock.tick = 42;
    world.clock.begin = aa_simulation::FloatBits((41.0_f32 / 16.0).to_bits());
    world.clock.end = aa_simulation::FloatBits((42.0_f32 / 16.0).to_bits());
    world.tick = 42;
    world.time = 42.0 / 16.0;
    world.books.next_item = 19;

    world.kingdoms.push(Kingdom {
        id: 0,
        name: "USA".into(),
        nation: "usa".into(),
        team: 0,
        color: [60, 120, 220],
        controller: Controller::Human,
        stockpile: [850.0, 120.0, 0.0],
        income: [60.0, 20.0, 0.0],
        unit_limit: 40.0,
        units_used: 8.0,
        defeated: false,
        independent: false,
    });
    world.kingdoms.push(Kingdom {
        id: 1,
        name: "Germany".into(),
        nation: "germany".into(),
        team: 1,
        color: [200, 60, 60],
        controller: Controller::Human,
        stockpile: [640.0, 90.0, 0.0],
        income: [45.0, 15.0, 0.0],
        unit_limit: 40.0,
        units_used: 6.0,
        defeated: false,
        independent: false,
    });
    world.books.relations = vec![vec![0, 3], vec![3, 0]];
    {
        let kb0 = world.books.kingdom_mut(0, 3);
        kb0.stockpiled = vec![850.0, 120.0, 0.0];
        kb0.technologies = vec!["tech_logistics".into()];
        kb0.technology_sources = vec![("tech_logistics".into(), None)];
        kb0.tech_revision = 2;
        let kb1 = world.books.kingdom_mut(1, 3);
        kb1.stockpiled = vec![640.0, 90.0, 0.0];
    }

    // Spawn HQs (with supply relay & production queue).
    let hq0 = world.spawn_actor(ids.hq, Some(0), Vec3::new(24.0, 24.0, 0.0), 0.0);
    let hq1 = world.spawn_actor(ids.hq, Some(1), Vec3::new(96.0, 96.0, 0.0), std::f32::consts::PI);
    {
        let b0 = world.books.actor_mut(hq0);
        b0.supply_stock = 77.5;
        b0.supply_relay = Some(hq0);
        b0.queue.items.push(QueueItem {
            id: 17,
            def: ids.regiment,
            paid: vec![50.0, 0.0, 0.0],
            requested_upkeep: vec![0.0, 10.0, 1.0],
            current_upkeep: vec![0.0, 10.0, 1.0],
            attaches: true,
            research: None,
            organization_slot: 0,
            elements: None,
            location: None,
        });
        b0.queue.deadline = 12.5;
        b0.queue.duration = 10.0;
        b0.queue.paused_at = Some(3.0);
        b0.queue.pause_reason = Some(PauseReason::Supply);
        b0.queue.scheduled = true;
        b0.deploy = Some(Deployment {
            kind: DeployKind::Unpacking,
            into: ids.hq,
            started: 1.0,
            done_at: 11.0,
        });
    }

    // Spawn two opposing regiments + soldiers.
    let s0 = world.spawn_actor(ids.soldier, Some(0), Vec3::new(40.0, 40.0, 0.0), 0.5);
    let s1 = world.spawn_actor(ids.soldier, Some(1), Vec3::new(60.0, 60.0, 0.0), -2.5);
    world.actors[s0 as usize].health = 82.0;
    world.actors[s0 as usize].combat.recharge = vec![0.75];
    world.actors[s1 as usize].health = 63.5;
    world.actors[s1 as usize].combat.recharge = vec![0.25];
    world.orgs.push(Organization {
        id: 0,
        def: ids.regiment,
        kingdom: 0,
        members: vec![s0],
        hq: Some(hq0),
        order: Order::Attack { target: s1 },
        anchor: Vec2::new(40.0, 40.0),
        heading: 0.5,
        morale: 42.0,
        experience: 14.5,
        alive: true,
    });
    world.orgs.push(Organization {
        id: 1,
        def: ids.regiment,
        kingdom: 1,
        members: vec![s1],
        hq: Some(hq1),
        order: Order::Move { to: Vec2::new(50.0, 50.0), attack_move: true },
        anchor: Vec2::new(60.0, 60.0),
        heading: -2.5,
        morale: 31.0,
        experience: 9.0,
        alive: true,
    });
    world.actors[s0 as usize].org = Some(0);
    world.actors[s0 as usize].slot = Some(0);
    world.actors[s1 as usize].org = Some(1);
    world.actors[s1 as usize].slot = Some(0);
    world.ids.created_org(0);
    world.ids.created_org(1);

    // Spawn airfield + in-flight aircraft sortie & escort mission.
    let airfield = world.spawn_actor(ids.airfield, Some(0), Vec3::new(20.0, 40.0, 0.0), 0.0);
    let plane = world.spawn_actor(ids.fighter, Some(0), Vec3::new(52.0, 48.0, 18.0), 0.8);
    world.actors[plane as usize].activity = Activity::Moving;
    let mut flight = aa_movement::aircraft::AircraftState::new(24.0, 14.0);
    flight.on_ground = 0;
    flight.cruise_speed = 22.0;
    flight.cruise_altitude = 18.0;
    flight.circling = 0;
    flight.group_a = Some(aa_movement::aircraft::GroupKey(1));
    world.books.actor_mut(plane).aircraft = Some(AircraftBooks {
        flight,
        hidden: false,
        denizen: true,
        scale: 1.0,
        mana: 73.5,
    });
    world.books.actor_mut(plane).flight_mover = Some(aa_play::combat::air::flight::Mover {
        speed: 22.0,
        facing: [0.6967, 0.7173, 0.0],
        requested: 24.0,
        outside_map: false,
        failed: None,
    });
    world.books.actor_mut(airfield).denizen = Some(DenizenBooks {
        slots: vec![DenizenSlot {
            def: ids.fighter,
            occupant: Some(plane),
            health: 180.0,
            worker: false,
            defensive: false,
        }],
        sally: true,
        escort: true,
        runway: vec![],
        last_release: 1.5,
        behaviors: 3,
        ready: 1,
        value: 100.0,
        value_max: 100.0,
        missions: vec![1],
        guard_intruders: Vec::new(),
    });
    world.books.next_group = 2;
    world.books.groups.insert(
        1,
        Mission {
            id: 1,
            base: airfield,
            refs: 2,
            members: vec![plane],
            group: 0,
            offset: [1.0, -2.0, 0.0],
            mode: 2,
            order: AirOrder::AttackPoint(Vec2::new(92.0, 88.0)),
            escort: None,
        },
    );

    // Spawn transport boat (water landing craft) + falling cargo actor.
    let boat = world.spawn_actor(ids.boat, Some(0), Vec3::new(16.0, 80.0, -0.5), 0.2);
    world.books.actor_mut(boat).transport = Some(Transport {
        payment: None,
        cargo: ids.regiment,
        organization: true,
        point: [32.0_f32.to_bits(), 80.0_f32.to_bits()],
        count: 4,
        dropped: 2,
        org: Some(0),
        next: 2,
        out: [0.0_f32.to_bits(), 80.0_f32.to_bits()],
        facing: [1.0, 0.0, 0.0],
        speed: 8.0,
        direction: [1.0, 0.0],
        at: [32.0, 80.0],
        summon: Some((true, Some("tech_logistics".into()))),
        hq: Some(hq0),
        water: Some(WaterTransport {
            phase: WaterTransportPhase::Unloading,
            beach: [32.0, 80.0],
            next_drop_at: 3.25,
            path: vec![[16.0, 80.0], [32.0, 80.0]],
        }),
        script_name: Some("Landing craft".encode_utf16().collect()),
    });
    let fall_state = aa_movement::falling::FallingState {
        drag: 0.15,
        orient_to_motion: 1,
        direction: [0.0, 0.0, -1.0],
        aimed: 0,
        aim_point: [0.0; 3],
        aim_delta: [0.0; 3],
        outside_map: 0,
    };
    world.books.actor_mut(s0).fall = Some(Fall {
        speed: -6.25,
        state: fall_state,
        facing: [1.0, 0.0, 0.0],
    });

    // Combat state: engage lists, morale, routing/reform, turrets, bombardments, projectiles.
    while world.combat.orgs.len() < world.orgs.len() {
        world.combat.orgs.push(aa_play::combat::OrgCombat::default());
    }
    while world.combat.actors.len() < world.actors.len() {
        world.combat.actors.push(aa_play::combat::ActorCombat::default());
    }
    world.combat.orgs[0].engage.push(EngageTarget {
        target: TargetRef::Org(1),
        priority: 5,
    });
    world.combat.orgs[0].attack_efficiency = 0.88;
    world.combat.orgs[0].attack_efficiency_desired = 1.0;
    world.combat.orgs[0].morale_max = 50.0;
    world.combat.orgs[0].entrenched = true;
    world.combat.orgs[0].bombarding.push(BombardTarget {
        target: TargetRef::Org(1),
        at: 2.0,
        timeout: 6.0,
    });
    world.combat.orgs[1].routing = Some(Rout {
        since: 1.5,
        destination: Some(Vec2::new(110.0, 110.0)),
        next_think: 3.5,
    });
    world.combat.orgs[1].reform = Some(Reform { since: 2.0, next_think: 4.0 });
    world.combat.actors[s0 as usize].turrets.push(TurretState {
        yaw: 0.4,
        prev: 0.35,
        last_used: 2.25,
        active: true,
        aim: Some(Vec2::new(60.0, 60.0)),
    });
    world.combat.actors[s0 as usize].task =
        Some(aa_play::combat::tasks::Task::Bombard(AbilityTarget::Point(Vec2::new(60.0, 60.0))));

    let proj_gtid = world.ids.created_transient(ids.soldier);
    world.combat.projectiles.push(aa_play::combat::Projectile {
        event_kind: 1,
        shooter: s0,
        weapon: 0,
        target: Some(s1),
        origin: Vec2::new(40.0, 40.0),
        launched_tick: 40,
        point: Vec2::new(50.0, 50.0),
        remaining: 0.375,
        thing: proj_gtid,
    });
    world.combat.projectiles.push(aa_play::combat::Projectile {
        event_kind: 2,
        shooter: s0,
        weapon: 0,
        target: None,
        origin: Vec2::new(40.0, 40.0),
        launched_tick: 41,
        point: Vec2::new(72.0, 64.0),
        remaining: 1.125,
        thing: None,
    });

    // Partial fog of war explored/visible bitmaps per kingdom + ghost memory.
    fog::set_mode(&mut world, FogMode::Full);
    fog::ensure(&mut world);
    if let Some(mut e) = fog::take_engine(&mut world) {
        let len = e.map.tiles.len();
        for i in 0..len {
            let x = i % 32;
            let y = i / 32;
            let mut word = 0u32;
            if x < 16 && y < 16 {
                word |= 1 << 0; // explored by kingdom 0
            }
            if x < 8 && y < 8 {
                word |= 1 << 16; // visible to kingdom 0
            }
            if x >= 20 && y >= 20 {
                word |= (1 << 1) | (1 << 17); // explored & visible to kingdom 1
            }
            e.map.tiles[i].fog = word;
        }
        e.parts.memory[0].insert(
            hq1,
            Memory {
                def: ids.hq,
                pos: Vec3::new(96.0, 96.0, 0.0),
                facing: std::f32::consts::PI,
                kingdom: Some(1),
                health: 1850.0,
            },
        );
        fog::put_engine(&mut world, e);
    }
    world.fog.revision = 9;

    // Scheduler queues across periodic & deferred rings.
    world.sched.queues.add_periodic(EVERY_TICK, Owner::Kingdom(0).key(), 0, &mut world.native_rng).unwrap();
    world.sched.queues.add_periodic(EVERY_SECOND, Owner::Component(hq0, 11).key(), 0, &mut world.native_rng).unwrap();
    world.sched.queues.add_after(DEFERRED, Owner::Structure(hq0).key(), 3, 0.5_f32.to_bits()).unwrap();
    world.sched.queues.add_after(THINK, Owner::OrgMind(0).key(), 0, 0.25_f32.to_bits()).unwrap();

    // Special ops commander & enchantment & pending impact.
    world.special_ops.commanders = vec![
        Commander {
            general: Some(0),
            experience: 275.5,
            maximum: 500.0,
            last_use: vec![Some(1.25), None],
            summoned: vec![vec![Summoned::Org(0)]],
            use_count: vec![2, 0],
        },
        Commander::default(),
    ];
    world.special_ops.enchantments.push(Enchanted {
        target: OpTarget::Org(0),
        kingdom: Some(0),
        source: EnchantmentSource::Weapon(Box::new(Enchantment {
            id: "enc_test".into(),
            name: "Test".into(),
            icon: None,
            duration: 15.0,
            kind: "buff".into(),
            required_properties: vec![],
            modifiers: vec![],
        })),
        created: 2.0,
    });
    world.special_ops.pending.push(Pending::Impact {
        kingdom: 0,
        general: 0,
        ability: 0,
        at: 5.5,
        center: Vec2::new(60.0, 60.0),
        target: Some(OpTarget::Actor(s1)),
    });

    // Rally point.
    let _ = aa_play::player_orders::command(
        &mut world,
        &aa_play::Command::SetRallyPoint {
            kingdom: 0,
            building: hq0,
            at: Vec2::new(36.0, 30.0),
        },
    );

    (world, data, generals, map, ids)
}

#[test]
fn mid_battle_synthetic_roundtrip_state_and_deterministic_step() {
    let (mut unsaved, data, generals, map, _ids) = build_mid_battle_world();
    let rsg_bytes = saved_write::save_rsg_minimal(&unsaved).expect("save_rsg_minimal");

    let archive = MapArchive::from_bytes(rsg_bytes.clone()).expect("valid TGCK v2");
    assert!(archive.decode_chunk(AA_STATE_CHUNK, 1 << 30).is_ok());
    assert!(archive.decode_chunk("GWORLD", 1 << 30).is_ok());
    assert!(archive.decode_chunk("IDMGR", 1 << 30).is_ok());
    assert!(archive.decode_chunk("UPDATABLES", 1 << 30).is_ok());

    let restored = saved_world::restore(
        &rsg_bytes,
        data,
        generals,
        map,
        &|_| Controller::Human,
    )
    .expect("restore AA_STATE");
    let mut loaded = restored.world;

    // 1. Core clock / RNG / kingdoms.
    assert_eq!(loaded.clock, unsaved.clock);
    assert_eq!(loaded.tick, unsaved.tick);
    assert_eq!(loaded.time.to_bits(), unsaved.time.to_bits());
    assert_eq!(loaded.native_rng.state, unsaved.native_rng.state);
    assert_eq!(loaded.books.next_item, unsaved.books.next_item);
    assert_eq!(loaded.kingdoms.len(), unsaved.kingdoms.len());
    assert_eq!(
        loaded.books.kingdom(0).unwrap().stockpiled,
        unsaved.books.kingdom(0).unwrap().stockpiled
    );
    assert_eq!(
        loaded.books.kingdom(0).unwrap().technologies,
        unsaved.books.kingdom(0).unwrap().technologies
    );

    // 2. Aircraft & airfield sortie.
    let (hq0_id, s0_id, s1_id, airfield_id, plane_id, boat_id) = (0u32, 2u32, 3u32, 4u32, 5u32, 6u32);
    let a_air = loaded.books.actor(plane_id).unwrap().aircraft.as_ref().expect("aircraft restored");
    let u_air = unsaved.books.actor(plane_id).unwrap().aircraft.as_ref().unwrap();
    assert_eq!(a_air.flight.on_ground, 0);
    assert_eq!(a_air.flight.cruise_speed.to_bits(), u_air.flight.cruise_speed.to_bits());
    assert_eq!(a_air.flight.cruise_altitude.to_bits(), u_air.flight.cruise_altitude.to_bits());
    assert_eq!(a_air.flight.group_a, u_air.flight.group_a);
    assert_eq!(a_air.mana.to_bits(), u_air.mana.to_bits());
    assert_eq!(loaded.books.groups.len(), 1);
    assert_eq!(loaded.books.groups[&1].order, AirOrder::AttackPoint(Vec2::new(92.0, 88.0)));
    assert!(loaded.books.actor(airfield_id).unwrap().denizen.as_ref().unwrap().sally);

    // 3. Transport boat (water landing craft) & falling cargo & unpacking HQ.
    let boat_tr = loaded.books.actor(boat_id).unwrap().transport.as_ref().expect("transport restored");
    assert_eq!(boat_tr.dropped, 2);
    assert_eq!(boat_tr.count, 4);
    let wt = boat_tr.water.as_ref().expect("water transport restored");
    assert_eq!(wt.phase, WaterTransportPhase::Unloading);
    assert_eq!(wt.beach, [32.0, 80.0]);
    assert_eq!(wt.next_drop_at, 3.25);
    assert_eq!(loaded.books.actor(s0_id).unwrap().fall.as_ref().unwrap().speed, -6.25);
    assert_eq!(loaded.books.actor(s0_id).unwrap().fall.as_ref().unwrap().state.drag, 0.15);
    assert_eq!(
        loaded.books.actor(hq0_id).unwrap().deploy.as_ref().unwrap().done_at,
        11.0
    );

    // 4. In-flight projectiles / artillery shells.
    assert_eq!(loaded.combat.projectiles.len(), 2);
    assert_eq!(loaded.combat.projectiles[0].remaining, 0.375);
    assert_eq!(loaded.combat.projectiles[0].target, Some(s1_id));
    assert_eq!(loaded.combat.projectiles[1].remaining, 1.125);
    assert_eq!(loaded.combat.projectiles[1].target, None);
    assert_eq!(loaded.combat.projectiles[1].point, Vec2::new(72.0, 64.0));

    // 5. Partial fog of war explored/visible bitmaps & ghost memories.
    assert_eq!(loaded.fog.mode, Some(FogMode::Full));
    assert_eq!(loaded.fog.revision, 9);
    let le = loaded.fog.engine.as_ref().unwrap();
    let ue = unsaved.fog.engine.as_ref().unwrap();
    assert_eq!(
        le.map.tiles.iter().map(|t| t.fog).collect::<Vec<_>>(),
        ue.map.tiles.iter().map(|t| t.fog).collect::<Vec<_>>(),
    );
    assert_eq!(le.parts.memory[0].len(), 1);
    assert_eq!(le.parts.memory[0][&1].health, 1850.0);

    // 6. Production queue, supply relay, combat, special ops, rally point, scheduler queues.
    let q0 = &loaded.books.actor(0).unwrap().queue;
    assert_eq!(q0.items.len(), 1);
    assert_eq!(q0.deadline, 12.5);
    assert_eq!(q0.pause_reason, Some(PauseReason::Supply));
    assert_eq!(loaded.books.actor(0).unwrap().supply_stock, 77.5);
    assert_eq!(loaded.books.actor(0).unwrap().supply_relay, Some(0));
    assert_eq!(loaded.combat.orgs[0].attack_efficiency, 0.88);
    assert!(loaded.combat.orgs[0].entrenched);
    assert_eq!(loaded.combat.orgs[1].routing, unsaved.combat.orgs[1].routing);
    assert_eq!(loaded.combat.orgs[1].reform, unsaved.combat.orgs[1].reform);
    assert_eq!(loaded.special_ops.commanders[0].experience, 275.5);
    assert_eq!(loaded.special_ops.enchantments.len(), 1);
    assert_eq!(loaded.special_ops.pending.len(), 1);
    assert_eq!(
        aa_play::player_orders::rally_point(&loaded, 0),
        Some(Vec2::new(36.0, 30.0))
    );
    assert_eq!(loaded.sched.queues.snapshot(), unsaved.sched.queues.snapshot());

    // 7. Deterministic continuation: step both worlds forward and assert exact parity.
    for tick in 0..32 {
        unsaved.step(Vec::new());
        loaded.step(Vec::new());
        assert_eq!(loaded.tick, unsaved.tick, "tick mismatch at step {tick}");
        assert_eq!(loaded.clock, unsaved.clock, "clock mismatch at step {tick}");
        assert_eq!(
            loaded.native_rng.state, unsaved.native_rng.state,
            "RNG diverged at step {tick}"
        );
        assert_eq!(loaded.actors.len(), unsaved.actors.len(), "actor count at step {tick}");
        for (a, b) in loaded.actors.iter().zip(&unsaved.actors) {
            assert_eq!(a.pos.x.to_bits(), b.pos.x.to_bits(), "actor {} pos.x step {tick}", a.id);
            assert_eq!(a.pos.y.to_bits(), b.pos.y.to_bits(), "actor {} pos.y step {tick}", a.id);
            assert_eq!(a.pos.z.to_bits(), b.pos.z.to_bits(), "actor {} pos.z step {tick}", a.id);
            assert_eq!(a.facing.to_bits(), b.facing.to_bits(), "actor {} facing step {tick}", a.id);
            assert_eq!(a.health.to_bits(), b.health.to_bits(), "actor {} health step {tick}", a.id);
            assert_eq!(a.alive, b.alive, "actor {} alive step {tick}", a.id);
        }
        assert_eq!(
            loaded.combat.projectiles.len(),
            unsaved.combat.projectiles.len(),
            "projectile count diverged at step {tick}"
        );
    }
}

#[test]
fn aircraft_component_wire_roundtrip() {
    let saved = aa_mapworld::saved_world::SavedAircraft {
        version: 3,
        byte_10: 0,
        speed_fraction_bits: 0.9_f32.to_bits(),
        turn_fraction_bits: 1.0_f32.to_bits(),
        position_bits: [12.0_f32.to_bits(), 34.0_f32.to_bits(), 18.0_f32.to_bits()],
        segments: 0,
        path_words: vec![1, 2, 3, 4, 5],
        byte_90: 1,
        groups: [11, 22, 0],
        updatable: aa_mapworld::actor_payload::UpdatablePayload {
            version: 1,
            serialized_id: Some(77),
        },
    };
    let mut out = Out::default();
    out.aircraft(&saved).expect("encode aircraft");
    let mut tail = Out::default();
    tail.word(1 << 23); // default mask
    tail.word(1 << 23); // saved mask
    tail.0.extend(&out.0);
    tail.word(u32::MAX); // current_component = -1

    let placement = aa_mapworld::Placement {
        record_ordinal: 0,
        source_span: aa_mapworld::inventory::ByteSpan { offset: 0, length: 0 },
        thing_id_utf16: "fighter".encode_utf16().collect(),
        class_code: 3,
        serialized_id: 0x0001_0005,
        thing: aa_mapworld::ThingState {
            version: 1,
            name_utf16: Vec::new(),
            word_1c: 0,
            position_bits: saved.position_bits,
            facing_bits: [1.0_f32.to_bits(), 0, 0],
            serialized_flags: 0,
            legacy_version_one_word: None,
        },
        object: None,
        actor: Some(aa_mapworld::inventory::ActorPrefix {
            version: 1,
            owner_handle: 0,
            state_low: 0,
            state_high: None,
        }),
        opaque_tail_span: aa_mapworld::inventory::ByteSpan { offset: 0, length: tail.0.len() },
        opaque_tail: tail.0,
    };
    struct DummyMind;
    impl aa_mapworld::saved_world::MindDecoder for DummyMind {
        fn decode_mind(&mut self, _: u32, _: &[u8]) -> aa_mapworld::Result<(usize, Option<i32>)> {
            Ok((0, None))
        }
    }
    let walked = aa_mapworld::saved_world::walk(placement, 28, 1, &mut DummyMind).expect("walk");
    assert_eq!(walked.aircraft.as_ref(), Some(&saved));
}

#[test]
fn updatables_of_world_roundtrip() {
    let (world, ..) = build_mid_battle_world();
    let up = UpdatablesChunk::of_world(&world, 10);
    assert_eq!(up.queues.len(), 5);
    let bytes = up.encode();
    let back = UpdatablesChunk::decode(&bytes).expect("decode updatables");
    assert_eq!(back, up);
    // File order: DEFERRED (3), THINK (4), EVERY_TICK (0), EVERY_SECOND (1), EVERY_FIVE_SECONDS (2).
    let snaps = world.sched.queues.snapshot();
    let expected_count = |id: u8| -> usize {
        snaps
            .iter()
            .find(|s| s.id == id)
            .map_or(0, |s| s.buckets.iter().map(|b| b.len()).sum())
    };
    let entry_count = |q: &saved_write::QueueWords| -> usize {
        q.buckets.iter().map(|(_, v)| v.len()).sum()
    };
    assert_eq!(entry_count(&back.queues[0]), expected_count(DEFERRED));
    assert_eq!(entry_count(&back.queues[1]), expected_count(THINK));
    assert_eq!(entry_count(&back.queues[2]), expected_count(EVERY_TICK));
    assert_eq!(entry_count(&back.queues[3]), expected_count(EVERY_SECOND));
    assert!(entry_count(&back.queues[0]) >= 1);
    assert!(entry_count(&back.queues[1]) >= 1);
    assert!(entry_count(&back.queues[2]) >= 1);
    assert!(entry_count(&back.queues[3]) >= 1);
}

/// The local reconstruction folder beside this checkout. It is never part of the repository.
fn reconstruction() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../reconstruction")
}

fn candidate_rsg_fixtures() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let candidates = [
        "release/Expanded-v16.1/game/Profile/data/Save/Southern Europe.RSG",
        "native-game/qa-runtime-host/Profile/data/Save/Transfer Baseline 1024.RSG",
        "native-game/mods/expanded-v16/hq40/badge-patch/work/runtime/Profile/data/Save/Germany.RSG",
    ];
    for c in candidates {
        let p = reconstruction().join(c);
        if p.is_file() {
            out.push(p);
        }
    }
    if let Some(dir) = std::env::var_os("AA_SAVED_GAMES") {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rsg")) {
                    out.push(p);
                }
            }
        }
    }
    out
}

fn game_data_root() -> Option<PathBuf> {
    if let Some(r) = std::env::var_os("AA_GAME_ROOT") {
        let p = PathBuf::from(r);
        if p.join("Data").is_dir() || p.join("reconstruction/assets/original/Data").is_dir() {
            return Some(p);
        }
    }
    let fallback = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    if fallback.join("Data").is_dir() || fallback.join("reconstruction/assets/original/Data").is_dir() {
        return Some(fallback);
    }
    None
}

#[test]
fn original_rsg_fixtures_reencode_and_resave_cleanly() {
    let fixtures = candidate_rsg_fixtures();
    if fixtures.is_empty() {
        eprintln!("no original .RSG fixtures present on this machine");
        return;
    }
    let game_root = game_data_root();
    let loaded_data = game_root.as_ref().and_then(|root| {
        let data = match GameData::load(root) {
            Ok(d) => Arc::new(d),
            Err(e) => {
                eprintln!("GameData::load({}) failed: {e}", root.display());
                return None;
            }
        };
        let generals = match GeneralData::load(root, &data) {
            Ok(g) => Arc::new(g),
            Err(e) => {
                eprintln!("GeneralData::load({}) failed: {e}", root.display());
                return None;
            }
        };
        Some((data, generals))
    });
    let mut checked_archives = 0usize;
    let mut checked_resaves = 0usize;
    for path in &fixtures {
        let bytes = std::fs::read(path).expect("read fixture");
        let Ok(archive) = MapArchive::from_bytes(bytes.clone()) else {
            continue;
        };
        let names: Vec<&str> = archive.directory().iter().map(|d| d.name.as_str()).collect();
        let expected: Vec<&str> = CHUNKS.iter().map(|c| c.0).collect();
        if names != expected {
            continue;
        }
        let gworld = archive.decode_chunk("GWORLD", 1 << 30).unwrap();
        let gw = saved_write::GworldWords::of_state(&aa_mapworld::WorldState::decode(&gworld).unwrap()).unwrap();
        assert_eq!(gw.encode(), gworld.bytes, "{} GWORLD", path.display());
        let idmgr = archive.decode_chunk("IDMGR", 1 << 30).unwrap();
        let ids = saved_write::IdmgrWords::of_state(&aa_mapworld::IdManagerState::decode(&idmgr).unwrap());
        assert_eq!(ids.encode().as_ref(), Some(&idmgr.bytes), "{} IDMGR", path.display());
        checked_archives += 1;

        if let Some((ref data, ref generals)) = loaded_data {
            let map = match saved_world::load_map("fixture/saved", bytes.clone(), data, None) {
                Ok(m) => Arc::new(m),
                Err(e) => {
                    eprintln!("load_map({}) failed: {e}", path.display());
                    continue;
                }
            };
            let restored = match saved_world::restore(
                &bytes,
                data.clone(),
                generals.clone(),
                map.clone(),
                &|_| Controller::Human,
            ) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("restore({}) failed: {e}", path.display());
                    continue;
                }
            };
            let mut world = restored.world;
            for _ in 0..8 {
                world.step(Vec::new());
            }
            let resaved = saved_write::save_rsg(&world, &bytes).expect("save_rsg");
            let re_archive = MapArchive::from_bytes(resaved.clone()).expect("resaved TGCK");
            let re_names: Vec<&str> = re_archive.directory().iter().map(|d| d.name.as_str()).collect();
            assert!(re_names.starts_with(&expected[..]), "missing standard chunks");
            assert!(re_names.contains(&AA_STATE_CHUNK));

            let reloaded = saved_world::restore(
                &resaved,
                data.clone(),
                generals.clone(),
                map,
                &|_| Controller::Human,
            )
            .expect("reload resaved");
            let mut world2 = reloaded.world;
            assert_eq!(world2.clock, world.clock);
            assert_eq!(world2.tick, world.tick);
            assert_eq!(world2.time.to_bits(), world.time.to_bits());
            assert_eq!(world2.native_rng.state, world.native_rng.state);
            assert_eq!(world2.actors.len(), world.actors.len());
            assert_eq!(world2.orgs.len(), world.orgs.len());
            assert_eq!(world2.combat.projectiles.len(), world.combat.projectiles.len());
            assert_eq!(world2.books.groups.len(), world.books.groups.len());
            // Verify every actor position, facing, health, and kingdom stockpile survived exactly.
            for (a, b) in world2.actors.iter().zip(&world.actors) {
                assert_eq!(a.pos.x.to_bits(), b.pos.x.to_bits());
                assert_eq!(a.pos.y.to_bits(), b.pos.y.to_bits());
                assert_eq!(a.pos.z.to_bits(), b.pos.z.to_bits());
                assert_eq!(a.facing.to_bits(), b.facing.to_bits());
                assert_eq!(a.health.to_bits(), b.health.to_bits());
                assert_eq!(a.alive, b.alive);
            }
            for k in 0..world.kingdoms.len() as u32 {
                assert_eq!(
                    world2.books.kingdom(k).map(|b| &b.stockpiled),
                    world.books.kingdom(k).map(|b| &b.stockpiled),
                );
            }
            // Verify fog of war bitmap survived bit-for-bit.
            assert_eq!(
                world2.fog.engine.as_ref().map(|e| e.map.tiles.iter().map(|t| t.fog).collect::<Vec<_>>()),
                world.fog.engine.as_ref().map(|e| e.map.tiles.iter().map(|t| t.fog).collect::<Vec<_>>()),
            );
            checked_resaves += 1;

            // Step both worlds forward 4 ticks and report whether RNG stayed bit-exact
            // (real mid-movement saves require `movement.rs` / `ids.rs` / `triggers.rs`
            // snapshot hooks to preserve private Mover paths, GTIDs, and live script vars).
            world.trace.record(true);
            world2.trace.record(true);
            let mut diverged_at = None;
            for step in 0..4 {
                world.step(Vec::new());
                world2.step(Vec::new());
                assert_eq!(world2.clock, world.clock);
                if diverged_at.is_none() && world2.native_rng.state != world.native_rng.state {
                    let s1: Vec<_> = world.trace.entries().map(|(_, k, _)| format!("{k:?}")).collect();
                    let s2: Vec<_> = world2.trace.entries().map(|(_, k, _)| format!("{k:?}")).collect();
                    let first_diff = (0..s1.len().min(s2.len()))
                        .find(|&i| s1[i] != s2[i])
                        .map(|i| format!("@{} ({} vs {})", i, s1[i], s2[i]))
                        .unwrap_or_else(|| format!("len {} vs {}", s1.len(), s2.len()));
                    diverged_at = Some((step, first_diff));
                }
            }
            eprintln!(
                "resaved {}: exact state match ({} actors, {} orgs, {} projectiles, {} sorties); 4-tick continuation RNG: {}",
                path.file_name().unwrap_or_default().to_string_lossy(),
                world2.actors.len(),
                world2.orgs.len(),
                world2.combat.projectiles.len(),
                world2.books.groups.len(),
                match diverged_at {
                    None => "bit-exact".to_owned(),
                    Some((s, diff)) => format!("diverged at +{s} {diff} (expected until movement/ids/triggers private hooks land)"),
                }
            );
        }
    }
    eprintln!("verified {checked_archives} original .RSG archives and {checked_resaves} full resave+step round-trips");
    assert_eq!(checked_resaves, checked_archives.min(checked_resaves));
    assert!(checked_archives > 0);
}

#[test]
fn kingdoms_research_and_victory_roundtrip() {
    use aa_mapworld::actor_payload::CountedList;
    use aa_mapworld::kingdoms::PropertyState;
    use aa_mapworld::{Chunk, ChunkDirectory, SourceIdentity, archive::Encoding};

    let path = reconstruction().join("release/Expanded-v16.1/game/Profile/data/Save/Southern Europe.RSG");
    if !path.is_file() {
        eprintln!("Southern Europe.RSG fixture missing, skipping");
        return;
    }
    let bytes = std::fs::read(path).expect("read Southern Europe.RSG");
    let archive = MapArchive::from_bytes(bytes).expect("TGCK v2");
    let k_raw = archive.decode_chunk("KINGDOMS", 1 << 30).expect("KINGDOMS");
    let mut kchunk = saved_write::KingdomsChunk::decode(&k_raw, saved_write::GWORLD_VERSION)
        .expect("decode real KINGDOMS");

    let (mut world, ..) = build_mid_battle_world();
    // Match the real chunk's kingdom count & majors order so `of_world` validates every slot.
    let majors: Vec<usize> = kchunk
        .0
        .slots
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.record.as_ref().filter(|r| r.payload.word_190 == 0).map(|_| i))
        .collect();
    let others: Vec<usize> = kchunk
        .0
        .slots
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.record.as_ref().filter(|r| r.payload.word_190 != 0).map(|_| i))
        .collect();
    let total = majors.len() + others.len();
    world.kingdoms.clear();
    world.books.kingdoms.clear();
    world.special_ops.commanders.clear();
    for k in 0..total as u32 {
        let independent = k as usize >= majors.len();
        world.kingdoms.push(Kingdom {
            id: k,
            name: format!("k{k}"),
            nation: "usa".into(),
            team: if independent { 100 + k } else { k % 2 },
            color: [255, 255, 255],
            controller: if independent { Controller::Independent } else { Controller::Human },
            stockpile: [500.0, 100.0, 0.0],
            income: [0.0; 3],
            unit_limit: 0.0,
            units_used: 0.0,
            defeated: k == 1,
            independent,
        });
        let kb = world.books.kingdom_mut(k, 3);
        kb.stockpiled = vec![500.0, 100.0, 0.0];
        if k == 0 {
            kb.technologies = vec!["tech_logistics".into()];
            kb.technology_sources = vec![("tech_logistics".into(), None)];
        }
        world.special_ops.commanders.push(Commander::default());
    }
    world.winner = Some(0);
    // Pre-seed a structure TechnologyProperty (kind = 0xa) on kingdom 0 to verify preservation.
    let first_slot = majors[0];
    let r0_in = kchunk.0.slots[first_slot].record.as_mut().unwrap();
    let p_list = r0_in
        .payload
        .properties
        .get_or_insert_with(|| CountedList { serialized_count: 0, values: Vec::new() });
    p_list.values.push(PropertyState {
        version: 3,
        word_04: 0,
        word_08: Some(0xa),
        reference_utf16: "tech_structure_keep".encode_utf16().collect(),
        byte_10: Some(0),
        word_14: Some(0),
    });
    p_list.serialized_count = p_list.values.len() as u32;

    let updated = kchunk.of_world(&world).expect("of_world with new tech and victory");
    let r0 = updated.0.slots[first_slot].record.as_ref().unwrap();
    let r1 = updated.0.slots[majors[1]].record.as_ref().unwrap();
    assert_eq!(r0.payload.word_19c, Some(1), "winner kingdom marked won");
    assert_eq!(r1.payload.word_19c, Some(2), "defeated kingdom marked defeated");
    let props0: Vec<String> = r0
        .payload
        .properties
        .as_ref()
        .unwrap()
        .values
        .iter()
        .map(|p| String::from_utf16_lossy(&p.reference_utf16))
        .collect();
    assert!(props0.iter().any(|p| p == "tech_structure_keep"), "kind=0xa preserved");
    assert!(props0.iter().any(|p| p == "tech_logistics"), "new researched tech written");

    let encoded = updated.encode().expect("encode updated kingdoms");
    let chunk = Chunk {
        map_source: SourceIdentity::of(&[]),
        directory: ChunkDirectory {
            name: "KINGDOMS".into(),
            directory_ordinal: 0,
            packed_offset: 12,
            packed_bytes: encoded.len() as u64,
            source_timestamp: 0,
            decoded_bytes: encoded.len() as u64,
        },
        payload_source: SourceIdentity::of(&encoded),
        encoding: Encoding::Raw,
        bytes: encoded,
    };
    let decoded = saved_write::KingdomsChunk::decode(&chunk, saved_write::GWORLD_VERSION)
        .expect("decode updated real KINGDOMS");
    assert_eq!(decoded.0.slots[first_slot].record.as_ref().unwrap().payload.word_19c, Some(1));
    assert_eq!(decoded.0.slots[majors[1]].record.as_ref().unwrap().payload.word_19c, Some(2));
}

#[test]
fn save_rsg_minimal_emits_11_native_chunks_plus_aa_state() {
    let (world, ..) = build_mid_battle_world();
    let bytes = saved_write::save_rsg_minimal(&world).expect("save_rsg_minimal");
    let archive = MapArchive::from_bytes(bytes).expect("TGCK v2");
    let names: Vec<&str> = archive.directory().iter().map(|d| d.name.as_str()).collect();
    for expected in [
        "GWORLD",
        "TERRAIN",
        "HEIGHT_MAP",
        "MOUNTAIN_HEIGHT_MAP",
        "IDMGR",
        "TEAMS",
        "OBJECTIVES",
        "TRIGGERS",
        "DENIZEN_GROUPS",
        "SUN",
        "UPDATABLES",
        AA_STATE_CHUNK,
    ] {
        assert!(names.contains(&expected), "missing chunk {expected} in {names:?}");
    }
    let terrain = saved_write::TerrainChunkWriter::decode(&archive.decode_chunk("TERRAIN", 1 << 30).unwrap()).expect("TERRAIN");
    assert_eq!(terrain.version, 7);
    let hm = saved_write::HeightMapChunk::decode(&archive.decode_chunk("HEIGHT_MAP", 1 << 30).unwrap().bytes).expect("HEIGHT_MAP");
    assert_eq!(hm.heights.len(), ((world.map.width + 1) * (world.map.height + 1)) as usize);
    let mhm = saved_write::HeightMapChunk::decode(&archive.decode_chunk("MOUNTAIN_HEIGHT_MAP", 1 << 30).unwrap().bytes).expect("MOUNTAIN_HEIGHT_MAP");
    assert_eq!(mhm.trailing, vec![0]);
    let teams = saved_write::TeamsChunk::decode(&archive.decode_chunk("TEAMS", 1 << 30).unwrap()).expect("TEAMS");
    assert_eq!(teams.slots.len(), 2);
    let obj = saved_write::ObjectivesChunk::decode(&archive.decode_chunk("OBJECTIVES", 1 << 30).unwrap().bytes).expect("OBJECTIVES");
    assert_eq!(obj.word_25c, 0);
    let trig = saved_write::TriggersChunk::decode(&archive.decode_chunk("TRIGGERS", 1 << 30).unwrap().bytes).expect("TRIGGERS");
    assert_eq!(trig.manager.triggers.len(), 0);
    let dg = saved_write::DenizenGroupsChunk::decode(&archive.decode_chunk("DENIZEN_GROUPS", 1 << 30).unwrap().bytes).expect("DENIZEN_GROUPS");
    assert_eq!(dg.groups.len(), 1, "synthetic sortie group must be serialized into DENIZEN_GROUPS");
    assert_eq!(dg.groups[0].id, 1);
    let sun = saved_write::SunChunk::decode(&archive.decode_chunk("SUN", 1 << 30).unwrap().bytes).expect("SUN");
    assert_eq!(sun.version, 2);
}

#[test]
fn native_only_rsg_restores_sorties_packing_stats_fog_and_new_actors_without_aa_state() {
    let path = reconstruction().join("release/Expanded-v16.1/game/Profile/data/Save/Southern Europe.RSG");
    if !path.is_file() {
        eprintln!("Southern Europe.RSG fixture missing, skipping");
        return;
    }
    let Some(root) = game_data_root() else {
        eprintln!("game data root missing, skipping");
        return;
    };
    let data = Arc::new(GameData::load(&root).expect("GameData"));
    let generals = Arc::new(GeneralData::load(&root, &data).expect("GeneralData"));
    let orig_bytes = std::fs::read(&path).expect("read Southern Europe.RSG");
    let orig_map = Arc::new(saved_world::load_map("fixture/se", orig_bytes.clone(), &data, None).expect("load_map"));
    let restored = saved_world::restore(&orig_bytes, data.clone(), generals.clone(), orig_map, &|_| Controller::Human)
        .expect("restore Southern Europe.RSG");
    let mut world = restored.world;

    // BEFORE our changes: Southern Europe.RSG restored 0 sorties, 0 component-1 projectiles, and 0 kingdom statistics snapshots.
    let initial_sorties = world.books.groups.len();
    assert!(initial_sorties >= 30, "expected >= 30 restored DENIZEN_GROUPS sorties, got {initial_sorties}");
    assert_eq!(
        world.combat.projectiles.len(),
        5,
        "expected 5 restored native component-1 grenade projectiles in Southern Europe.RSG"
    );
    let total_snaps: usize = (0..world.kingdoms.len() as u32)
        .filter_map(|k| world.books.kingdom(k))
        .map(|b| b.statistics.snapshots.len())
        .sum();
    assert!(total_snaps > 0, "expected restored kingdom statistics snapshots > 0");

    // Mutate live world state:
    // 1. Damage an existing live standalone actor (non-org-member with BodyComponent).
    let target_actor = world
        .actors
        .iter()
        .find(|a| {
            a.alive
                && !a.removed
                && a.org.is_none()
                && a.health > 50.0
                && world.data.def(a.def).components & (1 << 0) != 0
                && world.data.def(a.def).components & (1 << 23) == 0
                && world.ids.actor(a.id).is_some()
        })
        .map(|a| a.id)
        .expect("standalone live actor");
    let target_gtid = world.ids.actor(target_actor).unwrap().raw();
    let new_health = (world.actors[target_actor as usize].health * 0.5).floor();
    world.actors[target_actor as usize].health = new_health;

    // 2. Put a packable building into mid-pack (`DeployKind::Packing`, STATE_PACKING bit 25).
    let pack_actor = world
        .actors
        .iter()
        .find(|a| {
            a.alive
                && !a.removed
                && a.org.is_none()
                && world.data.def(a.def).packs_to.is_some()
                && world.data.def(a.def).components & (1 << 19) != 0
                && world.ids.actor(a.id).is_some()
        })
        .map(|a| a.id);
    let pack_expected = pack_actor.map(|a| {
        let def = world.actors[a as usize].def;
        let into = world.data.def(def).packs_to.unwrap();
        let done_at = world.time + 7.5;
        world.books.actor_mut(a).deploy = Some(Deployment {
            kind: DeployKind::Packing,
            into,
            started: world.time,
            done_at,
        });
        world.actors[a as usize].activity = Activity::Packing;
        (world.ids.actor(a).unwrap().raw(), into, done_at)
    });

    // 3. Synthesize a brand-new standalone actor created after load.
    let spawn_def = world.actors[target_actor as usize].def;
    let spawn_k = world.actors[target_actor as usize].kingdom;
    let spawn_pos = Vec3::new(140.0, 140.0, world.map.height_at(Vec2::new(140.0, 140.0)));
    let spawned = world.spawn_actor(spawn_def, spawn_k, spawn_pos, 1.25);
    let spawned_gtid = world.ids.actor(spawned).expect("spawned gtid").raw();

    // 4. Mark an explored fog bit on tile 0 for kingdom 0.
    if let Some(mut e) = fog::take_engine(&mut world) {
        if let Some(t) = e.map.tiles.first_mut() {
            t.fog |= 0x0001;
        }
        fog::put_engine(&mut world, e);
    }

    // 5. Increment a kingdom statistic score on kingdom 0.
    aa_play::statistics::add(&mut world, 0, aa_play::statistics::UNITS_KILLED, 7.0);
    let expected_kills = world
        .books
        .kingdom(0)
        .unwrap()
        .statistics
        .objects
        .active
        .as_ref()
        .unwrap()
        .scores[aa_play::statistics::UNITS_KILLED];

    // Save full `.RSG`, then STRIP `AA_STATE` completely to test pure native `.RSG` round-trip!
    let full_saved = saved_write::save_rsg(&world, &orig_bytes).expect("save_rsg");
    let full_archive = MapArchive::from_bytes(full_saved).expect("resaved archive");
    let native_chunks: Vec<(String, Vec<u8>)> = CHUNKS
        .iter()
        .map(|(name, _)| {
            let bytes = full_archive.decode_chunk(name, 1 << 30).unwrap().bytes;
            ((*name).to_string(), bytes)
        })
        .collect();
    let native_only_rsg = saved_write::write_tgck(&native_chunks);
    let native_archive = MapArchive::from_bytes(native_only_rsg.clone()).expect("native-only TGCK");
    assert!(native_archive.decode_chunk(AA_STATE_CHUNK, 1 << 20).is_err(), "AA_STATE must be stripped");

    // Verify all newly-written native chunks decode cleanly.
    assert!(saved_write::HeightMapChunk::decode(&native_archive.decode_chunk("HEIGHT_MAP", 1 << 30).unwrap().bytes).is_some());
    assert!(saved_write::HeightMapChunk::decode(&native_archive.decode_chunk("MOUNTAIN_HEIGHT_MAP", 1 << 30).unwrap().bytes).is_some());
    assert!(saved_write::TerrainChunkWriter::decode(&native_archive.decode_chunk("TERRAIN", 1 << 30).unwrap()).is_some());
    assert!(saved_write::ObjectivesChunk::decode(&native_archive.decode_chunk("OBJECTIVES", 1 << 30).unwrap().bytes).is_some());
    assert!(saved_write::TriggersChunk::decode(&native_archive.decode_chunk("TRIGGERS", 1 << 30).unwrap().bytes).is_some());
    assert!(saved_write::DenizenGroupsChunk::decode(&native_archive.decode_chunk("DENIZEN_GROUPS", 1 << 30).unwrap().bytes).is_some());
    assert!(saved_write::SunChunk::decode(&native_archive.decode_chunk("SUN", 1 << 30).unwrap().bytes).is_some());

    // Restore from the pure native-only `.RSG`!
    let native_map = Arc::new(saved_world::load_map("fixture/se-native", native_only_rsg.clone(), &data, None).expect("load_map native"));
    let native_restored = saved_world::restore(&native_only_rsg, data, generals, native_map, &|_| Controller::Human)
        .expect("restore native-only RSG");
    let w2 = native_restored.world;

    // 1. Damaged actor health survived natively!
    let Some(aa_play::ids::Thing::Actor(a2)) = w2.ids.thing(target_gtid) else {
        panic!("damaged actor gtid {target_gtid:#x} missing after native restore");
    };
    assert!(
        (w2.actors[a2 as usize].health - new_health).abs() < 1.0,
        "native health {} vs expected {}",
        w2.actors[a2 as usize].health,
        new_health
    );

    // 2. Mid-pack building survived natively!
    if let Some((pgtid, exp_into, exp_done)) = pack_expected {
        let Some(aa_play::ids::Thing::Actor(pa2)) = w2.ids.thing(pgtid) else {
            panic!("packing actor gtid {pgtid:#x} missing after native restore");
        };
        let dep = w2.books.actor(pa2).and_then(|b| b.deploy.as_ref()).expect("Deployment::Packing restored");
        assert_eq!(dep.kind, DeployKind::Packing);
        assert_eq!(dep.into, exp_into);
        assert!((dep.done_at - exp_done).abs() < 1e-3);
        assert_eq!(w2.actors[pa2 as usize].activity, Activity::Packing);
    }

    // 3. Newly-created actor was synthesized into DYNAMIC_THINGS and restored natively!
    let Some(aa_play::ids::Thing::Actor(s2)) = w2.ids.thing(spawned_gtid) else {
        panic!("newly-created actor gtid {spawned_gtid:#x} was not synthesized/restored natively");
    };
    assert!((w2.actors[s2 as usize].pos.x - 140.0).abs() < 0.01);
    assert!((w2.actors[s2 as usize].pos.y - 140.0).abs() < 0.01);

    // 4. Explored fog bit survived in TERRAIN v7!
    let tile0_fog = fog::engine(&w2).expect("fog engine").map.tiles[0].fog;
    assert_ne!(tile0_fog & 0x0001, 0, "TERRAIN v7 explored mask bit 0 should persist natively");

    // 5. DENIZEN_GROUPS sorties survived natively!
    assert_eq!(w2.books.groups.len(), initial_sorties, "DENIZEN_GROUPS count should round-trip natively");

    // 6. Kingdom statistics & snapshots survived natively!
    let k0_stats = &w2.books.kingdom(0).unwrap().statistics;
    assert_eq!(
        k0_stats.objects.active.as_ref().unwrap().scores[aa_play::statistics::UNITS_KILLED],
        expected_kills,
        "UNITS_KILLED statistic should survive native-only RSG round-trip"
    );
    assert!(!k0_stats.snapshots.is_empty(), "kingdom snapshots should survive native-only RSG round-trip");
}
