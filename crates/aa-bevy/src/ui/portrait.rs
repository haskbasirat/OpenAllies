//! The object display's 3D views (the CompanyDisplay `PortraitButton/
//! Portrait` and `BannerButton/Banner` model widgets, `0x624270` /
//! `0x624DA0`):
//! * the portrait: the model the HUD names (the general or the leader's
//!   portrait Thing, e.g. Units/GER/GERInfantryCo/GERInfantryCOPortrait.nif, else the
//!   selected object's own model) rendered into an image the UI draws in
//!   the widget's rectangle. A portrait NIF's own NiCamera (its transform
//!   and frustum) frames it; any other model is framed as the ModelVE
//!   fit_model does it (`0x5EA730`): from the VE position 1,-1,1 (front
//!   right, above), its bounds filling the view;
//! * the banner: the selected organization's composed banner (the same
//!   layers the world banner shows) drawn inside its model's PortraitCamera bounds.
//!
//! Portraits with matching ObjectAnimation declarations and KF tracks
//! play those sequences. Other models retain the static-view fast path.
mod fit;
pub mod gallery;
mod motion;

use super::render::UiDraw;
use crate::look::OriginalMaterial;
use bevy::camera::RenderTarget;
use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use std::collections::HashMap;
use std::sync::Arc;

/// Render layer of the portrait models (only the portrait camera draws it).
pub const PORTRAIT_LAYER: usize = 5;

/// A NiCamera of a portrait NIF, in render space.
#[derive(Clone, Copy, Debug)]
struct NifCamera {
    eye: Vec3,
    dir: Vec3,
    up: Vec3,
    /// Vertical field of view (rad) from the frustum top / bottom.
    fov: f32,
    aspect: f32,
    near: f32,
    far: f32,
}

struct PortraitModel {
    parts: Vec<(Handle<Mesh>, Handle<OriginalMaterial>)>,
    camera: Option<NifCamera>,
    motion: Option<motion::Motion>,
    min: Vec3,
    max: Vec3,
}

/// The worker never touches the renderer. Only the finished meshes and decoded
/// textures are handed back to Bevy, with one texture per model URL and kind.
struct PreparedPortrait {
    parts: Vec<(Mesh, aa_assets::Material, Option<usize>)>,
    textures: Vec<Image>,
    camera: Option<NifCamera>,
    motion: Option<motion::Motion>,
    min: Vec3,
    max: Vec3,
}

#[derive(Resource, Default)]
pub struct Portraits {
    loading: Option<((String, [u8; 3]), std::thread::JoinHandle<Option<PreparedPortrait>>)>,
    models: HashMap<(String, [u8; 3]), Option<Arc<PortraitModel>>>,
    shown: Option<((String, [u8; 3]), UVec2)>,
    entities: Vec<Entity>,
    camera: Option<Entity>,
    render_frames: u8,
    render_until: f64,
    image: Option<Handle<Image>>,
    selected: Option<aa_play::Unit>,
    player: Option<motion::Player>,
}

/// Native (x, y, z up) -> render (x, z, -y).
fn to_render(p: Vec3) -> Vec3 {
    Vec3::new(p.x, p.z, -p.y)
}

fn f(bits: u32) -> f32 {
    f32::from_bits(bits)
}

/// Parent chain composed in native coordinates: p' = R s p + t.
fn world_transform(file: &aa_formats::nif::NifFile, ci: usize) -> Option<(Mat3, f32, Vec3)> {
    let local = |i: usize| -> Option<(Mat3, f32, Vec3)> {
        let o = &file.objects[i];
        let t = o.fields.f32s("translation")?;
        let r = o.fields.f32s("rotation")?;
        let s = o.fields.f32("scale").map(f).unwrap_or(1.0);
        // NiMatrix3 rows in stream order: column k = M * e_k
        let m = Mat3::from_cols(Vec3::new(f(r[0]), f(r[3]), f(r[6])), Vec3::new(f(r[1]), f(r[4]), f(r[7])), Vec3::new(f(r[2]), f(r[5]), f(r[8])));
        Some((m, s, Vec3::new(f(t[0]), f(t[1]), f(t[2]))))
    };
    let mut chain = vec![ci];
    let mut at = ci;
    while let Some(Some(p)) = file.parents.get(at) {
        chain.push(*p);
        at = *p;
        if chain.len() > 64 {
            break;
        }
    }
    // world = parent ... * local
    let (mut rot, mut scale, mut pos) = (Mat3::IDENTITY, 1.0f32, Vec3::ZERO);
    for &i in chain.iter().rev() {
        let (m, s, t) = local(i)?;
        pos += rot * (t * scale);
        rot *= m;
        scale *= s;
    }
    Some((rot, scale, pos))
}

/// The first NiCamera of a portrait NIF with its world transform.
fn nif_camera(file: &aa_formats::nif::NifFile) -> Option<NifCamera> {
    let ci = file.objects.iter().position(|o| o.is("NiCamera"))?;
    let (rot, _, pos) = world_transform(file, ci)?;
    let fr = file.objects[ci].fields.f32s("frustum")?;
    let (left, right) = (f(fr[0]), f(fr[1]));
    let (top, bottom, near, far) = (f(fr[2]), f(fr[3]), f(fr[4]), f(fr[5]));
    let aspect = ((right - left) / (top - bottom)).abs();
    if !aspect.is_finite() || aspect <= 0.0 {
        return None;
    }
    // Gamebryo cameras look down their local +X with +Y up
    let dir = to_render(rot * Vec3::X).normalize_or_zero();
    let up = to_render(rot * Vec3::Y).normalize_or_zero();
    let fov = (top.atan() - bottom.atan()).abs().max(0.05);
    Some(NifCamera { eye: to_render(pos), dir, up, fov, aspect, near: near.max(0.01), far: far.max(near + 1.0) })
}

/// Banner.nif's two nearly coincident planes share a composed HUD image.
/// Project the front plane through its authored camera using `NiBillboardNode`
/// mode 0 (`ALWAYS_FACE_CAMERA`) on its parent `Dummy` node, matching the
/// native ModelWidget 3D render.
pub(super) fn banner_bounds(bytes: &[u8]) -> Option<aa_ui::layout::Rect> {
    let file = aa_formats::nif::load(bytes).ok()?;
    let camera = nif_camera(&file)?;
    let plane = file.objects.iter().position(|o| {
        o.fields.string("name").flatten().is_some_and(|name| name.eq_ignore_ascii_case(b"DecalPlane"))
    })?;
    let vertices = file.objects[file.linked(plane, "data")?].fields.f32s("vertices")?;
    let right = camera.dir.cross(camera.up);
    let lens = Vec2::new(camera.aspect, -1.) * (camera.fov * 0.5).tan();
    // If DecalPlane sits under an NiBillboardNode (Dummy), apply the parent
    // translation in world space and orient its local axes via mode 0
    // ALWAYS_FACE_CAMERA toward camera.eye with camera.up.
    let bb_parent = file.parents.get(plane).copied().flatten().filter(|&p| file.objects[p].is("NiBillboardNode"));
    let mut lo = Vec2::splat(f32::INFINITY);
    let mut hi = Vec2::splat(f32::NEG_INFINITY);
    if let Some(bb) = bb_parent {
        let (_, bb_scale, bb_pos) = world_transform(&file, bb)?;
        let pivot = to_render(bb_pos);
        let forward = (camera.eye - pivot).normalize_or_zero();
        let bb_right = camera.up.cross(forward).normalize_or_zero();
        let bb_up = forward.cross(bb_right).normalize_or_zero();
        let po = &file.objects[plane];
        let pt = po.fields.f32s("translation")?;
        let pr = po.fields.f32s("rotation")?;
        let ps = po.fields.f32("scale").map(f).unwrap_or(1.0);
        let local_rot = Mat3::from_cols(
            Vec3::new(f(pr[0]), f(pr[3]), f(pr[6])),
            Vec3::new(f(pr[1]), f(pr[4]), f(pr[7])),
            Vec3::new(f(pr[2]), f(pr[5]), f(pr[8])),
        );
        let local_trans = Vec3::new(f(pt[0]), f(pt[1]), f(pt[2]));
        for v in vertices.chunks_exact(3) {
            let local = local_trans + local_rot * Vec3::new(f(v[0]), f(v[1]), f(v[2])) * ps;
            let world = pivot + (bb_right * local.x + bb_up * local.y + forward * local.z) * bb_scale;
            let delta = world - camera.eye;
            let depth = delta.dot(camera.dir);
            if !(camera.near..=camera.far).contains(&depth) {
                return None;
            }
            let p = Vec2::splat(0.5) + Vec2::new(delta.dot(right), delta.dot(camera.up)) / lens * (0.5 / depth);
            if !p.is_finite() {
                return None;
            }
            lo = lo.min(p);
            hi = hi.max(p);
        }
    } else {
        let (rotation, scale, offset) = world_transform(&file, plane)?;
        for v in vertices.chunks_exact(3) {
            let local = Vec3::new(f(v[0]), f(v[1]), f(v[2]));
            let delta = to_render(offset + rotation * local * scale) - camera.eye;
            let depth = delta.dot(camera.dir);
            if !(camera.near..=camera.far).contains(&depth) {
                return None;
            }
            let p = Vec2::splat(0.5) + Vec2::new(delta.dot(right), delta.dot(camera.up)) / lens * (0.5 / depth);
            if !p.is_finite() {
                return None;
            }
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    lo.cmplt(hi).all().then_some(aa_ui::layout::Rect::new(lo.x, lo.y, hi.x, hi.y))
}

#[test]
#[ignore = "requires the supplied character portrait models"]
fn character_cameras_keep_their_square_frustum_in_a_widescreen_panel() {
    use bevy::camera::CameraProjection;
    let data = aa_ui::fs::DataRoot::workspace_default();
    for model in ["Generals/GER/Manstein/MansteinPortrait.nif", "Units/GER/GERInfantryCo/GERInfantryCOPortrait.nif"] {
        let file = aa_formats::nif::load(&data.read(model).unwrap()).unwrap();
        let c = nif_camera(&file).unwrap();
        assert_eq!(c.aspect, 1.0);
        let mut lens = crate::camera::NativeProjection::fixed(PerspectiveProjection {
            fov: c.fov, aspect_ratio: c.aspect, near: c.near, far: c.far, ..default()
        });
        let before = lens.get_clip_from_view();
        lens.update(200., 143.);
        assert_eq!(before, lens.get_clip_from_view());
        assert_eq!(before.x_axis.x, before.y_axis.y);
    }
}

impl PreparedPortrait {
    fn decode(path: &str, team: [u8; 3], root: &std::path::Path, data: &aa_ui::fs::DataRoot, game: Option<&aa_play::GameData>) -> Option<Self> {
        let store = crate::preload::store(root).ok()?;
        let mut model = store.load_model(path).ok()?.prepare_serial().ok()?;
        if let Ok(fixes) = crate::preload::fixes(root) {
            let _ = fixes.apply(&store, &mut model);
        }
        let file = data.read(path).ok().and_then(|bytes| aa_formats::nif::load(&bytes).ok());
        // The truck NIF, for example, has an unrelated camera.
        let is_portrait = path.to_ascii_lowercase().contains("portrait");
        let def = game.and_then(|g| g.defs.iter().find(|d| (!is_portrait || d.id.ends_with("_portrait"))
            && d.model.as_deref().is_some_and(|m| m.eq_ignore_ascii_case(path))));
        let portrait = file.as_ref().filter(|_| is_portrait);
        let camera = portrait.and_then(nif_camera);
        let motion = portrait.and_then(|file| {
            let def = def?;
            let converted: Vec<_> = model.meshes.iter().filter(|m| !m.indices.is_empty()).map(|m| (m.name.clone(), m.vertices.len())).collect();
            motion::Motion::load(data, path, &def.id, file, &converted)
        });
        let mut parts = Vec::new();
        let mut textures = Vec::new();
        let mut slots = HashMap::new();
        let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for mesh in model.meshes.into_iter().filter(|m| !m.indices.is_empty()) {
            for v in &mesh.vertices {
                let p = Vec3::from(v.position);
                min = min.min(p);
                max = max.max(p);
            }
            let texture = mesh.material.texture.as_ref().and_then(|url| {
                let kind = crate::scene::kind(&mesh.material, team);
                *slots.entry((url.clone(), kind)).or_insert_with(|| {
                    let image = crate::textures::load(&store, url, kind).ok()?;
                    textures.push(image);
                    Some(textures.len() - 1)
                })
            });
            let mut geometry = crate::scene::model_mesh(&mesh);
            if motion.is_some() {
                geometry.asset_usage |= bevy::asset::RenderAssetUsages::MAIN_WORLD;
            }
            parts.push((geometry, mesh.material, texture));
        }
        if parts.is_empty() {
            return None;
        }
        if camera.is_none() {
            let ground = def.and_then(|d| fit::ground_size(data, path, &d.id)).unwrap_or_default();
            (min, max) = fit::bounds(file.as_ref(), min, max, ground);
        }
        Some(Self { parts, textures, camera, motion, min, max })
    }

    fn upload(self, meshes: &mut Assets<Mesh>, materials: &mut Assets<OriginalMaterial>, images: &mut Assets<Image>) -> PortraitModel {
        let textures: Vec<_> = self.textures.into_iter().map(|i| images.add(i)).collect();
        let parts = self.parts.into_iter().map(|(mesh, material, slot)| {
            let mut mat = crate::scene::standard(&material, slot.map(|i| textures[i].clone()));
            mat.extension.params.flags.w = 1.0;
            mat.extension.params.sun.w = 1.0;
            (meshes.add(mesh), materials.add(mat))
        }).collect();
        PortraitModel { parts, camera: self.camera, motion: self.motion, min: self.min, max: self.max }
    }
}

impl Portraits {
    fn request(&mut self, path: &str, team: [u8; 3], front: &super::front::Front, battle: Option<&crate::session::Battle>) {
        // One outstanding decode bounds memory while rapidly changing units.
        // When it completes only the currently selected portrait is shown.
        let key = (path.to_owned(), team);
        if self.loading.is_some() || self.models.contains_key(&key) {
            return;
        }
        let root = front.root.clone();
        let data = front.ui.store.root.clone();
        let game = battle.map(|b| b.world.data.clone());
        let model = path.to_owned();
        match std::thread::Builder::new().name("portrait".into()).spawn(move || PreparedPortrait::decode(&model, team, &root, &data, game.as_deref())) {
            Ok(job) => self.loading = Some((key, job)),
            Err(e) => {
                warn!("portrait {path}: {e}");
                self.models.insert(key, None);
            }
        }
    }

    fn poll(&mut self, meshes: &mut Assets<Mesh>, materials: &mut Assets<OriginalMaterial>, images: &mut Assets<Image>) {
        let Some((key, job)) = self.loading.take_if(|(_, job)| job.is_finished()) else { return };
        let model = job.join().ok().flatten().map(|p| Arc::new(p.upload(meshes, materials, images)));
        if model.is_none() {
            warn!("portrait model {} did not load", key.0);
        }
        self.models.insert(key, model);
    }

    fn clear(&mut self, commands: &mut Commands) {
        for e in self.entities.drain(..) {
            commands.entity(e).despawn();
        }
        self.camera = None;
        self.render_frames = 0;
        self.render_until = 0.0;
        self.shown = None;
        self.player = None;
        self.selected = None;
    }
}

/// The HUD stashes CompanyDisplay until an actual selection. Its template
/// is already loaded, so the first render target can still be prepared
/// offscreen at the exact size of the model viewport inside its border.
fn warm_rect(ui: &aa_ui::ui::Ui) -> Option<aa_ui::layout::Rect> {
    use aa_ui::{layout::layout_ve, ve::ViewElement};
    let unit = ui.store.template("UnitDisplay")?;
    let button = unit.child("PortraitButton")?;
    let mut frame = ViewElement::load(button.child("View")?).ok()?.layout;
    let mut model = ViewElement::load(button.child("Portrait")?.child("Model")?).ok()?.layout;
    layout_ve(&mut frame, None, ui.screen, ui.reference, ui.precision);
    layout_ve(&mut model, Some(&frame), ui.screen, ui.reference, ui.precision);
    let rect = model.outer.rect;
    (rect.r > rect.l && rect.b > rect.t).then_some(rect)
}

/// Match the voice system's selection gate. In the installed definitions
/// the Corps selection requests talk1, a deployed division only plays audio.
fn selected_clip<'a>(b: &crate::session::Battle, fx: &'a crate::effects::FxData, unit: aa_play::Unit) -> Option<&'a str> {
    let (def, owner) = match unit {
        aa_play::Unit::Actor(id) => {
            let a = b.world.actor(id)?;
            (a.def, a.kingdom?)
        }
        aa_play::Unit::Org(id) => {
            let o = b.world.orgs.get(id as usize)?;
            (o.def, o.kingdom)
        }
    };
    if owner != b.local { return None; }
    fx.0.actors.get(&b.world.data.def(def).id.to_ascii_lowercase())?.selected.iter()
        .find(|f| f.kind == "PLAY_OBJECT_ANIMATION" && f.frequency > 0).map(|f| f.ids.as_str())
}

pub(super) struct Warmup {
    model: String,
    rect: aa_ui::layout::Rect,
}

/// Only a real widget can publish the image or start selection animation.
/// The loading screen can prime the offscreen camera once a battle exists.
fn portrait_target<'a>(
    page: super::front::Page,
    in_battle: bool,
    widget: Option<(aa_ui::layout::Rect, &'a String)>,
    initial: Option<&'a Warmup>,
) -> Option<(aa_ui::layout::Rect, &'a String, bool)> {
    use super::front::Page;
    if matches!(page, Page::Game | Page::Campaign)
        && let Some((rect, model)) = widget
    {
        return Some((rect, model, true));
    }
    if in_battle && matches!(page, Page::Loading | Page::Game) {
        return initial.map(|prime| (prime.rect, &prime.model, false));
    }
    None
}

/// Kingdom team colour for the portrait model (0x624270 -> 0x43DA80 passes
/// the selected actor/organization's kingdom colour to the portrait VObject).
fn portrait_team(battle: Option<&crate::session::Battle>, visible: bool) -> [u8; 3] {
    let Some(b) = battle else { return crate::scene::NEUTRAL_TEAM };
    let w = &b.world;
    let color_of = |k: aa_play::KingdomId| {
        w.kingdoms
            .iter()
            .find(|x| x.id == k)
            .filter(|x| !x.independent)
            .map_or(crate::scene::NEUTRAL_TEAM, |x| x.color)
    };
    if !visible {
        return color_of(b.local);
    }
    match b.selection.first().copied() {
        Some(aa_play::Unit::Actor(id)) => w.actor(id).and_then(|a| a.kingdom).map_or(crate::scene::NEUTRAL_TEAM, color_of),
        Some(aa_play::Unit::Org(id)) => w.orgs.get(id as usize).map_or(crate::scene::NEUTRAL_TEAM, |o| color_of(o.kingdom)),
        None => crate::scene::NEUTRAL_TEAM,
    }
}

/// The portrait and banner views of this frame's draw list.
#[allow(clippy::too_many_arguments)]
pub fn update(
    mut commands: Commands,
    mut p: ResMut<Portraits>,
    battle: Option<Res<crate::session::Battle>>,
    sun: Option<Res<crate::look::SceneSun>>,
    fx: Option<Res<crate::effects::FxData>>,
    mut initial: Local<Option<Warmup>>,
    mut draw: ResMut<UiDraw>,
    front: Res<super::front::Front>,
    time: Res<Time>,
    banners: Res<super::banners::BannerArt>,
    std_materials: Res<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<OriginalMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut cameras: Query<&mut Camera>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::PORTRAIT);
    // Prime the first offscreen 3D view while the battlefield is opening.
    // The local Corps is usually the first selection. Resolve the model from
    // this battle, and never publish a portrait until the HUD asks for it.
    if let Some(b) = battle.as_ref().filter(|b| b.is_added()) {
        p.clear(&mut commands);
        // Clear cached portraits when entering a new battle because biome
        // texture variants (e.g. Arctic snow/breath overlays) can change.
        p.models.clear();
        p.loading = None;
        let first = b.world.actors.iter().find_map(|a| {
            if !a.alive || a.kingdom != Some(b.local) || a.org.is_some() {
                return None;
            }
            let def = b.world.data.def(a.def);
            (def.class == Some(aa_play::DefClass::Building) && !def.recruits.is_empty())
                .then(|| super::hud::portrait_model(&b.world, def, a.kingdom)).flatten()
        });
        *initial = None;
        if let Some(model) = first {
            let team = portrait_team(Some(b), false);
            p.request(&model, team, &front, Some(b));
            *initial = warm_rect(&front.ui).map(|rect| Warmup { model, rect });
        }
    } else if battle.is_none() {
        *initial = None;
    }
    if p.loading.is_some() {
        p.poll(&mut meshes, &mut materials, &mut images);
    }
    // the banner preview: the selected organization's composed banner
    let draw = draw.as_mut();
    draw.banner_bounds = banners.portrait_bounds;
    draw.banner = banners.selected.as_ref().and_then(|m| std_materials.get(m)).and_then(|m| m.base_color_texture.clone());
    // Only the selected minis need banner handles, not the whole army.
    draw.group_banners.clear();
    let mut found = None;
    for c in &draw.list.commands {
        let aa_ui::draw::DrawKind::External { rect, model: Some(model), .. } = &c.kind else { continue };
        if c.widget.ends_with("PortraitButton/Portrait") {
            found = Some((*rect, model));
        } else if let Some(id) = model.strip_prefix("banner:").and_then(|o| o.parse::<u32>().ok())
            && let Some(image) = banners.by_org.get(&id).and_then(|m| std_materials.get(m)).and_then(|m| m.base_color_texture.as_ref())
        {
            draw.group_banners.insert(id, image.clone());
        }
    }
    if found.is_some() && matches!(front.page, super::front::Page::Game | super::front::Page::Campaign) {
        *initial = None;
    }
    let Some((rect, model, visible)) = portrait_target(front.page, battle.is_some(), found, initial.as_ref()) else {
        p.player = None;
        p.selected = None;
        // Keep one completed view in the battle. A static model can reuse
        // the image. A portrait will restart when it becomes visible.
        let complete = p.camera.is_some_and(|e| cameras.get(e).is_ok_and(|cam| !cam.is_active));
        let keep = complete && battle.is_some() && matches!(front.page, super::front::Page::Loading | super::front::Page::Game);
        if p.shown.is_some() && !keep {
            p.clear(&mut commands);
        }
        draw.portrait = None;
        return;
    };
    let team = portrait_team(battle.as_deref(), visible);
    let model_key = (model.clone(), team);
    let size = UVec2::new(((rect.r - rect.l).round() as u32).max(1), ((rect.b - rect.t).round() as u32).max(1));
    if p.shown.as_ref().is_none_or(|(old_key, old_size)| *old_key != model_key || size != *old_size) {
        p.clear(&mut commands);
        let Some(m) = p.models.get(&model_key).cloned() else {
            p.request(model, team, &front, battle.as_deref());
            draw.portrait = None;
            return;
        };
        let key = (model_key.clone(), size);
        let Some(m) = m else {
            draw.portrait = None;
            p.shown = Some(key);
            return;
        };
        // the render target, recreated for a new size
        let image = match p.image.clone().filter(|h| images.get(h).is_some_and(|i| i.width() == size.x && i.height() == size.y)) {
            Some(h) => h,
            None => {
                let h = images.add(Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None));
                p.image = Some(h.clone());
                h
            }
        };
        let layer = RenderLayers::layer(PORTRAIT_LAYER);
        let NifCamera { eye, dir, up, aspect, fov, near, far } =
            m.camera.unwrap_or_else(|| fit::camera(m.min, m.max, size));
        let look = eye + dir;
        let up = if up.length_squared() > 0.5 { up } else { Vec3::Y };
        // 0x5EA010 + 0x888E80 + 0x89B510: ModelVE creates a white
        // NiDirectionalLight oriented to the world sun's direction.
        let to_light = sun.as_deref().map_or_else(crate::look::sun_to_light, crate::look::SceneSun::to_light);
        for (_, mat) in &m.parts {
            if let Some(mut mm) = materials.get_mut(mat) {
                mm.extension.params.sun = to_light.extend(1.0);
            }
        }
        let root = commands.spawn((Transform::IDENTITY, Visibility::Visible, layer.clone())).id();
        p.entities.push(root);
        for (mesh, mat) in &m.parts {
            commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(mat.clone()), layer.clone(), bevy::light::NotShadowCaster, bevy::light::NotShadowReceiver, ChildOf(root)));
        }
        let lens = PerspectiveProjection { fov, aspect_ratio: aspect, near, far, ..default() };
        let projection = if m.camera.is_some() {
            Projection::custom(crate::camera::NativeProjection::fixed(lens))
        } else {
            Projection::Perspective(lens)
        };
        let cam = commands
            .spawn((
                Camera3d::default(),
                Camera { order: -10, clear_color: ClearColorConfig::Custom(Color::BLACK), ..default() },
                RenderTarget::Image(image.clone().into()),
                projection,
                Transform::from_translation(eye).looking_at(look, up),
                bevy::core_pipeline::tonemapping::Tonemapping::None,
                bevy::core_pipeline::tonemapping::DebandDither::Disabled,
                bevy::light::cluster::ClusterConfig::None,
                Msaa::Off,
                layer,
            ))
            .id();
        p.entities.push(cam);
        p.camera = Some(cam);
        // Keep the camera active while async pipeline compilation and
        // mesh/texture upload finish even at 300+ FPS.
        p.render_frames = 8;
        p.render_until = time.elapsed_secs_f64() + 0.6;
        p.shown = Some(key);
    }
    let selected = battle.as_deref().filter(|_| visible).and_then(|b| b.selection.first().copied());
    if selected != p.selected {
        p.selected = selected;
        p.player = selected.and_then(|unit| {
            let model = p.models.get(&model_key)?.as_ref()?.clone();
            let cue = if front.ui.uvars.get_bool("UnitAcknowledgement") {
                fx.as_deref().and_then(|fx| selected_clip(battle.as_deref()?, fx, unit))
            } else { None };
            let seed = match unit { aa_play::Unit::Actor(id) | aa_play::Unit::Org(id) => id };
            motion::Player::start(model, cue, time.elapsed_secs_f64(), seed)
        });
    }
    let changed = p.player.as_mut().is_some_and(|player| player.sample(time.elapsed_secs_f64(), &mut meshes));
    if let Some(cam_entity) = p.camera {
        if p.render_frames > 0 {
            p.render_frames -= 1;
        } else if time.elapsed_secs_f64() >= p.render_until
            && let Ok(mut cam) = cameras.get_mut(cam_entity)
        {
            if cam.is_active != changed { cam.is_active = changed; }
            *initial = None;
        }
    }
    draw.portrait = p.image.clone().filter(|_| visible && !p.entities.is_empty());
}

#[cfg(test)]
mod warmup_tests {
    use super::{Warmup, portrait_target};
    use crate::ui::front::Page;

    #[test]
    fn hidden_camera_primes_only_for_a_battle_and_never_overrides_a_visible_portrait() {
        let rect = aa_ui::layout::Rect::new(0., 0., 128., 128.);
        let prime = Warmup { model: "corps".into(), rect };
        let selected = String::from("selected");
        let widget = Some((rect, &selected));
        for page in [Page::Loading, Page::Game] {
            assert_eq!(portrait_target(page, true, None, Some(&prime)), Some((rect, &prime.model, false)));
            assert_eq!(portrait_target(page, false, None, Some(&prime)), None);
        }
        assert_eq!(portrait_target(Page::Loading, true, widget, Some(&prime)), Some((rect, &prime.model, false)));
        assert_eq!(portrait_target(Page::Loading, true, widget, None), None);
        assert_eq!(portrait_target(Page::Game, true, widget, Some(&prime)), Some((rect, &selected, true)));
        assert_eq!(portrait_target(Page::Campaign, false, widget, None), Some((rect, &selected, true)));
        assert_eq!(portrait_target(Page::MainMenu, true, widget, Some(&prime)), None);
    }
}
