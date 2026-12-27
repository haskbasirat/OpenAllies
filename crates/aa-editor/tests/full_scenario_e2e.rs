//! End-to-end Scenario Editor integration test:
//! Authors a complete custom scenario modifying ALL layers (terrain variations,
//! height sculpting, water level & depth, cloned + named actors, repositioned
//! start location, SUN lighting preset, named GArea, triggers + variables +
//! MAPSTRINGS), validates it cleanly, saves to `.RMP` via `save_as`, reloads
//! into a playable `aa_play::World` with attached triggers, steps live ticks,
//! and verifies symmetric Undo back to the exact original map bytes.

use aa_editor::{
    height::{BrushShape, HeightBrush, HeightTool, WaterDepthBrush, WaterDepthTool},
    scenario::SunPreset,
    terrain::{Document, VariationInfo, save_as},
    triggers::{ComparisonOp, ElementSection, TypedParamValue},
};
use aa_play::{Controller, GameData, GameMap, PlayerSetup, SkirmishSetup, World};
use std::{fs, path::PathBuf, sync::Arc};

fn game_root() -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("AA_GAME_ROOT") {
        let p = PathBuf::from(root);
        if p.join("reconstruction/assets/original/Data/Maps").is_dir() {
            return Some(p);
        }
    }
    let fallback = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    fallback
        .join("reconstruction/assets/original/Data/Maps")
        .is_dir()
        .then_some(fallback)
}

#[test]
fn authored_scenario_full_layers_save_rmp_and_play_cleanly_in_aa_play() {
    let Some(root) = game_root() else {
        eprintln!("skipping full_scenario_e2e: AA_GAME_ROOT not present");
        return;
    };
    let map_path = root.join("reconstruction/assets/original/Data/Maps/(2v2)Berlin.rmp");
    if !map_path.is_file() {
        eprintln!("skipping full_scenario_e2e: (2v2)Berlin.rmp missing");
        return;
    }

    let data = Arc::new(GameData::load(&root).expect("load GameData"));
    let orig_bytes = fs::read(&map_path).expect("read (2v2)Berlin.rmp");
    let orig_map = GameMap::load_file("BerlinOrig", orig_bytes.clone(), &data, None).expect("load orig map");

    let mut doc = Document::open_with(orig_bytes.clone(), |v| match data.terrain.find(v) {
        Some(def) if def.native_type == 1 => VariationInfo::mountain(def.max_slope, def.noise),
        Some(def) if def.native_type == 2 => VariationInfo::water(def.land, def.max_slope, 3.5),
        Some(def) if def.land && !def.water => VariationInfo::land(),
        _ => VariationInfo::impassable(),
    })
    .expect("open Berlin in aa-editor");

    assert!(!doc.header_summary().biome.is_empty());
    assert!(doc.validate().is_valid(), "base map should validate cleanly");

    let (w, h) = doc.dimensions();
    let orig_fp = doc.state_fingerprint();
    let mut undo_stack = Vec::new();

    // 1. Terrain variation painting: pick two distinct editable land variations.
    let (paint_idx, orig_var) = doc
        .cells()
        .iter()
        .copied()
        .enumerate()
        .find(|&(_, v)| doc.editable(v))
        .expect("editable land tile");
    let paint_brush = doc
        .cells()
        .iter()
        .copied()
        .find(|&v| v != orig_var && doc.editable(v))
        .expect("second editable land variation");
    let (ptx, pty) = (paint_idx % w, paint_idx / w);
    let mut d_paint = aa_editor::terrain::EditDelta::default();
    for dy in 0..=2usize {
        for dx in 0..=2usize {
            let x = (ptx + dx).min(w - 1);
            let y = (pty + dy).min(h - 1);
            let i = y * w + x;
            if let Some(prev) = doc.paint(i, paint_brush) {
                d_paint.tiles.push((i, prev));
            }
        }
    }
    assert!(!d_paint.is_empty());
    undo_stack.push(d_paint);

    // 2. Height sculpting: raise and smooth a hill on dry land.
    let hill_x = (w / 2).clamp(6, w - 7);
    let hill_y = (h / 2).clamp(6, h - 7);
    let hill_before = doc.tile_ground_height(hill_x, hill_y);
    let raise = HeightBrush {
        tool: HeightTool::Raise,
        shape: BrushShape::Circle,
        radius: 4,
        strength: 1.0,
        slope_falloff: 16.0,
        target_height: hill_before + 4.0,
        protect_water: true,
        max_slope: 0.5,
    };
    let (d_raise, _) = doc.apply_height_brush(hill_x, hill_y, &raise);
    assert!(!d_raise.is_empty());
    undo_stack.push(d_raise);
    let (d_smooth, _) = doc.apply_height_brush(hill_x, hill_y, &HeightBrush { tool: HeightTool::Smooth, ..raise });
    undo_stack.push(d_smooth);
    let hill_after = doc.tile_ground_height(hill_x, hill_y);
    assert!(hill_after > hill_before + 0.05, "hill should rise ({hill_before} -> {hill_after})");

    // 3. Water level + depth sculpting.
    let water_area = doc.water_areas().first().copied().expect("Berlin water body");
    let (d_wlevel, _) = doc.adjust_water_area_level(water_area.area_id, 0.5, 12.0);
    assert!(!d_wlevel.is_empty());
    undo_stack.push(d_wlevel);
    if let Some(w_idx) = doc.tile_areas().iter().position(|&a| a == water_area.area_id) {
        let depth_brush = WaterDepthBrush {
            tool: WaterDepthTool::Deepen,
            shape: BrushShape::Circle,
            radius: 2,
            strength: 0.8,
            target_depth: 3.5,
        };
        let (d_wdepth, _) = doc.apply_water_depth_brush(w_idx % w, w_idx / w, &depth_brush);
        undo_stack.push(d_wdepth);
    }

    // 4. Placed actors/props: clone a static prop onto the sculpted hill, rotate, and assign a trigger name.
    let (tpl_idx, tpl_name) = doc
        .actors()
        .and_then(|a| a.clone_templates().into_iter().next())
        .expect("static prop template");
    let cell = doc.tile_size();
    let prop_wx = (hill_x as f32 + 0.5) * cell;
    let prop_wy = (hill_y as f32 + 0.5) * cell;
    let (cloned_idx, d_clone) = doc.clone_placement(tpl_idx, prop_wx, prop_wy, 0.75).expect("clone prop");
    undo_stack.push(d_clone);
    let d_rename = doc.rename_placement(cloned_idx, "HillBeacon").expect("rename cloned prop");
    assert!(!d_rename.is_empty());
    undo_stack.push(d_rename);
    assert!(doc.named_things().iter().any(|n| n.name == "HillBeacon"));

    // 5. Start location editing: move start location #0 slightly onto adjacent dry land.
    let starts_before = doc.start_locations();
    assert!(starts_before.len() >= 2);
    let (start0_rec, start0_pos) = starts_before[0];
    let target_start_x = start0_pos[0] + cell;
    let target_start_y = start0_pos[1];
    let d_start = doc.move_placement(start0_rec, target_start_x, target_start_y);
    assert!(!d_start.is_empty());
    undo_stack.push(d_start);

    // 6. Scenario lighting: switch SUN chunk to Dusk preset.
    let d_sun = doc.set_sun_preset(SunPreset::Dusk).expect("apply Dusk lighting");
    assert!(!d_sun.is_empty());
    undo_stack.push(d_sun);
    assert_eq!(doc.sun().unwrap().preset_guess(), SunPreset::Dusk);

    // 7. Named Map Area (`GArea`): add circular objective zone registered in UPDATABLES + IDMGR.
    let (area_idx, d_area) = doc
        .add_circle_area("ObjectiveAlpha", prop_wx, prop_wy, 20.0)
        .expect("add circle area");
    undo_stack.push(d_area);
    let area_info = doc
        .areas()
        .into_iter()
        .find(|a| a.placement_index == area_idx)
        .expect("created ObjectiveAlpha");
    assert_eq!(area_info.label, "ObjectiveAlpha");

    // 8. Triggers + MAPSTRINGS + Variables:
    //    Create an active trigger firing after 0.5s game time that sets variable `briefing_done = 1`
    //    and displays a localized banner `"Hold Objective Alpha!"` stored in MAPSTRINGS.
    let (trig_idx, d_trig) = doc.add_trigger("BriefingStart", "Opening scenario briefing");
    undo_stack.push(d_trig);
    let (_, d_cond) = doc
        .add_timer_condition(trig_idx, ComparisonOp::GreaterOrEqual, 0.5)
        .expect("add timer condition");
    undo_stack.push(d_cond);
    let (act_idx, d_act) = doc
        .add_trigger_element(trig_idx, ElementSection::Actions, 36) // display_banner
        .expect("add display_banner action");
    undo_stack.push(d_act);
    let (banner_key, d_str) = doc
        .set_trigger_localized_text(trig_idx, ElementSection::Actions, act_idx, 0, "Hold Objective Alpha!")
        .expect("set banner text");
    undo_stack.push(d_str);
    let d_var = doc.set_trigger_variable("briefing_done", 0.0).expect("add variable");
    undo_stack.push(d_var);
    // Also add an area-referencing trigger to prove GArea GTID validation passes cleanly.
    let (area_trig, d_atrig) = doc.add_trigger("ZoneWatch", "Watch ObjectiveAlpha");
    undo_stack.push(d_atrig);
    let (ev_idx, d_aev) = doc
        .add_trigger_element(area_trig, ElementSection::Events, 5) // actor enters area
        .expect("add area event");
    undo_stack.push(d_aev);
    let d_aparam = doc
        .set_trigger_parameter(area_trig, ElementSection::Events, ev_idx, 1, &TypedParamValue::Area(area_info.serialized_id))
        .expect("bind area GTID");
    undo_stack.push(d_aparam);
    let (_, d_aact) = doc
        .add_trigger_element(area_trig, ElementSection::Actions, 36)
        .expect("add action");
    undo_stack.push(d_aact);

    // 9. Validation must pass with ZERO errors!
    let report = doc.validate();
    assert!(report.is_valid(), "unexpected validation errors: {:?}", report.issues);

    // 10. Encode and save to a real `.RMP` file via `save_as`.
    let saved_bytes = doc.encode().expect("encode authored .RMP");
    let out_dir = std::env::temp_dir().join(format!(
        "aa-editor-e2e-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    save_as(&out_dir, "E2E_Authored_Berlin", &saved_bytes).expect("save_as .RMP");
    let disk_bytes = fs::read(out_dir.join("E2E_Authored_Berlin.RMP")).expect("read saved .RMP");
    assert_eq!(disk_bytes, saved_bytes);

    // 11. Reload into aa-editor and verify every authored artifact persisted.
    let reopened = Document::open(disk_bytes.clone(), |_| true).expect("reopen saved .RMP");
    assert_eq!(reopened.sun().unwrap().preset_guess(), SunPreset::Dusk);
    assert!(reopened.areas().iter().any(|a| a.label == "ObjectiveAlpha"));
    assert!(reopened.named_things().iter().any(|n| n.name == "HillBeacon"));
    assert_eq!(reopened.triggers().map_strings().get(&banner_key), Some("Hold Objective Alpha!"));
    assert!(reopened.triggers().triggers().iter().any(|t| t.name() == "BriefingStart"));

    // 12. Load saved `.RMP` directly into a playable `aa_play::World`, attach triggers, and step!
    let loaded_map = GameMap::load_file("E2E_Authored_Berlin", disk_bytes.clone(), &data, None)
        .expect("aa-play loads authored .RMP");
    assert_eq!(loaded_map.start_locations.len(), orig_map.start_locations.len());
    assert!(
        (loaded_map.start_locations[0].x - target_start_x).abs() < 0.05,
        "repositioned start_loc[0] should persist in aa-play"
    );
    assert!(
        loaded_map.placed.iter().any(|p| p.thing_id.eq_ignore_ascii_case(&tpl_name)
            && (p.position[0] - prop_wx).abs() < 0.1
            && (p.position[1] - prop_wy).abs() < 0.1),
        "cloned prop must exist at sculpted hill in loaded GameMap"
    );
    assert!(
        loaded_map.height_at([prop_wx, prop_wy].into()) > hill_before + 0.05,
        "sculpted hill elevation must persist in aa-play GameMap"
    );

    let setup = SkirmishSetup {
        map_id: "E2E_Authored_Berlin".into(),
        players: vec![
            PlayerSetup {
                name: "Allies".into(),
                nation: "usa".into(),
                team: 0,
                color: [0, 96, 255],
                controller: Controller::Human,
                start: 0,
            },
            PlayerSetup {
                name: "Axis".into(),
                nation: "ger".into(),
                team: 1,
                color: [220, 40, 40],
                controller: Controller::Computer(1),
                start: 1,
            },
        ],
        seed: 7,
        starting_resources: Some(1500.0),
    };
    let mut world = World::new_skirmish(data.clone(), Arc::new(loaded_map), &setup).expect("new_skirmish");
    assert!(
        aa_play::triggers::attach_bytes(&mut world, disk_bytes.clone(), &root),
        "attach authored triggers"
    );
    assert!(
        world.triggers.notes.is_empty(),
        "authored triggers should attach with zero notes: {:?}",
        world.triggers.notes
    );
    assert_eq!(
        aa_play::triggers::map_text(&world, &banner_key).as_deref(),
        Some("Hold Objective Alpha!")
    );
    let (sun_colors, sun_dimmer) = aa_play::triggers::sun(&world).expect("loaded SUN chunk");
    assert!(
        sun_colors[0][0] > 0.8 && sun_colors[0][2] < 0.45 && (sun_dimmer - 0.88).abs() < 0.05,
        "expected Dusk sun lighting in live world, got colors={sun_colors:?} dimmer={sun_dimmer}"
    );
    for _ in 0..48 {
        world.step(vec![]);
    }
    assert_eq!(world.tick, 48);
    assert!(
        world.triggers.notes.is_empty(),
        "authored triggers should tick cleanly with zero notes: {:?}",
        world.triggers.notes
    );
    assert!(
        !aa_play::triggers::notices(&world).is_empty(),
        "BriefingStart timer trigger (>=0.5s) should have fired and emitted a banner notice by tick 48"
    );
    let states = aa_play::triggers::trigger_states(&world);
    assert!(
        states.iter().any(|(_, name, enabled)| name == "BriefingStart" && !enabled),
        "non-repeating BriefingStart trigger should have fired and transitioned to disabled: {states:?}"
    );

    // 13. Symmetric Undo all the way back must restore exact original bytes!
    for mut delta in undo_stack.into_iter().rev() {
        doc.apply_delta(&mut delta);
    }
    assert_eq!(doc.changes(), 0, "full undo must leave 0 changes");
    assert_eq!(doc.state_fingerprint(), orig_fp);
    assert_eq!(doc.encode().expect("re-encode after undo"), orig_bytes);

    let _ = fs::remove_dir_all(&out_dir);
}
