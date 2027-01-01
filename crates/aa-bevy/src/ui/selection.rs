//! Selection feedback in the battle, from the original art and rules
//! (VWorld selection VFX 0x458ED0, Data/Effects/game_vfx.tgi):
//! * a selected object with a Body shows the status-bar VFX
//!   (Data/Effects/game_vfx.tgi VFXStatusBar models: a billboard whose
//!   NiFlipController frames encode the fill, at the NIF's own size)
//!   instead of a selection decal: BodyComponent `health_bar_vfx_IDS`, NULL
//!   = AVar VFXHealthBar `health_bar_vfx` (HealthBar.NIF), buildings
//!   `health_bar_medium_vfx` (template_building_aa.tgi: HealthBarMedium.NIF);
//!   a selected regiment shows it under every member; a supply relay adds
//!   VFXSupplyStockpileBar (SupplyStockpileBar.nif, SUPPLY_STOCKPILE);
//! * a city centre and its attached blocks share selection and focus;
//! * the object under the cursor shows its `focused_vfx`: FocusedSquare
//!   (buildings) or FocusedCircle, a projected decal on the ground in the
//!   diplomatic colour (0x454DC0: self green, friend blue, neutral grey,
//!   enemy red);
//! * the drag box (0x5CD850 / 0x5CCA80): a flat screen rectangle of vertex
//!   colour (0, 0, 0.5) at 30 % alpha under the HUD;
//! * the mouse cursor: the original animated cursor frames
//!   (Data/Cursors/cursors_aa.tgi, 32 x 32 TGA frames), `primary`,
//!   `scroll_*` at the screen edges, `multiple_select` while dragging,
//!   the armed order's cursor (`attack`, `unpack`).
//!
//! Project the focused decal onto the terrain's own triangles. Health and
//! supply bars are floating_ui_vfx, composited over the world before the HUD.
use super::nifart;
use super::render::UI_LAYER;
use super::tex::{Key, Variant};
use crate::battle_view::ActorView;
use crate::camera::NativeCamera;
use crate::input::Selecting;
use crate::session::Battle;
use aa_play::Unit;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy::window::{CursorIcon, CursorOptions, CustomCursor, CustomCursorImage, PrimaryWindow};
use std::collections::HashMap;

#[derive(Component)]
pub struct Indicator;

#[derive(Component)]
pub struct CursorSprite;

/// The focused decal (its mesh follows the ground).
#[derive(Component)]
pub struct FocusDecal;

/// One status-bar VFX model: its fill frames (full to empty) and size.
#[derive(Default)]
struct Bar {
    frames: Vec<Handle<Image>>,
    size: Vec2,
}

/// A bar the Modern interface draws itself (`modern/flags.rs`), in the camera's
/// pixels from the middle of the screen, y up.
#[derive(Clone, Copy, Debug)]
pub struct PlainBar {
    pub at: Vec2,
    pub width: f32,
    pub full: f32,
    pub supply: bool,
}

/// Geometry of a health or supply bar that passed the full visibility check.
struct BarAnchor {
    actor: u32,
    lower: f32,
    size: Vec2,
    under: f32,
}

/// The original selection art as Bevy materials.
#[derive(Resource, Default)]
pub struct SelectionArt {
    /// The Modern interface draws the bars: only [`Self::bars`] is filled.
    pub modern: bool,
    pub bars: Vec<PlainBar>,
    anchors: Vec<BarAnchor>,
    focus_actors: Vec<u32>,
    ground_step: f32,
    loaded: bool,
    health: Bar,
    health_medium: Bar,
    supply: Bar,
    /// Focused decals per relation (0 self, 1 friend, 2 neutral, 3 enemy).
    focused_square: Vec<Handle<StandardMaterial>>,
    focused_circle: Vec<Handle<StandardMaterial>>,
    pool: Vec<Entity>,
    /// The focused decals (the hovered object's, a trigger's flashing ones): their
    /// entity, terrain-following mesh, and last transform used to build that mesh.
    focus: Vec<(Entity, Handle<Mesh>, Option<Transform>)>,
    ground_changes: usize,
}

/// Match terrain.rs's native cell corners and diagonal exactly. A rotated
/// grid sampled bilinearly can cut below the visible ground on a slope.
/// Both Focused textures have a transparent outer rim and clamp addressing.
pub(crate) fn ground_decal(ground: &dyn Fn(f32, f32) -> f32, t: &Transform, cell: f32) -> Mesh {
    let m = t.to_matrix();
    let inverse = m.inverse();
    let extent = (m.x_axis.xz().abs() + m.y_axis.xz().abs()) * 0.5;
    let center = Vec2::new(t.translation.x, -t.translation.z);
    let first = ((center - extent) / cell).floor().as_ivec2();
    let last = ((center + extent) / cell).ceil().as_ivec2();
    let stride = (last.x - first.x + 1) as u32;
    let rows = (last.y - first.y + 1) as u32;
    let mut pos = Vec::with_capacity((stride * rows) as usize);
    let mut uv = Vec::with_capacity(pos.capacity());
    let mut idx = Vec::with_capacity(((stride - 1) * (rows - 1) * 6) as usize);
    for j in first.y..=last.y {
        for i in first.x..=last.x {
            let (x, z) = (i as f32 * cell, -j as f32 * cell);
            let p = inverse.transform_point3(Vec3::new(x, 0., z));
            let a = pos.len() as u32;
            pos.push([x, ground(x, z) + 0.005, z]);
            uv.push([p.x + 0.5, 0.5 - p.y]);
            if i < last.x && j < last.y {
                idx.extend_from_slice(&[a, a + 1, a + stride, a + 1, a + stride + 1, a + stride]);
            }
        }
    }
    let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::RENDER_WORLD | bevy::asset::RenderAssetUsages::MAIN_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; pos.len()]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
    mesh.insert_indices(bevy::mesh::Indices::U32(idx));
    mesh
}

pub(super) fn material(images: &mut Assets<Image>, materials: &mut Assets<StandardMaterial>, rgba: nifart::Rgba, tint: Color) -> Handle<StandardMaterial> {
    let (w, h, data) = rgba;
    let mut img = super::tex::make_image(w, h, data, Variant::default(), false);
    img.sampler = bevy::image::ImageSampler::linear();
    materials.add(StandardMaterial {
        base_color: tint,
        base_color_texture: Some(images.add(img)),
        unlit: true,
        alpha_mode: AlphaMode::Blend,
        double_sided: true,
        cull_mode: None,
        depth_bias: 100.0,
        ..default()
    })
}

fn load_png(path: &std::path::Path) -> Option<nifart::Rgba> {
    let img = image::open(path).ok()?.to_rgba8();
    Some((img.width(), img.height(), img.into_raw()))
}

fn load_art(art: &mut SelectionArt, front: &super::front::Front, images: &mut Assets<Image>, materials: &mut Assets<StandardMaterial>) {
    art.loaded = true;
    let data = &front.ui.store.root;
    let dump = std::env::var_os("AA_UI_DUMP_NIF");
    for (file, out) in [("Effects/HealthBar/HealthBar.NIF", 0), ("Effects/HealthBar/HealthBarMedium.NIF", 1), ("Effects/SupplyStockpileBar/SupplyStockpileBar.nif", 2)] {
        let bytes = data.read(file).unwrap_or_default();
        let frames = nifart::flip_frames(&bytes);
        if frames.is_empty() {
            warn!("selection: no frames in {file}");
        }
        let size = nifart::extent(&bytes).map(|(w, h)| Vec2::new(w, h)).unwrap_or(Vec2::new(1.12, 0.16));
        debug!("selection: {file} {} frames, {size}", frames.len());
        let bar = match out {
            0 => &mut art.health,
            1 => &mut art.health_medium,
            _ => &mut art.supply,
        };
        bar.size = size;
        for (i, f) in frames.into_iter().enumerate() {
            if let Some(dir) = &dump {
                if let Some(img) = image::RgbaImage::from_raw(f.0, f.1, f.2.clone()) {
                    let _ = img.save(std::path::Path::new(dir).join(format!("{out}-{i:02}.png")));
                }
            }
            let mut image = super::tex::make_image(f.0, f.1, f.2, Variant::default(), false);
            image.sampler = bevy::image::ImageSampler::linear();
            bar.frames.push(images.add(image));
        }
    }
    // the converted DDS decals (reconstruction/assets/converted/textures)
    let conv = front.root.join("assets/converted/textures/Effects/Selection");
    // tinted with the diplomatic colour (0x4590DF -> 0x454DC0)
    for c in super::banners::relation_colors() {
        let tint = Color::srgb(c[0], c[1], c[2]);
        if let Some(r) = load_png(&conv.join("FocusedSquare.png")) {
            art.focused_square.push(material(images, materials, r, tint));
        }
        if let Some(r) = load_png(&conv.join("FocusedCircle.png")) {
            art.focused_circle.push(material(images, materials, r, tint));
        }
    }
}

/// Fallback actor-local half-extents `(half_x, half_y)` from child AABBs when
/// `Library::ground_half_extents` (`0x878790`) has not yet recorded the model.
fn aabb_half_extents(
    tf: &GlobalTransform,
    children: Option<&Children>,
    parts: &Query<(&Aabb, &GlobalTransform)>,
) -> Option<(f32, f32)> {
    let inv = tf.affine().inverse();
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    let mut any = false;
    for c in children.into_iter().flatten() {
        let Ok((aabb, ptf)) = parts.get(*c) else { continue };
        let (c0, e) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
        for sx in [-1.0, 1.0] {
            for sy in [-1.0, 1.0] {
                for sz in [-1.0, 1.0] {
                    let p = inv.transform_point3(ptf.transform_point(c0 + e * Vec3::new(sx, sy, sz)));
                    lo = lo.min(p);
                    hi = hi.max(p);
                    any = true;
                }
            }
        }
    }
    any.then(|| (lo.x.abs().max(hi.x.abs()), lo.z.abs().max(hi.z.abs())))
}

/// `0x44B7F0` (`VFXProjectedTextureOval::UpdateSize`) -> `0x46DD10`:
/// converts model ground-slice half-extents `(half_x, half_y)` into full oval
/// decal dimensions `(size_side, size_forward)` using `VFXProjectedTextureSizeMin`
/// (0.1), `VFXProjectedTextureSizeDefault` (1.0), and constants `0.5` (`0x9FBDB8`)
/// and `1.5` (`0xA01458`).
fn oval_decal_size(half_x: f32, half_y: f32) -> (f32, f32) {
    const MIN_SIZE: f32 = 0.1;
    const DEFAULT_SIZE: f32 = 1.0;
    let mut w = 2.0 * half_x;
    let mut h = 2.0 * half_y;
    if w < MIN_SIZE {
        w = h;
    }
    if h < MIN_SIZE {
        h = w;
    }
    if w < MIN_SIZE || h < MIN_SIZE {
        w = DEFAULT_SIZE;
        h = DEFAULT_SIZE;
    }
    if h > w {
        let size_forward = ((w * 0.5) / h) * w + h;
        let size_side = w * 1.5;
        (size_side, size_forward)
    } else {
        let size_forward = h * 1.5;
        let size_side = ((0.5 * h) / w) * h + w;
        (size_side, size_forward)
    }
}

/// 0x44C470 stores -max(half_x, half_y) in the attached position's
/// native Z (+0x40), passed by 0x44A507 as the vector at +0x38. Project
/// the lowered position and the NIF's billboard size into the UI camera's
/// centred physical pixels. The HUD starts at depth 0.
fn bar_projection(view: Vec3, clip: Mat4, viewport: Vec2) -> Option<(Vec3, Vec2)> {
    let p = clip * view.extend(1.0);
    if !p.is_finite() || p.w <= 0.0 || p.z < 0.0 || p.z > p.w {
        return None;
    }
    let scale = viewport * (0.5 / p.w);
    let center = p.xy() * scale;
    Some((center.extend(-1.0), Vec2::new(clip.x_axis.x, clip.y_axis.y) * scale))
}

/// 0x458EFF resolves the city's own component or Structure+34. 0x564450
/// checks both the centre and City+10 blocks for selection (0x458FFA,
/// 0x20000) or focus (0x4592ED, 0x18000). Expand the same links from the
/// picked actor, without selecting unrelated buildings inside the city zone.
fn city_group(w: &aa_play::World, id: u32) -> impl Iterator<Item = u32> + '_ {
    let city = w.books.actor(id).and_then(|b| b.block_of).unwrap_or(id);
    let blocks = w.books.actor(city).map(|b| b.city_blocks.as_slice()).unwrap_or_default();
    let grouped = !blocks.is_empty()
        && (city == id || (blocks.contains(&id) && w.actor(id).is_some_and(|a| a.alive)))
        && w.actor(city).is_some_and(|a| a.alive && w.data.def(a.def).city);
    let first = if grouped { city } else { id };
    let blocks = if grouped { blocks } else { &[] };
    std::iter::once(first).chain(blocks.iter().copied().filter(move |&block| {
        block != city && w.books.actor(block).is_some_and(|b| b.block_of == Some(city))
    })).filter(move |&actor| w.actor(actor).is_some_and(|a| a.alive))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::CameraProjection;
    use bevy::mesh::{Indices, VertexAttributeValues};

    #[test]
    fn native_pointer_keeps_image_pixels_and_distinct_click_points() {
        let mut cursors = Cursors::default();
        let mut images = Assets::<Image>::default();
        let frame = super::super::tex::make_image(32, 32, vec![255; 4096], Variant::default(), true);
        let entry = super::super::tex::Entry { image: images.add(frame), size: [32, 32] };
        let arrow = cursors.native_icon(&entry, Vec2::new(2., 3.), &mut images).unwrap();
        let target = cursors.native_icon(&entry, Vec2::new(16., 16.), &mut images).unwrap();
        for _ in 0..50 {
            assert_eq!(cursors.native_icon(&entry, Vec2::new(2., 3.), &mut images).as_ref(), Some(&arrow));
            assert_eq!(cursors.native_icon(&entry, Vec2::new(16., 16.), &mut images).as_ref(), Some(&target));
        }
        let CursorIcon::Custom(CustomCursor::Image(a)) = arrow else { panic!() };
        let CursorIcon::Custom(CustomCursor::Image(b)) = target else { panic!() };
        assert_eq!(a.hotspot, (2, 3));
        assert_eq!(b.hotspot, (16, 16));
        assert_ne!(a.handle, b.handle);
        assert_eq!(images.len(), 2);
        for handle in [a.handle, b.handle] {
            let image = images.get(&handle).unwrap();
            assert!(image.asset_usage.contains(bevy::asset::RenderAssetUsages::MAIN_WORLD));
            assert_eq!(image.data.as_ref().unwrap().len(), 4096);
        }
    }

    #[test]
    fn native_pointer_rejects_unavailable_frames_and_invalid_hotspots() {
        let mut cursors = Cursors::default();
        let mut images = Assets::<Image>::default();
        let image = images.add(super::super::tex::make_image(2, 2, vec![255; 16], Variant::default(), true));
        let entry = super::super::tex::Entry { image, size: [2, 2] };
        for hot in [Vec2::new(-1., 1.), Vec2::new(2., 0.), Vec2::new(0., 2.), Vec2::NAN] {
            assert!(cursors.native_icon(&entry, hot, &mut images).is_none());
        }
        images.remove(entry.image.id());
        assert!(cursors.native_icon(&entry, Vec2::ZERO, &mut images).is_none());
        assert!(cursors.native.is_empty());
    }

    #[test]
    fn pending_frame_moves_the_cached_cursor_without_a_battle() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let mut window = Window::default();
        window.set_physical_cursor_position(Some(Vec2::new(100., 120.).as_dvec2()));
        let window = world.spawn((window, PrimaryWindow)).id();
        let entity = world.spawn((CursorSprite, Transform::default(), Visibility::Visible)).id();
        let entry = super::super::tex::Entry { image: Handle::default(), size: [31, 24] };
        world.insert_resource(Cursors {
            entity: Some(entity),
            last_ready: Some(("move".into(), entry, Vec2::new(5., 7.))),
            ..default()
        });
        world.run_system_once(present_cursor).unwrap();
        let first = *world.get::<Transform>(entity).unwrap();
        let mut window = world.get_mut::<Window>(window).unwrap();
        let expected = Vec3::new(110.5 - window.physical_width() as f32 * 0.5, window.physical_height() as f32 * 0.5 - 125., 999.);
        assert_eq!(first.translation, expected);
        window.set_physical_cursor_position(Some(Vec2::new(105., 111.).as_dvec2()));
        world.run_system_once(present_cursor).unwrap();
        let next = world.get::<Transform>(entity).unwrap();
        assert_eq!(next.translation - first.translation, Vec3::new(5., 9., 0.));
        assert_eq!(next.scale, Vec3::new(31., 24., 1.));
        assert_eq!(world.get::<Visibility>(entity), Some(&Visibility::Visible));
    }

    #[test]
    fn agrinion_focus_and_selection_follow_the_city_and_its_four_blocks() {
        let mut data = aa_play::GameData::default();
        data.defs.push(aa_play::Def { city: true, city_zone_radius: 42., ..Default::default() });
        data.defs.push(aa_play::Def { structure: true, ..Default::default() });
        let mut w = aa_play::World::empty(data.into(), Default::default(), 1);
        let city = w.spawn_actor(0, None, Default::default(), 0.);
        let blocks = [(); 4].map(|_| w.spawn_actor(1, None, Default::default(), 0.));
        let other = w.spawn_actor(1, None, Default::default(), 0.);
        w.books.actor_mut(city).city_blocks = blocks.to_vec();
        for block in blocks {
            w.books.actor_mut(block).block_of = Some(city);
        }
        let group = |w: &aa_play::World, id| city_group(w, id).collect::<Vec<_>>();
        let expected = [city, blocks[0], blocks[1], blocks[2], blocks[3]];
        for id in expected {
            assert_eq!(group(&w, id), expected);
        }
        assert_eq!(group(&w, other), [other]);
        w.actors[blocks[0] as usize].removed = true;
        w.actors[blocks[1] as usize].alive = false;
        w.books.actor_mut(blocks[2]).block_of = None;
        assert_eq!(group(&w, city), [city, blocks[3]]);
        assert!(group(&w, blocks[0]).is_empty());
        assert!(group(&w, blocks[1]).is_empty());
        w.actors[city as usize].alive = false;
        assert_eq!(group(&w, blocks[3]), [blocks[3]]);
    }

    #[test]
    fn rotated_decal_uses_the_same_corners_and_diagonal_as_the_ground() {
        let t = Transform::from_xyz(13.6, 0., -20.1)
            .with_scale(Vec3::new(12.5, 13.7, 1.))
            .with_rotation(Quat::from_rotation_y(0.63) * Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2));
        let height = |x: f32, z: f32| (x - 15.).abs() + 0.13 * z * x;
        let mesh = ground_decal(&height, &t, 2.);
        let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else { panic!() };
        let Some(Indices::U32(indices)) = mesh.indices() else { panic!() };
        assert_eq!(uv.len(), pos.len());
        for (&[x, y, z], &[u, v]) in pos.iter().zip(uv) {
            assert_eq!((x % 2., z % 2.), (0., 0.));
            assert!((y - height(x, z)).abs() < 0.01 && y > height(x, z));
            let mapped = t.transform_point(Vec3::new(u - 0.5, 0.5 - v, 0.));
            assert!(mapped.xz().distance(Vec2::new(x, z)) < 1e-4);
        }
        assert!(!indices.is_empty());
        for cell in indices.chunks_exact(6) {
            let at = |i: usize| Vec3::from_array(pos[cell[i] as usize]).xz();
            assert_eq!(at(1), at(3));
            assert_eq!(at(2), at(5));
            assert_eq!(at(1) - at(0), Vec2::new(2., 0.));
            assert_eq!(at(2) - at(0), Vec2::new(0., -2.));
            assert_eq!(at(4) - at(0), Vec2::new(2., -2.));
        }
    }

    #[test]
    fn floating_bar_matches_the_expanded_16_1_corps_at_zoom_1_5() {
        let pitch = 40.0f32.to_radians();
        let target = Vec3::new(337.32, 4.149723, -135.56);
        let h = pitch.cos() * std::f32::consts::FRAC_1_SQRT_2;
        let eye = target + Vec3::new(h, pitch.sin(), h) * (150. / pitch.sin());
        let view = Transform::from_translation(eye).looking_at(target, Vec3::Y).to_matrix().inverse();
        let clip = crate::camera::NativeProjection::new().get_clip_from_view();
        let viewport = Vec2::new(1600., 900.);
        let actor = Vec3::new(327., 5.080494, -137.);
        let anchor = actor - Vec3::Y * 5.119826;
        let (center, scale) = bar_projection(view.transform_point3(anchor), clip, viewport).unwrap();
        // A&A_0002 shows the full 84px green strip across the foreground tree.
        let pixel = Vec2::new(center.x + 800., 450. - center.y);
        assert!(pixel.distance(Vec2::new(642.6, 409.84)) < 0.1, "{pixel:?}");
        assert!((3.351736 * scale.x - 84.).abs() < 0.1);
        assert!((0.16 * scale.y - 3.).abs() < 0.1);
        assert!(center.z < 0.);
        assert!(bar_projection(Vec3::Z, clip, viewport).is_none());
    }
}

#[allow(clippy::too_many_arguments)]
pub fn update(
    mut commands: Commands,
    mut art: ResMut<SelectionArt>,
    front: Res<super::front::Front>,
    battle: Option<Res<Battle>>,
    library: Option<Res<crate::battle_view::Library>>,
    sel: Res<Selecting>,
    flash: Res<super::objectives::ViewFlash>,
    time: Res<Time>,
    cameras: Query<(&Camera, &Transform), (With<NativeCamera>, Without<Indicator>)>,
    views: Query<(&ActorView, &Transform, Option<&Children>), Without<Indicator>>,
    parts: Query<(&Aabb, &GlobalTransform)>,
    (mut images, mut materials, mut meshes): (ResMut<Assets<Image>>, ResMut<Assets<StandardMaterial>>, ResMut<Assets<Mesh>>),
    mut indicators: Query<(&mut Transform, &mut Sprite, &mut Visibility), (With<Indicator>, Without<FocusDecal>)>,
    mut focus_q: Query<(&mut MeshMaterial3d<StandardMaterial>, &mut Visibility), (With<FocusDecal>, Without<Indicator>)>,
    (drawn_ground, terrain): (Option<Res<crate::camera::Ground>>, Option<Res<crate::scene::TerrainQuality>>),
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::SELECTION);
    let Some(b) = battle else { return };
    if b.is_added() {
        art.pool.clear();
        art.focus.clear();
    }
    if !art.loaded {
        load_art(&mut art, &front, &mut images, &mut materials);
    }
    let Ok((camera, cam)) = cameras.single() else { return };
    let camera_from_world = cam.to_matrix().inverse();
    let viewport = camera.physical_viewport_size().unwrap_or_default().as_vec2();
    let clip = camera.clip_from_view();
    let by_id: HashMap<_, _> = views.iter().map(|(v, tf, c)| (v.id, (tf, c))).collect();
    let w = &b.world;
    // Look up cached `0x878790` ground-slice half-extents recorded on model load.
    let half_extents_of = |a: &aa_play::Actor, tf: &Transform, children: Option<&Children>| -> (f32, f32) {
        if let Some(ext) = w.data.def(a.def).model.as_deref().and_then(|m| library.as_deref()?.ground_half_extents(m)) {
            return ext;
        }
        aabb_half_extents(&GlobalTransform::from(*tf), children, &parts).unwrap_or((0.5, 0.5))
    };
    // (image, transform) of every floating status bar this frame
    let mut want: Vec<(Handle<Image>, Transform)> = Vec::new();
    let bar = |bar: &Bar, fraction: f32| -> Option<(Handle<Image>, Vec2)> {
        let frames = &bar.frames;
        if frames.is_empty() {
            return None;
        }
        // health01 = full (frames run from full to empty)
        let i = ((1.0 - fraction.clamp(0.0, 1.0)) * (frames.len() - 1) as f32).round() as usize;
        frames.get(i.min(frames.len() - 1)).cloned().map(|m| (m, bar.size))
    };
    let modern = art.modern;
    let mut plain: Vec<PlainBar> = Vec::new();
    let mut anchors = std::mem::take(&mut art.anchors);
    anchors.clear();
    let mut shown_supply: Vec<u32> = Vec::new();
    let mut add_bars = |id: u32, selected_actor: bool, want: &mut Vec<(Handle<Image>, Transform)>| {
        // A remembered structure may be drawn in fog. Its live health and
        // supply state must stay hidden until it is visible again.
        let Some(a) = w.actor(id).filter(|a| a.alive && !a.removed && super::fog::sees(&b, id)) else { return };
        let Some((tf, children)) = by_id.get(&id) else { return };
        let def = w.data.def(a.def);
        let (hx, hy) = half_extents_of(a, tf, *children);
        let view = camera_from_world.transform_point3(tf.translation - Vec3::Y * hx.max(hy));
        let Some((base, scale)) = bar_projection(view, clip, viewport) else { return };
        let anchor = |size: Vec2, under| BarAnchor { actor: id, lower: hx.max(hy), size, under };
        let building = def.class == Some(aa_play::DefClass::Building);
        let mut below = 0.0;
        if selected_actor {
            let health = if def.health > 0.0 { a.health / def.health } else { 1.0 };
            if modern {
                // A regiment's flag has a bar for each man: only the wounded carry their own.
                if a.org.is_none() || health < 0.995 {
                    let s = if building { art.health_medium.size } else { art.health.size };
                    anchors.push(anchor(s, 0.0));
                    plain.push(PlainBar { at: base.xy(), width: s.x * scale.x, full: health.clamp(0.0, 1.0), supply: false });
                    below = s.y;
                }
            } else if let Some((m, s)) = bar(if building { &art.health_medium } else { &art.health }, health) {
                anchors.push(anchor(s, 0.0));
                want.push((m, Transform::from_translation(base).with_scale((s * scale).extend(1.0))));
                below = s.y;
            }
        }
        // 0x4591BD..0x459284: a supply relay shows VFXSupplyStockpileBar when
        // selected OR out of supply.
        let out_of_supply = w.books.actor(id).is_some_and(|s| s.out_of_supply);
        if def.supply_relay && def.supply_stockpile_max > 0.0 && (selected_actor || out_of_supply) && b.knows_supply(a.kingdom) && !shown_supply.contains(&id) {
            shown_supply.push(id);
            let stock = w.books.actor(id).map_or(0.0, |s| s.supply_stock);
            if modern {
                let s = art.supply.size;
                anchors.push(anchor(s, below));
                let under = if below > 0.0 { (below + s.y) * scale.y * 0.5 + 5.0 } else { 0.0 };
                plain.push(PlainBar { at: base.xy() - Vec2::Y * under, width: s.x * scale.x, full: (stock / def.supply_stockpile_max).clamp(0.0, 1.0), supply: true });
            } else if let Some((m, s)) = bar(&art.supply, stock / def.supply_stockpile_max) {
                let offset = if below > 0.0 { (below + s.y) * 0.5 } else { 0.0 };
                anchors.push(anchor(s, below));
                want.push((m, Transform::from_translation(base - Vec3::Y * offset * scale.y).with_scale((s * scale).extend(1.0))));
            }
        }
    };
    let mut shown_structures = Vec::new();
    for u in &b.selection {
        match *u {
            Unit::Org(o) => {
                if let Some(org) = w.orgs.get(o as usize) {
                    for &m in &org.members {
                        add_bars(m, true, &mut want);
                    }
                }
            }
            Unit::Actor(a) => {
                for id in city_group(w, a) {
                    if !shown_structures.contains(&id) {
                        shown_structures.push(id);
                        add_bars(id, true, &mut want);
                    }
                }
            }
        }
    }
    // 0x4591BD: unselected supply relays that are out of supply still display their stockpile bar.
    for a in &w.actors {
        if a.alive && w.data.def(a.def).supply_relay && w.books.actor(a.id).is_some_and(|s| s.out_of_supply) {
            add_bars(a.id, false, &mut want);
        }
    }
    art.bars = plain;
    art.anchors = anchors;
    // Ground focus decals (0x458ED0 + 0x455030 + 0x459600):
    // - Selected objects with a BodyComponent NEVER show selected_vfx (0x4590A9
    //   jumps past selected_vfx after spawning the health bar VFX).
    // - Focused objects (hovered / drag-box candidate 0x8000, UI-focused 0x10000,
    //   flashing target 0x459600, or any living member of a focused organization
    //   via 0x455030) show their focused_vfx: FocusedSquare on buildings and
    //   FocusedCircle on units/trucks/soldiers, sized by 0x44B7F0 / 0x878790.
    let mut focus: Vec<(Handle<StandardMaterial>, Transform)> = Vec::new();
    let mut seen_decal: Vec<u32> = Vec::new();
    let now = time.elapsed_secs();
    let mut focused_orgs: Vec<u32> = sel.hover.and_then(|id| w.actor(id)).and_then(|a| a.org).into_iter().collect();
    focused_orgs.extend(sel.box_candidates.iter().filter_map(|u| if let Unit::Org(o) = u { Some(*o) } else { None }));
    focused_orgs.extend(flash.orgs.iter().filter(|(_, s)| flash.lit(**s, now)).map(|(o, _)| *o));
    let lit = flash.actors.iter().filter(|(_, s)| flash.lit(**s, now)).map(|(a, _)| *a);
    let boxed = sel.box_candidates.iter().filter_map(|u| if let Unit::Actor(a) = u { Some(*a) } else { None });
    let mut org_members: Vec<u32> = Vec::new();
    for o in focused_orgs {
        if let Some(org) = w.orgs.get(o as usize).filter(|g| g.alive) {
            org_members.extend(org.members.iter().copied());
        }
    }
    let mut push_decal = |id: u32| {
        if seen_decal.contains(&id) {
            return;
        }
        let Some(a) = w.actor(id).filter(|a| a.alive && !a.removed && crate::ui::fog::drawn(&b, id)) else { return };
        let Some((tf, children)) = by_id.get(&id) else { return };
        let def = w.data.def(a.def);
        if def.flying {
            return;
        }
        let building = def.class == Some(aa_play::DefClass::Building);
        let relation = aa_play::setup::relation(w, Some(b.local), a.kingdom) as usize;
        let m = if building {
            art.focused_square.get(relation.min(3)).cloned()
        } else {
            art.focused_circle.get(relation.min(3)).cloned()
        };
        let Some(m) = m else { return };
        seen_decal.push(id);
        let pos = tf.translation;
        let rot = Quat::from_rotation_y(crate::battle_view::render_yaw(a.facing)) * Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let (hx, hy) = half_extents_of(a, tf, *children);
        let (size_side, size_forward) = oval_decal_size(hx, hy);
        focus.push((m, Transform::from_translation(Vec3::new(pos.x, 0.0, pos.z)).with_rotation(rot).with_scale(Vec3::new(size_side, size_forward, 1.0))));
    };
    // 0x4592F4 treats a timed flash separately from the shared focus bits.
    let focused = sel.hover.into_iter().chain(boxed).flat_map(|id| city_group(w, id));
    for id in focused.chain(lit).chain(org_members) {
        push_decal(id);
    }
    // pooled entities
    art.focus_actors = seen_decal;
    art.ground_step = w.map.cell_size;
    let changes = w.map.native_terrain.as_ref().map_or(0, |terrain| terrain.changes.len());
    if art.ground_changes != changes {
        art.ground_changes = changes;
        for (_, _, last) in &mut art.focus {
            *last = None;
        }
    }
    while art.pool.len() < want.len() {
        let e = commands
            .spawn((
                Sprite { custom_size: Some(Vec2::ONE), ..default() },
                Transform::default(),
                Visibility::Hidden,
                RenderLayers::layer(UI_LAYER),
                DespawnOnExit(crate::session::AppState::Battle),
                Indicator,
            ))
            .id();
        art.pool.push(e);
    }
    // the focused decals' own entities and meshes
    while art.focus.len() < focus.len() {
        let mesh = meshes.add(Rectangle::new(1., 1.));
        let e = commands
            .spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(art.focused_circle.first().cloned().unwrap_or_default()),
                Transform::IDENTITY,
                Visibility::Hidden,
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
                bevy::camera::visibility::NoFrustumCulling,
                DespawnOnExit(crate::session::AppState::Battle),
                FocusDecal,
            ))
            .id();
        art.focus.push((e, mesh, None));
    }
    for (i, (e, mesh, last_tf)) in art.focus.iter_mut().enumerate() {
        if let Ok((mut mat, mut vis)) = focus_q.get_mut(*e) {
            match focus.get(i) {
                Some((m, t)) => {
                    if last_tf.as_ref() != Some(t) {
                        let surface = terrain.as_ref().and_then(|quality| quality.surface.as_ref());
                        let height = |x: f32, z: f32| match (surface, &drawn_ground) {
                            (Some(s), _) => s.corner(x, z),
                            (_, Some(g)) => (g.0)(x, z),
                            _ => w.map.height_at(Vec2::new(x, -z)),
                        };
                        let step = surface.map_or(w.map.cell_size, |s| s.step);
                        let _ = meshes.insert(mesh.id(), ground_decal(&height, t, step));
                        *last_tf = Some(*t);
                    }
                    if mat.0 != *m {
                        mat.0 = m.clone();
                    }
                    if *vis != Visibility::Visible {
                        *vis = Visibility::Visible;
                    }
                }
                None => {
                    if *vis != Visibility::Hidden {
                        *vis = Visibility::Hidden;
                    }
                }
            }
        }
    }
    for (i, e) in art.pool.iter().enumerate() {
        let Ok((mut tf, mut sprite, mut vis)) = indicators.get_mut(*e) else { continue };
        match want.get(i) {
            Some((m, t)) => {
                if *tf != *t {
                    *tf = *t;
                }
                if sprite.image != *m {
                    sprite.image = m.clone();
                }
                if *vis != Visibility::Visible {
                    *vis = Visibility::Visible;
                }
            }
            None => {
                if *vis != Visibility::Hidden {
                    *vis = Visibility::Hidden;
                }
            }
        }
    }
}

/// Reproject only the last frame's eligible bars and ground decals. The
/// simulation owns selection, fog and the health and supply values.
pub(super) fn present(
    mut art: ResMut<SelectionArt>,
    clock: Res<crate::session::PresentationClock>,
    actors: Res<crate::battle_view::ActorEntityMap>,
    cameras: Query<(&Camera, &Transform), (With<NativeCamera>, Without<Indicator>)>,
    views: Query<(&ActorView, &Transform, &Visibility), Without<Indicator>>,
    mut indicators: Query<&mut Transform, With<Indicator>>,
    terrain: Option<Res<crate::scene::TerrainQuality>>,
    drawn_ground: Option<Res<crate::camera::Ground>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::SELECTION);
    let art = &mut *art;
    if art.anchors.is_empty() && art.focus_actors.is_empty() { return }
    let Ok((camera, cam)) = cameras.single() else { return };
    let camera_from_world = cam.to_matrix().inverse();
    let viewport = camera.physical_viewport_size().unwrap_or_default().as_vec2();
    let clip = camera.clip_from_view();
    let position = |id| {
        let (actor, tf, vis) = views.get(actors.get(id)?).ok()?;
        Some(actor.presentation_position(tf, vis, clock.alpha))
    };
    for (i, anchor) in art.anchors.iter().enumerate() {
        let Some(p) = position(anchor.actor) else { continue };
        let view = camera_from_world.transform_point3(p - Vec3::Y * anchor.lower);
        let (base, scale) = bar_projection(view, clip, viewport)
            .unwrap_or((Vec3::new(-viewport.x, -viewport.y, -1.0), Vec2::ZERO));
        let offset = if anchor.under > 0.0 { (anchor.under + anchor.size.y) * scale.y * 0.5 } else { 0.0 };
        if art.modern {
            if let Some(bar) = art.bars.get_mut(i) {
                let pad = if anchor.under > 0.0 { 5.0 } else { 0.0 };
                bar.at = base.xy() - Vec2::Y * (offset + pad);
                bar.width = anchor.size.x * scale.x;
            }
        } else if let Some(&entity) = art.pool.get(i)
            && let Ok(mut t) = indicators.get_mut(entity)
        {
            t.set_if_neq(Transform::from_translation(base - Vec3::Y * offset).with_scale((anchor.size * scale).extend(1.0)));
        }
    }
    let surface = terrain.as_ref().and_then(|q| q.surface.as_ref());
    if surface.is_none() && drawn_ground.is_none() { return }
    let step = surface.map_or(art.ground_step, |s| s.step);
    let height = |x: f32, z: f32| surface.map_or_else(|| (drawn_ground.as_ref().unwrap().0)(x, z), |s| s.corner(x, z));
    for (&id, (_, mesh, last)) in art.focus_actors.iter().zip(&mut art.focus) {
        let (Some(p), Some(t)) = (position(id), last.as_mut()) else { continue };
        let at = Vec3::new(p.x, 0.0, p.z);
        if t.translation != at {
            t.translation = at;
            let _ = meshes.insert(mesh.id(), ground_decal(&height, t, step));
        }
    }
}

/// One cursor definition (cursors_aa.tgi).
struct CursorDef {
    frames: Vec<String>,
    loop_ms: u64,
    hotspot: Vec2,
}

#[derive(Resource, Default)]
pub struct Cursors {
    defs: HashMap<String, CursorDef>,
    loaded: bool,
    entity: Option<Entity>,
    materials: HashMap<String, Handle<ColorMaterial>>,
    started: Option<std::time::Instant>,
    requested: std::collections::HashSet<String>,
    last_ready: Option<(String, super::tex::Entry, Vec2)>,
    native: HashMap<(AssetId<Image>, (u16, u16)), CursorIcon>,
    probe_native: bool,
}

impl Cursors {
    fn load(&mut self, front: &super::front::Front) {
        self.loaded = true;
        self.probe_native = std::env::var("AA_QA_NATIVE_CURSOR").as_deref() == Ok("1");
        let data = &front.ui.store.root;
        for n in super::datafile::load(data, "Cursors/cursors_aa.tgi").iter().filter(|n| n.name.eq_ignore_ascii_case("Cursor")) {
            let ids = n.get("IDS").unwrap_or_default().to_ascii_lowercase();
            let pattern = n.get("frame_filename").unwrap_or_default().to_string();
            let mut frames = Vec::new();
            for i in 0..64 {
                let f = format!("Cursors/{}", pattern.replace("%d", &i.to_string()));
                if !data.exists(&f) {
                    break;
                }
                frames.push(format!("/{f}"));
            }
            let hs: Vec<f32> = n.get("hotspot_offset").unwrap_or("0,0").split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if !frames.is_empty() {
                self.defs.insert(
                    ids,
                    CursorDef { frames, loop_ms: n.get("loop_length_ms").and_then(|v| v.trim().parse().ok()).unwrap_or(1000), hotspot: Vec2::new(hs.first().copied().unwrap_or(0.0), hs.get(1).copied().unwrap_or(0.0)) },
                );
            }
        }
    }

    /// The OS follows the mouse even during a long game frame. Only the
    /// cursor art changes here. Hotspots are physical image pixels.
    fn native_icon(&mut self, entry: &super::tex::Entry, hot: Vec2, images: &mut Assets<Image>) -> Option<CursorIcon> {
        let [w, h] = entry.size;
        if !(1..=2048).contains(&w) || !(1..=2048).contains(&h) || !hot.is_finite()
            || hot.x < 0.0 || hot.y < 0.0 || hot.x >= w as f32 || hot.y >= h as f32
        {
            return None;
        }
        let hotspot = (hot.x as u16, hot.y as u16);
        let id = entry.image.id();
        if let Some(icon) = self.native.get(&(id, hotspot)) {
            return Some(icon.clone());
        }
        let image = images.get(id)?;
        let desc = &image.texture_descriptor;
        use bevy::render::render_resource::{TextureDimension, TextureFormat};
        if (image.width(), image.height()) != (w, h)
            || desc.dimension != TextureDimension::D2 || desc.size.depth_or_array_layers != 1
            || desc.mip_level_count != 1 || desc.sample_count != 1
            || !matches!(desc.format, TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb)
            || image.data.as_ref()?.len() != w as usize * h as usize * 4 {
            return None;
        }
        // Bevy caches platform cursors by asset ID without the hotspot.
        // Alias only a frame shared by definitions with distinct click points.
        let handle = if self.native.keys().any(|(other, _)| *other == id) {
            images.add(image.clone())
        } else {
            entry.image.clone()
        };
        let icon = CursorIcon::Custom(CustomCursor::Image(CustomCursorImage { handle, hotspot, ..default() }));
        self.native.insert((id, hotspot), icon.clone());
        Some(icon)
    }
}

/// Which cursor the current UI state shows (the state's vt+0x1C).
fn cursor_ids(front: &super::front::Front, sel: Option<&Selecting>, edge: Option<&str>) -> String {
    if front.page == super::front::Page::Game && !front.pointer_over_ui {
        if let Some(s) = sel {
            if s.drag.is_some() {
                return "multiple_select".into();
            }
            match &s.armed {
                Some(crate::ui::hud::TargetOrder::TeamFlare(_)) => return "move".into(),
                Some(crate::ui::hud::TargetOrder::Attack) => return "attack".into(),
                Some(crate::ui::hud::TargetOrder::Deploy(_)) => return "unpack".into(),
                // the commands' cursor_ids (Data/Game/actor_commands*.tgi)
                Some(crate::ui::hud::TargetOrder::Move) | Some(crate::ui::hud::TargetOrder::Rally(_)) | Some(crate::ui::hud::TargetOrder::RecruitAt(..)) => return "move".into(),
                Some(crate::ui::hud::TargetOrder::Run) => return "retreat".into(),
                Some(crate::ui::hud::TargetOrder::Guard) => return "guard".into(),
                // bombard.tgi cursor_ids, and cursor_invalid_ids while the
                // point is out of the first selected object's reach
                // (0x620C30: command type 1 only); actor_commands.tgi repair
                Some(crate::ui::hud::TargetOrder::Bombard) if s.bombard_invalid => return "bombard_invalid".into(),
                Some(crate::ui::hud::TargetOrder::Bombard) | Some(crate::ui::hud::TargetOrder::AirAttack(_)) => return "bombard".into(),
                Some(crate::ui::hud::TargetOrder::Repair) => return "repair".into(),
                // construct.tgi cursor_ids; air_recon.tgi cursor_ids explore
                Some(crate::ui::hud::TargetOrder::Construct(_)) => return "construct".into(),
                Some(crate::ui::hud::TargetOrder::AirRecon(_)) => return "explore".into(),
                Some(crate::ui::hud::TargetOrder::Explore) => return "explore".into(),
                // a general ability (cursor ids 0x13 / 0x14)
                Some(crate::ui::hud::TargetOrder::Ability(_)) => {
                    return if s.ability_valid { "faction_ability_target_valid".into() } else { "faction_ability_target".into() };
                }
                // Without an armed order the plain one stays, whatever lies under
                // it: only the targeting (0x620C30), general ability and box states
                // have cursors of their own, the others give 0 (0x4C9FA0), `primary`.
                None => {}
            }
        }
    }
    if front.page == super::front::Page::Campaign
        && front.campaign.screen == crate::campaign::Screen::Map
        && crate::campaign::map_pointer_over_world(front)
    {
        if let Some(cmd) = front.campaign.game.as_ref().and_then(|g| g.targeting.as_ref()) {
            return match cmd.data.map(|d| d.index) {
                Some(1) => "attack".into(),
                _ => "move".into(),
            };
        }
    }
    if let Some(e) = edge {
        return e.to_string();
    }
    "primary".into()
}

fn cursor_transform(window: &Window, p: Vec2, size: [u32; 2], hot: Vec2) -> Transform {
    let size = Vec2::new(size[0] as f32, size[1] as f32);
    // Top-left at the cursor minus the hotspot, window pixels y down.
    let x = p.x - hot.x + size.x * 0.5 - window.physical_width() as f32 * 0.5;
    let y = window.physical_height() as f32 * 0.5 - (p.y - hot.y + size.y * 0.5);
    Transform::from_xyz(x.floor() + 0.5 * (size.x % 2.0), y.floor(), 999.0).with_scale(size.extend(1.0))
}

/// Only the software fallback needs position updates between game ticks.
pub(super) fn present_cursor(
    cursors: Res<Cursors>,
    script: Option<Res<super::script::Script>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut sprites: Query<&mut Transform, With<CursorSprite>>,
) {
    if script.is_some() { return }
    let (Some(entity), Some((_, entry, hot)), Ok(window)) = (cursors.entity, &cursors.last_ready, windows.single()) else { return };
    if let Some(p) = window.physical_cursor_position()
        && let Ok(mut tf) = sprites.get_mut(entity)
    {
        tf.set_if_neq(cursor_transform(window, p, entry.size, *hot));
    }
}

#[allow(clippy::too_many_arguments)]
pub fn cursor(
    mut commands: Commands,
    mut cursors: ResMut<Cursors>,
    mut renderer: ResMut<super::render::UiRenderer>,
    front: Res<super::front::Front>,
    sel: Option<Res<Selecting>>,
    mut windows: Query<(Entity, &Window, &mut CursorOptions, Option<&CursorIcon>), With<PrimaryWindow>>,
    script: Option<Res<super::script::Script>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut sprite: Query<(&mut Transform, &mut MeshMaterial2d<ColorMaterial>, &mut Visibility), With<CursorSprite>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::CURSOR);
    if !cursors.loaded {
        cursors.load(&front);
    }
    let Ok((window_id, window, mut opts, current)) = windows.single_mut() else { return };
    let started = *cursors.started.get_or_insert_with(std::time::Instant::now);
    let Some(p) = front.pointer.pos.or(window.physical_cursor_position()) else {
        if let Some(e) = cursors.entity {
            if let Ok((_, _, mut v)) = sprite.get_mut(e) && *v != Visibility::Hidden {
                *v = Visibility::Hidden;
            }
        }
        return;
    };
    let (w, h) = (window.physical_width() as f32, window.physical_height() as f32);
    // the edge scroller's cursor (0x5CD480) in the battle and on the WW2 strategic map
    let campaign_edge = front.page == super::front::Page::Campaign
        && front.campaign.screen == crate::campaign::Screen::Map
        && !front.campaign.dialog_open()
        && !front.options_open()
        && front.ui.message_box.is_none()
        && crate::campaign::map_pointer_over_world(&front);
    let edge = (front.page == super::front::Page::Game || campaign_edge).then(|| {
        let (l, r, t, b) = (p.x <= 0.0, p.x >= w - 1.0, p.y <= 0.0, p.y >= h - 1.0);
        match (l, r, t, b) {
            (true, _, true, _) => Some("scroll_upleft"),
            (_, true, true, _) => Some("scroll_upright"),
            (true, _, _, true) => Some("scroll_downleft"),
            (_, true, _, true) => Some("scroll_downright"),
            (true, ..) => Some("scroll_left"),
            (_, true, ..) => Some("scroll_right"),
            (_, _, true, _) => Some("scroll_up"),
            (.., true) => Some("scroll_down"),
            _ => None,
        }
    });
    let ids = cursor_ids(&front, sel.as_deref(), edge.flatten());
    let warm = cursors.requested.insert(ids.clone());
    let Some(def) = cursors.defs.get(&ids).or(cursors.defs.get("primary")) else { return };
    let frame = ((started.elapsed().as_millis() as u64 % def.loop_ms.max(1)) * def.frames.len() as u64 / def.loop_ms.max(1)) as usize;
    let path = def.frames[frame.min(def.frames.len() - 1)].clone();
    let hot = def.hotspot;
    let key = Key { path: path.clone(), skin: None, variant: Variant::default() };
    let ready = renderer.tex.request(key, false).cloned();
    if warm {
        // Queue the animation as a unit. Keep moving the last ready cursor
        // while its replacement arrives, and retain the OS cursor at startup.
        for path in &def.frames {
            renderer.tex.request(Key { path: path.clone(), skin: None, variant: Variant::default() }, false);
        }
    }
    if let Some(entry) = ready {
        cursors.last_ready = Some((path, entry, hot));
    }
    let Some((path, entry, hot)) = cursors.last_ready.clone() else { return };
    // Scripted photographs need a rendered cursor because a screenshot
    // cannot include a native pointer. Normal play uses the window cursor.
    if (script.is_none() || cursors.probe_native)
        && let Some(icon) = cursors.native_icon(&entry, hot, &mut images)
    {
        if current != Some(&icon) {
            if cursors.probe_native {
                info!("QA native cursor: {ids} {path} {:?} hotspot {hot:?}", entry.size);
            }
            commands.entity(window_id).insert(icon);
        }
        if !opts.visible {
            opts.visible = true;
        }
        if let Some(entity) = cursors.entity.take() {
            commands.entity(entity).try_despawn();
        }
        return;
    }
    if opts.visible {
        opts.visible = false;
    }
    let mat = cursors
        .materials
        .entry(path)
        .or_insert_with(|| materials.add(ColorMaterial { texture: Some(entry.image.clone()), alpha_mode: bevy::sprite_render::AlphaMode2d::Blend, ..default() }))
        .clone();
    let t = cursor_transform(window, p, entry.size, hot);
    match cursors.entity.and_then(|e| sprite.get_mut(e).ok()) {
        Some((mut tf, mut m, mut v)) => {
            if *tf != t {
                *tf = t;
            }
            if m.0 != mat {
                m.0 = mat;
            }
            if *v != Visibility::Visible {
                *v = Visibility::Visible;
            }
        }
        None => {
            let quad = meshes.add(Rectangle::new(1.0, 1.0));
            let e = commands.spawn((Mesh2d(quad), MeshMaterial2d(mat), t, Visibility::Visible, RenderLayers::layer(UI_LAYER), CursorSprite)).id();
            cursors.entity = Some(e);
        }
    }
}
