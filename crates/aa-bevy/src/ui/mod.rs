//! The original user interface on Bevy. Using the original TGI layouts,
//! aa-ui builds each screen and emits a draw list. This module
//! feeds it input, runs the screen state machine and
//! paints the list. Owner: UI.
pub mod abilities;
pub mod banners;
pub mod custom;
pub mod datafile;
pub mod dialogs;
mod editor;
pub mod fog;
pub mod front;
pub mod game_events;
pub mod gamedata;
pub mod glyphs;
pub mod hud;
pub mod modern;
pub mod render;
pub mod script;
pub mod selection;
pub mod minimap;
pub mod modifiers;
pub mod nifart;
pub mod names;
/// The map triggers' banner, counter, objective events and speech
/// (appended by the scenarios owner).
pub mod objectives;
/// The map scripts' team command flares as the view shows them.
pub mod flares;
pub mod order_marks;
pub mod panels;
pub mod placement;
pub mod portrait;
/// The score screen after a battle (appended by the front-end owner).
pub mod scoring;
pub mod tex;
pub mod tooltip;
pub mod update;
pub mod video;
pub mod zone_border;

use bevy::prelude::*;
use std::path::PathBuf;

pub(crate) fn find_up(rel: &str) -> Option<PathBuf> {
    crate::scene::resolve_game_path(rel)
}

/// The reconstruction folder (original Data, converted textures, skins).
pub fn reconstruction_root() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("AA_RECONSTRUCTION").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    find_up("reconstruction/assets/original/Data").and_then(|p| p.parent()?.parent()?.parent().map(PathBuf::from))
}

pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        let Some(root) = reconstruction_root() else {
            error!("the reconstruction folder (original Data) was not found: no UI");
            return;
        };
        let video = find_up("assets-cache/video").unwrap_or_else(|| root.join("assets-cache/video"));
        let data = aa_ui::fs::DataRoot::expanded(&root);
        // disabled icons (texture effect mode 1, ui_grey.wesl)
        render::add_grey(app);
        fog::install_uploads(app);
        minimap::install_uploads(app);
        let renderer = render::UiRenderer::new(&root, video, data);
        // WindowPlugin has already installed the requested physical size.
        // A platform can still change it when creating the actual window.
        let mut primary = app.world_mut().query_filtered::<&Window, With<bevy::window::PrimaryWindow>>();
        let screen = primary.single(app.world()).ok().map(|window| aa_ui::layout::Screen {
            width: window.physical_width() as i32,
            height: window.physical_height() as i32,
        });
        let front = front::Front::new(&root, renderer.tex.prefetch.clone(), screen);
        app.insert_resource(renderer)
            .insert_resource(render::UiDraw::default())
            .insert_resource(front)
            .add_systems(Startup, render::spawn_camera)
            .init_resource::<selection::SelectionArt>()
            .init_resource::<objectives::ViewFlash>()
            .init_resource::<banners::BannerArt>()
            .init_resource::<minimap::MinimapArt>()
            .init_resource::<fog::FogDraw>()
            .init_resource::<portrait::Portraits>()
            .init_resource::<selection::Cursors>()
            .init_resource::<Quit>()
            .init_resource::<order_marks::PointVfx>()
            .init_resource::<order_marks::Waypoints>()
            .init_resource::<order_marks::ModernOrderLines>()
            .init_resource::<order_marks::Issued>()
            .init_resource::<zone_border::ZoneBorder>()
            .add_plugins(modern::ModernUiPlugin)
            .add_systems(Last, (quit, long_frames, order_marks::drop_stale))
            .add_systems(Update, (script::run, front::frame, game_event_fx, minimap_update, portrait::update, names::place, render::update_camera, render::paint).chain())
            .init_resource::<portrait::gallery::Gallery>()
            .add_systems(Update, portrait::gallery::update)
            .add_systems(Update, selection::cursor.after(render::paint).after(crate::input::battle_input))
            .add_systems(
                Update,
                (selection::update, banners::update)
                    .after(crate::camera::update).after(crate::battle_view::sync_actors)
                    .after(crate::input::battle_input).run_if(in_state(crate::session::AppState::Battle)),
            )
            .add_systems(
                crate::session::Present,
                (selection::present, selection::present_cursor, banners::present)
                    .after(crate::camera::update).after(crate::battle_view::interpolate_pending),
            )
            // fog: the staging rule and the first fog state before the first
            // tick and frame; the texture and hidden actors after the tick
            .add_systems(Update, fog::start.before(crate::session::step_battle).run_if(in_state(crate::session::AppState::Battle)))
            // the generals of the battle before its first tick (combat owner)
            .add_systems(Update, abilities::start.before(crate::session::step_battle).run_if(in_state(crate::session::AppState::Battle)))
            // the film of the battle (0x7757F0), once its generals are set
            .add_systems(Update, crate::film_record::start.after(abilities::start).after(fog::start).before(crate::session::step_battle).run_if(in_state(crate::session::AppState::Battle)))
            .add_systems(Update, fog::update.after(crate::session::step_battle))
            // the friendly supply border in 3D (zone renderer type 0)
            .add_systems(Update, zone_border::update.after(crate::session::step_battle))
            // the placement's impact preview for the next HUD update
            .add_systems(Update, placement_impact.after(crate::input::battle_input))
            // the selected units' order waypoints (0x627D90), after the tick and banners
            .add_systems(Update, order_marks::fill_waypoints.after(crate::input::battle_input).after(crate::session::step_battle).after(banners::update))
            .add_systems(
                Update,
                fog::hide_unseen.after(crate::effects::EffectsSet).run_if(in_state(crate::session::AppState::Battle)),
            )
            // (scenarios owner) the trigger notices after the tick, before
            // the frame's UI is painted
            .init_resource::<objectives::ScenarioUi>()
            .add_systems(Update, objectives::start.before(crate::session::step_battle).run_if(in_state(crate::session::AppState::Battle)))
            .add_systems(
                Update,
                objectives::update.after(crate::session::step_battle).after(front::frame).before(render::paint).run_if(in_state(crate::session::AppState::Battle)),
            );
        if let Some(s) = script::Script::from_env() {
            app.insert_resource(s);
            app.add_systems(PreUpdate, script::mouse.after(bevy::input::InputSystems).before(bevy::ui::UiSystems::Focus));
        }
    }
}

/// A quit asked for by the UI (Quit, the game menu, scripts), or the
/// window closed with its close button.
///
/// The exit crash of the 2560x1440 runs (the window covers the whole
/// 2560x1440 screen; Vulkan without vsync): leaving the winit loop drops the
/// App, and destroying the render world's GPU objects after winit destroyed
/// the window faulted inside the NVIDIA Vulkan driver (nvoglv64.dll, read
/// access violation, exit code 0xC0000005; the stack ran through bevy_winit's
/// runner, the thread-local WinitWindows destructor and the render resources'
/// drop into vulkan-1.dll). The process now ends right away once the UI asks
/// to quit (or the window is gone), before the App is torn down: the driver
/// releases its objects with the process, as after any process exit.
/// Nothing the game keeps needs a destructor then (settings are saved when
/// the options close). AA_BEVY_QUIT_DROP=1 keeps the old path.
#[derive(Resource, Default)]
pub struct Quit {
    pub requested: bool,
    had_window: bool,
}

/// A frame longer than 150 ms in the program log (the stalls players see).
fn long_frames(time: Res<Time<Real>>, front: Res<front::Front>) {
    let dt = time.delta_secs();
    if dt > 0.15 {
        info!("long frame: {:.0} ms (page {:?})", dt * 1000.0, front.page);
    }
}

pub(crate) fn quit(mut q: ResMut<Quit>, windows: Query<(), With<bevy::window::PrimaryWindow>>, mut exit: MessageWriter<AppExit>, mut battle: Option<ResMut<crate::session::Battle>>) {
    let window = !windows.is_empty();
    let closed = q.had_window && !window;
    q.had_window |= window;
    if !q.requested && !closed {
        return;
    }
    // The fast exit below bypasses destructors. Commit the recording
    // directory while the completed battle is still available.
    if let Some(recorder) = battle.as_deref_mut().and_then(|b| b.recorder.as_mut())
        && let Err(error) = recorder.close()
    {
        warn!("Could not finalize battle recording: {error}");
    }
    if std::env::var_os("AA_BEVY_QUIT_DROP").is_some() {
        exit.write(AppExit::Success);
        return;
    }
    info!("quit");
    std::process::exit(0);
}

/// The structure the placement mode is placing, for the HUD's economic
/// impact bar.
fn placement_impact(mut front: ResMut<front::Front>, place: Option<Res<placement::Placement>>) {
    let def = place.and_then(|p| p.active.as_ref().map(|a| (a.building, a.truck.is_none())));
    if let Some(h) = front.hud.as_mut() {
        h.set_placing(def);
    }
}

/// This frame's game event effects (ui/game_events.rs): the messages'
/// type sounds and the events' sounds to the sound queue (2-D, or at the
/// event's ground point), their pings to the minimap. The front end's UI
/// sounds (`Front::sounds`) join them as 2-D sounds, for the battle's sound manager
/// or the menus' (audio/mod.rs `menu_sound`).
fn game_event_fx(
    mut front: ResMut<front::Front>,
    mut art: ResMut<minimap::MinimapArt>,
    battle: Option<Res<crate::session::Battle>>,
    mut sfx: Option<ResMut<crate::audio::SfxQueue>>,
) {
    let front = &mut *front;
    let ui_sounds = std::mem::take(&mut front.sounds);
    if let Some(q) = sfx.as_mut() {
        for ids in ui_sounds {
            q.play.push(crate::audio::Sfx { ids, place: crate::audio::Place::Global, owner: None, voice: None, looping: false });
        }
    }
    let Some(h) = front.hud.as_mut() else { return };
    h.events.message_sounds(&front.ui);
    for p in h.events.pings.drain(..) {
        art.ping(&p);
    }
    let sounds: Vec<_> = h.events.sounds.drain(..).collect();
    let Some(mut q) = sfx else { return };
    for s in sounds {
        let place = match (s.at, battle.as_deref()) {
            (Some(p), Some(b)) => crate::audio::Place::Location(Vec3::new(p.x, p.y, b.world.map.height_at(p))),
            _ => crate::audio::Place::Global,
        };
        q.play.push(crate::audio::Sfx { ids: s.ids, place, owner: s.owner, voice: None, looping: false });
    }
}

/// Intersect a viewport ray against the 3D terrain heightfield
/// (`AA.exe` `0x42EFEA..0x42F0BE` -> `RTerrain::IntersectRay` `0x71D840`),
/// falling back to the horizontal `fallback_y` plane if the ray stays above
/// the map.
fn intersect_terrain_ray(ray: Ray3d, map: &aa_play::map::GameMap, fallback_y: f32) -> Option<Vec2> {
    let dir = *ray.direction;
    if dir.y >= -1e-4 {
        return None;
    }
    let sample = |t: f32| -> (Vec3, f32) {
        let p = ray.origin + dir * t;
        let h = map.height_at(Vec2::new(p.x, -p.z));
        (p, h)
    };
    let t_plane = (fallback_y - ray.origin.y) / dir.y;
    let t_max = (t_plane * 2.5).clamp(200.0, 2000.0);
    let step = (map.cell_size * 0.5).max(1.0);
    let mut t_prev = 0.0f32;
    let (p0, h0) = sample(0.0);
    if p0.y <= h0 {
        return Some(Vec2::new(p0.x, -p0.z));
    }
    let mut t = step;
    while t <= t_max {
        let (p, h) = sample(t);
        if p.y <= h {
            let (mut lo, mut hi) = (t_prev, t);
            for _ in 0..10 {
                let mid = 0.5 * (lo + hi);
                let (pm, hm) = sample(mid);
                if pm.y <= hm {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            let p_hit = ray.origin + dir * hi;
            return Some(Vec2::new(p_hit.x, -p_hit.z));
        }
        t_prev = t;
        t += step;
    }
    if t_plane > 0.0 {
        let p = ray.origin + dir * t_plane;
        Some(Vec2::new(p.x, -p.z))
    } else {
        None
    }
}

/// The minimap's terrain image and points for this frame's draw list.
fn minimap_update(
    front: Res<front::Front>,
    battle: Option<Res<crate::session::Battle>>,
    mut art: ResMut<minimap::MinimapArt>,
    mut draw: ResMut<render::UiDraw>,
    mut images: ResMut<Assets<Image>>,
    windows: Query<&bevy::window::Window, With<bevy::window::PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<crate::camera::NativeCamera>>,
    settings: Option<Res<crate::visual_settings::VisualSettings>>,
    modern_state: Res<modern::ModernUiState>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::MAP);
    // the strategic map's minimap is campaign/map.rs's
    if front.page == front::Page::Campaign && front.campaign.game.is_some() {
        return;
    }
    let (Some(b), true) = (battle, front.page == front::Page::Game) else {
        draw.minimap = None;
        draw.minimap_frustum_uv = None;
        return;
    };
    let rect = draw.list.commands.iter().find_map(|c| match &c.kind {
        aa_ui::draw::DrawKind::External { ve_type, rect, .. } if ve_type == "MiniMap" => Some(*rect),
        _ => None,
    }).unwrap_or(aa_ui::layout::Rect::new(0.0, 0.0, 172.0, 172.0));
    let show_supply = front.ui.uvars.get_bool("ViewShowZoneFriendlySupply");
    let side = settings
        .filter(|s| modern::modern_replaces_legacy(s, &front, &modern_state))
        .zip(windows.single().ok())
        .map(|(s, w)| modern::hud::map_pixels(w, s.ui_scale));
    art.terrain(&front.ui.store.root, &b, &mut images, side.unwrap_or_else(|| minimap::target_pixels(&front.ui)), show_supply, side.is_some());
    // 0x42EFEA..0x42F0BE: raycast each of the 4 frustum corners individually
    // against the 3D terrain heightfield (`RTerrain::IntersectRay` 0x71D840).
    let view = (|| {
        let window = windows.single().ok()?;
        let (camera, tf) = cameras.single().ok()?;
        let (w, h) = (window.width(), window.height());
        let ray = |x: f32, y: f32| camera.viewport_to_world(tf, Vec2::new(x, y)).ok();
        let centre = ray(w * 0.5, h * 0.5)?;
        let t0 = if centre.direction.y.abs() > 1e-4 { -centre.origin.y / centre.direction.y } else { 0.0 };
        let c = centre.origin + *centre.direction * t0;
        let ground = b.world.map.height_at(Vec2::new(c.x, -c.z));
        let mut out = [Vec2::ZERO; 4];
        for (i, (x, y)) in [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].into_iter().enumerate() {
            let r = ray(x, y)?;
            out[i] = intersect_terrain_ray(r, &b.world.map, ground)?;
        }
        Some(out)
    })();
    let mw = (b.world.map.width as f32 * b.world.map.cell_size).max(1.0);
    let mh = (b.world.map.height as f32 * b.world.map.cell_size).max(1.0);
    draw.minimap_frustum_uv = view.map(|corners| corners.map(|p| Vec2::new(p.x / mw, p.y / mh)));
    draw.minimap = minimap::draw(&front.ui, &mut art, &b, rect, view);
    draw.minimap_image = art.image.clone();
}
