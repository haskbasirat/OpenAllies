//! End-to-end verification that trigger-edited and area-edited `.RMP` maps
//! saved by `aa-editor` load cleanly in `aa-play`, register zero trigger load
//! warnings/notes, and execute newly authored triggers (including localized
//! `MAPSTRINGS` banners, timer conditions, and newly created `GArea` regions)
//! live in `aa_play::World`.
use aa_editor::{
    terrain::{Document, VariationInfo},
    triggers::{ComparisonOp, ElementSection, TypedParamValue},
};
use aa_play::{Controller, GameData, GameMap, PlayerSetup, SkirmishSetup, World};
use std::{path::PathBuf, sync::Arc};

fn game_root() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("AA_GAME_ROOT") {
        let root = PathBuf::from(p);
        if root.join("reconstruction/assets/original/Data/Maps").is_dir() {
            return Some(root);
        }
    }
    let fallback = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    if fallback
        .join("reconstruction/assets/original/Data/Maps")
        .is_dir()
    {
        return Some(fallback);
    }
    None
}

#[test]
fn trigger_and_area_edited_rmp_runs_live_in_aa_play() {
    let Some(root) = game_root() else {
        return;
    };
    let berlin_path = root.join("reconstruction/assets/original/Data/Maps/(2v2)Berlin.RMP");
    if !berlin_path.is_file() {
        return;
    }
    let data = Arc::new(GameData::load(&root).expect("GameData::load"));
    let original = std::fs::read(&berlin_path).unwrap();

    let mut doc = Document::open_with(original.clone(), |v| match data.terrain.find(v) {
        Some(def) if def.native_type == 1 => VariationInfo::mountain(def.max_slope, def.noise),
        Some(def) if def.native_type == 2 => VariationInfo::water(def.land, def.max_slope, 3.5),
        Some(def) if def.land && !def.water => VariationInfo::land(),
        _ => VariationInfo::impassable(),
    })
    .unwrap();

    // Untouched Berlin must round-trip byte-for-byte.
    assert_eq!(doc.changes(), 0);
    assert_eq!(doc.encode().unwrap(), original);

    // 1. Add a new trigger that fires immediately on tick 0 with a localized banner.
    let (ti_banner, mut d0) = doc.add_trigger("EditorBanner", "Immediate banner from editor");
    let mut d1 = doc.set_trigger_run_immediately(ti_banner).unwrap();
    let (ai_banner, mut d2) = doc
        .add_trigger_element(ti_banner, ElementSection::Actions, 36)
        .unwrap();
    let (loc_key, mut d3) = doc
        .set_trigger_localized_text(
            ti_banner,
            ElementSection::Actions,
            ai_banner,
            0,
            "Editor trigger fired live!",
        )
        .unwrap();
    let mut d4 = doc
        .set_trigger_parameter(
            ti_banner,
            ElementSection::Actions,
            ai_banner,
            1,
            &TypedParamValue::Int(5),
        )
        .unwrap();

    // 2. Add a timed trigger (activation_time >= 1s) that shows a HUD countdown
    //    and sets a trigger variable.
    let (ti_timer, mut d5) = doc.add_trigger("EditorTimer", "Fires after 1 second");
    let (_, mut d6) = doc
        .add_timer_condition(ti_timer, ComparisonOp::GreaterOrEqual, 1.0)
        .unwrap();
    let (_, mut d7) = doc.add_countdown_counter_action(ti_timer, 30.0).unwrap();
    let (ai_var, mut d8) = doc
        .add_trigger_element(ti_timer, ElementSection::Actions, 91)
        .unwrap();
    let mut d9 = doc
        .set_trigger_parameter(
            ti_timer,
            ElementSection::Actions,
            ai_var,
            0,
            &TypedParamValue::Variable("EditorFlag".into()),
        )
        .unwrap();
    let mut d10 = doc
        .set_trigger_parameter(
            ti_timer,
            ElementSection::Actions,
            ai_var,
            1,
            &TypedParamValue::Int(42),
        )
        .unwrap();
    let mut d11 = doc.set_trigger_variable("EditorFlag", 0.0).unwrap();

    // 3. Add a named Map Area (GArea) registered in IDMGR + UPDATABLES.
    let (area_idx, mut d12) = doc
        .add_box_area("EditorZone", 128.0, 128.0, 24.0, 16.0, 0.0)
        .unwrap();
    let area_gtid = doc
        .areas()
        .into_iter()
        .find(|a| a.placement_index == area_idx)
        .unwrap()
        .serialized_id;

    // 4. Add an area-entry trigger referencing the newly created Map Area.
    let (ti_area, mut d13) = doc.add_trigger("EditorAreaWatch", "Watches EditorZone");
    let (ev_area, mut d14) = doc
        .add_trigger_element(ti_area, ElementSection::Events, 5)
        .unwrap();
    let mut d15 = doc
        .set_trigger_parameter(
            ti_area,
            ElementSection::Events,
            ev_area,
            0,
            &TypedParamValue::ActorAny,
        )
        .unwrap();
    let mut d16 = doc
        .set_trigger_parameter(
            ti_area,
            ElementSection::Events,
            ev_area,
            1,
            &TypedParamValue::Area(area_gtid),
        )
        .unwrap();

    let edited_bytes = doc.encode().unwrap();
    assert!(!loc_key.is_empty());

    // Undo everything -> exact 0 changes & byte-identical original Berlin.RMP!
    for d in [
        &mut d16, &mut d15, &mut d14, &mut d13, &mut d12, &mut d11, &mut d10, &mut d9, &mut d8,
        &mut d7, &mut d6, &mut d5, &mut d4, &mut d3, &mut d2, &mut d1, &mut d0,
    ] {
        doc.apply_delta(d);
    }
    assert_eq!(doc.changes(), 0);
    assert_eq!(doc.encode().unwrap(), original);

    // Now load the trigger-edited .RMP into aa-play and step a real battle!
    let map = Arc::new(GameMap::load_file("EditedBerlin", edited_bytes.clone(), &data, None).unwrap());
    let setup = SkirmishSetup {
        map_id: "EditedBerlin".into(),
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
    let mut world = World::new_skirmish(data, map, &setup).unwrap();
    assert!(aa_play::triggers::attach_bytes(&mut world, edited_bytes, &root));
    assert!(
        world.triggers.notes.is_empty(),
        "unexpected trigger load notes: {:?}",
        world.triggers.notes
    );

    // Tick 1: immediate banner trigger must fire!
    world.step(Vec::new());
    let notices = aa_play::triggers::notices(&world);
    assert!(
        notices.iter().any(|n| matches!(
            n,
            aa_play::triggers::Notice::Banner { text, seconds }
            if text == "Editor trigger fired live!" && (*seconds - 5.0).abs() < 1e-4
        )),
        "expected editor banner notice after tick 1, got: {notices:?}"
    );
    assert!(aa_play::triggers::counter(&world).is_none());

    // Step 20 more ticks (> 1.0s at 16 Hz): timed trigger must fire and show 30s counter!
    for _ in 0..20 {
        world.step(Vec::new());
    }
    assert!(
        aa_play::triggers::counter(&world).is_some(),
        "expected HUD counter after EditorTimer fired"
    );
    let states = aa_play::triggers::trigger_states(&world);
    assert!(
        states
            .iter()
            .any(|(_, name, enabled)| name == "EditorBanner" && !enabled),
        "one-shot EditorBanner should disable after firing: {states:?}"
    );
    assert!(
        states
            .iter()
            .any(|(_, name, enabled)| name == "EditorTimer" && !enabled),
        "one-shot EditorTimer should disable after firing: {states:?}"
    );
    assert!(
        states
            .iter()
            .any(|(_, name, enabled)| name == "EditorAreaWatch" && *enabled),
        "EditorAreaWatch should remain armed waiting for area entry: {states:?}"
    );
    assert!(
        world.triggers.notes.is_empty(),
        "unexpected runtime trigger notes: {:?}",
        world.triggers.notes
    );
}

#[test]
#[ignore = "scans all 80 extracted original .RMP maps byte-for-byte"]
fn all_80_extracted_original_maps_round_trip_through_document_byte_for_byte() {
    let Some(root) = game_root() else {
        panic!("game root with extracted original maps not found");
    };
    let maps_dir = root.join("reconstruction/assets/original/Data/Maps");
    let mut stack = vec![maps_dir];
    let mut rmps = Vec::new();
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("rmp"))
            {
                rmps.push(path);
            }
        }
    }
    rmps.sort();
    assert_eq!(rmps.len(), 80);
    for path in &rmps {
        let original = std::fs::read(path).unwrap();
        let doc = Document::open_with(original.clone(), |_| VariationInfo::land())
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(doc.changes(), 0, "{}", path.display());
        assert_eq!(
            doc.encode().unwrap(),
            original,
            "byte-exact Document::encode mismatch on {}",
            path.display()
        );
    }
}
