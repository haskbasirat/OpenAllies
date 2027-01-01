//! Organization banners, from the original data and art:
//! * every organization (regiment, HQ organization) shows its banner, the
//!   organization's own view model (template_organization.tgi [View]
//!   `banner_ids` / `banner_icon`, `z_offset` 5 for AAOrganization),
//!   Organizations/Banners/Shared/Banner.nif: a 2.41 m camera-facing
//!   billboard (NiBillboardNode mode 0, zMode11) of two planes,
//!   `PlayerColorPlane` (BannerPlayerColor.png in the kingdom colour, the
//!   EmRC ambient and emissive replacement) and `DecalPlane` (alpha test 130), drawn at
//!   the organization's position (OrgCombat +20/+24, it follows the leader)
//!   raised by `z_offset` over the ground;
//! * the decal plane layers template_banner_aa.tgi's AABanner decals in list
//!   order: the nation base frame `%sBannerBase.png` (Banner resource_prefix),
//!   rout (flashing), out of supply, upkeep shortage (flashing), entrenched,
//!   the banner icon, engaged, the experience rank (BannerRankBase /
//!   BannerRank1..3 by level) and the HQ badge (BADGE: the division
//!   insignia of the organization's HQ, Nations/<nation>.tgi [Badge]);
//! * a selected organization's view shows the VFXMoraleBar
//!   (Effects/MoraleBar/MoraleBar.NIF) above its banner;
//! * a focused organization (cursor over the banner or a member, or
//!   selected itself or through its structure) shows
//!   `banner_focus_vfx` (Effects/Selection/BannerFocus.NIF, BannerFocusBase)
//!   tinted with the diplomatic colour (0x454DC0: self green, friend blue,
//!   neutral grey 0.8, enemy red).
//!
//! Expanded 16.1 scales the banner by camera zoom (0x44EAD1). Perspective
//! still makes a more distant regiment's banner slightly smaller.
//!
//! HQ numbers belong to the simulation. The selected nation table keeps
//! the original slot order, including Expanded's additional insignia.
//!
//! The moving banner rises over the formation (Expanded 16.1 0x44E9C3,
//! 0x44DF20, 0x44E250). The morale bar is attached to the top of that model.
use super::datafile::{self, Node};
use super::nifart;
use crate::battle_view::{ActorView, to_render};
use crate::camera::NativeCamera;
use crate::input::Selecting;
use crate::session::Battle;
use aa_play::Unit;
use bevy::camera::primitives::{Frustum, Sphere};
use bevy::prelude::*;
use std::collections::HashMap;

const NO_LAYER: u16 = u16::MAX;

/// Compact stack-only cache key for a composed banner texture, avoiding
/// per-frame `Vec<String>` and `format!` allocations.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct CompactKey {
    color: [u8; 3],
    /// Bits: 0=rout, 1=out_of_supply, 2=bleeding, 3=entrenched, 4=engaged,
    /// bits 5..7 = rank level (0..=3).
    flags: u8,
    base_layer: u16,
    icon_layer: u16,
    badge_layer: u16,
}

impl CompactKey {
    const ROUT: u8 = 1 << 0;
    const OUT_OF_SUPPLY: u8 = 1 << 1;
    const BLEEDING: u8 = 1 << 2;
    const ENTRENCHED: u8 = 1 << 3;
    const ENGAGED: u8 = 1 << 4;

    #[inline]
    fn new(
        color: [u8; 3],
        base_layer: u16,
        icon_layer: u16,
        badge_layer: u16,
        rout: bool,
        out_of_supply: bool,
        bleeding: bool,
        entrenched: bool,
        engaged: bool,
        rank: u8,
    ) -> Self {
        let mut flags = (rank.min(3)) << 5;
        if rout { flags |= Self::ROUT; }
        if out_of_supply { flags |= Self::OUT_OF_SUPPLY; }
        if bleeding { flags |= Self::BLEEDING; }
        if entrenched { flags |= Self::ENTRENCHED; }
        if engaged { flags |= Self::ENGAGED; }
        Self { color, flags, base_layer, icon_layer, badge_layer }
    }

    #[inline]
    fn rank(self) -> usize {
        ((self.flags >> 5) & 0x3) as usize
    }
}

#[derive(Clone, Copy, Debug)]
struct CachedDefBanner {
    known: bool,
    z_offset: f32,
    icon_layer: u16,
    /// `None` = use the kingdom's faction banner, `Some(NO_LAYER)` = ambient/hidden,
    /// `Some(id)` = explicit base frame layer id.
    explicit_base: Option<u16>,
}

#[derive(Clone, Debug, Default)]
struct CachedKingdomBanner {
    id: u32,
    nation_base: u16,
    badges: Vec<u16>,
}

#[derive(Clone, Copy, Debug, Default)]
struct SharedDecalIds {
    rout: u16,
    out_of_supply: u16,
    bleeding: u16,
    entrenched: u16,
    engaged: u16,
    ranks: [u16; 4],
}

/// The flashing decals' toggle (AVar UIFlashToggleSeconds).
const FLASH_SECONDS: f32 = 0.5;
const BANNER_PATH: &str = "Organizations/Banners/Shared/Banner.nif";
const MORALE_PATH: &str = "Effects/MoraleBar/MoraleBar.NIF";

/// 0x451961 sends the same replacement colour for ambient and emissive.
/// 0x716BA0 applies both to the EmRC plane. Its diffuse is zero. Restore
/// the original palette value where possible before clamping the sum.
fn player_tint(color: [u8; 3], palette: &[(String, [f32; 3])], ambient: [f32; 3]) -> [u8; 3] {
    let rgb = palette.iter()
        .map(|(_, rgb)| *rgb)
        .find(|rgb| rgb.map(|v| (v * 255.).round() as u8) == color || rgb.map(|v| (v * 255.) as u8) == color)
        .unwrap_or_else(|| color.map(|c| f32::from(c) / 255.));
    std::array::from_fn(|i| ((rgb[i] + rgb[i] * ambient[i]).clamp(0., 1.) * 255.).round() as u8)
}

/// NiFlipController advances through equal-duration frames. 0x44C625
/// converts morale points to a fraction of the live maximum and 0x44C645
/// inverts it, stopping just before the wrap at the end of the sequence.
fn morale_frame(points: f32, maximum: f32, frames: usize) -> usize {
    let share = if maximum > 0. { (points / maximum).clamp(0., 1.) } else { 1. };
    (((1. - share) * frames as f32) as usize).min(frames.saturating_sub(1))
}

/// The attachment height is in world space, while the morale plane's
/// internal offset follows the billboard (NiBillboardNode).
fn morale_position(pos: Vec3, up: Vec3, zoom: f32, banner_top: f32, bar_center: f32) -> Vec3 {
    pos + (Vec3::Y * banner_top + up * bar_center) * zoom
}

/// Gamebryo `NiBillboardNode` mode 0 (`ALWAYS_FACE_CAMERA`): local +Z points
/// from the billboard pivot toward the camera eye, with +Y aligned to camera up.
fn billboard_always_face(pivot: Vec3, cam_pos: Vec3, cam_up: Vec3, fallback: Quat) -> Quat {
    let forward = (cam_pos - pivot).normalize_or_zero();
    let right = cam_up.cross(forward).normalize_or_zero();
    let up = forward.cross(right).normalize_or_zero();
    if right.length_squared() < 0.5 || up.length_squared() < 0.5 {
        return fallback;
    }
    Quat::from_mat3(&Mat3::from_cols(right, up, forward))
}

/// Extract `(world_dummy_offset_render, plane_local_offset)` for a billboard
/// plane (`DecalPlane` in `Banner.nif`, `EntrenchedPlane` in `BannerFocus.NIF`).
fn billboard_offsets(bytes: &[u8], plane_name: &[u8]) -> Option<(Vec3, Vec3)> {
    let file = aa_formats::nif::load(bytes).ok()?;
    let plane = file.objects.iter().position(|o| {
        o.fields.string("name").flatten().is_some_and(|n| n.eq_ignore_ascii_case(plane_name))
    })?;
    let vec3 = |i: usize| -> Option<Vec3> {
        let t = file.objects[i].fields.f32s("translation")?;
        Some(Vec3::new(f32::from_bits(t[0]), f32::from_bits(t[1]), f32::from_bits(t[2])))
    };
    let plane_local = vec3(plane)?;
    let mut dummy_world = Vec3::ZERO;
    let mut at = file.parents.get(plane).copied().flatten();
    while let Some(i) = at {
        if let Some(t) = vec3(i) {
            dummy_world += t;
        }
        at = file.parents.get(i).copied().flatten();
    }
    Some((to_render(dummy_world), plane_local))
}

/// Per-organization anchor interpolation (`0x4519B0` / `0x57C080`), preserving
/// the native catchup lag rather than snapping onto the leader's render position.
#[derive(Clone, Copy)]
struct Anchor {
    tick: u64,
    prev: Vec2,
    cur: Vec2,
    shown: Vec2,
}

impl Anchor {
    fn completed(old: Option<Self>, tick: u64, point: Vec2, motion: Option<f32>, fraction: f32) -> Self {
        let (prev, cur) = match old {
            // A preview can lack a group centre (no watched member in
            // sight). Supply the authoritative endpoint without starting
            // the same interval again from its already interpolated pose.
            Some(a) if a.tick == tick => (a.prev, if motion.is_some() { point } else { a.cur }),
            Some(a) if tick > a.tick && (tick - a.tick <= 2 || (point - a.cur).length_squared() < 4.0) => {
                (if motion.is_some() { a.shown } else { a.cur }, point)
            }
            _ => (point, point),
        };
        Self { tick, prev, cur, shown: prev.lerp(cur, motion.unwrap_or(fraction)) }
    }
}

/// Positions for the last frame approved by the battle's visibility checks.
/// Indices refer to the existing flag, banner, focus and morale draws.
struct BannerPose {
    anchor: Option<Anchor>,
    members: std::ops::Range<usize>,
    centre: Vec2,
    ground: f32,
    offset: f32,
    flag: Option<usize>,
    layers: [Option<usize>; 3],
}

impl BannerPose {
    fn centre_at(&self, alpha: f32, members: &[u32], position: impl Fn(u32) -> Option<Vec3>) -> Option<Vec2> {
        if let Some(anchor) = self.anchor {
            return Some(anchor.prev.lerp(anchor.cur, alpha.clamp(0.0, 1.0)));
        }
        let mut sum = Vec3::ZERO;
        let mut count = 0;
        for &id in &members[self.members.clone()] {
            if let Some(point) = position(id) {
                sum += point;
                count += 1;
            }
        }
        (count != 0).then(|| Vec2::new(sum.x, -sum.z) / count as f32)
    }
}

#[derive(Component)]
pub struct BannerEntity;

/// Presentation time for the two banner transitions. At creation 0x44EF10
/// puts a moving regiment at full height. Each later change of direction
/// restarts the duration from its corresponding endpoint (0x44E9D6).
#[derive(Clone, Copy)]
struct Raise {
    moving: bool,
    until: f32,
}

fn lift(state: &mut Option<Raise>, moving: bool, now: f32, height: f32, duration: f32) -> f32 {
    let r = state.get_or_insert(Raise { moving, until: now });
    if r.moving != moving {
        r.moving = moving;
        r.until = now + duration;
    }
    let remaining = if duration > 0.0 && now < r.until {
        (r.until - now) / duration
    } else {
        0.0
    };
    height * if moving { 1.0 - remaining } else { remaining }
}

/// A thing's banner fields ([View], last definition wins).
#[derive(Clone, Debug, Default)]
struct ThingBanner {
    banner_ids: Option<String>,
    icon: Option<String>,
    z_offset: f32,
}

/// Where a regiment's flag stands, for the Modern interface (`modern/flags.rs`).
#[derive(Clone, Debug)]
pub struct FlagSpot {
    pub org: u32,
    /// The middle of the original banner, in render space.
    pub at: Vec3,
    /// The texture of its headquarters' badge.
    pub badge: Option<String>,
}

#[derive(Resource, Default)]
pub struct BannerArt {
    /// The Modern interface draws its own flags: only their places are worked out.
    pub modern: bool,
    pub flags: Vec<FlagSpot>,
    /// The banner material of the object display's organization.
    pub selected: Option<Handle<StandardMaterial>>,
    /// GroupDisplay minis and regiments attached to the selected HQ.
    pub by_org: HashMap<u32, Handle<StandardMaterial>>,
    /// The composed decal's bounds in its ModelWidget, independent of world zoom.
    pub(super) portrait_bounds: Option<aa_ui::layout::Rect>,
    loaded: bool,
    quad: Handle<Mesh>,
    banner_quad: Handle<Mesh>,
    size: f32,
    banner_top: f32,
    banner_dummy: Vec3,
    banner_local: Vec3,
    focus_dummy: Vec3,
    focus_local: Vec3,
    things: HashMap<String, ThingBanner>,
    /// banner ids -> resource prefix (Organizations/Banners/*.tgi).
    banners: HashMap<String, String>,
    /// Interned decal texture paths (`u16` index -> path) for zero-alloc keys.
    layer_paths: Vec<String>,
    layer_ids: HashMap<String, u16>,
    shared_decals: SharedDecalIds,
    layers: HashMap<u16, Option<image::RgbaImage>>,
    composed: HashMap<CompactKey, Handle<StandardMaterial>>,
    /// Per-battle cached def banner metadata indexed by `DefId`.
    def_cache: Vec<Option<CachedDefBanner>>,
    /// Per-battle cached kingdom banner metadata aligned with `world.kingdoms`.
    kingdom_cache: Vec<CachedKingdomBanner>,
    /// Per-org cached `(CompactKey, Handle<StandardMaterial>)` to skip HashMap lookups.
    org_mat: Vec<Option<(CompactKey, Handle<StandardMaterial>)>>,
    /// The frame each composed banner was first asked for (see `ready_look`).
    born: HashMap<CompactKey, u32>,
    frame: u32,
    /// Reusable generation-stamped actor view positions indexed by `ActorId`.
    view_pos: Vec<(u64, Vec3)>,
    view_gen: u64,
    /// Reusable per-frame scratch buffers.
    selected_buf: Vec<u32>,
    focused_buf: Vec<u32>,
    want_buf: Vec<(Handle<Mesh>, Handle<StandardMaterial>, Transform)>,
    tints: Vec<[u8; 3]>,
    focus: Vec<Handle<StandardMaterial>>,
    focus_size: f32,
    morale: Vec<Handle<StandardMaterial>>,
    morale_size: Vec2,
    morale_center: f32,
    raise: Vec<Option<Raise>>,
    anchors: Vec<Option<Anchor>>,
    poses: Vec<BannerPose>,
    pose_members: Vec<u32>,
    pose_time: f32,
    dots_draw_slots: Vec<Option<crate::dots::DotsSlotId>>,
    raise_settings: Option<(f32, f32)>,
    pool: Vec<Entity>,
    bevy_pool_active: bool,
    dots_quad_mesh: Option<crate::dots::DotsMeshId>,
    dots_banner_mesh: Option<crate::dots::DotsMeshId>,
    dots_slots: Vec<crate::dots::DotsSlotId>,
    dots_active_len: usize,
    /// Banners drawn this frame: (organization, render centre, half size),
    /// for picking.
    pub placed: Vec<(u32, Vec3, f32)>,
}

fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// Template chain fields and children, then the node's own (as
/// gamedata::GameData::resolve).
fn resolve(templates: &HashMap<String, Node>, n: &Node, depth: u32) -> Node {
    let parent = n.attrs.get("template").or(n.attrs.get("inherit")).or(n.attrs.get("Template")).or(n.attrs.get("Inherit")).map(|s| lower(s));
    let mut out = match parent.and_then(|p| templates.get(&p)).filter(|_| depth < 24) {
        Some(t) => resolve(templates, t, depth + 1),
        None => Node::default(),
    };
    out.name = n.name.clone();
    out.args = n.args.clone();
    out.attrs = n.attrs.clone();
    for (k, v) in &n.fields {
        match out.fields.iter_mut().find(|(x, _)| x.eq_ignore_ascii_case(k)) {
            Some(f) => f.1 = v.clone(),
            None => out.fields.push((k.clone(), v.clone())),
        }
    }
    for c in &n.children {
        out.children.push(resolve(templates, c, depth + 1));
    }
    out
}

/// A field of the merged [View] children (later definitions win).
fn view_field(n: &Node, key: &str) -> Option<String> {
    n.children_named("View").filter_map(|v| v.get(key)).last().map(str::to_string)
}

fn data_path(p: &str) -> String {
    p.trim().trim_start_matches(['/', '\\']).replace('\\', "/")
}

impl BannerArt {
    fn load(&mut self, front: &super::front::Front, images: &mut Assets<Image>, materials: &mut Assets<StandardMaterial>, meshes: &mut Assets<Mesh>) {
        let t0 = std::time::Instant::now();
        self.raise_settings = front.ui.avars.float("BannerRaiseHeight")
            .zip(front.ui.avars.float("BannerRaiseSpeed"));
        self.load_inner(front, images, materials, meshes);
        info!("banners: data loaded in {:.0} ms", t0.elapsed().as_secs_f32() * 1000.0);
    }

    fn load_inner(&mut self, front: &super::front::Front, images: &mut Assets<Image>, materials: &mut Assets<StandardMaterial>, meshes: &mut Assets<Mesh>) {
        self.loaded = true;
        self.quad = meshes.add(Rectangle::new(1.0, 1.0));
        // Banner.nif DecalPlane uses authored slightly-inset UVs to keep the 1 px
        // outer border crisp under bilinear filtering + alpha test.
        let mut banner_mesh = Mesh::from(Rectangle::new(1.0, 1.0));
        if let Some(bevy::mesh::VertexAttributeValues::Float32x2(uvs)) = banner_mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0) {
            for uv in uvs.iter_mut() {
                uv[0] = 0.00297 + uv[0] * (0.99797 - 0.00297);
                uv[1] = 0.00296 + uv[1] * (0.99796 - 0.00296);
            }
        }
        self.banner_quad = meshes.add(banner_mesh);
        let data = &front.ui.store.root;
        // the TGI part, parsed in the background since startup ([`warm`])
        let warmed = WARM.lock().ok().and_then(|mut g| g.take()).and_then(|h| h.join().ok());
        let parsed = warmed.unwrap_or_else(|| parse(data));
        self.things = parsed.things;
        self.banners = parsed.banners;
        self.shared_decals = SharedDecalIds {
            rout: self.intern_layer("Organizations/Banners/Shared/BannerRout.png"),
            out_of_supply: self.intern_layer("Organizations/Banners/Shared/BannerOutOfSupply.png"),
            bleeding: self.intern_layer("Organizations/Banners/Shared/BannerBleeding.png"),
            entrenched: self.intern_layer("Organizations/Banners/Shared/BannerEntrenched.png"),
            engaged: self.intern_layer("Organizations/Banners/Shared/BannerEngaged1.png"),
            ranks: [
                self.intern_layer("Organizations/Banners/Shared/BannerRankBase.png"),
                self.intern_layer("Organizations/Banners/Shared/BannerRank1.png"),
                self.intern_layer("Organizations/Banners/Shared/BannerRank2.png"),
                self.intern_layer("Organizations/Banners/Shared/BannerRank3.png"),
            ],
        };
        self.load_assets(data, images, materials);
        // The model is not centred at the origin. Use the transformed
        // NIF bounds so the edge and the morale attachment stay together.
        self.banner_top = self.size * 0.5;
        if let Ok(store) = crate::preload::store(&front.root) {
            if let Ok(model) = store.load_model(BANNER_PATH) {
                self.banner_top = model.bounds.max[1];
            }
            if let Ok(model) = store.load_model(MORALE_PATH) {
                self.morale_center = (model.bounds.min[1] + model.bounds.max[1]) * 0.5;
            }
        }
    }
}

/// The banner data of the TGI files: thing banner fields, banner resource
/// prefixes. Nation badges come from the battle's own rules below.
struct Parsed {
    things: HashMap<String, ThingBanner>,
    banners: HashMap<String, String>,
}

/// Parsed on a background thread from the start, so the first battle frame
/// does not spend ~0.1 s reading every regiment file.
static WARM: std::sync::Mutex<Option<std::thread::JoinHandle<Parsed>>> = std::sync::Mutex::new(None);

/// Start parsing the banner data in the background (once, at startup).
pub fn warm(root: aa_ui::fs::DataRoot) {
    if let Ok(mut g) = WARM.lock() {
        if g.is_none() {
            *g = Some(std::thread::spawn(move || parse(&root)));
        }
    }
}

fn parse(data: &aa_ui::fs::DataRoot) -> Parsed {
    let mut out = Parsed { things: HashMap::new(), banners: HashMap::new() };
    {
        // templates (Templates/ and the regiment files' own) and things
        let mut files = super::gamedata::files_with(data, "Templates", ".tgi", false);
        files.extend(super::gamedata::files_with(data, "Regiments", ".tgi", true));
        let mut templates: HashMap<String, Node> = HashMap::new();
        let mut things: Vec<Node> = Vec::new();
        for f in &files {
            for n in datafile::load(data, f) {
                if n.name.eq_ignore_ascii_case("Template") {
                    if let Some(name) = n.args.first() {
                        templates.insert(lower(name), n.clone());
                    }
                } else if n.name.eq_ignore_ascii_case("Thing") {
                    things.push(n);
                }
            }
        }
        for t in &things {
            let r = resolve(&templates, t, 0);
            let Some(ids) = r.get("IDS") else { continue };
            let icon = view_field(&r, "banner_icon").filter(|s| !s.eq_ignore_ascii_case("null") && !s.contains('%')).map(|s| data_path(&s));
            out.things.insert(
                lower(ids),
                ThingBanner {
                    banner_ids: view_field(&r, "banner_ids").map(|s| lower(&s)),
                    icon,
                    z_offset: view_field(&r, "z_offset").and_then(|s| s.trim().parse().ok()).unwrap_or(0.0),
                },
            );
        }
        for f in super::gamedata::files_with(data, "Organizations/Banners", ".tgi", false) {
            for n in datafile::load(data, &f).iter().filter(|n| n.name.eq_ignore_ascii_case("Banner")) {
                if let (Some(ids), Some(prefix)) = (n.get("ids").or(n.get("IDS")), n.get("resource_prefix")) {
                    out.banners.insert(lower(ids), prefix.to_string());
                }
            }
        }
    }
    out
}

impl BannerArt {
    fn load_assets(&mut self, data: &aa_ui::fs::DataRoot, images: &mut Assets<Image>, materials: &mut Assets<StandardMaterial>) {
        // model sizes and NiBillboardNode / plane offsets
        let banner = data.read(BANNER_PATH).ok();
        self.size = banner.as_deref().and_then(nifart::extent).map(|(w, _)| w).unwrap_or(2.41);
        self.portrait_bounds = banner.as_deref().and_then(super::portrait::banner_bounds);
        (self.banner_dummy, self.banner_local) = banner
            .as_deref()
            .and_then(|b| billboard_offsets(b, b"DecalPlane"))
            .unwrap_or((to_render(Vec3::new(0.030, -0.060, 0.036)), Vec3::new(-0.003906, 0.006639, 0.045209)));
        let focus_bytes = data.read("Effects/Selection/BannerFocus.NIF").ok();
        if let Some(bytes) = focus_bytes.as_deref() {
            self.focus_size = nifart::extent(bytes).map(|(w, _)| w).unwrap_or(self.size);
        }
        (self.focus_dummy, self.focus_local) = focus_bytes
            .as_deref()
            .and_then(|b| billboard_offsets(b, b"EntrenchedPlane"))
            .unwrap_or((to_render(Vec3::new(0.030, -0.060, 0.036)), Vec3::new(-0.003906, 0.006639, 0.105184)));
        if let Some(img) = self.layer(data, "Effects/Selection/BannerFocusBase.tga") {
            for c in relation_colors() {
                let mut i = super::tex::make_image(img.width(), img.height(), img.as_raw().clone(), super::tex::Variant::default(), false);
                i.sampler = bevy::image::ImageSampler::linear();
                self.focus.push(materials.add(StandardMaterial {
                    base_color: Color::srgb(c[0], c[1], c[2]),
                    base_color_texture: Some(images.add(i)),
                    unlit: true,
                    alpha_mode: AlphaMode::Mask(130.0 / 255.0),
                    double_sided: true,
                    cull_mode: None,
                    ..default()
                }));
            }
        }
        if let Ok(bytes) = data.read(MORALE_PATH) {
            self.morale_size = nifart::extent(&bytes).map(|(w, h)| Vec2::new(w, h)).unwrap_or(Vec2::new(1.12, 0.16));
            for f in nifart::flip_frames(&bytes) {
                self.morale.push(super::selection::material(images, materials, f, Color::WHITE));
            }
        }
        for k in ["regiment_rus_infantry", "regiment_ger_infantry", "regiment_rus_hq_infantry", "regiment_usa_hq_infantry_unpacked"] {
            debug!("banners: {k} {:?}", self.things.get(k));
        }
        debug!(
            "banners: {} things, {} banners, size {}, focus {}, morale {} frames {}",
            self.things.len(),
            self.banners.len(),
            self.size,
            self.focus_size,
            self.morale.len(),
            self.morale_size
        );
    }

    fn clear_stale(&mut self, mut hide: impl FnMut(Entity)) {
        self.poses.clear();
        self.pose_members.clear();
        self.dots_draw_slots.clear();
        if self.bevy_pool_active || !self.placed.is_empty() || self.selected.is_some() || !self.by_org.is_empty() {
            for &e in &self.pool {
                hide(e);
            }
            self.bevy_pool_active = false;
            self.placed.clear();
            self.flags.clear();
            self.selected = None;
            self.by_org.clear();
        }
    }

    fn intern_layer(&mut self, path: &str) -> u16 {
        if let Some(&id) = self.layer_ids.get(path) {
            return id;
        }
        let id = self.layer_paths.len() as u16;
        debug_assert!(id < NO_LAYER);
        let owned = path.to_string();
        self.layer_paths.push(owned.clone());
        self.layer_ids.insert(owned, id);
        id
    }

    fn base_layer_for_prefix(&mut self, prefix: &str) -> u16 {
        if prefix.len() >= 7 && prefix[..7].eq_ignore_ascii_case("ambient") {
            return NO_LAYER;
        }
        let path = format!("Organizations/Banners/{prefix}BannerBase.png");
        self.intern_layer(&path)
    }

    fn def_banner(&mut self, w: &aa_play::World, def_id: aa_play::DefId) -> CachedDefBanner {
        let idx = def_id as usize;
        if self.def_cache.len() <= idx {
            self.def_cache.resize(idx + 1, None);
        }
        if let Some(cached) = self.def_cache[idx] {
            return cached;
        }
        let def = w.data.def(def_id);
        let info = self.things.get(&lower(&def.id)).cloned();
        let entry = match info {
            Some(info) => {
                let icon_layer = info.icon.as_deref().map_or(NO_LAYER, |p| self.intern_layer(p));
                let explicit_base = info.banner_ids.as_ref().and_then(|ids| {
                    let prefix = self.banners.get(ids)?.clone();
                    Some(self.base_layer_for_prefix(&prefix))
                });
                CachedDefBanner {
                    known: true,
                    z_offset: info.z_offset,
                    icon_layer,
                    explicit_base,
                }
            }
            None => CachedDefBanner {
                known: false,
                z_offset: 0.0,
                icon_layer: NO_LAYER,
                explicit_base: None,
            },
        };
        self.def_cache[idx] = Some(entry);
        entry
    }

    fn ensure_kingdom_cache(&mut self, w: &aa_play::World) {
        if self.kingdom_cache.len() == w.kingdoms.len()
            && self.kingdom_cache.iter().zip(&w.kingdoms).all(|(c, k)| c.id == k.id)
        {
            return;
        }
        self.kingdom_cache.clear();
        self.kingdom_cache.reserve(w.kingdoms.len());
        for k in &w.kingdoms {
            let nation_key = format!("{}_banner", lower(&k.nation));
            let nation_base = match self.banners.get(&nation_key).cloned() {
                Some(prefix) => self.base_layer_for_prefix(&prefix),
                None => NO_LAYER,
            };
            let badges = match w.data.nation(&k.nation) {
                Some(n) => n
                    .badges
                    .iter()
                    .map(|raw| {
                        let t = raw.trim();
                        if t.is_empty() || t.eq_ignore_ascii_case("null") {
                            NO_LAYER
                        } else {
                            let p = badge_path(t);
                            self.intern_layer(&p)
                        }
                    })
                    .collect(),
                None => Vec::new(),
            };
            self.kingdom_cache.push(CachedKingdomBanner {
                id: k.id,
                nation_base,
                badges,
            });
        }
    }

    #[inline]
    fn kingdom_index(&self, kingdom_id: u32) -> Option<usize> {
        if let Some(c) = self.kingdom_cache.get(kingdom_id as usize)
            && c.id == kingdom_id
        {
            return Some(kingdom_id as usize);
        }
        self.kingdom_cache.iter().position(|k| k.id == kingdom_id)
    }

    fn hq_badge_layer(&self, w: &aa_play::World, org_id: u32) -> u16 {
        let Some(index) = w.books.org(org_id).and_then(|s| s.hq_badge) else { return NO_LAYER };
        let Some(org) = w.orgs.get(org_id as usize).filter(|o| o.alive) else { return NO_LAYER };
        let Some(ki) = self.kingdom_index(org.kingdom) else { return NO_LAYER };
        self.kingdom_cache[ki].badges.get(index).copied().unwrap_or(NO_LAYER)
    }

    fn layer_by_id(&mut self, data: &aa_ui::fs::DataRoot, id: u16) -> Option<image::RgbaImage> {
        if id == NO_LAYER {
            return None;
        }
        if let Some(l) = self.layers.get(&id) {
            return l.clone();
        }
        let path = self.layer_paths.get(id as usize)?.as_str();
        let img = data.find(path).and_then(|file| super::tex::read_art(&file)).map(|i| {
            if i.width() != 64 || i.height() != 64 { image::imageops::resize(&i, 64, 64, image::imageops::FilterType::Triangle) } else { i }
        });
        if img.is_none() {
            debug!("banners: no texture {path}");
        }
        self.layers.insert(id, img.clone());
        img
    }

    /// A badge read for [`FlagSpot::badge`].
    pub fn picture(&self, path: &str) -> Option<image::RgbaImage> {
        self.layers.get(self.layer_ids.get(path)?)?.clone()
    }

    fn layer(&mut self, data: &aa_ui::fs::DataRoot, path: &str) -> Option<image::RgbaImage> {
        let id = self.intern_layer(path);
        self.layer_by_id(data, id)
    }

    /// The look to draw for a regiment, and whether it can be drawn yet. A new picture
    /// reaches the card a frame after it is made and draws black until then, so the
    /// regiment keeps its old look (or shows no banner) for the first frames.
    fn ready_look(&mut self, org: u32, key: CompactKey, new: Handle<StandardMaterial>) -> (Handle<StandardMaterial>, bool) {
        let young = self.frame.wrapping_sub(*self.born.entry(key).or_insert(self.frame)) < 3;
        let slot = &mut self.org_mat[org as usize];
        match slot {
            Some((_, old)) if young => (old.clone(), true),
            None if young => (new, false),
            _ => {
                *slot = Some((key, new.clone()));
                (new, true)
            }
        }
    }

    /// The composed banner material: the player colour plane, then the
    /// decal plane's layers (alpha test 128 / 130, no blending).
    fn material(&mut self, data: &aa_ui::fs::DataRoot, key: CompactKey, images: &mut Assets<Image>, materials: &mut Assets<StandardMaterial>) -> Handle<StandardMaterial> {
        if let Some(m) = self.composed.get(&key) {
            return m.clone();
        }
        // Transparent texels stay black: filtered samples at the alpha-test
        // edge darken the frame's outer bevel like the original (white
        // exterior RGB gave a light halo in S4/S5/S7).
        let mut out = vec![0u8; 64 * 64 * 4];
        if let Some(pc) = self.layer(data, "Organizations/Banners/Shared/BannerPlayerColor.png") {
            for (i, p) in pc.pixels().enumerate() {
                if p[3] >= 128 {
                    for c in 0..3 {
                        out[i * 4 + c] = ((u16::from(p[c]) * u16::from(key.color[c]) + 127) / 255) as u8;
                    }
                    out[i * 4 + 3] = 255;
                }
            }
        }
        // Stack decals in exact AABanner order.
        let sd = self.shared_decals;
        let mut stack = [NO_LAYER; 9];
        let mut len = 0usize;
        stack[len] = key.base_layer; len += 1;
        if key.flags & CompactKey::ROUT != 0 { stack[len] = sd.rout; len += 1; }
        if key.flags & CompactKey::OUT_OF_SUPPLY != 0 { stack[len] = sd.out_of_supply; len += 1; }
        if key.flags & CompactKey::BLEEDING != 0 { stack[len] = sd.bleeding; len += 1; }
        if key.flags & CompactKey::ENTRENCHED != 0 { stack[len] = sd.entrenched; len += 1; }
        if key.icon_layer != NO_LAYER { stack[len] = key.icon_layer; len += 1; }
        if key.flags & CompactKey::ENGAGED != 0 { stack[len] = sd.engaged; len += 1; }
        let rank = key.rank();
        if rank > 0 { stack[len] = sd.ranks[rank]; len += 1; }
        if key.badge_layer != NO_LAYER { stack[len] = key.badge_layer; len += 1; }
        for &layer_id in &stack[..len] {
            let Some(img) = self.layer_by_id(data, layer_id) else { continue };
            stamp_decal(&mut out, &img);
        }
        let mut img = super::tex::make_image(64, 64, out, super::tex::Variant::default(), false);
        img.sampler = bevy::image::ImageSampler::linear();
        let texture = images.add(img);
        if std::env::var_os("AA_DOTS_TEXTURE_TRACE").is_some() {
            let pixels = images.get(&texture).and_then(|img| img.data.as_deref()).unwrap_or_default();
            let opaque = pixels.chunks_exact(4).filter(|p| p[3] > 130).count();
            info!("legacy banner: {:?}, {opaque}/4096 opaque pixels, {key:?}", texture.id());
        }
        let m = materials.add(StandardMaterial {
            base_color_texture: Some(texture),
            unlit: true,
            alpha_mode: AlphaMode::Mask(130.5 / 255.0),
            double_sided: true,
            cull_mode: None,
            ..default()
        });
        self.composed.insert(key, m.clone());
        m
    }
}

/// The diplomatic colours of 0x454DC0 by relation (0 self, 1 friend,
/// 2 neutral, 3 enemy).
pub fn relation_colors() -> [[f32; 3]; 4] {
    [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.8, 0.8, 0.8], [1.0, 0.0, 0.0]]
}

/// The badge is the final decal. Transparent texels leave the regiment's
/// icon and rank beneath it intact (Banner.nif DecalPlane alpha test).
fn stamp_decal(out: &mut [u8], img: &image::RgbaImage) {
    for (dst, p) in out.chunks_exact_mut(4).zip(img.pixels()) {
        if p[3] > 130 {
            dst[..3].copy_from_slice(&p.0[..3]);
            dst[3] = 255;
        }
    }
}

fn badge_path(texture: &str) -> String {
    let path = data_path(texture);
    if texture.trim_start().starts_with(['/', '\\']) {
        path
    } else {
        format!("Nations/{path}")
    }
}

/// 0x4E2640 already chose a free slot when the HQ entered the battle.
/// Replaying a lottery here would change badges on saves, late joins and
/// Expanded battles where only exhausted original slots unlock gold ones.
#[cfg(test)]
fn hq_badge(w: &aa_play::World, org_id: u32) -> Option<String> {
    let index = w.books.org(org_id)?.hq_badge?;
    let org = w.orgs.get(org_id as usize).filter(|o| o.alive)?;
    let kingdom = w.kingdoms.iter().find(|k| k.id == org.kingdom)?;
    let texture = w.data.nation(&kingdom.nation)?.badges.get(index)?.trim();
    (!texture.is_empty() && !texture.eq_ignore_ascii_case("null")).then(|| badge_path(texture))
}

#[cfg(test)]
fn regiment_badge(w: &aa_play::World, org: &aa_play::Organization, hq_org: Option<u32>) -> Option<String> {
    hq_badge(w, org.id).or_else(|| hq_org.and_then(|h| hq_badge(w, h)))
}

#[cfg(test)]
mod badge_tests {
    use super::*;
    use aa_ui::fs::DataRoot;

    #[test]
    fn completed_anchor_restores_missing_preview_without_reapplying_progress() {
        let frozen = Anchor { tick: 12, prev: Vec2::X, cur: Vec2::X, shown: Vec2::X };
        let target = Vec2::X * 5.;
        let half = Anchor::completed(Some(frozen), 12, target, Some(0.5), 0.);
        assert_eq!(half.shown, Vec2::X * 3.);
        let repeat = Anchor::completed(Some(half), 12, target, Some(0.5), 0.);
        assert_eq!(repeat.shown, half.shown);
        let next = Anchor::completed(Some(repeat), 13, target, Some(0.5), 0.);
        assert_eq!(next.shown, Vec2::X * 4.);
    }

    #[test]
    fn pending_banner_follows_the_group_anchor_or_only_its_cached_members() {
        let mut pose = BannerPose {
            anchor: Some(Anchor { tick: 2, prev: Vec2::new(1., 3.), cur: Vec2::new(5., 7.), shown: Vec2::ZERO }),
            members: 1..3,
            centre: Vec2::ZERO,
            ground: 0.,
            offset: 0.,
            flag: None,
            layers: [None; 3],
        };
        let members = [100, 2, 4];
        let position = |id| Some(Vec3::new(id as f32, 0., -6.));
        assert_eq!(pose.centre_at(0.5, &members, position), Some(Vec2::new(3., 5.)));
        assert_eq!(pose.centre_at(1.5, &members, position), Some(Vec2::new(5., 7.)));
        pose.anchor = None;
        assert_eq!(pose.centre_at(0.5, &members, position), Some(Vec2::new(3., 6.)));
        assert_eq!(pose.centre_at(0.5, &members, |_| None), None);
    }

    #[test]
    fn banner_tint_uses_emissive_and_ambient_before_texture_modulation() {
        let palette = [("blue".into(), [0., 0.3, 1.])];
        // The blue kingdom stores rounded RGB in the game and truncated
        // RGB in some launch records. Both originate in the same TGI row.
        for blue in [[0, 77, 255], [0, 76, 255]] {
            let tint = player_tint(blue, &palette, [1.; 3]);
            assert_eq!(tint, [0, 153, 255]);
            let texel = tint.map(|v| ((197 * u16::from(v) + 127) / 255) as u8);
            assert_eq!(texel, [0, 118, 197]);
        }
        assert_eq!(player_tint([0, 77, 255], &palette, [0.; 3]), [0, 77, 255]);
        assert_eq!(player_tint([94, 135, 80], &[], [0.5, 1., 0.25]), [141, 255, 100]);
    }

    #[test]
    fn morale_uses_points_and_does_not_wrap_at_zero() {
        assert_eq!(morale_frame(200., 200., 11), 0);
        assert_eq!(morale_frame(100., 200., 11), 5);
        assert_eq!(morale_frame(20., 200., 11), 9);
        assert_eq!(morale_frame(0., 200., 11), 10);
        assert_eq!(morale_frame(0., 0., 11), 0);
    }

    #[test]
    fn morale_follows_an_already_raised_banner_at_camera_zoom() {
        let pos = Vec3::new(35., 8., -10.);
        let up = Vec3::new(-0.45, 0.77, -0.45).normalize();
        let top = 1.247367;
        let offset = (0.612006 + 0.695868) * 0.5;
        let at = morale_position(pos, up, 2., top, offset);
        let attachment = at - up * 1.307874;
        assert!(attachment.distance(Vec3::new(35., 10.494734, -10.)) < 1e-5);
        let normal = morale_position(pos, up, 1., top, offset);
        assert!(normal.distance((pos + at) * 0.5) < 1e-5);
    }

    #[test]
    fn moving_banner_starts_high_then_lowers_and_rises_over_the_configured_time() {
        let mut state = None;
        assert_eq!(lift(&mut state, true, 10.0, 2.0, 0.5), 2.0);
        assert_eq!(lift(&mut state, false, 11.0, 2.0, 0.5), 2.0);
        assert_eq!(lift(&mut state, false, 11.125, 2.0, 0.5), 1.5);
        assert_eq!(lift(&mut state, false, 11.5, 2.0, 0.5), 0.0);
        assert_eq!(lift(&mut state, true, 12.0, 2.0, 0.5), 0.0);
        assert_eq!(lift(&mut state, true, 12.125, 2.0, 0.5), 0.5);
        assert_eq!(lift(&mut state, true, 12.5, 2.0, 0.5), 2.0);
        assert_eq!(lift(&mut state, false, 13.0, 2.0, 0.0), 0.0);
    }

    #[test]
    fn badge_alpha_preserves_the_underlying_regiment_icon() {
        let mut out = [1, 2, 3, 255, 4, 5, 6, 255];
        let layer = image::RgbaImage::from_raw(2, 1, vec![9, 8, 7, 130, 6, 5, 4, 131]).unwrap();
        stamp_decal(&mut out, &layer);
        assert_eq!(out, [1, 2, 3, 255, 6, 5, 4, 255]);
        assert_eq!(badge_path("GBR\\Badge.png"), "Nations/GBR/Badge.png");
        assert_eq!(badge_path("/Nations/USA/Badge.png"), "Nations/USA/Badge.png");
    }

    #[test]
    fn a_regiment_uses_its_current_hqs_saved_slot() {
        let nation = aa_play::data::NationDef {
            id: "gbr".into(), ids: "nation_gbr".into(),
            badges: vec!["GBR/Base.png".into(), "GBR/Second_extra.png".into(), String::new()], ..Default::default()
        };
        let data = aa_play::GameData { defs: vec![Default::default()], nations: vec![nation], ..Default::default() };
        let mut w = aa_play::World::empty(std::sync::Arc::new(data), Default::default(), 1);
        w.kingdoms.push(aa_play::Kingdom {
            id: 0, name: "Test".into(), nation: "GBR".into(), team: 0, color: [255; 3], controller: aa_play::Controller::Human,
            stockpile: Default::default(), income: Default::default(), unit_limit: 0.0, units_used: 0.0, defeated: false, independent: false,
        });
        let hq = aa_play::production::spawn_organization(&mut w, 0, 0, Default::default(), 0.0, None);
        let regiment = aa_play::production::spawn_organization(&mut w, 0, 0, Default::default(), 0.0, None);
        let read = |world: &aa_play::World, attached| regiment_badge(world, &world.orgs[regiment as usize], attached);
        w.books.org_mut(hq).hq_badge = Some(1);
        assert_eq!(read(&w, Some(hq)).as_deref(), Some("Nations/GBR/Second_extra.png"));
        assert_eq!(read(&w, None), None);
        w.books.org_mut(hq).hq_badge = Some(0);
        assert_eq!(read(&w, Some(hq)).as_deref(), Some("Nations/GBR/Base.png"));
        w.books.org_mut(hq).hq_badge = Some(2);
        assert_eq!(read(&w, Some(hq)), None);
        w.books.org_mut(hq).hq_badge = Some(40);
        assert_eq!(read(&w, Some(hq)), None);
        w.books.org_mut(hq).hq_badge = Some(1);
        w.orgs[hq as usize].alive = false;
        assert_eq!(read(&w, Some(hq)), None);
    }

    #[test]
    fn a_new_look_waits_until_its_picture_is_on_the_card() {
        let mut materials = Assets::<StandardMaterial>::default();
        let (a, b) = (materials.add(StandardMaterial::default()), materials.add(StandardMaterial::default()));
        let key = |engaged| CompactKey::new([10, 20, 30], 1, NO_LAYER, NO_LAYER, false, false, false, false, engaged, 0);
        let mut art = BannerArt { org_mat: vec![None; 2], ..Default::default() };
        // the first look is held back, then shown
        assert_eq!(art.ready_look(0, key(false), a.clone()), (a.clone(), false));
        art.frame += 3;
        assert_eq!(art.ready_look(0, key(false), a.clone()), (a.clone(), true));
        // a changed look keeps the old one for the same time
        assert_eq!(art.ready_look(0, key(true), b.clone()), (a.clone(), true));
        art.frame += 2;
        assert_eq!(art.ready_look(0, key(true), b.clone()), (a, true));
        art.frame += 1;
        assert_eq!(art.ready_look(0, key(true), b.clone()), (b.clone(), true));
        // a look that is already up is used at once by the next regiment
        assert_eq!(art.ready_look(1, key(true), b.clone()), (b, true));
    }

    #[test]
    fn compact_banner_key_and_layer_interning_match_cached_badges() {
        let mut art = BannerArt::default();
        let a = art.intern_layer("Organizations/Banners/RUS/BannerBase.png");
        let b = art.intern_layer("Organizations/Banners/RUS/BannerBase.png");
        assert_eq!(a, b);
        assert_eq!(art.base_layer_for_prefix("Ambient/"), NO_LAYER);
        assert_ne!(art.base_layer_for_prefix("RUS/"), NO_LAYER);
        let k1 = CompactKey::new([10, 20, 30], a, NO_LAYER, NO_LAYER, true, false, true, false, true, 3);
        let k2 = CompactKey::new([10, 20, 30], a, NO_LAYER, NO_LAYER, true, false, true, false, true, 3);
        let k3 = CompactKey::new([10, 20, 30], a, NO_LAYER, NO_LAYER, false, false, true, false, true, 3);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
        assert_eq!(k1.rank(), 3);
        let nation = aa_play::data::NationDef {
            id: "gbr".into(),
            ids: "nation_gbr".into(),
            badges: vec!["GBR/Base.png".into(), "GBR/Second_extra.png".into(), String::new()],
            ..Default::default()
        };
        let data = aa_play::GameData { defs: vec![Default::default()], nations: vec![nation], ..Default::default() };
        let mut w = aa_play::World::empty(std::sync::Arc::new(data), Default::default(), 1);
        w.kingdoms.push(aa_play::Kingdom {
            id: 0,
            name: "Test".into(),
            nation: "GBR".into(),
            team: 0,
            color: [255; 3],
            controller: aa_play::Controller::Human,
            stockpile: Default::default(),
            income: Default::default(),
            unit_limit: 0.0,
            units_used: 0.0,
            defeated: false,
            independent: false,
        });
        let hq = aa_play::production::spawn_organization(&mut w, 0, 0, Default::default(), 0.0, None);
        w.books.org_mut(hq).hq_badge = Some(1);
        art.ensure_kingdom_cache(&w);
        let cached = art.hq_badge_layer(&w, hq);
        assert_ne!(cached, NO_LAYER);
        assert_eq!(art.layer_paths[cached as usize], "Nations/GBR/Second_extra.png");
    }

    #[test]
    fn legacy_banner_keeps_its_composed_image_when_registered_after_warmup() {
        let mut art = BannerArt { org_mat: vec![None], ..default() };
        let mut images = Assets::<Image>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let data = aa_ui::fs::DataRoot::new("unused");
        let team = art.intern_layer("Organizations/Banners/Shared/BannerPlayerColor.png");
        let base = art.intern_layer("test-banner");
        let mut mask = image::RgbaImage::new(64, 64);
        mask.put_pixel(1, 0, image::Rgba([255; 4]));
        let mut icon = image::RgbaImage::new(64, 64);
        icon.put_pixel(2, 0, image::Rgba([214, 200, 12, 255]));
        art.layers.insert(team, Some(mask));
        art.layers.insert(base, Some(icon));
        let key = CompactKey::new([1, 50, 200], base, NO_LAYER, NO_LAYER, false, false, false, false, false, 0);
        let mat = art.material(&data, key, &mut images, &mut materials);
        assert!(!art.ready_look(0, key, mat).1);
        art.frame += 3;
        let mat = art.material(&data, key, &mut images, &mut materials);
        let (ready, visible) = art.ready_look(0, key, mat);
        assert!(visible && ready.is_strong());
        let material = materials.get(&ready).unwrap();
        let texture = material.base_color_texture.as_ref().unwrap();
        assert!(texture.is_strong());
        let pixels = images.get(texture).unwrap().data.as_ref().unwrap();
        assert_eq!(&pixels[..12], &[0, 0, 0, 0, 1, 50, 200, 255, 214, 200, 12, 255]);

        let mut dots = crate::dots::DotsSceneBridge::default();
        let id = dots.register_banner_material(ready.id(), material);
        let delta = dots.take_delta(true, false);
        let info = delta.materials_snapshot.unwrap()[id.0 as usize].tex_info;
        assert_ne!(info[2] & crate::dots::buffers::mat_flags::HAS_TEXTURE, 0);
        assert_eq!(delta.texture_table.unwrap()[info[0] as usize][0], texture.id());
    }

    #[test]
    fn banner_quads_and_materials_register_into_dots_bridge() {
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut dots = crate::dots::DotsSceneBridge::default();

        let quad = meshes.add(Rectangle::new(1.0, 1.0));
        let mut banner_mesh = Mesh::from(Rectangle::new(1.0, 1.0));
        if let Some(bevy::mesh::VertexAttributeValues::Float32x2(uvs)) = banner_mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0) {
            for uv in uvs.iter_mut() {
                uv[0] = 0.00297 + uv[0] * (0.99797 - 0.00297);
                uv[1] = 0.00296 + uv[1] * (0.99796 - 0.00296);
            }
        }
        let banner_quad = meshes.add(banner_mesh);
        let mat = materials.add(StandardMaterial {
            base_color: Color::WHITE,
            unlit: true,
            alpha_mode: AlphaMode::Mask(130.0 / 255.0),
            double_sided: true,
            cull_mode: None,
            ..default()
        });

        let qid = dots.register_mesh(quad.id(), meshes.get(&quad).unwrap()).unwrap();
        let bid = dots.register_mesh(banner_quad.id(), meshes.get(&banner_quad).unwrap()).unwrap();
        assert_ne!(qid, bid);
        let mid = dots.register_banner_material(mat.id(), materials.get(&mat).unwrap());
        let slot = dots.alloc_slot(bid, mid, Mat4::IDENTITY, crate::dots::flags::BANNER_DEFAULT);
        assert_eq!(dots.resident_count(), 1);
        dots.set_visible(slot, false);
        dots.free_slot(slot);
        assert_eq!(dots.resident_count(), 0);
    }

    #[test]
    fn exiting_battle_clears_stale_banner_state_and_hides_pool() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let e = world.spawn((
            Visibility::Visible,
            BannerEntity,
        )).id();
        let mut art = BannerArt::default();
        art.pool.push(e);
        art.bevy_pool_active = true;
        art.selected = Some(Handle::default());
        art.by_org.insert(1, Handle::default());
        art.placed.push((1, Vec3::ZERO, 1.0));
        world.insert_resource(art);
        world.run_system_once(|mut art: ResMut<BannerArt>, mut vis_q: Query<&mut Visibility, With<BannerEntity>>| {
            art.clear_stale(|e| {
                if let Ok(mut vis) = vis_q.get_mut(e)
                    && *vis != Visibility::Hidden
                {
                    *vis = Visibility::Hidden;
                }
            });
        }).unwrap();
        let art = world.resource::<BannerArt>();
        assert!(!art.bevy_pool_active);
        assert!(art.placed.is_empty());
        assert!(art.selected.is_none());
        assert!(art.by_org.is_empty());
        assert_eq!(*world.get::<Visibility>(e).unwrap(), Visibility::Hidden);
    }

    #[test]
    #[ignore = "requires the supplied banner model"]
    fn banner_model_keeps_its_authored_margin_in_the_hud() {
        let bytes = DataRoot::workspace_default().read(BANNER_PATH).unwrap();
        let bounds = super::super::portrait::banner_bounds(&bytes).unwrap();
        // The 2.41-unit decal fills about 84% of each axis in PortraitCamera.
        assert!((bounds.width() - 0.84).abs() < 0.005);
        assert!((bounds.height() - 0.84).abs() < 0.005);
        assert!((bounds.l + bounds.r - 1.).abs() < 0.01);
        assert!((bounds.t + bounds.b - 1.).abs() < 0.01);
    }

    #[test]
    #[ignore = "requires the supplied Expanded-v16.1 files and extracted base Data"]
    fn expanded_nations_render_all_original_and_gold_badges() {
        let root = DataRoot::reconstruction_dir();
        let loose = root.join("release/Expanded-v16.1/game/Data");
        let base = root.join("assets/original/Data");
        let stock = DataRoot::new(&base);
        let active = DataRoot::with_overlay(&base, &loose);
        let parsed = parse(&active);
        for nation in ["GBR", "GER", "JPN", "RUS", "USA"] {
            let load = |data: &DataRoot| {
                let nodes = datafile::load(data, &format!("Nations/{nation}.tgi"));
                let n = nodes.iter().find(|node| node.name.eq_ignore_ascii_case("Nation")).unwrap();
                n.children_named("Badge").map(|b| badge_path(b.get("badge_texture").unwrap())).collect::<Vec<_>>()
            };
            let original = load(&stock);
            let badges = load(&active);
            assert_eq!(original.len(), if nation == "USA" { 28 } else { 20 });
            assert_eq!(badges.len(), 40);
            assert_eq!(&badges[..original.len()], original.as_slice());
            let short = lower(nation);
            let banner = format!("{short}_banner");
            let prefix = &parsed.banners[&banner];
            let frame = active.find(&format!("Organizations/Banners/{prefix}BannerBase.png")).unwrap();
            let mut frame = super::super::tex::read_art(&frame).unwrap().into_raw();
            for kind in ["armor", "infantry", "airborne", "mechanized"] {
                for variant in ["", "_unpacked"] {
                    let regiment = format!("regiment_{short}_hq_{kind}{variant}");
                    let hq = &parsed.things[&regiment];
                    assert_eq!(hq.banner_ids.as_ref(), Some(&banner), "{regiment}");
                    let icon = active.find(hq.icon.as_deref().unwrap()).unwrap();
                    assert!(icon.is_file(), "{regiment}");
                }
            }
            let hq = &parsed.things[&format!("regiment_{short}_hq_infantry")];
            let icon = active.find(hq.icon.as_deref().unwrap()).unwrap();
            stamp_decal(&mut frame, &super::super::tex::read_art(&icon).unwrap());
            let mut distinct = std::collections::HashSet::new();
            for (i, name) in badges.iter().enumerate() {
                let gold = i >= original.len();
                assert_eq!(name.ends_with("_extra.png"), gold, "{name}");
                let path = active.find(name).unwrap_or_else(|| panic!("missing {name}"));
                assert!(path.starts_with(if gold { &loose } else { &base }), "{name}");
                let image = super::super::tex::read_art(&path).unwrap();
                assert_eq!(image.dimensions(), (64, 64), "{name}");
                let mut out = frame.clone();
                stamp_decal(&mut out, &image);
                assert_ne!(out, frame, "empty badge {name}");
                assert!(distinct.insert(out), "duplicate rendered badge {name}");
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn update(
    mut commands: Commands,
    mut art: ResMut<BannerArt>,
    front: Res<super::front::Front>,
    battle: Option<Res<Battle>>,
    (render_mode, mut dots): (
        Option<Res<crate::render_mode::RenderModeState>>,
        Option<ResMut<crate::dots::DotsSceneBridge>>,
    ),
    sel: Res<Selecting>,
    time: Res<Time>,
    flash: Res<super::objectives::ViewFlash>,
    cameras: Query<(&Transform, &NativeCamera, Option<&Frustum>, &Camera), Without<BannerEntity>>,
    sun: Option<Res<crate::look::SceneSun>>,
    views: Query<(&ActorView, &Transform), Without<BannerEntity>>,
    (mut images, mut materials, mut meshes): (
        ResMut<Assets<Image>>,
        ResMut<Assets<StandardMaterial>>,
        ResMut<Assets<Mesh>>,
    ),
    mut entities: Query<(&mut Mesh3d, &mut Transform, &mut MeshMaterial3d<StandardMaterial>, &mut Visibility), With<BannerEntity>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::BANNERS);
    let Some(b) = battle else {
        art.clear_stale(|e| {
            if let Ok((_, _, _, mut vis)) = entities.get_mut(e)
                && *vis != Visibility::Hidden
            {
                *vis = Visibility::Hidden;
            }
        });
        return;
    };
    if !art.loaded {
        art.load(&front, &mut images, &mut materials, &mut meshes);
    }
    let dots_reset = dots.as_deref().is_some_and(|d| d.total_slots() == 0 && (!art.dots_slots.is_empty() || art.dots_quad_mesh.is_some()));
    if b.is_added() || dots_reset {
        art.dots_slots.clear();
        art.dots_active_len = 0;
        art.dots_quad_mesh = None;
        art.dots_banner_mesh = None;
    }
    let Ok((cam, camera, frustum, lens)) = cameras.single() else { return };
    let cam_pos = cam.translation;
    let cam_rot = cam.rotation;
    let up = cam_rot * Vec3::Y;
    // How much of the window's height a metre takes at a point, by its distance.
    let (ahead, reach) = (cam_rot * Vec3::NEG_Z, lens.clip_from_view().y_axis.y * 0.5);
    let ambient = sun.map(|s| s.current(Some(&b))).map_or([1.; 3], |s| s.ambient.map(|x| x * s.dimmer));
    let w = &b.world;
    // Keep the cache bounded during a scripted change of sunlight.
    let mut tint_changed = art.tints.len() != w.kingdoms.len();
    art.tints.resize(w.kingdoms.len(), [0; 3]);
    for (kingdom, old) in w.kingdoms.iter().zip(&mut art.tints) {
        let tint = player_tint(kingdom.color, &w.data.kingdom_colors, ambient);
        tint_changed |= tint != *old;
        *old = tint;
    }
    if tint_changed {
        let BannerArt { composed, tints, born, .. } = &mut *art;
        composed.retain(|key, _| tints.contains(&key.color));
        born.retain(|key, _| tints.contains(&key.color));
    }
    if b.is_added() {
        art.raise.clear();
        art.anchors.clear();
        art.def_cache.clear();
        art.kingdom_cache.clear();
        art.org_mat.clear();
    }
    art.ensure_kingdom_cache(w);
    art.raise.resize(w.orgs.len(), None);
    art.anchors.resize(w.orgs.len(), None);
    art.org_mat.resize(w.orgs.len(), None);
    art.frame = art.frame.wrapping_add(1);
    let frac = crate::session::tick_fraction(&b);
    let now = w.time + frac * aa_play::DT;
    let data = &front.ui.store.root;
    // Direct ActorId-indexed generation-stamped table: zero HashMap allocs/hashing.
    art.view_gen = art.view_gen.wrapping_add(1).max(1);
    let view_gen = art.view_gen;
    if art.view_pos.len() < w.actors.len() {
        art.view_pos.resize(w.actors.len(), (0, Vec3::ZERO));
    }
    for (v, tf) in &views {
        if let Some(slot) = art.view_pos.get_mut(v.id as usize) {
            *slot = (view_gen, tf.translation);
        }
    }
    let flash_on = (time.elapsed_secs() / FLASH_SECONDS) as u64 % 2 == 0;
    // Focused organizations (0x458ED0): focus VFX (`banner_focus_vfx`,
    // BannerFocus.NIF) runs only for view flags 0x8000 (hovered / drag-box
    // candidate), 0x10000 (UI-focused), or active target flash (0x459600).
    // Selected organizations (bit 17, 0x20000) show `VFXMoraleBar` only;
    // `banner_selection_vfx` is `/special/empty.NIF` (Data/Effects/game_vfx.tgi).
    let mut selected = std::mem::take(&mut art.selected_buf);
    selected.clear();
    selected.extend(b.selection.iter().filter_map(|u| match u {
        Unit::Org(o) => Some(*o),
        Unit::Actor(a) => w.actor(*a).and_then(|x| x.org),
    }));
    let mut focused = std::mem::take(&mut art.focused_buf);
    focused.clear();
    if let Some(o) = sel.hover.and_then(|id| w.actor(id)).and_then(|a| a.org) {
        focused.push(o);
    }
    // the dragged box's candidates (0x4371A0: view flag 0x8000)
    focused.extend(sel.box_candidates.iter().filter_map(|u| if let Unit::Org(o) = u { Some(*o) } else { None }));
    // a target/trigger flash (0x459600) shows the same VFX, blinking
    focused.extend(flash.orgs.iter().filter(|(_, s)| flash.lit(**s, time.elapsed_secs())).map(|(o, _)| *o));
    let mut want = std::mem::take(&mut art.want_buf);
    want.clear();
    let mut placed = std::mem::take(&mut art.placed);
    placed.clear();
    let mut poses = std::mem::take(&mut art.poses);
    let mut members = std::mem::take(&mut art.pose_members);
    poses.clear();
    members.clear();
    art.pose_time = w.time;
    let mut flags = std::mem::take(&mut art.flags);
    flags.clear();
    // the object display's banner: the first selected organization's, or
    // the HQ organization of a selected HQ structure
    let shown_org = match b.selection.first() {
        Some(Unit::Org(o)) => Some(*o),
        Some(Unit::Actor(a)) => w.actor(*a).and_then(|x| x.org),
        None => None,
    };
    art.selected = None;
    art.by_org.clear();
    let k = camera.zoom;
    let size = art.size * k;
    let banner_dummy = art.banner_dummy * k;
    let banner_local = art.banner_local * k;
    let focus_dummy = art.focus_dummy * k;
    let focus_local = art.focus_local * k;
    let focus_size = art.focus_size * k;
    let morale_size = art.morale_size * k;
    let cull_radius = (size.max(focus_size) * 1.25) + art.banner_top * k + art.morale_center * k;
    // an organization the viewed kingdom does not see has no banner
    let viewer = b.view_kingdom();
    for o in w.orgs.iter().filter(|o| o.alive && aa_play::fog::org_visible(w, o.id, viewer)) {
        let def_info = art.def_banner(w, o.def);
        if !def_info.known {
            continue;
        }
        let Some(k_idx) = art.kingdom_index(o.kingdom) else { continue };
        let base_layer = def_info.explicit_base.unwrap_or(art.kingdom_cache[k_idx].nation_base);
        if base_layer == NO_LAYER {
            continue;
        }
        let combat = aa_play::combat::org_state(w, o.id);
        let native = combat.map(|c| c.position).filter(|p| p.length_squared() > 0.0);
        // Check for at least one drawn alive member without allocating a Vec.
        let first_member = members.len();
        let centre = match native {
            Some(p) => {
                let any_drawn = o.members.iter().any(|&m| {
                    w.actor(m).is_some_and(|a| a.alive)
                        && art.view_pos.get(m as usize).is_some_and(|&(g, _)| g == view_gen)
                });
                if !any_drawn {
                    continue;
                }
                // 0x4519B0 / 0x57C080: interpolate the organization's own
                // MoverCatchupSpeed anchor across ticks so moving banners keep
                // their native trailing lag behind the leader.
                let slot = &mut art.anchors[o.id as usize];
                let anchor = Anchor::completed(*slot, w.tick, p, b.motion_fraction(), frac);
                *slot = Some(anchor);
                anchor.shown
            }
            None => {
                let mut sum = Vec3::ZERO;
                let mut count = 0u32;
                for &m in &o.members {
                    if w.actor(m).is_some_and(|a| a.alive)
                        && let Some(&(g, vp)) = art.view_pos.get(m as usize)
                        && g == view_gen
                    {
                        sum += vp;
                        count += 1;
                        members.push(m);
                    }
                }
                if count == 0 {
                    continue;
                }
                let c = sum / count as f32;
                Vec2::new(c.x, -c.z)
            }
        };
        let ground = w.ground(centre);
        let raised = art.raise_settings.map_or(0.0, |(height, duration)| {
            let moving = aa_play::movement::banner_moving(w, o.id);
            lift(&mut art.raise[o.id as usize], moving, now, height, duration)
        });
        let pos = to_render(Vec3::new(centre.x, centre.y, ground.z + def_info.z_offset + raised));
        // 0x44EAD1..0x44EB3B: Camera +0x208 is the zoom. Apply Dummy's world
        // offset outside billboard rotation, orient via NiBillboardNode mode 0
        // (ALWAYS_FACE_CAMERA), then apply DecalPlane's local offset inside it.
        let banner_pivot = pos + banner_dummy;
        let bb_rot = billboard_always_face(banner_pivot, cam_pos, up, cam_rot);
        let center = banner_pivot + bb_rot * banner_local;
        let half = if art.modern {
            super::modern::flags::half_metres(reach / (center - cam_pos).dot(ahead).max(0.1))
        } else {
            size * 0.5
        };
        placed.push((o.id, center, half));
        poses.push(BannerPose {
            anchor: native.and(art.anchors[o.id as usize]),
            members: first_member..members.len(),
            centre,
            ground: ground.z,
            offset: def_info.z_offset,
            flag: None,
            layers: [None; 3],
        });
        let pose = poses.last_mut().unwrap();
        let in_frustum = frustum.is_none_or(|f| {
            f.intersects_sphere(&Sphere { center: center.into(), radius: cull_radius }, true)
        });
        let hq_org = o.hq.and_then(|h| w.actor(h)).and_then(|a| a.org);
        if art.modern {
            if in_frustum {
                let badge = match art.hq_badge_layer(w, o.id) {
                    NO_LAYER => hq_org.map_or(NO_LAYER, |h| art.hq_badge_layer(w, h)),
                    own => own,
                };
                art.layer_by_id(data, badge);
                let badge = art.layer_paths.get(badge as usize).cloned();
                pose.flag = Some(flags.len());
                flags.push(FlagSpot { org: o.id, at: center, badge });
            }
            continue;
        }
        let is_shown = shown_org == Some(o.id);
        let is_selected = selected.contains(&o.id);
        let needs_hud = is_shown || is_selected || (b.selection.len() == 1 && hq_org.is_some() && hq_org == shown_org);
        if !in_frustum && !needs_hud {
            continue;
        }
        let rout = flash_on && combat.is_some_and(|c| c.routing.is_some());
        let out_of_supply = b.knows_supply(Some(o.kingdom)) && w.books.org(o.id).is_some_and(|s| s.out_of_supply);
        let bleeding = flash_on && w.books.kingdom(o.kingdom).is_some_and(|s| s.shortage_ratio > 0.0);
        let entrenched = combat.is_some_and(|c| c.entrenched);
        let engaged = combat.is_some_and(|c| c.engaging());
        let level = combat.map(|c| c.level).unwrap_or(0).min(3) as u8;
        let badge_own = art.hq_badge_layer(w, o.id);
        let badge_layer = if badge_own != NO_LAYER {
            badge_own
        } else {
            hq_org.map_or(NO_LAYER, |h| art.hq_badge_layer(w, h))
        };
        let key = CompactKey::new(
            art.tints[k_idx],
            base_layer,
            def_info.icon_layer,
            badge_layer,
            rout,
            out_of_supply,
            bleeding,
            entrenched,
            engaged,
            level,
        );
        let (m, ready) = if let Some((cached_key, cached_mat)) = &art.org_mat[o.id as usize]
            && *cached_key == key
        {
            (cached_mat.clone(), true)
        } else {
            let mat = art.material(data, key, &mut images, &mut materials);
            art.ready_look(o.id, key, mat)
        };
        if is_shown {
            art.selected = Some(m.clone());
        }
        if is_selected || (b.selection.len() == 1 && hq_org.is_some() && hq_org == shown_org) {
            art.by_org.insert(o.id, m.clone());
        }
        if !in_frustum || !ready {
            continue;
        }
        pose.layers[0] = Some(want.len());
        want.push((art.banner_quad.clone(), m, Transform::from_translation(center).with_rotation(bb_rot).with_scale(Vec3::new(size, size, 1.0))));
        if focused.contains(&o.id) {
            let relation = aa_play::setup::relation(w, Some(b.local), Some(o.kingdom)) as usize;
            if let Some(f) = art.focus.get(relation.min(3)).cloned() {
                let focus_pivot = pos + focus_dummy;
                let focus_rot = billboard_always_face(focus_pivot, cam_pos, up, cam_rot);
                let focus_center = focus_pivot + focus_rot * focus_local;
                pose.layers[1] = Some(want.len());
                want.push((art.quad.clone(), f, Transform::from_translation(focus_center).with_rotation(focus_rot).with_scale(Vec3::new(focus_size, focus_size, 1.0))));
            }
        }
        if is_selected && !art.morale.is_empty() {
            let frames = &art.morale;
            let maximum = combat.filter(|c| c.initialized).map_or(1., |c| c.morale_max);
            let i = morale_frame(o.morale, maximum, frames.len());
            let at = morale_position(pos, up, k, art.banner_top, art.morale_center);
            let morale_rot = billboard_always_face(at, cam_pos, up, cam_rot);
            pose.layers[2] = Some(want.len());
            want.push((art.quad.clone(), frames[i].clone(), Transform::from_translation(at).with_rotation(morale_rot).with_scale(morale_size.extend(1.0))));
        }
    }
    art.placed = placed;
    art.poses = poses;
    art.pose_members = members;
    art.dots_draw_slots.clear();
    art.flags = flags;
    art.selected_buf = selected;
    art.focused_buf = focused;
    let use_dots = render_mode
        .as_deref()
        .is_some_and(crate::render_mode::RenderModeState::use_dots_renderer)
        && dots.is_some();
    if use_dots && let Some(dots) = dots.as_deref_mut() {
        // Hide any CPU/Bevy billboard pool entities when switching to Mode C/D DOTS.
        if art.bevy_pool_active {
            for &e in &art.pool {
                if let Ok((_, _, _, mut vis)) = entities.get_mut(e)
                    && *vis != Visibility::Hidden
                {
                    *vis = Visibility::Hidden;
                }
            }
            art.bevy_pool_active = false;
        }
        let quad_id = match art.dots_quad_mesh {
            Some(id) => Some(id),
            None => meshes
                .get(&art.quad)
                .and_then(|m| dots.register_mesh(art.quad.id(), m))
                .inspect(|&id| art.dots_quad_mesh = Some(id)),
        };
        let banner_id = match art.dots_banner_mesh {
            Some(id) => Some(id),
            None => meshes
                .get(&art.banner_quad)
                .and_then(|m| dots.register_mesh(art.banner_quad.id(), m))
                .inspect(|&id| art.dots_banner_mesh = Some(id)),
        };
        let mut used = 0usize;
        if let (Some(quad_id), Some(banner_id)) = (quad_id, banner_id) {
            let banner_asset = art.banner_quad.id();
            art.dots_draw_slots.resize(want.len(), None);
            for (i, (qm, m, t)) in want.iter().enumerate() {
                let Some(mat_asset) = materials.get(m) else { continue };
                let mesh_id = if qm.id() == banner_asset { banner_id } else { quad_id };
                let mat_id = dots.register_banner_material(m.id(), mat_asset);
                let mat4 = t.to_matrix();
                if used < art.dots_slots.len() {
                    let slot = art.dots_slots[used];
                    dots.set_mesh(slot, mesh_id);
                    dots.set_material(slot, mat_id);
                    dots.set_transform(slot, mat4);
                    dots.set_visible(slot, true);
                } else {
                    let slot = dots.alloc_slot(mesh_id, mat_id, mat4, crate::dots::flags::BANNER_DEFAULT);
                    art.dots_slots.push(slot);
                }
                let slot = art.dots_slots[used];
                art.dots_draw_slots[i] = Some(slot);
                used += 1;
            }
        }
        for i in used..art.dots_active_len {
            if let Some(&slot) = art.dots_slots.get(i) {
                dots.set_visible(slot, false);
            }
        }
        art.dots_active_len = used;
    } else {
        // Cleanly hide DOTS banner slots if Mode D Hybrid transitioned back to CPU.
        if art.dots_active_len > 0 && let Some(dots) = dots.as_deref_mut() {
            for i in 0..art.dots_active_len {
                if let Some(&slot) = art.dots_slots.get(i) {
                    dots.set_visible(slot, false);
                }
            }
            art.dots_active_len = 0;
        }
        while art.pool.len() < want.len() {
            let (ref mesh, ref mat, _) = want[art.pool.len()];
            let e = commands
                .spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(mat.clone()),
                    Transform::default(),
                    Visibility::Hidden,
                    bevy::light::NotShadowCaster,
                    bevy::light::NotShadowReceiver,
                    BannerEntity,
                ))
                .id();
            art.pool.push(e);
        }
        for (i, e) in art.pool.iter().enumerate() {
            let Ok((mut mesh, mut tf, mut mat, mut vis)) = entities.get_mut(*e) else { continue };
            match want.get(i) {
                Some((qm, m, t)) => {
                    if mesh.0 != *qm {
                        mesh.0 = qm.clone();
                    }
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
        art.bevy_pool_active = !want.is_empty();
    }
    art.want_buf = want;
}

/// The worker owns the battle. Reposition the already accepted draws only.
pub(super) fn present(
    mut art: ResMut<BannerArt>,
    clock: Res<crate::session::PresentationClock>,
    cameras: Query<(&Transform, &NativeCamera, &Camera), Without<BannerEntity>>,
    actors: Res<crate::battle_view::ActorEntityMap>,
    views: Query<(&ActorView, &Transform, &Visibility), Without<BannerEntity>>,
    ground: Option<Res<crate::camera::Ground>>,
    mut dots: Option<ResMut<crate::dots::DotsSceneBridge>>,
    mut entities: Query<&mut Transform, With<BannerEntity>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::BANNERS);
    let Ok((cam, camera, lens)) = cameras.single() else { return };
    let art = &mut *art;
    let zoom = camera.zoom;
    let up = cam.rotation * Vec3::Y;
    let ahead = cam.rotation * Vec3::NEG_Z;
    let reach = lens.clip_from_view().y_axis.y * 0.5;
    let now = art.pose_time + clock.alpha.clamp(0.0, 1.0) * aa_play::DT;
    for (pose, (org, at, half)) in art.poses.iter_mut().zip(&mut art.placed) {
        // A clipped marker has no mesh or UI flag to move. The next full
        // update recomputes all pick positions before a click is processed.
        if pose.flag.is_none() && pose.layers.iter().all(Option::is_none) {
            continue;
        }
        if let Some(a) = &mut pose.anchor && let Some(frame) = &clock.frame && frame.tick > a.tick {
            a.prev = a.shown;
            a.cur = frame.anchors.get(org).copied().unwrap_or(a.shown);
            a.tick = frame.tick;
        }
        let motion = clock.motion_fraction().unwrap_or(clock.alpha);
        let Some(centre) = pose.centre_at(motion, &art.pose_members, |id| {
            let (actor, tf, vis) = views.get(actors.get(id)?).ok()?;
            Some(actor.presentation_position(tf, vis, clock.alpha))
        }) else { continue };
        if let Some(a) = &mut pose.anchor {
            a.shown = centre;
            art.anchors[*org as usize] = Some(*a);
        }
        let height = if centre == pose.centre {
            pose.ground
        } else {
            ground.as_ref().map_or(pose.ground, |g| (g.0)(centre.x, -centre.y))
        };
        let raised = match (art.raise_settings, art.raise[*org as usize]) {
            (Some((height, duration)), Some(r)) => lift(&mut Some(r), r.moving, now, height, duration),
            _ => 0.0,
        };
        let pos = to_render(Vec3::new(centre.x, centre.y, height + pose.offset + raised));
        let face = |pivot| billboard_always_face(pivot, cam.translation, up, cam.rotation);
        let pivot = pos + art.banner_dummy * zoom;
        let rotation = face(pivot);
        *at = pivot + rotation * (art.banner_local * zoom);
        *half = if art.modern {
            super::modern::flags::half_metres(reach / (*at - cam.translation).dot(ahead).max(0.1))
        } else {
            art.size * zoom * 0.5
        };
        if let Some(i) = pose.flag {
            art.flags[i].at = *at;
        }
        for (layer, draw) in pose.layers.iter().enumerate() {
            let Some(i) = *draw else { continue };
            let (center, rot, size) = match layer {
                0 => (*at, rotation, Vec2::splat(art.size * zoom)),
                1 => {
                    let pivot = pos + art.focus_dummy * zoom;
                    let rot = face(pivot);
                    (pivot + rot * (art.focus_local * zoom), rot, Vec2::splat(art.focus_size * zoom))
                }
                _ => {
                    let center = morale_position(pos, up, zoom, art.banner_top, art.morale_center);
                    (center, face(center), art.morale_size * zoom)
                }
            };
            let next = Transform::from_translation(center).with_rotation(rot).with_scale(size.extend(1.0));
            if art.bevy_pool_active {
                if let Ok(mut t) = entities.get_mut(art.pool[i]) {
                    t.set_if_neq(next);
                }
            } else if let Some(Some(slot)) = art.dots_draw_slots.get(i)
                && let Some(bridge) = dots.as_deref_mut()
            {
                bridge.set_transform(*slot, next.to_matrix());
            }
        }
    }
}
