//! Paints aa-ui draw lists with Bevy: one 2D overlay camera, the list's
//! commands in their original paint order as textured quad meshes.
//!
//! Draw-list conventions (aa-ui `draw.rs`): window pixels, y down, pixel
//! centres at i + 0.5; the list is already in the original's paint order
//! (tree order for menus and dialogs, opaque-then-blended for the loading
//! screen), so painter's order reproduces the original's depth layering.
//!
//! The overlay camera composites in sRGB space (`CompositingSpace::Srgb`):
//! like the original Direct3D 9 renderer, blending happens on
//! gamma-encoded values, so translucent panels and antialiased glyph edges
//! keep the original's weight. The overlay is written over the battle view
//! with premultiplied alpha.
//!
//! Consecutive commands that sample the same image form one mesh; each
//! mesh is drawn at its own depth (painter's order). Clip rectangles are
//! applied on the CPU (quads are axis-aligned: the UVs are cut with them).
//!
//! A quad in texture effect mode 1 (a disabled button icon, `0x5E66E0`), 2
//! (tinted: the widget's +0x101 flag, `0x5E6740`) or 3 (both) is drawn with
//! `GreyUiMaterial` (`ui_grey.wesl`, the Direct3D stages of `0x742CC0` /
//! `0x742630`).
use super::glyphs::{GlyphAtlas, PAGE};
use super::modern::{CURSOR_LAYER, CursorCamera};
use super::tex::{Key, UiTextures, Variant};
use super::video::VideoPlayer;
use aa_ui::draw::{Address, Blend, DrawKind, DrawList};
use aa_ui::layout::Rect;
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{CameraOutputMode, ClearColorConfig, CompositingSpace, ScalingMode};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::BlendState;
use std::collections::HashMap;
use std::path::PathBuf;

/// Render layer of the UI meshes (only the overlay camera draws it).
pub const UI_LAYER: usize = 7;

/// Aspect-preserving viewport mapping for Legacy `.tgi` UI.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LegacyViewport {
    /// Physical window size in pixels.
    pub window: [u32; 2],
    /// Logical layout size passed to `aa_ui::Ui` (`1200x900` on `1600x900` in 4:3 mode).
    pub ui_size: (i32, i32),
    /// Top-left offset inside the physical window (in physical pixels).
    pub offset: Vec2,
}

impl LegacyViewport {
    /// Convert a window physical pixel position into Legacy UI coordinates.
    #[inline]
    pub fn window_to_ui(self, pos: Vec2) -> Vec2 {
        pos - self.offset
    }

    /// Convert a Legacy UI coordinate into window physical pixels.
    #[inline]
    #[allow(dead_code)]
    pub fn ui_to_window(self, pos: Vec2) -> Vec2 {
        pos + self.offset
    }

    /// Whether a physical window coordinate lies inside the Legacy 4:3 UI frame.
    #[inline]
    pub fn contains_window_pos(self, pos: Vec2) -> bool {
        let p = self.window_to_ui(pos);
        p.x >= 0.0 && p.y >= 0.0 && p.x < self.ui_size.0 as f32 && p.y < self.ui_size.1 as f32
    }
}

/// Compute the Legacy UI layout rectangle and centering offset for a physical window size.
pub fn legacy_viewport(window: [u32; 2], aspect: crate::visual_settings::LegacyHudAspect) -> LegacyViewport {
    let w = window[0].max(1) as i32;
    let h = window[1].max(1) as i32;
    if aspect == crate::visual_settings::LegacyHudAspect::ClassicStretched {
        return LegacyViewport { window: [w as u32, h as u32], ui_size: (w, h), offset: Vec2::ZERO };
    }
    // Preserve true 4:3 proportion inside widescreen (pillarbox) or tall (letterbox) windows.
    let (ui_w, ui_h) = if i64::from(w) * 3 > i64::from(h) * 4 {
        let cw = ((h as f32 * 4.0 / 3.0).round() as i32).clamp(1, w);
        (cw, h)
    } else if i64::from(w) * 3 < i64::from(h) * 4 {
        let ch = ((w as f32 * 3.0 / 4.0).round() as i32).clamp(1, h);
        (w, ch)
    } else {
        (w, h)
    };
    let ox = ((w - ui_w) as f32 * 0.5).floor();
    let oy = ((h - ui_h) as f32 * 0.5).floor();
    LegacyViewport {
        window: [w as u32, h as u32],
        ui_size: (ui_w, ui_h),
        offset: Vec2::new(ox, oy),
    }
}

#[derive(Component)]
pub struct UiCamera;

/// Run after both normal and interpolated frames have updated the overlay
/// sprites. The legacy camera also owns the black clear outside a battle.
/// Keep the two Modern UI target cameras and their hit testing untouched.
pub(super) fn gate_overlay_cameras(
    state: Option<Res<State<crate::session::AppState>>>,
    draw: Option<Res<UiDraw>>,
    battlefield: Query<&Camera, (With<crate::camera::RtsCamera>, Without<UiCamera>, Without<CursorCamera>)>,
    content: Query<(&RenderLayers, &Visibility), Or<(With<Mesh2d>, With<Sprite>)>>,
    mut overlays: Query<(&mut Camera, Has<UiCamera>), Or<(With<UiCamera>, With<CursorCamera>)>>,
) {
    let mut legacy = !state.is_some_and(|s| *s.get() == crate::session::AppState::Battle)
        || !draw.is_some_and(|d| d.hide_legacy_batches)
        || !battlefield.iter().any(|camera| camera.is_active);
    let mut cursor = false;
    let legacy_layer = RenderLayers::layer(UI_LAYER);
    let cursor_layer = RenderLayers::layer(CURSOR_LAYER);
    for (layers, visibility) in &content {
        // ViewVisibility reflects the last active camera. Waiting for it
        // here would prevent a hidden layer from ever waking up again.
        if *visibility == Visibility::Hidden {
            continue;
        }
        legacy |= layers.intersects(&legacy_layer);
        cursor |= layers.intersects(&cursor_layer);
        if legacy && cursor {
            break;
        }
    }
    for (mut camera, is_legacy) in &mut overlays {
        let want = if is_legacy { legacy } else { cursor };
        if camera.is_active != want {
            camera.is_active = want;
        }
    }
}

#[derive(Component)]
pub struct UiBatch;

/// What the front end wants painted this frame.
#[derive(Resource, Default)]
pub struct UiDraw {
    pub list: DrawList,
    /// Monotonic counter bumped whenever `list` is replaced or mutated.
    pub list_gen: u64,
    /// True when post-front systems (`names::place`, `objectives::update`, editor)
    /// prepended/mutated `list.commands` this frame so `front::frame` must refresh it.
    pub has_overlays: bool,
    /// VFX city captions are enlarged on screen, not in the font atlas.
    pub city_scale: [f32; 2],
    /// The minimap content (drawn at the GameMiniMap view element).
    pub minimap: Option<super::minimap::MinimapDraw>,
    pub minimap_image: Option<Handle<Image>>,
    /// Normalized `(u, v)` map coordinates of the 4 camera frustum ground corners
    /// (for the Modern CoH3 tactical minimap camera trapezoid).
    pub minimap_frustum_uv: Option<[Vec2; 4]>,
    /// The object display's portrait render and banner image.
    pub portrait: Option<Handle<Image>>,
    /// Regiment banners for a group selection or the selected HQ's attachments.
    pub group_banners: std::collections::HashMap<u32, Handle<Image>>,
    pub banner: Option<Handle<Image>>,
    pub banner_bounds: Option<Rect>,
    /// Centering offset applied to Legacy `UiBatch` quads when `LegacyHudAspect::Unstretched4x3` is active.
    pub legacy_offset: Vec2,
    /// When true, Modern CoH3 UI covers this screen so Legacy `UiBatch` meshes stay hidden.
    pub hide_legacy_batches: bool,
    /// Active menu background Bink video frame (`USAIntroMovie.bik`, etc.), kept live even when
    /// Legacy `UiBatch` meshes are hidden so the Modern Main Menu displays animated WWII footage.
    pub menu_video: Option<Handle<Image>>,
    /// Active spinning Earth globe Bink video frame (`AAGlobeBig.bik`), kept live for the Modern
    /// Main Menu / Single Player / Multiplayer emblem cutout.
    pub globe_video: Option<Handle<Image>>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum MatKey {
    Plain,
    Image(AssetId<Image>),
    /// Effect modes 1-3 (`ui_grey.wesl`): alpha-blended, the mode and the
    /// tint (8-bit RGB, the vertices' specular colour).
    Grey(AssetId<Image>, bool, u8, [u8; 3]),
}

/// The material of a batch: the plain colour material, or the grey effect.
#[derive(Clone)]
enum UiMat {
    Color(Handle<ColorMaterial>),
    Grey(Handle<GreyUiMaterial>),
}

impl PartialEq for UiMat {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (UiMat::Color(a), UiMat::Color(b)) => a.id() == b.id(),
            (UiMat::Grey(a), UiMat::Grey(b)) => a.id() == b.id(),
            _ => false,
        }
    }
}
impl Eq for UiMat {}

pub const GREY_SHADER: Handle<bevy::shader::Shader> = bevy::asset::uuid_handle!("5f0c3b8a-2d71-4e96-8a4b-c71e09d36f52");

/// A UI texture in effect mode 1, 2 or 3 (`0x73EAF0`): the fixed-function
/// stages of `0x742CC0` / `0x742630` as a shader (`ui_grey.wesl`).
#[derive(Asset, TypePath, bevy::render::render_resource::AsBindGroup, Debug, Clone)]
pub struct GreyUiMaterial {
    #[texture(0)]
    #[sampler(1)]
    pub texture: Handle<Image>,
    /// x: 1 when the texture is alpha-blended (UI texture +0x80 == 2);
    /// y: the effect mode; z: the tint as R | G << 8 | B << 16.
    #[uniform(2)]
    pub params: UVec4,
}

impl bevy::sprite_render::Material2d for GreyUiMaterial {
    fn fragment_shader() -> bevy::shader::ShaderRef {
        bevy::shader::ShaderRef::Handle(GREY_SHADER)
    }
    fn alpha_mode(&self) -> bevy::sprite_render::AlphaMode2d {
        bevy::sprite_render::AlphaMode2d::Blend
    }
}

/// Register the grey effect material and its shader.
pub fn add_grey(app: &mut App) {
    app.add_plugins(bevy::sprite_render::Material2dPlugin::<GreyUiMaterial>::default());
    let shader = bevy::shader::Shader::from_wesl(include_str!("ui_grey.wesl"), "aa_bevy/ui/ui_grey.wesl");
    let _ = app.world_mut().resource_mut::<Assets<bevy::shader::Shader>>().insert(GREY_SHADER.id(), shader);
}

const MAX_FINE_RECTS: usize = 64;

#[derive(PartialEq)]
struct Batch {
    key: MatKey,
    image: Option<Handle<Image>>,
    bounds: Rect,
    rects: Vec<Rect>,
    pos: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    col: Vec<[f32; 4]>,
    idx: Vec<u32>,
}

fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.l < b.r + 0.25 && a.r + 0.25 > b.l && a.t < b.b + 0.25 && a.b + 0.25 > b.t
}

fn union_rect(a: Rect, b: Rect) -> Rect {
    Rect { l: a.l.min(b.l), t: a.t.min(b.t), r: a.r.max(b.r), b: a.b.max(b.b) }
}

#[derive(Resource)]
pub struct UiRenderer {
    pub tex: UiTextures,
    pub glyphs: GlyphAtlas,
    videos: HashMap<String, VideoPlayer>,
    video_root: PathBuf,
    movie_mounts: aa_ui::fs::DataRoot,
    seed: usize,
    last: Option<(u64, Vec<Option<AssetId<Image>>>, [u32; 2], [u32; 2], Option<([(f32, f32); 3], bool)>, [Option<AssetId<Image>>; 2])>,
    last_video_scan: Option<(u64, bool)>,
    last_group_banners: HashMap<u32, Handle<Image>>,
    last_hidden: bool,
    pool: Vec<(Entity, Handle<Mesh>, UiMat, f32)>,
    previous_batches: Vec<Batch>,
    materials: HashMap<MatKey, UiMat>,
    minimap_lines: Option<(Entity, Handle<Mesh>, f32)>,
    last_minimap_lines: Vec<((f32, f32), (f32, f32), [f32; 4])>,
    minimap_z: f32,
}

impl UiRenderer {
    pub fn new(reconstruction: &std::path::Path, video_root: PathBuf, data: aa_ui::fs::DataRoot) -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos() as usize)
            .unwrap_or(0);
        Self {
            tex: UiTextures::new(reconstruction, data.clone()),
            glyphs: GlyphAtlas::new(data),
            videos: HashMap::new(),
            video_root,
            movie_mounts: aa_ui::fs::DataRoot::new(reconstruction.join("assets/original")),
            seed,
            last: None,
            last_video_scan: None,
            last_group_banners: HashMap::new(),
            last_hidden: false,
            pool: Vec::new(),
            previous_batches: Vec::new(),
            materials: HashMap::new(),
            minimap_lines: None,
            last_minimap_lines: Vec::new(),
            minimap_z: 0.0,
        }
    }

    /// The menu backdrop and globe have independent clocks and decoders.
    fn video(&mut self, resources: &[String]) -> &mut VideoPlayer {
        let globe = resources.iter().any(|s| s.to_ascii_lowercase().contains("aaglobe"));
        let folder = if globe { "MainMenuGlobe" } else { "MainMenu" };
        let root = self.video_root.join(folder);
        let seed = self.seed;
        self.videos.entry(folder.to_string()).or_insert_with(|| VideoPlayer::menu(&root, &self.movie_mounts, globe, seed))
    }
}

pub fn spawn_camera(mut commands: Commands) {
    commands.spawn((
        Camera2d,
        Camera {
            order: 100,
            // the overlay's own texture starts transparent every frame
            clear_color: ClearColorConfig::Custom(Color::NONE),
            output_mode: CameraOutputMode::Write {
                blend_state: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                clear_color: ClearColorConfig::Custom(Color::BLACK),
            },
            ..default()
        },
        Msaa::Off,
        CompositingSpace::Srgb,
        bevy::core_pipeline::tonemapping::Tonemapping::None,
        bevy::core_pipeline::tonemapping::DebandDither::Disabled,
        RenderLayers::layer(UI_LAYER),
        UiCamera,
    ));
}

fn screen_size(window: &Window) -> [u32; 2] {
    [window.physical_width().max(1), window.physical_height().max(1)]
}

/// Fit the overlay projection to the window's physical pixels and clear the
/// window to black only while no 3D world camera draws (menus, loading).
pub fn update_camera(
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut cameras: Query<(&mut Camera, &mut Projection), With<UiCamera>>,
    world_cams: Query<&Camera, (Without<UiCamera>, Without<super::modern::ModernOverlayCamera>)>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::PAINT);
    let Ok(window) = windows.single() else { return };
    let [w, h] = screen_size(window);
    let alone = !world_cams.iter().any(|c| c.is_active);
    for (mut cam, mut proj) in &mut cameras {
        let want = CameraOutputMode::Write {
            blend_state: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            clear_color: if alone { ClearColorConfig::Custom(Color::BLACK) } else { ClearColorConfig::None },
        };
        let differs = match (&cam.output_mode, &want) {
            (CameraOutputMode::Write { clear_color: a, .. }, CameraOutputMode::Write { clear_color: b, .. }) => {
                std::mem::discriminant(a) != std::mem::discriminant(b)
            }
            _ => true,
        };
        if differs {
            cam.output_mode = want;
        }
        let want_mode = ScalingMode::Fixed { width: w as f32, height: h as f32 };
        let proj_differs = matches!(
            proj.as_ref(),
            Projection::Orthographic(o) if !matches!(o.scaling_mode, ScalingMode::Fixed { width, height } if width == w as f32 && height == h as f32)
        );
        if proj_differs && let Projection::Orthographic(o) = proj.as_mut() {
            o.scaling_mode = want_mode;
        }
    }
}

fn srgb_to_linear(c: [f32; 4]) -> [f32; 4] {
    // Nearly every textured quad uses an unmodified white tint.
    if c[0] == 1.0 && c[1] == 1.0 && c[2] == 1.0 {
        return [1.0, 1.0, 1.0, c[3].clamp(0.0, 1.0)];
    }
    let l = Color::srgba(c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0), c[3].clamp(0.0, 1.0)).to_linear();
    [l.red, l.green, l.blue, l.alpha]
}

/// Cut a quad by a clip rectangle, cutting its UVs in proportion.
fn clip_quad(r: Rect, uv: [f32; 4], clip: Option<Rect>) -> Option<(Rect, [f32; 4])> {
    let (mut l, mut t, mut rr, mut b) = (r.l, r.t, r.r, r.b);
    let mut uv = uv;
    if let Some(c) = clip {
        let (w, h) = (r.r - r.l, r.b - r.t);
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let du = (uv[2] - uv[0]) / w;
        let dv = (uv[3] - uv[1]) / h;
        if c.l > l {
            uv[0] += (c.l - l) * du;
            l = c.l;
        }
        if c.r < rr {
            uv[2] -= (rr - c.r) * du;
            rr = c.r;
        }
        if c.t > t {
            uv[1] += (c.t - t) * dv;
            t = c.t;
        }
        if c.b < b {
            uv[3] -= (b - c.b) * dv;
            b = c.b;
        }
    }
    (rr > l && b > t).then_some((Rect { l, t, r: rr, b }, uv))
}

struct Builder {
    batches: Vec<Batch>,
    half: [f32; 2],
    offset: [f32; 2],
    barrier: usize,
}

impl Builder {
    /// Coalesce a quad into the most recent matching batch after `barrier`
    /// whenever no later batch overlaps its screen rectangle, preserving exact
    /// painter's order while cutting 2D UI draw calls ~4-6x.
    fn batch_for(&mut self, key: MatKey, image: Option<Handle<Image>>, rect: Rect) -> &mut Batch {
        let mut found = None;
        for i in (self.barrier..self.batches.len()).rev() {
            if self.batches[i].key == key {
                found = Some(i);
                break;
            }
            if rects_overlap(self.batches[i].bounds, rect)
                && (self.batches[i].rects.len() >= MAX_FINE_RECTS
                    || self.batches[i].rects.iter().any(|&r| rects_overlap(r, rect)))
            {
                break;
            }
        }
        if let Some(i) = found {
            let b = &mut self.batches[i];
            b.bounds = union_rect(b.bounds, rect);
            if b.rects.len() < MAX_FINE_RECTS {
                b.rects.push(rect);
            }
            return b;
        }
        self.batches.push(Batch {
            key,
            image,
            bounds: rect,
            rects: vec![rect],
            pos: Vec::new(),
            uv: Vec::new(),
            col: Vec::new(),
            idx: Vec::new(),
        });
        self.batches.last_mut().unwrap()
    }

    /// An arbitrary quad (corners in order), no clipping.
    fn poly(&mut self, image: Option<Handle<Image>>, pts: [(f32, f32); 4], uvs: [[f32; 2]; 4], color: [f32; 4]) {
        let key = match &image {
            Some(h) => MatKey::Image(h.id()),
            None => MatKey::Plain,
        };
        let rect = Rect {
            l: pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min),
            t: pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min),
            r: pts.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max),
            b: pts.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max),
        };
        let (hx, hy) = (self.half[0], self.half[1]);
        let (ox, oy) = (self.offset[0], self.offset[1]);
        let b = self.batch_for(key, image, rect);
        let base = b.pos.len() as u32;
        for p in pts {
            b.pos.push([p.0 + ox - hx, hy - (p.1 + oy), 0.0]);
        }
        b.uv.extend(uvs);
        let c = srgb_to_linear(color);
        b.col.extend([c; 4]);
        b.idx.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    fn banner(&mut self, image: &Handle<Image>, widget: Rect, bounds: Option<Rect>) {
        let (w, h) = (widget.width(), widget.height());
        let r = if let Some(b) = bounds {
            Rect::new(widget.l + w * b.l, widget.t + h * b.t, widget.l + w * b.r, widget.t + h * b.b)
        } else {
            // Converted art without the original model retains the centred square.
            let s = w.min(h);
            let (l, t) = (widget.l + (w - s) * 0.5, widget.t + (h - s) * 0.5);
            Rect::new(l, t, l + s, t + s)
        };
        // Banner.nif DecalPlane authored UVs + NiAlphaProperty (alpha test > 130, blend OFF).
        self.quad_fx(
            Some(image.clone()),
            r,
            [0.00297, 0.00296, 0.99797, 0.99796],
            [1.; 4],
            Some(widget),
            Some((false, 4, [0; 3])),
        );
    }
    fn quad(&mut self, image: Option<Handle<Image>>, rect: Rect, uv: [f32; 4], color: [f32; 4], clip: Option<Rect>) {
        self.quad_fx(image, rect, uv, color, clip, None);
    }
    /// A quad; `effect` = Some((blended, mode, tint)) draws it in that
    /// texture effect mode (1-3).
    fn quad_fx(&mut self, image: Option<Handle<Image>>, rect: Rect, uv: [f32; 4], color: [f32; 4], clip: Option<Rect>, effect: Option<(bool, u8, [u8; 3])>) {
        let Some((r, uv)) = clip_quad(rect, uv, clip) else { return };
        let key = match (&image, effect) {
            (Some(h), Some((blended, mode, tint))) => MatKey::Grey(h.id(), blended, mode, tint),
            (Some(h), None) => MatKey::Image(h.id()),
            (None, _) => MatKey::Plain,
        };
        let (hx, hy) = (self.half[0], self.half[1]);
        let (ox, oy) = (self.offset[0], self.offset[1]);
        let b = self.batch_for(key, image, r);
        let base = b.pos.len() as u32;
        let x = |v: f32| v + ox - hx;
        let y = |v: f32| hy - (v + oy);
        b.pos.extend([[x(r.l), y(r.t), 0.0], [x(r.r), y(r.t), 0.0], [x(r.r), y(r.b), 0.0], [x(r.l), y(r.b), 0.0]]);
        b.uv.extend([[uv[0], uv[1]], [uv[2], uv[1]], [uv[2], uv[3]], [uv[0], uv[3]]]);
        let c = srgb_to_linear(color);
        b.col.extend([c; 4]);
        b.idx.extend([base, base + 2, base + 1, base, base + 3, base + 2]);
    }
}

/// The image of a quad. Effect modes 2 and 3 (`0x5E6740`, stage 0
/// BLENDTEXTUREALPHA) lay the texture over the tint by the whole of its alpha,
/// with the alpha test off (`ui_grey.wesl`): not the ALPHATEST variant, whose
/// alpha is 0/255.
pub(super) fn variant(blend: Blend, address: [Address; 2], effect: u8) -> Variant {
    Variant { alpha_test: blend != Blend::Alpha && effect < 2, wrap_u: address[0] == Address::Wrap, wrap_v: address[1] == Address::Wrap, ..Variant::default() }
}

/// Build the meshes for this frame's draw list (only when it changed).
#[allow(clippy::too_many_arguments)]
pub fn paint(
    mut commands: Commands,
    mut draw: ResMut<UiDraw>,
    mut renderer: ResMut<UiRenderer>,
    time: Res<Time>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut grey_materials: ResMut<Assets<GreyUiMaterial>>,
    mut visibility: Query<&mut Visibility, With<UiBatch>>,
) {
    let Ok(window) = windows.single() else { return };
    let size = screen_size(window);
    let _profile = crate::frame_profile::span(crate::frame_profile::PAINT);
    let r = &mut *renderer;
    if draw.hide_legacy_batches {
        if !r.last_hidden {
            for (entity, _, _, _) in &r.pool {
                if let Ok(mut v) = visibility.get_mut(*entity)
                    && *v != Visibility::Hidden
                {
                    *v = Visibility::Hidden;
                }
            }
            if let Some((entity, _, _)) = r.minimap_lines
                && let Ok(mut v) = visibility.get_mut(entity)
                && *v != Visibility::Hidden
            {
                *v = Visibility::Hidden;
            }
            r.last_hidden = true;
        }
        // Keep the animated WWII menu Bink video and spinning Earth globe advancing for the Modern menus.
        let mut live_video: Option<Handle<Image>> = None;
        let mut live_globe: Option<Handle<Image>> = None;
        let now = time.elapsed_secs_f64();
        for cmd in &draw.list.commands {
            if let DrawKind::Video(v) = &cmd.kind {
                let is_globe = v.resources.iter().any(|s| s.to_ascii_lowercase().contains("aaglobe"));
                if is_globe {
                    if live_globe.is_none() {
                        live_globe = r.video(&v.resources).frame(now, &mut images);
                    }
                } else if live_video.is_none() {
                    live_video = r.video(&v.resources).frame(now, &mut images);
                }
                if live_video.is_some() && live_globe.is_some() {
                    break;
                }
            }
        }
        draw.menu_video = live_video;
        draw.globe_video = live_globe;
        r.tex.poll(&mut images);
        r.tex.prefetch_idle();
        return;
    }
    let unhid = r.last_hidden;
    if unhid {
        r.last_hidden = false;
        r.last = None;
        r.previous_batches.clear();
        r.last_minimap_lines.clear();
    }
    let list = &draw.list;
    let offset = [draw.legacy_offset.x, draw.legacy_offset.y];
    let offset_bits = [offset[0].to_bits(), offset[1].to_bits()];
    // cinematics advance every frame; skip scanning list.commands when the
    // current draw list contains no Video commands (e.g. every Battle frame).
    let has_video = match r.last_video_scan {
        Some((g, v)) if g == draw.list_gen => v,
        _ => {
            let v = list.commands.iter().any(|c| matches!(c.kind, DrawKind::Video(_)));
            r.last_video_scan = Some((draw.list_gen, v));
            v
        }
    };
    let mut video_frames: Vec<Option<Handle<Image>>> = Vec::new();
    let mut live_menu_video: Option<Handle<Image>> = None;
    let mut live_globe_video: Option<Handle<Image>> = None;
    if has_video {
        let now = time.elapsed_secs_f64();
        for cmd in &list.commands {
            if let DrawKind::Video(v) = &cmd.kind {
                let frame = r.video(&v.resources).frame(now, &mut images);
                let is_globe = v.resources.iter().any(|s| s.to_ascii_lowercase().contains("aaglobe"));
                if is_globe {
                    if live_globe_video.is_none() {
                        live_globe_video = frame.clone();
                    }
                } else if live_menu_video.is_none() {
                    live_menu_video = frame.clone();
                }
                video_frames.push(frame);
            }
        }
    }
    draw.menu_video = live_menu_video;
    draw.globe_video = live_globe_video;
    let list = &draw.list;
    let video_ids: Vec<Option<AssetId<Image>>> = video_frames.iter().map(|h| h.as_ref().map(|h| h.id())).collect();
    let extra = [draw.portrait.as_ref().map(|h| h.id()), draw.banner.as_ref().map(|h| h.id())];
    // a group's banners change their art under the same draw list
    let group_changed = r.last_group_banners != draw.group_banners;
    if group_changed {
        r.last_group_banners = draw.group_banners.clone();
    }
    let minimap_base = draw.minimap.as_ref().map(|m| (m.quad, m.has_terrain));
    let textures_ready = r.tex.poll(&mut images);
    let main_dirty = unhid || textures_ready || group_changed || r.last.as_ref().is_none_or(|(g, v, s, off, m, e)| *g != draw.list_gen || *v != video_ids || *s != size || *off != offset_bits || *m != minimap_base || *e != extra);
    let mut minimap_batch_idx: Option<usize> = None;
    if main_dirty {
    // Queue missing artwork while walking the list, without a second pass
    // that allocates and sorts a key for every quad.
    let skin = list.skin.clone();
    let mut b = Builder { batches: Vec::new(), half: [size[0] as f32 * 0.5, size[1] as f32 * 0.5], offset, barrier: 0 };
    let mut video_i = 0;
    for cmd in &list.commands {
        match &cmd.kind {
            DrawKind::Quad(q) => {
                let opaque = q.blend != Blend::Alpha;
                let mut color = q.color;
                if opaque {
                    // ALPHATEST > 0 with blending off: drawn opaque
                    if color[3] <= 0.0 {
                        continue;
                    }
                    color[3] = 1.0;
                }
                match &q.texture {
                    Some(t) => {
                        let key = Key { path: t.clone(), skin: skin.clone(), variant: variant(q.blend, q.address, q.effect) };
                        let Some(e) = r.tex.request(key, true) else { continue };
                        let image = e.image.clone();
                        // the tint as the 8-bit specular colour
                        let tint = q.tint.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
                        let effect = (1..=3).contains(&q.effect).then_some((q.blend == Blend::Alpha, q.effect, tint));
                        b.quad_fx(Some(image), q.rect, q.uv, color, q.clip, effect);
                    }
                    None => b.quad(None, q.rect, [0.0, 0.0, 1.0, 1.0], color, q.clip),
                }
            }
            DrawKind::Text(t) => {
                let city = cmd.widget == super::names::CITY_WIDGET;
                // rdraw AddQuad (0x72FA00) already clips glyph quads to floored
                // area bounds; clipping again against un-floored fractional rect
                // bounds drops the leftmost antialiased pixel column.
                let clip = t.clip.map(|c| Rect::new(c.l.floor(), c.t.floor(), c.r.floor(), c.b.floor()));
                for g in t.glyphs.iter().filter(|g| g.highlight) {
                    // <h_on> background list as a solid fill (INFERRED in aa-ui)
                    b.quad(None, g.rect, [0.0, 0.0, 1.0, 1.0], g.color, clip);
                }
                for g in t.glyphs.iter().filter(|g| !g.highlight) {
                    let (mut gw, mut gh) = (g.rect.r - g.rect.l, g.rect.b - g.rect.t);
                    if city {
                        gw /= draw.city_scale[0];
                        gh /= draw.city_scale[1];
                    }
                    if let Some(img) = &g.image {
                        let key = Key { path: img.clone(), skin: skin.clone(), variant: Variant::default() };
                        let Some(e) = r.tex.request(key, true) else { continue };
                        let (iw, ih) = (e.size[0].max(1) as f32, e.size[1].max(1) as f32);
                        let uv = [g.cell[0] / iw, g.cell[1] / ih, (g.cell[0] + gw) / iw, (g.cell[1] + gh) / ih];
                        let image = e.image.clone();
                        b.quad(Some(image), g.rect, uv, g.color, clip);
                        continue;
                    }
                    let Some(face) = t.faces.get(g.face).and_then(|f| f.face.as_ref()) else { continue };
                    if char::from_u32(g.c).is_none_or(|c| c.is_whitespace()) {
                        continue;
                    }
                    let Some(cell) = r.glyphs.cell(face, g.c, &mut images) else { continue };
                    let Some(page) = r.glyphs.page_image(cell.page) else { continue };
                    let p = PAGE as f32;
                    let (u0, v0) = ((cell.x as f32 + g.cell[0]) / p, (cell.y as f32 + g.cell[1]) / p);
                    let uv = [u0, v0, u0 + gw / p, v0 + gh / p];
                    b.quad(Some(page), g.rect, uv, g.color, clip);
                }
            }
            DrawKind::Video(v) => {
                let frame = video_frames.get(video_i).cloned().flatten();
                video_i += 1;
                match frame {
                    Some(h) => b.quad(Some(h), v.rect, [0.0, 0.0, 1.0, 1.0], [1.0; 4], None),
                    // First frame still loading or the source media is missing.
                    None => b.quad(None, v.rect, [0.0, 0.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0], None),
                }
            }
            // 3D model view elements are drawn by the battle renderer
            DrawKind::External { ve_type, .. } if ve_type == "MiniMap" => {
                if let Some(m) = &draw.minimap {
                    let [p0, p1, p2] = m.quad;
                    // point(u, v) = p0 + u (p2 - p1) + v (p1 - p0); image row 0
                    // is the map's top (v = 1). The image holds every layer,
                    // the objects included.
                    let pt = |u: f32, v: f32| (p0.0 + u * (p2.0 - p1.0) + v * (p1.0 - p0.0), p0.1 + u * (p2.1 - p1.1) + v * (p1.1 - p0.1));
                    if let (Some(img), true) = (&draw.minimap_image, m.has_terrain) {
                        b.barrier = b.batches.len();
                        b.poly(Some(img.clone()), [pt(0.0, 0.0), pt(1.0, 0.0), pt(1.0, 1.0), pt(0.0, 1.0)], [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]], [1.0; 4]);
                    }
                    minimap_batch_idx = Some(b.batches.len());
                    b.barrier = b.batches.len();
                }
            }
            // the object display's portrait render and banner image
            DrawKind::External { rect, .. } if cmd.widget.ends_with("PortraitButton/Portrait") => {
                if let Some(img) = &draw.portrait {
                    b.quad(Some(img.clone()), *rect, [0.0, 0.0, 1.0, 1.0], [1.0; 4], None);
                }
            }
            // GroupDisplay minis (0x62F1B0) and completed HQ slots (0x62D9D0).
            DrawKind::External { rect, model: Some(model), .. }
                if cmd.widget.ends_with("PortraitButton/ModelPortrait") || cmd.widget.ends_with("Button/ButtonModel") => {
                if let Some(img) = model.strip_prefix("banner:").and_then(|o| o.parse::<u32>().ok()).and_then(|o| draw.group_banners.get(&o)) {
                    b.banner(img, *rect, draw.banner_bounds);
                }
            }
            DrawKind::External { rect, .. } if cmd.widget.ends_with("BannerButton/Banner") => {
                if let Some(img) = &draw.banner {
                    b.banner(img, *rect, draw.banner_bounds);
                }
            }
            DrawKind::External { .. } => {}
        }
    }
    r.glyphs.finish_frame();
    r.minimap_z = minimap_batch_idx.map(|i| i as f32 * 0.001 - 0.0005).unwrap_or(0.0);
    // write the batches into pooled entities without unnecessary archetype churn
    let used = b.batches.len();
    for (i, batch) in b.batches.iter().enumerate() {
        // A changed timer or hover label doesn't mean every mesh changed.
        // Only compare against last frame's active slots, never hidden ones.
        if r.previous_batches.get(i) == Some(batch) { continue; }
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, batch.pos.clone());
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, batch.uv.clone());
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, batch.col.clone());
        mesh.insert_indices(Indices::U32(batch.idx.clone()));
        let material = r
            .materials
            .entry(batch.key.clone())
            .or_insert_with(|| match (&batch.key, &batch.image) {
                (MatKey::Grey(_, blended, mode, tint), Some(image)) => UiMat::Grey(grey_materials.add(GreyUiMaterial {
                    texture: image.clone(),
                    params: UVec4::new(u32::from(*blended), u32::from(*mode), u32::from(tint[0]) | u32::from(tint[1]) << 8 | u32::from(tint[2]) << 16, 0),
                })),
                _ => UiMat::Color(materials.add(ColorMaterial { color: Color::WHITE, texture: batch.image.clone(), alpha_mode: bevy::sprite_render::AlphaMode2d::Blend, ..default() })),
            })
            .clone();
        let z = i as f32 * 0.001;
        if let Some((entity, handle, prev_mat, prev_z)) = r.pool.get_mut(i) {
            let _ = meshes.insert(handle.id(), mesh);
            if (*prev_z - z).abs() > 1e-6 {
                commands.entity(*entity).insert(Transform::from_xyz(0.0, 0.0, z));
                *prev_z = z;
            }
            if let Ok(mut v) = visibility.get_mut(*entity)
                && *v != Visibility::Visible
            {
                *v = Visibility::Visible;
            }
            if *prev_mat != material {
                let kind_changed = !matches!((&*prev_mat, &material), (UiMat::Color(_), UiMat::Color(_)) | (UiMat::Grey(_), UiMat::Grey(_)));
                match &material {
                    UiMat::Color(m) => {
                        let mut ec = commands.entity(*entity);
                        if kind_changed {
                            ec.remove::<MeshMaterial2d<GreyUiMaterial>>();
                        }
                        ec.insert(MeshMaterial2d(m.clone()));
                    }
                    UiMat::Grey(m) => {
                        let mut ec = commands.entity(*entity);
                        if kind_changed {
                            ec.remove::<MeshMaterial2d<ColorMaterial>>();
                        }
                        ec.insert(MeshMaterial2d(m.clone()));
                    }
                }
                *prev_mat = material;
            }
        } else {
            let handle = meshes.add(mesh);
            let mut ec = commands.spawn((
                Mesh2d(handle.clone()),
                Transform::from_xyz(0.0, 0.0, z),
                Visibility::Visible,
                RenderLayers::layer(UI_LAYER),
                bevy::camera::visibility::NoFrustumCulling,
                UiBatch,
            ));
            match &material {
                UiMat::Color(m) => {
                    ec.insert(MeshMaterial2d(m.clone()));
                }
                UiMat::Grey(m) => {
                    ec.insert(MeshMaterial2d(m.clone()));
                }
            }
            let entity = ec.id();
            r.pool.push((entity, handle, material, z));
        }
    }
    r.previous_batches = b.batches;
    r.last = Some((draw.list_gen, video_ids, size, offset_bits, minimap_base, extra));
    // hide the pool entries this frame did not use
    for (entity, _, _, _) in r.pool.iter().skip(used) {
        if let Ok(mut v) = visibility.get_mut(*entity)
            && *v != Visibility::Hidden
        {
            *v = Visibility::Hidden;
        }
    }
    }

    // Update dynamic minimap overlay lines (camera trapezoid) independently so
    // panning the camera does not rebuild all static UI meshes.
    let empty_lines = Vec::new();
    let letterboxed = draw.list.commands.iter().any(|c| c.widget == "WELetterbox");
    let lines = if letterboxed || draw.hide_legacy_batches {
        &empty_lines
    } else {
        draw.minimap.as_ref().map(|m| &m.lines).unwrap_or(&empty_lines)
    };
    let lines_dirty = main_dirty || *lines != r.last_minimap_lines;
    if lines_dirty {
        r.last_minimap_lines = lines.clone();
        if lines.is_empty() || draw.minimap.is_none() || letterboxed || draw.hide_legacy_batches {
            if let Some((entity, _, _)) = r.minimap_lines
                && let Ok(mut v) = visibility.get_mut(entity)
                && *v != Visibility::Hidden
            {
                *v = Visibility::Hidden;
            }
        } else {
            let mut lb = Builder { batches: Vec::new(), half: [size[0] as f32 * 0.5, size[1] as f32 * 0.5], offset, barrier: 0 };
            for (a, e, c) in lines {
                let (dx, dy) = (e.0 - a.0, e.1 - a.1);
                let len = (dx * dx + dy * dy).sqrt().max(1e-3);
                // D3D11/dgVoodoo2 rasterizes KKC_RLine D3DPT_LINELIST as 1.4-px-wide
                // quadrilateral lines (half-width 0.7 px).
                let (nx, ny) = (-dy / len * 0.7, dx / len * 0.7);
                lb.poly(None, [(a.0 + nx, a.1 + ny), (e.0 + nx, e.1 + ny), (e.0 - nx, e.1 - ny), (a.0 - nx, a.1 - ny)], [[0.0, 0.0]; 4], *c);
            }
            if let Some(batch) = lb.batches.into_iter().next() {
                let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
                mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, batch.pos);
                mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, batch.uv);
                mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, batch.col);
                mesh.insert_indices(Indices::U32(batch.idx));
                let z = r.minimap_z;
                if let Some((entity, handle, prev_z)) = r.minimap_lines.as_mut() {
                    let _ = meshes.insert(handle.id(), mesh);
                    if (*prev_z - z).abs() > 1e-6 {
                        commands.entity(*entity).insert(Transform::from_xyz(0.0, 0.0, z));
                        *prev_z = z;
                    }
                    if let Ok(mut v) = visibility.get_mut(*entity)
                        && *v != Visibility::Visible
                    {
                        *v = Visibility::Visible;
                    }
                } else {
                    let mat = match r.materials.entry(MatKey::Plain).or_insert_with(|| {
                        UiMat::Color(materials.add(ColorMaterial { color: Color::WHITE, texture: None, alpha_mode: bevy::sprite_render::AlphaMode2d::Blend, ..default() }))
                    }) {
                        UiMat::Color(m) => m.clone(),
                        UiMat::Grey(_) => unreachable!(),
                    };
                    let handle = meshes.add(mesh);
                    let entity = commands
                        .spawn((
                            Mesh2d(handle.clone()),
                            MeshMaterial2d(mat),
                            Transform::from_xyz(0.0, 0.0, z),
                            Visibility::Visible,
                            RenderLayers::layer(UI_LAYER),
                            bevy::camera::visibility::NoFrustumCulling,
                            UiBatch,
                        ))
                        .id();
                    r.minimap_lines = Some((entity, handle, z));
                }
            }
        }
    }
    r.tex.prefetch_idle();
}

#[cfg(test)]
mod batch_tests {
    use super::*;

    #[test]
    fn only_empty_overlay_cameras_sleep_and_visible_layers_wake_in_the_same_frame() {
        use crate::session::AppState;
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.insert_resource(State::new(AppState::Battle));
        world.insert_resource(UiDraw { hide_legacy_batches: true, ..default() });
        let legacy = world.spawn((Camera2d, UiCamera)).id();
        let cursor = world.spawn((Camera2d, CursorCamera)).id();
        let hud = world.spawn((Camera2d, super::super::modern::ModernUiCamera)).id();
        let indicator = world.spawn((Sprite::default(), RenderLayers::layer(UI_LAYER), Visibility::Hidden)).id();
        let mouse = world.spawn((Mesh2d::default(), RenderLayers::layer(CURSOR_LAYER), Visibility::Hidden)).id();
        let check = |world: &mut World, expected: [bool; 3]| {
            world.run_system_once(gate_overlay_cameras).unwrap();
            let active = [legacy, cursor, hud].map(|e| world.get::<Camera>(e).unwrap().is_active);
            assert_eq!(active, expected);
        };
        // A missing battle camera still needs the legacy black clear.
        check(&mut world, [true, false, true]);
        let scene = world.spawn((Camera3d::default(), crate::camera::RtsCamera {
            focus: Vec3::ZERO, home: Vec3::ZERO, yaw: 0., pitch: 0., distance: 42.,
            min: Vec2::ZERO, max: Vec2::splat(1024.),
        })).id();
        check(&mut world, [false, false, true]);
        world.entity_mut(indicator).insert(Visibility::Inherited);
        check(&mut world, [true, false, true]);
        world.entity_mut(mouse).insert(Visibility::Visible);
        check(&mut world, [true, true, true]);
        world.entity_mut(indicator).insert(Visibility::Hidden);
        check(&mut world, [false, true, true]);
        world.entity_mut(mouse).insert(RenderLayers::layer(UI_LAYER));
        check(&mut world, [true, false, true]);
        world.entity_mut(mouse).insert(Visibility::Hidden);
        world.resource_mut::<UiDraw>().hide_legacy_batches = false;
        check(&mut world, [true, false, true]);
        world.resource_mut::<UiDraw>().hide_legacy_batches = true;
        world.get_mut::<Camera>(scene).unwrap().is_active = false;
        check(&mut world, [true, false, true]);
        world.get_mut::<Camera>(scene).unwrap().is_active = true;
        world.insert_resource(State::new(AppState::Menu));
        check(&mut world, [true, false, true]);
    }

    #[test]
    fn coalesces_non_overlapping_batches_and_preserves_overlap_and_barriers() {
        let mut b = Builder { batches: Vec::new(), half: [800.0, 450.0], offset: [0.0, 0.0], barrier: 0 };
        let img_a: Handle<Image> = bevy::asset::uuid_handle!("11111111-1111-1111-1111-111111111111");
        let img_b: Handle<Image> = bevy::asset::uuid_handle!("22222222-2222-2222-2222-222222222222");
        // Disjoint alternating A, B, A, B coalesce into 2 batches.
        b.quad(Some(img_a.clone()), Rect::new(0.0, 0.0, 20.0, 20.0), [0.0, 0.0, 1.0, 1.0], [1.0; 4], None);
        b.quad(Some(img_b.clone()), Rect::new(30.0, 0.0, 50.0, 20.0), [0.0, 0.0, 1.0, 1.0], [1.0; 4], None);
        b.quad(Some(img_a.clone()), Rect::new(60.0, 0.0, 80.0, 20.0), [0.0, 0.0, 1.0, 1.0], [1.0; 4], None);
        b.quad(Some(img_b.clone()), Rect::new(90.0, 0.0, 110.0, 20.0), [0.0, 0.0, 1.0, 1.0], [1.0; 4], None);
        assert_eq!(b.batches.len(), 2);
        assert_eq!(b.batches[0].rects.len(), 2);
        assert_eq!(b.batches[1].rects.len(), 2);
        // Overlapping B blocks A from jumping behind it.
        b.quad(Some(img_a.clone()), Rect::new(35.0, 5.0, 45.0, 15.0), [0.0, 0.0, 1.0, 1.0], [1.0; 4], None);
        assert_eq!(b.batches.len(), 3);
        // Barrier prevents coalescing across the minimap z-slot even when disjoint.
        b.barrier = b.batches.len();
        b.quad(Some(img_a.clone()), Rect::new(200.0, 0.0, 220.0, 20.0), [0.0, 0.0, 1.0, 1.0], [1.0; 4], None);
        assert_eq!(b.batches.len(), 4);
    }

    #[test]
    fn fine_rects_cap_prevents_quadratic_scans_and_preserves_bounds_blocking() {
        let mut b = Builder { batches: Vec::new(), half: [800.0, 450.0], offset: [0.0, 0.0], barrier: 0 };
        let img_a: Handle<Image> = bevy::asset::uuid_handle!("11111111-1111-1111-1111-111111111111");
        b.quad(Some(img_a.clone()), Rect::new(0.0, 0.0, 10.0, 10.0), [0.0, 0.0, 1.0, 1.0], [1.0; 4], None);
        for i in 0..2000 {
            let x = (i % 100) as f32 * 2.0;
            let y = (i / 100) as f32 * 2.0;
            b.quad(None, Rect::new(x, y, x + 1.0, y + 1.0), [0.0, 0.0, 1.0, 1.0], [1.0; 4], None);
        }
        assert_eq!(b.batches.len(), 2);
        assert_eq!(b.batches[1].rects.len(), MAX_FINE_RECTS);
        // Overlapping the capped plain batch's bounding box must conservatively block coalescing behind it.
        b.quad(Some(img_a), Rect::new(150.0, 30.0, 155.0, 35.0), [0.0, 0.0, 1.0, 1.0], [1.0; 4], None);
        assert_eq!(b.batches.len(), 3);
    }

    #[test]
    fn legacy_viewport_preserves_4x3_on_widescreen_and_maps_mouse_coordinates() {
        use crate::visual_settings::LegacyHudAspect;
        // 16:9 widescreen -> centered 1200x900 with 200 px pillarbox each side.
        let vp = legacy_viewport([1600, 900], LegacyHudAspect::Unstretched4x3);
        assert_eq!(vp.ui_size, (1200, 900));
        assert_eq!(vp.offset, Vec2::new(200.0, 0.0));
        assert!(!vp.contains_window_pos(Vec2::new(199.0, 450.0)));
        assert!(vp.contains_window_pos(Vec2::new(200.0, 450.0)));
        assert!(vp.contains_window_pos(Vec2::new(1399.0, 450.0)));
        assert!(!vp.contains_window_pos(Vec2::new(1400.0, 450.0)));
        let ui_pt = vp.window_to_ui(Vec2::new(800.0, 450.0));
        assert_eq!(ui_pt, Vec2::new(600.0, 450.0));
        assert_eq!(vp.ui_to_window(ui_pt), Vec2::new(800.0, 450.0));

        // 21:9 ultrawide -> centered 1440x1080 inside 2560x1080.
        let uw = legacy_viewport([2560, 1080], LegacyHudAspect::Unstretched4x3);
        assert_eq!(uw.ui_size, (1440, 1080));
        assert_eq!(uw.offset, Vec2::new(560.0, 0.0));

        // Native 4:3 -> exact 1:1 with zero offset.
        let sq = legacy_viewport([1024, 768], LegacyHudAspect::Unstretched4x3);
        assert_eq!(sq.ui_size, (1024, 768));
        assert_eq!(sq.offset, Vec2::ZERO);

        // ClassicStretched -> full window with zero offset.
        let st = legacy_viewport([1920, 1080], LegacyHudAspect::ClassicStretched);
        assert_eq!(st.ui_size, (1920, 1080));
        assert_eq!(st.offset, Vec2::ZERO);
    }
}
