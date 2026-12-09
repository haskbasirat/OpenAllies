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
//! The focused decal follows the ground like the original's projected
//! decals (terrain decals drawn with AVar DecalDepthBias -0.00001, slope
//! scale 0): a grid over the decal square, every vertex on the drawn
//! terrain (`camera::Ground`, plus a hair, `DECAL_LIFT`, for the terrain
//! triangles between the grid points), drawn with a depth bias.
//! The bar's placement (at the object's front edge toward the camera) is
//! read from the original screenshots.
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
use bevy::window::{CursorOptions, PrimaryWindow};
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
    frames: Vec<Handle<StandardMaterial>>,
    size: Vec2,
}

/// The original selection art as Bevy materials.
#[derive(Resource, Default)]
pub struct SelectionArt {
    loaded: bool,
    quad: Handle<Mesh>,
    health: Bar,
    health_medium: Bar,
    supply: Bar,
    /// Focused and selected decals per relation (0 self, 1 friend, 2 neutral, 3 enemy).
    focused_square: Vec<Handle<StandardMaterial>>,
    selected_square: Vec<Handle<StandardMaterial>>,
    focused_circle: Vec<Handle<StandardMaterial>>,
    pool: Vec<Entity>,
    /// The focused decals (the hovered object's, a trigger's flashing ones): their
    /// entity, terrain-following mesh, and last transform used to build that mesh.
    focus: Vec<(Entity, Handle<Mesh>, Option<Transform>)>,
}

/// Vertices per side of the focused decal's ground grid.
const DECAL_GRID: usize = 9;
/// Lift over the sampled ground (m).
const DECAL_LIFT: f32 = 0.03;

/// The decal quad (unit square in its XY plane, `t` its placement) laid on
/// the ground: every grid vertex at the terrain height under it.
/// `ground(x, z)`: the drawn terrain's height at a render point.
fn ground_decal(ground: &dyn Fn(f32, f32) -> f32, t: &Transform) -> Mesh {
    let n = DECAL_GRID;
    let mut pos = Vec::with_capacity(n * n);
    let mut uv = Vec::with_capacity(n * n);
    let m = t.to_matrix();
    for j in 0..n {
        for i in 0..n {
            let (u, v) = (i as f32 / (n - 1) as f32, j as f32 / (n - 1) as f32);
            let p = m.transform_point3(Vec3::new(u - 0.5, 0.5 - v, 0.0));
            // render (x, y up, z) -> native ground (x, -z)
            let y = ground(p.x, p.z) + DECAL_LIFT;
            pos.push([p.x, y, p.z]);
            uv.push([u, v]);
        }
    }
    let mut idx = Vec::with_capacity((n - 1) * (n - 1) * 6);
    for j in 0..n - 1 {
        for i in 0..n - 1 {
            let a = (j * n + i) as u32;
            let (b, c, d) = (a + 1, a + n as u32, a + n as u32 + 1);
            idx.extend_from_slice(&[a, c, b, b, c, d]);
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

fn load_art(art: &mut SelectionArt, front: &super::front::Front, images: &mut Assets<Image>, materials: &mut Assets<StandardMaterial>, meshes: &mut Assets<Mesh>) {
    art.loaded = true;
    art.quad = meshes.add(Rectangle::new(1.0, 1.0));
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
            let m = material(images, materials, f, Color::WHITE);
            let bar = match out {
                0 => &mut art.health,
                1 => &mut art.health_medium,
                _ => &mut art.supply,
            };
            bar.frames.push(m);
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
        if let Some(r) = load_png(&conv.join("SelectedSquare.png")) {
            art.selected_square.push(material(images, materials, r, tint));
        }
        if let Some(r) = load_png(&conv.join("FocusedCircle.png")) {
            art.focused_circle.push(material(images, materials, r, tint));
        }
    }
}

/// World-space bounds (render coordinates) of an actor's model parts.
fn bounds(children: Option<&Children>, parts: &Query<(&Aabb, &GlobalTransform)>) -> Option<(Vec3, Vec3)> {
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    let mut any = false;
    for c in children.into_iter().flatten() {
        let Ok((aabb, tf)) = parts.get(*c) else { continue };
        let (c0, e) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
        for sx in [-1.0, 1.0] {
            for sy in [-1.0, 1.0] {
                for sz in [-1.0, 1.0] {
                    let p = tf.transform_point(c0 + e * Vec3::new(sx, sy, sz));
                    lo = lo.min(p);
                    hi = hi.max(p);
                    any = true;
                }
            }
        }
    }
    any.then_some((lo, hi))
}

/// Actor-local bounds of an actor's model parts (in its facing frame).
fn local_bounds(tf: &GlobalTransform, children: Option<&Children>, parts: &Query<(&Aabb, &GlobalTransform)>) -> Option<(Vec3, Vec3)> {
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
    any.then_some((lo, hi))
}

#[allow(clippy::too_many_arguments)]
pub fn update(
    mut commands: Commands,
    mut art: ResMut<SelectionArt>,
    front: Res<super::front::Front>,
    battle: Option<Res<Battle>>,
    sel: Res<Selecting>,
    flash: Res<super::objectives::ViewFlash>,
    time: Res<Time>,
    cameras: Query<&GlobalTransform, With<NativeCamera>>,
    views: Query<(&ActorView, &GlobalTransform, Option<&Children>)>,
    parts: Query<(&Aabb, &GlobalTransform)>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut indicators: Query<(&mut Transform, &mut MeshMaterial3d<StandardMaterial>, &mut Visibility), (With<Indicator>, Without<FocusDecal>)>,
    mut focus_q: Query<(&mut MeshMaterial3d<StandardMaterial>, &mut Visibility), (With<FocusDecal>, Without<Indicator>)>,
    drawn_ground: Option<Res<crate::camera::Ground>>,
) {
    let Some(b) = battle else { return };
    if !art.loaded {
        load_art(&mut art, &front, &mut images, &mut materials, &mut meshes);
    }
    let Ok(cam) = cameras.single() else { return };
    let cam_rot = cam.compute_transform().rotation;
    // toward the camera on the ground (render X/Z)
    let back = { let f = cam.forward(); Vec3::new(-f.x, 0.0, -f.z).normalize_or_zero() };
    let by_id: HashMap<u32, (GlobalTransform, Option<&Children>)> = views.iter().map(|(v, tf, c)| (v.id, (*tf, c))).collect();
    let w = &b.world;
    // (material, transform) of every indicator this frame
    let mut want: Vec<(Handle<StandardMaterial>, Transform)> = Vec::new();
    let bar = |bar: &Bar, fraction: f32| -> Option<(Handle<StandardMaterial>, Vec3)> {
        let frames = &bar.frames;
        if frames.is_empty() {
            return None;
        }
        // health01 = full (frames run from full to empty)
        let i = ((1.0 - fraction.clamp(0.0, 1.0)) * (frames.len() - 1) as f32).round() as usize;
        frames.get(i.min(frames.len() - 1)).cloned().map(|m| (m, bar.size.extend(1.0)))
    };
    let add_bars = |id: u32, want: &mut Vec<(Handle<StandardMaterial>, Transform)>| {
        let Some(a) = w.actor(id).filter(|a| a.alive) else { return };
        let Some((tf, children)) = by_id.get(&id) else { return };
        let pos = tf.translation();
        let def = w.data.def(a.def);
        let radius = bounds(*children, &parts).map(|(lo, hi)| ((hi - lo) * Vec3::new(0.5, 0.0, 0.5)).length()).unwrap_or(0.5);
        let base = pos + back * radius + Vec3::Y * 0.05;
        let health = if def.health > 0.0 { a.health / def.health } else { 1.0 };
        let building = def.class == Some(aa_play::DefClass::Building);
        let up = cam_rot * Vec3::Y;
        let mut below = 0.0;
        if let Some((m, s)) = bar(if building { &art.health_medium } else { &art.health }, health) {
            want.push((m, Transform::from_translation(base).with_rotation(cam_rot).with_scale(s)));
            below = s.y;
        }
        // a supply relay (HQSupplyComponent is_relay, stockpile_max 90;
        // depots 60) adds its stockpile bar under the health bar (the cyan
        // bar under the HQ in the original)
        if def.supply_relay && def.supply_stockpile_max > 0.0 {
            let stock = w.books.actor(id).map_or(0.0, |s| s.supply_stock);
            if let Some((m, s)) = bar(&art.supply, stock / def.supply_stockpile_max) {
                want.push((m, Transform::from_translation(base - up * (below + s.y) * 0.5).with_rotation(cam_rot).with_scale(s)));
            }
        }
    };
    for u in &b.selection {
        match *u {
            Unit::Org(o) => {
                if let Some(org) = w.orgs.get(o as usize) {
                    for m in &org.members {
                        add_bars(*m, &mut want);
                    }
                }
            }
            Unit::Actor(a) => add_bars(a, &mut want),
        }
    }
    // Ground focus/selection decals:
    // - Buildings show FocusedSquare (4 corners) when hovered, boxed, or flashed,
    //   and SelectedSquare when selected (not currently hovered/flashed).
    // - Organization units (soldiers, tanks, artillery, HQ trucks) highlight their
    //   floating banner via banners.rs, never a ground circle.
    // - Standalone trucks (supply/depot/motorpool/etc.) do not draw a hover circle.
    let mut focus: Vec<(Handle<StandardMaterial>, Transform)> = Vec::new();
    let mut seen_decal: Vec<u32> = Vec::new();
    let now = time.elapsed_secs();
    let lit = flash.actors.iter().filter(|(_, s)| flash.lit(**s, now)).map(|(a, _)| *a);
    let boxed = sel.box_candidates.iter().filter_map(|u| if let Unit::Actor(a) = u { Some(*a) } else { None });
    let mut push_decal = |id: u32, selected_only: bool| {
        if seen_decal.contains(&id) {
            return;
        }
        let Some(a) = w.actor(id).filter(|a| a.alive) else { return };
        let Some((tf, children)) = by_id.get(&id) else { return };
        let def = w.data.def(a.def);
        let building = def.class == Some(aa_play::DefClass::Building);
        // Never draw ground rings under org members, trucks, combat units, or aircraft.
        if !building {
            if selected_only || a.org.is_some() || def.flying || matches!(def.class, Some(aa_play::DefClass::Truck | aa_play::DefClass::Member | aa_play::DefClass::Organization)) {
                return;
            }
        }
        let relation = aa_play::setup::relation(w, Some(b.local), a.kingdom) as usize;
        let m = if building {
            if selected_only {
                art.selected_square.get(relation.min(3)).or_else(|| art.focused_square.get(relation.min(3))).cloned()
            } else {
                art.focused_square.get(relation.min(3)).cloned()
            }
        } else {
            art.focused_circle.get(relation.min(3)).cloned()
        };
        let Some(m) = m else { return };
        seen_decal.push(id);
        let pos = tf.translation();
        let rot = Quat::from_rotation_y(crate::battle_view::render_yaw(a.facing)) * Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let (center, scale) = if building {
            match local_bounds(tf, *children, &parts) {
                Some((lo, hi)) => {
                    let lc = Vec3::new((lo.x + hi.x) * 0.5, 0.0, (lo.z + hi.z) * 0.5);
                    let wc = tf.transform_point(lc);
                    let sx = ((hi.x - lo.x) * 1.08).max(1.2);
                    let sz = ((hi.z - lo.z) * 1.08).max(1.2);
                    (Vec3::new(wc.x, 0.0, wc.z), Vec3::new(sx, sz, 1.0))
                }
                None => (Vec3::new(pos.x, 0.0, pos.z), Vec3::new(2.0, 2.0, 1.0)),
            }
        } else {
            let size = bounds(*children, &parts).map(|(lo, hi)| (hi.x - lo.x).max(hi.z - lo.z).max(1.0) * 1.05).unwrap_or(1.2);
            (Vec3::new(pos.x, 0.0, pos.z), Vec3::new(size, size, 1.0))
        };
        focus.push((m, Transform::from_translation(center).with_rotation(rot).with_scale(scale)));
    };
    for id in sel.hover.into_iter().chain(lit).chain(boxed) {
        push_decal(id, false);
    }
    for u in &b.selection {
        match *u {
            Unit::Actor(a) => push_decal(a, true),
            Unit::Org(o) => {
                if let Some(org) = w.orgs.get(o as usize) {
                    for &m in &org.members {
                        if w.actor(m).is_some_and(|a| w.data.def(a.def).class == Some(aa_play::DefClass::Building)) {
                            push_decal(m, true);
                        }
                    }
                }
            }
        }
    }
    // pooled entities
    while art.pool.len() < want.len() {
        let e = commands
            .spawn((
                Mesh3d(art.quad.clone()),
                MeshMaterial3d(art.health.frames.first().cloned().or(art.focused_circle.first().cloned()).unwrap_or_default()),
                Transform::default(),
                Visibility::Hidden,
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
                Indicator,
            ))
            .id();
        art.pool.push(e);
    }
    // the focused decals' own entities and meshes
    while art.focus.len() < focus.len() {
        let mesh = meshes.add(ground_decal(&|_, _| 0.0, &Transform::default()));
        let e = commands
            .spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(art.focused_circle.first().cloned().unwrap_or_default()),
                Transform::IDENTITY,
                Visibility::Hidden,
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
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
                        let height = |x: f32, z: f32| match &drawn_ground {
                            Some(g) => (g.0)(x, z),
                            None => w.map.height_at(Vec2::new(x, -z)),
                        };
                        let _ = meshes.insert(mesh.id(), ground_decal(&height, t));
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
        let Ok((mut tf, mut mat, mut vis)) = indicators.get_mut(*e) else { continue };
        match want.get(i) {
            Some((m, t)) => {
                if *tf != *t {
                    *tf = *t;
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
}

impl Cursors {
    fn load(&mut self, front: &super::front::Front) {
        self.loaded = true;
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
}

/// Which cursor the current UI state shows (the state's vt+0x1C).
fn cursor_ids(front: &super::front::Front, sel: Option<&Selecting>, edge: Option<&str>) -> String {
    if front.page == super::front::Page::Game && !front.pointer_over_ui {
        if let Some(s) = sel {
            if s.drag.is_some() {
                return "multiple_select".into();
            }
            match &s.armed {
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
                None => {
                    if let Some(c) = s.hover_cursor {
                        return c.into();
                    }
                }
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

#[allow(clippy::too_many_arguments)]
pub fn cursor(
    mut commands: Commands,
    mut cursors: ResMut<Cursors>,
    mut renderer: ResMut<super::render::UiRenderer>,
    front: Res<super::front::Front>,
    sel: Option<Res<Selecting>>,
    mut windows: Query<(&Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut sprite: Query<(&mut Transform, &mut MeshMaterial2d<ColorMaterial>, &mut Visibility), With<CursorSprite>>,
) {
    if !cursors.loaded {
        cursors.load(&front);
    }
    let Ok((window, mut opts)) = windows.single_mut() else { return };
    let started = *cursors.started.get_or_insert_with(std::time::Instant::now);
    let Some(p) = front.pointer.pos.or(window.physical_cursor_position()) else {
        if let Some(e) = cursors.entity {
            if let Ok((_, _, mut v)) = sprite.get_mut(e) {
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
    let Some(def) = cursors.defs.get(&ids).or(cursors.defs.get("primary")) else { return };
    let frame = ((started.elapsed().as_millis() as u64 % def.loop_ms.max(1)) * def.frames.len() as u64 / def.loop_ms.max(1)) as usize;
    let path = def.frames[frame.min(def.frames.len() - 1)].clone();
    let hot = def.hotspot;
    let key = Key { path: path.clone(), skin: None, variant: Variant::default() };
    renderer.tex.prepare([key.clone()], &mut images);
    let Some(entry) = renderer.tex.get(&key).cloned() else { return };
    opts.visible = false;
    let mat = cursors
        .materials
        .entry(path)
        .or_insert_with(|| materials.add(ColorMaterial { texture: Some(entry.image.clone()), alpha_mode: bevy::sprite_render::AlphaMode2d::Blend, ..default() }))
        .clone();
    let size = Vec2::new(entry.size[0] as f32, entry.size[1] as f32);
    // top-left at the cursor minus the hotspot, window pixels y down
    let x = p.x - hot.x + size.x * 0.5 - w * 0.5;
    let y = h * 0.5 - (p.y - hot.y + size.y * 0.5);
    let t = Transform::from_xyz(x.floor() + 0.5 * (size.x % 2.0), y.floor(), 999.0).with_scale(Vec3::new(size.x, size.y, 1.0));
    match cursors.entity.and_then(|e| sprite.get_mut(e).ok()) {
        Some((mut tf, mut m, mut v)) => {
            *tf = t;
            if m.0 != mat {
                m.0 = mat;
            }
            *v = Visibility::Visible;
        }
        None => {
            let quad = meshes.add(Rectangle::new(1.0, 1.0));
            let e = commands.spawn((Mesh2d(quad), MeshMaterial2d(mat), t, Visibility::Visible, RenderLayers::layer(UI_LAYER), CursorSprite)).id();
            cursors.entity = Some(e);
        }
    }
}
