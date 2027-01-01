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
use bevy::render::{
    Extract, ExtractSchedule, RenderApp, render_asset::RenderAssets,
    render_resource::{Extent3d, TexelCopyBufferLayout, TextureFormat, TextureId, TextureUsages},
    renderer::RenderQueue, texture::GpuImage,
};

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
    from: Vec<u8>,
    start: Vec<f32>,
    shown: Vec<u8>,
    /// A finite start time means exactly one entry in this list. Reversals
    /// during the fade reuse the entry and start from the displayed byte.
    fading: Vec<usize>,
    last_upload: f32,
    scratch: Vec<u8>,
    surface: surface::Surface,
    upload: u64,
    partial: bool,
    /// Microseconds the last texture update took (for the cost report).
    pub last_us: f32,
    cost_at: f32,
    cost_frames: u32,
    cost_us: f32,
    cost_max_us: f32,
}

pub(super) fn install_uploads(app: &mut App) {
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        render.add_systems(ExtractSchedule, upload_fades);
    }
}

// The full texture is still owned by Assets<Image>. Keep it current for
// a new renderer, but avoid cloning and uploading the whole map per fade.
fn upload_fades(
    fd: Extract<Res<FogDraw>>,
    images: Extract<Res<Assets<Image>>>,
    gpu: Res<RenderAssets<GpuImage>>,
    queue: Res<RenderQueue>,
    mut sent: Local<Option<(TextureId, u64)>>,
) {
    if !fd.partial {
        *sent = None;
        return;
    }
    let Some(image) = gpu.get(FOG_IMAGE.id()) else { return };
    let id = image.texture.id();
    if *sent == Some((id, fd.upload)) {
        return;
    }
    let Some(src) = images.get(&FOG_IMAGE) else { return };
    let Some(data) = src.data.as_deref() else { return };
    if image.texture_descriptor != src.texture_descriptor {
        return; // A tracked resize is still being prepared.
    }
    let (w, h) = fd.surface.size();
    let full = [[0, 0, w, h]];
    let rects = if *sent == Some((id, fd.upload.wrapping_sub(1))) {
        fd.surface.uploads.as_slice()
    } else {
        &full[..]
    };
    for &[x, y, width, height] in rects {
        let mut copy = image.texture.as_image_copy();
        copy.origin.x = x;
        copy.origin.y = y;
        let offset = u64::from(y) * u64::from(w) + u64::from(x);
        queue.write_texture(
            copy, data,
            TexelCopyBufferLayout { offset, bytes_per_row: Some(w), rows_per_image: None },
            Extent3d { width, height, depth_or_array_layers: 1 },
        );
    }
    *sent = Some((id, fd.upload));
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

impl FogDraw {
    fn retarget(&mut self, now: f32) {
        if self.scratch.len() != self.target.len() {
            return;
        }
        // Most revisions change only small stretches of the local view.
        // Compare whole cache lines before inspecting individual tiles.
        const RUN: usize = 64;
        for (row, (old, new)) in self.target.chunks_mut(RUN).zip(self.scratch.chunks(RUN)).enumerate() {
            if &*old == new {
                continue;
            }
            for (i, (target, &value)) in old.iter_mut().zip(new).enumerate() {
                if *target != value {
                    let t = row * RUN + i;
                    if self.start[t] == f32::NEG_INFINITY {
                        self.fading.push(t);
                    }
                    self.from[t] = self.shown[t];
                    self.start[t] = now;
                    *target = value;
                }
            }
        }
    }

    fn advance_fades(&mut self, now: f32) -> bool {
        let fade = TERRAIN_FOG_FADE_TIME.max(1e-3);
        let mut changed = false;
        self.fading.retain(|&t| {
            let target = self.target[t];
            if self.shown[t] != target {
                let k = ((now - self.start[t]) / fade).clamp(0.0, 1.0);
                let from = f32::from(self.from[t]);
                let v = (from + (f32::from(target) - from) * k).round().clamp(0.0, 255.0) as u8;
                if v != self.shown[t] {
                    self.shown[t] = v;
                    changed = true;
                }
                if k < 1.0 {
                    return true;
                }
                self.shown[t] = target;
            }
            self.start[t] = f32::NEG_INFINITY;
            false
        });
        changed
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
            fd.partial = false;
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
    let mut changed = false;
    if b.is_added() || fd.built_for.as_ref().is_none_or(|(id, width, height)| {
        *id != w.map.id || (*width, *height) != (w.map.width, w.map.height)
    }) {
        let n = (w.map.width * w.map.height) as usize;
        let fd = &mut *fd;
        fd.built_for = Some((w.map.id.clone(), w.map.width, w.map.height));
        fd.target = vec![0; n];
        fd.from = vec![0; n];
        fd.start = vec![f32::NEG_INFINITY; n];
        fd.shown = vec![0; n];
        fd.surface = surface::Surface::new(w.map.width, w.map.height, w.map.cell_size);
        fd.fading.clear();
        fd.revision = w.fog.revision;
        fd.view = view;
        // The first picture has no fade and already uses this revision.
        fog::shade(w, view, gray_value(), &mut fd.scratch);
        if fd.scratch.len() == n {
            fd.target.copy_from_slice(&fd.scratch);
            fd.shown.copy_from_slice(&fd.scratch);
        }
        changed = true;
    } else if fd.revision != w.fog.revision || fd.view != view {
        fd.revision = w.fog.revision;
        fd.view = view;
        fog::shade(w, view, gray_value(), &mut fd.scratch);
        fd.retarget(now);
    }
    if !fd.fading.is_empty() && now - fd.last_upload >= 1.0 / 30.0 {
        changed = fd.advance_fades(now);
    }
    if changed {
        fd.last_upload = now;
        let fd = &mut *fd;
        let (width, height) = fd.surface.size();
        // Loading and resizing still use the normal render asset path.
        fd.partial = !fd.surface.uploads.is_empty() && images.get(&FOG_IMAGE).is_some_and(|img| {
            img.width() == width && img.height() == height && img.data.is_some()
                && img.texture_descriptor.format == TextureFormat::R8Unorm
                && img.texture_descriptor.usage.contains(TextureUsages::COPY_DST)
        });
        let dst = if fd.partial {
            images.get_mut_untracked(&FOG_IMAGE)
        } else {
            images.get_mut(&FOG_IMAGE).map(|a| a.into_inner())
        };
        if let Some(img) = dst {
            if img.width() != width || img.height() != height {
                img.resize(bevy::render::render_resource::Extent3d { width, height, depth_or_array_layers: 1 });
            }
            if let Some(data) = img.data.as_mut() {
                fd.surface.write(&fd.shown, data);
                fd.upload = fd.upload.wrapping_add(1);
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

#[test]
fn sparse_fades_match_a_full_tile_walk_through_reversals_and_inactive_frames() {
    const N: usize = 131;
    let mut fd = FogDraw {
        target: vec![0; N],
        from: vec![0; N],
        shown: vec![0; N],
        start: vec![f32::NEG_INFINITY; N],
        scratch: vec![0; N],
        ..Default::default()
    };
    let mut shown = [0u8; N];
    let mut target = [0u8; N];
    let mut from = [0.0f32; N];
    let mut start = [f32::NEG_INFINITY; N];
    for frame in 0..240 {
        let now = frame as f32 / 120.0;
        if frame < 110 {
            // Multiple retargets before an upload, across both chunk edges.
            for t in [0, 63, 64, 129, 130] {
                fd.scratch[t] = [0, 128, 255][(frame / (1 + t % 9) + t) % 3];
            }
            fd.retarget(now);
            for t in 0..N {
                if target[t] != fd.scratch[t] {
                    from[t] = f32::from(shown[t]);
                    start[t] = now;
                    target[t] = fd.scratch[t];
                }
            }
        }
        if frame % 4 == 0 {
            let before = shown;
            for t in 0..N {
                if shown[t] != target[t] {
                    let k = ((now - start[t]) / TERRAIN_FOG_FADE_TIME).clamp(0.0, 1.0);
                    shown[t] = (from[t] + (f32::from(target[t]) - from[t]) * k).round() as u8;
                }
            }
            assert_eq!(fd.advance_fades(now), before != shown);
            assert_eq!(fd.shown.as_slice(), &shown[..]);
            assert!(fd.fading.len() <= 5);
        }
    }
    assert!(fd.fading.is_empty());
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
