//! The game minimap (KKC_RMinimap) drawn into the GameMiniMap widget's
//! quad (aa-ui `minimap::quad`, the world square as a diamond). It is one
//! image the size of the widget's `minimap_size` (172 x 172), drawn over
//! the whole quad, in which every layer is drawn in its pixels. KKC_RMinimap
//! (`0x712D60`) keeps the widget size (+0xC / +0x10), the texture size (the
//! next powers of two, `0x43A920`: 256) and their ratio as the texture
//! coordinate scale (172 / 256); every layer (`0x4345D0`, `0x433620`,
//! `0x433470`, `0x435BC0`) draws `*(RMinimap + 0xC)` x `*(RMinimap + 0x10)`
//! pixels, so the 256 texture only holds the 172 pixel image in its
//! corner:
//! * the terrain: every target pixel in the `terrain_color` of the cell
//!   under it (Data/Terrain/**/*.tgi: "What color should this terrain be in
//!   the minimap"), from the battle map's cell variations, multiplied by the
//!   local kingdom's fog layer: per target pixel the bilinear blend of the
//!   four tiles around it, visible 1.0, explored 0.7, never explored 0
//!   (`0x433620`), refreshed every AVar MinimapPeriodUpdateFog seconds;
//! * the friendly supply border (`0x433470`): the zone renderer's
//!   border segments of its supply zones (`zone_border::segments`), one
//!   pixel wide in ViewZoneFriendlySupplyColor, the segment starts at half
//!   alpha, blended over the fogged terrain, every MinimapPeriodUpdateSupply
//!   seconds while UVar ViewShowZoneFriendlySupply is set;
//! * the objects layer (`0x435BC0`), redrawn every
//!   MinimapPeriodUpdateObjects seconds into a cleared layer with a
//!   priority byte per pixel (an object pixel replaces only a lower
//!   priority), over the layers above:
//!   - every radar thing (Thing [Flags] `radar`: actors yes, organizations,
//!     city blocks, banks, factories, doodads no, a city centre yes) the
//!     local kingdom sees, and every static one it remembers where it
//!     remembers it, owned as remembered;
//!   - its colour follows its relation to the local kingdom (`0x433B50`):
//!     own selected `color_owned_selected`, own `color_owned_static` /
//!     `_mobile`, allied `color_allied_*`, enemy `color_enemy_*`, an
//!     independent or unowned one `color_neutral_*`, which is drawn only by
//!     its icon;
//!   - its priority (`0x433E40`) starts at the definition's radar_factor, or
//!     `priority_multiplier_icon` when it has a minimap icon, times
//!     `_enemy`, `_owned` (and `_selected`) or `_friendly`, and `_static`;
//!   - how it is drawn (`0x434D70`): a definition with a `minimap_icon`
//!     (Data/MiniMap/Icons) blits the icon's pixels map-aligned (icon
//!     column along world x, icon row along world y), each opaque pixel the
//!     icon colour times the object colour (/256), solid white for a white
//!     colour; a mobile object whose shape radius is below `min_icon_radius`
//!     is a square of `object_point_size` pixels with a
//!     `color_object_border` ring; anything else is its blocking shape
//!     turned by its facing, filled, with a one pixel border;
//!   - an own object that is engaged or under siege flashes in
//!     `color_under_siege`, one out of supply that requires supply in
//!     `color_requires_supply` (`0x434390`): its drawn pixels (an icon's
//!     times the icon pixel) alternate between the drawn colour and the
//!     flash colour, toggled after every rebuild and every half
//!     MinimapPeriodUpdateObjects (`0x4361B0` / `0x432F60`);
//!   - last, over everything, each own selected unit's rally point
//!     (static: `rallypoint_icon`) or its current order's target (mobile:
//!     `waypoint_icon`);
//! * the camera's view on the ground in `color_white`;
//! * while the local kingdom's enchantments carry MINIMAP_NO_FOG (modifier
//!   flag 8, Radar Scan) the fog layer (`0x433620`) is clear and the objects
//!   layer (`0x435BC0`) draws every object at its live position, not only
//!   the ones the kingdom sees (the next periodic refresh of each layer
//!   picks the change up).
use super::datafile;
use crate::session::Battle;
use aa_play::fog::{self, Sighting};
use aa_play::{DefClass, Order, Unit};
use bevy::prelude::*;
use bevy::render::{
    Extract, ExtractSchedule, RenderApp, render_asset::RenderAssets,
    render_resource::{TexelCopyBufferLayout, TextureId, TextureUsages},
    renderer::RenderQueue, texture::GpuImage,
};
use rayon::prelude::*;
use std::collections::HashMap;

/// What the front end hands the painter for the minimap.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MinimapDraw {
    /// The widget quad P0, P1, P2 (window pixels).
    pub quad: [(f32, f32); 3],
    /// Lines (window pixels): from, to, colour (the camera view).
    pub lines: Vec<((f32, f32), (f32, f32), [f32; 4])>,
    /// The minimap image is ready.
    pub has_terrain: bool,
}

/// A minimap icon's pixels (RGBA, rows top first).
struct IconPixels {
    w: i32,
    h: i32,
    rgba: Vec<u8>,
}

#[derive(Resource, Default)]
pub struct MinimapArt {
    /// Variation ids (lower case) -> terrain colour.
    colors: Option<HashMap<String, [f32; 3]>>,
    pub image: Option<Handle<Image>>,
    upload_revision: u64,
    /// Map id, cells and the target size the layers were built for.
    built_for: Option<(String, u32, u32, u32)>,
    /// The fog-free terrain colours (RGBA, image rows top first).
    base: Vec<u8>,
    /// The terrain under the fog with the supply border (the image without
    /// the objects layer).
    fogged: Vec<u8>,
    /// Fog refresh: real time of the last one (seconds of `clock`) and the
    /// fog revision seen.
    fog_at: f32,
    fog_revision: u64,
    fog_local: Option<u32>,
    /// MINIMAP_NO_FOG at the last fog refresh.
    fog_no_fog: bool,
    /// Local tile snapshots let us skip rows that sample unchanged fog.
    fog_tiles: Vec<u8>,
    fog_scratch: Vec<u8>,
    fog_grid: (usize, usize),
    /// The objects layer (RGBA like the image, alpha 0 where empty) and the
    /// real time it was drawn at.
    objects: Vec<u8>,
    /// Legacy image-space priorities, reused across object refreshes.
    priorities: Vec<u8>,
    objects_at: Option<f32>,
    /// Selection snapshot at the last objects refresh so clicks/deselections
    /// rebuild immediately rather than waiting for `period_objects`.
    objects_selection: Vec<Unit>,
    /// Paused wall-clock offset so blinking still advances while paused,
    /// while live/replayed battles track deterministic simulation time.
    clock: Option<std::time::Instant>,
    paused_offset: f32,
    paused_at: Option<std::time::Instant>,
    /// Minimap TGI values (`0x49B110`).
    pub point_size: i32,
    pub min_icon_radius: f32,
    pub white: [f32; 3],
    pub border: [f32; 3],
    pub owned_selected: [f32; 3],
    pub owned_static: [f32; 3],
    pub owned_mobile: [f32; 3],
    pub enemy_static: [f32; 3],
    pub enemy_mobile: [f32; 3],
    pub allied_static: [f32; 3],
    pub allied_mobile: [f32; 3],
    pub neutral_static: [f32; 3],
    pub neutral_mobile: [f32; 3],
    pub requires_supply: [f32; 3],
    pub under_siege: [f32; 3],
    /// The objects layer's flashing pixels in draw order (image byte offset,
    /// drawn colour, flash colour), the flash state (`+0x70`) and the time of the last
    /// toggle (the minimap timer `+0x64`, real time).
    flashes: Vec<(usize, [u8; 4], [u8; 4])>,
    flash_on: bool,
    flash_at: Option<f32>,
    /// Game event pings (FXC_CreateRFX, the radar FX list `+0x48`): icon,
    /// source / destination colour, refreshes left, native ground point.
    pings: Vec<(String, [u8; 4], [u8; 4], u32, Vec2)>,
    /// priority_multiplier_icon / _selected / _enemy / _owned / _friendly /
    /// _static (bytes).
    pub mul_icon: u8,
    pub mul_selected: u8,
    pub mul_enemy: u8,
    pub mul_owned: u8,
    pub mul_friendly: u8,
    pub mul_static: u8,
    /// minimap.tgi rallypoint_icon / waypoint_icon (Data paths).
    pub rally_icon: String,
    pub waypoint_icon: String,
    /// AVars MinimapPeriodUpdateFog / MinimapPeriodUpdateObjects (s).
    pub period_fog: f32,
    pub period_objects: f32,
    pub period_supply: f32,
    supply_at: f32,
    /// The supply layer's alpha per pixel (image order) of the last supply
    /// refresh, and whether it was shown.
    supply_alpha: Vec<u8>,
    supply_tiles: Vec<bool>,
    supply_scratch: Vec<bool>,
    supply_cell_size: u32,
    supply_shown: bool,
    supply_mask: u16,
    /// AVar ViewZoneFriendlySupplyColor (AVars_AA 0,1,0).
    pub supply_color: [f32; 3],
    /// Icon pixels by Data path.
    icons: HashMap<String, Option<IconPixels>>,
    /// The Modern map: its own marks on a smooth picture.
    modern: bool,
    marks: Vec<super::modern::map_marks::Mark>,
    /// Size and world extents of the current marks image.
    marks_projection: Option<(usize, [u32; 2])>,
}

/// The fog layer tones of `0x433620` (AA.exe data): a visible tile
/// (`0xB28130`, 1.0), an explored one (`0xB2813C`, 0.7) and a never explored
/// one (`0xB39E6C`, zero-initialised: black).
const FOG_VISIBLE: f32 = 1.0;
const FOG_EXPLORED: f32 = 0.7;
const FOG_UNEXPLORED: f32 = 0.0;

/// The definition radar_factor (template_object.tgi `int radar_factor = 1`,
/// def +0x144): only the objective markers set another value and they are
/// invisible things here.
const RADAR_FACTOR: u8 = 1;

fn point3(v: &str) -> Option<[f32; 3]> {
    let p: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    (p.len() >= 3).then(|| [p[0], p[1], p[2]])
}

fn byte(v: f32) -> u8 {
    // 0x4324A0 packs float components by truncation.
    (v.clamp(0.0, 1.0) * 255.0) as u8
}

fn rgba(c: [f32; 3]) -> [u8; 4] {
    [byte(c[0]), byte(c[1]), byte(c[2]), 255]
}

/// 0x432FD0 (called by 0x4348F0 when no prebaked minimap image is present):
/// bilinearly blends the four neighboring cells' float `terrain_color`
/// (`0x4B69E0`) using `(fx, fy) = (tx/t * w, ty/t * h)` and
/// `x1 = floor(fx + 0.5)` (clamped to `w - 1`), then packs by truncation.
fn terrain_pixels(map: &aa_play::map::GameMap, colors: &HashMap<String, [f32; 3]>, size: usize) -> Vec<u8> {
    let fallback = [0.5f32; 3];
    let palette: Vec<[f32; 3]> = map
        .variations
        .iter()
        .map(|id| colors.get(&id.to_ascii_lowercase()).copied().unwrap_or(fallback))
        .collect();
    let (w, h) = (map.width as usize, map.height as usize);
    let mut pixels = Vec::with_capacity(size * size * 4);
    if w == 0 || h == 0 {
        let fb = rgba(fallback);
        for _ in 0..size * size {
            pixels.extend_from_slice(&fb);
        }
        return pixels;
    }
    let cell_color = |x: usize, y: usize| -> [f32; 3] {
        map.cell_variation
            .get(y * w + x)
            .and_then(|&v| palette.get(v as usize))
            .copied()
            .unwrap_or(fallback)
    };
    let inv_t = 1.0f32 / size as f32;
    let wf = w as f32;
    let hf = h as f32;
    // Image row zero is the map's top (world y = H).
    for ty in (0..size).rev() {
        let fy = (ty as f32) * inv_t * hf;
        let y0 = (fy.floor() as usize).min(h - 1);
        let y1 = if (y0 as f32) < hf - 1.0 {
            ((fy + 0.5).floor() as usize).min(h - 1)
        } else {
            y0
        };
        let wy = fy - y0 as f32;
        for tx in 0..size {
            let fx = (tx as f32) * inv_t * wf;
            let x0 = (fx.floor() as usize).min(w - 1);
            let x1 = if (x0 as f32) < wf - 1.0 {
                ((fx + 0.5).floor() as usize).min(w - 1)
            } else {
                x0
            };
            let wx = fx - x0 as f32;
            let c00 = cell_color(x0, y0);
            let c10 = cell_color(x1, y0);
            let c01 = cell_color(x0, y1);
            let c11 = cell_color(x1, y1);
            let blended = std::array::from_fn(|k| {
                let top = c00[k] + (c10[k] - c00[k]) * wx;
                let bot = c01[k] + (c11[k] - c01[k]) * wx;
                top + (bot - top) * wy
            });
            pixels.extend_from_slice(&rgba(blended));
        }
    }
    pixels
}

/// 0x712900 uses byte multiplication followed by an eight-bit shift for
/// both the fog multiply and each alpha pass. Even a transparent layer
/// multiplies the destination by 255/256. The result is always opaque.
fn multiply(a: u8, b: u8) -> u8 {
    ((u16::from(a) * u16::from(b)) >> 8) as u8
}

fn over(dst: &mut [u8], src: &[u8]) {
    let alpha = u16::from(src[3]);
    for c in 0..3 {
        dst[c] = (((255 - alpha) * u16::from(dst[c]) + alpha * u16::from(src[c])) >> 8) as u8;
    }
    dst[3] = 255;
}

pub(super) fn install_uploads(app: &mut App) {
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        render.add_systems(ExtractSchedule, upload_minimap);
    }
}

// The map is a persistent sampled texture. Replacing the Image on every
// redraw also rebuilds its texture view, sampler and material bindings.
// The CPU copy stays authoritative for first use and renderer recreation.
fn upload_minimap(
    art: Extract<Res<MinimapArt>>,
    images: Extract<Res<Assets<Image>>>,
    gpu: Res<RenderAssets<GpuImage>>,
    queue: Res<RenderQueue>,
    mut sent: Local<Option<(TextureId, u64)>>,
) {
    let Some(handle) = &art.image else { return };
    let Some(image) = gpu.get(handle.id()) else { return };
    let version = (image.texture.id(), art.upload_revision);
    if *sent == Some(version) { return; }
    let Some(src) = images.get(handle) else { return };
    if src.texture_descriptor != image.texture_descriptor
        || !src.texture_descriptor.usage.contains(TextureUsages::COPY_DST)
    {
        return;
    }
    let Some(bytes) = src.data.as_deref() else { return };
    let size = src.texture_descriptor.size;
    if bytes.len() != size.width as usize * size.height as usize * 4 { return; }
    queue.write_texture(
        image.texture.as_image_copy(), bytes,
        TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size.width * 4), rows_per_image: None },
        size,
    );
    *sent = Some(version);
}

/// Keep the 255/256 darkening of empty object pixels. With zero alpha
/// this is exactly a saturating decrement, including a black destination.
fn composite(px: &mut [u8], terrain: &[u8], objects: &[u8]) {
    const BLOCK: usize = 16 * 1024;
    let paint = |(i, dst): (usize, &mut [u8])| {
        let start = i * BLOCK;
        let base = &terrain[start..start + dst.len()];
        let layer = &objects[start..start + dst.len()];
        for ((d, b), s) in dst.chunks_exact_mut(4).zip(base.chunks_exact(4)).zip(layer.chunks_exact(4)) {
            if s[3] == 0 || s[3] == 255 {
                // For either endpoint the one contributing layer has
                // coefficient 255/256, including solid Legacy markers.
                let src = if s[3] == 0 { b } else { s };
                d[0] = src[0].saturating_sub(1);
                d[1] = src[1].saturating_sub(1);
                d[2] = src[2].saturating_sub(1);
                d[3] = 255;
            } else {
                d.copy_from_slice(b);
                over(d, s);
            }
        }
    };
    if px.len() >= 16 * BLOCK {
        px.par_chunks_mut(BLOCK).enumerate().for_each(paint);
    } else {
        px.chunks_mut(BLOCK).enumerate().for_each(paint);
    }
}

impl MinimapArt {
    fn load(&mut self, data: &aa_ui::fs::DataRoot) {
        // the terrain colours, parsed in the background since startup
        let warmed = WARM.lock().ok().and_then(|mut g| g.take()).and_then(|h| h.join().ok());
        self.colors = Some(warmed.unwrap_or_else(|| terrain_colors(data)));
        self.load_minimap(data);
    }
}

/// A map from above for the menus, `side` pixels, north up, its ground alone.
pub fn picture(data: &aa_ui::fs::DataRoot, map: &aa_play::map::GameMap, side: u32) -> Vec<u8> {
    static COLORS: std::sync::OnceLock<HashMap<String, [f32; 3]>> = std::sync::OnceLock::new();
    terrain_pixels(map, COLORS.get_or_init(|| terrain_colors(data)), side as usize)
}

/// The terrain colours (every Data/Terrain TGI file) parsed on a background
/// thread from the start, so the first battle frame does not stall on them.
static WARM: std::sync::Mutex<Option<std::thread::JoinHandle<HashMap<String, [f32; 3]>>>> = std::sync::Mutex::new(None);

/// Start parsing the terrain colours in the background (once, at startup).
pub fn warm(root: aa_ui::fs::DataRoot) {
    if let Ok(mut g) = WARM.lock() {
        if g.is_none() {
            *g = Some(std::thread::spawn(move || terrain_colors(&root)));
        }
    }
}

/// Every terrain and variation IDS -> `terrain_color`.
fn terrain_colors(data: &aa_ui::fs::DataRoot) -> HashMap<String, [f32; 3]> {
    let mut colors = HashMap::new();
    {
        let mut dirs = vec!["Terrain".to_string()];
        while let Some(d) = dirs.pop() {
            for f in data.list_dir(&d) {
                if !f.to_ascii_lowercase().ends_with(".tgi") {
                    continue;
                }
                for t in datafile::load(data, &format!("{d}/{f}")).iter().filter(|n| n.name.eq_ignore_ascii_case("Terrain")) {
                    let base = t.get("terrain_color").and_then(point3);
                    if let Some(c) = base {
                        if let Some(ids) = t.get("IDS") {
                            colors.insert(ids.to_ascii_lowercase(), c);
                        }
                    }
                    for v in t.children_named("Variation") {
                        if let (Some(ids), Some(c)) = (v.get("IDS"), v.get("terrain_color").and_then(point3).or(base)) {
                            colors.insert(ids.to_ascii_lowercase(), c);
                        }
                    }
                }
            }
            if let Some(Ok(rd)) = data.find(&d).map(std::fs::read_dir) {
                for e in rd.flatten().filter(|e| e.path().is_dir()) {
                    if let Ok(n) = e.file_name().into_string() {
                        dirs.push(format!("{d}/{n}"));
                    }
                }
            }
        }
    }
    colors
}

impl MinimapArt {
    fn load_minimap(&mut self, data: &aa_ui::fs::DataRoot) {
        let mm = datafile::load(data, "MiniMap/minimap.tgi");
        let node = mm.iter().find(|n| n.name.eq_ignore_ascii_case("Minimap"));
        let c = |name: &str, d: [f32; 3]| node.and_then(|n| n.get(name)).and_then(point3).unwrap_or(d);
        let int = |name: &str, d: f32| node.and_then(|n| n.float(name)).unwrap_or(d);
        self.point_size = int("object_point_size", 2.0) as i32;
        // textures/rallypoint.png, textures/waypoint.png (relative to
        // Data/MiniMap)
        self.rally_icon = node.and_then(|n| n.get("rallypoint_icon")).map(|s| format!("MiniMap/{}", s.trim())).unwrap_or_else(|| "MiniMap/Textures/Rallypoint.PNG".into());
        self.waypoint_icon = node.and_then(|n| n.get("waypoint_icon")).map(|s| format!("MiniMap/{}", s.trim())).unwrap_or_else(|| "MiniMap/Textures/Waypoint.PNG".into());
        self.min_icon_radius = int("min_icon_radius", 2.0);
        self.white = c("color_white", [1.0; 3]);
        self.border = c("color_object_border", [0.0; 3]);
        self.owned_selected = c("color_owned_selected", [1.0; 3]);
        self.owned_static = c("color_owned_static", [0.169, 0.600, 0.145]);
        self.owned_mobile = c("color_owned_mobile", [0.533, 0.863, 0.604]);
        self.enemy_static = c("color_enemy_static", [0.612, 0.145, 0.145]);
        self.enemy_mobile = c("color_enemy_mobile", [0.776, 0.294, 0.294]);
        self.allied_static = c("color_allied_static", [0.106, 0.192, 0.510]);
        self.allied_mobile = c("color_allied_mobile", [0.290, 0.404, 0.827]);
        self.neutral_static = c("color_neutral_static", [0.729; 3]);
        self.neutral_mobile = c("color_neutral_mobile", [0.729; 3]);
        self.requires_supply = c("color_requires_supply", [0.0, 1.0, 0.0]);
        self.under_siege = c("color_under_siege", [1.0, 0.0, 0.0]);
        self.mul_selected = int("priority_multiplier_selected", 10.0) as u8;
        self.mul_icon = int("priority_multiplier_icon", 2.0) as u8;
        self.mul_enemy = int("priority_multiplier_enemy", 4.0) as u8;
        self.mul_owned = int("priority_multiplier_owned", 3.0) as u8;
        self.mul_friendly = int("priority_multiplier_friendly", 2.0) as u8;
        self.mul_static = int("priority_multiplier_static", 2.0) as u8;
        // AVars_AA.tgi over AVars.tgi (the hard-coded defaults of 0x401BD0
        // are 5 / 2 s)
        let avars: Vec<_> = datafile::load(data, "AVars_AA.tgi").into_iter().chain(datafile::load(data, "AVars.tgi")).collect();
        let avar = |name: &str, d: f32| avars.iter().find_map(|n| n.float(name)).unwrap_or(d);
        self.supply_color = avars.iter().find_map(|n| n.get("ViewZoneFriendlySupplyColor")).and_then(point3).unwrap_or([0.0, 1.0, 0.0]);
        self.period_fog = avar("MinimapPeriodUpdateFog", 5.0);
        self.period_objects = avar("MinimapPeriodUpdateObjects", 2.0);
        self.period_supply = avar("MinimapPeriodUpdateSupply", 5.0);
    }

    /// Build (once per map) the terrain layer at the minimap target size
    /// (`target` pixels square), lay the local kingdom's fog over it every
    /// MinimapPeriodUpdateFog seconds and its supply border every
    /// MinimapPeriodUpdateSupply seconds, and draw the objects layer every
    /// MinimapPeriodUpdateObjects seconds over them.
    pub fn terrain(&mut self, data: &aa_ui::fs::DataRoot, b: &Battle, images: &mut Assets<Image>, target: u32, show_supply: bool, modern: bool) {
        if self.colors.is_none() {
            let t0 = std::time::Instant::now();
            self.load(data);
            info!("minimap: data loaded in {:.0} ms", t0.elapsed().as_secs_f32() * 1000.0);
        }
        let m = &b.world.map;
        if m.width == 0 || m.height == 0 {
            return;
        }
        let t = target.max(1) as usize;
        if self.modern != modern || self.built_for.as_ref().is_none_or(|(id, w, h, s)| *id != m.id || (*w, *h, *s) != (m.width, m.height, target)) {
            self.modern = modern;
            self.built_for = Some((m.id.clone(), m.width, m.height, target));
            let px = terrain_pixels(m, self.colors.as_ref().unwrap(), t);
            self.base = px.clone();
            self.fogged = px.clone();
            self.objects = vec![0u8; t * t * 4];
            self.marks_projection = None;
            // Keep the UI's POINT sampler. Smoothing this image loses the
            // single-texel outlines of city flags, HQs and supply borders.
            let mut img = super::tex::make_image(t as u32, t as u32, px, super::tex::Variant::default(), true);
            if modern {
                img.sampler = bevy::image::ImageSampler::linear();
            }
            self.image = Some(images.add(img));
            self.fog_at = f32::NEG_INFINITY;
            self.supply_at = f32::NEG_INFINITY;
            self.supply_tiles.clear();
            self.fog_local = None;
            self.objects_at = None;
            self.objects_selection.clear();
            self.flash_at = None;
        }
        // the supply border (0x433470), every MinimapPeriodUpdateSupply
        // seconds while UVar ViewShowZoneFriendlySupply is set: every border
        // segment of the shared friendly supply network (the zone renderer's
        // axis-aligned tile-edge segments, `zone_border::segments`) drawn by
        // 0x4329A0 in ViewZoneFriendlySupplyColor, one pixel wide: from the
        // lower end to the upper one in whole pixel steps, the first (and
        // an exactly reached last) pixel at half alpha; the layer is then
        // blended over the fogged terrain by its alpha (0x712900 mode 1)
        let now = self.battle_now(b);
        let mut supply_changed = false;
        // A changed side must not display the previous side's coverage or
        // fogged icons until the next scheduled refresh, even when paused.
        let mask = super::zone_border::supply_mask(b);
        if mask != self.supply_mask || self.fog_local != Some(b.view_kingdom().unwrap_or(crate::session::NO_KINGDOM)) {
            self.supply_mask = mask;
            self.supply_at = f32::NEG_INFINITY;
            self.fog_local = None;
            self.objects_at = None;
        }
        if b.selection != self.objects_selection {
            self.objects_selection.clone_from(&b.selection);
            self.objects_at = None;
        }
        if now - self.supply_at >= self.period_supply || now < self.supply_at || show_supply != self.supply_shown {
            self.supply_at = now;
            if show_supply {
                super::zone_border::fill_supply_tiles(b, mask, &mut self.supply_scratch);
            }
            let redraw = self.supply_shown != show_supply
                || self.supply_alpha.len() != t * t
                || (show_supply && (self.supply_scratch != self.supply_tiles || self.supply_cell_size != m.cell_size.to_bits()));
            self.supply_shown = show_supply;
            if redraw {
                let mut alpha = vec![0u8; t * t];
                if show_supply {
                    self.supply_cell_size = m.cell_size.to_bits();
                    std::mem::swap(&mut self.supply_tiles, &mut self.supply_scratch);
                    let inside = &self.supply_tiles;
                    let (mw, mh) = (m.width as f32 * m.cell_size, m.height as f32 * m.cell_size);
                    let (sx, sy) = (t as f32 / mw.max(1e-3), t as f32 / mh.max(1e-3));
                    let mut put = |col: i32, row: i32, a: u8| {
                        if col >= 0 && row >= 0 && (col as usize) < t && (row as usize) < t {
                            // image row 0 = the map's top
                            alpha[(t - 1 - row as usize) * t + col as usize] = a;
                        }
                    };
                    for (p, q) in super::zone_border::segments(m.width, m.height, inside) {
                        let (x0, y0) = (p.x as f32 * m.cell_size * sx, p.y as f32 * m.cell_size * sy);
                        let (x1, y1) = (q.x as f32 * m.cell_size * sx, q.y as f32 * m.cell_size * sy);
                        if x0 != x1 {
                            if y0 != y1 {
                                continue;
                            }
                            let (lo, hi) = (x0.min(x1), x0.max(x1));
                            let mut x = lo;
                            while x <= hi {
                                put(x as i32, y0 as i32, if x == lo || x == hi { 127 } else { 255 });
                                x += 1.0;
                            }
                        } else {
                            let (lo, hi) = (y0.min(y1), y0.max(y1));
                            let mut y = lo;
                            while y <= hi {
                                put(x0 as i32, y as i32, if y == lo || y == hi { 127 } else { 255 });
                                y += 1.0;
                            }
                        }
                    }
                }
                if alpha != self.supply_alpha {
                    self.supply_alpha = alpha;
                    supply_changed = true;
                }
            }
        }
        let mut dirty = self.fog_layer(b, t, now, supply_changed);
        // the objects layer every MinimapPeriodUpdateObjects
        let rebuilt = self.objects_at.is_none_or(|at| now - at >= self.period_objects || now < at);
        if rebuilt {
            self.objects_at = Some(now);
            if modern {
                dirty |= self.modern_marks(b, t);
            } else {
                self.objects_layer(data, b, t);
                let (mw, mh) = (m.width as f32 * m.cell_size, m.height as f32 * m.cell_size);
                self.ping_layer(data, t as f32 / mw.max(1e-3), t as f32 / mh.max(1e-3), t);
                dirty = true;
            }
        }
        // 0x4361B0: the flashing pixels toggle right after a rebuild and
        // whenever half of AVar MinimapPeriodUpdateObjects (slot 0x38) has
        // passed since the last toggle (0x432F60 restarts the timer)
        let half = (self.period_objects * 0.5).max(0.0);
        if rebuilt || self.flash_at.is_none_or(|at| now - at > half || now < at) {
            self.flash_at = Some(now);
            if modern {
                if !rebuilt && self.marks.iter().any(|m| m.flash.is_some()) {
                    self.flash_on = !self.flash_on;
                    super::modern::map_marks::paint(&mut self.objects, t, ground(m), &self.marks, self.flash_on);
                    self.marks_projection = Some((t, ground(m).to_array().map(f32::to_bits)));
                    dirty = true;
                }
            } else if !self.flashes.is_empty() {
                self.toggle_flash();
                dirty = true;
            }
        }
        if !dirty {
            return;
        }
        let Some(handle) = self.image.as_ref() else { return };
        let can_upload = images.get(handle).is_some_and(|i| i.texture_descriptor.usage.contains(TextureUsages::COPY_DST));
        let dst = if can_upload {
            images.get_mut_untracked(handle)
        } else {
            images.get_mut(handle).map(|a| a.into_inner())
        };
        let Some(img) = dst else { return };
        let Some(px) = img.data.as_mut() else { return };
        if px.len() != self.fogged.len() || self.objects.len() != px.len() {
            return;
        }
        // the objects over the layers below them
        composite(px, &self.fogged, &self.objects);
        self.upload_revision = self.upload_revision.wrapping_add(1);
    }

    /// The Modern objects layer, and the reports' places on it.
    fn modern_marks(&mut self, b: &Battle, t: usize) -> bool {
        use super::modern::map_marks::{Mark, Shape, marks, paint, same_picture};
        let mut next = marks(b, minimap_no_fog(b));
        self.pings.retain_mut(|(_, src, dst, left, at)| {
            if *left == 0 {
                return false;
            }
            *left -= 1;
            next.push(Mark { shape: Shape::Ping, at: *at, ink: [src[0], src[1], src[2]], selected: false, flash: Some([dst[0], dst[1], dst[2]]) });
            true
        });
        // Consecutive refreshes can see the same simulation snapshot. Always
        // advance pings and retain the latest flash colours on a cache hit.
        let map = ground(&b.world.map);
        let projection = (t, map.to_array().map(f32::to_bits));
        let reuse = self.marks_projection == Some(projection) && same_picture(&self.marks, self.flash_on, &next);
        self.marks = next;
        self.flash_on = false;
        if !reuse {
            paint(&mut self.objects, t, map, &self.marks, false);
            self.marks_projection = Some(projection);
        }
        !reuse
    }

    /// The fog layer over the terrain, with the supply border, into
    /// `fogged`; whether it changed.
    fn fog_layer(&mut self, b: &Battle, t: usize, now: f32, supply_changed: bool) -> bool {
        let due = now - self.fog_at >= self.period_fog || now < self.fog_at;
        let no_fog = minimap_no_fog(b);
        let view = b.view_kingdom().unwrap_or(crate::session::NO_KINGDOM);
        let changed = self.fog_revision != b.world.fog.revision || self.fog_local != Some(view) || self.fog_no_fog != no_fog;
        if !(due && changed) && self.fog_local.is_some() && !supply_changed {
            return false;
        }
        let full = supply_changed || self.fog_local != Some(view) || self.fog_no_fog != no_fog;
        self.fog_at = now;
        self.fog_revision = b.world.fog.revision;
        self.fog_local = Some(view);
        self.fog_no_fog = no_fog;
        let (fw, fh) = (b.world.fog.width.max(0) as usize, b.world.fog.height.max(0) as usize);
        if fw == 0 || fh == 0 || self.fogged.len() != self.base.len() {
            // A new battle can publish the terrain before its first fog grid.
            // The first usable grid must repaint even if it matches the old one.
            self.fog_local = None;
            return false;
        }
        let full = full || self.fog_grid != (fw, fh);
        if !full && no_fog {
            return false;
        }
        // Refresh the timer above even if another kingdom's revision did
        // not change any tiles for this viewer.
        fog::shade(&b.world, b.view_kingdom(), 1, &mut self.fog_scratch);
        if self.fog_scratch.len() != fw * fh {
            self.fog_local = None;
            return false;
        }
        if !full && self.fog_scratch == self.fog_tiles {
            return false;
        }
        self.fog_grid = (fw, fh);
        self.paint_fog(t, full);
        std::mem::swap(&mut self.fog_tiles, &mut self.fog_scratch);
        true
    }

    fn paint_fog(&mut self, t: usize, full: bool) {
        let (fw, fh) = self.fog_grid;
        let no_fog = self.fog_no_fog;
        let (shade, previous) = (&self.fog_scratch, &self.fog_tiles);
        let (base, alpha) = (&self.base, &self.supply_alpha);
        let green = self.supply_color.map(byte);
        let tone = |s: u8| {
            if no_fog || s == 0 {
                FOG_VISIBLE
            } else if s == 255 {
                FOG_UNEXPLORED
            } else {
                FOG_EXPLORED
            }
        };
        let axis = |p: usize, tiles: usize| {
            let f = p as f32 * tiles as f32 / t as f32;
            let i = (f as usize).min(tiles - 1);
            let j = if (i as f32) < tiles as f32 - 1.0 { i + 1 } else { i };
            (i, j, f - i as f32)
        };
        // Only the horizontal coordinates repeat for every row. Retain
        // the original multiply order, even for a uniformly visible map:
        // rounding before the byte truncation can change the final colour.
        let columns: Vec<_> = (0..t).map(|tx| axis(tx, fw)).collect();
        let paint = |(row, pixels): (usize, &mut [u8])| {
            let (y0, y1, wy) = axis(t - 1 - row, fh);
            let r0 = y0 * fw..(y0 + 1) * fw;
            let r1 = y1 * fw..(y1 + 1) * fw;
            let (top, bottom) = (&shade[r0.clone()], &shade[r1.clone()]);
            if !full && top == &previous[r0] && bottom == &previous[r1] {
                return;
            }
            let source = &base[row * t * 4..(row + 1) * t * 4];
            for (tx, ((dst, src), &(x0, x1, wx))) in pixels.chunks_exact_mut(4).zip(source.chunks_exact(4)).zip(&columns).enumerate() {
                let v = tone(top[x0]) * (1.0 - wx) * (1.0 - wy)
                    + tone(top[x1]) * wx * (1.0 - wy)
                    + tone(bottom[x0]) * (1.0 - wx) * wy
                    + tone(bottom[x1]) * wx * wy;
                let fog = byte(v);
                for c in 0..3 {
                    dst[c] = multiply(src[c], fog);
                }
                if let Some(&a) = alpha.get(row * t + tx) {
                    over(dst, &[green[0], green[1], green[2], a]);
                }
            }
        };
        if t >= 256 {
            self.fogged.par_chunks_exact_mut(t * 4).with_min_len(8).enumerate().for_each(paint);
        } else {
            self.fogged.chunks_exact_mut(t * 4).enumerate().for_each(paint);
        }
    }

    /// The icon's pixels (loaded once per path).
    fn icon(&mut self, data: &aa_ui::fs::DataRoot, path: &str) -> Option<&IconPixels> {
        if !self.icons.contains_key(path) {
            let found = data.find(path.trim_start_matches('/')).and_then(|p| image::open(&p).ok()).map(|img| {
                let img = img.to_rgba8();
                IconPixels { w: img.width() as i32, h: img.height() as i32, rgba: img.into_raw() }
            });
            if found.is_none() {
                warn!("minimap: icon {path} not found");
            }
            self.icons.insert(path.to_string(), found);
        }
        self.icons.get(path).and_then(|i| i.as_ref())
    }

    /// `0x435BC0`: the objects layer, drawn from scratch.
    fn objects_layer(&mut self, data: &aa_ui::fs::DataRoot, b: &Battle, t: usize) {
        let w = &b.world;
        let map = &w.map;
        let (mw, mh) = (map.width as f32 * map.cell_size, map.height as f32 * map.cell_size);
        // Temporarily take the reusable buffers while icon lookups borrow
        // self. Raster::idx writes directly in the image's top-first order.
        let mut pixels = std::mem::take(&mut self.objects);
        let mut priorities = std::mem::take(&mut self.priorities);
        let mut flashes = std::mem::take(&mut self.flashes);
        pixels.clear();
        pixels.resize(t * t * 4, 0);
        priorities.clear();
        priorities.resize(t * t, 0);
        flashes.clear();
        let mut r = Raster {
            t: t as i32,
            px: pixels.as_chunks_mut::<4>().0,
            prio: priorities,
            border: rgba(self.border),
            flash: None,
            flashes,
        };
        let (sx, sy) = (t as f32 / mw.max(1e-3), t as f32 / mh.max(1e-3));
        let mut selected = std::collections::HashSet::<u32>::new();
        for &unit in &b.selection {
            match unit {
                Unit::Org(o) => {
                    if let Some(org) = w.orgs.get(o as usize) {
                        selected.extend(org.members.iter().copied());
                    }
                }
                Unit::Actor(a) => {
                    selected.insert(a);
                }
            }
        }
        let local_team = w.kingdoms.iter().find(|k| k.id == b.local).map(|k| k.team);
        // 0x435BC0: MINIMAP_NO_FOG draws every object as if it were seen
        let no_fog = minimap_no_fog(b);
        // Radar sees individual soldiers. Keep just one representative of
        // each selected regiment, preserving the last visible member's ID.
        let mut marked = Vec::<(Unit, aa_play::ActorId)>::new();
        let mut objects: Vec<(aa_play::DefId, Vec3, f32, Option<u32>, bool, Option<aa_play::ActorId>)> = Vec::new();
        for a in w.actors.iter().filter(|a| a.alive && !a.removed) {
            // only radar things are on the minimap (Thing [Flags] radar:
            // actors yes; organizations, city blocks, banks, factories,
            // doodads, mines and crates no; a city centre yes)
            let d = w.data.def(a.def);
            if a.kingdom.is_none() || d.invisible || !d.radar {
                continue;
            }
            let sighting = if no_fog { Sighting::Visible } else { fog::sighting(w, a.id, b.view_kingdom()) };
            // the owner as the local kingdom saw it last
            let (pos, facing, owner) = match sighting {
                Sighting::Visible => (a.pos, a.facing, a.kingdom),
                Sighting::Remembered(m) => (m.pos, m.facing, m.kingdom),
                Sighting::Hidden => continue,
            };
            objects.push((a.def, pos, facing, owner, selected.contains(&a.id), Some(a.id)));
        }
        // ghosts of remembered actors already gone (none while everything
        // live is shown)
        if !no_fog {
            for (id, m) in fog::memories(w, b.view_kingdom()) {
                if w.actor(id).is_some_and(|a| a.alive) || !w.data.def(m.def).radar {
                    continue;
                }
                objects.push((m.def, m.pos, m.facing, m.kingdom, false, None));
            }
        }
        for (def_id, pos, facing, owner, is_selected, id) in objects {
            let def = w.data.def(def_id);
            // actor flags bit 29: a structure that does not move
            let mobile = def.speed_max > 0.0 || matches!(def.class, Some(DefClass::Member) | Some(DefClass::Truck));
            let kingdom = owner.and_then(|k| w.kingdoms.iter().find(|x| x.id == k));
            let relation = match kingdom {
                Some(k) if k.id == b.local => Relation::Own,
                Some(k) if k.independent => Relation::Other,
                Some(k) if Some(k.team) == local_team => Relation::Allied,
                Some(_) => Relation::Enemy,
                None => Relation::Other,
            };
            let selected = relation == Relation::Own && is_selected;
            let icon = def.minimap_icon.as_deref();
            // 0x433B50: the relation colour; an object of no relation is
            // drawn only by its icon
            // 0x433B50 with no view kingdom: the neutral colour, replaced by
            // the owner's kingdom colour (GKingdom+0x1E8); every object is
            // drawn ([O] 12-ingame-3s.png: the kingdoms' colours)
            let view_colour = kingdom.filter(|_| b.view_kingdom().is_none()).map(|k| k.color.map(|v| v as f32 / 255.0));
            let color = match relation {
                _ if view_colour.is_some() => view_colour.unwrap_or_default(),
                Relation::Own if selected => self.owned_selected,
                Relation::Own if mobile => self.owned_mobile,
                Relation::Own => self.owned_static,
                Relation::Allied if mobile => self.allied_mobile,
                Relation::Allied => self.allied_static,
                Relation::Enemy if mobile => self.enemy_mobile,
                Relation::Enemy => self.enemy_static,
                Relation::Other if mobile => self.neutral_mobile,
                Relation::Other => self.neutral_static,
            };
            if relation == Relation::Other && icon.is_none() && b.view_kingdom().is_some() {
                continue;
            }
            // 0x433E40: the priority (byte arithmetic)
            let mut p = if icon.is_some() { self.mul_icon } else { RADAR_FACTOR };
            match relation {
                Relation::Enemy => p = p.wrapping_mul(self.mul_enemy),
                Relation::Own => {
                    p = p.wrapping_mul(self.mul_owned);
                    if selected {
                        p = p.wrapping_mul(self.mul_selected);
                        if let Some(id) = id {
                            let unit = w.actors[id as usize].org.map(Unit::Org).unwrap_or(Unit::Actor(id));
                            if let Some((_, representative)) = marked.iter_mut().find(|(u, _)| *u == unit) {
                                *representative = id;
                            } else {
                                marked.push((unit, id));
                            }
                        }
                    }
                }
                Relation::Allied => p = p.wrapping_mul(self.mul_friendly),
                Relation::Other => {}
            }
            if !mobile {
                p = p.wrapping_mul(self.mul_static);
            }
            let c = rgba(color);
            let at = pos.truncate();
            // 0x434390: an own live object flashes
            r.flash = id.filter(|_| relation == Relation::Own).and_then(|a| flash_of(w, a, self.under_siege, self.requires_supply)).map(rgba);
            // 0x434D70
            if let Some(px) = icon.and_then(|i| self.icon(data, i)) {
                blit(&mut r, px, at, sx, c, p);
                continue;
            }
            let shape = Shape::of(def);
            if mobile && shape.radius() < self.min_icon_radius {
                // the point at the truncated position
                let x0 = ((at.x.trunc()) * sx) as i32;
                let y0 = ((at.y.trunc()) * sy) as i32;
                point(&mut r, x0, y0, self.point_size, c, p);
            } else {
                footprint(&mut r, &shape, at, Vec2::new(facing.cos(), facing.sin()), sx, sy, c, p);
            }
        }
        // Each marked unit's rally point (static) or its current order's
        // target (mobile), over everything (priority 0xFF, colour
        // 0xFFFEFFFF: the icon's own colours)
        r.flash = None;
        for (_, id) in marked {
            let a = &w.actors[id as usize];
            let def = w.data.def(a.def);
            let mobile = def.speed_max > 0.0 || matches!(def.class, Some(DefClass::Member) | Some(DefClass::Truck));
            let (icon, at) = if !mobile {
                (self.rally_icon.clone(), aa_play::player_orders::rally_point(w, id))
            } else {
                let order = match a.org.and_then(|o| w.orgs.get(o as usize)) {
                    Some(g) => g.order.clone(),
                    None => a.order.clone(),
                };
                let at = match order {
                    Order::Move { to, .. } => Some(to),
                    Order::Deploy { at, .. } => Some(at),
                    Order::Attack { target } => w.actor(target).filter(|t| t.alive).map(|t| t.pos.truncate()),
                    Order::Idle => None,
                };
                (self.waypoint_icon.clone(), at)
            };
            if let Some(at) = at {
                if let Some(px) = self.icon(data, &icon) {
                    blit(&mut r, px, at, sx, [0xFE, 0xFF, 0xFF, 0xFF], 0xFF);
                }
            }
        }
        // 0x433FC0: a new flash list, its state back to the drawn colours
        self.flashes = r.flashes;
        self.priorities = r.prio;
        self.objects = pixels;
        self.flash_on = false;
    }

    /// Simulation-paced minimap clock (seconds): tracks battle time during
    /// play and fast replays so `period_objects`/`period_fog`/`period_supply`
    /// stay aligned with simulation ticks, while continuing to advance by
    /// wall-clock time while paused so flashing icons keep blinking.
    fn battle_now(&mut self, b: &Battle) -> f32 {
        let _ = self.clock.get_or_insert_with(std::time::Instant::now);
        if b.paused {
            let start = *self.paused_at.get_or_insert_with(std::time::Instant::now);
            b.world.time + self.paused_offset + start.elapsed().as_secs_f32()
        } else {
            if let Some(start) = self.paused_at.take() {
                self.paused_offset += start.elapsed().as_secs_f32();
            }
            b.world.time + crate::session::tick_fraction(b) * aa_play::DT + self.paused_offset
        }
    }

    /// A game event's minimap ping (FXC_CreateRFX: `radar_icon`,
    /// `src_color`, `dst_color`, `blink_count` at the event's ground point).
    pub fn ping(&mut self, p: &super::game_events::Ping) {
        self.pings.push((p.icon.clone(), rgba(p.src), rgba(p.dst), p.blinks, p.at));
    }

    /// `0x434AD0` after an objects refresh: a ping with no refresh left
    /// goes; every other one counts one down and adds its icon's pixels
    /// (alpha above 0x7F) to the flash list, the source colour times the
    /// pixel and the destination colour times the pixel, centred on its
    /// point.
    fn ping_layer(&mut self, data: &aa_ui::fs::DataRoot, sx: f32, sy: f32, t: usize) {
        let pings = std::mem::take(&mut self.pings);
        let mut flashes = std::mem::take(&mut self.flashes);
        let mut kept = Vec::new();
        for (icon, src, dst, left, at) in pings {
            if left == 0 {
                continue;
            }
            let (cx, cy) = ((at.x * sx) as i32, (at.y * sy) as i32);
            if let Some(px) = self.icon(data, &icon) {
                let (w, h, rgba) = (px.w, px.h, &px.rgba);
                for row in 0..h {
                    for col in 0..w {
                        let k = ((row * w + col) * 4) as usize;
                        let s = &rgba[k..k + 4];
                        if s[3] <= 0x7F {
                            continue;
                        }
                        let (x, y) = (cx - w / 2 + col, cy - h / 2 + row);
                        if x < 0 || y < 0 || x >= t as i32 || y >= t as i32 {
                            continue;
                        }
                        let i = ((t - 1 - y as usize) * t + x as usize) * 4;
                        let a = [multiply(src[0], s[0]), multiply(src[1], s[1]), multiply(src[2], s[2]), 0xFF];
                        let b = [multiply(dst[0], s[0]), multiply(dst[1], s[1]), multiply(dst[2], s[2]), 0xFF];
                        flashes.push((i, a, b));
                    }
                }
            }
            kept.push((icon, src, dst, left - 1, at));
        }
        self.pings = kept;
        self.flashes = flashes;
    }

    /// `0x432F60`: every flashing pixel in its drawn colour or (next time)
    /// its flash colour, alternately.
    fn toggle_flash(&mut self) {
        // Native inserts at the head. Reverse traversal keeps that order,
        // including repeated writes to a single object or ping pixel.
        for &(i, a, f) in self.flashes.iter().rev() {
            if let Some(px) = self.objects.get_mut(i..i + 4) {
                px.copy_from_slice(if self.flash_on { &f } else { &a });
            }
        }
        self.flash_on = !self.flash_on;
    }
}

/// The map's size on the ground.
fn ground(m: &aa_play::map::GameMap) -> Vec2 {
    Vec2::new(m.width as f32, m.height as f32) * m.cell_size
}

/// Why an own object calls for attention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    UnderAttack,
    OutOfSupply,
}

/// `0x434390` for an own object (`+0x134(local)`, `+0xB4`): the flash
/// colour while it is mind_engaged (actor state 4, its organization's for
/// a member) or under_siege (state 20; an enemy targets it) (`0x433F50`):
/// minimap.tgi `color_under_siege`; else while it is out_of_supply (state
/// 19) and its EconomyData supply_required (ActorData +0x348) holds
/// (`0x433F90`): `color_requires_supply`.
fn flash_of(w: &aa_play::World, a: aa_play::ActorId, siege: [f32; 3], supply: [f32; 3]) -> Option<[f32; 3]> {
    trouble(w, a).map(|t| if t == Trouble::UnderAttack { siege } else { supply })
}

pub fn trouble(w: &aa_play::World, a: aa_play::ActorId) -> Option<Trouble> {
    let actor = w.actor(a).filter(|x| x.alive && !x.removed)?;
    let engaged = match actor.org.and_then(|o| w.combat.org(o)) {
        Some(o) => !o.exhausted && o.engaging(),
        None => actor.combat.target.is_some(),
    };
    if engaged || aa_play::player_orders::under_siege(w, a) {
        return Some(Trouble::UnderAttack);
    }
    (w.books.out_of_supply(a) && w.data.def(actor.def).supply_required).then_some(Trouble::OutOfSupply)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Relation {
    Own,
    Allied,
    Enemy,
    Other,
}

/// The blocking shape (`0x46D8E0` circle, `0x46E0E0` square / rect: half
/// extents and the bounding radius).
enum Shape {
    Point,
    Circle(f32),
    Box(f32, f32),
}

impl Shape {
    fn of(def: &aa_play::Def) -> Shape {
        match (def.blocking_shape.as_deref(), def.blocking_size) {
            (Some(kind), Some(s)) if kind.eq_ignore_ascii_case("CIRCLE") => Shape::Circle(s[0]),
            (Some(kind), Some(s)) if kind.eq_ignore_ascii_case("SQUARE") || kind.eq_ignore_ascii_case("RECT") => Shape::Box(s[0] * 0.5, s[1] * 0.5),
            _ => Shape::Point,
        }
    }

    /// Shape +4.
    fn radius(&self) -> f32 {
        match *self {
            Shape::Point => 0.0,
            Shape::Circle(r) => r,
            Shape::Box(hx, hy) => (hx * hx + hy * hy).sqrt(),
        }
    }

    /// The half extents the outline uses (a circle: its radius both ways).
    fn half(&self) -> (f32, f32) {
        match *self {
            Shape::Point => (0.0, 0.0),
            Shape::Circle(r) => (r, r),
            Shape::Box(hx, hy) => (hx, hy),
        }
    }
}

/// The objects layer of one refresh: colour and priority per target pixel.
/// Callers pass world y up. Storage has the image's top row first.
struct Raster<'a> {
    t: i32,
    px: &'a mut [[u8; 4]],
    prio: Vec<u8>,
    border: [u8; 4],
    /// The flash colour of the object being drawn (`0x434390`), if any.
    flash: Option<[u8; 4]>,
    /// Flashing pixels (`0x434930` / `0x434140`) in draw order: image
    /// byte offset, the drawn colour, the flash colour.
    flashes: Vec<(usize, [u8; 4], [u8; 4])>,
}

impl Raster<'_> {
    fn idx(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && x < self.t && y < self.t).then(|| ((self.t - 1 - y) * self.t + x) as usize)
    }

    /// An object pixel: it replaces only a lower priority. A flashing
    /// object's written pixel joins the flash list with the flash colour.
    fn put(&mut self, x: i32, y: i32, c: [u8; 4], p: u8) {
        if let Some(i) = self.idx(x, y) {
            if self.prio[i] < p {
                self.px[i] = c;
                self.prio[i] = p;
                if let Some(f) = self.flash {
                    self.flashes.push((i * 4, c, f));
                }
            }
        }
    }

    /// `0x432C30`: the border colour next to (x, y) where that pixel is not
    /// the fill colour and holds a lower priority than `p` (the border does
    /// not take the priority).
    fn edge(&mut self, x: i32, y: i32, dx: i32, dy: i32, fill: [u8; 4], p: u8) {
        if let Some(i) = self.idx(x + dx, y + dy) {
            if self.px[i] != fill && self.prio[i] < p {
                self.px[i] = self.border;
            }
        }
    }
}

/// `0x434D70` icon: the icon's opaque pixels centred on the object
/// (column x - w/2 .. along world x, row y - h/2 .. along world y; both
/// from the x scale), each the icon colour times `c` / 256, solid white
/// for a white `c`.
fn blit(r: &mut Raster<'_>, icon: &IconPixels, at: Vec2, s: f32, c: [u8; 4], p: u8) {
    let (cx, cy) = ((at.x * s) as i32, (at.y * s) as i32);
    let white = c[0] == 0xFF && c[1] == 0xFF && c[2] == 0xFF;
    for row in 0..icon.h {
        let y = row - (icon.h >> 1) + cy;
        for col in 0..icon.w {
            let x = cx - (icon.w >> 1) + col;
            let Some(i) = r.idx(x, y) else { continue };
            let k = ((row * icon.w + col) * 4) as usize;
            let src = &icon.rgba[k..k + 4];
            if r.prio[i] >= p || src[3] == 0 {
                continue;
            }
            r.px[i] = if white { [0xFF, 0xFF, 0xFF, 0xFF] } else { [multiply(src[0], c[0]), multiply(src[1], c[1]), multiply(src[2], c[2]), 0xFF] };
            r.prio[i] = p;
            // the flash colour times the icon pixel (no white case)
            if let Some(f) = r.flash {
                let drawn = r.px[i];
                r.flashes.push((i * 4, drawn, [multiply(src[0], f[0]), multiply(src[1], f[1]), multiply(src[2], f[2]), 0xFF]));
            }
        }
    }
}

/// `0x434D70` point: an `n` pixel square (from x - n/2) with a border ring.
fn point(r: &mut Raster<'_>, x0: i32, y0: i32, n: i32, c: [u8; 4], p: u8) {
    let half = n >> 1;
    let t = r.t;
    for row in 0..n {
        let y = row - half + y0;
        if y < 0 || y >= t {
            continue;
        }
        for col in 0..n {
            let x = col - half + x0;
            if x < 0 || x >= t {
                continue;
            }
            r.put(x, y, c, p);
            let (first_col, last_col) = (col == 0 && x > 0, col == n - 1 && x < t - 1);
            if row == 0 && y > 0 {
                if first_col {
                    r.edge(x, y, -1, -1, c, p);
                }
                r.edge(x, y, 0, -1, c, p);
                if last_col {
                    r.edge(x, y, 1, -1, c, p);
                }
            }
            if first_col {
                r.edge(x, y, -1, 0, c, p);
            }
            if last_col {
                r.edge(x, y, 1, 0, c, p);
            }
            if row == n - 1 && y < t - 1 {
                if first_col {
                    r.edge(x, y, -1, 1, c, p);
                }
                r.edge(x, y, 0, 1, c, p);
                if last_col {
                    r.edge(x, y, 1, 1, c, p);
                }
            }
        }
    }
}

/// `0x42F330`: where segment p0-p1 crosses segment q0-q1 (both ends
/// included).
fn cross(p0: Vec2, p1: Vec2, q0: Vec2, q1: Vec2) -> Option<Vec2> {
    let d = p1 - p0;
    let e = q1 - q0;
    let den = d.x * e.y - e.x * d.y;
    if den == 0.0 {
        return None;
    }
    let s = ((p0.y - q0.y) * e.x - (p0.x - q0.x) * e.y) * (1.0 / den);
    let u = ((p0.y - q0.y) * d.x - (p0.x - q0.x) * d.y) * (1.0 / den);
    ((0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&u)).then(|| p0 + d * s)
}

/// `0x434D70` outline: the shape's box turned by the facing, filled row by
/// row inside the shape's bounds (`0x46E540`), with a one pixel border.
#[allow(clippy::too_many_arguments)]
fn footprint(r: &mut Raster<'_>, shape: &Shape, at: Vec2, dir: Vec2, sx: f32, sy: f32, c: [u8; 4], p: u8) {
    let (hx, hy) = shape.half();
    // bounds (world units)
    let (lo, hi) = match shape {
        Shape::Point => (at, at),
        Shape::Circle(rad) => (at - Vec2::splat(*rad), at + Vec2::splat(*rad)),
        Shape::Box(..) => {
            let a = Vec2::new(dir.y * hx, -dir.x * hx);
            let b = Vec2::new(dir.x * hy, dir.y * hy);
            let cs = [at - a - b, at - a + b, at + a + b, at + a - b];
            (cs.iter().copied().reduce(Vec2::min).unwrap(), cs.iter().copied().reduce(Vec2::max).unwrap())
        }
    };
    let (x_lo, x_hi) = (lo.x * sx - 1.0, hi.x * sx + 1.0);
    let (mut y, y_hi) = (lo.y * sy, hi.y * sy);
    let height = y_hi - y;
    if height < 1.0 {
        y += height * 0.5;
    }
    // the corners in target pixels
    let (cx, cy) = (at.x * sx, at.y * sy);
    let (px, py) = (hx * sx, hy * sy);
    let a = Vec2::new(dir.y * px, -dir.x * px);
    let b = Vec2::new(dir.x * py, dir.y * py);
    let c0 = Vec2::new(cx, cy);
    let corners = [c0 - a - b, c0 - a + b, c0 + a + b, c0 + a - b];
    let t = r.t;
    while y <= y_hi {
        // rows and columns truncate toward zero (ftol)
        let row = y as i32;
        if row < 0 {
            y += 1.0;
            continue;
        }
        if row >= t {
            return;
        }
        let (mut from, mut to, mut hits) = (f32::MAX, f32::MIN, 0);
        for i in 0..4 {
            if let Some(q) = cross(Vec2::new(x_lo, y), Vec2::new(x_hi, y), corners[i], corners[(i + 1) % 4]) {
                from = from.min(q.x);
                to = to.max(q.x);
                hits += 1;
            }
        }
        if hits >= 2 {
            let mut x = from;
            while x <= to {
                let col = x as i32;
                if col >= 0 {
                    if col >= t {
                        break;
                    }
                    let q = p.wrapping_sub(1);
                    if x == from && col > 0 {
                        if row > 0 {
                            r.edge(col, row, -1, -1, c, q);
                        }
                        r.edge(col, row, -1, 0, c, q);
                        if row < t - 1 {
                            r.edge(col, row, -1, 1, c, q);
                        }
                    }
                    if row > 0 {
                        r.edge(col, row, 0, -1, c, q);
                    }
                    r.put(col, row, c, p);
                    if row < t - 1 {
                        r.edge(col, row, 0, 1, c, q);
                    }
                    if to <= x + 1.0 && col < t - 1 {
                        if row > 0 {
                            r.edge(col, row, 1, -1, c, q);
                        }
                        r.edge(col, row, 1, 0, c, q);
                        if row < t - 1 {
                            r.edge(col, row, 1, 1, c, q);
                        }
                    }
                }
                x += 1.0;
            }
        }
        y += 1.0;
    }
}

/// The local kingdom's enchantments carry MINIMAP_NO_FOG (Radar Scan;
/// `0x4CF110` flags bit 8).
fn minimap_no_fog(b: &Battle) -> bool {
    b.view_kingdom().is_some_and(|k| aa_play::special_ops::kingdom_has_flag(&b.world, k, "MINIMAP_NO_FOG"))
}

/// The GameMiniMap widget's layer size in pixels (`minimap_size`, 172; the
/// layers are drawn at the widget size, not at the 256 texture size).
pub fn target_pixels(ui: &aa_ui::ui::Ui) -> u32 {
    let size = match ui.widget("Root/Game/ControlPanel/GameMiniMap").and_then(|w| w.control.as_deref()) {
        Some(aa_ui::controls::Control::MiniMap(m)) => m.size,
        _ => aa_ui::minimap::MiniMap::default().size,
    };
    size.0.max(size.1).max(1) as u32
}

/// The minimap's textured quad and camera outline use D3D9's integer
/// screen pixel centres. The overlay samples at (x + 0.5, y + 0.5).
/// Apply this only to drawing, keeping the widget's input coordinates.
fn render_quad(m: &aa_ui::minimap::MiniMap, rect: aa_ui::layout::Rect) -> [(f32, f32); 3] {
    aa_ui::minimap::quad(m, rect).map(|(x, y)| (x + 0.5, y + 0.5))
}

/// 0x5E9490 draws only the part of each camera edge inside the minimap.
/// Clip in unit-square coordinates before the map-to-diamond transform.
/// Clamping endpoints individually would draw false lines along the rim
/// when both ends are outside.
fn clip_edge(a: Vec2, b: Vec2) -> Option<(Vec2, Vec2)> {
    let d = b - a;
    if !a.is_finite() || !d.is_finite() || d == Vec2::ZERO {
        return None;
    }
    let (mut start, mut end) = (0.0f32, 1.0f32);
    for (p, step) in [(a.x, d.x), (a.y, d.y)] {
        if step == 0.0 {
            if !(0.0..=1.0).contains(&p) {
                return None;
            }
            continue;
        }
        let (lo, hi) = (-p / step, (1.0 - p) / step);
        start = start.max(lo.min(hi));
        end = end.min(lo.max(hi));
        if start >= end {
            return None;
        }
    }
    Some((a + d * start, a + d * end))
}

/// The minimap content for this frame. `view` is the camera's view on the
/// ground (native points of the window corners, clockwise from top left).
pub fn draw(ui: &aa_ui::ui::Ui, art: &mut MinimapArt, b: &Battle, rect: aa_ui::layout::Rect, view: Option<[Vec2; 4]>) -> Option<MinimapDraw> {
    let w = ui.widget("Root/Game/ControlPanel/GameMiniMap")?;
    let m = match w.control.as_deref() {
        Some(aa_ui::controls::Control::MiniMap(m)) => m.clone(),
        _ => aa_ui::minimap::MiniMap::default(),
    };
    let quad = render_quad(&m, rect);
    let map = &b.world.map;
    let (mw, mh) = (map.width as f32 * map.cell_size, map.height as f32 * map.cell_size);
    if mw <= 0.0 || mh <= 0.0 {
        return None;
    }
    let pt = |p: Vec2| aa_ui::minimap::point(&quad, p.x, p.y);
    let mut lines = Vec::with_capacity(4);
    if let Some(v) = view {
        let c = [art.white[0], art.white[1], art.white[2], 1.0];
        let v = v.map(|p| p / Vec2::new(mw, mh));
        for i in 0..4 {
            if let Some((a, e)) = clip_edge(v[i], v[(i + 1) % 4]) {
                lines.push((pt(a), pt(e), c));
            }
        }
    }
    Some(MinimapDraw { quad, lines, has_terrain: art.image.is_some() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composite_endpoints_and_translucent_edges_match_byte_blending() {
        let mut terrain = Vec::new();
        let mut objects = Vec::new();
        for alpha in 0..=255u8 {
            for value in 0..=255u8 {
                terrain.extend_from_slice(&[value, 255 - value, 0, 255]);
                objects.extend_from_slice(&[255 - value, value, 255, alpha]);
            }
        }
        let mut actual = vec![0; terrain.len()];
        composite(&mut actual, &terrain, &objects);
        for (dst, src) in terrain.chunks_exact_mut(4).zip(objects.chunks_exact(4)) {
            over(dst, src);
        }
        assert!(actual == terrain);
    }

    #[test]
    fn modern_reuse_advances_pings_and_invalidates_on_resize_or_flash() {
        let b = crate::ui::zone_border::supply_fixture();
        let mut art = MinimapArt::default();
        art.pings.push((String::new(), [255, 25, 0, 255], [1, 2, 255, 255], 4, Vec2::splat(10.0)));
        assert!(art.modern_marks(&b, 96));
        let first = art.objects.clone();
        assert!(first.iter().any(|v| *v != 0));
        assert!(!art.modern_marks(&b, 96));
        assert_eq!(art.objects, first);
        assert_eq!(art.pings[0].3, 2);
        assert!(art.modern_marks(&b, 127));
        assert_eq!(art.objects.len(), 127 * 127 * 4);
        let before_toggle = art.objects.clone();
        art.flash_on = true;
        crate::ui::modern::map_marks::paint(&mut art.objects, 127, ground(&b.world.map), &art.marks, true);
        assert!(art.objects != before_toggle);
        assert!(art.modern_marks(&b, 127));
        assert!(art.objects == before_toggle);
        assert!(art.modern_marks(&b, 127));
        assert!(art.pings.is_empty());
        assert!(art.objects.iter().all(|v| *v == 0));
    }

    #[test]
    fn legacy_image_rows_and_overlapping_flash_writes_match_native_head_order() {
        let mut art = MinimapArt { objects: vec![0; 5 * 5 * 4], ..Default::default() };
        let mut raster = Raster {
            t: 5,
            px: art.objects.as_chunks_mut::<4>().0,
            prio: vec![0; 25],
            border: [33; 4],
            flash: Some([90, 8, 200, 255]),
            flashes: Vec::new(),
        };
        let ink = [10, 20, 30, 255];
        raster.put(1, 0, ink, 1);
        raster.put(1, 0, [100; 4], 1); // equal priority loses
        raster.flash = Some([0, 70, 80, 255]);
        let icon = IconPixels { w: 1, h: 1, rgba: vec![255; 4] };
        for at in [Vec2::new(1.0, 0.0), Vec2::new(3.0, 4.0)] {
            blit(&mut raster, &icon, at, 1.0, [255; 4], 2);
        }
        let low = (4 * 5 + 1) * 4;
        let high = 3 * 4;
        art.flashes = raster.flashes;
        assert_eq!(art.flashes.iter().map(|x| x.0).collect::<Vec<_>>(), [low, low, high]);
        let mut expected = vec![0u8; 5 * 5 * 4];
        expected[low..low + 4].fill(255);
        expected[high..high + 4].fill(255);
        assert_eq!(art.objects, expected);
        // A ping arrives last. Both toggle passes must replay it first.
        art.icons.insert("ping".into(), Some(icon));
        art.pings.push(("ping".into(), [140; 4], [150; 4], 1, Vec2::new(1.0, 0.0)));
        art.ping_layer(&aa_ui::fs::DataRoot::new("."), 1.0, 1.0, 5);
        assert_eq!(art.flashes.len(), 4);
        art.toggle_flash();
        expected[low..low + 4].copy_from_slice(&ink);
        assert_eq!(art.objects, expected);
        art.toggle_flash();
        expected[low..low + 4].copy_from_slice(&[90, 8, 200, 255]);
        expected[high..high + 4].copy_from_slice(&[0, 69, 79, 255]);
        assert_eq!(art.objects, expected);
    }

    #[test]
    fn unchanged_fog_rows_and_parallel_layers_match_full_composition_byte_for_byte() {
        for t in [19usize, 172, 273] {
            let (fw, fh) = (37usize, 29usize);
            let mut art = MinimapArt {
                base: (0..t * t * 4).map(|i| (i * 37) as u8).collect(),
                fog_grid: (fw, fh),
                fog_scratch: (0..fw * fh).map(|i| [0, 1, 255][i % 3]).collect(),
                supply_alpha: (0..t * t).map(|i| [0, 0, 127, 255][i % 4]).collect(),
                supply_color: [0.3, 1.0, 0.15],
                ..Default::default()
            };
            art.fogged = art.base.clone();
            let objects: Vec<_> = (0..t * t * 4).map(|i| if i % 13 < 5 { 0 } else { (i * 17) as u8 }).collect();
            for pass in 0..4 {
                if pass == 1 {
                    art.fog_tiles.clone_from(&art.fog_scratch);
                    assert_eq!(art.fog_tiles[10 * fw + 7], 255);
                    art.fog_scratch[10 * fw + 7] = 0;
                }
                art.fog_no_fog = pass == 2;
                art.paint_fog(t, pass != 1);
                let green = art.supply_color.map(byte);
                let mut expected = art.base.clone();
                for ty in 0..t {
                    for tx in 0..t {
                        let axis = |p: usize, n: usize| {
                            let f = p as f32 * n as f32 / t as f32;
                            let i = (f as usize).min(n - 1);
                            (i, (i + 1).min(n - 1), f - i as f32)
                        };
                        let (x0, x1, wx) = axis(tx, fw);
                        let (y0, y1, wy) = axis(ty, fh);
                        let tone = |x, y| match art.fog_scratch[y * fw + x] {
                            _ if art.fog_no_fog => FOG_VISIBLE,
                            0 => FOG_VISIBLE,
                            255 => FOG_UNEXPLORED,
                            _ => FOG_EXPLORED,
                        };
                        let v = tone(x0, y0) * (1.0 - wx) * (1.0 - wy) + tone(x1, y0) * wx * (1.0 - wy)
                            + tone(x0, y1) * (1.0 - wx) * wy + tone(x1, y1) * wx * wy;
                        let i = ((t - 1 - ty) * t + tx) * 4;
                        for c in 0..3 {
                            expected[i + c] = multiply(art.base[i + c], byte(v));
                        }
                        over(&mut expected[i..i + 4], &[green[0], green[1], green[2], art.supply_alpha[i / 4]]);
                    }
                }
                assert!(expected == art.fogged, "fog t={t} pass={pass}");
                let mut actual = vec![0; expected.len()];
                composite(&mut actual, &art.fogged, &objects);
                for (dst, src) in expected.chunks_exact_mut(4).zip(objects.chunks_exact(4)) {
                    over(dst, src);
                }
                assert!(expected == actual, "objects t={t} pass={pass}");
            }
        }
    }

    #[test]
    fn friendly_supply_on_minimap_switches_sides_immediately_while_paused() {
        let mut b = crate::ui::zone_border::supply_fixture();
        b.paused = true;
        let data = aa_ui::fs::DataRoot::new(".");
        let mut images = Assets::<Image>::default();
        let mut art = MinimapArt {
            colors: Some(HashMap::new()),
            period_supply: 60., period_fog: 60., period_objects: 60.,
            supply_color: [0., 1., 0.],
            ..Default::default()
        };
        // Two pixels per tile. Sample the middle of each left border.
        let border = |x: usize, y: usize| (19 - (y * 2 + 1)) * 20 + x * 2;
        let ally = border(4, 3);
        let other = border(7, 1);
        art.terrain(&data, &b, &mut images, 20, true, false);
        assert_eq!((art.supply_alpha[ally], art.supply_alpha[other]), (255, 0));
        b.observe();
        b.set_view_kingdom(Some(2));
        art.terrain(&data, &b, &mut images, 20, true, false);
        assert_eq!((art.supply_alpha[ally], art.supply_alpha[other]), (0, 255));
        art.terrain(&data, &b, &mut images, 20, false, false);
        assert!(art.supply_alpha.iter().all(|&a| a == 0));
        b.set_view_kingdom(None);
        art.terrain(&data, &b, &mut images, 20, true, false);
        assert!(art.supply_alpha.iter().all(|&a| a == 0));
    }

    #[test]
    fn minimap_palette_matches_per_pixel_lookup_for_odd_scales_and_missing_cells() {
        let map = aa_play::map::GameMap {
            width: 3, height: 2,
            variations: vec!["Grass".into(), "STONE".into(), "unknown".into()],
            cell_variation: vec![0, 1, 0, 1, 2, 99],
            ..Default::default()
        };
        let colors = HashMap::from([("grass".into(), [0.25, 1.0, 0.2]), ("stone".into(), [0.9, 0.8, 0.7])]);
        let cell_color = |x: usize, y: usize| {
            map.variations
                .get(map.cell_variation[y * 3 + x] as usize)
                .and_then(|v| colors.get(&v.to_ascii_lowercase()))
                .copied()
                .unwrap_or([0.5; 3])
        };
        for size in [1, 2, 3, 5, 172] {
            let mut expected = vec![0; size * size * 4];
            let inv_t = 1.0f32 / size as f32;
            for ty in 0..size {
                let fy = ty as f32 * inv_t * 2.0;
                let y0 = (fy.floor() as usize).min(1);
                let y1 = if (y0 as f32) < 1.0 { ((fy + 0.5).floor() as usize).min(1) } else { y0 };
                let wy = fy - y0 as f32;
                for tx in 0..size {
                    let fx = tx as f32 * inv_t * 3.0;
                    let x0 = (fx.floor() as usize).min(2);
                    let x1 = if (x0 as f32) < 2.0 { ((fx + 0.5).floor() as usize).min(2) } else { x0 };
                    let wx = fx - x0 as f32;
                    let (c00, c10, c01, c11) = (cell_color(x0, y0), cell_color(x1, y0), cell_color(x0, y1), cell_color(x1, y1));
                    let color = std::array::from_fn(|k| {
                        let top = c00[k] + (c10[k] - c00[k]) * wx;
                        let bot = c01[k] + (c11[k] - c01[k]) * wx;
                        top + (bot - top) * wy
                    });
                    let i = ((size - 1 - ty) * size + tx) * 4;
                    expected[i..i + 4].copy_from_slice(&rgba(color));
                }
            }
            assert_eq!(terrain_pixels(&map, &colors, size), expected);
        }
    }

    #[test]
    fn terrain_and_icon_channels_follow_the_byte_compositor() {
        let terrain = |color: [f32; 3], fog| {
            let [r, g, b] = color.map(|v| multiply(byte(v), byte(fog)));
            let mut pixel = [r, g, b, 255];
            over(&mut pixel, &[0, 255, 0, 0]);
            over(&mut pixel, &[0; 4]);
            pixel
        };
        // Original temperate_grass01 and temperate_forestdeciduous01.
        assert_eq!(terrain([0.451, 0.604, 0.294], FOG_VISIBLE), [112, 151, 71, 255]);
        assert_eq!(terrain([0.451, 0.604, 0.294], FOG_EXPLORED), [77, 105, 49, 255]);
        assert_eq!(terrain([0.259, 0.384, 0.169], FOG_EXPLORED), [43, 65, 27, 255]);
        assert_eq!(terrain([1.; 3], FOG_UNEXPLORED), [0, 0, 0, 255]);
        let mut dst = [100, 128, 200, 255];
        over(&mut dst, &[0, 255, 0, 127]);
        assert_eq!(dst, [50, 190, 100, 255]);
        let allied = [0.106, 0.192, 0.510].map(|v| multiply(183, byte(v)));
        over(&mut dst, &[allied[0], allied[1], allied[2], 255]);
        assert_eq!(dst, [18, 33, 91, 255]);
    }

    #[test]
    fn city_flags_and_hq_sample_the_same_texels_as_the_widget() {
        let m = aa_ui::minimap::MiniMap { orientation: aa_ui::minimap::normalize(1., -1.), ..default() };
        let rect = aa_ui::layout::Rect::new(112.5, 777.65625, 487.5, 1058.90625);
        let quad = render_quad(&m, rect);
        let texel = |x: f32, y: f32| {
            let (u, v) = aa_ui::minimap::inverse(&quad, (x + 0.5, y + 0.5));
            ((u * m.size.0 as f32) as i32, (v * m.size.1 as f32) as i32)
        };
        // Ground coordinates in the 1920x1080 Berlin frame.
        assert_eq!(texel(300., 918.), (85, 86));
        assert_eq!(texel(328., 847.), (59, 146));
        assert_eq!(texel(226., 907.), (33, 47));
        assert_eq!(texel(231., 908.), (37, 50));
    }

    #[test]
    fn camera_edges_intersect_the_diamond_without_false_perimeter_lines() {
        let edge = |a, b| clip_edge(Vec2::new(a, 0.25), Vec2::new(b, 0.25));
        let left = Vec2::new(0., 0.25);
        let right = Vec2::new(1., 0.25);
        assert_eq!(edge(-1., 3.), Some((left, right)));
        assert_eq!(edge(3., -1.), Some((right, left)));
        assert_eq!(edge(-1., 0.5), Some((left, Vec2::new(0.5, 0.25))));
        assert_eq!(edge(-1., -0.5), None);
        assert_eq!(clip_edge(Vec2::new(-1., -1.), Vec2::new(-1., 2.)), None);
        assert_eq!(clip_edge(Vec2::new(0., 0.), Vec2::new(1., 1.)), Some((Vec2::ZERO, Vec2::ONE)));
    }
}
