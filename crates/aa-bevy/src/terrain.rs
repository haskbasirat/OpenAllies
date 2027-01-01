//! Terrain layers for Bevy. Same layer planning as the wgpu client's
//! `terrain_render::build_parts` (original transition masks, native layer
//! priorities); only the output is shaped for Bevy meshes.
use aa_assets::{PreparedTerrain, TerrainLayerInput, TerrainLayerPlanner, TerrainMap, TerrainTextureLayer};
use anyhow::{Context, Result};
use bevy::prelude::{Res, ResMut, Resource, Vec2};
use rayon::prelude::*;
use serde::Deserialize;
use std::collections::BTreeMap;
mod atlas;
mod pool;
mod surface;
pub use atlas::{batch_transitions, pack_terrain_arrays};
pub(crate) use pool::GroundPool;
pub(crate) use surface::{Surface, building_pad, world_building_pads};

/// Terrain +4C starts at the biome's maximum speed (724D6C). The cloud
/// shadow and the water use the same accumulated UV displacement (+50/+54).
#[derive(Resource, Default)]
pub(crate) struct CloudScroll {
    rng: aa_simulation::NativeRng,
    tick: u64,
    speed: f32,
    position: Vec2,
    pub offset: Option<Vec2>,
}

impl CloudScroll {
    pub(crate) fn speed(&self) -> f32 {
        self.speed
    }

    fn sample(&mut self, maps: &crate::look::GroundMaps, tick: u64, fraction: f32) -> Vec2 {
        if tick < self.tick {
            *self = Self::default();
        }
        let [min, max] = maps.cloud_velocity;
        if self.tick == 0 {
            self.speed = max;
        }
        // 71E020: signed random acceleration, clamp velocity, then move.
        // Subdivide each 16 Hz sim tick into 4 deterministic 64 Hz steps to
        // match the native ~60 Hz render-frame step variance without depending
        // on host frame rate or touching the simulation RNG.
        const SUBSTEPS: u32 = 4;
        let sub_dt = aa_play::DT / SUBSTEPS as f32;
        while self.tick < tick {
            for _ in 0..SUBSTEPS {
                let unit = self.rng.next_u32() as f32 / 4_294_967_296.0;
                let delta = (2.0 * unit - 1.0) * maps.cloud_acceleration * sub_dt;
                self.speed = (self.speed + delta).clamp(min, max);
                self.position += maps.cloud_motion * (self.speed * sub_dt);
            }
            self.tick += 1;
        }
        (self.position + maps.cloud_motion * (self.speed * fraction * aa_play::DT)).fract_gl()
    }
}

/// Use the same tick and interpolation as the camera (43AB30). Menu time
/// and paused frames contribute no movement. A restored battle catches up
/// to its saved tick on the first frame without touching the simulation RNG.
pub(crate) fn scroll_clouds(
    battle: Option<Res<crate::session::Battle>>,
    maps: Option<Res<crate::scene::ActiveGroundMaps>>,
    scroll: Option<ResMut<CloudScroll>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::SCENERY);
    let (Some(battle), Some(maps), Some(mut scroll)) = (battle, maps, scroll) else { return };
    if maps.0.cloud.is_none() {
        return;
    }
    let offset = scroll.sample(&maps.0, battle.world.tick, crate::session::tick_fraction(&battle));
    // Sub-0.01-texel motion does not visibly change the 128x128 cloud shadow
    // map; `graphics_modern::update_modern_scene_buffer` uploads `scroll.offset`
    // together with the shared `ModernSceneGpu` buffer.
    if scroll.offset.is_none_or(|prev| (offset - prev).length_squared() >= 1e-9) {
        scroll.offset = Some(offset);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_scroll_replays_skipped_ticks_and_freezes_on_a_pause() {
        let maps = crate::look::GroundMaps {
            cloud_velocity: [0.3, 0.6],
            cloud_acceleration: 0.02,
            cloud_motion: Vec2::new(1.0, 0.5).normalize() / 128.0,
            ..Default::default()
        };
        let mut live = CloudScroll::default();
        assert_eq!(live.sample(&maps, 0, 0.0), Vec2::ZERO);
        assert_eq!(live.speed, 0.6);
        for tick in 1..=2048 {
            let before = live.speed;
            live.sample(&maps, tick, 0.5);
            assert!((0.3..=0.6).contains(&live.speed));
            assert!((live.speed - before).abs() <= maps.cloud_acceleration * aa_play::DT + f32::EPSILON);
        }
        let paused = live.sample(&maps, 2048, 0.75);
        let rng = live.rng;
        assert_eq!(live.sample(&maps, 2048, 0.75), paused);
        assert_eq!(live.rng, rng);
        let mut fast = CloudScroll::default();
        assert_eq!(fast.sample(&maps, 2048, 0.75), paused);
        assert_eq!(fast.sample(&maps, 0, 0.0), Vec2::ZERO);
        assert_eq!(fast.sample(&maps, 2048, 0.75), paused);
    }

    #[test]
    fn constant_cloud_speed_wraps_in_both_directions() {
        let maps = crate::look::GroundMaps {
            cloud_velocity: [0.5, 0.5],
            cloud_motion: Vec2::new(-0.25, 0.5),
            ..Default::default()
        };
        let mut scroll = CloudScroll::default();
        let at = scroll.sample(&maps, aa_play::TICKS_PER_SECOND as u64 * 5, 0.0);
        assert_eq!(at, Vec2::new(0.375, 0.25));
    }
}

#[derive(Deserialize)]
struct Variation {
    canonical: String,
    priority: i32,
    texture: String,
    width: f32,
    height: f32,
}
#[derive(Deserialize)]
struct Metadata {
    schema: u32,
    variants: BTreeMap<String, Variation>,
    biomes: BTreeMap<String, Vec<String>>,
    transition_sets: BTreeMap<String, String>,
    texels_per_meter: u32,
}
/// A single building pad used to replace several multi-megabyte terrain
/// meshes on large maps. Limit the upload area without changing tessellation.
fn chunk_cells(width: u32, height: u32) -> u16 {
    if width.max(height) >= 256 { 64 } else { 128 }
}

// TERRAIN_LAYER packs the array index (0..15), surface kind (16..19),
// local water level (20..27) and array selector (31). The extra data is
// read only by Modern shading. Neither UV set nor the tile order changes.
fn surface_bits(texture: &str) -> u32 {
    let path = texture.rsplit(['/', '\\']).next().unwrap_or(texture).to_ascii_lowercase();
    let kind = if path.contains("road") || path.contains("pave") || path.contains("urban") || path.contains("city") {
        6
    } else if path.contains("farm") || path.contains("field") || path.contains("crop") {
        7
    } else if path.contains("snow") || path.contains("glacier") {
        3
    } else if path.contains("forest") || path.contains("jungle") {
        2
    } else if path.contains("grass") || path.contains("meadow") {
        1
    } else if path.contains("sand") || path.contains("dune") || path.contains("beach") {
        4
    } else if path.contains("shore") {
        9
    } else if path.contains("savannah") || path.contains("scrub") {
        8
    } else if path.contains("mud") || path.contains("dirt") || path.contains("marsh") {
        5
    } else {
        0
    };
    kind << 16
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct BatchKey {
    slot: u8,
    chunk_x: u16,
    chunk_y: u16,
    palette: u32,
    mask: u8,
    transition_set: usize,
}

pub struct Mask {
    pub texture: String,
    pub rows: [[f32; 4]; 2],
}
/// One terrain layer batch, drawn in slot order (later slots on top).
pub struct Draw {
    chunk: [u16; 2],
    pub slot: u8,
    pub overlay_order: usize,
    pub texture: Option<String>,
    pub array_tex: Option<(String, Option<String>)>,
    pub color: [f32; 4],
    pub mask: Option<Mask>,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub cell_uvs: Vec<[f32; 2]>,
    pub layers: Vec<u32>,
    pub indices: Vec<u32>,
}

pub fn build(map: &TerrainMap, terrain: &PreparedTerrain) -> Result<Vec<Draw>> {
    let metadata: Metadata = serde_json::from_str(include_str!(
        "../../../research/phase6-terrain/terrain-render-metadata.json"
    ))?;
    anyhow::ensure!(metadata.schema == 1, "terrain metadata schema mismatch");
    let planner = TerrainLayerPlanner::bundled()?;
    let mut canonical = BTreeMap::new();
    let mut inputs = BTreeMap::new();
    for (&id, palette) in &map.palette {
        if let Some(v) = metadata.variants.get(&palette.id) {
            let representative = *canonical.entry(v.canonical.clone()).or_insert(id);
            inputs.insert(id, TerrainLayerInput { palette_index: representative, priority: v.priority });
        }
    }
    let set_names = map.biomes.first().and_then(|b| metadata.biomes.get(b));
    let sets_agree = set_names.is_some_and(|sets| {
        !sets.is_empty() && map.biomes.iter().all(|b| metadata.biomes.get(b) == Some(sets))
    });
    let prefixes: Vec<&String> = if sets_agree {
        set_names
            .unwrap()
            .iter()
            .map(|name| metadata.transition_sets.get(name).context("missing TransitionSet"))
            .collect::<Result<_>>()?
    } else {
        Vec::new()
    };
    let width = map.width as usize;
    let planned: Vec<Option<Vec<TerrainTextureLayer>>> = map
        .tiles
        .par_iter()
        .enumerate()
        .map(|(index, &id)| {
            let (x, y) = (index % width, index / width);
            if prefixes.is_empty() || x == 0 || y == 0 || x + 1 == width || y + 1 == map.height as usize {
                return None;
            }
            let mut grid = [*inputs.get(&id)?; 9];
            for (i, entry) in grid.iter_mut().enumerate() {
                let neighbor = map.tiles[(y + i / 3 - 1) * width + x + i % 3 - 1];
                *entry = *inputs.get(&neighbor)?;
            }
            planner.plan(grid).ok()
        })
        .collect();
    let mut batches = BTreeMap::<BatchKey, Draw>::new();
    for (index, plan) in planned.into_iter().enumerate() {
        let layers = plan.unwrap_or_else(|| {
            vec![TerrainTextureLayer {
                palette_index: map.tiles[index],
                priority: i32::MIN,
                neighbor_mask: 0,
                transition: None,
            }]
        });
        let (x, y) = ((index % width) as i32, (index / width) as i32);
        let set_index = if prefixes.is_empty() {
            0
        } else {
            aa_assets::terrain_transition_set_index([x, y], map.width as i32, prefixes.len())?
        };
        let cells = chunk_cells(map.width as u32, map.height as u32);
        let chunk_x = (x as u16) / cells;
        let chunk_y = (y as u16) / cells;
        let mut overlay_slot = 0u8;
        for layer in layers {
            let palette = &map.palette[&layer.palette_index];
            let variation = metadata.variants.get(&palette.id);
            let texture = variation.map(|v| v.texture.clone()).or_else(|| palette.texture.clone());
            let dims = variation
                .map(|v| [v.width, v.height])
                .unwrap_or([palette.width.unwrap_or(8.0), palette.height.unwrap_or(8.0)]);
            let mask_rows = layer
                .transition
                .as_ref()
                .map(|m| -> Result<(String, [[f32; 4]; 2])> {
                    let original = format!("{}{}", prefixes[set_index], m.filename_suffix());
                    let stem = original.strip_suffix(".tga").context("transition suffix")?;
                    Ok((
                        format!("/assets/converted/textures/{stem}.png"),
                        m.compositor_rows((metadata.texels_per_meter as f32 * map.cell_size) as u32)?,
                    ))
                })
                .transpose()?;
            let slot = if mask_rows.is_some() {
                overlay_slot = overlay_slot.saturating_add(1);
                overlay_slot
            } else {
                0
            };
            let key = BatchKey {
                slot,
                chunk_x,
                chunk_y,
                palette: layer.palette_index,
                mask: layer.transition.as_ref().map_or(0, |m| m.base_mask),
                transition_set: set_index,
            };
            let color = if texture.is_some() {
                [1.0; 4]
            } else {
                let c = palette.color;
                [c[0], c[1], c[2], 1.0]
            };
            // Pre-transform mask UVs on CPU so all 8 mask rotations/flips share one batch & material.
            let mask = mask_rows.as_ref().map(|(tex, _)| Mask {
                texture: tex.clone(),
                rows: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]],
            });
            let draw = batches.entry(key).or_insert_with(|| Draw {
                chunk: [chunk_x, chunk_y],
                slot,
                overlay_order: slot as usize,
                texture: texture.clone(),
                array_tex: None,
                color,
                mask,
                positions: Vec::new(),
                normals: Vec::new(),
                uvs: Vec::new(),
                cell_uvs: Vec::new(),
                layers: Vec::new(),
                indices: Vec::new(),
            });
            let first = u32::try_from(draw.positions.len())?;
            for (corner, v) in terrain.vertices[index * 4..index * 4 + 4].iter().enumerate() {
                draw.positions.push(v.position);
                draw.normals.push(v.normal);
                draw.uvs.push([v.position[0] / dims[0], 1.0 + v.position[2] / dims[1]]);
                let cu = (corner % 2) as f32;
                let cv = 1.0 - (corner / 2) as f32;
                let uv_b = match &mask_rows {
                    Some((_, rows)) => [
                        cu * rows[0][0] + cv * rows[0][1] + rows[0][2],
                        cu * rows[1][0] + cv * rows[1][1] + rows[1][2],
                    ],
                    None => [cu, cv],
                };
                draw.cell_uvs.push(uv_b);
            }
            draw.indices.extend([first, first + 1, first + 2, first + 1, first + 3, first + 2]);
        }
    }
    Ok(batches.into_values().collect())
}
