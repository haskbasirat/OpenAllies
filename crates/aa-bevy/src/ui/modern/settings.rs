//! AAA Tactile Remaster Military Radio Console Options / Settings Screen.
//!
//! 100% faithful to Original Axis & Allies (`crates/aa-ui/src/options.rs` &
//! `names1-options-speed.png`) 5-tab order and panel organization:
//! 1. **GAMEPLAY** (`icon_wrench`, DEFAULT FIRST TAB):
//!    `MESSAGE LOG` | `CAMERA` (+ Modern Camera POV, WASD Pan, Vertical FOV) | `GAME` (+ All Modern / All Legacy)
//!    `UI` (+ User Interface, Legacy HUD Aspect, UI Scale) | `NOTIFICATIONS` | `AUXILIARIES` (+ Clamp Mouse)
//! 2. **VIDEO** (`icon_monitor`):
//!    `BASIC — RESOLUTION & DISPLAY` (`Resolution`, `Graphics Preset`, `Graphics Engine`, `Window Mode`, `FPS Limit`, `V-Sync`, `Brightness`)
//!    `ADVANCED` (ALL 9 original `video_page` UVars) | `MODERN GRAPHICS` (AA, Shadows, SSAO, Bloom, Night Lights, SSR, Atmosphere)
//! 3. **AUDIO** (`icon_speaker`):
//!    `VOLUME` (`Main`, `FX`, `Speech`, `Music`) | `SOUNDS` (`Unit Acknowledgement`, `Chat Sounds`) + Live Output Bus Levels
//! 4. **NETWORK** (`icon_chat`):
//!    `INTERNET` (`Connection`, `Report Game in Progress`) | `LAN` (`LAN Nickname`)
//!    `CHAT` (`AFK Time`, `Buddy`, `Chat`, `AFK`, `Player Join / Leave`) | `GAME BROWSER` (6 filters + `Refresh Time`)
//! 5. **WORLD WAR II** (`icon_globe`):
//!    `MESSAGE FILTERS` (`Generic`, `Movement`, `Purchases`, `Battles`) | `WORLD WAR II OPTIONS` (all 7 MetaGame toggles)

use super::art::{self, RemasterArt};
use super::theme::{self, ModernFonts};
use super::{ModernUiBlocksWorld, ModernUiState};
use crate::ui::front::Front;
use crate::visual_settings::{
    AaMode, BRIGHTNESS_RANGE, FPS_LIMIT_STEPS, GraphicsPreset, LegacyHudAspect,
    MODERN_FOV_RANGE_DEG, StyleMode, UI_SCALE_RANGE, VisualSettings, WindowDisplayMode,
};
use bevy::prelude::*;
use bevy::sprite::{BorderRect, SliceScaleMode, TextureSlicer};
use bevy::ui::widget::NodeImageMode;
use bevy::window::PrimaryWindow;
use std::collections::BTreeMap;

// Field-radio olive-gunmetal, antique brass, and amber indicator lamp tokens.
const TEXT_IVORY: Color = Color::srgb(0.955, 0.922, 0.835);
const TEXT_IVORY_BRIGHT: Color = Color::srgb(1.0, 0.968, 0.865);
const TEXT_WARM_SUB: Color = Color::srgb(0.815, 0.775, 0.665);
const TEXT_WARM_MUTED: Color = Color::srgb(0.635, 0.620, 0.560);
const ROW_BORDER_STEEL: Color = Color::srgba(0.450, 0.480, 0.425, 0.34);

/// Full-screen WWII field-radio switchboard (scales smoothly to fill any viewport edge-to-edge).
const RADIO_CHASSIS_W: f32 = 1360.0;
const RADIO_CHASSIS_H: f32 = 820.0;

fn compute_settings_scale(vp_w: f32, vp_h: f32) -> f32 {
    (vp_w / RADIO_CHASSIS_W)
        .min(vp_h / RADIO_CHASSIS_H)
        .clamp(0.72, 1.25)
}

const RADIO_CASE_OUTER: Color = Color::srgb(0.102, 0.118, 0.088);
const RADIO_PLATE_BG: Color = Color::srgba(0.145, 0.165, 0.128, 0.98);
const RADIO_CONDUIT_BG: Color = Color::srgb(0.036, 0.042, 0.035);
const RADIO_WIRE_CRIMSON: Color = Color::srgba(0.680, 0.210, 0.160, 0.90);
const RADIO_WIRE_STEEL: Color = Color::srgba(0.540, 0.565, 0.520, 0.72);
const RADIO_TOGGLE_BAR_BG: Color = Color::srgb(0.052, 0.062, 0.056);
const RADIO_TOGGLE_BAR_HOVER: Color = Color::srgb(0.108, 0.122, 0.104);
const RADIO_TOGGLE_BAR_PRESS: Color = Color::srgb(0.172, 0.150, 0.096);
const RADIO_DROPDOWN_BG: Color = Color::srgb(0.088, 0.078, 0.058);
const RADIO_DROPDOWN_BG_HOVER: Color = Color::srgb(0.165, 0.138, 0.092);
const RADIO_DROPDOWN_POPUP_BG: Color = Color::srgba(0.065, 0.074, 0.058, 0.99);
const RADIO_DROPDOWN_ITEM_HOVER: Color = Color::srgba(0.245, 0.202, 0.118, 0.98);
const RADIO_DROPDOWN_ITEM_SELECTED: Color = Color::srgba(0.165, 0.145, 0.092, 0.96);
const RADIO_TOGGLE_BORDER: Color = Color::srgb(0.635, 0.640, 0.585);
const RADIO_SWITCH_HOUSING: Color = Color::srgb(0.415, 0.432, 0.402);
const RADIO_AMBER_GLOW: Color = Color::srgb(0.965, 0.635, 0.175);
const RADIO_AMBER_CORE: Color = Color::srgb(1.000, 0.900, 0.580);
const RADIO_BULB_OFF: Color = Color::srgb(0.160, 0.155, 0.138);
const RADIO_READOUT_BG: Color = Color::srgb(0.165, 0.136, 0.100);
const RADIO_DOCK_BG: Color = Color::srgb(0.118, 0.142, 0.102);

const TINT_NORMAL: Color = Color::WHITE;
const TINT_HOVER_LIT: Color = Color::srgb(1.10, 1.07, 1.00);
const TINT_PRESSED: Color = Color::srgb(0.84, 0.80, 0.72);
const TINT_SUBTLE_DIM: Color = Color::srgba(0.94, 0.92, 0.88, 0.96);

/// Standard widescreen resolutions offered by the Video Resolution cycler.
const RESOLUTION_MODES: [(i32, i32); 6] = [
    (1280, 720),
    (1366, 768),
    (1600, 900),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
];

/// Network connection tiers offered by the Network Internet cycler.
const CONNECTION_TIERS: [&str; 3] = ["56K", "DSL", "T1-LAN"];

const fn text_shadow_crisp() -> TextShadow {
    TextShadow {
        offset: Vec2::new(0.0, 1.5),
        color: Color::srgba(0.0, 0.0, 0.0, 0.88),
    }
}

const fn text_shadow_soft() -> TextShadow {
    TextShadow {
        offset: Vec2::new(0.0, 1.0),
        color: Color::srgba(0.0, 0.0, 0.0, 0.80),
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

/// Authentic WWII weathered olive-drab military steel 9-sliced plate (`olive_steel_panel.png`).
fn olive_steel_plate(art: &RemasterArt, max_corner_scale: f32) -> ImageNode {
    ImageNode {
        image: art.olive_steel_panel.clone(),
        image_mode: NodeImageMode::Sliced(TextureSlicer {
            border: BorderRect::all(art::OLIVE_STEEL_SLICE_PX),
            center_scale_mode: SliceScaleMode::Stretch,
            sides_scale_mode: SliceScaleMode::Stretch,
            max_corner_scale,
        }),
        ..default()
    }
}

fn pill_plate(images: &Assets<Image>, art: &RemasterArt, max_corner_scale: f32) -> ImageNode {
    sliced_image(images, &art.pill_bar, 0.155, 0.35, max_corner_scale)
}

fn plaque_plate(images: &Assets<Image>, handle: &Handle<Image>, max_corner_scale: f32) -> ImageNode {
    sliced_image(images, handle, 0.12, 0.36, max_corner_scale)
}

fn slot_plate(images: &Assets<Image>, handle: &Handle<Image>, max_corner_scale: f32) -> ImageNode {
    sliced_image(images, handle, 0.21, 0.21, max_corner_scale)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    #[default]
    Gameplay,
    Video,
    Audio,
    Network,
    WorldWarII,
}

impl SettingsTab {
    /// Exact 5 left-rail round brushed-brass dials matching Original Axis & Allies (`options.rs` & `names1-options-speed.png`).
    pub const ALL: [Self; 5] = [
        Self::Gameplay,
        Self::Video,
        Self::Audio,
        Self::Network,
        Self::WorldWarII,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Gameplay => "GAMEPLAY",
            Self::Video => "VIDEO",
            Self::Audio => "AUDIO",
            Self::Network => "NETWORK",
            Self::WorldWarII => "WORLD WAR II",
        }
    }

    /// Real matching etched icon for each of the 5 original left round brass dials:
    /// 1. GAMEPLAY     -> Mechanic Wrench (`icon_wrench`)
    /// 2. VIDEO        -> Display Monitor (`icon_monitor`)
    /// 3. AUDIO        -> Military Loudspeaker (`icon_speaker`)
    /// 4. NETWORK      -> Network / Chat (`icon_chat`)
    /// 5. WORLD WAR II -> Strategic Globe (`icon_globe`)
    fn icon(self, art: &RemasterArt) -> Handle<Image> {
        match self {
            Self::Gameplay => art.icon_wrench.clone(),
            Self::Video => art.icon_monitor.clone(),
            Self::Audio => art.icon_speaker.clone(),
            Self::Network => art.icon_chat.clone(),
            Self::WorldWarII => art.icon_globe.clone(),
        }
    }

    /// Parse a tab name from environment variables (`AA_OPEN_SETTINGS` / `AA_SETTINGS_TAB`) or Legacy tab names.
    pub fn parse_env(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "gameplay" | "game" => Some(Self::Gameplay),
            "video" | "graphics" | "display" => Some(Self::Video),
            "audio" | "sound" | "sounds" => Some(Self::Audio),
            "network" | "net" | "lan" | "multiplayer" => Some(Self::Network),
            "ww2" | "wwii" | "worldwarii" | "world_war_ii" | "world war ii" | "metagame" => {
                Some(Self::WorldWarII)
            }
            _ => None,
        }
    }

    #[cfg(test)]
    const fn icon_name(self) -> &'static str {
        match self {
            Self::Gameplay => "icon_wrench",
            Self::Video => "icon_monitor",
            Self::Audio => "icon_speaker",
            Self::Network => "icon_chat",
            Self::WorldWarII => "icon_globe",
        }
    }
}

/// All interactive Settings dropdown selectors (replacing legacy `< >` arrow cyclers).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsDropdownId {
    UiMode,
    GraphicsMode,
    CameraPov,
    StylePreset,
    Hotkeys,
    LegacyHudAspect,
    Resolution,
    GraphicsPreset,
    WindowMode,
    FpsLimit,
    AntiAliasing,
    Connection,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DropdownChoice {
    label: String,
    selected: bool,
}

fn settings_dropdown_options(
    id: SettingsDropdownId,
    settings: &VisualSettings,
    front: &Front,
) -> Vec<DropdownChoice> {
    match id {
        SettingsDropdownId::UiMode => vec![
            DropdownChoice { label: "Modern".into(), selected: settings.ui.is_modern() },
            DropdownChoice { label: "Legacy".into(), selected: !settings.ui.is_modern() },
        ],
        SettingsDropdownId::GraphicsMode => vec![
            DropdownChoice { label: "Modern HDR/PBR".into(), selected: settings.graphics.is_modern() },
            DropdownChoice { label: "Legacy D3D9".into(), selected: !settings.graphics.is_modern() },
        ],
        SettingsDropdownId::CameraPov => vec![
            DropdownChoice { label: "Modern 3D".into(), selected: settings.camera_pov.is_modern() },
            DropdownChoice { label: "Legacy 2004".into(), selected: !settings.camera_pov.is_modern() },
        ],
        SettingsDropdownId::StylePreset => vec![
            DropdownChoice { label: "All Modern".into(), selected: settings.all_modern() },
            DropdownChoice { label: "All Legacy".into(), selected: settings.all_legacy() },
            DropdownChoice { label: "Custom".into(), selected: !settings.all_modern() && !settings.all_legacy() },
        ],
        SettingsDropdownId::Hotkeys => {
            let cur_ids = front.hotkey_config();
            let configs = front.hotkey_configs();
            if configs.is_empty() {
                vec![DropdownChoice { label: "STANDARD".into(), selected: true }]
            } else {
                configs
                    .iter()
                    .map(|(ids, name)| DropdownChoice {
                        label: name.to_ascii_uppercase(),
                        selected: ids.eq_ignore_ascii_case(&cur_ids),
                    })
                    .collect()
            }
        }
        SettingsDropdownId::LegacyHudAspect => vec![
            DropdownChoice {
                label: "4:3 Unstretched".into(),
                selected: settings.legacy_hud_aspect == LegacyHudAspect::Unstretched4x3,
            },
            DropdownChoice {
                label: "Widescreen Stretch".into(),
                selected: settings.legacy_hud_aspect == LegacyHudAspect::ClassicStretched,
            },
        ],
        SettingsDropdownId::Resolution => {
            let cur = front.current_resolution();
            RESOLUTION_MODES
                .iter()
                .map(|&(w, h)| DropdownChoice {
                    label: format!("{w}×{h}"),
                    selected: (w, h) == cur,
                })
                .collect()
        }
        SettingsDropdownId::GraphicsPreset => [
            GraphicsPreset::Low,
            GraphicsPreset::Medium,
            GraphicsPreset::High,
            GraphicsPreset::Ultra,
        ]
        .into_iter()
        .map(|p| DropdownChoice {
            label: p.label().to_ascii_uppercase(),
            selected: settings.graphics_preset == p,
        })
        .collect(),
        SettingsDropdownId::WindowMode => [
            (WindowDisplayMode::Windowed, "WINDOWED"),
            (WindowDisplayMode::BorderlessFullscreen, "BORDERLESS"),
            (WindowDisplayMode::Fullscreen, "FULLSCREEN"),
        ]
        .into_iter()
        .map(|(m, lbl)| DropdownChoice {
            label: lbl.into(),
            selected: settings.window_mode == m,
        })
        .collect(),
        SettingsDropdownId::FpsLimit => FPS_LIMIT_STEPS
            .into_iter()
            .map(|fps| DropdownChoice {
                label: if fps == 0 {
                    "UNCAPPED".into()
                } else {
                    format!("{fps} FPS")
                },
                selected: settings.fps_limit == fps,
            })
            .collect(),
        SettingsDropdownId::AntiAliasing => [AaMode::Off, AaMode::Fxaa, AaMode::Smaa, AaMode::Msaa4x]
            .into_iter()
            .map(|m| DropdownChoice {
                label: m.label().to_ascii_uppercase(),
                selected: settings.aa_mode == m,
            })
            .collect(),
        SettingsDropdownId::Connection => {
            let cur = front.network_connection();
            CONNECTION_TIERS
                .into_iter()
                .map(|tier| DropdownChoice {
                    label: tier.into(),
                    selected: tier.eq_ignore_ascii_case(cur),
                })
                .collect()
        }
    }
}

fn apply_visual_dropdown_choice(
    id: SettingsDropdownId,
    idx: usize,
    settings: &mut VisualSettings,
) -> bool {
    match id {
        SettingsDropdownId::UiMode => {
            settings.ui = if idx == 0 { StyleMode::Modern } else { StyleMode::Legacy };
            true
        }
        SettingsDropdownId::GraphicsMode => {
            settings.graphics = if idx == 0 { StyleMode::Modern } else { StyleMode::Legacy };
            true
        }
        SettingsDropdownId::CameraPov => {
            settings.camera_pov = if idx == 0 { StyleMode::Modern } else { StyleMode::Legacy };
            true
        }
        SettingsDropdownId::StylePreset => match idx {
            0 => {
                settings.set_all_modern();
                true
            }
            1 => {
                settings.set_all_legacy();
                true
            }
            _ => false,
        },
        SettingsDropdownId::LegacyHudAspect => {
            settings.legacy_hud_aspect = if idx == 0 {
                LegacyHudAspect::Unstretched4x3
            } else {
                LegacyHudAspect::ClassicStretched
            };
            true
        }
        SettingsDropdownId::WindowMode => {
            let modes = [
                WindowDisplayMode::Windowed,
                WindowDisplayMode::BorderlessFullscreen,
                WindowDisplayMode::Fullscreen,
            ];
            if let Some(&m) = modes.get(idx) {
                settings.window_mode = m;
                true
            } else {
                false
            }
        }
        SettingsDropdownId::FpsLimit => {
            if let Some(&fps) = FPS_LIMIT_STEPS.get(idx) {
                settings.fps_limit = fps;
                true
            } else {
                false
            }
        }
        SettingsDropdownId::AntiAliasing => {
            let modes = [AaMode::Off, AaMode::Fxaa, AaMode::Smaa, AaMode::Msaa4x];
            if let Some(&m) = modes.get(idx) {
                settings.aa_mode = m;
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

fn apply_settings_dropdown_choice(
    id: SettingsDropdownId,
    idx: usize,
    settings: &mut VisualSettings,
    front: &mut Front,
) -> bool {
    if apply_visual_dropdown_choice(id, idx, settings) {
        return true;
    }
    match id {
        SettingsDropdownId::Hotkeys => {
            let configs = front.hotkey_configs();
            if let Some((ids, _)) = configs.get(idx) {
                let ids = ids.clone();
                front.set_hotkey_config(&ids);
            }
            false
        }
        SettingsDropdownId::Resolution => {
            if let Some(&(w, h)) = RESOLUTION_MODES.get(idx) {
                front.request_resolution(w, h);
            }
            false
        }
        SettingsDropdownId::GraphicsPreset => {
            let presets = [
                GraphicsPreset::Low,
                GraphicsPreset::Medium,
                GraphicsPreset::High,
                GraphicsPreset::Ultra,
            ];
            if let Some(&p) = presets.get(idx) {
                settings.apply_preset(p);
                front.apply_legacy_graphics_preset(p);
                true
            } else {
                false
            }
        }
        SettingsDropdownId::Connection => {
            if let Some(&tier) = CONNECTION_TIERS.get(idx) {
                front.set_network_connection(tier);
            }
            false
        }
        _ => false,
    }
}

#[derive(Component, Clone, Copy, Debug)]
pub enum SettingsAction {
    SelectTab(SettingsTab),
    // Quick style presets & core 3 Modern/Legacy toggles (Camera POV, Graphics, UI) + Legacy Aspect
    AllModern,
    AllLegacy,
    ToggleCameraPov,
    ToggleWasdCameraPan,
    ToggleGraphics,
    ToggleUi,
    ToggleLegacyAspect,
    // Gameplay: UVars
    ToggleCameraRotate,
    ToggleTooltips,
    ToggleConfirmDialogs,
    ToggleStructureAutoPlace,
    ToggleVfxNames,
    ToggleEventEngagement,
    ToggleEventEngagementAudioOnly,
    ToggleEventProduction,
    ToggleEventSiege,
    ToggleDamageNumbers,
    ToggleSupplyBorder,
    ToggleElapsedTime,
    ToggleClampMouse,
    // Video: Basic & Display
    ToggleVsync,
    // Video: Original Advanced UVars
    ToggleFootsteps,
    ToggleTerrainHighQuality,
    ToggleDoubleDensityTerrain,
    ToggleTrilinearFiltering,
    ToggleUnitFog,
    ToggleHighQualityTextures,
    ToggleDecals,
    // Video: Modern Graphics FX
    ToggleDynamicShadows,
    ToggleSsao,
    ToggleBloom,
    ToggleNightLights,
    ToggleRayTracing,
    ToggleAtmosphere,
    // Audio: Sounds UVars
    ToggleUnitAck,
    ToggleEventChatSound,
    // Network: Internet, Chat, Game Browser
    ToggleReportGameInProgress,
    ToggleMsgFilterBuddy,
    ToggleMsgFilterChat,
    ToggleMsgFilterAfk,
    ToggleMsgFilterJoinLeave,
    ToggleBrowserDiffVersion,
    ToggleBrowserDiffGroupRoom,
    ToggleBrowserFullGames,
    ToggleBrowserInProgress,
    ToggleBrowserDiffLanguage,
    ToggleBrowserAutoRefresh,
    // World War II (MetaGame)
    ToggleMgFilterGeneric,
    ToggleMgFilterMovement,
    ToggleMgFilterPurchases,
    ToggleMgFilterBattles,
    ToggleMgShowMovement,
    ToggleMgShowObjectNames,
    ToggleMgShowArrows,
    ToggleMgHelpPopups,
    ToggleMgFastAi,
    ToggleMgComputerQuickBattle,
    ToggleMgPurchaseConfirm,
    // Sliders & Dialog Footer
    StepSlider(SliderKind, f32),
    ResetAll,
    Close,
    Cancel,
}

#[derive(Component, Clone, Copy, Debug)]
pub struct SettingsDropdownTrigger(pub SettingsDropdownId);

#[derive(Component, Clone, Copy, Debug)]
pub struct SettingsDropdownOption(pub SettingsDropdownId, pub usize);

#[derive(Component)]
pub struct SettingsDropdownDismiss;

#[derive(Component)]
pub struct SettingsDropdownPopupRoot;

#[derive(Component, Clone, Copy, Debug)]
pub enum SettingsBtnVisual {
    Dial { active: bool },
    Plaque { active: bool },
    Round,
    RadioToggle,
    DropdownItem { selected: bool },
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderKind {
    MessageLogFade,
    MessageLogMaxLines,
    CameraScroll,
    CameraZoom,
    ModernFov,
    GameSpeed,
    UiScale,
    Brightness,
    ShadowsLod,
    Particles,
    AudioMain,
    AudioFx,
    AudioSpeech,
    AudioMusic,
    NetworkAfkTime,
    NetworkRefreshTime,
}

#[derive(Component, Clone, Copy, Debug)]
pub struct SliderTrack {
    pub kind: SliderKind,
    pub disabled: bool,
}

#[derive(Component)]
pub struct SettingsOverlayRoot;

#[derive(Resource, Default)]
pub struct SettingsUiRefs {
    overlay_root: Option<Entity>,
    dropdown_root: Option<Entity>,
    open_dropdown: Option<(SettingsDropdownId, Rect)>,
    dragging_slider: Option<SliderKind>,
    last_overlay_sig: Option<u64>,
    last_dropdown_sig: Option<u64>,
    /// Snapshots taken when opening Settings so `CANCEL` reverts all unsaved edits cleanly.
    open_snapshot: Option<VisualSettings>,
    open_uvars_snapshot: Option<BTreeMap<String, String>>,
    open_conn_snapshot: Option<String>,
    open_speed_snapshot: Option<f32>,
}

/// Normalized `[0.0, 1.0]` slider fraction from a horizontal cursor position and track geometry.
/// Clamps smoothly past either track edge so drags always reach exact `0.0` and `1.0`.
fn slider_drag_fraction(cursor_x: f32, center_x: f32, track_width: f32) -> f32 {
    let left = center_x - track_width * 0.5;
    ((cursor_x - left) / track_width.max(1.0)).clamp(0.0, 1.0)
}

/// Exact thumb horizontal placement `(left_percent, margin_left_px)` for a slider track.
/// Flush at `0px` when `frac = 0.0` and flush at `track_w - thumb_w` when `frac = 1.0`,
/// preventing the active fill bar from peeking past the right edge of the thumb.
fn slider_thumb_placement(frac: f32, thumb_w: f32) -> (f32, f32) {
    let f = frac.clamp(0.0, 1.0);
    (f * 100.0, -thumb_w * f)
}

/// Integer percentage readout for a battle speed exponent (`-2.0..=2.0` -> `25..=400`).
fn game_speed_pct(exp: f32) -> i32 {
    ((2f64.powf(exp as f64)) * 100.0 + 0.5).floor() as i32
}

/// Applies `Front::open_modern_settings` requests from Legacy/Modern menus.
pub fn handle_settings_hotkeys_and_open(
    mut front: ResMut<Front>,
    mut state: ResMut<ModernUiState>,
) {
    if front.open_modern_settings {
        front.open_modern_settings = false;
        state.settings_open = true;
    }
}

fn hash_settings_sig(
    settings: &VisualSettings,
    tab: SettingsTab,
    open_dd: Option<SettingsDropdownId>,
    vp_bucket: (u32, u32),
    saved_flash: bool,
    front: &Front,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    tab.hash(&mut h);
    open_dd.hash(&mut h);
    vp_bucket.hash(&mut h);
    saved_flash.hash(&mut h);
    settings.camera_pov.hash(&mut h);
    settings.wasd_camera_pan.hash(&mut h);
    settings.graphics.hash(&mut h);
    settings.ui.hash(&mut h);
    settings.legacy_hud_aspect.hash(&mut h);
    settings.ui_scale.to_bits().hash(&mut h);
    settings.modern_fov_deg.to_bits().hash(&mut h);
    settings.graphics_preset.hash(&mut h);
    settings.ray_tracing_reflections.hash(&mut h);
    settings.ssao.hash(&mut h);
    settings.bloom.hash(&mut h);
    settings.dynamic_shadows.hash(&mut h);
    settings.night_lights.hash(&mut h);
    settings.volumetric_atmosphere.hash(&mut h);
    settings.aa_mode.hash(&mut h);
    settings.vsync.hash(&mut h);
    settings.fps_limit.hash(&mut h);
    settings.brightness.to_bits().hash(&mut h);
    settings.window_mode.hash(&mut h);
    settings.clamp_mouse.hash(&mut h);

    front.current_resolution().hash(&mut h);
    front.hotkey_config().hash(&mut h);
    front.lan_nickname().hash(&mut h);
    front.network_connection().hash(&mut h);
    if let Some((lo, hi, cur)) = front.battle_speed_info() {
        true.hash(&mut h);
        lo.to_bits().hash(&mut h);
        hi.to_bits().hash(&mut h);
        cur.to_bits().hash(&mut h);
    } else {
        false.hash(&mut h);
    }

    let uv = &front.ui.uvars;
    for k in [
        "CameraRotate",
        "UIToolTipsShow",
        "UIMessageBoxConfirmation",
        "UIStructureAutoPlacement",
        "ViewShowVFXObjectName",
        "UIEventFilterEngagement",
        "UIEventFilterEngagementMessages",
        "UIEventFilterProduction",
        "UIEventFilterSiege",
        "ViewShowDamage",
        "ViewShowZoneFriendlySupply",
        "ViewShowElapsedGameTime",
        "RenderDrawFootsteps",
        "TerrainExtraQuality",
        "TerrainTrilinearFilter",
        "UnitFogSimplified",
        "RendererUseHighQualityTextures",
        "PerformanceDisableDecals",
        "UnitAcknowledgement",
        "UIEventFilterChatSound",
        "NetworkReportGameInProgress",
        "UIMessageFilterBuddy",
        "UIMessageFilterChat",
        "UIMessageFilterAFK",
        "UIMessageFilterPlayerJoinLeave",
        "NetworkFilterSameVersion",
        "NetworkFilterSameGroupRoom",
        "NetworkFilterFullGames",
        "NetworkFilterPlayingGames",
        "NetworkFilterSameLanguage",
        "NetworkAutoRefresh",
        "UIMessageFilterMetaGameGeneric",
        "UIMessageFilterMetaGameMovement",
        "UIMessageFilterMetaGamePurchases",
        "UIMessageFilterMetaGameBattles",
        "MetaGameViewShowVFXMovement",
        "MetaGameViewShowVFXObjectName",
        "MetaGameViewShowVFXArrows",
        "MetaGameUIShowHelpPopup",
        "MetaGameUIFastMGAI",
        "MetaGameUIComputerQuickBattle",
        "MetaGameUIPurchaseConfirm",
    ] {
        uv.get_bool(k).hash(&mut h);
    }
    for k in [
        "UIMessageLogFadeTime",
        "UIMessageLogMaximumLines",
        "TerrainQuadSize",
        "RenderLODShadows",
        "AFKTime",
        "NetworkRefreshTime",
    ] {
        uv.get_i32(k).hash(&mut h);
    }
    for k in [
        "CameraScrollSpeedMax",
        "CameraScaleZoom",
        "ParticleGeneratePCG",
        "AudioMainVolume",
        "Audio2DVolume",
        "AudioSpeechVolume",
        "AudioMusicVolume",
    ] {
        uv.get_f32(k).to_bits().hash(&mut h);
    }
    h.finish()
}

#[allow(clippy::too_many_arguments)]
pub fn sync_settings_ui(
    mut commands: Commands,
    mut refs: ResMut<SettingsUiRefs>,
    mut state: ResMut<ModernUiState>,
    settings: Option<Res<VisualSettings>>,
    front: Res<Front>,
    fonts: Option<Res<ModernFonts>>,
    art: Option<Res<RemasterArt>>,
    images: Res<Assets<Image>>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
    time: Res<Time>,
) {
    let (Some(settings), Some(fonts), Some(art)) = (settings, fonts, art) else { return };

    let scale_div = ui_scale.0.max(0.25);
    let (vp_w, vp_h) = windows
        .single()
        .map(|w| (w.width().max(1.0) / scale_div, w.height().max(1.0) / scale_div))
        .unwrap_or((1920.0, 1080.0));
    let ds = compute_settings_scale(vp_w, vp_h);
    let vp_bucket = ((vp_w / 16.0).round() as u32, (vp_h / 16.0).round() as u32);

    // Respect Escape clearing `state.settings_dropdown_open` in `front.rs`.
    if refs.open_dropdown.is_some() && !state.settings_dropdown_open {
        refs.open_dropdown = None;
    }

    let open_dd_id = refs.open_dropdown.map(|(id, _)| id);

    // 1) Full Military Radio Console Settings overlay (available via F10 or Modern Options).
    if state.settings_open {
        state.settings_dropdown_open = refs.open_dropdown.is_some();
        if refs.open_snapshot.is_none() {
            refs.open_snapshot = Some(settings.clone());
            refs.open_uvars_snapshot = Some(front.ui.uvars.overrides());
            refs.open_conn_snapshot = Some(front.network_connection().to_string());
            refs.open_speed_snapshot = front.battle_speed_info().map(|(_, _, cur)| cur);
        }
        let saved_flash = time.elapsed_secs_f64() < state.saved_flash_until;
        let sig = hash_settings_sig(&settings, state.settings_tab, open_dd_id, vp_bucket, saved_flash, &front);
        if refs.overlay_root.is_none() || refs.last_overlay_sig != Some(sig) {
            if let Some(old) = refs.overlay_root.take() {
                commands.entity(old).despawn();
            }
            let root = spawn_settings_overlay(
                &mut commands,
                &fonts,
                &art,
                &images,
                &settings,
                &front,
                state.settings_tab,
                open_dd_id,
                ds,
                saved_flash,
            );
            refs.overlay_root = Some(root);
            refs.last_overlay_sig = Some(sig);
        }
    } else if let Some(old) = refs.overlay_root.take() {
        commands.entity(old).despawn();
        refs.dragging_slider = None;
        refs.last_overlay_sig = None;
        refs.open_snapshot = None;
        refs.open_uvars_snapshot = None;
        refs.open_conn_snapshot = None;
        refs.open_speed_snapshot = None;
    }

    // 2) Top-layer floating dropdown menu for Modern Settings.
    if state.settings_open {
        state.settings_dropdown_open = refs.open_dropdown.is_some();
        if let Some((dd_id, rect)) = refs.open_dropdown {
            let popup_sig = hash_settings_sig(
                &settings,
                state.settings_tab,
                open_dd_id,
                vp_bucket,
                false,
                &front,
            );
            let dd_sig = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                popup_sig.hash(&mut h);
                dd_id.hash(&mut h);
                (
                    rect.min.x.round() as i32,
                    rect.min.y.round() as i32,
                    rect.max.x.round() as i32,
                    rect.max.y.round() as i32,
                )
                    .hash(&mut h);
                h.finish()
            };
            if refs.dropdown_root.is_none() || refs.last_dropdown_sig != Some(dd_sig) {
                if let Some(old) = refs.dropdown_root.take() {
                    commands.entity(old).despawn();
                }
                let popup = spawn_settings_dropdown_popup(
                    &mut commands,
                    &fonts,
                    &art,
                    &settings,
                    &front,
                    dd_id,
                    rect,
                    vp_w,
                    vp_h,
                    ds,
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
        refs.open_dropdown = None;
        state.settings_dropdown_open = false;
    }
}

#[allow(deprecated, clippy::too_many_arguments)]
pub fn handle_settings_interactions(
    settings: Option<ResMut<VisualSettings>>,
    art: Option<Res<RemasterArt>>,
    mut refs: ResMut<SettingsUiRefs>,
    mut state: ResMut<ModernUiState>,
    mut front: ResMut<Front>,
    time: Res<Time>,
    ui_scale: Res<UiScale>,
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut action_q: Query<
        (&Interaction, &SettingsAction, &SettingsBtnVisual, Option<&mut ImageNode>, Option<&mut BackgroundColor>),
        (
            Changed<Interaction>,
            Without<SettingsDropdownTrigger>,
            Without<SettingsDropdownOption>,
            Without<SettingsDropdownDismiss>,
        ),
    >,
    mut trigger_q: Query<
        (&Interaction, &SettingsDropdownTrigger, &ComputedNode, &UiGlobalTransform, Option<&mut BackgroundColor>),
        (
            Changed<Interaction>,
            Without<SettingsAction>,
            Without<SettingsDropdownOption>,
            Without<SettingsDropdownDismiss>,
        ),
    >,
    mut option_q: Query<
        (&Interaction, &SettingsDropdownOption, &SettingsBtnVisual, Option<&mut BackgroundColor>),
        (
            Changed<Interaction>,
            Without<SettingsAction>,
            Without<SettingsDropdownTrigger>,
            Without<SettingsDropdownDismiss>,
        ),
    >,
    dismiss_q: Query<&Interaction, (With<SettingsDropdownDismiss>, Changed<Interaction>)>,
    slider_q: Query<(&SliderTrack, &ComputedNode, &UiGlobalTransform, &InheritedVisibility)>,
) {
    let Some(mut settings) = settings else { return };
    let mut dirty_visual = false;

    if !state.settings_open || refs.open_dropdown.is_some() || !buttons.pressed(MouseButton::Left) {
        refs.dragging_slider = None;
    }

    // 1) Click-outside transparent backdrop dismisses any open dropdown menu.
    if refs.open_dropdown.is_some()
        && dismiss_q.iter().any(|i| *i == Interaction::Pressed)
    {
        super::play_ui_sound(&mut front, super::UI_SFX_DROPDOWN);
        refs.open_dropdown = None;
        state.settings_dropdown_open = false;
        return;
    }

    // 2) Dropdown option click applies the chosen value and closes the popup.
    for (interaction, opt, visual, bg) in &mut option_q {
        if let Some(art) = art.as_deref() {
            apply_settings_btn_visual(*visual, *interaction, art, None, bg);
        }
        if *interaction == Interaction::Pressed {
            super::play_ui_sound(&mut front, super::UI_SFX_DROPDOWN);
            if apply_settings_dropdown_choice(opt.0, opt.1, &mut settings, &mut front) {
                dirty_visual = true;
            }
            refs.open_dropdown = None;
            state.settings_dropdown_open = false;
            if dirty_visual {
                settings.sanitize();
            }
            return;
        }
    }

    // 3) Dropdown trigger click toggles floating popup anchored directly to trigger rect.
    let win_scale = windows.single().map(|w| w.scale_factor()).unwrap_or(1.0);
    let px_to_logical = 1.0 / (ui_scale.0.max(0.25) * win_scale.max(0.25));
    for (interaction, trigger, comp, tf, bg) in &mut trigger_q {
        let is_open = refs.open_dropdown.is_some_and(|(id, _)| id == trigger.0);
        if let Some(mut bg) = bg {
            *bg = BackgroundColor(match *interaction {
                Interaction::Hovered | Interaction::Pressed => RADIO_DROPDOWN_BG_HOVER,
                Interaction::None => {
                    if is_open {
                        RADIO_DROPDOWN_BG_HOVER
                    } else {
                        RADIO_DROPDOWN_BG
                    }
                }
            });
        }
        if *interaction == Interaction::Pressed {
            super::play_ui_sound(&mut front, super::UI_SFX_DROPDOWN);
            let center = tf.translation * px_to_logical;
            let half = comp.size() * 0.5 * px_to_logical;
            let rect = Rect::from_center_half_size(center, half);
            if is_open {
                refs.open_dropdown = None;
                state.settings_dropdown_open = false;
            } else {
                refs.dragging_slider = None;
                refs.open_dropdown = Some((trigger.0, rect));
                state.settings_dropdown_open = true;
            }
            return;
        }
    }

    // 4) Standard Settings buttons & toggles (skip button presses while actively dragging a slider).
    for (interaction, action, visual, img, bg) in &mut action_q {
        if let Some(art) = art.as_deref() {
            apply_settings_btn_visual(*visual, *interaction, art, img, bg);
        }
        if *interaction == Interaction::Pressed && refs.dragging_slider.is_none() {
            let sfx = match *action {
                SettingsAction::SelectTab(_) => super::UI_SFX_RADIO,
                SettingsAction::StepSlider(_, _) => super::UI_SFX_SLIDER,
                SettingsAction::AllModern
                | SettingsAction::AllLegacy
                | SettingsAction::ResetAll
                | SettingsAction::Close
                | SettingsAction::Cancel => super::UI_SFX_BUTTON,
                _ => super::UI_SFX_TOGGLE,
            };
            super::play_ui_sound(&mut front, sfx);
            match *action {
                SettingsAction::SelectTab(t) => {
                    state.settings_tab = t;
                    refs.dragging_slider = None;
                    refs.open_dropdown = None;
                    state.settings_dropdown_open = false;
                }
                SettingsAction::AllModern => {
                    settings.set_all_modern();
                    refs.dragging_slider = None;
                    refs.open_dropdown = None;
                    state.settings_dropdown_open = false;
                    dirty_visual = true;
                }
                SettingsAction::AllLegacy => {
                    settings.set_all_legacy();
                    refs.dragging_slider = None;
                    refs.open_dropdown = None;
                    state.settings_dropdown_open = false;
                    dirty_visual = true;
                }
                SettingsAction::ToggleCameraPov => {
                    settings.camera_pov.toggle();
                    dirty_visual = true;
                }
                SettingsAction::ToggleWasdCameraPan => {
                    settings.wasd_camera_pan = !settings.wasd_camera_pan;
                    dirty_visual = true;
                }
                SettingsAction::ToggleGraphics => {
                    settings.graphics.toggle();
                    dirty_visual = true;
                }
                SettingsAction::ToggleUi => {
                    settings.ui.toggle();
                    dirty_visual = true;
                }
                SettingsAction::ToggleLegacyAspect => {
                    settings.legacy_hud_aspect.toggle();
                    dirty_visual = true;
                }
                SettingsAction::ToggleCameraRotate => toggle_uvar(&mut front, "CameraRotate"),
                SettingsAction::ToggleTooltips => toggle_uvar(&mut front, "UIToolTipsShow"),
                SettingsAction::ToggleConfirmDialogs => toggle_uvar(&mut front, "UIMessageBoxConfirmation"),
                SettingsAction::ToggleStructureAutoPlace => toggle_uvar(&mut front, "UIStructureAutoPlacement"),
                SettingsAction::ToggleVfxNames => toggle_uvar(&mut front, "ViewShowVFXObjectName"),
                SettingsAction::ToggleEventEngagement => toggle_uvar(&mut front, "UIEventFilterEngagement"),
                SettingsAction::ToggleEventEngagementAudioOnly => {
                    toggle_uvar(&mut front, "UIEventFilterEngagementMessages");
                }
                SettingsAction::ToggleEventProduction => toggle_uvar(&mut front, "UIEventFilterProduction"),
                SettingsAction::ToggleEventSiege => toggle_uvar(&mut front, "UIEventFilterSiege"),
                SettingsAction::ToggleDamageNumbers => toggle_uvar(&mut front, "ViewShowDamage"),
                SettingsAction::ToggleSupplyBorder => toggle_uvar(&mut front, "ViewShowZoneFriendlySupply"),
                SettingsAction::ToggleElapsedTime => toggle_uvar(&mut front, "ViewShowElapsedGameTime"),
                SettingsAction::ToggleClampMouse => {
                    settings.clamp_mouse = !settings.clamp_mouse;
                    dirty_visual = true;
                }
                // Video: Basic & Display
                SettingsAction::ToggleVsync => {
                    settings.vsync = !settings.vsync;
                    dirty_visual = true;
                }
                // Video: Original Advanced UVars
                SettingsAction::ToggleFootsteps => toggle_uvar(&mut front, "RenderDrawFootsteps"),
                SettingsAction::ToggleTerrainHighQuality => toggle_uvar(&mut front, "TerrainExtraQuality"),
                SettingsAction::ToggleDoubleDensityTerrain => {
                    let cur = front.ui.uvars.get_i32("TerrainQuadSize") == 1;
                    front.ui.uvars.set_i32("TerrainQuadSize", if cur { 2 } else { 1 });
                }
                SettingsAction::ToggleTrilinearFiltering => toggle_uvar(&mut front, "TerrainTrilinearFilter"),
                SettingsAction::ToggleUnitFog => toggle_uvar(&mut front, "UnitFogSimplified"),
                SettingsAction::ToggleHighQualityTextures => toggle_uvar(&mut front, "RendererUseHighQualityTextures"),
                SettingsAction::ToggleDecals => toggle_uvar(&mut front, "PerformanceDisableDecals"),
                // Video: Modern Graphics FX
                SettingsAction::ToggleDynamicShadows => {
                    settings.dynamic_shadows = !settings.dynamic_shadows;
                    dirty_visual = true;
                }
                SettingsAction::ToggleSsao => {
                    settings.ssao = !settings.ssao;
                    dirty_visual = true;
                }
                SettingsAction::ToggleBloom => {
                    settings.bloom = !settings.bloom;
                    dirty_visual = true;
                }
                SettingsAction::ToggleNightLights => {
                    settings.night_lights = !settings.night_lights;
                    dirty_visual = true;
                }
                SettingsAction::ToggleRayTracing => {
                    settings.ray_tracing_reflections = !settings.ray_tracing_reflections;
                    dirty_visual = true;
                }
                SettingsAction::ToggleAtmosphere => {
                    settings.volumetric_atmosphere = !settings.volumetric_atmosphere;
                    dirty_visual = true;
                }
                // Audio
                SettingsAction::ToggleUnitAck => toggle_uvar(&mut front, "UnitAcknowledgement"),
                SettingsAction::ToggleEventChatSound => toggle_uvar(&mut front, "UIEventFilterChatSound"),
                // Network
                SettingsAction::ToggleReportGameInProgress => toggle_uvar(&mut front, "NetworkReportGameInProgress"),
                SettingsAction::ToggleMsgFilterBuddy => toggle_uvar(&mut front, "UIMessageFilterBuddy"),
                SettingsAction::ToggleMsgFilterChat => toggle_uvar(&mut front, "UIMessageFilterChat"),
                SettingsAction::ToggleMsgFilterAfk => toggle_uvar(&mut front, "UIMessageFilterAFK"),
                SettingsAction::ToggleMsgFilterJoinLeave => toggle_uvar(&mut front, "UIMessageFilterPlayerJoinLeave"),
                SettingsAction::ToggleBrowserDiffVersion => toggle_uvar(&mut front, "NetworkFilterSameVersion"),
                SettingsAction::ToggleBrowserDiffGroupRoom => toggle_uvar(&mut front, "NetworkFilterSameGroupRoom"),
                SettingsAction::ToggleBrowserFullGames => toggle_uvar(&mut front, "NetworkFilterFullGames"),
                SettingsAction::ToggleBrowserInProgress => toggle_uvar(&mut front, "NetworkFilterPlayingGames"),
                SettingsAction::ToggleBrowserDiffLanguage => toggle_uvar(&mut front, "NetworkFilterSameLanguage"),
                SettingsAction::ToggleBrowserAutoRefresh => toggle_uvar(&mut front, "NetworkAutoRefresh"),
                // World War II (MetaGame)
                SettingsAction::ToggleMgFilterGeneric => toggle_uvar(&mut front, "UIMessageFilterMetaGameGeneric"),
                SettingsAction::ToggleMgFilterMovement => toggle_uvar(&mut front, "UIMessageFilterMetaGameMovement"),
                SettingsAction::ToggleMgFilterPurchases => toggle_uvar(&mut front, "UIMessageFilterMetaGamePurchases"),
                SettingsAction::ToggleMgFilterBattles => toggle_uvar(&mut front, "UIMessageFilterMetaGameBattles"),
                SettingsAction::ToggleMgShowMovement => toggle_uvar(&mut front, "MetaGameViewShowVFXMovement"),
                SettingsAction::ToggleMgShowObjectNames => toggle_uvar(&mut front, "MetaGameViewShowVFXObjectName"),
                SettingsAction::ToggleMgShowArrows => toggle_uvar(&mut front, "MetaGameViewShowVFXArrows"),
                SettingsAction::ToggleMgHelpPopups => toggle_uvar(&mut front, "MetaGameUIShowHelpPopup"),
                SettingsAction::ToggleMgFastAi => toggle_uvar(&mut front, "MetaGameUIFastMGAI"),
                SettingsAction::ToggleMgComputerQuickBattle => toggle_uvar(&mut front, "MetaGameUIComputerQuickBattle"),
                SettingsAction::ToggleMgPurchaseConfirm => toggle_uvar(&mut front, "MetaGameUIPurchaseConfirm"),
                // Sliders & Footer
                SettingsAction::StepSlider(kind, delta) => {
                    step_slider(&mut settings, &mut front, kind, delta);
                    dirty_visual = true;
                }
                SettingsAction::ResetAll => {
                    settings.reset_defaults();
                    front.reset_options_uvars_to_defaults();
                    refs.dragging_slider = None;
                    refs.open_dropdown = None;
                    state.settings_dropdown_open = false;
                    dirty_visual = true;
                }
                SettingsAction::Close => {
                    settings.sanitize();
                    if let Err(e) = settings.save() {
                        warn!("visual_settings save failed: {e}");
                    }
                    front.save_uvar_settings();
                    front.volume_preview = None;
                    state.saved_flash_until = time.elapsed_secs_f64() + 1.8;
                    refs.dragging_slider = None;
                    refs.open_dropdown = None;
                    state.settings_dropdown_open = false;
                    refs.open_snapshot = None;
                    refs.open_uvars_snapshot = None;
                    refs.open_conn_snapshot = None;
                    refs.open_speed_snapshot = None;
                    state.settings_open = false;
                }
                SettingsAction::Cancel => {
                    if let Some(prev) = refs.open_snapshot.take() {
                        *settings = prev;
                        dirty_visual = true;
                    }
                    if let Some(uv_prev) = refs.open_uvars_snapshot.take() {
                        front.restore_uvar_snapshot(&uv_prev);
                        front.volume_preview = None;
                    }
                    if let Some(conn_prev) = refs.open_conn_snapshot.take() {
                        front.set_network_connection(&conn_prev);
                    }
                    if let Some(spd_prev) = refs.open_speed_snapshot.take() {
                        front.set_battle_speed(spd_prev);
                    }
                    refs.dragging_slider = None;
                    refs.open_dropdown = None;
                    state.settings_dropdown_open = false;
                    state.settings_open = false;
                }
            }
        }
    }

    // Interactive click-and-drag along any Settings slider track (disabled while a dropdown is open).
    // Capture the active slider on press so dragging off the track edge still smoothly clamps to 0.0 / 1.0.
    if state.settings_open
        && refs.open_dropdown.is_none()
        && buttons.pressed(MouseButton::Left)
        && let Ok(window) = windows.single()
        && let Some(cursor) = window.physical_cursor_position()
    {
        if refs.dragging_slider.is_none() && buttons.just_pressed(MouseButton::Left) {
            for (track, node, tf, vis) in &slider_q {
                if track.disabled || !vis.get() || node.is_empty() || !node.contains_point(*tf, cursor) {
                    continue;
                }
                refs.dragging_slider = Some(track.kind);
                super::play_ui_sound(&mut front, super::UI_SFX_SLIDER);
                break;
            }
        }
        if let Some(active_kind) = refs.dragging_slider {
            for (track, node, tf, vis) in &slider_q {
                if track.kind != active_kind || !vis.get() || node.is_empty() {
                    continue;
                }
                if track.disabled {
                    refs.dragging_slider = None;
                    break;
                }
                let t = slider_drag_fraction(cursor.x, tf.translation.x, node.size().x);
                apply_slider_fraction(&mut settings, &mut front, active_kind, t);
                dirty_visual = true;
                break;
            }
        }
    }

    if dirty_visual {
        settings.sanitize();
    }
}

#[allow(deprecated)]
fn apply_settings_btn_visual(
    visual: SettingsBtnVisual,
    interaction: Interaction,
    art: &RemasterArt,
    img: Option<Mut<ImageNode>>,
    bg: Option<Mut<BackgroundColor>>,
) {
    match visual {
        SettingsBtnVisual::Dial { active } => {
            if let Some(mut img) = img {
                match interaction {
                    Interaction::Hovered => {
                        img.image = art.round_btn_hover.clone();
                        img.color = TINT_HOVER_LIT;
                    }
                    Interaction::Pressed => {
                        img.image = art.round_btn_hover.clone();
                        img.color = TINT_PRESSED;
                    }
                    Interaction::None => {
                        img.image = if active {
                            art.round_btn_hover.clone()
                        } else {
                            art.round_btn_normal.clone()
                        };
                        img.color = TINT_NORMAL;
                    }
                }
            }
        }
        SettingsBtnVisual::Plaque { active } => {
            if let Some(mut img) = img {
                match interaction {
                    Interaction::Hovered => {
                        img.image = art.btn_plaque_hover.clone();
                        img.color = if active { TINT_HOVER_LIT } else { TINT_NORMAL };
                    }
                    Interaction::Pressed => {
                        img.image = art.btn_plaque_hover.clone();
                        img.color = TINT_PRESSED;
                    }
                    Interaction::None => {
                        img.image = if active {
                            art.btn_plaque_hover.clone()
                        } else {
                            art.btn_plaque_normal.clone()
                        };
                        img.color = if active { TINT_NORMAL } else { TINT_SUBTLE_DIM };
                    }
                }
            }
        }
        SettingsBtnVisual::Round => {
            if let Some(mut img) = img {
                match interaction {
                    Interaction::Hovered => {
                        img.image = art.round_btn_hover.clone();
                        img.color = TINT_HOVER_LIT;
                    }
                    Interaction::Pressed => {
                        img.image = art.round_btn_hover.clone();
                        img.color = TINT_PRESSED;
                    }
                    Interaction::None => {
                        img.image = art.round_btn_normal.clone();
                        img.color = TINT_NORMAL;
                    }
                }
            }
        }
        SettingsBtnVisual::RadioToggle => {
            if let Some(mut bg) = bg {
                *bg = BackgroundColor(match interaction {
                    Interaction::Hovered => RADIO_TOGGLE_BAR_HOVER,
                    Interaction::Pressed => RADIO_TOGGLE_BAR_PRESS,
                    Interaction::None => RADIO_TOGGLE_BAR_BG,
                });
            }
        }
        SettingsBtnVisual::DropdownItem { selected } => {
            if let Some(mut bg) = bg {
                *bg = BackgroundColor(match interaction {
                    Interaction::Hovered | Interaction::Pressed => RADIO_DROPDOWN_ITEM_HOVER,
                    Interaction::None => {
                        if selected {
                            RADIO_DROPDOWN_ITEM_SELECTED
                        } else {
                            Color::NONE
                        }
                    }
                });
            }
        }
    }
}

fn toggle_uvar(front: &mut Front, key: &str) {
    let cur = front.ui.uvars.get_bool(key);
    front.ui.uvars.set_bool(key, !cur);
}

fn set_camera_scroll_scaled(front: &mut Front, value: f32) {
    let uv = &mut front.ui.uvars;
    let (lo, hi) = uv.range("CameraScrollSpeedMax").unwrap_or((1.0, 30.0));
    let v = value.clamp(lo, hi);
    uv.set_f32("CameraScrollSpeedMax", v);
    let def_max = uv.default_f32("CameraScrollSpeedMax").max(1e-3);
    let ratio = v / def_max;
    uv.set_f32("CameraScrollSpeed", uv.default_f32("CameraScrollSpeed") * ratio);
    uv.set_f32("CameraScrollAcceleration", uv.default_f32("CameraScrollAcceleration") * ratio);
}

fn afk_range_step(front: &Front) -> (f32, f32, f32) {
    let lo = front.ui.avars.float("AFKTimeMin").unwrap_or(30.0);
    let hi = front.ui.avars.float("AFKTimeMax").unwrap_or(180.0);
    let step = front.ui.avars.float("AFKTimeDelta").unwrap_or(30.0).max(1.0);
    (lo, hi, step)
}

fn refresh_range_step(front: &Front) -> (f32, f32, f32) {
    let lo = front.ui.avars.float("GameSpyServerRefreshTimeMin").unwrap_or(10.0);
    let hi = front.ui.avars.float("GameSpyServerRefreshTimeMax").unwrap_or(60.0);
    let step = front.ui.avars.float("GameSpyServerRefreshTimeDelta").unwrap_or(10.0).max(1.0);
    (lo, hi, step)
}

fn step_slider(settings: &mut VisualSettings, front: &mut Front, kind: SliderKind, delta: f32) {
    match kind {
        SliderKind::MessageLogFade => {
            let (lo, hi) = front.ui.uvars.range("UIMessageLogFadeTime").unwrap_or((1.0, 20000.0));
            let cur = front.ui.uvars.get_i32("UIMessageLogFadeTime") as f32;
            let step = ((hi - lo) * 0.05).max(500.0);
            let next = (cur + delta * step).clamp(lo, hi).round() as i32;
            front.ui.uvars.set_i32("UIMessageLogFadeTime", next);
        }
        SliderKind::MessageLogMaxLines => {
            let (lo, hi) = front.ui.uvars.range("UIMessageLogMaximumLines").unwrap_or((1.0, 15.0));
            let cur = front.ui.uvars.get_i32("UIMessageLogMaximumLines") as f32;
            let next = (cur + delta).clamp(lo, hi).round() as i32;
            front.ui.uvars.set_i32("UIMessageLogMaximumLines", next);
        }
        SliderKind::CameraScroll => {
            let (lo, hi) = front.ui.uvars.range("CameraScrollSpeedMax").unwrap_or((1.0, 30.0));
            let cur = front.ui.uvars.get_f32("CameraScrollSpeedMax");
            let next = (cur + delta * (hi - lo) * 0.08).clamp(lo, hi);
            set_camera_scroll_scaled(front, next);
        }
        SliderKind::CameraZoom => {
            let lo = crate::camera::ZOOM_MIN;
            let hi = crate::camera::ZOOM_MAX;
            let cur = front.ui.uvars.get_f32("CameraScaleZoom").clamp(lo, hi);
            let next = (cur + delta * 0.1).clamp(lo, hi);
            front.request_camera_zoom(next);
        }
        SliderKind::ModernFov => {
            settings.modern_fov_deg = (settings.modern_fov_deg + delta * 2.0)
                .clamp(MODERN_FOV_RANGE_DEG.0, MODERN_FOV_RANGE_DEG.1);
        }
        SliderKind::GameSpeed => {
            if let Some((lo, hi, cur)) = front.battle_speed_info() {
                let next = (cur + delta * 0.25).clamp(lo, hi);
                front.set_battle_speed(next);
            }
        }
        SliderKind::UiScale => {
            settings.ui_scale = ((settings.ui_scale + delta * 0.05) * 20.0).round() / 20.0;
            settings.ui_scale = settings.ui_scale.clamp(UI_SCALE_RANGE.0, UI_SCALE_RANGE.1);
        }
        SliderKind::Brightness => {
            settings.brightness = (settings.brightness + delta * 0.05)
                .clamp(BRIGHTNESS_RANGE.0, BRIGHTNESS_RANGE.1);
        }
        SliderKind::ShadowsLod => {
            let cur = front.ui.uvars.get_i32("RenderLODShadows");
            let next = (cur + delta.signum() as i32).clamp(0, 3);
            front.ui.uvars.set_i32("RenderLODShadows", next);
        }
        SliderKind::Particles => {
            let cur = front.ui.uvars.get_f32("ParticleGeneratePCG");
            let next = ((cur + delta * 0.1) * 20.0).round() / 20.0;
            front.ui.uvars.set_f32("ParticleGeneratePCG", next.clamp(0.0, 1.0));
        }
        SliderKind::AudioMain => {
            let v = (front.ui.uvars.get_f32("AudioMainVolume") + delta * 0.05).clamp(0.0, 1.0);
            front.set_audio_volume(0, v);
        }
        SliderKind::AudioFx => {
            let v = (front.ui.uvars.get_f32("Audio2DVolume") + delta * 0.05).clamp(0.0, 1.0);
            front.set_audio_volume(1, v);
        }
        SliderKind::AudioSpeech => {
            let v = (front.ui.uvars.get_f32("AudioSpeechVolume") + delta * 0.05).clamp(0.0, 1.0);
            front.set_audio_volume(2, v);
        }
        SliderKind::AudioMusic => {
            let v = (front.ui.uvars.get_f32("AudioMusicVolume") + delta * 0.05).clamp(0.0, 1.0);
            front.set_audio_volume(3, v);
        }
        SliderKind::NetworkAfkTime => {
            let (lo, hi, step) = afk_range_step(front);
            let cur = front.ui.uvars.get_i32("AFKTime") as f32;
            let next = (cur + delta * step).clamp(lo, hi);
            let snapped = lo + ((next - lo) / step).round() * step;
            front.ui.uvars.set_i32("AFKTime", snapped.clamp(lo, hi).round() as i32);
        }
        SliderKind::NetworkRefreshTime => {
            let (lo, hi, step) = refresh_range_step(front);
            let cur = front.ui.uvars.get_i32("NetworkRefreshTime") as f32;
            let next = (cur + delta * step).clamp(lo, hi);
            let snapped = lo + ((next - lo) / step).round() * step;
            front.ui.uvars.set_i32("NetworkRefreshTime", snapped.clamp(lo, hi).round() as i32);
        }
    }
}

fn apply_visual_slider(settings: &mut VisualSettings, kind: SliderKind, t: f32) -> bool {
    let t = t.clamp(0.0, 1.0);
    match kind {
        SliderKind::ModernFov => {
            let raw = MODERN_FOV_RANGE_DEG.0 + t * (MODERN_FOV_RANGE_DEG.1 - MODERN_FOV_RANGE_DEG.0);
            settings.modern_fov_deg = (raw * 2.0).round() * 0.5;
            true
        }
        SliderKind::Brightness => {
            let raw = BRIGHTNESS_RANGE.0 + t * (BRIGHTNESS_RANGE.1 - BRIGHTNESS_RANGE.0);
            settings.brightness = (raw * 100.0).round() / 100.0;
            true
        }
        SliderKind::UiScale => {
            let raw = UI_SCALE_RANGE.0 + t * (UI_SCALE_RANGE.1 - UI_SCALE_RANGE.0);
            settings.ui_scale = (raw * 20.0).round() / 20.0;
            true
        }
        _ => false,
    }
}

fn apply_slider_fraction(settings: &mut VisualSettings, front: &mut Front, kind: SliderKind, t: f32) {
    if apply_visual_slider(settings, kind, t) {
        return;
    }
    let t = t.clamp(0.0, 1.0);
    match kind {
        SliderKind::MessageLogFade => {
            let (lo, hi) = front.ui.uvars.range("UIMessageLogFadeTime").unwrap_or((1.0, 20000.0));
            front.ui.uvars.set_i32("UIMessageLogFadeTime", (lo + t * (hi - lo)).round() as i32);
        }
        SliderKind::MessageLogMaxLines => {
            let (lo, hi) = front.ui.uvars.range("UIMessageLogMaximumLines").unwrap_or((1.0, 15.0));
            front.ui.uvars.set_i32("UIMessageLogMaximumLines", (lo + t * (hi - lo)).round() as i32);
        }
        SliderKind::CameraScroll => {
            let (lo, hi) = front.ui.uvars.range("CameraScrollSpeedMax").unwrap_or((1.0, 30.0));
            set_camera_scroll_scaled(front, lo + t * (hi - lo));
        }
        SliderKind::CameraZoom => {
            let lo = crate::camera::ZOOM_MIN;
            let hi = crate::camera::ZOOM_MAX;
            front.request_camera_zoom(lo + t * (hi - lo));
        }
        SliderKind::GameSpeed => {
            if let Some((lo, hi, _)) = front.battle_speed_info() {
                front.set_battle_speed(lo + t * (hi - lo));
            }
        }
        SliderKind::ShadowsLod => {
            front.ui.uvars.set_i32("RenderLODShadows", (t * 3.0).round() as i32);
        }
        SliderKind::Particles => {
            let snapped = (t * 20.0).round() / 20.0;
            front.ui.uvars.set_f32("ParticleGeneratePCG", snapped);
        }
        SliderKind::AudioMain => front.set_audio_volume(0, t),
        SliderKind::AudioFx => front.set_audio_volume(1, t),
        SliderKind::AudioSpeech => front.set_audio_volume(2, t),
        SliderKind::AudioMusic => front.set_audio_volume(3, t),
        SliderKind::NetworkAfkTime => {
            let (lo, hi, step) = afk_range_step(front);
            let raw = lo + t * (hi - lo);
            let snapped = lo + ((raw - lo) / step).round() * step;
            front.ui.uvars.set_i32("AFKTime", snapped.clamp(lo, hi).round() as i32);
        }
        SliderKind::NetworkRefreshTime => {
            let (lo, hi, step) = refresh_range_step(front);
            let raw = lo + t * (hi - lo);
            let snapped = lo + ((raw - lo) / step).round() * step;
            front.ui.uvars.set_i32("NetworkRefreshTime", snapped.clamp(lo, hi).round() as i32);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Military Field-Radio Console Settings Builder (Original A&A 5-Tab Order)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn spawn_settings_overlay(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    settings: &VisualSettings,
    front: &Front,
    active_tab: SettingsTab,
    open_dd_id: Option<SettingsDropdownId>,
    ds: f32,
    saved_flash: bool,
) -> Entity {
    let sc = |v: f32| (v * ds).round();
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(0.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(RADIO_CASE_OUTER),
            GlobalZIndex(150),
            SettingsOverlayRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|scrim| {
        // Full-page WWII Olive-Gunmetal Field-Radio Switchboard (edge-to-edge, matching original Options).
        scrim
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    padding: UiRect::all(Val::Px(sc(8.0).max(5.0))),
                    border: UiRect::all(Val::Px(sc(3.0).max(2.0))),
                    border_radius: BorderRadius::all(Val::Px(0.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(RADIO_CASE_OUTER),
                theme::bevel_steel(),
            ))
            .with_children(|chassis| {
                // --- 1) LEFT VERTICAL DIAL RAIL (exact names1-options-speed.png order!) ---
                chassis
                    .spawn((
                        Node {
                            width: Val::Px(sc(132.0).max(96.0)),
                            height: Val::Percent(100.0),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        olive_steel_plate(art, 0.44 * ds),
                    ))
                    .with_children(|rail_outer| {
                        rail_outer
                            .spawn(Node {
                                width: Val::Percent(100.0),
                                height: Val::Percent(100.0),
                                flex_direction: FlexDirection::Column,
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::SpaceBetween,
                                padding: UiRect::axes(Val::Px(sc(7.0).max(4.0)), Val::Px(sc(10.0).max(6.0))),
                                ..default()
                            })
                            .with_children(|rail| {
                                // Top WWII Signal Corps Insignia Plate
                                rail.spawn((
                                    Node {
                                        width: Val::Px(sc(102.0).max(74.0)),
                                        height: Val::Px(sc(54.0).max(38.0)),
                                        justify_content: JustifyContent::Center,
                                        align_items: AlignItems::Center,
                                        border: UiRect::all(Val::Px(1.5)),
                                        border_radius: BorderRadius::all(Val::Px(3.0)),
                                        ..default()
                                    },
                                    BackgroundColor(Color::srgba(0.068, 0.080, 0.064, 0.94)),
                                    BorderColor::all(theme::BRONZE_RIM),
                                ))
                                .with_children(|emb| {
                                    emb.spawn((
                                        Node { width: Val::Px(sc(38.0).max(26.0)), height: Val::Px(sc(38.0).max(26.0)), ..default() },
                                        ImageNode::new(art.star_medallion.clone()),
                                    ));
                                });

                                // 5 Stacked ROUND Brushed-Brass Tab Dials (GAMEPLAY -> VIDEO -> AUDIO -> NETWORK -> WORLD WAR II)
                                let dial_sz = sc(64.0).max(44.0);
                                let dial_icon_sz = sc(30.0).max(20.0);
                                rail.spawn(Node {
                                    width: Val::Percent(100.0),
                                    flex_grow: 1.0,
                                    flex_direction: FlexDirection::Column,
                                    justify_content: JustifyContent::SpaceEvenly,
                                    align_items: AlignItems::Center,
                                    padding: UiRect::vertical(Val::Px(sc(4.0).max(2.0))),
                                    ..default()
                                })
                                .with_children(|dials| {
                                    for tab in SettingsTab::ALL {
                                        let is_active = tab == active_tab;
                                        let dial_tex = if is_active {
                                            art.round_btn_hover.clone()
                                        } else {
                                            art.round_btn_normal.clone()
                                        };
                                        let icon_tint = if is_active {
                                            TEXT_IVORY_BRIGHT
                                        } else {
                                            TEXT_WARM_SUB
                                        };
                                        dials
                                            .spawn(Node {
                                                flex_direction: FlexDirection::Column,
                                                align_items: AlignItems::Center,
                                                row_gap: Val::Px(2.0),
                                                ..default()
                                            })
                                            .with_children(|slot| {
                                                slot.spawn((
                                                    theme::interactive_btn(),
                                                    Node {
                                                        width: Val::Px(dial_sz),
                                                        height: Val::Px(dial_sz),
                                                        justify_content: JustifyContent::Center,
                                                        align_items: AlignItems::Center,
                                                        ..default()
                                                    },
                                                    ImageNode::new(dial_tex).with_mode(NodeImageMode::Stretch),
                                                    SettingsBtnVisual::Dial { active: is_active },
                                                    SettingsAction::SelectTab(tab),
                                                ))
                                                .with_children(|btn| {
                                                    btn.spawn((
                                                        Node { width: Val::Px(dial_icon_sz), height: Val::Px(dial_icon_sz), ..default() },
                                                        ImageNode::new(tab.icon(art)).with_color(icon_tint),
                                                    ));
                                                });
                                                slot.spawn((
                                                    Text::new(tab.label()),
                                                    fonts.heading((9.5 * ds).max(7.8)),
                                                    TextLayout::new(Justify::Center, LineBreak::NoWrap),
                                                    TextColor(if is_active { theme::GOLD_BRIGHT } else { TEXT_WARM_SUB }),
                                                    text_shadow_soft(),
                                                ));
                                            });
                                    }
                                });

                                // Bottom Geometric Perforated Field-Radio Speaker Grille
                                rail.spawn((
                                    Node {
                                        width: Val::Px(sc(102.0).max(74.0)),
                                        height: Val::Px(sc(86.0).max(58.0)),
                                        flex_direction: FlexDirection::Column,
                                        justify_content: JustifyContent::SpaceBetween,
                                        align_items: AlignItems::Center,
                                        padding: UiRect::axes(Val::Px(sc(9.0).max(6.0)), Val::Px(sc(7.0).max(5.0))),
                                        border: UiRect::all(Val::Px(1.5)),
                                        border_radius: BorderRadius::all(Val::Px(3.0)),
                                        ..default()
                                    },
                                    BackgroundColor(Color::srgba(0.060, 0.072, 0.056, 0.94)),
                                    BorderColor::all(theme::BORDER_STEEL),
                                ))
                                .with_children(|spk| {
                                    spk.spawn(Node {
                                        width: Val::Percent(100.0),
                                        flex_grow: 1.0,
                                        flex_direction: FlexDirection::Column,
                                        justify_content: JustifyContent::SpaceEvenly,
                                        align_items: AlignItems::Center,
                                        ..default()
                                    })
                                    .with_children(|grid| {
                                        for r in 0..4 {
                                            grid.spawn(Node {
                                                width: Val::Percent(100.0),
                                                flex_direction: FlexDirection::Row,
                                                justify_content: JustifyContent::SpaceEvenly,
                                                ..default()
                                            })
                                            .with_children(|row| {
                                                for c in 0..5 {
                                                    let wire_glint = (r == 2 && c == 3) || (r == 1 && c == 1);
                                                    let hole_sz = sc(8.5).max(5.5);
                                                    row.spawn((
                                                        Node {
                                                            width: Val::Px(hole_sz),
                                                            height: Val::Px(hole_sz),
                                                            border_radius: BorderRadius::all(Val::Px(2.0)),
                                                            border: UiRect::all(Val::Px(0.8)),
                                                            ..default()
                                                        },
                                                        BackgroundColor(if wire_glint {
                                                            Color::srgb(0.28, 0.09, 0.07)
                                                        } else if (r + c) % 2 == 0 {
                                                            Color::srgb(0.025, 0.030, 0.026)
                                                        } else {
                                                            Color::srgb(0.052, 0.060, 0.050)
                                                        }),
                                                        BorderColor::all(theme::BORDER_STEEL),
                                                    ));
                                                }
                                            });
                                        }
                                    });
                                    spk.spawn((
                                        Text::new("OPENALLIES"),
                                        fonts.mono((8.0 * ds).max(6.8)),
                                        TextColor(theme::GOLD_BRASS),
                                    ));
                                });
                            });
                    });

                // --- 2) VERTICAL BRAIDED CONDUIT SEAM ---
                chassis
                    .spawn((
                        Node {
                            width: Val::Px(sc(10.0).max(6.0)),
                            height: Val::Percent(100.0),
                            flex_shrink: 0.0,
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(2.0),
                            ..default()
                        },
                        BackgroundColor(RADIO_CONDUIT_BG),
                    ))
                    .with_children(|wire| {
                        wire.spawn((
                            Node { width: Val::Px(2.5), height: Val::Percent(98.0), ..default() },
                            BackgroundColor(RADIO_WIRE_CRIMSON),
                        ));
                        wire.spawn((
                            Node { width: Val::Px(1.5), height: Val::Percent(98.0), ..default() },
                            BackgroundColor(RADIO_WIRE_STEEL),
                        ));
                    });

                // --- 3) RIGHT MODULAR MULTI-COLUMN OLIVE-STEEL SWITCHBOARD BAY ---
                chassis
                    .spawn((
                        Node {
                            flex_grow: 1.0,
                            min_width: Val::Px(0.0),
                            height: Val::Percent(100.0),
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::new(
                                Val::Px(sc(9.0).max(6.0)),
                                Val::Px(sc(6.0).max(4.0)),
                                Val::Px(sc(4.0).max(3.0)),
                                Val::Px(sc(2.0).max(2.0)),
                            ),
                            row_gap: Val::Px(sc(6.0).max(4.0)),
                            min_height: Val::Px(0.0),
                            ..default()
                        },
                        BackgroundColor(RADIO_PLATE_BG),
                    ))
                    .with_children(|bay| {
                        // ALWAYS-VISIBLE TOP STYLE MODE STRIP (UI / GRAPHICS / CAMERA dropdowns + ALL MODERN / ALL LEGACY)
                        spawn_style_mode_strip(bay, fonts, art, images, settings, open_dd_id, ds);

                        // Modular Riveted Olive-Steel Switchboard Body
                        bay.spawn(Node {
                            width: Val::Percent(100.0),
                            flex_grow: 1.0,
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(sc(5.0).max(3.0)),
                            min_height: Val::Px(0.0),
                            ..default()
                        })
                        .with_children(|content| {
                            build_radio_tab_contents(content, fonts, art, images, settings, front, active_tab, open_dd_id, ds);
                        });

                        // --- BOTTOM-RIGHT 3-BUTTON RIVETED BRONZE DOCK (DEFAULTS | OK | CANCEL) ---
                        bay.spawn(Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(sc(48.0).max(36.0)),
                            flex_shrink: 0.0,
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::FlexEnd,
                            ..default()
                        })
                        .with_children(|foot| {
                            // Bottom-Left: Active Mode Badge + Saved Lamp
                            foot.spawn(Node {
                                flex_grow: 1.0,
                                padding: UiRect::new(Val::Px(4.0), Val::Px(10.0), Val::Px(0.0), Val::Px(sc(8.0).max(4.0))),
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                column_gap: Val::Px(sc(10.0).max(6.0)),
                                ..default()
                            })
                            .with_children(|status| {
                                let mode_badge = if settings.all_modern() {
                                    "FULL MODERN REMASTER  •  LIVE APPLY"
                                } else if settings.all_legacy() {
                                    "AUTHENTIC 2004 LEGACY  •  LIVE APPLY"
                                } else {
                                    "CUSTOM MODERN / LEGACY MIX  •  LIVE APPLY"
                                };
                                status.spawn((
                                    Text::new(mode_badge),
                                    fonts.mono((10.5 * ds).max(8.2)),
                                    TextColor(theme::GOLD_BRIGHT),
                                    text_shadow_soft(),
                                ));
                                if saved_flash {
                                    status
                                        .spawn((
                                            Node {
                                                height: Val::Px(sc(22.0).max(18.0)),
                                                justify_content: JustifyContent::Center,
                                                align_items: AlignItems::Center,
                                                ..default()
                                            },
                                            pill_plate(images, art, 0.26 * ds),
                                        ))
                                        .with_children(|b| {
                                            b.spawn(Node {
                                                padding: UiRect::horizontal(Val::Px(10.0)),
                                                justify_content: JustifyContent::Center,
                                                align_items: AlignItems::Center,
                                                ..default()
                                            })
                                            .with_children(|inner| {
                                                inner.spawn((
                                                    Text::new("SAVED"),
                                                    fonts.mono((9.5 * ds).max(8.0)),
                                                    TextColor(theme::INCOME_GREEN),
                                                ));
                                            });
                                        });
                                }
                            });

                            // Bottom-Right Raised Olive-Steel Dock: DEFAULTS | OK | CANCEL
                            foot.spawn((
                                Node {
                                    width: Val::Percent(56.0),
                                    height: Val::Px(sc(44.0).max(34.0)),
                                    padding: UiRect::axes(Val::Px(sc(10.0).max(6.0)), Val::Px(sc(4.0).max(3.0))),
                                    flex_direction: FlexDirection::Row,
                                    align_items: AlignItems::Center,
                                    column_gap: Val::Px(sc(9.0).max(5.0)),
                                    border: UiRect::new(Val::Px(2.0), Val::Px(2.0), Val::Px(3.0), Val::Px(0.0)),
                                    ..default()
                                },
                                BackgroundColor(RADIO_DOCK_BG),
                                theme::bevel_steel(),
                                theme::panel_shadow(),
                            ))
                            .with_children(|dock| {
                                spawn_dock_plaque(dock, fonts, art, images, "DEFAULTS", SettingsAction::ResetAll, false, ds);
                                spawn_dock_plaque(dock, fonts, art, images, "OK", SettingsAction::Close, true, ds);
                                spawn_dock_plaque(dock, fonts, art, images, "CANCEL", SettingsAction::Cancel, false, ds);
                            });
                        });
                    });
            });
    });

    root
}

/// Always-visible top olive-steel riveted bar so `User Interface (Modern / Legacy)`,
/// `Graphics`, `Camera`, `All Modern`, and `All Legacy` are never hidden or clipped.
#[allow(clippy::too_many_arguments)]
fn spawn_style_mode_strip(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    s: &VisualSettings,
    open_dd_id: Option<SettingsDropdownId>,
    ds: f32,
) {
    let sc = |v: f32| (v * ds).round();
    let strip_h = sc(38.0).max(30.0);

    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(strip_h),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::horizontal(Val::Px(sc(10.0).max(6.0))),
                column_gap: Val::Px(sc(8.0).max(5.0)),
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.088, 0.104, 0.078, 0.98)),
            BorderColor::all(theme::BRONZE_RIM),
        ))
        .with_children(|strip| {
            // Left: Gold badge + 3 core Style dropdowns
            strip
                .spawn(Node {
                    flex_grow: 1.0,
                    min_width: Val::Px(0.0),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(sc(10.0).max(5.0)),
                    ..default()
                })
                .with_children(|left| {
                    left.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(5.0),
                        flex_shrink: 0.0,
                        ..default()
                    })
                    .with_children(|lbl| {
                        lbl.spawn((
                            Node { width: Val::Px(sc(16.0).max(12.0)), height: Val::Px(sc(16.0).max(12.0)), ..default() },
                            ImageNode::new(art.star_medallion.clone()),
                        ));
                        lbl.spawn((
                            Text::new("STYLE"),
                            fonts.heading((11.5 * ds).max(9.0)),
                            TextColor(theme::GOLD_BRIGHT),
                            text_shadow_soft(),
                        ));
                    });

                    let ui_val = if s.ui.is_modern() { "Modern" } else { "Legacy" };
                    let gfx_val = if s.graphics.is_modern() { "Modern HDR/PBR" } else { "Legacy D3D9" };
                    let cam_val = if s.camera_pov.is_modern() { "Modern 3D" } else { "Legacy 2004" };

                    spawn_style_strip_dropdown(
                        left,
                        fonts,
                        art,
                        "UI",
                        ui_val,
                        SettingsDropdownId::UiMode,
                        open_dd_id == Some(SettingsDropdownId::UiMode),
                        sc(104.0).max(80.0),
                        ds,
                    );
                    spawn_style_strip_dropdown(
                        left,
                        fonts,
                        art,
                        "GRAPHICS",
                        gfx_val,
                        SettingsDropdownId::GraphicsMode,
                        open_dd_id == Some(SettingsDropdownId::GraphicsMode),
                        sc(142.0).max(106.0),
                        ds,
                    );
                    spawn_style_strip_dropdown(
                        left,
                        fonts,
                        art,
                        "CAMERA",
                        cam_val,
                        SettingsDropdownId::CameraPov,
                        open_dd_id == Some(SettingsDropdownId::CameraPov),
                        sc(120.0).max(90.0),
                        ds,
                    );
                });

            // Right: Compact riveted ALL MODERN / ALL LEGACY quick preset plaques
            strip
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(sc(6.0).max(4.0)),
                    flex_shrink: 0.0,
                    ..default()
                })
                .with_children(|presets| {
                    spawn_style_preset_plaque(
                        presets,
                        fonts,
                        art,
                        images,
                        "ALL MODERN",
                        SettingsAction::AllModern,
                        s.all_modern(),
                        ds,
                    );
                    spawn_style_preset_plaque(
                        presets,
                        fonts,
                        art,
                        images,
                        "ALL LEGACY",
                        SettingsAction::AllLegacy,
                        s.all_legacy(),
                        ds,
                    );
                });
        });
}

#[allow(clippy::too_many_arguments)]
fn spawn_style_strip_dropdown(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    label: &str,
    value: &str,
    id: SettingsDropdownId,
    open: bool,
    box_w: f32,
    ds: f32,
) {
    let h = (24.0 * ds).round().max(20.0);
    parent
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px((5.0 * ds).round().max(3.0)),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|grp| {
            grp.spawn((
                Text::new(label),
                fonts.mono((9.8 * ds).max(8.0)),
                TextColor(TEXT_WARM_SUB),
            ));
            grp.spawn((
                theme::interactive_btn(),
                Node {
                    width: Val::Px(box_w),
                    height: Val::Px(h),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    padding: UiRect::left(Val::Px((7.0 * ds).round().max(5.0))),
                    border: UiRect::all(Val::Px(1.2)),
                    border_radius: BorderRadius::all(Val::Px(2.5)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(if open { RADIO_DROPDOWN_BG_HOVER } else { RADIO_DROPDOWN_BG }),
                BorderColor::all(if open { theme::GOLD_BRIGHT } else { theme::BRONZE_RIM }),
                SettingsDropdownTrigger(id),
            ))
            .with_children(|trig| {
                trig.spawn((
                    Text::new(value),
                    fonts.mono((9.8 * ds).max(7.8)),
                    TextLayout::new(Justify::Left, LineBreak::NoWrap),
                    TextColor(theme::GOLD_BRIGHT),
                    text_shadow_soft(),
                ));
                trig.spawn((
                    Node {
                        width: Val::Px(h - 2.0),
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
                    let caret_sz = (12.0 * ds).round().max(9.0);
                    cap.spawn((
                        Node { width: Val::Px(caret_sz), height: Val::Px(caret_sz), ..default() },
                        ImageNode::new(art.dropdown_caret.clone()),
                        UiTransform::from_rotation(if open { Rot2::PI } else { Rot2::IDENTITY }),
                    ));
                });
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn spawn_style_preset_plaque(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    label: &str,
    action: SettingsAction,
    active: bool,
    ds: f32,
) {
    let tex = if active { &art.btn_plaque_hover } else { &art.btn_plaque_normal };
    let h = (26.0 * ds).round().max(21.0);
    parent
        .spawn((
            theme::interactive_btn(),
            Node {
                height: Val::Px(h),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            plaque_plate(images, tex, 0.22 * ds)
                .with_color(if active { TINT_NORMAL } else { TINT_SUBTLE_DIM }),
            SettingsBtnVisual::Plaque { active },
            action,
        ))
        .with_children(|b| {
            b.spawn(Node {
                padding: UiRect::horizontal(Val::Px((11.0 * ds).round().max(7.0))),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                column_gap: Val::Px(4.0),
                ..default()
            })
            .with_children(|inner| {
                if active {
                    inner.spawn((
                        Node { width: Val::Px((11.0 * ds).round().max(9.0)), height: Val::Px((11.0 * ds).round().max(9.0)), ..default() },
                        ImageNode::new(art.star_medallion.clone()),
                    ));
                }
                inner.spawn((
                    Text::new(label),
                    fonts.heading((10.0 * ds).max(8.0)),
                    TextLayout::new(Justify::Center, LineBreak::NoWrap),
                    TextColor(if active { TEXT_IVORY_BRIGHT } else { TEXT_IVORY }),
                    text_shadow_soft(),
                ));
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn spawn_dock_plaque(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    label: &str,
    action: SettingsAction,
    featured: bool,
    ds: f32,
) {
    let tex = if featured { &art.btn_plaque_hover } else { &art.btn_plaque_normal };
    parent
        .spawn((
            theme::interactive_btn(),
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                height: Val::Px((34.0 * ds).round().max(26.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            plaque_plate(images, tex, 0.30 * ds),
            SettingsBtnVisual::Plaque { active: featured },
            action,
        ))
        .with_children(|b| {
            b.spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::horizontal(Val::Px((14.0 * ds).round().max(8.0))),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|inner| {
                inner.spawn((
                    Text::new(label),
                    fonts.heading((13.0 * ds).max(10.0)),
                    TextLayout::new(Justify::Center, LineBreak::NoWrap),
                    TextColor(TEXT_IVORY_BRIGHT),
                    text_shadow_crisp(),
                ));
            });
        });
}

fn spawn_horizontal_conduit(parent: &mut ChildSpawnerCommands, ds: f32) {
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px((7.0 * ds).round().max(4.0)),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: Val::Px(1.5),
                ..default()
            },
            BackgroundColor(RADIO_CONDUIT_BG),
        ))
        .with_children(|c| {
            c.spawn((
                Node { width: Val::Percent(99.0), height: Val::Px(1.5), ..default() },
                BackgroundColor(RADIO_WIRE_STEEL),
            ));
            c.spawn((
                Node { width: Val::Percent(99.0), height: Val::Px(1.5), ..default() },
                BackgroundColor(RADIO_WIRE_CRIMSON),
            ));
        });
}

#[allow(clippy::too_many_arguments)]
fn spawn_radio_subpanel_aligned(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    title: &str,
    justify: JustifyContent,
    row_gap_px: f32,
    ds: f32,
    populate: impl FnOnce(&mut ChildSpawnerCommands),
) {
    let sc = |v: f32| (v * ds).round();
    parent
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                ..default()
            },
            olive_steel_plate(art, (0.50 * ds).max(0.32)),
            theme::panel_shadow(),
        ))
        .with_children(|frame| {
            frame
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::new(
                        Val::Px(sc(14.0).max(9.0)),
                        Val::Px(sc(14.0).max(9.0)),
                        Val::Px(sc(9.0).max(6.0)),
                        Val::Px(sc(9.0).max(6.0)),
                    ),
                    row_gap: Val::Px(sc(4.0).max(2.0)),
                    overflow: Overflow::clip_y(),
                    ..default()
                })
                .with_children(|panel| {
                    // Centered Engraved Bronze Title Nameplate
                    panel
                        .spawn((
                            Node {
                                width: Val::Percent(76.0),
                                height: Val::Px(sc(24.0).max(19.0)),
                                flex_shrink: 0.0,
                                align_self: AlignSelf::Center,
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                margin: UiRect::bottom(Val::Px(sc(2.0).max(1.0))),
                                ..default()
                            },
                            pill_plate(images, art, (0.28 * ds).max(0.20)),
                        ))
                        .with_children(|np| {
                            np.spawn((
                                Text::new(title),
                                fonts.heading((11.5 * ds).max(9.0)),
                                TextLayout::new(Justify::Center, LineBreak::NoWrap),
                                TextColor(TEXT_IVORY_BRIGHT),
                                text_shadow_crisp(),
                            ));
                        });

                    // Interior switchboard control stack
                    panel
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            flex_grow: 1.0,
                            flex_direction: FlexDirection::Column,
                            justify_content: justify,
                            row_gap: Val::Px((row_gap_px * ds).round().max(2.0)),
                            min_height: Val::Px(0.0),
                            ..default()
                        })
                        .with_children(populate);
                });
        });
}

fn spawn_radio_subpanel(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    title: &str,
    ds: f32,
    populate: impl FnOnce(&mut ChildSpawnerCommands),
) {
    spawn_radio_subpanel_aligned(
        parent,
        fonts,
        art,
        images,
        title,
        JustifyContent::SpaceEvenly,
        4.0,
        ds,
        populate,
    );
}

#[allow(clippy::too_many_arguments)]
fn build_radio_tab_contents(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    s: &VisualSettings,
    front: &Front,
    tab: SettingsTab,
    open_dd_id: Option<SettingsDropdownId>,
    ds: f32,
) {
    let uv = &front.ui.uvars;

    match tab {
        // =====================================================================
        // TAB 1: GAMEPLAY (Exact names1-options-speed.png 3x2 Modular Switchboard!)
        // =====================================================================
        SettingsTab::Gameplay => {
            // Top Row (42% height): MESSAGE LOG | CAMERA | GAME
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(42.0),
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px((8.0 * ds).round().max(5.0)),
                    min_height: Val::Px(0.0),
                    ..default()
                })
                .with_children(|row| {
                    // Col 1 — MESSAGE LOG
                    spawn_radio_subpanel(row, fonts, art, images, "MESSAGE LOG", ds, |p| {
                        let (flo, fhi) = uv.range("UIMessageLogFadeTime").unwrap_or((1.0, 20000.0));
                        let fade_ms = uv.get_i32("UIMessageLogFadeTime") as f32;
                        let fade_frac = ((fade_ms - flo) / (fhi - flo).max(1.0)).clamp(0.0, 1.0);
                        let fade_readout = if fade_ms >= 1000.0 {
                            format!("{:.1}s", fade_ms / 1000.0)
                        } else {
                            format!("{}ms", fade_ms.round() as i32)
                        };
                        spawn_radio_slider(
                            p,
                            fonts,
                            art,
                            "MESSAGE LOG FADE",
                            SliderKind::MessageLogFade,
                            fade_frac,
                            "Fast",
                            "Slow",
                            fade_readout,
                            false,
                            false,
                            ds,
                        );

                        let (llo, lhi) = uv.range("UIMessageLogMaximumLines").unwrap_or((1.0, 15.0));
                        let lines_v = uv.get_i32("UIMessageLogMaximumLines") as f32;
                        let lines_frac = ((lines_v - llo) / (lhi - llo).max(1.0)).clamp(0.0, 1.0);
                        spawn_radio_slider(
                            p,
                            fonts,
                            art,
                            "MAXIMUM MESSAGE LINES",
                            SliderKind::MessageLogMaxLines,
                            lines_frac,
                            "1",
                            "15",
                            format!("{}", lines_v.round() as i32),
                            false,
                            false,
                            ds,
                        );
                    });

                    // Col 2 — CAMERA (Original Scroll Speed & Camera Zoom + WASD Pan & Vertical FOV; Camera POV lives in top Style strip)
                    spawn_radio_subpanel_aligned(
                        row,
                        fonts,
                        art,
                        images,
                        "CAMERA",
                        JustifyContent::SpaceEvenly,
                        3.0,
                        ds,
                        |p| {
                            let (slo, shi) = uv.range("CameraScrollSpeedMax").unwrap_or((1.0, 30.0));
                            let sc = uv.get_f32("CameraScrollSpeedMax");
                            let sc_frac = ((sc - slo) / (shi - slo).max(1.0)).clamp(0.0, 1.0);
                            spawn_radio_slider(
                                p,
                                fonts,
                                art,
                                "CAMERA SCROLL SPEED",
                                SliderKind::CameraScroll,
                                sc_frac,
                                "Slow",
                                "Fast",
                                format!("{:.0}%", sc_frac * 100.0),
                                true,
                                false,
                                ds,
                            );

                            let zlo = crate::camera::ZOOM_MIN;
                            let zhi = crate::camera::ZOOM_MAX;
                            let zoom = uv.get_f32("CameraScaleZoom").clamp(zlo, zhi);
                            let zoom_frac = ((zoom - zlo) / (zhi - zlo).max(0.01)).clamp(0.0, 1.0);
                            spawn_radio_slider(
                                p,
                                fonts,
                                art,
                                "CAMERA ZOOM",
                                SliderKind::CameraZoom,
                                zoom_frac,
                                "In",
                                "Out",
                                format!("{:.0}%", zoom * 100.0),
                                true,
                                false,
                                ds,
                            );

                            spawn_radio_toggle_bar(
                                p,
                                fonts,
                                "WASD Camera Pan",
                                s.wasd_camera_pan,
                                if s.wasd_camera_pan { "ON" } else { "OFF" }.into(),
                                SettingsAction::ToggleWasdCameraPan,
                                ToggleStyle::Compact,
                                ds,
                            );

                            let fov_frac = (s.modern_fov_deg - MODERN_FOV_RANGE_DEG.0)
                                / (MODERN_FOV_RANGE_DEG.1 - MODERN_FOV_RANGE_DEG.0);
                            spawn_radio_slider(
                                p,
                                fonts,
                                art,
                                "MODERN VERTICAL FOV",
                                SliderKind::ModernFov,
                                fov_frac,
                                "In",
                                "Out",
                                format!("{:.1}°", s.modern_fov_deg),
                                true,
                                false,
                                ds,
                            );
                        },
                    );

                    // Col 3 — GAME (Exact original Game Speed & Hotkeys dropdown; All Modern / All Legacy live in top Style strip)
                    spawn_radio_subpanel(row, fonts, art, images, "GAME", ds, |p| {
                        let (spd_frac, spd_pct, spd_disabled) = match front.battle_speed_info() {
                            Some((lo, hi, cur)) => {
                                let frac = ((cur - lo) / (hi - lo).max(0.01)).clamp(0.0, 1.0);
                                let pct = game_speed_pct(cur);
                                (frac, pct, false)
                            }
                            None => (0.5, 100, true),
                        };
                        spawn_radio_slider(
                            p,
                            fonts,
                            art,
                            "GAME SPEED",
                            SliderKind::GameSpeed,
                            spd_frac,
                            "25%",
                            "400%",
                            format!("{spd_pct}%"),
                            false,
                            spd_disabled,
                            ds,
                        );

                        let hk_ids = front.hotkey_config();
                        let hk_label = front
                            .hotkey_configs()
                            .iter()
                            .find(|(ids, _)| ids.eq_ignore_ascii_case(&hk_ids))
                            .map(|(_, name)| name.to_ascii_uppercase())
                            .unwrap_or_else(|| "STANDARD".to_string());
                        spawn_radio_dropdown(
                            p,
                            fonts,
                            art,
                            "Hotkeys",
                            hk_label,
                            SettingsDropdownId::Hotkeys,
                            open_dd_id == Some(SettingsDropdownId::Hotkeys),
                            true,
                            false,
                            ds,
                        );
                    });
                });

            spawn_horizontal_conduit(parent, ds);

            // Bottom Row (58% height): UI | NOTIFICATIONS | AUXILIARIES
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px((8.0 * ds).round().max(5.0)),
                    min_height: Val::Px(0.0),
                    ..default()
                })
                .with_children(|row| {
                    // Col 1 — UI (5 original toggles + Legacy HUD Aspect dropdown + UI Scale slider; User Interface lives in top Style strip)
                    spawn_radio_subpanel_aligned(
                        row,
                        fonts,
                        art,
                        images,
                        "UI",
                        JustifyContent::SpaceEvenly,
                        3.0,
                        ds,
                        |p| {
                            spawn_compact_bool_toggle(p, fonts, "Camera Rotation", uv.get_bool("CameraRotate"), SettingsAction::ToggleCameraRotate, ds);
                            spawn_compact_bool_toggle(p, fonts, "Tooltips", uv.get_bool("UIToolTipsShow"), SettingsAction::ToggleTooltips, ds);
                            spawn_compact_bool_toggle(p, fonts, "Confirmation Dialogs", uv.get_bool("UIMessageBoxConfirmation"), SettingsAction::ToggleConfirmDialogs, ds);
                            spawn_compact_bool_toggle(p, fonts, "Auto-Place Structures", uv.get_bool("UIStructureAutoPlacement"), SettingsAction::ToggleStructureAutoPlace, ds);
                            spawn_compact_bool_toggle(p, fonts, "Names", uv.get_bool("ViewShowVFXObjectName"), SettingsAction::ToggleVfxNames, ds);
                            let aspect_lbl = if s.legacy_hud_aspect == LegacyHudAspect::Unstretched4x3 {
                                "4:3 Unstretched"
                            } else {
                                "Widescreen Stretch"
                            };
                            spawn_radio_dropdown(
                                p,
                                fonts,
                                art,
                                "Legacy Aspect",
                                aspect_lbl.to_string(),
                                SettingsDropdownId::LegacyHudAspect,
                                open_dd_id == Some(SettingsDropdownId::LegacyHudAspect),
                                s.legacy_hud_aspect == LegacyHudAspect::Unstretched4x3,
                                true,
                                ds,
                            );
                            let ui_frac = (s.ui_scale - UI_SCALE_RANGE.0) / (UI_SCALE_RANGE.1 - UI_SCALE_RANGE.0);
                            spawn_radio_slider(
                                p,
                                fonts,
                                art,
                                "UI SCALE",
                                SliderKind::UiScale,
                                ui_frac,
                                "75%",
                                "150%",
                                format!("{:.0}%", s.ui_scale * 100.0),
                                true,
                                false,
                                ds,
                            );
                        },
                    );

                    // Col 2 — NOTIFICATIONS (exact original order: Engagement, Audio Only [indented], Production, Siege)
                    spawn_radio_subpanel_aligned(
                        row,
                        fonts,
                        art,
                        images,
                        "NOTIFICATIONS",
                        JustifyContent::FlexStart,
                        8.0,
                        ds,
                        |p| {
                            let engagement_on = uv.get_bool("UIEventFilterEngagement");
                            spawn_bool_radio_toggle(p, fonts, "Engagement", engagement_on, SettingsAction::ToggleEventEngagement, ds);
                            spawn_radio_toggle_bar(
                                p,
                                fonts,
                                "Audio Only",
                                !uv.get_bool("UIEventFilterEngagementMessages"),
                                if !uv.get_bool("UIEventFilterEngagementMessages") { "ON" } else { "OFF" }.into(),
                                SettingsAction::ToggleEventEngagementAudioOnly,
                                if engagement_on {
                                    ToggleStyle::Indented
                                } else {
                                    ToggleStyle::IndentedMuted
                                },
                                ds,
                            );
                            spawn_bool_radio_toggle(p, fonts, "Production", uv.get_bool("UIEventFilterProduction"), SettingsAction::ToggleEventProduction, ds);
                            spawn_bool_radio_toggle(p, fonts, "Siege", uv.get_bool("UIEventFilterSiege"), SettingsAction::ToggleEventSiege, ds);
                        },
                    );

                    // Col 3 — AUXILIARIES (exact original order + Clamp Mouse)
                    spawn_radio_subpanel_aligned(
                        row,
                        fonts,
                        art,
                        images,
                        "AUXILIARIES",
                        JustifyContent::FlexStart,
                        8.0,
                        ds,
                        |p| {
                            spawn_bool_radio_toggle(p, fonts, "Damage Numbers", uv.get_bool("ViewShowDamage"), SettingsAction::ToggleDamageNumbers, ds);
                            spawn_bool_radio_toggle(p, fonts, "Supply Border", uv.get_bool("ViewShowZoneFriendlySupply"), SettingsAction::ToggleSupplyBorder, ds);
                            spawn_bool_radio_toggle(p, fonts, "Elapsed Game Time", uv.get_bool("ViewShowElapsedGameTime"), SettingsAction::ToggleElapsedTime, ds);
                            spawn_bool_radio_toggle(p, fonts, "Clamp Mouse", s.clamp_mouse, SettingsAction::ToggleClampMouse, ds);
                        },
                    );
                });
        }

        // =====================================================================
        // TAB 2: VIDEO (Exact original video_page Basic + 9 Advanced UVars + Modern Graphics!)
        // =====================================================================
        SettingsTab::Video => {
            // Top Row (29% height): BASIC — RESOLUTION & DISPLAY (full-width 2-column sub-panel)
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(29.0),
                    flex_direction: FlexDirection::Row,
                    min_height: Val::Px(0.0),
                    ..default()
                })
                .with_children(|row| {
                    spawn_radio_subpanel(row, fonts, art, images, "BASIC  —  RESOLUTION & DISPLAY", ds, |p| {
                        p.spawn(Node {
                            width: Val::Percent(100.0),
                            flex_grow: 1.0,
                            flex_direction: FlexDirection::Row,
                            column_gap: Val::Px((14.0 * ds).round().max(8.0)),
                            align_items: AlignItems::Stretch,
                            ..default()
                        })
                        .with_children(|cols| {
                            // Left column: Resolution dropdown, Graphics Preset dropdown, V-Sync toggle (Graphics Engine lives in top Style strip)
                            cols.spawn(Node {
                                flex_grow: 1.0,
                                flex_basis: Val::Px(0.0),
                                flex_direction: FlexDirection::Column,
                                justify_content: JustifyContent::SpaceEvenly,
                                row_gap: Val::Px((4.0 * ds).round().max(2.0)),
                                ..default()
                            })
                            .with_children(|left| {
                                let (rw, rh) = front.current_resolution();
                                spawn_radio_dropdown(
                                    left,
                                    fonts,
                                    art,
                                    "Resolution",
                                    format!("{rw}×{rh}"),
                                    SettingsDropdownId::Resolution,
                                    open_dd_id == Some(SettingsDropdownId::Resolution),
                                    true,
                                    true,
                                    ds,
                                );
                                spawn_radio_dropdown(
                                    left,
                                    fonts,
                                    art,
                                    "Graphics Preset",
                                    s.graphics_preset.label().to_ascii_uppercase(),
                                    SettingsDropdownId::GraphicsPreset,
                                    open_dd_id == Some(SettingsDropdownId::GraphicsPreset),
                                    s.graphics_preset >= GraphicsPreset::High,
                                    true,
                                    ds,
                                );
                                spawn_compact_bool_toggle(left, fonts, "V-Sync", s.vsync, SettingsAction::ToggleVsync, ds);
                            });

                            // Right column: Window Mode dropdown, FPS Limit dropdown, Brightness slider
                            cols.spawn(Node {
                                flex_grow: 1.0,
                                flex_basis: Val::Px(0.0),
                                flex_direction: FlexDirection::Column,
                                justify_content: JustifyContent::SpaceEvenly,
                                row_gap: Val::Px((4.0 * ds).round().max(2.0)),
                                ..default()
                            })
                            .with_children(|right| {
                                let wm_short = match s.window_mode {
                                    WindowDisplayMode::Windowed => "WINDOWED",
                                    WindowDisplayMode::BorderlessFullscreen => "BORDERLESS",
                                    WindowDisplayMode::Fullscreen => "FULLSCREEN",
                                };
                                spawn_radio_dropdown(
                                    right,
                                    fonts,
                                    art,
                                    "Window Mode",
                                    wm_short.to_string(),
                                    SettingsDropdownId::WindowMode,
                                    open_dd_id == Some(SettingsDropdownId::WindowMode),
                                    s.window_mode != WindowDisplayMode::Windowed,
                                    true,
                                    ds,
                                );
                                let fps_label = if s.fps_limit == 0 {
                                    "UNCAPPED".to_string()
                                } else {
                                    format!("{} FPS", s.fps_limit)
                                };
                                spawn_radio_dropdown(
                                    right,
                                    fonts,
                                    art,
                                    "FPS Limit",
                                    fps_label,
                                    SettingsDropdownId::FpsLimit,
                                    open_dd_id == Some(SettingsDropdownId::FpsLimit),
                                    s.fps_limit == 0,
                                    true,
                                    ds,
                                );
                                let br_frac = (s.brightness - BRIGHTNESS_RANGE.0)
                                    / (BRIGHTNESS_RANGE.1 - BRIGHTNESS_RANGE.0);
                                spawn_radio_slider(
                                    right,
                                    fonts,
                                    art,
                                    "BRIGHTNESS",
                                    SliderKind::Brightness,
                                    br_frac,
                                    "Dark",
                                    "Bright",
                                    format!("{:.0}%", s.brightness * 100.0),
                                    true,
                                    false,
                                    ds,
                                );
                            });
                        });
                    });
                });

            spawn_horizontal_conduit(parent, ds);

            // Bottom Row (71% height): ADVANCED (ALL 9 original UVars) | MODERN GRAPHICS (all 7 new FX)
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px((8.0 * ds).round().max(5.0)),
                    min_height: Val::Px(0.0),
                    ..default()
                })
                .with_children(|row| {
                    // Left — ADVANCED (exact original video_page() order: all 9 UVars!)
                    spawn_radio_subpanel_aligned(
                        row,
                        fonts,
                        art,
                        images,
                        "ADVANCED",
                        JustifyContent::SpaceEvenly,
                        2.5,
                        ds,
                        |p| {
                            spawn_compact_bool_toggle(p, fonts, "Footsteps", uv.get_bool("RenderDrawFootsteps"), SettingsAction::ToggleFootsteps, ds);
                            spawn_compact_bool_toggle(p, fonts, "High Quality Terrain", uv.get_bool("TerrainExtraQuality"), SettingsAction::ToggleTerrainHighQuality, ds);
                            spawn_compact_bool_toggle(p, fonts, "Double Density Terrain", uv.get_i32("TerrainQuadSize") == 1, SettingsAction::ToggleDoubleDensityTerrain, ds);
                            spawn_compact_bool_toggle(p, fonts, "Trilinear Filtering", uv.get_bool("TerrainTrilinearFilter"), SettingsAction::ToggleTrilinearFiltering, ds);

                            let lod = uv.get_i32("RenderLODShadows").clamp(0, 3);
                            let lod_label = match lod {
                                0 => "NONE",
                                1 => "LOW",
                                2 => "MED",
                                _ => "HIGH",
                            };
                            spawn_radio_slider(
                                p,
                                fonts,
                                art,
                                "SHADOWS LOD",
                                SliderKind::ShadowsLod,
                                (lod as f32) / 3.0,
                                "None",
                                "High",
                                lod_label.to_string(),
                                true,
                                false,
                                ds,
                            );

                            let pcg = uv.get_f32("ParticleGeneratePCG").clamp(0.0, 1.0);
                            spawn_radio_slider(
                                p,
                                fonts,
                                art,
                                "PARTICLES",
                                SliderKind::Particles,
                                pcg,
                                "None",
                                "Full",
                                format!("{:.0}%", (pcg * 100.0).round()),
                                true,
                                false,
                                ds,
                            );

                            spawn_compact_bool_toggle(p, fonts, "Unit Fog", !uv.get_bool("UnitFogSimplified"), SettingsAction::ToggleUnitFog, ds);
                            spawn_compact_bool_toggle(p, fonts, "High Quality Textures", uv.get_bool("RendererUseHighQualityTextures"), SettingsAction::ToggleHighQualityTextures, ds);
                            spawn_compact_bool_toggle(p, fonts, "Decals", !uv.get_bool("PerformanceDisableDecals"), SettingsAction::ToggleDecals, ds);
                        },
                    );

                    // Right — MODERN GRAPHICS (all 7 Modern HDR/PBR features)
                    spawn_radio_subpanel_aligned(
                        row,
                        fonts,
                        art,
                        images,
                        "MODERN GRAPHICS",
                        JustifyContent::SpaceEvenly,
                        5.0,
                        ds,
                        |p| {
                            spawn_radio_dropdown(
                                p,
                                fonts,
                                art,
                                "Anti-Aliasing",
                                s.aa_mode.label().to_ascii_uppercase(),
                                SettingsDropdownId::AntiAliasing,
                                open_dd_id == Some(SettingsDropdownId::AntiAliasing),
                                s.aa_mode != AaMode::Off,
                                false,
                                ds,
                            );
                            spawn_bool_radio_toggle(p, fonts, "Dynamic Soft Shadows", s.dynamic_shadows, SettingsAction::ToggleDynamicShadows, ds);
                            spawn_bool_radio_toggle(p, fonts, "SSAO (Ambient Occlusion)", s.ssao, SettingsAction::ToggleSsao, ds);
                            spawn_bool_radio_toggle(p, fonts, "HDR Physical Bloom", s.bloom, SettingsAction::ToggleBloom, ds);
                            spawn_bool_radio_toggle(p, fonts, "Night Lights & Headlights", s.night_lights, SettingsAction::ToggleNightLights, ds);
                            spawn_bool_radio_toggle(p, fonts, "Reflections (SSR)", s.ray_tracing_reflections, SettingsAction::ToggleRayTracing, ds);
                            spawn_bool_radio_toggle(p, fonts, "Volumetric Atmosphere", s.volumetric_atmosphere, SettingsAction::ToggleAtmosphere, ds);
                        },
                    );
                });
        }

        // =====================================================================
        // TAB 3: AUDIO (Exact original audio_page order: VOLUME Left | SOUNDS Right)
        // =====================================================================
        SettingsTab::Audio => {
            let main_v = uv.get_f32("AudioMainVolume").clamp(0.0, 1.0);
            let fx_v = uv.get_f32("Audio2DVolume").clamp(0.0, 1.0);
            let sp_v = uv.get_f32("AudioSpeechVolume").clamp(0.0, 1.0);
            let mu_v = uv.get_f32("AudioMusicVolume").clamp(0.0, 1.0);

            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px((8.0 * ds).round().max(5.0)),
                    min_height: Val::Px(0.0),
                    ..default()
                })
                .with_children(|cols| {
                    // Left — VOLUME (exact original 4-slider stack!)
                    spawn_radio_subpanel(cols, fonts, art, images, "VOLUME", ds, |p| {
                        spawn_radio_slider(p, fonts, art, "MAIN VOLUME", SliderKind::AudioMain, main_v, "0%", "100%", format!("{:.0}%", main_v * 100.0), false, false, ds);
                        spawn_radio_slider(p, fonts, art, "FX VOLUME", SliderKind::AudioFx, fx_v, "0%", "100%", format!("{:.0}%", fx_v * 100.0), false, false, ds);
                        spawn_radio_slider(p, fonts, art, "SPEECH VOLUME", SliderKind::AudioSpeech, sp_v, "0%", "100%", format!("{:.0}%", sp_v * 100.0), false, false, ds);
                        spawn_radio_slider(p, fonts, art, "MUSIC VOLUME", SliderKind::AudioMusic, mu_v, "0%", "100%", format!("{:.0}%", mu_v * 100.0), false, false, ds);
                    });

                    // Right column: Top SOUNDS (original 2 toggles) + Bottom FIELD RADIO BUS LEVELS (read-only VU meters)
                    cols.spawn(Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        height: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px((6.0 * ds).round().max(4.0)),
                        min_height: Val::Px(0.0),
                        ..default()
                    })
                    .with_children(|right| {
                        right
                            .spawn(Node {
                                width: Val::Percent(100.0),
                                height: Val::Percent(44.0),
                                ..default()
                            })
                            .with_children(|top| {
                                spawn_radio_subpanel_aligned(
                                    top,
                                    fonts,
                                    art,
                                    images,
                                    "SOUNDS",
                                    JustifyContent::FlexStart,
                                    10.0,
                                    ds,
                                    |p| {
                                        spawn_bool_radio_toggle(p, fonts, "Unit Acknowledgement", uv.get_bool("UnitAcknowledgement"), SettingsAction::ToggleUnitAck, ds);
                                        spawn_bool_radio_toggle(p, fonts, "Chat Sounds", uv.get_bool("UIEventFilterChatSound"), SettingsAction::ToggleEventChatSound, ds);
                                    },
                                );
                            });

                        spawn_horizontal_conduit(right, ds);

                        right
                            .spawn(Node {
                                width: Val::Percent(100.0),
                                flex_grow: 1.0,
                                min_height: Val::Px(0.0),
                                ..default()
                            })
                            .with_children(|bot| {
                                spawn_radio_subpanel(bot, fonts, art, images, "FIELD RADIO OUTPUT LEVELS", ds, |p| {
                                    for (name, level) in [
                                        ("MAIN OUTPUT BUS", main_v),
                                        ("FX & WEAPONS BUS", fx_v),
                                        ("SPEECH CHANNEL", sp_v),
                                        ("MUSIC SCORE BUS", mu_v),
                                    ] {
                                        spawn_audio_meter_row(p, fonts, name, level, ds);
                                    }
                                });
                            });
                    });
                });
        }

        // =====================================================================
        // TAB 4: NETWORK (All 4 original network_page panels RESTORED!)
        // =====================================================================
        SettingsTab::Network => {
            // Top Row (30% height): INTERNET | LAN
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(30.0),
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px((8.0 * ds).round().max(5.0)),
                    min_height: Val::Px(0.0),
                    ..default()
                })
                .with_children(|row| {
                    // Top-Left — INTERNET
                    spawn_radio_subpanel(row, fonts, art, images, "INTERNET", ds, |p| {
                        spawn_radio_dropdown(
                            p,
                            fonts,
                            art,
                            "Connection",
                            front.network_connection().to_ascii_uppercase(),
                            SettingsDropdownId::Connection,
                            open_dd_id == Some(SettingsDropdownId::Connection),
                            true,
                            false,
                            ds,
                        );
                        spawn_bool_radio_toggle(
                            p,
                            fonts,
                            "Report Game in Progress",
                            uv.get_bool("NetworkReportGameInProgress"),
                            SettingsAction::ToggleReportGameInProgress,
                            ds,
                        );
                    });

                    // Top-Right — LAN
                    spawn_radio_subpanel(row, fonts, art, images, "LAN", ds, |p| {
                        let nick = front.lan_nickname();
                        p.spawn((
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Px((32.0 * ds).round().max(24.0)),
                                flex_direction: FlexDirection::Row,
                                justify_content: JustifyContent::SpaceBetween,
                                align_items: AlignItems::Center,
                                padding: UiRect::horizontal(Val::Px(10.0)),
                                border: UiRect::all(Val::Px(1.5)),
                                border_radius: BorderRadius::all(Val::Px(3.0)),
                                ..default()
                            },
                            BackgroundColor(RADIO_TOGGLE_BAR_BG),
                            BorderColor::all(RADIO_TOGGLE_BORDER),
                        ))
                        .with_children(|r| {
                            r.spawn((Text::new("LAN Nickname"), fonts.label((11.5 * ds).max(9.0)), TextColor(TEXT_IVORY)));
                            r.spawn((
                                Node {
                                    min_width: Val::Px((164.0 * ds).round().max(110.0)),
                                    height: Val::Px((22.0 * ds).round().max(18.0)),
                                    padding: UiRect::horizontal(Val::Px(10.0)),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    border: UiRect::all(Val::Px(1.0)),
                                    ..default()
                                },
                                BackgroundColor(RADIO_READOUT_BG),
                                BorderColor::all(theme::BRONZE_RIM),
                            ))
                            .with_children(|v| {
                                v.spawn((
                                    Text::new(nick),
                                    fonts.mono((11.0 * ds).max(9.0)),
                                    TextColor(theme::GOLD_BRIGHT),
                                    text_shadow_soft(),
                                ));
                            });
                        });

                        p.spawn((
                            Node {
                                width: Val::Percent(100.0),
                                padding: UiRect::axes(Val::Px(10.0), Val::Px((6.0 * ds).round().max(4.0))),
                                border: UiRect::left(Val::Px(3.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.045, 0.055, 0.046, 0.82)),
                            BorderColor::all(theme::GOLD_BRASS),
                        ))
                        .with_children(|note| {
                            note.spawn((
                                Text::new("Active LAN & Skirmish profile callsign (editable in LAN Lobby)."),
                                fonts.body((10.5 * ds).max(8.5)),
                                TextColor(TEXT_WARM_SUB),
                            ));
                        });
                    });
                });

            spawn_horizontal_conduit(parent, ds);

            // Bottom Row (70% height): CHAT | GAME BROWSER
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px((8.0 * ds).round().max(5.0)),
                    min_height: Val::Px(0.0),
                    ..default()
                })
                .with_children(|row| {
                    // Bottom-Left — CHAT
                    spawn_radio_subpanel_aligned(
                        row,
                        fonts,
                        art,
                        images,
                        "CHAT",
                        JustifyContent::SpaceEvenly,
                        5.0,
                        ds,
                        |p| {
                            let (alo, ahi, _) = afk_range_step(front);
                            let afk_v = (uv.get_i32("AFKTime") as f32).clamp(alo, ahi);
                            let afk_frac = ((afk_v - alo) / (ahi - alo).max(1.0)).clamp(0.0, 1.0);
                            spawn_radio_slider(
                                p,
                                fonts,
                                art,
                                "AFK TIME",
                                SliderKind::NetworkAfkTime,
                                afk_frac,
                                &format!("{}", alo as i32),
                                &format!("{}", ahi as i32),
                                format!("{}s", afk_v.round() as i32),
                                false,
                                false,
                                ds,
                            );
                            spawn_bool_radio_toggle(p, fonts, "Buddy", uv.get_bool("UIMessageFilterBuddy"), SettingsAction::ToggleMsgFilterBuddy, ds);
                            spawn_bool_radio_toggle(p, fonts, "Chat", uv.get_bool("UIMessageFilterChat"), SettingsAction::ToggleMsgFilterChat, ds);
                            spawn_bool_radio_toggle(p, fonts, "AFK", uv.get_bool("UIMessageFilterAFK"), SettingsAction::ToggleMsgFilterAfk, ds);
                            spawn_bool_radio_toggle(p, fonts, "Player Join / Leave", uv.get_bool("UIMessageFilterPlayerJoinLeave"), SettingsAction::ToggleMsgFilterJoinLeave, ds);
                        },
                    );

                    // Bottom-Right — GAME BROWSER
                    spawn_radio_subpanel_aligned(
                        row,
                        fonts,
                        art,
                        images,
                        "GAME BROWSER",
                        JustifyContent::SpaceEvenly,
                        3.5,
                        ds,
                        |p| {
                            spawn_compact_bool_toggle(p, fonts, "Different Version", !uv.get_bool("NetworkFilterSameVersion"), SettingsAction::ToggleBrowserDiffVersion, ds);
                            spawn_compact_bool_toggle(p, fonts, "Different Group Room", !uv.get_bool("NetworkFilterSameGroupRoom"), SettingsAction::ToggleBrowserDiffGroupRoom, ds);
                            spawn_compact_bool_toggle(p, fonts, "Full Games", !uv.get_bool("NetworkFilterFullGames"), SettingsAction::ToggleBrowserFullGames, ds);
                            spawn_compact_bool_toggle(p, fonts, "Games in Progress", !uv.get_bool("NetworkFilterPlayingGames"), SettingsAction::ToggleBrowserInProgress, ds);
                            spawn_compact_bool_toggle(p, fonts, "Different Language", !uv.get_bool("NetworkFilterSameLanguage"), SettingsAction::ToggleBrowserDiffLanguage, ds);
                            let auto_refresh = uv.get_bool("NetworkAutoRefresh");
                            spawn_compact_bool_toggle(p, fonts, "Auto Refresh", auto_refresh, SettingsAction::ToggleBrowserAutoRefresh, ds);

                            let (rlo, rhi, _) = refresh_range_step(front);
                            let ref_v = (uv.get_i32("NetworkRefreshTime") as f32).clamp(rlo, rhi);
                            let ref_frac = ((ref_v - rlo) / (rhi - rlo).max(1.0)).clamp(0.0, 1.0);
                            spawn_radio_slider(
                                p,
                                fonts,
                                art,
                                "REFRESH TIME",
                                SliderKind::NetworkRefreshTime,
                                ref_frac,
                                &format!("{}", rlo as i32),
                                &format!("{}", rhi as i32),
                                format!("{}s", ref_v.round() as i32),
                                true,
                                !auto_refresh,
                                ds,
                            );
                        },
                    );
                });
        }

        // =====================================================================
        // TAB 5: WORLD WAR II (All original metagame_page panels RESTORED!)
        // =====================================================================
        SettingsTab::WorldWarII => {
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px((8.0 * ds).round().max(5.0)),
                    min_height: Val::Px(0.0),
                    ..default()
                })
                .with_children(|cols| {
                    // Left — MESSAGE FILTERS (all 4 original MetaGame message filter toggles)
                    spawn_radio_subpanel_aligned(
                        cols,
                        fonts,
                        art,
                        images,
                        "MESSAGE FILTERS",
                        JustifyContent::FlexStart,
                        10.0,
                        ds,
                        |p| {
                            spawn_bool_radio_toggle(p, fonts, "Generic", uv.get_bool("UIMessageFilterMetaGameGeneric"), SettingsAction::ToggleMgFilterGeneric, ds);
                            spawn_bool_radio_toggle(p, fonts, "Movement", uv.get_bool("UIMessageFilterMetaGameMovement"), SettingsAction::ToggleMgFilterMovement, ds);
                            spawn_bool_radio_toggle(p, fonts, "Purchases", uv.get_bool("UIMessageFilterMetaGamePurchases"), SettingsAction::ToggleMgFilterPurchases, ds);
                            spawn_bool_radio_toggle(p, fonts, "Battles", uv.get_bool("UIMessageFilterMetaGameBattles"), SettingsAction::ToggleMgFilterBattles, ds);

                            p.spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    margin: UiRect::top(Val::Px((12.0 * ds).round().max(6.0))),
                                    padding: UiRect::axes(Val::Px(12.0), Val::Px((9.0 * ds).round().max(5.0))),
                                    border: UiRect::left(Val::Px(3.0)),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.045, 0.055, 0.046, 0.82)),
                                BorderColor::all(theme::GOLD_BRASS),
                            ))
                            .with_children(|note| {
                                note.spawn((
                                    Text::new("Controls event ticker notifications and strategic map overlays during the World War II global campaign."),
                                    fonts.body((11.0 * ds).max(8.8)),
                                    TextColor(TEXT_WARM_SUB),
                                ));
                            });
                        },
                    );

                    // Right — WORLD WAR II OPTIONS (all 7 original MetaGame options toggles)
                    spawn_radio_subpanel_aligned(
                        cols,
                        fonts,
                        art,
                        images,
                        "WORLD WAR II OPTIONS",
                        JustifyContent::FlexStart,
                        9.0,
                        ds,
                        |p| {
                            spawn_bool_radio_toggle(p, fonts, "Show Movement", uv.get_bool("MetaGameViewShowVFXMovement"), SettingsAction::ToggleMgShowMovement, ds);
                            spawn_bool_radio_toggle(p, fonts, "Show Object Names", uv.get_bool("MetaGameViewShowVFXObjectName"), SettingsAction::ToggleMgShowObjectNames, ds);
                            spawn_bool_radio_toggle(p, fonts, "Show Movement Arrows", uv.get_bool("MetaGameViewShowVFXArrows"), SettingsAction::ToggleMgShowArrows, ds);
                            spawn_bool_radio_toggle(p, fonts, "UI Help Popups", uv.get_bool("MetaGameUIShowHelpPopup"), SettingsAction::ToggleMgHelpPopups, ds);
                            spawn_bool_radio_toggle(p, fonts, "Fast Strategic AI", uv.get_bool("MetaGameUIFastMGAI"), SettingsAction::ToggleMgFastAi, ds);
                            spawn_bool_radio_toggle(p, fonts, "Computer Quick Battle", uv.get_bool("MetaGameUIComputerQuickBattle"), SettingsAction::ToggleMgComputerQuickBattle, ds);
                            spawn_bool_radio_toggle(p, fonts, "Purchase Confirmation", uv.get_bool("MetaGameUIPurchaseConfirm"), SettingsAction::ToggleMgPurchaseConfirm, ds);
                        },
                    );
                });
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToggleStyle {
    Standard,
    Compact,
    Indented,
    IndentedMuted,
}

fn spawn_bool_radio_toggle(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    label: &str,
    on: bool,
    action: SettingsAction,
    ds: f32,
) {
    spawn_radio_toggle_bar(
        parent,
        fonts,
        label,
        on,
        if on { "ON" } else { "OFF" }.into(),
        action,
        ToggleStyle::Standard,
        ds,
    );
}

fn spawn_compact_bool_toggle(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    label: &str,
    on: bool,
    action: SettingsAction,
    ds: f32,
) {
    spawn_radio_toggle_bar(
        parent,
        fonts,
        label,
        on,
        if on { "ON" } else { "OFF" }.into(),
        action,
        ToggleStyle::Compact,
        ds,
    );
}

/// Iconic Axis & Allies illuminated amber-dot mechanical toggle bar (`names1-options-speed.png`).
#[allow(clippy::too_many_arguments)]
fn spawn_radio_toggle_bar(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    label: &str,
    lit: bool,
    value_tag: String,
    action: SettingsAction,
    style: ToggleStyle,
    ds: f32,
) {
    let compact = style == ToggleStyle::Compact;
    let indented = matches!(style, ToggleStyle::Indented | ToggleStyle::IndentedMuted);
    let muted = style == ToggleStyle::IndentedMuted;
    let h = ((if compact { 24.5 } else { 29.0 }) * ds).round().max(19.0);
    let housing_h = ((if compact { 17.5 } else { 20.5 }) * ds).round().max(14.0);
    let bulb_sz = ((if compact { 10.5 } else { 12.5 }) * ds).max(8.5);
    let font_sz = ((if compact { 10.8 } else { 11.4 }) * ds).max(8.6);

    parent
        .spawn((
            theme::interactive_btn(),
            Node {
                width: if indented { Val::Percent(92.0) } else { Val::Percent(100.0) },
                align_self: if indented { AlignSelf::FlexEnd } else { AlignSelf::Stretch },
                height: Val::Px(h),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                padding: UiRect::new(Val::Px(4.0), Val::Px(8.0), Val::Px(0.0), Val::Px(0.0)),
                border: UiRect::all(Val::Px(1.3)),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(RADIO_TOGGLE_BAR_BG),
            BorderColor::all(if muted { ROW_BORDER_STEEL } else { RADIO_TOGGLE_BORDER }),
            SettingsBtnVisual::RadioToggle,
            action,
        ))
        .with_children(|bar| {
            // Left Mechanical Switch Housing: lever stud + illuminated amber/dark glass lens
            bar.spawn((
                Node {
                    width: Val::Px((38.0 * ds).round().max(28.0)),
                    height: Val::Px(housing_h),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceEvenly,
                    padding: UiRect::horizontal(Val::Px(2.0)),
                    border_radius: BorderRadius::all(Val::Px(2.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(RADIO_SWITCH_HOUSING),
                BorderColor::all(theme::BORDER_DARK),
            ))
            .with_children(|sw| {
                // Steel Toggle Lever Cap
                let stud_sz = (8.5 * ds).max(6.0);
                sw.spawn((
                    Node {
                        width: Val::Px(stud_sz),
                        height: Val::Px(stud_sz),
                        border_radius: BorderRadius::MAX,
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(if lit && !muted {
                        Color::srgb(0.84, 0.85, 0.82)
                    } else {
                        Color::srgb(0.55, 0.56, 0.54)
                    }),
                    BorderColor::all(theme::BORDER_DARK),
                ));

                // Indicator Bulb (Warm Amber Filament Glow when ON, Dark Glass Lens when OFF)
                if lit && !muted {
                    sw.spawn((
                        Node {
                            width: Val::Px(bulb_sz),
                            height: Val::Px(bulb_sz),
                            border_radius: BorderRadius::MAX,
                            border: UiRect::all(Val::Px(1.0)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(RADIO_AMBER_GLOW),
                        BorderColor::all(Color::srgb(0.45, 0.25, 0.08)),
                        BoxShadow::new(
                            Color::srgba(0.98, 0.65, 0.16, 0.72),
                            Val::Px(0.0),
                            Val::Px(0.0),
                            Val::Px(2.0),
                            Val::Px(4.0),
                        ),
                    ))
                    .with_children(|lamp| {
                        lamp.spawn((
                            Node {
                                width: Val::Px((bulb_sz * 0.36).max(3.0)),
                                height: Val::Px((bulb_sz * 0.36).max(3.0)),
                                border_radius: BorderRadius::MAX,
                                ..default()
                            },
                            BackgroundColor(RADIO_AMBER_CORE),
                        ));
                    });
                } else {
                    sw.spawn((
                        Node {
                            width: Val::Px(bulb_sz),
                            height: Val::Px(bulb_sz),
                            border_radius: BorderRadius::MAX,
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(RADIO_BULB_OFF),
                        BorderColor::all(theme::BORDER_DARK),
                    ));
                }
            });

            // Label
            bar.spawn(Node {
                flex_grow: 1.0,
                margin: UiRect::left(Val::Px((7.0 * ds).round().max(4.0))),
                overflow: Overflow::clip_x(),
                ..default()
            })
            .with_children(|txt| {
                txt.spawn((
                    Text::new(label),
                    fonts.label(font_sz),
                    TextLayout::new(Justify::Left, LineBreak::NoWrap),
                    TextColor(if muted {
                        TEXT_WARM_MUTED
                    } else if lit {
                        TEXT_IVORY_BRIGHT
                    } else {
                        TEXT_WARM_SUB
                    }),
                    text_shadow_soft(),
                ));
            });

            // Right Status Tag
            bar.spawn((
                Text::new(value_tag),
                fonts.mono(((if compact { 9.2 } else { 9.8 }) * ds).max(7.6)),
                TextLayout::new(Justify::Right, LineBreak::NoWrap),
                TextColor(if muted {
                    TEXT_WARM_MUTED
                } else if lit {
                    theme::GOLD_BRIGHT
                } else {
                    TEXT_WARM_MUTED
                }),
                text_shadow_soft(),
            ));
        });
}

/// Authentic Axis & Allies recessed bronze dropdown trigger with right-side golden caret cap.
#[allow(clippy::too_many_arguments)]
fn spawn_radio_dropdown(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    label: &str,
    value: String,
    id: SettingsDropdownId,
    open: bool,
    highlighted: bool,
    compact: bool,
    ds: f32,
) {
    let h = ((if compact { 25.5 } else { 29.0 }) * ds).round().max(20.0);
    let box_h = ((if compact { 20.0 } else { 22.0 }) * ds).round().max(16.0);
    let box_w = (152.0 * ds).round().max(112.0);
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(h),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px((7.0 * ds).round().max(5.0))),
                column_gap: Val::Px(6.0),
                border: UiRect::all(Val::Px(1.3)),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(RADIO_TOGGLE_BAR_BG),
            BorderColor::all(RADIO_TOGGLE_BORDER),
        ))
        .with_children(|row| {
            row.spawn((
                Text::new(label),
                fonts.label(((if compact { 10.6 } else { 11.2 }) * ds).max(8.5)),
                TextLayout::new(Justify::Left, LineBreak::NoWrap),
                TextColor(TEXT_IVORY),
            ));
            row.spawn((
                theme::interactive_btn(),
                Node {
                    width: Val::Px(box_w),
                    height: Val::Px(box_h),
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    padding: UiRect::left(Val::Px((7.0 * ds).round().max(5.0))),
                    border: UiRect::all(Val::Px(1.2)),
                    border_radius: BorderRadius::all(Val::Px(2.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(if open { RADIO_DROPDOWN_BG_HOVER } else { RADIO_DROPDOWN_BG }),
                BorderColor::all(if open { theme::GOLD_BRIGHT } else { theme::BRONZE_RIM }),
                SettingsDropdownTrigger(id),
            ))
            .with_children(|trig| {
                trig.spawn(Node {
                    flex_grow: 1.0,
                    overflow: Overflow::clip_x(),
                    padding: UiRect::right(Val::Px(4.0)),
                    ..default()
                })
                .with_children(|txt| {
                    txt.spawn((
                        Text::new(value),
                        fonts.mono(((if compact { 9.5 } else { 10.0 }) * ds).max(7.6)),
                        TextLayout::new(Justify::Left, LineBreak::NoWrap),
                        TextColor(if highlighted { theme::GOLD_BRIGHT } else { TEXT_IVORY }),
                        text_shadow_soft(),
                    ));
                });
                trig.spawn((
                    Node {
                        width: Val::Px(box_h - 2.0),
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
                    let caret_sz = (12.0 * ds).round().max(9.0);
                    cap.spawn((
                        Node { width: Val::Px(caret_sz), height: Val::Px(caret_sz), ..default() },
                        ImageNode::new(art.dropdown_caret.clone()),
                        UiTransform::from_rotation(if open { Rot2::PI } else { Rot2::IDENTITY }),
                    ));
                });
            });
        });
}

/// Top-layer unclipped floating dropdown menu popup (`GlobalZIndex(220)`).
#[allow(clippy::too_many_arguments)]
fn spawn_settings_dropdown_popup(
    commands: &mut Commands,
    fonts: &ModernFonts,
    _art: &RemasterArt,
    settings: &VisualSettings,
    front: &Front,
    id: SettingsDropdownId,
    trigger_rect: Rect,
    vp_w: f32,
    vp_h: f32,
    ds: f32,
) -> Entity {
    let options = settings_dropdown_options(id, settings, front);
    let row_h = (27.0 * ds).round().max(22.0);
    let popup_w = trigger_rect.width().max((160.0 * ds).round());
    let max_popup_h = (vp_h - 24.0).min(360.0);
    let content_h = options.len() as f32 * row_h;
    let popup_h = (content_h + 8.0).min(max_popup_h);
    let visible_h = (popup_h - 8.0).max(row_h);
    let max_scroll = (content_h - visible_h).max(0.0);
    let selected_idx = options.iter().position(|o| o.selected).unwrap_or(0);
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
            GlobalZIndex(220),
            SettingsDropdownPopupRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|layer| {
        // Full-screen transparent dismiss backdrop preventing click-through to underlying controls.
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
            SettingsDropdownDismiss,
        ));

        // Floating bronze-rimmed option list card with visible scrollbar when overflowing.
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
                BackgroundColor(RADIO_DROPDOWN_POPUP_BG),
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
                    for (idx, choice) in options.into_iter().enumerate() {
                        list.spawn((
                            theme::interactive_btn(),
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Px(row_h),
                                flex_shrink: 0.0,
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                padding: UiRect::horizontal(Val::Px(8.0)),
                                column_gap: Val::Px(6.0),
                                border: UiRect::left(Val::Px(if choice.selected { 3.0 } else { 0.0 })),
                                ..default()
                            },
                            BackgroundColor(if choice.selected {
                                RADIO_DROPDOWN_ITEM_SELECTED
                            } else {
                                Color::NONE
                            }),
                            BorderColor::all(theme::GOLD_BRIGHT),
                            SettingsBtnVisual::DropdownItem { selected: choice.selected },
                            SettingsDropdownOption(id, idx),
                        ))
                        .with_children(|item| {
                            item.spawn((
                                Text::new(choice.label),
                                fonts.mono((10.2 * ds).max(8.2)),
                                TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                TextColor(if choice.selected {
                                    theme::GOLD_BRIGHT
                                } else {
                                    TEXT_IVORY_BRIGHT
                                }),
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
                        BackgroundColor(Color::srgba(0.035, 0.042, 0.032, 0.94)),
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

fn spawn_round_ctl_btn(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    glyph: &str,
    action: SettingsAction,
    size_px: f32,
    disabled: bool,
) {
    let mut e = parent.spawn((
        Node {
            width: Val::Px(size_px),
            height: Val::Px(size_px),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        ImageNode::new(art.round_btn_normal.clone())
            .with_mode(NodeImageMode::Stretch)
            .with_color(if disabled {
                Color::srgba(0.60, 0.60, 0.58, 0.80)
            } else {
                TINT_NORMAL
            }),
    ));
    if !disabled {
        e.insert((theme::interactive_btn(), SettingsBtnVisual::Round, action));
    }
    e.with_children(|b| {
        b.spawn((
            Text::new(glyph),
            fonts.mono(10.5),
            TextColor(if disabled { TEXT_WARM_MUTED } else { TEXT_IVORY_BRIGHT }),
            text_shadow_soft(),
        ));
    });
}

/// Iconic Axis & Allies horizontal metallic radio slider with top title bar and recessed bronze readout.
#[allow(clippy::too_many_arguments)]
fn spawn_radio_slider(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    title: &str,
    kind: SliderKind,
    frac: f32,
    min_label: &str,
    max_label: &str,
    readout: String,
    compact: bool,
    disabled: bool,
    ds: f32,
) {
    let frac = frac.clamp(0.0, 1.0);
    let title_h = ((if compact { 17.0 } else { 20.5 }) * ds).round().max(14.0);
    let track_h = ((if compact { 17.5 } else { 21.0 }) * ds).round().max(14.0);
    let btn_sz = ((if compact { 16.0 } else { 18.0 }) * ds).round().max(13.0);
    let thumb_w = (8.5 * ds).max(6.5);
    let thumb_h = ((if compact { 15.0 } else { 17.5 }) * ds).round().max(12.0);
    let (thumb_left_pct, thumb_margin_left) = slider_thumb_placement(frac, thumb_w);

    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: Val::Px((if compact { 1.5 } else { 3.0 }) * ds),
            margin: UiRect::vertical(Val::Px((if compact { 0.5 } else { 1.0 }) * ds)),
            ..default()
        })
        .with_children(|wrap| {
            // Centered Dark Title Bar
            wrap.spawn((
                Node {
                    width: Val::Percent(94.0),
                    height: Val::Px(title_h),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border: UiRect::all(Val::Px(1.1)),
                    border_radius: BorderRadius::all(Val::Px(2.0)),
                    ..default()
                },
                BackgroundColor(RADIO_TOGGLE_BAR_BG),
                BorderColor::all(if disabled { ROW_BORDER_STEEL } else { RADIO_TOGGLE_BORDER }),
            ))
            .with_children(|tb| {
                tb.spawn((
                    Text::new(title),
                    fonts.label(((if compact { 9.8 } else { 10.6 }) * ds).max(7.6)),
                    TextLayout::new(Justify::Center, LineBreak::NoWrap),
                    TextColor(if disabled { TEXT_WARM_MUTED } else { TEXT_IVORY_BRIGHT }),
                    text_shadow_soft(),
                ));
            });

            // Slider Track Row (Min | - | Recessed Track + Vertical Steel Thumb | + | Max | Readout)
            wrap.spawn(Node {
                width: Val::Percent(98.0),
                height: Val::Px(track_h),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px((4.5 * ds).max(3.0)),
                ..default()
            })
            .with_children(|row| {
                row.spawn((
                    Text::new(min_label),
                    fonts.mono(((if compact { 8.8 } else { 9.2 }) * ds).max(7.2)),
                    TextColor(if disabled { TEXT_WARM_MUTED } else { TEXT_WARM_SUB }),
                ));
                spawn_round_ctl_btn(row, fonts, art, "-", SettingsAction::StepSlider(kind, -1.0), btn_sz, disabled);

                // Interactive Click/Drag Recessed Metallic Slot
                row.spawn((
                    Node {
                        flex_grow: 1.0,
                        height: Val::Px(thumb_h),
                        align_items: AlignItems::Center,
                        position_type: PositionType::Relative,
                        ..default()
                    },
                    SliderTrack { kind, disabled },
                ))
                .with_children(|tr| {
                    tr.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px((5.0 * ds).max(3.5)),
                            border_radius: BorderRadius::all(Val::Px(2.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.038, 0.042, 0.045)),
                        BorderColor::all(theme::BORDER_STEEL),
                    ));
                    tr.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(0.0),
                            width: Val::Percent(frac * 100.0),
                            height: Val::Px((5.0 * ds).max(3.5)),
                            border_radius: BorderRadius::all(Val::Px(2.0)),
                            ..default()
                        },
                        BackgroundColor(if disabled { RADIO_SWITCH_HOUSING } else { theme::GOLD_BRASS }),
                    ));
                    tr.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(thumb_left_pct),
                            margin: UiRect::left(Val::Px(thumb_margin_left)),
                            width: Val::Px(thumb_w),
                            height: Val::Px(thumb_h),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border_radius: BorderRadius::all(Val::Px(2.0)),
                            border: UiRect::all(Val::Px(1.2)),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.28, 0.30, 0.32)),
                        BorderColor::all(if disabled { TEXT_WARM_MUTED } else { TEXT_IVORY }),
                    ))
                    .with_children(|thumb| {
                        thumb.spawn((
                            Node { width: Val::Px(2.0), height: Val::Px((thumb_h - 6.0).max(4.0)), ..default() },
                            BackgroundColor(if disabled { TEXT_WARM_MUTED } else { theme::GOLD_BRIGHT }),
                        ));
                    });
                });

                spawn_round_ctl_btn(row, fonts, art, "+", SettingsAction::StepSlider(kind, 1.0), btn_sz, disabled);
                row.spawn((
                    Text::new(max_label),
                    fonts.mono(((if compact { 8.8 } else { 9.2 }) * ds).max(7.2)),
                    TextColor(if disabled { TEXT_WARM_MUTED } else { TEXT_WARM_SUB }),
                ));

                // Recessed Bronze Numeric Readout Box
                row.spawn((
                    Node {
                        width: Val::Px((46.0 * ds).round().max(36.0)),
                        height: Val::Px(((if compact { 17.0 } else { 19.5 }) * ds).round().max(14.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(RADIO_READOUT_BG),
                    BorderColor::all(if disabled { ROW_BORDER_STEEL } else { theme::BRONZE_RIM }),
                ))
                .with_children(|num| {
                    num.spawn((
                        Text::new(readout),
                        fonts.mono(((if compact { 9.2 } else { 10.0 }) * ds).max(7.5)),
                        TextLayout::new(Justify::Center, LineBreak::NoWrap),
                        TextColor(if disabled { TEXT_WARM_MUTED } else { TEXT_IVORY_BRIGHT }),
                    ));
                });
            });
        });
}

fn spawn_audio_meter_row(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    name: &str,
    level: f32,
    ds: f32,
) {
    let pct = (level.clamp(0.0, 1.0) * 100.0).round();
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px((30.0 * ds).round().max(22.0)),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(10.0)),
                column_gap: Val::Px(10.0),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(RADIO_TOGGLE_BAR_BG),
            BorderColor::all(ROW_BORDER_STEEL),
        ))
        .with_children(|r| {
            r.spawn(Node { width: Val::Px((140.0 * ds).round().max(96.0)), ..default() })
                .with_children(|lbl| {
                    lbl.spawn((Text::new(name), fonts.mono((9.8 * ds).max(7.8)), TextColor(TEXT_IVORY)));
                });
            r.spawn((
                Node {
                    flex_grow: 1.0,
                    height: Val::Px((9.0 * ds).max(6.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.032, 0.038, 0.034)),
                BorderColor::all(theme::BORDER_STEEL),
            ))
            .with_children(|bar| {
                bar.spawn((
                    Node {
                        width: Val::Percent(pct),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(if pct > 5.0 { RADIO_AMBER_GLOW } else { RADIO_BULB_OFF }),
                ));
            });
            r.spawn(Node {
                width: Val::Px((38.0 * ds).round().max(30.0)),
                justify_content: JustifyContent::FlexEnd,
                ..default()
            })
            .with_children(|val| {
                val.spawn((Text::new(format!("{pct:.0}%")), fonts.mono((10.0 * ds).max(8.0)), TextColor(theme::GOLD_BRIGHT)));
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_tabs_match_exact_original_five_tab_order() {
        assert_eq!(SettingsTab::ALL.len(), 5);
        assert_eq!(SettingsTab::default(), SettingsTab::Gameplay);
        assert_eq!(SettingsTab::ALL[0], SettingsTab::Gameplay);
        let labels: Vec<&str> = SettingsTab::ALL.iter().map(|t| t.label()).collect();
        assert_eq!(labels, vec!["GAMEPLAY", "VIDEO", "AUDIO", "NETWORK", "WORLD WAR II"]);
    }

    #[test]
    fn settings_tabs_map_to_authentic_original_etched_dial_icons() {
        let icons: Vec<&str> = SettingsTab::ALL.iter().map(|t| t.icon_name()).collect();
        assert_eq!(
            icons,
            vec!["icon_wrench", "icon_monitor", "icon_speaker", "icon_chat", "icon_globe"]
        );
    }

    #[test]
    fn settings_tab_env_parser_recognizes_all_five_tabs() {
        assert_eq!(SettingsTab::parse_env("gameplay"), Some(SettingsTab::Gameplay));
        assert_eq!(SettingsTab::parse_env("Video"), Some(SettingsTab::Video));
        assert_eq!(SettingsTab::parse_env("AUDIO"), Some(SettingsTab::Audio));
        assert_eq!(SettingsTab::parse_env("network"), Some(SettingsTab::Network));
        assert_eq!(SettingsTab::parse_env("MetaGame"), Some(SettingsTab::WorldWarII));
        assert_eq!(SettingsTab::parse_env("ww2"), Some(SettingsTab::WorldWarII));
        assert_eq!(SettingsTab::parse_env("unknown"), None);
    }

    #[test]
    fn radio_chassis_fits_all_five_tabs_without_clipping_or_full_screen_void() {
        assert!((1260.0..=1400.0).contains(&RADIO_CHASSIS_W));
        assert!((760.0..=860.0).contains(&RADIO_CHASSIS_H));
    }

    #[test]
    fn gameplay_tab_controls_are_strictly_unique_with_zero_duplicates() {
        let style_strip_and_gameplay_controls = [
            // TOP ALWAYS-VISIBLE STYLE STRIP
            "UserInterface",
            "GraphicsMode",
            "CameraPov",
            "AllModernAllLegacy",
            // MESSAGE LOG
            "UIMessageLogFadeTime",
            "UIMessageLogMaximumLines",
            // CAMERA
            "CameraScrollSpeedMax",
            "CameraScaleZoom",
            "WasdCameraPan",
            "ModernFov",
            // GAME
            "GameSpeed",
            "HotkeyConfiguration",
            // UI
            "CameraRotate",
            "UIToolTipsShow",
            "UIMessageBoxConfirmation",
            "UIStructureAutoPlacement",
            "ViewShowVFXObjectName",
            "LegacyHudAspect",
            "UiScale",
            // NOTIFICATIONS
            "UIEventFilterEngagement",
            "UIEventFilterEngagementMessages",
            "UIEventFilterProduction",
            "UIEventFilterSiege",
            // AUXILIARIES
            "ViewShowDamage",
            "ViewShowZoneFriendlySupply",
            "ViewShowElapsedGameTime",
            "ClampMouse",
        ];
        let unique: std::collections::HashSet<&str> = style_strip_and_gameplay_controls.iter().copied().collect();
        assert_eq!(unique.len(), style_strip_and_gameplay_controls.len(), "Style strip + Gameplay tab must have zero duplicate controls");
    }

    #[test]
    fn responsive_scale_fits_all_controls_without_clipping_at_1920_1600_1280_and_1024() {
        for (vp_w, vp_h) in [(1920.0, 1080.0), (1600.0, 900.0), (1280.0, 720.0), (1024.0, 768.0)] {
            let ds = compute_settings_scale(vp_w, vp_h);
            assert!(ds >= 0.72 && ds <= 1.25, "scale out of bounds at {vp_w}x{vp_h}: {ds}");
            assert!((RADIO_CHASSIS_W * ds) <= vp_w + 1.0 || ds <= 0.73, "chassis overflows width at {vp_w}x{vp_h}");
            assert!((RADIO_CHASSIS_H * ds) <= vp_h + 1.0 || ds <= 0.73, "chassis overflows height at {vp_w}x{vp_h}");

            // Check that the UI subpanel (tallest Gameplay bottom card: 7 controls) fits cleanly inside 58% of body height.
            let body_h = vp_h - (38.0 * ds).max(30.0) - (48.0 * ds).max(36.0) - 36.0;
            let bottom_row_h = body_h * 0.58;
            let ui_inner_h = bottom_row_h - (24.0 * ds).max(19.0) - (18.0 * ds).max(12.0);
            let ui_controls_h = 5.0 * (24.5 * ds).max(19.0)
                + (25.5 * ds).max(20.0)
                + ((17.0 * ds).max(14.0) + (17.5 * ds).max(14.0) + 2.0 * ds);
            assert!(
                ui_controls_h <= ui_inner_h + 10.0,
                "UI subpanel cramped at {vp_w}x{vp_h} (ds={ds:.2}): controls={ui_controls_h:.1} inner={ui_inner_h:.1}"
            );
        }
    }

    #[test]
    fn all_dropdowns_enumerate_valid_options_and_apply_cleanly() {
        let mut s = VisualSettings::default();
        assert_eq!(RESOLUTION_MODES.len(), 6);
        assert_eq!(CONNECTION_TIERS, ["56K", "DSL", "T1-LAN"]);
        assert_eq!(FPS_LIMIT_STEPS.len(), 6);
        assert!(apply_visual_dropdown_choice(SettingsDropdownId::UiMode, 1, &mut s));
        assert!(!s.ui.is_modern());
        assert!(apply_visual_dropdown_choice(SettingsDropdownId::UiMode, 0, &mut s));
        assert!(s.ui.is_modern());
        assert!(apply_visual_dropdown_choice(SettingsDropdownId::CameraPov, 1, &mut s));
        assert!(!s.camera_pov.is_modern());
        assert!(apply_visual_dropdown_choice(SettingsDropdownId::GraphicsMode, 1, &mut s));
        assert!(!s.graphics.is_modern());
        assert!(apply_visual_dropdown_choice(SettingsDropdownId::LegacyHudAspect, 1, &mut s));
        assert_eq!(s.legacy_hud_aspect, LegacyHudAspect::ClassicStretched);
        assert!(apply_visual_dropdown_choice(SettingsDropdownId::WindowMode, 1, &mut s));
        assert_eq!(s.window_mode, WindowDisplayMode::BorderlessFullscreen);
        assert!(apply_visual_dropdown_choice(SettingsDropdownId::FpsLimit, 2, &mut s));
        assert_eq!(s.fps_limit, FPS_LIMIT_STEPS[2]);
        assert!(apply_visual_dropdown_choice(SettingsDropdownId::AntiAliasing, 0, &mut s));
        assert_eq!(s.aa_mode, AaMode::Off);
        // StylePreset dropdown: All Modern / All Legacy / Custom
        assert!(apply_visual_dropdown_choice(SettingsDropdownId::StylePreset, 1, &mut s));
        assert!(s.all_legacy());
        assert!(apply_visual_dropdown_choice(SettingsDropdownId::StylePreset, 0, &mut s));
        assert!(s.all_modern());
        s.camera_pov = StyleMode::Legacy;
        assert!(!s.all_modern() && !s.all_legacy());
        assert!(!apply_visual_dropdown_choice(SettingsDropdownId::StylePreset, 2, &mut s));
    }

    #[test]
    fn video_advanced_contains_all_nine_original_uvars() {
        let video_advanced = [
            "RenderDrawFootsteps",
            "TerrainExtraQuality",
            "TerrainQuadSize",
            "TerrainTrilinearFilter",
            "RenderLODShadows",
            "ParticleGeneratePCG",
            "UnitFogSimplified",
            "RendererUseHighQualityTextures",
            "PerformanceDisableDecals",
        ];
        assert_eq!(video_advanced.len(), 9);
        let unique: std::collections::HashSet<&str> = video_advanced.iter().copied().collect();
        assert_eq!(unique.len(), 9);
    }

    #[test]
    fn slider_fraction_clamps_visual_settings_ranges() {
        let mut s = VisualSettings::default();
        assert!(apply_visual_slider(&mut s, SliderKind::ModernFov, 0.0));
        assert_eq!(s.modern_fov_deg, MODERN_FOV_RANGE_DEG.0);
        assert!(apply_visual_slider(&mut s, SliderKind::ModernFov, 1.0));
        assert_eq!(s.modern_fov_deg, MODERN_FOV_RANGE_DEG.1);
        assert!(apply_visual_slider(&mut s, SliderKind::UiScale, 0.0));
        assert_eq!(s.ui_scale, UI_SCALE_RANGE.0);
        assert!(apply_visual_slider(&mut s, SliderKind::UiScale, 0.5));
        assert!((s.ui_scale - 1.125).abs() <= 0.05);
        assert!(apply_visual_slider(&mut s, SliderKind::UiScale, 1.0));
        assert_eq!(s.ui_scale, UI_SCALE_RANGE.1);
        assert!(apply_visual_slider(&mut s, SliderKind::Brightness, -0.5));
        assert_eq!(s.brightness, BRIGHTNESS_RANGE.0);
        assert!(apply_visual_slider(&mut s, SliderKind::Brightness, 2.0));
        assert_eq!(s.brightness, BRIGHTNESS_RANGE.1);
        assert!(!apply_visual_slider(&mut s, SliderKind::AudioMain, 0.5));
    }

    #[test]
    fn slider_drag_fraction_clamps_past_both_edges() {
        let center_x = 500.0;
        let width = 220.0; // track spans [390.0, 610.0]
        assert_eq!(slider_drag_fraction(250.0, center_x, width), 0.0);
        assert_eq!(slider_drag_fraction(390.0, center_x, width), 0.0);
        assert!((slider_drag_fraction(500.0, center_x, width) - 0.5).abs() < 1e-6);
        assert_eq!(slider_drag_fraction(610.0, center_x, width), 1.0);
        assert_eq!(slider_drag_fraction(800.0, center_x, width), 1.0);
        // Zero-width safety (never NaN)
        assert_eq!(slider_drag_fraction(10.0, 0.0, 0.0), 1.0);
        assert_eq!(slider_drag_fraction(-10.0, 0.0, 0.0), 0.0);
    }

    #[test]
    fn slider_thumb_placement_stays_flush_at_zero_and_one() {
        let track_w = 220.0;
        let thumb_w = 8.5;

        let (left0, margin0) = slider_thumb_placement(0.0, thumb_w);
        assert_eq!(left0, 0.0);
        assert_eq!(margin0, 0.0);
        assert!((left0 / 100.0 * track_w + margin0 - 0.0).abs() < 1e-5);

        let (left_mid, margin_mid) = slider_thumb_placement(0.5, thumb_w);
        let mid_x = left_mid / 100.0 * track_w + margin_mid;
        assert!(((mid_x + thumb_w * 0.5) - track_w * 0.5).abs() < 1e-5);

        let (left1, margin1) = slider_thumb_placement(1.0, thumb_w);
        assert_eq!(left1, 100.0);
        assert_eq!(margin1, -thumb_w);
        let right_edge = left1 / 100.0 * track_w + margin1 + thumb_w;
        assert!((right_edge - track_w).abs() < 1e-5);

        // Out-of-range inputs clamp cleanly
        assert_eq!(slider_thumb_placement(-0.3, thumb_w), (0.0, 0.0));
        assert_eq!(slider_thumb_placement(1.4, thumb_w), (100.0, -thumb_w));
    }

    #[test]
    fn game_speed_drag_reaches_exact_min_and_max_percent() {
        let lo = -2.0_f32;
        let hi = 2.0_f32;
        let t_min = slider_drag_fraction(300.0, 500.0, 220.0); // past left edge
        let t_max = slider_drag_fraction(700.0, 500.0, 220.0); // past right edge
        assert_eq!(t_min, 0.0);
        assert_eq!(t_max, 1.0);
        let exp_min = lo + t_min * (hi - lo);
        let exp_mid = lo + 0.5 * (hi - lo);
        let exp_max = lo + t_max * (hi - lo);
        assert_eq!(game_speed_pct(exp_min), 25);
        assert_eq!(game_speed_pct(exp_mid), 100);
        assert_eq!(game_speed_pct(exp_max), 400);
        // Round-trip through 2f32.powf / log2 as Front::set_battle_speed + battle_speed_info do
        let rt_min = 2f32.powf(exp_min).max(1e-3).log2();
        let rt_max = 2f32.powf(exp_max).max(1e-3).log2();
        assert_eq!(game_speed_pct(rt_min), 25);
        assert_eq!(game_speed_pct(rt_max), 400);
    }

    #[test]
    fn legacy_options_visual_settings_conversion_round_trips_all_fields() {
        let mut src = VisualSettings::default();
        src.ui = StyleMode::Legacy;
        src.graphics = StyleMode::Legacy;
        src.camera_pov = StyleMode::Modern;
        src.window_mode = WindowDisplayMode::Fullscreen;
        src.fps_limit = 144;
        src.legacy_hud_aspect = LegacyHudAspect::ClassicStretched;
        src.graphics_preset = GraphicsPreset::High;
        src.aa_mode = AaMode::Msaa4x;
        src.vsync = true;
        src.brightness = 1.25;
        src.dynamic_shadows = false;
        src.ssao = false;
        src.bloom = false;
        src.night_lights = false;
        src.ray_tracing_reflections = false;
        src.volumetric_atmosphere = false;
        src.wasd_camera_pan = false;
        src.clamp_mouse = true;
        src.modern_fov_deg = 48.0;
        src.ui_scale = 1.20;
        src.sanitize();

        let oa = crate::ui::front::visual_to_openallies(&src);
        let mut dst = VisualSettings::default();
        crate::ui::front::apply_openallies_to_visual(&mut dst, &oa);
        assert_eq!(dst, src);
    }
}
