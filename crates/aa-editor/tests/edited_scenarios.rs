use aa_editor::{
    height::{BrushShape, HeightBrush, HeightTool, WaterDepthBrush, WaterDepthTool},
    terrain::{Document, VariationInfo},
};
use aa_play::{Controller, GameData, GameMap, PlayerSetup, SkirmishSetup, World};
use std::{fs, path::PathBuf, sync::Arc};

#[test]
#[ignore = "requires AA_GAME_ROOT with the extracted multiplayer scenarios"]
fn edited_scenarios_can_start_a_live_skirmish() {
    let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap());
    let data = Arc::new(GameData::load(&root).unwrap());
    let dir = root.join("reconstruction/assets/original/Data/Maps");
    let mut tested = 0;
    for item in fs::read_dir(dir).unwrap() {
        let path = item.unwrap().path();
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rmp")) {
            continue;
        }
        let bytes = fs::read(&path).unwrap();
        let map = GameMap::load_file("Source", bytes.clone(), &data, None).unwrap();
        let mut d = Document::open(bytes, |v| {
            data.terrain.find(v).is_some_and(|v| v.native_type == 0 && v.land && !v.water)
        })
        .unwrap();
        let brush = d.cells().iter().copied().find(|&v| d.editable(v)).unwrap();
        let (w, h) = d.dimensions();
        for y in 0..h {
            for x in 0..w {
                if (x * h).abs_diff(y * w) <= 3 * w {
                    d.paint(y * w + x, brush);
                }
            }
        }
        assert!(d.changes() > 0);
        let bytes = d.encode().unwrap();
        let edited = GameMap::load_file("Edited", bytes, &data, None).unwrap();
        assert_eq!(map.start_locations, edited.start_locations);
        assert_eq!(map.flags, edited.flags);
        let name = |m: &GameMap, i: usize| m.variations.get(m.cell_variation[i] as usize).cloned();
        let changed = (0..w * h).filter(|&i| name(&map, i) != name(&edited, i)).count();
        assert!(changed > 0);
        let setup = SkirmishSetup {
            map_id: "Edited".into(),
            players: vec![
                PlayerSetup {
                    name: "A".into(),
                    nation: "rus".into(),
                    team: 0,
                    color: [255, 0, 0],
                    controller: Controller::Human,
                    start: 0,
                },
                PlayerSetup {
                    name: "B".into(),
                    nation: "ger".into(),
                    team: 1,
                    color: [0, 0, 255],
                    controller: Controller::Computer(1),
                    start: 1,
                },
            ],
            seed: 1,
            starting_resources: None,
        };
        let mut world = World::new_skirmish(data.clone(), Arc::new(edited), &setup).unwrap();
        for _ in 0..160 {
            world.step(vec![]);
        }
        assert_eq!(world.tick, 160);
        eprintln!(
            "{}: {} changed tiles, {} starts, {} ticks",
            path.display(),
            changed,
            map.start_locations.len(),
            world.tick
        );
        tested += 1;
    }
    assert!(tested > 0);
}

#[test]
#[ignore = "requires AA_GAME_ROOT with the extracted multiplayer scenarios"]
fn height_water_and_actor_edited_scenarios_start_live_skirmish() {
    let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap());
    let data = Arc::new(GameData::load(&root).unwrap());
    let dir = root.join("reconstruction/assets/original/Data/Maps");
    let mut tested = 0;
    for item in fs::read_dir(dir).unwrap() {
        let path = item.unwrap().path();
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rmp")) {
            continue;
        }
        let bytes = fs::read(&path).unwrap();
        let mut d = Document::open_with(bytes.clone(), |v| match data.terrain.find(v) {
            Some(def) if def.native_type == 1 => VariationInfo::mountain(def.max_slope, def.noise),
            Some(def) if def.native_type == 2 => VariationInfo::water(def.land, def.max_slope, 3.5),
            Some(def) if def.land && !def.water => VariationInfo::land(),
            _ => VariationInfo::impassable(),
        })
        .unwrap();
        let (w, h) = d.dimensions();
        let orig_fp = d.state_fingerprint();

        // 1. Raise a hill near the map centre and smooth it.
        let raise = HeightBrush {
            tool: HeightTool::Raise,
            shape: BrushShape::Circle,
            radius: 4,
            strength: 0.9,
            slope_falloff: 16.0,
            target_height: 5.0,
            protect_water: true,
            max_slope: 0.5,
        };
        let (mut d_raise, _) = d.apply_height_brush(w / 2, h / 2, &raise);
        let smooth = HeightBrush {
            tool: HeightTool::Smooth,
            ..raise
        };
        let (mut d_smooth, _) = d.apply_height_brush(w / 2, h / 2, &smooth);

        // 2. Adjust water level and waterbed depth on the first water area if present.
        let mut d_water = Default::default();
        let mut d_depth = Default::default();
        if let Some(area) = d.water_areas().first().copied() {
            let (dw, _) = d.adjust_water_area_level(area.area_id, 0.5, 12.0);
            d_water = dw;
            if let Some(w_idx) = d.tile_areas().iter().position(|&a| a == area.area_id) {
                let depth_brush = WaterDepthBrush {
                    tool: WaterDepthTool::Deepen,
                    shape: BrushShape::Circle,
                    radius: 2,
                    strength: 0.8,
                    target_depth: 3.5,
                };
                let (dd, _) = d.apply_water_depth_brush(w_idx % w, w_idx / w, &depth_brush);
                d_depth = dd;
            }
        }

        // 3. Clone a static prop if present.
        let mut d_clone = Default::default();
        if let Some((tpl, _)) = d.actors().and_then(|a| a.clone_templates().into_iter().next()) {
            let (_, dc) = d
                .clone_placement(tpl, (w as f32) * 0.5, (h as f32) * 0.5, 0.0)
                .unwrap();
            d_clone = dc;
        }

        assert!(d.changes() > 0);
        let edited_bytes = d.encode().unwrap();

        // Verify undo restores exact 0 changes & original fingerprint.
        d.apply_delta(&mut d_clone);
        d.apply_delta(&mut d_depth);
        d.apply_delta(&mut d_water);
        d.apply_delta(&mut d_smooth);
        d.apply_delta(&mut d_raise);
        assert_eq!(d.changes(), 0);
        assert_eq!(d.state_fingerprint(), orig_fp);

        // Reload the edited .RMP into aa-play and step a real skirmish!
        let map = GameMap::load_file("EditedHeightWater", edited_bytes, &data, None).unwrap();
        assert!(map.start_locations.len() >= 2);
        let setup = SkirmishSetup {
            map_id: "EditedHeightWater".into(),
            players: vec![
                PlayerSetup {
                    name: "A".into(),
                    nation: "rus".into(),
                    team: 0,
                    color: [255, 0, 0],
                    controller: Controller::Human,
                    start: 0,
                },
                PlayerSetup {
                    name: "B".into(),
                    nation: "ger".into(),
                    team: 1,
                    color: [0, 0, 255],
                    controller: Controller::Computer(1),
                    start: 1,
                },
            ],
            seed: 1,
            starting_resources: None,
        };
        let mut world = World::new_skirmish(data.clone(), Arc::new(map), &setup).unwrap();
        for _ in 0..160 {
            world.step(vec![]);
        }
        assert_eq!(world.tick, 160);
        tested += 1;
    }
    assert!(tested > 0);
}
