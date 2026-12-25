//! AAA Tactile Remaster Front-End Menus, Single Player Pillar, Custom Skirmish
//! Staging, Loading Screen, Pause Menu, Modal Dialogs, and Post-Battle Scoring
//! Screen.
//!
//! Preserves 100% of original Axis & Allies (2004) spatial anchors, button
//! groupings, left/right column ownership, and native command routing while
//! elevating every panel with weathered gunmetal, brushed antique brass, carved
//! limestone, and halo-free etched icons (`RemasterArt`).

use super::art::{self, RemasterArt};
use super::settings::SettingsTab;
use super::theme::{self, ModernFonts};
use super::{ModernUiBlocksWorld, ModernUiState, modern_replaces_legacy};
use crate::ui::front::{Front, Page};
use crate::ui::render::UiDraw;
use crate::visual_settings::VisualSettings;
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite::{BorderRect, SliceScaleMode, TextureSlicer};
use bevy::ui::widget::NodeImageMode;
use bevy::window::PrimaryWindow;

// Warm antique ivory, carved limestone & weathered gunmetal accents layered over RemasterArt chrome.
pub(super) const TEXT_IVORY: Color = Color::srgb(0.955, 0.922, 0.835);
pub(super) const TEXT_IVORY_BRIGHT: Color = Color::srgb(1.0, 0.968, 0.865);
pub(super) const TEXT_WARM_SUB: Color = Color::srgb(0.795, 0.745, 0.625);
pub(super) const ROW_WELL_EVEN: Color = Color::srgba(0.105, 0.112, 0.120, 0.78);
pub(super) const ROW_WELL_ODD: Color = Color::srgba(0.072, 0.078, 0.086, 0.82);
pub(super) const ROW_BORDER_STEEL: Color = Color::srgba(0.420, 0.445, 0.475, 0.25);
const ROW_BORDER_BRONZE: Color = Color::srgba(0.680, 0.555, 0.305, 0.34);
pub(super) const STONE_TRIM_LIGHT: Color = Color::srgb(0.745, 0.720, 0.665);
pub(super) const STONE_TRIM_MID: Color = Color::srgb(0.555, 0.532, 0.488);
pub(super) const STONE_TRIM_DARK: Color = Color::srgb(0.240, 0.230, 0.210);
pub(super) const STAGING_FIELD_BRONZE: Color = Color::srgba(0.240, 0.190, 0.130, 0.92);
const STAGING_FIELD_BRONZE_HOVER: Color = Color::srgba(0.320, 0.255, 0.165, 0.96);
pub(super) const STAGING_FIELD_STEEL: Color = Color::srgba(0.115, 0.124, 0.134, 0.92);
const STAGING_FIELD_STEEL_HOVER: Color = Color::srgba(0.185, 0.194, 0.206, 0.96);
const TINT_NORMAL: Color = Color::WHITE;
const TINT_HOVER_LIT: Color = Color::srgb(1.10, 1.07, 1.00);
const TINT_PRESSED: Color = Color::srgb(0.84, 0.80, 0.72);
const TINT_PILL_SUBTLE: Color = Color::srgba(0.96, 0.94, 0.90, 0.90);
pub(super) const TINT_DIMMED: Color = Color::srgba(0.62, 0.60, 0.56, 0.65);

pub(super) const fn text_shadow_crisp() -> TextShadow {
    TextShadow {
        offset: Vec2::new(0.0, 1.6),
        color: Color::srgba(0.0, 0.0, 0.0, 0.90),
    }
}

pub(super) const fn text_shadow_soft() -> TextShadow {
    TextShadow {
        offset: Vec2::new(0.0, 1.1),
        color: Color::srgba(0.0, 0.0, 0.0, 0.82),
    }
}

fn sliced_image(
    images: &Assets<Image>,
    handle: &Handle<Image>,
    frac_x: f32,
    frac_y: f32,
    max_corner_scale: f32,
) -> ImageNode {
    let (w, h) = images
        .get(handle)
        .map(|img| (img.width().max(16) as f32, img.height().max(16) as f32))
        .unwrap_or((256.0, 256.0));
    let bx = (w * frac_x).clamp(6.0, w * 0.42);
    let by = (h * frac_y).clamp(6.0, h * 0.42);
    ImageNode {
        image: handle.clone(),
        image_mode: NodeImageMode::Sliced(TextureSlicer {
            border: BorderRect::axes(bx, by),
            center_scale_mode: SliceScaleMode::Stretch,
            sides_scale_mode: SliceScaleMode::Stretch,
            max_corner_scale,
        }),
        ..default()
    }
}

pub(super) fn panel_plate(images: &Assets<Image>, art: &RemasterArt, max_corner_scale: f32) -> ImageNode {
    sliced_image(images, &art.panel_frame, 0.19, 0.19, max_corner_scale)
}

fn pill_plate(images: &Assets<Image>, art: &RemasterArt, max_corner_scale: f32) -> ImageNode {
    sliced_image(images, &art.pill_bar, 0.155, 0.35, max_corner_scale)
}

pub(super) fn plaque_plate(images: &Assets<Image>, handle: &Handle<Image>, max_corner_scale: f32) -> ImageNode {
    sliced_image(images, handle, 0.12, 0.36, max_corner_scale)
}

pub(super) fn slot_plate(images: &Assets<Image>, handle: &Handle<Image>, max_corner_scale: f32) -> ImageNode {
    sliced_image(images, handle, 0.21, 0.21, max_corner_scale)
}

// Staging classical architecture constants shared by BOTH top cornice frieze and body columns
// so all 4 pilasters and all 3 fluted limestone columns lock pixel-for-pixel across every viewport.
pub(super) const STAGING_COL_W: f32 = 34.0;
pub(super) const STAGING_CORNICE_CROWN_H: f32 = 22.0;
pub(super) const STAGING_CORNICE_FRIEZE_H: f32 = 38.0;
pub(super) const STAGING_CORNICE_FRIEZE_BORDER_Y: f32 = 1.5;
pub(super) const STAGING_CORNICE_DENTIL_H: f32 = 22.0;
const STAGING_TEAM_FORMAT_H: f32 = 26.0;
pub(super) const STAGING_RIGHT_WING_PCT: f32 = 27.5;
pub(super) const STAGING_RIGHT_WING_MIN_W: f32 = 390.0;

/// Spawn a clean, seamless classical Corinthian fluted column (`capital + tiled shaft + collar + tiled shaft + base`)
/// with zero aspect distortion and zero repeated horizontal rings.
pub(super) fn spawn_classical_column(
    parent: &mut ChildSpawnerCommands,
    art: &RemasterArt,
    col_w: f32,
    collar_top_pct: f32,
) {
    let cap_h = (col_w / art::STONE_COL_CAPITAL_ASPECT).round();
    let base_h = (col_w / art::STONE_COL_BASE_ASPECT).round();
    let shaft_w = (col_w * 0.72).round();
    let collar_w = (col_w * 0.84).round();
    let collar_h = 9.0;

    parent
        .spawn((
            Node {
                width: Val::Px(col_w),
                height: Val::Percent(100.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.068, 0.065, 0.060)),
        ))
        .with_children(|col| {
            // 1. Corinthian acanthus capital (1:1 aspect flush beneath lower dentil rail)
            col.spawn((
                Node {
                    width: Val::Px(col_w),
                    height: Val::Px(cap_h),
                    flex_shrink: 0.0,
                    ..default()
                },
                ImageNode::new(art.stone_col_capital.clone()),
            ));
            // 2. Seamless vertically tiled upper fluted shaft
            col.spawn((
                Node {
                    width: Val::Px(shaft_w),
                    flex_grow: collar_top_pct,
                    flex_basis: Val::Px(0.0),
                    min_height: Val::Px(0.0),
                    ..default()
                },
                ImageNode {
                    image: art.stone_col_shaft.clone(),
                    image_mode: NodeImageMode::Tiled {
                        tile_x: false,
                        tile_y: true,
                        stretch_value: 1.0,
                    },
                    ..default()
                },
            ));
            // 3. Single crisp Greek-key scroll collar aligned with Map Info horizontal seam
            col.spawn((
                Node {
                    width: Val::Px(collar_w),
                    height: Val::Px(collar_h),
                    flex_shrink: 0.0,
                    ..default()
                },
                ImageNode::new(art.stone_col_collar.clone()),
            ));
            // 4. Seamless vertically tiled lower fluted shaft
            col.spawn((
                Node {
                    width: Val::Px(shaft_w),
                    flex_grow: (100.0 - collar_top_pct).max(1.0),
                    flex_basis: Val::Px(0.0),
                    min_height: Val::Px(0.0),
                    ..default()
                },
                ImageNode {
                    image: art.stone_col_shaft.clone(),
                    image_mode: NodeImageMode::Tiled {
                        tile_x: false,
                        tile_y: true,
                        stretch_value: 1.0,
                    },
                    ..default()
                },
            ));
            // 5. Turned torus base & square plinth flush on bottom stone sill
            col.spawn((
                Node {
                    width: Val::Px(col_w),
                    height: Val::Px(base_h),
                    flex_shrink: 0.0,
                    ..default()
                },
                ImageNode::new(art.stone_col_base.clone()),
            ));
        });
}

pub(super) fn spawn_cornice_pilaster(parent: &mut ChildSpawnerCommands, art: &RemasterArt, width: f32) {
    parent.spawn((
        Node {
            width: Val::Px(width),
            height: Val::Percent(100.0),
            flex_shrink: 0.0,
            ..default()
        },
        ImageNode::new(art.stone_cornice_pilaster.clone()),
    ));
}

/// Generate a high-DPI weathered WWII General Staff tactical topographical map
/// blueprint (`size x size` RGBA) with elevation contour lines, military gridlines,
/// cartographic border ticks, and an antique-brass compass rose + center crosshair.
fn build_tactical_map_blueprint_image(size: u32) -> Image {
    let mut data = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let inv_s = 1.0 / s;

    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) * inv_s;
            let v = (y as f32 + 0.5) * inv_s;

            // Soft vignette on weathered dark olive-parchment cartographic paper
            let dx = u - 0.5;
            let dy = v - 0.5;
            let rad = (dx * dx + dy * dy).sqrt() * 1.414;
            let vig = (1.0 - 0.42 * rad * rad).clamp(0.45, 1.0);
            // Subtle deterministic parchment grain
            let hash = (((x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)) >> 13) & 0xFF) as f32 / 255.0;
            let grain = (hash - 0.5) * 6.5;

            let mut r = (34.0 * vig + grain).clamp(0.0, 255.0);
            let mut g = (38.0 * vig + grain).clamp(0.0, 255.0);
            let mut b = (29.0 * vig + grain * 0.8).clamp(0.0, 255.0);

            // Multi-ridge synthetic terrain elevation field -> layered topographical contour rings
            let elev = 0.48 * ((u * 5.2 + 0.4).sin() * (v * 4.6 - 0.3).cos())
                + 0.32 * (((u * 8.5 - v * 6.2) + 1.1).sin())
                + 0.22 * (-(((u - 0.32).powi(2) + (v - 0.36).powi(2)) * 18.0)).exp()
                + 0.25 * (-(((u - 0.70).powi(2) + (v - 0.64).powi(2)) * 15.0)).exp()
                - 0.20 * (-(((u - 0.52).powi(2) + (v - 0.48).powi(2)) * 24.0)).exp();

            // Subtle shaded relief elevation tint
            let relief = (elev * 14.0).clamp(-10.0, 14.0);
            r += relief * 0.85;
            g += relief * 0.95;
            b += relief * 0.55;

            // Crisp thin topographic contour lines
            let contour_phase = (elev * 7.5).fract().abs();
            let contour_dist = contour_phase.min(1.0 - contour_phase);
            if contour_dist < 0.055 {
                let c_alpha = (1.0 - contour_dist / 0.055) * 0.24;
                r = r * (1.0 - c_alpha) + 142.0 * c_alpha;
                g = g * (1.0 - c_alpha) + 132.0 * c_alpha;
                b = b * (1.0 - c_alpha) + 92.0 * c_alpha;
            }

            // Faint river / front-line supply route curve sweeping diagonally across the theater
            let river_y = 0.52 + 0.16 * (u * std::f32::consts::TAU * 0.85 - 0.5).sin();
            let river_d = (v - river_y).abs() * s;
            if river_d < 2.2 {
                let ra = ((2.2 - river_d) / 2.2) * 0.26;
                r = r * (1.0 - ra) + 58.0 * ra;
                g = g * (1.0 - ra) + 98.0 * ra;
                b = b * (1.0 - ra) + 122.0 * ra;
            }

            // Military 8x8 coordinate gridlines
            let gx = (u * 8.0).fract();
            let gy = (v * 8.0).fract();
            let grid_dx = gx.min(1.0 - gx) * (s / 8.0);
            let grid_dy = gy.min(1.0 - gy) * (s / 8.0);
            let grid_d = grid_dx.min(grid_dy);
            if grid_d < 0.85 {
                let ga = (1.0 - grid_d / 0.85) * 0.17;
                r = r * (1.0 - ga) + 178.0 * ga;
                g = g * (1.0 - ga) + 160.0 * ga;
                b = b * (1.0 - ga) + 108.0 * ga;
            }

            // Subtle central tactical crosshair & range circle
            let center_dist = (dx * s).hypot(dy * s);
            let ring_d = (center_dist - s * 0.21).abs();
            if ring_d < 1.1 {
                let ra = (1.0 - ring_d / 1.1) * 0.24;
                r = r * (1.0 - ra) + 214.0 * ra;
                g = g * (1.0 - ra) + 180.0 * ra;
                b = b * (1.0 - ra) + 98.0 * ra;
            }
            let cross_arm = (dx.abs() * s < 0.8 && dy.abs() * s < s * 0.25 && dy.abs() * s > 6.0)
                || (dy.abs() * s < 0.8 && dx.abs() * s < s * 0.25 && dx.abs() * s > 6.0);
            if cross_arm {
                r = r * 0.72 + 210.0 * 0.28;
                g = g * 0.72 + 176.0 * 0.28;
                b = b * 0.72 + 96.0 * 0.28;
            }

            // Antique-brass Compass Rose in upper-right quadrant (cx=0.84, cy=0.22)
            let crx = (u - 0.84) * s;
            let cry = (v - 0.22) * s;
            let cr_dist = crx.hypot(cry);
            let cr_rad = s * 0.085;
            if (cr_dist - cr_rad).abs() < 1.2 {
                let ca = (1.0 - (cr_dist - cr_rad).abs() / 1.2) * 0.62;
                r = r * (1.0 - ca) + 225.0 * ca;
                g = g * (1.0 - ca) + 190.0 * ca;
                b = b * (1.0 - ca) + 105.0 * ca;
            }
            // 4-point compass star needle inside the compass ring
            if cr_dist < cr_rad * 1.15 {
                let ax = crx.abs();
                let ay = cry.abs();
                let in_v_needle = ax < (1.0 - ay / (cr_rad * 1.10)).max(0.0) * (cr_rad * 0.22);
                let in_h_needle = ay < (1.0 - ax / (cr_rad * 0.92)).max(0.0) * (cr_rad * 0.20);
                if in_v_needle || in_h_needle {
                    let north_bright = if cry < 0.0 && in_v_needle { 0.85 } else { 0.55 };
                    r = r * (1.0 - north_bright) + 232.0 * north_bright;
                    g = g * (1.0 - north_bright) + 196.0 * north_bright;
                    b = b * (1.0 - north_bright) + 108.0 * north_bright;
                }
            }

            // Inner cartographic brass hairline border + ruler tick marks
            let edge_px = (x.min(size - 1 - x)).min(y.min(size - 1 - y)) as f32;
            if (edge_px - 5.0).abs() < 0.85 {
                r = r * 0.55 + 195.0 * 0.45;
                g = g * 0.55 + 162.0 * 0.45;
                b = b * 0.55 + 88.0 * 0.45;
            }

            let idx = ((y * size + x) * 4) as usize;
            data[idx] = r.clamp(0.0, 255.0) as u8;
            data[idx + 1] = g.clamp(0.0, 255.0) as u8;
            data[idx + 2] = b.clamp(0.0, 255.0) as u8;
            data[idx + 3] = 255;
        }
    }

    let mut img = Image::new(
        Extent3d {
            width: size,
            height: size,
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

/// Interactive Staging dropdowns (Team Format, Nation, General/Faction, Handicap).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StagingDropdownId {
    TeamFormat,
    Nation(usize),
    Faction(usize),
    Handicap(usize),
    AiSlot(usize),
}

#[derive(Component, Clone, Copy, Debug)]
pub struct StagingDropdownTrigger(pub StagingDropdownId);

#[derive(Component, Clone, Copy, Debug)]
pub struct StagingDropdownOption(pub StagingDropdownId, pub usize);

#[derive(Component)]
pub struct StagingDropdownDismiss;

#[derive(Component)]
pub struct StagingDropdownPopupRoot;

#[derive(Component, Clone, Debug)]
pub enum MenuAction {
    FrontCommand(String),
    WidgetCommand(String, String),
    FocusEditbox(String),
    OpenSettings(SettingsTab),
    CloseMessageBox(String),
    CloseMessageBoxIdx(usize),
    SelectScoreTab(usize),
    SelectScoreStatCol(usize),
    ToggleScoreKingdom(usize),
}

#[derive(Component, Clone, Copy, Debug)]
pub enum MenuBtnVisual {
    Plaque { featured: bool },
    AntiqueBrassPlaque,
    CrimsonPlaque,
    Pill,
    IconSlot { dimmed: bool },
    StagingField { bronze: bool },
    DropdownItem { selected: bool },
    ScoreColHeader { selected: bool },
}

#[derive(Component)]
pub struct ModernMenuRoot;

#[derive(Component)]
pub struct ModernModalRoot;

#[derive(Component)]
pub struct MenuVideoBackdrop;

#[derive(Component)]
pub struct MenuGlobeBackdrop;

#[derive(Component)]
pub struct ScoringGraphHoverCanvas;

#[derive(Component)]
pub struct ScoringGraphCrosshair;

#[derive(Component)]
pub struct ScoringGraphTooltipRoot;

const SCORING_CHART_W: u32 = 1120;
const SCORING_CHART_H: u32 = 260;
const SCORING_CHART_PAD_L: f32 = 10.0;
const SCORING_CHART_PAD_R: f32 = 14.0;
const SCORING_CHART_PAD_T: f32 = 12.0;
const SCORING_CHART_PAD_B: f32 = 10.0;
const SCORING_PLOT_L_FRAC: f32 = SCORING_CHART_PAD_L / SCORING_CHART_W as f32;
const SCORING_PLOT_W_FRAC: f32 =
    (SCORING_CHART_W as f32 - SCORING_CHART_PAD_L - SCORING_CHART_PAD_R) / SCORING_CHART_W as f32;
const SCORING_PLOT_T_PCT: f32 = SCORING_CHART_PAD_T / SCORING_CHART_H as f32 * 100.0;
const SCORING_PLOT_B_PCT: f32 = SCORING_CHART_PAD_B / SCORING_CHART_H as f32 * 100.0;

fn scoring_hover_sample_index(
    norm_u: f32,
    sample_count: usize,
    plot_l_frac: f32,
    plot_w_frac: f32,
) -> Option<usize> {
    if sample_count == 0 || plot_w_frac <= 0.0 || !norm_u.is_finite() || !(0.0..=1.0).contains(&norm_u) {
        return None;
    }
    if sample_count == 1 {
        return Some(0);
    }
    let t = ((norm_u - plot_l_frac) / plot_w_frac).clamp(0.0, 1.0);
    Some(((t * (sample_count - 1) as f32).round() as usize).min(sample_count - 1))
}

#[derive(Resource, Default)]
pub struct ModernMenusRefs {
    screen_root: Option<Entity>,
    lobby_dialog_root: Option<Entity>,
    dropdown_root: Option<Entity>,
    modal_root: Option<Entity>,
    video_backdrop: Option<Entity>,
    globe_backdrop: Option<Entity>,
    map_blueprint: Option<Handle<Image>>,
    scoring_chart_image: Option<Handle<Image>>,
    scoring_chart_sig: Option<u64>,
    scoring_hover_tooltip: Option<Entity>,
    scoring_hover_sample: Option<usize>,
    scoring_hover_sig: Option<u64>,
    open_staging_dropdown: Option<(StagingDropdownId, Rect)>,
    last_screen_sig: Option<u64>,
    last_lobby_dialog_sig: Option<u64>,
    last_dropdown_sig: Option<u64>,
    last_modal_sig: Option<u64>,
}

/// Compute aspect-preserving CSS `object-fit: cover` percentages `(left, top, width, height)`
/// for a full-bleed background video inside a `100% × 100%` clipped container.
fn compute_video_cover_rect(win_w: f32, win_h: f32, vid_w: f32, vid_h: f32) -> (f32, f32, f32, f32) {
    let win_ar = (win_w.max(1.0) / win_h.max(1.0)).max(0.1);
    let vid_ar = (vid_w.max(1.0) / vid_h.max(1.0)).max(0.1);
    if win_ar >= vid_ar {
        let w_pct = 100.0;
        let h_pct = (win_ar / vid_ar) * 100.0;
        let left_pct = 0.0;
        // Slight bias keeping foreground tanks, horizon flags, and sky aircraft all visible.
        let top_pct = -0.46 * (h_pct - 100.0);
        (left_pct, top_pct, w_pct, h_pct)
    } else {
        let h_pct = 100.0;
        let w_pct = (vid_ar / win_ar) * 100.0;
        let left_pct = -0.5 * (w_pct - 100.0);
        let top_pct = 0.0;
        (left_pct, top_pct, w_pct, h_pct)
    }
}

fn apply_video_cover_node(
    node: &mut Node,
    win_w: f32,
    win_h: f32,
    images: &Assets<Image>,
    handle: Option<&Handle<Image>>,
) {
    let (vid_w, vid_h) = handle
        .and_then(|h| images.get(h))
        .map(|img| (img.width().max(1) as f32, img.height().max(1) as f32))
        .unwrap_or((640.0, 480.0));
    let (l, t, w, h) = compute_video_cover_rect(win_w, win_h, vid_w, vid_h);
    let nl = Val::Percent(l);
    let nt = Val::Percent(t);
    let nw = Val::Percent(w);
    let nh = Val::Percent(h);
    if node.left != nl || node.top != nt || node.width != nw || node.height != nh {
        node.left = nl;
        node.top = nt;
        node.width = nw;
        node.height = nh;
    }
}

/// Original `main.tgi` / `singleplayer_menu.tgi` / `multiplayer.tgi` vertical slot coordinates
/// (normalized against the original 758px-tall menu pillar so `Back` sits at the exact same Y as `Quit`).
const PILLAR_REF_H: f32 = 758.0;
const PILLAR_BTN_H: f32 = 40.0;
const PILLAR_QUIT_BACK_T: f32 = 630.0;
const PILLAR_BOTTOM_TRIM_T: f32 = 680.0;

#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
struct PillarGeometry {
    scale: f32,
    sy: f32,
    pillar_w: f32,
    pillar_h: f32,
    shaft_w: f32,
    cornice_h: f32,
    sep_h: f32,
    bottom_zone_h: f32,
    right_margin: f32,
    top_margin: f32,
    emblem_w: f32,
    emblem_h: f32,
    emblem_top: f32,
    plaque_w: f32,
    plaque_h: f32,
    btn_gap: f32,
    group_pad_v: f32,
}

impl PillarGeometry {
    fn py(&self, t_ref: f32) -> f32 {
        (t_ref * self.sy).round()
    }
}

/// Viewport-responsive geometry recreating Original Axis & Allies (`main.tgi`,
/// `singleplayer_menu.tgi`, `multiplayer.tgi`): fixed slot heights across every menu
/// so buttons and `Quit` / `Back` never jump vertically when navigating.
fn compute_pillar_geometry(viewport_w: f32, viewport_h: f32) -> PillarGeometry {
    let vp_h = viewport_h.max(540.0);
    let vp_w = viewport_w.max(640.0);
    let pillar_h = (vp_h * 0.975).clamp(520.0, 1480.0);
    let scale = pillar_h / 1054.0;
    let sy = pillar_h / PILLAR_REF_H;
    let pillar_w = (336.0 * scale).min(vp_w * 0.255).round();
    let shaft_w = (pillar_w * 0.795).round();
    let cornice_h = (pillar_w / art::MENU_CORNICE_CAP_ASPECT).round();
    let sep_h = (pillar_w / art::MENU_SEPARATOR_ASPECT).round();
    let bottom_zone_h = (pillar_h - (PILLAR_BOTTOM_TRIM_T * sy).round()).round().max(48.0);
    let plaque_w = (shaft_w - 20.0 * scale).max(130.0);
    let plaque_h = (PILLAR_BTN_H * sy).round();
    let emblem_h_max = (158.0 * sy).round();
    let emblem_w_max = (pillar_w * 0.95).round();
    let emblem_w = emblem_w_max.min((emblem_h_max * art::MENU_EMBLEM_ASPECT).round());
    let emblem_h = (emblem_w / art::MENU_EMBLEM_ASPECT).round();
    let emblem_top = (38.0 * sy + (emblem_h_max - emblem_h) * 0.5).round();
    PillarGeometry {
        scale,
        sy,
        pillar_w,
        pillar_h,
        shaft_w,
        cornice_h,
        sep_h,
        bottom_zone_h,
        right_margin: (10.0 * scale).round(),
        top_margin: (10.0 * scale).round(),
        emblem_w,
        emblem_h,
        emblem_top,
        plaque_w,
        plaque_h,
        btn_gap: (7.0 * scale).round().max(4.0),
        group_pad_v: (10.0 * scale).round().max(5.0),
    }
}

fn hash_menu_sig(
    front: &Front,
    settings: &VisualSettings,
    state: &ModernUiState,
    open_staging_dd: Option<StagingDropdownId>,
    vp_bucket: (u32, u32),
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(&front.page).hash(&mut h);
    if matches!(front.page, Page::MainMenu | Page::SinglePlayer | Page::Multiplayer | Page::Staging | Page::Lobby | Page::Campaign | Page::Credits | Page::ChooseFilm) {
        vp_bucket.hash(&mut h);
    }
    if front.page == Page::Staging {
        open_staging_dd.hash(&mut h);
    }
    settings.camera_pov.hash(&mut h);
    settings.graphics.hash(&mut h);
    settings.ui.hash(&mut h);
    front.loading_finished().hash(&mut h);
    front.loading_status_text().hash(&mut h);
    if front.page == Page::Loading {
        front.loading_display_info().hash(&mut h);
    }
    if front.page == Page::Lobby {
        front.lan.is_internet().hash(&mut h);
        front.lan.lobby_sort().hash(&mut h);
        front.lan_nickname().hash(&mut h);
        for row in front.lan.lobby_rows(&front.ui) {
            row.hash(&mut h);
        }
    }
    if front.page == Page::Campaign {
        std::mem::discriminant(&front.campaign.screen).hash(&mut h);
        let ch = &front.campaign.missions;
        ch.campaign.hash(&mut h);
        ch.mission.hash(&mut h);
        for c in &ch.campaigns {
            c.ids.hash(&mut h);
            c.state.difficulty.hash(&mut h);
            c.state.states.hash(&mut h);
        }
        front.campaign.choose.campaign.hash(&mut h);
        front.campaign.choose.faction.hash(&mut h);
        front.campaign.choose.factions.len().hash(&mut h);
        crate::campaign::CampaignUi::ready_data().is_some().hash(&mut h);
        let sh = &front.campaign.debriefed;
        sh.result.won.hash(&mut h);
        sh.play_next.hash(&mut h);
        sh.text.hash(&mut h);
        sh.campaign_name.hash(&mut h);
        sh.result.film.hash(&mut h);
        sh.result.objectives.len().hash(&mut h);
    }
    if front.page == Page::Credits {
        front.credits_snapshot().map(|c| c.nodes.len()).hash(&mut h);
    }
    if front.page == Page::Staging {
        let st = &front.custom.state;
        st.networked.hash(&mut h);
        st.local_is_host.hash(&mut h);
        st.local_ready.hash(&mut h);
        st.local_has_kingdom.hash(&mut h);
        st.countdown.hash(&mut h);
        front
            .ui
            .widget("Root/StagingMenu/SaveButton")
            .map(|w| w.flags)
            .hash(&mut h);
        front.ui.editbox_text(crate::net::STAGING_EDIT).hash(&mut h);
        super::lobby::editbox_is_focused(front, crate::net::STAGING_EDIT).hash(&mut h);
        crate::net::staging_chat_to_team(&front.ui).hash(&mut h);
        st.map_name.hash(&mut h);
        st.map_size.hash(&mut h);
        st.team_format.hash(&mut h);
        st.rules.hash(&mut h);
        st.scoring_available.hash(&mut h);
        st.players.hash(&mut h);
        st.can_join_team.hash(&mut h);
        st.teams.len().hash(&mut h);
        for t in &st.teams {
            t.name.hash(&mut h);
            t.kingdoms.len().hash(&mut h);
            for k in &t.kingdoms {
                k.record_name.hash(&mut h);
                k.nation.hash(&mut h);
                k.faction.hash(&mut h);
                k.handicap.hash(&mut h);
                k.closed.hash(&mut h);
                format!("{:?}", k.occupant).hash(&mut h);
            }
        }
        // the newest message is at the front
        for m in front.ui.messages.messages.iter().take(18) {
            m.id.hash(&mut h);
        }
        st.observers.len().hash(&mut h);
    }
    if front.page == Page::Scoring {
        state.scoring_tab.hash(&mut h);
        state.scoring_stat_col.hash(&mut h);
        state.scoring_kingdom_mask.hash(&mut h);
        if let Some(sd) = front.score_data() {
            sd.kingdoms.len().hash(&mut h);
            sd.film.hash(&mut h);
            sd.kind.hash(&mut h);
            sd.networked.hash(&mut h);
            for kd in sd.kingdoms.iter().flatten() {
                kd.snapshots.len().hash(&mut h);
            }
        }
    }
    h.finish()
}

#[allow(clippy::too_many_arguments)]
pub fn sync_modern_menus(
    mut commands: Commands,
    mut refs: ResMut<ModernMenusRefs>,
    mut front: ResMut<Front>,
    draw: Res<UiDraw>,
    mut state: ResMut<ModernUiState>,
    settings: Option<Res<VisualSettings>>,
    fonts: Option<Res<ModernFonts>>,
    art: Option<Res<RemasterArt>>,
    modern_art: Option<Res<theme::ModernArt>>,
    mut images: ResMut<Assets<Image>>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut vid_q: Query<(&mut Node, &mut ImageNode, &mut Visibility), (With<MenuVideoBackdrop>, Without<MenuGlobeBackdrop>)>,
    mut globe_q: Query<(&mut ImageNode, &mut Visibility), (With<MenuGlobeBackdrop>, Without<MenuVideoBackdrop>)>,
) {
    let (Some(settings), Some(fonts), Some(art), Some(modern_art)) = (settings, fonts, art, modern_art) else { return };
    let active = modern_replaces_legacy(&settings, &front, &state);

    let (win_w, win_h) = windows
        .single()
        .map(|w| (w.width().max(1.0), w.height().max(1.0)))
        .unwrap_or((1920.0, 1080.0));
    let scale_div = ui_scale.0.max(0.25);
    let vp_w = win_w / scale_div;
    let vp_h = win_h / scale_div;
    let vp_bucket = ((vp_w / 8.0).round() as u32, (vp_h / 8.0).round() as u32);

    // Respect Escape clearing `state.staging_dropdown_open` in `front.rs`.
    if refs.open_staging_dropdown.is_some() && !state.staging_dropdown_open {
        refs.open_staging_dropdown = None;
    }

    // 1) Full-screen front-end pages (MainMenu, SinglePlayer, Staging, Loading, Scoring).
    //    Hide while the Settings overlay is open so menu text never bleeds behind Settings.
    let show_screen = active && !state.settings_open && !matches!(front.page, Page::Game);
    if front.page != Page::Staging || !show_screen {
        refs.open_staging_dropdown = None;
        state.staging_dropdown_open = false;
    } else {
        state.staging_dropdown_open = refs.open_staging_dropdown.is_some();
    }

    if front.page != Page::Scoring {
        if state.scoring_kingdom_mask != u32::MAX {
            state.scoring_kingdom_mask = u32::MAX;
        }
        refs.scoring_chart_sig = None;
        if let Some(old) = refs.scoring_hover_tooltip.take() {
            commands.entity(old).despawn();
        }
        refs.scoring_hover_sample = None;
        refs.scoring_hover_sig = None;
    }
    if show_screen {
        let open_dd_id = refs.open_staging_dropdown.map(|(id, _)| id);
        let sig = hash_menu_sig(&front, &settings, &state, open_dd_id, vp_bucket);
        if refs.screen_root.is_none() || refs.last_screen_sig != Some(sig) {
            if let Some(old) = refs.screen_root.take() {
                commands.entity(old).despawn();
            }
            if let Some(old) = refs.scoring_hover_tooltip.take() {
                commands.entity(old).despawn();
            }
            refs.scoring_hover_sample = None;
            refs.scoring_hover_sig = None;
            refs.video_backdrop = None;
            refs.globe_backdrop = None;
            let (root, video_node, globe_node) = match front.page {
                Page::MainMenu => spawn_main_menu(
                    &mut commands,
                    &fonts,
                    &art,
                    &images,
                    draw.menu_video.clone(),
                    draw.globe_video.clone(),
                    win_w,
                    win_h,
                    vp_w,
                    vp_h,
                ),
                Page::SinglePlayer => spawn_single_player(
                    &mut commands,
                    &fonts,
                    &art,
                    &images,
                    draw.menu_video.clone(),
                    draw.globe_video.clone(),
                    win_w,
                    win_h,
                    vp_w,
                    vp_h,
                ),
                Page::Multiplayer => spawn_multiplayer(
                    &mut commands,
                    &fonts,
                    &art,
                    &images,
                    draw.menu_video.clone(),
                    draw.globe_video.clone(),
                    win_w,
                    win_h,
                    vp_w,
                    vp_h,
                ),
                Page::Lobby => (super::lobby::spawn_lobby(&mut commands, &fonts, &art, &images, &front), None, None),
                Page::ChooseFilm => (super::dialogs::spawn_choose_film_screen(&mut commands, &fonts, &art), None, None),
                Page::Campaign => {
                    let (r, g) = super::campaign::spawn_campaign_screen(
                        &mut commands,
                        &fonts,
                        &art,
                        &modern_art,
                        &images,
                        &front,
                        draw.globe_video.clone(),
                    );
                    (r, None, g)
                }
                Page::Credits => (super::campaign::spawn_credits_screen(&mut commands, &fonts, &art, &images, &front), None, None),
                Page::Staging => {
                    let map_bp = refs
                        .map_blueprint
                        .get_or_insert_with(|| images.add(build_tactical_map_blueprint_image(256)))
                        .clone();
                    (spawn_staging(&mut commands, &fonts, &art, &images, &front, map_bp, open_dd_id), None, None)
                }
                Page::Loading => (spawn_loading(&mut commands, &fonts, &art, &images, &front), None, None),
                Page::Scoring => (spawn_scoring(&mut commands, &mut refs, &fonts, &art, &mut images, &mut front, &state), None, None),
                _ => unreachable!(),
            };
            refs.screen_root = Some(root);
            refs.video_backdrop = video_node;
            refs.globe_backdrop = globe_node;
            refs.last_screen_sig = Some(sig);
        } else {
            if let Some(vid_ent) = refs.video_backdrop
                && let Ok((mut node, mut img, mut vis)) = vid_q.get_mut(vid_ent)
            {
                if let Some(handle) = &draw.menu_video {
                    if img.image != *handle {
                        img.image = handle.clone();
                    }
                    apply_video_cover_node(&mut node, win_w, win_h, &images, Some(handle));
                    if *vis != Visibility::Visible {
                        *vis = Visibility::Visible;
                    }
                } else if *vis != Visibility::Hidden {
                    *vis = Visibility::Hidden;
                }
            }
            if let Some(globe_ent) = refs.globe_backdrop
                && let Ok((mut img, mut vis)) = globe_q.get_mut(globe_ent)
            {
                if let Some(handle) = &draw.globe_video {
                    if img.image != *handle {
                        img.image = handle.clone();
                    }
                    if *vis != Visibility::Visible {
                        *vis = Visibility::Visible;
                    }
                } else if *vis != Visibility::Hidden {
                    *vis = Visibility::Hidden;
                }
            }
        }

        // Lobby Create Game / Join Direct IP modal (`GlobalZIndex(110)`)
        let lobby_dlg = if front.page == Page::Lobby {
            front.lan.active_dialog()
        } else {
            None
        };
        if let Some(dlg_name) = lobby_dlg {
            let dlg_sig = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                dlg_name.hash(&mut h);
                for ep in [
                    "Root/CreateGameDialog/GameNameEditbox",
                    "Root/CreateGameDialog/PasswordEditbox",
                    "Root/JoinDirectDialog/IPEditbox",
                    "Root/JoinDirectDialog/PortEditbox",
                ] {
                    front.ui.editbox_text(ep).hash(&mut h);
                    super::lobby::editbox_is_focused(&front, ep).hash(&mut h);
                }
                front.ui.listbox_selected("Root/CreateGameDialog/MaxPlayersDropDown/Listbox").hash(&mut h);
                front
                    .ui
                    .widget("Root/CreateGameDialog/AllowObserversToggle")
                    .map(|w| w.flags)
                    .hash(&mut h);
                h.finish()
            };
            if refs.lobby_dialog_root.is_none() || refs.last_lobby_dialog_sig != Some(dlg_sig) {
                if let Some(old) = refs.lobby_dialog_root.take() {
                    commands.entity(old).despawn();
                }
                refs.lobby_dialog_root = super::lobby::spawn_lobby_dialog_modal(
                    &mut commands,
                    &fonts,
                    &art,
                    &images,
                    &front,
                    dlg_name,
                );
                refs.last_lobby_dialog_sig = Some(dlg_sig);
            }
        } else if let Some(old) = refs.lobby_dialog_root.take() {
            commands.entity(old).despawn();
            refs.last_lobby_dialog_sig = None;
        }

        // Top-layer floating Staging dropdown popup (`GlobalZIndex(180)`)
        if front.page == Page::Staging
            && let Some((dd_id, rect)) = refs.open_staging_dropdown
        {
            let dd_sig = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                sig.hash(&mut h);
                dd_id.hash(&mut h);
                (rect.min.x.round() as i32, rect.min.y.round() as i32, rect.max.x.round() as i32, rect.max.y.round() as i32).hash(&mut h);
                h.finish()
            };
            if refs.dropdown_root.is_none() || refs.last_dropdown_sig != Some(dd_sig) {
                if let Some(old) = refs.dropdown_root.take() {
                    commands.entity(old).despawn();
                }
                let popup = spawn_staging_dropdown_popup(
                    &mut commands,
                    &fonts,
                    &front,
                    dd_id,
                    rect,
                    vp_w,
                    vp_h,
                );
                refs.dropdown_root = Some(popup);
                refs.last_dropdown_sig = Some(dd_sig);
            }
        } else if let Some(old) = refs.dropdown_root.take() {
            commands.entity(old).despawn();
            refs.last_dropdown_sig = None;
        }
    } else {
        if let Some(old) = refs.dropdown_root.take() {
            commands.entity(old).despawn();
            refs.last_dropdown_sig = None;
        }
        if let Some(old) = refs.lobby_dialog_root.take() {
            commands.entity(old).despawn();
            refs.last_lobby_dialog_sig = None;
        }
        if let Some(old) = refs.screen_root.take() {
            commands.entity(old).despawn();
            refs.video_backdrop = None;
            refs.globe_backdrop = None;
            refs.last_screen_sig = None;
        }
        if let Some(old) = refs.scoring_hover_tooltip.take() {
            commands.entity(old).despawn();
        }
        refs.scoring_hover_sample = None;
        refs.scoring_hover_sig = None;
    }

    // 2) Modern Pause Menu & Message Box (including prompt editbox for LAN Nickname / Password)
    let pause_open = active && front.page == Page::Game && front.hud.as_ref().is_some_and(|h| h.menu_open());
    let msg_box = if active { front.message_box().cloned() } else { None };
    let prompt_path = if msg_box.is_some() { front.prompt_editbox_path() } else { None };
    let prompt_text = prompt_path.as_deref().and_then(|p| front.ui.editbox_text(p));
    let prompt_focused = prompt_path.as_deref().is_some_and(|p| super::lobby::editbox_is_focused(&front, p));
    let show_modal = !state.settings_open && (pause_open || msg_box.is_some());
    if show_modal {
        let pause_state = front.hud.as_ref().map(|h| h.pause_menu_state(&front.ui));
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            pause_open.hash(&mut h);
            pause_state.hash(&mut h);
            prompt_path.hash(&mut h);
            prompt_text.hash(&mut h);
            prompt_focused.hash(&mut h);
            if let Some(m) = &msg_box {
                m.text.hash(&mut h);
                m.buttons.hash(&mut h);
            }
            h.finish()
        };
        if refs.modal_root.is_none() || refs.last_modal_sig != Some(sig) {
            if let Some(old) = refs.modal_root.take() {
                commands.entity(old).despawn();
            }
            let root = if let Some(req) = &msg_box {
                spawn_message_box_modal(
                    &mut commands,
                    &fonts,
                    &art,
                    &images,
                    req,
                    prompt_path.as_deref(),
                    prompt_text.as_deref(),
                    prompt_focused,
                )
            } else {
                let (files_ok, conn_ok, leave_label) = pause_state
                    .unwrap_or_else(|| (false, false, "Abort Mission".to_string()));
                spawn_pause_modal(&mut commands, &fonts, &art, &images, files_ok, conn_ok, &leave_label)
            };
            refs.modal_root = Some(root);
            refs.last_modal_sig = Some(sig);
        }
    } else if let Some(old) = refs.modal_root.take() {
        commands.entity(old).despawn();
        refs.last_modal_sig = None;
    }
}

/// Find the legacy `PlayerSlot` widget path for flat kingdom index `slot_idx`
/// so Modern Staging fields drive `Custom::select` directly with 100% native parity.
fn staging_slot_control_path(front: &Front, slot_idx: usize, control: &str) -> Option<String> {
    let slots = front.ui.widget("Root/StagingMenu/WorldParamsPanel/Slots/ItemPanel")?;
    let mut seen = 0usize;
    for (child, seg) in slots.children.iter().zip(aa_ui::ui::child_segments(slots)) {
        if child.name == "PlayerSlot" {
            if seen == slot_idx {
                return Some(format!(
                    "Root/StagingMenu/WorldParamsPanel/Slots/ItemPanel/{seg}/{control}"
                ));
            }
            seen += 1;
        }
    }
    None
}

fn staging_dropdown_options(
    front: &Front,
    id: StagingDropdownId,
) -> Vec<(String, String, bool)> {
    let st = &front.custom.state;
    match id {
        StagingDropdownId::TeamFormat => {
            let cur = st.team_format.as_deref().unwrap_or("");
            st.team_formats
                .iter()
                .map(|(k, lbl)| (k.clone(), lbl.clone(), k == cur))
                .collect()
        }
        StagingDropdownId::Nation(slot_idx) => {
            let Some(k) = st.teams.iter().flat_map(|t| t.kingdoms.iter()).nth(slot_idx) else {
                return Vec::new();
            };
            let cur = k.nation.as_deref();
            let mut opts = vec![("_random".to_string(), "Random".to_string(), cur.is_none())];
            for n in st.nations.iter().filter(|n| n.playable) {
                let sel = cur.is_some_and(|c| c.eq_ignore_ascii_case(&n.id));
                opts.push((n.id.clone(), n.text.clone(), sel));
            }
            opts
        }
        StagingDropdownId::Faction(slot_idx) => {
            let Some(k) = st.teams.iter().flat_map(|t| t.kingdoms.iter()).nth(slot_idx) else {
                return Vec::new();
            };
            let cur = k.faction.as_deref();
            let mut opts = vec![("_random".to_string(), "Random".to_string(), cur.is_none())];
            let nation_id = k.nation.as_deref().or(k.fixed_nation.as_deref());
            if let Some(nid) = nation_id
                && let Some(nat) = st.nations.iter().find(|n| n.id.eq_ignore_ascii_case(nid))
            {
                for f in nat.factions.iter().filter(|f| f.selectable) {
                    let sel = cur.is_some_and(|c| c.eq_ignore_ascii_case(&f.id));
                    opts.push((f.id.clone(), f.text.clone(), sel));
                }
            }
            opts
        }
        StagingDropdownId::Handicap(slot_idx) => {
            let Some(k) = st.teams.iter().flat_map(|t| t.kingdoms.iter()).nth(slot_idx) else {
                return Vec::new();
            };
            let cur = k.handicap.as_deref();
            let mut opts = vec![("_none".to_string(), "Standard".to_string(), cur.is_none())];
            for (hid, label) in &st.handicaps {
                let sel = cur.is_some_and(|c| c.eq_ignore_ascii_case(hid));
                opts.push((hid.clone(), label.clone(), sel));
            }
            opts
        }
        StagingDropdownId::AiSlot(slot_idx) => {
            let Some(k) = st.teams.iter().flat_map(|t| t.kingdoms.iter()).nth(slot_idx) else {
                return Vec::new();
            };
            let cur_sai = match &k.occupant {
                aa_ui::staging::Occupant::Ai { sai, .. } => sai.as_deref(),
                _ => None,
            };
            let is_open = matches!(k.occupant, aa_ui::staging::Occupant::None);
            let mut opts = vec![
                ("_open".to_string(), "Open".to_string(), is_open),
                ("_random".to_string(), "Random AI".to_string(), !is_open && cur_sai.is_none()),
            ];
            for (id, label, _) in &st.sais {
                opts.push((id.clone(), label.clone(), cur_sai.is_some_and(|c| c.eq_ignore_ascii_case(id))));
            }
            opts
        }
    }
}

fn apply_staging_dropdown_selection(front: &mut Front, id: StagingDropdownId, value_id: &str) {
    let (slot_idx, control) = match id {
        StagingDropdownId::TeamFormat => {
            front.queued_commands.push(format!("TeamFormatDropdown {value_id}"));
            return;
        }
        StagingDropdownId::AiSlot(i) => {
            if let Some(path) = staging_slot_control_path(front, i, "AISelector") {
                front
                    .queued_widget_commands
                    .push((path, format!("StagingSelectSAI \"{value_id}\"")));
            }
            return;
        }
        StagingDropdownId::Nation(i) => (i, "Nation"),
        StagingDropdownId::Faction(i) => (i, "Faction"),
        StagingDropdownId::Handicap(i) => (i, "Handicap"),
    };
    let Some(path) = staging_slot_control_path(front, slot_idx, control) else {
        return;
    };
    let Front { custom, ui, lan, .. } = front;
    if lan.active() {
        lan.staging_select(ui, custom, &path, value_id);
    } else {
        custom.select(ui, &path, 0, value_id);
    }
}

#[allow(deprecated, clippy::too_many_arguments)]
pub fn handle_modern_menu_interactions(
    mut front: ResMut<Front>,
    mut refs: ResMut<ModernMenusRefs>,
    mut state: ResMut<ModernUiState>,
    keys: Res<ButtonInput<KeyCode>>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
    settings: Option<Res<VisualSettings>>,
    art: Option<Res<RemasterArt>>,
    mut q: Query<
        (&Interaction, &MenuAction, Option<&MenuBtnVisual>, Option<&mut ImageNode>, Option<&mut BackgroundColor>),
        (
            Changed<Interaction>,
            Without<StagingDropdownTrigger>,
            Without<StagingDropdownOption>,
            Without<StagingDropdownDismiss>,
        ),
    >,
    mut trigger_q: Query<
        (&Interaction, &StagingDropdownTrigger, &MenuBtnVisual, &ComputedNode, &UiGlobalTransform, Option<&mut BackgroundColor>),
        (
            Changed<Interaction>,
            Without<MenuAction>,
            Without<StagingDropdownOption>,
            Without<StagingDropdownDismiss>,
        ),
    >,
    mut option_q: Query<
        (&Interaction, &StagingDropdownOption, &MenuBtnVisual, Option<&mut BackgroundColor>),
        (
            Changed<Interaction>,
            Without<MenuAction>,
            Without<StagingDropdownTrigger>,
            Without<StagingDropdownDismiss>,
        ),
    >,
    dismiss_q: Query<&Interaction, (With<StagingDropdownDismiss>, Changed<Interaction>)>,
) {
    // Allow Enter/Space on Modern Loading Screen to deploy immediately when finished.
    if let Some(s) = settings.as_deref()
        && modern_replaces_legacy(s, &front, &state)
        && front.page == Page::Loading
        && front.loading_finished()
        && !state.settings_open
        && (keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::Space))
    {
        front.queued_commands.push("UserReady".to_string());
    }

    // 1) Click-outside transparent backdrop dismisses any open Staging dropdown menu.
    if refs.open_staging_dropdown.is_some()
        && dismiss_q.iter().any(|i| *i == Interaction::Pressed)
    {
        super::play_ui_sound(&mut front, super::UI_SFX_DROPDOWN);
        refs.open_staging_dropdown = None;
        state.staging_dropdown_open = false;
        return;
    }

    // 2) Staging dropdown option selection applies through native `Custom::select` / command.
    for (interaction, opt, visual, bg) in &mut option_q {
        if let Some(art) = art.as_deref() {
            apply_menu_btn_visual(*visual, *interaction, art, None, bg);
        }
        if *interaction == Interaction::Pressed {
            super::play_ui_sound(&mut front, super::UI_SFX_DROPDOWN);
            let opts = staging_dropdown_options(&front, opt.0);
            if let Some((val_id, _, _)) = opts.get(opt.1) {
                let val_id = val_id.clone();
                apply_staging_dropdown_selection(&mut front, opt.0, &val_id);
            }
            refs.open_staging_dropdown = None;
            state.staging_dropdown_open = false;
            return;
        }
    }

    // 3) Staging dropdown triggers toggle the floating popup list.
    let win_scale = windows.single().map(|w| w.scale_factor()).unwrap_or(1.0);
    let px_to_logical = 1.0 / (ui_scale.0.max(0.25) * win_scale.max(0.25));
    for (interaction, trigger, visual, comp, tf, bg) in &mut trigger_q {
        if let Some(art) = art.as_deref() {
            apply_menu_btn_visual(*visual, *interaction, art, None, bg);
        }
        if *interaction == Interaction::Pressed {
            super::play_ui_sound(&mut front, super::UI_SFX_DROPDOWN);
            let is_open = refs.open_staging_dropdown.is_some_and(|(id, _)| id == trigger.0);
            if is_open {
                refs.open_staging_dropdown = None;
                state.staging_dropdown_open = false;
            } else {
                let center = tf.translation * px_to_logical;
                let half = comp.size() * 0.5 * px_to_logical;
                let rect = Rect::from_center_half_size(center, half);
                refs.open_staging_dropdown = Some((trigger.0, rect));
                state.staging_dropdown_open = true;
            }
            return;
        }
    }

    // 4) Standard menu buttons & plaques.
    for (interaction, action, visual, img, bg) in &mut q {
        if let (Some(art), Some(visual)) = (art.as_deref(), visual) {
            apply_menu_btn_visual(*visual, *interaction, art, img, bg);
        }
        if *interaction == Interaction::Pressed {
            let sfx = match action {
                MenuAction::SelectScoreTab(_) | MenuAction::SelectScoreStatCol(_) => super::UI_SFX_RADIO,
                MenuAction::ToggleScoreKingdom(_) => super::UI_SFX_TOGGLE,
                MenuAction::FrontCommand(_)
                | MenuAction::WidgetCommand(_, _)
                | MenuAction::FocusEditbox(_)
                | MenuAction::OpenSettings(_)
                | MenuAction::CloseMessageBox(_)
                | MenuAction::CloseMessageBoxIdx(_) => super::UI_SFX_BUTTON,
            };
            super::play_ui_sound(&mut front, sfx);
            match action {
                MenuAction::FrontCommand(cmd) => {
                    refs.open_staging_dropdown = None;
                    state.staging_dropdown_open = false;
                    front.queued_commands.push(cmd.clone());
                }
                MenuAction::WidgetCommand(widget, cmd) => {
                    refs.open_staging_dropdown = None;
                    state.staging_dropdown_open = false;
                    front.queued_widget_commands.push((widget.clone(), cmd.clone()));
                }
                MenuAction::FocusEditbox(path) => {
                    front.ui.focus_editbox(path);
                }
                MenuAction::OpenSettings(tab) => {
                    refs.open_staging_dropdown = None;
                    state.staging_dropdown_open = false;
                    state.settings_tab = *tab;
                    state.settings_open = true;
                }
                MenuAction::CloseMessageBox(cmd) => {
                    front.close_message_box_and_run(cmd);
                }
                MenuAction::CloseMessageBoxIdx(idx) => {
                    front.close_message_box_button(*idx);
                }
                MenuAction::SelectScoreTab(tab) => {
                    state.scoring_tab = *tab;
                    state.scoring_stat_col = 0;
                }
                MenuAction::SelectScoreStatCol(col) => {
                    state.scoring_stat_col = *col;
                }
                MenuAction::ToggleScoreKingdom(idx) => {
                    if *idx < 32 {
                        state.scoring_kingdom_mask ^= 1u32 << *idx;
                    }
                }
            }
        }
    }
}

#[allow(deprecated)]
pub(super) fn apply_menu_btn_visual(
    visual: MenuBtnVisual,
    interaction: Interaction,
    art: &RemasterArt,
    img: Option<Mut<ImageNode>>,
    bg: Option<Mut<BackgroundColor>>,
) {
    match visual {
        MenuBtnVisual::Plaque { featured } => {
            if let Some(mut img) = img {
                match interaction {
                    Interaction::Hovered => {
                        img.image = art.btn_plaque_hover.clone();
                        img.color = if featured { TINT_HOVER_LIT } else { TINT_NORMAL };
                    }
                    Interaction::Pressed => {
                        img.image = art.btn_plaque_hover.clone();
                        img.color = TINT_PRESSED;
                    }
                    Interaction::None => {
                        img.image = if featured {
                            art.btn_plaque_hover.clone()
                        } else {
                            art.btn_plaque_normal.clone()
                        };
                        img.color = TINT_NORMAL;
                    }
                }
            }
        }
        MenuBtnVisual::AntiqueBrassPlaque => {
            if let Some(mut img) = img {
                img.image = art.btn_plaque_hover.clone();
                img.color = match interaction {
                    Interaction::Hovered => Color::srgb(1.16, 1.11, 0.98),
                    Interaction::Pressed => Color::srgb(0.76, 0.72, 0.64),
                    Interaction::None => Color::srgb(0.90, 0.86, 0.78),
                };
            }
        }
        MenuBtnVisual::CrimsonPlaque => {
            if let Some(mut img) = img {
                match interaction {
                    Interaction::Hovered => {
                        img.image = art.btn_quit_hover.clone();
                        img.color = TINT_HOVER_LIT;
                    }
                    Interaction::Pressed => {
                        img.image = art.btn_quit_hover.clone();
                        img.color = TINT_PRESSED;
                    }
                    Interaction::None => {
                        img.image = art.btn_quit_normal.clone();
                        img.color = TINT_NORMAL;
                    }
                }
            }
        }
        MenuBtnVisual::Pill => {
            if let Some(mut img) = img {
                img.color = match interaction {
                    Interaction::Hovered => TINT_HOVER_LIT,
                    Interaction::Pressed => TINT_PRESSED,
                    Interaction::None => TINT_PILL_SUBTLE,
                };
            }
        }
        MenuBtnVisual::IconSlot { dimmed } => {
            if let Some(mut img) = img {
                match interaction {
                    Interaction::Hovered => {
                        img.image = art.slot_active.clone();
                        img.color = if dimmed { TINT_DIMMED } else { TINT_HOVER_LIT };
                    }
                    Interaction::Pressed => {
                        img.image = art.slot_active.clone();
                        img.color = TINT_PRESSED;
                    }
                    Interaction::None => {
                        img.image = art.slot_recessed.clone();
                        img.color = if dimmed { TINT_DIMMED } else { TINT_NORMAL };
                    }
                }
            }
        }
        MenuBtnVisual::StagingField { bronze } => {
            if let Some(mut bg) = bg {
                *bg = BackgroundColor(match interaction {
                    Interaction::Hovered => {
                        if bronze {
                            STAGING_FIELD_BRONZE_HOVER
                        } else {
                            STAGING_FIELD_STEEL_HOVER
                        }
                    }
                    Interaction::Pressed => theme::BG_SLOT_PRESSED,
                    Interaction::None => {
                        if bronze {
                            STAGING_FIELD_BRONZE
                        } else {
                            STAGING_FIELD_STEEL
                        }
                    }
                });
            }
        }
        MenuBtnVisual::DropdownItem { selected } => {
            if let Some(mut bg) = bg {
                *bg = BackgroundColor(match interaction {
                    Interaction::Hovered | Interaction::Pressed => {
                        Color::srgba(0.285, 0.228, 0.130, 0.98)
                    }
                    Interaction::None => {
                        if selected {
                            Color::srgba(0.185, 0.155, 0.095, 0.96)
                        } else {
                            Color::NONE
                        }
                    }
                });
            }
        }
        MenuBtnVisual::ScoreColHeader { selected } => {
            if let Some(mut bg) = bg {
                *bg = BackgroundColor(match interaction {
                    Interaction::Hovered => theme::GOLD_FILL_SUBTLE,
                    Interaction::Pressed => Color::srgba(0.784, 0.635, 0.294, 0.28),
                    Interaction::None => {
                        if selected {
                            theme::GOLD_FILL_SUBTLE
                        } else {
                            Color::NONE
                        }
                    }
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Shared Pillar Backdrop (Original A&A Silhouette: Live Video + Bottom Stamps + Translucent Pillar)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn spawn_pillar_screen_shell(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    _images: &Assets<Image>,
    menu_video: Option<Handle<Image>>,
    globe_video: Option<Handle<Image>>,
    win_w: f32,
    win_h: f32,
    g: &PillarGeometry,
    populate_pillar: impl FnOnce(&mut ChildSpawnerCommands),
) -> (Entity, Option<Entity>, Option<Entity>) {
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                overflow: Overflow::clip(),
                ..default()
            },
            // Warm dark war-room fallback gradient visible ONLY while menu_video is None.
            BackgroundColor(Color::srgb(0.068, 0.064, 0.058)),
            BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom_right(vec![
                ColorStop::auto(Color::srgb(0.115, 0.106, 0.092)),
                ColorStop::auto(Color::srgb(0.068, 0.065, 0.060)),
                ColorStop::auto(Color::srgb(0.102, 0.082, 0.058)),
            ]))]),
            GlobalZIndex(40),
            ModernMenuRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    let mut video_ent = None;
    let mut globe_ent = None;
    commands.entity(root).with_children(|p| {
        // 1) Full-bleed live animated WWII Bink parade video (bright & unobstructed like 00-start.png).
        let initial_vis = if menu_video.is_some() { Visibility::Visible } else { Visibility::Hidden };
        let mut vid_node = Node {
            position_type: PositionType::Absolute,
            ..default()
        };
        apply_video_cover_node(&mut vid_node, win_w, win_h, _images, menu_video.as_ref());
        let vid = p
            .spawn((
                vid_node,
                ImageNode::new(menu_video.unwrap_or_default()).with_mode(NodeImageMode::Stretch),
                initial_vis,
                MenuVideoBackdrop,
            ))
            .id();
        video_ent = Some(vid);

        // 2) Subtle bottom-edge-only legibility gradient behind the corner stamps (keeps sky/tanks bright!).
        p.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                bottom: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(14.0),
                ..default()
            },
            BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
                ColorStop::new(Color::srgba(0.0, 0.0, 0.0, 0.0), Val::Percent(0.0)),
                ColorStop::new(Color::srgba(0.015, 0.015, 0.014, 0.44), Val::Percent(100.0)),
            ]))]),
        ));

        // 3) Bottom-left brand stamp echoing original `00-start.png` anchor (clickable -> Settings).
        p.spawn((
            theme::interactive_btn(),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(16.0),
                bottom: Val::Px(14.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px((11.0 * g.scale).round().max(8.0)),
                ..default()
            },
            MenuAction::OpenSettings(SettingsTab::Gameplay),
        ))
        .with_children(|stamp| {
            // Vivid crimson-red square badge echoing original bottom-left mark.
            let badge_h = (36.0 * g.scale).round().max(26.0);
            stamp
                .spawn((
                    Node {
                        width: Val::Px((badge_h * 1.48).round()),
                        height: Val::Px(badge_h),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        flex_direction: FlexDirection::Row,
                        column_gap: Val::Px((3.0 * g.scale).round()),
                        border: UiRect::all(Val::Px(1.2)),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.68, 0.11, 0.10)),
                    BorderColor::all(Color::srgba(0.95, 0.85, 0.72, 0.42)),
                    theme::panel_shadow(),
                ))
                .with_children(|badge| {
                    badge.spawn((
                        Node {
                            width: Val::Px((16.0 * g.scale).round().max(12.0)),
                            height: Val::Px((16.0 * g.scale).round().max(12.0)),
                            ..default()
                        },
                        ImageNode::new(art.star_medallion.clone()),
                    ));
                    badge.spawn((
                        Text::new("OA"),
                        fonts.display((16.0 * g.scale).max(12.0)),
                        TextColor(TEXT_IVORY_BRIGHT),
                        text_shadow_soft(),
                    ));
                });

            stamp
                .spawn(Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(1.0),
                    ..default()
                })
                .with_children(|lines| {
                    lines.spawn((
                        Text::new("OpenAllies  •  Development 45"),
                        fonts.heading((12.5 * g.scale).max(9.5)),
                        TextColor(Color::srgb(0.96, 0.96, 0.94)),
                        text_shadow_crisp(),
                    ));
                    lines.spawn((
                        Text::new("Click or press F10 for Modern / Legacy Settings"),
                        fonts.body((10.5 * g.scale).max(8.5)),
                        TextColor(Color::srgba(0.90, 0.88, 0.84, 0.92)),
                        text_shadow_crisp(),
                    ));
                });
        });

        // 4) Right-Side Original-Faithful Layered Translucent Pillar Container.
        p.spawn(Node {
            position_type: PositionType::Absolute,
            right: Val::Px(g.right_margin),
            top: Val::Px(g.top_margin),
            width: Val::Px(g.pillar_w),
            height: Val::Px(g.pillar_h),
            ..default()
        })
        .with_children(|pillar| {
            // LAYER 1 (BACK): Smoky Translucent Glass Shaft (live video visibly shines right through!).
            let shaft_top = (g.cornice_h * 0.62).round();
            pillar.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(((g.pillar_w - g.shaft_w) * 0.5).round()),
                    width: Val::Px(g.shaft_w),
                    top: Val::Px(shaft_top),
                    bottom: Val::Px(g.bottom_zone_h),
                    border: UiRect::horizontal(Val::Px(1.5)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.052, 0.058, 0.055, 0.56)),
                BorderColor::all(Color::srgba(0.32, 0.30, 0.27, 0.38)),
                bevy::ui::FocusPolicy::Pass,
            ));

            // LAYER 2 (TOP): Sculpted Classical Limestone Cornice + Twin Carved Corbels.
            pillar.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Px(g.pillar_w),
                    height: Val::Px(g.cornice_h),
                    ..default()
                },
                ImageNode::new(art.menu_cornice_cap.clone()).with_mode(NodeImageMode::Stretch),
                bevy::ui::FocusPolicy::Pass,
            ));

            // LAYER 3 (FOREGROUND): Spinning Earth Emblem fixed at exact vertical slot across all menus!
            globe_ent = Some(spawn_menu_emblem_with_globe(pillar, art, g, globe_video));
            populate_pillar(pillar);

            // Bottom Trim Bar fixed identically across Main Menu / Single Player / Multiplayer
            spawn_pillar_separator_at(pillar, art, g, PILLAR_BOTTOM_TRIM_T);

            // Bottom-Right Metallic Chrome-Silver Wordmark (directly beneath Bottom Trim Bar, echoing 00-start.png).
            pillar
                .spawn(Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    right: Val::Px(0.0),
                    bottom: Val::Px((6.0 * g.scale).round()),
                    height: Val::Px((g.bottom_zone_h - 14.0 * g.scale).max(40.0)),
                    flex_direction: FlexDirection::Column,
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px((2.0 * g.scale).round()),
                    ..default()
                })
                .with_children(|wm| {
                    wm.spawn((
                        Text::new("OPENALLIES"),
                        fonts.display((26.0 * g.scale).max(16.0)),
                        TextColor(Color::srgb(0.88, 0.91, 0.95)),
                        TextShadow {
                            offset: Vec2::new(0.0, 2.0),
                            color: Color::srgba(0.02, 0.04, 0.07, 0.95),
                        },
                    ));
                    wm.spawn((
                        Node {
                            width: Val::Px((g.shaft_w * 0.72).round()),
                            height: Val::Px(2.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.32, 0.62, 0.88, 0.85)),
                    ));
                    wm.spawn((
                        Text::new("RUST EDITION"),
                        fonts.mono((9.5 * g.scale).max(7.2)),
                        TextColor(Color::srgba(0.76, 0.86, 0.96, 0.94)),
                        text_shadow_soft(),
                    ));
                });
        });
    });

    (root, video_ent, globe_ent)
}

fn spawn_menu_emblem_with_globe(
    pillar: &mut ChildSpawnerCommands,
    art: &RemasterArt,
    g: &PillarGeometry,
    globe_video: Option<Handle<Image>>,
) -> Entity {
    let mut globe_ent = Entity::PLACEHOLDER;
    let left_px = ((g.pillar_w - g.emblem_w) * 0.5).round();
    pillar
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(left_px),
            top: Val::Px(g.emblem_top),
            width: Val::Px(g.emblem_w),
            height: Val::Px(g.emblem_h),
            ..default()
        })
        .with_children(|em| {
            // Live spinning 3D Earth (`AAGlobeBig.bik`) clipped circularly behind the compass aperture.
            let gx = (art::MENU_EMBLEM_GLOBE_CX - art::MENU_EMBLEM_GLOBE_RX) * 100.0;
            let gy = (art::MENU_EMBLEM_GLOBE_CY - art::MENU_EMBLEM_GLOBE_RY) * 100.0;
            let gw = art::MENU_EMBLEM_GLOBE_RX * 2.0 * 100.0;
            let gh = art::MENU_EMBLEM_GLOBE_RY * 2.0 * 100.0;
            let gvis = if globe_video.is_some() { Visibility::Visible } else { Visibility::Hidden };
            em.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent(gx),
                    top: Val::Percent(gy),
                    width: Val::Percent(gw),
                    height: Val::Percent(gh),
                    border_radius: BorderRadius::MAX,
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.06, 0.14, 0.28)),
                ZIndex(1),
            ))
            .with_children(|well| {
                globe_ent = well
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        ImageNode::new(globe_video.unwrap_or_default()).with_mode(NodeImageMode::Stretch),
                        gvis,
                        MenuGlobeBackdrop,
                    ))
                    .id();
            });

            // Foreground 5-flag Axis & Allies crest with punched transparent globe aperture.
            em.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                ImageNode::new(art.menu_emblem.clone()).with_mode(NodeImageMode::Stretch),
                ZIndex(2),
                bevy::ui::FocusPolicy::Pass,
            ));
        });
    globe_ent
}

fn spawn_pillar_separator_at(
    pillar: &mut ChildSpawnerCommands,
    art: &RemasterArt,
    g: &PillarGeometry,
    t_ref: f32,
) {
    pillar.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(g.py(t_ref)),
            width: Val::Px(g.pillar_w),
            height: Val::Px(g.sep_h),
            ..default()
        },
        ImageNode::new(art.menu_separator_bar.clone()).with_mode(NodeImageMode::Stretch),
        bevy::ui::FocusPolicy::Pass,
    ));
}

#[allow(clippy::too_many_arguments)]
fn spawn_pillar_plaque_at(
    pillar: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    g: &PillarGeometry,
    t_ref: f32,
    title: &str,
    action: MenuAction,
) {
    let left_px = ((g.pillar_w - g.plaque_w) * 0.5).round();
    pillar
        .spawn((
            theme::interactive_btn(),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(left_px),
                top: Val::Px(g.py(t_ref)),
                width: Val::Px(g.plaque_w),
                height: Val::Px(g.plaque_h),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            plaque_plate(images, &art.btn_plaque_hover, (0.31 * g.scale).max(0.20))
                .with_color(Color::srgb(0.90, 0.86, 0.78)),
            MenuBtnVisual::AntiqueBrassPlaque,
            action,
        ))
        .with_children(|b| {
            b.spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::horizontal(Val::Px((16.0 * g.scale).round())),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|inner| {
                inner.spawn((
                    Text::new(title),
                    fonts.heading((16.5 * g.scale).max(12.0)),
                    TextLayout::new(Justify::Center, LineBreak::NoWrap),
                    TextColor(TEXT_IVORY_BRIGHT),
                    text_shadow_crisp(),
                ));
            });
        });
}

// ---------------------------------------------------------------------------
// 1. Main Menu (Exact main.tgi vertical coordinates: Quit locked at T=630)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn spawn_main_menu(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    menu_video: Option<Handle<Image>>,
    globe_video: Option<Handle<Image>>,
    win_w: f32,
    win_h: f32,
    vp_w: f32,
    vp_h: f32,
) -> (Entity, Option<Entity>, Option<Entity>) {
    let g = compute_pillar_geometry(vp_w, vp_h);

    spawn_pillar_screen_shell(commands, fonts, art, images, menu_video, globe_video, win_w, win_h, &g, |pillar| {
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, 204.0, "Single Player", MenuAction::FrontCommand("RequestSinglePlayer".into()));
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, 252.0, "Multiplayer", MenuAction::FrontCommand("RequestMultiplayer".into()));
        spawn_pillar_separator_at(pillar, art, &g, 301.0);
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, 327.0, "Editor", MenuAction::FrontCommand("RequestEditor".into()));
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, 379.0, "Film", MenuAction::FrontCommand("RequestFilm".into()));
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, 429.0, "Options", MenuAction::OpenSettings(SettingsTab::Gameplay));
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, 479.0, "Credits", MenuAction::FrontCommand("RequestCredits".into()));
        spawn_pillar_separator_at(pillar, art, &g, 541.0);
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, 578.0, "Update", MenuAction::FrontCommand("CheckForUpdates".into()));
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, PILLAR_QUIT_BACK_T, "Quit", MenuAction::FrontCommand("QuitConfirm".into()));
    })
}

// ---------------------------------------------------------------------------
// 2. Single Player Menu (Exact singleplayer_menu.tgi: Back locked at T=630)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn spawn_single_player(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    menu_video: Option<Handle<Image>>,
    globe_video: Option<Handle<Image>>,
    win_w: f32,
    win_h: f32,
    vp_w: f32,
    vp_h: f32,
) -> (Entity, Option<Entity>, Option<Entity>) {
    let g = compute_pillar_geometry(vp_w, vp_h);

    spawn_pillar_screen_shell(commands, fonts, art, images, menu_video, globe_video, win_w, win_h, &g, |pillar| {
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, 204.0, "Campaign", MenuAction::FrontCommand("RequestCampaign".into()));
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, 252.0, "Custom", MenuAction::FrontCommand("RequestCustom".into()));
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, 301.0, "World War II", MenuAction::FrontCommand("ConfirmPlayDynamicCampaign".into()));
        spawn_pillar_separator_at(pillar, art, &g, 361.0);
        spawn_pillar_separator_at(pillar, art, &g, 601.0);
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, PILLAR_QUIT_BACK_T, "Back", MenuAction::FrontCommand("RequestMainMenu".into()));
    })
}

// ---------------------------------------------------------------------------
// 2b. Multiplayer Menu (Exact multiplayer.tgi: Back locked at T=630)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn spawn_multiplayer(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    menu_video: Option<Handle<Image>>,
    globe_video: Option<Handle<Image>>,
    win_w: f32,
    win_h: f32,
    vp_w: f32,
    vp_h: f32,
) -> (Entity, Option<Entity>, Option<Entity>) {
    let g = compute_pillar_geometry(vp_w, vp_h);

    spawn_pillar_screen_shell(commands, fonts, art, images, menu_video, globe_video, win_w, win_h, &g, |pillar| {
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, 204.0, "LAN", MenuAction::FrontCommand("RequestLobbyLAN".into()));
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, 252.0, "Internet", MenuAction::FrontCommand("RequestLobbyInternet".into()));
        spawn_pillar_separator_at(pillar, art, &g, 301.0);
        spawn_pillar_separator_at(pillar, art, &g, 601.0);
        spawn_pillar_plaque_at(pillar, fonts, art, images, &g, PILLAR_QUIT_BACK_T, "Back", MenuAction::FrontCommand("RequestMainMenu".into()));
    })
}

// ---------------------------------------------------------------------------
// 3. Custom Skirmish Staging (Exact queue2-staging.png Layout & Column Anchors)
// ---------------------------------------------------------------------------

fn spawn_staging(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    front: &Front,
    map_blueprint: Handle<Image>,
    open_dd_id: Option<StagingDropdownId>,
) -> Entity {
    let st = &front.custom.state;
    let cur_fmt = st
        .team_format
        .as_deref()
        .and_then(|id| st.team_formats.iter().find(|(k, _)| k == id).map(|(_, t)| t.as_str()))
        .unwrap_or("Standard");
    let occupied_count = st
        .teams
        .iter()
        .flat_map(|t| t.kingdoms.iter())
        .filter(|k| !k.closed && !matches!(k.occupant, aa_ui::staging::Occupant::None))
        .count();
    let total_seats = st.players.1.max(occupied_count as i32);

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.052, 0.056, 0.062)),
            BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom_right(vec![
                ColorStop::auto(Color::srgb(0.078, 0.080, 0.084)),
                ColorStop::auto(Color::srgb(0.044, 0.047, 0.052)),
                ColorStop::auto(Color::srgb(0.068, 0.060, 0.050)),
            ]))]),
            GlobalZIndex(40),
            ModernMenuRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|p| {
        // --- TOP ARCHITECTURAL CLASSICAL CARVED LIMESTONE CORNICE BAR (82px) ---
        // Layered from seamless pixel-clean sub-textures so the recessed dark bronze
        // frieze stays generous (`35px` clear height for the `26px` Team Format dropdown)
        // and all 4 carved stone pilasters lock 0.0px directly above the 3 body columns.
        p.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(STAGING_CORNICE_CROWN_H + STAGING_CORNICE_FRIEZE_H + STAGING_CORNICE_DENTIL_H),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.060, 0.062, 0.066)),
            theme::panel_shadow(),
        ))
        .with_children(|cornice| {
            // Row 1: Seamless horizontally tiled carved stone crown molding (22px)
            cornice.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(STAGING_CORNICE_CROWN_H),
                    flex_shrink: 0.0,
                    ..default()
                },
                ImageNode {
                    image: art.stone_cornice_crown.clone(),
                    image_mode: NodeImageMode::Tiled {
                        tile_x: true,
                        tile_y: false,
                        stretch_value: 1.0,
                    },
                    ..default()
                },
            ));

            // Row 2: Recessed dark bronze frieze channel (38px, 35px clear interior)
            cornice
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(STAGING_CORNICE_FRIEZE_H),
                        flex_shrink: 0.0,
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Stretch,
                        border: UiRect::vertical(Val::Px(STAGING_CORNICE_FRIEZE_BORDER_Y)),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.115, 0.098, 0.078)),
                    BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
                        ColorStop::auto(Color::srgb(0.088, 0.074, 0.058)),
                        ColorStop::auto(Color::srgb(0.145, 0.118, 0.090)),
                        ColorStop::auto(Color::srgb(0.078, 0.066, 0.052)),
                    ]))]),
                    BorderColor {
                        top: Color::srgb(0.08, 0.07, 0.05),
                        bottom: theme::BRONZE_RIM,
                        left: Color::NONE,
                        right: Color::NONE,
                    },
                ))
                .with_children(|frieze| {
                    // Left Wing (exact same width formula as body Left Wing!)
                    frieze
                        .spawn(Node {
                            flex_grow: 1.0,
                            flex_basis: Val::Px(0.0),
                            height: Val::Percent(100.0),
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            min_width: Val::Px(0.0),
                            ..default()
                        })
                        .with_children(|lw| {
                            // Pilaster 1 (far-left, locked directly over far-left fluted column)
                            spawn_cornice_pilaster(lw, art, STAGING_COL_W);

                            // Team Format Recessed Dropdown Slot (strictly inside 35px frieze!)
                            let fmt_open = open_dd_id == Some(StagingDropdownId::TeamFormat);
                            lw.spawn(Node {
                                height: Val::Percent(100.0),
                                padding: UiRect::horizontal(Val::Px(8.0)),
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                flex_shrink: 0.0,
                                ..default()
                            })
                            .with_children(|fmt| {
                                fmt.spawn((
                                    theme::interactive_btn(),
                                    Node {
                                        width: Val::Px(220.0),
                                        height: Val::Px(STAGING_TEAM_FORMAT_H),
                                        padding: UiRect::left(Val::Px(10.0)),
                                        flex_direction: FlexDirection::Row,
                                        justify_content: JustifyContent::SpaceBetween,
                                        align_items: AlignItems::Center,
                                        border: UiRect::all(Val::Px(1.2)),
                                        border_radius: BorderRadius::all(Val::Px(2.0)),
                                        overflow: Overflow::clip(),
                                        ..default()
                                    },
                                    BackgroundColor(if fmt_open { STAGING_FIELD_BRONZE_HOVER } else { STAGING_FIELD_BRONZE }),
                                    BorderColor::all(if fmt_open { theme::GOLD_BRIGHT } else { theme::BRONZE_RIM }),
                                    MenuBtnVisual::StagingField { bronze: true },
                                    StagingDropdownTrigger(StagingDropdownId::TeamFormat),
                                ))
                                .with_children(|box_el| {
                                    box_el.spawn((
                                        Text::new(cur_fmt),
                                        fonts.heading(12.5),
                                        TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                        TextColor(TEXT_IVORY_BRIGHT),
                                        text_shadow_soft(),
                                    ));
                                    box_el
                                        .spawn((
                                            Node {
                                                width: Val::Px(24.0),
                                                height: Val::Percent(100.0),
                                                flex_shrink: 0.0,
                                                justify_content: JustifyContent::Center,
                                                align_items: AlignItems::Center,
                                                border: UiRect::left(Val::Px(1.0)),
                                                ..default()
                                            },
                                            BackgroundColor(Color::srgba(0.145, 0.125, 0.088, 0.94)),
                                            BorderColor::all(theme::BRONZE_RIM),
                                        ))
                                        .with_children(|cap| {
                                            cap.spawn((
                                                Node { width: Val::Px(11.0), height: Val::Px(11.0), ..default() },
                                                ImageNode::new(art.dropdown_caret.clone()),
                                                UiTransform::from_rotation(if fmt_open { Rot2::PI } else { Rot2::IDENTITY }),
                                            ));
                                        });
                                });
                            });

                            // Pilaster 2 (mid-left divider framing the Team Format slot)
                            spawn_cornice_pilaster(lw, art, STAGING_COL_W);

                            // Center Frieze Bay: Active Map & Skirmish Heading
                            lw.spawn(Node {
                                flex_grow: 1.0,
                                flex_basis: Val::Px(0.0),
                                min_width: Val::Px(0.0),
                                height: Val::Percent(100.0),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                column_gap: Val::Px(10.0),
                                padding: UiRect::horizontal(Val::Px(12.0)),
                                overflow: Overflow::clip(),
                                ..default()
                            })
                            .with_children(|mid| {
                                mid.spawn((
                                    Node { width: Val::Px(20.0), height: Val::Px(20.0), flex_shrink: 0.0, ..default() },
                                    ImageNode::new(art.star_medallion.clone()),
                                ));
                                let mode_label = if st.networked {
                                    "MULTIPLAYER STAGING"
                                } else {
                                    "CUSTOM SKIRMISH"
                                };
                                let title = if st.map_name.is_empty() {
                                    mode_label.to_string()
                                } else {
                                    format!("{}  •  {mode_label}", st.map_name.to_ascii_uppercase())
                                };
                                mid.spawn((
                                    Text::new(title),
                                    fonts.heading(16.0),
                                    TextLayout::new(Justify::Center, LineBreak::NoWrap),
                                    TextColor(TEXT_IVORY_BRIGHT),
                                    text_shadow_crisp(),
                                ));
                            });
                        });

                    // Right Wing (exact same width formula as body Right Wing!)
                    frieze
                        .spawn(Node {
                            width: Val::Percent(STAGING_RIGHT_WING_PCT),
                            min_width: Val::Px(STAGING_RIGHT_WING_MIN_W),
                            flex_shrink: 0.0,
                            height: Val::Percent(100.0),
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            ..default()
                        })
                        .with_children(|rw| {
                            // Pilaster 3 (inner-right, locked directly over inner-right fluted column)
                            spawn_cornice_pilaster(rw, art, STAGING_COL_W);

                            // Commander Occupancy Counter centered cleanly between right twin pilasters
                            rw.spawn(Node {
                                flex_grow: 1.0,
                                flex_basis: Val::Px(0.0),
                                height: Val::Percent(100.0),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                overflow: Overflow::clip(),
                                ..default()
                            })
                            .with_children(|r| {
                                r.spawn((
                                    Text::new(format!("{occupied_count}/{total_seats} COMMANDERS")),
                                    fonts.mono(12.0),
                                    TextLayout::new(Justify::Center, LineBreak::NoWrap),
                                    TextColor(theme::GOLD_BRIGHT),
                                    text_shadow_soft(),
                                ));
                            });

                            // Pilaster 4 (far-right, locked directly over far-right fluted column)
                            spawn_cornice_pilaster(rw, art, STAGING_COL_W);
                        });
                });

            // Row 3: Seamless horizontally tiled lower dentil molding (22px)
            cornice.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(STAGING_CORNICE_DENTIL_H),
                    flex_shrink: 0.0,
                    ..default()
                },
                ImageNode {
                    image: art.stone_cornice_dentil.clone(),
                    image_mode: NodeImageMode::Tiled {
                        tile_x: true,
                        tile_y: false,
                        stretch_value: 1.0,
                    },
                    ..default()
                },
            ));
        });

        // --- MAIN SPLIT ROW: LEFT WING (Far-Left Column + Teams/Chat) | RIGHT TWIN-COLUMN WING ---
        p.spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_direction: FlexDirection::Row,
            padding: UiRect::ZERO,
            column_gap: Val::Px(0.0),
            min_height: Val::Px(0.0),
            ..default()
        })
        .with_children(|body| {
            // ================= LEFT WING (exact width match to frieze Left Wing) =================
            body.spawn(Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Stretch,
                min_height: Val::Px(0.0),
                ..default()
            })
            .with_children(|left_wing| {
                // FAR-LEFT FLUTED CORINTHIAN LIMESTONE COLUMN (aligned 0.0px under Pilaster 1)
                spawn_classical_column(left_wing, art, STAGING_COL_W, 43.0);

                // Inner Left Content Stack (Teams + Chat/Players)
                left_wing
                    .spawn(Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        height: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::axes(Val::Px(10.0), Val::Px(8.0)),
                        row_gap: Val::Px(10.0),
                        min_height: Val::Px(0.0),
                        ..default()
                    })
                    .with_children(|left_col| {
                // --- ZONE L1: Upper-Left Teams & Commanders Roster (55% height) ---
                left_col
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(55.0),
                            ..default()
                        },
                        panel_plate(images, art, 0.44),
                        theme::panel_shadow(),
                    ))
                    .with_children(|roster_outer| {
                        roster_outer
                            .spawn(Node {
                                width: Val::Percent(100.0),
                                height: Val::Percent(100.0),
                                flex_direction: FlexDirection::Column,
                                padding: UiRect::axes(Val::Px(22.0), Val::Px(18.0)),
                                row_gap: Val::Px(4.0),
                                overflow: Overflow::clip_y(),
                                ..default()
                            })
                            .with_children(|roster| {
                        // Subtle Column Header Row
                        roster
                            .spawn(Node {
                                width: Val::Percent(100.0),
                                height: Val::Px(20.0),
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                padding: UiRect::horizontal(Val::Px(8.0)),
                                column_gap: Val::Px(8.0),
                                ..default()
                            })
                            .with_children(|ch| {
                                ch.spawn(Node { width: Val::Px(18.0), ..default() });
                                ch.spawn(Node { flex_grow: 2.2, flex_basis: Val::Px(0.0), ..default() })
                                    .with_children(|c| {
                                        c.spawn((Text::new("COMMANDER / AI"), fonts.mono(10.5), TextColor(TEXT_WARM_SUB)));
                                    });
                                ch.spawn(Node { width: Val::Px(150.0), ..default() })
                                    .with_children(|c| {
                                        c.spawn((Text::new("NATION"), fonts.mono(10.5), TextColor(TEXT_WARM_SUB)));
                                    });
                                ch.spawn(Node { width: Val::Px(196.0), ..default() })
                                    .with_children(|c| {
                                        c.spawn((Text::new("GENERAL"), fonts.mono(10.5), TextColor(TEXT_WARM_SUB)));
                                    });
                                ch.spawn(Node { width: Val::Px(112.0), ..default() })
                                    .with_children(|c| {
                                        c.spawn((Text::new("HANDICAP"), fonts.mono(10.5), TextColor(TEXT_WARM_SUB)));
                                    });
                                ch.spawn(Node { width: Val::Px(if st.networked { 60.0 } else { 44.0 }), justify_content: JustifyContent::Center, ..default() })
                                    .with_children(|c| {
                                        c.spawn((Text::new(if st.networked { "STATUS" } else { "HOST" }), fonts.mono(10.5), TextColor(TEXT_WARM_SUB)));
                                    });
                            });

                        let mut flat_slot_idx = 0usize;
                        for (ti, team) in st.teams.iter().enumerate() {
                            let team_title = team
                                .name
                                .clone()
                                .unwrap_or_else(|| "Independent".to_string());
                            let can_join = st.can_join_team.get(ti).copied().unwrap_or(false);

                            // Team Header Strip
                            roster
                                .spawn((
                                    Node {
                                        width: Val::Percent(100.0),
                                        height: Val::Px(30.0),
                                        flex_direction: FlexDirection::Row,
                                        justify_content: JustifyContent::SpaceBetween,
                                        align_items: AlignItems::Center,
                                        padding: UiRect::horizontal(Val::Px(10.0)),
                                        margin: UiRect::top(Val::Px(if ti == 0 { 2.0 } else { 6.0 })),
                                        border: UiRect::bottom(Val::Px(1.2)),
                                        ..default()
                                    },
                                    BackgroundColor(ROW_WELL_ODD),
                                    BorderColor::all(theme::BRONZE_RIM),
                                ))
                                .with_children(|th| {
                                    th.spawn((
                                        Text::new(team_title),
                                        fonts.heading(13.5),
                                        TextColor(TEXT_IVORY_BRIGHT),
                                        text_shadow_soft(),
                                    ));
                                    if can_join {
                                        th.spawn((
                                            theme::interactive_btn(),
                                            Node {
                                                width: Val::Px(140.0),
                                                height: Val::Px(24.0),
                                                justify_content: JustifyContent::Center,
                                                align_items: AlignItems::Center,
                                                ..default()
                                            },
                                            plaque_plate(images, &art.btn_plaque_hover, 0.22),
                                            MenuBtnVisual::Plaque { featured: true },
                                            MenuAction::FrontCommand(format!("StagingMoveToTeam {ti}")),
                                        ))
                                        .with_children(|jb| {
                                            jb.spawn((
                                                Text::new("JOIN TEAM"),
                                                fonts.heading(11.0),
                                                TextColor(TEXT_IVORY_BRIGHT),
                                                text_shadow_soft(),
                                            ));
                                        });
                                    }
                                });

                            // Kingdom / Commander Rows
                            for (ki, k) in team.kingdoms.iter().enumerate() {
                                let slot_idx = flat_slot_idx;
                                flat_slot_idx += 1;

                                let swatch = Color::srgb(k.color[0], k.color[1], k.color[2]);
                                let (occ_text, is_human, is_local_host, is_ai, is_ready) = match &k.occupant {
                                    aa_ui::staging::Occupant::Human { name, local, on_host, ready, .. } => {
                                        (name.clone(), true, *local || *on_host, false, *ready)
                                    }
                                    aa_ui::staging::Occupant::Ai { name, .. } => (name.clone(), false, false, true, false),
                                    aa_ui::staging::Occupant::None => {
                                        (if k.closed { "Closed" } else { "Open" }.to_string(), false, false, false, false)
                                    }
                                };
                                let nation_id = k.nation.as_deref().or(k.fixed_nation.as_deref());
                                let nation_label = nation_id
                                    .and_then(|id| {
                                        st.nations
                                            .iter()
                                            .find(|n| n.id.eq_ignore_ascii_case(id))
                                            .map(|n| n.text.as_str())
                                    })
                                    .unwrap_or("Random");
                                let faction_id = k.faction.as_deref().or(k.fixed_faction.as_deref());
                                let faction_label = faction_id
                                    .and_then(|fid| {
                                        st.nations
                                            .iter()
                                            .flat_map(|n| n.factions.iter())
                                            .find(|f| f.id.eq_ignore_ascii_case(fid))
                                            .map(|f| f.text.as_str())
                                    })
                                    .unwrap_or("Random");
                                let handicap_label = k
                                    .handicap
                                    .as_deref()
                                    .and_then(|hid| {
                                        st.handicaps
                                            .iter()
                                            .find(|(id, _)| id.eq_ignore_ascii_case(hid))
                                            .map(|(_, t)| t.as_str())
                                    })
                                    .unwrap_or(if is_ai { "Standard" } else { "—" });

                                roster
                                    .spawn((
                                        Node {
                                            width: Val::Percent(100.0),
                                            height: Val::Px(35.0),
                                            flex_direction: FlexDirection::Row,
                                            align_items: AlignItems::Center,
                                            padding: UiRect::new(Val::Px(0.0), Val::Px(8.0), Val::Px(0.0), Val::Px(0.0)),
                                            column_gap: Val::Px(8.0),
                                            border: UiRect::all(Val::Px(1.0)),
                                            ..default()
                                        },
                                        BackgroundColor(if ki % 2 == 0 { ROW_WELL_EVEN } else { ROW_WELL_ODD }),
                                        BorderColor::all(ROW_BORDER_STEEL),
                                    ))
                                    .with_children(|row| {
                                        // Left Faction Color Stripe + Gem Pip
                                        row.spawn((
                                            Node {
                                                width: Val::Px(6.0),
                                                height: Val::Percent(100.0),
                                                ..default()
                                            },
                                            BackgroundColor(swatch),
                                        ));
                                        row.spawn((
                                            Node {
                                                width: Val::Px(8.0),
                                                height: Val::Px(14.0),
                                                border_radius: BorderRadius::all(Val::Px(2.0)),
                                                ..default()
                                            },
                                            BackgroundColor(swatch),
                                        ));

                                        // Occupant Field (interactive AI selector or Join Seat in networked Staging)
                                        let occ_open = open_dd_id == Some(StagingDropdownId::AiSlot(slot_idx));
                                        let can_move_here = st.networked
                                            && !k.closed
                                            && matches!(k.occupant, aa_ui::staging::Occupant::None);
                                        let can_pick_ai = st.networked
                                            && st.local_is_host
                                            && !k.closed
                                            && !is_human;
                                        let mut occ_cmd = row.spawn((
                                            Node {
                                                flex_grow: 2.2,
                                                flex_basis: Val::Px(0.0),
                                                height: Val::Px(27.0),
                                                padding: UiRect::horizontal(Val::Px(10.0)),
                                                flex_direction: FlexDirection::Row,
                                                justify_content: JustifyContent::SpaceBetween,
                                                align_items: AlignItems::Center,
                                                border: UiRect::all(Val::Px(1.0)),
                                                ..default()
                                            },
                                            BackgroundColor(if is_human {
                                                STAGING_FIELD_STEEL
                                            } else if occ_open {
                                                STAGING_FIELD_BRONZE_HOVER
                                            } else {
                                                STAGING_FIELD_BRONZE
                                            }),
                                            BorderColor::all(if occ_open {
                                                theme::GOLD_BRIGHT
                                            } else if is_human {
                                                ROW_BORDER_STEEL
                                            } else {
                                                theme::BRONZE_RIM
                                            }),
                                        ));
                                        if can_pick_ai {
                                            occ_cmd.insert((
                                                theme::interactive_btn(),
                                                MenuBtnVisual::StagingField { bronze: true },
                                                StagingDropdownTrigger(StagingDropdownId::AiSlot(slot_idx)),
                                            ));
                                        } else if can_move_here
                                            && let Some(slot_path) = staging_slot_control_path(front, slot_idx, "MoveHere")
                                        {
                                            occ_cmd.insert((
                                                theme::interactive_btn(),
                                                MenuBtnVisual::StagingField { bronze: true },
                                                MenuAction::WidgetCommand(slot_path, "StagingMoveHere".into()),
                                            ));
                                        }
                                        occ_cmd.with_children(|f| {
                                            f.spawn((
                                                Text::new(occ_text),
                                                fonts.label(12.5),
                                                TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                                TextColor(if is_human { TEXT_IVORY_BRIGHT } else { TEXT_IVORY }),
                                            ));
                                            if !is_human {
                                                f.spawn((
                                                    Node { width: Val::Px(10.0), height: Val::Px(10.0), ..default() },
                                                    ImageNode::new(art.dropdown_caret.clone()),
                                                ));
                                            }
                                        });

                                        // Nation Dropdown Trigger
                                        let can_pick_nation = !k.closed && k.fixed_nation.is_none();
                                        let nat_open = open_dd_id == Some(StagingDropdownId::Nation(slot_idx));
                                        let mut nation_ent = row.spawn((
                                            Node {
                                                width: Val::Px(150.0),
                                                height: Val::Px(27.0),
                                                padding: UiRect::left(Val::Px(10.0)),
                                                flex_direction: FlexDirection::Row,
                                                justify_content: JustifyContent::SpaceBetween,
                                                align_items: AlignItems::Center,
                                                border: UiRect::all(Val::Px(1.0)),
                                                overflow: Overflow::clip(),
                                                ..default()
                                            },
                                            BackgroundColor(if nat_open { STAGING_FIELD_STEEL_HOVER } else { STAGING_FIELD_STEEL }),
                                            BorderColor::all(if nat_open { theme::GOLD_BRIGHT } else { theme::BRONZE_RIM }),
                                        ));
                                        if can_pick_nation {
                                            nation_ent.insert((
                                                theme::interactive_btn(),
                                                MenuBtnVisual::StagingField { bronze: false },
                                                StagingDropdownTrigger(StagingDropdownId::Nation(slot_idx)),
                                            ));
                                        }
                                        nation_ent.with_children(|f| {
                                            f.spawn((
                                                Text::new(nation_label),
                                                fonts.label(12.0),
                                                TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                                TextColor(if nation_id.is_some() { theme::GOLD_BRIGHT } else { TEXT_IVORY }),
                                            ));
                                            if can_pick_nation {
                                                f.spawn((
                                                    Node {
                                                        width: Val::Px(24.0),
                                                        height: Val::Percent(100.0),
                                                        flex_shrink: 0.0,
                                                        justify_content: JustifyContent::Center,
                                                        align_items: AlignItems::Center,
                                                        border: UiRect::left(Val::Px(1.0)),
                                                        ..default()
                                                    },
                                                    BackgroundColor(Color::srgba(0.145, 0.125, 0.088, 0.94)),
                                                    BorderColor::all(theme::BRONZE_RIM),
                                                ))
                                                .with_children(|cap| {
                                                    cap.spawn((
                                                        Node { width: Val::Px(11.0), height: Val::Px(11.0), ..default() },
                                                        ImageNode::new(art.dropdown_caret.clone()),
                                                        UiTransform::from_rotation(if nat_open { Rot2::PI } else { Rot2::IDENTITY }),
                                                    ));
                                                });
                                            }
                                        });

                                        // General / Faction Dropdown Trigger
                                        let can_pick_faction = !k.closed && k.fixed_faction.is_none();
                                        let fac_open = open_dd_id == Some(StagingDropdownId::Faction(slot_idx));
                                        let mut fac_ent = row.spawn((
                                            Node {
                                                width: Val::Px(196.0),
                                                height: Val::Px(27.0),
                                                padding: UiRect::left(Val::Px(10.0)),
                                                flex_direction: FlexDirection::Row,
                                                justify_content: JustifyContent::SpaceBetween,
                                                align_items: AlignItems::Center,
                                                border: UiRect::all(Val::Px(1.0)),
                                                overflow: Overflow::clip(),
                                                ..default()
                                            },
                                            BackgroundColor(if fac_open { STAGING_FIELD_BRONZE_HOVER } else { STAGING_FIELD_BRONZE }),
                                            BorderColor::all(if fac_open { theme::GOLD_BRIGHT } else { theme::BRONZE_RIM }),
                                        ));
                                        if can_pick_faction {
                                            fac_ent.insert((
                                                theme::interactive_btn(),
                                                MenuBtnVisual::StagingField { bronze: true },
                                                StagingDropdownTrigger(StagingDropdownId::Faction(slot_idx)),
                                            ));
                                        }
                                        fac_ent.with_children(|f| {
                                            f.spawn((
                                                Text::new(faction_label),
                                                fonts.label(12.0),
                                                TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                                TextColor(TEXT_IVORY),
                                            ));
                                            if can_pick_faction {
                                                f.spawn((
                                                    Node {
                                                        width: Val::Px(24.0),
                                                        height: Val::Percent(100.0),
                                                        flex_shrink: 0.0,
                                                        justify_content: JustifyContent::Center,
                                                        align_items: AlignItems::Center,
                                                        border: UiRect::left(Val::Px(1.0)),
                                                        ..default()
                                                    },
                                                    BackgroundColor(Color::srgba(0.145, 0.125, 0.088, 0.94)),
                                                    BorderColor::all(theme::BRONZE_RIM),
                                                ))
                                                .with_children(|cap| {
                                                    cap.spawn((
                                                        Node { width: Val::Px(11.0), height: Val::Px(11.0), ..default() },
                                                        ImageNode::new(art.dropdown_caret.clone()),
                                                        UiTransform::from_rotation(if fac_open { Rot2::PI } else { Rot2::IDENTITY }),
                                                    ));
                                                });
                                            }
                                        });

                                        // Handicap Dropdown Trigger (interactive on AI rows)
                                        let can_pick_handicap = !k.closed && is_ai;
                                        let hc_open = open_dd_id == Some(StagingDropdownId::Handicap(slot_idx));
                                        let mut hc_ent = row.spawn((
                                            Node {
                                                width: Val::Px(112.0),
                                                height: Val::Px(27.0),
                                                padding: UiRect::left(Val::Px(10.0)),
                                                flex_direction: FlexDirection::Row,
                                                justify_content: JustifyContent::SpaceBetween,
                                                align_items: AlignItems::Center,
                                                border: UiRect::all(Val::Px(1.0)),
                                                overflow: Overflow::clip(),
                                                ..default()
                                            },
                                            BackgroundColor(if is_ai {
                                                if hc_open { STAGING_FIELD_BRONZE_HOVER } else { STAGING_FIELD_BRONZE }
                                            } else {
                                                ROW_WELL_ODD
                                            }),
                                            BorderColor::all(if hc_open {
                                                theme::GOLD_BRIGHT
                                            } else if is_ai {
                                                theme::BRONZE_RIM
                                            } else {
                                                ROW_BORDER_STEEL
                                            }),
                                        ));
                                        if can_pick_handicap {
                                            hc_ent.insert((
                                                theme::interactive_btn(),
                                                MenuBtnVisual::StagingField { bronze: true },
                                                StagingDropdownTrigger(StagingDropdownId::Handicap(slot_idx)),
                                            ));
                                        }
                                        hc_ent.with_children(|f| {
                                            f.spawn((
                                                Text::new(handicap_label),
                                                fonts.mono(11.0),
                                                TextColor(if is_ai { TEXT_IVORY } else { theme::TEXT_MUTED }),
                                            ));
                                            if can_pick_handicap {
                                                f.spawn((
                                                    Node {
                                                        width: Val::Px(24.0),
                                                        height: Val::Percent(100.0),
                                                        flex_shrink: 0.0,
                                                        justify_content: JustifyContent::Center,
                                                        align_items: AlignItems::Center,
                                                        border: UiRect::left(Val::Px(1.0)),
                                                        ..default()
                                                    },
                                                    BackgroundColor(Color::srgba(0.145, 0.125, 0.088, 0.94)),
                                                    BorderColor::all(theme::BRONZE_RIM),
                                                ))
                                                .with_children(|cap| {
                                                    cap.spawn((
                                                        Node { width: Val::Px(11.0), height: Val::Px(11.0), ..default() },
                                                        ImageNode::new(art.dropdown_caret.clone()),
                                                        UiTransform::from_rotation(if hc_open { Rot2::PI } else { Rot2::IDENTITY }),
                                                    ));
                                                });
                                            }
                                        });

                                        // Host Star / Networked Ready Status Badge
                                        row.spawn(Node {
                                            width: Val::Px(if st.networked { 60.0 } else { 44.0 }),
                                            flex_direction: FlexDirection::Row,
                                            column_gap: Val::Px(3.0),
                                            justify_content: JustifyContent::Center,
                                            align_items: AlignItems::Center,
                                            ..default()
                                        })
                                        .with_children(|h| {
                                            if is_local_host {
                                                h.spawn((
                                                    Node { width: Val::Px(15.0), height: Val::Px(15.0), ..default() },
                                                    ImageNode::new(art.star_medallion.clone()),
                                                ));
                                            }
                                            if st.networked && is_human {
                                                let (lbl, col) = if is_ready {
                                                    ("RDY", Color::srgb(0.45, 0.90, 0.45))
                                                } else {
                                                    ("WAIT", Color::srgb(0.92, 0.72, 0.34))
                                                };
                                                h.spawn((
                                                    Text::new(lbl),
                                                    fonts.mono(9.5),
                                                    TextColor(col),
                                                ));
                                            }
                                        });
                                    });
                            }
                        }

                        // Observer Section Bar (clickable in networked Staging when observers allowed)
                        let mut obs_cmd = roster.spawn((
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Px(28.0),
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::SpaceBetween,
                                padding: UiRect::horizontal(Val::Px(10.0)),
                                margin: UiRect::top(Val::Px(6.0)),
                                border: UiRect::bottom(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(ROW_WELL_ODD),
                            BorderColor::all(ROW_BORDER_STEEL),
                        ));
                        if st.networked && st.observers_allowed {
                            obs_cmd.insert((
                                theme::interactive_btn(),
                                MenuBtnVisual::StagingField { bronze: false },
                                MenuAction::FrontCommand("StagingMoveToObserver".into()),
                            ));
                        }
                        obs_cmd.with_children(|obs| {
                                obs.spawn((Text::new("OBSERVER"), fonts.heading(12.5), TextColor(TEXT_WARM_SUB)));
                                let obs_note = if st.observers.is_empty() {
                                    if st.observers_allowed { "Open" } else { "Disabled" }.to_string()
                                } else {
                                    format!("{} Watching", st.observers.len())
                                };
                                obs.spawn((Text::new(obs_note), fonts.mono(10.5), TextColor(theme::TEXT_MUTED)));
                            });
                            });
                    });

                // --- ZONE L2: Lower-Left Dual Panel Row (45% height -> 75% Chat/Rules : 25% Players) ---
                left_col
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        flex_grow: 1.0,
                        flex_direction: FlexDirection::Row,
                        column_gap: Val::Px(10.0),
                        min_height: Val::Px(0.0),
                        ..default()
                    })
                    .with_children(|low_row| {
                        // L2-Left (75%): Battle Rules / Briefing & Chat Log + SEND plaque
                        low_row
                            .spawn((
                                Node {
                                    width: Val::Percent(75.0),
                                    height: Val::Percent(100.0),
                                    ..default()
                                },
                                panel_plate(images, art, 0.42),
                                theme::panel_shadow(),
                            ))
                            .with_children(|chat_outer| {
                                chat_outer
                                    .spawn(Node {
                                        width: Val::Percent(100.0),
                                        height: Val::Percent(100.0),
                                        flex_direction: FlexDirection::Column,
                                        padding: UiRect::axes(Val::Px(22.0), Val::Px(18.0)),
                                        row_gap: Val::Px(8.0),
                                        ..default()
                                    })
                                    .with_children(|chat_box| {
                                        chat_box
                                            .spawn((
                                                Node {
                                                    width: Val::Percent(100.0),
                                                    flex_grow: 1.0,
                                                    flex_direction: FlexDirection::Column,
                                                    padding: UiRect::axes(Val::Px(12.0), Val::Px(10.0)),
                                                    row_gap: Val::Px(6.0),
                                                    border: UiRect::all(Val::Px(1.0)),
                                                    overflow: Overflow::clip_y(),
                                                    ..default()
                                                },
                                                BackgroundColor(theme::GUNMETAL_WELL),
                                                BorderColor::all(ROW_BORDER_STEEL),
                                            ))
                                            .with_children(|log| {
                                                log.spawn((
                                                    Text::new("BATTLE BRIEFING & RULES LOG"),
                                                    fonts.mono(10.5),
                                                    TextColor(theme::GOLD_BRASS),
                                                ));
                                                let rules_text = theme::strip_legacy_markup(&st.rules);
                                                let msg_lines: Vec<String> = front
                                                    .ui
                                                    .messages
                                                    .messages
                                                    .iter()
                                                    .take(18)
                                                    .rev()
                                                    .map(|m| theme::strip_legacy_markup(&m.text))
                                                    .filter(|s| !s.is_empty())
                                                    .collect();
                                                if !msg_lines.is_empty() {
                                                    // The newest line stays in view above the chat box; the oldest leave at the top.
                                                    log.spawn(Node {
                                                        width: Val::Percent(100.0),
                                                        flex_grow: 1.0,
                                                        flex_basis: Val::Px(0.0),
                                                        min_height: Val::Px(0.0),
                                                        flex_direction: FlexDirection::Column,
                                                        justify_content: JustifyContent::FlexEnd,
                                                        row_gap: Val::Px(6.0),
                                                        overflow: Overflow::clip_y(),
                                                        ..default()
                                                    })
                                                    .with_children(|lines| {
                                                        for line in msg_lines {
                                                            lines.spawn((
                                                                Text::new(line),
                                                                fonts.body(12.0),
                                                                TextColor(TEXT_IVORY),
                                                                Node { flex_shrink: 0.0, ..default() },
                                                            ));
                                                        }
                                                    });
                                                } else if !rules_text.is_empty() {
                                                    log.spawn((
                                                        Text::new(rules_text),
                                                        fonts.body(12.5),
                                                        TextColor(TEXT_IVORY),
                                                    ));
                                                } else {
                                                    log.spawn((
                                                        Text::new(format!(
                                                            "{} ({}x{})  •  {}",
                                                            if st.map_name.is_empty() { "Random Theater" } else { st.map_name.as_str() },
                                                            st.map_size.0,
                                                            st.map_size.1,
                                                            cur_fmt,
                                                        )),
                                                        fonts.body(12.0),
                                                        TextColor(TEXT_WARM_SUB),
                                                    ));
                                                }
                                            });

                                        // Bottom Chat Input Strip + SEND plaque (fully live in networked games!)
                                        let chat_edit_path = crate::net::STAGING_EDIT;
                                        let chat_to_team = crate::net::staging_chat_to_team(&front.ui);
                                        let chat_text = front.ui.editbox_text(chat_edit_path).unwrap_or_default();
                                        let chat_focused = super::lobby::editbox_is_focused(front, chat_edit_path);
                                        chat_box
                                            .spawn(Node {
                                                width: Val::Percent(100.0),
                                                height: Val::Px(32.0),
                                                flex_direction: FlexDirection::Row,
                                                align_items: AlignItems::Center,
                                                column_gap: Val::Px(8.0),
                                                ..default()
                                            })
                                            .with_children(|bar| {
                                                if st.networked {
                                                    for (lbl, cmd) in [("ALL", "ChatToggleAll"), ("TEAM", "ChatToggleTeam")] {
                                                        bar.spawn((
                                                            theme::interactive_btn(),
                                                            Node {
                                                                height: Val::Px(30.0),
                                                                padding: UiRect::horizontal(Val::Px(10.0)),
                                                                justify_content: JustifyContent::Center,
                                                                align_items: AlignItems::Center,
                                                                border: UiRect::all(Val::Px(1.0)),
                                                                ..default()
                                                            },
                                                            BackgroundColor(STAGING_FIELD_STEEL),
                                                            BorderColor::all(if chat_to_team == (lbl == "TEAM") { theme::GOLD_BRIGHT } else { theme::BRONZE_RIM }),
                                                            MenuBtnVisual::StagingField { bronze: false },
                                                            MenuAction::FrontCommand(cmd.into()),
                                                        ))
                                                        .with_children(|cb| {
                                                            cb.spawn((Text::new(lbl), fonts.mono(10.5), TextColor(TEXT_IVORY)));
                                                        });
                                                    }
                                                }
                                                let mut inp_cmd = bar.spawn((
                                                    Node {
                                                        flex_grow: 1.0,
                                                        height: Val::Px(30.0),
                                                        padding: UiRect::horizontal(Val::Px(10.0)),
                                                        align_items: AlignItems::Center,
                                                        border: UiRect::all(Val::Px(1.0)),
                                                        overflow: Overflow::clip(),
                                                        ..default()
                                                    },
                                                    BackgroundColor(Color::srgba(0.042, 0.046, 0.052, 0.94)),
                                                    BorderColor::all(if chat_focused { theme::GOLD_BRIGHT } else { theme::BRONZE_RIM }),
                                                ));
                                                if st.networked {
                                                    inp_cmd.insert((
                                                        theme::interactive_btn(),
                                                        MenuAction::FocusEditbox(chat_edit_path.into()),
                                                    ));
                                                }
                                                inp_cmd.with_children(|inp| {
                                                    let disp = if !st.networked {
                                                        "Single-Player Skirmish — Configure battle rules or press LAUNCH when ready".to_string()
                                                    } else if chat_focused {
                                                        format!("{chat_text}|")
                                                    } else if chat_text.is_empty() {
                                                        "Click here to chat with commanders...".to_string()
                                                    } else {
                                                        chat_text.clone()
                                                    };
                                                    inp.spawn((
                                                        Text::new(disp),
                                                        fonts.body(11.5),
                                                        TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                                        TextColor(if st.networked && (!chat_text.is_empty() || chat_focused) {
                                                            TEXT_IVORY_BRIGHT
                                                        } else {
                                                            theme::TEXT_MUTED
                                                        }),
                                                    ));
                                                });
                                                if st.networked {
                                                    bar.spawn((
                                                        theme::interactive_btn(),
                                                        Node {
                                                            width: Val::Px(96.0),
                                                            height: Val::Px(30.0),
                                                            justify_content: JustifyContent::Center,
                                                            align_items: AlignItems::Center,
                                                            ..default()
                                                        },
                                                        plaque_plate(images, &art.btn_plaque_hover, 0.24),
                                                        MenuBtnVisual::Plaque { featured: true },
                                                        MenuAction::FrontCommand("ChatMessage".into()),
                                                    ))
                                                    .with_children(|sb| {
                                                        sb.spawn((
                                                            Text::new("SEND"),
                                                            fonts.heading(12.0),
                                                            TextColor(TEXT_IVORY_BRIGHT),
                                                        ));
                                                    });
                                                } else {
                                                    bar.spawn((
                                                        Node {
                                                            width: Val::Px(96.0),
                                                            height: Val::Px(30.0),
                                                            justify_content: JustifyContent::Center,
                                                            align_items: AlignItems::Center,
                                                            ..default()
                                                        },
                                                        plaque_plate(images, &art.btn_plaque_normal, 0.24).with_color(TINT_DIMMED),
                                                    ))
                                                    .with_children(|sb| {
                                                        sb.spawn((
                                                            Text::new("SEND"),
                                                            fonts.heading(12.0),
                                                            TextColor(TEXT_WARM_SUB),
                                                        ));
                                                    });
                                                }
                                            });
                                    });
                            });

                        // L2-Right (25%): Commanders & Session Summary Well
                        low_row
                            .spawn((
                                Node {
                                    width: Val::Percent(25.0),
                                    height: Val::Percent(100.0),
                                    ..default()
                                },
                                panel_plate(images, art, 0.42),
                                theme::panel_shadow(),
                            ))
                            .with_children(|players_outer| {
                                players_outer
                                    .spawn(Node {
                                        width: Val::Percent(100.0),
                                        height: Val::Percent(100.0),
                                        flex_direction: FlexDirection::Column,
                                        padding: UiRect::axes(Val::Px(20.0), Val::Px(18.0)),
                                        ..default()
                                    })
                                    .with_children(|players_box| {
                                        players_box
                                            .spawn((
                                                Node {
                                                    width: Val::Percent(100.0),
                                                    flex_grow: 1.0,
                                                    flex_direction: FlexDirection::Column,
                                                    padding: UiRect::axes(Val::Px(12.0), Val::Px(10.0)),
                                                    row_gap: Val::Px(5.0),
                                                    border: UiRect::all(Val::Px(1.0)),
                                                    overflow: Overflow::clip_y(),
                                                    ..default()
                                                },
                                                BackgroundColor(theme::GUNMETAL_WELL),
                                                BorderColor::all(ROW_BORDER_STEEL),
                                            ))
                                            .with_children(|pl| {
                                                pl.spawn((
                                                    Text::new("ACTIVE COMMANDERS"),
                                                    fonts.mono(10.5),
                                                    TextColor(theme::GOLD_BRASS),
                                                ));
                                                for k in st.teams.iter().flat_map(|t| t.kingdoms.iter()) {
                                                    if k.closed || matches!(k.occupant, aa_ui::staging::Occupant::None) {
                                                        continue;
                                                    }
                                                    let label = match &k.occupant {
                                                        aa_ui::staging::Occupant::Human { name, .. } => name.clone(),
                                                        aa_ui::staging::Occupant::Ai { name, .. } => format!("{name} (AI)"),
                                                        aa_ui::staging::Occupant::None => continue,
                                                    };
                                                    let dot_c = Color::srgb(k.color[0], k.color[1], k.color[2]);
                                                    pl.spawn(Node {
                                                        flex_direction: FlexDirection::Row,
                                                        align_items: AlignItems::Center,
                                                        column_gap: Val::Px(7.0),
                                                        ..default()
                                                    })
                                                    .with_children(|r| {
                                                        r.spawn((
                                                            Node {
                                                                width: Val::Px(8.0),
                                                                height: Val::Px(8.0),
                                                                border_radius: BorderRadius::MAX,
                                                                ..default()
                                                            },
                                                            BackgroundColor(dot_c),
                                                        ));
                                                        r.spawn((Text::new(label), fonts.body(12.0), TextColor(TEXT_IVORY)));
                                                    });
                                                }
                                            });
                                    });
                            });
                    });
            });
            });

            // ================= RIGHT CLASSICAL TWIN-COLUMN ARCHITECTURAL WING (exact match to frieze) =================
            // Framed left & right by identical 34px seamless fluted Corinthian limestone columns.
            body.spawn(Node {
                width: Val::Percent(STAGING_RIGHT_WING_PCT),
                min_width: Val::Px(STAGING_RIGHT_WING_MIN_W),
                flex_shrink: 0.0,
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Stretch,
                min_height: Val::Px(0.0),
                ..default()
            })
            .with_children(|right_wing| {
                // INNER-RIGHT FLUTED CORINTHIAN LIMESTONE COLUMN (aligned 0.0px under Pilaster 3)
                spawn_classical_column(right_wing, art, STAGING_COL_W, 43.0);

                // INTERIOR STONE-FRAMED STACK (Real Map Information + 3 Icon Tabs + 6 Bronze Plaques)
                right_wing
                    .spawn((
                        Node {
                            flex_grow: 1.0,
                            flex_basis: Val::Px(0.0),
                            height: Val::Percent(100.0),
                            flex_direction: FlexDirection::Column,
                            min_height: Val::Px(0.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.11, 0.11, 0.105)),
                    ))
                    .with_children(|right_col| {
                        // --- ZONE R1: Upper-Right Authentic Map Information Panel (43% height) ---
                        let preview_lines = parse_staging_map_info_lines(front);
                        right_col
                            .spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    // On a low screen this box gives way, so EXIT below never leaves the window.
                                    height: Val::Percent(43.0),
                                    min_height: Val::Px(0.0),
                                    padding: UiRect::all(Val::Px(6.0)),
                                    border: UiRect::bottom(Val::Px(3.0)),
                                    ..default()
                                },
                                BackgroundColor(Color::srgb(0.055, 0.058, 0.062)),
                                BorderColor::all(STONE_TRIM_LIGHT),
                            ))
                            .with_children(|mp_frame| {
                                let _ = map_blueprint;
                                mp_frame
                                    .spawn((
                                        Node {
                                            width: Val::Percent(100.0),
                                            height: Val::Percent(100.0),
                                            flex_direction: FlexDirection::Column,
                                            padding: UiRect::axes(Val::Px(12.0), Val::Px(10.0)),
                                            row_gap: Val::Px(3.0),
                                            border: UiRect::all(Val::Px(2.0)),
                                            overflow: Overflow::clip_y(),
                                            ..default()
                                        },
                                        BackgroundColor(Color::srgba(0.042, 0.046, 0.040, 0.96)),
                                        BorderColor::all(theme::BRONZE_RIM),
                                    ))
                                    .with_children(|info| {
                                        for (idx, (swatch, line)) in preview_lines.into_iter().enumerate() {
                                            if line.trim().is_empty() && swatch.is_none() {
                                                info.spawn(Node {
                                                    height: Val::Px(6.0),
                                                    flex_shrink: 0.0,
                                                    ..default()
                                                });
                                                continue;
                                            }
                                            if let Some(col) = swatch {
                                                info.spawn(Node {
                                                    width: Val::Percent(100.0),
                                                    flex_direction: FlexDirection::Row,
                                                    align_items: AlignItems::Center,
                                                    column_gap: Val::Px(7.0),
                                                    flex_shrink: 0.0,
                                                    ..default()
                                                })
                                                .with_children(|row| {
                                                    row.spawn((
                                                        Node {
                                                            width: Val::Px(8.0),
                                                            height: Val::Px(11.0),
                                                            border_radius: BorderRadius::all(Val::Px(1.5)),
                                                            border: UiRect::all(Val::Px(0.8)),
                                                            ..default()
                                                        },
                                                        BackgroundColor(col),
                                                        BorderColor::all(Color::srgba(0.95, 0.92, 0.84, 0.45)),
                                                    ));
                                                    row.spawn((
                                                        Text::new(line),
                                                        fonts.label(12.5),
                                                        TextColor(TEXT_IVORY_BRIGHT),
                                                        text_shadow_soft(),
                                                    ));
                                                });
                                            } else {
                                                let is_title = idx == 0;
                                                info.spawn((
                                                    Text::new(line),
                                                    if is_title { fonts.heading(15.5) } else { fonts.body(12.5) },
                                                    TextColor(if is_title { TEXT_IVORY_BRIGHT } else { TEXT_IVORY }),
                                                    text_shadow_soft(),
                                                ));
                                            }
                                        }
                                    });
                            });

                        // --- LOWER CARVED LIMESTONE ASHLAR BACKING FOR 3 ICON TABS + 6 BRONZE PLAQUES ---
                        right_col
                            .spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    flex_grow: 1.0,
                                    flex_shrink: 0.0,
                                    flex_direction: FlexDirection::Column,
                                    padding: UiRect::axes(Val::Px(12.0), Val::Px(10.0)),
                                    row_gap: Val::Px(10.0),
                                    ..default()
                                },
                                // Warm weathered classical limestone ashlar backing matching queue2-staging.png!
                                BackgroundColor(STONE_TRIM_MID),
                                BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
                                    ColorStop::auto(Color::srgb(0.655, 0.635, 0.592)),
                                    ColorStop::auto(Color::srgb(0.560, 0.542, 0.502)),
                                    ColorStop::auto(Color::srgb(0.495, 0.478, 0.440)),
                                ]))]),
                            ))
                            .with_children(|stone_bay| {
                                // --- ZONE R2: Middle-Right 3 Compact Metallic Icon Tabs (Scores / Rules / Options) ---
                                // Matches native `crates/aa-ui/src/staging.rs:331-333, 496-498`:
                                //   ScoreButton       -> StagingOpenScoring (enabled = scoring_available)
                                //   GameOptionsButton -> OpenSettings       (enabled = networked && local_is_host)
                                //   OptionsButton     -> StagingOpenOptions (enabled = true, Network tab)
                                stone_bay
                                    .spawn((
                                        Node {
                                            width: Val::Percent(100.0),
                                            height: Val::Px(52.0),
                                            flex_direction: FlexDirection::Row,
                                            align_items: AlignItems::Center,
                                            column_gap: Val::Px(8.0),
                                            padding: UiRect::axes(Val::Px(6.0), Val::Px(4.0)),
                                            border: UiRect::all(Val::Px(1.5)),
                                            ..default()
                                        },
                                        BackgroundColor(Color::srgba(0.145, 0.142, 0.135, 0.78)),
                                        BorderColor::all(STONE_TRIM_DARK),
                                    ))
                                    .with_children(|tabs| {
                                        let tab_specs = staging_icon_tabs(st);
                                        let icons = [
                                            art.icon_encyclopedia.clone(),
                                            art.icon_objectives.clone(),
                                            art.icon_wrench.clone(),
                                        ];
                                        for (spec, icon) in tab_specs.into_iter().zip(icons) {
                                            let dimmed = !spec.enabled;
                                            let mut ib_cmd = tabs.spawn((
                                                Node {
                                                    flex_grow: 1.0,
                                                    flex_basis: Val::Px(0.0),
                                                    height: Val::Px(42.0),
                                                    flex_direction: FlexDirection::Column,
                                                    justify_content: JustifyContent::Center,
                                                    align_items: AlignItems::Center,
                                                    row_gap: Val::Px(1.0),
                                                    ..default()
                                                },
                                                slot_plate(images, &art.slot_recessed, 0.30)
                                                    .with_color(if dimmed { TINT_DIMMED } else { TINT_NORMAL }),
                                                MenuBtnVisual::IconSlot { dimmed },
                                            ));
                                            if spec.enabled {
                                                ib_cmd.insert((theme::interactive_btn(), spec.action));
                                            }
                                            ib_cmd.with_children(|ib| {
                                                ib.spawn((
                                                    Node { width: Val::Px(19.0), height: Val::Px(19.0), ..default() },
                                                    ImageNode::new(icon).with_color(if dimmed {
                                                        TINT_DIMMED
                                                    } else {
                                                        TEXT_IVORY_BRIGHT
                                                    }),
                                                ));
                                                ib.spawn((
                                                    Text::new(spec.label),
                                                    fonts.mono(8.5),
                                                    TextColor(if dimmed { theme::TEXT_MUTED } else { theme::GOLD_BRIGHT }),
                                                ));
                                            });
                                        }
                                    });

                                // --- ZONE R3: Lower-Right Riveted Bronze Plaques ---
                                // Matches native `crates/aa-ui/src/staging.rs:487-490, 943-953`:
                                // tight top cluster (map sources), flexible spacer, tight bottom cluster (action + EXIT).
                                stone_bay
                                    .spawn(Node {
                                        width: Val::Percent(100.0),
                                        flex_grow: 1.0,
                                        flex_direction: FlexDirection::Column,
                                        justify_content: JustifyContent::FlexStart,
                                        min_height: Val::Px(0.0),
                                        ..default()
                                    })
                                    .with_children(|stack| {
                                        let save_widget_enabled = front
                                            .ui
                                            .widget("Root/StagingMenu/SaveButton")
                                            .map(|w| w.flags & aa_ui::state::widget_flag::ENABLED != 0);
                                        let (map_buttons, action_buttons) =
                                            staging_right_panel_buttons(st, save_widget_enabled);

                                        stack
                                            .spawn(Node {
                                                width: Val::Percent(100.0),
                                                flex_direction: FlexDirection::Column,
                                                row_gap: Val::Px(7.0),
                                                ..default()
                                            })
                                            .with_children(|top_grp| {
                                                for btn in map_buttons {
                                                    if btn.enabled {
                                                        spawn_full_width_plaque(
                                                            top_grp,
                                                            fonts,
                                                            art,
                                                            images,
                                                            btn.label,
                                                            btn.height,
                                                            MenuAction::FrontCommand(btn.command.into()),
                                                            btn.featured,
                                                            btn.crimson,
                                                        );
                                                    } else {
                                                        spawn_full_width_plaque_disabled(
                                                            top_grp,
                                                            fonts,
                                                            art,
                                                            images,
                                                            btn.label,
                                                            btn.height,
                                                        );
                                                    }
                                                }
                                            });

                                        // Flexible spacer separating map source buttons from bottom action buttons
                                        stack.spawn(Node {
                                            flex_grow: 1.0,
                                            min_height: Val::Px(12.0),
                                            ..default()
                                        });

                                        stack
                                            .spawn(Node {
                                                width: Val::Percent(100.0),
                                                flex_direction: FlexDirection::Column,
                                                row_gap: Val::Px(7.0),
                                                ..default()
                                            })
                                            .with_children(|bot_grp| {
                                                for btn in action_buttons {
                                                    if btn.enabled {
                                                        spawn_full_width_plaque(
                                                            bot_grp,
                                                            fonts,
                                                            art,
                                                            images,
                                                            btn.label,
                                                            btn.height,
                                                            MenuAction::FrontCommand(btn.command.into()),
                                                            btn.featured,
                                                            btn.crimson,
                                                        );
                                                    } else {
                                                        spawn_full_width_plaque_disabled(
                                                            bot_grp,
                                                            fonts,
                                                            art,
                                                            images,
                                                            btn.label,
                                                            btn.height,
                                                        );
                                                    }
                                                }
                                            });
                                    });
                            });
                    });

                // FAR-RIGHT FLUTED CORINTHIAN LIMESTONE COLUMN (aligned 0.0px under Pilaster 4)
                spawn_classical_column(right_wing, art, STAGING_COL_W, 43.0);
            });
        });

        // Bottom Classical Carved-Limestone Plinth Rail (anchors twin fluted columns at bottom edge)
        p.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(14.0),
                border: UiRect::new(Val::Px(0.0), Val::Px(0.0), Val::Px(2.0), Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(STONE_TRIM_MID),
            BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
                ColorStop::auto(STONE_TRIM_LIGHT),
                ColorStop::auto(STONE_TRIM_MID),
                ColorStop::auto(STONE_TRIM_DARK),
            ]))]),
            BorderColor {
                top: Color::srgb(0.84, 0.82, 0.77),
                bottom: STONE_TRIM_DARK,
                left: STONE_TRIM_DARK,
                right: STONE_TRIM_DARK,
            },
        ));
    });

    root
}

/// Floating unclipped Staging dropdown menu popup (`GlobalZIndex(180)`).
fn spawn_staging_dropdown_popup(
    commands: &mut Commands,
    fonts: &ModernFonts,
    front: &Front,
    id: StagingDropdownId,
    trigger_rect: Rect,
    vp_w: f32,
    vp_h: f32,
) -> Entity {
    let options = staging_dropdown_options(front, id);
    let row_h = 28.0_f32;
    let popup_w = trigger_rect.width().max(176.0);
    let max_popup_h = (vp_h - 24.0).min(340.0);
    let content_h = options.len() as f32 * row_h;
    let popup_h = (content_h + 8.0).min(max_popup_h);
    let visible_h = (popup_h - 8.0).max(row_h);
    let max_scroll = (content_h - visible_h).max(0.0);
    let selected_idx = options.iter().position(|(_, _, sel)| *sel).unwrap_or(0);
    let init_scroll = if max_scroll > 0.5 {
        let sel_top = selected_idx as f32 * row_h;
        if sel_top + row_h > visible_h {
            (sel_top - (visible_h - row_h) * 0.5).clamp(0.0, max_scroll)
        } else {
            0.0
        }
    } else {
        0.0
    };
    let track_h = (visible_h - 2.0).max(16.0);
    let thumb_h = if max_scroll > 0.5 {
        ((visible_h / content_h) * track_h).clamp(24.0, track_h)
    } else {
        track_h
    };

    let below_y = trigger_rect.max.y + 2.0;
    let top = if below_y + popup_h > vp_h - 12.0 {
        (trigger_rect.min.y - popup_h - 2.0).max(12.0)
    } else {
        below_y
    };
    let left = trigger_rect.min.x.clamp(8.0, (vp_w - popup_w - 8.0).max(8.0));

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            GlobalZIndex(180),
            StagingDropdownPopupRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|layer| {
        layer.spawn((
            theme::interactive_btn(),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            ZIndex(1),
            BackgroundColor(Color::NONE),
            StagingDropdownDismiss,
        ));

        layer
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(left),
                    top: Val::Px(top),
                    width: Val::Px(popup_w),
                    height: Val::Px(popup_h),
                    padding: UiRect::all(Val::Px(3.0)),
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px(2.0),
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(3.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                ZIndex(2),
                BackgroundColor(Color::srgba(0.072, 0.068, 0.056, 0.99)),
                BorderColor::all(theme::GOLD_BRIGHT),
                theme::panel_shadow(),
            ))
            .with_children(|card| {
                let mut list_ent = card.spawn((
                    Node {
                        flex_grow: 1.0,
                        height: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        overflow: Overflow::scroll_y(),
                        ..default()
                    },
                    ScrollPosition(Vec2::new(0.0, init_scroll)),
                ));
                list_ent.with_children(|list| {
                    for (idx, (_, label, selected)) in options.into_iter().enumerate() {
                        list.spawn((
                            theme::interactive_btn(),
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Px(row_h),
                                flex_shrink: 0.0,
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                padding: UiRect::horizontal(Val::Px(9.0)),
                                border: UiRect::left(Val::Px(if selected { 3.0 } else { 0.0 })),
                                ..default()
                            },
                            BackgroundColor(if selected {
                                Color::srgba(0.185, 0.155, 0.095, 0.96)
                            } else {
                                Color::NONE
                            }),
                            BorderColor::all(theme::GOLD_BRIGHT),
                            MenuBtnVisual::DropdownItem { selected },
                            StagingDropdownOption(id, idx),
                        ))
                        .with_children(|item| {
                            item.spawn((
                                Text::new(label),
                                fonts.label(12.0),
                                TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                TextColor(if selected { theme::GOLD_BRIGHT } else { TEXT_IVORY_BRIGHT }),
                                text_shadow_soft(),
                            ));
                        });
                    }
                });
                let list_id = list_ent.id();
                let mut thumb_entity = None;
                if max_scroll > 0.5 {
                    let thumb_top = super::dropdown_thumb_top(init_scroll, max_scroll, track_h, thumb_h);
                    card.spawn((
                        Node {
                            width: Val::Px(8.0),
                            height: Val::Px(track_h),
                            flex_shrink: 0.0,
                            border_radius: BorderRadius::all(Val::Px(3.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.035, 0.040, 0.032, 0.94)),
                    ))
                    .with_children(|track| {
                        let te = track
                            .spawn((
                                Node {
                                    position_type: PositionType::Absolute,
                                    left: Val::Px(1.0),
                                    right: Val::Px(1.0),
                                    top: Val::Px(thumb_top),
                                    height: Val::Px(thumb_h),
                                    border_radius: BorderRadius::all(Val::Px(3.0)),
                                    ..default()
                                },
                                BackgroundColor(theme::GOLD_BRASS),
                                super::DropdownScrollThumb,
                            ))
                            .id();
                        thumb_entity = Some(te);
                    });
                }
                card.commands().entity(list_id).insert(super::DropdownScrollList {
                    max_scroll,
                    track_h,
                    thumb_h,
                    thumb_entity,
                });
            });
    });

    root
}

/// Extract authentic Legacy `MapPreviewLabel` lines (including `<color=r,g,b>` swatches)
/// so the Staging map square displays the exact map info instead of a placeholder radar grid.
fn parse_staging_map_info_lines(front: &Front) -> Vec<(Option<Color>, String)> {
    let raw = front
        .ui
        .widget("Root/StagingMenu/MapPreviewPanel/MapPreviewViewport/ItemPanel/MapPreviewLabel")
        .and_then(|w| match &w.sub_ve {
            Some(aa_ui::ve::ViewElement { kind: aa_ui::ve::VeKind::Label(l), .. }) if !l.text.trim().is_empty() => {
                Some(l.text.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| aa_ui::staging::map_preview_text(&front.ui, &front.custom.state));

    let mut out = Vec::new();
    for raw_line in raw.split('\n') {
        let mut swatch = None;
        let mut rest = raw_line.trim_end_matches('\r');
        if let Some(after) = rest.strip_prefix("<color=")
            && let Some(end) = after.find('>')
        {
            let nums: Vec<f32> = after[..end]
                .split(',')
                .filter_map(|p| p.trim().parse::<f32>().ok())
                .collect();
            if nums.len() >= 3 {
                swatch = Some(Color::srgb(nums[0].clamp(0.0, 1.0), nums[1].clamp(0.0, 1.0), nums[2].clamp(0.0, 1.0)));
            }
            rest = &after[end + 1..];
        }
        let clean = theme::strip_legacy_markup(rest);
        out.push((swatch, clean));
    }
    if out.iter().all(|(sw, l)| sw.is_none() && l.trim().is_empty()) {
        let st = &front.custom.state;
        out.push((None, if st.map_name.is_empty() { "Random Theater".into() } else { st.map_name.clone() }));
        out.push((None, format!("{}x{},", st.map_size.0, st.map_size.1)));
        out.push((None, String::new()));
        for k in st.teams.iter().flat_map(|t| t.kingdoms.iter()).filter(|k| !k.closed) {
            out.push((
                Some(Color::srgb(k.color[0], k.color[1], k.color[2])),
                k.record_name.clone(),
            ));
        }
    }
    out
}

#[derive(Clone, Debug)]
struct StagingIconTabSpec {
    label: &'static str,
    enabled: bool,
    action: MenuAction,
}

fn staging_icon_tabs(st: &aa_ui::staging::StagingState) -> [StagingIconTabSpec; 3] {
    [
        StagingIconTabSpec {
            label: "SCORES",
            enabled: st.scoring_available,
            action: MenuAction::FrontCommand("StagingOpenScoring".into()),
        },
        StagingIconTabSpec {
            label: "RULES",
            enabled: st.networked && st.local_is_host,
            action: MenuAction::FrontCommand("OpenSettings".into()),
        },
        StagingIconTabSpec {
            label: "OPTIONS",
            enabled: true,
            action: MenuAction::OpenSettings(SettingsTab::Network),
        },
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct StagingPlaqueSpec {
    label: &'static str,
    command: &'static str,
    height: f32,
    enabled: bool,
    featured: bool,
    crimson: bool,
}

fn staging_right_panel_buttons(
    st: &aa_ui::staging::StagingState,
    save_widget_enabled: Option<bool>,
) -> (Vec<StagingPlaqueSpec>, Vec<StagingPlaqueSpec>) {
    let host = st.local_is_host;
    let net = st.networked;
    let save_enabled = !net && host && save_widget_enabled.unwrap_or(true);
    let top = vec![
        StagingPlaqueSpec {
            label: "RANDOM MAP",
            command: "SelectLaunchType RANDOM_MAP",
            height: 46.0,
            enabled: host,
            featured: false,
            crimson: false,
        },
        StagingPlaqueSpec {
            label: "SCENARIO MAP",
            command: "SelectLaunchType LOAD_MAP",
            height: 46.0,
            enabled: host,
            featured: false,
            crimson: false,
        },
        StagingPlaqueSpec {
            label: "SAVED GAME",
            command: "SelectLaunchType LOAD_SAVED_GAME",
            height: 46.0,
            enabled: save_enabled,
            featured: false,
            crimson: false,
        },
        StagingPlaqueSpec {
            label: "FILM",
            command: "SelectLaunchType LOAD_FILM",
            height: 46.0,
            enabled: host,
            featured: false,
            crimson: false,
        },
    ];

    let mut bottom = Vec::with_capacity(2);
    if host {
        if st.countdown {
            bottom.push(StagingPlaqueSpec {
                label: "ABORT LAUNCH",
                command: "StagingAbortLaunch",
                height: 48.0,
                enabled: true,
                featured: false,
                crimson: true,
            });
        } else {
            bottom.push(StagingPlaqueSpec {
                label: "LAUNCH",
                command: "StagingLaunch",
                height: 48.0,
                enabled: true,
                featured: true,
                crimson: false,
            });
        }
    } else {
        let local_ready = st.local_ready
            || st
                .teams
                .iter()
                .flat_map(|t| t.kingdoms.iter())
                .any(|k| {
                    matches!(
                        k.occupant,
                        aa_ui::staging::Occupant::Human { local: true, ready: true, .. }
                    )
                });
        bottom.push(StagingPlaqueSpec {
            label: if local_ready { "CANCEL READY" } else { "READY" },
            command: if local_ready { "StagingReady 0" } else { "StagingReady 1" },
            height: 48.0,
            enabled: st.local_has_kingdom,
            featured: !local_ready && st.local_has_kingdom,
            crimson: false,
        });
    }
    bottom.push(StagingPlaqueSpec {
        label: "EXIT",
        command: "StagingExit",
        height: 46.0,
        enabled: true,
        featured: false,
        crimson: false,
    });
    (top, bottom)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_full_width_plaque(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    label: &str,
    height: f32,
    action: MenuAction,
    featured: bool,
    crimson: bool,
) {
    let tex = if crimson {
        &art.btn_quit_normal
    } else if featured {
        &art.btn_plaque_hover
    } else {
        &art.btn_plaque_normal
    };
    let visual = if crimson {
        MenuBtnVisual::CrimsonPlaque
    } else {
        MenuBtnVisual::Plaque { featured }
    };
    parent
        .spawn((
            theme::interactive_btn(),
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(height),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            plaque_plate(images, tex, 0.34),
            visual,
            action,
        ))
        .with_children(|b| {
            b.spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::horizontal(Val::Px(24.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|inner| {
                inner.spawn((
                    Text::new(label),
                    fonts.heading(15.0),
                    TextLayout::new(Justify::Center, LineBreak::NoWrap),
                    TextColor(TEXT_IVORY_BRIGHT),
                    text_shadow_crisp(),
                ));
            });
        });
}

pub(super) fn spawn_full_width_plaque_disabled(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    label: &str,
    height: f32,
) {
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(height),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            plaque_plate(images, &art.btn_plaque_normal, 0.34).with_color(TINT_DIMMED),
        ))
        .with_children(|b| {
            b.spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::horizontal(Val::Px(24.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|inner| {
                inner.spawn((
                    Text::new(label),
                    fonts.heading(15.0),
                    TextLayout::new(Justify::Center, LineBreak::NoWrap),
                    TextColor(theme::TEXT_MUTED),
                ));
            });
        });
}

// ---------------------------------------------------------------------------
// 4. Tactical Loading Screen (Exact loading_screen.tgi Spatial Anchors)
// ---------------------------------------------------------------------------

fn loading_badge_label(nation: Option<&str>) -> String {
    let palette = theme::faction_palette(nation.unwrap_or(""));
    match nation.map(str::trim) {
        Some(n) if !n.is_empty() && palette.full_name == "COMMAND" => n.to_ascii_uppercase(),
        _ => palette.full_name.to_string(),
    }
}

fn spawn_loading(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    front: &Front,
) -> Entity {
    let (map_name, map_desc, nation, _mission_textures) = front.loading_display_info();
    let badge_label = loading_badge_label(nation.as_deref());
    let status = front.loading_status_text();
    let finished = front.loading_finished();

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.055, 0.063, 0.075)),
            BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom_right(vec![
                ColorStop::auto(Color::srgb(0.095, 0.096, 0.102)),
                ColorStop::auto(Color::srgb(0.050, 0.052, 0.056)),
                ColorStop::auto(Color::srgb(0.088, 0.074, 0.055)),
            ]))]),
            GlobalZIndex(45),
            ModernMenuRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|p| {
        // Upper-Left Header (Nation Badge + Map Title)
        p.spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(52.0),
            top: Val::Px(56.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(6.0),
            ..default()
        })
        .with_children(|hdr| {
            hdr.spawn(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                ..default()
            })
            .with_children(|r| {
                r.spawn((
                    Node { width: Val::Px(26.0), height: Val::Px(26.0), ..default() },
                    ImageNode::new(art.star_medallion.clone()),
                ));
                r.spawn((
                    Text::new(badge_label),
                    fonts.mono(13.0),
                    TextColor(theme::GOLD_BRIGHT),
                    text_shadow_soft(),
                ));
            });
            hdr.spawn((
                Text::new(if map_name.is_empty() { "DEPLOYING TO BATTLEFIELD" } else { map_name.as_str() }),
                fonts.display(38.0),
                TextColor(TEXT_IVORY_BRIGHT),
                text_shadow_crisp(),
            ));
        });

        // Left Briefing Card (Exact MapDescriptionLabel Anchor)
        p.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(52.0),
                top: Val::Px(156.0),
                width: Val::Px(780.0),
                height: Val::Px(460.0),
                ..default()
            },
            panel_plate(images, art, 0.46),
            theme::panel_shadow(),
        ))
        .with_children(|brief_outer| {
            brief_outer
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    padding: UiRect::all(Val::Px(24.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    ..default()
                })
                .with_children(|brief| {
                    brief.spawn((
                        Text::new("THEATER BRIEFING"),
                        fonts.heading(15.0),
                        TextColor(theme::GOLD_BRIGHT),
                        text_shadow_soft(),
                    ));
                    brief
                        .spawn((
                            Node {
                                width: Val::Percent(100.0),
                                flex_grow: 1.0,
                                padding: UiRect::all(Val::Px(16.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                overflow: Overflow::clip_y(),
                                ..default()
                            },
                            BackgroundColor(theme::GUNMETAL_WELL),
                            BorderColor::all(ROW_BORDER_STEEL),
                        ))
                        .with_children(|well| {
                            let clean_desc = theme::strip_legacy_markup(&map_desc);
                            well.spawn((
                                Text::new(if clean_desc.is_empty() {
                                    "Preparing terrain sectors, supply routes, and command headquarters..."
                                } else {
                                    clean_desc.as_str()
                                }),
                                fonts.body(14.5),
                                TextColor(TEXT_IVORY),
                            ));
                        });
                });
        });

        // Bottom Footer: Bottom-Left Status + Gauge | Bottom-Right CONTINUE plaque (exact load2-finished.png!)
        p.spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(52.0),
            right: Val::Px(52.0),
            bottom: Val::Px(44.0),
            height: Val::Px(76.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::FlexEnd,
            ..default()
        })
        .with_children(|foot| {
            foot.spawn(Node {
                width: Val::Px(620.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(10.0),
                ..default()
            })
            .with_children(|st_col| {
                st_col.spawn((
                    Text::new(status.to_ascii_uppercase()),
                    fonts.mono(13.5),
                    TextColor(TEXT_IVORY_BRIGHT),
                    text_shadow_soft(),
                ));
                st_col
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(10.0),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.055, 0.060, 0.066)),
                        BorderColor::all(theme::BRONZE_RIM),
                    ))
                    .with_children(|bar| {
                        bar.spawn((
                            Node {
                                width: Val::Percent(if finished { 100.0 } else { 62.0 }),
                                height: Val::Percent(100.0),
                                ..default()
                            },
                            BackgroundColor(if finished { theme::INCOME_GREEN } else { theme::GOLD_BRIGHT }),
                        ));
                    });
            });

            if finished {
                spawn_plaque_button(
                    foot,
                    fonts,
                    art,
                    images,
                    "CONTINUE",
                    260.0,
                    48.0,
                    MenuAction::FrontCommand("UserReady".into()),
                    true,
                    false,
                );
            }
        });
    });

    root
}

// ---------------------------------------------------------------------------
// 5. In-Game Pause Menu & Modal Dialogs (Exact game_menu.tgi Vertical Order!)
// ---------------------------------------------------------------------------

fn spawn_pause_modal(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    battle_files_enabled: bool,
    connections_enabled: bool,
    leave_label: &str,
) -> Entity {
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(theme::BG_BACKDROP_SCRIM),
            GlobalZIndex(120),
            ModernModalRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|p| {
        p.spawn((
            Node {
                width: Val::Px(360.0),
                ..default()
            },
            panel_plate(images, art, 0.48),
            theme::panel_shadow(),
        ))
        .with_children(|card_outer| {
            card_outer
                .spawn(Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::axes(Val::Px(34.0), Val::Px(30.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(11.0),
                    ..default()
                })
                .with_children(|card| {
                    // Exact original `game_menu.tgi` labels & order (no extra header, all 7 buttons):
                    // Options | Load | Save | Connection Status  ---  Abort Mission | Quit Axis & Allies | Return To Game
                    spawn_pause_plaque(
                        card,
                        fonts,
                        art,
                        images,
                        "Options",
                        Some(MenuAction::OpenSettings(SettingsTab::Gameplay)),
                    );
                    spawn_pause_plaque(
                        card,
                        fonts,
                        art,
                        images,
                        "Load",
                        battle_files_enabled.then(|| MenuAction::FrontCommand("GameLoadDialog".into())),
                    );
                    spawn_pause_plaque(
                        card,
                        fonts,
                        art,
                        images,
                        "Save",
                        battle_files_enabled.then(|| MenuAction::FrontCommand("GameSaveDialog".into())),
                    );
                    spawn_pause_plaque(
                        card,
                        fonts,
                        art,
                        images,
                        "Connection Status",
                        connections_enabled.then(|| MenuAction::FrontCommand("DisplayConnectionStatus".into())),
                    );

                    // Warm brushed-brass horizontal divider
                    card.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(2.5),
                            margin: UiRect::vertical(Val::Px(8.0)),
                            ..default()
                        },
                        BackgroundColor(theme::GOLD_BRASS),
                    ));

                    spawn_pause_plaque(
                        card,
                        fonts,
                        art,
                        images,
                        leave_label,
                        Some(MenuAction::FrontCommand("RequestFinishedConfirm".into())),
                    );
                    spawn_pause_plaque(
                        card,
                        fonts,
                        art,
                        images,
                        "Quit Axis & Allies",
                        Some(MenuAction::FrontCommand("QuitConfirm".into())),
                    );
                    spawn_pause_plaque(
                        card,
                        fonts,
                        art,
                        images,
                        "Return To Game",
                        Some(MenuAction::FrontCommand("ReturnToGame".into())),
                    );
                });
        });
    });

    root
}

fn spawn_pause_plaque(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    label: &str,
    action: Option<MenuAction>,
) {
    let enabled = action.is_some();
    let mut ent = parent.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(42.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        plaque_plate(images, &art.btn_plaque_hover, 0.30).with_color(if enabled {
            Color::srgb(0.90, 0.86, 0.78)
        } else {
            Color::srgba(0.55, 0.52, 0.48, 0.65)
        }),
    ));
    if let Some(act) = action {
        ent.insert((theme::interactive_btn(), MenuBtnVisual::AntiqueBrassPlaque, act));
    }
    ent.with_children(|b| {
        b.spawn((
            Text::new(label),
            fonts.heading(15.5),
            TextLayout::new(Justify::Center, LineBreak::NoWrap),
            TextColor(if enabled {
                TEXT_IVORY_BRIGHT
            } else {
                Color::srgba(0.68, 0.66, 0.60, 0.62)
            }),
            text_shadow_crisp(),
        ));
    });
}

fn spawn_message_box_modal(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    req: &aa_ui::message_box::MessageBoxRequest,
    prompt_path: Option<&str>,
    prompt_text: Option<&str>,
    prompt_focused: bool,
) -> Entity {
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(theme::BG_BACKDROP_SCRIM),
            GlobalZIndex(130),
            ModernModalRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|p| {
        p.spawn((
            Node {
                width: Val::Px(486.0),
                ..default()
            },
            panel_plate(images, art, 0.48),
            theme::panel_shadow(),
        ))
        .with_children(|card_outer| {
            card_outer
                .spawn(Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::all(Val::Px(28.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(16.0),
                    ..default()
                })
                .with_children(|card| {
                    card.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(10.0),
                        ..default()
                    })
                    .with_children(|hdr| {
                        hdr.spawn((
                            Node { width: Val::Px(22.0), height: Val::Px(22.0), ..default() },
                            ImageNode::new(art.icon_objectives.clone()).with_color(theme::GOLD_BRIGHT),
                        ));
                        hdr.spawn((
                            Text::new("COMMAND NOTICE"),
                            fonts.heading(16.5),
                            TextColor(theme::GOLD_BRIGHT),
                            text_shadow_soft(),
                        ));
                    });

                    card.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            padding: UiRect::all(Val::Px(14.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(ROW_WELL_ODD),
                        BorderColor::all(ROW_BORDER_STEEL),
                    ))
                    .with_children(|msg| {
                        msg.spawn((
                            Text::new(theme::strip_legacy_markup(&req.text)),
                            fonts.body(14.5),
                            TextColor(TEXT_IVORY),
                        ));
                    });

                    if let Some(ep) = prompt_path {
                        let txt = prompt_text.unwrap_or("");
                        card.spawn((
                            theme::interactive_btn(),
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Px(34.0),
                                padding: UiRect::horizontal(Val::Px(10.0)),
                                align_items: AlignItems::Center,
                                border: UiRect::all(Val::Px(1.2)),
                                overflow: Overflow::clip(),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.036, 0.040, 0.046, 0.96)),
                            BorderColor::all(if prompt_focused { theme::GOLD_BRIGHT } else { theme::BRONZE_RIM }),
                            MenuAction::FocusEditbox(ep.to_string()),
                        ))
                        .with_children(|inp| {
                            inp.spawn((
                                Text::new(if prompt_focused {
                                    format!("{txt}|")
                                } else {
                                    txt.to_string()
                                }),
                                fonts.body(13.5),
                                TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                TextColor(TEXT_IVORY_BRIGHT),
                            ));
                        });
                    }

                    card.spawn(Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::FlexEnd,
                        column_gap: Val::Px(10.0),
                        ..default()
                    })
                    .with_children(|row| {
                        for (i, (label, cmd)) in req.buttons.iter().enumerate() {
                            let primary = i == 0;
                            let is_quit = cmd.eq_ignore_ascii_case("Quit");
                            spawn_plaque_button(
                                row,
                                fonts,
                                art,
                                images,
                                &theme::strip_legacy_markup(label).to_ascii_uppercase(),
                                132.0,
                                40.0,
                                MenuAction::CloseMessageBoxIdx(i),
                                primary && !is_quit,
                                is_quit,
                            );
                        }
                    });
                });
        });
    });

    root
}

#[allow(clippy::too_many_arguments)]
fn spawn_modal_plaque(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    label: &str,
    action: MenuAction,
    featured: bool,
    crimson: bool,
) {
    let tex = if crimson {
        &art.btn_quit_normal
    } else if featured {
        &art.btn_plaque_hover
    } else {
        &art.btn_plaque_normal
    };
    let visual = if crimson {
        MenuBtnVisual::CrimsonPlaque
    } else {
        MenuBtnVisual::Plaque { featured }
    };
    parent
        .spawn((
            theme::interactive_btn(),
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(44.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            plaque_plate(images, tex, 0.36),
            visual,
            action,
        ))
        .with_children(|b| {
            b.spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::horizontal(Val::Px(26.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|inner| {
                inner.spawn((
                    Text::new(label),
                    fonts.heading(14.5),
                    TextColor(if featured || crimson { TEXT_IVORY_BRIGHT } else { TEXT_IVORY }),
                    text_shadow_crisp(),
                ));
            });
        });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_plaque_button(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    label: &str,
    width: f32,
    height: f32,
    action: MenuAction,
    featured: bool,
    crimson: bool,
) {
    let tex = if crimson {
        &art.btn_quit_normal
    } else if featured {
        &art.btn_plaque_hover
    } else {
        &art.btn_plaque_normal
    };
    let visual = if crimson {
        MenuBtnVisual::CrimsonPlaque
    } else {
        MenuBtnVisual::Plaque { featured }
    };
    parent
        .spawn((
            theme::interactive_btn(),
            Node {
                min_width: Val::Px(width),
                height: Val::Px(height),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            plaque_plate(images, tex, 0.34),
            visual,
            action,
        ))
        .with_children(|b| {
            b.spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::horizontal(Val::Px(24.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|inner| {
                inner.spawn((
                    Text::new(label),
                    fonts.heading(14.5),
                    TextLayout::new(Justify::Center, LineBreak::NoWrap),
                    TextColor(if featured || crimson { TEXT_IVORY_BRIGHT } else { TEXT_IVORY }),
                    text_shadow_crisp(),
                ));
            });
        });
}

// ---------------------------------------------------------------------------
// 6. Post-Battle Scoring Screen (Exact scoring.tgi 3-Zone Structure!)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct ChartTicks {
    /// Snapshot count (max across kingdoms).
    count: i32,
    x_ticks: Vec<(f32, String)>,
    y_ticks: Vec<(f32, i32)>,
    y_low: i32,
    y_high: i32,
    y_step: i32,
}

/// Exact `{1, 2, 5} * 10^k` tick range algorithm matching original `ScoreGraph` (`scoring.rs`).
fn compute_chart_ticks(series: &[Vec<f32>], is_string: bool, x_max_ticks: i32, y_max_ticks: i32) -> ChartTicks {
    const STEPS: [i32; 3] = [1, 2, 5];
    let (mut min_v, mut max_v) = (0i32, 0i32);
    let mut count = 0i32;
    for values in series {
        if !is_string {
            for &v in values {
                if v < min_v as f32 {
                    min_v = v.floor() as i32;
                }
                if v > max_v as f32 {
                    max_v = v.ceil() as i32;
                }
            }
        }
        count = count.max(values.len() as i32);
    }
    let bump = |i: &mut usize, e: &mut u32| -> i32 {
        *i += 1;
        if *i > 2 {
            *i = 0;
            *e += 1;
        }
        STEPS[*i] * 10i32.pow(*e)
    };
    let (mut i, mut e) = (0usize, 0u32);
    let mut x_step = 1i32;
    let mut x_count;
    loop {
        x_count = count / x_step;
        if x_count <= x_max_ticks {
            break;
        }
        x_step = bump(&mut i, &mut e);
    }
    let (mut i, mut e) = (0usize, 0u32);
    let mut y_step = 1i32;
    let (mut y_low, mut y_high);
    loop {
        y_high = if max_v > 0 { max_v / y_step + i32::from(max_v % y_step != 0) } else { 0 };
        y_low = if min_v < 0 { -(min_v / y_step) + i32::from(-min_v % y_step != 0) } else { 0 };
        if y_low + 1 + y_high <= y_max_ticks {
            break;
        }
        y_step = bump(&mut i, &mut e);
    }
    if x_count < 2 {
        x_count = 2;
    }
    if y_low + y_high < 1 {
        y_high = 1;
        if min_v < 0 {
            y_low = 1;
        }
    }
    let x_denom = (count - 1).max(1) as f32;
    let x_ticks: Vec<(f32, String)> = if count <= 1 {
        vec![(0.0, "0".into()), (1.0, if count == 1 { "1".into() } else { "—".into() })]
    } else {
        (0..=x_count)
            .filter_map(|ti| {
                let s = ti * x_step;
                if s <= count - 1 || ti == 0 {
                    Some((s as f32 / x_denom, format!("{s}")))
                } else {
                    None
                }
            })
            .collect()
    };
    let span = ((y_high + y_low) * y_step).max(1) as f32;
    let y_ticks: Vec<(f32, i32)> = (-y_low..=y_high)
        .map(|j| {
            let val = j * y_step;
            let frac_from_bottom = ((j + y_low) * y_step) as f32 / span;
            (frac_from_bottom, val)
        })
        .collect();
    ChartTicks { count, x_ticks, y_ticks, y_low, y_high, y_step }
}

fn blend_px(buf: &mut [u8], w: u32, h: u32, x: i32, y: i32, rgb: [u8; 3], alpha: f32) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 || alpha <= 0.001 {
        return;
    }
    let idx = ((y as u32 * w + x as u32) * 4) as usize;
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    buf[idx] = (buf[idx] as f32 * inv + rgb[0] as f32 * a).round() as u8;
    buf[idx + 1] = (buf[idx + 1] as f32 * inv + rgb[1] as f32 * a).round() as u8;
    buf[idx + 2] = (buf[idx + 2] as f32 * inv + rgb[2] as f32 * a).round() as u8;
    buf[idx + 3] = 255;
}

fn draw_aa_segment(buf: &mut [u8], w: u32, h: u32, x0: f32, y0: f32, x1: f32, y1: f32, rgb: [u8; 3], radius: f32) {
    let pad = radius + 1.5;
    let min_x = (x0.min(x1) - pad).floor().max(0.0) as i32;
    let max_x = (x0.max(x1) + pad).ceil().min(w as f32 - 1.0) as i32;
    let min_y = (y0.min(y1) - pad).floor().max(0.0) as i32;
    let max_y = (y0.max(y1) + pad).ceil().min(h as f32 - 1.0) as i32;
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = dx * dx + dy * dy;
    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let pxf = px as f32 + 0.5;
            let pyf = py as f32 + 0.5;
            let t = if len_sq > 1e-4 {
                (((pxf - x0) * dx + (pyf - y0) * dy) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cx = x0 + t * dx;
            let cy = y0 + t * dy;
            let dist = ((pxf - cx) * (pxf - cx) + (pyf - cy) * (pyf - cy)).sqrt();
            let cov = (radius + 0.75 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_px(buf, w, h, px, py, rgb, cov);
            }
        }
    }
}

fn draw_aa_circle(buf: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, radius: f32, rgb: [u8; 3]) {
    let pad = radius + 1.5;
    let min_x = (cx - pad).floor().max(0.0) as i32;
    let max_x = (cx + pad).ceil().min(w as f32 - 1.0) as i32;
    let min_y = (cy - pad).floor().max(0.0) as i32;
    let max_y = (cy + pad).ceil().min(h as f32 - 1.0) as i32;
    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let dx = (px as f32 + 0.5) - cx;
            let dy = (py as f32 + 0.5) - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let cov = (radius + 0.75 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_px(buf, w, h, px, py, rgb, cov);
            }
        }
    }
}

/// Pure-Rust RGBA time-series chart renderer with exact `{1,2,5}*10^k` ticks,
/// subtle bronze gridlines, zero baseline, shadowed anti-aliased faction curves,
/// and endpoint markers.
fn render_scoring_line_chart(
    data: &crate::ui::scoring::ScoreData,
    stat: Option<&crate::ui::scoring::StatDef>,
    kingdom_mask: u32,
    w: u32,
    h: u32,
) -> (Image, ChartTicks) {
    let is_str = stat.is_some_and(|s| s.display == crate::ui::scoring::Display::Str);
    let series: Vec<(usize, [u8; 3], Vec<f32>)> = match stat {
        Some(sdef) => data
            .kingdoms
            .iter()
            .enumerate()
            .filter_map(|(ki, opt)| {
                let kd = opt.as_ref()?;
                let vals: Vec<f32> = kd
                    .snapshots
                    .iter()
                    .map(|snap| snap.get(sdef.index).copied().unwrap_or(0.0))
                    .collect();
                let rgb = [
                    (kd.color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (kd.color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (kd.color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                ];
                Some((ki, rgb, vals))
            })
            .collect(),
        None => Vec::new(),
    };
    let all_vals: Vec<Vec<f32>> = series.iter().map(|(_, _, v)| v.clone()).collect();
    let ticks = compute_chart_ticks(&all_vals, is_str, 12, 6);

    let mut buf = vec![0u8; (w * h * 4) as usize];
    // Dark olive-gunmetal subtle vertical gradient
    for y in 0..h {
        let t = y as f32 / (h.max(1) - 1).max(1) as f32;
        let r = (13.0 + (19.0 - 13.0) * t).round() as u8;
        let g = (15.0 + (21.0 - 15.0) * t).round() as u8;
        let b = (17.0 + (22.0 - 17.0) * t).round() as u8;
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            buf[idx] = r;
            buf[idx + 1] = g;
            buf[idx + 2] = b;
            buf[idx + 3] = 255;
        }
    }

    let pad_l = SCORING_CHART_PAD_L;
    let pad_r = SCORING_CHART_PAD_R;
    let pad_t = SCORING_CHART_PAD_T;
    let pad_b = SCORING_CHART_PAD_B;
    let plot_w = (w as f32 - pad_l - pad_r).max(1.0);
    let plot_h = (h as f32 - pad_t - pad_b).max(1.0);
    let plot_l = pad_l;
    let plot_r = pad_l + plot_w;
    let plot_t = pad_t;
    let plot_b = pad_t + plot_h;

    // Subtle horizontal gridlines + dashed style
    for &(frac, val) in &ticks.y_ticks {
        let py = (plot_b - frac * plot_h).round() as i32;
        let is_zero = val == 0;
        let col = if is_zero && ticks.y_low > 0 {
            [175, 145, 92]
        } else if is_zero {
            [168, 140, 88]
        } else {
            [86, 78, 60]
        };
        let alpha = if is_zero { 0.85 } else { 0.35 };
        for x in (plot_l as i32)..=(plot_r as i32) {
            if is_zero || ((x / 5) % 2 == 0) {
                blend_px(&mut buf, w, h, x, py, col, alpha);
            }
        }
    }
    // Faint vertical gridlines at X ticks
    for &(frac, _) in &ticks.x_ticks {
        let px = (plot_l + frac * plot_w).round() as i32;
        for y in (plot_t as i32)..=(plot_b as i32) {
            if (y / 5) % 2 == 0 {
                blend_px(&mut buf, w, h, px, y, [86, 78, 60], 0.25);
            }
        }
    }
    // Crisp antique-brass axes (left & bottom)
    for y in (plot_t as i32)..=(plot_b as i32) {
        blend_px(&mut buf, w, h, plot_l as i32, y, [176, 148, 92], 0.92);
        blend_px(&mut buf, w, h, plot_l as i32 - 1, y, [110, 90, 56], 0.65);
    }
    for x in (plot_l as i32)..=(plot_r as i32) {
        blend_px(&mut buf, w, h, x, plot_b as i32, [176, 148, 92], 0.92);
        blend_px(&mut buf, w, h, x, plot_b as i32 + 1, [110, 90, 56], 0.65);
    }

    if !is_str {
        let y_min = -(ticks.y_low * ticks.y_step) as f32;
        let y_max = (ticks.y_high * ticks.y_step) as f32;
        let y_span = (y_max - y_min).max(1.0);
        let y_of = |v: f32| -> f32 {
            let f = ((v - y_min) / y_span).clamp(0.0, 1.0);
            plot_b - f * plot_h
        };
        let x_denom = (ticks.count - 1).max(1) as f32;
        // Draw dark shadow pass first, then crisp colored strokes so crossing lines read cleanly
        for &(ki, rgb, ref vals) in series.iter().rev() {
            if ki < 32 && (kingdom_mask & (1u32 << ki)) == 0 {
                continue;
            }
            if vals.is_empty() {
                continue;
            }
            if vals.len() == 1 {
                let y = y_of(vals[0]);
                // Draw crisp horizontal datum line for single-snapshot matches
                draw_aa_segment(&mut buf, w, h, plot_l, y + 1.5, plot_r, y + 1.5, [0, 0, 0], 1.8);
                draw_aa_segment(&mut buf, w, h, plot_l, y, plot_r, y, rgb, 1.35);
                draw_aa_circle(&mut buf, w, h, plot_r - 2.0, y, 5.2, [0, 0, 0]);
                draw_aa_circle(&mut buf, w, h, plot_r - 2.0, y, 3.9, rgb);
                draw_aa_circle(&mut buf, w, h, plot_r - 2.0, y, 1.7, [255, 248, 224]);
                continue;
            }
            let pts: Vec<(f32, f32)> = vals
                .iter()
                .enumerate()
                .map(|(si, &v)| (plot_l + (si as f32 / x_denom) * plot_w, y_of(v)))
                .collect();
            for seg in pts.windows(2) {
                draw_aa_segment(&mut buf, w, h, seg[0].0, seg[0].1 + 1.4, seg[1].0, seg[1].1 + 1.4, [0, 0, 0], 2.0);
            }
            for seg in pts.windows(2) {
                draw_aa_segment(&mut buf, w, h, seg[0].0, seg[0].1, seg[1].0, seg[1].1, rgb, 1.35);
            }
            if pts.len() <= 24 {
                for &(px, py) in &pts {
                    draw_aa_circle(&mut buf, w, h, px, py, 2.8, [0, 0, 0]);
                    draw_aa_circle(&mut buf, w, h, px, py, 2.0, rgb);
                }
            }
            if let Some(&(ex, ey)) = pts.last() {
                draw_aa_circle(&mut buf, w, h, ex, ey, 5.0, [0, 0, 0]);
                draw_aa_circle(&mut buf, w, h, ex, ey, 3.8, rgb);
                draw_aa_circle(&mut buf, w, h, ex, ey, 1.5, [255, 248, 224]);
            }
        }
    }

    let mut image = Image::new(
        bevy::render::render_resource::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        bevy::render::render_resource::TextureDimension::D2,
        buf,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::default(),
    );
    image.sampler = bevy::image::ImageSampler::linear();
    (image, ticks)
}

#[allow(clippy::too_many_arguments)]
fn spawn_scoring(
    commands: &mut Commands,
    refs: &mut ModernMenusRefs,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &mut Assets<Image>,
    front: &mut Front,
    state: &ModernUiState,
) -> Entity {
    let data = front.score_data().cloned().unwrap_or_default();
    let defs = front.scoring_defs_mut().clone();
    let strings = front.ui.strings.clone();
    let tab_idx = state.scoring_tab.min(defs.tabs.len().saturating_sub(1));
    let active_tab = defs.tabs.get(tab_idx);
    let cols: Vec<usize> = active_tab.map(|t| t.stats.clone()).unwrap_or_default();
    let sel_col = state.scoring_stat_col.min(cols.len().saturating_sub(1));
    let selected_stat = cols.get(sel_col).and_then(|&si| defs.stats.get(si));
    let stat_title = selected_stat
        .map(|s| theme::strip_legacy_markup(&strings.resolve(&s.name)).to_ascii_uppercase())
        .unwrap_or_else(|| "BATTLE COMPARISON".into());
    let kingdom_count = data.kingdoms.iter().filter(|k| k.is_some()).count();

    let (chart_img, ticks) = render_scoring_line_chart(
        &data,
        selected_stat,
        state.scoring_kingdom_mask,
        SCORING_CHART_W,
        SCORING_CHART_H,
    );
    let chart_handle = match &refs.scoring_chart_image {
        Some(existing) => {
            let _ = images.insert(existing.id(), chart_img);
            existing.clone()
        }
        None => {
            let h = images.add(chart_img);
            refs.scoring_chart_image = Some(h.clone());
            h
        }
    };

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.056, 0.059, 0.064)),
            BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom_right(vec![
                ColorStop::auto(Color::srgb(0.088, 0.090, 0.096)),
                ColorStop::auto(Color::srgb(0.044, 0.046, 0.050)),
                ColorStop::auto(Color::srgb(0.072, 0.064, 0.050)),
            ]))]),
            GlobalZIndex(45),
            ModernMenuRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|p| {
        // Architectural Cornice Header matching Staging / Lobby / Campaigns
        super::lobby::spawn_architectural_header(
            p,
            fonts,
            art,
            "AFTER-ACTION REPORT",
            "SCORING & DEBRIEFING",
            &format!("{kingdom_count} COMMANDER{}", if kingdom_count == 1 { "" } else { "S" }),
        );

        // Middle body flanked by 2 seamless fluted columns
        p.spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_direction: FlexDirection::Row,
            min_height: Val::Px(0.0),
            ..default()
        })
        .with_children(|body| {
            spawn_classical_column(body, art, STAGING_COL_W, 46.0);

            body.spawn(Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::axes(Val::Px(18.0), Val::Px(12.0)),
                row_gap: Val::Px(10.0),
                min_height: Val::Px(0.0),
                ..default()
            })
            .with_children(|main| {
                // --- UPPER ZONE (~47%): 7 Category Tabs + Full-Column Clickable ScoreSheet ---
                main.spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(47.0),
                    flex_direction: FlexDirection::Column,
                    min_height: Val::Px(0.0),
                    ..default()
                })
                .with_children(|chart_zone| {
                    chart_zone
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            flex_direction: FlexDirection::Row,
                            flex_wrap: FlexWrap::NoWrap,
                            column_gap: Val::Px(5.0),
                            padding: UiRect::left(Val::Px(6.0)),
                            overflow: Overflow::clip_x(),
                            ..default()
                        })
                        .with_children(|tabs| {
                            for (i, t) in defs.tabs.iter().enumerate() {
                                let sel = i == tab_idx;
                                let title = theme::strip_legacy_markup(&strings.resolve(&t.name));
                                spawn_plaque_button(
                                    tabs,
                                    fonts,
                                    art,
                                    images,
                                    &title.to_ascii_uppercase(),
                                    138.0,
                                    34.0,
                                    MenuAction::SelectScoreTab(i),
                                    sel,
                                    false,
                                );
                            }
                        });

                    chart_zone
                        .spawn((
                            Node {
                                width: Val::Percent(100.0),
                                flex_grow: 1.0,
                                min_height: Val::Px(0.0),
                                ..default()
                            },
                            panel_plate(images, art, 0.44),
                            theme::panel_shadow(),
                        ))
                        .with_children(|tbl_outer| {
                            tbl_outer
                                .spawn(Node {
                                    width: Val::Percent(100.0),
                                    height: Val::Percent(100.0),
                                    flex_direction: FlexDirection::Column,
                                    padding: UiRect::axes(Val::Px(18.0), Val::Px(14.0)),
                                    row_gap: Val::Px(4.0),
                                    overflow: Overflow::scroll_y(),
                                    min_height: Val::Px(0.0),
                                    ..default()
                                })
                                .with_children(|tbl| {
                                    if active_tab.is_some() {
                                        // Column Header Strip (ALL stats in active tab)
                                        tbl.spawn((
                                            Node {
                                                width: Val::Percent(100.0),
                                                height: Val::Px(32.0),
                                                flex_shrink: 0.0,
                                                flex_direction: FlexDirection::Row,
                                                align_items: AlignItems::Center,
                                                padding: UiRect::horizontal(Val::Px(10.0)),
                                                border: UiRect::bottom(Val::Px(1.5)),
                                                ..default()
                                            },
                                            BackgroundColor(Color::srgba(0.140, 0.146, 0.155, 0.88)),
                                            BorderColor::all(ROW_BORDER_BRONZE),
                                        ))
                                        .with_children(|hdr| {
                                            hdr.spawn(Node { width: Val::Px(200.0), flex_shrink: 0.0, ..default() })
                                                .with_children(|c| {
                                                    c.spawn((Text::new("COMMANDER (TOGGLE GRAPH)"), fonts.mono(10.0), TextColor(theme::GOLD_BRIGHT)));
                                                });
                                            for (ci, &si) in cols.iter().enumerate() {
                                                let sdef = &defs.stats[si];
                                                let name = theme::strip_legacy_markup(&strings.resolve(&sdef.name));
                                                let sel = ci == sel_col;
                                                hdr.spawn((
                                                    theme::interactive_btn(),
                                                    Node {
                                                        flex_grow: 1.0,
                                                        flex_basis: Val::Px(0.0),
                                                        min_width: Val::Px(0.0),
                                                        height: Val::Percent(100.0),
                                                        padding: UiRect::horizontal(Val::Px(4.0)),
                                                        justify_content: JustifyContent::Center,
                                                        align_items: AlignItems::Center,
                                                        overflow: Overflow::clip(),
                                                        ..default()
                                                    },
                                                    BackgroundColor(if sel { theme::GOLD_FILL_SUBTLE } else { Color::NONE }),
                                                    MenuBtnVisual::ScoreColHeader { selected: sel },
                                                    MenuAction::SelectScoreStatCol(ci),
                                                ))
                                                .with_children(|b| {
                                                    b.spawn((
                                                        Text::new(name.to_ascii_uppercase()),
                                                        fonts.mono(if cols.len() > 5 { 9.5 } else { 10.5 }),
                                                        TextLayout::new(Justify::Center, LineBreak::NoWrap),
                                                        TextColor(if sel { theme::GOLD_BRIGHT } else { TEXT_WARM_SUB }),
                                                    ));
                                                });
                                            }
                                        });

                                        // Clickable Commander Rows with Graph Visibility Checkbox Pip
                                        let mut row_i = 0usize;
                                        for (ki, opt) in data.kingdoms.iter().enumerate() {
                                            let Some(kd) = opt else { continue };
                                            let shown = ki >= 32 || (state.scoring_kingdom_mask & (1u32 << ki)) != 0;
                                            let kc = Color::srgb(kd.color[0], kd.color[1], kd.color[2]);
                                            let kname = theme::strip_legacy_markup(&kd.name);
                                            tbl.spawn((
                                                theme::interactive_btn(),
                                                Node {
                                                    width: Val::Percent(100.0),
                                                    height: Val::Px(32.0),
                                                    flex_shrink: 0.0,
                                                    flex_direction: FlexDirection::Row,
                                                    align_items: AlignItems::Center,
                                                    padding: UiRect::horizontal(Val::Px(10.0)),
                                                    border: UiRect::new(Val::Px(4.0), Val::Px(1.0), Val::Px(1.0), Val::Px(1.0)),
                                                    ..default()
                                                },
                                                BackgroundColor(if row_i % 2 == 0 { ROW_WELL_EVEN } else { ROW_WELL_ODD }),
                                                BorderColor {
                                                    left: if shown { kc } else { kc.with_alpha(0.32) },
                                                    top: ROW_BORDER_STEEL,
                                                    right: ROW_BORDER_STEEL,
                                                    bottom: ROW_BORDER_STEEL,
                                                },
                                                MenuBtnVisual::StagingField { bronze: false },
                                                MenuAction::ToggleScoreKingdom(ki),
                                            ))
                                            .with_children(|row| {
                                                row.spawn(Node {
                                                    width: Val::Px(200.0),
                                                    flex_shrink: 0.0,
                                                    flex_direction: FlexDirection::Row,
                                                    align_items: AlignItems::Center,
                                                    column_gap: Val::Px(8.0),
                                                    overflow: Overflow::clip(),
                                                    ..default()
                                                })
                                                .with_children(|c| {
                                                    c.spawn((
                                                        Node {
                                                            width: Val::Px(12.0),
                                                            height: Val::Px(12.0),
                                                            flex_shrink: 0.0,
                                                            border: UiRect::all(Val::Px(1.5)),
                                                            border_radius: BorderRadius::all(Val::Px(2.0)),
                                                            ..default()
                                                        },
                                                        BackgroundColor(if shown { kc } else { Color::NONE }),
                                                        BorderColor::all(kc),
                                                    ));
                                                    c.spawn((
                                                        Text::new(kname),
                                                        fonts.label(12.5),
                                                        TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                                        TextColor(if shown { TEXT_IVORY_BRIGHT } else { theme::TEXT_MUTED }),
                                                    ));
                                                });
                                                for (ci, &si) in cols.iter().enumerate() {
                                                    let sdef = &defs.stats[si];
                                                    let col_sel = ci == sel_col;
                                                    let val_txt = match sdef.display {
                                                        crate::ui::scoring::Display::Str => kd
                                                            .favorites
                                                            .get(&sdef.index)
                                                            .cloned()
                                                            .unwrap_or_else(|| "—".into()),
                                                        crate::ui::scoring::Display::Int => {
                                                            let v = kd.snapshots.last().and_then(|s| s.get(sdef.index)).copied().unwrap_or(0.0);
                                                            format!("{}", v.floor() as i32)
                                                        }
                                                        crate::ui::scoring::Display::Fixed => {
                                                            let v = kd.snapshots.last().and_then(|s| s.get(sdef.index)).copied().unwrap_or(0.0);
                                                            format!("{v:.0}")
                                                        }
                                                    };
                                                    row.spawn((
                                                        Node {
                                                            flex_grow: 1.0,
                                                            flex_basis: Val::Px(0.0),
                                                            min_width: Val::Px(0.0),
                                                            height: Val::Percent(100.0),
                                                            justify_content: JustifyContent::Center,
                                                            align_items: AlignItems::Center,
                                                            overflow: Overflow::clip(),
                                                            ..default()
                                                        },
                                                        BackgroundColor(if col_sel { Color::srgba(0.28, 0.22, 0.11, 0.18) } else { Color::NONE }),
                                                    ))
                                                    .with_children(|c| {
                                                        c.spawn((
                                                            Text::new(val_txt),
                                                            fonts.mono(if cols.len() > 5 { 11.0 } else { 12.5 }),
                                                            TextLayout::new(Justify::Center, LineBreak::NoWrap),
                                                            TextColor(if col_sel && shown { theme::GOLD_BRIGHT } else if shown { TEXT_IVORY } else { theme::TEXT_MUTED }),
                                                        ));
                                                    });
                                                }
                                            });
                                            row_i += 1;
                                        }
                                    }
                                });
                        });
                });

                // --- LOWER ZONE (flex_grow): True Time-Series Line Graph ---
                main.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        flex_grow: 1.0,
                        min_height: Val::Px(0.0),
                        ..default()
                    },
                    panel_plate(images, art, 0.44),
                    theme::panel_shadow(),
                ))
                .with_children(|graph_outer| {
                    graph_outer
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::axes(Val::Px(20.0), Val::Px(14.0)),
                            row_gap: Val::Px(6.0),
                            min_height: Val::Px(0.0),
                            ..default()
                        })
                        .with_children(|graph| {
                            // Top Strip: Title + Interactive Color-Swatch Legend
                            graph
                                .spawn(Node {
                                    width: Val::Percent(100.0),
                                    flex_shrink: 0.0,
                                    flex_direction: FlexDirection::Row,
                                    justify_content: JustifyContent::SpaceBetween,
                                    align_items: AlignItems::Center,
                                    column_gap: Val::Px(12.0),
                                    ..default()
                                })
                                .with_children(|top| {
                                    top.spawn((
                                        Text::new(format!("SCORE GRAPH  •  {stat_title}")),
                                        fonts.heading(13.0),
                                        TextColor(theme::GOLD_BRIGHT),
                                        text_shadow_soft(),
                                    ));
                                    top.spawn(Node {
                                        flex_direction: FlexDirection::Row,
                                        column_gap: Val::Px(8.0),
                                        align_items: AlignItems::Center,
                                        flex_wrap: FlexWrap::Wrap,
                                        ..default()
                                    })
                                    .with_children(|legend| {
                                        for (ki, opt) in data.kingdoms.iter().enumerate() {
                                            let Some(kd) = opt else { continue };
                                            let shown = ki >= 32 || (state.scoring_kingdom_mask & (1u32 << ki)) != 0;
                                            let kc = Color::srgb(kd.color[0], kd.color[1], kd.color[2]);
                                            let kname = theme::strip_legacy_markup(&kd.name);
                                            legend.spawn((
                                                theme::interactive_btn(),
                                                Node {
                                                    height: Val::Px(20.0),
                                                    padding: UiRect::horizontal(Val::Px(7.0)),
                                                    flex_direction: FlexDirection::Row,
                                                    align_items: AlignItems::Center,
                                                    column_gap: Val::Px(5.0),
                                                    border: UiRect::all(Val::Px(1.0)),
                                                    border_radius: BorderRadius::all(Val::Px(2.0)),
                                                    ..default()
                                                },
                                                BackgroundColor(if shown { ROW_WELL_EVEN } else { Color::srgba(0.05, 0.05, 0.05, 0.5) }),
                                                BorderColor::all(if shown { kc } else { ROW_BORDER_STEEL }),
                                                MenuBtnVisual::StagingField { bronze: false },
                                                MenuAction::ToggleScoreKingdom(ki),
                                            ))
                                            .with_children(|chip| {
                                                chip.spawn((
                                                    Node { width: Val::Px(8.0), height: Val::Px(8.0), ..default() },
                                                    BackgroundColor(if shown { kc } else { kc.with_alpha(0.28) }),
                                                ));
                                                chip.spawn((
                                                    Text::new(kname),
                                                    fonts.mono(9.5),
                                                    TextColor(if shown { TEXT_IVORY } else { theme::TEXT_MUTED }),
                                                ));
                                            });
                                        }
                                    });
                                });

                            // Chart Grid: Y-axis labels + RGBA Line Graph Canvas + X-axis labels
                            let is_str = selected_stat.is_some_and(|s| s.display == crate::ui::scoring::Display::Str);
                            graph
                                .spawn(Node {
                                    width: Val::Percent(100.0),
                                    flex_grow: 1.0,
                                    flex_direction: FlexDirection::Row,
                                    column_gap: Val::Px(6.0),
                                    min_height: Val::Px(0.0),
                                    ..default()
                                })
                                .with_children(|mid| {
                                    // Y-axis tick labels
                                    mid.spawn(Node {
                                        width: Val::Px(52.0),
                                        height: Val::Percent(100.0),
                                        position_type: PositionType::Relative,
                                        flex_shrink: 0.0,
                                        margin: UiRect::bottom(Val::Px(20.0)),
                                        ..default()
                                    })
                                    .with_children(|ycol| {
                                        if !is_str {
                                            for &(frac, val) in &ticks.y_ticks {
                                                let top_pct = ((1.0 - frac) * 100.0).clamp(2.0, 96.0);
                                                ycol.spawn((
                                                    Node {
                                                        position_type: PositionType::Absolute,
                                                        right: Val::Px(2.0),
                                                        top: Val::Percent(top_pct),
                                                        margin: UiRect::top(Val::Px(-6.0)),
                                                        ..default()
                                                    },
                                                    Text::new(format!("{val}")),
                                                    fonts.mono(10.0),
                                                    TextColor(TEXT_WARM_SUB),
                                                ));
                                            }
                                        }
                                    });

                                    // Canvas + X-axis row
                                    mid.spawn(Node {
                                        flex_grow: 1.0,
                                        flex_basis: Val::Px(0.0),
                                        height: Val::Percent(100.0),
                                        flex_direction: FlexDirection::Column,
                                        row_gap: Val::Px(3.0),
                                        min_height: Val::Px(0.0),
                                        ..default()
                                    })
                                    .with_children(|cv_col| {
                                        cv_col
                                            .spawn((
                                                Node {
                                                    width: Val::Percent(100.0),
                                                    flex_grow: 1.0,
                                                    position_type: PositionType::Relative,
                                                    border: UiRect::all(Val::Px(1.0)),
                                                    justify_content: JustifyContent::Center,
                                                    align_items: AlignItems::Center,
                                                    overflow: Overflow::clip(),
                                                    ..default()
                                                },
                                                BackgroundColor(theme::GUNMETAL_WELL),
                                                BorderColor::all(ROW_BORDER_STEEL),
                                                ScoringGraphHoverCanvas,
                                            ))
                                            .with_children(|box_el| {
                                                box_el.spawn((
                                                    Node {
                                                        width: Val::Percent(100.0),
                                                        height: Val::Percent(100.0),
                                                        ..default()
                                                    },
                                                    ImageNode::new(chart_handle),
                                                ));
                                                if !is_str {
                                                    box_el.spawn((
                                                        Node {
                                                            position_type: PositionType::Absolute,
                                                            left: Val::Percent(0.0),
                                                            top: Val::Percent(SCORING_PLOT_T_PCT),
                                                            bottom: Val::Percent(SCORING_PLOT_B_PCT),
                                                            width: Val::Px(1.5),
                                                            ..default()
                                                        },
                                                        BackgroundColor(Color::srgba(0.92, 0.78, 0.44, 0.85)),
                                                        Visibility::Hidden,
                                                        ScoringGraphCrosshair,
                                                    ));
                                                }
                                                if is_str {
                                                    box_el.spawn((
                                                        Node { position_type: PositionType::Absolute, ..default() },
                                                        Text::new("Select a numeric column above to graph progression over time."),
                                                        fonts.body(12.5),
                                                        TextColor(TEXT_WARM_SUB),
                                                    ));
                                                }
                                            });

                                        // X-axis tick labels
                                        cv_col
                                            .spawn(Node {
                                                width: Val::Percent(100.0),
                                                height: Val::Px(17.0),
                                                flex_shrink: 0.0,
                                                position_type: PositionType::Relative,
                                                ..default()
                                            })
                                            .with_children(|xrow| {
                                                if !is_str {
                                                    for (frac, lbl) in &ticks.x_ticks {
                                                        let lp = (frac * 100.0).clamp(0.0, 96.0);
                                                        xrow.spawn((
                                                            Node {
                                                                position_type: PositionType::Absolute,
                                                                left: Val::Percent(lp),
                                                                top: Val::Px(0.0),
                                                                ..default()
                                                            },
                                                            Text::new(lbl.clone()),
                                                            fonts.mono(9.5),
                                                            TextColor(TEXT_WARM_SUB),
                                                        ));
                                                    }
                                                }
                                            });
                                    });
                                });
                        });
                });

                // --- BOTTOM ACTION BAR (48px) ---
                main.spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(48.0),
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|foot| {
                    foot.spawn(Node { flex_direction: FlexDirection::Row, column_gap: Val::Px(20.0), ..default() })
                        .with_children(|left| {
                            if data.film {
                                spawn_plaque_button(
                                    left, fonts, art, images, "SAVE FILM", 172.0, 42.0,
                                    MenuAction::FrontCommand("ScoringSaveFilm".into()), false, false,
                                );
                            }
                            if !data.networked {
                                spawn_plaque_button(
                                    left, fonts, art, images, "REPLAY", 172.0, 42.0,
                                    MenuAction::FrontCommand("ScoringReplay".into()), false, false,
                                );
                            }
                        });
                    let (exit_label, exit_cmd) = if data.kind == 0 {
                        ("DEBRIEFING", "ScoringDebriefing")
                    } else {
                        ("EXIT", "ScoringExit")
                    };
                    spawn_plaque_button(
                        foot, fonts, art, images, exit_label, 200.0, 42.0,
                        MenuAction::FrontCommand(exit_cmd.into()), true, false,
                    );
                });
            });

            spawn_classical_column(body, art, STAGING_COL_W, 46.0);
        });

        super::lobby::spawn_bottom_plinth_rail(p);
    });

    root
}

/// Interactive hover crosshair and mouse-following readout tooltip on the
/// Modern Scoring & Debriefing line chart.
#[allow(clippy::too_many_arguments)]
pub fn update_scoring_graph_hover(
    mut commands: Commands,
    mut refs: ResMut<ModernMenusRefs>,
    mut front: ResMut<Front>,
    state: Res<ModernUiState>,
    settings: Option<Res<VisualSettings>>,
    fonts: Option<Res<ModernFonts>>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
    canvas_q: Query<(&ComputedNode, &UiGlobalTransform), With<ScoringGraphHoverCanvas>>,
    mut crosshair_q: Query<(&mut Node, &mut Visibility), With<ScoringGraphCrosshair>>,
    mut tooltip_q: Query<&mut Node, (With<ScoringGraphTooltipRoot>, Without<ScoringGraphCrosshair>)>,
) {
    let hide = |commands: &mut Commands,
                refs: &mut ModernMenusRefs,
                crosshair_q: &mut Query<(&mut Node, &mut Visibility), With<ScoringGraphCrosshair>>| {
        if let Some(old) = refs.scoring_hover_tooltip.take() {
            commands.entity(old).despawn();
        }
        refs.scoring_hover_sample = None;
        refs.scoring_hover_sig = None;
        for (_, mut vis) in crosshair_q.iter_mut() {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
    };

    let (Some(settings), Some(fonts)) = (settings, fonts) else {
        hide(&mut commands, &mut refs, &mut crosshair_q);
        return;
    };
    if !modern_replaces_legacy(&settings, &front, &state)
        || front.page != Page::Scoring
        || state.settings_open
    {
        hide(&mut commands, &mut refs, &mut crosshair_q);
        return;
    }
    let (Ok(win), Ok((canvas_node, canvas_tf))) = (windows.single(), canvas_q.single()) else {
        hide(&mut commands, &mut refs, &mut crosshair_q);
        return;
    };
    let Some(cursor_px) = win.physical_cursor_position() else {
        hide(&mut commands, &mut refs, &mut crosshair_q);
        return;
    };
    if canvas_node.is_empty() || !canvas_node.contains_point(*canvas_tf, cursor_px) {
        hide(&mut commands, &mut refs, &mut crosshair_q);
        return;
    }

    let Some(data) = front.score_data().cloned() else {
        hide(&mut commands, &mut refs, &mut crosshair_q);
        return;
    };
    let defs = front.scoring_defs_mut().clone();
    let tab_idx = state.scoring_tab.min(defs.tabs.len().saturating_sub(1));
    let cols = defs.tabs.get(tab_idx).map(|t| t.stats.as_slice()).unwrap_or(&[]);
    let sel_col = state.scoring_stat_col.min(cols.len().saturating_sub(1));
    let Some(stat) = cols.get(sel_col).and_then(|&si| defs.stats.get(si)) else {
        hide(&mut commands, &mut refs, &mut crosshair_q);
        return;
    };
    if stat.display == crate::ui::scoring::Display::Str {
        hide(&mut commands, &mut refs, &mut crosshair_q);
        return;
    }

    let sample_count = data
        .kingdoms
        .iter()
        .enumerate()
        .filter(|(ki, _)| *ki >= 32 || (state.scoring_kingdom_mask & (1u32 << *ki)) != 0)
        .filter_map(|(_, opt)| opt.as_ref().map(|kd| kd.snapshots.len()))
        .max()
        .unwrap_or(0);
    let size_px = canvas_node.size();
    let min_x = canvas_tf.translation.x - size_px.x * 0.5;
    let norm_u = (cursor_px.x - min_x) / size_px.x.max(1.0);
    let Some(si) = scoring_hover_sample_index(norm_u, sample_count, SCORING_PLOT_L_FRAC, SCORING_PLOT_W_FRAC) else {
        hide(&mut commands, &mut refs, &mut crosshair_q);
        return;
    };

    let mut rows: Vec<(Color, String, f32)> = data
        .kingdoms
        .iter()
        .enumerate()
        .filter_map(|(ki, opt)| {
            if ki < 32 && (state.scoring_kingdom_mask & (1u32 << ki)) == 0 {
                return None;
            }
            let kd = opt.as_ref()?;
            if kd.snapshots.is_empty() {
                return None;
            }
            let snap_idx = si.min(kd.snapshots.len() - 1);
            let val = kd.snapshots[snap_idx].get(stat.index).copied().unwrap_or(0.0);
            let col = Color::srgb(
                kd.color[0].clamp(0.0, 1.0),
                kd.color[1].clamp(0.0, 1.0),
                kd.color[2].clamp(0.0, 1.0),
            );
            Some((col, theme::strip_legacy_markup(&kd.name), val))
        })
        .collect();
    if rows.is_empty() {
        hide(&mut commands, &mut refs, &mut crosshair_q);
        return;
    }
    rows.sort_by(|a, b| b.2.total_cmp(&a.2));

    let x_frac = if sample_count <= 1 {
        SCORING_PLOT_L_FRAC + SCORING_PLOT_W_FRAC * 0.5
    } else {
        SCORING_PLOT_L_FRAC + (si as f32 / (sample_count - 1) as f32) * SCORING_PLOT_W_FRAC
    };
    for (mut node, mut vis) in crosshair_q.iter_mut() {
        node.left = Val::Percent((x_frac * 100.0).clamp(0.0, 100.0));
        if *vis != Visibility::Visible {
            *vis = Visibility::Visible;
        }
    }

    let scale_div = (ui_scale.0.max(0.25) * win.scale_factor().max(0.25)).max(0.25);
    let cursor_logical = cursor_px / scale_div;
    let vp_w = win.physical_width().max(1) as f32 / scale_div;
    let vp_h = win.physical_height().max(1) as f32 / scale_div;
    let tip_w = 236.0f32;
    let tip_h = 34.0 + rows.len() as f32 * 22.0 + 10.0;
    let tip_left = if cursor_logical.x + 18.0 + tip_w > vp_w - 12.0 {
        (cursor_logical.x - 18.0 - tip_w).max(12.0)
    } else {
        (cursor_logical.x + 18.0).max(12.0)
    };
    let tip_top = (cursor_logical.y - 16.0).clamp(12.0, (vp_h - tip_h - 12.0).max(12.0));

    let hover_sig = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        si.hash(&mut h);
        state.scoring_tab.hash(&mut h);
        state.scoring_stat_col.hash(&mut h);
        state.scoring_kingdom_mask.hash(&mut h);
        h.finish()
    };

    if refs.scoring_hover_sample == Some(si)
        && refs.scoring_hover_sig == Some(hover_sig)
        && let Some(tip_ent) = refs.scoring_hover_tooltip
        && let Ok(mut tn) = tooltip_q.get_mut(tip_ent)
    {
        tn.left = Val::Px(tip_left);
        tn.top = Val::Px(tip_top);
        return;
    }

    if let Some(old) = refs.scoring_hover_tooltip.take() {
        commands.entity(old).despawn();
    }
    let stat_title = theme::strip_legacy_markup(&front.ui.strings.resolve(&stat.name)).to_ascii_uppercase();
    let tip_ent = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(tip_left),
                top: Val::Px(tip_top),
                min_width: Val::Px(212.0),
                max_width: Val::Px(320.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::axes(Val::Px(12.0), Val::Px(8.0)),
                row_gap: Val::Px(4.0),
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.060, 0.064, 0.068, 0.96)),
            BorderColor::all(theme::GOLD_BRASS),
            theme::panel_shadow(),
            GlobalZIndex(230),
            ScoringGraphTooltipRoot,
        ))
        .with_children(|tip| {
            tip.spawn((
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::bottom(Val::Px(4.0)),
                    margin: UiRect::bottom(Val::Px(2.0)),
                    border: UiRect::bottom(Val::Px(1.0)),
                    ..default()
                },
                BorderColor::all(ROW_BORDER_BRONZE),
            ))
            .with_children(|hdr| {
                hdr.spawn((
                    Text::new(format!("{stat_title}  •  MIN {si}")),
                    fonts.mono(10.5),
                    TextColor(theme::GOLD_BRIGHT),
                ));
            });
            for (kc, name, val) in rows {
                let val_txt = match stat.display {
                    crate::ui::scoring::Display::Int => format!("{}", val.floor() as i32),
                    crate::ui::scoring::Display::Fixed => format!("{val:.1}"),
                    crate::ui::scoring::Display::Str => "—".into(),
                };
                tip.spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(16.0),
                    ..default()
                })
                .with_children(|row| {
                    row.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(7.0),
                        ..default()
                    })
                    .with_children(|lhs| {
                        lhs.spawn((
                            Node {
                                width: Val::Px(9.0),
                                height: Val::Px(9.0),
                                flex_shrink: 0.0,
                                border_radius: BorderRadius::all(Val::Px(1.5)),
                                ..default()
                            },
                            BackgroundColor(kc),
                        ));
                        lhs.spawn((
                            Text::new(name),
                            fonts.label(11.5),
                            TextLayout::new(Justify::Left, LineBreak::NoWrap),
                            TextColor(TEXT_IVORY_BRIGHT),
                        ));
                    });
                    row.spawn((
                        Text::new(val_txt),
                        fonts.mono(11.5),
                        TextLayout::new(Justify::Right, LineBreak::NoWrap),
                        TextColor(theme::GOLD_BRIGHT),
                    ));
                });
            }
        })
        .id();
    refs.scoring_hover_tooltip = Some(tip_ent);
    refs.scoring_hover_sample = Some(si);
    refs.scoring_hover_sig = Some(hover_sig);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_cover_rect_fills_widescreen_without_stretching() {
        let (l, t, w, h) = compute_video_cover_rect(1920.0, 1080.0, 640.0, 480.0);
        assert!((l - 0.0).abs() < 1e-4);
        assert!((w - 100.0).abs() < 1e-4);
        assert!((h - 133.3333).abs() < 0.05);
        assert!(t < 0.0 && t > -(h - 100.0));
        // Drawn physical ratio equals original 4:3 video aspect ratio.
        let drawn_ar = (w * 1920.0) / (h * 1080.0);
        assert!((drawn_ar - (640.0 / 480.0)).abs() < 1e-3);
    }

    #[test]
    fn video_cover_rect_fills_tall_window_without_stretching() {
        let (l, t, w, h) = compute_video_cover_rect(1024.0, 1024.0, 1280.0, 720.0);
        assert!((t - 0.0).abs() < 1e-4);
        assert!((h - 100.0).abs() < 1e-4);
        assert!((w - 177.7778).abs() < 0.05);
        assert!((l + 38.8889).abs() < 0.05);
        let drawn_ar = (w * 1024.0) / (h * 1024.0);
        assert!((drawn_ar - (1280.0 / 720.0)).abs() < 1e-3);
    }

    #[test]
    fn pillar_geometry_fits_all_compartments_across_resolutions() {
        assert_eq!(PILLAR_QUIT_BACK_T, 630.0);
        for (vp_w, vp_h) in [(1280.0, 720.0), (1600.0, 900.0), (1920.0, 1080.0), (2560.0, 1440.0)] {
            let g = compute_pillar_geometry(vp_w, vp_h);
            assert!(g.pillar_w <= vp_w * 0.26, "pillar too wide at {vp_w}x{vp_h}: {}", g.pillar_w);
            assert!(g.shaft_w < g.pillar_w, "shaft must sit inside overhanging cornice");
            assert!(g.plaque_w < g.shaft_w, "plaques must sit strictly inside shaft");
            assert!(g.emblem_top + g.emblem_h <= g.py(204.0) + 2.0, "emblem must clear top button at {vp_w}x{vp_h}");
            assert!(g.py(PILLAR_QUIT_BACK_T) + g.plaque_h <= g.py(PILLAR_BOTTOM_TRIM_T) + 2.0, "Quit/Back must sit above bottom trim at {vp_w}x{vp_h}");
            assert!(g.py(204.0) + g.plaque_h <= g.py(252.0), "button spacing overlap at {vp_w}x{vp_h}");
            assert!(g.py(327.0) + g.plaque_h <= g.py(379.0), "editor/film overlap at {vp_w}x{vp_h}");
            assert!(g.py(578.0) + g.plaque_h <= g.py(PILLAR_QUIT_BACK_T), "update/quit overlap at {vp_w}x{vp_h}");
        }
    }

    #[test]
    fn staging_cornice_frieze_and_three_column_alignment() {
        let clear_frieze_h = STAGING_CORNICE_FRIEZE_H - STAGING_CORNICE_FRIEZE_BORDER_Y * 2.0;
        let vertical_margin = (clear_frieze_h - STAGING_TEAM_FORMAT_H) * 0.5;
        assert!(
            vertical_margin >= 3.0,
            "Team Format dropdown ({STAGING_TEAM_FORMAT_H}px) must sit cleanly inside {clear_frieze_h}px clear frieze with >=3px breathing room, got {vertical_margin}px"
        );
        // All 3 vertical columns & 4 cornice pilasters share STAGING_COL_W identically.
        assert_eq!(STAGING_COL_W, 34.0);
        // Total cornice height stays sleek on 720p..1440p.
        let total_cornice_h = STAGING_CORNICE_CROWN_H + STAGING_CORNICE_FRIEZE_H + STAGING_CORNICE_DENTIL_H;
        assert_eq!(total_cornice_h, 82.0);
        assert!(STAGING_RIGHT_WING_MIN_W > STAGING_COL_W * 4.0);
        assert!(STAGING_RIGHT_WING_PCT > 20.0 && STAGING_RIGHT_WING_PCT < 35.0);
    }

    #[test]
    fn tactical_map_blueprint_generates_non_blank_cartographic_card() {
        let img = build_tactical_map_blueprint_image(256);
        assert_eq!(img.width(), 256);
        assert_eq!(img.height(), 256);
        let raw = img.data.as_ref().expect("image pixel buffer present");
        let mut min_luma = 255u8;
        let mut max_luma = 0u8;
        for px in raw.chunks_exact(4) {
            assert_eq!(px[3], 255);
            min_luma = min_luma.min(px[0]);
            max_luma = max_luma.max(px[0]);
        }
        assert!(
            max_luma.saturating_sub(min_luma) >= 80,
            "tactical blueprint must have vivid contour & compass contrast (min={min_luma}, max={max_luma})"
        );
    }

    #[test]
    fn scoring_line_chart_computes_nice_ticks_and_draws_curves() {
        let ticks = compute_chart_ticks(&[vec![0.0, 22.0, 65.0, 140.0]], false, 10, 6);
        assert_eq!(ticks.y_low, 0);
        assert_eq!(ticks.y_step, 50);
        assert_eq!(ticks.y_high, 3);
        assert_eq!(ticks.count, 4);

        let stat = crate::ui::scoring::StatDef {
            ids: "overall_score".into(),
            index: 0,
            display: crate::ui::scoring::Display::Int,
            name: "Overall".into(),
        };
        let data = crate::ui::scoring::ScoreData {
            kingdoms: vec![
                Some(crate::ui::scoring::KingdomScores {
                    name: "Player".into(),
                    color: [0.1, 0.4, 1.0],
                    snapshots: vec![vec![10.0], vec![60.0], vec![140.0]],
                    favorites: Default::default(),
                }),
                Some(crate::ui::scoring::KingdomScores {
                    name: "Axis".into(),
                    color: [1.0, 0.15, 0.1],
                    snapshots: vec![vec![120.0]],
                    favorites: Default::default(),
                }),
            ],
            kind: 1,
            networked: false,
            film: false,
        };
        let (img, _) = render_scoring_line_chart(&data, Some(&stat), u32::MAX, 320, 120);
        let raw = img.data.as_ref().expect("chart pixels present");
        let blue_px = raw.chunks_exact(4).filter(|p| p[2] > 180 && p[0] < 90).count();
        let red_px = raw.chunks_exact(4).filter(|p| p[0] > 180 && p[2] < 90).count();
        assert!(blue_px > 50, "expected crisp blue time-series curve pixels, got {blue_px}");
        assert!(red_px > 50, "expected crisp red single-snapshot datum pixels, got {red_px}");
    }

    #[test]
    fn scoring_hover_sample_index_maps_plot_bounds_and_edges() {
        assert_eq!(scoring_hover_sample_index(0.5, 0, SCORING_PLOT_L_FRAC, SCORING_PLOT_W_FRAC), None);
        assert_eq!(scoring_hover_sample_index(-0.01, 10, SCORING_PLOT_L_FRAC, SCORING_PLOT_W_FRAC), None);
        assert_eq!(scoring_hover_sample_index(1.01, 10, SCORING_PLOT_L_FRAC, SCORING_PLOT_W_FRAC), None);
        assert_eq!(scoring_hover_sample_index(0.5, 1, SCORING_PLOT_L_FRAC, SCORING_PLOT_W_FRAC), Some(0));
        assert_eq!(scoring_hover_sample_index(0.0, 20, SCORING_PLOT_L_FRAC, SCORING_PLOT_W_FRAC), Some(0));
        assert_eq!(scoring_hover_sample_index(1.0, 20, SCORING_PLOT_L_FRAC, SCORING_PLOT_W_FRAC), Some(19));
        let mid_u = SCORING_PLOT_L_FRAC + SCORING_PLOT_W_FRAC * 0.5;
        assert_eq!(scoring_hover_sample_index(mid_u, 11, SCORING_PLOT_L_FRAC, SCORING_PLOT_W_FRAC), Some(5));
        let plot_end = SCORING_PLOT_L_FRAC + SCORING_PLOT_W_FRAC;
        assert_eq!(scoring_hover_sample_index(plot_end, 11, SCORING_PLOT_L_FRAC, SCORING_PLOT_W_FRAC), Some(10));
    }

    #[test]
    fn loading_badge_label_preserves_campaign_side_and_maps_nations() {
        assert_eq!(loading_badge_label(Some("USA")), "UNITED STATES");
        assert_eq!(loading_badge_label(Some("GER")), "GERMANY");
        assert_eq!(loading_badge_label(Some("Allies")), "ALLIES");
        assert_eq!(loading_badge_label(Some("Axis")), "AXIS");
        assert_eq!(loading_badge_label(Some("Tutorial")), "TUTORIAL");
        assert_eq!(loading_badge_label(None), "COMMAND");
    }

    #[test]
    fn loading_display_info_handles_campaign_and_empty_custom_fallback() {
        let dir = std::env::temp_dir().join("openallies_loading_info_test");
        let _ = std::fs::create_dir_all(&dir);
        let tex = crate::ui::tex::UiTextures::new(&dir, aa_ui::fs::DataRoot::expanded(&dir));
        let mut front = Front::new(&dir, tex.prefetch.clone(), None);

        // Empty custom skirmish returns empty fields gracefully.
        let (title, desc, nation, tex) = front.loading_display_info();
        assert!(title.is_empty());
        assert!(desc.is_empty());
        assert!(nation.is_none());
        assert!(tex.is_none());

        // Campaign mission populates title, theater briefing, side fallback nation, and textures.
        front.campaign.battle = Some(crate::campaign::BattleOrigin::Mission);
        front.campaign.missions.playing = Some((0, 0));
        let mut campaign = crate::campaign::missions::ScriptedCampaign::default();
        campaign.ids = "campaign_aa_allies".into();
        campaign.name = "Allied Campaign".into();
        campaign.missions.push(crate::campaign::missions::Mission {
            name: "El Alamein".into(),
            loading_left: Some("left.tga".into()),
            loading_right: Some("right.tga".into()),
            ..default()
        });
        front.campaign.missions.campaigns.push(campaign);
        let (title, desc, nation, tex) = front.loading_display_info();
        assert_eq!(title, "El Alamein");
        assert_eq!(desc, "Allied Campaign — El Alamein");
        assert_eq!(nation.as_deref(), Some("Allies"));
        assert_eq!(tex, Some(("left.tga".to_string(), "right.tga".to_string())));

        // Axis fallback when switching campaign ID.
        front.campaign.missions.campaigns[0].ids = "campaign_aa_axis".into();
        front.campaign.missions.campaigns[0].name = "Axis Campaign".into();
        let (_title, desc, nation, _tex) = front.loading_display_info();
        assert_eq!(desc, "Axis Campaign — El Alamein");
        assert_eq!(nation.as_deref(), Some("Axis"));

        // Tutorial fallback.
        front.campaign.missions.campaigns[0].ids = "campaign_aa_tutorial".into();
        front.campaign.missions.campaigns[0].name = "Tutorial".into();
        let (_title, desc, nation, _tex) = front.loading_display_info();
        assert_eq!(desc, "Tutorial — El Alamein");
        assert_eq!(nation.as_deref(), Some("Tutorial"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn staging_right_panel_host_vs_client_buttons_and_enabled_states() {
        let mut host_mp = aa_ui::staging::StagingState::default();
        host_mp.networked = true;
        host_mp.local_is_host = true;
        host_mp.local_ready = true;
        host_mp.scoring_available = false;

        let (top, bot) = staging_right_panel_buttons(&host_mp, Some(true));
        let top_labels: Vec<&str> = top.iter().map(|b| b.label).collect();
        assert_eq!(top_labels, vec!["RANDOM MAP", "SCENARIO MAP", "SAVED GAME", "FILM"]);
        assert!(top[0].enabled && top[1].enabled && !top[2].enabled && top[3].enabled);
        // Host never sees READY / CANCEL READY.
        let bot_labels: Vec<&str> = bot.iter().map(|b| b.label).collect();
        assert_eq!(bot_labels, vec!["LAUNCH", "EXIT"]);

        // Host during countdown sees ABORT LAUNCH + EXIT.
        host_mp.countdown = true;
        let (_, bot_cd) = staging_right_panel_buttons(&host_mp, Some(true));
        assert_eq!(
            bot_cd.iter().map(|b| b.label).collect::<Vec<_>>(),
            vec!["ABORT LAUNCH", "EXIT"]
        );

        // Icon tabs for MP host without scoring data.
        let tabs_host_mp = staging_icon_tabs(&host_mp);
        assert!(!tabs_host_mp[0].enabled); // SCORES disabled until scoring_available
        assert!(tabs_host_mp[1].enabled);  // RULES enabled for net && host
        assert!(tabs_host_mp[2].enabled);  // OPTIONS always enabled

        // SP host: SAVED GAME enabled (unless SaveButton disabled), RULES disabled.
        let mut host_sp = aa_ui::staging::StagingState::default();
        host_sp.networked = false;
        host_sp.local_is_host = true;
        host_sp.scoring_available = true;
        let (top_sp, bot_sp) = staging_right_panel_buttons(&host_sp, Some(true));
        assert!(top_sp[2].enabled);
        assert_eq!(bot_sp.iter().map(|b| b.label).collect::<Vec<_>>(), vec!["LAUNCH", "EXIT"]);
        let (top_sp_dim, _) = staging_right_panel_buttons(&host_sp, Some(false));
        assert!(!top_sp_dim[2].enabled);
        let tabs_host_sp = staging_icon_tabs(&host_sp);
        assert!(tabs_host_sp[0].enabled);
        assert!(!tabs_host_sp[1].enabled);
        assert!(tabs_host_sp[2].enabled);

        // Non-host client: all map buttons disabled, READY/CANCEL READY + EXIT shown.
        let mut client = aa_ui::staging::StagingState::default();
        client.networked = true;
        client.local_is_host = false;
        client.local_has_kingdom = true;
        client.local_ready = false;
        let (top_c, bot_c) = staging_right_panel_buttons(&client, Some(true));
        assert!(top_c.iter().all(|b| !b.enabled));
        assert_eq!(bot_c.iter().map(|b| b.label).collect::<Vec<_>>(), vec!["READY", "EXIT"]);
        assert!(bot_c[0].enabled);

        client.local_ready = true;
        let (_, bot_c_ready) = staging_right_panel_buttons(&client, Some(true));
        assert_eq!(
            bot_c_ready.iter().map(|b| b.label).collect::<Vec<_>>(),
            vec!["CANCEL READY", "EXIT"]
        );
        let tabs_client = staging_icon_tabs(&client);
        assert!(!tabs_client[1].enabled);
    }
}
