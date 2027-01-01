//! The friendly supply zone border, as the original's zone renderer draws it
//! (KKC_RZones `0x72EC90`: zone type 0, "friendly supply").
//!
//! * The zone combines the viewed kingdom's and its allies' supply tiles.
//!   The original asks
//!   for zone membership per terrain vertex (`0x72C0D0` -> `0x72B6B0`); we
//!   use the zone tiles of the supply flood, so the border runs along tile
//!   edges.
//! * Border segments (`0x72E2F0`): one axis-aligned segment wherever two
//!   neighbouring tiles of the map differ in membership. Segments are at the
//!   ground height plus AVar TerrainZoneHeightBias (0.2, `0x401BD0`).
//! * The minimap draws these raw segments (`0x433470`: [`segments`]).
//! * The 3D world chains them into polylines (`0x72CC10` / `0x72C9F0`) and
//!   smooths them with the uniform cubic B-spline (basis `0x72B830`,
//!   evaluation `0x55DA10`) at t = 0 and 0.5 of every span (`0x72CE20`);
//!   each sample is set back on the ground plus the bias (the original
//!   splines the heights too, but its line runs unbroken over hills, ours
//!   would dip under the depth-tested terrain). Our tile-edge input needs
//!   a small spatial average before the spline to approximate the original
//!   vertex-based outline. The minimap still uses the raw segments.
//!   Each polyline then becomes a ribbon strip (`0x72C290` / `0x72B6D0`):
//!   - AVar ViewZoneFriendlySupplyWidth wide (AVars_AA 1.25), across the
//!     direction from the previous to the next point;
//!   - texture ViewZoneFriendlySupplyTexture (textures/special/
//!     ZoneBorder.tga: a solid and a dashed stripe), u 0..1 across, v
//!     along the length, so the texture repeats a whole number of times,
//!     each about one width long;
//!   - colour ViewZoneFriendlySupplyColor (AVars_AA 0,1,0).
//!   The inside edge takes u = 0: the solid stripe runs on the zone side,
//!   as in the original's screenshots.
//! * Both are shown while UVar ViewShowZoneFriendlySupply is set (`0x72B8A0`;
//!   default true, toggled by ButtonSupplyBorder, ToggleShowZoneSupply).
//! * The ribbon is refreshed when the zone tiles change, checked every AVar
//!   MinimapPeriodUpdateSupply seconds.
use crate::session::Battle;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use std::collections::HashMap;

/// AVar TerrainZoneHeightBias (hard-coded default, no data file sets it).
pub const HEIGHT_BIAS: f32 = 0.2;

/// The same allied major kingdoms as the simulation's shared supply query
/// (0x54F8B0). Spectators inherit the side they follow. A free observer has
/// no friendly network, even when the map has no fog.
pub(super) fn supply_mask(b: &Battle) -> u16 {
    let Some(viewer) = b.view_kingdom() else { return 0 };
    let world = &b.world;
    if let Some(k) = world.fog.engine.as_ref().and_then(|engine| engine.kingdom(viewer)) {
        return k.supply_mask;
    }
    // Before engine initialization, use the same directed alliance rule as
    // aa_zones::tile::kingdom_masks, including the map's explicit diplomacy.
    if viewer >= aa_play::zones::KINGDOM_BITS || world.kingdoms.get(viewer as usize).is_none_or(|k| k.independent) {
        return 0;
    }
    world.kingdoms.iter().filter(|k| {
        !k.independent && k.id < aa_play::zones::KINGDOM_BITS
            && matches!(aa_play::setup::relation(world, Some(viewer), Some(k.id)), aa_play::books::SELF | aa_play::books::FRIEND)
    }).fold(0, |mask, k| mask | (1u16 << k.id))
}

/// Union before tracing the outline, so adjacent friendly providers do not
/// draw a seam across the shared network.
#[cfg(test)]
pub fn supply_tiles(b: &Battle) -> Vec<bool> {
    let mut tiles = Vec::new();
    fill_supply_tiles(b, supply_mask(b), &mut tiles);
    tiles
}

pub(super) fn fill_supply_tiles(b: &Battle, mask: u16, inside: &mut Vec<bool>) {
    let m = &b.world.map;
    inside.clear();
    inside.resize((m.width * m.height) as usize, false);
    if mask == 0 {
        return;
    }
    for (i, z) in b.world.books.zones.iter().enumerate() {
        if z.kingdom >= aa_play::zones::KINGDOM_BITS || mask & (1u16 << z.kingdom) == 0 {
            continue;
        }
        for &tile in b.world.books.zone_tiles.get(i).map_or(&[][..], |s| s.as_slice()) {
            if let Some(v) = inside.get_mut(tile as usize) {
                *v = true;
            }
        }
    }
}

/// The border segments between neighbouring map tiles of different
/// membership, in tile-corner coordinates, oriented with the inside tile on
/// the left.
pub fn segments(width: u32, height: u32, inside: &[bool]) -> Vec<(IVec2, IVec2)> {
    let (w, h) = (width as i32, height as i32);
    let at = |x: i32, y: i32| inside.get((y * w + x) as usize).copied().unwrap_or(false);
    let mut out = Vec::new();
    for y in 0..h {
        for x in 0..w {
            // the edge to the right neighbour (vertical) and to the upper
            // neighbour (horizontal); both tiles on the map
            if x + 1 < w && at(x, y) != at(x + 1, y) {
                let (a, b) = (IVec2::new(x + 1, y), IVec2::new(x + 1, y + 1));
                out.push(if at(x, y) { (a, b) } else { (b, a) });
            }
            if y + 1 < h && at(x, y) != at(x, y + 1) {
                let (a, b) = (IVec2::new(x + 1, y + 1), IVec2::new(x, y + 1));
                out.push(if at(x, y) { (a, b) } else { (b, a) });
            }
        }
    }
    out
}

/// The segments chained into polylines (`0x72CC10` / `0x72C9F0`): closed
/// loops where they close, open chains where they end at the map edge.
fn chains(segs: &[(IVec2, IVec2)]) -> Vec<(Vec<IVec2>, bool)> {
    // The four adjacent tiles can make at most two incoming and two
    // outgoing edges, even at a checkerboard corner. Keep insertion order
    // for the same tie-breaking without allocating a vector per endpoint.
    #[derive(Default)]
    struct Corner {
        incoming: [Option<usize>; 2],
        outgoing: [Option<usize>; 2],
    }
    let mut corners = HashMap::<IVec2, Corner>::with_capacity(segs.len());
    for (i, (a, b)) in segs.iter().enumerate() {
        let out = &mut corners.entry(*a).or_default().outgoing;
        let slot = usize::from(out[0].is_some());
        out[slot] = Some(i);
        let incoming = &mut corners.entry(*b).or_default().incoming;
        let slot = usize::from(incoming[0].is_some());
        incoming[slot] = Some(i);
    }
    let mut used = vec![false; segs.len()];
    let mut out = Vec::new();
    for s in 0..segs.len() {
        if used[s] {
            continue;
        }
        // back to the start of an open chain (a loop comes back to s)
        let mut first = s;
        for _ in 0..segs.len() {
            let prev = corners[&segs[first].0].incoming.into_iter().flatten().find(|&j| !used[j] && j != first);
            match prev {
                Some(p) if p != s => first = p,
                _ => break,
            }
        }
        let start = segs[first].0;
        let mut pts = vec![start];
        let mut cur = first;
        let mut closed = false;
        loop {
            used[cur] = true;
            let (a, b) = segs[cur];
            if b == start {
                closed = true;
                break;
            }
            pts.push(b);
            // the next segment from b; at a corner with two, the left turn
            let dir = b - a;
            let next = corners[&b].outgoing.into_iter().flatten().filter(|&j| !used[j]).max_by_key(|&j| {
                let d = segs[j].1 - segs[j].0;
                (dir.x * d.y - dir.y * d.x, dir.x * d.x + dir.y * d.y)
            });
            match next {
                Some(n) => cur = n,
                None => break,
            }
        }
        if pts.len() >= 2 {
            out.push((pts, closed));
        }
    }
    out
}

/// Uniform cubic B-spline (`0x72B830` basis, `0x55DA10`).
fn bspline(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let b0 = ((-1.0 / 6.0 * t + 0.5) * t - 0.5) * t + 1.0 / 6.0;
    let b1 = ((0.5 * t - 1.0) * t) * t + 2.0 / 3.0;
    let b2 = ((-0.5 * t + 0.5) * t + 0.5) * t + 1.0 / 6.0;
    let b3 = t * t * t / 6.0;
    p0 * b0 + p1 * b1 + p2 * b2 + p3 * b3
}

/// Reduce stair steps where a diagonal boundary alternates between rows
/// and columns. The five-vertex window is estimated from the Berlin film
/// at wide zoom. Preserve the endpoints at map edges and very short paths.
fn contour(points: &[Vec3], closed: bool) -> Vec<Vec3> {
    let n = points.len();
    if n < 6 {
        return points.to_vec();
    }
    (0..n).map(|i| {
        let radius = if closed { 2 } else { 2.min(i).min(n - 1 - i) };
        let mut sum = points[i];
        for delta in 1..=radius {
            sum += points[(i + n - delta) % n] + points[(i + delta) % n];
        }
        sum / (2 * radius + 1) as f32
    }).collect()
}

#[test]
fn contour_preserves_straights_edges_and_loop_seams() {
    let line = (0..8).map(|x| Vec3::new(x as f32, 0., 2.)).collect::<Vec<_>>();
    assert_eq!(contour(&line, false), line);
    assert_eq!(contour(&line[..4], true), line[..4]);
    let step = (0..12).map(|i| Vec3::new(((i + 1) / 2) as f32, (i / 2) as f32, 0.)).collect::<Vec<_>>();
    let cleaned = contour(&step, false);
    assert_eq!(cleaned[0], step[0]);
    assert_eq!(cleaned.last(), step.last());
    assert!((cleaned[5].x - cleaned[5].y).abs() < 0.7);
    let mut shifted = step.clone();
    shifted.rotate_left(1);
    let mut wrapped = contour(&shifted, true);
    wrapped.rotate_right(1);
    assert_eq!(wrapped, contour(&step, true));
}

/// `0x72CE20`: two samples (t = 0, 0.5) per control point; the last span
/// of an open chain also its end (t = 1).
fn smooth(points: &[Vec3], closed: bool) -> Vec<Vec3> {
    let n = points.len() as i32;
    let get = |i: i32| -> Vec3 {
        if closed {
            points[i.rem_euclid(n) as usize]
        } else {
            points[i.clamp(0, n - 1) as usize]
        }
    };
    let spans = if closed { n } else { n + 1 };
    let mut out = Vec::with_capacity(spans as usize * 2 + usize::from(!closed));
    for k in 1..=spans {
        let i = k - 1;
        let (p0, p1, p2, p3) = (get(i - 2), get(i - 1), get(i), get(i + 1));
        let last = k == spans && !closed;
        let mut t = 0.0;
        while t < if last { 1.5 } else { 1.0 } {
            out.push(bspline(p0, p1, p2, p3, t));
            t += 0.5;
        }
    }
    out
}

/// Native (x, y, z up) -> render (x, z, -y).
fn to_render(p: Vec3) -> Vec3 {
    Vec3::new(p.x, p.z, -p.y)
}

/// The zone border ribbon in 3D (authentic original green friendly supply border).
#[derive(Resource, Default)]
pub struct ZoneBorder {
    entity: Option<Entity>,
    material: Option<Handle<StandardMaterial>>,
    tiles: Vec<bool>,
    scratch: Vec<bool>,
    checked_at: Option<f32>,
    mask: u16,
    /// Map id the ribbon was built for.
    map: Option<String>,
    /// Native terrain change count when the ribbon was last draped.
    ground_changes: usize,
    /// Whether `camera::Ground` was available when the ribbon was last draped.
    ground_ready: bool,
    looks: Option<Looks>,
}

#[derive(Clone)]
struct Looks {
    width: f32,
    color: [f32; 3],
    period: f32,
    texture: Option<Handle<Image>>,
}

/// Build a full premultiplied-alpha-correct mip chain for a straight-RGBA
/// border stripe texture so thin 4-5 px solid/dashed lines stay smooth and
/// continuously visible at wide zoom-out levels without shimmering or darkening.
fn build_border_mipmaps(base: &[u8], w: u32, h: u32) -> (Vec<u8>, u32) {
    let mut data = base.to_vec();
    let mut cur_w = w.max(1);
    let mut cur_h = h.max(1);
    let mut cur = base.to_vec();
    let mut mips = 1u32;
    while cur_w > 1 || cur_h > 1 {
        let next_w = (cur_w / 2).max(1);
        let next_h = (cur_h / 2).max(1);
        let mut next = vec![0u8; (next_w * next_h * 4) as usize];
        for y in 0..next_h {
            for x in 0..next_w {
                let mut sum_a = 0.0f32;
                let mut sum_rgb = [0.0f32; 3];
                let mut count = 0.0f32;
                for dy in 0..2 {
                    let sy = (y * 2 + dy).min(cur_h - 1);
                    for dx in 0..2 {
                        let sx = (x * 2 + dx).min(cur_w - 1);
                        let i = ((sy * cur_w + sx) * 4) as usize;
                        let a = f32::from(cur[i + 3]) / 255.0;
                        sum_a += a;
                        for c in 0..3 {
                            sum_rgb[c] += (f32::from(cur[i + c]) / 255.0) * a;
                        }
                        count += 1.0;
                    }
                }
                let out_a = sum_a / count;
                let o = ((y * next_w + x) * 4) as usize;
                if sum_a > 1e-4 {
                    for c in 0..3 {
                        next[o + c] = ((sum_rgb[c] / sum_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                }
                next[o + 3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
        data.extend_from_slice(&next);
        cur = next;
        cur_w = next_w;
        cur_h = next_h;
        mips += 1;
    }
    (data, mips)
}

fn load_looks(data: &aa_ui::fs::DataRoot, images: &mut Assets<Image>) -> Looks {
    // AVars_AA overrides AVars (the AA layer of the rules)
    let files = [super::datafile::load(data, "AVars_AA.tgi"), super::datafile::load(data, "AVars.tgi")];
    let get = |name: &str| files.iter().flat_map(|f| f.iter()).find_map(|n| n.get(name).map(str::to_string));
    let width = get("ViewZoneFriendlySupplyWidth").and_then(|v| v.trim().parse().ok()).unwrap_or(0.5);
    let color = get("ViewZoneFriendlySupplyColor")
        .and_then(|v| {
            let p: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            (p.len() >= 3).then(|| [p[0], p[1], p[2]])
        })
        .unwrap_or([0.0, 1.0, 0.0]);
    let period = get("MinimapPeriodUpdateSupply").and_then(|v| v.split(';').next().and_then(|s| s.trim().parse().ok())).unwrap_or(5.0);
    let path = get("ViewZoneFriendlySupplyTexture").unwrap_or_else(|| "textures/special/ZoneBorder.tga".into());
    let texture = data.find(path.trim().trim_start_matches('/')).and_then(|p| image::open(p).ok()).map(|img| {
        let img = img.to_rgba8();
        let (w, h) = img.dimensions();
        let (mip_data, mip_levels) = build_border_mipmaps(img.as_raw(), w, h);
        let mut image = Image::new(
            bevy::render::render_resource::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            bevy::render::render_resource::TextureDimension::D2,
            mip_data,
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.texture_descriptor.mip_level_count = mip_levels;
        image.sampler = bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
            address_mode_u: bevy::image::ImageAddressMode::ClampToEdge,
            address_mode_v: bevy::image::ImageAddressMode::Repeat,
            mag_filter: bevy::image::ImageFilterMode::Linear,
            min_filter: bevy::image::ImageFilterMode::Linear,
            mipmap_filter: bevy::image::ImageFilterMode::Linear,
            ..default()
        });
        images.add(image)
    });
    if texture.is_none() {
        warn!("zone border: texture {path} not found");
    }
    Looks { width, color, period, texture }
}

/// One mesh with every ribbon (`0x72C290`).
/// `ground(x, z)`: the drawn terrain's height at a render point.
fn ribbon_mesh(b: &Battle, inside: &[bool], width: f32, ground: &dyn Fn(f32, f32) -> f32) -> Option<Mesh> {
    let m = &b.world.map;
    let cs = m.cell_size;
    let segs = segments(m.width, m.height, inside);
    if segs.is_empty() {
        return None;
    }
    let (mut pos, mut uv, mut idx) = (Vec::<[f32; 3]>::new(), Vec::<[f32; 2]>::new(), Vec::<u32>::new());
    for (chain, closed) in chains(&segs) {
        // The spline treats each axis independently. Heights are replaced
        // at the smoothed positions below, so only sample terrain there.
        let control: Vec<Vec3> = chain.iter().map(|c| Vec3::new(c.x as f32 * cs, c.y as f32 * cs, 0.0)).collect();
        // the smoothed points stand on the ground (+ the bias): the spline
        // of the corner heights would cut into convex slopes, which our
        // depth-tested terrain then hides (the original's line runs
        // unbroken over its hills)
        let smoothed: Vec<Vec3> = smooth(&contour(&control, closed), closed).into_iter().map(|p| Vec3::new(p.x, p.y, m.height_at(p.truncate()) + HEIGHT_BIAS)).collect();
        // a loop's strip closes on itself: every sample is an interior
        // point, the first one once more at the end
        let pts: Vec<Vec3> = if closed && smoothed.len() >= 2 {
            let m = smoothed.len();
            std::iter::once(smoothed[m - 1]).chain(smoothed.iter().copied()).chain([smoothed[0], smoothed[1]]).collect()
        } else {
            smoothed
        };
        if pts.len() < 3 {
            continue;
        }
        // the strip over the interior points; v repeats the texture a whole
        // number of times, each about one width long
        let n = pts.len();
        let lens: Vec<f32> = (1..n).map(|i| pts[i].distance(pts[i - 1])).collect();
        let total: f32 = lens[1..n - 2].iter().sum::<f32>().max(1e-3);
        let tiles = (total / width + 0.5).floor().max(1.0);
        let scale = tiles / total;
        let base = pos.len() as u32;
        let mut v = 0.0f32;
        for i in 1..n - 1 {
            let d = pts[i + 1] - pts[i - 1];
            let d = d.normalize_or_zero();
            // 0x72B6D0: across the direction, on the ground plane
            let right = Vec3::new(d.y, -d.x, 0.0).normalize_or_zero() * (width * 0.5);
            // each edge on the drawn ground plus the bias (the strip lies on
            // the slope instead of cutting into its uphill side)
            let on_ground = |p: Vec3| {
                let r = to_render(p);
                Vec3::new(r.x, ground(r.x, r.z) + HEIGHT_BIAS, r.z)
            };
            pos.push(on_ground(pts[i] - right).to_array());
            pos.push(on_ground(pts[i] + right).to_array());
            uv.push([0.0, v]);
            uv.push([1.0, v]);
            if i + 1 < n - 1 {
                v += lens[i] * scale;
            }
        }
        let count = (n - 2) as u32;
        for k in 0..count.saturating_sub(1) {
            let a = base + k * 2;
            idx.extend_from_slice(&[a, a + 1, a + 2, a + 1, a + 3, a + 2]);
        }
    }
    if idx.is_empty() {
        return None;
    }
    let normals = vec![[0.0, 1.0, 0.0]; pos.len()];
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
    mesh.insert_indices(Indices::U32(idx));
    Some(mesh)
}

/// Keep the ribbon of the friendly supply network up to date (authentic green supply border).
#[allow(clippy::too_many_arguments)]
pub fn update(
    mut commands: Commands,
    battle: Option<Res<Battle>>,
    front: Res<super::front::Front>,
    mut state: ResMut<ZoneBorder>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut visibility: Query<&mut Visibility>,
    ground: Option<Res<crate::camera::Ground>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::ZONE);
    let Some(b) = battle else {
        if let Some(e) = state.entity.take() {
            commands.entity(e).despawn();
        }
        state.tiles.clear();
        state.checked_at = None;
        state.map = None;
        state.ground_changes = 0;
        state.ground_ready = false;
        return;
    };
    let looks = match &state.looks {
        Some(l) => l.clone(),
        None => {
            let l = load_looks(&front.ui.store.root, &mut images);
            state.looks = Some(l.clone());
            l
        }
    };
    let show = front.ui.uvars.get_bool("ViewShowZoneFriendlySupply");
    if let Some(e) = state.entity
        && let Ok(mut v) = visibility.get_mut(e)
    {
        let want = if show { Visibility::Inherited } else { Visibility::Hidden };
        if *v != want {
            *v = want;
        }
    }
    let now = b.world.time;
    let changes = b.world.map.native_terrain.as_ref().map_or(0, |n| n.changes.len());
    let ground_ready = ground.is_some();
    let ground_changed = state.ground_changes != changes || (ground_ready && !state.ground_ready);
    let new_map = b.is_added() || state.map.as_deref() != Some(b.world.map.id.as_str());
    let mask = supply_mask(&b);
    if !new_map && !ground_changed && state.mask == mask && state.checked_at.is_some_and(|t| now - t < looks.period && now >= t) {
        return;
    }
    state.mask = mask;
    state.checked_at = Some(now);
    let state = &mut *state;
    fill_supply_tiles(&b, mask, &mut state.scratch);
    if !new_map && !ground_changed && state.scratch == state.tiles {
        return;
    }
    state.ground_changes = changes;
    state.ground_ready = ground_ready;
    state.map = Some(b.world.map.id.clone());
    let map = &b.world.map;
    let height = |x: f32, z: f32| match &ground {
        Some(g) => (g.0)(x, z),
        None => map.height_at(Vec2::new(x, -z)),
    };
    let mesh = ribbon_mesh(&b, &state.scratch, looks.width, &height);
    std::mem::swap(&mut state.tiles, &mut state.scratch);
    if let Some(e) = state.entity.take() {
        commands.entity(e).despawn();
    }
    let friendly_mat = state
        .material
        .get_or_insert_with(|| {
            materials.add(StandardMaterial {
                base_color: Color::srgb(looks.color[0], looks.color[1], looks.color[2]),
                base_color_texture: looks.texture.clone(),
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                cull_mode: None,
                double_sided: true,
                fog_enabled: false,
                ..default()
            })
        })
        .clone();
    if let Some(mesh) = mesh {
        let e = commands
            .spawn((
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(friendly_mat),
                Transform::IDENTITY,
                if show { Visibility::Inherited } else { Visibility::Hidden },
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
            ))
            .id();
        state.entity = Some(e);
    }
}

#[cfg(test)]
pub(super) fn supply_fixture() -> Battle {
    use aa_play::{Controller, GameMap, Kingdom, books::SupplyZone};
    let map = GameMap { width: 10, height: 10, cell_size: 2., ..Default::default() };
    let mut world = aa_play::World::empty(Default::default(), map.into(), 1);
    for (id, team) in [0, 0, 1, 0].into_iter().enumerate() {
        world.kingdoms.push(Kingdom {
            id: id as u32, team, independent: id == 3,
            controller: if id == 3 { Controller::Independent } else { Controller::Human },
            name: id.to_string(), nation: "usa".into(), color: [0; 3], stockpile: [0.; 3],
            income: [0.; 3], unit_limit: 0., units_used: 0., defeated: false,
        });
    }
    aa_play::fog::ensure(&mut world);
    for (kingdom, tiles) in [(0, vec![11, 12]), (1, vec![12, 13, 34]), (2, vec![17]), (3, vec![26]), (16, vec![28])] {
        world.books.zones.push(SupplyZone { provider: kingdom, kingdom, centre: Default::default(), radius: 2. });
        world.books.zone_tiles.push(tiles.into());
    }
    Battle::new(world, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkerboard_corners_keep_distinct_loops_and_each_edge_once() {
        let mut inside = [false; 16];
        inside[5] = true;
        inside[10] = true;
        let edges = segments(4, 4, &inside);
        let loops = chains(&edges);
        assert_eq!(loops.len(), 2);
        for (pts, closed) in loops {
            assert!(closed);
            assert_eq!(pts.len(), 4);
            for (&p, &q) in pts.iter().zip(pts.iter().cycle().skip(1)) {
                assert!(edges.contains(&(p, q)));
            }
        }
    }

    #[test]
    fn friendly_supply_joins_overlaps_and_remote_allied_zones_for_both_seats() {
        let mut b = supply_fixture();
        assert_eq!(b.world.fog.engine.as_ref().unwrap().kingdom(0).unwrap().supply_mask, 0b11);
        let mut expected = vec![false; 100];
        for tile in [11, 12, 13, 34] {
            expected[tile] = true;
        }
        for seat in [0, 1] {
            b.local = seat;
            let inside = supply_tiles(&b);
            assert_eq!(inside, expected);
            // One 3×1 network and one separate 1×1 island, no interior seam.
            assert_eq!(segments(10, 10, &inside).len(), 8 + 4);
            assert!(ribbon_mesh(&b, &inside, 1.25, &|_, _| 0.).is_some());
        }
        b.world.fog.mode = Some(aa_play::fog::FogMode::None);
        assert!(!supply_tiles(&b)[17]);
        b.observe();
        assert!(supply_tiles(&b).iter().all(|v| !v));
        b.set_view_kingdom(Some(2));
        let enemy_view = supply_tiles(&b);
        assert!(enemy_view[17]);
        assert_eq!(enemy_view.iter().filter(|&&v| v).count(), 1);
        b.set_view_kingdom(Some(3));
        assert_eq!(supply_mask(&b), 0);
    }

    #[test]
    fn friendly_supply_respects_directed_diplomacy_with_and_without_zone_engine() {
        use aa_play::books::{SELF, FRIEND, NEUTRAL};
        let mut b = supply_fixture();
        let mut engine = b.world.fog.engine.take().unwrap();
        b.world.books.relations = vec![vec![SELF, NEUTRAL, FRIEND, FRIEND]];
        assert_eq!(supply_mask(&b), 0b101);
        engine.observe(&b.world);
        b.world.fog.engine = Some(engine);
        assert_eq!(supply_mask(&b), 0b101);
        let inside = supply_tiles(&b);
        assert!(inside[11] && inside[17]);
        assert!(!inside[13] && !inside[26] && !inside[28]);
    }

    #[test]
    fn border_mipmaps_preserve_white_stripe_color_without_dark_collapse() {
        // 4x4 image: one opaque white column surrounded by transparent black texels.
        let mut base = vec![0u8; 4 * 4 * 4];
        for y in 0..4 {
            let i = (y * 4 + 1) * 4;
            base[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
        let (mips, levels) = build_border_mipmaps(&base, 4, 4);
        assert_eq!(levels, 3);
        assert_eq!(mips.len(), (4 * 4 + 2 * 2 + 1) * 4);
        // Mip 1 (2x2): left pixel averages 2 opaque white + 2 transparent black -> RGB stays 255, alpha ~128.
        let m1 = 4 * 4 * 4;
        assert_eq!(&mips[m1..m1 + 3], &[255, 255, 255]);
        assert!((mips[m1 + 3] as i32 - 128).abs() <= 1);
        // Right pixel remains completely transparent.
        assert_eq!(mips[m1 + 4 + 3], 0);
        // Mip 2 (1x1): RGB stays 255, alpha ~64.
        let m2 = m1 + 2 * 2 * 4;
        assert_eq!(&mips[m2..m2 + 3], &[255, 255, 255]);
        assert!((mips[m2 + 3] as i32 - 64).abs() <= 1);
    }
}
