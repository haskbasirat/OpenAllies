//! Edit a scenario map (`.RMP`) across terrain variations, native height
//! layers (`HEIGHT_MAP`, `MOUNTAIN_HEIGHT_MAP`), water areas/levels/depths,
//! and placed actors/objects (`DYNAMIC_THINGS`, `DYNAMIC_THINGS_INDEX`,
//! `IDMGR`) while preserving all uninterpreted chunks and bytes.
use crate::{
    actors::{ActorsLayer, PlacedRecord, PlacementState},
    height::{
        self, BrushShape, DirtyRect, HeightBrush, HeightLayer, SHARED_WATER_AREA, WaterDepthBrush,
    },
    map_file::{ChunkSource, canonical_insert_index, stale_flag_bits, write_map},
    scenario::{
        MapHeaderSummary, ScenarioValidation, SunPreset, SunSnapshot, SunState, validate_scenario,
    },
    triggers::{
        AreaInfo, AreaShape, CameraInfo, ComparisonOp, ConditionMode, ElementSection, KingdomInfo,
        LocalizationMode, MapStringsLayer, NamedThingInfo, ObjectiveInfo, ParameterValue,
        TimerInfo, TriggerLayerSnapshot, TriggersChunk, TriggersLayer, TypedParamValue,
        UpdatablesLayer, UpdatablesSnapshot, decode_kingdoms_info, decode_objectives_chunk,
    },
};
use aa_mapworld::{
    Chunk, IdManagerState, Inventory, MapArchive,
    archive::Encoding,
    header::MapHeader,
    terrain::{TerrainChunk, TerrainGridLayout},
};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Write,
    path::Path,
};

/// Apply a single budget to the whole archive, including maps received over LAN.
const MAX_DECODED: u64 = 128 << 20;

/// 21-byte TERRAIN auxiliary tail with `topology.enabled = 0` and zero cached
/// water geometry cells, instructing the engine to run static pathfinding
/// analysis and regular water quads when passability changed.
const DISABLED_AUXILIARY_TAIL: [u8; 21] = [0u8; 21];

/// High-level terrain classification for a palette variation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerrainKind {
    Land,
    Mountain,
    Water,
    ImpassableLand,
}

/// Terrain definition rules supplied by the caller (e.g. from `aa_play::GameData`).
#[derive(Clone, Copy, Debug)]
pub struct VariationInfo {
    pub kind: TerrainKind,
    pub land: bool,
    pub water: bool,
    pub max_slope: f32,
    pub max_depth: f32,
    pub noise: [f32; 2],
}

impl VariationInfo {
    pub fn land() -> Self {
        Self {
            kind: TerrainKind::Land,
            land: true,
            water: false,
            max_slope: 0.0,
            max_depth: 0.0,
            noise: [0.0, 0.0],
        }
    }

    pub fn impassable() -> Self {
        Self {
            kind: TerrainKind::ImpassableLand,
            land: false,
            water: false,
            max_slope: 0.0,
            max_depth: 0.0,
            noise: [0.0, 0.0],
        }
    }

    pub fn mountain(max_slope: f32, noise: [f32; 2]) -> Self {
        Self {
            kind: TerrainKind::Mountain,
            land: false,
            water: false,
            max_slope,
            max_depth: 0.0,
            noise,
        }
    }

    pub fn water(land: bool, max_slope: f32, max_depth: f32) -> Self {
        Self {
            kind: TerrainKind::Water,
            land,
            water: true,
            max_slope,
            max_depth,
            noise: [0.0, 0.0],
        }
    }

    pub fn is_editable_land(self) -> bool {
        self.kind == TerrainKind::Land && self.land && !self.water
    }

    pub fn is_water(self) -> bool {
        self.kind == TerrainKind::Water
    }

    pub fn is_mountain(self) -> bool {
        self.kind == TerrainKind::Mountain
    }
}

/// Summary of one connected water body (`byte_2c` / `sample_flags` area ID).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterAreaInfo {
    pub area_id: u8,
    pub tile_count: usize,
    pub vertex_count: usize,
    /// Mean water surface height (`base - 0.5`) in metres.
    pub surface_level: f32,
    /// Mean positive water depth in metres.
    pub mean_depth: f32,
    /// Maximum positive water depth in metres.
    pub max_depth: f32,
}

/// Unified symmetric edit delta supporting single-step and multi-stamp drag
/// strokes across terrain, heights, water, and placed actors/objects.
#[derive(Clone, Debug, Default)]
pub struct EditDelta {
    /// `(tile_index, prior_variation)`
    pub tiles: Vec<(usize, u16)>,
    /// `(tile_index, prior_water_area_byte)`
    pub tile_areas: Vec<(usize, u8)>,
    /// `(vertex_index, prior_base_height_bits)`
    pub base_heights: Vec<(usize, u32)>,
    /// `(vertex_index, prior_base_water_flag)`
    pub base_flags: Vec<(usize, u8)>,
    /// `(vertex_index, prior_overlay_height_bits)`
    pub overlay_heights: Vec<(usize, u32)>,
    /// `(placement_index, prior_placement_state)`
    pub placements: Vec<(usize, PlacementState)>,
    /// Pre-edit trigger + map-string snapshot (swapped symmetrically on undo/redo).
    pub triggers: Option<TriggerLayerSnapshot>,
    /// Pre-edit `UPDATABLES` snapshot (swapped symmetrically on area add/delete).
    pub updatables: Option<UpdatablesSnapshot>,
    /// Pre-edit `SUN` lighting snapshot (swapped symmetrically on undo/redo).
    pub sun: Option<SunSnapshot>,
}

impl EditDelta {
    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
            && self.tile_areas.is_empty()
            && self.base_heights.is_empty()
            && self.base_flags.is_empty()
            && self.overlay_heights.is_empty()
            && self.placements.is_empty()
            && self.triggers.is_none()
            && self.updatables.is_none()
            && self.sun.is_none()
    }

    /// Merge another stamp's delta into this stroke, keeping only the earliest
    /// pre-stroke state for any index touched multiple times during a drag.
    pub fn merge(&mut self, other: Self) {
        merge_entries(&mut self.tiles, other.tiles);
        merge_entries(&mut self.tile_areas, other.tile_areas);
        merge_entries(&mut self.base_heights, other.base_heights);
        merge_entries(&mut self.base_flags, other.base_flags);
        merge_entries(&mut self.overlay_heights, other.overlay_heights);
        merge_entries(&mut self.placements, other.placements);
        if self.triggers.is_none() {
            self.triggers = other.triggers;
        }
        if self.updatables.is_none() {
            self.updatables = other.updatables;
        }
        if self.sun.is_none() {
            self.sun = other.sun;
        }
    }
}

fn merge_entries<V>(dst: &mut Vec<(usize, V)>, src: Vec<(usize, V)>) {
    if src.is_empty() {
        return;
    }
    if dst.is_empty() {
        *dst = src;
        return;
    }
    let mut seen: HashMap<usize, ()> = HashMap::with_capacity(dst.len() + src.len());
    for (k, _) in dst.iter() {
        seen.insert(*k, ());
    }
    for (k, v) in src {
        if seen.insert(k, ()).is_none() {
            dst.push((k, v));
        }
    }
}

pub struct Document {
    chunks: Vec<Chunk>,
    stale_flag_bits: u64,
    world_version: u32,
    terrain: usize,
    height_map_chunk: Option<usize>,
    mountain_map_chunk: Option<usize>,
    dynamic_things_chunk: Option<usize>,
    dynamic_things_index_chunk: Option<usize>,
    idmgr_chunk: Option<usize>,
    triggers_chunk: Option<usize>,
    mapstrings_chunk: Option<usize>,
    updatables_chunk: Option<usize>,
    sun_chunk: Option<usize>,
    world_extents_bits: [u32; 2],
    header_summary: MapHeaderSummary,
    tile_offset: usize,
    suffix_offset: usize,
    stride: usize,
    tile_shift: u32,
    width: usize,
    height: usize,
    names: Vec<String>,
    variation_info: Vec<VariationInfo>,
    editable: Vec<bool>,
    water_editable: Vec<bool>,
    cells: Vec<u16>,
    original: Vec<u16>,
    changes: usize,
    tile_areas: Vec<u8>,
    original_tile_areas: Vec<u8>,
    tile_area_changes: usize,
    base_height: Option<HeightLayer>,
    overlay_height: Option<HeightLayer>,
    actors: Option<ActorsLayer>,
    triggers: TriggersLayer,
    updatables: Option<UpdatablesLayer>,
    sun: Option<SunState>,
    objectives: Vec<ObjectiveInfo>,
    kingdoms: Vec<KingdomInfo>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Document {
    /// Open a scenario `.RMP` with a land-variation predicate (backward-compatible
    /// entry point; height, water, and actor layers are also decoded when present).
    pub fn open(bytes: Vec<u8>, is_land: impl Fn(&str) -> bool) -> Result<Self, String> {
        Self::open_with(bytes, |name| {
            if is_land(name) {
                VariationInfo::land()
            } else {
                VariationInfo::impassable()
            }
        })
    }

    /// Open a scenario `.RMP` with full terrain variation rules (`Land`,
    /// `Mountain`, `Water`, slopes, depths, mountain noise).
    pub fn open_with(
        bytes: Vec<u8>,
        info_for: impl Fn(&str) -> VariationInfo,
    ) -> Result<Self, String> {
        let stale_bits = stale_flag_bits(&bytes).unwrap_or(0);
        let archive = MapArchive::from_bytes(bytes).map_err(err)?;
        let mut budget = MAX_DECODED;
        let chunks: Vec<_> = archive
            .directory()
            .iter()
            .map(|entry| {
                let chunk = archive.decode_chunk(&entry.name, budget).map_err(err)?;
                budget -= entry.decoded_bytes;
                Ok::<_, String>(chunk)
            })
            .collect::<Result<_, _>>()?;
        let find_chunk = |name: &str| chunks.iter().position(|c| c.directory.name == name);
        let require_chunk = |name: &str| find_chunk(name).ok_or_else(|| format!("Missing {name}"));

        let header = MapHeader::decode(&chunks[require_chunk("MAP_HEADER")?]).map_err(err)?;
        let header_summary = MapHeaderSummary::from_header(&header);
        let world_extents_bits = header.creator.world_extents_bits;
        let terrain = require_chunk("TERRAIN")?;
        let t = TerrainChunk::decode(&chunks[terrain]).map_err(err)?;
        let grid = TerrainGridLayout::from_world_extents(world_extents_bits, t.resolution_bits)
            .map_err(err)?;
        if grid.tile_count().map_err(err)? != t.tiles.len() {
            return Err("Map and terrain dimensions disagree".into());
        }
        let names: Vec<_> = t
            .palette_utf16
            .iter()
            .map(|id| String::from_utf16_lossy(id))
            .collect();
        let variation_info: Vec<_> = names.iter().map(|n| info_for(n)).collect();
        let max_idx_ok = |i: usize| t.version == 7 || i <= 255;
        let editable = variation_info
            .iter()
            .enumerate()
            .map(|(i, info)| max_idx_ok(i) && info.is_editable_land())
            .collect();
        let water_editable = variation_info
            .iter()
            .enumerate()
            .map(|(i, info)| max_idx_ok(i) && info.is_water())
            .collect();
        let cells: Vec<_> = t.tiles.iter().map(|tile| tile.variation_index()).collect();
        let tile_areas: Vec<_> = t.tiles.iter().map(|tile| tile.byte_2c()).collect();

        let height_map_chunk = find_chunk("HEIGHT_MAP");
        let base_height = match height_map_chunk {
            Some(idx) => Some(HeightLayer::decode(&chunks[idx].bytes, world_extents_bits)?),
            None => None,
        };
        let mountain_map_chunk = find_chunk("MOUNTAIN_HEIGHT_MAP");
        let overlay_height = match mountain_map_chunk {
            Some(idx) => Some(HeightLayer::decode(&chunks[idx].bytes, world_extents_bits)?),
            None => None,
        };

        let dynamic_things_chunk = find_chunk("DYNAMIC_THINGS");
        let dynamic_things_index_chunk = find_chunk("DYNAMIC_THINGS_INDEX");
        let idmgr_chunk = find_chunk("IDMGR");
        let triggers_chunk = find_chunk("TRIGGERS");
        let mapstrings_chunk = find_chunk("MAPSTRINGS");
        let updatables_chunk = find_chunk("UPDATABLES");
        let sun_chunk = find_chunk("SUN");
        let sun = sun_chunk.and_then(|idx| SunState::decode(&chunks[idx].bytes).ok());
        let world_version = find_chunk("GWORLD")
            .and_then(|idx| chunks[idx].bytes.get(..4))
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .unwrap_or(28);
        let triggers = TriggersLayer::decode(
            triggers_chunk.map(|i| chunks[i].bytes.as_slice()),
            mapstrings_chunk.map(|i| chunks[i].bytes.as_slice()),
            "English",
        )?;
        let updatables = match updatables_chunk {
            Some(idx) => Some(UpdatablesLayer::decode(&chunks[idx].bytes, world_version)?),
            None => None,
        };
        let objectives = find_chunk("OBJECTIVES")
            .and_then(|idx| {
                decode_objectives_chunk(&chunks[idx].bytes, Some(triggers.map_strings())).ok()
            })
            .unwrap_or_default();
        let kingdoms = find_chunk("KINGDOMS")
            .map(|idx| {
                decode_kingdoms_info(&chunks[idx], world_version, Some(triggers.map_strings()))
            })
            .unwrap_or_default();

        let mut doc = Self {
            chunks,
            stale_flag_bits: stale_bits,
            world_version,
            terrain,
            height_map_chunk,
            mountain_map_chunk,
            dynamic_things_chunk,
            dynamic_things_index_chunk,
            idmgr_chunk,
            triggers_chunk,
            mapstrings_chunk,
            updatables_chunk,
            sun_chunk,
            world_extents_bits,
            header_summary,
            tile_offset: t.tile_data_offset,
            suffix_offset: t.suffix_offset,
            stride: t.serialized_stride as usize,
            tile_shift: t.resolution_bits,
            width: grid.width as usize,
            height: grid.height as usize,
            names,
            variation_info,
            editable,
            water_editable,
            original: cells.clone(),
            cells,
            changes: 0,
            original_tile_areas: tile_areas.clone(),
            tile_areas,
            tile_area_changes: 0,
            base_height,
            overlay_height,
            actors: None,
            triggers,
            updatables,
            sun,
            objectives,
            kingdoms,
        };

        if let (Some(dt), Some(dti), Some(idmgr)) =
            (dynamic_things_chunk, dynamic_things_index_chunk, idmgr_chunk)
        {
            let actors = ActorsLayer::decode_with_version(
                &doc.chunks[dt],
                &doc.chunks[dti],
                &doc.chunks[idmgr],
                world_version,
                |wx, wy| doc.ground_height_at_world(wx, wy),
            )?;
            doc.actors = Some(actors);
        }

        Ok(doc)
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    pub fn tile_size(&self) -> f32 {
        (1u32 << self.tile_shift) as f32
    }

    pub fn world_extents(&self) -> [f32; 2] {
        self.world_extents_bits.map(f32::from_bits)
    }

    pub fn palette(&self) -> &[String] {
        &self.names
    }

    pub fn variation_info(&self, brush: u16) -> VariationInfo {
        self.variation_info
            .get(brush as usize)
            .copied()
            .unwrap_or_else(VariationInfo::impassable)
    }

    pub fn cells(&self) -> &[u16] {
        &self.cells
    }

    pub fn tile_areas(&self) -> &[u8] {
        &self.tile_areas
    }

    pub fn tile_water_area(&self, tx: usize, ty: usize) -> u8 {
        if tx < self.width && ty < self.height {
            self.tile_areas[ty * self.width + tx]
        } else {
            0
        }
    }

    pub fn base_height(&self) -> Option<&HeightLayer> {
        self.base_height.as_ref()
    }

    pub fn overlay_height(&self) -> Option<&HeightLayer> {
        self.overlay_height.as_ref()
    }

    pub fn actors(&self) -> Option<&ActorsLayer> {
        self.actors.as_ref()
    }

    pub fn triggers(&self) -> &TriggersLayer {
        &self.triggers
    }

    pub fn world_version(&self) -> u32 {
        self.world_version
    }

    /// List all active named Map Areas (`GArea`, class 6).
    pub fn areas(&self) -> Vec<AreaInfo> {
        self.actors
            .as_ref()
            .map(|a| a.areas(Some(self.triggers.map_strings())))
            .unwrap_or_default()
    }

    /// List all active Cameras (`GCamera`, class 7) for trigger pickers.
    pub fn cameras(&self) -> Vec<CameraInfo> {
        self.actors
            .as_ref()
            .map(|a| a.cameras(Some(self.triggers.map_strings())))
            .unwrap_or_default()
    }

    /// Read-only `OBJECTIVES` definitions for trigger `mi_objective` pickers.
    pub fn objectives(&self) -> &[ObjectiveInfo] {
        &self.objectives
    }

    /// Read-only `KINGDOMS` slots for trigger `mi_kingdom_*` pickers.
    pub fn kingdoms(&self) -> &[KingdomInfo] {
        &self.kingdoms
    }

    /// All active named placements (`ThingState::name` non-empty).
    pub fn named_things(&self) -> Vec<NamedThingInfo> {
        self.actors
            .as_ref()
            .map(ActorsLayer::named_things)
            .unwrap_or_default()
    }

    /// Inspect all timer elements (`activation_time`, `game_counter_show`,
    /// `game_counter_hide`) across the scenario's triggers.
    pub fn timers(&self) -> Vec<TimerInfo> {
        self.triggers.timers()
    }

    /// Scenario-level metadata parsed from `MAP_HEADER`.
    pub fn header_summary(&self) -> &MapHeaderSummary {
        &self.header_summary
    }

    /// Editable `SUN` lighting state (`Day` / `Dawn` / `Dusk` / `Night` or custom RGB).
    pub fn sun(&self) -> Option<&SunState> {
        self.sun.as_ref()
    }

    /// Apply a time-of-day sun preset to the scenario's `SUN` chunk (unified Undo/Redo).
    pub fn set_sun_preset(&mut self, preset: SunPreset) -> Result<EditDelta, String> {
        let sun = self
            .sun
            .as_mut()
            .ok_or_else(|| "Scenario has no SUN lighting chunk".to_owned())?;
        let prev = sun.apply_preset(preset);
        Ok(EditDelta {
            sun: prev,
            ..Default::default()
        })
    }

    /// Run comprehensive scenario integrity checks across start locations, named
    /// areas, triggers, and map strings.
    pub fn validate(&self) -> ScenarioValidation {
        let areas = self.areas();
        let cameras = self.cameras();
        validate_scenario(
            self.width,
            self.height,
            self.tile_size(),
            self.world_extents(),
            &self.cells,
            &self.variation_info,
            self.actors.as_ref(),
            &areas,
            &cameras,
            &self.triggers,
        )
    }

    /// Total count of active differences across all layers (0 iff the map is
    /// restored to its exact original state).
    pub fn changes(&self) -> usize {
        self.changes
            + self.tile_area_changes
            + self.base_height.as_ref().map_or(0, HeightLayer::changes)
            + self.overlay_height.as_ref().map_or(0, HeightLayer::changes)
            + self.actors.as_ref().map_or(0, ActorsLayer::changes)
            + self.triggers.changes()
            + usize::from(
                self.updatables
                    .as_ref()
                    .is_some_and(UpdatablesLayer::is_dirty),
            )
            + usize::from(self.sun.as_ref().is_some_and(SunState::is_dirty))
    }

    pub fn terrain_changes(&self) -> usize {
        self.changes
    }

    pub fn height_changes(&self) -> usize {
        self.base_height.as_ref().map_or(0, HeightLayer::height_changes)
            + self.overlay_height.as_ref().map_or(0, HeightLayer::height_changes)
    }

    pub fn actor_changes(&self) -> usize {
        self.actors.as_ref().map_or(0, ActorsLayer::changes)
    }

    pub fn trigger_changes(&self) -> usize {
        self.triggers.changes()
    }

    pub fn editable(&self, brush: u16) -> bool {
        self.editable.get(brush as usize).copied().unwrap_or(false)
    }

    pub fn water_editable(&self, brush: u16) -> bool {
        self.water_editable.get(brush as usize).copied().unwrap_or(false)
    }

    /// Whether any tile's passability or terrain kind (land/mountain/water)
    /// currently differs from the opened `.RMP`.
    pub fn passability_changed(&self) -> bool {
        self.cells.iter().zip(&self.original).any(|(&cur, &orig)| {
            if cur == orig {
                return false;
            }
            let a = self.variation_info(cur);
            let b = self.variation_info(orig);
            a.kind != b.kind || a.land != b.land || a.water != b.water
        })
    }

    /// Deterministic fingerprint of all editable document state, for tracking
    /// unsaved edits across saves and undo/redo.
    pub fn state_fingerprint(&self) -> u64 {
        let mut h = 14695981039346656037u64;
        let mix = |h: &mut u64, v: u64| {
            *h ^= v;
            *h = h.wrapping_mul(1099511628211);
        };
        for &c in &self.cells {
            mix(&mut h, u64::from(c));
        }
        for &a in &self.tile_areas {
            mix(&mut h, u64::from(a));
        }
        if let Some(base) = &self.base_height {
            for &v in base.heights() {
                mix(&mut h, u64::from(v.to_bits()));
            }
            for &f in base.flags() {
                mix(&mut h, u64::from(f));
            }
        }
        if let Some(ov) = &self.overlay_height {
            for &v in ov.heights() {
                mix(&mut h, u64::from(v.to_bits()));
            }
        }
        if let Some(actors) = &self.actors {
            for r in actors.records() {
                if r.deleted {
                    continue;
                }
                mix(&mut h, r.ordinal as u64);
                mix(&mut h, u64::from(r.serialized_id));
                for w in r.position_bits {
                    mix(&mut h, u64::from(w));
                }
                for w in r.facing_bits {
                    mix(&mut h, u64::from(w));
                }
                if let Some(name) = &r.name_override {
                    for b in name.bytes() {
                        mix(&mut h, u64::from(b));
                    }
                }
                if let Some(ov) = &r.area_override {
                    for b in ov.thing_id.bytes().chain(ov.thing_name.bytes()) {
                        mix(&mut h, u64::from(b));
                    }
                    for &u in &ov.tail.label_utf16 {
                        mix(&mut h, u64::from(u));
                    }
                    for w in ov.tail.shape_words {
                        mix(&mut h, u64::from(w));
                    }
                }
            }
        }
        self.triggers.mix_fingerprint(&mut h);
        if let Some(sun) = &self.sun {
            sun.mix_fingerprint(&mut h);
        }
        h
    }

    fn set_tile_raw(&mut self, index: usize, brush: u16) -> Option<u16> {
        let before = *self.cells.get(index)?;
        if before == brush {
            return None;
        }
        if before == self.original[index] {
            self.changes += 1;
        } else if brush == self.original[index] {
            self.changes -= 1;
        }
        self.cells[index] = brush;
        Some(before)
    }

    fn set_tile_area(&mut self, index: usize, area: u8) -> Option<u8> {
        let before = *self.tile_areas.get(index)?;
        if before == area {
            return None;
        }
        if before == self.original_tile_areas[index] {
            self.tile_area_changes += 1;
        } else if area == self.original_tile_areas[index] {
            self.tile_area_changes -= 1;
        }
        self.tile_areas[index] = area;
        Some(before)
    }

    /// Paint a passable land variation onto an existing passable land tile.
    /// Returns the previous variation if the operation actually changed a cell.
    pub fn paint(&mut self, index: usize, brush: u16) -> Option<u16> {
        let before = *self.cells.get(index)?;
        if before == brush || !self.editable(before) || !self.editable(brush) {
            return None;
        }
        self.set_tile_raw(index, brush)
    }

    /// True if tile `(tx, ty)` or any of its 8 neighbours is mountain or water.
    fn tile_uses_overlay(&self, tx: usize, ty: usize, original: bool) -> bool {
        let cells = if original { &self.original } else { &self.cells };
        let y0 = ty.saturating_sub(1);
        let y1 = (ty + 1).min(self.height.saturating_sub(1));
        let x0 = tx.saturating_sub(1);
        let x1 = (tx + 1).min(self.width.saturating_sub(1));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let info = self.variation_info(cells[y * self.width + x]);
                if info.is_mountain() || info.is_water() {
                    return true;
                }
            }
        }
        false
    }

    fn tile_mountain_noise(&self, tx: usize, ty: usize, original: bool) -> f32 {
        let cells = if original { &self.original } else { &self.cells };
        let info = self.variation_info(cells[ty * self.width + tx]);
        if !info.is_mountain() {
            return 0.0;
        }
        let idx = (ty as i32)
            .wrapping_mul(self.width as i32)
            .wrapping_add(tx as i32);
        let rem = (idx.wrapping_mul(0x1273).wrapping_add(0x18B3) % 0x1B55) % 1000;
        let [lo, hi] = info.noise;
        (hi - lo) * rem as f32 * f32::from_bits(0x3A83_126F) + lo
    }

    /// Native ground height at heightmap corner `(vx, vy)` (matching `0x4F0E50`
    /// with ground query flags `0x122`).
    pub fn ground_height_at_corner(&self, vx: usize, vy: usize) -> f32 {
        let Some(base_layer) = &self.base_height else {
            return 0.0;
        };
        let base = base_layer.get(vx, vy);
        let Some(overlay_layer) = &self.overlay_height else {
            return base;
        };
        let wx = vx as f32 * base_layer.spacing();
        let wy = vy as f32 * base_layer.spacing();
        let tx = ((wx as i32) >> self.tile_shift).clamp(0, self.width as i32 - 1) as usize;
        let ty = ((wy as i32) >> self.tile_shift).clamp(0, self.height as i32 - 1) as usize;
        if !self.tile_uses_overlay(tx, ty, false) {
            return base;
        }
        base + overlay_layer.get(vx, vy) + self.tile_mountain_noise(tx, ty, false)
    }

    /// Native ground height at world coordinates `(wx, wy)` in metres.
    pub fn ground_height_at_world(&self, wx: f32, wy: f32) -> f32 {
        self.ground_height_inner(wx, wy, false)
    }

    fn original_ground_height_at_world(&self, wx: f32, wy: f32) -> f32 {
        self.ground_height_inner(wx, wy, true)
    }

    fn ground_height_inner(&self, wx: f32, wy: f32, original: bool) -> f32 {
        let Some(base_layer) = &self.base_height else {
            return 0.0;
        };
        let base = if original {
            base_layer.sample_original_world(wx, wy)
        } else {
            base_layer.sample_world(wx, wy)
        };
        let Some(overlay_layer) = &self.overlay_height else {
            return base;
        };
        let tx = ((wx as i32) >> self.tile_shift).clamp(0, self.width as i32 - 1) as usize;
        let ty = ((wy as i32) >> self.tile_shift).clamp(0, self.height as i32 - 1) as usize;
        if !self.tile_uses_overlay(tx, ty, original) {
            return base;
        }
        let ov = if original {
            overlay_layer.sample_original_world(wx, wy)
        } else {
            overlay_layer.sample_world(wx, wy)
        };
        base + ov + self.tile_mountain_noise(tx, ty, original)
    }

    /// Mean ground height at tile `(tx, ty)` centre.
    pub fn tile_ground_height(&self, tx: usize, ty: usize) -> f32 {
        let cell = self.tile_size();
        self.ground_height_at_world((tx as f32 + 0.5) * cell, (ty as f32 + 0.5) * cell)
    }

    /// Water surface height at tile `(tx, ty)` (`base - 0.5` per `0x736AB0`),
    /// returning `Some((surface_height, depth))` if the tile or a neighbour is
    /// water.
    pub fn tile_water_info(&self, tx: usize, ty: usize) -> Option<(f32, f32)> {
        if tx >= self.width || ty >= self.height {
            return None;
        }
        let is_water = self.variation_info(self.cells[ty * self.width + tx]).is_water();
        if !is_water {
            return None;
        }
        let base_layer = self.base_height.as_ref()?;
        let cell = self.tile_size();
        let wx = (tx as f32 + 0.5) * cell;
        let wy = (ty as f32 + 0.5) * cell;
        let surface = base_layer.sample_world(wx, wy) - 0.5;
        let ground = self.ground_height_at_world(wx, wy);
        Some((surface, (surface - ground).max(0.0)))
    }

    /// Convert a heightmap sample dirty rect into an inclusive tile dirty rect
    /// (with a 1-tile halo for normal recalculation).
    fn vertex_dirty_to_tiles(&self, rect: DirtyRect) -> DirtyRect {
        let max_tx = self.width.saturating_sub(1);
        let max_ty = self.height.saturating_sub(1);
        let shift_diff = self
            .base_height
            .as_ref()
            .map_or(0, |b| self.tile_shift.saturating_sub(b.resolution_bits));
        let x0 = (rect.x0 >> shift_diff).saturating_sub(1).min(max_tx);
        let y0 = (rect.y0 >> shift_diff).saturating_sub(1).min(max_ty);
        let x1 = ((rect.x1 >> shift_diff) + 1).min(max_tx);
        let y1 = ((rect.y1 >> shift_diff) + 1).min(max_ty);
        DirtyRect { x0, y0, x1, y1 }
    }

    /// Convert tile centre `(tx, ty)` into fractional heightmap sample coords.
    fn tile_to_sample(&self, tx: usize, ty: usize) -> Option<(f32, f32)> {
        let base = self.base_height.as_ref()?;
        let cell = self.tile_size();
        let spacing = base.spacing();
        Some((
            (tx as f32 + 0.5) * cell / spacing,
            (ty as f32 + 0.5) * cell / spacing,
        ))
    }

    /// Apply one stamp of a terrain height brush centred on tile `(tx, ty)`.
    pub fn apply_height_brush(
        &mut self,
        tx: usize,
        ty: usize,
        brush: &HeightBrush,
    ) -> (EditDelta, Option<DirtyRect>) {
        let Some((cx, cy)) = self.tile_to_sample(tx, ty) else {
            return (EditDelta::default(), None);
        };
        let scale = self
            .base_height
            .as_ref()
            .map_or(1.0, |b| (self.tile_size() / b.spacing()).max(1.0));
        let mut scaled = *brush;
        scaled.radius = ((brush.radius as f32) * scale).round() as usize;
        let Some(base) = self.base_height.as_mut() else {
            return (EditDelta::default(), None);
        };
        let (base_heights, vdirty) = height::apply_height_brush(base, cx, cy, &scaled);
        let tile_dirty = vdirty.map(|r| self.vertex_dirty_to_tiles(r));
        (
            EditDelta {
                base_heights,
                ..Default::default()
            },
            tile_dirty,
        )
    }

    /// Apply deterministic terrain noise across dry land (`Tools -> Add Noise`).
    pub fn add_terrain_noise(
        &mut self,
        seed: u32,
        strength: f32,
    ) -> (EditDelta, Option<DirtyRect>) {
        let Some(base) = self.base_height.as_mut() else {
            return (EditDelta::default(), None);
        };
        let (base_heights, vdirty) = height::add_terrain_noise(base, seed, strength);
        let tile_dirty = vdirty.map(|r| self.vertex_dirty_to_tiles(r));
        (
            EditDelta {
                base_heights,
                ..Default::default()
            },
            tile_dirty,
        )
    }

    /// List every active water body (`area_id` in `1..=254`) present on the map.
    pub fn water_areas(&self) -> Vec<WaterAreaInfo> {
        let mut by_area: BTreeMap<u8, (usize, f64, f64, f32)> = BTreeMap::new();
        for ty in 0..self.height {
            for tx in 0..self.width {
                let idx = ty * self.width + tx;
                if !self.variation_info(self.cells[idx]).is_water() {
                    continue;
                }
                let area = self.tile_areas[idx];
                if area == 0 {
                    continue;
                }
                let (surf, depth) = self.tile_water_info(tx, ty).unwrap_or((1.5, 0.0));
                let entry = by_area.entry(area).or_insert((0, 0.0, 0.0, 0.0));
                entry.0 += 1;
                entry.1 += f64::from(surf);
                entry.2 += f64::from(depth);
                entry.3 = entry.3.max(depth);
            }
        }
        let mut vert_counts: HashMap<u8, usize> = HashMap::new();
        if let Some(base) = &self.base_height {
            for &f in base.flags() {
                if f != 0 && f != SHARED_WATER_AREA {
                    *vert_counts.entry(f).or_insert(0) += 1;
                }
            }
        }
        by_area
            .into_iter()
            .map(|(area_id, (tiles, surf_sum, depth_sum, max_depth))| {
                let n = tiles.max(1) as f64;
                WaterAreaInfo {
                    area_id,
                    tile_count: tiles,
                    vertex_count: vert_counts.get(&area_id).copied().unwrap_or(0),
                    surface_level: (surf_sum / n) as f32,
                    mean_depth: (depth_sum / n) as f32,
                    max_depth,
                }
            })
            .collect()
    }

    /// Collect all heightmap vertex indices belonging to `area_id` (from vertex
    /// flags and corner incidence of tiles tagged with `area_id`).
    fn water_area_vertices(&self, area_id: u8) -> Vec<usize> {
        let Some(base) = &self.base_height else {
            return Vec::new();
        };
        let (hw, hh) = base.dimensions();
        let mut seen = vec![false; hw * hh];
        let mut out = Vec::new();
        for (idx, &f) in base.flags().iter().enumerate() {
            if f == area_id {
                seen[idx] = true;
                out.push(idx);
            }
        }
        let scale = self.tile_shift.saturating_sub(base.resolution_bits);
        let step = 1usize << scale;
        for ty in 0..self.height {
            for tx in 0..self.width {
                if self.tile_areas[ty * self.width + tx] != area_id {
                    continue;
                }
                let vx0 = tx << scale;
                let vy0 = ty << scale;
                for dy in 0..=step {
                    for dx in 0..=step {
                        if let Some(v) = base.index(vx0 + dx, vy0 + dy)
                            && !seen[v]
                        {
                            seen[v] = true;
                            out.push(v);
                        }
                    }
                }
            }
        }
        out
    }

    /// Set the water surface elevation of `area_id` (`1..=254`) to
    /// `surface_level` metres (stored base = `surface_level + 0.5`), smoothly
    /// propagating surrounding shoreline banks while protecting other water areas.
    pub fn set_water_area_level(
        &mut self,
        area_id: u8,
        surface_level: f32,
        slope_falloff: f32,
    ) -> (EditDelta, Option<DirtyRect>) {
        let vertices = self.water_area_vertices(area_id);
        if vertices.is_empty() {
            return (EditDelta::default(), None);
        }
        let Some(base) = self.base_height.as_mut() else {
            return (EditDelta::default(), None);
        };
        let (base_heights, vdirty) =
            height::set_water_area_surface(base, area_id, &vertices, surface_level, slope_falloff);
        let tile_dirty = vdirty.map(|r| self.vertex_dirty_to_tiles(r));
        (
            EditDelta {
                base_heights,
                ..Default::default()
            },
            tile_dirty,
        )
    }

    /// Raise or lower the water surface elevation of `area_id` by `delta` metres.
    pub fn adjust_water_area_level(
        &mut self,
        area_id: u8,
        delta: f32,
        slope_falloff: f32,
    ) -> (EditDelta, Option<DirtyRect>) {
        let Some(info) = self.water_areas().into_iter().find(|a| a.area_id == area_id) else {
            return (EditDelta::default(), None);
        };
        self.set_water_area_level(area_id, info.surface_level + delta, slope_falloff)
    }

    /// True if heightmap vertex `(vx, vy)` touches any tile whose kind matches `pred`.
    fn vertex_touches_tile_kind(&self, vx: usize, vy: usize, pred: impl Fn(VariationInfo) -> bool) -> bool {
        let Some(base) = &self.base_height else {
            return false;
        };
        let shift = base.resolution_bits;
        let cx = ((vx << shift) >> self.tile_shift) as i32;
        let cy = ((vy << shift) >> self.tile_shift) as i32;
        for oy in [-1, 0] {
            for ox in [-1, 0] {
                let tx = cx + ox;
                let ty = cy + oy;
                if tx >= 0 && ty >= 0 && (tx as usize) < self.width && (ty as usize) < self.height {
                    let info = self.variation_info(self.cells[ty as usize * self.width + tx as usize]);
                    if pred(info) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Recompute the exact native `HEIGHT_MAP` vertex water area byte for
    /// heightmap vertex `(vx, vy)` from its up-to-4 incident tiles.
    fn compute_vertex_water_flag(&self, vx: usize, vy: usize) -> u8 {
        let Some(base) = &self.base_height else {
            return 0;
        };
        let shift = base.resolution_bits;
        let cx = ((vx << shift) >> self.tile_shift) as i32;
        let cy = ((vy << shift) >> self.tile_shift) as i32;
        let mut flag = 0u8;
        for ox in [-1, 0] {
            for oy in [-1, 0] {
                let tx = cx + ox;
                let ty = cy + oy;
                if tx < 0 || ty < 0 || tx as usize >= self.width || ty as usize >= self.height {
                    continue;
                }
                let area = self.tile_areas[ty as usize * self.width + tx as usize];
                if area != 0 && flag != area {
                    if flag != 0 {
                        return SHARED_WATER_AREA;
                    }
                    flag = area;
                }
            }
        }
        flag
    }

    /// Apply one stamp of a waterbed depth brush on `MOUNTAIN_HEIGHT_MAP`
    /// centred on tile `(tx, ty)`.
    pub fn apply_water_depth_brush(
        &mut self,
        tx: usize,
        ty: usize,
        brush: &WaterDepthBrush,
    ) -> (EditDelta, Option<DirtyRect>) {
        let Some((cx, cy)) = self.tile_to_sample(tx, ty) else {
            return (EditDelta::default(), None);
        };
        let Some(ov_dims) = self.overlay_height.as_ref().map(HeightLayer::dimensions) else {
            return (EditDelta::default(), None);
        };
        let (hw, hh) = ov_dims;
        let mut is_water_vert = vec![false; hw * hh];
        for vy in 0..hh {
            for vx in 0..hw {
                let idx = vy * hw + vx;
                let flagged = self
                    .base_height
                    .as_ref()
                    .is_some_and(|b| b.flags()[idx] != 0);
                if flagged || self.vertex_touches_tile_kind(vx, vy, VariationInfo::is_water) {
                    is_water_vert[idx] = true;
                }
            }
        }
        let scale = self
            .overlay_height
            .as_ref()
            .map_or(1.0, |o| (self.tile_size() / o.spacing()).max(1.0));
        let mut scaled = *brush;
        scaled.radius = ((brush.radius as f32) * scale).round() as usize;
        let Some(overlay) = self.overlay_height.as_mut() else {
            return (EditDelta::default(), None);
        };
        let (overlay_heights, vdirty) =
            height::apply_water_depth_brush(overlay, cx, cy, &scaled, |idx| is_water_vert[idx]);
        let tile_dirty = vdirty.map(|r| self.vertex_dirty_to_tiles(r));
        (
            EditDelta {
                overlay_heights,
                ..Default::default()
            },
            tile_dirty,
        )
    }

    /// Find the lowest unused water area ID in `1..=254`.
    fn allocate_water_area(&self) -> u8 {
        let mut used = [false; 255];
        for &a in &self.tile_areas {
            if (1..255).contains(&a) {
                used[a as usize] = true;
            }
        }
        (1..255u8).find(|&i| !used[i as usize]).unwrap_or(1)
    }

    fn neighbor_water_area(&self, tx: usize, ty: usize) -> Option<u8> {
        for dy in -1i32..=1 {
            for dx in -1i32..=1 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let nx = tx as i32 + dx;
                let ny = ty as i32 + dy;
                if nx >= 0 && ny >= 0 && (nx as usize) < self.width && (ny as usize) < self.height {
                    let a = self.tile_areas[ny as usize * self.width + nx as usize];
                    if a != 0 && a != SHARED_WATER_AREA {
                        return Some(a);
                    }
                }
            }
        }
        None
    }

    /// Paint water tiles inside a circle or square brush onto land/water tiles
    /// (excluding the blocked outer 1-tile rim), assigning water area IDs,
    /// updating `HEIGHT_MAP` vertex flags, and depressing `MOUNTAIN_HEIGHT_MAP`
    /// to `target_depth`.
    #[allow(clippy::too_many_arguments)]
    pub fn paint_water_brush(
        &mut self,
        tx: usize,
        ty: usize,
        water_brush: u16,
        shape: BrushShape,
        radius: usize,
        target_depth: f32,
        area_hint: Option<u8>,
    ) -> (EditDelta, Option<DirtyRect>) {
        if !self.water_editable(water_brush) || self.width < 3 || self.height < 3 {
            return (EditDelta::default(), None);
        }
        let area_id = area_hint
            .filter(|&a| a != 0 && a != SHARED_WATER_AREA)
            .or_else(|| {
                let cur = self.tile_water_area(tx, ty);
                (cur != 0 && cur != SHARED_WATER_AREA).then_some(cur)
            })
            .or_else(|| self.neighbor_water_area(tx, ty))
            .unwrap_or_else(|| self.allocate_water_area());

        // Determine target water surface base level (keep existing area's level if present).
        let area_base = self
            .water_areas()
            .into_iter()
            .find(|a| a.area_id == area_id)
            .map(|a| a.surface_level + 0.5)
            .or_else(|| {
                let (cx, cy) = self.tile_to_sample(tx, ty)?;
                let b = self.base_height.as_ref()?;
                Some(b.get(cx.floor() as usize, cy.floor() as usize))
            });

        let mut delta = EditDelta::default();
        let mut dirty: Option<DirtyRect> = None;
        let mut touched_tiles = Vec::new();
        let r = radius;
        let y0 = ty.saturating_sub(r).max(1);
        let y1 = (ty + r).min(self.height - 2);
        let x0 = tx.saturating_sub(r).max(1);
        let x1 = (tx + r).min(self.width - 2);

        for j in y0..=y1 {
            for i in x0..=x1 {
                let dx = tx.abs_diff(i);
                let dy = ty.abs_diff(j);
                let inside = match shape {
                    BrushShape::Circle => dx * dx + dy * dy <= r * r,
                    BrushShape::Square => dx.max(dy) <= r,
                };
                if !inside {
                    continue;
                }
                let idx = j * self.width + i;
                let info = self.variation_info(self.cells[idx]);
                if info.is_mountain() {
                    continue;
                }
                if let Some(old_var) = self.set_tile_raw(idx, water_brush) {
                    delta.tiles.push((idx, old_var));
                }
                if let Some(old_area) = self.set_tile_area(idx, area_id) {
                    delta.tile_areas.push((idx, old_area));
                }
                touched_tiles.push((i, j));
                match &mut dirty {
                    Some(d) => d.include(i, j),
                    None => dirty = Some(DirtyRect::single(i, j)),
                }
            }
        }

        if touched_tiles.is_empty() {
            return (delta, dirty);
        }

        let target_overlay = -(target_depth.max(0.25) + 0.5);
        let scale = self
            .base_height
            .as_ref()
            .map_or(0, |b| self.tile_shift.saturating_sub(b.resolution_bits));
        let step = 1usize << scale;

        let mut touched_verts = Vec::new();
        for &(i, j) in &touched_tiles {
            let vx0 = i << scale;
            let vy0 = j << scale;
            for dy in 0..=step {
                for dx in 0..=step {
                    touched_verts.push((vx0 + dx, vy0 + dy));
                }
            }
        }
        touched_verts.sort_unstable();
        touched_verts.dedup();

        for &(vx, vy) in &touched_verts {
            let new_flag = self.compute_vertex_water_flag(vx, vy);
            if let Some(base) = self.base_height.as_mut()
                && let Some(vidx) = base.index(vx, vy)
            {
                if let Some(old_f) = base.set_flag(vidx, new_flag) {
                    delta.base_flags.push((vidx, old_f));
                }
                if let Some(lvl) = area_base
                    && let Some(old_b) = base.set_clamped(vidx, lvl)
                {
                    delta.base_heights.push((vidx, old_b));
                }
            }
            if let Some(ov) = self.overlay_height.as_mut()
                && let Some(vidx) = ov.index(vx, vy)
            {
                let cur = ov.heights()[vidx];
                let desired = cur.min(target_overlay).clamp(ov.min_height.min(0.0), 0.0);
                if let Some(old_o) = ov.set_clamped(vidx, desired) {
                    delta.overlay_heights.push((vidx, old_o));
                }
            }
        }
        let tile_dirty = dirty.map(|d| DirtyRect {
            x0: d.x0.saturating_sub(1),
            y0: d.y0.saturating_sub(1),
            x1: (d.x1 + 1).min(self.width - 1),
            y1: (d.y1 + 1).min(self.height - 1),
        });
        (delta, tile_dirty)
    }

    /// Drain water tiles back into `land_brush` inside a circle or square brush,
    /// clearing tile/vertex water area flags and restoring dry overlay to `0.0`.
    pub fn drain_water_brush(
        &mut self,
        tx: usize,
        ty: usize,
        land_brush: u16,
        shape: BrushShape,
        radius: usize,
    ) -> (EditDelta, Option<DirtyRect>) {
        if !self.editable(land_brush) || self.width < 3 || self.height < 3 {
            return (EditDelta::default(), None);
        }
        let mut delta = EditDelta::default();
        let mut dirty: Option<DirtyRect> = None;
        let mut touched_tiles = Vec::new();
        let r = radius;
        let y0 = ty.saturating_sub(r).max(1);
        let y1 = (ty + r).min(self.height - 2);
        let x0 = tx.saturating_sub(r).max(1);
        let x1 = (tx + r).min(self.width - 2);

        for j in y0..=y1 {
            for i in x0..=x1 {
                let dx = tx.abs_diff(i);
                let dy = ty.abs_diff(j);
                let inside = match shape {
                    BrushShape::Circle => dx * dx + dy * dy <= r * r,
                    BrushShape::Square => dx.max(dy) <= r,
                };
                if !inside {
                    continue;
                }
                let idx = j * self.width + i;
                if !self.variation_info(self.cells[idx]).is_water() {
                    continue;
                }
                if let Some(old_var) = self.set_tile_raw(idx, land_brush) {
                    delta.tiles.push((idx, old_var));
                }
                if let Some(old_area) = self.set_tile_area(idx, 0) {
                    delta.tile_areas.push((idx, old_area));
                }
                touched_tiles.push((i, j));
                match &mut dirty {
                    Some(d) => d.include(i, j),
                    None => dirty = Some(DirtyRect::single(i, j)),
                }
            }
        }

        if touched_tiles.is_empty() {
            return (delta, dirty);
        }

        let scale = self
            .base_height
            .as_ref()
            .map_or(0, |b| self.tile_shift.saturating_sub(b.resolution_bits));
        let step = 1usize << scale;
        let mut touched_verts = Vec::new();
        for &(i, j) in &touched_tiles {
            let vx0 = i << scale;
            let vy0 = j << scale;
            for dy in 0..=step {
                for dx in 0..=step {
                    touched_verts.push((vx0 + dx, vy0 + dy));
                }
            }
        }
        touched_verts.sort_unstable();
        touched_verts.dedup();

        for &(vx, vy) in &touched_verts {
            let new_flag = self.compute_vertex_water_flag(vx, vy);
            if let Some(base) = self.base_height.as_mut()
                && let Some(vidx) = base.index(vx, vy)
                && let Some(old_f) = base.set_flag(vidx, new_flag)
            {
                delta.base_flags.push((vidx, old_f));
            }
            let still_overlay = self.vertex_touches_tile_kind(vx, vy, |info| {
                info.is_water() || info.is_mountain()
            });
            if !still_overlay
                && let Some(ov) = self.overlay_height.as_mut()
                && let Some(vidx) = ov.index(vx, vy)
                && let Some(old_o) = ov.set_clamped(vidx, 0.0)
            {
                delta.overlay_heights.push((vidx, old_o));
            }
        }

        let tile_dirty = dirty.map(|d| DirtyRect {
            x0: d.x0.saturating_sub(1),
            y0: d.y0.saturating_sub(1),
            x1: (d.x1 + 1).min(self.width - 1),
            y1: (d.y1 + 1).min(self.height - 1),
        });
        (delta, tile_dirty)
    }

    /// Move a placed actor/start location/object to world `(wx, wy)` (clamped
    /// inside the playable area, with Z snapped to ground).
    pub fn move_placement(&mut self, index: usize, wx: f32, wy: f32) -> EditDelta {
        let [ew, eh] = self.world_extents();
        let margin = self.tile_size();
        let wx = wx.clamp(margin, (ew - margin).max(margin));
        let wy = wy.clamp(margin, (eh - margin).max(margin));
        let z = self.ground_height_at_world(wx, wy);
        let placements = self
            .actors
            .as_mut()
            .map(|a| a.move_placement(index, wx, wy, z))
            .unwrap_or_default();
        EditDelta {
            placements,
            ..Default::default()
        }
    }

    /// Rotate a placed actor/object to `yaw` radians.
    pub fn rotate_placement(&mut self, index: usize, yaw: f32) -> EditDelta {
        let placements = self
            .actors
            .as_mut()
            .and_then(|a| a.rotate_placement(index, yaw))
            .into_iter()
            .collect();
        EditDelta {
            placements,
            ..Default::default()
        }
    }

    /// Assign or clear `ThingState::name` on a placed object/actor (for trigger
    /// targeting via `mi_actor_named`).
    pub fn rename_placement(&mut self, index: usize, new_name: &str) -> Result<EditDelta, String> {
        let actors = self
            .actors
            .as_mut()
            .ok_or_else(|| "Scenario has no placement layer".to_owned())?;
        let changed = actors.rename_placement(index, new_name)?;
        Ok(EditDelta {
            placements: changed.into_iter().collect(),
            ..Default::default()
        })
    }

    /// Delete a deletable placed object/doodad.
    pub fn delete_placement(&mut self, index: usize) -> EditDelta {
        let placements = self
            .actors
            .as_mut()
            .and_then(|a| a.delete_placement(index))
            .into_iter()
            .collect();
        EditDelta {
            placements,
            ..Default::default()
        }
    }

    /// Clone a static prop template (`can_clone()`) at world `(wx, wy)`.
    /// Returns `(new_placement_index, undo_delta)`.
    pub fn clone_placement(
        &mut self,
        template_index: usize,
        wx: f32,
        wy: f32,
        yaw: f32,
    ) -> Result<(usize, EditDelta), String> {
        let [ew, eh] = self.world_extents();
        let margin = self.tile_size();
        let wx = wx.clamp(margin, (ew - margin).max(margin));
        let wy = wy.clamp(margin, (eh - margin).max(margin));
        let z = self.ground_height_at_world(wx, wy);
        let actors = self
            .actors
            .as_mut()
            .ok_or_else(|| "Scenario has no placement layer".to_owned())?;
        let (idx, prior) = actors.clone_placement(template_index, wx, wy, z, yaw)?;
        Ok((
            idx,
            EditDelta {
                placements: vec![(idx, prior)],
                ..Default::default()
            },
        ))
    }

    /// List active `start_loc` placements `(record_index, position)` in order.
    pub fn start_locations(&self) -> Vec<(usize, [f32; 3])> {
        let Some(actors) = &self.actors else {
            return Vec::new();
        };
        actors
            .records()
            .iter()
            .enumerate()
            .filter(|(_, r)| !r.deleted && r.thing_id.eq_ignore_ascii_case("start_loc"))
            .map(|(i, r)| (i, r.position()))
            .collect()
    }

    /// Active placed records (excluding deleted entries).
    pub fn active_placements(&self) -> impl Iterator<Item = (usize, &PlacedRecord)> {
        self.actors
            .iter()
            .flat_map(|a| a.records().iter().enumerate())
            .filter(|(_, r)| !r.deleted)
    }

    // -----------------------------------------------------------------------
    // Trigger & MapStrings editing (unified with EditDelta Undo/Redo)

    /// Execute an arbitrary transactional edit on the [`TriggersLayer`],
    /// returning an [`EditDelta`] for unified Undo/Redo (or rolling back on error).
    pub fn edit_triggers<R>(
        &mut self,
        f: impl FnOnce(&mut TriggersLayer) -> Result<R, String>,
    ) -> Result<(R, EditDelta), String> {
        let mut before = self.triggers.snapshot();
        match f(&mut self.triggers) {
            Ok(res) => {
                let after = self.triggers.snapshot();
                let delta = if before == after {
                    EditDelta::default()
                } else {
                    EditDelta {
                        triggers: Some(before),
                        ..Default::default()
                    }
                };
                Ok((res, delta))
            }
            Err(e) => {
                self.triggers.swap_snapshot(&mut before);
                Err(e)
            }
        }
    }

    pub fn add_trigger(&mut self, name: &str, description: &str) -> (usize, EditDelta) {
        let before = self.triggers.snapshot();
        let idx = self.triggers.add_trigger(name, description);
        (
            idx,
            EditDelta {
                triggers: Some(before),
                ..Default::default()
            },
        )
    }

    pub fn delete_trigger(&mut self, index: usize) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.delete_trigger(index).map(|_| ()))
            .map(|(_, d)| d)
    }

    pub fn duplicate_trigger(&mut self, index: usize) -> Result<(usize, EditDelta), String> {
        self.edit_triggers(|t| t.duplicate_trigger(index))
    }

    pub fn reorder_trigger(&mut self, from: usize, to: usize) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.reorder_trigger(from, to))
            .map(|(_, d)| d)
    }

    pub fn rename_trigger(&mut self, index: usize, name: &str) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.rename_trigger(index, name))
            .map(|(_, d)| d)
    }

    pub fn set_trigger_description(
        &mut self,
        index: usize,
        desc: &str,
    ) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.set_trigger_description(index, desc))
            .map(|(_, d)| d)
    }

    pub fn set_trigger_enabled(
        &mut self,
        index: usize,
        enabled: bool,
    ) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.set_trigger_enabled(index, enabled))
            .map(|(_, d)| d)
    }

    pub fn set_trigger_repeat(
        &mut self,
        index: usize,
        repeat: bool,
    ) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.set_trigger_repeat(index, repeat))
            .map(|(_, d)| d)
    }

    pub fn set_trigger_condition_mode(
        &mut self,
        index: usize,
        mode: ConditionMode,
    ) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.set_trigger_condition_mode(index, mode))
            .map(|(_, d)| d)
    }

    pub fn set_trigger_activation_time(
        &mut self,
        index: usize,
        seconds: f32,
    ) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.set_trigger_activation_time(index, seconds))
            .map(|(_, d)| d)
    }

    pub fn set_trigger_run_immediately(&mut self, index: usize) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.set_trigger_run_immediately(index))
            .map(|(_, d)| d)
    }

    pub fn add_trigger_element(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        opcode: u32,
    ) -> Result<(usize, EditDelta), String> {
        self.edit_triggers(|t| t.add_element(trigger_index, section, opcode))
    }

    pub fn replace_trigger_element(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        element_index: usize,
        new_opcode: u32,
    ) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.replace_element(trigger_index, section, element_index, new_opcode))
            .map(|(_, d)| d)
    }

    pub fn remove_trigger_element(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        element_index: usize,
    ) -> Result<EditDelta, String> {
        self.edit_triggers(|t| {
            t.remove_element(trigger_index, section, element_index)
                .map(|_| ())
        })
        .map(|(_, d)| d)
    }

    pub fn reorder_trigger_element(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        from: usize,
        to: usize,
    ) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.reorder_element(trigger_index, section, from, to))
            .map(|(_, d)| d)
    }

    pub fn invert_trigger_condition(
        &mut self,
        trigger_index: usize,
        condition_index: usize,
    ) -> Result<(bool, EditDelta), String> {
        self.edit_triggers(|t| t.invert_condition(trigger_index, condition_index))
    }

    pub fn set_trigger_parameter(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        element_index: usize,
        param_index: usize,
        value: &TypedParamValue,
    ) -> Result<EditDelta, String> {
        self.edit_triggers(|t| {
            t.set_parameter(trigger_index, section, element_index, param_index, value)
        })
        .map(|(_, d)| d)
    }

    pub fn set_trigger_parameter_raw(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        element_index: usize,
        param_index: usize,
        item_name: &str,
        value: ParameterValue,
    ) -> Result<EditDelta, String> {
        self.edit_triggers(|t| {
            t.set_parameter_raw(
                trigger_index,
                section,
                element_index,
                param_index,
                item_name,
                value,
            )
        })
        .map(|(_, d)| d)
    }

    pub fn set_trigger_localized_text(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        element_index: usize,
        param_index: usize,
        text: &str,
    ) -> Result<(String, EditDelta), String> {
        self.edit_triggers(|t| {
            t.set_localized_parameter_text(trigger_index, section, element_index, param_index, text)
        })
    }

    pub fn set_trigger_variable(&mut self, name: &str, value: f32) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.set_variable(name, value))
            .map(|(_, d)| d)
    }

    pub fn rename_trigger_variable(
        &mut self,
        old_name: &str,
        new_name: &str,
        update_references: bool,
    ) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.rename_variable(old_name, new_name, update_references))
            .map(|(_, d)| d)
    }

    pub fn remove_trigger_variable(&mut self, name: &str) -> EditDelta {
        self.edit_triggers(|t| Ok(t.remove_variable(name)))
            .map(|(_, d)| d)
            .unwrap_or_default()
    }

    pub fn add_timer_condition(
        &mut self,
        trigger_index: usize,
        op: ComparisonOp,
        seconds: f32,
    ) -> Result<(usize, EditDelta), String> {
        self.edit_triggers(|t| t.add_timer_condition(trigger_index, op, seconds))
    }

    pub fn add_countdown_counter_action(
        &mut self,
        trigger_index: usize,
        seconds: f32,
    ) -> Result<(usize, EditDelta), String> {
        self.edit_triggers(|t| t.add_countdown_counter_action(trigger_index, seconds))
    }

    pub fn set_map_string(&mut self, key: &str, text: &str) -> Result<EditDelta, String> {
        self.edit_triggers(|t| t.set_map_string(key, text))
            .map(|(_, d)| d)
    }

    pub fn remove_map_string(&mut self, key: &str) -> EditDelta {
        self.edit_triggers(|t| Ok(t.remove_map_string(key)))
            .map(|(_, d)| d)
            .unwrap_or_default()
    }

    // -----------------------------------------------------------------------
    // Named Map Area (GArea, class 6) editing (unified with EditDelta Undo/Redo)

    /// Add a circular Map Area (`circle_area`) at world `(wx, wy)` with `radius`
    /// metres. Allocates a fresh GTID in `IDMGR` and registers it in `UPDATABLES`.
    pub fn add_circle_area(
        &mut self,
        label: &str,
        wx: f32,
        wy: f32,
        radius: f32,
    ) -> Result<(usize, EditDelta), String> {
        self.add_area_inner(
            label,
            wx,
            wy,
            -std::f32::consts::FRAC_PI_2,
            AreaShape::Circle { radius },
        )
    }

    /// Add a rectangular Map Area (`box_area`) centered at world `(wx, wy)` with
    /// `width` × `height` metres and rotation `yaw` radians.
    pub fn add_box_area(
        &mut self,
        label: &str,
        wx: f32,
        wy: f32,
        width: f32,
        height: f32,
        yaw: f32,
    ) -> Result<(usize, EditDelta), String> {
        self.add_area_inner(label, wx, wy, yaw, AreaShape::Box { width, height })
    }

    fn add_area_inner(
        &mut self,
        label: &str,
        wx: f32,
        wy: f32,
        yaw: f32,
        shape: AreaShape,
    ) -> Result<(usize, EditDelta), String> {
        let _ = shape.to_shape68()?;
        let [ew, eh] = self.world_extents();
        let margin = self.tile_size();
        let wx = wx.clamp(margin, (ew - margin).max(margin));
        let wy = wy.clamp(margin, (eh - margin).max(margin));
        let z = self.ground_height_at_world(wx, wy);
        if self.actors.is_none() {
            return Err("Scenario has no placement layer".into());
        }
        let prev_upd = self.updatables.as_ref().map(UpdatablesLayer::snapshot);
        let upd_id = self
            .updatables
            .as_mut()
            .and_then(UpdatablesLayer::register_area);
        let res = self
            .actors
            .as_mut()
            .unwrap()
            .add_area(label, wx, wy, z, yaw, shape, upd_id);
        match res {
            Ok((idx, prior)) => Ok((
                idx,
                EditDelta {
                    placements: vec![(idx, prior)],
                    updatables: prev_upd.filter(|_| upd_id.is_some()),
                    ..Default::default()
                },
            )),
            Err(e) => {
                if let (Some(u), Some(mut snap)) = (self.updatables.as_mut(), prev_upd) {
                    u.swap_snapshot(&mut snap);
                }
                Err(e)
            }
        }
    }

    /// Move a named Map Area (`GArea`, class 6) to world `(wx, wy)`.
    pub fn move_area(
        &mut self,
        placement_index: usize,
        wx: f32,
        wy: f32,
    ) -> Result<EditDelta, String> {
        let is_area = self
            .actors
            .as_ref()
            .and_then(|a| a.get(placement_index))
            .is_some_and(PlacedRecord::is_area);
        if !is_area {
            return Err(format!("Placement {placement_index} is not a Map Area"));
        }
        Ok(self.move_placement(placement_index, wx, wy))
    }

    /// Resize or change the shape of a named Map Area (`GArea`, class 6).
    pub fn resize_area(
        &mut self,
        placement_index: usize,
        shape: AreaShape,
    ) -> Result<EditDelta, String> {
        let actors = self
            .actors
            .as_mut()
            .ok_or_else(|| "Scenario has no placement layer".to_owned())?;
        let changed = actors.resize_area(placement_index, shape)?;
        Ok(EditDelta {
            placements: changed.into_iter().collect(),
            ..Default::default()
        })
    }

    /// Rotate a named Map Area (`GArea`, class 6) to `yaw` radians.
    pub fn rotate_area(&mut self, placement_index: usize, yaw: f32) -> Result<EditDelta, String> {
        let is_area = self
            .actors
            .as_ref()
            .and_then(|a| a.get(placement_index))
            .is_some_and(PlacedRecord::is_area);
        if !is_area {
            return Err(format!("Placement {placement_index} is not a Map Area"));
        }
        Ok(self.rotate_placement(placement_index, yaw))
    }

    /// Rename a named Map Area's display label (`GArea`, class 6).
    pub fn rename_area(
        &mut self,
        placement_index: usize,
        new_label: &str,
    ) -> Result<EditDelta, String> {
        let actors = self
            .actors
            .as_mut()
            .ok_or_else(|| "Scenario has no placement layer".to_owned())?;
        let changed = actors.rename_area(placement_index, new_label, None)?;
        Ok(EditDelta {
            placements: changed.into_iter().collect(),
            ..Default::default()
        })
    }

    /// Delete a named Map Area (`GArea`, class 6). When `force` is `false`,
    /// refuses deletion if any trigger references this area's GTID (matching
    /// native `54C200` protection).
    pub fn delete_area(
        &mut self,
        placement_index: usize,
        force: bool,
    ) -> Result<EditDelta, String> {
        let gtid = {
            let actors = self
                .actors
                .as_ref()
                .ok_or_else(|| "Scenario has no placement layer".to_owned())?;
            let rec = actors
                .get(placement_index)
                .ok_or_else(|| format!("Placement index {placement_index} out of bounds"))?;
            if !rec.is_area() {
                return Err(format!("Placement {placement_index} is not a Map Area"));
            }
            rec.serialized_id
        };
        if !force {
            let refs = self.triggers.triggers_referencing_area(gtid);
            if !refs.is_empty() {
                let names: Vec<String> = refs.into_iter().map(|(_, _, n)| n).collect();
                return Err(format!(
                    "Area (GTID {gtid}) is referenced by trigger(s): {}",
                    names.join(", ")
                ));
            }
        }
        let actors = self.actors.as_mut().unwrap();
        let Some((idx, prior, upd_id)) = actors.delete_area(placement_index)? else {
            return Ok(EditDelta::default());
        };
        let mut prev_upd = None;
        if let (Some(u), Some(uid)) = (self.updatables.as_mut(), upd_id)
            && uid >= 0
            && u.supports_area_registration()
        {
            let snap = u.snapshot();
            u.unregister_area(uid);
            prev_upd = Some(snap);
        }
        Ok(EditDelta {
            placements: vec![(idx, prior)],
            updatables: prev_upd,
            ..Default::default()
        })
    }

    /// Apply `delta` in-place, swapping every stored field with the document's
    /// previous state. Calling this once undoes a stroke; calling it again
    /// redoes the exact same stroke. Returns the affected tile bounding box.
    pub fn apply_delta(&mut self, delta: &mut EditDelta) -> Option<DirtyRect> {
        let mut tile_dirty: Option<DirtyRect> = None;
        let mut vert_dirty: Option<DirtyRect> = None;
        let w = self.width;

        for (idx, var) in &mut delta.tiles {
            if let Some(prev) = self.set_tile_raw(*idx, *var) {
                *var = prev;
                let (tx, ty) = (*idx % w, *idx / w);
                match &mut tile_dirty {
                    Some(d) => d.include(tx, ty),
                    None => tile_dirty = Some(DirtyRect::single(tx, ty)),
                }
            }
        }
        for (idx, area) in &mut delta.tile_areas {
            if let Some(prev) = self.set_tile_area(*idx, *area) {
                *area = prev;
                let (tx, ty) = (*idx % w, *idx / w);
                match &mut tile_dirty {
                    Some(d) => d.include(tx, ty),
                    None => tile_dirty = Some(DirtyRect::single(tx, ty)),
                }
            }
        }
        if let Some(base) = self.base_height.as_mut() {
            let bw = base.width;
            for (idx, bits) in &mut delta.base_heights {
                if let Some(prev) = base.set_bits(*idx, *bits) {
                    *bits = prev;
                    let (vx, vy) = (*idx % bw, *idx / bw);
                    match &mut vert_dirty {
                        Some(d) => d.include(vx, vy),
                        None => vert_dirty = Some(DirtyRect::single(vx, vy)),
                    }
                }
            }
            for (idx, flag) in &mut delta.base_flags {
                if let Some(prev) = base.set_flag(*idx, *flag) {
                    *flag = prev;
                    let (vx, vy) = (*idx % bw, *idx / bw);
                    match &mut vert_dirty {
                        Some(d) => d.include(vx, vy),
                        None => vert_dirty = Some(DirtyRect::single(vx, vy)),
                    }
                }
            }
        }
        if let Some(ov) = self.overlay_height.as_mut() {
            let ow = ov.width;
            for (idx, bits) in &mut delta.overlay_heights {
                if let Some(prev) = ov.set_bits(*idx, *bits) {
                    *bits = prev;
                    let (vx, vy) = (*idx % ow, *idx / ow);
                    match &mut vert_dirty {
                        Some(d) => d.include(vx, vy),
                        None => vert_dirty = Some(DirtyRect::single(vx, vy)),
                    }
                }
            }
        }
        if let Some(actors) = self.actors.as_mut() {
            for (idx, state) in &mut delta.placements {
                actors.swap_state(*idx, state);
            }
        }
        if let Some(snap) = delta.triggers.as_mut() {
            self.triggers.swap_snapshot(snap);
        }
        if let (Some(u), Some(snap)) = (self.updatables.as_mut(), delta.updatables.as_mut()) {
            u.swap_snapshot(snap);
        }
        if let (Some(sun), Some(snap)) = (self.sun.as_mut(), delta.sun.as_mut()) {
            sun.swap_snapshot(snap);
        }

        let expanded_tile = tile_dirty.map(|d| DirtyRect {
            x0: d.x0.saturating_sub(1),
            y0: d.y0.saturating_sub(1),
            x1: (d.x1 + 1).min(self.width.saturating_sub(1)),
            y1: (d.y1 + 1).min(self.height.saturating_sub(1)),
        });
        let from_verts = vert_dirty.map(|r| self.vertex_dirty_to_tiles(r));
        DirtyRect::union(expanded_tile, from_verts)
    }

    /// Preserve all uninterpreted parts of the map and validate every edited
    /// chunk through the archive and native readers before returning `.RMP` bytes.
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        let passability_changed = self.passability_changed();
        let terrain_dirty = self.changes > 0 || self.tile_area_changes > 0 || passability_changed;
        let terrain_bytes = if terrain_dirty {
            let mut terrain = if passability_changed {
                let mut buf = Vec::with_capacity(self.suffix_offset + DISABLED_AUXILIARY_TAIL.len());
                buf.extend_from_slice(&self.chunks[self.terrain].bytes[..self.suffix_offset]);
                buf.extend_from_slice(&DISABLED_AUXILIARY_TAIL);
                buf
            } else {
                self.chunks[self.terrain].bytes.clone()
            };
            let var_len = if self.stride == 6 { 1 } else { 2 };
            for i in 0..self.cells.len() {
                let at = self.tile_offset + i * self.stride;
                if self.original[i] != self.cells[i] {
                    terrain[at..at + var_len]
                        .copy_from_slice(&self.cells[i].to_le_bytes()[..var_len]);
                }
                if self.original_tile_areas[i] != self.tile_areas[i] {
                    // Water area ID (`byte_2c`) sits at offset +4 in both v6 and v7 tile records.
                    terrain[at + 4] = self.tile_areas[i];
                }
            }
            Some(terrain)
        } else {
            None
        };

        let base_bytes = self
            .base_height
            .as_ref()
            .filter(|h| h.changes() > 0)
            .map(HeightLayer::encode);
        let overlay_bytes = self
            .overlay_height
            .as_ref()
            .filter(|h| h.changes() > 0)
            .map(HeightLayer::encode);

        let heights_changed = self.height_changes() > 0;
        let actors_dirty =
            self.actors.as_ref().is_some_and(|a| a.changes() > 0) || heights_changed;
        let encoded_actors = if actors_dirty {
            self.actors.as_ref().map(|a| {
                a.encode(
                    |wx, wy| self.original_ground_height_at_world(wx, wy),
                    |wx, wy| self.ground_height_at_world(wx, wy),
                    heights_changed,
                )
            })
        } else {
            None
        };

        let triggers_bytes = self
            .triggers
            .is_triggers_dirty()
            .then(|| self.triggers.encode_triggers());
        let mapstrings_bytes = self
            .triggers
            .is_mapstrings_dirty()
            .then(|| self.triggers.encode_mapstrings());
        let updatables_bytes = self
            .updatables
            .as_ref()
            .filter(|u| u.is_dirty())
            .map(UpdatablesLayer::encode);
        let sun_bytes = self
            .sun
            .as_ref()
            .filter(|s| s.is_dirty())
            .map(SunState::encode);

        let mut sources: Vec<_> = self
            .chunks
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let payload: &[u8] = if i == self.terrain
                    && let Some(buf) = terrain_bytes.as_deref()
                {
                    buf
                } else if self.height_map_chunk == Some(i)
                    && let Some(buf) = base_bytes.as_deref()
                {
                    buf
                } else if self.mountain_map_chunk == Some(i)
                    && let Some(buf) = overlay_bytes.as_deref()
                {
                    buf
                } else if self.dynamic_things_chunk == Some(i)
                    && let Some((dt, _, _)) = encoded_actors.as_ref()
                {
                    dt
                } else if self.dynamic_things_index_chunk == Some(i)
                    && let Some((_, dti, _)) = encoded_actors.as_ref()
                {
                    dti
                } else if self.idmgr_chunk == Some(i)
                    && let Some((_, _, idmgr)) = encoded_actors.as_ref()
                {
                    idmgr
                } else if self.triggers_chunk == Some(i)
                    && let Some(buf) = triggers_bytes.as_deref()
                {
                    buf
                } else if self.mapstrings_chunk == Some(i)
                    && let Some(buf) = mapstrings_bytes.as_deref()
                {
                    buf
                } else if self.updatables_chunk == Some(i)
                    && let Some(buf) = updatables_bytes.as_deref()
                {
                    buf
                } else if self.sun_chunk == Some(i)
                    && let Some(buf) = sun_bytes.as_deref()
                {
                    buf
                } else {
                    &c.bytes
                };
                ChunkSource {
                    name: &c.directory.name,
                    compressed: c.encoding == Encoding::Zlib,
                    payload,
                }
            })
            .collect();

        if self.triggers_chunk.is_none()
            && let Some(buf) = triggers_bytes.as_deref()
        {
            let at = canonical_insert_index(&sources, "TRIGGERS");
            sources.insert(
                at,
                ChunkSource {
                    name: "TRIGGERS",
                    compressed: true,
                    payload: buf,
                },
            );
        }
        if self.mapstrings_chunk.is_none()
            && let Some(buf) = mapstrings_bytes.as_deref()
        {
            let at = canonical_insert_index(&sources, "MAPSTRINGS");
            sources.insert(
                at,
                ChunkSource {
                    name: "MAPSTRINGS",
                    compressed: true,
                    payload: buf,
                },
            );
        }

        let bytes = write_map("edited.rmp", &sources, self.stale_flag_bits).map_err(err)?;
        let archive = MapArchive::from_bytes(bytes.clone()).map_err(err)?;

        let decoded_terrain = archive.decode_chunk("TERRAIN", MAX_DECODED).map_err(err)?;
        let t = TerrainChunk::decode(&decoded_terrain).map_err(err)?;
        if !t
            .tiles
            .iter()
            .map(|tile| tile.variation_index())
            .eq(self.cells.iter().copied())
            || !t
                .tiles
                .iter()
                .map(|tile| tile.byte_2c())
                .eq(self.tile_areas.iter().copied())
        {
            return Err("Terrain verification failed".into());
        }
        if let Some(base) = &self.base_height {
            let chunk = archive.decode_chunk("HEIGHT_MAP", MAX_DECODED).map_err(err)?;
            let decoded = HeightLayer::decode(&chunk.bytes, self.world_extents_bits)?;
            if decoded.heights().iter().map(|v| v.to_bits()).ne(base.heights().iter().map(|v| v.to_bits()))
                || decoded.flags() != base.flags()
            {
                return Err("Heightmap verification failed".into());
            }
        }
        if let Some(ov) = &self.overlay_height {
            let chunk = archive
                .decode_chunk("MOUNTAIN_HEIGHT_MAP", MAX_DECODED)
                .map_err(err)?;
            let decoded = HeightLayer::decode(&chunk.bytes, self.world_extents_bits)?;
            if decoded.heights().iter().map(|v| v.to_bits()).ne(ov.heights().iter().map(|v| v.to_bits()))
                || decoded.flags() != ov.flags()
            {
                return Err("Mountain/water overlay heightmap verification failed".into());
            }
        }
        if encoded_actors.is_some() {
            let dt = archive.decode_chunk("DYNAMIC_THINGS", MAX_DECODED).map_err(err)?;
            let dti = archive
                .decode_chunk("DYNAMIC_THINGS_INDEX", MAX_DECODED)
                .map_err(err)?;
            let idmgr_chunk = archive.decode_chunk("IDMGR", MAX_DECODED).map_err(err)?;
            let inv = Inventory::from_chunks(dt, dti).map_err(err)?;
            let idmgr = IdManagerState::decode(&idmgr_chunk).map_err(err)?;
            if inv
                .placements
                .iter()
                .any(|p| !idmgr.generation_matches(p.serialized_id))
            {
                return Err("Placement ID manager verification failed".into());
            }
        }
        if triggers_bytes.is_some() {
            let chunk = archive.decode_chunk("TRIGGERS", MAX_DECODED).map_err(err)?;
            let decoded = TriggersChunk::decode(&chunk.bytes, LocalizationMode::External)?;
            if decoded != *self.triggers.chunk() {
                return Err("Trigger chunk verification failed".into());
            }
        }
        if mapstrings_bytes.is_some() {
            let chunk = archive.decode_chunk("MAPSTRINGS", MAX_DECODED).map_err(err)?;
            let decoded = MapStringsLayer::decode(&chunk.bytes, "English")?;
            if decoded.entries() != self.triggers.map_strings().entries() {
                return Err("MAPSTRINGS verification failed".into());
            }
        }
        if updatables_bytes.is_some() {
            let chunk = archive.decode_chunk("UPDATABLES", MAX_DECODED).map_err(err)?;
            let _ = UpdatablesLayer::decode(&chunk.bytes, self.world_version)?;
        }
        if sun_bytes.is_some() {
            let chunk = archive.decode_chunk("SUN", MAX_DECODED).map_err(err)?;
            let decoded = SunState::decode(&chunk.bytes)?;
            if decoded.encode() != sun_bytes.as_deref().unwrap() {
                return Err("SUN lighting verification failed".into());
            }
        }
        Ok(bytes)
    }
}

/// The profile's map folder is chosen by the game. No separators, dots or
/// device names are accepted. Never replace an existing file, even on a race.
pub fn save_as(folder: &Path, title: &str, bytes: &[u8]) -> Result<(), String> {
    let upper = title.to_ascii_uppercase();
    if title.is_empty()
        || title.len() > 32
        || !title
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        || matches!(upper.as_str(), "CON" | "PRN" | "NUL" | "AUX")
        || (upper.len() == 4
            && (upper.starts_with("LPT") || upper.starts_with("COM"))
            && upper.as_bytes()[3].is_ascii_digit())
    {
        return Err("Use 1-32 letters, numbers, dashes or underscores".into());
    }
    fs::create_dir_all(folder).map_err(err)?;
    let path = folder.join(format!("{title}.RMP"));
    let mut file = fs::File::create_new(&path).map_err(err)?;
    if let Err(e) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(err(e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_as_never_replaces_or_leaves_the_directory() {
        let dir = std::env::temp_dir().join(format!(
            "aa-editor-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        for bad in [
            "",
            ".",
            "CON",
            "coM1",
            "LPT2",
            "../elsewhere",
            "x/y",
            "x\\y",
            "foo.rmp",
            "a:b",
        ] {
            assert!(save_as(&dir, bad, b"blocked").is_err());
        }
        assert!(!dir.exists());
        save_as(&dir, "Map_01", b"first").unwrap();
        assert!(save_as(&dir, "Map_01", b"second").is_err());
        let out = dir.join("Map_01.RMP");
        assert_eq!(fs::read(&out).unwrap(), b"first");
        fs::remove_file(out).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    #[ignore = "requires AA_GAME_ROOT containing extracted scenario maps"]
    fn terrain_changes_only_the_selected_variation_in_each_scenario() {
        let dir = std::path::PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap())
            .join("reconstruction/assets/original/Data/Maps");
        let mut tested = 0;
        for item in fs::read_dir(dir).unwrap() {
            let path = item.unwrap().path();
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("rmp"))
            {
                continue;
            }
            let bytes = fs::read(&path).unwrap();
            let mut d = Document::open(bytes, |name| !name.contains("river")).unwrap();
            let (i, old) = d
                .cells
                .iter()
                .copied()
                .enumerate()
                .find(|&(_, v)| d.editable(v))
                .unwrap();
            let brush = d
                .cells
                .iter()
                .copied()
                .find(|&v| v != old && d.editable(v))
                .unwrap();
            assert_eq!(d.paint(usize::MAX, brush), None);
            assert_eq!(d.paint(i, old), None);
            if let Some(water) = d.cells.iter().copied().position(|v| !d.editable(v)) {
                assert_eq!(d.paint(water, brush), None);
                assert_eq!(d.paint(i, d.cells[water]), None);
            }
            assert_eq!(d.paint(i, brush), Some(old));
            assert_eq!(d.changes(), 1);
            let edited = Document::open(d.encode().unwrap(), |_| true).unwrap();
            assert_eq!(d.cells(), edited.cells());
            let off = d.tile_offset + d.stride * i;
            let len = if d.stride == 6 { 1 } else { 2 };
            for (n, (a, b)) in d.chunks.iter().zip(&edited.chunks).enumerate() {
                assert_eq!(a.directory.name, b.directory.name);
                assert_eq!(a.encoding, b.encoding);
                if n == d.terrain {
                    assert!(
                        a.bytes[..off] == b.bytes[..off]
                            && a.bytes[off + len..] == b.bytes[off + len..]
                    );
                } else {
                    assert!(a.bytes == b.bytes);
                }
            }
            assert_eq!(d.paint(i, old), Some(brush));
            assert_eq!(d.changes(), 0);
            tested += 1;
        }
        assert!(tested > 0);
        eprintln!("Edited and reloaded {tested} scenarios");
    }
}
