use aa_editor::terrain::Document;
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
