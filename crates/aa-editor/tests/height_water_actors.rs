use aa_editor::{
    height::{BrushShape, HeightBrush, HeightLayer, HeightTool, SHARED_WATER_AREA, WaterDepthBrush, WaterDepthTool},
    map_file::{ChunkSource, write_map},
    terrain::{Document, EditDelta, VariationInfo},
};

fn push_utf16(out: &mut Vec<u8>, s: &str) {
    let units: Vec<u16> = s.encode_utf16().collect();
    out.extend_from_slice(&(units.len() as u16).to_le_bytes());
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
}

fn encode_world_rules(out: &mut Vec<u8>) {
    out.extend_from_slice(&4u32.to_le_bytes()); // version
    out.extend_from_slice(&0u32.to_le_bytes()); // mode = playable
    push_utf16(out, "skirmish");
    out.extend_from_slice(&0u32.to_le_bytes()); // 0 rules
}

fn encode_world_parameters(out: &mut Vec<u8>) {
    out.extend_from_slice(&13u32.to_le_bytes()); // version
    out.extend_from_slice(&0u32.to_le_bytes()); // 0 teams
    out.extend_from_slice(&0u32.to_le_bytes()); // 0 kingdoms
}

fn build_map_header(width_m: f32, height_m: f32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&7u32.to_le_bytes()); // MapHeader version 7
    encode_world_rules(&mut out);
    encode_world_parameters(&mut out);
    out.extend_from_slice(&0u32.to_le_bytes()); // word_0c
    out.extend_from_slice(&0u32.to_le_bytes()); // word_10
    push_utf16(&mut out, "test_name");
    push_utf16(&mut out, "test_desc");
    out.extend_from_slice(&width_m.to_bits().to_le_bytes());
    out.extend_from_slice(&height_m.to_bits().to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // word_50
    out.extend_from_slice(&0u32.to_le_bytes()); // word_54
    push_utf16(&mut out, ""); // string_58
    push_utf16(&mut out, ""); // string_5c
    push_utf16(&mut out, ""); // string_60
    out.push(0); // byte_64
    push_utf16(&mut out, ""); // string_38
    push_utf16(&mut out, ""); // string_3c
    out.extend_from_slice(&0u32.to_le_bytes()); // word_40 (v7)
    out.extend_from_slice(&0u32.to_le_bytes()); // word_18
    out.extend_from_slice(&0u32.to_le_bytes()); // word_1c
    out.push(0); // end of header entries sentinel
    // Creator: KKC_WorldCreator v3
    push_utf16(&mut out, "KKC_WorldCreator");
    out.extend_from_slice(&3u32.to_le_bytes());
    encode_world_rules(&mut out);
    encode_world_parameters(&mut out);
    out.extend_from_slice(&width_m.to_bits().to_le_bytes());
    out.extend_from_slice(&height_m.to_bits().to_le_bytes());
    push_utf16(&mut out, "temperate_grassland");
    push_utf16(&mut out, "weather_clear");
    out.extend_from_slice(&12345u32.to_le_bytes()); // rng_seed
    out
}

fn build_terrain_chunk(
    w: usize,
    h: usize,
    palette: &[&str],
    tiles: &[(u16, u8)],
    aux_tail: &[u8],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&7u32.to_le_bytes()); // v7
    out.extend_from_slice(&1u32.to_le_bytes()); // resolution_bits = 1 (2m tiles)
    push_utf16(&mut out, "temperate_grassland");
    out.extend_from_slice(&(palette.len() as u32).to_le_bytes());
    for name in palette {
        push_utf16(&mut out, name);
    }
    out.extend_from_slice(&((w * h) as u32).to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes()); // stride = 8
    for &(var, area) in tiles {
        let mut rec = [0u8; 8];
        rec[0..2].copy_from_slice(&var.to_le_bytes());
        rec[4] = area;
        out.extend_from_slice(&rec);
    }
    out.extend_from_slice(aux_tail);
    out
}

fn build_height_chunk(
    min_h: f32,
    max_h: f32,
    default_h: f32,
    heights: &[f32],
    flags: &[u8],
    trailing: &[u8],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&1u32.to_le_bytes()); // version 1
    out.extend_from_slice(&min_h.to_bits().to_le_bytes());
    out.extend_from_slice(&max_h.to_bits().to_le_bytes());
    out.extend_from_slice(&default_h.to_bits().to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes()); // shift 1 (2m)
    out.extend_from_slice(&(heights.len() as u32).to_le_bytes());
    for &h in heights {
        out.extend_from_slice(&h.to_bits().to_le_bytes());
    }
    out.extend_from_slice(flags);
    out.extend_from_slice(trailing);
    out
}

fn build_object_record(
    thing_id: &str,
    class_code: u32,
    serialized_id: u32,
    pos: [f32; 3],
    facing: [f32; 3],
    owner_handle: Option<u32>,
) -> Vec<u8> {
    let mut r = Vec::new();
    push_utf16(&mut r, thing_id);
    r.extend_from_slice(&class_code.to_le_bytes());
    r.extend_from_slice(&serialized_id.to_le_bytes());
    // ThingState v2
    r.extend_from_slice(&2u32.to_le_bytes());
    push_utf16(&mut r, ""); // name
    r.extend_from_slice(&0u32.to_le_bytes()); // word_1c
    for v in pos {
        r.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    for v in facing {
        r.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    r.extend_from_slice(&0u32.to_le_bytes()); // serialized_flags
    // ObjectState v5
    r.extend_from_slice(&5u32.to_le_bytes());
    r.extend_from_slice(&1.0f32.to_bits().to_le_bytes()); // scale
    r.extend_from_slice(&(-1i32 as u32).to_le_bytes()); // variant
    r.extend_from_slice(&0u32.to_le_bytes()); // associated
    r.extend_from_slice(&0u16.to_le_bytes()); // legacy_word
    r.extend_from_slice(&0u32.to_le_bytes()); // nested_count
    if class_code == 3 {
        // ActorPrefix v14
        r.extend_from_slice(&14u32.to_le_bytes());
        r.extend_from_slice(&owner_handle.unwrap_or(0).to_le_bytes());
        r.extend_from_slice(&0u32.to_le_bytes()); // state_low
        r.extend_from_slice(&0u32.to_le_bytes()); // state_high
    }
    r
}

fn build_synthetic_rmp() -> Vec<u8> {
    // 24x24 tiles (48m x 48m), 25x25 height vertices.
    // Palette: 0 grass, 1 dirt, 2 river (water), 3 mountain.
    // Water pond (area 1) at tiles x in 14..20, y in 14..20.
    // Second water pond (area 2) at tiles x in 14..20, y in 3..7.
    let (w, h) = (24usize, 24usize);
    let (vw, vh) = (w + 1, h + 1);
    let palette = [
        "temperate_grass01",
        "temperate_dirt01",
        "temperate_river01",
        "temperate_mountain01",
    ];
    let mut tiles = vec![(0u16, 0u8); w * h];
    let mut base_heights = vec![2.0f32; vw * vh];
    let mut base_flags = vec![0u8; vw * vh];
    let mut overlay_heights = vec![0.0f32; vw * vh];

    for y in 14..20 {
        for x in 14..20 {
            tiles[y * w + x] = (2, 1);
        }
    }
    for y in 3..7 {
        for x in 14..20 {
            tiles[y * w + x] = (2, 2);
        }
    }
    for vy in 0..vh {
        for vx in 0..vw {
            let mut flag = 0u8;
            for oy in [-1i32, 0] {
                for ox in [-1i32, 0] {
                    let tx = vx as i32 + ox;
                    let ty = vy as i32 + oy;
                    if tx >= 0 && ty >= 0 && (tx as usize) < w && (ty as usize) < h {
                        let a = tiles[ty as usize * w + tx as usize].1;
                        if a != 0 && flag != a {
                            flag = if flag == 0 { a } else { SHARED_WATER_AREA };
                        }
                    }
                }
            }
            let idx = vy * vw + vx;
            base_flags[idx] = flag;
            if flag == 1 {
                overlay_heights[idx] = -3.0;
            } else if flag == 2 {
                base_heights[idx] = 1.5;
                overlay_heights[idx] = -2.0;
            }
        }
    }

    // Synthetic non-empty aux tail with topology enabled=1 marker bytes so we can
    // verify untouched passability keeps the exact original aux tail while
    // water/land passability edits replace it cleanly.
    let mut aux_tail = vec![0u8; 29];
    aux_tail[4] = 1; // topology enabled byte marker

    let header = build_map_header((w * 2) as f32, (h * 2) as f32);
    let terrain = build_terrain_chunk(w, h, &palette, &tiles, &aux_tail);
    let hm = build_height_chunk(-10.0, 14.0, 2.0, &base_heights, &base_flags, &[]);
    let mm = build_height_chunk(-10.0, 14.0, 0.0, &overlay_heights, &vec![0u8; vw * vh], &[0x01]);

    // Placements: 0 = start_loc (owner 10), 1 = placeholder_corpsunpacked (owner 10),
    // 2 = temperate_rocks (class 2 static prop), 3 = temperate_trees (class 9 doodad).
    let recs = vec![
        build_object_record("start_loc", 3, 1, [12.0, 12.0, 2.0], [0.0, -1.0, 0.0], Some(10)),
        build_object_record(
            "placeholder_corpsunpacked",
            3,
            2,
            [12.0, 12.0, 2.0],
            [0.0, -1.0, 0.0],
            Some(10),
        ),
        build_object_record("temperate_rocks", 2, 3, [10.0, 10.0, 2.25], [1.0, 0.0, 0.0], None),
        build_object_record("temperate_trees", 9, 4, [16.0, 10.0, 2.0], [0.0, 1.0, 0.0], None),
    ];
    let mut dt = Vec::new();
    dt.extend_from_slice(&0u32.to_le_bytes());
    dt.extend_from_slice(&11u32.to_le_bytes());
    let mut dti = Vec::new();
    dti.extend_from_slice(&0u32.to_le_bytes());
    dti.extend_from_slice(&(recs.len() as u32).to_le_bytes());
    for rec in &recs {
        dti.extend_from_slice(&(rec.len() as u32).to_le_bytes());
        dt.extend_from_slice(rec);
    }
    let mut idmgr = Vec::new();
    for w in [0u32, 5, 5, 65_536] {
        idmgr.extend_from_slice(&w.to_le_bytes());
    }
    for _ in 0..5 {
        idmgr.extend_from_slice(&0u16.to_le_bytes());
    }

    write_map(
        "synthetic.rmp",
        &[
            ChunkSource { name: "MAP", compressed: false, payload: &[1, 0, 0, 0] },
            ChunkSource { name: "MAP_HEADER", compressed: true, payload: &header },
            ChunkSource { name: "TERRAIN", compressed: true, payload: &terrain },
            ChunkSource { name: "HEIGHT_MAP", compressed: true, payload: &hm },
            ChunkSource { name: "MOUNTAIN_HEIGHT_MAP", compressed: true, payload: &mm },
            ChunkSource { name: "IDMGR", compressed: true, payload: &idmgr },
            ChunkSource { name: "DYNAMIC_THINGS", compressed: true, payload: &dt },
            ChunkSource { name: "DYNAMIC_THINGS_INDEX", compressed: true, payload: &dti },
        ],
        0,
    )
    .unwrap()
}

fn rules(name: &str) -> VariationInfo {
    if name.contains("river") || name.contains("ocean") {
        VariationInfo::water(false, 0.9, 3.0)
    } else if name.contains("mountain") {
        VariationInfo::mountain(0.85, [0.0, 0.5])
    } else {
        VariationInfo::land()
    }
}

#[test]
fn untouched_document_round_trips_byte_identically() {
    let original = build_synthetic_rmp();
    let doc = Document::open_with(original.clone(), rules).unwrap();
    assert_eq!(doc.changes(), 0);
    assert_eq!(doc.dimensions(), (24, 24));
    assert_eq!(doc.water_areas().len(), 2);
    assert_eq!(doc.start_locations().len(), 1);
    let encoded = doc.encode().unwrap();
    assert_eq!(encoded, original);
}

#[test]
fn height_brushes_raise_lower_plateau_smooth_protect_water_and_undo_cleanly() {
    let original = build_synthetic_rmp();
    let mut doc = Document::open_with(original.clone(), rules).unwrap();
    let fp0 = doc.state_fingerprint();

    // 1. Raise a circle hill at (6, 6).
    let raise_brush = HeightBrush {
        tool: HeightTool::Raise,
        shape: BrushShape::Circle,
        radius: 3,
        strength: 1.0,
        slope_falloff: 12.0,
        target_height: 2.0,
        protect_water: true,
        max_slope: 0.5,
    };
    let mut raise_stroke = EditDelta::default();
    for _ in 0..4 {
        let (d, dirty) = doc.apply_height_brush(6, 6, &raise_brush);
        assert!(dirty.is_some());
        raise_stroke.merge(d);
    }
    let peak = doc.tile_ground_height(6, 6);
    assert!(peak > 4.0, "expected raised hill > 4.0m, got {peak}");

    // Water areas must remain completely untouched because protect_water = true.
    for area in doc.water_areas() {
        if area.area_id == 1 {
            assert!((area.surface_level - 1.5).abs() < 1e-4);
        } else if area.area_id == 2 {
            assert!((area.surface_level - 1.0).abs() < 1e-4);
        }
    }

    // 2. Smooth the peak and verify peak height lowers while stays above base.
    let smooth_brush = HeightBrush {
        tool: HeightTool::Smooth,
        shape: BrushShape::Circle,
        radius: 3,
        strength: 0.8,
        ..raise_brush
    };
    let (mut smooth_delta, _) = doc.apply_height_brush(6, 6, &smooth_brush);
    let after_smooth = doc.tile_ground_height(6, 6);
    assert!(after_smooth < peak && after_smooth > 2.0);

    // 3. Flatten a square plateau at (6, 6) to exact target 5.0m.
    let plateau_brush = HeightBrush {
        tool: HeightTool::Plateau,
        shape: BrushShape::Square,
        radius: 2,
        strength: 1.0,
        target_height: 5.0,
        ..raise_brush
    };
    let (mut plateau_delta, _) = doc.apply_height_brush(6, 6, &plateau_brush);
    let plateau_h = doc.base_height().unwrap().get(6, 6);
    assert!((plateau_h - 5.0).abs() < 1e-4, "plateau center {plateau_h}");

    // 4. Lower below default at (5, 18) and check clamping to min_height (-10m).
    let lower_brush = HeightBrush {
        tool: HeightTool::Lower,
        shape: BrushShape::Circle,
        radius: 2,
        strength: 1.0,
        ..raise_brush
    };
    let mut lower_stroke = EditDelta::default();
    for _ in 0..30 {
        let (d, _) = doc.apply_height_brush(5, 18, &lower_brush);
        lower_stroke.merge(d);
    }
    let min_v = doc.base_height().unwrap().value_range().0;
    assert!(min_v >= -10.0 && min_v < 0.0, "lowered min {min_v}");

    // Verify RMP save & reload keeps exact heights + snaps placed object Z!
    let saved_bytes = doc.encode().unwrap();
    let reloaded = Document::open_with(saved_bytes, rules).unwrap();
    assert_eq!(
        doc.base_height().unwrap().heights(),
        reloaded.base_height().unwrap().heights()
    );
    // Rock at (10.0, 10.0) had ground_offset = 0.25m above original ground (2.0m).
    let rock = &reloaded.actors().unwrap().records()[2];
    let expected_z = reloaded.ground_height_at_world(10.0, 10.0) + 0.25;
    assert!(
        (rock.position()[2] - expected_z).abs() < 1e-4,
        "expected snapped rock z {expected_z}, got {}",
        rock.position()[2]
    );

    // Undo all 4 strokes in reverse -> exact 0 changes & byte-identical RMP!
    assert!(doc.apply_delta(&mut lower_stroke).is_some());
    assert!(doc.apply_delta(&mut plateau_delta).is_some());
    assert!(doc.apply_delta(&mut smooth_delta).is_some());
    assert!(doc.apply_delta(&mut raise_stroke).is_some());
    assert_eq!(doc.changes(), 0);
    assert_eq!(doc.state_fingerprint(), fp0);
    assert_eq!(doc.encode().unwrap(), original);

    // Redo raise stroke -> hill returns identically.
    assert!(doc.apply_delta(&mut raise_stroke).is_some());
    assert!((doc.tile_ground_height(6, 6) - peak).abs() < 1e-5);
}

#[test]
fn water_level_depth_paint_drain_and_undo_round_trip() {
    let original = build_synthetic_rmp();
    let mut doc = Document::open_with(original.clone(), rules).unwrap();

    // 1. Raise water area 1 surface by +1.5m (from 1.5m to 3.0m).
    let (mut level_delta, dirty) = doc.adjust_water_area_level(1, 1.5, 12.0);
    assert!(dirty.is_some());
    let areas = doc.water_areas();
    let a1 = areas.iter().find(|a| a.area_id == 1).unwrap();
    let a2 = areas.iter().find(|a| a.area_id == 2).unwrap();
    assert!((a1.surface_level - 3.0).abs() < 1e-4, "area 1 surface {}", a1.surface_level);
    // Area 2 must stay protected at 1.0m!
    assert!((a2.surface_level - 1.0).abs() < 1e-4, "area 2 surface {}", a2.surface_level);
    // Passability hasn't changed yet!
    assert!(!doc.passability_changed());

    // 2. Deepen waterbed in area 1 via MOUNTAIN_HEIGHT_MAP overlay brush.
    let depth_brush = WaterDepthBrush {
        tool: WaterDepthTool::Deepen,
        shape: BrushShape::Circle,
        radius: 2,
        strength: 1.0,
        target_depth: 4.5,
    };
    let before_ov = doc.overlay_height().unwrap().get(17, 17);
    let (mut depth_delta, dirty) = doc.apply_water_depth_brush(17, 17, &depth_brush);
    assert!(dirty.is_some());
    let after_ov = doc.overlay_height().unwrap().get(17, 17);
    assert!(after_ov < before_ov && after_ov >= -10.0);

    // 3. Paint new water onto dry land at (8, 16) -> allocates area 3 and marks passability changed.
    let (mut paint_delta, dirty) =
        doc.paint_water_brush(8, 16, 2, BrushShape::Circle, 1, 2.5, None);
    assert!(dirty.is_some());
    assert!(doc.passability_changed());
    assert_eq!(doc.tile_water_area(8, 16), 3);
    assert!(doc.tile_water_info(8, 16).unwrap().1 >= 2.0);
    assert_eq!(doc.water_areas().len(), 3);

    // Encode and reload: verify water areas, overlay heights, and disabled topology tail.
    let encoded = doc.encode().unwrap();
    let reloaded = Document::open_with(encoded.clone(), rules).unwrap();
    assert_eq!(reloaded.water_areas().len(), 3);
    assert_eq!(
        reloaded.overlay_height().unwrap().heights(),
        doc.overlay_height().unwrap().heights()
    );
    assert_eq!(reloaded.overlay_height().unwrap().trailing(), &[0x01]);

    // 4. Drain the newly painted water back to grass.
    let (mut drain_delta, _) = doc.drain_water_brush(8, 16, 0, BrushShape::Circle, 1);
    assert_eq!(doc.tile_water_area(8, 16), 0);
    assert_eq!(doc.water_areas().len(), 2);

    // Undo everything -> back to 0 changes & exact original bytes (including aux tail!).
    doc.apply_delta(&mut drain_delta);
    doc.apply_delta(&mut paint_delta);
    doc.apply_delta(&mut depth_delta);
    doc.apply_delta(&mut level_delta);
    assert_eq!(doc.changes(), 0);
    assert!(!doc.passability_changed());
    assert_eq!(doc.encode().unwrap(), original);
}

#[test]
fn actor_move_rotate_clone_delete_and_undo_round_trip() {
    let original = build_synthetic_rmp();
    let mut doc = Document::open_with(original.clone(), rules).unwrap();

    // 1. Moving start_loc (index 0) moves paired placeholder_corpsunpacked (index 1) too.
    let mut move_delta = doc.move_placement(0, 20.0, 22.0);
    assert_eq!(move_delta.placements.len(), 2);
    assert_eq!(doc.actors().unwrap().records()[0].position()[0], 20.0);
    assert_eq!(doc.actors().unwrap().records()[1].position()[0], 20.0);

    // 2. Rotating static prop (index 2).
    let mut rot_delta = doc.rotate_placement(2, std::f32::consts::FRAC_PI_2);
    assert!((doc.actors().unwrap().records()[2].yaw() - std::f32::consts::FRAC_PI_2).abs() < 1e-4);

    // 3. Cloning static prop (index 2 -> new index 4) allocates fresh IDMGR slot.
    let (cloned_idx, mut clone_delta) = doc.clone_placement(2, 18.0, 18.0, 0.5).unwrap();
    assert_eq!(cloned_idx, 4);

    // 4. Protecting start_loc from deletion, while allowing doodad (index 3) deletion.
    assert!(doc.delete_placement(0).is_empty());
    assert!(doc.delete_placement(1).is_empty());
    let mut del_delta = doc.delete_placement(3);
    assert!(!del_delta.is_empty());

    // Save & reload through full RMP verification (including IDMGR generation check).
    let encoded = doc.encode().unwrap();
    let reloaded = Document::open_with(encoded, rules).unwrap();
    assert_eq!(reloaded.actors().unwrap().records().len(), 4); // 4 original - 1 deleted + 1 cloned
    assert_eq!(reloaded.start_locations()[0].1[0], 20.0);

    // Undo all actor edits -> exact original bytes!
    doc.apply_delta(&mut del_delta);
    doc.apply_delta(&mut clone_delta);
    doc.apply_delta(&mut rot_delta);
    doc.apply_delta(&mut move_delta);
    assert_eq!(doc.changes(), 0);
    assert_eq!(doc.encode().unwrap(), original);
}

#[test]
fn add_terrain_noise_is_deterministic_and_undoable() {
    let original = build_synthetic_rmp();
    let mut a = Document::open_with(original.clone(), rules).unwrap();
    let mut b = Document::open_with(original.clone(), rules).unwrap();
    let (mut da, _) = a.add_terrain_noise(42, 0.6);
    let (db, _) = b.add_terrain_noise(42, 0.6);
    assert!(!da.is_empty());
    assert_eq!(da.base_heights.len(), db.base_heights.len());
    assert_eq!(
        a.base_height().unwrap().heights(),
        b.base_height().unwrap().heights()
    );
    a.apply_delta(&mut da);
    assert_eq!(a.changes(), 0);
    assert_eq!(a.encode().unwrap(), original);
}

#[test]
fn height_layer_trailing_bytes_preserved() {
    let raw = build_height_chunk(-10.0, 14.0, 0.0, &[0.0; 9], &[0; 9], &[0xAB, 0xCD]);
    let layer = HeightLayer::decode(&raw, [4.0f32.to_bits(), 4.0f32.to_bits()]).unwrap();
    assert_eq!(layer.dimensions(), (3, 3));
    assert_eq!(layer.trailing(), &[0xAB, 0xCD]);
    assert_eq!(layer.encode(), raw);
}
