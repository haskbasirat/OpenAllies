//! Multi-regiment movement, group destination spreading, narrow chokepoint
//! traversal, building avoidance, formation geometry (Line / Column / Wedge /
//! Skirmish / Defend), unit collision avoidance, and terrain speed penalties
//! (forest / water / slopes).
use super::*;
use crate::data::{Def, DefClass, Formation, GameData, Modifier, PropertyDef, Weapon};
use crate::formation::{facing_vector, group_positions, slot_position};
use crate::map::{BLOCKED, GameMap, NO_SPEED_LIMIT, NOT_LAND_PASSABLE, NOT_WATER_PASSABLE};
use crate::world::{Controller, Kingdom, Order, Organization, Unit, World};
use glam::{Vec2, Vec3};
use std::sync::Arc;

// 9-slot tactical formations in local formation frame (X = right, Y = forward).
const DEFEND_SLOTS: [[f32; 2]; 9] = [
    [-3.0, 2.5], [0.0, 3.25], [2.75, 2.75],
    [0.25, -3.0], [-3.25, -2.75], [3.25, -2.75],
    [2.25, 0.25], [-2.5, -0.25], [0.0, 0.0],
];
const LINE_SLOTS: [[f32; 2]; 9] = [
    [-8.0, 0.5], [-6.0, 0.5], [-4.0, 0.5],
    [-2.0, 0.5], [2.0, 0.5], [4.0, 0.5],
    [6.0, 0.5], [8.0, 0.5], [0.0, 0.0],
];
const COLUMN_SLOTS: [[f32; 2]; 9] = [
    [-1.25, 6.0], [1.25, 6.0], [-1.25, 3.0],
    [1.25, 3.0], [-1.25, -3.0], [1.25, -3.0],
    [-1.25, -6.0], [1.25, -6.0], [0.0, 0.0],
];
const WEDGE_SLOTS: [[f32; 2]; 9] = [
    [-2.0, -2.0], [2.0, -2.0], [-4.0, -4.0],
    [4.0, -4.0], [-6.0, -6.0], [6.0, -6.0],
    [-2.0, -5.0], [2.0, -5.0], [0.0, 0.0],
];
const SKIRMISH_SLOTS: [[f32; 2]; 9] = [
    [-4.5, 3.5], [0.0, 4.5], [4.5, 3.5],
    [-5.0, -1.5], [5.0, -1.5], [-3.5, -4.5],
    [3.5, -4.5], [0.0, -3.0], [0.0, 0.0],
];
const SLOT_ENTRIES: [u32; 9] = [0, 0, 0, 1, 2, 3, 4, 4, 5];

const FORM_DEFEND: usize = 0;
const FORM_LINE: usize = 1;
const FORM_COLUMN: usize = 2;
const FORM_WEDGE: usize = 3;
const FORM_SKIRMISH: usize = 4;

#[allow(dead_code)]
struct TestDefs {
    infantry: u32,
    recon: u32,
    tank: u32,
    boat: u32,
    building_6x6: u32,
    cityblock_10x22: u32,
    hq_building: u32,
    reg_infantry: u32,
    reg_recon: u32,
    reg_tank: u32,
    reg_hq: u32,
}

fn circle_words(r: f32) -> [u32; 6] {
    [1, r.to_bits(), 0, 0, 0, 0]
}

fn rect_words(w: f32, h: f32) -> [u32; 6] {
    let hw = w * 0.5;
    let hh = h * 0.5;
    let radius = (hw * hw + hh * hh).sqrt();
    [3, radius.to_bits(), (-hw).to_bits(), (-hh).to_bits(), hw.to_bits(), hh.to_bits()]
}

fn comps(names: &[&str]) -> u32 {
    names
        .iter()
        .map(|n| aa_rules::native::COMPONENTS.iter().find(|(c, _)| c == n).map(|(_, b)| 1u32 << b).unwrap())
        .fold(0, |a, b| a | b)
}

fn build_test_data() -> (GameData, TestDefs) {
    let mut data = GameData::default();
    data.rules.insert("GroupZoneRangeMin".into(), 18.0);
    data.rules.insert("MoverCatchupSpeed".into(), 1.75);
    data.rules.insert("CAIMoveMinSecondsBeforeFail".into(), 5.0);
    data.rules.insert("TAIReachedDestinationThreshold".into(), 0.1);
    data.rules.insert("GroupSpeedMinimum".into(), 1.0);
    data.rules.insert("TerrainMinimumMoveSpeed".into(), 0.5);
    data.rules.insert("CAITargetInRangeZOCMultiplier".into(), 0.6);

    data.properties.insert(
        "prop_trailblazing".into(),
        PropertyDef {
            modifiers: vec![Modifier {
                kind: "FLAG".into(),
                flag: Some("TRAILBLAZING".into()),
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    data.formation_modifiers.insert(
        "regiment_column".into(),
        vec![Modifier {
            kind: "MULTIPLY".into(),
            attribute: Some("SPEED_MAX".into()),
            amount: 0.2,
            ..Default::default()
        }],
    );

    let mut add = |d: Def| -> u32 {
        let id = data.defs.len() as u32;
        data.by_id.insert(d.id.clone(), id);
        data.defs.push(d);
        id
    };

    let inf_comps = comps(&["BodyComponent", "ElementComponent", "MoverComponent", "PerformerComponent", "PropertiesComponent"]);
    let make_unit = |id: &str, speed: f32, accel: f32, turn_type: u32, turn_radius: f32, radius: f32, range: f32| Def {
        id: id.into(),
        class: Some(DefClass::Member),
        actor_data: true,
        components: inf_comps,
        health: 200.0,
        speed_max: speed,
        acceleration: accel,
        turn_type,
        turn_radius,
        blocking: true,
        blocking_shape: Some("CIRCLE".into()),
        blocking_size: Some([radius, radius]),
        blocking_words: circle_words(radius),
        soft_shape: circle_words(0.5),
        soft_radius: 0.5,
        targetable: true,
        destructible: true,
        detection_range: 24.0,
        remote_detection_range: 14.0,
        weapons: vec![Weapon {
            name: "rifle".into(),
            range,
            damage: 25.0,
            recharge: 1.0,
            ..Default::default()
        }],
        ..Default::default()
    };

    let infantry = add(make_unit("test_infantry", 2.8, 0.0, 0, 0.0, 0.35, 22.0));
    let mut recon_def = make_unit("test_recon", 2.8, 0.0, 0, 0.0, 0.35, 22.0);
    recon_def.properties.push("prop_trailblazing".into());
    let recon = add(recon_def);

    let mut tank_def = make_unit("test_tank", 3.4, 1.2, 1, 0.9, 0.75, 30.0);
    tank_def.soft_shape = rect_words(1.5, 2.8);
    tank_def.soft_radius = 1.6;
    let tank = add(tank_def);

    let mut boat_def = make_unit("test_boat", 3.5, 0.0, 0, 0.0, 0.6, 20.0);
    boat_def.class = Some(DefClass::Other);
    boat_def.water_based = true;
    boat_def.mover_class = crate::data::MoverClass::Water;
    boat_def.thing_flags |= 1 << 21;
    let boat = add(boat_def);

    let make_building = |id: &str, w: f32, h: f32, targetable: bool, destructible: bool| Def {
        id: id.into(),
        class: Some(DefClass::Building),
        actor_data: true,
        structure: true,
        components: comps(&["BodyComponent", "StructureComponent"]),
        health: 500.0,
        blocking: true,
        blocking_shape: Some("RECT".into()),
        blocking_size: Some([w, h]),
        blocking_words: rect_words(w, h),
        soft_shape: rect_words(w, h),
        soft_radius: ((w * 0.5).powi(2) + (h * 0.5).powi(2)).sqrt(),
        thing_flags: (1 << 10) | (1 << 29),
        axis_locked: true,
        targetable,
        destructible,
        ..Default::default()
    };
    let building_6x6 = add(make_building("test_barracks_6x6", 6.0, 6.0, false, false));
    let cityblock_10x22 = add(make_building("weurope_cityblock10x22_01", 10.0, 22.0, false, false));
    let mut hq_def = make_building("ger_hq_infantry", 8.0, 8.0, true, true);
    hq_def.components = comps(&["BodyComponent", "ElementComponent", "StructureComponent", "DetectionComponent"]);
    hq_def.detection_range = 24.0;
    hq_def.remote_detection_range = 16.0;
    let hq_building = add(hq_def);

    let formations = vec![
        Formation {
            id: "regiment_defensive".into(),
            organized: true,
            positions: DEFEND_SLOTS.to_vec(),
            group_positions: group_positions("group_defensive"),
            ..Default::default()
        },
        Formation {
            id: "regiment_line".into(),
            organized: true,
            positions: LINE_SLOTS.to_vec(),
            group_positions: group_positions("group_aggressive"),
            ..Default::default()
        },
        Formation {
            id: "regiment_column".into(),
            organized: true,
            positions: COLUMN_SLOTS.to_vec(),
            group_positions: group_positions("group_column"),
            ..Default::default()
        },
        Formation {
            id: "regiment_wedge".into(),
            organized: true,
            aggressive: true,
            positions: WEDGE_SLOTS.to_vec(),
            group_positions: group_positions("group_aggressive"),
            ..Default::default()
        },
        Formation {
            id: "regiment_skirmish".into(),
            organized: false,
            herding: true,
            positions: SKIRMISH_SLOTS.to_vec(),
            group_positions: group_positions("group_defensive"),
            ..Default::default()
        },
    ];

    let make_reg = |id: &str, unit_def: u32| Def {
        id: id.into(),
        class: Some(DefClass::Organization),
        actor_data: true,
        components: comps(&["OrganizationComponent", "DetectionComponent", "PropertiesComponent"]),
        slots: DEFEND_SLOTS.iter().map(|&p| (unit_def, p)).collect(),
        slot_entries: SLOT_ENTRIES.to_vec(),
        leader_slot: Some(8),
        formations: formations.clone(),
        default_formation: Some(FORM_DEFEND),
        combat_formation: Some(FORM_WEDGE),
        control_range: 18.0,
        operational_range: 34.0,
        detection_range: 24.0,
        remote_detection_range: 18.0,
        morale_breakpoint: 20.0,
        ..Default::default()
    };

    let reg_infantry = add(make_reg("regiment_test_infantry", infantry));
    let reg_recon = add(make_reg("regiment_test_recon", recon));
    let reg_tank = add(make_reg("regiment_test_tank", tank));
    let reg_hq = add(Def {
        id: "regiment_ger_hq".into(),
        class: Some(DefClass::Organization),
        actor_data: true,
        components: comps(&["OrganizationComponent", "DetectionComponent"]),
        slots: vec![(hq_building, [0.0, 0.0])],
        slot_entries: vec![0],
        leader_slot: Some(0),
        control_range: 18.0,
        operational_range: 34.0,
        detection_range: 24.0,
        remote_detection_range: 18.0,
        morale_breakpoint: 20.0,
        ..Default::default()
    });

    (
        data,
        TestDefs {
            infantry,
            recon,
            tank,
            boat,
            building_6x6,
            cityblock_10x22,
            hq_building,
            reg_infantry,
            reg_recon,
            reg_tank,
            reg_hq,
        },
    )
}

fn make_map(width: u32, height: u32, cell: f32) -> GameMap {
    let n = (width * height) as usize;
    let mut flags = vec![0u32; n];
    for y in 0..height {
        for x in 0..width {
            if x == 0 || y == 0 || x == width - 1 || y == height - 1 {
                flags[(y * width + x) as usize] = BLOCKED;
            }
        }
    }
    GameMap {
        id: "multi_unit_test".into(),
        width,
        height,
        cell_size: cell,
        flags,
        heights: vec![0.0; ((width + 1) * (height + 1)) as usize],
        speed_limit: vec![NO_SPEED_LIMIT; n],
        ..Default::default()
    }
}

fn make_world(data: GameData, map: GameMap) -> World {
    let mut w = World::empty(Arc::new(data), Arc::new(map), 42);
    for (id, team) in [(0u32, 0u32), (1, 1), (2, 0)] {
        w.kingdoms.push(Kingdom {
            id,
            name: format!("k{id}"),
            nation: "usa".into(),
            team,
            color: [100, 100, 200],
            controller: Controller::Human,
            stockpile: [0.0; 3],
            income: [0.0; 3],
            unit_limit: 0.0,
            units_used: 0.0,
            defeated: false,
            independent: false,
        });
    }
    crate::fog::set_mode(&mut w, crate::fog::FogMode::None);
    w
}

fn spawn_reg(w: &mut World, def: u32, kingdom: u32, center: Vec2, heading: f32) -> OrgId {
    let id = w.orgs.len() as OrgId;
    let slots = w.data.def(def).slots.clone();
    let mut members = Vec::with_capacity(slots.len());
    for (slot, (mdef, offset)) in slots.into_iter().enumerate() {
        let p = w.ground(slot_position(center, heading, offset));
        let a = w.spawn_actor(mdef, Some(kingdom), p, heading);
        w.actors[a as usize].org = Some(id);
        w.actors[a as usize].slot = Some(slot as u16);
        members.push(a);
    }
    w.orgs.push(Organization {
        id,
        def,
        kingdom,
        members,
        hq: None,
        order: Order::Idle,
        anchor: center,
        heading,
        morale: 45.0,
        experience: 0.0,
        alive: true,
    });
    id
}

fn org_settled(w: &World, o: OrgId) -> bool {
    w.orgs[o as usize].order == Order::Idle
        && w.orgs[o as usize]
            .members
            .iter()
            .all(|&m| !actor_moving(w, m))
}

fn step_world_until(w: &mut World, max_ticks: u32, mut done: impl FnMut(&World) -> bool) -> u32 {
    for t in 1..=max_ticks {
        w.step(Vec::new());
        if done(w) {
            return t;
        }
    }
    max_ticks
}

/// 1. 8 separated regiments moving simultaneously across open terrain with
/// distinct group destinations, zero stacking, and full arrival/settling.
#[test]
fn eight_regiments_open_terrain_group_move_spreads_to_distinct_destinations() {
    let (data, ids) = build_test_data();
    let map = make_map(128, 128, 2.0);
    let mut w = make_world(data, map);

    // 8 separated regiments arranged in two columns on the west side.
    let starts = [
        Vec2::new(28.0, 50.0), Vec2::new(28.0, 74.0),
        Vec2::new(28.0, 98.0), Vec2::new(28.0, 122.0),
        Vec2::new(50.0, 50.0), Vec2::new(50.0, 74.0),
        Vec2::new(50.0, 98.0), Vec2::new(50.0, 122.0),
    ];
    let orgs: Vec<OrgId> = starts
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let def = if i % 3 == 0 { ids.reg_tank } else { ids.reg_infantry };
            spawn_reg(&mut w, def, 0, p, 0.0)
        })
        .collect();
    w.step(Vec::new());

    // 1a. Verify default (non-group) multi-regiment spread does not collapse onto one point.
    let units: Vec<Unit> = orgs.iter().map(|&o| Unit::Org(o)).collect();
    let dest = Vec2::new(190.0, 90.0);
    let spread_preview = move_destinations(&w, &units, dest);
    assert_eq!(spread_preview.len(), 8);
    for i in 0..spread_preview.len() {
        for j in (i + 1)..spread_preview.len() {
            let d = (spread_preview[i].1 - spread_preview[j].1).length();
            assert!(d >= 1.5, "default spread stacked orgs {i} and {j}: {:?} vs {:?} (d={d:.2})", spread_preview[i].1, spread_preview[j].1);
        }
    }

    // 1b. Enable native group formation behavior (0x4ED360) and verify full group-rank spacing.
    w.orders.groups.settings.insert(
        0,
        crate::orders::group::Settings { on: true, group: None, together: false },
    );
    let preview = move_destinations(&w, &units, dest);
    assert_eq!(preview.len(), 8);
    // Verify distinct predicted destinations: the 6 native group-formation slots
    // keep >= 5.0 m separation, and overflow regiments beyond the 6-slot table stay
    // distinct (>= 1.5 m) rather than collapsing onto one point.
    for i in 0..preview.len() {
        for j in (i + 1)..preview.len() {
            let d = (preview[i].1 - preview[j].1).length();
            let min_d = if i < 6 && j < 6 { 5.0 } else { 1.5 };
            assert!(d >= min_d, "group preview stacked orgs {i} and {j}: {:?} vs {:?} (d={d:.2})", preview[i].1, preview[j].1);
        }
    }

    w.apply(Command::Move { kingdom: 0, units, to: dest, attack_move: false });
    let ticks = step_world_until(&mut w, 1800, |w| orgs.iter().all(|&o| org_settled(w, o)));

    for &o in &orgs {
        assert!(
            org_settled(&w, o),
            "org {o} failed to settle within {ticks} ticks: order={:?} anchor={:?}",
            w.orgs[o as usize].order,
            w.orgs[o as usize].anchor
        );
        let a = w.orgs[o as usize].anchor;
        assert!(a.is_finite(), "org {o} non-finite anchor");
        assert!(a.x > 140.0, "org {o} did not advance to destination area: {a:?}");
        // Every member arrived near its regiment anchor (not left behind).
        for &m in &w.orgs[o as usize].members {
            let mp = w.actors[m as usize].pos.truncate();
            assert!(mp.is_finite());
            let dist = (mp - a).length();
            assert!(dist < 18.0, "member {m} of org {o} left behind: dist={dist:.2} mp={mp:?} anchor={a:?}");
        }
    }
    // Check final pairwise anchor separation (no two regiments collapsed onto the same spot).
    let mut min_sep = f32::INFINITY;
    for i in 0..orgs.len() {
        for j in (i + 1)..orgs.len() {
            let d = (w.orgs[orgs[i] as usize].anchor - w.orgs[orgs[j] as usize].anchor).length();
            min_sep = min_sep.min(d);
        }
    }
    assert!(min_sep >= 1.5, "regiments stacked at destination! min pairwise anchor sep={min_sep:.2}");
}

/// 2. 8 separated regiments simultaneously funneling through a narrow 6m
/// chokepoint/pass without deadlocking.
#[test]
fn eight_regiments_traverse_narrow_chokepoint_without_deadlock() {
    let (data, ids) = build_test_data();
    let mut map = make_map(112, 80, 2.0);
    // Vertical impassable ridge at x=54..58 with ONE 4-tile (8m) pass at y=38..42.
    for y in 1..79 {
        if !(38..42).contains(&y) {
            for x in 54..58 {
                map.flags[(y * map.width + x) as usize] |= BLOCKED;
            }
        }
    }
    let mut w = make_world(data, map);

    let starts = [
        Vec2::new(40.0, 50.0), Vec2::new(40.0, 74.0),
        Vec2::new(40.0, 98.0), Vec2::new(40.0, 118.0),
        Vec2::new(66.0, 50.0), Vec2::new(66.0, 74.0),
        Vec2::new(66.0, 98.0), Vec2::new(66.0, 118.0),
    ];
    let orgs: Vec<OrgId> = starts
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let def = if i >= 6 { ids.reg_tank } else { ids.reg_infantry };
            spawn_reg(&mut w, def, 0, p, 0.0)
        })
        .collect();
    w.step(Vec::new());

    let units: Vec<Unit> = orgs.iter().map(|&o| Unit::Org(o)).collect();
    let east_goal = Vec2::new(172.0, 80.0);
    w.apply(Command::Move { kingdom: 0, units, to: east_goal, attack_move: false });

    let ticks = step_world_until(&mut w, 2400, |w| orgs.iter().all(|&o| org_settled(w, o)));

    let barrier_east_x = 58.0 * 2.0; // 116.0
    for &o in &orgs {
        let a = w.orgs[o as usize].anchor;
        assert!(
            a.x > barrier_east_x,
            "chokepoint deadlock! org {o} stuck on west side at {a:?} after {ticks} ticks (order={:?})",
            w.orgs[o as usize].order
        );
        // Every individual member must also clear the chokepoint.
        for &m in &w.orgs[o as usize].members {
            let mp = w.actors[m as usize].pos.truncate();
            assert!(
                mp.x > barrier_east_x - 2.0,
                "chokepoint straggler! member {m} of org {o} stuck at {mp:?} (anchor={a:?})"
            );
        }
    }
}

/// 3. 6 separated regiments steering around large multi-tile buildings
/// (including a 10x22m city block and staggered 6x6 barracks) without getting
/// wedged or penetrating building footprints.
#[test]
fn six_regiments_steer_around_buildings_without_penetration_or_wedging() {
    let (data, ids) = build_test_data();
    let map = make_map(100, 90, 2.0);
    let mut w = make_world(data, map);

    // Place a 10x22m city block and two 6x6 barracks staggered across the direct path.
    let buildings = [
        (ids.cityblock_10x22, Vec2::new(96.0, 90.0), Vec2::new(5.0, 11.0)),
        (ids.building_6x6, Vec2::new(76.0, 66.0), Vec2::new(3.0, 3.0)),
        (ids.building_6x6, Vec2::new(118.0, 114.0), Vec2::new(3.0, 3.0)),
    ];
    for &(bdef, bpos, _) in &buildings {
        w.spawn_actor(bdef, Some(1), bpos.extend(0.0), -std::f32::consts::FRAC_PI_2);
    }

    let starts = [
        Vec2::new(34.0, 62.0), Vec2::new(34.0, 86.0), Vec2::new(34.0, 110.0),
        Vec2::new(52.0, 62.0), Vec2::new(52.0, 86.0), Vec2::new(52.0, 110.0),
    ];
    let orgs: Vec<OrgId> = starts.iter().map(|&p| spawn_reg(&mut w, ids.reg_infantry, 0, p, 0.0)).collect();
    w.step(Vec::new());

    let units: Vec<Unit> = orgs.iter().map(|&o| Unit::Org(o)).collect();
    let goal = Vec2::new(156.0, 90.0);
    w.apply(Command::Move { kingdom: 0, units, to: goal, attack_move: false });

    let mut deep_penetrations = 0usize;
    let ticks = step_world_until(&mut w, 2000, |w| {
        for &o in &orgs {
            for &m in &w.orgs[o as usize].members {
                let p = w.actors[m as usize].pos.truncate();
                for &(_, bpos, half) in &buildings {
                    let dx = (p.x - bpos.x).abs();
                    let dy = (p.y - bpos.y).abs();
                    // Allow small numerical margin on edge contact, forbid interior penetration.
                    if dx < half.x - 0.35 && dy < half.y - 0.35 {
                        deep_penetrations += 1;
                    }
                }
            }
        }
        orgs.iter().all(|&o| org_settled(w, o))
    });

    assert_eq!(deep_penetrations, 0, "members penetrated inside building footprints!");
    for &o in &orgs {
        let a = w.orgs[o as usize].anchor;
        assert!(
            org_settled(&w, o) && a.x > 125.0,
            "org {o} failed to route around buildings after {ticks} ticks: anchor={a:?} order={:?}",
            w.orgs[o as usize].order
        );
    }
}

/// 4. Verify formation spacing & geometry across Line, Column, Wedge, Skirmish,
/// and Defend formations (plus Column speed bonus).
#[test]
fn formation_spacing_line_column_wedge_skirmish_defend() {
    let (data, ids) = build_test_data();
    let map = make_map(96, 96, 2.0);
    let mut w = make_world(data, map);

    let o = spawn_reg(&mut w, ids.reg_infantry, 0, Vec2::new(60.0, 60.0), 0.0);
    w.step(Vec::new());

    // Helper: compute local-frame (right, forward) extents of members relative to org anchor & heading.
    let extents = |w: &World, o: OrgId| -> (f32, f32) {
        let org = &w.orgs[o as usize];
        let fwd = facing_vector(org.heading);
        let (mut min_r, mut max_r) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut min_f, mut max_f) = (f32::INFINITY, f32::NEG_INFINITY);
        for &m in &org.members {
            let d = w.actors[m as usize].pos.truncate() - org.anchor;
            let local = crate::formation::unrotate_offset(d, fwd);
            min_r = min_r.min(local.x);
            max_r = max_r.max(local.x);
            min_f = min_f.min(local.y);
            max_f = max_f.max(local.y);
        }
        (max_r - min_r, max_f - min_f)
    };

    // Switch to Line and march east so members assume exact Line slots.
    w.apply(Command::SetFormation { kingdom: 0, orgs: vec![o], formation: FORM_LINE });
    w.apply(Command::Move { kingdom: 0, units: vec![Unit::Org(o)], to: Vec2::new(90.0, 60.0), attack_move: false });
    step_world_until(&mut w, 400, |w| org_settled(w, o));
    let (line_w, line_d) = extents(&w, o);
    assert!(line_w > 12.0 && line_w > line_d * 3.0, "Line formation should be wide & shallow: width={line_w:.2} depth={line_d:.2}");

    // Switch to Column (+20% speed modifier!) and march east.
    let base_speed = actor_max_speed(&w, w.orgs[o as usize].members[0]);
    w.apply(Command::SetFormation { kingdom: 0, orgs: vec![o], formation: FORM_COLUMN });
    let col_speed = actor_max_speed(&w, w.orgs[o as usize].members[0]);
    assert!(col_speed > base_speed * 1.15, "Column speed bonus missing: base={base_speed:.2} col={col_speed:.2}");
    w.apply(Command::Move { kingdom: 0, units: vec![Unit::Org(o)], to: Vec2::new(124.0, 60.0), attack_move: false });
    step_world_until(&mut w, 400, |w| org_settled(w, o));
    let (col_w, col_d) = extents(&w, o);
    assert!(col_d > 9.0 && col_d > col_w * 2.5, "Column formation should be deep & narrow: width={col_w:.2} depth={col_d:.2}");

    // Switch to Wedge and march north.
    w.apply(Command::SetFormation { kingdom: 0, orgs: vec![o], formation: FORM_WEDGE });
    w.apply(Command::Move { kingdom: 0, units: vec![Unit::Org(o)], to: Vec2::new(124.0, 100.0), attack_move: false });
    step_world_until(&mut w, 400, |w| org_settled(w, o));
    let (wedge_w, wedge_d) = extents(&w, o);
    assert!(wedge_w > 8.0 && wedge_d > 4.0, "Wedge formation should form chevron: width={wedge_w:.2} depth={wedge_d:.2}");
    // Verify leader (slot 8) is at the front apex of the Wedge.
    let org = &w.orgs[o as usize];
    let fwd = facing_vector(org.heading);
    let leader_fwd = crate::formation::unrotate_offset(w.actors[org.members[8] as usize].pos.truncate() - org.anchor, fwd).y;
    let followers_behind = org.members[..8]
        .iter()
        .filter(|&&m| crate::formation::unrotate_offset(w.actors[m as usize].pos.truncate() - org.anchor, fwd).y < leader_fwd - 0.5)
        .count();
    assert!(followers_behind >= 6, "Wedge followers should trail behind leader apex (behind={followers_behind}/8)");

    // Switch to Skirmish (herding=true) and march west.
    w.apply(Command::SetFormation { kingdom: 0, orgs: vec![o], formation: FORM_SKIRMISH });
    w.apply(Command::Move { kingdom: 0, units: vec![Unit::Org(o)], to: Vec2::new(84.0, 100.0), attack_move: false });
    step_world_until(&mut w, 450, |w| org_settled(w, o));
    assert!(org_settled(&w, o), "Skirmish formation failed to settle");

    // Switch back to Defend and march south.
    w.apply(Command::SetFormation { kingdom: 0, orgs: vec![o], formation: FORM_DEFEND });
    w.apply(Command::Move { kingdom: 0, units: vec![Unit::Org(o)], to: Vec2::new(84.0, 68.0), attack_move: false });
    step_world_until(&mut w, 450, |w| org_settled(w, o));
    let (def_w, def_d) = extents(&w, o);
    assert!(def_w > 4.0 && def_d > 4.0 && (def_w - def_d).abs() < 4.0, "Defend formation should be balanced box: width={def_w:.2} depth={def_d:.2}");
}

/// 5. Opposing/crossing streams of 6 regiments (3 marching east, 3 marching
/// west head-on, plus idle friendly regiments as static unit obstacles) pass
/// and steer cleanly without deadlocking.
#[test]
fn opposing_and_crossing_regiment_streams_avoid_collision_deadlock() {
    let (data, ids) = build_test_data();
    let map = make_map(100, 80, 2.0);
    let mut w = make_world(data, map);

    // 3 regiments on west marching east, 3 allied regiments on east marching west head-on.
    let west: Vec<OrgId> = [56.0, 80.0, 104.0]
        .into_iter()
        .map(|y| spawn_reg(&mut w, ids.reg_infantry, 0, Vec2::new(36.0, y), 0.0))
        .collect();
    let east: Vec<OrgId> = [56.0, 80.0, 104.0]
        .into_iter()
        .map(|y| spawn_reg(&mut w, ids.reg_infantry, 2, Vec2::new(156.0, y), std::f32::consts::PI))
        .collect();
    // 2 idle stationary regiments right in the middle lane (kingdom 0, idle -> solid obstacles!).
    let _idle_a = spawn_reg(&mut w, ids.reg_tank, 0, Vec2::new(96.0, 72.0), 0.0);
    let _idle_b = spawn_reg(&mut w, ids.reg_tank, 0, Vec2::new(96.0, 92.0), 0.0);
    w.step(Vec::new());

    w.apply(Command::Move {
        kingdom: 0,
        units: west.iter().map(|&o| Unit::Org(o)).collect(),
        to: Vec2::new(156.0, 80.0),
        attack_move: false,
    });
    w.apply(Command::Move {
        kingdom: 2,
        units: east.iter().map(|&o| Unit::Org(o)).collect(),
        to: Vec2::new(36.0, 80.0),
        attack_move: false,
    });

    let ticks = step_world_until(&mut w, 2000, |w| {
        west.iter().chain(&east).all(|&o| org_settled(w, o))
    });

    for &o in &west {
        let a = w.orgs[o as usize].anchor;
        assert!(org_settled(&w, o) && a.x > 125.0, "west org {o} deadlocked at {a:?} after {ticks} ticks");
    }
    for &o in &east {
        let a = w.orgs[o as usize].anchor;
        assert!(org_settled(&w, o) && a.x < 65.0, "east org {o} deadlocked at {a:?} after {ticks} ticks");
    }
}

/// 6. Terrain speed penalties through forest (speed_limit + TRAILBLAZING bypass),
/// water (land detours via ford; water mover crosses water & stays off land),
/// and sloped elevation heightfield (pos.z follows hill height + steep slope speed cap).
#[test]
fn terrain_speed_penalties_forest_water_and_slopes() {
    let (data, ids) = build_test_data();
    let mut map = make_map(96, 80, 2.0);
    // Strip 1 (y=12..22): open road (uncapped).
    // Strip 2 (y=28..38): dense forest (speed_limit = 1.1 m/s).
    for y in 28..38 {
        for x in 10..80 {
            map.speed_limit[(y * map.width + x) as usize] = 1.1;
        }
    }
    // Strip 3 (y=44..54): sloped hill rising 0m -> 10m -> 0m with slope speed_limit = 1.3 m/s.
    for vy in 44..=55 {
        for vx in 1..=96 {
            let dist_from_crest = (vx as f32 - 48.0).abs();
            let h = (10.0 - dist_from_crest * 0.4).max(0.0);
            map.heights[(vy * (map.width + 1) + vx) as usize] = h;
        }
    }
    for y in 44..54 {
        for x in 24..72 {
            map.speed_limit[(y * map.width + x) as usize] = 1.3;
        }
    }
    // Strip 4 (y=60..76): river channel running east-west (NOT_LAND_PASSABLE),
    // everything outside Strip 4 is NOT_WATER_PASSABLE.
    for y in 1..79 {
        for x in 1..95 {
            if (60..76).contains(&y) {
                map.flags[(y * map.width + x) as usize] |= NOT_LAND_PASSABLE;
            } else {
                map.flags[(y * map.width + x) as usize] |= NOT_WATER_PASSABLE;
            }
        }
    }

    let mut w = make_world(data, map);
    let open_org = spawn_reg(&mut w, ids.reg_infantry, 0, Vec2::new(26.0, 34.0), 0.0);
    let forest_org = spawn_reg(&mut w, ids.reg_infantry, 0, Vec2::new(26.0, 66.0), 0.0);
    let recon_org = spawn_reg(&mut w, ids.reg_recon, 0, Vec2::new(26.0, 70.0), 0.0);
    let slope_org = spawn_reg(&mut w, ids.reg_infantry, 0, Vec2::new(26.0, 98.0), 0.0);
    let boat = w.spawn_actor(ids.boat, Some(0), Vec3::new(26.0, 136.0, 0.0), 0.0);
    w.step(Vec::new());

    w.apply(Command::Move { kingdom: 0, units: vec![Unit::Org(open_org)], to: Vec2::new(146.0, 34.0), attack_move: false });
    w.apply(Command::Move { kingdom: 0, units: vec![Unit::Org(forest_org)], to: Vec2::new(146.0, 66.0), attack_move: false });
    w.apply(Command::Move { kingdom: 0, units: vec![Unit::Org(recon_org)], to: Vec2::new(146.0, 70.0), attack_move: false });
    w.apply(Command::Move { kingdom: 0, units: vec![Unit::Org(slope_org)], to: Vec2::new(146.0, 98.0), attack_move: false });
    w.apply(Command::Move { kingdom: 0, units: vec![Unit::Actor(boat)], to: Vec2::new(146.0, 136.0), attack_move: false });

    let mut open_tick = None;
    let mut forest_tick = None;
    let mut recon_tick = None;
    let mut slope_tick = None;
    let mut peak_z = 0.0f32;
    let mut boat_entered_land = false;

    for t in 1..=2200u32 {
        w.step(Vec::new());
        if open_tick.is_none() && w.orgs[open_org as usize].anchor.x >= 140.0 {
            open_tick = Some(t);
        }
        if forest_tick.is_none() && w.orgs[forest_org as usize].anchor.x >= 140.0 {
            forest_tick = Some(t);
        }
        if recon_tick.is_none() && w.orgs[recon_org as usize].anchor.x >= 140.0 {
            recon_tick = Some(t);
        }
        if slope_tick.is_none() && w.orgs[slope_org as usize].anchor.x >= 140.0 {
            slope_tick = Some(t);
        }
        for &m in &w.orgs[slope_org as usize].members {
            peak_z = peak_z.max(w.actors[m as usize].pos.z);
        }
        let bp = w.actors[boat as usize].pos.truncate();
        if let Some((cx, cy)) = w.map.cell_of(bp) {
            if w.map.flags[(cy * w.map.width + cx) as usize] & NOT_WATER_PASSABLE != 0 {
                boat_entered_land = true;
            }
        }
        if open_tick.is_some() && forest_tick.is_some() && recon_tick.is_some() && slope_tick.is_some() && w.actors[boat as usize].pos.x >= 140.0 {
            break;
        }
    }

    let (ot, ft, rt, st) = (
        open_tick.expect("open regiment should arrive"),
        forest_tick.expect("forest regiment should arrive"),
        recon_tick.expect("trailblazing recon should arrive"),
        slope_tick.expect("slope regiment should arrive"),
    );
    assert!(ft > ot + ot / 2, "forest speed cap must noticeably slow infantry: open={ot} forest={ft}");
    assert!(rt < ft - ot / 3, "TRAILBLAZING recon should bypass forest speed cap: recon={rt} forest={ft} open={ot}");
    assert!(st > ot + ot / 4, "steep slope speed cap must noticeably slow infantry: open={ot} slope={st}");
    assert!(peak_z > 8.5, "units climbing 10m hill must follow heightfield Z: peak_z={peak_z:.2}");
    assert!(!boat_entered_land, "water unit left water channel onto land!");
    assert!(w.actors[boat as usize].pos.x >= 140.0, "boat failed to cross water channel: {:?}", w.actors[boat as usize].pos);
}

/// 7. Regression probe for Attack orders against a deployed enemy HQ regiment
/// behind a 10x22m city block (mirroring allies08_market_garden geometry).
#[test]
fn six_regiments_attack_deployed_hq_behind_city_block() {
    let (data, ids) = build_test_data();
    let map = make_map(160, 260, 2.0);
    let mut w = make_world(data, map);

    // Place a 10x22 city block directly between attackers and target HQ.
    w.spawn_actor(ids.cityblock_10x22, Some(1), Vec3::new(168.0, 213.0, 0.0), -std::f32::consts::FRAC_PI_2);
    // Deployed enemy HQ regiment behind the city block.
    let hq_org = spawn_reg(&mut w, ids.reg_hq, 1, Vec2::new(169.0, 236.0), -std::f32::consts::FRAC_PI_2);
    let hq_actor = w.orgs[hq_org as usize].members[0];

    // 6 friendly infantry regiments well south of the city block (dist ~54 m, outside 22 m rifle range),
    // forcing them to navigate around the 10x22 city block to reach firing range of the HQ.
    let starts = [
        Vec2::new(160.0, 178.0), Vec2::new(168.0, 178.0), Vec2::new(176.0, 178.0),
        Vec2::new(160.0, 188.0), Vec2::new(168.0, 188.0), Vec2::new(176.0, 188.0),
    ];
    let orgs: Vec<OrgId> = starts.iter().map(|&p| spawn_reg(&mut w, ids.reg_infantry, 0, p, 0.0)).collect();
    w.step(Vec::new());

    w.apply(Command::Attack {
        kingdom: 0,
        units: orgs.iter().map(|&o| Unit::Org(o)).collect(),
        target: hq_actor,
    });

    let ticks = step_world_until(&mut w, 1200, |w| !w.actors[hq_actor as usize].alive);
    let damaged_or_dead = !w.actors[hq_actor as usize].alive || w.actors[hq_actor as usize].health < 500.0;
    let advanced_past_start = orgs.iter().filter(|&&o| w.orgs[o as usize].anchor.y > 205.0).count();
    assert!(
        damaged_or_dead && advanced_past_start >= 4,
        "regiments failed to flank city block and engage HQ after {ticks} ticks: hq_alive={} hq_hp={:.1} advanced={advanced_past_start}/6 orders={:?} anchors={:?}",
        w.actors[hq_actor as usize].alive,
        w.actors[hq_actor as usize].health,
        orgs.iter().map(|&o| w.orgs[o as usize].order.clone()).collect::<Vec<_>>(),
        orgs.iter().map(|&o| w.orgs[o as usize].anchor).collect::<Vec<_>>(),
    );
}
