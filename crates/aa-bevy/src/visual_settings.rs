#![allow(dead_code)]

//! Persistent user-facing visual, camera, graphics, and UI style settings.
//!
//! Stored in `<own_profile>/openallies_visuals.toml` and overridden at launch by
//! deterministic environment variables (`AA_STYLE_CAMERA`, `AA_STYLE_GRAPHICS`,
//! `AA_STYLE_UI`, `AA_STYLE_ALL`, `AA_WASD_PAN`, etc.) so every Modern / Legacy
//! mix-and-match combination can be switched live in-game or verified headlessly.

use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PresentMode, PrimaryWindow, WindowMode};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Per-category Modern vs Legacy style toggle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StyleMode {
    #[default]
    Modern,
    Legacy,
}

impl StyleMode {
    pub const ALL: [Self; 2] = [Self::Modern, Self::Legacy];

    #[inline]
    pub const fn is_modern(self) -> bool {
        matches!(self, Self::Modern)
    }

    #[inline]
    pub const fn is_legacy(self) -> bool {
        matches!(self, Self::Legacy)
    }

    #[inline]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Modern => Self::Legacy,
            Self::Legacy => Self::Modern,
        }
    }

    #[inline]
    pub fn toggle(&mut self) {
        *self = self.toggled();
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Modern => "Modern",
            Self::Legacy => "Legacy",
        }
    }

    pub fn parse_env(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "modern" | "1" | "true" | "on" | "new" => Some(Self::Modern),
            "legacy" | "0" | "false" | "off" | "classic" | "original" => Some(Self::Legacy),
            _ => None,
        }
    }
}

/// Overall Modern Graphics quality preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphicsPreset {
    Low,
    Medium,
    High,
    #[default]
    Ultra,
}

impl GraphicsPreset {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Ultra];

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Ultra => "Ultra",
        }
    }

    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Low => Self::Medium,
            Self::Medium => Self::High,
            Self::High => Self::Ultra,
            Self::Ultra => Self::Low,
        }
    }

    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Low => Self::Ultra,
            Self::Medium => Self::Low,
            Self::High => Self::Medium,
            Self::Ultra => Self::High,
        }
    }

    pub fn parse_env(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "low" => Some(Self::Low),
            "medium" | "med" => Some(Self::Medium),
            "high" => Some(Self::High),
            "ultra" | "max" => Some(Self::Ultra),
            _ => None,
        }
    }
}

/// Aspect ratio handling when `VisualSettings::ui` is set to `StyleMode::Legacy`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegacyHudAspect {
    #[default]
    Unstretched4x3,
    ClassicStretched,
}

impl LegacyHudAspect {
    pub const ALL: [Self; 2] = [Self::Unstretched4x3, Self::ClassicStretched];

    #[inline]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Unstretched4x3 => Self::ClassicStretched,
            Self::ClassicStretched => Self::Unstretched4x3,
        }
    }

    #[inline]
    pub fn toggle(&mut self) {
        *self = self.toggled();
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Unstretched4x3 => "Unstretched 4:3",
            Self::ClassicStretched => "Classic Stretched",
        }
    }

    pub fn parse_env(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "unstretched" | "unstretched4x3" | "unstretched_4x3" | "4x3" | "4:3" | "pillarbox" => {
                Some(Self::Unstretched4x3)
            }
            "stretched" | "classic" | "classicstretched" | "classic_stretched" | "stretch" => {
                Some(Self::ClassicStretched)
            }
            _ => None,
        }
    }
}

/// Anti-aliasing mode used in Modern Graphics mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AaMode {
    Off,
    Fxaa,
    #[default]
    Smaa,
    Msaa4x,
}

impl AaMode {
    pub const ALL: [Self; 4] = [Self::Off, Self::Fxaa, Self::Smaa, Self::Msaa4x];

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Fxaa => "FXAA",
            Self::Smaa => "SMAA",
            Self::Msaa4x => "MSAA 4x",
        }
    }

    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Fxaa,
            Self::Fxaa => Self::Smaa,
            Self::Smaa => Self::Msaa4x,
            Self::Msaa4x => Self::Off,
        }
    }

    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Off => Self::Msaa4x,
            Self::Fxaa => Self::Off,
            Self::Smaa => Self::Fxaa,
            Self::Msaa4x => Self::Smaa,
        }
    }

    pub fn parse_env(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "0" => Some(Self::Off),
            "fxaa" => Some(Self::Fxaa),
            "smaa" => Some(Self::Smaa),
            "msaa" | "msaa4x" | "msaa_4x" | "4x" => Some(Self::Msaa4x),
            _ => None,
        }
    }
}

/// Primary window presentation mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowDisplayMode {
    #[default]
    Windowed,
    BorderlessFullscreen,
    Fullscreen,
}

impl WindowDisplayMode {
    pub const ALL: [Self; 3] = [Self::Windowed, Self::BorderlessFullscreen, Self::Fullscreen];

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Windowed => "Windowed",
            Self::BorderlessFullscreen => "Borderless Fullscreen",
            Self::Fullscreen => "Fullscreen",
        }
    }

    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Windowed => Self::BorderlessFullscreen,
            Self::BorderlessFullscreen => Self::Fullscreen,
            Self::Fullscreen => Self::Windowed,
        }
    }

    #[inline]
    pub const fn prev(self) -> Self {
        match self {
            Self::Windowed => Self::Fullscreen,
            Self::BorderlessFullscreen => Self::Windowed,
            Self::Fullscreen => Self::BorderlessFullscreen,
        }
    }

    pub fn to_bevy_window_mode(self) -> WindowMode {
        match self {
            Self::Windowed => WindowMode::Windowed,
            Self::BorderlessFullscreen => {
                WindowMode::BorderlessFullscreen(bevy::window::MonitorSelection::Current)
            }
            Self::Fullscreen => WindowMode::Fullscreen(
                bevy::window::MonitorSelection::Current,
                bevy::window::VideoModeSelection::Current,
            ),
        }
    }
}

/// Allowed UI scale range (`VisualSettings::ui_scale`).
pub const UI_SCALE_RANGE: (f32, f32) = (0.75, 1.50);
/// Allowed Modern 3D camera vertical FOV range in degrees (`VisualSettings::modern_fov_deg`).
pub const MODERN_FOV_RANGE_DEG: (f32, f32) = (32.0, 55.0);
/// Allowed brightness multiplier range (`VisualSettings::brightness`).
pub const BRIGHTNESS_RANGE: (f32, f32) = (0.50, 1.50);

/// Common FPS limit steps offered in the Settings UI (`0` = Uncapped).
pub const FPS_LIMIT_STEPS: [u32; 6] = [0, 30, 60, 120, 144, 240];

const fn default_true() -> bool {
    true
}

const fn default_legacy_style() -> StyleMode {
    StyleMode::Legacy
}

fn parse_bool_env(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" => Some(true),
        "0" | "false" | "off" | "no" => Some(false),
        _ => None,
    }
}

/// Live-applying visual, camera, graphics, display, and UI style settings.
///
/// The 3 active style categories (`camera_pov`, `graphics`, `ui`) can be mixed
/// and matched independently between [`StyleMode::Modern`] and
/// [`StyleMode::Legacy`] at runtime with immediate visual effect, while
/// authentic original Axis & Allies world visuals (regiment banners, per-soldier
/// ground health bars, selection outlines, and green supply borders) always
/// render cleanly on the battlefield.
#[derive(Resource, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisualSettings {
    /// Modern 3D deep perspective + unstretched aspect vs Legacy 15 deg fixed 4:3 camera.
    pub camera_pov: StyleMode,
    /// Modern HDR/PBR/SSAO/SSR/Bloom/dynamic lights vs Legacy exact D3D9 rendering.
    pub graphics: StyleMode,
    /// Retained for backward-compatible `openallies_visuals.toml` deserialization;
    /// always kept at `StyleMode::Legacy` so authentic original world visuals render.
    #[serde(default = "default_legacy_style")]
    pub visual_design: StyleMode,
    /// Modern remastered widescreen UI vs Legacy `.tgi` UI.
    pub ui: StyleMode,
    /// W A S D move the camera, the modern and the legacy one (default `true`).
    #[serde(default = "default_true")]
    pub wasd_camera_pan: bool,
    /// The original's film of the five nations plays behind the Modern main menu;
    /// without it a painting stands there.
    #[serde(default = "default_true")]
    pub menu_film: bool,
    /// What the Modern look lays on the ground: the way of an order, the circle
    /// round a selected regiment, and how far a general's power reaches. The
    /// original shows none of it, so it is off until the player turns it on.
    #[serde(default)]
    pub ground_marks: bool,
    /// Aspect-ratio framing used when `ui == StyleMode::Legacy`.
    pub legacy_hud_aspect: LegacyHudAspect,
    /// Modern UI scaling factor (`0.75..=1.50`, default `1.0`).
    pub ui_scale: f32,
    /// Vertical FOV in degrees when `camera_pov == StyleMode::Modern` (`32.0..=55.0`, default `40.0`).
    pub modern_fov_deg: f32,
    /// Overall Modern Graphics quality preset (default `Ultra`).
    pub graphics_preset: GraphicsPreset,
    /// Modern SSR / screen-space reflections & water/specular contact reflections (default `true`).
    pub ray_tracing_reflections: bool,
    /// Screen-Space Ambient Occlusion / GTAO grounding units & buildings (default `true`).
    pub ssao: bool,
    /// HDR energy-conserving physical bloom on fire, explosions, tracers & lamps (default `true`).
    pub bloom: bool,
    /// High-res soft cascaded shadows + contact shadows (default `true`).
    pub dynamic_shadows: bool,
    /// Dynamic point & spot lights on lampposts, buildings, vehicle headlights, fire & explosions (default `true`).
    pub night_lights: bool,
    /// Anti-aliasing mode in Modern Graphics (`Off`, `Fxaa`, `Smaa`, `Msaa4x`).
    pub aa_mode: AaMode,
    /// Vertical sync enabled.
    pub vsync: bool,
    /// Optional frame rate cap (`0` = Uncapped).
    pub fps_limit: u32,
    /// Final exposure / brightness scale (`0.5..=1.5`, default `1.0`).
    pub brightness: f32,
    /// Primary window display mode.
    pub window_mode: WindowDisplayMode,
    /// Confine mouse cursor to the game window during active play.
    pub clamp_mouse: bool,
}

impl Default for VisualSettings {
    fn default() -> Self {
        Self {
            camera_pov: StyleMode::Modern,
            graphics: StyleMode::Modern,
            visual_design: StyleMode::Legacy,
            ui: StyleMode::Modern,
            wasd_camera_pan: true,
            menu_film: true,
            ground_marks: false,
            legacy_hud_aspect: LegacyHudAspect::Unstretched4x3,
            ui_scale: 1.0,
            modern_fov_deg: 40.0,
            graphics_preset: GraphicsPreset::Ultra,
            ray_tracing_reflections: true,
            ssao: true,
            bloom: true,
            dynamic_shadows: true,
            night_lights: true,
            aa_mode: AaMode::Smaa,
            vsync: false,
            fps_limit: 0,
            brightness: 1.0,
            window_mode: WindowDisplayMode::Windowed,
            clamp_mouse: false,
        }
    }
}

impl VisualSettings {
    pub const FILE_NAME: &'static str = "openallies_visuals.toml";

    /// Persistence location: `<own_profile>/openallies_visuals.toml`.
    pub fn settings_path() -> Option<PathBuf> {
        crate::session::own_profile().map(|p| p.join(Self::FILE_NAME))
    }

    /// Load persisted settings from `<own_profile>/openallies_visuals.toml`, falling back
    /// to defaults on first run or parse error, then applying environment overrides.
    pub fn load() -> Self {
        let mut settings = Self::settings_path()
            .map(|p| Self::load_from(&p))
            .unwrap_or_default();
        settings.apply_env_overrides();
        settings.sanitize();
        settings
    }

    /// Load settings from an explicit TOML path without applying process env overrides.
    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        match toml::from_str::<Self>(&raw) {
            Ok(mut parsed) => {
                parsed.sanitize();
                parsed
            }
            Err(err) => {
                warn!("visual_settings: failed to parse {}: {err}; using defaults", path.display());
                Self::default()
            }
        }
    }

    /// Persist settings to `<own_profile>/openallies_visuals.toml`.
    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = Self::settings_path() else {
            return Ok(());
        };
        self.save_to(&path)
    }

    /// Persist settings to an explicit TOML path.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let mut clean = self.clone();
        clean.sanitize();
        let text = toml::to_string_pretty(&clean)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, text)
    }

    /// Clamp numeric fields to valid finite ranges.
    pub fn sanitize(&mut self) {
        self.ui_scale = if self.ui_scale.is_finite() {
            self.ui_scale.clamp(UI_SCALE_RANGE.0, UI_SCALE_RANGE.1)
        } else {
            1.0
        };
        self.modern_fov_deg = if self.modern_fov_deg.is_finite() {
            self.modern_fov_deg
                .clamp(MODERN_FOV_RANGE_DEG.0, MODERN_FOV_RANGE_DEG.1)
        } else {
            40.0
        };
        self.brightness = if self.brightness.is_finite() {
            self.brightness.clamp(BRIGHTNESS_RANGE.0, BRIGHTNESS_RANGE.1)
        } else {
            1.0
        };
        if self.fps_limit > 0 {
            self.fps_limit = self.fps_limit.clamp(15, 500);
        }
        // Keep authentic original world visuals active even when loading older TOML profiles.
        self.visual_design = StyleMode::Legacy;
    }

    /// Restore all fields to their factory defaults (all Modern, Ultra preset).
    pub fn reset_defaults(&mut self) {
        *self = Self::default();
    }

    /// Switch all 3 active style categories (Camera POV, Graphics, UI) to Legacy mode.
    pub fn set_all_legacy(&mut self) {
        self.camera_pov = StyleMode::Legacy;
        self.graphics = StyleMode::Legacy;
        self.visual_design = StyleMode::Legacy;
        self.ui = StyleMode::Legacy;
    }

    /// Switch all 3 active style categories (Camera POV, Graphics, UI) to Modern mode.
    pub fn set_all_modern(&mut self) {
        self.camera_pov = StyleMode::Modern;
        self.graphics = StyleMode::Modern;
        self.visual_design = StyleMode::Legacy;
        self.ui = StyleMode::Modern;
    }

    /// Apply a graphics quality preset, tuning individual Modern Graphics toggles accordingly.
    pub fn apply_preset(&mut self, preset: GraphicsPreset) {
        self.graphics_preset = preset;
        match preset {
            GraphicsPreset::Low => {
                self.ray_tracing_reflections = false;
                self.ssao = false;
                self.bloom = false;
                self.dynamic_shadows = true;
                self.night_lights = true;
                self.aa_mode = AaMode::Off;
            }
            GraphicsPreset::Medium => {
                self.ray_tracing_reflections = false;
                self.ssao = false;
                self.bloom = true;
                self.dynamic_shadows = true;
                self.night_lights = true;
                self.aa_mode = AaMode::Fxaa;
            }
            GraphicsPreset::High => {
                self.ray_tracing_reflections = true;
                self.ssao = true;
                self.bloom = true;
                self.dynamic_shadows = true;
                self.night_lights = true;
                self.aa_mode = AaMode::Smaa;
            }
            GraphicsPreset::Ultra => {
                self.ray_tracing_reflections = true;
                self.ssao = true;
                self.bloom = true;
                self.dynamic_shadows = true;
                self.night_lights = true;
                self.aa_mode = AaMode::Smaa;
            }
        }
    }

    /// Apply deterministic environment variable overrides on top of loaded settings.
    ///
    /// Supported variables:
    /// - `AA_STYLE_ALL=modern|legacy` (sets Camera POV, Graphics, and UI before per-category overrides)
    /// - `AA_STYLE_CAMERA=modern|legacy`
    /// - `AA_STYLE_GRAPHICS=modern|legacy`
    /// - `AA_STYLE_UI=modern|legacy`
    /// - `AA_WASD_PAN=1|0|true|false|on|off`
    /// - `AA_MENU_FILM=1|0`
    /// - `AA_LEGACY_HUD_ASPECT=unstretched4x3|classicstretched`
    /// - `AA_GRAPHICS_PRESET=low|medium|high|ultra`
    /// - `AA_AA_MODE=off|fxaa|smaa|msaa4x`
    /// - `AA_MODERN_FOV=<degrees>`
    /// - `AA_UI_SCALE=<scale>`
    /// - `AA_BEVY_VSYNC` (enables vsync when set)
    pub fn apply_env_overrides(&mut self) {
        self.apply_env_with(|key| std::env::var(key).ok());
    }

    pub fn apply_env_with(&mut self, mut get: impl FnMut(&str) -> Option<String>) {
        if let Some(all) = get("AA_STYLE_ALL").and_then(|v| StyleMode::parse_env(&v)) {
            self.camera_pov = all;
            self.graphics = all;
            self.visual_design = StyleMode::Legacy;
            self.ui = all;
        }
        if let Some(v) = get("AA_STYLE_CAMERA").and_then(|v| StyleMode::parse_env(&v)) {
            self.camera_pov = v;
        }
        if let Some(v) = get("AA_STYLE_GRAPHICS").and_then(|v| StyleMode::parse_env(&v)) {
            self.graphics = v;
        }
        if let Some(v) = get("AA_STYLE_UI").and_then(|v| StyleMode::parse_env(&v)) {
            self.ui = v;
        }
        if let Some(v) = get("AA_WASD_PAN").and_then(|v| parse_bool_env(&v)) {
            self.wasd_camera_pan = v;
        }
        if let Some(v) = get("AA_MENU_FILM").and_then(|v| parse_bool_env(&v)) {
            self.menu_film = v;
        }
        if let Some(v) = get("AA_GROUND_MARKS").and_then(|v| parse_bool_env(&v)) {
            self.ground_marks = v;
        }
        if let Some(v) = get("AA_LEGACY_HUD_ASPECT").and_then(|v| LegacyHudAspect::parse_env(&v)) {
            self.legacy_hud_aspect = v;
        }
        if let Some(v) = get("AA_GRAPHICS_PRESET").and_then(|v| GraphicsPreset::parse_env(&v)) {
            self.apply_preset(v);
        }
        if let Some(v) = get("AA_AA_MODE").and_then(|v| AaMode::parse_env(&v)) {
            self.aa_mode = v;
        }
        if let Some(v) = get("AA_MODERN_FOV").and_then(|v| v.trim().parse::<f32>().ok()) {
            self.modern_fov_deg = v;
        }
        if let Some(v) = get("AA_UI_SCALE").and_then(|v| v.trim().parse::<f32>().ok()) {
            self.ui_scale = v;
        }
        if get("AA_BEVY_VSYNC").is_some() {
            self.vsync = true;
        }
        self.sanitize();
    }

    #[inline]
    pub const fn modern_camera(&self) -> bool {
        self.camera_pov.is_modern()
    }

    #[inline]
    pub const fn wasd_pan_active(&self) -> bool {
        self.wasd_camera_pan
    }

    #[inline]
    pub const fn modern_graphics(&self) -> bool {
        self.graphics.is_modern()
    }

    /// Extra Modern World Visual Design overlays are disabled so authentic
    /// original Axis & Allies banners, per-soldier ground health bars,
    /// selection outlines, and green supply borders always render cleanly.
    #[inline]
    pub const fn modern_visual_design(&self) -> bool {
        false
    }

    #[inline]
    pub const fn modern_ui(&self) -> bool {
        self.ui.is_modern()
    }

    #[inline]
    pub const fn all_legacy(&self) -> bool {
        self.camera_pov.is_legacy()
            && self.graphics.is_legacy()
            && self.ui.is_legacy()
    }

    #[inline]
    pub const fn all_modern(&self) -> bool {
        self.camera_pov.is_modern()
            && self.graphics.is_modern()
            && self.ui.is_modern()
    }

    /// Cycle FPS limit through [`FPS_LIMIT_STEPS`].
    pub fn next_fps_limit(&mut self) {
        let idx = FPS_LIMIT_STEPS
            .iter()
            .position(|&s| s == self.fps_limit)
            .map(|i| (i + 1) % FPS_LIMIT_STEPS.len())
            .unwrap_or(0);
        self.fps_limit = FPS_LIMIT_STEPS[idx];
    }

    /// Cycle FPS limit backwards through [`FPS_LIMIT_STEPS`].
    pub fn prev_fps_limit(&mut self) {
        let idx = FPS_LIMIT_STEPS
            .iter()
            .position(|&s| s == self.fps_limit)
            .map(|i| (i + FPS_LIMIT_STEPS.len() - 1) % FPS_LIMIT_STEPS.len())
            .unwrap_or(0);
        self.fps_limit = FPS_LIMIT_STEPS[idx];
    }
}

/// Plugin registering [`VisualSettings`] and live window / vsync / mouse-clamp / FPS-cap synchronization.
pub struct VisualSettingsPlugin;

impl Plugin for VisualSettingsPlugin {
    fn build(&self, app: &mut App) {
        let loaded = VisualSettings::load();
        info!(
            "visual_settings: camera={:?} graphics={:?} visual_design={:?} ui={:?} wasd_pan={} preset={:?} fov={} aa={:?}",
            loaded.camera_pov,
            loaded.graphics,
            loaded.visual_design,
            loaded.ui,
            loaded.wasd_camera_pan,
            loaded.graphics_preset,
            loaded.modern_fov_deg,
            loaded.aa_mode,
        );
        app.insert_resource(loaded)
            .add_systems(Update, apply_window_and_cursor_settings)
            .add_systems(Last, enforce_fps_limit);
    }
}

#[derive(Default)]
struct LastAppliedWindow {
    vsync: Option<bool>,
    window_mode: Option<WindowDisplayMode>,
    clamp_mouse: Option<bool>,
    focused: Option<bool>,
}

fn apply_window_and_cursor_settings(
    settings: Res<VisualSettings>,
    mut windows: Query<(&mut Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut last: Local<LastAppliedWindow>,
) {
    let Ok((mut window, mut cursor)) = windows.single_mut() else {
        return;
    };
    let env_window_override = std::env::var_os("AA_BEVY_WINDOW").is_some();

    if last.vsync != Some(settings.vsync) {
        window.present_mode = if settings.vsync {
            PresentMode::AutoVsync
        } else {
            PresentMode::AutoNoVsync
        };
        last.vsync = Some(settings.vsync);
    }

    // Respect AA_BEVY_WINDOW exact pixel capture windows during headless QA unless changed live.
    if last.window_mode != Some(settings.window_mode) {
        if !(last.window_mode.is_none() && env_window_override && settings.window_mode == WindowDisplayMode::Windowed)
            && !(last.window_mode.is_none() && env_window_override)
        {
            window.mode = settings.window_mode.to_bevy_window_mode();
        }
        last.window_mode = Some(settings.window_mode);
    }

    if last.clamp_mouse != Some(settings.clamp_mouse) || last.focused != Some(window.focused) {
        cursor.grab_mode = if settings.clamp_mouse && window.focused {
            CursorGrabMode::Confined
        } else {
            CursorGrabMode::None
        };
        last.clamp_mouse = Some(settings.clamp_mouse);
        last.focused = Some(window.focused);
    }
}

fn enforce_fps_limit(
    settings: Res<VisualSettings>,
    mut last_frame: Local<Option<std::time::Instant>>,
) {
    let cap = settings.fps_limit;
    if cap == 0 {
        *last_frame = None;
        return;
    }
    let target = std::time::Duration::from_secs_f64(1.0 / f64::from(cap));
    let now = std::time::Instant::now();
    if let Some(prev) = *last_frame {
        let elapsed = now.saturating_duration_since(prev);
        if elapsed < target {
            let rem = target - elapsed;
            if rem > std::time::Duration::from_millis(2) {
                std::thread::sleep(rem - std::time::Duration::from_millis(1));
            }
            while std::time::Instant::now().saturating_duration_since(prev) < target {
                std::hint::spin_loop();
            }
        }
    }
    *last_frame = Some(std::time::Instant::now());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn defaults_are_modern_and_valid() {
        let s = VisualSettings::default();
        assert!(s.all_modern());
        assert!(!s.all_legacy());
        assert_eq!(s.visual_design, StyleMode::Legacy);
        assert!(!s.modern_visual_design());
        assert!(s.wasd_camera_pan);
        assert!(s.wasd_pan_active());
        assert_eq!(s.legacy_hud_aspect, LegacyHudAspect::Unstretched4x3);
        assert_eq!(s.ui_scale, 1.0);
        assert_eq!(s.modern_fov_deg, 40.0);
        assert_eq!(s.graphics_preset, GraphicsPreset::Ultra);
        assert!(s.ray_tracing_reflections && s.ssao && s.bloom && s.dynamic_shadows && s.night_lights);
        assert_eq!(s.aa_mode, AaMode::Smaa);
        assert_eq!(s.brightness, 1.0);
    }

    #[test]
    fn earlier_visual_prefs_keep_lighting_and_omit_retired_keys_on_save() {
        let raw = "volumetric_atmosphere = true\nnight_lights = false\nground_marks = true\nbrightness = 1.15\n";
        let settings: VisualSettings = toml::from_str(raw).unwrap();
        assert!(!settings.night_lights && settings.ground_marks);
        assert_eq!(settings.brightness, 1.15);
        let saved = toml::to_string_pretty(&settings).unwrap();
        assert!(!saved.contains("volumetric_atmosphere"));
    }

    #[test]
    fn wasd_pan_follows_its_switch_with_both_cameras() {
        let mut s = VisualSettings::default();
        assert!(s.wasd_pan_active());
        s.wasd_camera_pan = false;
        assert!(!s.wasd_pan_active());
        s.camera_pov = StyleMode::Legacy;
        assert!(!s.wasd_pan_active());
        s.wasd_camera_pan = true;
        assert!(s.wasd_pan_active());
    }

    #[test]
    fn toml_round_trip_and_sanitize() {
        let dir = std::env::temp_dir().join(format!("oa-visual-settings-test-{}", std::process::id()));
        let path = dir.join("openallies_visuals.toml");
        let _ = std::fs::remove_dir_all(&dir);

        let mut s = VisualSettings::default();
        s.camera_pov = StyleMode::Legacy;
        s.ui = StyleMode::Legacy;
        s.wasd_camera_pan = false;
        s.ground_marks = true;
        s.legacy_hud_aspect = LegacyHudAspect::ClassicStretched;
        s.modern_fov_deg = 48.0;
        s.ui_scale = 1.25;
        s.graphics_preset = GraphicsPreset::High;
        s.aa_mode = AaMode::Msaa4x;
        s.fps_limit = 144;
        s.brightness = 1.15;
        s.window_mode = WindowDisplayMode::BorderlessFullscreen;
        s.clamp_mouse = true;

        s.save_to(&path).expect("save toml");
        let loaded = VisualSettings::load_from(&path);
        assert_eq!(loaded, s);

        // Older TOML files containing `visual_design = "modern"` deserialize cleanly
        // without error and normalize to Legacy world visuals.
        let legacy_toml = "camera_pov = \"modern\"\ngraphics = \"modern\"\nvisual_design = \"modern\"\nui = \"modern\"\n";
        std::fs::write(&path, legacy_toml).expect("write legacy toml");
        let compat = VisualSettings::load_from(&path);
        assert!(compat.all_modern());
        assert_eq!(compat.visual_design, StyleMode::Legacy);
        assert!(!compat.modern_visual_design());
        assert!(compat.wasd_camera_pan && !compat.ground_marks);

        // Out-of-range values clamp safely.
        let mut dirty = s.clone();
        dirty.ui_scale = 99.0;
        dirty.modern_fov_deg = 5.0;
        dirty.brightness = f32::NAN;
        dirty.visual_design = StyleMode::Modern;
        dirty.sanitize();
        assert_eq!(dirty.ui_scale, UI_SCALE_RANGE.1);
        assert_eq!(dirty.modern_fov_deg, MODERN_FOV_RANGE_DEG.0);
        assert_eq!(dirty.brightness, 1.0);
        assert_eq!(dirty.visual_design, StyleMode::Legacy);
        assert!(!dirty.modern_visual_design());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_overrides_support_every_mix_and_match_combination() {
        let mut s = VisualSettings::default();
        let env: HashMap<&str, &str> = [
            ("AA_STYLE_ALL", "legacy"),
            ("AA_STYLE_CAMERA", "modern"),
            ("AA_STYLE_UI", "modern"),
            ("AA_WASD_PAN", "0"),
            ("AA_LEGACY_HUD_ASPECT", "stretched"),
            ("AA_GRAPHICS_PRESET", "medium"),
            ("AA_MODERN_FOV", "46.5"),
            ("AA_UI_SCALE", "1.1"),
        ]
        .into_iter()
        .collect();
        s.apply_env_with(|k| env.get(k).map(|v| (*v).to_owned()));

        assert_eq!(s.camera_pov, StyleMode::Modern);
        assert_eq!(s.graphics, StyleMode::Legacy);
        assert_eq!(s.visual_design, StyleMode::Legacy);
        assert!(!s.modern_visual_design());
        assert_eq!(s.ui, StyleMode::Modern);
        assert!(!s.wasd_camera_pan);
        assert!(!s.wasd_pan_active());
        assert_eq!(s.legacy_hud_aspect, LegacyHudAspect::ClassicStretched);
        assert_eq!(s.graphics_preset, GraphicsPreset::Medium);
        assert!(!s.ssao && s.bloom && s.aa_mode == AaMode::Fxaa);
        assert_eq!(s.modern_fov_deg, 46.5);
        assert_eq!(s.ui_scale, 1.1);
    }

    #[test]
    fn set_all_helpers_and_presets_work() {
        let mut s = VisualSettings::default();
        s.set_all_legacy();
        assert!(s.all_legacy());
        assert!(!s.all_modern());
        assert_eq!(s.visual_design, StyleMode::Legacy);
        assert!(!s.modern_visual_design());
        s.set_all_modern();
        assert!(s.all_modern());
        assert!(!s.all_legacy());
        assert_eq!(s.visual_design, StyleMode::Legacy);
        assert!(!s.modern_visual_design());
        s.apply_preset(GraphicsPreset::Low);
        assert!(!s.bloom && !s.ssao && !s.ray_tracing_reflections && s.aa_mode == AaMode::Off);
        s.reset_defaults();
        assert!(
            s.all_modern()
                && s.visual_design == StyleMode::Legacy
                && !s.modern_visual_design()
                && s.wasd_camera_pan
                && s.graphics_preset == GraphicsPreset::Ultra
                && s.bloom
                && s.ssao
        );
    }
}
