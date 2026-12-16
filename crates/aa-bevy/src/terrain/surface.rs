//! The visual heightfield (431BC0) samples the ground at TerrainQuadSize
//! spacing. A texture tile is still two metres even when it covers four
//! visual quads. Keep one scalar lattice shared by all terrain layers.
use super::Draw;
use aa_play::map::NativeTerrain;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::{Mesh, Vec3};
use rayon::prelude::*;

pub(crate) struct Surface {
    heights: Vec<f32>,
    cols: usize,
    per_tile: usize,
    pub(crate) step: f32,
}

impl Surface {
    pub(crate) fn new(map: &aa_play::GameMap, tiles: &aa_assets::TerrainMap, step: i32) -> Option<Self> {
        if (map.width, map.height, map.cell_size) != (tiles.width, tiles.height, tiles.cell_size) {
            return None;
        }
        let native = map.native_terrain.as_deref()?;
        if (native.tile_width, native.tile_height) != (tiles.width as i32, tiles.height as i32) {
            return None;
        }
        Self::sample(native, tiles.cell_size, step)
    }

    /// Focus markers use the exact visual vertices, including at the map rim.
    pub(crate) fn corner(&self, x: f32, z: f32) -> f32 {
        let rows = self.heights.len() / self.cols;
        let x = ((x / self.step).round().max(0.0) as usize).min(self.cols - 1);
        let y = (((-z) / self.step).round().max(0.0) as usize).min(rows - 1);
        self.heights[y * self.cols + x]
    }

    /// Visual heightfield normal (4316A0) at a visual grid corner, so lit
    /// ground decals shade identically to the terrain surface underneath.
    pub(crate) fn normal_at(&self, x: f32, z: f32) -> Vec3 {
        let rows = self.heights.len() / self.cols;
        let xi = ((x / self.step).round().max(0.0) as usize).min(self.cols - 1);
        let yi = (((-z) / self.step).round().max(0.0) as usize).min(rows - 1);
        Vec3::from_array(self.normal(yi * self.cols + xi, xi))
    }

    fn sample(native: &NativeTerrain, cell: f32, step: i32) -> Option<Self> {
        // Fall back to the prepared mesh for nonstandard tile layouts.
        if cell != 2.0 || native.tile_shift != 1 || !matches!(step, 1 | 2) {
            return None;
        }
        let per_tile = 2 / step as usize;
        let cols = native.tile_width as usize * per_tile + 1;
        let rows = native.tile_height as usize * per_tile + 1;
        let step = step as f32;
        let mut heights = vec![0.; cols * rows];
        heights.par_chunks_mut(cols).enumerate().for_each(|(y, row)| {
            for (x, height) in row.iter_mut().enumerate() {
                *height = native.ground(x as f32 * step, y as f32 * step);
            }
        });
        Some(Self { heights, cols, per_tile, step })
    }

    /// Same inclusive tile bounds (including the normal halo) as follow_ground.
    pub(crate) fn refresh(&mut self, native: &NativeTerrain, [x0, y0, x1, y1]: [i32; 4]) {
        let n = self.per_tile;
        for y in y0 as usize * n..=(y1 + 1) as usize * n {
            for x in x0 as usize * n..=(x1 + 1) as usize * n {
                self.heights[y * self.cols + x] = native.ground(x as f32 * self.step, y as f32 * self.step);
            }
        }
    }

    /// 4316A0 clamps neighbour indices at the edges and uses 4 * step
    /// (9FD59C) for the vertical component. Native XYZ becomes render XZ-Y.
    fn normal(&self, idx: usize, x: usize) -> [f32; 3] {
        let left = if x == 0 { idx } else { idx - 1 };
        let right = if x + 1 == self.cols { idx } else { idx + 1 };
        let below = if idx < self.cols { idx } else { idx - self.cols };
        let above = if idx + self.cols >= self.heights.len() { idx } else { idx + self.cols };
        Vec3::new(
            self.heights[left] - self.heights[right],
            4. * self.step,
            self.heights[above] - self.heights[below],
        ).normalize().to_array()
    }

    /// Only the GPU mesh is subdivided. The editable corner arrays stay
    /// compact. The four quads share nine vertices and keep 71B610's diagonal.
    pub(crate) fn mesh(&self, draw: &Draw) -> Mesh {
        let n = self.per_tile;
        let stride = n + 1;
        let tiles = draw.positions.len() / 4;
        let capacity = tiles * stride * stride;
        let mut positions = Vec::with_capacity(capacity);
        let mut normals = Vec::with_capacity(capacity);
        let mut uvs = Vec::with_capacity(capacity);
        let mut mask_uvs = Vec::with_capacity(capacity);
        let mut indices = Vec::with_capacity(tiles * n * n * 6);
        for (tile, corners) in draw.positions.chunks_exact(4).enumerate() {
            let x0 = (corners[0][0] / self.step) as usize;
            let y0 = (-corners[0][2] / self.step) as usize;
            let first = positions.len() as u32;
            for y in 0..=n {
                for x in 0..=n {
                    let idx = (y0 + y) * self.cols + x0 + x;
                    positions.push([(x0 + x) as f32 * self.step, self.heights[idx], -((y0 + y) as f32) * self.step]);
                    normals.push(self.normal(idx, x0 + x));
                    // Both UV transforms are affine, including rotated and
                    // reflected masks that have already moved into the atlas.
                    let interpolate = |values: &[[f32; 2]]| -> [f32; 2] {
                        let base = tile * 4;
                        let u = x as f32 / n as f32;
                        let v = y as f32 / n as f32;
                        std::array::from_fn(|k| {
                            let a = values[base][k];
                            a + (values[base + 1][k] - a) * u + (values[base + 2][k] - a) * v
                        })
                    };
                    uvs.push(interpolate(&draw.uvs));
                    mask_uvs.push(interpolate(&draw.cell_uvs));
                    if x < n && y < n {
                        let a = first + (y * stride + x) as u32;
                        let b = a + stride as u32;
                        indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
                    }
                }
            }
        }
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, mask_uvs);
        mesh.insert_indices(Indices::U32(indices));
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    fn saddle() -> NativeTerrain {
        NativeTerrain {
            width: 2,
            height: 2,
            shift: 1,
            cell: 2.,
            base: vec![0., 0., 0., 4.],
            overlay: vec![0.; 4],
            tile_width: 1,
            tile_height: 1,
            tile_shift: 1,
            overlay_kind: vec![0],
            noise: vec![[0., 0.]],
            ..Default::default()
        }
    }

    fn tile() -> Draw {
        Draw {
            chunk: [0, 0],
            slot: 0,
            texture: None,
            color: [1.; 4],
            mask: None,
            positions: vec![[0., 0., 0.], [2., 0., 0.], [0., 0., -2.], [2., 4., -2.]],
            normals: vec![],
            uvs: vec![[0., 1.], [0.25, 1.], [0., 0.75], [0.25, 0.75]],
            cell_uvs: vec![[0.75, 0.25], [0.75, 0.75], [0.25, 0.25], [0.25, 0.75]],
            indices: vec![0, 1, 2, 1, 3, 2],
        }
    }

    #[test]
    fn metre_grid_uses_world_samples_and_preserves_mask_and_diagonal() {
        let surface = Surface::sample(&saddle(), 2., 1).unwrap();
        let mesh = surface.mesh(&tile());
        let Some(VertexAttributeValues::Float32x3(points)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else { panic!() };
        let Some(VertexAttributeValues::Float32x2(mask)) = mesh.attribute(Mesh::ATTRIBUTE_UV_1) else { panic!() };
        let Some(Indices::U32(indices)) = mesh.indices() else { panic!() };
        assert_eq!(points.len(), 9);
        // The old two-triangle mesh crossed the centre at height 0.
        assert_eq!(points[4], [1., 1., -1.]);
        assert_eq!(uv[4], [0.125, 0.875]);
        assert_eq!(mask[4], [0.5, 0.5]);
        assert_eq!(mask[1], [0.75, 0.5]);
        assert_eq!(indices.len(), 24);
        assert_eq!(&indices[18..], &[4, 5, 7, 5, 8, 7]);
        assert_eq!(surface.normal(4, 1), Vec3::new(-2., 4., 2.).normalize().to_array());
        assert_eq!(surface.normal(8, 2), Vec3::new(-2., 4., 2.).normalize().to_array());
    }

    #[test]
    fn coarse_setting_keeps_one_quad_per_tile_and_updates_follow_deformation() {
        let mut native = saddle();
        let coarse = Surface::sample(&native, 2., 2).unwrap();
        let draw = tile();
        let mesh = coarse.mesh(&draw);
        let Some(Indices::U32(indices)) = mesh.indices() else { panic!() };
        assert_eq!(indices, &draw.indices);
        assert_eq!(mesh.count_vertices(), 4);
        let mut fine = Surface::sample(&native, 2., 1).unwrap();
        native.base.fill(3.);
        fine.refresh(&native, [0, 0, 0, 0]);
        assert_eq!(fine.corner(1., -1.), 3.);
        assert_eq!(fine.corner(-1., -4.), 3.);
        assert_eq!(fine.normal(4, 1), Vec3::Y.to_array());
        assert_eq!(fine.normal_at(1., -1.), Vec3::Y);
        assert!(Surface::sample(&native, 2., 0).is_none());
        assert!(Surface::sample(&native, 4., 1).is_none());
    }

    #[test]
    fn normal_at_matches_visual_mesh_corner_normal() {
        let surface = Surface::sample(&saddle(), 2., 1).unwrap();
        assert_eq!(surface.normal_at(1., -1.).to_array(), surface.normal(4, 1));
        assert_eq!(surface.normal_at(2., -2.).to_array(), surface.normal(8, 2));
    }
}
