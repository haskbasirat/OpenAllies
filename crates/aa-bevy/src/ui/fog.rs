//! Fog of war on screen, for the local kingdom (aa-play `fog`):
//! * the terrain and unit fog texture (`look::FOG_IMAGE`) every original
//!   material darkens by: per GMap tile 0 visible, TerrainFogGrayPercentage
//!   (hard-coded AVar 0x40, 0.5) x 255 explored, 255 never explored
//!   (`0x71BD00`), each change fading over TerrainFogFadeTime (AVar 0x41,
//!   0.5 s) from what was shown to the new value (`0x7208D0` timer +0x108,
//!   blend `0x71C290`);
//! * the actors the local kingdom cannot see are hidden, the static ones it
//!   saw stay drawn as it remembers them (detection memory);
//! * the FogOfWar world rule of the staging screen (`PendingFog`).
use crate::battle_view::ActorView;
use crate::look::FOG_IMAGE;
mod surface;
use crate::session::Battle;
use aa_play::fog::{self, FogMode, Sighting};
use bevy::prelude::*;

/// Hard-coded AVar TerrainFogGrayPercentage (index 0x40, `0x401BD0`).
pub const TERRAIN_FOG_GRAY_PERCENTAGE: f32 = 0.5;
/// Hard-coded AVar TerrainFogFadeTime (index 0x41), seconds.
pub const TERRAIN_FOG_FADE_TIME: f32 = 0.5;

/// Size the shared GPU texture before the first terrain or scenery material
/// binds it. A resize after streaming leaves existing materials pointing at
/// the startup texture while newly created actors use the battle texture.
pub(crate) fn prepare_texture(images: &mut Assets<Image>, w: u32, h: u32, tile: f32) {
    let (width, height) = surface::Surface::texture_size(w, h, tile);
    if images.get(&FOG_IMAGE).is_some_and(|img| (img.width(), img.height()) == (width, height)) {
        return;
    }
    if let Some(mut image) = images.get_mut(&FOG_IMAGE) {
        image.resize(bevy::render::render_resource::Extent3d { width, height, depth_or_array_layers: 1 });
    }
}

#[test]
fn streaming_uses_the_same_fog_dimensions_as_the_first_battle_update() {
    let mut images = Assets::<Image>::default();
    images.insert(FOG_IMAGE.id(), Image::default()).unwrap();
    for (w, h, tile) in [(192, 192, 2.0), (99, 140, 1.0), (127, 63, 0.0)] {
        prepare_texture(&mut images, w, h, tile);
        let img = images.get(&FOG_IMAGE).unwrap();
        assert_eq!((img.width(), img.height()), surface::Surface::new(w, h, tile).size());
    }
}

/// The FogOfWar world rule chosen on the staging screen, applied to the
/// next battle before its first tick.
#[derive(Resource, Clone, Copy, Debug)]
pub struct PendingFog(pub FogMode);

/// The shown fog per tile and its fades.
#[derive(Resource, Default)]
pub struct FogDraw {
    built_for: Option<(String, u32, u32)>,
    revision: u64,
    /// The view kingdom of the last texture (`0x5C0E50`).
    view: Option<aa_play::KingdomId>,
    /// Per tile: the target value, the value the fade starts from, the fade
    /// start (s) and what is shown.
    target: Vec<u8>,
    from: Vec<f32>,
    start: Vec<f32>,
    shown: Vec<u8>,
    fading: bool,
    last_upload: f32,
    scratch: Vec<u8>,
    surface: surface::Surface,
    /// Microseconds the last texture update took (for the cost report).
    pub last_us: f32,
    cost_at: f32,
    cost_frames: u32,
    cost_us: f32,
    cost_max_us: f32,
}

/// The grey fog value of an explored tile (`0xB285D4`, `0x725340`).
pub fn gray_value() -> u8 {
    // 71BD00 supplies brightness. The shader stores darkness.
    255 - (TERRAIN_FOG_GRAY_PERCENTAGE * 255.0) as u8
}

/// Battle start: the staging screen's FogOfWar rule, then the fog state
/// before the first frame draws.
pub fn start(mut battle: Option<ResMut<Battle>>, pending: Option<Res<PendingFog>>, mut commands: Commands) {
    let Some(b) = battle.as_mut() else { return };
    if b.is_added() {
        if let Some(p) = pending.as_deref() {
            fog::set_mode(&mut b.world, p.0);
            commands.remove_resource::<PendingFog>();
        }
        // AA_BEVY_FOG=none|explored|full: the rule for test runs started
        // without the staging screen
        if let Some(mode) = std::env::var("AA_BEVY_FOG").ok().and_then(|v| FogMode::from_ids(&v)) {
            fog::set_mode(&mut b.world, mode);
        }
    }
    // a film's world runs what its records run and nothing else (the viewer
    // has no fog before the first tick anyway)
    if b.world.fog.stats.ticks == 0 && !b.in_film() {
        fog::ensure(&mut b.world);
    }
}

/// Write the local kingdom's fog into the fog texture (fading changes).
pub fn update(battle: Option<Res<Battle>>, mut fd: ResMut<FogDraw>, mut images: ResMut<Assets<Image>>, time: Res<Time>) {
    let _profile = crate::frame_profile::span(crate::frame_profile::FOG);
    let now = time.elapsed_secs();
    let Some(b) = battle else {
        if fd.built_for.is_some() {
            // no battle: no fog
            fd.built_for = None;
            if let Some(mut img) = images.get_mut(&FOG_IMAGE) {
                if let Some(d) = img.data.as_mut() {
                    d.fill(0);
                }
            }
        }
        return;
    };
    let started = std::time::Instant::now();
    let w = &b.world;
    let view = b.view_kingdom();
    let key = (w.map.id.clone(), w.map.width, w.map.height);
    let mut changed = false;
    if b.is_added() || fd.built_for.as_ref() != Some(&key) {
        let n = (w.map.width * w.map.height) as usize;
        fd.built_for = Some(key);
        fd.target = vec![0; n];
        fd.from = vec![0.0; n];
        fd.start = vec![f32::NEG_INFINITY; n];
        fd.shown = vec![0; n];
        fd.surface = surface::Surface::new(w.map.width, w.map.height, w.map.cell_size);
        fd.fading = false;
        fd.revision = w.fog.revision.wrapping_sub(1);
        fd.view = view;
        // the first picture has no fade
        let mut scratch = std::mem::take(&mut fd.scratch);
        fog::shade(w, view, gray_value(), &mut scratch);
        if scratch.len() == n {
            fd.target.copy_from_slice(&scratch);
            fd.shown.copy_from_slice(&scratch);
        }
        fd.scratch = scratch;
        changed = true;
    }
    // the world's fog changed or the observer changed the view kingdom
    // (0x5C0E90): the tiles that differ fade
    if fd.revision != w.fog.revision || fd.view != view {
        fd.revision = w.fog.revision;
        fd.view = view;
        let mut scratch = std::mem::take(&mut fd.scratch);
        fog::shade(w, view, gray_value(), &mut scratch);
        if scratch.len() == fd.target.len() {
            for t in 0..scratch.len() {
                if scratch[t] != fd.target[t] {
                    // restart from what is shown now
                    fd.from[t] = f32::from(fd.shown[t]);
                    fd.start[t] = now;
                    fd.target[t] = scratch[t];
                    fd.fading = true;
                }
            }
        }
        fd.scratch = scratch;
    }
    if fd.fading && (changed || now - fd.last_upload >= 1.0 / 30.0) {
        let mut any = false;
        let fade = TERRAIN_FOG_FADE_TIME.max(1e-3);
        for t in 0..fd.target.len() {
            let target = fd.target[t];
            if fd.shown[t] == target {
                continue;
            }
            let k = ((now - fd.start[t]) / fade).clamp(0.0, 1.0);
            let v = (fd.from[t] + (f32::from(target) - fd.from[t]) * k).round().clamp(0.0, 255.0) as u8;
            if v != fd.shown[t] {
                fd.shown[t] = v;
                changed = true;
            }
            if k < 1.0 {
                any = true;
            } else {
                fd.shown[t] = target;
            }
        }
        fd.fading = any;
    }
    if changed {
        fd.last_upload = now;
        if let Some(mut img) = images.get_mut(&FOG_IMAGE) {
            let fd = &mut *fd;
            let (width, height) = fd.surface.size();
            if img.width() != width || img.height() != height {
                img.resize(bevy::render::render_resource::Extent3d { width, height, depth_or_array_layers: 1 });
            }
            if let Some(data) = img.data.as_mut() {
                fd.surface.write(&fd.shown, data);
            }
        }
    }
    fd.last_us = started.elapsed().as_secs_f32() * 1.0e6;
    // the cost report: every 10 s of battle time
    fd.cost_frames += 1;
    fd.cost_us += fd.last_us;
    fd.cost_max_us = fd.cost_max_us.max(fd.last_us);
    if w.time >= fd.cost_at + 10.0 {
        fd.cost_at = w.time;
        let s = w.fog.stats;
        info!(
            "fog: {} actors, tick {:.0} us (max {:.0} us), texture {:.0} us/frame (max {:.0} us)",
            w.actors.len(),
            s.last_us,
            s.max_us,
            fd.cost_us / fd.cost_frames.max(1) as f32,
            fd.cost_max_us
        );
        fd.cost_frames = 0;
        fd.cost_us = 0.0;
        fd.cost_max_us = 0.0;
    }
}

/// Hide the actors the local kingdom does not see. Remembered static
/// actors stay drawn; a remembered one that died out of sight is hidden.
pub fn hide_unseen(
    battle: Option<Res<Battle>>,
    mut views: Query<(&ActorView, &mut Visibility)>,
    added: Query<(), Added<ActorView>>,
    effects: Option<Res<crate::effects::FxState>>,
    mut replacements: Query<&mut Visibility, Without<ActorView>>,
    mut last: Local<Option<(u64, u64, Option<u32>, usize, usize)>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::FOG);
    let Some(b) = battle else {
        *last = None;
        return;
    };
    let w = &b.world;
    // A pending wreck may finish loading between two simulation ticks.
    // Removals happen on simulation changes, so a new arrival between ticks
    // always changes the count. Keep the original until the replacement exists.
    let wrecks = effects.as_deref().map(|fx| &fx.wrecks);
    let key = (w.tick, w.fog.revision, b.view_kingdom(), w.actors.len(), wrecks.map_or(0, |m| m.len()));
    if !b.is_added() && added.is_empty() && *last == Some(key) {
        return;
    }
    *last = Some(key);
    for (view, mut vis) in &mut views {
        let wreck = wrecks.and_then(|m| m.get(&view.id)).copied();
        let (want, wreck_vis) = model_visibility(drawn(&b, view.id), wreck.is_some());
        if *vis != want {
            *vis = want;
        }
        if let Some(entity) = wreck
            && let Ok(mut replacement) = replacements.get_mut(entity)
            && *replacement != wreck_vis
        {
            *replacement = wreck_vis;
        }
    }
}

fn model_visibility(drawn: bool, replaced: bool) -> (Visibility, Visibility) {
    use Visibility::{Hidden, Inherited};
    match (drawn, replaced) {
        (false, _) => (Hidden, Hidden),
        (true, false) => (Inherited, Hidden),
        (true, true) => (Hidden, Inherited),
    }
}

#[test]
fn fog_refresh_never_draws_a_vehicle_over_its_wreck() {
    use Visibility::{Hidden, Inherited};
    assert_eq!(model_visibility(true, false), (Inherited, Hidden));
    for visible in [true, true, false, false, true] {
        let (original, wreck) = model_visibility(visible, true);
        assert_eq!(original, Hidden);
        assert_eq!(wreck, if visible { Inherited } else { Hidden });
    }
}

/// The local kingdom sees the actor (drawn live, not as a memory).
pub fn sees(b: &Battle, actor: aa_play::ActorId) -> bool {
    !in_hangar(b, actor) && matches!(fog::sighting(&b.world, actor, b.view_kingdom()), Sighting::Visible)
}

/// A denizen aircraft waiting in its hangar for the runway (actor flag
/// 0x40000000, CreateDenizen 0x56CC10 until the runway release 0x5695B0):
/// not drawn, picked or selected.
pub fn in_hangar(b: &Battle, actor: aa_play::ActorId) -> bool {
    b.world.books.actor(actor).and_then(|x| x.aircraft.as_ref()).is_some_and(|x| x.hidden)
}

/// The local kingdom sees the actor or remembers it (it is drawn).
pub fn drawn(b: &Battle, actor: aa_play::ActorId) -> bool {
    if in_hangar(b, actor) {
        return false;
    }
    match fog::sighting(&b.world, actor, b.view_kingdom()) {
        Sighting::Visible => true,
        Sighting::Remembered(_) => b.world.actor(actor).is_some_and(|a| a.alive),
        Sighting::Hidden => false,
    }
}
