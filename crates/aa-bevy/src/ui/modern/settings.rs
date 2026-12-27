//! The options screen: how the game looks (modern, legacy or a mix) along the
//! top, and under it five pages of settings, the original's own and OpenAllies'.
//!
//! What a page holds is said once, in [`columns`]; the drawing below only lays
//! it out. A change counts at once. OK keeps it, Cancel goes back to what was
//! when the screen was opened.

use super::kit::{self, Kit};
use super::look::{self, FieldArt};
use super::motion::{self, How};
use super::theme::{ModernFonts, interactive_btn};
use super::{ModernUiBlocksWorld, ModernUiState};
use crate::ui::front::Front;
use crate::visual_settings::{
    AaMode, BRIGHTNESS_RANGE, FPS_LIMIT_STEPS, GraphicsPreset, LegacyHudAspect,
    MODERN_FOV_RANGE_DEG, StyleMode, UI_SCALE_RANGE, VisualSettings, WindowDisplayMode,
};
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::ui::widget::NodeImageMode;
use bevy::window::PrimaryWindow;
use std::collections::BTreeMap;

/// The usual screen sizes; Video offers those that fit the player's screen.
const RESOLUTION_MODES: [(i32, i32); 6] = [
    (1280, 720),
    (1366, 768),
    (1600, 900),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
];

/// The connections offered under Network.
const CONNECTION_TIERS: [&str; 3] = ["56K", "DSL", "T1-LAN"];

/// How finely the original's shadows are drawn (`RenderLODShadows`).
const SHADOW_STEPS: [&str; 4] = ["None", "Low", "Medium", "High"];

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
    /// The original's five pages, in its order.
    pub const ALL: [Self; 5] = [
        Self::Gameplay,
        Self::Video,
        Self::Audio,
        Self::Network,
        Self::WorldWarII,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Gameplay => "Gameplay",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Network => "Network",
            Self::WorldWarII => "World War II",
        }
    }

    /// A page by its name in `AA_OPEN_SETTINGS` / `AA_SETTINGS_TAB` or in the original.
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
}

/// The settings chosen from a list.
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
    Shadows,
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
                vec![DropdownChoice { label: "Standard".into(), selected: true }]
            } else {
                configs
                    .iter()
                    .map(|(ids, name)| DropdownChoice {
                        label: name.clone(),
                        selected: ids.eq_ignore_ascii_case(&cur_ids),
                    })
                    .collect()
            }
        }
        SettingsDropdownId::LegacyHudAspect => vec![
            DropdownChoice {
                label: "Unstretched 4:3".into(),
                selected: settings.legacy_hud_aspect == LegacyHudAspect::Unstretched4x3,
            },
            DropdownChoice {
                label: "Widescreen Stretch".into(),
                selected: settings.legacy_hud_aspect == LegacyHudAspect::ClassicStretched,
            },
        ],
        SettingsDropdownId::Resolution => {
            let cur = front.current_resolution();
            front
                .sizes_on_screen(&RESOLUTION_MODES)
                .into_iter()
                .map(|size| DropdownChoice {
                    label: size_words(size),
                    selected: size == cur,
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
            label: p.label().into(),
            selected: settings.graphics_preset == p,
        })
        .collect(),
        SettingsDropdownId::WindowMode => [
            (WindowDisplayMode::Windowed, "Windowed"),
            (WindowDisplayMode::BorderlessFullscreen, "Borderless"),
            (WindowDisplayMode::Fullscreen, "Fullscreen"),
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
                label: fps_words(fps),
                selected: settings.fps_limit == fps,
            })
            .collect(),
        SettingsDropdownId::AntiAliasing => [AaMode::Off, AaMode::Fxaa, AaMode::Smaa, AaMode::Msaa4x]
            .into_iter()
            .map(|m| DropdownChoice {
                label: m.label().into(),
                selected: settings.aa_mode == m,
            })
            .collect(),
        SettingsDropdownId::Shadows => {
            let cur = front.ui.uvars.get_i32("RenderLODShadows").clamp(0, 3) as usize;
            SHADOW_STEPS.iter().enumerate().map(|(i, name)| DropdownChoice { label: (*name).into(), selected: i == cur }).collect()
        }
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

fn size_words((w, h): (i32, i32)) -> String {
    format!("{w} × {h}")
}

fn fps_words(fps: u32) -> String {
    if fps == 0 { "Uncapped".into() } else { fps.to_string() }
}

/// The value a list stands at, also when it is none of the list's own.
fn chosen_words(id: SettingsDropdownId, settings: &VisualSettings, front: &Front) -> String {
    match id {
        SettingsDropdownId::Resolution => size_words(front.current_resolution()),
        SettingsDropdownId::FpsLimit => fps_words(settings.fps_limit),
        SettingsDropdownId::Connection => front.network_connection().to_ascii_uppercase(),
        _ => settings_dropdown_options(id, settings, front).into_iter().find(|o| o.selected).map_or_else(|| "Standard".into(), |o| o.label),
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
            if let Some(&(w, h)) = front.sizes_on_screen(&RESOLUTION_MODES).get(idx) {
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
        SettingsDropdownId::Shadows => {
            if idx < SHADOW_STEPS.len() {
                front.ui.uvars.set_i32("RenderLODShadows", idx as i32);
            }
            false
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
    // Style
    AllModern,
    AllLegacy,
    ToggleCameraPov,
    ToggleWasdCameraPan,
    ToggleMenuFilm,
    ToggleGroundMarks,
    ToggleGraphics,
    ToggleUi,
    ToggleLegacyAspect,
    // Gameplay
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
    // Video
    ToggleVsync,
    ToggleFootsteps,
    ToggleTerrainHighQuality,
    ToggleDoubleDensityTerrain,
    ToggleTrilinearFiltering,
    ToggleUnitFog,
    ToggleHighQualityTextures,
    ToggleDecals,
    ToggleDynamicShadows,
    ToggleSsao,
    ToggleBloom,
    ToggleNightLights,
    ToggleRayTracing,
    ToggleAtmosphere,
    // Audio
    ToggleUnitAck,
    ToggleEventChatSound,
    // Network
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
    // World War II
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
    /// One small step of a slider, up or down.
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
    Particles,
    AudioMain,
    AudioFx,
    AudioSpeech,
    AudioMusic,
    NetworkAfkTime,
    NetworkRefreshTime,
}

/// The track of a slider, the node to drag.
#[derive(Component, Clone, Copy, Debug)]
pub struct SliderTrack {
    pub kind: SliderKind,
}

/// A slider's whole row, and the two small arrows that step it: they show while
/// the pointer is on the row.
#[derive(Component, Clone, Copy, Debug)]
pub struct SliderRow(SliderKind);

#[derive(Component, Clone, Copy, Debug)]
pub struct SliderSteps(SliderKind);

/// A picture to click for a whole style, and whether that is the style now.
#[derive(Component, Clone, Copy, Debug)]
pub struct StyleCard {
    on: bool,
}

#[derive(Component)]
pub struct StylePicture;

#[derive(Component)]
pub struct SettingsOverlayRoot;

#[derive(Resource, Default)]
pub struct SettingsUiRefs {
    overlay_root: Option<Entity>,
    dropdown_root: Option<Entity>,
    open_dropdown: Option<(SettingsDropdownId, Rect)>,
    dragging_slider: Option<SliderKind>,
    /// The slider whose row the pointer is on.
    pointed_slider: Option<SliderKind>,
    /// The style cards' pictures: modern and legacy, each clear and dulled.
    pictures: Option<[[Handle<Image>; 2]; 2]>,
    /// The battle's panels at the chosen size, while that is being moved.
    sample_root: Option<(Entity, u64)>,
    sample_wanted: bool,
    sample_until: f64,
    last_overlay_sig: Option<u64>,
    last_dropdown_sig: Option<u64>,
    /// How everything stood when the screen was opened: Cancel goes back to it.
    open_snapshot: Option<VisualSettings>,
    open_uvars_snapshot: Option<BTreeMap<String, String>>,
    open_conn_snapshot: Option<String>,
    open_speed_snapshot: Option<f32>,
}

/// Whether the pointer is on a slider. At either end half of its handle lies
/// beyond the track (7 of [`TRACK`]): that half counts too.
fn on_slider(pointer: Vec2, middle: Vec2, size: Vec2) -> bool {
    let off = (pointer - middle).abs();
    off.x <= size.x * (0.5 + 6.5 / TRACK) && off.y <= size.y * 0.5
}

/// How far along its track a slider is dragged, 0 to 1. Past either end it stays
/// at that end, so a drag always reaches the least and the most.
fn slider_drag_fraction(cursor_x: f32, center_x: f32, track_width: f32) -> f32 {
    let left = center_x - track_width * 0.5;
    ((cursor_x - left) / track_width.max(1.0)).clamp(0.0, 1.0)
}

/// The battle's speed in percent from its exponent (-2 to 2: 25 to 400).
fn game_speed_pct(exp: f32) -> i32 {
    ((2f64.powf(exp as f64)) * 100.0 + 0.5).floor() as i32
}

/// Opens the screen when a menu of either style has asked for it.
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
    vp_bucket: (u32, u32),
    saved_flash: bool,
    front: &Front,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    tab.hash(&mut h);
    vp_bucket.hash(&mut h);
    saved_flash.hash(&mut h);
    settings.camera_pov.hash(&mut h);
    settings.wasd_camera_pan.hash(&mut h);
    settings.menu_film.hash(&mut h);
    settings.ground_marks.hash(&mut h);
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
    front.sizes_on_screen(&RESOLUTION_MODES).hash(&mut h);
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
    art: Option<Res<FieldArt>>,
    mut images: ResMut<Assets<Image>>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
    time: Res<Time>,
) {
    let (Some(settings), Some(fonts), Some(art)) = (settings, fonts, art) else { return };

    if !state.settings_open {
        if let Some(old) = refs.overlay_root.take() {
            motion::close(&mut commands, old, 0.24);
            refs.dragging_slider = None;
            refs.pointed_slider = None;
            refs.last_overlay_sig = None;
            refs.open_snapshot = None;
            refs.open_uvars_snapshot = None;
            refs.open_conn_snapshot = None;
            refs.open_speed_snapshot = None;
        }
        if let Some(old) = refs.dropdown_root.take() {
            motion::leave(&mut commands, old, 0.1);
        }
        if let Some((old, _)) = refs.sample_root.take() {
            motion::leave(&mut commands, old, 0.12);
        }
        refs.sample_wanted = false;
        refs.last_dropdown_sig = None;
        refs.open_dropdown = None;
        if state.settings_dropdown_open {
            state.settings_dropdown_open = false;
        }
        return;
    }

    // Escape has shut the open list (`front`).
    if refs.open_dropdown.is_some() && !state.settings_dropdown_open {
        refs.open_dropdown = None;
    }
    if refs.open_snapshot.is_none() {
        refs.open_snapshot = Some(settings.clone());
        refs.open_uvars_snapshot = Some(front.ui.uvars.overrides());
        refs.open_conn_snapshot = Some(front.network_connection().to_string());
        refs.open_speed_snapshot = front.battle_speed_info().map(|(_, _, cur)| cur);
    }

    let scale = ui_scale.0.max(0.25);
    let window = windows.single().map(|w| Vec2::new(w.width().max(1.0), w.height().max(1.0)) / scale).unwrap_or(Vec2::new(1920.0, 1080.0));
    let k = Kit::page(window, &fonts, &art);
    let saved = time.elapsed_secs_f64() < state.saved_flash_until;
    let sig = hash_settings_sig(&settings, state.settings_tab, ((window.x * 0.25) as u32, (window.y * 0.25) as u32), saved, &front);
    if refs.overlay_root.is_none() || refs.last_overlay_sig != Some(sig) {
        let old = refs.overlay_root.take();
        let pictures = refs.pictures.get_or_insert_with(|| style_pictures(&mut images)).clone();
        let new = spawn_page(&mut commands, &k, &settings, &front, state.settings_tab, &pictures, saved);
        match old {
            Some(old) => motion::redraw(&mut commands, old, new),
            None => motion::cover(&mut commands, new),
        }
        refs.overlay_root = Some(new);
        refs.last_overlay_sig = Some(sig);
    }

    // The battle's panels at the chosen size: while it is dragged and a little
    // longer, or as long as the pointer stays on its row.
    let now = time.elapsed_secs_f64();
    if refs.dragging_slider == Some(SliderKind::UiScale) {
        (refs.sample_wanted, refs.sample_until) = (true, now + 1.2);
    }
    refs.sample_wanted &= state.settings_tab == SettingsTab::Gameplay && (now < refs.sample_until || refs.pointed_slider == Some(SliderKind::UiScale));
    if refs.sample_wanted {
        let sig = (u64::from(window.x.to_bits()) << 32) | u64::from(window.y.to_bits());
        if refs.sample_root.is_none_or(|(_, was)| was != sig) {
            let new = super::hud::sample::spawn(&mut commands, &Kit::new(window, scale, &fonts, &art), 160);
            match refs.sample_root.replace((new, sig)) {
                Some((old, _)) => motion::redraw(&mut commands, old, new),
                None => motion::open(&mut commands, new, 0.0, 0.0),
            }
        }
    } else if let Some((old, _)) = refs.sample_root.take() {
        motion::leave(&mut commands, old, 0.2);
    }

    // The open list lies over the page, at the value it belongs to.
    let list = refs.open_dropdown.map(|(id, at)| {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (sig, id, at.min.x as i32, at.min.y as i32, at.max.x as i32, at.max.y as i32).hash(&mut h);
        (h.finish(), id, at)
    });
    if refs.last_dropdown_sig != list.map(|(sig, ..)| sig) {
        let old = refs.dropdown_root.take();
        refs.dropdown_root = list.map(|(_, id, at)| spawn_list(&mut commands, &k, id, at, settings_dropdown_options(id, &settings, &front)));
        match (old, refs.dropdown_root) {
            (Some(old), Some(new)) => motion::redraw(&mut commands, old, new),
            (Some(old), None) => motion::leave(&mut commands, old, 0.1),
            (None, Some(new)) => motion::open(&mut commands, new, 0.0, -10.0),
            (None, None) => {}
        }
        refs.last_dropdown_sig = list.map(|(sig, ..)| sig);
    }
}

#[allow(deprecated, clippy::too_many_arguments)]
pub fn handle_settings_interactions(
    settings: Option<ResMut<VisualSettings>>,
    mut refs: ResMut<SettingsUiRefs>,
    mut state: ResMut<ModernUiState>,
    mut front: ResMut<Front>,
    time: Res<Time>,
    ui_scale: Res<UiScale>,
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    action_q: Query<(&Interaction, &SettingsAction), Changed<Interaction>>,
    trigger_q: Query<(&Interaction, &SettingsDropdownTrigger, &ComputedNode, &UiGlobalTransform), Changed<Interaction>>,
    option_q: Query<(&Interaction, &SettingsDropdownOption), Changed<Interaction>>,
    dismiss_q: Query<&Interaction, (With<SettingsDropdownDismiss>, Changed<Interaction>)>,
    slider_q: Query<(&SliderTrack, &ComputedNode, &UiGlobalTransform, &InheritedVisibility)>,
    row_q: Query<(&SliderRow, &ComputedNode, &UiGlobalTransform)>,
    mut steps_q: Query<(&SliderSteps, &mut Visibility)>,
    (card_q, mut picture_q): (Query<(&Interaction, &StyleCard)>, Query<(&ChildOf, &mut ImageNode), With<StylePicture>>),
) {
    let Some(mut settings) = settings else { return };
    let mut dirty_visual = false;
    let largest = windows.single().map_or(UI_SCALE_RANGE.1, |w| look::Scale::largest(Vec2::new(w.width(), w.height())));

    if !state.settings_open || refs.open_dropdown.is_some() || !buttons.pressed(MouseButton::Left) {
        refs.dragging_slider = None;
    }

    // What only lights up: the style pictures, and the arrows of the slider under
    // the pointer. A row just drawn anew has no place yet: what showed stays.
    for (up, mut img) in &mut picture_q {
        let Ok((at, card)) = card_q.get(up.parent()) else { continue };
        let k = match at {
            _ if card.on => 1.0,
            Interaction::None => 0.62,
            Interaction::Hovered => 0.85,
            Interaction::Pressed => 0.5,
        };
        let want = Color::srgb(k, k, k);
        if img.color != want {
            img.color = want;
        }
    }
    let pointer = windows.single().ok().and_then(|w| w.physical_cursor_position());
    if !row_q.iter().any(|(_, node, _)| node.is_empty()) {
        refs.pointed_slider = pointer.filter(|_| refs.open_dropdown.is_none()).and_then(|c| row_q.iter().find(|(_, node, tf)| node.contains_point(**tf, c)).map(|(row, ..)| row.0));
    }
    for (steps, mut seen) in &mut steps_q {
        seen.set_if_neq(if refs.pointed_slider == Some(steps.0) { Visibility::Inherited } else { Visibility::Hidden });
    }

    // A click beside the open list shuts it.
    if refs.open_dropdown.is_some()
        && dismiss_q.iter().any(|i| *i == Interaction::Pressed)
    {
        super::play_ui_sound(&mut front, super::UI_SFX_DROPDOWN);
        refs.open_dropdown = None;
        state.settings_dropdown_open = false;
        return;
    }

    // A row of the list: take it and shut the list.
    for (interaction, opt) in &option_q {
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

    // A value with an arrow opens its list, or shuts it.
    let win_scale = windows.single().map(|w| w.scale_factor()).unwrap_or(1.0);
    let px_to_logical = 1.0 / (ui_scale.0.max(0.25) * win_scale.max(0.25));
    for (interaction, trigger, comp, tf) in &trigger_q {
        let is_open = refs.open_dropdown.is_some_and(|(id, _)| id == trigger.0);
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

    // Everything else, but not while a slider is held.
    for (interaction, action) in &action_q {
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
                SettingsAction::ToggleMenuFilm => {
                    settings.menu_film = !settings.menu_film;
                    dirty_visual = true;
                }
                SettingsAction::ToggleGroundMarks => {
                    settings.ground_marks = !settings.ground_marks;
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
                // Video
                SettingsAction::ToggleVsync => {
                    settings.vsync = !settings.vsync;
                    dirty_visual = true;
                }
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
                // World War II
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
                // A slider's steps, and the buttons below
                SettingsAction::StepSlider(kind, delta) => {
                    step_slider(&mut settings, &mut front, kind, delta, largest);
                    if kind == SliderKind::UiScale {
                        (refs.sample_wanted, refs.sample_until) = (true, time.elapsed_secs_f64() + 1.2);
                    }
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
                        // Going back sets the camera to 100% on its way: give it the
                        // zoom it had. One never set (0.5) opens at 100% as it is.
                        let zoom = uv_prev.get("CameraScaleZoom").and_then(|v| v.parse::<f32>().ok()).unwrap_or(front.ui.uvars.default_f32("CameraScaleZoom"));
                        if zoom > 0.55 {
                            front.request_camera_zoom(zoom);
                        }
                        front.ui.uvars.set_f32("CameraScaleZoom", zoom);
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

    // The slider the button went down on follows the pointer until the button is
    // up, also beyond its ends. Not while a list is open.
    if state.settings_open
        && refs.open_dropdown.is_none()
        && buttons.pressed(MouseButton::Left)
        && let Some(cursor) = pointer
    {
        if refs.dragging_slider.is_none() && buttons.just_pressed(MouseButton::Left) {
            for (track, node, tf, vis) in &slider_q {
                if !vis.get() || node.is_empty() || !on_slider(cursor, tf.translation, node.size()) {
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
                let t = slider_drag_fraction(cursor.x, tf.translation.x, node.size().x);
                apply_slider_fraction(&mut settings, &mut front, active_kind, t, largest);
                dirty_visual = true;
                break;
            }
        }
    }

    if dirty_visual {
        settings.sanitize();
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

/// `largest` is the largest interface size this window has room for.
fn step_slider(settings: &mut VisualSettings, front: &mut Front, kind: SliderKind, delta: f32, largest: f32) {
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
            settings.ui_scale = ((settings.ui_scale.min(largest) + delta * 0.05) * 20.0).round() / 20.0;
            settings.ui_scale = settings.ui_scale.clamp(UI_SCALE_RANGE.0, largest);
        }
        SliderKind::Brightness => {
            settings.brightness = (settings.brightness + delta * 0.05)
                .clamp(BRIGHTNESS_RANGE.0, BRIGHTNESS_RANGE.1);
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

fn apply_visual_slider(settings: &mut VisualSettings, kind: SliderKind, t: f32, largest: f32) -> bool {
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
            let raw = UI_SCALE_RANGE.0 + t * (largest - UI_SCALE_RANGE.0);
            settings.ui_scale = (raw * 20.0).round() / 20.0;
            true
        }
        _ => false,
    }
}

fn apply_slider_fraction(settings: &mut VisualSettings, front: &mut Front, kind: SliderKind, t: f32, largest: f32) {
    if apply_visual_slider(settings, kind, t, largest) {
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
// What stands on the pages
// ---------------------------------------------------------------------------

/// One line of a page.
#[derive(Clone, Debug)]
enum Row {
    Switch {
        name: &'static str,
        on: bool,
        action: SettingsAction,
        /// It can be set, but does nothing as the others stand.
        idle: bool,
    },
    Choice(&'static str, SettingsDropdownId),
    Slider {
        name: &'static str,
        kind: SliderKind,
        frac: f32,
        value: String,
        /// It cannot be set now.
        off: bool,
    },
    /// A value that is changed elsewhere.
    Value(&'static str, String),
    Note(&'static str),
}

/// Rows under one heading.
type Group = (&'static str, Vec<Row>);

/// A number with at most one decimal, and none when that is a nought.
fn short(v: f32) -> String {
    let t = format!("{v:.1}");
    t.strip_suffix(".0").map(str::to_string).unwrap_or(t)
}

/// The three columns of a page. `largest` is the largest interface size this
/// window has room for.
fn columns(tab: SettingsTab, s: &VisualSettings, front: &Front, largest: f32) -> [Vec<Group>; 3] {
    use SettingsAction as Do;
    use SettingsDropdownId as List;
    let uv = &front.ui.uvars;
    let on = |key: &str| uv.get_bool(key);
    let switch = |name, on, action| Row::Switch { name, on, action, idle: false };
    let slider = |name, kind, frac: f32, value| Row::Slider { name, kind, frac: frac.clamp(0.0, 1.0), value, off: false };
    let share = |v: f32, (lo, hi): (f32, f32)| (v - lo) / (hi - lo).max(1e-3);
    let percent = |v: f32| format!("{:.0}%", v * 100.0);

    match tab {
        SettingsTab::Gameplay => {
            let fade = uv.get_i32("UIMessageLogFadeTime") as f32;
            let lines = uv.get_i32("UIMessageLogMaximumLines") as f32;
            let scroll = share(uv.get_f32("CameraScrollSpeedMax"), uv.range("CameraScrollSpeedMax").unwrap_or((1.0, 30.0))).clamp(0.0, 1.0);
            let zooms = (crate::camera::ZOOM_MIN, crate::camera::ZOOM_MAX);
            let zoom = uv.get_f32("CameraScaleZoom").clamp(zooms.0, zooms.1);
            // Only a battle has a speed.
            let speed = front.battle_speed_info();
            let (speed_at, speed_pct) = speed.map_or((0.5, 100), |(lo, hi, cur)| (share(cur, (lo, hi)).clamp(0.0, 1.0), game_speed_pct(cur)));
            [
                vec![
                    ("Message log", vec![
                        slider("Message log fade", SliderKind::MessageLogFade, share(fade, uv.range("UIMessageLogFadeTime").unwrap_or((1.0, 20000.0))), format!("{} s", short(fade / 1000.0))),
                        slider("Maximum message lines", SliderKind::MessageLogMaxLines, share(lines, uv.range("UIMessageLogMaximumLines").unwrap_or((1.0, 15.0))), format!("{lines:.0}")),
                    ]),
                    ("Interface", vec![
                        // The menus always fill the window; the original's panels have a size of their own.
                        Row::Slider {
                            name: "Battle interface size",
                            kind: SliderKind::UiScale,
                            frac: share(s.ui_scale.min(largest), (UI_SCALE_RANGE.0, largest)),
                            value: percent(s.ui_scale.min(largest)),
                            off: !s.ui.is_modern(),
                        },
                        switch("Camera rotation", on("CameraRotate"), Do::ToggleCameraRotate),
                        switch("Tooltips", on("UIToolTipsShow"), Do::ToggleTooltips),
                        switch("Confirmation dialogs", on("UIMessageBoxConfirmation"), Do::ToggleConfirmDialogs),
                        switch("Auto-place structures", on("UIStructureAutoPlacement"), Do::ToggleStructureAutoPlace),
                        switch("Names", on("ViewShowVFXObjectName"), Do::ToggleVfxNames),
                        switch("Film behind the main menu", s.menu_film, Do::ToggleMenuFilm),
                    ]),
                ],
                vec![
                    ("Camera", vec![
                        slider("Scroll speed", SliderKind::CameraScroll, scroll, percent(scroll)),
                        slider("Zoom", SliderKind::CameraZoom, share(zoom, zooms), percent(zoom)),
                        slider("Vertical field of view", SliderKind::ModernFov, share(s.modern_fov_deg, MODERN_FOV_RANGE_DEG), format!("{}°", short(s.modern_fov_deg))),
                        switch("WASD camera pan", s.wasd_camera_pan, Do::ToggleWasdCameraPan),
                    ]),
                    ("Notifications", vec![
                        switch("Engagement", on("UIEventFilterEngagement"), Do::ToggleEventEngagement),
                        Row::Switch { name: "Engagement, sound only", on: !on("UIEventFilterEngagementMessages"), action: Do::ToggleEventEngagementAudioOnly, idle: !on("UIEventFilterEngagement") },
                        switch("Production", on("UIEventFilterProduction"), Do::ToggleEventProduction),
                        switch("Siege", on("UIEventFilterSiege"), Do::ToggleEventSiege),
                    ]),
                ],
                vec![
                    ("Game", vec![
                        Row::Slider { name: "Game speed", kind: SliderKind::GameSpeed, frac: speed_at, value: format!("{speed_pct}%"), off: speed.is_none() },
                        Row::Choice("Hotkeys", List::Hotkeys),
                        Row::Choice("Legacy aspect", List::LegacyHudAspect),
                    ]),
                    ("On the battlefield", vec![
                        Row::Switch { name: "Order lines and circles", on: s.ground_marks, action: Do::ToggleGroundMarks, idle: !s.ui.is_modern() },
                        switch("Damage numbers", on("ViewShowDamage"), Do::ToggleDamageNumbers),
                        switch("Supply border", on("ViewShowZoneFriendlySupply"), Do::ToggleSupplyBorder),
                        switch("Elapsed game time", on("ViewShowElapsedGameTime"), Do::ToggleElapsedTime),
                        switch("Clamp mouse", s.clamp_mouse, Do::ToggleClampMouse),
                    ]),
                ],
            ]
        }
        SettingsTab::Video => {
            let particles = uv.get_f32("ParticleGeneratePCG").clamp(0.0, 1.0);
            [
                vec![("Display", vec![
                    // Only a window has a size to choose: fullscreen always fills the screen.
                    if s.window_mode == WindowDisplayMode::Windowed {
                        Row::Choice("Resolution", List::Resolution)
                    } else {
                        Row::Value("Resolution", size_words(front.current_resolution()))
                    },
                    Row::Choice("Window mode", List::WindowMode),
                    Row::Choice("FPS limit", List::FpsLimit),
                    switch("V-Sync", s.vsync, Do::ToggleVsync),
                    slider("Brightness", SliderKind::Brightness, share(s.brightness, BRIGHTNESS_RANGE), percent(s.brightness)),
                    Row::Choice("Graphics preset", List::GraphicsPreset),
                ])],
                vec![("Modern graphics", vec![
                    Row::Choice("Anti-aliasing", List::AntiAliasing),
                    switch("Dynamic soft shadows", s.dynamic_shadows, Do::ToggleDynamicShadows),
                    switch("Ambient occlusion (SSAO)", s.ssao, Do::ToggleSsao),
                    switch("HDR physical bloom", s.bloom, Do::ToggleBloom),
                    switch("Night lights and headlights", s.night_lights, Do::ToggleNightLights),
                    switch("Reflections (SSR)", s.ray_tracing_reflections, Do::ToggleRayTracing),
                    switch("Volumetric atmosphere", s.volumetric_atmosphere, Do::ToggleAtmosphere),
                ])],
                vec![("Advanced", vec![
                    switch("Footsteps", on("RenderDrawFootsteps"), Do::ToggleFootsteps),
                    switch("High quality terrain", on("TerrainExtraQuality"), Do::ToggleTerrainHighQuality),
                    switch("Double density terrain", uv.get_i32("TerrainQuadSize") == 1, Do::ToggleDoubleDensityTerrain),
                    switch("Trilinear filtering", on("TerrainTrilinearFilter"), Do::ToggleTrilinearFiltering),
                    Row::Choice("Shadows", List::Shadows),
                    slider("Particles", SliderKind::Particles, particles, percent(particles)),
                    switch("Unit fog", !on("UnitFogSimplified"), Do::ToggleUnitFog),
                    switch("High quality textures", on("RendererUseHighQualityTextures"), Do::ToggleHighQualityTextures),
                    switch("Decals", !on("PerformanceDisableDecals"), Do::ToggleDecals),
                ])],
            ]
        }
        SettingsTab::Audio => {
            let volume = |name, kind, key: &str| {
                let v = uv.get_f32(key).clamp(0.0, 1.0);
                slider(name, kind, v, percent(v))
            };
            [
                vec![("Volume", vec![
                    volume("Main volume", SliderKind::AudioMain, "AudioMainVolume"),
                    volume("Effects volume", SliderKind::AudioFx, "Audio2DVolume"),
                    volume("Speech volume", SliderKind::AudioSpeech, "AudioSpeechVolume"),
                    volume("Music volume", SliderKind::AudioMusic, "AudioMusicVolume"),
                ])],
                vec![("Sounds", vec![
                    switch("Unit acknowledgement", on("UnitAcknowledgement"), Do::ToggleUnitAck),
                    switch("Chat sounds", on("UIEventFilterChatSound"), Do::ToggleEventChatSound),
                ])],
                vec![],
            ]
        }
        SettingsTab::Network => {
            let (afk_lo, afk_hi, _) = afk_range_step(front);
            let afk = (uv.get_i32("AFKTime") as f32).clamp(afk_lo, afk_hi);
            let (new_lo, new_hi, _) = refresh_range_step(front);
            let refresh = (uv.get_i32("NetworkRefreshTime") as f32).clamp(new_lo, new_hi);
            let auto = on("NetworkAutoRefresh");
            [
                vec![
                    ("Internet", vec![
                        Row::Choice("Connection", List::Connection),
                        switch("Report game in progress", on("NetworkReportGameInProgress"), Do::ToggleReportGameInProgress),
                    ]),
                    ("LAN", vec![Row::Value("LAN nickname", front.lan_nickname()), Row::Note("You change it in the LAN lobby.")]),
                ],
                vec![("Chat", vec![
                    slider("AFK time", SliderKind::NetworkAfkTime, share(afk, (afk_lo, afk_hi)), format!("{afk:.0} s")),
                    switch("Buddy", on("UIMessageFilterBuddy"), Do::ToggleMsgFilterBuddy),
                    switch("Chat", on("UIMessageFilterChat"), Do::ToggleMsgFilterChat),
                    switch("AFK", on("UIMessageFilterAFK"), Do::ToggleMsgFilterAfk),
                    switch("Player join and leave", on("UIMessageFilterPlayerJoinLeave"), Do::ToggleMsgFilterJoinLeave),
                ])],
                // The original's settings say what to hide, these what to show.
                vec![("Show in the game browser", vec![
                    switch("Different version", !on("NetworkFilterSameVersion"), Do::ToggleBrowserDiffVersion),
                    switch("Different group room", !on("NetworkFilterSameGroupRoom"), Do::ToggleBrowserDiffGroupRoom),
                    switch("Full games", !on("NetworkFilterFullGames"), Do::ToggleBrowserFullGames),
                    switch("Games in progress", !on("NetworkFilterPlayingGames"), Do::ToggleBrowserInProgress),
                    switch("Different language", !on("NetworkFilterSameLanguage"), Do::ToggleBrowserDiffLanguage),
                    switch("Auto refresh", auto, Do::ToggleBrowserAutoRefresh),
                    Row::Slider { name: "Refresh time", kind: SliderKind::NetworkRefreshTime, frac: share(refresh, (new_lo, new_hi)).clamp(0.0, 1.0), value: format!("{refresh:.0} s"), off: !auto },
                ])],
            ]
        }
        SettingsTab::WorldWarII => [
            vec![("Message filters", vec![
                switch("Generic", on("UIMessageFilterMetaGameGeneric"), Do::ToggleMgFilterGeneric),
                switch("Movement", on("UIMessageFilterMetaGameMovement"), Do::ToggleMgFilterMovement),
                switch("Purchases", on("UIMessageFilterMetaGamePurchases"), Do::ToggleMgFilterPurchases),
                switch("Battles", on("UIMessageFilterMetaGameBattles"), Do::ToggleMgFilterBattles),
                Row::Note("All of this page is for the World War II campaign."),
            ])],
            vec![("Strategic map", vec![
                switch("Show movement", on("MetaGameViewShowVFXMovement"), Do::ToggleMgShowMovement),
                switch("Show object names", on("MetaGameViewShowVFXObjectName"), Do::ToggleMgShowObjectNames),
                switch("Show movement arrows", on("MetaGameViewShowVFXArrows"), Do::ToggleMgShowArrows),
                switch("UI help popups", on("MetaGameUIShowHelpPopup"), Do::ToggleMgHelpPopups),
            ])],
            vec![("Turns", vec![
                switch("Fast strategic AI", on("MetaGameUIFastMGAI"), Do::ToggleMgFastAi),
                switch("Computer quick battle", on("MetaGameUIComputerQuickBattle"), Do::ToggleMgComputerQuickBattle),
                switch("Purchase confirmation", on("MetaGameUIPurchaseConfirm"), Do::ToggleMgPurchaseConfirm),
            ])],
        ],
    }
}

// ---------------------------------------------------------------------------
// The drawing
// ---------------------------------------------------------------------------

/// A row's height, a heading's with the space under it, and the space over a
/// second heading.
const ROW: f32 = 46.0;
const HEADING: f32 = 50.0;
const APART: f32 = 22.0;
/// Where the columns stand, and how wide they are.
const COLUMNS_TOP: f32 = 326.0;
const COLUMN: f32 = 434.0;
const COLUMN_STEP: f32 = 530.0;
/// A slider's track and the figure beside it.
const TRACK: f32 = 136.0;
const FIGURE: f32 = 66.0;

/// The two styles as a battle shows them, each clear and dulled.
fn style_pictures(images: &mut Assets<Image>) -> [[Handle<Image>; 2]; 2] {
    [include_bytes!("art/scene/style_modern.jpg").as_slice(), include_bytes!("art/scene/style_legacy.jpg")].map(|bytes| {
        let clear = image::load_from_memory(bytes).expect("an embedded picture decodes").to_rgba8();
        let mut dull = clear.clone();
        for p in dull.pixels_mut() {
            let grey = 0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]);
            for c in &mut p.0[..3] {
                *c = (grey + (f32::from(*c) - grey) * 0.7) as u8;
            }
        }
        [images.add(look::with_mips(clear)), images.add(look::with_mips(dull))]
    })
}

fn spawn_page(commands: &mut Commands, k: &Kit, s: &VisualSettings, front: &Front, tab: SettingsTab, pictures: &[[Handle<Image>; 2]; 2], saved: bool) -> Entity {
    let root = k.root(commands, 150, SettingsOverlayRoot);
    commands.entity(root).with_children(|p| {
        k.scene(p, "options", false);
        k.stage(p, |p| {
            let middle = |n: Node| Node { align_items: AlignItems::Center, ..n };
            p.spawn(middle(k.at(96.0, 128.0, 200.0, 27.0))).with_children(|h| {
                k.say(h, "Style", k.disp(27.0), look::LINEN);
            });
            for (i, (words, on, action)) in [("All modern", s.all_modern(), SettingsAction::AllModern), ("All legacy", s.all_legacy(), SettingsAction::AllLegacy)].into_iter().enumerate() {
                style_card(k, p, 330.0 + 262.0 * i as f32, words, on, &pictures[i], action);
            }
            p.spawn(Node { flex_direction: FlexDirection::Column, ..k.at(894.0, 108.0, 520.0, 170.0) }).with_children(|b| {
                for (name, id) in [("Interface", SettingsDropdownId::UiMode), ("Graphics", SettingsDropdownId::GraphicsMode), ("Camera", SettingsDropdownId::CameraPov)] {
                    draw_row(k, b, s, front, Row::Choice(name, id));
                }
                draw_row(k, b, s, front, Row::Note("Mix them as you like."));
            });

            for (i, t) in SettingsTab::ALL.into_iter().enumerate() {
                let on = t == tab;
                p.spawn((
                    interactive_btn(),
                    Node { position_type: PositionType::Absolute, left: k.px(74.0), top: k.px(336.0 + 60.0 * i as f32), height: k.px(60.0), padding: UiRect::horizontal(k.px(22.0)), align_items: AlignItems::Center, ..default() },
                    SettingsAction::SelectTab(t),
                ))
                .with_children(|b| {
                    k.glow(b, on, 26.0, 12.0);
                    k.warm(b, t.label(), k.disp(31.0), if on { look::LINEN } else { look::DIM }, look::LINEN);
                });
            }

            let whole = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
            let at = SettingsTab::ALL.iter().position(|t| *t == tab).unwrap_or(0);
            p.spawn((whole, k.part("columns", at, (0, at), How::Rows), FocusPolicy::Pass)).with_children(|p| for (i, groups) in columns(tab, s, front, look::Scale::largest(k.window * s.ui_scale)).into_iter().enumerate() {
                p.spawn(Node { flex_direction: FlexDirection::Column, ..k.at(330.0 + COLUMN_STEP * i as f32, COLUMNS_TOP, COLUMN, 646.0) }).with_children(|c| {
                    for (g, (heading, rows)) in groups.into_iter().enumerate() {
                        c.spawn(Node { height: k.px(44.0), margin: UiRect::new(Val::ZERO, Val::ZERO, if g > 0 { k.px(APART) } else { Val::ZERO }, k.px(HEADING - 44.0)), flex_shrink: 0.0, ..k.row(0.0) }).with_children(|h| {
                            k.say(h, heading, k.disp(25.0), look::WEB);
                        });
                        for row in rows {
                            draw_row(k, c, s, front, row);
                        }
                    }
                });
            });
        });
        k.top_bar(p, "Options", |_| {});
        k.foot(p, kit::FOOT, |f| {
            f.spawn(Node { margin: UiRect::left(k.px(-18.0)), ..k.row(20.0) }).with_children(|l| {
                k.words(l, "Defaults", 25.0, true, SettingsAction::ResetAll);
                if saved {
                    l.spawn(k.row(10.0)).with_children(|n| {
                        k.icon(n, "f_check", 20.0, look::GOOD);
                        k.say(n, "Saved", k.text(20.0), look::GOOD);
                    });
                }
            });
            k.spring(f);
            k.words(f, "Cancel", 25.0, true, SettingsAction::Cancel);
            k.strap(f, "OK", 220.0, true, SettingsAction::Close);
        });
    });
    root
}

/// A whole style to choose by its picture.
fn style_card(k: &Kit, p: &mut ChildSpawnerCommands, left: f32, words: &str, on: bool, [clear, dull]: &[Handle<Image>; 2], action: SettingsAction) {
    p.spawn((interactive_btn(), Node { flex_direction: FlexDirection::Column, row_gap: k.px(9.0), ..k.at(left, 112.0, 236.0, 176.0) }, StyleCard { on }, action)).with_children(|c| {
        let mut picture = c.spawn((
            ImageNode { image: if on { clear } else { dull }.clone(), color: if on { Color::WHITE } else { Color::srgb(0.62, 0.62, 0.62) }, image_mode: NodeImageMode::Stretch, ..default() },
            Node { width: k.px(236.0), height: k.px(133.0), flex_shrink: 0.0, ..default() },
            StylePicture,
            FocusPolicy::Pass,
        ));
        if on {
            let light = |color, spread, blur| ShadowStyle { color, x_offset: Val::ZERO, y_offset: Val::ZERO, spread_radius: spread, blur_radius: blur };
            picture.insert((
                Outline { width: k.px(3.0), offset: Val::ZERO, color: Color::srgb_u8(0xFF, 0xE9, 0xBF) },
                BoxShadow(vec![light(Color::srgba_u8(0xFF, 0xE2, 0xAA, 11), Val::ZERO, k.px(18.0))]),
            ));
        } else {
            picture.insert(Outline { width: Val::Px(1.0), offset: Val::ZERO, color: look::light(0.24) });
        }
        k.warm(c, words, k.disp(24.0), if on { kit::BRIGHT } else { look::DIM }, kit::BRIGHT);
    });
}

fn draw_row(k: &Kit, p: &mut ChildSpawnerCommands, s: &VisualSettings, front: &Front, row: Row) {
    let node = Node { width: Val::Percent(100.0), height: k.px(ROW), flex_shrink: 0.0, justify_content: JustifyContent::SpaceBetween, ..k.row(4.0) };
    match row {
        Row::Switch { name, on, action, idle } => {
            // The name does the same as the switch.
            p.spawn((interactive_btn(), node, action)).with_children(|r| {
                k.warm(r, name, k.text(20.0), if idle { look::OFF } else { look::DIM }, look::LINEN);
                k.switch(r, on, action);
            });
        }
        Row::Choice(name, id) => k.rule(p, name, ROW, |r| {
            k.choice(r, chosen_words(id, s, front), k.bold(20.0), 12.4, SettingsDropdownTrigger(id));
        }),
        Row::Slider { name, kind, frac, value, off } => {
            p.spawn((node, SliderRow(kind))).with_children(|r| {
                k.say(r, name, k.text(20.0), if off { look::OFF } else { look::DIM });
                r.spawn(Node { flex_shrink: 0.0, ..k.row(14.0) }).with_children(|v| {
                    if off {
                        still_slider(k, v, frac);
                    } else {
                        k.slider(v, frac, TRACK, SliderTrack { kind });
                    }
                    v.spawn(Node { width: k.px(FIGURE), height: k.px(ROW), justify_content: JustifyContent::FlexEnd, ..k.row(0.0) }).with_children(|v| {
                        k.say(v, value, k.bold(20.0), if off { look::OFF } else { look::LINEN });
                        if !off {
                            slider_steps(k, v, kind);
                        }
                    });
                });
            });
        }
        Row::Value(name, value) => k.rule(p, name, ROW, |r| {
            k.say(r, value, k.bold(20.0), look::LINEN);
        }),
        Row::Note(words) => {
            p.spawn(Node { margin: UiRect::top(k.px(4.0)), ..default() }).with_children(|n| {
                k.prose(n, words, 18.0, look::DIM, COLUMN);
            });
        }
    }
}

/// A slider that cannot be moved now.
fn still_slider(k: &Kit, p: &mut ChildSpawnerCommands, frac: f32) {
    p.spawn(Node { width: k.px(TRACK), height: k.px(30.0), flex_shrink: 0.0, ..default() }).with_children(|t| {
        let mut piece = |left: Val, top: f32, width: Val, height: f32, back: f32, color: Color| {
            t.spawn((Node { position_type: PositionType::Absolute, left, top: k.px(top), width, height: k.px(height), margin: UiRect::left(k.px(-back)), ..default() }, BackgroundColor(color)));
        };
        piece(Val::ZERO, 12.0, Val::Percent(100.0), 6.0, 0.0, Color::srgb_u8(0x2F, 0x29, 0x21));
        piece(Val::ZERO, 12.0, Val::Percent(frac * 100.0), 6.0, 0.0, Color::srgb_u8(0x7B, 0x70, 0x57));
        piece(Val::Percent(frac * 100.0), 0.0, k.px(14.0), 30.0, 7.0, Color::srgb_u8(0x90, 0x8A, 0x80));
    });
}

/// The two arrows between a slider and its figure, one small step up or down.
fn slider_steps(k: &Kit, p: &mut ChildSpawnerCommands, kind: SliderKind) {
    p.spawn((
        Node { position_type: PositionType::Absolute, left: k.px(-8.0), top: Val::ZERO, width: k.px(19.0), height: k.px(ROW), justify_content: JustifyContent::Center, ..k.column(2.0) },
        SliderSteps(kind),
        Visibility::Hidden,
    ))
    .with_children(|c| {
        for step in [1.0, -1.0] {
            c.spawn((look::lamp(k.art, false), Node { width: k.px(19.0), height: k.px(17.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() }, SettingsAction::StepSlider(kind, step))).with_children(|b| {
                let mut arrow = b.spawn(look::icon(k.art, k.s, "f_down", 11.0, look::WEB));
                if step > 0.0 {
                    arrow.insert(UiTransform::from_rotation(Rot2::PI));
                }
            });
        }
    });
}

/// The open list, at the value it belongs to (`at`).
fn spawn_list(commands: &mut Commands, k: &Kit, id: SettingsDropdownId, at: Rect, options: Vec<DropdownChoice>) -> Entity {
    let (unit, count) = (k.s.0, options.len().max(1) as f32);
    let (row, rim) = (ROW * unit, 8.0 * unit);
    let wide = (250.0 * unit).max(at.width() + 36.0 * unit);
    let want = count * row + 2.0 * rim;
    let (below, above) = (k.window.y - at.max.y - 14.0, at.min.y - 14.0);
    let up = below < want && above > below;
    let tall = want.min(if up { above } else { below });
    let seen = tall - 2.0 * rim;
    let most = (count * row - seen).max(0.0);
    // The chosen row is to be seen when the list opens.
    let chosen = options.iter().position(|o| o.selected).unwrap_or(0) as f32;
    let from = if (chosen + 1.0) * row > seen { (chosen * row - (seen - row) * 0.5).clamp(0.0, most) } else { 0.0 };

    let root = commands
        .spawn((
            Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
            GlobalZIndex(220),
            SettingsDropdownPopupRoot,
            ModernUiBlocksWorld,
        ))
        .id();
    commands.entity(root).with_children(|p| {
        // A click beside the list shuts it.
        p.spawn((interactive_btn(), Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, SettingsDropdownDismiss));
        let node = Node {
            position_type: PositionType::Absolute,
            left: Val::Px((at.min.x - 18.0 * unit).clamp(8.0, (k.window.x - wide - 8.0).max(8.0))),
            top: Val::Px(if up { at.min.y - tall - 6.0 } else { at.max.y + 6.0 }),
            width: Val::Px(wide),
            height: Val::Px(tall),
            padding: UiRect::vertical(Val::Px(rim)),
            border_radius: BorderRadius::all(k.px(3.0)),
            flex_direction: FlexDirection::Column,
            ..default()
        };
        p.spawn((k.sheet(250.0), interactive_btn())).insert(node).with_children(|l| {
            let list = l
                .spawn((Node { width: Val::Percent(100.0), height: Val::Percent(100.0), flex_direction: FlexDirection::Column, overflow: Overflow::scroll_y(), ..default() }, ScrollPosition(Vec2::new(0.0, from))))
                .with_children(|l| {
                    for (i, o) in options.into_iter().enumerate() {
                        k.line(l, ROW, o.selected, SettingsDropdownOption(id, i), |r| {
                            k.line_words(r, o.label, o.selected);
                        });
                    }
                })
                .id();
            let mut thumb = None;
            let thumb_h = (seen / (count * row) * seen).clamp(24.0_f32.min(seen), seen);
            if most > 0.5 {
                l.spawn((Node { position_type: PositionType::Absolute, right: k.px(5.0), top: Val::Px(rim), width: k.px(6.0), height: Val::Px(seen), ..default() }, BackgroundColor(look::TROUGH))).with_children(|t| {
                    let top = super::dropdown_thumb_top(from, most, seen, thumb_h);
                    thumb = Some(t.spawn((Node { position_type: PositionType::Absolute, top: Val::Px(top), width: Val::Percent(100.0), height: Val::Px(thumb_h), ..default() }, BackgroundColor(look::WEB), super::DropdownScrollThumb)).id());
                });
            }
            l.commands().entity(list).insert(super::DropdownScrollList { max_scroll: most, track_h: seen, thumb_h, thumb_entity: thumb });
        });
    });
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handle_at_the_end_can_be_taken_by_its_outer_half() {
        let (middle, size) = (Vec2::new(500.0, 40.0), Vec2::new(TRACK, 30.0));
        for x in [500.0, 500.0 + TRACK * 0.5 + 6.0, 500.0 - TRACK * 0.5 - 6.0] {
            assert!(on_slider(Vec2::new(x, 50.0), middle, size), "{x}");
        }
        assert!(!on_slider(Vec2::new(500.0 + TRACK * 0.5 + 9.0, 40.0), middle, size));
        assert!(!on_slider(Vec2::new(500.0, 57.0), middle, size));
    }

    #[test]
    fn settings_tabs_match_exact_original_five_tab_order() {
        assert_eq!(SettingsTab::ALL.len(), 5);
        assert_eq!(SettingsTab::default(), SettingsTab::Gameplay);
        assert_eq!(SettingsTab::ALL[0], SettingsTab::Gameplay);
        let labels: Vec<&str> = SettingsTab::ALL.iter().map(|t| t.label()).collect();
        assert_eq!(labels, vec!["Gameplay", "Video", "Audio", "Network", "World War II"]);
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

    /// Every page, with the settings as they are when the game is new.
    fn pages() -> Vec<(SettingsTab, [Vec<Group>; 3])> {
        let dir = std::env::temp_dir().join(format!("openallies_options_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let tex = crate::ui::tex::UiTextures::new(&dir, aa_ui::fs::DataRoot::expanded(&dir));
        let front = Front::new(&dir, tex.prefetch.clone(), None);
        let s = VisualSettings::default();
        let all = SettingsTab::ALL.into_iter().map(|t| (t, columns(t, &s, &front, UI_SCALE_RANGE.1))).collect();
        let _ = std::fs::remove_dir_all(&dir);
        all
    }

    fn is_note(r: &Row) -> bool {
        matches!(r, Row::Note(_))
    }

    #[test]
    fn every_setting_stands_on_the_pages_once() {
        let mut seen = std::collections::BTreeMap::<String, u32>::new();
        for (_, columns) in pages() {
            for row in columns.into_iter().flatten().flat_map(|(_, rows)| rows) {
                let id = match row {
                    Row::Switch { action, .. } => format!("{action:?}"),
                    Row::Choice(_, id) => format!("{id:?}"),
                    Row::Slider { kind, .. } => format!("{kind:?}"),
                    Row::Value(name, _) => name.to_string(),
                    Row::Note(_) => continue,
                };
                *seen.entry(id).or_default() += 1;
            }
        }
        assert!(seen.values().all(|n| *n == 1), "{seen:?}");
        // 54 switches, 9 lists (the three styles stand above), 15 sliders and the LAN name.
        assert_eq!(seen.len(), 54 + 9 + 15 + 1, "{seen:?}");
    }

    #[test]
    fn every_page_fits_between_the_style_and_the_buttons() {
        for (tab, columns) in pages() {
            for column in columns {
                let mut y = COLUMNS_TOP;
                for (i, (_, rows)) in column.iter().enumerate() {
                    y += HEADING + if i > 0 { APART } else { 0.0 };
                    y += rows.iter().map(|r| if is_note(r) { 60.0 } else { ROW }).sum::<f32>();
                }
                assert!(y <= 1080.0 - kit::FOOT, "{tab:?} reaches {y}");
            }
        }
    }

    #[test]
    fn figures_are_short() {
        assert_eq!(short(10.0), "10");
        assert_eq!(short(40.5), "40.5");
        assert_eq!(short(0.001), "0");
        assert_eq!(size_words((1920, 1080)), "1920 × 1080");
        assert_eq!(fps_words(0), "Uncapped");
        assert_eq!(fps_words(144), "144");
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
    fn video_advanced_holds_all_nine_of_the_original() {
        let (_, [_, _, third]) = pages().swap_remove(1);
        assert_eq!(third[0].0, "Advanced");
        assert_eq!(third[0].1.len(), 9);
    }

    #[test]
    fn slider_fraction_clamps_visual_settings_ranges() {
        let mut s = VisualSettings::default();
        assert!(apply_visual_slider(&mut s, SliderKind::ModernFov, 0.0, UI_SCALE_RANGE.1));
        assert_eq!(s.modern_fov_deg, MODERN_FOV_RANGE_DEG.0);
        assert!(apply_visual_slider(&mut s, SliderKind::ModernFov, 1.0, UI_SCALE_RANGE.1));
        assert_eq!(s.modern_fov_deg, MODERN_FOV_RANGE_DEG.1);
        assert!(apply_visual_slider(&mut s, SliderKind::UiScale, 0.0, UI_SCALE_RANGE.1));
        assert_eq!(s.ui_scale, UI_SCALE_RANGE.0);
        assert!(apply_visual_slider(&mut s, SliderKind::UiScale, 0.5, UI_SCALE_RANGE.1));
        assert!((s.ui_scale - 1.125).abs() <= 0.05);
        assert!(apply_visual_slider(&mut s, SliderKind::UiScale, 1.0, UI_SCALE_RANGE.1));
        assert_eq!(s.ui_scale, UI_SCALE_RANGE.1);
        // The slider ends at what the window has room for.
        assert!(apply_visual_slider(&mut s, SliderKind::UiScale, 1.0, 1.25));
        assert_eq!(s.ui_scale, 1.25);
        assert!(apply_visual_slider(&mut s, SliderKind::Brightness, -0.5, UI_SCALE_RANGE.1));
        assert_eq!(s.brightness, BRIGHTNESS_RANGE.0);
        assert!(apply_visual_slider(&mut s, SliderKind::Brightness, 2.0, UI_SCALE_RANGE.1));
        assert_eq!(s.brightness, BRIGHTNESS_RANGE.1);
        assert!(!apply_visual_slider(&mut s, SliderKind::AudioMain, 0.5, UI_SCALE_RANGE.1));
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
