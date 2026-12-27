//! The options dialog (`OptionsDialog`, `.\Source\K2ui\Shared\OptionsDialog.cpp`).
//!
//! * Created once at UI setup (`0x5C5E97`): ctor `0x67B110`
//!   (`UI/Shared/options_dialog.tgi:OptionsDialog`, registered) creates the
//!   pages GamePlay `0x6769F0`, Video `0x6772F0`, Audio `0x677630`, Network
//!   `0x677B80` and, when its TGI loads, MetaGame `0x9444C0`
//!   (`MetaGame/UI/metagame_options_page.tgi:MetaGamePage`); it registers
//!   `OptionsOK` `0x6768D0`, `OptionsCancel` `0x674430`, `OptionsDefaults`
//!   `0x674480`, `OptionsDefaultsConfirm` `0x6793B0` and
//!   `OptionsPanelSelectTab` `0x6749D0`.
//! * Init `0x6788E0`: one tab toggle per page (`0x5F3190`, client
//!   "Client", command `"OptionsPanelSelectTab " + tab name`), the pages'
//!   CreateChildren, AddTabPage `0x5DF6C0` (toggle, then page; the toggle
//!   joins the radio group), SelectTab(GamePlay) `0x5DF250`, then the OK,
//!   Cancel and Defaults push buttons.
//! * Show `0x6792A0`: re-show (close when active), ShowDialog, and select
//!   the named tab when one is given; activation `0x6743E0` runs every
//!   page's ReadSettings.
//! * OK: every page's Apply, close (unless the video page keeps the dialog
//!   open), save the UVars. Cancel: every page's Cancel, close. Defaults:
//!   a confirmation box (`ui_game_confirm_reset_options`), then every
//!   page's Defaults (controls only).
//!
//! Layout comes from data only. Engine services the port does not have are
//! inputs: the display modes (the original enumerates D3D modes,
//! `0x675110`), the camera zoom limits (`camera+0x20C/+0x210`), the game
//! speed state (`0x76B2F0`); a display mode change cannot be made by this
//! renderer, so it takes the native failure path
//! (`failed_to_change_resolution`, revert).

use crate::controls::{self as k, SliderCallback, SliderFormat};
use crate::layout::parse_bounds;
use crate::message_box::{MessageBoxRequest, SHARED};
use crate::state::widget_flag as wf;
use crate::ui::Ui;
use crate::ve::{Justify, VeKind, ViewElement};
use crate::widget::{Widget, WidgetClass as C};

pub const DIALOG: &str = "UI/Shared/options_dialog.tgi:OptionsDialog";
pub const METAGAME_FILE: &str = "MetaGame/UI/metagame_options_page.tgi";
/// Path of the connected dialog.
pub const PATH: &str = "Root/OptionsDialog";

/// Style mode for OpenAllies UI / Graphics / Camera POV in the native Legacy Options dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenAlliesStyle {
    #[default]
    Modern,
    Legacy,
}

impl OpenAlliesStyle {
    pub fn as_param(self) -> &'static str {
        match self {
            Self::Modern => "modern",
            Self::Legacy => "legacy",
        }
    }

    pub fn from_param(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "modern" => Some(Self::Modern),
            "legacy" => Some(Self::Legacy),
            _ => None,
        }
    }
}

/// Primary window presentation mode for OpenAllies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenAlliesWindowMode {
    #[default]
    Windowed,
    Borderless,
    Fullscreen,
}

impl OpenAlliesWindowMode {
    pub fn as_param(self) -> &'static str {
        match self {
            Self::Windowed => "windowed",
            Self::Borderless => "borderless",
            Self::Fullscreen => "fullscreen",
        }
    }

    pub fn from_param(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "windowed" => Some(Self::Windowed),
            "borderless" => Some(Self::Borderless),
            "fullscreen" => Some(Self::Fullscreen),
            _ => None,
        }
    }
}

/// Legacy HUD aspect ratio mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenAlliesLegacyAspect {
    #[default]
    Pillarbox4x3,
    Stretch,
}

impl OpenAlliesLegacyAspect {
    pub fn as_param(self) -> &'static str {
        match self {
            Self::Pillarbox4x3 => "pillarbox",
            Self::Stretch => "stretch",
        }
    }

    pub fn from_param(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pillarbox" => Some(Self::Pillarbox4x3),
            "stretch" => Some(Self::Stretch),
            _ => None,
        }
    }
}

/// Modern Graphics quality preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenAlliesQuality {
    Low,
    Medium,
    High,
    #[default]
    Ultra,
}

impl OpenAlliesQuality {
    pub fn as_param(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Ultra => "ultra",
        }
    }

    pub fn from_param(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "ultra" => Some(Self::Ultra),
            _ => None,
        }
    }
}

/// Modern anti-aliasing mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenAlliesAaMode {
    Off,
    Fxaa,
    #[default]
    Smaa,
    Msaa4x,
}

impl OpenAlliesAaMode {
    pub fn as_param(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Fxaa => "fxaa",
            Self::Smaa => "smaa",
            Self::Msaa4x => "msaa4x",
        }
    }

    pub fn from_param(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "fxaa" => Some(Self::Fxaa),
            "smaa" => Some(Self::Smaa),
            "msaa4x" => Some(Self::Msaa4x),
            _ => None,
        }
    }
}

/// All 20 OpenAllies visual, display, camera, graphics, and UI settings exposed
/// through 100% native Legacy `.tgi` widgets in `OptionsDialog`.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenAlliesSettings {
    pub ui: OpenAlliesStyle,
    pub graphics: OpenAlliesStyle,
    pub camera_pov: OpenAlliesStyle,
    pub window_mode: OpenAlliesWindowMode,
    pub fps_limit: u32,
    pub legacy_hud_aspect: OpenAlliesLegacyAspect,
    pub graphics_preset: OpenAlliesQuality,
    pub aa_mode: OpenAlliesAaMode,
    pub vsync: bool,
    pub brightness: f32,
    pub dynamic_shadows: bool,
    pub ssao: bool,
    pub bloom: bool,
    pub night_lights: bool,
    pub ray_tracing_reflections: bool,
    pub volumetric_atmosphere: bool,
    pub wasd_camera_pan: bool,
    pub clamp_mouse: bool,
    pub modern_fov_deg: f32,
    pub ui_scale: f32,
}

impl Default for OpenAlliesSettings {
    fn default() -> Self {
        Self {
            ui: OpenAlliesStyle::Modern,
            graphics: OpenAlliesStyle::Modern,
            camera_pov: OpenAlliesStyle::Modern,
            window_mode: OpenAlliesWindowMode::Windowed,
            fps_limit: 0,
            legacy_hud_aspect: OpenAlliesLegacyAspect::Pillarbox4x3,
            graphics_preset: OpenAlliesQuality::Ultra,
            aa_mode: OpenAlliesAaMode::Smaa,
            vsync: false,
            brightness: 1.0,
            dynamic_shadows: true,
            ssao: true,
            bloom: true,
            night_lights: true,
            ray_tracing_reflections: true,
            volumetric_atmosphere: true,
            wasd_camera_pan: true,
            clamp_mouse: false,
            modern_fov_deg: 40.0,
            ui_scale: 1.0,
        }
    }
}

impl OpenAlliesSettings {
    pub const fn all_modern(&self) -> bool {
        matches!(self.ui, OpenAlliesStyle::Modern)
            && matches!(self.graphics, OpenAlliesStyle::Modern)
            && matches!(self.camera_pov, OpenAlliesStyle::Modern)
    }

    pub const fn all_legacy(&self) -> bool {
        matches!(self.ui, OpenAlliesStyle::Legacy)
            && matches!(self.graphics, OpenAlliesStyle::Legacy)
            && matches!(self.camera_pov, OpenAlliesStyle::Legacy)
    }

    pub fn apply_quality_preset(&mut self, preset: OpenAlliesQuality) {
        self.graphics_preset = preset;
        match preset {
            OpenAlliesQuality::Low => {
                self.ray_tracing_reflections = false;
                self.ssao = false;
                self.bloom = false;
                self.dynamic_shadows = true;
                self.night_lights = true;
                self.volumetric_atmosphere = false;
                self.aa_mode = OpenAlliesAaMode::Off;
            }
            OpenAlliesQuality::Medium => {
                self.ray_tracing_reflections = false;
                self.ssao = false;
                self.bloom = true;
                self.dynamic_shadows = true;
                self.night_lights = true;
                self.volumetric_atmosphere = true;
                self.aa_mode = OpenAlliesAaMode::Fxaa;
            }
            OpenAlliesQuality::High | OpenAlliesQuality::Ultra => {
                self.ray_tracing_reflections = true;
                self.ssao = true;
                self.bloom = true;
                self.dynamic_shadows = true;
                self.night_lights = true;
                self.volumetric_atmosphere = true;
                self.aa_mode = OpenAlliesAaMode::Smaa;
            }
        }
    }
}

/// Pending synchronization update from the native Legacy Options dialog to the host renderer.
#[derive(Clone, Debug, PartialEq)]
pub enum OpenAlliesUpdate {
    /// Live preview while the dialog stays open (keeps UI/window/aspect stable until OK).
    Preview(OpenAlliesSettings),
    /// Committed on OK: apply all fields (including UI mode & window mode) and persist to disk.
    Apply(OpenAlliesSettings),
    /// Reverted on Cancel: restore pre-open snapshot without saving.
    Revert(OpenAlliesSettings),
}

/// What the caller has to do after a dialog command.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// The dialog closed.
    Closed,
    /// OK: persist the same [`Ui::uvars`] (`0x4B3610` to User/UVars.tgi in the
    /// original).
    Save,
    /// Live channel volume (`0x7453A0`): 0 = 2D, 1 = 3D, 2 = music,
    /// 3 = speech, 4 = main.
    Volume { channel: u8, value: f32 },
    /// Play a test sound by audio IDS.
    PlaySound(String),
    /// `camera->0x7005F0(zoom)`.
    CameraZoom(f32),
    /// Game speed change message (`0x60D0B0`).
    GameSpeed(f32),
    /// `OptionsHotkeySelect`: load the hotkey configuration.
    HotkeyConfiguration(String),
    /// LAN nickname (`0x41E3B0`).
    Nickname(String),
    /// Video resolution change (`ResolutionX` x `ResolutionY`).
    Resolution(i32, i32),
}

/// (tab name, page widget segment, tab button segment).
const PAGES: [(&str, &str, &str); 5] = [
    ("Gameplay", "GamePlayPage", "ShowGameplayButton"),
    ("Video", "VideoPage", "ShowVideoButton"),
    ("Audio", "AudioPage", "ShowAudioButton"),
    ("Network", "NetworkPage", "ShowNetworkButton"),
    ("MetaGame", "MetaGamePage", "ShowMetaGameButton"),
];

/// Toggles mapped directly (or inverted) to a UVar: (path below the
/// dialog, variable, inverted).
const TOGGLES: &[(&str, &str, bool)] = &[
    ("GamePlayPage/UIOptionsPanel/ToggleCameraRotate", "CameraRotate", false),
    ("GamePlayPage/UIOptionsPanel/ToggleToolTips", "UIToolTipsShow", false),
    ("GamePlayPage/UIOptionsPanel/ToggleConfirmationDialog", "UIMessageBoxConfirmation", false),
    ("GamePlayPage/UIOptionsPanel/ToggleStructureAutoPlace", "UIStructureAutoPlacement", false),
    ("GamePlayPage/UIOptionsPanel/ToggleShowVFXObjectName", "ViewShowVFXObjectName", false),
    ("GamePlayPage/MessageOptionsPanel/ToggleEventFilterSiege", "UIEventFilterSiege", false),
    ("GamePlayPage/MessageOptionsPanel/ToggleEventFilterEngagement", "UIEventFilterEngagement", false),
    ("GamePlayPage/MessageOptionsPanel/ToggleEventFilterEngagementAudioOnly", "UIEventFilterEngagementMessages", true),
    ("GamePlayPage/MessageOptionsPanel/ToggleEventFilterProduction", "UIEventFilterProduction", false),
    ("GamePlayPage/MapOptionsPanel/ToggleDamageNumbers", "ViewShowDamage", false),
    ("GamePlayPage/MapOptionsPanel/ToggleZoneSupply", "ViewShowZoneFriendlySupply", false),
    ("GamePlayPage/MapOptionsPanel/ToggleElapsedGameTime", "ViewShowElapsedGameTime", false),
    ("VideoPage/GraphicsOptionsPanel/ToggleRenderFootsteps", "RenderDrawFootsteps", false),
    ("VideoPage/GraphicsOptionsPanel/ToggleTerrainHighQuality", "TerrainExtraQuality", false),
    ("VideoPage/GraphicsOptionsPanel/ToggleTerrainTrilinearFiltering", "TerrainTrilinearFilter", false),
    ("VideoPage/GraphicsOptionsPanel/ToggleRenderUnitFog", "UnitFogSimplified", true),
    ("VideoPage/GraphicsOptionsPanel/ToggleRenderHighQualityTextures", "RendererUseHighQualityTextures", false),
    ("VideoPage/GraphicsOptionsPanel/ToggleRenderDecals", "PerformanceDisableDecals", true),
    ("AudioPage/SoundsFilterOptionsPanel/ToggleUnitAcknowledgement", "UnitAcknowledgement", false),
    ("AudioPage/SoundsFilterOptionsPanel/ToggleChatSounds", "UIEventFilterChatSound", false),
    ("NetworkPage/InternetOptionsPanel/NetworkReportGameInProgressToggle", "NetworkReportGameInProgress", false),
    ("NetworkPage/ChatOptionsPanel/ToggleMessageFilterBuddy", "UIMessageFilterBuddy", false),
    ("NetworkPage/ChatOptionsPanel/ToggleMessageFilterChat", "UIMessageFilterChat", false),
    ("NetworkPage/ChatOptionsPanel/ToggleMessageFilterAFK", "UIMessageFilterAFK", false),
    ("NetworkPage/ChatOptionsPanel/ToggleMessageFilterPlayerJoinLeave", "UIMessageFilterPlayerJoinLeave", false),
    ("NetworkPage/InternetGameBrowserOptionsPanel/NetworkGamesDifferentVersionToggle", "NetworkFilterSameVersion", true),
    ("NetworkPage/InternetGameBrowserOptionsPanel/NetworkGamesDifferentGroupRoomToggle", "NetworkFilterSameGroupRoom", true),
    ("NetworkPage/InternetGameBrowserOptionsPanel/NetworkGamesFullGamesToggle", "NetworkFilterFullGames", true),
    ("NetworkPage/InternetGameBrowserOptionsPanel/NetworkGamesInProgressToggle", "NetworkFilterPlayingGames", true),
    ("NetworkPage/InternetGameBrowserOptionsPanel/NetworkGamesDifferentLanguageToggle", "NetworkFilterSameLanguage", true),
    ("NetworkPage/InternetGameBrowserOptionsPanel/NetworkAutoRefreshToggle", "NetworkAutoRefresh", false),
    ("MetaGamePage/MetaGameMessagePanel/ToggleMessageFilterMetaGameGeneric", "UIMessageFilterMetaGameGeneric", false),
    ("MetaGamePage/MetaGameMessagePanel/ToggleMessageFilterMetaGameMovement", "UIMessageFilterMetaGameMovement", false),
    ("MetaGamePage/MetaGameMessagePanel/ToggleMessageFilterMetaGamePurchases", "UIMessageFilterMetaGamePurchases", false),
    ("MetaGamePage/MetaGameMessagePanel/ToggleMessageFilterMetaGameBattles", "UIMessageFilterMetaGameBattles", false),
    ("MetaGamePage/MetaGameOptionsPanel/ToggleMetaGameShowVFXMovement", "MetaGameViewShowVFXMovement", false),
    ("MetaGamePage/MetaGameOptionsPanel/ToggleMetaGameShowVFXObjectName", "MetaGameViewShowVFXObjectName", false),
    ("MetaGamePage/MetaGameOptionsPanel/ToggleMetaGameShowVFXArrows", "MetaGameViewShowVFXArrows", false),
    ("MetaGamePage/MetaGameOptionsPanel/ToggleMetaGameShowUIHelpPopup", "MetaGameUIShowHelpPopup", false),
    ("MetaGamePage/MetaGameOptionsPanel/ToggleMetaGameFastMGAI", "MetaGameUIFastMGAI", false),
    ("MetaGamePage/MetaGameOptionsPanel/ToggleMetaGameComputerQuickBattle", "MetaGameUIComputerQuickBattle", false),
    ("MetaGamePage/MetaGameOptionsPanel/ToggleMetaGamePurchaseConfirm", "MetaGameUIPurchaseConfirm", false),
];

/// Sliders mapped to a UVar: (path, variable, integer).
const SLIDERS: &[(&str, &str, bool)] = &[
    ("GamePlayPage/MessageLogOptionsPanel/MessageLogMaximumLinesSlider", "UIMessageLogMaximumLines", true),
    ("GamePlayPage/MessageLogOptionsPanel/MessageLogFadeTimeSlider", "UIMessageLogFadeTime", true),
    ("VideoPage/GraphicsOptionsPanel/RenderLODShadowsSlider", "RenderLODShadows", true),
    ("VideoPage/GraphicsOptionsPanel/ParticlesSlider", "ParticleGeneratePCG", false),
    ("AudioPage/VolumeOptionsPanel/AudioMainVolumeSlider", "AudioMainVolume", false),
    ("AudioPage/VolumeOptionsPanel/AudioFXVolumeSlider", "Audio2DVolume", false),
    ("AudioPage/VolumeOptionsPanel/AudioSpeechVolumeSlider", "AudioSpeechVolume", false),
    ("AudioPage/VolumeOptionsPanel/AudioMusicVolumeSlider", "AudioMusicVolume", false),
    ("NetworkPage/ChatOptionsPanel/NetworkAFKTimeSlider", "AFKTime", true),
    ("NetworkPage/InternetGameBrowserOptionsPanel/NetworkRefreshTimeSlider", "NetworkRefreshTime", true),
];

/// The graphics preset variables (`0x67BE90` compares them all).
const PRESET_VARS: [&str; 9] = [
    "TerrainTrilinearFilter",
    "TerrainQuadSize",
    "TerrainExtraQuality",
    "RenderLODShadows",
    "ParticleGeneratePCG",
    "RenderDrawFootsteps",
    "UnitFogSimplified",
    "RendererUseHighQualityTextures",
    "PerformanceDisableDecals",
];

const GAMEPLAY: &str = "GamePlayPage";
const HOTKEY_DD: &str = "GamePlayPage/GameSpeedOptionsPanel/DropDownHotkeySelect";
const GAMESPEED: &str = "GamePlayPage/GameSpeedOptionsPanel/GameSpeedSlider";
const CAMSCROLL: &str = "GamePlayPage/CameraOptionsPanel/CameraScrollSlider";
const CAMZOOM: &str = "GamePlayPage/CameraOptionsPanel/CameraZoomSlider";
const ENGAGEMENT: &str = "GamePlayPage/MessageOptionsPanel/ToggleEventFilterEngagement";
const AUDIO_ONLY: &str = "GamePlayPage/MessageOptionsPanel/ToggleEventFilterEngagementAudioOnly";
const VFX_NAMES: &str = "GamePlayPage/UIOptionsPanel/ToggleShowVFXObjectName";
const RES_DD: &str = "VideoPage/ResolutionOptionsPanel/DropDownResolution";
const PRESET_DD: &str = "VideoPage/ResolutionOptionsPanel/DropDownGraphicsPreset";
const DOUBLE_DENSITY: &str = "VideoPage/GraphicsOptionsPanel/ToggleTerrainDoubleDensity";
const LOD: &str = "VideoPage/GraphicsOptionsPanel/RenderLODShadowsSlider";
const PARTICLES: &str = "VideoPage/GraphicsOptionsPanel/ParticlesSlider";
const VOL_MAIN: &str = "AudioPage/VolumeOptionsPanel/AudioMainVolumeSlider";
const VOL_FX: &str = "AudioPage/VolumeOptionsPanel/AudioFXVolumeSlider";
const VOL_SPEECH: &str = "AudioPage/VolumeOptionsPanel/AudioSpeechVolumeSlider";
const VOL_MUSIC: &str = "AudioPage/VolumeOptionsPanel/AudioMusicVolumeSlider";
const CONNECTION_DD: &str = "NetworkPage/InternetOptionsPanel/NetworkConnectionDropdown";
const NICKNAME: &str = "NetworkPage/LANOptionsPanel/NetworkLanNicknameEditbox";
const AFK: &str = "NetworkPage/ChatOptionsPanel/NetworkAFKTimeSlider";
const AUTO_REFRESH: &str = "NetworkPage/InternetGameBrowserOptionsPanel/NetworkAutoRefreshToggle";
const REFRESH_TIME: &str = "NetworkPage/InternetGameBrowserOptionsPanel/NetworkRefreshTimeSlider";

// Native OpenAllies widgets injected into the empty bays of VideoPage and GamePlayPage.
#[cfg(test)]
const OA_VIDEO_PANEL: &str = "VideoPage/OpenAlliesOptionsPanel";
#[cfg(test)]
const OA_GAMEPLAY_PANEL: &str = "GamePlayPage/OpenAlliesGameplayPanel";
const OA_STYLE_PRESET_DD: &str = "VideoPage/OpenAlliesOptionsPanel/DropDownOaStylePreset";
const OA_UI_MODE_DD: &str = "VideoPage/OpenAlliesOptionsPanel/DropDownOaUiMode";
const OA_GRAPHICS_MODE_DD: &str = "VideoPage/OpenAlliesOptionsPanel/DropDownOaGraphicsMode";
const OA_CAMERA_POV_DD: &str = "VideoPage/OpenAlliesOptionsPanel/DropDownOaCameraPov";
const OA_WINDOW_MODE_DD: &str = "VideoPage/OpenAlliesOptionsPanel/DropDownOaWindowMode";
const OA_FULLSCREEN_TOGGLE: &str = "VideoPage/OpenAlliesOptionsPanel/ToggleOaFullscreen";
const OA_FPS_LIMIT_DD: &str = "VideoPage/OpenAlliesOptionsPanel/DropDownOaFpsLimit";
const OA_LEGACY_ASPECT_DD: &str = "VideoPage/OpenAlliesOptionsPanel/DropDownOaLegacyAspect";
const OA_QUALITY_DD: &str = "VideoPage/OpenAlliesOptionsPanel/DropDownOaQuality";
const OA_AA_DD: &str = "VideoPage/OpenAlliesOptionsPanel/DropDownOaAntiAliasing";
const OA_VSYNC_TOGGLE: &str = "VideoPage/OpenAlliesOptionsPanel/ToggleOaVsync";
const OA_BRIGHTNESS_SLIDER: &str = "VideoPage/OpenAlliesOptionsPanel/OaBrightnessSlider";
const OA_DYNAMIC_SHADOWS_TOGGLE: &str = "VideoPage/OpenAlliesOptionsPanel/ToggleOaDynamicShadows";
const OA_SSAO_TOGGLE: &str = "VideoPage/OpenAlliesOptionsPanel/ToggleOaSsao";
const OA_BLOOM_TOGGLE: &str = "VideoPage/OpenAlliesOptionsPanel/ToggleOaBloom";
const OA_NIGHT_LIGHTS_TOGGLE: &str = "VideoPage/OpenAlliesOptionsPanel/ToggleOaNightLights";
const OA_REFLECTIONS_TOGGLE: &str = "VideoPage/OpenAlliesOptionsPanel/ToggleOaReflections";
const OA_ATMOSPHERE_TOGGLE: &str = "VideoPage/OpenAlliesOptionsPanel/ToggleOaAtmosphere";
const OA_UI_SCALE_SLIDER: &str = "GamePlayPage/OpenAlliesGameplayPanel/OaUiScaleSlider";
const OA_WASD_PAN_TOGGLE: &str = "GamePlayPage/OpenAlliesGameplayPanel/ToggleOaWasdCameraPan";
const OA_CLAMP_MOUSE_TOGGLE: &str = "GamePlayPage/OpenAlliesGameplayPanel/ToggleOaClampMouse";
const OA_MODERN_FOV_SLIDER: &str = "GamePlayPage/OpenAlliesGameplayPanel/OaModernFovSlider";

const OA_BRIGHTNESS_PCT_RANGE: (f32, f32) = (50.0, 150.0);
const OA_MODERN_FOV_RANGE: (f32, f32) = (32.0, 55.0);
const OA_UI_SCALE_PCT_RANGE: (f32, f32) = (75.0, 150.0);

fn p(rel: &str) -> String {
    format!("{PATH}/{rel}")
}

// factories (all children reg=0)
fn panel(name: &str) -> Widget {
    Widget::new(C::Panel, name, false)
}
fn label(name: &str) -> Widget {
    Widget::new(C::Label, name, false)
}
/// `0x5DEE40(&name, 0, callback, 0, formatter)`.
fn slider(name: &str, cb: SliderCallback, fmt: SliderFormat) -> Widget {
    let mut s = Widget::composite(C::SliderAdvanced, name, false);
    if let Some(x) = s.slider_mut() {
        x.callback = cb;
        if let Some(a) = &mut x.advanced {
            a.2 = fmt;
        }
    }
    s
}
/// `0x5DEED0(&name, 0, &command, 0, formatter)`.
fn command_slider(name: &str, cmd: &str, fmt: SliderFormat) -> Widget {
    slider(name, SliderCallback::Command(cmd.to_string()), fmt)
}
/// `0x5D6100(&name, 0, &command)`.
fn dropdown(name: &str, cmd: &str) -> Widget {
    let mut d = Widget::composite(C::DropDown, name, false);
    if let Some(k::Control::DropDown(x)) = d.control.as_deref_mut() {
        x.command = Some(cmd.to_string());
    }
    d
}
/// `0x5F3080` (no command, no client), `0x5F3160` (command), `0x5F3140`
/// (client), `0x5F3190` (command and client).
fn toggle(name: &str, cmd: Option<&str>, client: bool) -> Widget {
    let mut t = Widget::new(C::ToggleButton, name, false);
    t.command = cmd.map(str::to_string);
    if client {
        t.add_child(Widget::new(C::Static, "Client", false));
    }
    t
}
fn with(mut w: Widget, children: Vec<Widget>) -> Widget {
    for c in children {
        w.add_child(c);
    }
    w
}

/// GamePlayPage CreateChildren (`0x679C70`).
fn gameplay_page(siege: bool) -> Widget {
    let mut message_toggles = Vec::new();
    if siege {
        message_toggles.push(toggle("ToggleEventFilterSiege", None, false));
    }
    message_toggles.push(toggle("ToggleEventFilterEngagement", Some("OptionsRefreshEngagementAudioOnly"), false));
    message_toggles.push(toggle("ToggleEventFilterEngagementAudioOnly", None, false));
    message_toggles.push(toggle("ToggleEventFilterProduction", None, false));
    with(
        panel(GAMEPLAY),
        vec![
            with(
                panel("MessageLogOptionsPanel"),
                vec![
                    slider("MessageLogMaximumLinesSlider", SliderCallback::None, SliderFormat::Rounded),
                    slider("MessageLogFadeTimeSlider", SliderCallback::None, SliderFormat::FastSlow),
                ],
            ),
            with(
                panel("CameraOptionsPanel"),
                vec![
                    slider("CameraScrollSlider", SliderCallback::None, SliderFormat::SlowFast),
                    slider("CameraZoomSlider", SliderCallback::Notify, SliderFormat::InOut),
                ],
            ),
            with(
                panel("GameSpeedOptionsPanel"),
                vec![
                    slider("GameSpeedSlider", SliderCallback::Notify, SliderFormat::GameSpeed),
                    dropdown("DropDownHotkeySelect", "OptionsHotkeySelect %s"),
                ],
            ),
            with(
                panel("UIOptionsPanel"),
                vec![
                    toggle("ToggleCameraRotate", None, false),
                    toggle("ToggleToolTips", None, false),
                    toggle("ToggleConfirmationDialog", None, false),
                    toggle("ToggleStructureAutoPlace", None, false),
                    toggle("ToggleShowVFXObjectName", None, false),
                ],
            ),
            with(panel("MessageOptionsPanel"), message_toggles),
            with(
                panel("MapOptionsPanel"),
                vec![
                    toggle("ToggleDamageNumbers", None, false),
                    toggle("ToggleZoneSupply", None, false),
                    toggle("ToggleElapsedGameTime", None, false),
                ],
            ),
            label("MessageLogTitle"),
            label("CameraTitle"),
            label("GameTitle"),
            label("UITitle"),
            label("MessagesTitle"),
            label("MapTitle"),
        ],
    )
}

/// VideoPage CreateChildren (`0x67A830`).
fn video_page() -> Widget {
    let t = |n: &str| toggle(n, Some("OptionsChangeDropDown"), false);
    with(
        panel("VideoPage"),
        vec![
            with(
                panel("ResolutionOptionsPanel"),
                vec![
                    dropdown("DropDownResolution", "OptionsVideoChange"),
                    dropdown("DropDownGraphicsPreset", "OptionsGraphicsPreset %s"),
                ],
            ),
            with(
                panel("GraphicsOptionsPanel"),
                vec![
                    t("ToggleRenderFootsteps"),
                    t("ToggleTerrainHighQuality"),
                    t("ToggleTerrainDoubleDensity"),
                    t("ToggleTerrainTrilinearFiltering"),
                    command_slider("RenderLODShadowsSlider", "OptionsChangeDropDown", SliderFormat::NoneHigh),
                    command_slider("ParticlesSlider", "OptionsChangeDropDown", SliderFormat::NoneFull),
                    t("ToggleRenderUnitFog"),
                    t("ToggleRenderHighQualityTextures"),
                    t("ToggleRenderDecals"),
                ],
            ),
            label("BasicTitle"),
            label("AdvancedTitle"),
        ],
    )
}

/// AudioPage CreateChildren (`0x677740`).
fn audio_page() -> Widget {
    let s = |n: &str| slider(n, SliderCallback::Notify, SliderFormat::Default);
    with(
        panel("AudioPage"),
        vec![
            with(
                panel("VolumeOptionsPanel"),
                vec![s("AudioMainVolumeSlider"), s("AudioFXVolumeSlider"), s("AudioSpeechVolumeSlider"), s("AudioMusicVolumeSlider")],
            ),
            with(
                panel("SoundsFilterOptionsPanel"),
                vec![toggle("ToggleUnitAcknowledgement", None, false), toggle("ToggleChatSounds", None, false)],
            ),
            label("VolumeTitle"),
            label("SoundsTitle"),
        ],
    )
}

/// NetworkPage CreateChildren (`0x677D40`).
fn network_page() -> Widget {
    with(
        panel("NetworkPage"),
        vec![
            with(
                panel("InternetOptionsPanel"),
                vec![
                    dropdown("NetworkConnectionDropdown", "OptionsNetworkSelectConnection %s"),
                    toggle("NetworkReportGameInProgressToggle", None, true),
                ],
            ),
            with(panel("LANOptionsPanel"), vec![Widget::composite(C::Editbox, "NetworkLanNicknameEditbox", false)]),
            with(
                panel("ChatOptionsPanel"),
                vec![
                    command_slider("NetworkAFKTimeSlider", "", SliderFormat::Rounded),
                    toggle("ToggleMessageFilterBuddy", None, false),
                    toggle("ToggleMessageFilterChat", None, false),
                    toggle("ToggleMessageFilterAFK", None, false),
                    toggle("ToggleMessageFilterPlayerJoinLeave", None, false),
                ],
            ),
            with(
                panel("InternetGameBrowserOptionsPanel"),
                vec![
                    toggle("NetworkGamesDifferentVersionToggle", None, true),
                    toggle("NetworkGamesDifferentGroupRoomToggle", None, true),
                    toggle("NetworkGamesFullGamesToggle", None, true),
                    toggle("NetworkGamesInProgressToggle", None, true),
                    toggle("NetworkGamesDifferentLanguageToggle", None, true),
                    toggle("NetworkAutoRefreshToggle", Some("OptionsNetworkToggleAutoRefresh"), true),
                    command_slider("NetworkRefreshTimeSlider", "", SliderFormat::Rounded),
                ],
            ),
            label("InternetTitle"),
            label("LANTitle"),
            label("ChatTitle"),
            label("GameBrowserTitle"),
        ],
    )
}

/// MetaGamePage CreateChildren (`0x943F20`).
fn metagame_page() -> Widget {
    let t = |n: &str| toggle(n, None, false);
    with(
        Widget::new(C::Panel, &format!("{METAGAME_FILE}:MetaGamePage"), false),
        vec![
            label("MetaGameOptionsTitle"),
            label("MetaGameMessageTitle"),
            with(
                panel("MetaGameMessagePanel"),
                vec![
                    t("ToggleMessageFilterMetaGameGeneric"),
                    t("ToggleMessageFilterMetaGameMovement"),
                    t("ToggleMessageFilterMetaGamePurchases"),
                    t("ToggleMessageFilterMetaGameBattles"),
                ],
            ),
            with(
                panel("MetaGameOptionsPanel"),
                vec![
                    t("ToggleMetaGameShowVFXMovement"),
                    t("ToggleMetaGameShowVFXObjectName"),
                    t("ToggleMetaGameShowVFXArrows"),
                    t("ToggleMetaGameShowUIHelpPopup"),
                    t("ToggleMetaGameFastMGAI"),
                    t("ToggleMetaGameComputerQuickBattle"),
                    t("ToggleMetaGamePurchaseConfirm"),
                ],
            ),
        ],
    )
}

pub struct Options {
    /// Display modes (width, height, bpp) the renderer offers.
    pub video_modes: Vec<(i32, i32, i32)>,
    /// The current display mode (width, height).
    pub current_mode: (i32, i32),
    /// Camera zoom limits (`camera+0x20C/+0x210`), when a camera exists.
    pub camera_zoom_range: Option<(f32, f32)>,
    /// Adjustable game speed (min, max, value) while a game allows it
    /// (`0x76B2F0`); `None` disables the slider.
    pub game_speed: Option<(f32, f32, f32)>,
    /// LAN nickname (`[0xB39D04]+0x2C`).
    pub nickname: String,
    /// Network connection type IDS (`[0xB39D04]+0xA4`).
    pub connection: String,
    /// Current OpenAllies visual/display/camera/UI settings mirrored into native Legacy controls.
    pub openallies: OpenAlliesSettings,
    /// Snapshot of `openallies` captured at `show()` so Cancel restores cleanly.
    live_openallies: OpenAlliesSettings,
    /// Pending update emitted for the host (`aa-bevy`) to apply/preview/revert `VisualSettings`.
    openallies_update: Option<OpenAlliesUpdate>,
    widget: Option<Widget>,
    open: bool,
    has_metagame: bool,
    /// Current page (`+0xA8`).
    current: usize,
    /// VideoPage `+0xAC` (resolution changed).
    resolution_dirty: bool,
    /// AudioPage `+0xA0..+0xAC`: live volumes at ReadSettings (main, 2D,
    /// speech, music).
    live: [f32; 4],
    /// CameraZoom / GameSpeed values at ReadSettings, restored on Cancel.
    live_zoom: f32,
    live_speed: Option<f32>,
    /// `+0xFC` close on OK.
    close_on_ok: bool,
    /// AudioPage LoadData `0x67C730`: `fx_test`, `speech_test` sound IDS.
    fx_test: String,
    speech_test: String,
    pub diagnostics: Vec<String>,
}

impl Options {
    pub fn new(_ui: &mut Ui) -> Self {
        Options {
            video_modes: Vec::new(),
            current_mode: (0, 0),
            camera_zoom_range: None,
            game_speed: None,
            nickname: String::new(),
            connection: String::new(),
            openallies: OpenAlliesSettings::default(),
            live_openallies: OpenAlliesSettings::default(),
            openallies_update: None,
            widget: None,
            open: false,
            has_metagame: false,
            current: 0,
            resolution_dirty: false,
            live: [0.0; 4],
            live_zoom: 1.0,
            live_speed: None,
            close_on_ok: true,
            fx_test: String::new(),
            speech_test: String::new(),
            diagnostics: Vec::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Name of the currently selected options tab (`"Gameplay"`, `"Video"`, `"Audio"`, `"Network"`, `"MetaGame"`).
    pub fn current_tab(&self) -> &'static str {
        PAGES.get(self.current).map_or("Gameplay", |p| p.0)
    }

    /// Take the latest pending OpenAllies update produced by widget interaction, OK, or Cancel.
    pub fn take_openallies_update(&mut self) -> Option<OpenAlliesUpdate> {
        self.openallies_update.take()
    }

    fn avar_flag(ui: &Ui, name: &str, code_default: bool) -> bool {
        ui.avars.flag(name).unwrap_or(code_default)
    }

    fn avar_f32(ui: &Ui, name: &str, code_default: f32) -> f32 {
        ui.avars.float(name).unwrap_or(code_default)
    }

    /// ctor `0x67B110` + Init `0x6788E0` + LoadData.
    fn build(&mut self, ui: &mut Ui) -> Widget {
        // UIOptionsDialogShowFilterSiegeToggle (code default false)
        let siege = Self::avar_flag(ui, "UIOptionsDialogShowFilterSiegeToggle", false);
        let mut pages = vec![gameplay_page(siege), video_page(), audio_page(), network_page()];
        // the dialog's templates (OptionsColumnPanel ...) are registered
        // before the MetaGame page file is read
        let _ = ui.store.load_file(DIALOG.split(':').next().unwrap_or(""));
        self.has_metagame = ui.store.load_file(METAGAME_FILE).is_ok();
        if self.has_metagame {
            pages.push(metagame_page());
        } else {
            self.diagnostics.push(format!("{METAGAME_FILE} did not load: no MetaGame tab"));
        }
        let mut dlg = Widget::new(C::TopLevel, DIALOG, true);
        for (i, page) in pages.into_iter().enumerate() {
            let (tab, _, button) = PAGES[i];
            let mut t = toggle(button, Some(&format!("OptionsPanelSelectTab {tab}")), true);
            t.radio_group = 1;
            dlg.add_child(t);
            dlg.add_child(page);
        }
        for (name, cmd) in
            [("OptionsButtonOK", "OptionsOK"), ("OptionsButtonCancel", "OptionsCancel"), ("OptionsButtonDefaults", "OptionsDefaultsConfirm")]
        {
            dlg.add_child(Widget::push_button(name, false, cmd));
        }
        // SelectTab(GamePlay) during Init
        self.current = 0;
        Self::apply_tab_flags(&mut dlg, 0);
        ui.load_widget(&mut dlg, None);
        Self::inject_openallies_widgets(&mut dlg);
        dlg
    }

    /// Clone authentic loaded `.tgi` widgets from `OptionsDialog` (titles, silver-framed
    /// dropdowns, mechanical lever toggles, and advanced sliders) and mount all 22 OpenAllies
    /// controls cleanly into the empty metal bays of `VideoPage` and `GamePlayPage`.
    fn inject_openallies_widgets(dlg: &mut Widget) {
        let Some(title_proto) = dlg.find("VideoPage/BasicTitle").cloned() else { return };
        let Some(toggle_proto) = dlg.find("VideoPage/GraphicsOptionsPanel/ToggleRenderFootsteps").cloned() else { return };
        let Some(dropdown_proto) = dlg.find("VideoPage/ResolutionOptionsPanel/DropDownResolution").cloned() else { return };
        let Some(slider_proto) = dlg.find("GamePlayPage/GameSpeedOptionsPanel/GameSpeedSlider").cloned() else { return };
        let Some(bar_ve_proto) = dlg
            .find("VideoPage")
            .and_then(|v| v.view.as_ref())
            .and_then(|g| g.children.iter().find(|c| matches!(c.kind, VeKind::DecalTiledDirectional(_))))
            .cloned()
        else {
            return;
        };
        let Some(left_lbl_proto) = dlg
            .find("VideoPage/ResolutionOptionsPanel")
            .and_then(|p| p.view.as_ref())
            .and_then(|g| g.children.iter().find(|c| matches!(c.kind, VeKind::Label(_))))
            .cloned()
        else {
            return;
        };
        let Some(center_lbl_proto) = dlg
            .find("VideoPage/GraphicsOptionsPanel")
            .and_then(|p| p.view.as_ref())
            .and_then(|g| g.children.iter().find(|c| matches!(c.kind, VeKind::Label(_))))
            .cloned()
        else {
            return;
        };
        let Some(badge_ve_proto) = dlg
            .find("GamePlayPage/GameSpeedOptionsPanel")
            .and_then(|p| p.view.as_ref())
            .and_then(|g| g.children.iter().find(|c| matches!(c.kind, VeKind::Decal(_))))
            .cloned()
        else {
            return;
        };

        let make_bounds = |l: i32, t: i32, w: i32, h: i32| {
            let mut b = crate::layout::Bounds::default();
            parse_bounds(&mut b, &l.to_string(), &t.to_string(), &format!("+{w}"), &format!("+{h}"));
            b
        };
        let reset_ve_labels = |ve: &mut ViewElement| {
            fn rec(v: &mut ViewElement) {
                if let VeKind::Label(l) = &mut v.kind {
                    l.render = Default::default();
                }
                for c in &mut v.children {
                    rec(c);
                }
            }
            rec(ve);
        };
        let make_title = |name: &str, text: &str, l: i32, t: i32| -> Widget {
            let mut w = title_proto.clone();
            w.name = name.to_string();
            w.root.outer = make_bounds(l, t, 153, 31);
            w.tooltip.clear();
            w.tooltip_name.clear();
            if let Some(ve) = &mut w.sub_ve {
                if let VeKind::Label(lbl) = &mut ve.kind {
                    lbl.text = text.to_string();
                    lbl.render = Default::default();
                }
            }
            w
        };
        let make_bar = |l: i32, t: i32, w: i32, h: i32| -> ViewElement {
            let mut ve = bar_ve_proto.clone();
            ve.layout.outer = make_bounds(l, t, w, h);
            ve
        };
        let make_left_label = |text: &str, l: i32, t: i32, w: i32, h: i32| -> ViewElement {
            let mut ve = left_lbl_proto.clone();
            ve.layout.outer = make_bounds(l, t, w, h);
            if let VeKind::Label(lbl) = &mut ve.kind {
                lbl.text = text.to_string();
                lbl.render = Default::default();
            }
            ve
        };
        let make_center_label = |text: &str, l: i32, t: i32, w: i32, h: i32| -> ViewElement {
            let mut ve = center_lbl_proto.clone();
            ve.layout.outer = make_bounds(l, t, w, h);
            if let VeKind::Label(lbl) = &mut ve.kind {
                lbl.text = text.to_string();
                lbl.render = Default::default();
            }
            ve
        };
        let make_badge = |l: i32, t: i32, w: i32, h: i32| -> ViewElement {
            let mut ve = badge_ve_proto.clone();
            ve.layout.outer = make_bounds(l, t, w, h);
            ve
        };
        let make_toggle = |name: &str, text: &str, cmd: &str, tooltip: &str, l: i32, t: i32| -> Widget {
            let mut w = toggle_proto.clone();
            w.name = name.to_string();
            w.command = Some(cmd.to_string());
            w.tooltip = tooltip.to_string();
            w.tooltip_name.clear();
            w.flags = crate::widget::INITIAL_FLAGS;
            w.root.outer = make_bounds(l, t, 260, 30);
            if let Some(view) = &mut w.view {
                for ch in &mut view.children {
                    if let VeKind::Label(lbl) = &mut ch.kind {
                        lbl.text = text.to_string();
                        lbl.render = Default::default();
                        let mut b = crate::layout::Bounds::default();
                        parse_bounds(&mut b, "50", "7", "8r", "+24");
                        ch.layout.outer = b;
                    }
                }
            }
            w
        };
        let make_dropdown_row = |view_children: &mut Vec<ViewElement>,
                                 name: &str,
                                 caption: &str,
                                 cmd: &str,
                                 tooltip: &str,
                                 x: i32,
                                 y: i32|
         -> Widget {
            view_children.push(make_bar(x, y, 260, 30));
            view_children.push(make_left_label(caption, x + 10, y + 6, 110, 22));
            let mut w = dropdown_proto.clone();
            w.name = name.to_string();
            w.tooltip = tooltip.to_string();
            w.tooltip_name.clear();
            w.flags = crate::widget::INITIAL_FLAGS;
            w.root.outer = make_bounds(x + 122, y + 5, 130, 20);
            if let Some(k::Control::DropDown(dd)) = w.control.as_deref_mut() {
                dd.command = Some(cmd.to_string());
                dd.dropup = false;
            }
            if let Some(lb) = w.child_mut("Listbox") {
                lb.flags &= !wf::SORTED;
                crate::control_load::clear_entries(lb);
            }
            if let Some(sel) = w.child_mut("SelectedItem") {
                if let Some(ve) = &mut sel.sub_ve {
                    reset_ve_labels(ve);
                }
            }
            w
        };
        let make_slider_row = |view_children: &mut Vec<ViewElement>,
                               name: &str,
                               caption: &str,
                               tooltip: &str,
                               x: i32,
                               y: i32,
                               min: f32,
                               max: f32,
                               step: f32,
                               page: f32|
         -> Widget {
            view_children.push(make_bar(x, y, 260, 26));
            view_children.push(make_center_label(caption, x + 8, y + 5, 244, 22));
            view_children.push(make_badge(x + 210, y + 29, 48, 21));
            let mut w = slider_proto.clone();
            w.name = name.to_string();
            w.tooltip = tooltip.to_string();
            w.tooltip_name.clear();
            w.flags = crate::widget::INITIAL_FLAGS;
            w.root.outer = make_bounds(x, y + 27, 260, 30);
            if let Some(s) = w.slider_mut() {
                s.usage_pcg = [0.0, 1.0];
                s.usage_abs = [36.0, -90.0];
                s.min = min;
                s.max = max;
                s.step = step;
                s.page = page;
                s.value = min;
                s.callback = SliderCallback::Notify;
                s.advanced = Some((true, true, SliderFormat::Rounded));
            }
            for (cname, l, rw, just) in [
                ("MinBoundLabel", 0, 32, Justify::Right),
                ("MaxBoundLabel", 174, 32, Justify::Left),
                ("CurrentValueLabel", 210, 48, Justify::Center),
            ] {
                if let Some(c) = w.child_mut(cname) {
                    c.flags = crate::widget::INITIAL_FLAGS;
                    c.set_visible(true);
                    c.set_enabled(true);
                    if let Some(ve) = &mut c.sub_ve {
                        ve.layout.outer = make_bounds(l, 5, rw, 20);
                        if let VeKind::Label(lbl) = &mut ve.kind {
                            lbl.justify = just;
                            lbl.text.clear();
                            lbl.render = Default::default();
                        }
                    }
                }
            }
            w
        };

        let make_container_panel = |name: &str, threshold: i32, view_children: Vec<ViewElement>, widgets: Vec<Widget>| -> Widget {
            let mut p = panel(name);
            p.loaded = true;
            p.render_threshold = threshold;
            let mut full = crate::layout::Bounds::default();
            parse_bounds(&mut full, "0", "0", "0r", "0b");
            p.root.outer = full;
            p.root.client = full;
            p.view = Some(ViewElement {
                name: "View".into(),
                ve_type: crate::ve::VeType::Group,
                kind: VeKind::Group { validate_decal_children: false, transparent: true },
                layout: crate::layout::VeLayout { outer: full, client: full, flags: 0x1004 | crate::layout::ve_flag::LOADED },
                bounds_text: ["0".into(), "0".into(), "0r".into(), "0b".into()],
                when: 0,
                children: view_children,
                diagnostics: Vec::new(),
            });
            for w in widgets {
                p.add_child(w);
            }
            p
        };

        // ---- VideoPage: fill the 3 empty native metal bays (Top-Right, Bottom-Middle, Bottom-Right) ----
        if let Some(video) = dlg.child_mut("VideoPage") {
            let threshold = video.render_threshold;
            let mut view_children = Vec::new();
            let mut widgets = Vec::new();

            // Bay 3 (Top-Right, "OpenAllies"): 5 style & window mode dropdowns (y = 104..266)
            widgets.push(make_dropdown_row(
                &mut view_children,
                "DropDownOaStylePreset",
                "Style Preset",
                "OptionsOaStylePreset %s",
                "Switch Interface, Graphics, and Camera POV together between Modern and Legacy.",
                598,
                104,
            ));
            widgets.push(make_dropdown_row(
                &mut view_children,
                "DropDownOaUiMode",
                "Interface (UI)",
                "OptionsOaUiMode %s",
                "Choose between Modern widescreen UI and authentic Legacy UI.",
                598,
                137,
            ));
            widgets.push(make_dropdown_row(
                &mut view_children,
                "DropDownOaGraphicsMode",
                "Graphics",
                "OptionsOaGraphicsMode %s",
                "Choose between Modern HDR/PBR graphics and Legacy D3D9 rendering.",
                598,
                170,
            ));
            widgets.push(make_dropdown_row(
                &mut view_children,
                "DropDownOaCameraPov",
                "Camera POV",
                "OptionsOaCameraPov %s",
                "Choose between Modern 3D camera perspective and Legacy 2004 fixed camera.",
                598,
                203,
            ));
            widgets.push(make_dropdown_row(
                &mut view_children,
                "DropDownOaWindowMode",
                "Window Mode",
                "OptionsOaWindowMode %s",
                "Select Windowed, Borderless Fullscreen, or Exclusive Fullscreen display mode.",
                598,
                236,
            ));

            // Bay 5 (Bottom-Middle, "Display"): Fullscreen, FPS Limit, Legacy Aspect, Modern Quality,
            // Anti-Aliasing, V-Sync, and Brightness slider (y = 368..633, strictly above shelf y=655).
            widgets.push(make_toggle(
                "ToggleOaFullscreen",
                "Fullscreen",
                "OptionsOaToggleFullscreen",
                "Toggle fullscreen display mode (synced with Window Mode).",
                309,
                368,
            ));
            widgets.push(make_dropdown_row(
                &mut view_children,
                "DropDownOaFpsLimit",
                "FPS Limit",
                "OptionsOaFpsLimit %s",
                "Cap maximum frame rate or leave Uncapped.",
                309,
                402,
            ));
            widgets.push(make_dropdown_row(
                &mut view_children,
                "DropDownOaLegacyAspect",
                "Legacy Aspect",
                "OptionsOaLegacyAspect %s",
                "Frame Legacy UI as 4:3 Pillarbox or Stretch to fill widescreen.",
                309,
                436,
            ));
            widgets.push(make_dropdown_row(
                &mut view_children,
                "DropDownOaQuality",
                "Modern Quality",
                "OptionsOaQuality %s",
                "Select overall Modern Graphics quality preset (Low, Medium, High, Ultra).",
                309,
                470,
            ));
            widgets.push(make_dropdown_row(
                &mut view_children,
                "DropDownOaAntiAliasing",
                "Anti-Aliasing",
                "OptionsOaAntiAliasing %s",
                "Select anti-aliasing filter for Modern Graphics.",
                309,
                504,
            ));
            widgets.push(make_toggle(
                "ToggleOaVsync",
                "V-Sync",
                "OptionsOaChanged",
                "Synchronize frame presentation with display refresh rate.",
                309,
                538,
            ));
            widgets.push(make_slider_row(
                &mut view_children,
                "OaBrightnessSlider",
                "Brightness (%)",
                "Adjust overall exposure / brightness percentage (50% - 150%).",
                309,
                576,
                OA_BRIGHTNESS_PCT_RANGE.0,
                OA_BRIGHTNESS_PCT_RANGE.1,
                5.0,
                10.0,
            ));

            // Bay 6 (Bottom-Right, "Modern FX"): all 6 Modern HDR/PBR feature toggles (y = 368..568)
            widgets.push(make_toggle(
                "ToggleOaDynamicShadows",
                "Dynamic Soft Shadows",
                "OptionsOaChanged",
                "Enable high-resolution soft cascaded shadows and contact shadows.",
                598,
                368,
            ));
            widgets.push(make_toggle(
                "ToggleOaSsao",
                "SSAO",
                "OptionsOaChanged",
                "Enable Screen-Space Ambient Occlusion grounding units and structures.",
                598,
                402,
            ));
            widgets.push(make_toggle(
                "ToggleOaBloom",
                "HDR Physical Bloom",
                "OptionsOaChanged",
                "Enable energy-conserving HDR bloom on fire, explosions, tracers, and lamps.",
                598,
                436,
            ));
            widgets.push(make_toggle(
                "ToggleOaNightLights",
                "Night Lights & Headlights",
                "OptionsOaChanged",
                "Enable dynamic point and spot lights on vehicles, lamps, fire, and explosions.",
                598,
                470,
            ));
            widgets.push(make_toggle(
                "ToggleOaReflections",
                "Reflections (SSR)",
                "OptionsOaChanged",
                "Enable screen-space reflections on water and specular surfaces.",
                598,
                504,
            ));
            widgets.push(make_toggle(
                "ToggleOaAtmosphere",
                "Volumetric Atmosphere",
                "OptionsOaChanged",
                "Enable aerial perspective haze, sun scattering, and atmospheric depth.",
                598,
                538,
            ));

            let oa_panel = make_container_panel("OpenAlliesOptionsPanel", threshold, view_children, widgets);
            video.add_child(oa_panel);
            video.add_child(make_title("OpenAlliesTitle", "OpenAllies", 645, 51));
            video.add_child(make_title("OpenAlliesDisplayTitle", "Display", 354, 316));
            video.add_child(make_title("OpenAlliesFxTitle", "Modern FX", 645, 316));
        }

        // ---- GamePlayPage: place UI Scale in empty lower UI bay and Camera/Input extras in empty lower Auxiliaries bay ----
        if let Some(gameplay) = dlg.child_mut(GAMEPLAY) {
            let threshold = gameplay.render_threshold;
            let mut view_children = Vec::new();
            let mut widgets = Vec::new();

            // Bottom-Left ("UI" bay, below Names at y=531): UI Scale slider (y = 550..607)
            widgets.push(make_slider_row(
                &mut view_children,
                "OaUiScaleSlider",
                "UI Scale (%)",
                "Adjust Modern UI scale percentage (75% - 150%).",
                27,
                550,
                OA_UI_SCALE_PCT_RANGE.0,
                OA_UI_SCALE_PCT_RANGE.1,
                5.0,
                10.0,
            ));

            // Bottom-Right ("Auxiliaries" bay, below Elapsed Game Time at y=487):
            // WASD Camera Pan, Clamp Mouse, and Modern FOV slider (y = 501..643, strictly above shelf y=655).
            widgets.push(make_toggle(
                "ToggleOaWasdCameraPan",
                "WASD Camera Pan",
                "OptionsOaChanged",
                "Move the camera with W, A, S and D. They then give no orders.",
                598,
                501,
            ));
            widgets.push(make_toggle(
                "ToggleOaClampMouse",
                "Clamp Mouse",
                "OptionsOaChanged",
                "Confine mouse cursor to the game window during active play.",
                598,
                545,
            ));
            widgets.push(make_slider_row(
                &mut view_children,
                "OaModernFovSlider",
                "Modern FOV (deg)",
                "Adjust vertical field of view in Modern 3D camera mode (32 - 55 deg).",
                598,
                586,
                OA_MODERN_FOV_RANGE.0,
                OA_MODERN_FOV_RANGE.1,
                1.0,
                2.0,
            ));

            let gp_panel = make_container_panel("OpenAlliesGameplayPanel", threshold, view_children, widgets);
            gameplay.add_child(gp_panel);
        }
    }

    fn page_count(&self) -> usize {
        if self.has_metagame { 5 } else { 4 }
    }

    fn page_child<'a>(dlg: &'a mut Widget, seg: &str) -> Option<&'a mut Widget> {
        dlg.child_mut(seg)
    }

    /// SelectTab flags (`0x5DF250`): the selected page shown and its toggle
    /// selected, every other page hidden.
    fn apply_tab_flags(dlg: &mut Widget, current: usize) {
        for (i, (_, page, button)) in PAGES.iter().enumerate() {
            if let Some(pw) = Self::page_child(dlg, page) {
                pw.set_visible(i == current);
            }
            if let Some(b) = dlg.child_mut(button) {
                if i == current {
                    b.flags |= wf::SELECTED;
                } else {
                    b.flags &= !wf::SELECTED;
                }
            }
        }
    }

    /// Show (`0x6792A0`): `tab` "" keeps the last tab.
    pub fn show(&mut self, ui: &mut Ui, tab: &str) {
        if self.open {
            self.hide(ui);
        }
        let w = match self.widget.take() {
            Some(w) => w,
            None => self.build(ui),
        };
        ui.connect(w);
        self.open = true;
        self.close_on_ok = true;
        self.load_data(ui);
        // activation 0x6743E0: every page's ReadSettings
        self.read_gameplay(ui);
        self.read_video(ui);
        self.read_audio(ui);
        self.read_network(ui);
        if self.has_metagame {
            self.read_toggles(ui, "MetaGamePage/");
        }
        self.read_openallies(ui);
        if !tab.is_empty() {
            self.select_tab_name(ui, tab);
        }
        ui.update(ui.now_ms);
    }

    /// Close (`0x679340`); the dialog object is kept.
    pub fn hide(&mut self, ui: &mut Ui) {
        if let Some(w) = ui.disconnect("OptionsDialog") {
            self.widget = Some(w);
        }
        self.open = false;
    }

    /// Take the connected dialog out before the UI is rebuilt and put it
    /// back afterwards (window size changes), keeping unsaved edits.
    pub fn suspend(&mut self, ui: &mut Ui) {
        if self.open {
            if let Some(w) = ui.disconnect("OptionsDialog") {
                self.widget = Some(w);
            }
        }
    }

    pub fn resume(&mut self, ui: &mut Ui) {
        if self.open {
            if let Some(w) = self.widget.take() {
                ui.connect(w);
            }
        }
    }

    /// Page LoadData: slider ranges from the UVar descriptors (`0x674040`,
    /// `0x67B040`, `0x67C730`) and the AVars (network page).
    fn load_data(&mut self, ui: &mut Ui) {
        if let Ok(n) = ui.store.node("UI/Shared/options_dialog.tgi:OptionsDialog/AudioPage") {
            self.fx_test = n.string_or_empty("fx_test");
            self.speech_test = n.string_or_empty("speech_test");
        }
        for (path, var) in [
            (CAMSCROLL, "CameraScrollSpeedMax"),
            ("GamePlayPage/MessageLogOptionsPanel/MessageLogMaximumLinesSlider", "UIMessageLogMaximumLines"),
            ("GamePlayPage/MessageLogOptionsPanel/MessageLogFadeTimeSlider", "UIMessageLogFadeTime"),
            (LOD, "RenderLODShadows"),
            (PARTICLES, "ParticleGeneratePCG"),
            (VOL_MAIN, "AudioMainVolume"),
            (VOL_FX, "Audio2DVolume"),
            (VOL_SPEECH, "AudioSpeechVolume"),
            (VOL_MUSIC, "AudioMusicVolume"),
        ] {
            if let Some((lo, hi)) = ui.uvars.range(var) {
                ui.slider_set_range(&p(path), lo, hi);
            }
        }
        // AFKTime / refresh time: AVars min/max/delta
        for (path, base, d) in [(AFK, "AFKTime", (30.0, 180.0, 30.0)), (REFRESH_TIME, "GameSpyServerRefreshTime", (10.0, 60.0, 10.0))] {
            let lo = Self::avar_f32(ui, &format!("{base}Min"), d.0);
            let hi = Self::avar_f32(ui, &format!("{base}Max"), d.1);
            let step = Self::avar_f32(ui, &format!("{base}Delta"), d.2);
            ui.slider_set_range(&p(path), lo, hi);
            if let Some(s) = ui.widget_mut(&p(path)).and_then(|w| w.slider_mut()) {
                s.step = step;
            }
        }
        for (path, (lo, hi), step) in [
            (OA_BRIGHTNESS_SLIDER, OA_BRIGHTNESS_PCT_RANGE, 5.0),
            (OA_MODERN_FOV_SLIDER, OA_MODERN_FOV_RANGE, 1.0),
            (OA_UI_SCALE_SLIDER, OA_UI_SCALE_PCT_RANGE, 5.0),
        ] {
            ui.slider_set_range(&p(path), lo, hi);
            if let Some(s) = ui.widget_mut(&p(path)).and_then(|w| w.slider_mut()) {
                s.step = step;
            }
        }
    }

    fn set_toggle(ui: &mut Ui, rel: &str, on: bool) {
        ui.set_flag(&p(rel), wf::SELECTED, on);
    }

    fn toggle_on(ui: &Ui, rel: &str) -> bool {
        ui.widget(&p(rel)).is_some_and(|w| w.flags & wf::SELECTED != 0)
    }

    fn set_enabled(ui: &mut Ui, rel: &str, on: bool) {
        if let Some(w) = ui.widget_mut(&p(rel)) {
            w.set_enabled(on);
        }
    }

    fn read_toggles(&mut self, ui: &mut Ui, prefix: &str) {
        for (path, var, inv) in TOGGLES.iter().filter(|t| t.0.starts_with(prefix)) {
            let v = ui.uvars.get_bool(var);
            Self::set_toggle(ui, path, v != *inv);
        }
    }

    fn write_toggles(&mut self, ui: &mut Ui, prefix: &str) {
        for (path, var, inv) in TOGGLES.iter().filter(|t| t.0.starts_with(prefix)) {
            if ui.widget(&p(path)).is_some() {
                let on = Self::toggle_on(ui, path);
                ui.uvars.set_bool(var, on != *inv);
            }
        }
    }

    fn default_toggles(&self, ui: &mut Ui, prefix: &str) {
        for (path, var, inv) in TOGGLES.iter().filter(|t| t.0.starts_with(prefix)) {
            Self::set_toggle(ui, path, ui.uvars.default_bool(var) != *inv);
        }
    }

    fn read_sliders(&self, ui: &mut Ui, prefix: &str, defaults: bool) {
        for (path, var, int) in SLIDERS.iter().filter(|s| s.0.starts_with(prefix)) {
            let v = match (int, defaults) {
                (true, false) => ui.uvars.get_i32(var) as f32,
                (true, true) => ui.uvars.default_i32(var) as f32,
                (false, false) => ui.uvars.get_f32(var),
                (false, true) => ui.uvars.default_f32(var),
            };
            ui.slider_set_value(&p(path), v, true);
        }
    }

    fn write_sliders(&mut self, ui: &mut Ui, prefix: &str) {
        for (path, var, int) in SLIDERS.iter().filter(|s| s.0.starts_with(prefix)) {
            if let Some(v) = ui.slider_value(&p(path)) {
                if *int {
                    // _ftol truncation (0x96CC4C)
                    ui.uvars.set_i32(var, v as i32);
                } else {
                    ui.uvars.set_f32(var, v);
                }
            }
        }
    }

    // ---------------------------------------------------------- game play

    fn read_gameplay(&mut self, ui: &mut Ui) {
        let show_vfx = Self::avar_flag(ui, "OptionsDialogShowVFXNamesToggle", true);
        if let Some(w) = ui.widget_mut(&p(VFX_NAMES)) {
            w.set_visible(show_vfx);
        }
        self.read_toggles(ui, "GamePlayPage/");
        let engagement = Self::toggle_on(ui, ENGAGEMENT);
        Self::set_enabled(ui, AUDIO_ONLY, engagement);
        self.read_sliders(ui, "GamePlayPage/", false);
        ui.slider_set_value(&p(CAMSCROLL), ui.uvars.get_f32("CameraScrollSpeedMax"), true);
        match self.camera_zoom_range {
            Some((lo, hi)) => ui.slider_set_range(&p(CAMZOOM), lo, hi),
            None => self.diagnostics.push("CameraZoomSlider: no camera, the data range is kept".into()),
        }
        self.live_zoom = ui.uvars.get_f32("CameraScaleZoom");
        ui.slider_set_value(&p(CAMZOOM), self.live_zoom, true);
        // game speed (0x76B2F0)
        match self.game_speed {
            Some((lo, hi, v)) => {
                self.live_speed = Some(v);
                Self::set_enabled(ui, GAMESPEED, true);
                ui.slider_set_range(&p(GAMESPEED), lo, hi);
                ui.slider_set_value(&p(GAMESPEED), v, true);
            }
            None => {
                self.live_speed = None;
                Self::set_enabled(ui, GAMESPEED, false);
                // GVars GameSpeedMin/Max (code defaults -2/2)
                ui.slider_set_range(&p(GAMESPEED), -2.0, 2.0);
                ui.slider_set_value(&p(GAMESPEED), 0.0, true);
            }
        }
        // hotkey configurations (0x674F80)
        let dd = p(HOTKEY_DD);
        let lb = format!("{dd}/Listbox");
        ui.listbox_clear(&lb);
        let configs = hotkey_configs(ui);
        for (ids, name) in &configs {
            ui.listbox_add(&lb, name, ids);
        }
        let want = ui.uvars.get_str("HotkeyConfiguration");
        let entries = ui.listbox_entries(&lb);
        let idx = entries.iter().position(|e| e.param.eq_ignore_ascii_case(&want)).unwrap_or(0);
        if !entries.is_empty() {
            ui.dropdown_select(&dd, idx);
        }
    }

    fn apply_gameplay(&mut self, ui: &mut Ui) {
        self.write_toggles(ui, "GamePlayPage/");
        self.write_sliders(ui, "GamePlayPage/");
        // camera scroll: the max and the speed/acceleration scaled from
        // their defaults (0x6763E0)
        if let Some(v) = ui.slider_value(&p(CAMSCROLL)) {
            ui.uvars.set_f32("CameraScrollSpeedMax", v);
            let ratio = v / ui.uvars.default_f32("CameraScrollSpeedMax");
            ui.uvars.set_f32("CameraScrollSpeed", ui.uvars.default_f32("CameraScrollSpeed") * ratio);
            ui.uvars.set_f32("CameraScrollAcceleration", ui.uvars.default_f32("CameraScrollAcceleration") * ratio);
        }
        if let Some(v) = ui.slider_value(&p(CAMZOOM)) {
            ui.uvars.set_f32("CameraScaleZoom", v);
        }
        if let Some(e) = ui.listbox_selected(&p(&format!("{HOTKEY_DD}/Listbox"))).and_then(|i| ui.listbox_entries(&p(&format!("{HOTKEY_DD}/Listbox"))).get(i).cloned()) {
            ui.uvars.set_str("HotkeyConfiguration", &e.param);
        }
    }

    fn defaults_gameplay(&mut self, ui: &mut Ui) -> Vec<Effect> {
        self.default_toggles(ui, "GamePlayPage/");
        self.read_sliders(ui, "GamePlayPage/", true);
        ui.slider_set_value(&p(CAMSCROLL), ui.uvars.default_f32("CameraScrollSpeedMax"), true);
        let def_zoom = ui.uvars.default_f32("CameraScaleZoom");
        ui.slider_set_value(&p(CAMZOOM), def_zoom, true);
        // GVar GameSpeed (code default 0)
        ui.slider_set_value(&p(GAMESPEED), 0.0, true);
        let want = ui.uvars.default_str("HotkeyConfiguration");
        let entries = ui.listbox_entries(&p(&format!("{HOTKEY_DD}/Listbox")));
        if let Some(i) = entries.iter().position(|e| e.param.eq_ignore_ascii_case(&want)) {
            ui.dropdown_select(&p(HOTKEY_DD), i);
        }
        let mut out = Vec::new();
        if self.camera_zoom_range.is_some() {
            out.push(Effect::CameraZoom(def_zoom));
        }
        if self.game_speed.is_some() {
            out.push(Effect::GameSpeed(0.0));
        }
        out
    }

    // ---------------------------------------------------------- video

    fn read_video(&mut self, ui: &mut Ui) {
        self.resolution_dirty = false;
        self.read_toggles(ui, "VideoPage/");
        Self::set_toggle(ui, DOUBLE_DENSITY, ui.uvars.get_i32("TerrainQuadSize") == 1);
        self.read_sliders(ui, "VideoPage/", false);
        self.fill_resolutions(ui);
        // presets (0x67C8B0)
        let dd = p(PRESET_DD);
        let lb = format!("{dd}/Listbox");
        ui.listbox_clear(&lb);
        for (ids, name) in graphics_presets(ui).iter().map(|(i, n, _)| (i.clone(), n.clone())) {
            ui.listbox_add(&lb, &name, &ids);
        }
        self.match_preset(ui);
    }

    /// Resolution list (`0x6767B0`, mode callback `0x675110`).
    fn fill_resolutions(&mut self, ui: &mut Ui) {
        let dd = p(RES_DD);
        let lb = format!("{dd}/Listbox");
        ui.listbox_clear(&lb);
        let min_x = ui.avars.float("MinimumGameResolutionX").unwrap_or(640.0) as i32;
        let four_three = Self::avar_flag(ui, "Requires43Resolutions", false);
        for &(w, h, bpp) in &self.video_modes {
            if bpp != 32 || w < min_x || (four_three && w * 3 != h * 4) {
                continue;
            }
            ui.listbox_add(&lb, &format!("{w}x{h}x{bpp}"), &format!("{w} {h} {bpp}"));
        }
        let (cw, ch) = self.current_mode;
        let want = format!("{cw} {ch} 32");
        let fallback = format!("{} {} 32", ui.uvars.default_i32("ResolutionX"), ui.uvars.default_i32("ResolutionY"));
        let entries = ui.listbox_entries(&lb);
        if let Some(i) = entries.iter().position(|e| e.param == want).or_else(|| entries.iter().position(|e| e.param == fallback)) {
            ui.dropdown_select(&dd, i);
        }
    }

    /// The control values compared with a preset.
    fn control_preset_values(ui: &Ui) -> [f32; 9] {
        let t = |rel: &str| if Self::toggle_on(ui, rel) { 1.0 } else { 0.0 };
        [
            t("VideoPage/GraphicsOptionsPanel/ToggleTerrainTrilinearFiltering"),
            if Self::toggle_on(ui, DOUBLE_DENSITY) { 1.0 } else { 2.0 },
            t("VideoPage/GraphicsOptionsPanel/ToggleTerrainHighQuality"),
            ui.slider_value(&p(LOD)).unwrap_or(0.0),
            ui.slider_value(&p(PARTICLES)).unwrap_or(0.0),
            t("VideoPage/GraphicsOptionsPanel/ToggleRenderFootsteps"),
            1.0 - t("VideoPage/GraphicsOptionsPanel/ToggleRenderUnitFog"),
            t("VideoPage/GraphicsOptionsPanel/ToggleRenderHighQualityTextures"),
            1.0 - t("VideoPage/GraphicsOptionsPanel/ToggleRenderDecals"),
        ]
    }

    /// Preset match (`0x67BE90`): select low/medium/high when every control
    /// matches (dropping "custom"), else add and select "custom".
    fn match_preset(&mut self, ui: &mut Ui) {
        let dd = p(PRESET_DD);
        let lb = format!("{dd}/Listbox");
        let values = Self::control_preset_values(ui);
        let presets = graphics_presets(ui);
        let mut hit = None;
        for name in ["low", "medium", "high"] {
            if let Some((_, _, v)) = presets.iter().find(|(i, _, _)| i.eq_ignore_ascii_case(name)) {
                if v.iter().zip(values.iter()).all(|(a, b)| a == b) {
                    hit = Some(name);
                    break;
                }
            }
        }
        let entries = ui.listbox_entries(&lb);
        let custom_idx = entries.iter().position(|e| e.param == "custom");
        match hit {
            Some(name) => {
                if custom_idx.is_some() {
                    let keep: Vec<_> = entries.into_iter().filter(|e| e.param != "custom").collect();
                    ui.listbox_clear(&lb);
                    for e in keep {
                        ui.listbox_add(&lb, &e.text, &e.param);
                    }
                }
                let entries = ui.listbox_entries(&lb);
                if let Some(i) = entries.iter().position(|e| e.param.eq_ignore_ascii_case(name)) {
                    ui.dropdown_select(&dd, i);
                }
            }
            None => {
                let i = match custom_idx {
                    Some(i) => i,
                    None => {
                        let text = ui
                            .store
                            .node(&format!("{}:OptionsDialog/VideoPage", DIALOG.split(':').next().unwrap_or("")))
                            .ok()
                            .map(|n| n.string_or_empty("custom_preset_string"))
                            .unwrap_or_default();
                        let text = ui.strings.resolve(&text);
                        ui.listbox_add(&lb, &text, "custom")
                    }
                };
                ui.dropdown_select(&dd, i);
            }
        }
    }

    /// `OptionsGraphicsPreset <ids>` (`0x67BB80`).
    fn apply_preset(&mut self, ui: &mut Ui, ids: &str) {
        let presets = graphics_presets(ui);
        let Some((_, _, v)) = presets.iter().find(|(i, _, _)| i.eq_ignore_ascii_case(ids)) else { return };
        let v = *v;
        Self::set_toggle(ui, "VideoPage/GraphicsOptionsPanel/ToggleTerrainTrilinearFiltering", v[0] != 0.0);
        Self::set_toggle(ui, DOUBLE_DENSITY, v[1] == 1.0);
        Self::set_toggle(ui, "VideoPage/GraphicsOptionsPanel/ToggleTerrainHighQuality", v[2] != 0.0);
        ui.slider_set_value(&p(LOD), v[3], true);
        ui.slider_set_value(&p(PARTICLES), v[4], true);
        Self::set_toggle(ui, "VideoPage/GraphicsOptionsPanel/ToggleRenderFootsteps", v[5] != 0.0);
        Self::set_toggle(ui, "VideoPage/GraphicsOptionsPanel/ToggleRenderUnitFog", v[6] == 0.0);
        Self::set_toggle(ui, "VideoPage/GraphicsOptionsPanel/ToggleRenderHighQualityTextures", v[7] != 0.0);
        Self::set_toggle(ui, "VideoPage/GraphicsOptionsPanel/ToggleRenderDecals", v[8] == 0.0);
        self.match_preset(ui);
    }

    /// Mode change (`0x67CD00`): apply the selected window resolution when valid,
    /// falling back to `failed_to_change_resolution` if invalid.
    fn change_mode(&mut self, ui: &mut Ui) -> Option<Effect> {
        let lb = p(&format!("{RES_DD}/Listbox"));
        let parsed = ui.listbox_selected(&lb).and_then(|i| ui.listbox_entries(&lb).get(i).cloned()).and_then(|e| {
            let mut it = e.param.split_whitespace();
            let w: i32 = it.next()?.parse().ok()?;
            let h: i32 = it.next()?.parse().ok()?;
            (w >= 640 && h >= 480).then_some((w, h))
        });
        if let Some((w, h)) = parsed {
            self.current_mode = (w, h);
            self.resolution_dirty = false;
            ui.uvars.set_i32("ResolutionX", w);
            ui.uvars.set_i32("ResolutionY", h);
            return Some(Effect::Resolution(w, h));
        }
        let text = ui.strings.resolve("#failed_to_change_resolution");
        let ok = ui.strings.resolve("#button_ok");
        self.resolution_dirty = false;
        self.fill_resolutions(ui);
        ui.show_message_box(SHARED, MessageBoxRequest { text, buttons: vec![(ok, String::new())] });
        None
    }

    fn apply_video(&mut self, ui: &mut Ui) -> (bool, Vec<Effect>) {
        let mut out = Vec::new();
        if self.resolution_dirty {
            match self.change_mode(ui) {
                Some(eff) => out.push(eff),
                None => return (false, out),
            }
        }
        self.write_toggles(ui, "VideoPage/");
        ui.uvars.set_i32("TerrainQuadSize", if Self::toggle_on(ui, DOUBLE_DENSITY) { 1 } else { 2 });
        self.write_sliders(ui, "VideoPage/");
        (true, out)
    }

    fn defaults_video(&mut self, ui: &mut Ui) {
        let dd = p(RES_DD);
        let want = format!("{} {} 32", ui.uvars.default_i32("ResolutionX"), ui.uvars.default_i32("ResolutionY"));
        let entries = ui.listbox_entries(&format!("{dd}/Listbox"));
        if let Some(i) = entries.iter().position(|e| e.param == want) {
            ui.dropdown_select(&dd, i);
            let (cw, ch) = self.current_mode;
            self.resolution_dirty = want != format!("{cw} {ch} 32");
        }
        // preset "high" with notify (fires OptionsGraphicsPreset high)
        let pdd = p(PRESET_DD);
        let pentries = ui.listbox_entries(&format!("{pdd}/Listbox"));
        if let Some(i) = pentries.iter().position(|e| e.param.eq_ignore_ascii_case("high")) {
            ui.dropdown_select_notify(&pdd, i);
        }
    }

    // ---------------------------------------------------------- audio

    fn read_audio(&mut self, ui: &mut Ui) {
        self.read_toggles(ui, "AudioPage/");
        self.read_sliders(ui, "AudioPage/", false);
        self.live = [
            ui.uvars.get_f32("AudioMainVolume"),
            ui.uvars.get_f32("Audio2DVolume"),
            ui.uvars.get_f32("AudioSpeechVolume"),
            ui.uvars.get_f32("AudioMusicVolume"),
        ];
    }

    fn apply_audio(&mut self, ui: &mut Ui) {
        self.write_toggles(ui, "AudioPage/");
        self.write_sliders(ui, "AudioPage/");
        if let Some(v) = ui.slider_value(&p(VOL_FX)) {
            ui.uvars.set_f32("Audio3DVolume", v);
        }
    }

    /// Cancel (`0x673EC0`): restore the live volumes; channel 1 takes the
    /// FX slider's current value (native quirk).
    fn cancel_audio(&self, ui: &Ui) -> Vec<Effect> {
        let fx_now = ui.slider_value(&p(VOL_FX)).unwrap_or(self.live[1]);
        vec![
            Effect::Volume { channel: 4, value: self.live[0] },
            Effect::Volume { channel: 0, value: self.live[1] },
            Effect::Volume { channel: 1, value: fx_now },
            Effect::Volume { channel: 3, value: self.live[2] },
            Effect::Volume { channel: 2, value: self.live[3] },
        ]
    }

    fn defaults_audio(&mut self, ui: &mut Ui) -> Vec<Effect> {
        self.default_toggles(ui, "AudioPage/");
        self.read_sliders(ui, "AudioPage/", true);
        vec![
            Effect::Volume { channel: 4, value: ui.uvars.default_f32("AudioMainVolume") },
            Effect::Volume { channel: 0, value: ui.uvars.default_f32("Audio2DVolume") },
            Effect::Volume { channel: 1, value: ui.uvars.default_f32("Audio2DVolume") },
            Effect::Volume { channel: 3, value: ui.uvars.default_f32("AudioSpeechVolume") },
            Effect::Volume { channel: 2, value: ui.uvars.default_f32("AudioMusicVolume") },
        ]
    }

    // ---------------------------------------------------------- network

    fn read_network(&mut self, ui: &mut Ui) {
        self.read_toggles(ui, "NetworkPage/");
        self.read_sliders(ui, "NetworkPage/", false);
        let auto = Self::toggle_on(ui, AUTO_REFRESH);
        Self::set_enabled(ui, REFRESH_TIME, auto);
        // connection types (0x6745D0)
        let dd = p(CONNECTION_DD);
        let lb = format!("{dd}/Listbox");
        ui.listbox_clear(&lb);
        for (ids, name) in connection_types(ui) {
            ui.listbox_add(&lb, &name, &ids);
        }
        let entries = ui.listbox_entries(&lb);
        if let Some(i) = entries.iter().position(|e| e.param.eq_ignore_ascii_case(&self.connection)) {
            ui.dropdown_select(&dd, i);
        }
        let max = ui.avars.float("LANNicknameMaxLength").unwrap_or(18.0) as i32;
        ui.editbox_set_max(&p(NICKNAME), max);
        ui.editbox_set_text(&p(NICKNAME), &self.nickname);
    }

    fn apply_network(&mut self, ui: &mut Ui) -> Vec<Effect> {
        self.write_toggles(ui, "NetworkPage/");
        self.write_sliders(ui, "NetworkPage/");
        let lb = p(&format!("{CONNECTION_DD}/Listbox"));
        if let Some(e) = ui.listbox_selected(&lb).and_then(|i| ui.listbox_entries(&lb).get(i).cloned()) {
            self.connection = e.param;
        }
        let mut out = Vec::new();
        if let Some(n) = ui.editbox_text(&p(NICKNAME)) {
            self.nickname = n.clone();
            out.push(Effect::Nickname(n));
        }
        out
    }

    fn defaults_network(&mut self, ui: &mut Ui) {
        self.default_toggles(ui, "NetworkPage/");
        self.read_sliders(ui, "NetworkPage/", true);
        // connection and nickname reset to their current values
        let entries = ui.listbox_entries(&p(&format!("{CONNECTION_DD}/Listbox")));
        if let Some(i) = entries.iter().position(|e| e.param.eq_ignore_ascii_case(&self.connection)) {
            ui.dropdown_select(&p(CONNECTION_DD), i);
        }
        ui.editbox_set_text(&p(NICKNAME), &self.nickname);
        let auto = Self::toggle_on(ui, AUTO_REFRESH);
        Self::set_enabled(ui, REFRESH_TIME, auto);
    }

    // ---------------------------------------------------------- openallies

    fn fill_dropdown(ui: &mut Ui, rel: &str, items: &[(&str, &str)], want_param: &str) {
        let dd = p(rel);
        let lb = format!("{dd}/Listbox");
        ui.listbox_clear(&lb);
        for &(text, param) in items {
            ui.listbox_add(&lb, text, param);
        }
        let idx = items
            .iter()
            .position(|&(_, param)| param.eq_ignore_ascii_case(want_param))
            .unwrap_or(0);
        if !items.is_empty() {
            ui.dropdown_select(&dd, idx);
        }
    }

    fn select_dropdown_param(ui: &mut Ui, rel: &str, want_param: &str) {
        let dd = p(rel);
        let lb = format!("{dd}/Listbox");
        let entries = ui.listbox_entries(&lb);
        if let Some(i) = entries.iter().position(|e| e.param.eq_ignore_ascii_case(want_param)) {
            ui.dropdown_select(&dd, i);
        }
    }

    fn dropdown_param(ui: &Ui, rel: &str) -> Option<String> {
        let lb = p(&format!("{rel}/Listbox"));
        let idx = ui.listbox_selected(&lb)?;
        ui.listbox_entries(&lb).get(idx).map(|e| e.param.clone())
    }

    fn write_openallies_controls(ui: &mut Ui, s: &OpenAlliesSettings) {
        let preset = if s.all_modern() {
            "modern"
        } else if s.all_legacy() {
            "legacy"
        } else {
            "custom"
        };
        Self::fill_dropdown(
            ui,
            OA_STYLE_PRESET_DD,
            &[("All Modern", "modern"), ("All Legacy", "legacy"), ("Custom", "custom")],
            preset,
        );
        Self::fill_dropdown(ui, OA_UI_MODE_DD, &[("Modern", "modern"), ("Legacy", "legacy")], s.ui.as_param());
        Self::fill_dropdown(ui, OA_GRAPHICS_MODE_DD, &[("Modern", "modern"), ("Legacy", "legacy")], s.graphics.as_param());
        Self::fill_dropdown(ui, OA_CAMERA_POV_DD, &[("Modern", "modern"), ("Legacy", "legacy")], s.camera_pov.as_param());
        Self::fill_dropdown(
            ui,
            OA_WINDOW_MODE_DD,
            &[("Windowed", "windowed"), ("Borderless", "borderless"), ("Fullscreen", "fullscreen")],
            s.window_mode.as_param(),
        );
        Self::set_toggle(ui, OA_FULLSCREEN_TOGGLE, s.window_mode != OpenAlliesWindowMode::Windowed);
        let fps_param = s.fps_limit.to_string();
        Self::fill_dropdown(
            ui,
            OA_FPS_LIMIT_DD,
            &[
                ("Uncapped", "0"),
                ("30 FPS", "30"),
                ("60 FPS", "60"),
                ("120 FPS", "120"),
                ("144 FPS", "144"),
                ("240 FPS", "240"),
            ],
            &fps_param,
        );
        Self::fill_dropdown(
            ui,
            OA_LEGACY_ASPECT_DD,
            &[("4:3 Pillarbox", "pillarbox"), ("Stretch", "stretch")],
            s.legacy_hud_aspect.as_param(),
        );
        Self::fill_dropdown(
            ui,
            OA_QUALITY_DD,
            &[("Low", "low"), ("Medium", "medium"), ("High", "high"), ("Ultra", "ultra")],
            s.graphics_preset.as_param(),
        );
        Self::fill_dropdown(
            ui,
            OA_AA_DD,
            &[("Off", "off"), ("FXAA", "fxaa"), ("SMAA", "smaa"), ("MSAA 4x", "msaa4x")],
            s.aa_mode.as_param(),
        );
        Self::set_toggle(ui, OA_VSYNC_TOGGLE, s.vsync);
        ui.slider_set_value(
            &p(OA_BRIGHTNESS_SLIDER),
            (s.brightness * 100.0).clamp(OA_BRIGHTNESS_PCT_RANGE.0, OA_BRIGHTNESS_PCT_RANGE.1),
            true,
        );
        Self::set_toggle(ui, OA_DYNAMIC_SHADOWS_TOGGLE, s.dynamic_shadows);
        Self::set_toggle(ui, OA_SSAO_TOGGLE, s.ssao);
        Self::set_toggle(ui, OA_BLOOM_TOGGLE, s.bloom);
        Self::set_toggle(ui, OA_NIGHT_LIGHTS_TOGGLE, s.night_lights);
        Self::set_toggle(ui, OA_REFLECTIONS_TOGGLE, s.ray_tracing_reflections);
        Self::set_toggle(ui, OA_ATMOSPHERE_TOGGLE, s.volumetric_atmosphere);
        ui.slider_set_value(
            &p(OA_UI_SCALE_SLIDER),
            (s.ui_scale * 100.0).clamp(OA_UI_SCALE_PCT_RANGE.0, OA_UI_SCALE_PCT_RANGE.1),
            true,
        );
        Self::set_toggle(ui, OA_WASD_PAN_TOGGLE, s.wasd_camera_pan);
        Self::set_toggle(ui, OA_CLAMP_MOUSE_TOGGLE, s.clamp_mouse);
        ui.slider_set_value(
            &p(OA_MODERN_FOV_SLIDER),
            s.modern_fov_deg.clamp(OA_MODERN_FOV_RANGE.0, OA_MODERN_FOV_RANGE.1),
            true,
        );
    }

    fn read_openallies(&mut self, ui: &mut Ui) {
        self.live_openallies = self.openallies.clone();
        self.openallies_update = None;
        Self::write_openallies_controls(ui, &self.openallies);
    }

    fn collect_openallies_from_widgets(&self, ui: &Ui) -> OpenAlliesSettings {
        let mut s = self.openallies.clone();
        if let Some(v) = Self::dropdown_param(ui, OA_UI_MODE_DD).and_then(|x| OpenAlliesStyle::from_param(&x)) {
            s.ui = v;
        }
        if let Some(v) = Self::dropdown_param(ui, OA_GRAPHICS_MODE_DD).and_then(|x| OpenAlliesStyle::from_param(&x)) {
            s.graphics = v;
        }
        if let Some(v) = Self::dropdown_param(ui, OA_CAMERA_POV_DD).and_then(|x| OpenAlliesStyle::from_param(&x)) {
            s.camera_pov = v;
        }
        if let Some(v) = Self::dropdown_param(ui, OA_WINDOW_MODE_DD).and_then(|x| OpenAlliesWindowMode::from_param(&x)) {
            s.window_mode = v;
        }
        if let Some(v) = Self::dropdown_param(ui, OA_FPS_LIMIT_DD).and_then(|x| x.parse::<u32>().ok()) {
            s.fps_limit = v;
        }
        if let Some(v) = Self::dropdown_param(ui, OA_LEGACY_ASPECT_DD).and_then(|x| OpenAlliesLegacyAspect::from_param(&x)) {
            s.legacy_hud_aspect = v;
        }
        if let Some(v) = Self::dropdown_param(ui, OA_QUALITY_DD).and_then(|x| OpenAlliesQuality::from_param(&x)) {
            s.graphics_preset = v;
        }
        if let Some(v) = Self::dropdown_param(ui, OA_AA_DD).and_then(|x| OpenAlliesAaMode::from_param(&x)) {
            s.aa_mode = v;
        }
        if ui.widget(&p(OA_VSYNC_TOGGLE)).is_some() {
            s.vsync = Self::toggle_on(ui, OA_VSYNC_TOGGLE);
        }
        if let Some(v) = ui.slider_value(&p(OA_BRIGHTNESS_SLIDER)) {
            s.brightness = (v / 100.0).clamp(OA_BRIGHTNESS_PCT_RANGE.0 / 100.0, OA_BRIGHTNESS_PCT_RANGE.1 / 100.0);
        }
        if ui.widget(&p(OA_DYNAMIC_SHADOWS_TOGGLE)).is_some() {
            s.dynamic_shadows = Self::toggle_on(ui, OA_DYNAMIC_SHADOWS_TOGGLE);
        }
        if ui.widget(&p(OA_SSAO_TOGGLE)).is_some() {
            s.ssao = Self::toggle_on(ui, OA_SSAO_TOGGLE);
        }
        if ui.widget(&p(OA_BLOOM_TOGGLE)).is_some() {
            s.bloom = Self::toggle_on(ui, OA_BLOOM_TOGGLE);
        }
        if ui.widget(&p(OA_NIGHT_LIGHTS_TOGGLE)).is_some() {
            s.night_lights = Self::toggle_on(ui, OA_NIGHT_LIGHTS_TOGGLE);
        }
        if ui.widget(&p(OA_REFLECTIONS_TOGGLE)).is_some() {
            s.ray_tracing_reflections = Self::toggle_on(ui, OA_REFLECTIONS_TOGGLE);
        }
        if ui.widget(&p(OA_ATMOSPHERE_TOGGLE)).is_some() {
            s.volumetric_atmosphere = Self::toggle_on(ui, OA_ATMOSPHERE_TOGGLE);
        }
        if let Some(v) = ui.slider_value(&p(OA_UI_SCALE_SLIDER)) {
            s.ui_scale = (v / 100.0).clamp(OA_UI_SCALE_PCT_RANGE.0 / 100.0, OA_UI_SCALE_PCT_RANGE.1 / 100.0);
        }
        if ui.widget(&p(OA_WASD_PAN_TOGGLE)).is_some() {
            s.wasd_camera_pan = Self::toggle_on(ui, OA_WASD_PAN_TOGGLE);
        }
        if ui.widget(&p(OA_CLAMP_MOUSE_TOGGLE)).is_some() {
            s.clamp_mouse = Self::toggle_on(ui, OA_CLAMP_MOUSE_TOGGLE);
        }
        if let Some(v) = ui.slider_value(&p(OA_MODERN_FOV_SLIDER)) {
            s.modern_fov_deg = v.clamp(OA_MODERN_FOV_RANGE.0, OA_MODERN_FOV_RANGE.1);
        }
        s
    }

    fn sync_oa_style_preset(ui: &mut Ui) {
        let ui_mode = Self::dropdown_param(ui, OA_UI_MODE_DD).and_then(|x| OpenAlliesStyle::from_param(&x));
        let gfx_mode = Self::dropdown_param(ui, OA_GRAPHICS_MODE_DD).and_then(|x| OpenAlliesStyle::from_param(&x));
        let cam_mode = Self::dropdown_param(ui, OA_CAMERA_POV_DD).and_then(|x| OpenAlliesStyle::from_param(&x));
        let preset = match (ui_mode, gfx_mode, cam_mode) {
            (Some(OpenAlliesStyle::Modern), Some(OpenAlliesStyle::Modern), Some(OpenAlliesStyle::Modern)) => "modern",
            (Some(OpenAlliesStyle::Legacy), Some(OpenAlliesStyle::Legacy), Some(OpenAlliesStyle::Legacy)) => "legacy",
            _ => "custom",
        };
        Self::select_dropdown_param(ui, OA_STYLE_PRESET_DD, preset);
    }

    /// Queue a safe live preview while the Legacy Options dialog stays open: keeps `ui`,
    /// `window_mode`, and `legacy_hud_aspect` at the pre-open snapshot until OK so the
    /// dialog never closes or shifts under the cursor mid-edit.
    fn queue_oa_preview(&mut self) {
        let mut preview = self.openallies.clone();
        preview.ui = self.live_openallies.ui;
        preview.window_mode = self.live_openallies.window_mode;
        preview.legacy_hud_aspect = self.live_openallies.legacy_hud_aspect;
        self.openallies_update = Some(OpenAlliesUpdate::Preview(preview));
    }

    fn apply_openallies(&mut self, ui: &Ui) {
        self.openallies = self.collect_openallies_from_widgets(ui);
        self.openallies_update = Some(OpenAlliesUpdate::Apply(self.openallies.clone()));
    }

    fn defaults_openallies(&mut self, ui: &mut Ui) {
        self.openallies = OpenAlliesSettings::default();
        Self::write_openallies_controls(ui, &self.openallies);
        self.queue_oa_preview();
    }

    // ---------------------------------------------------------- tabs

    /// `0x674920`: case-sensitive tab name match.
    fn select_tab_name(&mut self, ui: &mut Ui, name: &str) -> Vec<Effect> {
        if let Some(i) = PAGES.iter().take(self.page_count()).position(|(t, _, _)| *t == name) {
            self.select_tab(ui, i)
        } else {
            // keep the radio group on the current page
            self.select_tab(ui, self.current)
        }
    }

    /// SelectTab (`0x5DF250`) with the VideoPage CanLeave (`0x67CFF0`).
    fn select_tab(&mut self, ui: &mut Ui, i: usize) -> Vec<Effect> {
        let mut out = Vec::new();
        if i != self.current && self.current == 1 && self.resolution_dirty {
            match self.change_mode(ui) {
                Some(eff) => out.push(eff),
                None => {
                    self.flags_for_current(ui);
                    return out;
                }
            }
        }
        self.current = i;
        self.flags_for_current(ui);
        out
    }

    fn flags_for_current(&self, ui: &mut Ui) {
        if let Some(dlg) = ui.widget_mut(PATH) {
            Self::apply_tab_flags(dlg, self.current);
        }
        ui.layout();
    }

    // ---------------------------------------------------------- commands

    /// Handle a UI command; `None` when it is not an options command.
    pub fn command(&mut self, ui: &mut Ui, cmd: &str) -> Option<Vec<Effect>> {
        let (name, arg) = match cmd.split_once(' ') {
            Some((n, a)) => (n, a.trim()),
            None => (cmd, ""),
        };
        let mut out = Vec::new();
        match name {
            "OptionsPanelSelectTab" => out.extend(self.select_tab_name(ui, arg)),
            "OptionsOK" => {
                self.apply_gameplay(ui);
                let (video_done, video_eff) = self.apply_video(ui);
                out.extend(video_eff);
                self.apply_audio(ui);
                out.extend(self.apply_network(ui));
                if self.has_metagame {
                    self.write_toggles(ui, "MetaGamePage/");
                }
                self.apply_openallies(ui);
                if !video_done {
                    self.close_on_ok = false;
                }
                if self.close_on_ok {
                    self.hide(ui);
                    out.push(Effect::Closed);
                }
                self.close_on_ok = true;
                for (ch, var) in [(4u8, "AudioMainVolume"), (0, "Audio2DVolume"), (1, "Audio3DVolume"), (3, "AudioSpeechVolume"), (2, "AudioMusicVolume")] {
                    out.push(Effect::Volume { channel: ch, value: ui.uvars.get_f32(var) });
                }
                out.push(Effect::Save);
            }
            "OptionsCancel" => {
                out.extend(self.cancel_audio(ui));
                if self.camera_zoom_range.is_some() {
                    out.push(Effect::CameraZoom(self.live_zoom));
                }
                if let Some(speed) = self.live_speed {
                    out.push(Effect::GameSpeed(speed));
                }
                self.openallies = self.live_openallies.clone();
                self.openallies_update = Some(OpenAlliesUpdate::Revert(self.live_openallies.clone()));
                self.resolution_dirty = false;
                self.hide(ui);
                out.push(Effect::Closed);
            }
            "OptionsDefaultsConfirm" => {
                let text = ui.strings.resolve("#ui_game_confirm_reset_options");
                let ok = ui.strings.resolve("#button_ok");
                let cancel = ui.strings.resolve("#button_cancel");
                ui.show_message_box(
                    SHARED,
                    MessageBoxRequest { text, buttons: vec![(ok, "OptionsDefaults".into()), (cancel, String::new())] },
                );
            }
            "OptionsDefaults" => {
                out.extend(self.defaults_gameplay(ui));
                self.defaults_video(ui);
                out.extend(self.defaults_audio(ui));
                self.defaults_network(ui);
                if self.has_metagame {
                    self.default_toggles(ui, "MetaGamePage/");
                }
                self.defaults_openallies(ui);
            }
            "OptionsRefreshEngagementAudioOnly" => {
                let on = Self::toggle_on(ui, ENGAGEMENT);
                Self::set_enabled(ui, AUDIO_ONLY, on);
            }
            "OptionsNetworkToggleAutoRefresh" => {
                let on = Self::toggle_on(ui, AUTO_REFRESH);
                Self::set_enabled(ui, REFRESH_TIME, on);
            }
            "OptionsVideoChange" => {
                let (cw, ch) = self.current_mode;
                let lb = p(&format!("{RES_DD}/Listbox"));
                let sel = ui.listbox_selected(&lb).and_then(|i| ui.listbox_entries(&lb).get(i).cloned());
                self.resolution_dirty = sel.is_some_and(|e| e.param != format!("{cw} {ch} 32"));
                self.match_preset(ui);
            }
            "OptionsGraphicsPreset" => self.apply_preset(ui, arg),
            "OptionsChangeDropDown" => self.match_preset(ui),
            "OptionsHotkeySelect" => out.push(Effect::HotkeyConfiguration(arg.to_string())),
            "OptionsToggleDamageNumbers" => {
                let on = Self::toggle_on(ui, "GamePlayPage/MapOptionsPanel/ToggleDamageNumbers");
                Self::set_toggle(ui, "GamePlayPage/MapOptionsPanel/ToggleDamageNumbers", !on);
            }
            "OptionsOaStylePreset" => {
                match arg.to_ascii_lowercase().as_str() {
                    "modern" => {
                        Self::select_dropdown_param(ui, OA_STYLE_PRESET_DD, "modern");
                        Self::select_dropdown_param(ui, OA_UI_MODE_DD, "modern");
                        Self::select_dropdown_param(ui, OA_GRAPHICS_MODE_DD, "modern");
                        Self::select_dropdown_param(ui, OA_CAMERA_POV_DD, "modern");
                    }
                    "legacy" => {
                        Self::select_dropdown_param(ui, OA_STYLE_PRESET_DD, "legacy");
                        Self::select_dropdown_param(ui, OA_UI_MODE_DD, "legacy");
                        Self::select_dropdown_param(ui, OA_GRAPHICS_MODE_DD, "legacy");
                        Self::select_dropdown_param(ui, OA_CAMERA_POV_DD, "legacy");
                    }
                    _ => {}
                }
                self.openallies = self.collect_openallies_from_widgets(ui);
                self.queue_oa_preview();
            }
            "OptionsOaUiMode" => {
                Self::select_dropdown_param(ui, OA_UI_MODE_DD, arg);
                Self::sync_oa_style_preset(ui);
                self.openallies = self.collect_openallies_from_widgets(ui);
                self.queue_oa_preview();
            }
            "OptionsOaGraphicsMode" => {
                Self::select_dropdown_param(ui, OA_GRAPHICS_MODE_DD, arg);
                Self::sync_oa_style_preset(ui);
                self.openallies = self.collect_openallies_from_widgets(ui);
                self.queue_oa_preview();
            }
            "OptionsOaCameraPov" => {
                Self::select_dropdown_param(ui, OA_CAMERA_POV_DD, arg);
                Self::sync_oa_style_preset(ui);
                self.openallies = self.collect_openallies_from_widgets(ui);
                self.queue_oa_preview();
            }
            "OptionsOaToggleFullscreen" => {
                let fs = Self::toggle_on(ui, OA_FULLSCREEN_TOGGLE);
                let target = if fs { "borderless" } else { "windowed" };
                Self::select_dropdown_param(ui, OA_WINDOW_MODE_DD, target);
                self.openallies = self.collect_openallies_from_widgets(ui);
                self.queue_oa_preview();
            }
            "OptionsOaWindowMode" => {
                Self::select_dropdown_param(ui, OA_WINDOW_MODE_DD, arg);
                let fs = !arg.eq_ignore_ascii_case("windowed");
                Self::set_toggle(ui, OA_FULLSCREEN_TOGGLE, fs);
                self.openallies = self.collect_openallies_from_widgets(ui);
                self.queue_oa_preview();
            }
            "OptionsOaQuality" => {
                if let Some(q) = OpenAlliesQuality::from_param(arg) {
                    Self::select_dropdown_param(ui, OA_QUALITY_DD, q.as_param());
                    let mut next = self.collect_openallies_from_widgets(ui);
                    next.apply_quality_preset(q);
                    Self::select_dropdown_param(ui, OA_AA_DD, next.aa_mode.as_param());
                    Self::set_toggle(ui, OA_DYNAMIC_SHADOWS_TOGGLE, next.dynamic_shadows);
                    Self::set_toggle(ui, OA_SSAO_TOGGLE, next.ssao);
                    Self::set_toggle(ui, OA_BLOOM_TOGGLE, next.bloom);
                    Self::set_toggle(ui, OA_NIGHT_LIGHTS_TOGGLE, next.night_lights);
                    Self::set_toggle(ui, OA_REFLECTIONS_TOGGLE, next.ray_tracing_reflections);
                    Self::set_toggle(ui, OA_ATMOSPHERE_TOGGLE, next.volumetric_atmosphere);
                    self.openallies = next;
                    self.queue_oa_preview();
                }
            }
            "OptionsOaFpsLimit" => {
                Self::select_dropdown_param(ui, OA_FPS_LIMIT_DD, arg);
                self.openallies = self.collect_openallies_from_widgets(ui);
                self.queue_oa_preview();
            }
            "OptionsOaLegacyAspect" => {
                Self::select_dropdown_param(ui, OA_LEGACY_ASPECT_DD, arg);
                self.openallies = self.collect_openallies_from_widgets(ui);
                self.queue_oa_preview();
            }
            "OptionsOaAntiAliasing" => {
                Self::select_dropdown_param(ui, OA_AA_DD, arg);
                self.openallies = self.collect_openallies_from_widgets(ui);
                self.queue_oa_preview();
            }
            "OptionsOaChanged" => {
                self.openallies = self.collect_openallies_from_widgets(ui);
                self.queue_oa_preview();
            }
            // registered by the dialog without a handler
            "OptionsNetworkSelectConnection" => {}
            _ => return None,
        }
        ui.layout();
        Some(out)
    }

    /// A slider code functor fired (`UiEvent::Value`).
    pub fn value(&mut self, path: &str, value: f32) -> Option<Vec<Effect>> {
        let rel = path.strip_prefix(&format!("{PATH}/"))?;
        let fx = || self.fx_test.clone();
        Some(match rel {
            CAMZOOM => vec![Effect::CameraZoom(value)],
            GAMESPEED => vec![Effect::GameSpeed(value)],
            // 0x673F40: play fx_test, channel 4
            VOL_MAIN => vec![Effect::PlaySound(fx()), Effect::Volume { channel: 4, value }],
            // 0x673F80: play fx_test, channels 0 and 1
            VOL_FX => vec![Effect::PlaySound(fx()), Effect::Volume { channel: 0, value }, Effect::Volume { channel: 1, value }],
            // 0x673FD0: play speech_test, channel 3
            VOL_SPEECH => vec![Effect::PlaySound(self.speech_test.clone()), Effect::Volume { channel: 3, value }],
            // 0x674010: channel 2
            VOL_MUSIC => vec![Effect::Volume { channel: 2, value }],
            OA_BRIGHTNESS_SLIDER => {
                self.openallies.brightness =
                    (value / 100.0).clamp(OA_BRIGHTNESS_PCT_RANGE.0 / 100.0, OA_BRIGHTNESS_PCT_RANGE.1 / 100.0);
                self.queue_oa_preview();
                Vec::new()
            }
            OA_MODERN_FOV_SLIDER => {
                self.openallies.modern_fov_deg = value.clamp(OA_MODERN_FOV_RANGE.0, OA_MODERN_FOV_RANGE.1);
                self.queue_oa_preview();
                Vec::new()
            }
            OA_UI_SCALE_SLIDER => {
                self.openallies.ui_scale =
                    (value / 100.0).clamp(OA_UI_SCALE_PCT_RANGE.0 / 100.0, OA_UI_SCALE_PCT_RANGE.1 / 100.0);
                self.queue_oa_preview();
                Vec::new()
            }
            _ => return None,
        })
    }
}

/// Hotkey configurations (`[0xB36530]+0x5A0`: text `+0x10`, IDS `+8`).
fn hotkey_configs(ui: &mut Ui) -> Vec<(String, String)> {
    let file = "Localization/Hotkeys/Actions/hotkey_configuration_data.tgi";
    let Ok(root) = ui.store.load_file(file) else { return Vec::new() };
    root.children
        .iter()
        .map(|n| (n.string_or_empty("IDS"), ui.strings.resolve(&n.string_or_empty("name"))))
        .filter(|(i, _)| !i.is_empty())
        .collect()
}

/// Graphics presets (`[0xB36530]+0x37C`: text `+0x38`, IDS `+0x30`) with
/// their values in [`PRESET_VARS`] order.
fn graphics_presets(ui: &mut Ui) -> Vec<(String, String, [f32; 9])> {
    let Ok(root) = ui.store.load_file("Game/GraphicsPresets/GraphicsPresets.tgi") else { return Vec::new() };
    root.children
        .iter()
        .map(|n| {
            let v = PRESET_VARS.map(|k| {
                let raw = n.string_or_empty(k);
                match raw.trim().to_ascii_lowercase().as_str() {
                    "true" => 1.0,
                    "false" => 0.0,
                    t => crate::uvars::parse_number(t).unwrap_or(0.0) as f32,
                }
            });
            (n.string_or_empty("ids"), ui.strings.resolve(&n.string_or_empty("name")), v)
        })
        .collect()
}

/// Connection types (`[0xB36530]+0x594`).
fn connection_types(ui: &mut Ui) -> Vec<(String, String)> {
    let Ok(root) = ui.store.load_file("Game/connection_types.tgi") else { return Vec::new() };
    root.children
        .iter()
        .map(|n| (n.string_or_empty("ids"), ui.strings.resolve(&n.string_or_empty("name"))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::DataRoot;
    use crate::layout::{Rect, Screen};
    use crate::ui::{MouseButton, UiEvent};

    fn make_ui(width: i32, height: i32) -> Option<Ui> {
        let data = DataRoot::workspace_default();
        if !data.root().is_dir() {
            return None;
        }
        Some(Ui::new(data, Screen { width, height }))
    }

    fn rects_overlap(a: Rect, b: Rect) -> bool {
        let eps = 0.5;
        a.l < b.r - eps && a.r > b.l + eps && a.t < b.b - eps && a.b > b.t + eps
    }

    fn click_center(ui: &mut Ui, path: &str) {
        let r = ui.widget(path).unwrap_or_else(|| panic!("missing widget {path}")).root.outer.rect;
        let (x, y) = ((r.l + r.r) * 0.5, (r.t + r.b) * 0.5);
        ui.mouse_down(x, y, MouseButton::Left);
        ui.mouse_up(x, y, MouseButton::Left);
    }

    #[test]
    fn all_22_native_openallies_widgets_load_non_overlapping_above_footer_and_untruncated() {
        for (sw, sh) in [(1024, 768), (1600, 900), (1920, 1080)] {
            let Some(mut ui) = make_ui(sw, sh) else { return };
            let mut opts = Options::new(&mut ui);
            opts.video_modes = vec![(sw, sh, 32), (1024, 768, 32)];
            opts.current_mode = (sw, sh);
            opts.openallies = OpenAlliesSettings {
                ui: OpenAlliesStyle::Legacy,
                graphics: OpenAlliesStyle::Legacy,
                camera_pov: OpenAlliesStyle::Legacy,
                ..Default::default()
            };
            opts.show(&mut ui, "Video");
            ui.update(100);

            // Verify zero load diagnostics on every injected OpenAllies panel & title widget
            for path in [
                OA_VIDEO_PANEL,
                OA_GAMEPLAY_PANEL,
                "VideoPage/OpenAlliesTitle",
                "VideoPage/OpenAlliesDisplayTitle",
                "VideoPage/OpenAlliesFxTitle",
            ] {
                let w = ui.widget(&p(path)).unwrap_or_else(|| panic!("missing {path}"));
                assert!(
                    w.all_diagnostics().is_empty(),
                    "OpenAllies diagnostics on {path} at {sw}x{sh}: {:?}",
                    w.all_diagnostics()
                );
            }

            let footer_top = ["OptionsButtonDefaults", "OptionsButtonOK", "OptionsButtonCancel"]
                .iter()
                .map(|b| ui.widget(&p(b)).unwrap().root.outer.rect.t)
                .fold(f32::INFINITY, f32::min);
            // Bottom metal shelf top sits at y=655/768 (~85.3%); keep every control strictly above 86%.
            let max_allowed_b = (sh as f32 * 0.86).min(footer_top - 4.0);

            // Verify VideoPage native titles + all 18 VideoPage OpenAllies widgets
            assert!(ui.widget(&p(OA_VIDEO_PANEL)).is_some());
            for title in [
                "VideoPage/OpenAlliesTitle",
                "VideoPage/OpenAlliesDisplayTitle",
                "VideoPage/OpenAlliesFxTitle",
            ] {
                let w = ui.widget(&p(title)).unwrap_or_else(|| panic!("missing {title}"));
                assert!(w.loaded && w.flags & wf::SHOWN != 0);
                let r = w.root.outer.rect;
                assert!(r.width() > 20.0 && r.height() > 10.0, "{title} degenerate rect {r:?}");
            }

            let video_widgets = [
                OA_STYLE_PRESET_DD,
                OA_UI_MODE_DD,
                OA_GRAPHICS_MODE_DD,
                OA_CAMERA_POV_DD,
                OA_WINDOW_MODE_DD,
                OA_FULLSCREEN_TOGGLE,
                OA_FPS_LIMIT_DD,
                OA_LEGACY_ASPECT_DD,
                OA_QUALITY_DD,
                OA_AA_DD,
                OA_VSYNC_TOGGLE,
                OA_BRIGHTNESS_SLIDER,
                OA_DYNAMIC_SHADOWS_TOGGLE,
                OA_SSAO_TOGGLE,
                OA_BLOOM_TOGGLE,
                OA_NIGHT_LIGHTS_TOGGLE,
                OA_REFLECTIONS_TOGGLE,
                OA_ATMOSPHERE_TOGGLE,
            ];
            let mut video_rects: Vec<(&str, Rect)> = Vec::new();
            for &rel in &video_widgets {
                let w = ui.widget(&p(rel)).unwrap_or_else(|| panic!("missing {rel}"));
                assert!(w.loaded, "{rel} not loaded");
                assert!(w.flags & wf::SHOWN != 0, "{rel} not shown on Video tab");
                let r = w.root.outer.rect;
                assert!(r.width() > 40.0 && r.height() >= 18.0, "{rel} bad rect {r:?} at {sw}x{sh}");
                assert!(
                    r.b <= max_allowed_b,
                    "{rel} bottom {:.1} intrudes near footer {:.1} at {sw}x{sh}",
                    r.b,
                    footer_top
                );
                assert!(r.r <= sw as f32, "{rel} clips right edge at {sw}x{sh}");
                video_rects.push((rel, r));
            }
            // Check pairwise non-overlap among all VideoPage OpenAllies widgets + original Video widgets.
            for &orig in &[
                RES_DD,
                PRESET_DD,
                LOD,
                PARTICLES,
                "VideoPage/GraphicsOptionsPanel/ToggleRenderFootsteps",
                "VideoPage/GraphicsOptionsPanel/ToggleTerrainHighQuality",
                "VideoPage/GraphicsOptionsPanel/ToggleTerrainTrilinearFiltering",
                DOUBLE_DENSITY,
                "VideoPage/GraphicsOptionsPanel/ToggleRenderUnitFog",
                "VideoPage/GraphicsOptionsPanel/ToggleRenderHighQualityTextures",
                "VideoPage/GraphicsOptionsPanel/ToggleRenderDecals",
            ] {
                video_rects.push((orig, ui.widget(&p(orig)).unwrap().root.outer.rect));
            }
            for i in 0..video_rects.len() {
                for j in (i + 1)..video_rects.len() {
                    assert!(
                        !rects_overlap(video_rects[i].1, video_rects[j].1),
                        "VideoPage overlap at {sw}x{sh}: {} {:?} vs {} {:?}",
                        video_rects[i].0,
                        video_rects[i].1,
                        video_rects[j].0,
                        video_rects[j].1
                    );
                }
            }

            // Check dropdown popup Z-order: opening Style Preset places its Listbox LAST in draw_list.
            click_center(&mut ui, &p(OA_STYLE_PRESET_DD));
            ui.update(120);
            assert!(ui.widget(&p(OA_STYLE_PRESET_DD)).unwrap().flags & wf::OPEN != 0);
            let dl = ui.draw_list();
            let last_lb_idx = dl
                .commands
                .iter()
                .rposition(|c| c.widget.contains("DropDownOaStylePreset/Listbox"))
                .expect("open dropdown listbox missing from draw list");
            let last_video_idx = dl
                .commands
                .iter()
                .rposition(|c| c.widget.contains("ToggleOaAtmosphere"))
                .expect("ToggleOaAtmosphere missing from draw list");
            assert!(last_lb_idx > last_video_idx, "dropdown popup must draw on top of all bay controls");
            ui.dropdown_close(&p(OA_STYLE_PRESET_DD));

            // Check every dropdown option displays without ellipsis truncation at 1024x768..1920x1080.
            for &dd in &[
                OA_STYLE_PRESET_DD,
                OA_UI_MODE_DD,
                OA_GRAPHICS_MODE_DD,
                OA_CAMERA_POV_DD,
                OA_WINDOW_MODE_DD,
                OA_FPS_LIMIT_DD,
                OA_LEGACY_ASPECT_DD,
                OA_QUALITY_DD,
                OA_AA_DD,
            ] {
                let count = ui.listbox_entries(&p(&format!("{dd}/Listbox"))).len();
                assert!(count >= 2, "{dd} should have >=2 entries");
                for idx in 0..count {
                    ui.dropdown_select(&p(dd), idx);
                    let sel = ui.widget(&p(&format!("{dd}/SelectedItem"))).unwrap().list_item().unwrap();
                    assert!(
                        !sel.truncated,
                        "dropdown {dd} entry {idx} ('{}') truncated at {sw}x{sh}",
                        sel.text
                    );
                }
            }

            // Verify dropdown caption widths & toggle label widths fit cleanly in their native bars
            for caption in [
                "Style Preset",
                "Interface (UI)",
                "Graphics",
                "Camera POV",
                "Window Mode",
                "FPS Limit",
                "Legacy Aspect",
                "Modern Quality",
                "Anti-Aliasing",
            ] {
                let (w, _, _) = ui.measure_text("medium", caption, 0.0);
                assert!(
                    w <= 112.0,
                    "dropdown caption '{caption}' width {w:.1} exceeds 112 ref units at {sw}x{sh}"
                );
            }
            for toggle_lbl in [
                "Fullscreen",
                "V-Sync",
                "Dynamic Soft Shadows",
                "SSAO",
                "HDR Physical Bloom",
                "Night Lights & Headlights",
                "Reflections (SSR)",
                "Volumetric Atmosphere",
                "WASD Camera Pan",
                "Clamp Mouse",
            ] {
                let (w, _, _) = ui.measure_text("medium", toggle_lbl, 0.0);
                assert!(
                    w <= 202.0,
                    "toggle label '{toggle_lbl}' width {w:.1} exceeds 202 ref units at {sw}x{sh}"
                );
            }

            // Verify native slider bound & current value labels populate accurately
            let label_text = |ui: &Ui, rel: &str| -> String {
                match &ui.widget(&p(rel)).unwrap().sub_ve.as_ref().unwrap().kind {
                    VeKind::Label(l) => l.text.clone(),
                    _ => panic!("{rel} is not a Label"),
                }
            };
            assert_eq!(label_text(&ui, &format!("{OA_BRIGHTNESS_SLIDER}/MinBoundLabel")), "50");
            assert_eq!(label_text(&ui, &format!("{OA_BRIGHTNESS_SLIDER}/MaxBoundLabel")), "150");
            assert_eq!(label_text(&ui, &format!("{OA_BRIGHTNESS_SLIDER}/CurrentValueLabel")), "100");
            assert_eq!(label_text(&ui, &format!("{OA_MODERN_FOV_SLIDER}/MinBoundLabel")), "32");
            assert_eq!(label_text(&ui, &format!("{OA_MODERN_FOV_SLIDER}/MaxBoundLabel")), "55");
            assert_eq!(label_text(&ui, &format!("{OA_MODERN_FOV_SLIDER}/CurrentValueLabel")), "40");
            assert_eq!(label_text(&ui, &format!("{OA_UI_SCALE_SLIDER}/MinBoundLabel")), "75");
            assert_eq!(label_text(&ui, &format!("{OA_UI_SCALE_SLIDER}/MaxBoundLabel")), "150");
            assert_eq!(label_text(&ui, &format!("{OA_UI_SCALE_SLIDER}/CurrentValueLabel")), "100");

            // Switch to Gameplay tab and verify all 4 Gameplay OpenAllies widgets + zero overlap.
            opts.command(&mut ui, "OptionsPanelSelectTab Gameplay").unwrap();
            ui.update(150);
            assert!(ui.widget(&p(OA_GAMEPLAY_PANEL)).is_some());
            let gp_widgets = [
                OA_UI_SCALE_SLIDER,
                OA_WASD_PAN_TOGGLE,
                OA_CLAMP_MOUSE_TOGGLE,
                OA_MODERN_FOV_SLIDER,
            ];
            let mut gp_rects: Vec<(&str, Rect)> = Vec::new();
            for &rel in &gp_widgets {
                let w = ui.widget(&p(rel)).unwrap_or_else(|| panic!("missing {rel}"));
                assert!(w.loaded && w.flags & wf::SHOWN != 0, "{rel} not shown on Gameplay tab");
                let r = w.root.outer.rect;
                assert!(r.width() > 40.0 && r.height() >= 18.0, "{rel} bad rect {r:?}");
                assert!(r.b <= max_allowed_b, "{rel} bottom {:.1} intrudes near footer at {sw}x{sh}", r.b);
                gp_rects.push((rel, r));
            }
            for &orig in &[
                "GamePlayPage/UIOptionsPanel/ToggleCameraRotate",
                "GamePlayPage/UIOptionsPanel/ToggleToolTips",
                "GamePlayPage/UIOptionsPanel/ToggleConfirmationDialog",
                "GamePlayPage/UIOptionsPanel/ToggleShowVFXObjectName",
                "GamePlayPage/MapOptionsPanel/ToggleDamageNumbers",
                "GamePlayPage/MapOptionsPanel/ToggleZoneSupply",
                "GamePlayPage/MapOptionsPanel/ToggleElapsedGameTime",
            ] {
                gp_rects.push((orig, ui.widget(&p(orig)).unwrap().root.outer.rect));
            }
            for i in 0..gp_rects.len() {
                for j in (i + 1)..gp_rects.len() {
                    assert!(
                        !rects_overlap(gp_rects[i].1, gp_rects[j].1),
                        "GamePlayPage overlap at {sw}x{sh}: {} {:?} vs {} {:?}",
                        gp_rects[i].0,
                        gp_rects[i].1,
                        gp_rects[j].0,
                        gp_rects[j].1
                    );
                }
            }
        }
    }

    #[test]
    fn openallies_settings_round_trip_preset_fullscreen_quality_cancel_defaults_and_ok() {
        let Some(mut ui) = make_ui(1600, 900) else { return };
        let mut opts = Options::new(&mut ui);
        opts.video_modes = vec![(1600, 900, 32)];
        opts.current_mode = (1600, 900);
        opts.openallies = OpenAlliesSettings {
            ui: OpenAlliesStyle::Legacy,
            graphics: OpenAlliesStyle::Legacy,
            camera_pov: OpenAlliesStyle::Legacy,
            window_mode: OpenAlliesWindowMode::Windowed,
            fps_limit: 60,
            legacy_hud_aspect: OpenAlliesLegacyAspect::Stretch,
            graphics_preset: OpenAlliesQuality::High,
            aa_mode: OpenAlliesAaMode::Fxaa,
            vsync: true,
            brightness: 1.15,
            dynamic_shadows: true,
            ssao: false,
            bloom: true,
            night_lights: false,
            ray_tracing_reflections: true,
            volumetric_atmosphere: false,
            wasd_camera_pan: false,
            clamp_mouse: true,
            modern_fov_deg: 46.0,
            ui_scale: 1.20,
        };
        let initial = opts.openallies.clone();
        opts.show(&mut ui, "Video");
        ui.update(100);

        // Initial read matches all 22 controls
        assert_eq!(Options::dropdown_param(&ui, OA_STYLE_PRESET_DD).as_deref(), Some("legacy"));
        assert_eq!(Options::dropdown_param(&ui, OA_UI_MODE_DD).as_deref(), Some("legacy"));
        assert_eq!(Options::dropdown_param(&ui, OA_GRAPHICS_MODE_DD).as_deref(), Some("legacy"));
        assert_eq!(Options::dropdown_param(&ui, OA_CAMERA_POV_DD).as_deref(), Some("legacy"));
        assert_eq!(Options::dropdown_param(&ui, OA_WINDOW_MODE_DD).as_deref(), Some("windowed"));
        assert!(!Options::toggle_on(&ui, OA_FULLSCREEN_TOGGLE));
        assert_eq!(Options::dropdown_param(&ui, OA_FPS_LIMIT_DD).as_deref(), Some("60"));
        assert_eq!(Options::dropdown_param(&ui, OA_LEGACY_ASPECT_DD).as_deref(), Some("stretch"));
        assert_eq!(Options::dropdown_param(&ui, OA_QUALITY_DD).as_deref(), Some("high"));
        assert_eq!(Options::dropdown_param(&ui, OA_AA_DD).as_deref(), Some("fxaa"));
        assert!(Options::toggle_on(&ui, OA_VSYNC_TOGGLE));
        assert_eq!(ui.slider_value(&p(OA_BRIGHTNESS_SLIDER)), Some(115.0));
        assert!(Options::toggle_on(&ui, OA_DYNAMIC_SHADOWS_TOGGLE));
        assert!(!Options::toggle_on(&ui, OA_SSAO_TOGGLE));
        assert!(Options::toggle_on(&ui, OA_BLOOM_TOGGLE));
        assert!(!Options::toggle_on(&ui, OA_NIGHT_LIGHTS_TOGGLE));
        assert!(Options::toggle_on(&ui, OA_REFLECTIONS_TOGGLE));
        assert!(!Options::toggle_on(&ui, OA_ATMOSPHERE_TOGGLE));
        assert_eq!(ui.slider_value(&p(OA_UI_SCALE_SLIDER)), Some(120.0));
        assert!(!Options::toggle_on(&ui, OA_WASD_PAN_TOGGLE));
        assert!(Options::toggle_on(&ui, OA_CLAMP_MOUSE_TOGGLE));
        assert_eq!(ui.slider_value(&p(OA_MODERN_FOV_SLIDER)), Some(46.0));

        // 1) Style Preset -> All Modern immediately updates UI, Graphics, Camera POV (and preview keeps UI=Legacy until OK)
        opts.command(&mut ui, "OptionsOaStylePreset modern").unwrap();
        assert_eq!(Options::dropdown_param(&ui, OA_UI_MODE_DD).as_deref(), Some("modern"));
        assert_eq!(Options::dropdown_param(&ui, OA_GRAPHICS_MODE_DD).as_deref(), Some("modern"));
        assert_eq!(Options::dropdown_param(&ui, OA_CAMERA_POV_DD).as_deref(), Some("modern"));
        let prev = opts.take_openallies_update().expect("preview expected");
        match prev {
            OpenAlliesUpdate::Preview(s) => {
                assert_eq!(s.ui, OpenAlliesStyle::Legacy, "preview keeps Legacy UI open until OK");
                assert_eq!(s.graphics, OpenAlliesStyle::Modern);
                assert_eq!(s.camera_pov, OpenAlliesStyle::Modern);
            }
            other => panic!("expected Preview, got {other:?}"),
        }

        // 2) Fullscreen toggle syncs Window Mode dropdown, and Window Mode -> Fullscreen keeps Fullscreen ON
        click_center(&mut ui, &p(OA_FULLSCREEN_TOGGLE));
        for e in ui.take_events() {
            if let UiEvent::Command { command, .. } = e {
                opts.command(&mut ui, &command);
            }
        }
        assert!(Options::toggle_on(&ui, OA_FULLSCREEN_TOGGLE));
        assert_eq!(Options::dropdown_param(&ui, OA_WINDOW_MODE_DD).as_deref(), Some("borderless"));
        opts.command(&mut ui, "OptionsOaWindowMode windowed").unwrap();
        assert!(!Options::toggle_on(&ui, OA_FULLSCREEN_TOGGLE));

        // 3) Modern Quality -> Low cascades to FX toggles & Anti-Aliasing
        opts.command(&mut ui, "OptionsOaQuality low").unwrap();
        assert_eq!(Options::dropdown_param(&ui, OA_AA_DD).as_deref(), Some("off"));
        assert!(Options::toggle_on(&ui, OA_DYNAMIC_SHADOWS_TOGGLE));
        assert!(!Options::toggle_on(&ui, OA_SSAO_TOGGLE));
        assert!(!Options::toggle_on(&ui, OA_BLOOM_TOGGLE));
        assert!(Options::toggle_on(&ui, OA_NIGHT_LIGHTS_TOGGLE));
        assert!(!Options::toggle_on(&ui, OA_REFLECTIONS_TOGGLE));
        assert!(!Options::toggle_on(&ui, OA_ATMOSPHERE_TOGGLE));

        // 4) Slider value updates Brightness / Modern FOV / UI Scale
        opts.value(&p(OA_BRIGHTNESS_SLIDER), 130.0).unwrap();
        opts.value(&p(OA_MODERN_FOV_SLIDER), 50.0).unwrap();
        opts.value(&p(OA_UI_SCALE_SLIDER), 90.0).unwrap();
        assert!((opts.openallies.brightness - 1.30).abs() < 1e-5);
        assert!((opts.openallies.modern_fov_deg - 50.0).abs() < 1e-5);
        assert!((opts.openallies.ui_scale - 0.90).abs() < 1e-5);

        // 5) Cancel cleanly reverts all unsaved changes back to initial snapshot
        opts.command(&mut ui, "OptionsCancel").unwrap();
        assert_eq!(opts.openallies, initial);
        assert_eq!(opts.take_openallies_update(), Some(OpenAlliesUpdate::Revert(initial.clone())));

        // 6) Re-open, click Defaults, then OK -> commits factory defaults including Modern UI!
        opts.show(&mut ui, "Video");
        opts.command(&mut ui, "OptionsDefaults").unwrap();
        assert_eq!(Options::dropdown_param(&ui, OA_STYLE_PRESET_DD).as_deref(), Some("modern"));
        assert_eq!(Options::dropdown_param(&ui, OA_FPS_LIMIT_DD).as_deref(), Some("0"));
        assert_eq!(Options::dropdown_param(&ui, OA_QUALITY_DD).as_deref(), Some("ultra"));
        assert_eq!(Options::dropdown_param(&ui, OA_AA_DD).as_deref(), Some("smaa"));
        assert_eq!(ui.slider_value(&p(OA_BRIGHTNESS_SLIDER)), Some(100.0));
        assert_eq!(ui.slider_value(&p(OA_MODERN_FOV_SLIDER)), Some(40.0));
        assert_eq!(ui.slider_value(&p(OA_UI_SCALE_SLIDER)), Some(100.0));

        let effects = opts.command(&mut ui, "OptionsOK").unwrap();
        assert!(effects.contains(&Effect::Closed));
        assert!(effects.contains(&Effect::Save));
        assert_eq!(opts.take_openallies_update(), Some(OpenAlliesUpdate::Apply(OpenAlliesSettings::default())));
    }
}
