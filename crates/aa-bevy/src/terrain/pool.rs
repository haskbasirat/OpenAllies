//! Experimental terrain sampling for the supplied D3D9 renderer.
//! 70AEE0 leases a rendered texture to each new visible block. Once the
//! pool is full, the oldest block is copied out (70AA80), gets its mip
//! chain filtered (70AC39), and remains copied until it leaves the view.
//! Only that distinction is simulated here. No rendered pixels are cached.
use crate::camera::{self, NativeCamera};
use aa_play::map::NativeTerrain;
use bevy::prelude::*;
use bevy::render::storage::ShaderBuffer;
use std::collections::VecDeque;

/// 42EED0 uses the same camera as the world draw. All coordinates here
/// are native map metres with Z up.
#[derive(Clone, Copy, PartialEq)]
struct View {
    eye: Vec3,
    forward: Vec3,
    right: Vec3,
}

impl View {
    fn camera(cam: &NativeCamera) -> Self {
        Self {
            eye: cam.eye(),
            forward: cam.view_dir_now(),
            right: Vec3::new(cam.yaw.cos(), -cam.yaw.sin(), 0.),
        }
    }
}

/// FIFO order is by first visibility. Reusing a block never promotes it.
/// An evicted block stays in the active set until the camera leaves it.
struct Residency {
    capacity: usize,
    rendered: VecDeque<usize>,
    active: Vec<usize>,
    marks: Vec<u8>,
}

impl Residency {
    fn new(count: usize, capacity: usize) -> Self {
        Self { capacity, rendered: VecDeque::new(), active: Vec::new(), marks: vec![0; count] }
    }

    fn visit(&mut self, visible: &[usize], words: &mut [u32]) -> usize {
        const ACTIVE: u8 = 1;
        const SEEN: u8 = 2;
        for &i in visible {
            self.marks[i] |= SEEN;
        }
        // 42FF50 releases before loading. 70B470 returns a live slot.
        self.rendered.retain(|&i| self.marks[i] & SEEN != 0);
        for &i in &self.active {
            if self.marks[i] & SEEN == 0 {
                self.marks[i] = 0;
            }
        }
        self.active.clear();
        // The scan discovers blocks in row order and 42FE80 pushes new
        // ones to the front. 42F650 walks the resulting list head first.
        let mut copied = 0;
        for &i in visible.iter().rev() {
            if self.marks[i] & ACTIVE == 0 {
                self.rendered.push_back(i);
                if self.rendered.len() > self.capacity {
                    self.rendered.pop_front();
                    copied += 1;
                }
            }
            self.marks[i] = ACTIVE;
            self.active.push(i);
        }
        words.fill(0);
        for &i in &self.rendered {
            words[i / 32] |= 1 << (i % 32);
        }
        copied
    }
}

pub(crate) struct GroundPool {
    pub(crate) buffer: Handle<ShaderBuffer>,
    dims: UVec2,
    size: f32,
    last: Option<(View, usize)>,
    occupancy: Residency,
    candidates: Vec<usize>,
    words: Vec<u32>,
    trace: bool,
}

impl GroundPool {
    pub(crate) fn enabled(
        front: Option<&crate::ui::front::Front>,
        extent: Vec2,
        buffers: &mut Assets<ShaderBuffer>,
    ) -> Option<Self> {
        if std::env::var("AA_BEVY_TERRAIN_POOL").as_deref() != Ok("1") {
            return None;
        }
        let file_int = |paths: [&str; 2], key: &str| {
            let root = &front?.ui.store.root;
            paths.into_iter().find_map(|path| {
                crate::ui::datafile::load(root, path).iter().find_map(|n| n.int(key))
            })
        };
        let block = file_int(["AVars_AA.tgi", "AVars.tgi"], "TerrainBlockSize").unwrap_or(8);
        let capacity = file_int(["UVars_AA.tgi", "UVars.tgi"], "TerrainTexturePoolDesiredNumEntries").unwrap_or(120);
        if block <= 0 || capacity <= 0 || !extent.is_finite() || extent.min_element() <= 0. {
            return None;
        }
        let size = block as f32;
        let dims = (extent / size).ceil().as_uvec2();
        let count = dims.x.checked_mul(dims.y)? as usize;
        // Three header words, then one bit per block. Keep allocation size
        // fixed across camera changes for Bevy's in-place GPU update.
        let mut words = vec![0u32; 3 + count.div_ceil(32)];
        words[..3].copy_from_slice(&[dims.x, dims.y, block as u32]);
        info!("experimental terrain pool: {capacity} rendered blocks, {block} m, {}x{} map blocks", dims.x, dims.y);
        Some(Self {
            buffer: buffers.add(ShaderBuffer::from(words.clone())),
            dims,
            size,
            last: None,
            occupancy: Residency::new(count, capacity as usize),
            candidates: Vec::new(),
            words,
            trace: std::env::var_os("AA_UI_CAMLOG").is_some(),
        })
    }

    pub(crate) fn update(&mut self, camera: &NativeCamera, map: &NativeTerrain, buffers: &mut Assets<ShaderBuffer>) {
        let view = View::camera(camera);
        let key = (view, map.changes.len());
        if self.last == Some(key) {
            return;
        }
        self.last = Some(key);
        self.candidates.clear();
        visible_blocks(view, self.dims, self.size, map, &mut self.candidates);
        let copied = self.occupancy.visit(&self.candidates, &mut self.words[3..]);
        if let Some(mut buffer) = buffers.get_mut(&self.buffer) {
            buffer.clear();
            buffer.extend_from_slice(&self.words);
        }
        if self.trace {
            info!("terrain pool: {} visible, {} rendered, {copied} new copies", self.candidates.len(), self.occupancy.rendered.len());
        }
    }
}

/// A presentation approximation to aa-runtime's 430E50/430710 pass.
/// That pass owns a different world type and includes view object hooks.
/// Use the same eye, corner rays, height limits and 71AFD0 block spheres.
/// Scan the bounded footprint directly, so discovery order at its edges
/// can differ from the original neighbour-growth passes.
fn visible_blocks(view: View, dims: UVec2, size: f32, map: &NativeTerrain, out: &mut Vec<usize>) {
    let View { eye, forward, right } = view;
    let up = right.cross(forward);
    let h = (camera::FOV_DEG.to_radians() * 0.5).tan();
    let v = h * 0.75;
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    for dx in [-h, h] {
        for dy in [-v, v] {
            let ray = forward + right * dx + up * dy;
            for z in map.limits {
                let depth = ((z - eye.z) / ray.z).clamp(camera::NEAR, camera::FAR);
                let p = (eye + ray * depth).truncate() / size;
                min = min.min(p);
                max = max.max(p);
            }
        }
    }
    let start = (min.floor() - Vec2::ONE).as_uvec2();
    let end = (max.ceil() + Vec2::splat(2.)).as_uvec2().min(dims);
    let hx = (1. + h * h).sqrt();
    let hy = (1. + v * v).sqrt();
    for y in start.y..end.y {
        for x in start.x..end.x {
            let origin = Vec2::new(x as f32, y as f32) * size;
            let mut sum = 0.;
            let mut low = f32::INFINITY;
            let mut high = f32::NEG_INFINITY;
            for corner in [Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ONE] {
                let p = origin + corner * size;
                let ground = map.ground(p.x, p.y);
                // Height query 0x123 clamps water to base minus half a metre.
                let top = ground.max(map.base_height(p.x, p.y) - 0.5);
                sum += ground + top;
                low = low.min(ground);
                high = high.max(top);
            }
            let z = sum * 0.125;
            let dz = (z - low).max(high - z);
            let radius = (0.5 * size * size + dz * dz).sqrt();
            let delta = (origin + Vec2::splat(size * 0.5)).extend(z) - eye;
            let depth = delta.dot(forward);
            if depth + radius > camera::NEAR && depth - radius < camera::FAR
                && delta.dot(right).abs() < h * depth + hx * radius
                && delta.dot(up).abs() < v * depth + hy * radius
            {
                out.push((y * dims.x + x) as usize);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oldest_visible_block_stays_copied_even_when_space_opens() {
        let mut pool = Residency::new(48, 2);
        let mut words = [0; 2];
        assert_eq!(pool.visit(&[1, 33], &mut words), 0);
        assert_eq!(words, [2, 2]);
        // Reverse discovery order put 33 in the first slot. A second
        // observation in another order must not change the FIFO order.
        assert_eq!(pool.visit(&[33, 1], &mut words), 0);
        assert_eq!(pool.visit(&[33, 1, 4], &mut words), 1);
        assert_eq!(words, [18, 0]);
        assert_eq!(pool.visit(&[33, 4], &mut words), 0);
        assert_eq!(words, [16, 0]);
        assert_eq!(pool.visit(&[4], &mut words), 0);
        assert_eq!(pool.visit(&[4, 33], &mut words), 0);
        assert_eq!(words, [16, 2]);
    }

    #[test]
    fn releasing_before_acquiring_prevents_spurious_copies() {
        let mut pool = Residency::new(16, 2);
        let mut words = [0];
        pool.visit(&[0, 1], &mut words);
        assert_eq!(pool.visit(&[1, 2], &mut words), 0);
        assert_eq!(words, [6]);
        assert_eq!(pool.visit(&[2, 3, 4, 5], &mut words), 2);
        assert_eq!(words, [0b11000]);
        assert_eq!(pool.visit(&[], &mut words), 0);
        assert_eq!(words, [0]);
    }

    #[test]
    fn zooming_out_at_a_fixed_target_increases_block_pressure() {
        let map = NativeTerrain {
            tile_width: 128, tile_height: 128, tile_shift: 1,
            width: 129, height: 129, shift: 1, cell: 2.,
            base: vec![3.; 129 * 129],
            overlay_kind: vec![0; 128 * 128],
            limits: [-10., 14.],
            ..default()
        };
        let mut blocks = Vec::new();
        let pitch = camera::PITCH_DEG.to_radians();
        let forward = Vec3::new(0., pitch.cos(), -pitch.sin());
        let target = Vec3::new(128., 128., 3.);
        for zoom in [camera::ZOOM_MIN, camera::ZOOM_MAX] {
            blocks.clear();
            let eye = target - forward * (zoom * camera::HEIGHT / pitch.sin());
            visible_blocks(View { eye, forward, right: Vec3::X }, UVec2::splat(32), 8., &map, &mut blocks);
            assert!(blocks.contains(&(16 * 32 + 16)));
            assert!(blocks.windows(2).all(|w| w[1] > w[0]));
            assert_eq!(blocks.len() > 120, zoom == camera::ZOOM_MAX);
        }
    }
}
