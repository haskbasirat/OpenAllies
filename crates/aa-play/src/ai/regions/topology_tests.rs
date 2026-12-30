use super::*;
use aa_navigation::topology::{GridLayout, Rectangle, SavedRegion, Side, Topology};
use std::sync::Arc;

fn partitioned_map() -> GameMap {
    // The region on the right was numbered first. Its saved centre and
    // distance are deliberately distinct from a new geometric partition.
    let region = |x: f32, other| SavedRegion {
        position_bits: [x.to_bits(), 15f32.to_bits()],
        distance_pairs: vec![[other, 17f32.to_bits()]],
    };
    let rect = |x, id, adjacent| Rectangle {
        region: id,
        island: 7,
        bounds: [0, x + 7, 15, x],
        sides: [
            vec![Side {
                bounds: [0; 4],
                rectangle: adjacent,
            }],
            vec![],
            vec![],
            vec![],
        ],
    };
    let topology = Topology {
        layout: GridLayout {
            width: 16,
            height: 16,
            coordinate_shift: 1,
            extent_bits: [32f32.to_bits(); 2],
        },
        enabled: true,
        regions: vec![region(23., 1), region(9., 0)],
        rectangles: vec![rect(0, 1, 1), rect(8, 0, 0)],
        region_rectangles: vec![vec![1], vec![0]],
        tile_rectangles: (0..256).map(|i| Some(i % 16 / 8)).collect(),
    };
    GameMap {
        width: 16,
        height: 16,
        cell_size: 2.,
        flags: vec![0x200; 256],
        saved_topology: Some(Arc::new(topology)),
        ..Default::default()
    }
}

#[test]
fn strategic_goals_use_the_loaded_terrain_region_ids_and_distances() {
    let map = partitioned_map();
    let regions = Regions::build(&map, StaticSvars::default());
    let saved = map.saved_topology.as_ref().unwrap();
    assert!(regions.exact);
    assert_eq!(regions.len(), 2);
    assert_eq!(regions.primary, Some(7));
    assert_eq!(regions.island, [7, 7]);
    assert_eq!(regions.area, [128, 128]);
    assert_eq!(regions.centers, [Vec2::new(23., 15.), Vec2::new(9., 15.)]);
    assert_eq!(regions.neighbours[1], [(0, 17.)]);
    assert_eq!(regions.route_regions(0, 1), [0, 1]);
    for point in [Vec2::new(4., 8.), Vec2::new(19., 30.)] {
        let expected = saved.region_at(point.to_array().map(f32::to_bits)).unwrap();
        assert_eq!(Some(regions.region_at(point)), expected);
    }
}

#[test]
fn disabled_or_mismatched_terrain_uses_fresh_static_analysis() {
    let mut map = partitioned_map();
    let mut saved = map.saved_topology.take().unwrap();
    let fresh = Regions::build(&map, StaticSvars::default());
    assert!(fresh.exact);
    Arc::make_mut(&mut saved).enabled = false;
    map.saved_topology = Some(saved.clone());
    let disabled = Regions::build(&map, StaticSvars::default());
    assert_eq!(disabled.centers, fresh.centers);
    assert_eq!(disabled.tile_region, fresh.tile_region);
    Arc::make_mut(&mut saved).enabled = true;
    Arc::make_mut(&mut saved).layout.coordinate_shift += 1;
    map.saved_topology = Some(saved);
    let mismatched = Regions::build(&map, StaticSvars::default());
    assert_eq!(mismatched.centers, fresh.centers);
    assert_eq!(mismatched.tile_region, fresh.tile_region);
}
