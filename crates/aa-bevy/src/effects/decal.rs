//! Projected textures (VFXProjectedTexture: building ground planes, scorch
//! marks) as geometry lying exactly on the drawn terrain: every terrain cell
//! triangle under the decal square (cells split along the same diagonal as
//! terrain.rs draws them, heights at the drawn corners) is clipped to the
//! square, so the decal follows every slope without floating or sinking.
use bevy::math::{Vec2, Vec3};

#[derive(Clone, Copy, Debug)]
pub struct Vert {
    pub pos: Vec3,
    pub uv: [f32; 2],
    pub normal: Vec3,
}

/// A ground mark keeps the same topology throughout repeated fades and
/// visibility changes. Index its vertices only when the projection changes.
#[derive(Default)]
pub(super) struct Geometry {
    pub vertices: Vec<Vert>,
    pub indices: Vec<u32>,
    pub center: Vec3,
    pub radius: f32,
}

impl Vert {
    fn bits(self) -> [u32; 8] {
        [self.pos.x, self.pos.y, self.pos.z, self.uv[0], self.uv[1],
         self.normal.x, self.normal.y, self.normal.z].map(f32::to_bits)
    }
}

impl From<Vec<Vert>> for Geometry {
    fn from(mut vertices: Vec<Vert>) -> Self {
        // Grid corners repeat within adjacent cells. The UVs choose a slot
        // in a bounded cache; only exact attribute matches share the index.
        // A collision simply emits an extra vertex in the original order.
        let mut slots = [u32::MAX; 256];
        let mut count = 0;
        let mut indices = Vec::with_capacity(vertices.len());
        for i in 0..vertices.len() {
            let v = vertices[i];
            let [u, t] = v.uv.map(f32::to_bits);
            let slot = &mut slots[((u.wrapping_mul(0x9e37_79b9) ^ t.wrapping_mul(0x85eb_ca6b)) >> 24) as usize];
            if *slot == u32::MAX || vertices[*slot as usize].bits() != v.bits() {
                vertices[count] = v;
                *slot = count as u32;
                count += 1;
            }
            indices.push(*slot);
        }
        vertices.truncate(count);
        if count < vertices.capacity() / 2 {
            vertices.shrink_to_fit();
        }
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for v in &vertices {
            min = min.min(v.pos);
            max = max.max(v.pos);
        }
        let center = if vertices.is_empty() { Vec3::ZERO } else { (min + max) * 0.5 };
        let radius = if vertices.is_empty() { 0. } else { (max - min).length() * 0.5 };
        Self { vertices, indices, center, radius }
    }
}

/// Lift above the terrain surface (render metres).
const LIFT: f32 = 0.015;

/// Triangles (render space) of a `size` x `size` square centred at
/// `center`, rotated by `angle` about the vertical, on the terrain whose
/// render height is `height(x, z)` with `cell`-metre cells.
pub fn build(center: Vec3, size: f32, angle: f32, cell: f32, height: &dyn Fn(f32, f32) -> f32) -> Vec<Vert> {
    let cell = cell.max(0.1);
    let smooth = |x: f32, z: f32| -> Vec3 {
        let gx = (x / cell).round() as i32;
        let gy = (-z / cell).round() as i32;
        let (xa, ya) = ((gx - 1).max(0), (gy - 1).max(0));
        let h = |cx: i32, cy: i32| height(cx as f32 * cell, -(cy as f32) * cell);
        // 4316A0: vertical component is 4 * step when using one-step neighbours.
        let dx = h(xa, gy) - h(gx + 1, gy);
        let dz = h(gx, gy + 1) - h(gx, ya);
        Vec3::new(dx, 2.0 * ((gx + 1 - xa) as f32) * cell, dz).normalize_or_zero()
    };
    build_on(center, size, angle, cell, height, &smooth)
}

/// Same as [`build`], sampling both vertex height and vertex normal from the
/// active visual terrain surface so lit ground decals match terrain shading
/// and triangulation cell-for-cell.
pub fn build_on(
    center: Vec3,
    size: f32,
    angle: f32,
    cell: f32,
    height: &dyn Fn(f32, f32) -> f32,
    normal: &dyn Fn(f32, f32) -> Vec3,
) -> Vec<Vert> {
    let half = size * 0.5;
    let (s, c) = angle.sin_cos();
    // Square axes in render X/Z.
    let ax = Vec2::new(c, s);
    let az = Vec2::new(-s, c);
    let center2 = Vec2::new(center.x, center.z);
    let reach = half * std::f32::consts::SQRT_2;
    let cell = cell.max(0.1);
    // Native grid: x = render x, y = -render z.
    let (x0, x1) = (((center.x - reach) / cell).floor() as i32, ((center.x + reach) / cell).floor() as i32);
    let (y0, y1) = (((-center.z - reach) / cell).floor() as i32, ((-center.z + reach) / cell).floor() as i32);
    let mut out = Vec::new();
    let local = |p: Vec2| -> Vec2 {
        let d = p - center2;
        Vec2::new(d.dot(ax), d.dot(az))
    };
    // Projection uses pure terrain samples. Keep the two corners shared by
    // horizontally adjacent cells, and reuse clipping scratch across cells.
    let corner = |gx: i32, gy: i32| {
        let x = gx as f32 * cell;
        let z = -(gy as f32 * cell);
        (local(Vec2::new(x, z)), height(x, z), normal(x, z))
    };
    let mut poly = Vec::with_capacity(8);
    let mut next = Vec::with_capacity(8);
    for gy in y0.max(0)..=y1 {
        let mut left = None;
        for gx in x0.max(0)..=x1 {
            // Cell corners 0 (x0,y0), 1 (x1,y0), 2 (x0,y1), 3 (x1,y1) in
            // native grid order; triangles (0,1,2) and (1,3,2).
            let [a, c] = left.unwrap_or_else(|| [corner(gx, gy), corner(gx, gy + 1)]);
            let [b, d] = [corner(gx + 1, gy), corner(gx + 1, gy + 1)];
            left = Some([b, d]);
            for tri in [[a, b, c], [b, d, c]] {
                // Clip in the square's local frame (Sutherland-Hodgman).
                poly.clear();
                poly.extend_from_slice(&tri);
                for (axis, sign) in [(0usize, 1.0f32), (0, -1.0), (1, 1.0), (1, -1.0)] {
                    if poly.is_empty() {
                        break;
                    }
                    let inside = |p: &(Vec2, f32, Vec3)| sign * p.0[axis] <= half;
                    if poly.iter().all(inside) {
                        continue;
                    }
                    next.clear();
                    for i in 0..poly.len() {
                        let a = poly[i];
                        let b = poly[(i + 1) % poly.len()];
                        let (ia, ib) = (inside(&a), inside(&b));
                        if ia {
                            next.push(a);
                        }
                        if ia != ib {
                            let da = sign * a.0[axis] - half;
                            let db = sign * b.0[axis] - half;
                            let t = da / (da - db);
                            next.push((a.0.lerp(b.0, t), a.1 + (b.1 - a.1) * t, a.2.lerp(b.2, t)));
                        }
                    }
                    std::mem::swap(&mut poly, &mut next);
                }
                if poly.len() < 3 {
                    continue;
                }
                let vert = |p: &(Vec2, f32, Vec3)| -> Vert {
                    let world = center2 + ax * p.0.x + az * p.0.y;
                    Vert {
                        pos: Vec3::new(world.x, p.1 + LIFT, world.y),
                        uv: [p.0.x / size + 0.5, p.0.y / size + 0.5],
                        normal: p.2.normalize_or_zero(),
                    }
                };
                let first = vert(&poly[0]);
                let mut prior = vert(&poly[1]);
                for p in &poly[2..] {
                    let last = vert(p);
                    out.extend_from_slice(&[first, prior, last]);
                    prior = last;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decal_bounds_include_every_projected_vertex_on_a_slope() {
        let geometry = Geometry::from(build(Vec3::new(20., 0., -10.), 8., 0.45, 2., &|x, z| x * 0.3 + z));
        assert!(!geometry.vertices.is_empty());
        for vertex in &geometry.vertices {
            assert!(vertex.pos.distance(geometry.center) <= geometry.radius + 1e-4);
        }
    }

    #[test]
    fn indexed_sloped_and_clipped_triangles_keep_exact_attributes() {
        for (center, size, angle) in [
            (Vec3::new(16.0, 0.0, -16.0), 24.0, 0.31),
            (Vec3::new(0.25, 0.0, -1.2), 4.0, -0.7),
            (Vec3::new(4.0, 0.0, -4.0), 2.0, 0.0),
            (Vec3::new(-4.0, 0.0, 4.0), 1.0, 0.0),
        ] {
            let source = build(center, size, angle, 1.0, &|x, z| x * z * 0.1);
            let mesh = Geometry::from(source.clone());
            if size == 24.0 {
                assert!(mesh.vertices.len() < source.len() / 2);
            }
            assert_eq!(mesh.indices.len(), source.len());
            for (&index, v) in mesh.indices.iter().zip(&source) {
                assert_eq!(mesh.vertices[index as usize].bits(), v.bits());
            }
        }
    }

    #[test]
    fn identical_uvs_never_merge_different_attributes() {
        let a = Vert { pos: Vec3::ZERO, uv: [0.5, 0.5], normal: Vec3::Y };
        let b = Vert { normal: Vec3::X, ..a };
        let c = Vert { pos: Vec3::new(-0.0, 0.0, 0.0), ..a };
        let mesh = Geometry::from(vec![a, a, b, b, c, a]);
        assert_eq!(mesh.indices, [0, 0, 1, 1, 2, 3]);
    }

    #[test]
    fn build_on_uses_surface_step_heights_and_normals() {
        let slope = |x: f32, z: f32| 0.5 * x - 0.25 * z;
        let expected_normal = Vec3::new(-1.0, 4.0, 0.5).normalize();
        let verts = build_on(
            Vec3::new(4.0, 0.0, -4.0),
            2.0,
            0.0,
            1.0,
            &slope,
            &|_, _| expected_normal,
        );
        assert!(!verts.is_empty() && verts.len() % 3 == 0);
        let mut area = 0.0_f32;
        for tri in verts.chunks_exact(3) {
            let e1 = tri[1].pos - tri[0].pos;
            let e2 = tri[2].pos - tri[0].pos;
            area += 0.5 * Vec2::new(e1.x, e1.z).perp_dot(Vec2::new(e2.x, e2.z)).abs();
        }
        assert!((area - 4.0).abs() < 1e-3, "expected 2x2 decal area 4.0, got {area}");
        for v in &verts {
            assert!((3.0 - 1e-4..=5.0 + 1e-4).contains(&v.pos.x));
            assert!((-5.0 - 1e-4..=-3.0 + 1e-4).contains(&v.pos.z));
            assert!((v.pos.y - (slope(v.pos.x, v.pos.z) + LIFT)).abs() < 1e-4);
            assert!((v.normal - expected_normal).length() < 1e-4);
        }
        let fallback = build(Vec3::new(4.0, 0.0, -4.0), 2.0, 0.0, 1.0, &slope);
        assert!(!fallback.is_empty());
        for v in &fallback {
            assert!((v.normal - expected_normal).length() < 1e-4);
        }
    }
}
