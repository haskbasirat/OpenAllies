//! AAA Tactile Remaster UI Art Resources (`RemasterArt`).
//!
//! Embeds all 34 studio-processed, halo-free RGBA PNG textures produced by
//! `qa-output/ui-remaster-art/process_art.py` via `include_bytes!`, plus
//! 3 crisp high-DPI procedural antique-gold dot-grid formation icons.
//!
//! Also exports the exact measured normalized aspect ratios, bay rectangles,
//! stone ledge fractions, diamond minimap aperture, and circular socket
//! coordinates so `menus.rs` and `hud.rs` align every modular component with
//! sub-pixel precision inside its machined riveted housing at any resolution.

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite::{BorderRect, SliceScaleMode, TextureSlicer};
use bevy::ui::widget::NodeImageMode;

// ---------------------------------------------------------------------------
// Measured Normalized Layout Geometry (auto-measured from finalized PNGs)
// ---------------------------------------------------------------------------

/// Normalized axis-aligned interior rectangle in `[0.0, 1.0]` UV space.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub struct NormRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

#[allow(dead_code)]
impl NormRect {
    pub const fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self { x0, y0, x1, y1 }
    }
    pub const fn width(self) -> f32 {
        self.x1 - self.x0
    }
    pub const fn height(self) -> f32 {
        self.y1 - self.y0
    }
}

/// Normalized circular button socket inside a housing texture (`[0.0, 1.0]` UV space).
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub struct NormCircle {
    pub cx: f32,
    pub cy: f32,
    /// Horizontal radius relative to housing width.
    pub rx: f32,
    /// Vertical radius relative to housing height.
    pub ry: f32,
    /// Uniform radius relative to `min(width, height)`.
    pub r: f32,
}

#[allow(dead_code)]
impl NormCircle {
    pub const fn new(cx: f32, cy: f32, rx: f32, ry: f32, r: f32) -> Self {
        Self { cx, cy, rx, ry, r }
    }
}

// --- Main Menu Pillar & Crest (`menu_pillar.png`: 330x1024) ---
#[allow(dead_code)]
pub const MENU_PILLAR_ASPECT: f32 = 330.0 / 1024.0;
#[allow(dead_code)]
pub const MENU_PILLAR_CORNICE_BOTTOM: f32 = 0.1396;
#[allow(dead_code)]
pub const MENU_PILLAR_LEDGE_1_TOP: f32 = 0.3975;
#[allow(dead_code)]
pub const MENU_PILLAR_LEDGE_1_BOTTOM: f32 = 0.4404;
#[allow(dead_code)]
pub const MENU_PILLAR_LEDGE_2_TOP: f32 = 0.7266;
#[allow(dead_code)]
pub const MENU_PILLAR_LEDGE_2_BOTTOM: f32 = 0.7578;
#[allow(dead_code)]
pub const MENU_PILLAR_BASE_TOP: f32 = 0.9277;
#[allow(dead_code)]
pub const MENU_PILLAR_UPPER: NormRect = NormRect::new(0.1030, 0.1396, 0.8939, 0.3975);
#[allow(dead_code)]
pub const MENU_PILLAR_MIDDLE: NormRect = NormRect::new(0.1030, 0.4404, 0.8939, 0.7266);
#[allow(dead_code)]
pub const MENU_PILLAR_LOWER: NormRect = NormRect::new(0.1030, 0.7578, 0.8939, 0.9277);
/// `menu_emblem.png` (640x434, 5 flags: RUS/GBR/USA + GER/JPN, circular globe aperture)
#[allow(dead_code)]
pub const MENU_EMBLEM_ASPECT: f32 = 640.0 / 434.0;
/// Normalized ellipse of the circular globe cutout inside `menu_emblem.png`.
pub const MENU_EMBLEM_GLOBE_CX: f32 = 0.49907;
pub const MENU_EMBLEM_GLOBE_CY: f32 = 0.51774;
pub const MENU_EMBLEM_GLOBE_RX: f32 = 0.17808;
pub const MENU_EMBLEM_GLOBE_RY: f32 = 0.26262;
/// `btn_plaque_*.png` / `btn_quit_*.png` (512x151)
#[allow(dead_code)]
pub const MENU_PLAQUE_ASPECT: f32 = 512.0 / 151.0;
/// Derived cornice cap cropped from `menu_pillar.png` (`330x114`).
#[allow(dead_code)]
pub const MENU_CORNICE_CAP_ASPECT: f32 = 330.0 / 114.0;
/// Derived overhanging stone+bronze separator bar cropped from `menu_pillar.png` (`330x28`).
#[allow(dead_code)]
pub const MENU_SEPARATOR_ASPECT: f32 = 330.0 / 28.0;

// --- Minimap Housing (`minimap_housing.png`: 512x381) ---
#[allow(dead_code)]
pub const MINIMAP_HOUSING_ASPECT: f32 = 512.0 / 381.0;
#[allow(dead_code)]
pub const MINIMAP_SOCKET_TL: NormCircle = NormCircle::new(0.0996, 0.1785, 0.0488, 0.0656, 0.0656);
#[allow(dead_code)]
pub const MINIMAP_SOCKET_TR: NormCircle = NormCircle::new(0.8965, 0.1785, 0.0566, 0.0761, 0.0761);
#[allow(dead_code)]
pub const MINIMAP_SOCKET_BL: NormCircle = NormCircle::new(0.1035, 0.8635, 0.0508, 0.0682, 0.0682);
#[allow(dead_code)]
pub const MINIMAP_SOCKET_BR: NormCircle = NormCircle::new(0.8965, 0.8635, 0.0508, 0.0682, 0.0682);

// --- Handset Minimap Housing v3 (`minimap_handset_housing.png`: 640x416) ---
#[allow(dead_code)]
pub const MINIMAP_HANDSET_ASPECT: f32 = 640.0 / 416.0;
#[allow(dead_code)]
pub const MINIMAP_HANDSET_APERTURE: MinimapAperture = MinimapAperture {
    width: 640.0,
    height: 416.0,
    diamond_cx: 0.6078,
    diamond_cy: 0.5132,
    diamond_half_diag: 0.3966,
    diamond_half_x: 0.2578,
    diamond_half_y: 0.3906,
};
#[allow(dead_code)]
pub const MINIMAP_HANDSET_SOCKET_TL: NormCircle =
    NormCircle::new(0.2969, 0.1370, 0.0469, 0.0721, 0.0721);
#[allow(dead_code)]
pub const MINIMAP_HANDSET_SOCKET_TR: NormCircle =
    NormCircle::new(0.9234, 0.1370, 0.0437, 0.0673, 0.0673);
#[allow(dead_code)]
pub const MINIMAP_HANDSET_SOCKET_BL: NormCircle =
    NormCircle::new(0.2938, 0.8918, 0.0437, 0.0673, 0.0673);
#[allow(dead_code)]
pub const MINIMAP_HANDSET_SOCKET_BR: NormCircle =
    NormCircle::new(0.9234, 0.8822, 0.0437, 0.0673, 0.0673);
/// `[TL, TR, BL, BR]` socket centers and radii for `minimap_handset_housing.png`.
#[allow(dead_code)]
pub const MINIMAP_HANDSET_SOCKETS: [NormCircle; 4] = [
    MINIMAP_HANDSET_SOCKET_TL,
    MINIMAP_HANDSET_SOCKET_TR,
    MINIMAP_HANDSET_SOCKET_BL,
    MINIMAP_HANDSET_SOCKET_BR,
];

// --- Classical Stone & Olive-Steel Chrome v3 ---
/// `stone_cornice_bar.png` (924x208)
#[allow(dead_code)]
pub const STONE_CORNICE_ASPECT: f32 = 924.0 / 208.0;
/// Recommended horizontal 9-slice end-cap border (pixels in `stone_cornice_bar.png`).
#[allow(dead_code)]
pub const STONE_CORNICE_SLICE_X: f32 = 152.0;
/// Recommended vertical 9-slice top/bottom border (pixels in `stone_cornice_bar.png`).
#[allow(dead_code)]
pub const STONE_CORNICE_SLICE_Y: f32 = 58.0;
/// `stone_column_vert.png` (169x646)
#[allow(dead_code)]
pub const STONE_COLUMN_ASPECT: f32 = 169.0 / 646.0;
/// Aspect ratio of derived Corinthian capital (`163x135`).
pub const STONE_COL_CAPITAL_ASPECT: f32 = 163.0 / 135.0;
/// Aspect ratio of derived Greek-key scroll collar ring (`106x32`).
#[allow(dead_code)]
pub const STONE_COL_COLLAR_ASPECT: f32 = 106.0 / 32.0;
/// Aspect ratio of derived turned plinth base (`155x88`).
pub const STONE_COL_BASE_ASPECT: f32 = 155.0 / 88.0;
/// Recommended uniform 9-slice border (pixels in `olive_steel_panel.png`: 256x256).
#[allow(dead_code)]
pub const OLIVE_STEEL_SLICE_PX: f32 = 32.0;
/// `hud_cable_seam.png` (81x512)
#[allow(dead_code)]
pub const HUD_CABLE_SEAM_ASPECT: f32 = 81.0 / 512.0;

// --- Center Unit Console (`center_console.png`: 960x355) ---
#[allow(dead_code)]
pub const CENTER_CONSOLE_ASPECT: f32 = 960.0 / 355.0;
#[allow(dead_code)]
pub const CENTER_RESOURCE_BAR: NormRect = NormRect::new(0.1177, 0.0423, 0.8823, 0.1859);
#[allow(dead_code)]
pub const CENTER_HEADER_BAR: NormRect = NormRect::new(0.0250, 0.2310, 0.8594, 0.3577);
#[allow(dead_code)]
pub const CENTER_PORTRAIT_BAY: NormRect = NormRect::new(0.0250, 0.4254, 0.2562, 0.9070);
#[allow(dead_code)]
pub const CENTER_INFO_BAY: NormRect = NormRect::new(0.2833, 0.4085, 0.8594, 0.9296);
#[allow(dead_code)]
pub const CENTER_FORMATION_BAY: NormRect = NormRect::new(0.8760, 0.2310, 0.9771, 0.9380);

// --- Right Command Console (`action_console.png`: 480x352) ---
#[allow(dead_code)]
pub const ACTION_CONSOLE_ASPECT: f32 = 480.0 / 352.0;
#[allow(dead_code)]
pub const ACTION_TOP_SOCKETS: [NormCircle; 4] = [
    NormCircle::new(0.1812, 0.1307, 0.0417, 0.0568, 0.0568),
    NormCircle::new(0.3937, 0.1307, 0.0417, 0.0568, 0.0568),
    NormCircle::new(0.6083, 0.1307, 0.0417, 0.0568, 0.0568),
    NormCircle::new(0.8229, 0.1307, 0.0417, 0.0568, 0.0568),
];
#[allow(dead_code)]
pub const ACTION_GRID_BAY: NormRect = NormRect::new(0.0646, 0.2983, 0.9333, 0.9261);

/// Exact normalized geometry of the transparent 45°-rotated diamond cutout
/// inside `minimap_housing.png` (512x381). Recommend +1.5% overscan so zero
/// 1px gap ever peeks through behind the brass compass rim.
#[derive(Clone, Copy, Debug)]
pub struct MinimapAperture {
    /// Pixel width of `minimap_housing`.
    pub width: f32,
    /// Pixel height of `minimap_housing`.
    pub height: f32,
    /// Normalized center X in `[0, 1]`.
    pub diamond_cx: f32,
    /// Normalized center Y in `[0, 1]`.
    pub diamond_cy: f32,
    /// Normalized half-diagonal measured against `min(width, height)`.
    pub diamond_half_diag: f32,
    /// Normalized half-width of the diamond cutout in `[0, 1]`.
    pub diamond_half_x: f32,
    /// Normalized half-height of the diamond cutout in `[0, 1]`.
    pub diamond_half_y: f32,
}

impl Default for MinimapAperture {
    fn default() -> Self {
        Self {
            width: 512.0,
            height: 381.0,
            diamond_cx: 0.5000,
            diamond_cy: 0.5052,
            diamond_half_diag: 0.3648,
            diamond_half_x: 0.2715,
            diamond_half_y: 0.3635,
        }
    }
}

/// Complete embedded texture contract for the AAA Tactile Remaster Modern UI.
///
/// Inserted as a Bevy `Resource` during `setup_modern_ui` via
/// `RemasterArt::load(&mut images)`.
#[derive(Resource, Clone)]
#[allow(dead_code)]
pub struct RemasterArt {
    // --- Main Menu Carved-Stone & Plaque Chrome ---
    pub menu_pillar: Handle<Image>,
    pub menu_cornice_cap: Handle<Image>,
    pub menu_separator_bar: Handle<Image>,
    pub menu_emblem: Handle<Image>,
    pub btn_plaque_normal: Handle<Image>,
    pub btn_plaque_hover: Handle<Image>,
    pub btn_quit_normal: Handle<Image>,
    pub btn_quit_hover: Handle<Image>,
    pub dropdown_caret: Handle<Image>,

    // --- Tactical Battle HUD Housing & Modular Chrome ---
    pub minimap_housing: Handle<Image>,
    pub minimap_aperture: MinimapAperture,
    pub center_console: Handle<Image>,
    pub action_console: Handle<Image>,
    pub slot_recessed: Handle<Image>,
    pub slot_active: Handle<Image>,
    pub round_btn_normal: Handle<Image>,
    pub round_btn_hover: Handle<Image>,
    pub portrait_frame: Handle<Image>,
    pub pill_bar: Handle<Image>,
    pub star_medallion: Handle<Image>,
    pub panel_frame: Handle<Image>,
    pub formation_btn_base: Handle<Image>,

    // --- Etched Metallic Icons (4x4 sheet, transparent alpha) ---
    pub icon_objectives: Handle<Image>,
    pub icon_settings: Handle<Image>,
    pub icon_encyclopedia: Handle<Image>,
    pub icon_power: Handle<Image>,
    pub icon_ping: Handle<Image>,
    pub icon_camera: Handle<Image>,
    pub icon_wrench: Handle<Image>,
    pub icon_pause: Handle<Image>,
    pub icon_supply: Handle<Image>,
    pub icon_ammo: Handle<Image>,
    pub icon_steel: Handle<Image>,
    pub icon_infantry: Handle<Image>,
    pub icon_armor: Handle<Image>,
    pub icon_truck: Handle<Image>,
    pub icon_chevrons: Handle<Image>,
    pub icon_skull: Handle<Image>,

    // --- Procedural Antique-Gold Dot-Grid Formation Icons ---
    pub icon_form_line: Handle<Image>,
    pub icon_form_column: Handle<Image>,
    pub icon_form_wedge: Handle<Image>,

    // --- v3 Authentic Full-Width A&A Remaster Chrome & Handset Minimap ---
    pub minimap_handset_housing: Handle<Image>,
    pub minimap_handset_aperture: MinimapAperture,
    pub stone_cornice_bar: Handle<Image>,
    pub stone_cornice_crown: Handle<Image>,
    pub stone_cornice_dentil: Handle<Image>,
    pub stone_cornice_pilaster: Handle<Image>,
    pub stone_column_vert: Handle<Image>,
    pub stone_col_capital: Handle<Image>,
    pub stone_col_shaft: Handle<Image>,
    pub stone_col_collar: Handle<Image>,
    pub stone_col_base: Handle<Image>,
    pub olive_steel_panel: Handle<Image>,
    pub hud_cable_seam: Handle<Image>,

    // --- v3 Etched Metallic Icons (2x4 sheet, transparent alpha) ---
    pub icon_monitor: Handle<Image>,
    pub icon_speaker: Handle<Image>,
    pub icon_chat: Handle<Image>,
    pub icon_supply_flag: Handle<Image>,
    pub icon_coins: Handle<Image>,
    pub icon_barracks: Handle<Image>,
    pub icon_keyboard: Handle<Image>,
    pub icon_globe: Handle<Image>,
}

fn decode_embedded_png(bytes: &[u8]) -> Image {
    let rgba = image::load_from_memory(bytes)
        .expect("embedded remaster UI PNG must decode cleanly")
        .to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut img = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba.into_raw(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::linear();
    img
}

fn make_rgba_image(width: u32, height: u32, data: Vec<u8>) -> Image {
    let mut img = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::linear();
    img
}

/// Build a 9-sliced `ImageNode` for modular riveted gunmetal plates (`panel_frame`).
#[allow(dead_code)]
pub fn panel_9slice(handle: Handle<Image>, border_px: f32) -> ImageNode {
    ImageNode {
        image: handle,
        image_mode: NodeImageMode::Sliced(TextureSlicer {
            border: BorderRect::all(border_px),
            center_scale_mode: SliceScaleMode::Stretch,
            sides_scale_mode: SliceScaleMode::Stretch,
            max_corner_scale: 1.0,
        }),
        ..default()
    }
}

/// Build a 9-sliced `ImageNode` for sleek horizontal pill strips (`pill_bar`).
#[allow(dead_code)]
pub fn pill_9slice(handle: Handle<Image>, side_px: f32, cap_px: f32) -> ImageNode {
    ImageNode {
        image: handle,
        image_mode: NodeImageMode::Sliced(TextureSlicer {
            border: BorderRect::axes(side_px, cap_px),
            center_scale_mode: SliceScaleMode::Stretch,
            sides_scale_mode: SliceScaleMode::Stretch,
            max_corner_scale: 1.0,
        }),
        ..default()
    }
}

/// Build a 9-sliced `ImageNode` for riveted bronze or crimson menu plaques.
#[allow(dead_code)]
pub fn plaque_9slice(handle: Handle<Image>, side_px: f32, cap_px: f32) -> ImageNode {
    pill_9slice(handle, side_px, cap_px)
}

/// Build a 9-sliced `ImageNode` for the classical carved limestone cornice (`stone_cornice_bar`).
#[allow(dead_code)]
pub fn cornice_9slice(handle: Handle<Image>, side_px: f32, cap_px: f32) -> ImageNode {
    pill_9slice(handle, side_px, cap_px)
}

impl RemasterArt {
    pub fn load(images: &mut Assets<Image>) -> Self {
        macro_rules! embed {
            ($file:literal) => {
                images.add(decode_embedded_png(include_bytes!(concat!("art/", $file))))
            };
        }

        let pillar_bytes: &[u8] = include_bytes!("art/menu_pillar.png");
        let emblem_bytes: &[u8] = include_bytes!("art/menu_emblem.png");
        let cornice_bytes: &[u8] = include_bytes!("art/stone_cornice_bar.png");
        let column_bytes: &[u8] = include_bytes!("art/stone_column_vert.png");
        Self {
            // Main Menu
            menu_pillar: images.add(decode_embedded_png(pillar_bytes)),
            menu_cornice_cap: images.add(build_menu_cornice_cap(pillar_bytes)),
            menu_separator_bar: images.add(build_menu_separator_bar(pillar_bytes)),
            menu_emblem: images.add(build_menu_emblem_with_aperture(emblem_bytes)),
            btn_plaque_normal: embed!("btn_plaque_normal.png"),
            btn_plaque_hover: embed!("btn_plaque_hover.png"),
            btn_quit_normal: embed!("btn_quit_normal.png"),
            btn_quit_hover: embed!("btn_quit_hover.png"),
            dropdown_caret: images.add(build_dropdown_caret()),

            // Tactical Battle HUD Chrome
            minimap_housing: embed!("minimap_housing.png"),
            minimap_aperture: MinimapAperture::default(),
            center_console: embed!("center_console.png"),
            action_console: embed!("action_console.png"),
            slot_recessed: embed!("slot_recessed.png"),
            slot_active: embed!("slot_active.png"),
            round_btn_normal: embed!("round_btn_normal.png"),
            round_btn_hover: embed!("round_btn_hover.png"),
            portrait_frame: embed!("portrait_frame.png"),
            pill_bar: embed!("pill_bar.png"),
            star_medallion: embed!("star_medallion.png"),
            panel_frame: embed!("panel_frame.png"),
            formation_btn_base: embed!("formation_btn_base.png"),

            // Etched Metallic Icons
            icon_objectives: embed!("icon_objectives.png"),
            icon_settings: embed!("icon_settings.png"),
            icon_encyclopedia: embed!("icon_encyclopedia.png"),
            icon_power: embed!("icon_power.png"),
            icon_ping: embed!("icon_ping.png"),
            icon_camera: embed!("icon_camera.png"),
            icon_wrench: embed!("icon_wrench.png"),
            icon_pause: embed!("icon_pause.png"),
            icon_supply: embed!("icon_supply.png"),
            icon_ammo: embed!("icon_ammo.png"),
            icon_steel: embed!("icon_steel.png"),
            icon_infantry: embed!("icon_infantry.png"),
            icon_armor: embed!("icon_armor.png"),
            icon_truck: embed!("icon_truck.png"),
            icon_chevrons: embed!("icon_chevrons.png"),
            icon_skull: embed!("icon_skull.png"),

            // Procedural Antique-Gold Dot-Grid Formation Icons
            icon_form_line: images.add(build_formation_dots_image(64, FormationDots::Line)),
            icon_form_column: images.add(build_formation_dots_image(64, FormationDots::Column)),
            icon_form_wedge: images.add(build_formation_dots_image(64, FormationDots::Wedge)),

            // v3 Authentic Full-Width A&A Remaster Chrome & Handset Minimap
            minimap_handset_housing: embed!("minimap_handset_housing.png"),
            minimap_handset_aperture: MINIMAP_HANDSET_APERTURE,
            stone_cornice_bar: images.add(decode_embedded_png(cornice_bytes)),
            stone_cornice_crown: images.add(crop_rgba_region(cornice_bytes, 166, 4, 596, 61)),
            stone_cornice_dentil: images.add(crop_rgba_region(cornice_bytes, 166, 146, 596, 60)),
            stone_cornice_pilaster: images.add(crop_rgba_region(cornice_bytes, 42, 66, 64, 79)),
            stone_column_vert: images.add(decode_embedded_png(column_bytes)),
            stone_col_capital: images.add(crop_rgba_region(column_bytes, 3, 1, 163, 135)),
            stone_col_shaft: images.add(build_seamless_column_shaft(column_bytes)),
            stone_col_collar: images.add(crop_rgba_region(column_bytes, 31, 328, 106, 32)),
            stone_col_base: images.add(crop_rgba_region(column_bytes, 7, 557, 155, 88)),
            olive_steel_panel: embed!("olive_steel_panel.png"),
            hud_cable_seam: embed!("hud_cable_seam.png"),

            // v3 Etched Metallic Icons (2x4 sheet)
            icon_monitor: embed!("icon_monitor.png"),
            icon_speaker: embed!("icon_speaker.png"),
            icon_chat: embed!("icon_chat.png"),
            icon_supply_flag: embed!("icon_supply_flag.png"),
            icon_coins: embed!("icon_coins.png"),
            icon_barracks: embed!("icon_barracks.png"),
            icon_keyboard: embed!("icon_keyboard.png"),
            icon_globe: embed!("icon_globe.png"),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum FormationDots {
    /// Two horizontal rows of 3 antique-gold brass pips (wide front line).
    Line,
    /// Three stacked rows of 2 antique-gold brass pips (march column).
    Column,
    /// Forward-pointing triangular chevron of 6 antique-gold brass pips (wedge assault).
    Wedge,
}

/// High-DPI procedural antique-gold metallic dot-grid formation icon (64x64 RGBA).
fn build_formation_dots_image(size: u32, kind: FormationDots) -> Image {
    let mut data = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let dots: &[(f32, f32)] = match kind {
        FormationDots::Line => &[
            (0.24, 0.36), (0.50, 0.36), (0.76, 0.36),
            (0.24, 0.64), (0.50, 0.64), (0.76, 0.64),
        ],
        FormationDots::Column => &[
            (0.36, 0.24), (0.64, 0.24),
            (0.36, 0.50), (0.64, 0.50),
            (0.36, 0.76), (0.64, 0.76),
        ],
        FormationDots::Wedge => &[
            (0.50, 0.24),
            (0.36, 0.50), (0.64, 0.50),
            (0.22, 0.76), (0.50, 0.76), (0.78, 0.76),
        ],
    };
    let r_dot = s * 0.088;
    let r_shadow = r_dot + s * 0.028;

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let mut acc_r = 0.0f32;
            let mut acc_g = 0.0f32;
            let mut acc_b = 0.0f32;
            let mut acc_a = 0.0f32;

            for &(nx, ny) in dots {
                let cx = nx * s;
                let cy = ny * s;
                // Subtle drop shadow slightly below-right
                let sdx = fx - (cx + 1.0);
                let sdy = fy - (cy + 1.5);
                let sdist = (sdx * sdx + sdy * sdy).sqrt();
                if sdist < r_shadow {
                    let sa = ((r_shadow - sdist) / (r_shadow - r_dot + 1.5)).clamp(0.0, 1.0) * 0.58;
                    let src_a = sa * (1.0 - acc_a);
                    acc_a += src_a;
                }
                // Metallic domed antique-gold dot
                let dx = fx - cx;
                let dy = fy - cy;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist < r_dot + 1.0 {
                    let aa = (r_dot + 0.5 - dist).clamp(0.0, 1.0);
                    let lx = (dx + r_dot * 0.35) / r_dot;
                    let ly = (dy + r_dot * 0.38) / r_dot;
                    let sheen = (1.0 - (lx * lx + ly * ly).sqrt() * 0.72).clamp(0.0, 1.0);
                    let rim = (dist / r_dot).clamp(0.0, 1.0);
                    let dr = (158.0 + 90.0 * sheen) * (1.0 - 0.25 * rim * rim);
                    let dg = (126.0 + 96.0 * sheen) * (1.0 - 0.28 * rim * rim);
                    let db = (54.0 + 88.0 * sheen) * (1.0 - 0.34 * rim * rim);
                    let inv = 1.0 - aa;
                    acc_r = dr * aa + acc_r * inv;
                    acc_g = dg * aa + acc_g * inv;
                    acc_b = db * aa + acc_b * inv;
                    acc_a = aa + acc_a * inv;
                }
            }

            let idx = ((y * size + x) * 4) as usize;
            data[idx] = acc_r.clamp(0.0, 255.0) as u8;
            data[idx + 1] = acc_g.clamp(0.0, 255.0) as u8;
            data[idx + 2] = acc_b.clamp(0.0, 255.0) as u8;
            data[idx + 3] = (acc_a * 255.0).clamp(0.0, 255.0) as u8;
        }
    }

    make_rgba_image(size, size, data)
}

/// Decode `menu_emblem.png` and punch a clean transparent aperture inside the
/// circular compass bezel by BFS flood-filling only the dark placeholder interior
/// from its center. Preserves the golden `AXIS & ALLIES` letters, their dark
/// metallic bevel edges, the compass pointers, and all 5 flags.
fn build_menu_emblem_with_aperture(emblem_bytes: &[u8]) -> Image {
    let src = image::load_from_memory(emblem_bytes)
        .expect("embedded menu_emblem.png must decode")
        .to_rgba8();
    let (w, h) = (src.width(), src.height());
    let mut data = src.into_raw();

    let cx = MENU_EMBLEM_GLOBE_CX * w as f32;
    let cy = MENU_EMBLEM_GLOBE_CY * h as f32;
    let rx = MENU_EMBLEM_GLOBE_RX * w as f32;
    let ry = MENU_EMBLEM_GLOBE_RY * h as f32;

    let count = (w * h) as usize;
    let mut visited = vec![false; count];
    let mut hole = vec![false; count];
    let mut queue = std::collections::VecDeque::new();

    let sx = (cx.round() as i32).clamp(0, w as i32 - 1);
    let sy = (cy.round() as i32).clamp(0, h as i32 - 1);
    let start_idx = (sy as u32 * w + sx as u32) as usize;
    visited[start_idx] = true;
    queue.push_back((sx, sy));

    let in_ellipse = |x: i32, y: i32, scale: f32| -> bool {
        let dx = (x as f32 + 0.5 - cx) / (rx * scale);
        let dy = (y as f32 + 0.5 - cy) / (ry * scale);
        dx * dx + dy * dy <= 1.0
    };

    while let Some((x, y)) = queue.pop_front() {
        let idx = (y as u32 * w + x as u32) as usize;
        let p = &data[idx * 4..idx * 4 + 4];
        let max_c = p[0].max(p[1]).max(p[2]);
        if max_c >= 26 || !in_ellipse(x, y, 1.015) {
            continue;
        }
        hole[idx] = true;
        for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
            if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                continue;
            }
            let nidx = (ny as u32 * w + nx as u32) as usize;
            if !visited[nidx] {
                visited[nidx] = true;
                queue.push_back((nx, ny));
            }
        }
    }

    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let idx = (y as u32 * w + x as u32) as usize;
            if hole[idx] {
                data[idx * 4 + 3] = 0;
            } else if in_ellipse(x, y, 1.015) {
                // Feather 1px boundary pixels adjacent to the punched hole so the
                // spinning Earth blends smoothly behind the bronze bezel & lettering.
                let adj_hole = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
                    .into_iter()
                    .any(|(nx, ny)| {
                        nx >= 0
                            && ny >= 0
                            && nx < w as i32
                            && ny < h as i32
                            && hole[(ny as u32 * w + nx as u32) as usize]
                    });
                if adj_hole {
                    let p = &mut data[idx * 4..idx * 4 + 4];
                    let lum = p[0] as f32 * 0.299 + p[1] as f32 * 0.587 + p[2] as f32 * 0.114;
                    let keep = ((lum - 18.0) / 40.0).clamp(0.0, 1.0);
                    p[3] = (p[3] as f32 * keep).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    make_rgba_image(w, h, data)
}

/// Crop the sculpted classical limestone cornice + twin corbels from `menu_pillar.png` (`330x114`),
/// cutting out the inner dark slate panel (`56 < x < 273, y > 76`) so the translucent smoky glass
/// shaft shines cleanly right beneath the cornice dentils.
fn build_menu_cornice_cap(pillar_bytes: &[u8]) -> Image {
    let src = image::load_from_memory(pillar_bytes)
        .expect("embedded menu_pillar.png must decode")
        .to_rgba8();
    let w = src.width().min(330);
    let h = src.height().min(114);
    let mut data = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let mut px = src.get_pixel(x, y).0;
            if y >= 74 {
                // Distance inward from inner cutout edges (cutout spans x in 56..273, y > 76).
                let left_fade = if x >= 53 { ((x - 53) as f32 / 3.0).clamp(0.0, 1.0) } else { 0.0 };
                let right_fade = if x <= 276 { ((276 - x) as f32 / 3.0).clamp(0.0, 1.0) } else { 0.0 };
                let horz_cut = left_fade.min(right_fade);
                let vert_cut = ((y - 74) as f32 / 2.0).clamp(0.0, 1.0);
                let keep = 1.0 - horz_cut * vert_cut;
                px[3] = (px[3] as f32 * keep).round().clamp(0.0, 255.0) as u8;
            }
            if y >= 111 {
                let bot_keep = ((h - y) as f32 / 3.0).clamp(0.0, 1.0);
                px[3] = (px[3] as f32 * bot_keep).round().clamp(0.0, 255.0) as u8;
            }
            let idx = ((y * w + x) * 4) as usize;
            data[idx..idx + 4].copy_from_slice(&px);
        }
    }
    make_rgba_image(w, h, data)
}

/// Crop a rectangular RGBA region `[x0..x0+w, y0..y0+h]` from an embedded PNG.
fn crop_rgba_region(bytes: &[u8], x0: u32, y0: u32, w: u32, h: u32) -> Image {
    let src = image::load_from_memory(bytes)
        .expect("embedded architectural PNG must decode")
        .to_rgba8();
    let max_x = src.width().saturating_sub(1);
    let max_y = src.height().saturating_sub(1);
    let mut data = vec![0u8; (w * h * 4) as usize];
    for dy in 0..h {
        let sy = (y0 + dy).min(max_y);
        for dx in 0..w {
            let sx = (x0 + dx).min(max_x);
            let px = src.get_pixel(sx, sy).0;
            let idx = ((dy * w + dx) * 4) as usize;
            data[idx..idx + 4].copy_from_slice(&px);
        }
    }
    make_rgba_image(w, h, data)
}

/// Derive a vertically seamless straight fluted stone column shaft (`94x160`)
/// from `stone_column_vert.png` (`y = 156..316`), blending the 8 overflow rows
/// (`y = 316..324`) into the top 8 rows so vertical tiling has no visible seam.
fn build_seamless_column_shaft(column_bytes: &[u8]) -> Image {
    let src = image::load_from_memory(column_bytes)
        .expect("embedded stone_column_vert.png must decode")
        .to_rgba8();
    let x0 = 37u32;
    let y0 = 156u32;
    let w = 94u32;
    let h = 160u32;
    let blend_rows = 8u32;
    let mut data = vec![0u8; (w * h * 4) as usize];
    for dy in 0..h {
        for dx in 0..w {
            let sx = x0 + dx;
            let p_main = src.get_pixel(sx, y0 + dy).0;
            let px = if dy < blend_rows {
                // Smoothly transition from row y0+h+dy (continuation after bottom) to y0+dy
                let t = (dy + 1) as f32 / (blend_rows + 1) as f32;
                let p_wrap = src.get_pixel(sx, y0 + h + dy).0;
                [
                    (p_wrap[0] as f32 * (1.0 - t) + p_main[0] as f32 * t).round().clamp(0.0, 255.0) as u8,
                    (p_wrap[1] as f32 * (1.0 - t) + p_main[1] as f32 * t).round().clamp(0.0, 255.0) as u8,
                    (p_wrap[2] as f32 * (1.0 - t) + p_main[2] as f32 * t).round().clamp(0.0, 255.0) as u8,
                    (p_wrap[3] as f32 * (1.0 - t) + p_main[3] as f32 * t).round().clamp(0.0, 255.0) as u8,
                ]
            } else {
                p_main
            };
            let idx = ((dy * w + dx) * 4) as usize;
            data[idx..idx + 4].copy_from_slice(&px);
        }
    }
    make_rgba_image(w, h, data)
}

/// Crop the sculpted overhanging stone + bronze separator bar (`y = 417..445`, `330x28`)
/// from `menu_pillar.png`, gently feathering the top/bottom 1px rows.
fn build_menu_separator_bar(pillar_bytes: &[u8]) -> Image {
    let src = image::load_from_memory(pillar_bytes)
        .expect("embedded menu_pillar.png must decode")
        .to_rgba8();
    let w = src.width().min(330);
    let y0 = 417u32;
    let h = 28u32;
    let mut data = vec![0u8; (w * h * 4) as usize];
    for dy in 0..h {
        let sy = (y0 + dy).min(src.height().saturating_sub(1));
        let edge_fade = if dy == 0 || dy == h - 1 { 0.75 } else { 1.0 };
        for x in 0..w {
            let mut px = src.get_pixel(x, sy).0;
            px[3] = (px[3] as f32 * edge_fade).round().clamp(0.0, 255.0) as u8;
            let idx = ((dy * w + x) * 4) as usize;
            data[idx..idx + 4].copy_from_slice(&px);
        }
    }
    make_rgba_image(w, h, data)
}

/// Crisp `16x16` RGBA anti-aliased antique-gold downward dropdown caret with 1px dark shadow.
fn build_dropdown_caret() -> Image {
    let size = 16u32;
    let mut data = vec![0u8; (size * size * 4) as usize];
    let top_y = 4.5f32;
    let bot_y = 11.5f32;
    let cx = 8.0f32;
    let half_w = 5.0f32;

    let sdf_tri = |px: f32, py: f32| -> f32 {
        if py < top_y - 1.5 || py > bot_y + 1.5 {
            return 2.0;
        }
        let t = ((py - top_y) / (bot_y - top_y)).clamp(0.0, 1.0);
        let span = half_w * (1.0 - t);
        let dx = (px - cx).abs() - span;
        let dy_top = top_y - py;
        let dy_bot = py - bot_y;
        dx.max(dy_top).max(dy_bot)
    };

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let sd_main = sdf_tri(fx, fy);
            let sd_shad = sdf_tri(fx, fy - 1.0);

            let a_main = (0.5 - sd_main).clamp(0.0, 1.0);
            let a_shad = ((0.5 - sd_shad).clamp(0.0, 1.0)) * 0.72;

            let t_grad = ((fy - top_y) / (bot_y - top_y)).clamp(0.0, 1.0);
            let gr = 235.0 + (185.0 - 235.0) * t_grad;
            let gg = 204.0 + (148.0 - 204.0) * t_grad;
            let gb = 120.0 + (72.0 - 120.0) * t_grad;

            let out_a = a_main + a_shad * (1.0 - a_main);
            let (out_r, out_g, out_b) = if out_a > 1e-4 {
                (
                    (gr * a_main) / out_a,
                    (gg * a_main) / out_a,
                    (gb * a_main) / out_a,
                )
            } else {
                (0.0, 0.0, 0.0)
            };

            let idx = ((y * size + x) * 4) as usize;
            data[idx] = out_r.round().clamp(0.0, 255.0) as u8;
            data[idx + 1] = out_g.round().clamp(0.0, 255.0) as u8;
            data[idx + 2] = out_b.round().clamp(0.0, 255.0) as u8;
            data[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    make_rgba_image(size, size, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formation_dot_images_build_at_expected_size() {
        for kind in [FormationDots::Line, FormationDots::Column, FormationDots::Wedge] {
            let img = build_formation_dots_image(64, kind);
            assert_eq!(img.width(), 64);
            assert_eq!(img.height(), 64);
        }
    }

    #[test]
    fn embedded_pngs_decode_cleanly() {
        let samples: &[&[u8]] = &[
            include_bytes!("art/menu_pillar.png"),
            include_bytes!("art/menu_emblem.png"),
            include_bytes!("art/minimap_housing.png"),
            include_bytes!("art/center_console.png"),
            include_bytes!("art/action_console.png"),
            include_bytes!("art/slot_recessed.png"),
            include_bytes!("art/icon_supply.png"),
            include_bytes!("art/minimap_handset_housing.png"),
            include_bytes!("art/stone_cornice_bar.png"),
            include_bytes!("art/stone_column_vert.png"),
            include_bytes!("art/olive_steel_panel.png"),
            include_bytes!("art/hud_cable_seam.png"),
            include_bytes!("art/icon_monitor.png"),
            include_bytes!("art/icon_speaker.png"),
            include_bytes!("art/icon_chat.png"),
            include_bytes!("art/icon_supply_flag.png"),
            include_bytes!("art/icon_coins.png"),
            include_bytes!("art/icon_barracks.png"),
            include_bytes!("art/icon_keyboard.png"),
            include_bytes!("art/icon_globe.png"),
        ];
        for bytes in samples {
            let img = decode_embedded_png(bytes);
            assert!(img.width() > 0 && img.height() > 0);
        }
    }

    #[test]
    fn menu_cornice_cap_is_transparent_in_inner_cutout_and_opaque_on_cornice_and_corbels() {
        let bytes = include_bytes!("art/menu_pillar.png");
        let img = build_menu_cornice_cap(bytes);
        assert_eq!(img.width(), 330);
        assert_eq!(img.height(), 114);
        let raw = img.data.as_ref().expect("cornice pixel buffer");
        let alpha = |x: u32, y: u32| raw[((y * 330 + x) * 4 + 3) as usize];
        assert!(alpha(165, 20) > 200, "top cornice must be opaque");
        assert!(alpha(38, 90) > 200, "left carved corbel must be opaque");
        assert!(alpha(290, 90) > 200, "right carved corbel must be opaque");
        assert_eq!(alpha(165, 96), 0, "inner slate cutout must be fully transparent");
    }

    #[test]
    fn menu_emblem_aperture_is_transparent_while_flags_and_letters_stay_opaque() {
        let img = build_menu_emblem_with_aperture(include_bytes!("art/menu_emblem.png"));
        let w = img.width();
        let h = img.height();
        assert_eq!((w, h), (640, 434));
        let raw = img.data.as_ref().expect("emblem pixels");
        let alpha = |x: u32, y: u32| raw[((y * w + x) * 4 + 3) as usize];
        let cx = (MENU_EMBLEM_GLOBE_CX * w as f32).round() as u32;
        let cy = (MENU_EMBLEM_GLOBE_CY * h as f32).round() as u32;
        assert_eq!(alpha(cx, cy), 0, "globe aperture center must be transparent");
        assert!(alpha(cx, cy - 122) > 200, "top compass bezel rim must stay opaque");
        // Verify sculpted gold "AXIS" / "ALLIES" lettering in lower center stays opaque.
        assert!(
            (0..20).any(|dy| alpha(cx, (h as f32 * 0.72) as u32 + dy) > 200),
            "gold AXIS & ALLIES lettering must stay opaque"
        );
        // Spot-check Soviet (far left), UK (mid left), USA (inner left), Germany (inner right), Japan (far right)
        for (label, fx, fy) in [
            ("USSR", 0.08, 0.48),
            ("UK", 0.16, 0.46),
            ("USA", 0.25, 0.40),
            ("GER", 0.78, 0.44),
            ("JPN", 0.90, 0.46),
        ] {
            let x = (fx * w as f32).round() as u32;
            let y = (fy * h as f32).round() as u32;
            assert!(alpha(x, y) > 200, "{label} flag at ({x},{y}) must be opaque");
        }
    }

    #[test]
    fn menu_separator_bar_and_dropdown_caret_build_cleanly() {
        let bytes = include_bytes!("art/menu_pillar.png");
        let sep = build_menu_separator_bar(bytes);
        assert_eq!(sep.width(), 330);
        assert_eq!(sep.height(), 28);
        let sraw = sep.data.as_ref().expect("separator pixel buffer");
        assert!(sraw[((14 * 330 + 165) * 4 + 3) as usize] > 200, "separator center must be opaque");
        assert_eq!(sraw[((14 * 330 + 4) * 4 + 3) as usize], 0, "separator left overhang must be transparent");

        let caret = build_dropdown_caret();
        assert_eq!(caret.width(), 16);
        assert_eq!(caret.height(), 16);
        let craw = caret.data.as_ref().expect("caret pixel buffer");
        let mid_idx = (8 * 16 + 8) * 4;
        assert!(craw[mid_idx + 3] > 200, "caret center must be opaque");
        assert!(craw[mid_idx] > 180 && craw[mid_idx + 1] > 140, "caret must be antique gold");
    }

    #[test]
    fn default_minimap_aperture_is_normalized() {
        for ap in [MinimapAperture::default(), MINIMAP_HANDSET_APERTURE] {
            assert!((0.0..=1.0).contains(&ap.diamond_cx));
            assert!((0.0..=1.0).contains(&ap.diamond_cy));
            assert!(ap.diamond_half_diag > 0.1 && ap.diamond_half_diag < 0.6);
        }
        for s in MINIMAP_HANDSET_SOCKETS {
            assert!((0.0..=1.0).contains(&s.cx));
            assert!((0.0..=1.0).contains(&s.cy));
            assert!(s.r > 0.02 && s.r < 0.15);
        }
    }

    #[test]
    fn derived_architectural_cornice_and_column_pieces_match_expected_dims_and_opacity() {
        let cornice = include_bytes!("art/stone_cornice_bar.png");
        let column = include_bytes!("art/stone_column_vert.png");
        let center_alpha = |img: &Image| -> u8 {
            let raw = img.data.as_ref().expect("pixel data present");
            let idx = (((img.height() / 2) * img.width() + (img.width() / 2)) * 4 + 3) as usize;
            raw[idx]
        };

        let crown = crop_rgba_region(cornice, 166, 4, 596, 61);
        assert_eq!((crown.width(), crown.height()), (596, 61));
        assert!(center_alpha(&crown) > 220);

        let dentil = crop_rgba_region(cornice, 166, 146, 596, 60);
        assert_eq!((dentil.width(), dentil.height()), (596, 60));
        assert!(center_alpha(&dentil) > 220);

        let pilaster = crop_rgba_region(cornice, 42, 66, 64, 79);
        assert_eq!((pilaster.width(), pilaster.height()), (64, 79));
        assert!(center_alpha(&pilaster) > 220);

        let cap = crop_rgba_region(column, 3, 1, 163, 135);
        assert_eq!((cap.width(), cap.height()), (163, 135));
        assert!(center_alpha(&cap) > 220);

        let shaft = build_seamless_column_shaft(column);
        assert_eq!((shaft.width(), shaft.height()), (94, 160));
        assert!(center_alpha(&shaft) > 220);

        let collar = crop_rgba_region(column, 31, 328, 106, 32);
        assert_eq!((collar.width(), collar.height()), (106, 32));
        assert!(center_alpha(&collar) > 220);

        let base = crop_rgba_region(column, 7, 557, 155, 88);
        assert_eq!((base.width(), base.height()), (155, 88));
        assert!(center_alpha(&base) > 220);
    }
}
