//! The regiments' flags on the Modern battlefield: a pole, waving cloth in the
//! owner's colour with the regiment's silhouette, and under it one bar for each
//! man or vehicle and one for morale. A light ring lies on the ground round a
//! chosen regiment.
//!
//! All flags are one mesh over the battle, so trees never hide them and any number
//! of them costs one draw. `ui::banners` says where they stand, as for the original
//! banners; the pictures come from one sheet, drawn from our own icons, and the
//! badges of the headquarters from the player's own game.

use super::field_icons::FIELD_ICONS;
use super::{MODERN_WORLD_LAYER, look};
use crate::session::Battle;
use crate::ui::banners::BannerArt;
use crate::ui::front::{Front, Page};
use crate::ui::hud::TargetOrder;
use crate::ui::order_marks::{ModernOrderLines, OrderLineKind};
use crate::ui::selection::SelectionArt;
use crate::visual_settings::VisualSettings;
use aa_play::Unit;
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite_render::{AlphaMode2d, ColorMaterial, MeshMaterial2d};
use image::RgbaImage;
use image::imageops::{FilterType, crop_imm, resize};
use std::collections::HashMap;

/// The picture sheet: our signs on the left half, badges on the right.
const SHEET: (u32, u32) = (2048, 1024);
const LEVELS: u32 = 4;
const BADGE: u32 = 64;
const BADGE_STEP: u32 = 72;

/// A flag's measures at 1920x1080 (design pixels from the pole's top left).
const CLOTH: Vec2 = Vec2::new(86.0, 53.2);
const PLATE_TOP: f32 = 56.0;
const PLATE_W: f32 = 87.0;
const PLATE_H: f32 = 20.0;
const POLE: f32 = 4.0;
/// The middle of cloth and bars, which stands where the original banner does.
const HEART: Vec2 = Vec2::new(POLE + CLOTH.x * 0.5, (PLATE_TOP + PLATE_H) * 0.5);
/// Strips the cloth is cut into so that it can wave.
const FOLDS: usize = 9;
type Cloth = [[Vec2; 2]; FOLDS + 1];

#[derive(Clone, Copy, Default)]
struct Cell {
    lo: Vec2,
    hi: Vec2,
}

/// The sheet with its smaller copies, and where each picture is on it.
struct Sheet {
    levels: Vec<RgbaImage>,
    cells: HashMap<String, Cell>,
    badges: u32,
    changed: bool,
}

impl Sheet {
    fn new() -> Self {
        let mut s = Self {
            levels: (0..LEVELS).map(|l| RgbaImage::new(SHEET.0 >> l, SHEET.1 >> l)).collect(),
            cells: HashMap::new(),
            badges: 0,
            changed: true,
        };
        let icon = |name: &str, w: u32, h: u32| -> RgbaImage {
            let img = FIELD_ICONS
                .iter()
                .find(|(n, _)| *n == name)
                .and_then(|(_, bytes)| image::load_from_memory(bytes).ok())
                .map(|i| i.to_rgba8())
                .unwrap_or_else(|| RgbaImage::new(w, h));
            shrink(&img, w, h)
        };
        // Cloth, folds and edge, 216x152 each, and the wide light edge of a chosen one.
        let cloth = icon("b_cloth", 216, 152);
        s.put("glow", &rim(&cloth), 8, 8);
        s.put("cloth", &cloth, 240, 8);
        s.put("fold", &icon("b_fold", 216, 152), 472, 8);
        s.put("edge", &icon("b_edge", 216, 152), 704, 8);
        let mut at = UVec2::new(8, 176);
        for (name, _) in FIELD_ICONS.iter().filter(|(n, _)| n.starts_with("s_")) {
            if at.x + 200 > 1000 {
                at = UVec2::new(8, at.y + 112);
            }
            s.put(name, &icon(name, 192, 96), at.x, at.y);
            at.x += 208;
        }
        at = UVec2::new(8, 640);
        for name in ["c_nocrate", "c_retreat", "c_money", "c_attack", "c_entrench", "c_rank1", "c_rank2", "c_rank3", "c_rank4"] {
            s.put(name, &icon(name, 88, 88), at.x, at.y);
            at.x += 104;
        }
        // The pole's round side, its knob, and plain white for the bars.
        let pole = RgbaImage::from_fn(24, 64, |x, _| {
            let t = (x as f32 + 0.5 - 4.0) / 16.0;
            if !(0.0..1.0).contains(&t) {
                return image::Rgba([18, 14, 10, 140]);
            }
            let (a, b, k) = if t < 0.6 { ([244.0, 235.0, 216.0], [140.0, 127.0, 104.0], t / 0.6) } else { ([140.0, 127.0, 104.0], [77.0, 68.0, 54.0], (t - 0.6) / 0.4) };
            image::Rgba([0, 1, 2, 3].map(|i| if i == 3 { 255 } else { (a[i] + (b[i] - a[i]) * k) as u8 }))
        });
        s.put("pole", &pole, 8, 752);
        let knob = RgbaImage::from_fn(48, 48, |x, y| {
            let r = Vec2::new(x as f32 - 23.5, y as f32 - 23.5).length();
            let dark = (22.0 - r).clamp(0.0, 1.0);
            let bone = (17.0 - r).clamp(0.0, 1.0);
            let c = |d: f32, b: f32| (d + (b - d) * bone) as u8;
            image::Rgba([c(18.0, 233.0), c(14.0, 219.0), c(10.0, 187.0), ((0.6 + 0.4 * bone) * dark * 255.0) as u8])
        });
        s.put("knob", &knob, 48, 752);
        // A line's cross-section: a solid core with soft sides, half as wide as its place.
        let line = RgbaImage::from_fn(32, 32, |_, y| {
            let d = (y as f32 - 15.5).abs();
            image::Rgba([255, 255, 255, ((9.0 - d) / 2.5).clamp(0.0, 1.0).mul_add(255.0, 0.0) as u8])
        });
        s.put("line", &line, 160, 752);
        let line = s.cells["line"];
        let inset = Vec2::new(12.0 / SHEET.0 as f32, 0.0);
        s.cells.insert("line".into(), Cell { lo: line.lo + inset, hi: line.hi - inset });
        s.put("white", &RgbaImage::from_pixel(32, 32, image::Rgba([255; 4])), 112, 752);
        let white = s.cells["white"];
        let inset = Vec2::splat(12.0) / Vec2::new(SHEET.0 as f32, SHEET.1 as f32);
        s.cells.insert("white".into(), Cell { lo: white.lo + inset, hi: white.hi - inset });
        s
    }

    /// Lay a picture (sides that divide by eight) down with its smaller copies.
    fn put(&mut self, name: &str, img: &RgbaImage, x: u32, y: u32) {
        let (w, h) = img.dimensions();
        let all = look::with_mips(img.clone());
        let data = all.data.unwrap_or_default();
        let mut from = 0usize;
        for l in 0..LEVELS {
            let (lw, lh) = ((w >> l).max(1), (h >> l).max(1));
            let to = from + (lw * lh * 4) as usize;
            if let Some(copy) = data.get(from..to).and_then(|d| RgbaImage::from_raw(lw, lh, d.to_vec())) {
                image::imageops::replace(&mut self.levels[l as usize], &copy, i64::from(x >> l), i64::from(y >> l));
            }
            from = to;
        }
        let size = Vec2::new(SHEET.0 as f32, SHEET.1 as f32);
        self.cells.insert(name.to_string(), Cell { lo: Vec2::new(x as f32, y as f32) / size, hi: Vec2::new((x + w) as f32, (y + h) as f32) / size });
        self.changed = true;
    }

    fn image(&self) -> Image {
        let size = Extent3d { width: SHEET.0, height: SHEET.1, depth_or_array_layers: 1 };
        let mut img = Image::new_uninit(size, TextureDimension::D2, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::RENDER_WORLD);
        img.texture_descriptor.mip_level_count = LEVELS;
        img.data = Some(self.levels.iter().flat_map(|l| l.as_raw().iter().copied()).collect());
        img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            mipmap_filter: ImageFilterMode::Linear,
            ..default()
        });
        img
    }
}

/// A smaller copy that keeps the colour of see-through edges right.
fn shrink(img: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    if img.dimensions() == (w, h) {
        return img.clone();
    }
    let mut pre = image::Rgba32FImage::from_fn(img.width(), img.height(), |x, y| {
        let p = img.get_pixel(x, y).0.map(|c| f32::from(c) / 255.0);
        image::Rgba([p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]])
    });
    pre = resize(&pre, w, h, FilterType::Triangle);
    RgbaImage::from_fn(w, h, |x, y| {
        let p = pre.get_pixel(x, y).0;
        let a = p[3].max(1e-4);
        image::Rgba([p[0] / a, p[1] / a, p[2] / a, p[3]].map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8))
    })
}

/// The outline of a shape, about four of the sheet's pixels to each side.
fn rim(shape: &RgbaImage) -> RgbaImage {
    let (w, h) = shape.dimensions();
    let at = |x: i32, y: i32| if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 { 0u8 } else { shape.get_pixel(x as u32, y as u32)[3] };
    const R: i32 = 5;
    RgbaImage::from_fn(w, h, |x, y| {
        let (mut lo, mut hi) = (255u8, 0u8);
        for dy in -R..=R {
            for dx in -R..=R {
                if dx * dx + dy * dy <= R * R - 4 {
                    let a = at(x as i32 + dx, y as i32 + dy);
                    lo = lo.min(a);
                    hi = hi.max(a);
                }
            }
        }
        image::Rgba([255, 255, 255, hi - lo])
    })
}

/// The mesh being put together: corners in window pixels from the middle, y up.
#[derive(Default)]
struct Sewing {
    pos: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    ink: Vec<[f32; 4]>,
    idx: Vec<u32>,
}

impl Sewing {
    /// Adjacent folds share both corners along their common edge. Keep
    /// the same triangles, winding and texture coordinates as separate quads.
    fn cloth(&mut self, strip: &Cloth, c: Cell, ink: [f32; 4]) {
        let start = self.pos.len() as u32;
        for (i, &[top, bottom]) in strip.iter().enumerate() {
            let u = c.lo.x + (c.hi.x - c.lo.x) * (i as f32 / FOLDS as f32);
            self.pos.extend([[top.x, top.y, 0.0], [bottom.x, bottom.y, 0.0]]);
            self.uv.extend([[u, c.lo.y], [u, c.hi.y]]);
            self.ink.extend([ink; 2]);
            if i < FOLDS {
                let n = start + 2 * i as u32;
                self.idx.extend([n, n + 1, n + 2, n + 2, n + 1, n + 3]);
            }
        }
    }

    fn corners(&mut self, p: [Vec2; 4], c: Cell, u: (f32, f32), ink: [f32; 4]) {
        let n = self.pos.len() as u32;
        let (u0, u1) = (c.lo.x + (c.hi.x - c.lo.x) * u.0, c.lo.x + (c.hi.x - c.lo.x) * u.1);
        self.pos.extend(p.map(|p| [p.x, p.y, 0.0]));
        self.uv.extend([[u0, c.lo.y], [u1, c.lo.y], [u1, c.hi.y], [u0, c.hi.y]]);
        self.ink.extend([ink; 4]);
        self.idx.extend([n, n + 3, n + 1, n + 1, n + 3, n + 2]);
    }

    /// A picture from `lo` to `hi`, y down, from `origin` (y up).
    fn quad(&mut self, origin: Vec2, lo: Vec2, hi: Vec2, c: Cell, ink: [f32; 4]) {
        let at = |x: f32, y: f32| Vec2::new(origin.x + x, origin.y - y);
        self.corners([at(lo.x, lo.y), at(hi.x, lo.y), at(hi.x, hi.y), at(lo.x, hi.y)], c, (0.0, 1.0), ink);
    }

    /// A plain field on whole pixels, so its sides are sharp.
    fn field(&mut self, origin: Vec2, lo: Vec2, hi: Vec2, c: Cell, ink: [f32; 4]) {
        self.quad(origin, lo.round(), hi.round(), c, ink);
    }

    /// A stroke with smooth sides.
    fn stroke(&mut self, a: Vec2, b: Vec2, width: f32, line: Cell, ink: [f32; 4]) {
        let n = (b - a).normalize_or_zero().perp() * width;
        self.corners([a + n, b + n, b - n, a - n], line, (0.0, 1.0), ink);
    }

    fn mesh(self) -> Mesh {
        let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        m.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.pos);
        m.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uv);
        m.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.ink);
        m.insert_indices(Indices::U32(self.idx));
        m
    }
}

/// A flag's size for the height of one metre on the screen, as a part of the window
/// (0.0242 where the camera stands at first).
fn near_size(metre: f32) -> f32 {
    (0.85 * (metre / 0.0242).max(0.0).powf(0.3)).clamp(0.6, 0.95)
}

/// Half a flag's side in metres at that distance, for the pointer.
pub fn half_metres(metre: f32) -> f32 {
    let metre = metre.max(1e-5);
    HEART.x.max(HEART.y) / 1080.0 * near_size(metre) / metre
}

/// The way an order leads over the ground: a dashed line and a ring at its end.
fn way(m: &mut Sewing, line: Cell, path: &[Vec2], ring: &[Vec2], s: f32, color: Color, a: f32) {
    let dark = ink(look::shade(0.45).with_alpha(look::shade(0.45).alpha() * a));
    let c = ink(color.with_alpha(a));
    for p in path.windows(2) {
        m.stroke(p[0], p[1], 7.0 * s, line, dark);
    }
    let (on, off) = (14.0 * s, 9.0 * s);
    let mut left = on;
    let mut drawing = true;
    for p in path.windows(2) {
        let (mut from, dir, mut rest) = (p[0], (p[1] - p[0]).normalize_or_zero(), p[0].distance(p[1]));
        while rest > 0.01 {
            let step = left.min(rest);
            let to = from + dir * step;
            if drawing {
                m.stroke(from, to, 4.0 * s, line, c);
            }
            (from, rest, left) = (to, rest - step, left - step);
            if left <= 0.01 {
                drawing = !drawing;
                left = if drawing { on } else { off };
            }
        }
    }
    for p in ring.windows(2) {
        m.stroke(p[0], p[1], 4.0 * s, line, c);
    }
}

fn ink(c: Color) -> [f32; 4] {
    c.to_linear().to_f32_array()
}

/// What one flag shows.
#[derive(Clone, Default)]
struct Flag {
    /// Index in the last visibility-checked banner list.
    spot: usize,
    /// The pole's top left, in window pixels from the middle, y up.
    at: Vec2,
    /// Window pixels for a design pixel.
    s: f32,
    /// Farther ones are drawn first.
    far: f32,
    kind: &'static str,
    cloth: [f32; 4],
    /// The light edge: chosen, or under the pointer.
    edge: Option<[f32; 4]>,
    men: Vec<f32>,
    morale: f32,
    signs: Vec<&'static str>,
    rank: usize,
    badge: Option<String>,
    /// Where in its wave the cloth is.
    phase: f32,
}

fn sew(m: &mut Sewing, sheet: &Sheet, f: &Flag) {
    let s = f.s;
    let cell = |n: &str| sheet.cells.get(n).copied().unwrap_or_default();
    let white = cell("white");
    let ground = ink(look::shade(0.90));
    let v = |x: f32, y: f32| Vec2::new(x, y) * s;
    const PAPER: [f32; 4] = [1.0; 4];
    m.quad(f.at, v(-1.0, -5.0), v(5.0, 110.0), cell("pole"), PAPER);
    m.quad(f.at, v(-4.0, -13.0), v(8.0, -1.0), cell("knob"), PAPER);
    // The cloth and all that is on it moves like water, more towards the loose end.
    let cloth = |lo: Vec2, size: Vec2| -> Cloth { std::array::from_fn(|i| {
        let x = lo.x + size.x * (i as f32 / FOLDS as f32);
        let t = (x / CLOTH.x).clamp(0.0, 1.0);
        let d = 2.4 * t * (std::f32::consts::TAU * (t * 0.85) - f.phase).sin();
        let at = |y: f32| f.at + Vec2::new((POLE + x) * s, -y * s);
        [at(lo.y + d), at(lo.y + size.y + d)]
    }) };
    let k = CLOTH.x / 84.0;
    let field = cloth(Vec2::new(-1.0, -4.0) * k, Vec2::new(86.0, 60.0) * k);
    m.cloth(&field, cell("cloth"), f.cloth);
    m.cloth(&field, cell("fold"), PAPER);
    match f.edge {
        Some(light) => m.cloth(&field, cell("glow"), light),
        None => m.cloth(&field, cell("edge"), ink(Color::srgba(0.07, 0.055, 0.04, 0.75))),
    }
    let paint = if f.kind == "s_hq" { Color::srgb_u8(0xFF, 0xD8, 0x4A) } else { Color::WHITE };
    let icon = cloth(Vec2::new(9.33, 9.33) * k, Vec2::new(65.33, 33.33) * k);
    m.cloth(&icon, cell(f.kind), ink(paint));
    // One bar for each man or vehicle, and the regiment's morale under them.
    m.field(f.at, v(POLE, PLATE_TOP), v(POLE + PLATE_W, PLATE_TOP + PLATE_H), white, ground);
    let (left, right, top) = (POLE + 3.0, POLE + PLATE_W - 3.0, PLATE_TOP + 3.0);
    let n = f.men.len().max(1) as f32;
    let gap = if n > 12.0 { 1.0 } else { 2.0 };
    let each = (right - left + gap) / n;
    let trough = ink(look::TROUGH);
    for (i, &hp) in f.men.iter().enumerate() {
        let x = left + each * i as f32;
        let (a, b) = (v(x, top), v(x + each - gap, top + 8.0));
        m.field(f.at, a, b, white, trough);
        if hp > 0.0 {
            // A man barely alive still shows a sliver.
            let w = ((b.x - a.x) * hp).max(1.0);
            m.field(f.at, a, Vec2::new(a.x + w, b.y), white, ink(look::health(hp)));
        }
    }
    let (a, b) = (v(left, top + 10.0), v(right, top + 14.0));
    m.field(f.at, a, b, white, trough);
    if f.morale > 0.0 {
        m.field(f.at, a, Vec2::new(a.x + (b.x - a.x) * f.morale, b.y), white, ink(look::morale(f.morale)));
    }
    // What is wrong or going on, beside the cloth; whose it is, under the bars.
    for (i, sign) in f.signs.iter().take(3).enumerate() {
        let (x, y) = (POLE + PLATE_W + 3.0, 2.0 + 27.0 * i as f32);
        m.field(f.at, v(x, y), v(x + 26.0, y + 26.0), white, ground);
        m.quad(f.at, v(x + 2.0, y + 2.0), v(x + 24.0, y + 24.0), cell(sign), PAPER);
    }
    let mut x = POLE + 3.0;
    let y = PLATE_TOP + PLATE_H + 2.0;
    let badge = f.badge.as_deref().and_then(|b| sheet.cells.get(b)).copied();
    let rank = (f.rank > 0).then(|| cell(["c_rank1", "c_rank2", "c_rank3", "c_rank4"][f.rank.min(3)]));
    for c in [badge, rank].into_iter().flatten() {
        m.field(f.at, v(x, y), v(x + 24.0, y + 24.0), white, ground);
        m.quad(f.at, v(x + 1.5, y + 1.5), v(x + 22.5, y + 22.5), c, PAPER);
        x += 25.0;
    }
}

/// A light ring on the ground round a chosen regiment: where it is drawn now.
struct Ring {
    entity: Entity,
    mesh: Handle<Mesh>,
    org: Option<u32>,
    members: Vec<u32>,
    room: f32,
    at: Vec3,
    drawn: Option<Vec3>,
}

impl Ring {
    fn new(commands: &mut Commands, mesh: Handle<Mesh>, look: &Handle<StandardMaterial>) -> Self {
        let entity = commands
            .spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(look.clone()),
                Transform::IDENTITY,
                Visibility::Hidden,
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
                NoFrustumCulling,
                DespawnOnExit(crate::session::AppState::Battle),
                RingMark,
            ))
            .id();
        Self { entity, mesh, org: None, members: Vec::new(), room: 0., at: Vec3::ZERO, drawn: None }
    }

    fn target(points: impl Iterator<Item = Vec2> + Clone, room: f32) -> Option<Vec3> {
        let first = points.clone().next()?;
        let (lo, hi) = points.clone().fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
        let c = (lo + hi) * 0.5;
        let r = points.map(|p| p.distance(c)).fold(0.0, f32::max);
        Some(Vec3::new(c.x, c.y, (r + room).min(60.0)))
    }

    fn lay(&mut self, meshes: &mut Assets<Mesh>, height: &dyn Fn(f32, f32) -> f32, step: f32) {
        if self.drawn.is_none_or(|d| d.distance(self.at) > 0.03) {
            let t = Transform::from_xyz(self.at.x, 0.0, self.at.y)
                .with_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2))
                .with_scale(Vec3::new(self.at.z * 2.0, self.at.z * 2.0, 1.0));
            let _ = meshes.insert(self.mesh.id(), crate::ui::selection::ground_decal(height, &t, step));
            self.drawn = Some(self.at);
        }
    }
}

#[derive(Resource, Default)]
pub struct Flags {
    sheet: Option<Sheet>,
    items: Vec<Flag>,
    ground_step: f32,
    material: Handle<ColorMaterial>,
    mesh: Handle<Mesh>,
    entity: Option<Entity>,
    kinds: HashMap<aa_play::DefId, &'static str>,
    /// The orders whose way is being shown: where to, what kind, since when.
    ways: Vec<(Vec3, OrderLineKind, f32)>,
    pub shown: bool,
    rings: Vec<Ring>,
    ring_look: Option<Handle<StandardMaterial>>,
    /// Whether the circles are drawn for a night map.
    by_night: bool,
    /// The reach of the operation being aimed, and its own look: it turns red
    /// where the operation cannot go.
    aim: Option<(Ring, Handle<StandardMaterial>)>,
}

#[derive(Component)]
pub struct FlagSheet;

#[derive(Component)]
pub struct RingMark;

pub fn plugin(app: &mut App) {
    app.init_resource::<Flags>()
        .add_systems(PreUpdate, say_who_draws)
        .add_systems(Update, (sync_flags, draw_flags, sync_rings).chain().after(crate::ui::banners::update).after(crate::ui::selection::update).after(crate::ui::order_marks::fill_waypoints))
        .add_systems(
            crate::session::Present,
            (draw_flags, present_rings)
                .after(crate::ui::banners::present)
                .after(crate::ui::selection::present),
        );
}

/// With the Modern interface the original banners and bars only say where they are.
fn say_who_draws(settings: Option<Res<VisualSettings>>, mut banners: ResMut<BannerArt>, mut bars: ResMut<SelectionArt>) {
    let modern = settings.is_some_and(|s| s.modern_ui());
    if banners.modern != modern {
        banners.modern = modern;
    }
    if bars.modern != modern {
        bars.modern = modern;
    }
}

/// The bars of a regiment's men: one for every man it should have, the fallen
/// ones empty until their replacement comes. A place the regiment never filled
/// is no loss and gets no bar.
fn men(w: &aa_play::World, org: &aa_play::Organization) -> Vec<f32> {
    let mut there: Vec<&aa_play::Actor> = org.members.iter().filter_map(|&m| w.actor(m)).filter(|a| a.alive && !a.removed).collect();
    there.sort_by_key(|a| a.slot.unwrap_or(u16::MAX));
    let mut out: Vec<f32> = there.iter().map(|a| (a.health / crate::ui::hud::body_maximum(w, a).max(1.0)).clamp(0.02, 1.0)).collect();
    let fallen = (0..w.data.def(org.def).slots.len())
        .filter(|&i| !there.iter().any(|a| a.slot == Some(i as u16)))
        .filter(|&i| aa_play::production::slot_element(w, org.id, i).is_some_and(|d| d != aa_play::data::NO_DEF))
        .count();
    out.truncate(24);
    out.resize((out.len() + fallen).min(24), 0.0);
    out
}

#[allow(clippy::too_many_arguments)]
fn sync_flags(
    mut flags: ResMut<Flags>,
    banners: Res<BannerArt>,
    (bars, orders): (Res<SelectionArt>, Option<Res<ModernOrderLines>>),
    front: Res<Front>,
    battle: Option<Res<Battle>>,
    sel: Res<crate::input::Selecting>,
    flash: Res<crate::ui::objectives::ViewFlash>,
    time: Res<Time>,
) {
    let flags = &mut *flags;
    let shown = banners.modern && front.page == Page::Game && battle.is_some() && !(banners.flags.is_empty() && bars.bars.is_empty() && orders.as_ref().is_none_or(|o| o.lines.is_empty()));
    flags.shown = shown;
    flags.items.clear();
    let (Some(b), true) = (battle, shown) else { return };
    let sheet = flags.sheet.get_or_insert_with(Sheet::new);
    let w = &b.world;
    let now = time.elapsed_secs();
    let blink = (now / 0.5) as u64 % 2 == 0;
    let picked = |o: u32| {
        b.selection.iter().any(|u| match u {
            Unit::Org(x) => *x == o,
            Unit::Actor(a) => w.actor(*a).and_then(|x| x.org) == Some(o),
        })
    };
    let pointed = sel.hover.and_then(|id| w.actor(id)).and_then(|a| a.org);
    let boxed: Vec<u32> = sel.box_candidates.iter().filter_map(|u| if let Unit::Org(o) = u { Some(*o) } else { None }).collect();
    for (index, spot) in banners.flags.iter().enumerate() {
        let Some(org) = w.orgs.get(spot.org as usize).filter(|o| o.alive) else { continue };
        let combat = aa_play::combat::org_state(w, org.id);
        let mut signs = Vec::new();
        if combat.is_some_and(|c| c.routing.is_some()) && blink {
            signs.push("c_retreat");
        }
        if b.knows_supply(Some(org.kingdom)) && w.books.org(org.id).is_some_and(|s| s.out_of_supply) {
            signs.push("c_nocrate");
        }
        if combat.is_some_and(|c| c.engaging()) {
            signs.push("c_attack");
        }
        if combat.is_some_and(|c| c.entrenched) {
            signs.push("c_entrench");
        }
        if blink && w.books.kingdom(org.kingdom).is_some_and(|s| s.shortage_ratio > 0.0) {
            signs.push("c_money");
        }
        let lit = flash.orgs.get(&org.id).is_some_and(|t| flash.lit(*t, now));
        let edge = if picked(org.id) {
            Some(ink(Color::srgb_u8(0xFF, 0xF3, 0xD6)))
        } else if pointed == Some(org.id) || lit || boxed.contains(&org.id) {
            let c = match aa_play::setup::relation(w, Some(b.local), Some(org.kingdom)) as usize {
                0 => Color::srgb_u8(0xFF, 0xF3, 0xD6),
                1 => look::MORAL,
                2 => look::DIM,
                _ => Color::srgb_u8(0xFF, 0x9A, 0x7C),
            };
            Some(ink(c.with_alpha(0.85)))
        } else {
            None
        };
        let badge = spot.badge.as_deref().and_then(|path| {
            if !sheet.cells.contains_key(path) {
                let img = banners.picture(path)?;
                let n = sheet.badges;
                let across = (SHEET.0 / 2 - 8) / BADGE_STEP;
                let (x, y) = (SHEET.0 / 2 + 8 + n % across * BADGE_STEP, 8 + n / across * BADGE_STEP);
                if y + BADGE > SHEET.1 {
                    return None;
                }
                sheet.put(path, &trim(&img), x, y);
                sheet.badges += 1;
            }
            Some(path.to_string())
        });
        let kind = *flags.kinds.entry(org.def).or_insert_with(|| super::hud::field::unit_look(&b, Unit::Org(org.id)).map_or("s_rifle", |l| l.0));
        let color = w.kingdoms.iter().find(|k| k.id == org.kingdom).map_or(look::OFF, |k| look::rgb(k.color));
        let top = combat.filter(|c| c.initialized).map_or(1.0, |c| c.morale_max).max(0.01);
        flags.items.push(Flag {
            spot: index,
            kind,
            cloth: ink(color),
            edge,
            men: men(w, org),
            morale: (org.morale / top).clamp(0.0, 1.0),
            signs,
            rank: combat.map_or(0, |c| c.level as usize),
            badge,
            ..default()
        });
    }
}

/// Rebuild the same sheet from the accepted flags and the current camera
/// on both full frames and frames while the simulation is in flight.
#[allow(clippy::too_many_arguments)]
fn draw_flags(
    mut commands: Commands,
    mut flags: ResMut<Flags>,
    banners: Res<BannerArt>,
    (bars, orders): (Res<SelectionArt>, Option<Res<ModernOrderLines>>),
    settings: Option<Res<VisualSettings>>,
    time: Res<Time>,
    cameras: Query<(&Camera, &Transform), With<crate::camera::NativeCamera>>,
    (battle, ground): (Option<Res<Battle>>, Option<Res<crate::camera::Ground>>),
    (mut images, mut materials, mut meshes): (ResMut<Assets<Image>>, ResMut<Assets<ColorMaterial>>, ResMut<Assets<Mesh>>),
    mut sheets: Query<&mut Visibility, With<FlagSheet>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::BANNERS);
    let flags = &mut *flags;
    let mut show = |entity: Option<Entity>, on: bool| {
        if let Some(mut v) = entity.and_then(|e| sheets.get_mut(e).ok()) {
            v.set_if_neq(if on { Visibility::Visible } else { Visibility::Hidden });
        }
    };
    let (Ok((camera, transform)), true) = (cameras.single(), flags.shown) else {
        show(flags.entity, false);
        return;
    };
    let cam = &GlobalTransform::from(*transform);
    let Some(view) = camera.logical_viewport_size() else { return };
    let Some(sheet) = flags.sheet.as_mut() else { return };
    let now = time.elapsed_secs();
    let ui = settings.as_ref().map_or(1.0, |s| s.ui_scale);
    let vp = view / ui.max(0.1);
    let scale = look::Scale::of(vp).within(vp).0 * ui;
    let mut out = Vec::with_capacity(flags.items.len());
    for flag in &mut flags.items {
        let Some(spot) = banners.flags.get(flag.spot) else { continue };
        let Ok(p) = camera.world_to_viewport_with_depth(cam, spot.at) else { continue };
        let metre = camera.clip_from_view().y_axis.y * view.y * 0.5 / p.z.max(0.1);
        let s = scale * near_size(metre / view.y);
        if p.x < -140.0 * s || p.y < -140.0 * s || p.x > view.x + 140.0 * s || p.y > view.y + 140.0 * s {
            continue;
        }
        let corner = p.xy() - HEART * s;
        flag.at = Vec2::new((corner.x - view.x * 0.5).round(), (view.y * 0.5 - corner.y).round());
        flag.s = s;
        flag.far = p.z;
        flag.phase = now * 2.6 + spot.org as f32 * 1.7;
        out.push(&*flag);
    }
    out.sort_by(|a, b| b.far.total_cmp(&a.far));
    let mut m = Sewing::default();
    // Bars over buildings and wounded men, under every flag.
    let white = sheet.cells["white"];
    let dpr = camera.target_scaling_factor().unwrap_or(1.0);
    // The way of an order shows for a moment when it is given or its regiment chosen.
    let old = std::mem::take(&mut flags.ways);
    let marked = settings.as_ref().is_none_or(|s| s.ground_marks);
    let mut ringed: Vec<Vec2> = Vec::new();
    for l in orders.iter().filter(|_| marked).flat_map(|o| &o.lines) {
        let known = old.iter().filter(|(to, kind, _)| *kind == l.kind && to.distance(l.to) < 4.0).map(|x| x.2).reduce(f32::min);
        let born = known.unwrap_or(now);
        flags.ways.push((l.to, l.kind, born));
        let age = now - born;
        if age > 3.4 {
            continue;
        }
        let a = ((3.4 - age) / 0.7).clamp(0.0, 1.0);
        let screen = |p: Vec2| -> Option<Vec2> {
            let height = match battle.as_ref() {
                Some(b) => b.world.ground(p).z,
                None => (ground.as_ref()?.0)(p.x, -p.y),
            };
            let q = camera.world_to_viewport(cam, crate::battle_view::to_render(Vec3::new(p.x, p.y, height + 0.15))).ok()?;
            Some(Vec2::new(q.x - view.x * 0.5, view.y * 0.5 - q.y))
        };
        let (from, to) = (l.from.truncate(), l.to.truncate());
        let n = ((from.distance(to) / 3.0).ceil() as usize).clamp(1, 60);
        let path: Vec<Vec2> = (0..=n).filter_map(|i| screen(from.lerp(to, i as f32 / n as f32))).collect();
        let Some(end) = screen(to) else { continue };
        // As wide on the ground as the drawing's ring is on the screen.
        let metre = screen(to + Vec2::X * 0.5).map_or(1.0, |p| p.distance(end) * 2.0).max(screen(to + Vec2::Y * 0.5).map_or(1.0, |p| p.distance(end) * 2.0)).max(1.0);
        let r = (30.0 * scale / metre).min(4.0);
        // Several regiments on their way to one target share its ring.
        let first = !ringed.iter().any(|p| p.distance_squared(to) < 0.01);
        ringed.push(to);
        let ring: Vec<Vec2> = (0..=28).filter(|_| first).filter_map(|i| screen(to + Vec2::from_angle(i as f32 / 28.0 * std::f32::consts::TAU) * r)).collect();
        let color = match l.kind {
            OrderLineKind::Move => Color::srgb_u8(0xD9, 0xFF, 0x9E),
            OrderLineKind::Attack => Color::srgb_u8(0xFF, 0x8A, 0x6E),
            OrderLineKind::Rally => Color::srgb_u8(0xFF, 0xE9, 0xBF),
        };
        way(&mut m, sheet.cells["line"], &path, &ring, scale, color, a);
    }
    for bar in &bars.bars {
        let half = Vec2::new((bar.width / dpr).max(14.0 * scale), 0.0) * 0.5;
        let h = (4.0 * scale).max(3.0).round();
        let at = Vec2::new((bar.at.x / dpr - half.x).round(), (bar.at.y / dpr).round());
        let wide = (half.x * 2.0).round();
        m.field(at, Vec2::splat(-1.0), Vec2::new(wide + 1.0, h + 1.0), white, ink(look::shade(0.9)));
        let c = if bar.supply { look::WEB } else { look::health(bar.full) };
        m.field(at, Vec2::ZERO, Vec2::new((wide * bar.full).max(1.0), h), white, ink(c));
    }
    for f in &out {
        sew(&mut m, sheet, f);
    }
    if sheet.changed {
        sheet.changed = false;
        let texture = Some(images.add(sheet.image()));
        let paper = ColorMaterial { color: Color::WHITE, alpha_mode: AlphaMode2d::Blend, texture, ..default() };
        if flags.entity.is_some() {
            let _ = materials.insert(flags.material.id(), paper);
        } else {
            flags.material = materials.add(paper);
        }
    }
    if m.idx.is_empty() {
        show(flags.entity, false);
        return;
    }
    match flags.entity {
        Some(_) => {
            let _ = meshes.insert(flags.mesh.id(), m.mesh());
        }
        None => {
            flags.mesh = meshes.add(m.mesh());
            let e = commands.spawn((
                Mesh2d(flags.mesh.clone()),
                MeshMaterial2d(flags.material.clone()),
                Transform::default(),
                Visibility::Visible,
                NoFrustumCulling,
                RenderLayers::layer(MODERN_WORLD_LAYER),
                FlagSheet,
            ));
            flags.entity = Some(e.id());
        }
    }
    show(flags.entity, true);
}

/// A badge without the empty rim round it, as large as its place.
fn trim(img: &RgbaImage) -> RgbaImage {
    let (mut lo, mut hi) = (UVec2::splat(u32::MAX), UVec2::ZERO);
    for (x, y, p) in img.enumerate_pixels() {
        if p[3] > 130 {
            lo = lo.min(UVec2::new(x, y));
            hi = hi.max(UVec2::new(x + 1, y + 1));
        }
    }
    if lo.x >= hi.x {
        return RgbaImage::new(BADGE, BADGE);
    }
    let side = (hi - lo).max_element();
    let cut = crop_imm(img, lo.x, lo.y, hi.x - lo.x, hi.y - lo.y).to_image();
    let mut out = RgbaImage::new(side, side);
    image::imageops::replace(&mut out, &cut, i64::from((side - (hi.x - lo.x)) / 2), i64::from((side - (hi.y - lo.y)) / 2));
    shrink(&out, BADGE, BADGE)
}

/// A light circle for the ground. `fill` is how much of it lies on the ground
/// inside, `rim` how much more there is towards the line.
fn ring_image(fill: f32, rim: f32) -> Image {
    let n = 512u32;
    look::with_mips(RgbaImage::from_fn(n, n, |x, y| {
        let c = (n as f32 - 1.0) * 0.5;
        let r = Vec2::new(x as f32 - c, y as f32 - c).length();
        let (edge, line) = (c - 8.0, 4.5);
        let on = (1.0 - ((r - edge).abs() - line * 0.5).max(0.0)).clamp(0.0, 1.0);
        let dark = (1.0 - ((r - edge).abs() - line * 0.5 - 2.5).max(0.0) * 0.5).clamp(0.0, 1.0) * 0.45;
        let t = (r / edge).min(1.0);
        let pool = if r > edge { 0.0 } else { fill + rim * ((t - 0.62).max(0.0) / 0.38).powi(2) };
        let a = on.max(dark.max(pool));
        let k = if on >= dark { 1.0 } else if dark > pool && r > edge - line - 4.0 { on } else { 1.0 };
        image::Rgba([(40.0 + 215.0 * k) as u8, (30.0 + 211.0 * k) as u8, (14.0 + 192.0 * k) as u8, (a * 255.0) as u8])
    }))
}

#[allow(clippy::too_many_arguments)]
fn sync_rings(
    mut commands: Commands,
    mut flags: ResMut<Flags>,
    banners: Res<BannerArt>,
    (battle, sel, settings): (Option<Res<Battle>>, Res<crate::input::Selecting>, Option<Res<VisualSettings>>),
    // The generic Update clock also includes frames drawn while the worker
    // was busy. Ring motion has already consumed those frames in Present.
    time: Res<Time<Virtual>>,
    views: Query<(&crate::battle_view::ActorView, &Transform), Without<RingMark>>,
    (drawn_ground, terrain): (Option<Res<crate::camera::Ground>>, Option<Res<crate::scene::TerrainQuality>>),
    (mut images, mut materials, mut meshes): (ResMut<Assets<Image>>, ResMut<Assets<StandardMaterial>>, ResMut<Assets<Mesh>>),
    mut marks: Query<&mut Visibility, With<RingMark>>,
) {
    let Some(b) = battle else {
        flags.rings.clear();
        flags.aim = None;
        return;
    };
    if b.is_added() {
        flags.rings.clear();
        flags.aim = None;
    }
    let w = &b.world;
    let mut want = Vec::new();
    let marked = banners.modern && settings.is_none_or(|s| s.ground_marks);
    if marked && !b.selection.is_empty() {
        let mut at: HashMap<u32, Vec2> = HashMap::new();
        let chosen: Vec<&aa_play::Organization> = b
            .selection
            .iter()
            .filter_map(|u| if let Unit::Org(o) = u { w.orgs.get(*o as usize) } else { None })
            .filter(|o| o.alive && banners.flags.iter().any(|f| f.org == o.id))
            .take(40)
            .collect();
        for (v, t) in &views {
            if chosen.iter().any(|o| o.members.contains(&v.id)) {
                at.insert(v.id, Vec2::new(t.translation.x, t.translation.z));
            }
        }
        for o in chosen {
            let men: Vec<u32> = o.members.iter().copied().filter(|&m| w.actor(m).is_some_and(|a| a.alive && !a.removed) && at.contains_key(&m)).collect();
            let on_foot = look::on_foot(w.data.def(o.def).icon.as_deref().unwrap_or_default());
            let room = if on_foot { 2.6 } else { 4.5 };
            if let Some(target) = Ring::target(men.iter().map(|id| at[id]), room) {
                want.push((o.id, target, men, room));
            }
        }
    }
    // How far the operation in hand reaches, where the pointer is.
    let aim = marked.then_some(()).and_then(|_| {
        let Some(TargetOrder::Ability(i)) = sel.armed else { return None };
        let v = aa_play::special_ops::view(w, b.local, i)?;
        let r = v.area.max(v.volley_area);
        let p = sel.aim?;
        (r > 0.5).then_some((Vec3::new(p.x, -p.y, r.min(400.0)), sel.ability_valid))
    });
    let flags = &mut *flags;
    let surface = terrain.as_ref().and_then(|q| q.surface.as_ref());
    let height = |x: f32, z: f32| match (surface, &drawn_ground) {
        (Some(s), _) => s.corner(x, z),
        (_, Some(g)) => (g.0)(x, z),
        _ => w.map.height_at(Vec2::new(x, -z)),
    };
    let step = surface.map_or(w.map.cell_size, |s| s.step);
    flags.ground_step = step;
    // What lies on the ground inside a circle must be far fainter on the dark
    // ground of a night map: light adds to it.
    let night = crate::look::is_night();
    let (aiming, chosen) = if night { ((0.020, 0.030), (0.008, 0.030)) } else { ((0.16, 0.10), (0.06, 0.17)) };
    if flags.by_night != night {
        flags.by_night = night;
        for (look, (fill, rim)) in [(flags.aim.as_ref().map(|a| &a.1), aiming), (flags.ring_look.as_ref(), chosen)] {
            if let Some(mut m) = look.and_then(|l| materials.get_mut(l)) {
                m.base_color_texture = Some(images.add(ring_image(fill, rim)));
            }
        }
    }
    let mut paint = |(fill, rim): (f32, f32)| {
        materials.add(StandardMaterial {
            base_color_texture: Some(images.add(ring_image(fill, rim))),
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            double_sided: true,
            cull_mode: None,
            depth_bias: 90.0,
            ..default()
        })
    };
    if aim.is_some() && flags.aim.is_none() {
        let look = paint(aiming);
        flags.aim = Some((Ring::new(&mut commands, meshes.add(Rectangle::new(1.0, 1.0)), &look), look));
    }
    if flags.ring_look.is_none() && !want.is_empty() {
        flags.ring_look = Some(paint(chosen));
    }
    if let Some((ring, look)) = flags.aim.as_mut()
        && let Ok(mut vis) = marks.get_mut(ring.entity)
    {
        vis.set_if_neq(if aim.is_some() { Visibility::Visible } else { Visibility::Hidden });
        if let Some((at, good)) = aim {
            ring.at = at;
            ring.lay(&mut meshes, &height, step);
            let c = if good { Color::srgb_u8(0xFF, 0xF1, 0xCE) } else { Color::srgb_u8(0xFF, 0x7A, 0x5C) };
            if materials.get(look.id()).is_some_and(|m| m.base_color != c)
                && let Some(mut m) = materials.get_mut(look.id())
            {
                m.base_color = c;
            }
        }
    }
    let Some(look) = flags.ring_look.clone() else { return };
    while flags.rings.len() < want.len() {
        flags.rings.push(Ring::new(&mut commands, meshes.add(Rectangle::new(1.0, 1.0)), &look));
    }
    let ease = 1.0 - (-time.delta_secs() * 9.0).exp();
    for (i, ring) in flags.rings.iter_mut().enumerate() {
        let Ok(mut vis) = marks.get_mut(ring.entity) else { continue };
        let Some((org, to, members, room)) = want.get_mut(i) else {
            ring.org = None;
            vis.set_if_neq(Visibility::Hidden);
            continue;
        };
        let (org, to) = (*org, *to);
        ring.members = std::mem::take(members);
        ring.room = *room;
        if ring.org != Some(org) || ring.at.xy().distance(to.xy()) > 25.0 {
            (ring.org, ring.at, ring.drawn) = (Some(org), to, None);
        } else {
            ring.at = ring.at.lerp(to, ease);
        }
        ring.lay(&mut meshes, &height, step);
        vis.set_if_neq(Visibility::Visible);
    }
}

fn present_rings(
    mut flags: ResMut<Flags>,
    clock: Res<crate::session::PresentationClock>,
    actors: Res<crate::battle_view::ActorEntityMap>,
    views: Query<(&crate::battle_view::ActorView, &Transform, &Visibility)>,
    time: Res<Time<Virtual>>,
    terrain: Option<Res<crate::scene::TerrainQuality>>,
    drawn_ground: Option<Res<crate::camera::Ground>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    if flags.rings.is_empty() { return }
    let surface = terrain.as_ref().and_then(|q| q.surface.as_ref());
    if surface.is_none() && drawn_ground.is_none() { return }
    let step = surface.map_or(flags.ground_step, |s| s.step);
    let height = |x: f32, z: f32| surface.map_or_else(|| (drawn_ground.as_ref().unwrap().0)(x, z), |s| s.corner(x, z));
    let ease = 1.0 - (-time.delta_secs() * 9.0).exp();
    for ring in flags.rings.iter_mut().filter(|r| r.org.is_some()) {
        let points = ring.members.iter().filter_map(|&id| {
            let (actor, tf, vis) = views.get(actors.get(id)?).ok()?;
            Some(actor.presentation_position(tf, vis, clock.alpha).xz())
        });
        if let Some(to) = Ring::target(points, ring.room) {
            ring.at = ring.at.lerp(to, ease);
            ring.lay(&mut meshes, &height, step);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_cloth_edges_preserve_every_triangle_and_uv() {
        let strip: Cloth = std::array::from_fn(|i| {
            let a = Vec2::new(i as f32 * 3.25, (i as f32).sin());
            [a, a - Vec2::Y * 8.5]
        });
        let mut old = Sewing::default();
        let mut new = Sewing::default();
        let c = Cell { lo: Vec2::new(0.1, 0.25), hi: Vec2::new(0.6, 1.0) };
        for tint in [[1.0; 4], [0.6, 0.8, 0.0, 0.3]] {
            new.cloth(&strip, c, tint);
            for (i, pair) in strip.windows(2).enumerate() {
                let uv = (i as f32 / FOLDS as f32, (i + 1) as f32 / FOLDS as f32);
                old.corners([pair[0][0], pair[1][0], pair[1][1], pair[0][1]], c, uv, tint);
            }
        }
        assert_eq!(new.pos.len(), 4 * (FOLDS + 1));
        assert_eq!(new.idx.len(), old.idx.len());
        for (&a, &b) in old.idx.iter().zip(&new.idx) {
            let (a, b) = (a as usize, b as usize);
            assert_eq!((old.pos[a], old.uv[a], old.ink[a]), (new.pos[b], new.uv[b], new.ink[b]));
        }
    }

    #[test]
    fn selection_ring_follows_the_centres_and_spread_of_drawn_members() {
        assert_eq!(Ring::target(std::iter::empty(), 2.6), None);
        let at = |dx: f32| Ring::target([Vec2::new(1. + dx, -2.), Vec2::new(7. + dx, 6.)].into_iter(), 4.5);
        assert_eq!(at(0.), Some(Vec3::new(4., 2., 9.5)));
        assert_eq!(at(0.5), Some(Vec3::new(4.5, 2., 9.5)));
        assert_eq!(Ring::target([Vec2::ZERO, Vec2::X * 150.].into_iter(), 4.5).unwrap().z, 60.);
    }

    #[test]
    fn flags_get_smaller_with_the_ground_but_slower() {
        let sizes: Vec<f32> = [0.7, 1.0, 1.5, 2.1].iter().map(|zoom| near_size(0.0242 / zoom)).collect();
        assert!(sizes.windows(2).all(|w| w[1] < w[0]), "{sizes:?}");
        assert!((sizes[1] - 0.85).abs() < 1e-3 && sizes[3] > 0.6);
        // the pointer finds a flag where it is drawn: half its side on the screen
        let half = half_metres(0.0242) * 0.0242 * 1080.0;
        assert!((half - HEART.x * 0.85).abs() < 0.01, "{half}");
    }

    #[test]
    fn every_picture_of_a_flag_is_on_the_sheet() {
        let s = Sheet::new();
        for name in ["cloth", "fold", "edge", "glow", "pole", "knob", "white", "line", "c_nocrate", "c_retreat", "c_money", "c_attack", "c_entrench", "c_rank1", "c_rank4"] {
            assert!(s.cells.contains_key(name), "{name}");
        }
        for (name, _) in FIELD_ICONS.iter().filter(|(n, _)| n.starts_with("s_")) {
            let c = s.cells[*name];
            assert!(c.hi.x <= 0.5 && c.hi.y <= 640.0 / 1024.0, "{name} lies over something else");
        }
        // No two pictures share a place.
        let all: Vec<_> = s.cells.iter().collect();
        for (i, (a, x)) in all.iter().enumerate() {
            for (b, y) in &all[i + 1..] {
                let apart = x.hi.x <= y.lo.x || y.hi.x <= x.lo.x || x.hi.y <= y.lo.y || y.hi.y <= x.lo.y;
                assert!(apart, "{a} and {b}");
            }
        }
        assert_eq!(s.image().data.map(|d| d.len()), Some((0..LEVELS).map(|l| ((SHEET.0 >> l) * (SHEET.1 >> l) * 4) as usize).sum()));
    }
}
