//! Company of Heroes 3–inspired Modern UI, Settings screen, and Modern Visual Design.
//!
//! Architecture & camera stack (preserving 100% Legacy parity and every mix-and-match mode):
//! - `order 0`:   `NativeCamera` (3D battle world)
//! - `order 90`:  `ModernWorldUiCamera` (`MODERN_WORLD_LAYER`, renders CoH3 overhead unit badges)
//! - `order 100`: `UiCamera` (`UI_LAYER`, renders Legacy `.tgi` `UiBatch` & Legacy bars when enabled)
//! - `order 105`: `ModernUiCamera` (`MODERN_UI_LAYER`, `IsDefaultUiCamera`, renders Modern HUD,
//!                Modern Menus, and CoH3 Settings screen)
//! - `order 120`: `CursorCamera` (`CURSOR_LAYER`, renders the animated WWII `CursorSprite` on top)

pub mod art;
pub mod atlas;
pub mod campaign;
pub mod city_names;
pub mod dialogs;
mod field_icons;
pub mod hud;
pub mod kit;
pub mod lobby;
pub mod look;
pub mod map_marks;
pub mod menus;
pub mod motion;
pub mod pages;
pub mod settings;
pub mod theme;
pub mod flags;

use crate::ui::front::{Front, Page};
use crate::visual_settings::VisualSettings;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{CameraMainTextureUsages, CameraOutputMode, ClearColorConfig, CompositingSpace, ScalingMode};
use bevy::prelude::*;
use bevy::render::render_resource::{BlendState, TextureUsages};
use bevy::window::PrimaryWindow;

pub const MODERN_WORLD_LAYER: usize = 8;
pub const MODERN_UI_LAYER: usize = 9;
pub const CURSOR_LAYER: usize = 10;

// Authentic Axis & Allies UI audio IDS defined in `Data/Audio/sounds_ui.tgi`.
pub const UI_SFX_BUTTON: &str = "push_button";
pub const UI_SFX_DROPDOWN: &str = "tiled_button";
pub const UI_SFX_TOGGLE: &str = "toggle_button";
pub const UI_SFX_RADIO: &str = "radio_button";
pub const UI_SFX_SLIDER: &str = "slider_bar";

/// Queue an authentic UI sound effect through `Front::sounds` (drained by `ui::game_event_fx`).
pub fn play_ui_sound(front: &mut Front, ids: &str) {
    if !ids.is_empty() {
        front.sounds.push(ids.to_string());
    }
}

/// Marker on all overlay cameras managed by `ui::modern` so Legacy `UiCamera`
/// does not mistake them for a 3D battlefield camera.
#[derive(Component)]
pub struct ModernOverlayCamera;

/// 2D Bevy UI camera (`order 90`) dedicated to Modern World Visual Design overhead badges.
#[derive(Component)]
pub struct ModernWorldUiCamera;

/// The white sheet of a flash (`FxState::flash`), over the whole battle and under both HUDs.
#[derive(Component)]
struct BattleFlash;

/// Primary 2D Bevy UI camera (`order 105`, `IsDefaultUiCamera`) for Modern HUD, Menus & Settings.
#[derive(Component)]
pub struct ModernUiCamera;

/// Dedicated top-most 2D camera (`order 120`) for the animated WWII cursor sprite.
#[derive(Component)]
pub struct CursorCamera;

/// Marker placed on every interactive/opaque Modern UI panel whose bounding box
/// must block mouse clicks and hover from reaching the 3D battle world underneath.
#[derive(Component)]
pub struct ModernUiBlocksWorld;

/// Shared state resource coordinating the Modern HUD, Menus, Settings, and Legacy bridge.
#[derive(Resource)]
pub struct ModernUiState {
    pub settings_open: bool,
    pub settings_tab: settings::SettingsTab,
    pub settings_dropdown_open: bool,
    pub staging_dropdown_open: bool,
    pub saved_flash_until: f64,
    pub pointer_over_modern_ui: bool,
    /// Active floating tooltip: `(title, body, cursor_window_pos)`.
    pub hovered_tooltip: Option<(String, String, Vec2)>,
    /// Cached `ModernWorldUiCamera` entity so world badges attach via `UiTargetCamera`.
    pub world_ui_camera: Option<Entity>,
    /// Selected scoring tab index in Modern Scoring screen.
    pub scoring_tab: usize,
    /// Selected graphed stat column index within the active scoring tab.
    pub scoring_stat_col: usize,
    /// Bitmask of kingdoms currently shown on the Modern scoring line graph (`bit i = kingdom i`).
    pub scoring_kingdom_mask: u32,
    /// Last applied `UiScale` value to avoid unnecessary change detection churn.
    last_ui_scale: f32,
}

impl Default for ModernUiState {
    fn default() -> Self {
        Self {
            settings_open: false,
            settings_tab: settings::SettingsTab::Gameplay,
            settings_dropdown_open: false,
            staging_dropdown_open: false,
            saved_flash_until: 0.0,
            pointer_over_modern_ui: false,
            hovered_tooltip: None,
            world_ui_camera: None,
            scoring_tab: 0,
            scoring_stat_col: 0,
            scoring_kingdom_mask: u32::MAX,
            last_ui_scale: 1.0,
        }
    }
}

/// Returns true when the CoH3 Modern UI replaces the Legacy `.tgi` `UiBatch`
/// for the active screen. Deep 3D/specialized surfaces (Intro video, Campaign
/// Cinematics, and Scenario Editor) seamlessly continue on their dedicated
/// renderers. What stands over the World War II campaign's map (`Screen::Map`)
/// is `pages::worldmap`.
pub fn modern_replaces_legacy(
    settings: &VisualSettings,
    front: &Front,
    _state: &ModernUiState,
) -> bool {
    if !settings.modern_ui()
        || front.is_editor_open()
        || front.campaign.movie.is_some()
        || (front.page == Page::Game && front.ui.render_level == 0x14 && !asks_over_a_scene(front))
    {
        return false;
    }
    match front.page {
        Page::MainMenu
        | Page::SinglePlayer
        | Page::Multiplayer
        | Page::Lobby
        | Page::Staging
        | Page::ChooseFilm
        | Page::Credits
        | Page::Loading
        | Page::Game
        | Page::Scoring => true,
        Page::Campaign => matches!(
            front.campaign.screen,
            crate::campaign::Screen::Missions
                | crate::campaign::Screen::Choose
                | crate::campaign::Screen::Debriefing
                | crate::campaign::Screen::Map
        ),
        Page::Intro => false,
    }
}

/// The pause menu or a box is open while a mission plays a scene: they are
/// this look's, the scene's own bars and words are the original's.
fn asks_over_a_scene(front: &Front) -> bool {
    front.message_box().is_some() || front.hud.as_ref().is_some_and(|h| h.menu_open()) || front.is_battle_files_open()
}

pub struct ModernUiPlugin;

impl Plugin for ModernUiPlugin {
    fn build(&self, app: &mut App) {
        // `main.rs` disables `PointerInputPlugin` and `InteractionPlugin` while
        // `UiPlugin` registers `viewport_picking` and `ui_picking` under the
        // `bevy_picking` feature. Initialize the inert picking resources/messages
        // so those built-in Bevy UI systems never panic on missing resources.
        app.init_resource::<bevy::picking::hover::HoverMap>()
            .init_resource::<bevy::picking::events::PointerState>()
            .add_message::<bevy::picking::pointer::PointerInput>()
            .add_message::<bevy::picking::backend::PointerHits>()
            .init_resource::<ModernUiState>()
            .init_resource::<settings::SettingsUiRefs>()
            .init_resource::<menus::ModernMenusRefs>()
            .init_resource::<dialogs::ModernDialogsRefs>()
            .init_resource::<lobby::ModernLobbyState>()
            .init_resource::<campaign::ModernCampaignState>()
            .init_resource::<hud::ModernHudRefs>()
            .add_plugins((pages::plugin, flags::plugin, city_names::plugin, motion::plugin))
            .add_systems(Startup, setup_modern_ui)
            .add_systems(
                Update,
                (
                    sync_ui_scale_and_cameras,
                    update_pointer_isolation,
                    settings::handle_settings_hotkeys_and_open,
                )
                    .chain()
                    .before(crate::ui::front::frame),
            )
            .add_systems(
                Update,
                (
                    settings::sync_settings_ui,
                    settings::handle_settings_interactions,
                    pages::sync_pages,
                    (pages::start::unfold, pages::start::play_film),
                    pages::loading::live_loading,
                    menus::sync_modern_menus,
                    menus::handle_modern_menu_interactions,
                    menus::update_scoring_graph_hover,
                    lobby::handle_modern_lobby_interactions,
                    dialogs::sync_modern_dialogs,
                    dialogs::handle_modern_dialog_interactions,
                    campaign::handle_modern_campaign_interactions,
                    handle_dropdown_scroll,
                    hud::sync_modern_hud,
                    hud::live_update_modern_hud,
                    hud::handle_modern_hud_interactions,
                    motion::take_over,
                    look::light_lamps,
                    kit::light_kit,
                )
                    .chain()
                    .after(crate::ui::front::frame)
                    .before(crate::ui::render::paint),
            )
            .add_systems(
                Update,
                hud::present_drag_box.after(hud::sync_modern_hud).after(crate::input::battle_input),
            )
            .add_systems(crate::session::Present, hud::present_drag_box)
            .add_systems(
                Update,
                lift_cursor_to_top_layer.after(crate::ui::selection::cursor),
            )
            .add_systems(
                PostUpdate,
                super::render::gate_overlay_cameras.before(bevy::camera::CameraUpdateSystems),
            );
    }
}

fn setup_modern_ui(
    mut commands: Commands,
    mut fonts: ResMut<Assets<Font>>,
    mut images: ResMut<Assets<Image>>,
    mut state: ResMut<ModernUiState>,
) {
    let loaded_fonts = theme::ModernFonts::load(&mut fonts);
    let legacy_art = theme::ModernArt::generate(&mut images);
    let remaster_art = art::RemasterArt::load(&mut images);
    commands.insert_resource(loaded_fonts);
    commands.insert_resource(legacy_art);
    commands.insert_resource(remaster_art);
    commands.insert_resource(look::FieldArt::load(&mut images));
    if let Ok(raw) = std::env::var("AA_OPEN_SETTINGS") {
        let trimmed = raw.trim().to_ascii_lowercase();
        if matches!(trimmed.as_str(), "1" | "true" | "yes" | "on") {
            state.settings_open = true;
        } else if let Some(tab) = settings::SettingsTab::parse_env(&trimmed) {
            state.settings_open = true;
            state.settings_tab = tab;
        }
    }
    if let Ok(tab_raw) = std::env::var("AA_SETTINGS_TAB")
        && let Some(tab) = settings::SettingsTab::parse_env(&tab_raw)
    {
        state.settings_tab = tab;
    }

    let base_usages = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;

    // Order 90: the regiments' flags (`flags.rs`) and a flash over the whole battle.
    // It draws only while there is one of them to show.
    let world_cam = commands
        .spawn((
            Camera2d,
            Camera {
                order: 90,
                is_active: false,
                clear_color: ClearColorConfig::Custom(Color::NONE),
                output_mode: CameraOutputMode::Write {
                    blend_state: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    clear_color: ClearColorConfig::None,
                },
                ..default()
            },
            CameraMainTextureUsages(base_usages | TextureUsages::COPY_SRC),
            Msaa::Off,
            CompositingSpace::Linear,
            bevy::core_pipeline::tonemapping::Tonemapping::None,
            bevy::core_pipeline::tonemapping::DebandDither::Disabled,
            RenderLayers::layer(MODERN_WORLD_LAYER),
            ModernOverlayCamera,
            ModernWorldUiCamera,
        ))
        .id();
    state.world_ui_camera = Some(world_cam);
    commands.spawn((
        Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
        BackgroundColor(Color::NONE),
        UiTargetCamera(world_cam),
        bevy::picking::Pickable::IGNORE,
        BattleFlash,
    ));

    // Order 105: Primary Modern UI camera (HUD, Menus, Settings).
    // Uses CompositingSpace::Linear because bevy_ui already samples sRGB UI textures into linear space;
    // CompositingSpace::Srgb would apply a second SRGB_TO_LINEAR curve and crush colors by v^2.2.
    commands.spawn((
        Camera2d,
        Camera {
            order: 105,
            clear_color: ClearColorConfig::Custom(Color::NONE),
            output_mode: CameraOutputMode::Write {
                blend_state: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                clear_color: ClearColorConfig::None,
            },
            ..default()
        },
        CameraMainTextureUsages(base_usages | TextureUsages::COPY_DST),
        IsDefaultUiCamera,
        Msaa::Off,
        CompositingSpace::Linear,
        bevy::core_pipeline::tonemapping::Tonemapping::None,
        bevy::core_pipeline::tonemapping::DebandDither::Disabled,
        RenderLayers::layer(MODERN_UI_LAYER),
        ModernOverlayCamera,
        ModernUiCamera,
    ));

    // Order 120: Dedicated top-most cursor camera so the authentic WWII cursor always sits on top.
    commands.spawn((
        Camera2d,
        Camera {
            order: 120,
            clear_color: ClearColorConfig::Custom(Color::NONE),
            output_mode: CameraOutputMode::Write {
                blend_state: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                clear_color: ClearColorConfig::None,
            },
            ..default()
        },
        CameraMainTextureUsages(base_usages | TextureUsages::COPY_SRC | TextureUsages::COPY_DST),
        Msaa::Off,
        CompositingSpace::Srgb,
        bevy::core_pipeline::tonemapping::Tonemapping::None,
        bevy::core_pipeline::tonemapping::DebandDither::Disabled,
        RenderLayers::layer(CURSOR_LAYER),
        ModernOverlayCamera,
        CursorCamera,
    ));
}

fn sync_ui_scale_and_cameras(
    settings: Option<Res<VisualSettings>>,
    mut ui_scale: ResMut<UiScale>,
    mut state: ResMut<ModernUiState>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut world_ui_cams: Query<&mut Camera, (With<ModernWorldUiCamera>, Without<ModernUiCamera>, Without<CursorCamera>)>,
    mut modern_ui_cams: Query<&mut Camera, (With<ModernUiCamera>, Without<ModernWorldUiCamera>, Without<CursorCamera>)>,
    mut cursor_cams: Query<&mut Projection, With<CursorCamera>>,
    (flags, names): (Option<Res<flags::Flags>>, Option<Res<city_names::CityNames>>),
    fx: Option<Res<crate::effects::FxState>>,
    mut flashes: Query<&mut BackgroundColor, With<BattleFlash>>,
) {
    let flash = fx.map_or(0.0, |fx| fx.flash);
    for mut color in &mut flashes {
        color.set_if_neq(BackgroundColor(Color::WHITE.with_alpha(flash)));
    }
    if let Some(s) = settings {
        let clamped = s.ui_scale.clamp(
            crate::visual_settings::UI_SCALE_RANGE.0,
            crate::visual_settings::UI_SCALE_RANGE.1,
        );
        if (state.last_ui_scale - clamped).abs() > 1e-4 {
            ui_scale.0 = clamped;
            state.last_ui_scale = clamped;
        }
        let want_world_ui = flash > 0.0 || flags.is_some_and(|f| f.shown) || names.is_some_and(|n| n.shown);
        for mut cam in &mut world_ui_cams {
            if cam.is_active != want_world_ui {
                cam.is_active = want_world_ui;
            }
        }
        let want_modern_ui = s.modern_ui() || state.settings_open;
        for mut cam in &mut modern_ui_cams {
            if cam.is_active != want_modern_ui {
                cam.is_active = want_modern_ui;
            }
        }
    }
    let Ok(window) = windows.single() else { return };
    let w = window.physical_width().max(1) as f32;
    let h = window.physical_height().max(1) as f32;
    for mut proj in &mut cursor_cams {
        let differs = matches!(
            proj.as_ref(),
            Projection::Orthographic(o) if !matches!(o.scaling_mode, ScalingMode::Fixed { width, height } if (width - w).abs() < 0.5 && (height - h).abs() < 0.5)
        );
        if differs && let Projection::Orthographic(o) = proj.as_mut() {
            o.scaling_mode = ScalingMode::Fixed { width: w, height: h };
        }
    }
}

/// Marker and geometry metadata attached to any scrollable Modern dropdown list.
#[derive(Component, Clone, Copy, Debug)]
pub struct DropdownScrollList {
    pub max_scroll: f32,
    pub track_h: f32,
    pub thumb_h: f32,
    pub thumb_entity: Option<Entity>,
}

/// Marker on the antique-gold draggable/visual scrollbar thumb inside a dropdown popup.
#[derive(Component)]
pub struct DropdownScrollThumb;

/// Pure scroll offset clamping shared by Settings and Staging dropdown menus.
pub fn clamp_dropdown_scroll(current_y: f32, wheel_delta_y: f32, max_scroll: f32) -> f32 {
    if max_scroll <= 0.0 {
        0.0
    } else {
        (current_y - wheel_delta_y).clamp(0.0, max_scroll)
    }
}

/// Pure thumb top-offset calculation along the scrollbar track.
pub fn dropdown_thumb_top(scroll_y: f32, max_scroll: f32, track_h: f32, thumb_h: f32) -> f32 {
    if max_scroll <= 0.0 {
        0.0
    } else {
        ((scroll_y / max_scroll).clamp(0.0, 1.0)) * (track_h - thumb_h).max(0.0)
    }
}

/// Scrolls any open Settings or Staging dropdown popup using the mouse wheel or arrow/page keys,
/// keeping its visible antique-gold scrollbar thumb synchronized.
fn handle_dropdown_scroll(
    state: Res<ModernUiState>,
    mut wheel: MessageReader<bevy::input::mouse::MouseWheel>,
    keys: Res<ButtonInput<KeyCode>>,
    mut lists: Query<(&mut ScrollPosition, &DropdownScrollList)>,
    mut thumbs: Query<&mut Node, With<DropdownScrollThumb>>,
) {
    if !state.settings_dropdown_open && !state.staging_dropdown_open {
        for _ in wheel.read() {}
        return;
    }
    let mut delta_y = 0.0f32;
    for ev in wheel.read() {
        delta_y += match ev.unit {
            bevy::input::mouse::MouseScrollUnit::Line => ev.y * 36.0,
            bevy::input::mouse::MouseScrollUnit::Pixel => ev.y,
        };
    }
    if keys.just_pressed(KeyCode::ArrowDown) {
        delta_y -= 28.0;
    }
    if keys.just_pressed(KeyCode::ArrowUp) {
        delta_y += 28.0;
    }
    if keys.just_pressed(KeyCode::PageDown) {
        delta_y -= 140.0;
    }
    if keys.just_pressed(KeyCode::PageUp) {
        delta_y += 140.0;
    }
    if delta_y.abs() <= f32::EPSILON {
        return;
    }
    for (mut pos, list) in &mut lists {
        if list.max_scroll <= 0.0 {
            continue;
        }
        let next_y = clamp_dropdown_scroll(pos.y, delta_y, list.max_scroll);
        if (next_y - pos.y).abs() > 0.01 {
            pos.y = next_y;
            if let Some(te) = list.thumb_entity
                && let Ok(mut tn) = thumbs.get_mut(te)
            {
                tn.top = Val::Px(dropdown_thumb_top(next_y, list.max_scroll, list.track_h, list.thumb_h));
            }
        }
    }
}

/// Move `selection::CursorSprite` onto `CURSOR_LAYER` (order 120) so it stays
/// crisp and visible on top of both Legacy UI and Modern CoH3 Bevy UI.
fn lift_cursor_to_top_layer(
    mut sprites: Query<&mut RenderLayers, With<crate::ui::selection::CursorSprite>>,
) {
    let want = RenderLayers::layer(CURSOR_LAYER);
    for mut layers in &mut sprites {
        if *layers != want {
            *layers = want.clone();
        }
    }
}

/// Accurately detect whether the mouse pointer rests over any visible Modern UI
/// panel so `Front::pointer_over_ui` blocks 3D world clicks/panning/selection.
fn update_pointer_isolation(
    windows: Query<&Window, With<PrimaryWindow>>,
    mut state: ResMut<ModernUiState>,
    blockers: Query<(&ComputedNode, &UiGlobalTransform, &InheritedVisibility), With<ModernUiBlocksWorld>>,
) {
    let over = windows
        .single()
        .ok()
        .and_then(|w| w.physical_cursor_position())
        .is_some_and(|cursor| {
            blockers.iter().any(|(node, tf, vis)| {
                vis.get() && !node.is_empty() && node.contains_point(*tf, cursor)
            })
        });
    state.pointer_over_modern_ui = over;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropdown_scroll_clamps_and_tracks_thumb_position() {
        assert_eq!(clamp_dropdown_scroll(0.0, -36.0, 120.0), 36.0);
        assert_eq!(clamp_dropdown_scroll(100.0, -80.0, 120.0), 120.0);
        assert_eq!(clamp_dropdown_scroll(20.0, 80.0, 120.0), 0.0);
        assert_eq!(clamp_dropdown_scroll(0.0, -36.0, 0.0), 0.0);
        assert_eq!(dropdown_thumb_top(0.0, 120.0, 200.0, 40.0), 0.0);
        assert!((dropdown_thumb_top(60.0, 120.0, 200.0, 40.0) - 80.0).abs() < 1e-4);
        assert!((dropdown_thumb_top(120.0, 120.0, 200.0, 40.0) - 160.0).abs() < 1e-4);
    }

    #[test]
    fn ui_sound_ids_match_sounds_ui_tgi() {
        assert_eq!(UI_SFX_BUTTON, "push_button");
        assert_eq!(UI_SFX_DROPDOWN, "tiled_button");
        assert_eq!(UI_SFX_TOGGLE, "toggle_button");
        assert_eq!(UI_SFX_RADIO, "radio_button");
        assert_eq!(UI_SFX_SLIDER, "slider_bar");
    }

    #[test]
    fn modern_replaces_legacy_on_the_wwii_map_but_not_in_cinematics() {
        let dir = std::env::temp_dir().join("openallies_modern_map_guard_test");
        let _ = std::fs::create_dir_all(&dir);
        let tex = crate::ui::tex::UiTextures::new(&dir, aa_ui::fs::DataRoot::expanded(&dir));
        let mut front = Front::new(&dir, tex.prefetch.clone(), None);
        let mut settings = VisualSettings::default();
        settings.ui = crate::visual_settings::StyleMode::Modern;
        let state = ModernUiState::default();

        front.page = Page::Campaign;
        front.campaign.screen = crate::campaign::Screen::Map;
        assert!(modern_replaces_legacy(&settings, &front, &state));

        front.campaign.screen = crate::campaign::Screen::Cinematic;
        assert!(!modern_replaces_legacy(&settings, &front, &state));

        front.campaign.screen = crate::campaign::Screen::Missions;
        assert!(modern_replaces_legacy(&settings, &front, &state));
        front.campaign.screen = crate::campaign::Screen::Choose;
        assert!(modern_replaces_legacy(&settings, &front, &state));
        front.campaign.screen = crate::campaign::Screen::Debriefing;
        assert!(modern_replaces_legacy(&settings, &front, &state));

        front.page = Page::Game;
        front.ui.render_level = 0x14;
        assert!(!modern_replaces_legacy(&settings, &front, &state));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
