//! Tile membership of the group's slot 7 (0x4F2420). Use the existing
//! 0x540860 flood in a padded window. Group zones need no actor effects,
//! fog or owner information, and must leave the world's tile sets alone.
use crate::map::GameMap;
use aa_numeric::Precision;
use aa_zones::flood::{self, FloodWorld, SolverState};
use aa_zones::query::{Kingdom, VisitWorld, ZoneActors};
use aa_zones::tile::{ComponentEffect, MapGeometry, SaiHook, ZoneMap, ZoneWorld};
use aa_zones::zone::Zone;
use aa_zones::{ActorKey, Result};
use glam::Vec2;

#[derive(Clone, Debug)]
pub(super) struct Area {
    pub(super) center: Vec2,
    pub(super) radius: f32,
    tiles: Vec<u32>,
}

impl Area {
    pub(super) fn new(map: &GameMap, center: Vec2, radius: f32) -> Self {
        let tiles = Self::coverage(map, center, radius).unwrap_or_default();
        Self { center, radius, tiles }
    }

    pub(super) fn contains(&self, map: &GameMap, point: Vec2) -> bool {
        map.cell_of(point).is_some_and(|(x, y)| self.tiles.binary_search(&(y * map.width + x)).is_ok())
    }

    fn coverage(map: &GameMap, center: Vec2, radius: f32) -> Option<Vec<u32>> {
        let (cx, cy) = map.cell_of(center)?;
        let mut geometry = crate::zones::geometry(map)?;
        let r = (radius / map.cell_size).ceil() as u32;
        let left = cx.saturating_sub(r);
        let top = cy.saturating_sub(r);
        let width = cx.saturating_add(r).min(map.width - 1) - left + 3;
        let height = cy.saturating_add(r).min(map.height - 1) - top + 3;
        geometry.width = width as i32;
        geometry.height = height as i32;
        geometry.extent_bits = [width, height].map(|n| (n as f32 * map.cell_size).to_bits());
        let mut scratch = ZoneMap::new(geometry).ok()?;
        let mut state = SolverState::new(scratch.tiles.len(), None);
        let mut terrain = Terrain { map, geometry, left, top };
        let mut zone = Zone::new(1, 1, 1 << 7);
        let x = (cx - left + 1) as i32;
        let y = (cy - top + 1) as i32;
        flood::add(&mut scratch, &mut state, &mut terrain, &mut zone, x, y, radius.to_bits(), false, Precision::Double53).ok()?;
        Some(scratch.tiles.iter().enumerate().filter_map(|(i, t)| t.set.and_then(|_| terrain.source(i))).collect())
    }
}

struct Terrain<'a> {
    map: &'a GameMap,
    geometry: MapGeometry,
    left: u32,
    top: u32,
}

impl Terrain<'_> {
    fn source(&self, i: usize) -> Option<u32> {
        let (w, h) = (self.geometry.width as u32, self.geometry.height as u32);
        let (x, y) = (i as u32 % w, i as u32 / w);
        if x == 0 || y == 0 || x >= w - 1 || y >= h - 1 {
            return None;
        }
        Some((self.top + y - 1) * self.map.width + self.left + x - 1)
    }
}

impl FloodWorld for Terrain<'_> {
    fn tile_flags(&mut self, i: usize) -> Result<u32> {
        Ok(self.source(i).map_or(crate::map::BLOCKED, |t| self.map.flags.get(t as usize).copied().unwrap_or(0)))
    }
    fn tile_blocker(&mut self, _: usize) -> Result<u32> { Ok(0) }
    fn assert_blocked_start(&mut self) -> Result<bool> { Ok(true) }
}

// The flood writes only to a private, actor-free slot 7 set.
impl ZoneActors for Terrain<'_> {
    fn owner(&mut self, _: ActorKey) -> Result<u32> { Ok(0) }
    fn allied(&mut self, _: ActorKey, _: u32) -> Result<bool> { Ok(false) }
    fn enemy(&mut self, _: ActorKey, _: u32) -> Result<bool> { Ok(false) }
    fn zone_slot(&mut self, _: ActorKey, _: u32) -> Result<u32> { Ok(0) }
    fn word4(&mut self, _: ActorKey) -> Result<u32> { Ok(0) }
    fn component_b0(&mut self, _: ActorKey) -> Result<u32> { Ok(0) }
    fn reveal_mask(&mut self, _: ActorKey) -> Result<Option<u32>> { Ok(None) }
}
impl VisitWorld for Terrain<'_> {
    fn kingdom(&mut self, _: u32) -> Result<Kingdom> { Err(aa_zones::Error::NativeNull("group zone owner")) }
    fn kingdom_slot(&mut self, _: u32) -> Result<u32> { Ok(0) }
}
impl ZoneWorld for Terrain<'_> {
    fn fog_enabled(&mut self) -> Result<bool> { Ok(false) }
    fn sai_enabled(&mut self) -> Result<bool> { Ok(false) }
    fn sai(&mut self, _: SaiHook, _: usize, _: u32) -> Result<()> { Ok(()) }
    fn kingdom_list(&mut self) -> Result<Vec<u32>> { Ok(Vec::new()) }
    fn tile_actors(&mut self, _: usize) -> Result<Vec<ActorKey>> { Ok(Vec::new()) }
    fn actor_reveal(&mut self, _: ActorKey, _: u32, _: bool, _: bool) -> Result<()> { Ok(()) }
    fn actor_hide(&mut self, _: ActorKey, _: u32) -> Result<()> { Ok(()) }
    fn actor_unexplore(&mut self, _: ActorKey, _: u32) -> Result<()> { Ok(()) }
    fn zone_effects_enabled(&mut self) -> Result<bool> { Ok(false) }
    fn actor_b4(&mut self, _: ActorKey) -> Result<bool> { Ok(false) }
    fn actor_multi_tile(&mut self, _: ActorKey) -> Result<bool> { Ok(false) }
    fn actor_tile(&mut self, _: ActorKey) -> Result<i64> { Ok(-1) }
    fn actor_flags(&mut self, _: ActorKey) -> Result<u32> { Ok(0) }
    fn actor_redirect(&mut self, _: ActorKey) -> Result<Option<ActorKey>> { Ok(None) }
    fn component(&mut self, _: ActorKey, _: u32) -> Result<u32> { Ok(0) }
    fn component_effect(&mut self, _: ComponentEffect, _: u32, _: ActorKey) -> Result<()> { Ok(()) }
}

#[test]
fn slot_seven_charges_diagonal_steps_and_blocks_crossings() {
    let mut map = GameMap { width: 16, height: 16, cell_size: 1.0, flags: vec![0; 256], ..Default::default() };
    let center = Vec2::new(4.5, 5.5);
    let edge = center + Vec2::new(4.0, 3.0);
    let near = center + Vec2::new(3.0, 3.0);
    let zone = Area::new(&map, center, 5.0);
    assert!(!zone.contains(&map, edge));
    assert!(zone.contains(&map, near));
    assert!(zone.contains(&map, center + Vec2::new(5.0, 0.0)));
    for y in 0..16 {
        map.flags[y * 16 + 6] = crate::map::BLOCKED;
    }
    let blocked = Area::new(&map, center, 5.0);
    assert!(!blocked.contains(&map, near));
    assert!(blocked.contains(&map, center));
    assert!(blocked.contains(&map, Vec2::new(0.5, 5.5)));
    assert!(!blocked.contains(&map, Vec2::new(-1.0, 5.5)));
}
