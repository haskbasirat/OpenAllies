//! The original battle effects, run from the original FX data (see
//! `data`): every `aa_play::Event::Fired` runs the weapon's AbilityDefinition
//! FXC lists (WhenStart and WhenDo: muzzle flash at the gun bone, tracers,
//! impacts on the target, the attack sound), projectiles fly with their
//! original model and run their WhenDestroyed list on landing (explosions,
//! scorch marks, explosion sound), deaths run the View WhenDestroyed list
//! (death sounds, building destruction), health thresholds run the
//! BodyComponent WhenHealth list (smoke, fire, debris, death explosions),
//! movers run WhenStartMoving / WhenStopMoving (dust, exhaust, engine
//! sounds), new actors their WhenCreated list, and dead actors with an
//! `aspect_death` model show it (wrecks, rubble) until removed.
//! Owner: effects and sound. Behaviour-faithful, not byte-exact: the FXC
//! semantics follow template_fx.tgi and the native FX graph ports in
//! aa-runtime (fx_graph*, view_fx_*); unclear points are marked "compare".
pub mod anim;
pub mod bench;
pub mod bones;
pub mod data;
pub mod decal;
pub mod extract;
pub mod nif;
pub mod player;
pub mod render;
pub mod view;
pub mod weather;

use crate::audio::{Place, Sfx, SfxQueue};
use crate::battle_view::{ActorView, render_yaw, to_render};
use crate::look::OriginalMaterial;
use crate::session::{AppState, Battle};
use aa_play::{Activity, ActorId, Event, World};
use bevy::camera::primitives::{Frustum, Sphere};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use data::{Fxc, FxTables, VfxDef};
use nif::NifTable;
use player::{Player, Rng};
use render::{FxMaterial, Quad, View};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

#[inline]
fn fx_stats_enabled() -> bool {
    static FLAG: OnceLock<bool> = OnceLock::new();
    *FLAG.get_or_init(|| std::env::var_os("AA_BEVY_FX_STATS").is_some())
}

#[inline]
fn fx_frames_enabled() -> bool {
    static FLAG: OnceLock<bool> = OnceLock::new();
    *FLAG.get_or_init(|| std::env::var_os("AA_BEVY_FX_FRAMES").is_some())
}

#[inline]
fn fx_plane_shots_prefix() -> Option<&'static str> {
    static PREFIX: OnceLock<Option<String>> = OnceLock::new();
    PREFIX
        .get_or_init(|| std::env::var_os("AA_BEVY_FX_PLANE_SHOTS").map(|s| s.to_string_lossy().into_owned()))
        .as_deref()
}

/// Fast FNV-1a hash for short bone-name strings in the per-frame bone cache.
#[inline]
fn hash_bone_name(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Bit index for each supported actor state tracked in `actor_state`.
#[inline]
fn state_bit(state: &str) -> Option<u16> {
    let bit = match state {
        "structure_normal" => 0,
        "dead" => 1,
        "structure_packing" => 2,
        "structure_unpacking" => 3,
        "construction" => 4,
        "active_construction" => 5,
        "under_siege" => 6,
        "out_of_supply" => 7,
        "falling" => 8,
        _ => return None,
    };
    Some(1u16 << bit)
}

/// Evaluate only the actor-state bits referenced by this definition's enter/leave FXCs.
fn eval_state_mask(world: &aa_play::World, a: &aa_play::Actor, relevant: u16) -> u16 {
    let mut mask = 0u16;
    if relevant & (1 << 0) != 0 && actor_state(world, a, "structure_normal") { mask |= 1 << 0; }
    if relevant & (1 << 1) != 0 && !a.alive { mask |= 1 << 1; }
    if relevant & (1 << 2) != 0 && a.activity == Activity::Packing { mask |= 1 << 2; }
    if relevant & (1 << 3) != 0 && a.activity == Activity::Unpacking { mask |= 1 << 3; }
    if relevant & (1 << 4) != 0 && a.alive && under_construction(world, a.id) { mask |= 1 << 4; }
    if relevant & (1 << 5) != 0 && a.alive && world.books.actor(a.id).is_some_and(|b| b.constructing && b.active_construction) { mask |= 1 << 5; }
    if relevant & (1 << 6) != 0 && aa_play::supply::under_siege(world, a.id) { mask |= 1 << 6; }
    if relevant & (1 << 7) != 0 && world.books.actor(a.id).is_some_and(|b| b.out_of_supply) { mask |= 1 << 7; }
    if relevant & (1 << 8) != 0 && aa_play::transport::is_falling(world, a.id) { mask |= 1 << 8; }
    mask
}

/// Rendered effect quads per frame.
const MAX_QUADS: usize = 24_000;
/// Live NIF effects (oldest temporary ones are dropped first).
const MAX_EFFECTS: usize = 1_500;
/// Newly emitted particles per frame.
const EMIT_BUDGET: usize = 6_000;
/// Temporary non-critical VFX farther than this from the camera target are
/// not created (the original discards off-screen temporary VFX unless
/// `never_discard_temporary`).
const DISCARD_DISTANCE: f32 = 220.0;

/// Maximum world distance from camera `focus` at which temporary gunfire,
/// smoke, and explosion effects are created and drawn across near, mid, and
/// max zoom-out (both Legacy 15 deg and Modern 32..55 deg cameras).
pub(crate) fn effect_reach(view: &View, focus: Vec3) -> f32 {
    if view.eye == Vec3::ZERO && focus != Vec3::ZERO {
        return DISCARD_DISTANCE;
    }
    (view.eye.distance(focus) * 2.0_f32.max(view.tan_half_y * 6.0) + 30.0).max(DISCARD_DISTANCE)
}

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct EffectsSet;

pub struct EffectsPlugin;

impl Plugin for EffectsPlugin {
    fn build(&self, app: &mut App) {
        render::add_render(app);
        app.add_plugins(crate::audio::SoundPlugin)
            .init_resource::<FxStats>()
            .init_resource::<crate::session::ObjectAnimations>()
            .add_systems(OnEnter(AppState::Battle), start_loading)
            .add_systems(OnExit(AppState::Battle), clear)
            .add_systems(Update, bench::spawn.run_if(in_state(AppState::Battle)))
            .add_systems(Update, bench::frame_times)
            .add_systems(Update, take_point_vfx.after(crate::input::battle_input).before(run).run_if(in_state(AppState::Battle)))
            .add_systems(Update, take_waypoints.after(crate::ui::order_marks::fill_waypoints).before(run).run_if(in_state(AppState::Battle)))
            .add_systems(Update, take_ghost_arrow.after(crate::input::battle_input).before(run).run_if(in_state(AppState::Battle)))
            .add_systems(Update, take_shore.after(crate::session::step_battle).before(run).run_if(in_state(AppState::Battle)))
            .add_systems(Update, upload_atlas.run_if(not(resource_exists::<FxAtlas>)))
            .add_systems(Update, (bench::recoil_shots, bench::death_shots).after(EffectsSet).run_if(in_state(AppState::Battle)))
            .add_systems(
                Update,
                (poll_loading, target_cursor, run)
                    .chain()
                    .in_set(EffectsSet)
                    .after(crate::session::step_battle)
                    .after(crate::battle_view::sync_actors)
                    .run_if(in_state(AppState::Battle)),
            );
    }
}

/// Frame cost of the effects (for the 100-soldier measurement).
#[derive(Resource, Default, Debug, Clone)]
pub struct FxStats {
    pub effects: usize,
    pub quads: usize,
    pub tracers: usize,
    pub micros: f32,
    pub peak_micros: f32,
    pub average_micros: f32,
    frames: u32,
    total: f32,
    window: (f32, u32, f32, f32),
    /// Window sums of the phases: scan, events, step, draw (us).
    phases: [f32; 4],
}

/// The original FX tables once loaded (shared with the sound side).
#[derive(Resource, Clone)]
pub struct FxData(pub Arc<FxTables>);

// Sound, effects and menus must all follow the game folder selected in the
// launcher, even when the executable is in a completely different directory.
pub use crate::ui::reconstruction_root;

struct Loaded {
    tables: Arc<FxTables>,
    nif: &'static NifTable,
    layers: Vec<image::RgbaImage>,
    layer_index: HashMap<String, u16>,
    white: u16,
    reconstruction: PathBuf,
    bones: bones::Bones,
    notes: Vec<String>,
    seconds: f32,
}

/// The battle-independent effect data, loaded once per run on a preload
/// thread (crate::preload::effects): the FX tables of every Thing, the NIF
/// effect table, the effect texture array and the rig bones.
pub struct Preloaded {
    tables: Arc<FxTables>,
    nif: &'static NifTable,
    layer_index: HashMap<String, u16>,
    layers: usize,
    white: u16,
    reconstruction: PathBuf,
    bones: bones::Bones,
    notes: Vec<String>,
    seconds: f32,
    /// The texture array, taken by the first battle (later battles keep
    /// its handle in FxAtlas).
    atlas: Mutex<Option<Image>>,
    /// The tables of a data folder, not the stock data's: it keeps its own texture array.
    on_folder: bool,
    folder_atlas: Mutex<Option<Handle<Image>>>,
}

/// The preload job: `things` are every Thing of the rules (GameData defs)
/// with its model.
pub fn preload(things: &[(String, Option<String>)]) -> anyhow::Result<Preloaded> {
    preload_from(things, None)
}

/// The same for a battle on a data folder (`bones::folder` is set by now): its catalog, its
/// effect NIFs and textures over the stock ones.
pub fn preload_on(things: &[(String, Option<String>)], folder: &Path) -> anyhow::Result<Preloaded> {
    preload_from(things, Some(folder))
}

fn preload_from(things: &[(String, Option<String>)], folder: Option<&Path>) -> anyhow::Result<Preloaded> {
    let ids: Vec<String> = things.iter().map(|(id, _)| id.clone()).collect();
    let mut l = load(&ids, folder)?;
    // The node tables of the models whose effects sit at bones.
    let at_bones = |fx: &data::ActorFx| {
        let lists = [&fx.created, &fx.destroyed, &fx.health, &fx.selected, &fx.constructed, &fx.start_moving, &fx.stop_moving, &fx.enter, &fx.leave];
        lists.iter().any(|l| l.iter().any(|f| !f.location.is_empty())) || fx.weapons.iter().any(|w| w.start.iter().chain(&w.do_).chain(&w.end).any(|f| !f.location.is_empty()))
    };
    let mut models: Vec<String> = things.iter().filter(|(id, _)| l.tables.actors.get(&id.to_ascii_lowercase()).is_some_and(at_bones)).filter_map(|(_, m)| m.clone()).collect();
    // Trailers are secondary views. They need their own socket tables even
    // when the battle's actor list includes only the towing vehicle.
    models.extend(l.tables.actors.values().filter_map(|a| {
        let trailer = l.tables.actors.get(a.view.trailer.as_ref()?)?;
        Some(format!("{}.nif", trailer.resource_prefix.as_ref()?))
    }));
    l.bones.preload_models(&models);
    let atlas = render::atlas_image(&l.layers);
    Ok(Preloaded {
        tables: l.tables,
        nif: l.nif,
        layer_index: l.layer_index,
        layers: l.layers.len(),
        white: l.white,
        reconstruction: l.reconstruction,
        bones: l.bones,
        notes: l.notes,
        seconds: l.seconds,
        atlas: Mutex::new(Some(atlas)),
        on_folder: folder.is_some(),
        folder_atlas: Mutex::new(None),
    })
}

/// The effect texture array of the run (kept across battles).
#[derive(Resource)]
struct FxAtlas(Handle<Image>);

/// A VFXTintModifier running on an actor (`0x449920`).
struct ActorTint {
    actor: ActorId,
    ids: String,
    /// The CREATE_VFX that made it (see `Effects::src_of`).
    src: usize,
    color: [f32; 3],
    lirp: bool,
    priority: i32,
    enchant: Option<String>,
    enhance: f32,
    fade: f32,
    max: f32,
    repeating: bool,
    /// View +0xC8 and +0xD0: when the way up, and down, began.
    enhance_from: Option<f32>,
    fade_from: Option<f32>,
}

impl ActorTint {
    /// The percentage of `0x449920`'s type 1.
    fn step(&mut self, now: f32) -> f32 {
        let mut pct = self.max;
        if let Some(from) = self.fade_from {
            pct = self.max - (now - from) / self.fade.max(1e-6);
            if self.repeating && pct <= 0.0 {
                self.fade_from = None;
                pct = 0.0;
                self.enhance_from = (self.enhance > 0.0).then_some(now);
            }
        }
        if let Some(from) = self.enhance_from {
            pct = (now - from) / self.enhance.max(1e-6);
            if pct <= 0.0 {
                pct = 0.0001;
            }
            if self.max < pct {
                self.enhance_from = None;
                self.fade_from = (self.fade > 0.0).then_some(now);
                pct = self.max;
            }
        }
        pct.clamp(0.0, 1.0)
    }
}

/// What the tints leave to the battle view this frame.
pub fn publish_tints(state: Option<ResMut<FxState>>, mut out: ResMut<crate::battle_view::ActorTints>) {
    let _profile = crate::frame_profile::span(crate::frame_profile::TINTS);
    let Some(mut state) = state else {
        if !out.0.is_empty() {
            out.0.clear();
        }
        return;
    };
    out.0 = std::mem::take(&mut state.frame_tints);
}

/// Whether the actor is still under construction (0x4D1490: Actor +100 bit 21).
fn under_construction(world: &aa_play::World, a: aa_play::ActorId) -> bool {
    world.books.actor(a).is_some_and(|b| b.constructing)
}

/// Match the Body's threshold tests (aa-body, 0x561E50). Crossing down onto
/// the threshold counts, crossing up has to go strictly past it. Relative
/// rules compare the change rather than either endpoint.
fn health_triggered(trigger: &str, threshold: f32, before: f32, after: f32) -> bool {
    match trigger {
        "ABSOLUTE_BELOW" => before > threshold && after <= threshold,
        "ABSOLUTE_ABOVE" => before <= threshold && after > threshold,
        "RELATIVE_DECREASE" => f64::from(before) - f64::from(after) > f64::from(threshold),
        "RELATIVE_INCREASE" => f64::from(after) - f64::from(before) > f64::from(threshold),
        _ => false,
    }
}

fn health_share(world: &World, a: &aa_play::Actor) -> f32 {
    if !a.alive { return 0.0; }
    let max = world.combat.actor(a.id).filter(|c| c.max_health > 0.0)
        .map_or_else(|| world.data.def(a.def).health, |c| c.max_health);
    if max > 0.0 { (a.health / max).max(0.0) } else { 1.0 }
}

/// The parts of the FX scan that read only the simulation snapshot and
/// the last delivered values. The collectors do not create effects, load
/// definitions, or touch the shared emission budget or RNG.
struct ActorScan<'a> {
    world: &'a World,
    supply_told: &'a [bool],
    defs: &'a [Option<Arc<data::ActorFx>>],
    def_masks: &'a [u16],
    seen: &'a [bool],
    states: &'a [u16],
    moving: &'a [bool],
    health: &'a [f32],
}

fn visible_state_mask(world: &World, a: &aa_play::Actor, supply_told: &[bool], relevant: u16) -> u16 {
    // Do not leak a supply cutoff through an enemy building's colour.
    let told = a.kingdom.is_none_or(|k| supply_told.get(k as usize).copied().unwrap_or(true));
    eval_state_mask(world, a, if told { relevant } else { relevant & !(1 << 7) })
}

impl ActorScan<'_> {
    fn changed(&self, a: &aa_play::Actor) -> bool {
        let i = a.id as usize;
        if !a.on_map() {
            return self.seen[i];
        }
        if !self.seen[i] {
            return true;
        }
        let Some(Some(fx)) = self.defs.get(a.def as usize) else {
            // The first encounter must still install this definition and
            // bind its StopVFX commands in the original actor order.
            return true;
        };
        let relevant = self.def_masks.get(a.def as usize).copied().unwrap_or(0);
        (relevant != 0 && visible_state_mask(self.world, a, self.supply_told, relevant) != self.states[i])
            || (!fx.health.is_empty() && self.world.data.def(a.def).health > 0.0 && health_share(self.world, a) != self.health[i])
            || ((!fx.start_moving.is_empty() || !fx.stop_moving.is_empty())
                && (a.alive && a.activity == Activity::Moving) != self.moving[i])
    }

    fn collect(&self, changes: &mut Vec<bool>, unbuilt: &HashMap<ActorId, PendingBuild>) {
        use rayon::prelude::*;
        let actors = &self.world.actors;
        changes.resize(actors.len(), false);
        let batch = actors.len().div_ceil(rayon::current_num_threads().min(8)).max(512);
        changes.par_chunks_mut(batch).zip(actors.par_chunks(batch)).for_each(|(flags, group)| {
            for (flag, actor) in flags.iter_mut().zip(group) {
                *flag = self.changed(actor);
            }
        });
        // Completion can fire even if this definition has no state FX.
        // Actor IDs are the simulation's dense actor slots.
        for &id in unbuilt.keys() {
            if let Some(flag) = changes.get_mut(id as usize) {
                *flag = true;
            }
        }
    }
}

/// A loaded Body stores the health fraction, not the attached smoke/fire.
/// Restore only lasting effects. Replaying the whole list would also cause
/// explosions and sounds for damage that happened before the save.
fn lasting_self_vfx(f: &Fxc, tables: &FxTables) -> bool {
    f.kind == "CREATE_VFX" && f.at == "SELF" && f.attached
        && f.duration == 0.0 && f.chain_immediate.is_empty()
        && tables.vfx.get(&f.ids).is_some_and(|v| v.permanent && v.duration == 0.0)
}

fn active_damage_vfx(f: &Fxc, tables: &FxTables, share: f32) -> bool {
    lasting_self_vfx(f, tables) && f.health_trigger == "ABSOLUTE_BELOW"
        && health_triggered(&f.health_trigger, f.health, 1.0, share)
}

/// An actor state (0x477FC0's names) as the world holds it; `false` for what it does
/// not hold yet.
fn actor_state(world: &aa_play::World, a: &aa_play::Actor, state: &str) -> bool {
    use aa_play::Activity;
    match state {
        // The ten sea transport definitions mount their infantry/truck
        // cargo on entering structure_normal and stop it on death.
        "structure_normal" => {
            use aa_play::orders::mask::{state_bits, state_names};
            a.alive && state_names(state_bits(world, aa_play::Unit::Actor(a.id))).any(|name| name == state)
        }
        "dead" => !a.alive,
        "structure_packing" => a.activity == Activity::Packing,
        "structure_unpacking" => a.activity == Activity::Unpacking,
        // 0x4D1490: Actor +100 bit 21, under construction, until it is whole
        "construction" => a.alive && under_construction(world, a.id),
        // ConstructionComponent::Tick (0x566880) controls state 0x20 using
        // the Body's last heal time and the game's ActiveConstructionTimeout.
        "active_construction" => a.alive && world.books.actor(a.id).is_some_and(|b| b.constructing && b.active_construction),
        "under_siege" => aa_play::supply::under_siege(world, a.id),
        "out_of_supply" => world.books.actor(a.id).is_some_and(|b| b.out_of_supply),
        // state 24: the WhenLeave parachute_close of a paratrooper
        "falling" => aa_play::transport::is_falling(world, a.id),
        _ => false,
    }
}

/// Fallback for quads without a lit vertex colour.
fn particle_sun_tint(sun: &crate::look::SceneSun) -> [f32; 3] {
    std::array::from_fn(|i| ((sun.ambient[i] + sun.diffuse[i] * 0.8) * sun.dimmer).clamp(0.25, 1.0))
}

/// NiDX9Renderer 0x88EC33 uses camera right × up for the particle normal.
/// For source 2, lighting 1, saturate the *lit vertex colour* before the
/// texture MODULATE stage (as in original.wesl). The light itself can
/// exceed one in daylight. The authored alpha still controls coverage.
fn light_particles(quads: &mut [Quad], sun: &crate::look::SceneSun, back: Vec3) {
    let diffuse = back.dot(sun.to_light()).max(0.0);
    let light = (Vec3::from(sun.ambient) + Vec3::from(sun.diffuse) * diffuse) * sun.dimmer;
    let tint = particle_sun_tint(sun);
    let dim = tint.iter().any(|&c| c < 0.99);
    for q in quads {
        if q.blend != 0 {
            continue;
        }
        if q.vertex_lit {
            for i in 0..3 {
                q.color[i] = (q.color[i] * light[i]).clamp(0.0, 1.0);
            }
        } else if dim {
            for i in 0..3 {
                q.color[i] *= tint[i];
            }
        }
    }
}

fn night_fixture<'a>(f: &Fxc, tables: &'a FxTables) -> Option<&'a VfxDef> {
    let d = tables.vfx.get(&f.ids)?;
    (f.kind == "CREATE_VFX" && f.attached && f.at == "SELF" && f.frequency > 0
        && f.duration <= 0.0 && d.nightonly && d.permanent && d.category == "VFXMODEL").then_some(d)
}

/// Headlight.nif and Taillight.nif use crossed, full ONE/ONE quads for
/// each bulb. Their DDS textures are opaque, so force unit coverage when
/// using the crossing-sheet path in particles.wesl. The cone, if present,
/// uses half-quads with real alpha. Count both mounted beams in the overlap
/// estimate, keeping each bulb's flare independent of the opposite bulb.
fn lamp_overlap(quads: &mut [Quad], mounts: u8) {
    let bulb = quads.iter().filter(|q| q.blend == 2).count().min(253) as u8;
    for q in quads {
        if q.blend == 2 && bulb > 1 {
            q.color[3] = 1.0;
            q.blend = 2 + bulb;
        } else if q.blend > 2 {
            q.blend = (q.blend - 2).saturating_mul(mounts).saturating_add(2);
        }
    }
}

/// The trailer's WhenCreated lights attach to its own TailLight AE nodes.
/// Cache static socket transforms and sprites once per towing definition.
fn trailer_fixtures(
    tables: &FxTables, nif: &'static NifTable, bones: &mut bones::Bones, white: u16, truck: &str,
) -> Vec<(Mat4, Player)> {
    let Some(trailer) = tables.actors.get(&truck.to_ascii_lowercase())
        .and_then(|fx| fx.view.trailer.as_ref()).and_then(|id| tables.actors.get(id))
    else { return Vec::new() };
    let Some(prefix) = &trailer.resource_prefix else { return Vec::new() };
    let source = bones.source(&format!("{prefix}.nif"));
    trailer.created.iter().filter_map(|f| {
        let d = night_fixture(f, tables)?;
        if d.model != "effects/headlight/taillight.nif" {
            return None;
        }
        let fx = nif.effects.get(d.model.strip_prefix("effects/").unwrap_or(&d.model))?;
        let name = tables.bones.get(&f.location).unwrap_or(&f.location);
        let socket = source.node(name, 0, Activity::Idle, 0.0, 0.0, None)?;
        let local = socket * Mat4::from_translation(to_render(f.translation.into()));
        let mut player = Player::new(fx, local, 1.0, f32::INFINITY, 1, white);
        player.self_lit = !d.respect_lighting;
        Some((local, player))
    }).collect()
}

/// Sync battle biome ground maps, sun tint, and shore doodads into `FxState`.
fn take_shore(
    shore: Option<Res<crate::water::ShoreDoodads>>,
    scene: Option<Res<crate::scene::Loaded>>,
    active_ground: Option<Res<crate::scene::ActiveGroundMaps>>,
    sun: Option<Res<crate::look::SceneSun>>,
    battle: Option<Res<Battle>>,
    state: Option<ResMut<FxState>>,
) {
    let Some(mut state) = state else { return };
    if state.cloud_maps.cloud.is_none()
        && let Some(ag) = active_ground.as_deref()
        && ag.0.cloud.is_some()
    {
        state.cloud_maps = crate::look::GroundMaps {
            cloud: ag.0.cloud.clone(),
            cloud_per_metre: ag.0.cloud_per_metre,
            cloud_motion: ag.0.cloud_motion,
            ..Default::default()
        };
    }
    if let Some(s) = sun.as_deref() {
        state.particle_sun = Some(s.current(battle.as_deref()));
    }
    let Some(shore) = shore else { return };
    if state.shore_of == Some(shore.battle) {
        return;
    }
    state.shore_of = Some(shore.battle);
    let nif: &'static NifTable = state.nif;
    let white = state.white;
    let list: Vec<(Vec3, Player)> = shore
        .list
        .iter()
        .filter_map(|(key, place)| {
            nif.effects.get(key).map(|fx| {
                let mut player = Player::new(fx, *place, 1.0, f32::INFINITY, 1, white);
                // The player lights a sprite as diffuse * 0.8. These stand under the map's sun:
                // their 0.588 material takes ambient 0.8 + diffuse 1 * N.L, about white. A
                // labelled rendition: a sun that changes in the battle is not followed.
                player.tint = bevy::math::Vec4::new(2.0, 2.0, 2.0, 1.0);
                (place.w_axis.truncate(), player)
            })
        })
        .collect();
    info!("water: {} of {} doodads at the water's edge play their models", list.len(), shore.list.len());
    state.shore = list;
    // Static scenery has no ActorView. Resolve permanent night fixtures
    // against the authored model variant once, after both loaders finish.
    state.lamps.clear();
    let Some(scene) = scene else { return };
    let tables = state.tables.clone();
    let fixtures: HashMap<_, _> = tables.actors.iter().filter_map(|(name, fx)| {
        let cmds: Vec<_> = fx.created.iter().filter_map(|f| {
            let d = night_fixture(f, &tables)?;
            let model = nif.effects.get(d.model.strip_prefix("effects/").unwrap_or(&d.model))?;
            Some((f, d, model))
        }).collect();
        (!cmds.is_empty()).then_some((name.as_str(), cmds))
    }).collect();
    for (pid, p) in scene.scenery() {
        let Some(commands) = fixtures.get(p.thing_id.to_ascii_lowercase().as_str()) else { continue };
        let Some(model) = p.model_key.as_deref() else { continue };
        let source = state.bones.source(model);
        let base = Mat4::from_scale_rotation_translation(Vec3::splat(p.scale), Quat::from_rotation_y(p.yaw_radians), p.position.into());
        for &(cmd, def, fx) in commands {
            let node = tables.bones.get(&cmd.location).unwrap_or(&cmd.location);
            let Some(socket) = source.node(node, 0, Activity::Idle, 0.0, 0.0, None) else { continue };
            let transform = base * socket * Mat4::from_translation(to_render(cmd.translation.into()));
            let (_, rotation, position) = transform.to_scale_rotation_translation();
            let mut player = Player::new(fx, Mat4::from_rotation_translation(rotation, position), 1.0, f32::INFINITY, 1, white);
            player.self_lit = !def.respect_lighting;
            // The street fixture layers two translucent halos at one point.
            // Approximate their gamma-space addition in the linear pass.
            // Keep the gain off the broad crossing sheets and other effects.
            if player.self_lit && fx.sprites.len() == 2
                && fx.sprites.iter().all(|s| s.quads.len() == 1 && s.material.blend == 1)
            {
                player.tint = Vec4::new(2.0, 2.0, 2.0, 1.0);
            }
            state.lamps.push((pid, player));
        }
    }
    info!("effects: {} night fixtures on static scenery", state.lamps.len());
}

/// The placement's facing arrow (ui::placement::Ghost.arrow).
fn take_ghost_arrow(ghost: Option<Res<crate::ui::placement::Ghost>>, state: Option<ResMut<FxState>>) {
    let Some(mut state) = state else { return };
    let want = ghost.and_then(|g| g.arrow);
    if state.arrow_request != want {
        state.arrow_request = want;
    }
}

/// The UI's waypoint markers of this frame (ui::order_marks::Waypoints, which
/// it refills every frame; not drained).
fn take_waypoints(marks: Option<Res<crate::ui::order_marks::Waypoints>>, battle: Option<Res<Battle>>, state: Option<ResMut<FxState>>) {
    let Some(mut state) = state else { return };
    state.waypoint_team = battle
        .as_ref()
        .and_then(|b| b.world.kingdoms.get(b.local as usize))
        .filter(|k| !k.independent)
        .map_or(crate::scene::NEUTRAL_TEAM, |k| k.color);
    state.waypoint_marks = marks.map(|m| m.marks.iter().map(|w| (w.vfx_ids.to_ascii_lowercase(), to_render(w.at))).collect()).unwrap_or_default();
}

/// The UI's point VFX requests (ui::order_marks: the move order marker of
/// 43DB10, unattached at the ground height + z_offset) for this frame's run.
fn take_point_vfx(marks: Option<ResMut<crate::ui::order_marks::PointVfx>>, state: Option<ResMut<FxState>>, battle: Option<Res<Battle>>) {
    let (Some(mut marks), Some(mut state), Some(battle)) = (marks, state, battle) else { return };
    for r in marks.requests.drain(..) {
        let z = battle.world.map.height_at(r.at) + r.z_offset;
        state.point_requests.push((r.vfx_ids.to_ascii_lowercase(), to_render(Vec3::new(r.at.x, r.at.y, z))));
    }
    state.transport_requests.append(&mut marks.transports);
}

/// As soon as the preload job has built the effect texture array (in the
/// menus), hand it to the renderer, so its upload is not part of a battle's
/// first frame.
fn upload_atlas(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let Some(loaded) = crate::preload::effects_ready() else { return };
    if let Some(image) = loaded.atlas.lock().unwrap().take() {
        commands.insert_resource(FxAtlas(images.add(image)));
    }
}

#[derive(Resource)]
struct LoadTask(Arc<Mutex<Option<Result<Arc<Preloaded>, String>>>>);

fn start_loading(mut commands: Commands, battle: Option<Res<Battle>>, existing: Option<Res<FxState>>) {
    if existing.is_some() {
        return;
    }
    let Some(battle) = battle else {
        // The scene inserts Battle in its own OnEnter; try again next frame.
        commands.insert_resource(Retry);
        return;
    };
    spawn_loader(&mut commands, &battle);
}

#[derive(Resource)]
struct Retry;

fn spawn_loader(commands: &mut Commands, battle: &Battle) {
    let folder = bones::folder();
    let things: Vec<(String, Option<String>)> = if folder.is_some() { battle.world.data.defs.iter().map(|d| (d.id.clone(), d.model.clone())).collect() } else { Vec::new() };
    let slot = Arc::new(Mutex::new(None));
    let out = slot.clone();
    // The preload job (started with the game) did the work; this waits for
    // it off the main thread if it is still running.
    std::thread::spawn(move || {
        let root = reconstruction_root().and_then(|r| r.parent().map(Path::to_path_buf));
        let result = match (root, folder) {
            (Some(root), Some(folder)) => crate::preload::effects_on(&root, &folder, &things).map_err(|e| format!("{e:#}")),
            (Some(root), None) => crate::preload::effects(&root).map_err(|e| format!("{e:#}")),
            (None, _) => Err("the reconstruction folder was not found".to_owned()),
        };
        *out.lock().unwrap() = Some(result);
    });
    commands.insert_resource(LoadTask(slot));
}

/// Texture keys of the effect table: Data-relative original texture paths
/// (drawn from their converted PNG when there is one), `original:` Data
/// paths, `embedded:` images the extractor decoded into `texture_dir`.
fn load_layer(reconstruction: &Path, texture_dir: &Path, key: &str) -> Option<image::RgbaImage> {
    // The folder's own texture, as the file it is.
    if !key.starts_with("embedded:")
        && let Some(folder) = bones::folder()
    {
        let rel = key.strip_prefix("original:").unwrap_or(key).replace('\\', "/");
        if let Some(file) = bones::find_in(&folder, &rel)
            && let Ok(bytes) = std::fs::read(&file)
        {
            let lower = rel.to_ascii_lowercase();
            let image = if lower.ends_with(".dds") || lower.ends_with(".tga") {
                aa_assets::convert::decode_texture(&rel, &bytes).ok().and_then(|(w, h, pixels)| image::RgbaImage::from_raw(w, h, pixels))
            } else {
                image::load_from_memory(&bytes).ok().map(|i| i.to_rgba8())
            };
            if image.is_some() {
                return image;
            }
        }
    }
    let path = if let Some(name) = key.strip_prefix("embedded:") {
        Some(texture_dir.join(name))
    } else if let Some(rel) = key.strip_prefix("original:") {
        bones::find_file(&reconstruction.join("assets/original/Data"), rel)
    } else {
        let rel = key.replace('\\', "/");
        let stem = rel.rsplit_once('.').map_or(rel.as_str(), |(s, _)| s);
        bones::find_file(&reconstruction.join("assets/converted/textures"), &format!("{stem}.png"))
            .or_else(|| bones::find_file(&reconstruction.join("assets/converted/textures"), &rel))
            .or_else(|| bones::find_file(&reconstruction.join("assets/original/Data"), &rel))
    }?;
    image::open(path).ok().map(|i| i.to_rgba8())
}

fn load(ids: &[String], folder: Option<&Path>) -> anyhow::Result<Loaded> {
    let start = Instant::now();
    let reconstruction = reconstruction_root().ok_or_else(|| anyhow::anyhow!("the reconstruction folder was not found"))?;
    let install = reconstruction.parent().ok_or_else(|| anyhow::anyhow!("install root"))?.to_path_buf();
    let mut notes = Vec::new();
    // The effect table built from the original NIFs (extract.rs), cached.
    let mut cache = data::cache_dir(&install);
    let tables = match folder {
        Some(folder) => {
            let data = aa_play::data::DataFolder::new(folder)?;
            cache = cache.join("folders").join(&data.key()[..16]);
            Arc::new(data::load_on(&install, &data, &cache, ids)?)
        }
        None => Arc::new(data::load(&install, ids)?),
    };
    let table_dir = cache.join("nif_textures");
    let nif = nif_table(&reconstruction, &cache, &table_dir, &tables, &mut notes);
    let nif: &'static NifTable = Box::leak(Box::new(nif));
    let mut layers = Vec::new();
    let mut layer_index = HashMap::new();
    for key in &nif.textures {
        let img = load_layer(&reconstruction, &table_dir, key).unwrap_or_else(|| {
            notes.push(format!("effect texture {key} not found"));
            image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 255, 255, 255]))
        });
        layer_index.insert(key.to_ascii_lowercase(), layers.len() as u16);
        layers.push(img);
    }
    // Projected textures (scorch marks, ground planes).
    for def in tables.vfx.values() {
        if def.category == "VFXPROJECTEDTEXTURE" && !def.texture.is_empty() {
            let key = def.texture.to_ascii_lowercase();
            if layer_index.contains_key(&key) {
                continue;
            }
            if let Some(img) = load_layer(&reconstruction, &table_dir, &def.texture) {
                layer_index.insert(key, layers.len() as u16);
                layers.push(img);
            }
        }
    }
    let white = layers.len() as u16;
    layers.push(image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 255, 255, 255])));
    let rig_dir = std::env::var_os("AA_RIGS").filter(|v| !v.is_empty()).map(PathBuf::from)
        .or_else(|| crate::scene::resolve_game_path("assets-cache/animation/RUSInfantry.rig.json")
            .and_then(|p| p.parent().map(Path::to_path_buf)));
    let mut bones = bones::Bones::new(rig_dir.as_deref(), reconstruction.join("assets/original/Data"));
    bones.preload_rigs();
    Ok(Loaded { tables, nif, layers, layer_index, white, reconstruction, bones, notes, seconds: start.elapsed().as_secs_f32() })
}

/// The particle effect table of every VFX model, from the cache when it is
/// current, else extracted from the original NIFs (about a second).
fn nif_table(reconstruction: &Path, cache: &Path, texture_dir: &Path, tables: &FxTables, notes: &mut Vec<String>) -> NifTable {
    let mut models: Vec<String> = tables.vfx.values().filter(|d| d.category == "VFXMODEL" && !d.model.is_empty()).map(|d| d.model.clone()).collect();
    models.extend(weather::MODELS.iter().map(|m| m.to_string()));
    models.extend(crate::water::SHORE_MODELS.iter().map(|m| (*m).to_owned()));
    models.sort();
    models.dedup();
    let key = format!("aa-bevy-nif-effects-5:{}:{}", aa_rules::runtime::cache_tag(), models.len());
    let path = cache.join("nif_effects.json");
    if let Ok(bytes) = std::fs::read(&path)
        && let Ok(t) = serde_json::from_slice::<NifTable>(&bytes)
        && t.format == key
        && t.textures.iter().filter_map(|k| k.strip_prefix("embedded:")).all(|n| texture_dir.join(n).exists())
    {
        return t;
    }
    let started = Instant::now();
    let mut t = extract::build(&reconstruction.join("assets/original/Data"), &models, texture_dir.to_path_buf());
    t.format = key;
    for (k, why) in &t.failures {
        if why != "empty" {
            notes.push(format!("effect NIF {k}: {why}"));
        }
    }
    info!("effects: {} NIF effects extracted from the original files in {:.2} s", t.effects.len(), started.elapsed().as_secs_f32());
    let _ = std::fs::create_dir_all(cache);
    if let Ok(bytes) = serde_json::to_vec(&t) {
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    t
}

/// A target filter (`+infantry -building`) as required / forbidden bits.
fn parse_filter(text: &str, names: &[String]) -> (u32, u32) {
    let (mut req, mut forb) = (0u32, 0u32);
    for token in text.split([',', ' ', '\t']).filter(|t| !t.is_empty()) {
        let (neg, name) = match token.as_bytes()[0] {
            b'-' => (true, &token[1..]),
            b'+' => (false, &token[1..]),
            _ => (false, token),
        };
        if let Some(i) = names.iter().position(|n| n.eq_ignore_ascii_case(name)) {
            if neg {
                forb |= 1 << i;
            } else {
                req |= 1 << i;
            }
        }
    }
    (req, forb)
}

/// Where and on whom an FXC runs (the FX event parameters).
#[derive(Clone, Copy, Debug, Default)]
struct Ctx {
    actor: Option<ActorId>,
    target: Option<ActorId>,
    /// Render-space position of SELF when it is not an actor (a projectile).
    at: Option<Vec3>,
    /// Native position of the target at the event (when it is gone later).
    target_ground: Option<Vec3>,
    shooter_ground: Option<Vec3>,
    /// The kingdom an effect belongs to when there is no source actor (a
    /// general's faction ability).
    kingdom: Option<u32>,
    /// TARGET_HIT_POSITION when the view's projectile landed elsewhere than
    /// on the target (projectile_spread), render space.
    hit: Option<Vec3>,
}

/// Which list started a permanent effect (for stopping it).
#[derive(Clone, Copy, Debug, PartialEq)]
enum ListKind {
    /// WhenCreated on a flying projectile, which has no simulation ActorId.
    Projectile(FlightPath),
    Other,
    Moving,
    Health,
    Created,
    /// WhenConstructed: stopped when the actor is destructed
    /// (FXC stop_on_destructed).
    Constructed,
    /// Construction scaffolding and dust also end when an unfinished site dies.
    Construction,
    /// The targeting state's target_location_vfx (follows the cursor).
    Cursor,
    /// The placement's facing_arrow_vfx (while the facing is dragged).
    Arrow,
    /// EnchantmentProperty WhenAdded VFX (stopped when the enchantment expires).
    Enchant,
}

/// An engineer site waits for all WhenConstructed commands. Unpacking
/// starts the ground decals at takeover and defers only the rest.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingBuild {
    Site,
    Unpacking,
}

fn is_unpack_decal(f: &Fxc, tables: &FxTables) -> bool {
    f.kind == "CREATE_VFX" && f.at == "SELF"
        && matches!(f.location.as_str(), "" | "position")
        && tables.vfx.get(&f.ids).is_some_and(|v| v.category == "VFXPROJECTEDTEXTURE")
}

struct LiveFx {
    player: Player,
    /// Count of matching vehicle lights on this view, zero for other VFX.
    lamp_mounts: u8,
    /// A state can begin during the last tick of a catch-up frame.
    started_at: Option<f32>,
    attach: Option<(ActorId, Option<String>)>,
    gyroscope: bool,
    owner: Option<ActorId>,
    list: ListKind,
    ids: String,
    enchant: Option<String>,
    nightonly: bool,
    permanent: bool,
    critical: bool,
    chain: Vec<Fxc>,
    /// Where `chain` lies in the FX tables (0 = a copy's), so its commands
    /// keep their identity when they run.
    chain_src: usize,
    ctx: Ctx,
    /// The CREATE_VFX that made it (instance +0x7C, set by 0x444520; see
    /// `Effects::src_of`) and when, for the newest-first view list.
    src: usize,
    born: u64,
}

/// Stop commands usually affect zero or one of the 1,500 live effects.
/// Keep slot numbers sorted so ties and the first eviction at capacity
/// follow the particle vector's order, including after swap_remove.
#[derive(Default)]
struct FxSlots {
    actors: Vec<[Option<ActorId>; 2]>,
    slots: HashMap<Option<ActorId>, Vec<usize>>,
    // All earlier slots are permanent or critical. Stopping a permanent
    // effect or moving the last effect into a hole can invalidate that.
    first_candidate: usize,
}

impl FxSlots {
    fn keys([owner, attached]: [Option<ActorId>; 2]) -> impl Iterator<Item = Option<ActorId>> {
        std::iter::once(owner).chain(attached.filter(|&id| Some(id) != owner).map(Some))
    }

    fn push(&mut self, owner: Option<ActorId>, attached: Option<ActorId>) {
        let i = self.actors.len();
        self.actors.push([owner, attached]);
        for key in Self::keys([owner, attached]) {
            self.slots.entry(key).or_default().push(i);
        }
    }

    fn swap_remove(&mut self, i: usize) {
        let old = self.actors.swap_remove(i);
        for key in Self::keys(old) {
            let list = self.slots.get_mut(&key).unwrap();
            list.remove(list.binary_search(&i).unwrap());
            if list.is_empty() {
                self.slots.remove(&key);
            }
        }
        if i < self.actors.len() {
            for key in Self::keys(self.actors[i]) {
                let list = self.slots.get_mut(&key).unwrap();
                // The former last slot is also last in each sorted list.
                list.pop();
                list.insert(list.partition_point(|&slot| slot < i), i);
            }
        }
        self.first_candidate = self.first_candidate.min(i);
    }

    fn first_evictable(&mut self, mut eligible: impl FnMut(usize) -> bool) -> Option<usize> {
        let end = self.actors.len();
        while self.first_candidate < end && !eligible(self.first_candidate) {
            self.first_candidate += 1;
        }
        (self.first_candidate < end).then_some(self.first_candidate)
    }

    fn candidates(&self, actor: Option<ActorId>) -> &[usize] {
        self.slots.get(&actor).map_or(&[], Vec::as_slice)
    }

    fn stop(&mut self, effects: &mut [LiveFx], actor: Option<ActorId>, detach: bool, matches: impl Fn(&LiveFx) -> bool) {
        // An attachment can disappear during playback. The original
        // candidate set is a superset, so always check the live predicate.
        let first = &mut self.first_candidate;
        if let Some(slots) = self.slots.get(&actor) {
            for &i in slots {
                let e = &mut effects[i];
                if matches(e) {
                    e.player.stop();
                    if e.permanent && !e.critical {
                        *first = (*first).min(i);
                    }
                    e.permanent = false;
                    if detach {
                        e.attach = None;
                    }
                }
            }
        }
    }
}

#[test]
fn effect_lookup_matches_linear_order_across_swaps_and_owner_changes() {
    let mut index = FxSlots::default();
    let mut keys = Vec::new();
    for i in 0..173 {
        let owner = (i % 7 != 0).then_some(i % 9);
        let attach = (i % 5 != 0).then_some(i % 11);
        keys.push((owner, attach));
        index.push(owner, attach);
    }
    while !keys.is_empty() {
        for actor in std::iter::once(None).chain((0..11).map(Some)) {
            let expected: Vec<_> = keys.iter().enumerate().filter_map(|(i, &(owner, attach))| {
                (owner == actor || actor.is_some() && attach == actor).then_some(i)
            }).collect();
            assert_eq!(index.candidates(actor), expected.as_slice());
        }
        let i = 97 % keys.len();
        keys.swap_remove(i);
        index.swap_remove(i);
    }
    assert!(index.slots.is_empty());
}

#[test]
fn capped_effects_skip_protected_prefix_until_a_hole_opens() {
    let mut index = FxSlots::default();
    for i in 0..MAX_EFFECTS {
        index.push(Some(i as ActorId), None);
    }
    assert_eq!(index.first_evictable(|_| false), None);
    assert_eq!(index.first_evictable(|_| panic!("rescanned protected slot")), None);
    index.swap_remove(8);
    index.push(None, None);
    assert_eq!(index.first_evictable(|i| i == 8), Some(8));
}

/// Active `VFXEXTRUSION` ribbon (fighter/bomber contrails, grenade streaks).
struct LiveExtrusion {
    owner: Option<ActorId>,
    ids: String,
    def: data::ExtrusionDef,
    started: f32,
    stopping: bool,
    nightonly: bool,
    list: ListKind,
    enchant: Option<String>,
    samples: std::collections::VecDeque<(f32, Vec<Vec3>)>,
}

struct Tracer {
    from: Vec3,
    dir: Vec3,
    dist: f32,
    speed: f32,
    length: f32,
    color: [f32; 4],
    t: f32,
}

struct Decal {
    /// Last visible position within the batch and exact alpha bits.
    /// A new or reprojected decal always needs its first upload.
    uploaded: Option<(usize, u32)>,
    /// Triangles lying on the drawn terrain (render space).
    geometry: decal::Geometry,
    /// Original projection parameters so terrain flattening can re-drape it.
    center: Vec3,
    size: f32,
    angle: f32,
    nightonly: bool,
    mount: Option<DecalMount>,
    /// Texture layer (unlit decals) and Data path (lit decals).
    layer: u16,
    texture: String,
    /// VFXProjectedTextureLit: lit like the ground (the scene's material).
    lit: bool,
    /// decal_type order: terrain, scorch, track, generic, ui, shadow.
    order: u8,
    color: [f32; 3],
    additive: bool,
    age: f32,
    duration: f32,
    fade: [f32; 2],
    owner: Option<ActorId>,
    permanent: bool,
    list: ListKind,
    enchant: Option<String>,
}

/// Projected headlights are attached to named model sockets. Ordinary
/// building footprints have no socket and keep their original triangles.
struct DecalMount {
    bone: String,
    offset: Vec3,
    size: f32,
    pose: Mat4,
}

impl DecalMount {
    #[cfg(test)]
    fn follow(&mut self, socket: Mat4, cell: f32, height: &dyn Fn(f32, f32) -> f32) -> Option<Vec<decal::Vert>> {
        self.follow_with(socket, false, |center, size, angle| decal::build(center, size, angle, cell, height))
    }

    fn follow_with(&mut self, socket: Mat4, force: bool, build: impl FnOnce(Vec3, f32, f32) -> Vec<decal::Vert>) -> Option<Vec<decal::Vert>> {
        let pose = socket * Mat4::from_translation(self.offset);
        if !force && self.pose == pose {
            return None;
        }
        self.pose = pose;
        let x = pose.x_axis;
        // Native projected-texture U/V runs opposite the render X/Z axes (matching
        // `update_arrow`'s `FRAC_PI_2 - facing`, so `v = 0` fans forward along +Z).
        Some(build(pose.w_axis.truncate(), self.size, (-x.z).atan2(-x.x)))
    }
}

impl Decal {
    fn reproject(&mut self, verts: Vec<decal::Vert>) {
        self.geometry = verts.into();
        self.uploaded = None;
    }

    /// The texture, base colour and blend settings are fixed at creation.
    /// Keep this stamp on the decal itself so replacement by a different
    /// decal in the same slot cannot reuse the old upload.
    fn visit(&mut self, visible: bool, slot: usize) -> bool {
        if !visible {
            self.uploaded = None;
            return false;
        }
        let next = (slot, decal_alpha(self).to_bits());
        self.uploaded.replace(next) != Some(next)
    }

    #[cfg(test)]
    fn visible(&self, night: bool, hidden: &HashSet<ActorId>) -> bool {
        (!self.nightonly || night) && !self.owner.is_some_and(|a| hidden.contains(&a))
    }

    #[inline]
    fn visible_dense(&self, night: bool, hidden: &[bool]) -> bool {
        (!self.nightonly || night)
            && !self.owner.is_some_and(|a| hidden.get(a as usize).copied().unwrap_or(false))
    }
}

/// Lit decals of one texture: one mesh drawn with the scene's terrain look.
struct LitBatch {
    entity: Entity,
    mesh: Handle<Mesh>,
    upload: Option<BatchStamp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BatchStamp {
    count: usize,
    origin: [u32; 3],
}

impl BatchStamp {
    fn new(count: usize, origin: Vec3) -> Self {
        Self { count, origin: origin.to_array().map(f32::to_bits) }
    }
}

fn decal_order(kind: &str) -> u8 {
    match kind {
        "terrain" => 0,
        "scorch" => 1,
        "track" => 2,
        "ui" => 4,
        "shadow" => 5,
        _ => 3,
    }
}

/// A command's AT as its index in the AT table (0x497E20): SELF 0,
/// TARGET_THING 1, SOURCE_GROUND 2 ... MAP_CENTER 6.
fn at_index(f: &Fxc) -> u8 {
    match f.at.as_str() {
        "SELF" => 0,
        "TARGET_THING" => 1,
        "SOURCE_GROUND" => 2,
        "TARGET_GROUND" => 3,
        "SOURCE_ABILITY_POSITION" => 4,
        "TARGET_HIT_POSITION" => 5,
        _ => 6,
    }
}

/// A CREATE_VFX's `attached` (+0x65) after 0x42C5E0, which clears it for AT 2-6.
fn attached(f: &Fxc) -> bool {
    f.attached && at_index(f) < 2
}

/// 0x42B8E0 as 0x465002 calls it on WhenEnter: for each command, first its
/// ChainImmediate (+8) and Chain (+0x10) lists, then the command itself. A
/// CREATE_VFX (vtable+0x24) that is attached, whose VFX is permanent (lifetime
/// 1, 0x494F30) and that has no duration of its own (0x428360) gets a StopVFX
/// (0x42B3B0) unless its health_trigger_type is RELATIVE_DECREASE or
/// RELATIVE_INCREASE. Pushed in this order (each at the head of WhenLeave),
/// with the CREATE_VFX's identity and AT.
fn state_stops(list: &[Fxc], vfx: &std::collections::BTreeMap<String, VfxDef>, out: &mut Vec<(Fxc, usize, u8)>) {
    for f in list {
        state_stops(&f.chain_immediate, vfx, out);
        state_stops(&f.chain, vfx, out);
        if f.kind == "CREATE_VFX"
            && attached(f)
            && f.duration == 0.0
            && vfx.get(&f.ids).is_some_and(|d| d.permanent)
            && !matches!(f.health_trigger.as_str(), "RELATIVE_DECREASE" | "RELATIVE_INCREASE")
        {
            // 0x42B3B0 copies frequency, delay, health, the target and terrain
            // filters and actor_state, and turns ABSOLUTE_BELOW and ABSOLUTE_ABOVE
            // round; another trigger stays at the constructor's none (0x42AF90).
            let health_trigger = match f.health_trigger.as_str() {
                "ABSOLUTE_BELOW" => "ABSOLUTE_ABOVE",
                "ABSOLUTE_ABOVE" => "ABSOLUTE_BELOW",
                _ => "",
            };
            let stop = Fxc {
                kind: "STOP_VFX".into(),
                state: f.state.clone(),
                ids: f.ids.clone(),
                target_flags: f.target_flags.clone(),
                terrain_group: f.terrain_group.clone(),
                frequency: f.frequency,
                delay: f.delay,
                health: f.health,
                health_trigger: health_trigger.into(),
                ..Default::default()
            };
            out.push((stop, f as *const Fxc as usize, at_index(f)));
        }
    }
}

/// The data's StopVFX of one list (0x42C900, after its chains as 0x42C1B0
/// loads them first): the CREATE_VFX it acts on is the first one of its VFX
/// that the same map saw (0x42C5E0 adds a CREATE_VFX only when its VFX is not
/// in it yet).
fn stop_targets(list: &[Fxc], first: &mut HashMap<String, (usize, u8)>, out: &mut HashMap<usize, (usize, u8)>) {
    for f in list {
        stop_targets(&f.chain_immediate, first, out);
        stop_targets(&f.chain, first, out);
        match f.kind.as_str() {
            "CREATE_VFX" => {
                first.entry(f.ids.clone()).or_insert((f as *const Fxc as usize, at_index(f)));
            }
            "STOP_VFX" => {
                if let Some(t) = first.get(&f.ids) {
                    out.insert(f as *const Fxc as usize, *t);
                }
            }
            _ => {}
        }
    }
}

struct Delayed {
    at: f32,
    fxc: Fxc,
    /// The identity of the command `fxc` copies.
    src: usize,
    ctx: Ctx,
    list: ListKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct FlightPath {
    from: Vec3,
    to: Vec3,
    start: f32,
    end: f32,
}

impl FlightPath {
    fn position(self, now: f32) -> Vec3 {
        let fraction = ((now - self.start) / (self.end - self.start)).clamp(0.0, 1.0);
        self.from.lerp(self.to, fraction)
    }

    // A permanent SELF effect lives only as long as the projectile. The
    // renderer may still have world-space particles to fade after impact.
    fn trail_life(self, now: f32, duration: f32) -> f32 {
        let remaining = (self.end - now).max(0.0);
        if duration > 0.0 { remaining.min(duration) } else { remaining }
    }
}

struct Flight {
    projectile: String,
    path: FlightPath,
    target: Option<ActorId>,
    shooter: ActorId,
    entity: Option<Entity>,
    /// Landed away from the target by projectile_spread (TARGET_HIT_POSITION
    /// is then `to`).
    scattered: bool,
}

/// A static original model shown by the effects (wrecks, rubble, debris,
/// projectiles).
/// One waypoint marker slot (0x626F50): the permanent model VFX it shows.
#[derive(Default)]
struct WaypointSlot {
    ids: String,
    entity: Option<Entity>,
    key: Option<(String, [u8; 3])>,
}

/// Attached animated models must be stoppable before and after their loader
/// finishes. The creator and serial have the same meaning as on LiveFx.
#[derive(Clone, Debug)]
struct ModelSource {
    actor: ActorId,
    src: usize,
    born: u64,
    ids: String,
    /// Local render-space offset at the transport's moving Hitch node.
    hitch: Option<Vec3>,
}

fn cargo_hitch(fxc: &Fxc, def: &VfxDef) -> Option<Vec3> {
    let [x, y, z] = fxc.translation;
    (attached(fxc) && fxc.location == "hitch" && !def.gyroscope && !def.random_orientation)
        .then_some(Vec3::new(x, z, -y))
}

fn cargo_pose(hitch: Mat4, offset: Vec3) -> Mat4 {
    // As at spawn, use the bone's orientation and position without
    // applying its scale to the separately authored cargo model.
    let (_, rotation, _) = hitch.to_scale_rotation_translation();
    Mat4::from_rotation_translation(rotation, hitch.transform_point3(offset))
}

struct ModelFx {
    entity: Entity,
    source: Option<ModelSource>,
    owner: Option<ActorId>,
    /// Seconds left; None = until the owner is removed.
    life: Option<f32>,
    list: ListKind,
    enchant: Option<String>,
    nightonly: bool,
    visible: bool,
    /// Animated models (flags, debris): the frames, part entities, start
    /// time and the frame shown.
    anim: Option<AnimInstance>,
}

struct AnimInstance {
    assets: Parts,
    parts: Vec<Entity>,
    start: f32,
    shown: usize,
}

/// Lazily uploaded per-frame mesh slot for animated effect models (flags, debris,
/// scaffolds, parachutes), avoiding upfront multi-frame `Assets<Mesh>` bursts.
struct FxPartFrames {
    slots: Mutex<Vec<(Option<Mesh>, Option<Handle<Mesh>>)>>,
    material: Handle<OriginalMaterial>,
}

impl FxPartFrames {
    fn new(meshes: Vec<Mesh>, material: Handle<OriginalMaterial>) -> Self {
        let slots = meshes.into_iter().map(|m| (Some(m), None)).collect();
        Self { slots: Mutex::new(slots), material }
    }

    fn frame(&self, index: usize, assets: &mut Assets<Mesh>) -> Option<Handle<Mesh>> {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        let len = slots.len();
        if len == 0 {
            return None;
        }
        let slot = &mut slots[index.min(len - 1)];
        if let Some(h) = &slot.1 {
            return Some(h.clone());
        }
        let mesh = slot.0.take()?;
        let handle = assets.add(mesh);
        slot.1 = Some(handle.clone());
        Some(handle)
    }
}

/// A model's Bevy assets: per part its lazily-uploaded frame meshes (one for a
/// still model) and material.
struct ModelAssets {
    parts: Vec<FxPartFrames>,
    frames: usize,
    looping: bool,
    /// The NIF's animation length (0: none): a temporary model VFX lasts it.
    duration: f32,
}
type Parts = Arc<ModelAssets>;
/// A model decoded on a loader thread: per part the frame meshes, the
/// material and its decoded texture; the frame count, looping and length.
type Decoded = (Vec<(Vec<Mesh>, aa_assets::Material, Option<Image>)>, usize, bool, f32);

/// A temporary model's life: the FXC/VFX duration, else the model's own
/// animation length (template_vfx.tgi VFXModelTemporary), else 5 s.
fn model_life(life: Option<f32>, model_duration: f32) -> Option<f32> {
    life.map(|l| if l > 0.0 { l } else if model_duration > 0.0 { model_duration } else { 5.0 })
}

/// An air transport flying a transported summon in (KKC_AbilityEffectSummon::
/// SummonTransportedActor 4CB110): from the farther map edge along that
/// axis, at its operational height, over the drop point when the sim drops.
struct Plane {
    key: (String, [u8; 3]),
    /// Render-space start and unit direction, speed (m/s).
    from: Vec3,
    dir: Vec3,
    speed: f32,
    start: f32,
    /// Time it is over the drop point, and leaves the map on the other side.
    arrive: f32,
    end: f32,
    entity: Option<Entity>,
    /// Measurement screenshots taken (AA_BEVY_FX_PLANE_SHOTS).
    shots: usize,
    /// Its sound object (crate::audio::effect_object).
    object: u64,
    /// Scripted flare following a moving actor/organization, with native offset.
    follow: Option<(aa_play::Unit, [f32; 3])>,
}

enum Slot {
    Loading(Arc<Mutex<Option<Option<Decoded>>>>),
    Ready(Option<Parts>),
}

/// What a model waits to become once loaded.
#[derive(Clone)]
enum PendingUse {
    Model { owner: Option<ActorId>, source: Option<ModelSource>, life: Option<f32>, list: ListKind, nightonly: bool, enchant: Option<String>, auto_end_nonloop: bool },
    Wreck(ActorId),
}

struct PendingSpawn {
    key: (String, [u8; 3]),
    transform: Transform,
    use_: PendingUse,
    /// When it was asked for (an animation starts then, even if it loaded later).
    since: f32,
}

/// Match the newest attached instance regardless of which worker finished
/// first. A stop without a resolved creator follows the same ID fallback as
/// the particle path. Requests removed here cannot reappear on a later frame.
fn stop_model(
    models: &mut Vec<ModelFx>,
    pending: &mut Vec<PendingSpawn>,
    actor: ActorId,
    creator: Option<usize>,
    ids: &str,
) -> Option<Entity> {
    let matches = |s: &ModelSource| s.actor == actor && creator.map_or_else(|| s.ids == ids, |src| s.src == src);
    let live = models.iter().enumerate().filter_map(|(i, m)| {
        m.source.as_ref().filter(|s| matches(s)).map(|s| (s.born, i, true))
    });
    let waiting = pending.iter().enumerate().filter_map(|(i, p)| match &p.use_ {
        PendingUse::Model { source: Some(s), .. } if matches(s) => Some((s.born, i, false)),
        _ => None,
    });
    let (_, index, ready) = live.chain(waiting).max_by_key(|r| r.0)?;
    if ready {
        Some(models.swap_remove(index).entity)
    } else {
        pending.swap_remove(index);
        None
    }
}

/// World particles run on the same interpolated battle time as the
/// moving models. Ambient lights and shore animation have their own clock.
#[derive(Default)]
struct ParticleClock {
    last: Option<f64>,
}

impl ParticleClock {
    fn advance(&mut self, tick: u64, alpha: f32, paused: bool, first_dt: f32) -> f32 {
        let now = (tick as f64 + f64::from(alpha)) * f64::from(aa_play::DT);
        // Sim render time (76B120) advances monotonically between the two
        // world timestamps. A repeated fraction after a stall is already paid.
        if self.last.is_some_and(|last| now <= last) {
            return 0.0;
        }
        let previous = self.last.replace(now);
        if paused {
            return 0.0;
        }
        match previous {
            Some(t) => (now - t) as f32,
            // Effects can finish loading well into a battle. Draw the first
            // frame without trying to simulate the entire missing history.
            None => first_dt.clamp(0.0, aa_play::DT),
        }
    }

    fn elapsed(&self, dt: f32, started_at: Option<f32>) -> f32 {
        match (self.last, started_at) {
            (Some(now), Some(start)) => ((now - f64::from(start)) as f32).clamp(0.0, dt),
            _ => dt,
        }
    }
}

#[derive(Resource)]
pub struct FxState {
    pub tables: Arc<FxTables>,
    nif: &'static NifTable,
    layer_index: HashMap<String, u16>,
    white: u16,
    bones: bones::Bones,
    store: Option<Arc<aa_assets::AssetStore>>,
    filters: HashMap<String, (u32, u32)>,
    time: f32,
    particle_clock: ParticleClock,
    rng: Rng,
    seed: u32,
    effects: Vec<LiveFx>,
    effect_slots: FxSlots,
    extrusions: Vec<LiveExtrusion>,
    tracers: Vec<Tracer>,
    decals: Vec<Decal>,
    delayed: Vec<Delayed>,
    flights: Vec<Flight>,
    models: Vec<ModelFx>,
    pub(crate) wrecks: HashMap<ActorId, Entity>,
    health: Vec<f32>,
    moving: Vec<bool>,
    seen: Vec<bool>,
    scan_changes: Vec<bool>,
    unbuilt: HashMap<ActorId, PendingBuild>,
    /// Active tracked actor-state bitmask per actor slot (replaces `HashMap<ActorId, Vec<String>>`).
    actor_state_mask: Vec<u16>,
    /// Relevant tracked actor-state bitmask per `DefId`.
    def_state_mask: Vec<u16>,
    /// Cached bitmask for the `"infantry"` target type.
    infantry_bit_cache: Option<u32>,
    /// VFXTintModifier on an actor (`under_siege_vfx`, `out_of_supply_vfx`), by its IDS.
    tints: Vec<ActorTint>,
    frame_tints: HashMap<ActorId, ([f32; 3], [f32; 4])>,
    seen_orgs: usize,
    /// Notices accumulate across ticks. Historical breaks on resume are silent.
    seen_notices: usize,
    frequency: HashMap<(u32, usize), u32>,
    parts: HashMap<(String, [u8; 3]), Slot>,
    pending_spawns: Vec<PendingSpawn>,
    quads_mesh: Handle<Mesh>,
    decal_mesh: Handle<Mesh>,
    quads_entity: Entity,
    decal_entity: Entity,
    /// Dense fog-hidden lookup indexed by `ActorId` (replaces per-tick `HashSet` allocs).
    fog_hidden_vec: Vec<bool>,
    fog_next_vec: Vec<bool>,
    fog_checked_gen: Vec<u64>,
    fog_gen: u64,
    /// Reusable scratch buffers for `draw_decals`.
    decal_order: Vec<usize>,
    decal_upload: Option<BatchStamp>,
    /// The doodads at the water's edge: where each stands, its model playing.
    shore: Vec<(Vec3, Player)>,
    lamps: Vec<(usize, Player)>,
    trailer_lamps: HashMap<aa_play::DefId, Vec<(Mat4, Player)>>,
    /// The battle `shore` was taken from.
    shore_of: Option<u64>,
    shore_clock: f32,
    view: View,
    focus: Vec3,
    warned: std::collections::HashSet<String>,
    quads: Vec<Quad>,
    lit: HashMap<String, LitBatch>,
    /// The original Data folder (animated model NIFs).
    data_root: PathBuf,
    /// World+290 on the screen (0x725340).
    weather: weather::Weather,
    weather_blocks: Vec<Vec2>,
    /// The first battle frame: the map's own actors exist already built.
    first_frame: bool,
    /// Bone world matrices of this frame, by (actor, bone name hash).
    bone_cache: HashMap<(ActorId, u64), Mat4>,
    def_bones: Vec<Option<Arc<bones::Source>>>,
    def_fx: Vec<Option<Arc<data::ActorFx>>>,
    /// The StopVFX that 0x42B8E0 puts at the head of each def's WhenLeave, in
    /// the order they run (see `state_stops`).
    def_stops: Vec<Option<Arc<Vec<Fxc>>>>,
    /// Auto-generated StopVFX pairs for `WhenHealth` (so repairing extinguishes fires/smoke).
    def_health_stops: Vec<Option<Arc<Vec<Fxc>>>>,
    /// Active enchantment `(actor, property_id)` pairs tracked for `WhenAdded` / removal VFX.
    active_enchants: HashSet<(ActorId, String)>,
    /// Property id currently running `WhenAdded` FXCs (tagged onto spawned tints/effects/decals).
    running_enchant: Option<String>,
    /// Shared biome cloud shadow maps for lit building ground decals.
    cloud_maps: crate::look::GroundMaps,
    /// Current scene lighting, including the map's scripted sun changes.
    particle_sun: Option<crate::look::SceneSun>,
    /// Whether `quads_mesh` was already written empty on the previous frame.
    quads_empty: bool,
    /// How white the whole screen is (the atomic bomb's flash in the Modern view).
    pub flash: f32,
    /// The CREATE_VFX each StopVFX of a WhenEnter / WhenLeave pair acts on
    /// (StopVFX +0x3C) and that command's AT index, by the StopVFX's identity.
    stop_target: HashMap<usize, (usize, u8)>,
    /// While a delayed or chained copy runs: (its address, the original's).
    copy_of: Option<(usize, usize)>,
    /// Count of effect instances made, for their order on a view's list.
    born: u64,
    /// Decal meshes need rebuilding (set changed, fading, camera moved).
    decals_dirty: bool,
    unlit_decals_moved: bool,
    decals_night: bool,
    /// Native terrain flatten rectangles already reflected in draped decals.
    ground_changes: usize,
    decal_eye: Vec3,
    decal_projection: Option<(Vec3, Vec3, f32, f32)>,
    decal_time: f32,
    planes: Vec<Plane>,
    next_object: u32,
    /// The targeting decal wanted this frame (target_cursor): VFX IDS,
    /// size and the native ground point.
    cursor_request: Option<(String, f32, Vec3)>,
    cursor_shown: Option<(String, f32, Vec3)>,
    /// The generals' special operations were prefetched.
    ops_prefetched: bool,
    /// Point VFX requested by the UI this frame: (VFX IDS, render point).
    pub point_requests: Vec<(String, Vec3)>,
    /// The transports of the triggers' transported creations this frame.
    transport_requests: Vec<crate::ui::order_marks::TransportRun>,
    /// The UI's waypoint markers this frame (VFX IDS, render point) and the
    /// VFX shown per slot.
    waypoint_marks: Vec<(String, Vec3)>,
    waypoint_team: [u8; 3],
    waypoint_slots: Vec<WaypointSlot>,
    /// The placement facing arrow (native point, facing) wanted and shown.
    arrow_request: Option<(Vec3, f32)>,
    arrow_shown: Option<(Vec3, f32)>,
    /// Last simulation snapshot for which `scan()` ran.
    last_scan_key: Option<(u64, usize, usize, usize)>,
    /// Last fog + effect count snapshot for which `fog_hidden` was recomputed.
    last_fog_key: Option<(u64, u64, Option<u32>, usize, usize, usize, usize)>,
    /// Last snapshot for which `quads_mesh` was rebuilt and uploaded to the GPU.
    quads_upload_key: Option<(u64, [u32; 3], [u32; 3], bool, usize, usize)>,
    quads_upload_clock: f32,
}

fn poll_loading(
    mut commands: Commands,
    task: Option<Res<LoadTask>>,
    retry: Option<Res<Retry>>,
    battle: Option<Res<Battle>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<FxMaterial>>,
    mut buffers: ResMut<Assets<bevy::render::storage::ShaderBuffer>>,
    kept_atlas: Option<Res<FxAtlas>>,
) {
    if retry.is_some() {
        if let Some(b) = battle.as_ref() {
            commands.remove_resource::<Retry>();
            spawn_loader(&mut commands, b);
        }
        return;
    }
    let Some(task) = task else { return };
    // upload_atlas took the texture array this frame: its handle arrives
    // with the next one.
    if bones::folder().is_none() && kept_atlas.is_none() && crate::preload::effects_ready().is_some_and(|l| l.atlas.lock().unwrap().is_none()) {
        return;
    }
    let Some(result) = task.0.lock().unwrap().take() else { return };
    let started = std::time::Instant::now();
    commands.remove_resource::<LoadTask>();
    let loaded = match result {
        Ok(l) => l,
        Err(e) => {
            error!("effects and sound: the original FX data did not load: {e}");
            return;
        }
    };
    let first = loaded.atlas.lock().unwrap().is_some();
    if first {
        for n in &loaded.notes {
            warn!("effects: {n}");
        }
    }
    info!(
        "effects: {} actors, {} VFX, {} audio, {} special operations, {} NIF effects, {} texture layers, loaded in {:.2} s",
        loaded.tables.actors.len(),
        loaded.tables.vfx.len(),
        loaded.tables.audio.len(),
        loaded.tables.special_ops.len(),
        loaded.nif.effects.len(),
        loaded.layers,
        loaded.seconds
    );
    let own_atlas = if loaded.on_folder {
        let mut kept = loaded.folder_atlas.lock().unwrap();
        if kept.is_none() {
            *kept = loaded.atlas.lock().unwrap().take().map(|image| images.add(image));
        }
        kept.clone()
    } else {
        None
    };
    let atlas = match (own_atlas, loaded.atlas.lock().unwrap().take(), kept_atlas) {
        (Some(h), _, _) => h,
        (None, Some(image), _) => {
            let h = images.add(image);
            commands.insert_resource(FxAtlas(h.clone()));
            h
        }
        (None, None, Some(kept)) => kept.0.clone(),
        (None, None, None) => images.add(Image::default()),
    };
    let quads_mesh = meshes.add(render::empty_mesh());
    let decal_mesh = meshes.add(render::empty_mesh());
    let mut kinds = vec![0u32; loaded.layers];
    for (name, &layer) in &loaded.layer_index {
        kinds[layer as usize] = render::layer_kind(name);
    }
    kinds[loaded.white as usize] = render::WHITE_LAYER;
    let material = FxMaterial {
        atlas,
        scene: crate::look::CLOUD_OFFSET,
        layer_kinds: buffers.add(bevy::render::storage::ShaderBuffer::from(kinds)),
        depth_bias: 0.0,
    };
    let quads_entity = commands
        .spawn((Mesh3d(quads_mesh.clone()), MeshMaterial3d(materials.add(material.clone())), Transform::default(), NoFrustumCulling, NotShadowCaster))
        .id();
    let decal_entity = commands
        .spawn((Mesh3d(decal_mesh.clone()), MeshMaterial3d(materials.add(material)), Transform::default(), NoFrustumCulling, NotShadowCaster))
        .id();
    let store = crate::preload::store(&loaded.reconstruction).ok();
    commands.insert_resource(FxData(loaded.tables.clone()));
    commands.insert_resource(FxState {
        tables: loaded.tables.clone(),
        nif: loaded.nif,
        layer_index: loaded.layer_index.clone(),
        white: loaded.white,
        bones: loaded.bones.clone(),
        store,
        filters: HashMap::new(),
        time: 0.0,
        particle_clock: ParticleClock::default(),
        rng: Rng::new(0x5EED),
        seed: 1,
        effects: Vec::new(),
        effect_slots: FxSlots::default(),
        extrusions: Vec::new(),
        tracers: Vec::new(),
        decals: Vec::new(),
        delayed: Vec::new(),
        flights: Vec::new(),
        models: Vec::new(),
        wrecks: HashMap::new(),
        health: Vec::new(),
        moving: Vec::new(),
        seen: Vec::new(),
        scan_changes: Vec::new(),
        unbuilt: HashMap::new(),
        actor_state_mask: Vec::new(),
        def_state_mask: Vec::new(),
        infantry_bit_cache: None,
        tints: Vec::new(),
        frame_tints: HashMap::new(),
        seen_orgs: 0,
        seen_notices: battle.as_ref().map_or(0, |b| b.world.books.notices.len()),
        frequency: HashMap::new(),
        parts: HashMap::new(),
        pending_spawns: Vec::new(),
        quads_mesh,
        decal_mesh,
        quads_entity,
        decal_entity,
        fog_hidden_vec: Vec::new(),
        fog_next_vec: Vec::new(),
        fog_checked_gen: Vec::new(),
        fog_gen: 0,
        decal_order: Vec::new(),
        decal_upload: None,
        shore: Vec::new(),
        lamps: Vec::new(),
        trailer_lamps: HashMap::new(),
        shore_of: None,
        shore_clock: 0.0,
        view: View::default(),
        focus: Vec3::ZERO,
        warned: Default::default(),
        quads: Vec::new(),
        lit: HashMap::new(),
        data_root: loaded.reconstruction.join("assets/original/Data"),
        weather: weather::Weather::new(&loaded.reconstruction.join("assets/original/Data")),
        weather_blocks: Vec::new(),
        first_frame: true,
        bone_cache: HashMap::new(),
        def_bones: Vec::new(),
        def_fx: Vec::new(),
        def_stops: Vec::new(),
        def_health_stops: Vec::new(),
        active_enchants: HashSet::new(),
        running_enchant: None,
        cloud_maps: crate::look::GroundMaps::default(),
        particle_sun: None,
        quads_empty: true,
        flash: 0.0,
        stop_target: HashMap::new(),
        copy_of: None,
        born: 0,
        decals_dirty: true,
        unlit_decals_moved: false,
        decals_night: false,
        ground_changes: 0,
        decal_eye: Vec3::ZERO,
        decal_projection: None,
        decal_time: 0.0,
        planes: Vec::new(),
        next_object: 0,
        cursor_request: None,
        cursor_shown: None,
        ops_prefetched: false,
        point_requests: Vec::new(),
        transport_requests: Vec::new(),
        waypoint_marks: Vec::new(),
        waypoint_team: crate::scene::NEUTRAL_TEAM,
        waypoint_slots: Vec::new(),
        arrow_request: None,
        arrow_shown: None,
        last_scan_key: None,
        last_fog_key: None,
        quads_upload_key: None,
        quads_upload_clock: f32::NEG_INFINITY,
    });
    if fx_frames_enabled() {
        info!("effects: battle set up in {:.1} ms", started.elapsed().as_secs_f32() * 1000.0);
    }
}

fn clear(mut commands: Commands, state: Option<Res<FxState>>) {
    if let Some(s) = state {
        commands.entity(s.quads_entity).despawn();
        commands.entity(s.decal_entity).despawn();
        for m in &s.models {
            commands.entity(m.entity).despawn();
        }
        for f in &s.flights {
            if let Some(e) = f.entity {
                commands.entity(e).despawn();
            }
        }
        for b in s.lit.values() {
            commands.entity(b.entity).despawn();
        }
        for e in s.wrecks.values() {
            commands.entity(*e).despawn();
        }
    }
    commands.remove_resource::<FxState>();
    commands.remove_resource::<FxData>();
    commands.remove_resource::<LoadTask>();
}

/// Everything an FXC reads from the frame.
struct Frame<'a> {
    world: &'a World,
    /// The drawn terrain height (scene), render x/z -> y.
    ground: Option<&'a crate::camera::Ground>,
    /// The active visual heightfield (1 m or 2 m step), matching terrain triangles and normals.
    surface: Option<&'a crate::terrain::Surface>,
    /// Read the transform installed by sync_actors on demand. Most views
    /// have no attached effect, especially in large daylight battles.
    drawn: &'a dyn Fn(ActorId) -> Option<Transform>,
    /// Delta actually applied to the barrel this frame, sampled when a socket is used.
    turret_pose: &'a dyn Fn(ActorId, usize) -> Option<Mat4>,
    local: u32,
    /// Whose supply the player may know, by kingdom (`Battle::knows_supply`).
    supply_told: Vec<bool>,
}

impl Frame<'_> {
    fn decal_verts(&self, center: Vec3, size: f32, angle: f32) -> Vec<decal::Vert> {
        if let Some(s) = self.surface {
            decal::build_on(center, size, angle, s.step, &|x, z| s.corner(x, z), &|x, z| s.normal_at(x, z))
        } else {
            let height = |x: f32, z: f32| match self.ground {
                Some(g) => (g.0)(x, z),
                None => self.world.map.height_at(Vec2::new(x, -z)),
            };
            decal::build(center, size, angle, self.world.map.cell_size, &height)
        }
    }
}

/// Bevy access for spawning model VFX.
struct Spawn<'a, 'w, 's> {
    commands: &'a mut Commands<'w, 's>,
    meshes: &'a mut Assets<Mesh>,
    materials: &'a mut Assets<OriginalMaterial>,
    images: &'a mut Assets<Image>,
    sfx: &'a mut SfxQueue,
    object_animations: &'a mut crate::session::ObjectAnimations,
}

fn actor_matrix(frame: &Frame, id: ActorId) -> Option<Mat4> {
    if let Some(t) = (frame.drawn)(id) {
        return Some(t.to_matrix());
    }
    let a = frame.world.actor(id)?;
    Some(Mat4::from_rotation_translation(Quat::from_rotation_y(render_yaw(a.facing)), to_render(a.pos)))
}

fn death_clip(world: &World, id: ActorId) -> Option<&str> {
    let a = world.actors.get(id as usize)?;
    let index = world.combat.actor(id)?.death_clip?;
    world.data.def(a.def).death_clips.get(index).map(|c| c.id.as_str())
}

fn team_of(world: &World, a: &aa_play::Actor) -> [u8; 3] {
    a.kingdom.and_then(|k| world.kingdoms.get(k as usize)).filter(|k| !k.independent).map_or(crate::scene::NEUTRAL_TEAM, |k| k.color)
}

impl FxState {
    fn next_seed(&mut self) -> u32 {
        self.seed = self.seed.wrapping_add(0x9E37_79B9);
        self.seed
    }

    /// World matrix of an actor's bone (FXC `location`), or its origin.
    fn bone(&mut self, frame: &Frame, actor: ActorId, location: &str) -> Option<Mat4> {
        // The base, animation and turret pose are fixed within this frame.
        // A hit also avoids rebuilding the base transform and site height.
        let key = (actor, hash_bone_name(location));
        if !location.is_empty() && let Some(m) = self.bone_cache.get(&key) {
            return Some(*m);
        }
        let mut base = actor_matrix(frame, actor)?;
        // The rise modifier moves the building's "base" node. The scaffold
        // and work dust use "position" (Scene Root) which stays at the site,
        // even though battle_view currently sinks the whole rendered mesh.
        if matches!(location, "" | "position") && under_construction(frame.world, actor)
            && let Some(a) = frame.world.actor(actor).filter(|a| a.alive)
        {
            let origin = aa_play::movement::orientation(frame.world, actor).map_or(a.pos, |o| o.position);
            base.w_axis = to_render(origin).extend(1.0);
        }
        if location.is_empty() {
            return Some(base);
        }
        let a = frame.world.actors.get(actor as usize)?;
        let def_id = a.def as usize;
        if self.def_bones.len() <= def_id {
            self.def_bones.resize(def_id + 1, None);
        }
        let source = match &self.def_bones[def_id] {
            Some(s) => s.clone(),
            None => {
                let s = match frame.world.data.def(a.def).model.as_deref() {
                    Some(model) => self.bones.source(model),
                    None => Arc::new(bones::Source::None),
                };
                self.def_bones[def_id] = Some(s.clone());
                s
            }
        };
        let tables = self.tables.clone();
        let name = tables.bones.get(location).map_or(location, String::as_str);
        let death = death_clip(frame.world, actor);
        let m = match source.node(name, actor, a.activity, a.activity_since, frame.world.time, death) {
            Some(mut m) => {
                // Below a turret node the bone turns with the turret (the
                // muzzle dummies of a tank's barrel).
                let fx = self.fx_of(frame.world, a.def);
                for (i, ids) in fx.iter().flat_map(|f| &f.turrets).enumerate() {
                    let tnode = tables.bones.get(ids).map_or(ids.as_str(), String::as_str);
                    if !source.under(name, tnode) {
                        continue;
                    }
                    // The muzzle dummy is in bind space. Apply exactly the same model-local
                    // transform as the drawn barrel, including elevation and interpolated yaw.
                    if let Some(pose) = (frame.turret_pose)(actor, i) {
                        m = pose * m;
                    } else if let (Some(g), Some(rel)) = (
                        source.node(tnode, actor, a.activity, a.activity_since, frame.world.time, death),
                        view::turret_turn(frame.world, actor, i),
                    ) {
                        // The actor may not have drawn any parts yet (e.g. off screen).
                        let c = view::to_render_basis();
                        m = g * (c * Mat4::from_rotation_z(rel) * c.inverse()) * g.inverse() * m;
                    }
                }
                base * m
            }
            None => base,
        };
        self.bone_cache.insert(key, m);
        Some(m)
    }

    /// The FX lists of a def (cached by DefId).
    fn fx_of(&mut self, world: &World, def: aa_play::DefId) -> Option<Arc<data::ActorFx>> {
        let i = def as usize;
        if self.def_fx.len() <= i {
            self.def_fx.resize(i + 1, None);
        }
        if self.def_fx[i].is_none() {
            let fx = Arc::new(self.tables.actors.get(&world.data.def(def).id.to_ascii_lowercase()).cloned().unwrap_or_default());
            // Both live as long as this Effects, so the commands' addresses
            // stay their identity.
            let mut made = Vec::new();
            state_stops(&fx.enter, &self.tables.vfx, &mut made);
            // Each is pushed at the head of WhenLeave: they run in reverse.
            made.reverse();
            let stops = Arc::new(made.iter().map(|(s, _, _)| s.clone()).collect::<Vec<_>>());
            for (s, (_, create, at)) in stops.iter().zip(&made) {
                self.stop_target.insert(s as *const Fxc as usize, (*create, *at));
            }
            // Also generate ABSOLUTE_ABOVE StopVFX for WhenHealth so repairing a
            // building or vehicle extinguishes damage fires/smoke automatically.
            let mut hmade = Vec::new();
            state_stops(&fx.health, &self.tables.vfx, &mut hmade);
            let hstops = Arc::new(hmade.iter().map(|(s, _, _)| s.clone()).collect::<Vec<_>>());
            for (s, (_, create, at)) in hstops.iter().zip(&hmade) {
                self.stop_target.insert(s as *const Fxc as usize, (*create, *at));
            }
            // The data's own StopVFX (0x42C900): the first CREATE_VFX of its
            // VFX loaded before it with the same map (0x464F68: WhenEnter,
            // then WhenLeave).
            let mut first = HashMap::new();
            for list in [&fx.enter, &fx.leave, &fx.health] {
                stop_targets(list, &mut first, &mut self.stop_target);
            }
            if self.def_stops.len() <= i {
                self.def_stops.resize(i + 1, None);
            }
            if self.def_health_stops.len() <= i {
                self.def_health_stops.resize(i + 1, None);
            }
            if self.def_state_mask.len() <= i {
                self.def_state_mask.resize(i + 1, 0);
            }
            let mut smask = 0u16;
            for f in fx.enter.iter().chain(&fx.leave) {
                if let Some(bit) = state_bit(&f.state) {
                    smask |= bit;
                }
            }
            self.def_state_mask[i] = smask;
            self.def_stops[i] = Some(stops);
            self.def_health_stops[i] = Some(hstops);
            self.def_fx[i] = Some(fx);
        }
        self.def_fx[i].clone()
    }

    /// The identity a command runs as: its address in the FX tables, or the
    /// original's while a delayed or chained copy of it runs. Natively each
    /// VFX instance keeps the CREATE_VFX that made it (+0x7C, 0x444520) and a
    /// StopVFX looks for that pointer (0x42EA40).
    fn src_of(&self, fxc: &Fxc) -> usize {
        let at = fxc as *const Fxc as usize;
        match self.copy_of {
            Some((copy, original)) if copy == at => original,
            _ => at,
        }
    }

    /// Run a copy of a command as the command `src` (0 = as itself).
    #[allow(clippy::too_many_arguments)]
    fn run_copy(&mut self, fxc: &Fxc, src: usize, ctx: Ctx, frame: &Frame, spawn: &mut Spawn, list: ListKind, now_delay: bool) {
        let before = if src != 0 { self.copy_of.replace((fxc as *const Fxc as usize, src)) } else { self.copy_of };
        self.run_fxc(fxc, ctx, frame, spawn, list, now_delay);
        self.copy_of = before;
    }

    fn filter_ok(&mut self, fxc: &Fxc, frame: &Frame, target: Option<ActorId>) -> bool {
        if fxc.target_flags.is_empty() {
            return true;
        }
        let (req, forb) = match self.filters.get(&fxc.target_flags) {
            Some(f) => *f,
            None => {
                let f = parse_filter(&fxc.target_flags, &frame.world.data.target_types);
                self.filters.insert(fxc.target_flags.clone(), f);
                f
            }
        };
        let Some(t) = target.and_then(|t| frame.world.actors.get(t as usize)) else { return false };
        let flags = frame.world.data.def(t.def).target_flags;
        flags & req == req && flags & forb == 0
    }

    /// terrain_group of the cell under a render-space point.
    fn terrain_group(&self, world: &World, p: Vec3) -> Option<String> {
        let native = Vec2::new(p.x, -p.z);
        let (x, y) = world.map.cell_of(native)?;
        let v = *world.map.cell_variation.get((y * world.map.width + x) as usize)?;
        let id = world.map.variations.get(v as usize)?;
        let terrain = &world.data.terrain.find(id)?.terrain;
        self.tables.terrain_groups.get(&terrain.to_ascii_lowercase()).cloned()
    }

    /// The placement of `at` (render-space matrix) and what it attaches to.
    fn resolve(&mut self, fxc: &Fxc, ctx: &Ctx, frame: &Frame) -> Option<(Mat4, Option<(ActorId, Option<String>)>, bool)> {
        let ground = |p: Vec3| -> Vec3 {
            let n = Vec2::new(p.x, -p.z);
            Vec3::new(p.x, frame.world.map.height_at(n), p.z)
        };
        let loc = (!fxc.location.is_empty()).then(|| fxc.location.clone());
        match fxc.at.as_str() {
            "TARGET_THING" => {
                let t = ctx.target?;
                frame.world.actor(t)?;
                let m = self.bone(frame, t, &fxc.location)?;
                Some((m, fxc.attached.then_some((t, loc)), false))
            }
            "TARGET_GROUND" => {
                let p = match ctx.target.and_then(|t| actor_matrix(frame, t)) {
                    Some(m) => m.w_axis.truncate(),
                    None => to_render(ctx.target_ground?),
                };
                Some((Mat4::from_translation(ground(p)), None, true))
            }
            "SOURCE_GROUND" => {
                let p = match (ctx.at, ctx.actor.and_then(|a| actor_matrix(frame, a))) {
                    (Some(p), _) => p,
                    (None, Some(m)) => m.w_axis.truncate(),
                    _ => to_render(ctx.shooter_ground?),
                };
                Some((Mat4::from_translation(ground(p)), None, true))
            }
            "TARGET_HIT_POSITION" if ctx.hit.is_some() => Some((Mat4::from_translation(ctx.hit?), None, true)),
            "TARGET_HIT_POSITION" => {
                // KKC_FXCCreateVFX::ConsolidateEventParameters 0x429950
                // case 5: without a live target thing (a ground bombard, a
                // target that died) the position stays the (-100, -100,
                // -100) sentinel 0xB28114, so nothing is seen; the loader
                // warns area bombards not to use it (0x4BF78D).
                // compare: where the original puts the hit on the target's
                // bounds; here the target's centre height, toward the shooter.
                let tm = actor_matrix(frame, ctx.target?)?;
                let mut p = tm.w_axis.truncate() + Vec3::Y * 1.0;
                let from = ctx.at.or_else(|| ctx.actor.and_then(|a| actor_matrix(frame, a)).map(|m| m.w_axis.truncate()));
                if let Some(f) = from {
                    let mut d = f - p;
                    d.y = 0.0;
                    p += d.normalize_or_zero() * 0.6;
                }
                Some((Mat4::from_translation(p), None, true))
            }
            "SOURCE_ABILITY_POSITION" => {
                let a = ctx.actor?;
                let m = self.bone(frame, a, "gun_ae_01")?;
                Some((Mat4::from_translation(m.w_axis.truncate()), None, true))
            }
            "MAP_CENTER" => {
                let w = frame.world.map.width as f32 * frame.world.map.cell_size * 0.5;
                let h = frame.world.map.height as f32 * frame.world.map.cell_size * 0.5;
                Some((Mat4::from_translation(to_render(frame.world.ground(Vec2::new(w, h)))), None, true))
            }
            _ => {
                // SELF
                if let Some(p) = ctx.at {
                    return Some((Mat4::from_translation(p), None, true));
                }
                let a = ctx.actor?;
                frame.world.actor(a)?;
                let m = self.bone(frame, a, &fxc.location)?;
                Some((m, fxc.attached.then_some((a, loc)), false))
            }
        }
    }

    /// Run one FXC (template_fx.tgi semantics).
    fn run_fxc(&mut self, fxc: &Fxc, ctx: Ctx, frame: &Frame, spawn: &mut Spawn, list: ListKind, now_delay: bool) {
        if fxc.frequency <= 0 {
            return;
        }
        if fxc.frequency > 1 {
            let key = (ctx.actor.unwrap_or(u32::MAX), fxc as *const Fxc as usize);
            let n = self.frequency.entry(key).or_insert(0);
            *n += 1;
            if *n % fxc.frequency as u32 != 0 {
                return;
            }
        }
        if !self.filter_ok(fxc, frame, ctx.target) {
            return;
        }
        if fxc.delay > 0.0 && !now_delay {
            let src = self.src_of(fxc);
            self.delayed.push(Delayed { at: self.time + fxc.delay, fxc: fxc.clone(), src, ctx, list });
            return;
        }
        match fxc.kind.as_str() {
            "CREATE_VFX" => {
                if !fxc.terrain_group.is_empty() {
                    let Some((m, _, _)) = self.resolve(fxc, &ctx, frame) else { return };
                    let group = self.terrain_group(frame.world, m.w_axis.truncate());
                    if group.as_deref() != Some(fxc.terrain_group.as_str()) {
                        return;
                    }
                }
                self.create_vfx(fxc, ctx, frame, spawn, list);
            }
            "PLAY_SFX" => {
                if !fxc.terrain_group.is_empty() {
                    let Some((m, _, _)) = self.resolve(fxc, &ctx, frame) else { return };
                    if self.terrain_group(frame.world, m.w_axis.truncate()).as_deref() != Some(fxc.terrain_group.as_str()) {
                        return;
                    }
                }
                let owner = ctx.actor.and_then(|a| frame.world.actors.get(a as usize)).and_then(|a| a.kingdom).or(ctx.kingdom);
                let place = match fxc.at.as_str() {
                    "SELF" | "TARGET_THING" if ctx.at.is_none() => {
                        let who = if fxc.at == "TARGET_THING" { ctx.target } else { ctx.actor };
                        match who {
                            Some(a) => Place::Object(a as u64),
                            None => return,
                        }
                    }
                    _ => match self.resolve(fxc, &ctx, frame) {
                        Some((m, _, _)) => {
                            let p = m.w_axis.truncate();
                            Place::Location(Vec3::new(p.x, -p.z, p.y))
                        }
                        None => return,
                    },
                };
                spawn.sfx.play.push(Sfx { ids: fxc.ids.clone(), place, owner, voice: ctx.actor.map(|a| a as u64), looping: fxc.looping });
            }
            "STOP_VFX" => match self.stop_target.get(&self.src_of(fxc)).copied() {
                // 0x428C80: the CREATE_VFX's AT (+0x40) picks the thing: SELF the
                // actor, TARGET_THING the target, any other none. 0x454A70 ->
                // 0x42EA40 stops the first instance on that thing's view list
                // (+0x9C, newest first: 0x42E6E0) that this CREATE_VFX made; only
                // attached instances are on it (0x43CD00 -> 0x455310).
                Some((create, at)) => {
                    let thing = match at {
                        0 => ctx.actor,
                        1 => ctx.target,
                        _ => None,
                    };
                    if let Some(thing) = thing {
                        if let Some(entity) = stop_model(&mut self.models, &mut self.pending_spawns, thing, Some(create), &fxc.ids) {
                            spawn.commands.entity(entity).despawn();
                        }
                        let newest = self.effect_slots.candidates(Some(thing)).iter().copied().filter(|&i| {
                            let e = &self.effects[i];
                            e.src == create && e.attach.as_ref().is_some_and(|(a, _)| *a == thing)
                        }).max_by_key(|&i| self.effects[i].born);
                        let stopped = match newest {
                            Some(i) => {
                                let e = &mut self.effects[i];
                                e.player.stop();
                                if e.permanent && !e.critical {
                                    self.effect_slots.first_candidate = self.effect_slots.first_candidate.min(i);
                                }
                                e.permanent = false;
                                true
                            }
                            None => false,
                        };
                        let tints = self.tints.len();
                        self.tints.retain(|t| !(t.actor == thing && t.src == create));
                        for ex in self.extrusions.iter_mut().filter(|ex| ex.owner == Some(thing) && ex.ids == fxc.ids) {
                            ex.stopping = true;
                        }
                        if fx_stats_enabled() {
                            info!("fx: stop {} ({}) on actor {thing} at tick {}: instance {stopped}, tint {}", fxc.ids, fxc.state, frame.world.tick, tints != self.tints.len());
                        }
                    }
                }
                // compare: a StopVFX of another list (the WhenEnter / WhenLeave map is
                // the one ported) stops what the actor shows of that VFX.
                None => {
                    if let Some(thing) = ctx.actor
                        && let Some(entity) = stop_model(&mut self.models, &mut self.pending_spawns, thing, None, &fxc.ids)
                    {
                        spawn.commands.entity(entity).despawn();
                    }
                    self.effect_slots.stop(&mut self.effects, ctx.actor, false, |e| e.ids == fxc.ids && e.owner == ctx.actor);
                    self.tints.retain(|t| !(Some(t.actor) == ctx.actor && t.ids == fxc.ids));
                    for ex in self.extrusions.iter_mut().filter(|ex| ex.owner == ctx.actor && ex.ids == fxc.ids) {
                        ex.stopping = true;
                    }
                }
            },
            "STOP_SFX" => {
                spawn.sfx.stop.push((fxc.ids.clone(), ctx.actor.map(|a| Place::Object(a as u64))));
            }
            // The actor's object animation (recoil): battle_view plays it.
            "PLAY_OBJECT_ANIMATION" => {
                if let Some(a) = ctx.actor {
                    spawn.object_animations.0.insert(a, (fxc.ids.clone(), frame.world.time));
                    if fx_stats_enabled() {
                        let pos = frame.world.actor(a).map(|x| x.pos);
                        info!("fx: object animation {} on actor {a} at {pos:?}, battle time {:.2}", fxc.ids, frame.world.time);
                    }
                }
            }
            // EQUIPMENT, CREATE_RFX (radar blips), CHANGE_ASPECT: drawing /
            // UI-owned, not effects.
            _ => {}
        }
        for c in &fxc.chain_immediate {
            self.run_fxc(c, ctx, frame, spawn, list, false);
        }
    }

    /// The tints of this frame (`0x449920`): `(mul_rgb, lirp_rgba)`. Higher
    /// priority tints win; ties prefer the latest pushed.
    fn tint_colours(&mut self, now: f32) -> HashMap<ActorId, ([f32; 3], [f32; 4])> {
        let mut best: HashMap<ActorId, (i32, ([f32; 3], [f32; 4]))> = HashMap::new();
        for t in &mut self.tints {
            let pct = t.step(now);
            let c = t.color;
            let val = if t.lirp {
                ([1.0; 3], [c[0], c[1], c[2], pct])
            } else {
                ([1.0 + (c[0] - 1.0) * pct, 1.0 + (c[1] - 1.0) * pct, 1.0 + (c[2] - 1.0) * pct], [0.0; 4])
            };
            match best.get(&t.actor) {
                Some(&(prio, _)) if prio > t.priority => {}
                _ => {
                    best.insert(t.actor, (t.priority, val));
                }
            }
        }
        best.into_iter().map(|(a, (_, v))| (a, v)).collect()
    }

    fn create_vfx(&mut self, fxc: &Fxc, ctx: Ctx, frame: &Frame, spawn: &mut Spawn, list: ListKind) {
        if let (Some(def), Some(actor)) = (self.tables.vfx.get(&fxc.ids), ctx.actor)
            && let Some((enhance, fade, max, repeating)) = def.tint
        {
            let color = def.color;
            let lirp = def.lirp;
            let priority = def.priority;
            let enchant = self.running_enchant.clone();
            self.tints.retain(|t| !(t.actor == actor && t.ids == fxc.ids && t.enchant == enchant));
            let src = self.src_of(fxc);
            self.tints.push(ActorTint { actor, ids: fxc.ids.clone(), src, color, lirp, priority, enchant, enhance, fade, max, repeating, enhance_from: Some(self.time), fade_from: None });
            return;
        }
        let Some(def) = self.tables.vfx.get(&fxc.ids).cloned() else {
            if self.warned.insert(fxc.ids.clone()) {
                warn!("effects: VFX {} has no definition", fxc.ids);
            }
            return;
        };
        // Non-permanent nightonly effects can still skip during daytime; permanent ones
        // spawn and toggle dynamically with `crate::look::is_night()` so day<->night
        // campaign triggers turn building lights on/off live.
        if def.nightonly && !def.permanent && !crate::look::is_night() {
            return;
        }
        let Some((mut placement, attach, position_only)) = self.resolve(fxc, &ctx, frame) else { return };
        let pos = placement.w_axis.truncate();
        if !def.permanent && !def.critical && pos.distance(self.focus) > effect_reach(&self.view, self.focus) {
            return;
        }
        let translation = Vec3::from(fxc.translation);
        if translation != Vec3::ZERO {
            placement *= Mat4::from_translation(Vec3::new(translation.x, translation.z, -translation.y));
        }
        let owner = match &attach {
            Some((a, _)) => Some(*a),
            None => ctx.actor,
        };
        let duration = if fxc.duration > 0.0 { fxc.duration } else { def.duration };
        match def.category.as_str() {
            "VFXMODEL" => self.model_vfx(&def, fxc, placement, attach, position_only, owner, duration, ctx, frame, spawn, list),
            "VFXTRACER" => {
                let Some(to) = self.tracer_target(&ctx, frame) else { return };
                let from = pos;
                let d = to - from;
                let dist = d.length();
                if dist < 0.5 {
                    return;
                }
                // compare: the original draws the tracer as a line of its
                // colour; alpha 1, additive like the client's streaks.
                self.tracers.push(Tracer {
                    from,
                    dir: d / dist,
                    dist,
                    speed: def.speed.max(1.0),
                    length: def.length.max(0.1),
                    color: [def.color[0], def.color[1], def.color[2], 1.0],
                    t: 0.0,
                });
            }
            "VFXPROJECTEDTEXTURE" => {
                if def.texture.is_empty() {
                    return;
                }
                let layer = self.layer_index.get(&def.texture.to_ascii_lowercase()).copied();
                if layer.is_none() && !def.respect_lighting {
                    return;
                }
                // Random, else oriented with the actor (template_vfx.tgi). Native
                // projected-texture U/V aligns with (-x_axis, -z_axis) (matching
                // `update_arrow`'s `FRAC_PI_2 - facing`, putting building ground-plane
                // driveways and headlight beams on the actor's front).
                let angle = if def.random_orientation {
                    self.rng.next() * std::f32::consts::TAU
                } else {
                    let x = placement.x_axis;
                    (-x.z).atan2(-x.x)
                };
                let size = if def.texture_size > 0.0 { def.texture_size } else { 2.0 };
                let verts = frame.decal_verts(pos, size, angle);
                // compare: decals of the map's own buildings start faded in
                // (their decal_fade_time ran while the original loaded).
                let age = if self.first_frame && list == ListKind::Constructed { def.decal_fade[0] } else { 0.0 };
                self.decals_dirty = true;
                self.decals.push(Decal {
                    uploaded: None,
                    geometry: verts.into(),
                    center: pos,
                    size,
                    angle,
                    nightonly: def.nightonly,
                    mount: match attach {
                        Some((_, Some(bone))) if bone != "position" && !def.random_orientation => {
                            Some(DecalMount { bone, offset: to_render(translation), size, pose: placement })
                        }
                        _ => None,
                    },
                    layer: layer.unwrap_or(self.white),
                    texture: def.texture.clone(),
                    lit: def.respect_lighting,
                    order: decal_order(&def.decal_type),
                    color: def.color,
                    additive: def.additive,
                    age,
                    duration: if def.permanent { f32::INFINITY } else if duration > 0.0 { duration } else { 15.0 },
                    fade: def.decal_fade,
                    owner,
                    permanent: def.permanent,
                    list,
                    enchant: self.running_enchant.clone(),
                });
            }
            "VFXEXTRUSION" => {
                if let Some(ext) = def.extrusion.clone() {
                    self.extrusions.push(LiveExtrusion {
                        owner,
                        ids: fxc.ids.clone(),
                        def: ext,
                        started: self.time,
                        stopping: false,
                        nightonly: def.nightonly,
                        list,
                        enchant: self.running_enchant.clone(),
                        samples: std::collections::VecDeque::new(),
                    });
                }
            }
            _ => {}
        }
    }

    fn tracer_target(&mut self, ctx: &Ctx, frame: &Frame) -> Option<Vec3> {
        let t = ctx.target?;
        let m = self.bone(frame, t, "spine").or_else(|| actor_matrix(frame, t))?;
        let mut p = m.w_axis.truncate();
        if frame.world.actors.get(t as usize).is_some_and(|a| frame.world.data.def(a.def).target_flags & self.infantry_bit(frame) == 0) {
            p += Vec3::Y * 1.0;
        }
        Some(p)
    }

    fn infantry_bit(&mut self, frame: &Frame) -> u32 {
        *self.infantry_bit_cache.get_or_insert_with(|| {
            frame.world.data.target_types.iter().position(|n| n.eq_ignore_ascii_case("infantry")).map_or(0, |i| 1 << i)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn model_vfx(
        &mut self,
        def: &VfxDef,
        fxc: &Fxc,
        placement: Mat4,
        attach: Option<(ActorId, Option<String>)>,
        position_only: bool,
        owner: Option<ActorId>,
        duration: f32,
        ctx: Ctx,
        frame: &Frame,
        spawn: &mut Spawn,
        list: ListKind,
    ) {
        let key = def.model.strip_prefix("effects/").unwrap_or(&def.model).to_owned();
        let attached_actor = attach.as_ref().map(|(a, _)| *a);
        let pos = placement.w_axis.truncate();
        let rotation = if def.random_orientation {
            Quat::from_rotation_y(self.rng.next() * std::f32::consts::TAU)
        } else if position_only || (attach.is_some() && def.gyroscope) {
            Quat::IDENTITY
        } else {
            let (_, r, _) = placement.to_scale_rotation_translation();
            r
        };
        let place = Mat4::from_rotation_translation(rotation, pos);
        if let Some(fx) = self.nif.effects.get(&key) {
            if self.effects.len() >= MAX_EFFECTS {
                match self.effect_slots.first_evictable(|i| !self.effects[i].permanent && !self.effects[i].critical) {
                    Some(i) => {
                        self.effect_slots.swap_remove(i);
                        self.effects.swap_remove(i);
                    }
                    None => return,
                }
            }
            let trail = matches!(list, ListKind::Projectile(_)) && fxc.at == "SELF" && fxc.attached;
            let list = if matches!(list, ListKind::Projectile(_)) && !trail { ListKind::Other } else { list };
            let emit_until = if let ListKind::Projectile(path) = list {
                path.trail_life(self.time, duration)
            } else if duration > 0.0 {
                duration
            } else if def.permanent {
                f32::INFINITY
            } else {
                // The NIF's length, but no longer than it shows anything.
                fx.active_span().min(fx.quiet_after()).max(0.05)
            };
            let seed = self.next_seed();
            let mut player = Player::new(fx, place, 1.0, emit_until, seed, self.white);
            player.self_lit = def.nightonly && !def.respect_lighting;
            let lamp_mounts = if player.self_lit && list == ListKind::Created
                && matches!(key.as_str(), "headlight/headlight.nif" | "headlight/taillight.nif")
                && let Some(a) = attached_actor.and_then(|id| frame.world.actor(id))
                && let Some(actor_fx) = self.def_fx.get(a.def as usize).and_then(Option::as_deref)
            {
                actor_fx.created.iter().filter(|f| f.ids == fxc.ids && night_fixture(f, &self.tables).is_some())
                    .count().clamp(1, u8::MAX as usize) as u8
            } else {
                0
            };
            let src = self.src_of(fxc);
            let chain_src = if src == fxc as *const Fxc as usize { fxc.chain.as_ptr() as usize } else { 0 };
            self.born += 1;
            let born = self.born;
            self.effect_slots.push(owner, attached_actor);
            self.effects.push(LiveFx {
                player,
                lamp_mounts,
                started_at: owner.and_then(|id| frame.world.actor(id)).and_then(|actor| {
                    let starts_now = matches!(fxc.state.as_str(), "structure_unpacking" | "structure_packing")
                        || (list == ListKind::Moving && actor.activity == Activity::Moving);
                    starts_now.then_some(actor.activity_since)
                }),
                attach,
                gyroscope: def.gyroscope || def.random_orientation,
                owner,
                list,
                ids: fxc.ids.clone(),
                enchant: self.running_enchant.clone(),
                nightonly: def.nightonly,
                permanent: def.permanent && duration <= 0.0 && !trail,
                critical: def.critical,
                chain: fxc.chain.clone(),
                chain_src,
                ctx,
                src,
                born,
            });
            if !animated_model(&key) {
                return;
            }
        }
        // Model effects (waving flags, flying death debris, parachutes, construction):
        // the original model played from its own keyframe and skin animation (anim.rs).
        if animated_model(&key) {
            let team = owner.and_then(|o| frame.world.actors.get(o as usize)).map_or(crate::scene::NEUTRAL_TEAM, |a| team_of(frame.world, a));
            let auto_end_nonloop = key.contains("deconstruction") || key.starts_with("parachute/");
            let life = if def.permanent && !auto_end_nonloop { None } else { Some(duration) };
            let enchant = self.running_enchant.clone();
            let source = attached_actor.map(|actor| {
                self.born += 1;
                ModelSource { actor, src: self.src_of(fxc), born: self.born, ids: fxc.ids.clone(), hitch: cargo_hitch(fxc, def) }
            });
            if let Some((entity, anim)) = self.spawn_model(&def.model, team, Transform::from_matrix(place), spawn, Some(PendingUse::Model { owner, source: source.clone(), life, list, nightonly: def.nightonly, enchant: enchant.clone(), auto_end_nonloop }), true) {
                let length = anim.as_ref().map_or(0.0, |a| a.assets.duration);
                let eff_life = if auto_end_nonloop && anim.as_ref().is_some_and(|a| !a.assets.looping && a.assets.duration > 0.0) {
                    Some(length)
                } else {
                    model_life(life, length)
                };
                self.models.push(ModelFx { entity, source, owner, life: eff_life, list, enchant, nightonly: def.nightonly, visible: true, anim });
            }
        } else if !self.nif.effects.contains_key(&key) && self.warned.insert(key.clone()) {
            warn!("effects: VFX {} model {} is not in the effect NIF table", fxc.ids, def.model);
        }
    }

    /// Start decoding an original model (and its textures) on a loader
    /// thread, so a death or a first shot never stalls a frame. `animated`
    /// also bakes the NIF's keyframe/skin animation (anim.rs).
    fn request_model(&mut self, path: &str, team: [u8; 3], animated: bool) {
        let key = (model_key(path, animated), team);
        if self.parts.contains_key(&key) {
            return;
        }
        let Some(store) = self.store.clone() else {
            self.parts.insert(key, Slot::Ready(None));
            return;
        };
        let slot = Arc::new(Mutex::new(None));
        let out = slot.clone();
        let path = path.to_owned();
        let data_root = self.data_root.clone();
        // The effect player already draws its blended geometry as sprites.
        let sprites = animated && self.in_nif_table(&path);
        // On the worker pool: a battle's first frame requests a hundred
        // models, and starting a thread each costs the frame.
        rayon::spawn(move || {
            let decoded = (|| -> Option<Decoded> {
                let model = store.load_model(&path).ok()?.prepare_serial().ok()?;
                let meshes: Vec<&aa_assets::PreparedMesh> = model.meshes.iter().filter(|m| !m.indices.is_empty()).collect();
                let baked = animated
                    .then(|| {
                        let bytes = std::fs::read(bones::find_file(&data_root, &path)?).ok()?;
                        let file = aa_formats::nif::load(&bytes).ok()?;
                        let converted: Vec<(String, usize)> = meshes.iter().map(|m| (m.name.clone(), m.vertices.len())).collect();
                        anim::bake(&file, &converted, sprites)
                    })
                    .flatten();
                let mut parts = Vec::new();
                for (i, mesh) in meshes.iter().enumerate() {
                    if baked.as_ref().and_then(|b| b.parts.get(i)).is_some_and(|p| p.skip) {
                        continue;
                    }
                    let texture = mesh.material.texture.as_ref().and_then(|t| crate::textures::load(&store, t, crate::scene::kind(&mesh.material, team)).ok());
                    let frames = match baked.as_ref().and_then(|b| b.parts.get(i)).and_then(|p| p.frames.as_ref()) {
                        Some(frames) => frames
                            .iter()
                            .map(|(pos, nrm)| {
                                let mut m = crate::scene::model_mesh(mesh);
                                m.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos.clone());
                                m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nrm.clone());
                                m
                            })
                            .collect(),
                        None => vec![crate::scene::model_mesh(mesh)],
                    };
                    parts.push((frames, mesh.material.clone(), texture));
                }
                Some((parts, baked.as_ref().map_or(1, |b| b.frames), baked.as_ref().is_some_and(|b| b.looping), baked.as_ref().map_or(0.0, |b| b.duration)))
            })();
            *out.lock().unwrap() = Some(decoded);
        });
        self.parts.insert(key, Slot::Loading(slot));
    }

    /// The model's Bevy assets: None while loading, Some(None) if it failed.
    fn model_parts(&mut self, key: &(String, [u8; 3]), spawn: &mut Spawn) -> Option<Option<Parts>> {
        let decoded = match self.parts.get(key)? {
            Slot::Ready(p) => return Some(p.clone()),
            Slot::Loading(slot) => slot.lock().unwrap().take()?,
        };
        let parts = decoded.map(|(list, frames, looping, duration)| {
            Arc::new(ModelAssets {
                parts: list
                    .into_iter()
                    .map(|(meshes, material, image)| {
                        let texture = image.map(|i| spawn.images.add(i));
                        FxPartFrames::new(meshes, spawn.materials.add(crate::look::model_material(&material, texture)))
                    })
                    .collect(),
                frames,
                looping,
                duration,
            })
        });
        // (A special-operation set piece without solid meshes has no model.)
        let plain = key.0.strip_prefix("anim:").unwrap_or(&key.0).to_owned();
        if parts.is_none() && !self.in_nif_table(&plain) && self.warned.insert(key.0.clone()) {
            warn!("effects: model {} did not load", key.0);
        }
        self.parts.insert(key.clone(), Slot::Ready(parts.clone()));
        Some(parts)
    }

    fn instantiate(parts: &Parts, transform: Transform, spawn: &mut Spawn) -> (Entity, Vec<Entity>) {
        let parent = spawn.commands.spawn((transform, Visibility::default())).id();
        let mut children = Vec::new();
        for part in parts.parts.iter() {
            let Some(mesh) = part.frame(0, spawn.meshes) else { continue };
            children.push(spawn.commands.spawn((Mesh3d(mesh), MeshMaterial3d(part.material.clone()), ChildOf(parent))).id());
        }
        (parent, children)
    }

    /// The animation of an instantiated model (None for a still one).
    /// The selected units' waypoint markers (0x627D90 / 0x626F50 / 0x6252A0):
    /// one permanent model VFX per slot, recreated when its VFX changes,
    /// moved to the slot's point every frame (vtable +0x68), removed past
    /// the last slot.
    fn update_waypoints(&mut self, spawn: &mut Spawn, transforms: &mut Query<(&mut Transform, Option<&mut Mesh3d>), Without<ActorView>>) {
        let marks = std::mem::take(&mut self.waypoint_marks);
        while self.waypoint_slots.len() > marks.len() {
            let slot = self.waypoint_slots.pop().unwrap_or_default();
            self.drop_waypoint(slot.entity, spawn);
        }
        for (i, (ids, at)) in marks.iter().enumerate() {
            if self.waypoint_slots.len() <= i {
                self.waypoint_slots.push(WaypointSlot::default());
            }
            let team_changed = self.waypoint_slots[i].key.as_ref().is_some_and(|(_, team)| *team != self.waypoint_team);
            if self.waypoint_slots[i].ids != *ids || team_changed {
                let old = self.waypoint_slots[i].entity.take();
                self.drop_waypoint(old, spawn);
                let team = self.waypoint_team;
                let model = self.tables.vfx.get(ids).filter(|d| d.category == "VFXMODEL").map(|d| d.model.clone());
                let key = model.as_ref().map(|m| (model_key(m, true), team));
                if let Some(m) = &model {
                    self.request_model(m, team, true);
                }
                self.waypoint_slots[i] = WaypointSlot { ids: ids.clone(), entity: None, key };
            }
            match self.waypoint_slots[i].entity {
                Some(e) => {
                    if let Ok((mut t, _)) = transforms.get_mut(e)
                        && t.translation != *at
                    {
                        t.translation = *at;
                    }
                }
                None => {
                    let Some(key) = self.waypoint_slots[i].key.clone() else { continue };
                    if let Some(Some(parts)) = self.model_parts(&key, spawn) {
                        let (entity, children) = Self::instantiate(&parts, Transform::from_translation(*at), spawn);
                        // Waypoint VFX models (0x6252A0 -> 0x43CCA0) never cast shadows onto terrain.
                        for &c in &children {
                            spawn.commands.entity(c).insert(NotShadowCaster);
                        }
                        let anim = self.anim_of(&parts, children);
                        self.models.push(ModelFx { entity, source: None, owner: None, life: None, list: ListKind::Other, enchant: None, nightonly: false, visible: true, anim });
                        self.waypoint_slots[i].entity = Some(entity);
                    }
                }
            }
        }
    }

    fn drop_waypoint(&mut self, entity: Option<Entity>, spawn: &mut Spawn) {
        let Some(e) = entity else { return };
        self.models.retain(|m| m.entity != e);
        spawn.commands.entity(e).despawn();
    }

    fn anim_of(&self, parts: &Parts, children: Vec<Entity>) -> Option<AnimInstance> {
        self.anim_from(parts, children, self.time)
    }

    fn anim_from(&self, parts: &Parts, children: Vec<Entity>, start: f32) -> Option<AnimInstance> {
        (parts.frames > 1).then(|| AnimInstance { assets: parts.clone(), parts: children, start, shown: usize::MAX })
    }

    /// The model is in the effect NIF table (its sprites and particles).
    fn in_nif_table(&self, path: &str) -> bool {
        let p = path.to_ascii_lowercase();
        self.nif.effects.contains_key(p.strip_prefix("effects/").unwrap_or(&p))
    }

    /// An original model as entities now when it is decoded, else once its
    /// loader finishes (`use_` says what it becomes).
    fn spawn_model(&mut self, path: &str, team: [u8; 3], transform: Transform, spawn: &mut Spawn, use_: Option<PendingUse>, animated: bool) -> Option<(Entity, Option<AnimInstance>)> {
        let key = (model_key(path, animated), team);
        self.request_model(path, team, animated);
        match self.model_parts(&key, spawn) {
            Some(Some(parts)) => {
                let (e, children) = Self::instantiate(&parts, transform, spawn);
                Some((e, self.anim_of(&parts, children)))
            }
            Some(None) => None,
            None => {
                if let Some(use_) = use_ {
                    self.pending_spawns.push(PendingSpawn { key, transform, use_, since: self.time });
                }
                None
            }
        }
    }

    /// Models whose loaders finished: wrecks replace their actor, model VFX
    /// appear.
    fn flush_pending(&mut self, frame: &Frame, spawn: &mut Spawn) {
        if self.pending_spawns.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending_spawns);
        for p in pending {
            match self.model_parts(&p.key, spawn) {
                None => self.pending_spawns.push(p),
                Some(None) => {}
                Some(Some(parts)) => match p.use_ {
                    PendingUse::Model { owner, source, life, list, nightonly, enchant, auto_end_nonloop } => {
                        if owner.is_some_and(|o| frame.world.actor(o).is_none()) {
                            continue;
                        }
                        // A temporary model keeps its own clock: one that
                        // loaded late starts part way through (or not at all).
                        let base_life = if auto_end_nonloop && !parts.looping && parts.duration > 0.0 {
                            Some(parts.duration)
                        } else {
                            model_life(life, parts.duration)
                        };
                        let left = base_life.map(|l| l - (self.time - p.since));
                        if left.is_some_and(|l| l <= 0.0) {
                            continue;
                        }
                        // The transport may have sailed since the model was requested.
                        let mut transform = p.transform;
                        if let Some(s) = &source && let Some(offset) = s.hitch
                            && let Some(hitch) = self.bone(frame, s.actor, "hitch")
                        {
                            transform = Transform::from_matrix(cargo_pose(hitch, offset));
                        }
                        let (entity, children) = Self::instantiate(&parts, transform, spawn);
                        let anim = self.anim_from(&parts, children, p.since);
                        self.models.push(ModelFx { entity, source, owner, life: left, list, enchant, nightonly, visible: true, anim });
                    }
                    PendingUse::Wreck(actor) => {
                        if frame.world.actor(actor).is_none() || self.wrecks.contains_key(&actor) {
                            continue;
                        }
                        let (entity, _) = Self::instantiate(&parts, p.transform, spawn);
                        self.wrecks.insert(actor, entity);
                    }
                },
            }
        }
    }

    /// Decode early what an actor may show later: its wreck, its
    /// projectiles, its debris and flag models.
    fn prefetch(&mut self, fx: &data::ActorFx, team: [u8; 3], constructing: bool) {
        if let Some(m) = fx.death_model.clone() {
            self.request_model(&m, team, false);
        }
        let tables = self.tables.clone();
        for w in &fx.weapons {
            if let Some(prefix) = w.projectile.as_ref().and_then(|p| tables.actors.get(p)).and_then(|p| p.resource_prefix.clone()) {
                self.request_model(&format!("{prefix}.nif"), crate::scene::NEUTRAL_TEAM, false);
            }
        }
        // WhenEnter has already requested live models. Only active sites
        // need the scaffold removal animation decoded ahead of completion.
        let completion = fx.leave.iter().filter(|f| constructing && f.state == "construction");
        for f in fx.health.iter().chain(&fx.destroyed).chain(&fx.constructed).chain(&fx.created).chain(completion) {
            if f.kind != "CREATE_VFX" {
                continue;
            }
            if let Some(def) = tables.vfx.get(&f.ids)
                && def.category == "VFXMODEL"
                && !def.nightonly
            {
                let key = def.model.strip_prefix("effects/").unwrap_or(&def.model);
                if animated_model(key) {
                    self.request_model(&def.model, team, true);
                }
            }
        }
    }

    /// Decode early the set pieces of every kingdom's general (bombers,
    /// rockets...) and their air transports.
    fn prefetch_ops(&mut self, frame: &Frame) {
        let tables = self.tables.clone();
        for k in &frame.world.kingdoms {
            let Some(general) = aa_play::special_ops::general(frame.world, k.id) else { continue };
            for op in &general.abilities {
                if let Some(fx) = tables.special_ops.get(&op.id.to_ascii_lowercase()) {
                    for f in fx.start.iter().chain(&fx.do_) {
                        if f.kind == "CREATE_VFX"
                            && let Some(def) = tables.vfx.get(&f.ids)
                            && def.category == "VFXMODEL"
                            && animated_model(def.model.strip_prefix("effects/").unwrap_or(&def.model))
                        {
                            self.request_model(&def.model, crate::scene::NEUTRAL_TEAM, true);
                        }
                    }
                }
                for t in op.effects.iter().filter_map(|e| e.summon.as_ref()).filter_map(|s| s.transport.as_ref()) {
                    if let Some(prefix) = tables.actors.get(&t.to_ascii_lowercase()).and_then(|a| a.resource_prefix.clone()) {
                        let team = if k.independent { crate::scene::NEUTRAL_TEAM } else { k.color };
                        self.request_model(&format!("{prefix}.nif"), team, true);
                    }
                }
            }
        }
    }

    /// A general's faction ability was used (Event::SpecialOperation,
    /// `4C9550` phase 0): its AbilityDefinition's FX lists run with the
    /// kingdom as the source, so source and target ground are both the
    /// (map-clamped) target point; transported summons get their plane.
    fn special_op(&mut self, kingdom: u32, ability: &str, at: Vec2, target: Option<ActorId>, frame: &Frame, spawn: &mut Spawn) {
        let tables = self.tables.clone();
        let ground = Vec3::new(at.x, at.y, frame.world.map.height_at(at));
        let ctx = Ctx {
            actor: None,
            target: target.filter(|t| frame.world.actor(*t).is_some()),
            at: None,
            target_ground: Some(ground),
            shooter_ground: Some(ground),
            kingdom: Some(kingdom),
            hit: None,
        };
        if let Some(fx) = tables.special_ops.get(&ability.to_ascii_lowercase()) {
            self.run_list(&fx.start, ctx, frame, spawn, ListKind::Other);
            self.run_list(&fx.do_, ctx, frame, spawn, ListKind::Other);
        } else if self.warned.insert(format!("op:{ability}")) {
            warn!("effects: special operation {ability} has no FX lists");
        }
        let Some(general) = aa_play::special_ops::general(frame.world, kingdom) else { return };
        let Some(op) = general.abilities.iter().find(|o| o.id.eq_ignore_ascii_case(ability)) else { return };
        let transports: Vec<String> = op.effects.iter().filter_map(|e| e.summon.as_ref()).filter_map(|s| s.transport.clone()).collect();
        for t in transports {
            self.transport(kingdom, &t, at, frame, spawn);
        }
    }

    /// `4CB110`: the transport starts at the farther map edge (x or y, the
    /// longer way), heads straight along that axis and is over the point
    /// when the sim drops the summon (special_ops::summon: distance / its
    /// speed_max); it flies on and leaves over the other edge (compare).
    fn transport(&mut self, kingdom: u32, id: &str, point: Vec2, frame: &Frame, spawn: &mut Spawn) {
        let world = frame.world;
        let Some(def) = world.data.find(id) else { return };
        let speed = world.data.def(def).speed_max;
        let m = &world.map;
        if speed <= 0.0 || m.width == 0 || m.height == 0 {
            return;
        }
        let size = Vec2::new(m.width as f32 * m.cell_size, m.height as f32 * m.cell_size);
        let along_x = point.x.max(size.x - point.x);
        let along_y = point.y.max(size.y - point.y);
        let (from, dir, span) = if along_x <= along_y {
            if size.y - point.y >= point.y { (Vec2::new(point.x, size.y), Vec2::NEG_Y, size.y) } else { (Vec2::new(point.x, 0.0), Vec2::Y, size.y) }
        } else if size.x - point.x >= point.x {
            (Vec2::new(size.x, point.y), Vec2::NEG_X, size.x)
        } else {
            (Vec2::new(0.0, point.y), Vec2::X, size.x)
        };
        let tables = self.tables.clone();
        let fx = tables.actors.get(&id.to_ascii_lowercase());
        // compare: AircraftComponent operational_height above the drop point.
        let height = m.height_at(point) + fx.and_then(|f| f.operational_height).unwrap_or(17.0);
        let team = world.kingdoms.get(kingdom as usize).filter(|k| !k.independent).map_or(crate::scene::NEUTRAL_TEAM, |k| k.color);
        let Some(prefix) = fx.and_then(|f| f.resource_prefix.clone()) else { return };
        let path = format!("{prefix}.nif");
        self.request_model(&path, team, true);
        self.next_object += 1;
        let object = crate::audio::effect_object(self.next_object);
        let plane = Plane {
            key: (model_key(&path, true), team),
            from: to_render(Vec3::new(from.x, from.y, height)),
            dir: Vec3::new(dir.x, 0.0, -dir.y),
            speed,
            start: self.time,
            arrive: self.time + from.distance(point) / speed,
            end: self.time + span / speed,
            entity: None,
            object,
            shots: 0,
            follow: None,
        };
        info!("effects: {id} flies from {from:?} over {point:?} in {:.1} s", from.distance(point) / speed);
        spawn.sfx.objects.insert(object, Vec3::new(from.x, from.y, height));
        // Its View WhenCreated sounds (the "bomber deployed" call).
        if let Some(fx) = fx {
            for f in fx.created.iter().filter(|f| f.kind == "PLAY_SFX" && f.frequency > 0) {
                spawn.sfx.play.push(Sfx { ids: f.ids.clone(), place: Place::Object(object), owner: Some(kingdom), voice: Some(object), looping: f.looping });
            }
        }
        self.planes.push(plane);
    }

    /// A trigger's transported creation (543BA0): the transport from its spawn
    /// point to the unload point in the time the sim takes, gone on arrival
    /// (labelled rendition: aa-play has no transport actor, whose Mind the original
    /// sends on with the unload command 4D9B60).
    fn trigger_transport(&mut self, t: crate::ui::order_marks::TransportRun, frame: &Frame, spawn: &mut Spawn) {
        let world = frame.world;
        let (from, to) = (Vec2::new(t.from[0], t.from[1]), Vec2::new(t.to[0], t.to[1]));
        let span = from.distance(to);
        // a team command flare (572E50): its View's model (`%sActor.nif` / `%sLocation.nif`
        // of the resource prefix) where it stands, for its time; no time: until the end
        if span <= 0.0 && t.ids.to_ascii_lowercase().ends_with("_flare") {
            let team = world.kingdoms.get(t.kingdom as usize).filter(|k| !k.independent).map_or(crate::scene::NEUTRAL_TEAM, |k| k.color);
            let tables = self.tables.clone();
            let Some(prefix) = tables.actors.get(&t.ids.to_ascii_lowercase()).and_then(|f| f.resource_prefix.clone()) else { return };
            let path = format!("{prefix}{}.nif", if t.ids.to_ascii_lowercase().contains("_actor_") { "Actor" } else { "Location" });
            self.request_model(&path, team, true);
            self.next_object += 1;
            let at = to_render(Vec3::new(from.x, from.y, t.from[2]));
            let end = if t.seconds > 0.0 { self.time + t.seconds } else { f32::MAX };
            let follow = t.follow.map(|u| (u, t.offset));
            self.planes.push(Plane { key: (model_key(&path, true), team), from: at, dir: Vec3::Z, speed: 0.0, start: self.time, arrive: end, end, entity: None, object: crate::audio::effect_object(self.next_object), shots: 0, follow });
            return;
        }
        if t.seconds <= 0.0 || span <= 0.0 {
            return;
        }
        let tables = self.tables.clone();
        let fx = tables.actors.get(&t.ids.to_ascii_lowercase());
        let team = world.kingdoms.get(t.kingdom as usize).filter(|k| !k.independent).map_or(crate::scene::NEUTRAL_TEAM, |k| k.color);
        let Some(prefix) = fx.and_then(|f| f.resource_prefix.clone()) else {
            if self.warned.insert(format!("transport:{}", t.ids)) {
                warn!("effects: transport {} has no model", t.ids);
            }
            return;
        };
        let path = format!("{prefix}.nif");
        self.request_model(&path, team, true);
        self.next_object += 1;
        let object = crate::audio::effect_object(self.next_object);
        let dir = (to - from) / span;
        let cruise_z = if t.from[2] <= 0.1 {
            fx.and_then(|f| f.operational_height).unwrap_or(t.from[2])
        } else {
            t.from[2]
        };
        let plane = Plane {
            key: (model_key(&path, true), team),
            from: to_render(Vec3::new(from.x, from.y, cruise_z)),
            dir: Vec3::new(dir.x, 0.0, -dir.y),
            speed: span / t.seconds,
            start: self.time,
            arrive: self.time + t.seconds,
            end: self.time + t.seconds,
            entity: None,
            object,
            shots: 0,
            follow: None,
        };
        spawn.sfx.objects.insert(object, Vec3::new(from.x, from.y, cruise_z));
        self.planes.push(plane);
    }

    /// Fly the transports and update unit-attached scripted team flares.
    fn step_planes(&mut self, frame: &Frame, spawn: &mut Spawn, transforms: &mut Query<(&mut Transform, Option<&mut Mesh3d>), Without<ActorView>>) {
        let now = self.time;
        let mut i = 0;
        while i < self.planes.len() {
            let mut expired = now >= self.planes[i].end;
            let mut follow_pos = None;
            if !expired && let Some((unit, offset)) = self.planes[i].follow {
                match unit {
                    aa_play::Unit::Actor(a) => match frame.world.actor(a).filter(|x| x.alive && !x.removed) {
                        Some(x) => {
                            let p = x.pos + Vec3::from_array(offset);
                            follow_pos = Some(to_render(p));
                        }
                        None => expired = true,
                    },
                    aa_play::Unit::Org(o) => match frame.world.orgs.get(o as usize).filter(|x| x.alive) {
                        Some(org) => {
                            let alive_pos = org.members.iter().filter_map(|&m| frame.world.actor(m).filter(|a| a.alive && !a.removed).map(|a| a.pos)).next();
                            match alive_pos {
                                Some(p) => follow_pos = Some(to_render(p + Vec3::from_array(offset))),
                                None => expired = true,
                            }
                        }
                        None => expired = true,
                    },
                }
            }
            if expired {
                let p = self.planes.swap_remove(i);
                spawn.sfx.objects.remove(&p.object);
                if let Some(e) = p.entity {
                    self.models.retain(|m| m.entity != e);
                    spawn.commands.entity(e).despawn();
                }
                continue;
            }
            let (pos, rotation) = if let Some(fp) = follow_pos {
                (fp, Quat::IDENTITY)
            } else {
                let p = &self.planes[i];
                let pos = p.from + p.dir * p.speed * (now - p.start);
                // Models face native -Y (render +Z), like the units.
                (pos, Quat::from_rotation_arc(Vec3::Z, p.dir))
            };
            if self.planes[i].entity.is_none() {
                let key = self.planes[i].key.clone();
                if let Some(Some(parts)) = self.model_parts(&key, spawn) {
                    let (entity, children) = Self::instantiate(&parts, Transform::from_translation(pos).with_rotation(rotation), spawn);
                    let anim = self.anim_from(&parts, children, self.planes[i].start);
                    self.models.push(ModelFx { entity, source: None, owner: None, life: None, list: ListKind::Other, enchant: None, nightonly: false, visible: true, anim });
                    self.planes[i].entity = Some(entity);
                }
            } else if let Some(e) = self.planes[i].entity
                && let Ok((mut t, _)) = transforms.get_mut(e)
            {
                if t.translation != pos {
                    t.translation = pos;
                }
                if t.rotation != rotation {
                    t.rotation = rotation;
                }
            }
            spawn.sfx.objects.insert(self.planes[i].object, Vec3::new(pos.x, -pos.z, pos.y));
            // Measurement only (AA_BEVY_FX_PLANE_SHOTS=<file prefix>):
            // screenshots 3 s and 1 s before the plane is over the drop
            // point, at it and 2 s after.
            if let Some(prefix) = fx_plane_shots_prefix() {
                const AT: [f32; 4] = [-3.0, -1.0, 0.0, 2.0];
                let p = &mut self.planes[i];
                if p.shots < AT.len() && now >= p.arrive + AT[p.shots] {
                    let path = format!("{prefix}_{}_{:+.1}.png", p.shots, now - p.arrive);
                    info!("plane shots: {path}");
                    spawn.commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(path));
                    p.shots += 1;
                }
            }
            i += 1;
        }
    }

    /// The targeting state's target_location_vfx (GameUIStates `621B20`):
    /// while a general's area ability is armed, its decal lies under the
    /// cursor, 2 x area wide.
    fn update_cursor(&mut self, frame: &Frame) {
        if self.cursor_request == self.cursor_shown {
            return;
        }
        self.cursor_shown = self.cursor_request.clone();
        let before = self.decals.len();
        self.decals.retain(|d| d.list != ListKind::Cursor);
        if before != self.decals.len() {
            self.decals_dirty = true;
        }
        let Some((ids, size, point)) = self.cursor_shown.clone() else { return };
        let Some(def) = self.tables.vfx.get(&ids).cloned() else { return };
        if def.category != "VFXPROJECTEDTEXTURE" || def.texture.is_empty() {
            return;
        }
        let Some(layer) = self.layer_index.get(&def.texture.to_ascii_lowercase()).copied() else { return };
        let center = to_render(point);
        let verts = frame.decal_verts(center, size, 0.0);
        self.decals.push(Decal {
            uploaded: None,
            geometry: verts.into(),
            center,
            size,
            angle: 0.0,
            nightonly: def.nightonly,
            mount: None,
            layer,
            texture: def.texture.clone(),
            lit: false,
            order: decal_order(&def.decal_type),
            color: def.color,
            additive: def.additive,
            age: def.decal_fade[0],
            duration: f32::INFINITY,
            fade: def.decal_fade,
            owner: None,
            permanent: true,
            list: ListKind::Cursor,
            enchant: None,
        });
        self.decals_dirty = true;
    }

    /// AVar VFXSelectFacing `facing_arrow_vfx` (a projected UI decal,
    /// FacingArrow.tga, texture_size 2) at the placement's press point, its
    /// arrow turned to the facing (0x688990).
    fn update_arrow(&mut self, frame: &Frame) {
        if self.arrow_request == self.arrow_shown {
            return;
        }
        self.arrow_shown = self.arrow_request;
        let before = self.decals.len();
        self.decals.retain(|d| d.list != ListKind::Arrow);
        if before != self.decals.len() {
            self.decals_dirty = true;
        }
        let Some((point, facing)) = self.arrow_shown else { return };
        let Some(def) = self.tables.vfx.get("facing_arrow_vfx").cloned() else { return };
        let Some(layer) = self.layer_index.get(&def.texture.to_ascii_lowercase()).copied() else { return };
        let size = if def.texture_size > 0.0 { def.texture_size } else { 2.0 };
        let center = to_render(point);
        let angle = std::f32::consts::FRAC_PI_2 - facing;
        let verts = frame.decal_verts(center, size, angle);
        self.decals.push(Decal {
            uploaded: None,
            geometry: verts.into(),
            center,
            size,
            angle,
            nightonly: def.nightonly,
            mount: None,
            layer,
            texture: def.texture.clone(),
            lit: false,
            order: decal_order(&def.decal_type),
            color: def.color,
            additive: def.additive,
            age: def.decal_fade[0],
            duration: f32::INFINITY,
            fade: def.decal_fade,
            owner: None,
            permanent: true,
            list: ListKind::Arrow,
            enchant: None,
        });
        self.decals_dirty = true;
    }

    fn run_list(&mut self, list: &[Fxc], ctx: Ctx, frame: &Frame, spawn: &mut Spawn, kind: ListKind) {
        for f in list {
            self.run_fxc(f, ctx, frame, spawn, kind, false);
        }
    }

    /// An ability used at an actor (Event::Fired, `target` Some) or at a
    /// ground point (Event::FiredAt, a bombard: 0x5340C0 with the point).
    /// With a point there is no target thing (0x429950): TARGET_GROUND is
    /// the point on the ground, TARGET_THING and TARGET_HIT_POSITION
    /// commands show nothing ("source/target object dead", the -100
    /// sentinel), and the per-target list does not run here (it belongs to
    /// the actors the landing hits, which the sim does not report).
    fn fired(&mut self, shooter: ActorId, target: Option<ActorId>, point: Option<Vec2>, weapon: usize, frame: &Frame, spawn: &mut Spawn) {
        let tables = self.tables.clone();
        let Some(a) = frame.world.actors.get(shooter as usize) else { return };
        let def = frame.world.data.def(a.def);
        let Some(all) = self.fx_of(frame.world, a.def) else { return };
        let Some(fx) = all.weapons.get(weapon) else { return };
        let t = target.and_then(|t| frame.world.actors.get(t as usize));
        // The native ground point the ability is used at.
        let ground = match (t, point) {
            (Some(t), _) => t.pos,
            (None, Some(p)) => Vec3::new(p.x, p.y, frame.world.map.height_at(p)),
            (None, None) => return,
        };
        let at_point = target.is_none();
        if at_point && fx_stats_enabled() {
            info!("fx: actor {shooter} weapon {weapon} fired at {:?} (projectile {:?}, spawn bone {:?})", ground, fx.projectile, fx.spawn_bone);
        }
        let ctx = Ctx {
            actor: Some(shooter),
            target,
            at: None,
            target_ground: Some(ground),
            shooter_ground: Some(a.pos),
            kingdom: None,
            hit: None,
        };
        self.run_list(&fx.start, ctx, frame, spawn, ListKind::Other);
        self.run_list(&fx.do_, ctx, frame, spawn, ListKind::Other);
        if !at_point {
            self.run_list(&fx.per_target, ctx, frame, spawn, ListKind::Other);
        }
        // The projectile in flight (the sim lands it after distance / speed).
        let w = def.weapons.get(weapon);
        if let (Some(p), Some(w)) = (fx.projectile.as_ref(), w)
            && w.projectile_speed > 0.0
        {
            let flight = (ground.truncate() - a.pos.truncate()).length() / w.projectile_speed;
            // KKC_Ability::CreateProjectile 0x4C8CB0: the ability's
            // spawn_bone_ids (the mortar's cannon_ae_01); without one, the
            // first weapon bone the model has.
            let muzzle = fx
                .spawn_bone
                .as_deref()
                .into_iter()
                .chain(["cannon_ae_01", "gun_ae_01"])
                .find_map(|b| {
                    let m = self.bone(frame, shooter, b)?;
                    let base = actor_matrix(frame, shooter)?;
                    (m.w_axis != base.w_axis).then(|| m.w_axis.truncate())
                })
                .unwrap_or_else(|| to_render(a.pos) + Vec3::Y * 1.2);
            // An actor: its drawn centre, half a metre up (compare: the
            // original aims at the target's height x ProjectileTargetHeight
            // Ratio, 0x4EEEE0); a ground point: the ground there.
            let lift = if at_point { 0.0 } else { 0.5 };
            let mut to = match target.and_then(|t| actor_matrix(frame, t)) {
                Some(m) => m.w_axis.truncate(),
                None => to_render(ground),
            } + Vec3::Y * lift;
            let pfx = tables.actors.get(p);
            // ProjectileComponent projectile_spread: the view's projectile
            // lands within that radius of the sim's hit point (the damage is
            // the sim's).
            let mut scattered = false;
            if let Some(spread) = pfx.map(|f| f.projectile_spread).filter(|s| *s > 0.0) {
                scattered = true;
                let r = spread * self.rng.next().sqrt();
                let a = std::f32::consts::TAU * self.rng.next();
                to += Vec3::new(r * a.cos(), 0.0, r * a.sin());
                to.y = frame.world.map.height_at(Vec2::new(to.x, -to.z)) + lift;
            }
            let model = pfx.and_then(|f| f.resource_prefix.clone()).map(|r| format!("{r}.nif"));
            let entity = model.and_then(|m| self.spawn_model(&m, crate::scene::NEUTRAL_TEAM, Transform::from_translation(muzzle), spawn, None, false)).map(|(e, _)| e);
            let path = FlightPath { from: muzzle, to, start: self.time, end: self.time + flight.max(0.05) };
            if let Some(pfx) = pfx {
                let pctx = Ctx { actor: None, target, at: Some(muzzle), target_ground: Some(ground), shooter_ground: Some(a.pos), kingdom: None, hit: None };
                if fx_stats_enabled() && !pfx.created.is_empty() {
                    info!("fx trail: tick {} {p} shooter {shooter} from {muzzle:?} to {to:?} lifetime {:.3}", frame.world.tick, path.end - path.start);
                }
                self.run_list(&pfx.created, pctx, frame, spawn, ListKind::Projectile(path));
            }
            self.flights.push(Flight { projectile: p.clone(), path, target, shooter, entity, scattered });
        }
    }

    fn land(&mut self, f: &Flight, frame: &Frame, spawn: &mut Spawn) {
        let tables = self.tables.clone();
        if let Some(e) = f.entity {
            spawn.commands.entity(e).despawn();
        }
        let Some(pfx) = tables.actors.get(&f.projectile) else { return };
        let to = f.path.to;
        let ground = Vec3::new(to.x, frame.world.map.height_at(Vec2::new(to.x, -to.z)), to.z);
        let ctx = Ctx {
            actor: None,
            target: f.target.filter(|t| frame.world.actor(*t).is_some()),
            at: Some(ground),
            target_ground: Some(Vec3::new(ground.x, -ground.z, ground.y)),
            shooter_ground: frame.world.actors.get(f.shooter as usize).map(|a| a.pos),
            kingdom: None,
            // a scattered shell's hit is where it landed; without a live
            // target there is none (0x429950 case 5)
            hit: (f.scattered && f.target.is_some_and(|t| frame.world.actor(t).is_some())).then_some(to),
        };
        self.run_list(&pfx.destroyed, ctx, frame, spawn, ListKind::Other);
    }

    fn died(&mut self, actor: ActorId, frame: &Frame, spawn: &mut Spawn) {
        let Some(a) = frame.world.actors.get(actor as usize) else { return };
        let def = frame.world.data.def(a.def);
        let _ = def;
        let Some(fx) = self.fx_of(frame.world, a.def) else { return };
        let ctx = Ctx { actor: Some(actor), target: None, at: None, target_ground: None, shooter_ground: Some(a.pos), kingdom: None, hit: None };
        // Clear both an operational building's flags and a destroyed site's
        // scaffold, including any models still loading in the background.
        let ends = |owner, list| owner == Some(actor) && matches!(list, ListKind::Constructed | ListKind::Construction);
        self.unbuilt.remove(&actor);
        self.pending_spawns.retain(|p| !matches!(&p.use_, PendingUse::Model { owner, list, .. } if ends(*owner, *list)));
        self.delayed.retain(|d| !ends(d.ctx.actor, d.list));
        self.effect_slots.stop(&mut self.effects, Some(actor), true, |e| ends(e.owner, e.list));
        if !self.decals.is_empty() {
            let before = self.decals.len();
            self.decals.retain(|d| !ends(d.owner, d.list));
            if self.decals.len() != before {
                self.decals_dirty = true;
            }
        }
        let commands = &mut *spawn.commands;
        self.models.retain(|m| {
            if ends(m.owner, m.list) {
                commands.entity(m.entity).despawn();
                false
            } else {
                true
            }
        });
        self.run_list(&fx.destroyed, ctx, frame, spawn, ListKind::Other);
        // aspect_death: the wreck model replaces the actor's (a building's
        // death model plays its own collapse in battle_view instead).
        if let Some(model) = fx.death_model.as_ref()
            && !self.wrecks.contains_key(&actor)
            && def.class != Some(aa_play::DefClass::Building)
        {
            let Some(m) = actor_matrix(frame, actor) else { return };
            let team = team_of(frame.world, a);
            if let Some((entity, _)) = self.spawn_model(model, team, Transform::from_matrix(m), spawn, Some(PendingUse::Wreck(actor)), false) {
                self.wrecks.insert(actor, entity);
            }
        }
    }

    /// Per-actor state changes: new actors (WhenCreated), health thresholds
    /// (WhenHealth), movement starts/stops, removal.
    /// Organizations (regiments): their View WhenCreated / WhenDestroyed
    /// sounds (the "deployed" callouts), played on the organization.
    fn scan_orgs(&mut self, frame: &Frame, spawn: &mut Spawn) {
        let n = frame.world.orgs.len();
        // Organization IDs are append-only, just like actor slots.
        let first = std::mem::replace(&mut self.seen_orgs, n).min(n);
        for o in &frame.world.orgs[first..] {
            // compare: the map's own regiments at the first frame stay
            // silent (they were not recruited).
            if self.first_frame || !o.alive {
                continue;
            }
            let Some(fx) = self.fx_of(frame.world, o.def) else { continue };
            let place = Place::Object(crate::audio::org_object(o.id));
            for f in fx.created.iter().filter(|f| f.kind == "PLAY_SFX" && f.frequency > 0) {
                spawn.sfx.play.push(Sfx { ids: f.ids.clone(), place, owner: Some(o.kingdom), voice: Some(crate::audio::org_object(o.id)), looping: f.looping });
            }
        }
    }

    fn org_destroyed(&mut self, org: aa_play::OrgId, frame: &Frame, spawn: &mut Spawn) {
        let Some(o) = frame.world.orgs.get(org as usize) else { return };
        let Some(fx) = self.fx_of(frame.world, o.def) else { return };
        // Its last member's place (the members are gone by now).
        let Some(pos) = o.members.iter().filter_map(|m| frame.world.actors.get(*m as usize)).map(|a| a.pos).next() else { return };
        let place = Place::Location(pos);
        for f in fx.destroyed.iter().filter(|f| f.kind == "PLAY_SFX" && f.frequency > 0) {
            spawn.sfx.play.push(Sfx { ids: f.ids.clone(), place, owner: Some(o.kingdom), voice: None, looping: false });
        }
    }

    /// A broken map object has no actor id. Run its own component commands
    /// at the placed point, using the normal positional sound and fog gates.
    fn broken_doodads(&mut self, frame: &Frame, spawn: &mut Spawn) {
        let notices = &frame.world.books.notices;
        let first = std::mem::replace(&mut self.seen_notices, notices.len());
        let first = if first <= notices.len() { first } else { 0 };
        if first == notices.len() { return; }
        let tables = self.tables.clone();
        for notice in &notices[first..] {
            let aa_play::books::Notice::DoodadBroken { placed } = *notice else { continue };
            let Some(p) = frame.world.map.placed.get(placed) else { continue };
            let Some(fx) = tables.actors.get(&p.thing_id.to_ascii_lowercase()) else { continue };
            let pos = frame.world.ground(Vec2::new(p.position[0], p.position[1]));
            let ctx = Ctx { at: Some(to_render(pos)), shooter_ground: Some(pos), ..Default::default() };
            self.run_list(&fx.break_actions, ctx, frame, spawn, ListKind::Other);
        }
    }

    fn scan(&mut self, frame: &Frame, spawn: &mut Spawn) {
        if !self.ops_prefetched {
            self.ops_prefetched = true;
            self.prefetch_ops(frame);
        }
        self.scan_orgs(frame, spawn);
        self.broken_doodads(frame, spawn);
        let n = frame.world.actors.len();
        if self.seen.len() < n {
            self.seen.resize(n, false);
            self.health.resize(n, 1.0);
            self.moving.resize(n, false);
            self.actor_state_mask.resize(n, 0);
        }
        let timing = self.first_frame && fx_frames_enabled();
        let fx_stats = fx_stats_enabled();
        let mut spent = [0f32; 4];
        let mut clock = Instant::now();
        let mut lap = |slot: usize, clock: &mut Instant| {
            if timing {
                spent[slot] += clock.elapsed().as_secs_f32() * 1000.0;
                *clock = Instant::now();
            }
        };
        let mut changes = std::mem::take(&mut self.scan_changes);
        let filtered = !self.first_frame && n >= 1536 && rayon::current_num_threads() > 1;
        if filtered {
            ActorScan {
                world: frame.world, supply_told: &frame.supply_told, defs: &self.def_fx, def_masks: &self.def_state_mask,
                seen: &self.seen, states: &self.actor_state_mask, moving: &self.moving, health: &self.health,
            }.collect(&mut changes, &self.unbuilt);
        }
        for (slot, a) in frame.world.actors.iter().enumerate() {
            if filtered && !changes[slot] {
                continue;
            }
            let i = a.id as usize;
            if !a.on_map() {
                if self.seen[i] {
                    self.seen[i] = false;
                    self.actor_state_mask[i] = 0;
                    self.forget(a.id, spawn);
                }
                continue;
            }
            let def = frame.world.data.def(a.def);
            let fx = self.fx_of(frame.world, a.def);
            let fx = fx.as_deref();
            lap(0, &mut clock);
            // The states 0x4D64F0 sets, and their lists (0x4985E0): what entered and left
            // since the last tick. Only the states the world can tell apart run.
            let relevant = self.def_state_mask.get(a.def as usize).copied().unwrap_or(0);
            if relevant != 0
                && let Some(fx) = fx
            {
                let cur_mask = visible_state_mask(frame.world, a, &frame.supply_told, relevant);
                let prev_mask = self.actor_state_mask[i];
                if cur_mask != prev_mask {
                    self.actor_state_mask[i] = cur_mask;
                    let left_mask = prev_mask & !cur_mask;
                    let entered_mask = cur_mask & !prev_mask;
                    let ctx = Ctx { actor: Some(a.id), target: None, at: None, target_ground: None, shooter_ground: Some(a.pos), kingdom: None, hit: None };
                    if fx_stats {
                        info!("fx: actor {} ({}) states 0x{prev_mask:x} -> 0x{cur_mask:x} at tick {}, activity {:?}", a.id, def.id, frame.world.tick, a.activity);
                    }
                    if left_mask != 0 {
                        let stops = self.def_stops.get(a.def as usize).cloned().flatten().unwrap_or_default();
                        // Preserve first-occurrence order across enter + leave for states that left.
                        let mut seen_left = 0u16;
                        for f in fx.enter.iter().chain(&fx.leave) {
                            let Some(bit) = state_bit(&f.state) else { continue };
                            if left_mask & bit == 0 || seen_left & bit != 0 {
                                continue;
                            }
                            seen_left |= bit;
                            let s = &f.state;
                            for sf in stops.iter().filter(|sf| sf.state.is_empty() || sf.state == *s) {
                                self.run_fxc(sf, ctx, frame, spawn, ListKind::Other, false);
                            }
                            for lf in fx.leave.iter().filter(|lf| lf.state == *s) {
                                // Neither a destroyed site nor an airfield lost
                                // during deployment should announce completion.
                                if !a.alive && matches!(s.as_str(), "construction" | "structure_unpacking") {
                                    continue;
                                }
                                self.run_fxc(lf, ctx, frame, spawn, ListKind::Other, false);
                            }
                        }
                    }
                    if entered_mask != 0 {
                        for f in fx.enter.iter() {
                            if let Some(bit) = state_bit(&f.state)
                                && entered_mask & bit != 0
                            {
                                let kind = if matches!(f.state.as_str(), "construction" | "active_construction") {
                                    ListKind::Construction
                                } else {
                                    ListKind::Other
                                };
                                self.run_fxc(f, ctx, frame, spawn, kind, false);
                            }
                        }
                    }
                }
            }
            let ctx = Ctx { actor: Some(a.id), target: None, at: None, target_ground: None, shooter_ground: Some(a.pos), kingdom: None, hit: None };
            if !self.seen[i] {
                self.seen[i] = true;
                self.health[i] = health_share(frame.world, a);
                self.moving[i] = a.alive && a.activity == Activity::Moving;
                if let Some(fx) = fx {
                    let constructing = a.alive && under_construction(frame.world, a.id);
                    self.prefetch(fx, team_of(frame.world, a), constructing);
                    lap(1, &mut clock);
                    self.run_list(&fx.created, ctx, frame, spawn, ListKind::Created);
                    // A saved actor, or one created and moved in the same
                    // frame, may never have a stationary view. Restore its
                    // ongoing dust/exhaust without replaying startup sounds.
                    if self.moving[i] {
                        for f in &fx.start_moving {
                            if lasting_self_vfx(f, &self.tables) {
                                self.run_fxc(f, ctx, frame, spawn, ListKind::Moving, false);
                            }
                        }
                    }
                    lap(2, &mut clock);
                    // WhenConstructed (ActorData +0xE4): the actor's init 0x4D7230
                    // runs it only when actor state 21 is off, and a construction
                    // site has it on from creation (0x4F9DE1); OnConstructionFinished
                    // 0x565B00 runs it once the state is cleared. So a building under
                    // construction (Actor +100 bit 21) gets it when done.
                    if constructing {
                        self.unbuilt.insert(a.id, PendingBuild::Site);
                    } else if a.alive && a.activity == Activity::Unpacking {
                        // TakeOverIdentity (0x575C80 -> 0x4D6130 -> 0x4D5EA0)
                        // runs WhenConstructed as the building replaces the
                        // truck. Only mounted effects need the final bones.
                        self.unbuilt.insert(a.id, PendingBuild::Unpacking);
                        for f in &fx.constructed {
                            if is_unpack_decal(f, &self.tables) {
                                self.run_fxc(f, ctx, frame, spawn, ListKind::Constructed, false);
                            }
                        }
                    } else if a.alive {
                        self.run_list(&fx.constructed, ctx, frame, spawn, ListKind::Constructed);
                    }
                    if self.first_frame && a.alive && self.health[i] < 1.0 && !constructing {
                        for f in &fx.health {
                            if active_damage_vfx(f, &self.tables, self.health[i]) {
                                self.run_fxc(f, ctx, frame, spawn, ListKind::Health, false);
                            }
                        }
                    }
                    lap(3, &mut clock);
                }
                continue;
            }
            let Some(fx) = fx else { continue };
            if !self.unbuilt.is_empty() && a.activity != Activity::Unpacking && !under_construction(frame.world, a.id)
                && let Some(pending) = self.unbuilt.remove(&a.id) && a.alive
            {
                if fx_stats {
                    info!("fx: actor {} ({}) WhenConstructed at tick {}", a.id, def.id, frame.world.tick);
                }
                for f in &fx.constructed {
                    if pending == PendingBuild::Site || !is_unpack_decal(f, &self.tables) {
                        self.run_fxc(f, ctx, frame, spawn, ListKind::Constructed, false);
                    }
                }
            }
            if def.health > 0.0 && !fx.health.is_empty() {
                let cur = health_share(frame.world, a);
                let prev = self.health[i];
                if cur != prev {
                    self.health[i] = cur;
                    // Actor+0x100 bit 21 suppresses all Body health FX until
                    // construction finishes. Still track progress while hidden.
                    if !under_construction(frame.world, a.id) {
                        let hstops = self.def_health_stops.get(a.def as usize).cloned().flatten().unwrap_or_default();
                        for f in fx.health.iter().chain(hstops.iter()) {
                            if health_triggered(&f.health_trigger, f.health, prev, cur) {
                                self.run_fxc(f, ctx, frame, spawn, ListKind::Health, false);
                            }
                        }
                    }
                }
            }
            if !fx.start_moving.is_empty() || !fx.stop_moving.is_empty() {
                let moving = a.alive && a.activity == Activity::Moving;
                if moving != self.moving[i] {
                    self.moving[i] = moving;
                    if moving {
                        self.run_list(&fx.start_moving, ctx, frame, spawn, ListKind::Moving);
                    } else {
                        if !fx.start_moving.is_empty() {
                            self.effect_slots.stop(&mut self.effects, Some(a.id), false, |e| e.owner == Some(a.id) && e.list == ListKind::Moving);
                            for ex in self.extrusions.iter_mut().filter(|ex| ex.owner == Some(a.id) && ex.list == ListKind::Moving) {
                                ex.stopping = true;
                            }
                        }
                        self.run_list(&fx.stop_moving, ctx, frame, spawn, ListKind::Moving);
                    }
                }
            }
        }
        self.scan_changes = changes;
        // Special-op enchantments: run `WhenAdded` FXCs (glows, decals, particles, SFX)
        // on affected actors and stop them automatically when the enchantment expires.
        if !self.tables.enchantments.is_empty() {
            let active_list = aa_play::special_ops::active_enchantment_ids(frame.world);
            if !active_list.is_empty() || !self.active_enchants.is_empty() {
                let mut want: HashSet<(ActorId, String)> = HashSet::new();
                for (target, prop_id) in active_list {
                    if !self.tables.enchantments.contains_key(&prop_id) {
                        continue;
                    }
                    match target {
                        aa_play::special_ops::OpTarget::Actor(a) => {
                            if frame.world.actor(a).is_some_and(|x| x.alive && !x.removed) {
                                want.insert((a, prop_id));
                            }
                        }
                        aa_play::special_ops::OpTarget::Org(o) => {
                            if let Some(org) = frame.world.orgs.get(o as usize).filter(|x| x.alive) {
                                for &m in &org.members {
                                    if frame.world.actor(m).is_some_and(|x| x.alive && !x.removed) {
                                        want.insert((m, prop_id.clone()));
                                    }
                                }
                            }
                        }
                    }
                }
                if want != self.active_enchants {
                    let ended: Vec<(ActorId, String)> = self.active_enchants.difference(&want).cloned().collect();
                    for (actor, prop) in ended {
                        self.tints.retain(|t| !(t.actor == actor && t.enchant.as_deref() == Some(prop.as_str())));
                        self.effect_slots.stop(&mut self.effects, Some(actor), false, |e| {
                            e.owner == Some(actor) && e.enchant.as_deref() == Some(prop.as_str())
                        });
                        for ex in self.extrusions.iter_mut().filter(|ex| ex.owner == Some(actor) && ex.enchant.as_deref() == Some(prop.as_str())) {
                            ex.stopping = true;
                        }
                        let before_d = self.decals.len();
                        self.decals.retain(|d| !(d.owner == Some(actor) && d.enchant.as_deref() == Some(prop.as_str())));
                        if self.decals.len() != before_d {
                            self.decals_dirty = true;
                        }
                        let cmds = &mut *spawn.commands;
                        self.models.retain(|m| {
                            if m.owner == Some(actor) && m.enchant.as_deref() == Some(prop.as_str()) {
                                cmds.entity(m.entity).despawn();
                                false
                            } else {
                                true
                            }
                        });
                    }
                    let added: Vec<(ActorId, String)> = want.difference(&self.active_enchants).cloned().collect();
                    let tables = self.tables.clone();
                    for (actor, prop) in added {
                        if let (Some(fxcs), Some(a)) = (tables.enchantments.get(&prop), frame.world.actor(actor)) {
                            let ctx = Ctx { actor: Some(actor), target: None, at: None, target_ground: None, shooter_ground: Some(a.pos), kingdom: a.kingdom, hit: None };
                            self.running_enchant = Some(prop);
                            self.run_list(fxcs, ctx, frame, spawn, ListKind::Enchant);
                            self.running_enchant = None;
                        }
                    }
                    self.active_enchants = want;
                }
            }
        }
        if timing {
            info!("effects: first scan: FX lists {:.1} ms, prefetch {:.1} ms, WhenCreated {:.1} ms, WhenConstructed {:.1} ms", spent[0], spent[1], spent[2], spent[3]);
        }
    }

    /// The actor left the battle: its permanent effects end, its wreck goes.
    fn forget(&mut self, actor: ActorId, spawn: &mut Spawn) {
        self.unbuilt.remove(&actor);
        self.effect_slots.stop(&mut self.effects, Some(actor), true, |e| {
            e.owner == Some(actor) || e.attach.as_ref().is_some_and(|(a, _)| *a == actor)
        });
        if !self.decals.is_empty() {
            let before = self.decals.len();
            self.decals.retain(|d| !(d.permanent && d.owner == Some(actor)));
            if self.decals.len() != before {
                self.decals_dirty = true;
            }
        }
        if let Some(e) = self.wrecks.remove(&actor) {
            spawn.commands.entity(e).despawn();
        }
        let commands = &mut *spawn.commands;
        self.models.retain(|m| {
            if m.owner == Some(actor) && m.life.is_none() {
                commands.entity(m.entity).despawn();
                false
            } else {
                true
            }
        });
    }

    /// 0x725340: the weather effect follows World+290 and runs with the frame.
    fn step_weather(&mut self, dt: f32, frame: &Frame) {
        let world = frame.world;
        let ids = if aa_play::triggers::loaded(world) { aa_play::triggers::weather(world) } else { (!world.map.weather.is_empty()).then(|| world.map.weather.clone()) };
        if ids.is_none() && self.weather_blocks.is_empty() {
            return;
        }
        let ground = |x: f32, y: f32| frame.ground.map_or(0.0, |g| (g.0)(x, -y));
        let (width, height) = (world.map.width as f32 * world.map.cell_size, world.map.height as f32 * world.map.cell_size);
        let view = self.view;
        weather::visible_blocks(&view, &ground, width, height, &mut self.weather_blocks);
        let seed = self.next_seed();
        self.weather.step(dt, ids.as_deref(), self.nif, self.white, seed, &view, &ground, &self.weather_blocks);
    }

    fn step(&mut self, dt: f32, particle_dt: f32, frame: &Frame, spawn: &mut Spawn, transforms: &mut Query<(&mut Transform, Option<&mut Mesh3d>), Without<ActorView>>) {
        self.time += dt;
        self.step_weather(dt, frame);
        // Delayed FXCs.
        let now = self.time;
        let due: Vec<Delayed> = self.delayed.extract_if(.., |d| d.at <= now).collect();
        for d in due {
            self.run_copy(&d.fxc, d.src, d.ctx, frame, spawn, d.list, true);
        }
        // A wreck is the actor's aspect_death model: it stays where the
        // actor's view is, so it sinks with the corpse (0x457DF0).
        for (actor, entity) in &self.wrecks {
            if let Some(source) = (frame.drawn)(*actor)
                && let Ok((mut t, _)) = transforms.get_mut(*entity)
            {
                let want = Transform::from_matrix(source.to_matrix());
                if t.translation != want.translation || t.rotation != want.rotation {
                    *t = want;
                }
            }
        }
        // Projectiles.
        let mut landed = Vec::new();
        let mut i = 0;
        while i < self.flights.len() {
            let f = &self.flights[i];
            if now >= f.path.end {
                landed.push(self.flights.swap_remove(i));
                continue;
            }
            // The ProjectileComponent tick (0x580920, every projectile_type):
            // remaining / total time blends the start into the aim point, a
            // straight line. LOB and BOMB only aim lower at launch
            // (ProjectileArcingTargetHeightRatio, 0x580BC0); nothing in
            // AA.exe lifts the path (Gravity is read only by planes).
            let p = f.path.position(now);
            if let Some(e) = f.entity
                && let Ok((mut t, _)) = transforms.get_mut(e)
            {
                t.translation = p;
                let d = f.path.to - f.path.from;
                if d.length_squared() > 1e-8 {
                    // compare: projectile models taken to face native -Y
                    // (render +Z) like units, turned along the flight.
                    t.rotation = Quat::from_rotation_arc(Vec3::Z, d.normalize());
                }
            }
            i += 1;
        }
        for f in landed {
            self.land(&f, frame, spawn);
        }
        // NIF effects follow their attachment. Skip 60 Hz substep simulation and
        // bone lookups for effects far beyond the camera's visible reach so
        // distant off-screen combat across a 16-player map never burns CPU/EMIT_BUDGET.
        let is_night = crate::look::is_night();
        let focus = self.focus;
        let sim_reach = effect_reach(&self.view, focus) + 80.0;
        let sim_reach_sq = sim_reach * sim_reach;
        let mut chains = Vec::new();
        let mut budget = EMIT_BUDGET;
        let mut k = 0;
        while k < self.effects.len() {
            if self.effects[k].nightonly
                && self.effects[k].permanent
                && !is_night
                && self.effects[k].owner.is_none_or(|a| frame.world.actor(a).is_some())
            {
                k += 1;
                continue;
            }
            let from = self.effects[k].player.origin();
            if let ListKind::Projectile(path) = self.effects[k].list {
                let e = &mut self.effects[k];
                e.player.set_placement(Mat4::from_translation(path.position(now)));
                // The particle clock may trail the frame clock during catch-up.
                if now >= path.end {
                    e.player.emit_until = e.player.emit_until.min(e.player.age + particle_dt);
                }
            }
            // Cheap root check before bone lookup / particle substepping when far off-screen.
            let far_pos = if let Some((actor, _)) = &self.effects[k].attach {
                (frame.drawn)(*actor)
                    .map(|t| t.translation)
                    .or_else(|| frame.world.actor(*actor).map(|a| to_render(a.pos)))
                    .unwrap_or(from)
            } else {
                from
            };
            if far_pos.distance_squared(focus) > sim_reach_sq && from.distance_squared(focus) > sim_reach_sq {
                if let Some((actor, _)) = &self.effects[k].attach {
                    if frame.world.actor(*actor).is_none() {
                        self.effects[k].player.stop();
                    } else if far_pos != from {
                        self.effects[k].player.set_placement(Mat4::from_translation(far_pos));
                    }
                }
                let e = &mut self.effects[k];
                let elapsed = self.particle_clock.elapsed(particle_dt, e.started_at.take());
                if !e.permanent {
                    e.player.age += elapsed;
                    if e.player.age >= e.player.emit_until {
                        // Retire far off-screen non-permanent effects promptly while still running chains.
                        self.effect_slots.swap_remove(k);
                        let e = self.effects.swap_remove(k);
                        if !e.chain.is_empty() {
                            chains.push((e.chain, e.chain_src, e.ctx));
                        }
                        continue;
                    }
                }
                k += 1;
                continue;
            }
            if let Some((actor, bone)) = self.effects[k].attach.take() {
                if frame.world.actor(actor).is_some() {
                    if let Some(m) = self.bone(frame, actor, bone.as_deref().unwrap_or("")) {
                        let place = if self.effects[k].gyroscope { Mat4::from_translation(m.w_axis.truncate()) } else { m };
                        self.effects[k].player.set_placement(place);
                    }
                    self.effects[k].attach = Some((actor, bone));
                } else {
                    self.effects[k].player.stop();
                }
            }
            let e = &mut self.effects[k];
            let elapsed = self.particle_clock.elapsed(particle_dt, e.started_at.take());
            budget = budget.saturating_sub(e.player.update_from(elapsed, budget, from));
            if e.player.finished() {
                self.effect_slots.swap_remove(k);
                let e = self.effects.swap_remove(k);
                if !e.chain.is_empty() {
                    chains.push((e.chain, e.chain_src, e.ctx));
                }
                continue;
            }
            k += 1;
        }
        for (chain, base, ctx) in chains {
            for (n, f) in chain.iter().enumerate() {
                let src = if base != 0 { base + n * std::mem::size_of::<Fxc>() } else { 0 };
                self.run_copy(f, src, ctx, frame, spawn, ListKind::Other, false);
            }
        }
        // Tracers.
        self.tracers.retain_mut(|t| {
            t.t += dt;
            t.t * t.speed < t.dist + t.length
        });
        // Decals.
        let before = self.decals.len();
        let mut finished_fade = false;
        self.decals.retain_mut(|d| {
            let previous = d.age;
            d.age += dt;
            // Fading redraws at 10 Hz. Always publish the final opacity
            // even if no other decal changes and the camera stays still.
            finished_fade |= previous < d.fade[0] && d.age >= d.fade[0];
            d.age < d.duration + d.fade[1]
        });
        if finished_fade || self.decals.len() != before {
            self.decals_dirty = true;
        }
        let night = crate::look::is_night();
        if self.decals_night != night {
            self.decals_night = night;
            self.decals_dirty = true;
        }
        // Re-drape static decals over any newly flattened terrain rectangles
        // (matching scene::follow_ground's tile halo) so building dirt pads
        // never float or sink when nearby ground is levelled.
        let mut ground_changed = false;
        if let Some(native) = frame.world.map.native_terrain.as_ref() {
            if native.changes.len() < self.ground_changes {
                self.ground_changes = 0;
            }
            if native.changes.len() > self.ground_changes {
                let scale = (native.tile_shift as i32 - native.shift as i32).max(0);
                let cell = frame.world.map.cell_size;
                let (mw, mh) = (frame.world.map.width as i32, frame.world.map.height as i32);
                let boxes: Vec<[f32; 4]> = native.changes[self.ground_changes..]
                    .iter()
                    .map(|rect| {
                        let x0 = ((rect[0] >> scale) - 2).max(0) as f32 * cell;
                        let y0 = ((rect[1] >> scale) - 2).max(0) as f32 * cell;
                        let x1 = (((rect[2] >> scale) + 1).min(mw - 1) + 1) as f32 * cell;
                        let y1 = (((rect[3] >> scale) + 1).min(mh - 1) + 1) as f32 * cell;
                        [x0, y0, x1, y1]
                    })
                    .collect();
                self.ground_changes = native.changes.len();
                ground_changed = !boxes.is_empty();
                for d in &mut self.decals {
                    if d.mount.is_some() {
                        continue;
                    }
                    let reach = d.size * 0.5 * std::f32::consts::SQRT_2;
                    let (nx, ny) = (d.center.x, -d.center.z);
                    if boxes.iter().any(|b| nx + reach >= b[0] && nx - reach <= b[2] && ny + reach >= b[1] && ny - reach <= b[3]) {
                        d.reproject(frame.decal_verts(d.center, d.size, d.angle));
                        self.decals_dirty = true;
                    }
                }
            }
        }
        // Reproject onto the ground after the vehicle moves or turns. A
        // hidden attachment catches up on the first visible frame.
        for i in 0..self.decals.len() {
            let d = &self.decals[i];
            if d.mount.is_none() || !d.visible_dense(night, &self.fog_hidden_vec) {
                continue;
            }
            let Some(owner) = d.owner else { continue };
            let Some(mut mount) = self.decals[i].mount.take() else { continue };
            if let Some(socket) = self.bone(frame, owner, &mount.bone)
                && let Some(verts) = mount.follow_with(socket, ground_changed, |c, s, a| frame.decal_verts(c, s, a))
            {
                self.decals[i].reproject(verts);
                if self.decals[i].lit {
                    self.decals_dirty = true;
                } else {
                    self.unlit_decals_moved = true;
                }
            }
            self.decals[i].mount = Some(mount);
        }
        // Ribbon extrusions (aircraft contrails, grenade streaks).
        let now = self.time;
        let mut ei = 0;
        while ei < self.extrusions.len() {
            let max_age = self.extrusions[ei].def.segment_lifetime + self.extrusions[ei].def.segment_fadetime;
            while self.extrusions[ei].samples.front().is_some_and(|(t, _)| now - *t > max_age) {
                self.extrusions[ei].samples.pop_front();
            }
            if !self.extrusions[ei].stopping && now - self.extrusions[ei].started >= self.extrusions[ei].def.start_delay {
                if let Some(owner) = self.extrusions[ei].owner {
                    if frame.world.actor(owner).is_some_and(|a| a.alive && !a.removed) {
                        let bones = std::mem::take(&mut self.extrusions[ei].def.points);
                        let mut pts = Vec::with_capacity(bones.len());
                        let mut ok = true;
                        for (b, _, _) in &bones {
                            if let Some(m) = self.bone(frame, owner, b).or_else(|| actor_matrix(frame, owner)) {
                                pts.push(m.w_axis.truncate());
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        self.extrusions[ei].def.points = bones;
                        if ok {
                            self.extrusions[ei].samples.push_back((now, pts));
                        }
                    } else {
                        self.extrusions[ei].stopping = true;
                    }
                } else {
                    self.extrusions[ei].stopping = true;
                }
            }
            if self.extrusions[ei].stopping && self.extrusions[ei].samples.len() < 2 {
                self.extrusions.swap_remove(ei);
                continue;
            }
            ei += 1;
        }
        self.step_planes(frame, spawn, transforms);
        // Animated models: keep the payload on the moving craft and
        // select the animation frame for each model's age.
        let now = self.time;
        for i in 0..self.models.len() {
            if let Some((actor, offset)) = self.models[i].source.as_ref().and_then(|s| Some((s.actor, s.hitch?)))
                && let Some(hitch) = self.bone(frame, actor, "hitch")
                && let Ok((mut t, _)) = transforms.get_mut(self.models[i].entity)
            {
                let next = Transform::from_matrix(cargo_pose(hitch, offset));
                if *t != next { *t = next; }
            }
            let m = &mut self.models[i];
            let Some(a) = m.anim.as_mut() else { continue };
            let f = anim::frame_at(a.assets.frames, a.assets.looping, now - a.start);
            if f == a.shown {
                continue;
            }
            a.shown = f;
            for (part, fx_part) in a.parts.iter().zip(&a.assets.parts) {
                if let Some(h) = fx_part.frame(f, spawn.meshes)
                    && let Ok((_, Some(mut mesh))) = transforms.get_mut(*part)
                    && mesh.0 != h
                {
                    mesh.0 = h;
                }
            }
        }
        // Timed models.
        let commands = &mut *spawn.commands;
        self.models.retain_mut(|m| match m.life.as_mut() {
            Some(l) => {
                *l -= dt;
                if *l <= 0.0 {
                    commands.entity(m.entity).despawn();
                    false
                } else {
                    true
                }
            }
            None => true,
        });
    }

    fn draw(&mut self, battle: &Battle, frustum: Option<&Frustum>, trailers: &[(ActorId, Mat4)], spawn: &mut Spawn, transforms: &mut Query<(&mut Transform, Option<&mut Mesh3d>), Without<ActorView>>) -> usize {
        // Advance each tint once. Attached lights share the owner's multiplier
        // with the mesh rendered this frame. Leave smoke and impact effects alone.
        if !self.tints.is_empty() || !self.frame_tints.is_empty() {
            self.frame_tints = self.tint_colours(self.time);
        }
        let view = self.view;
        let is_night = crate::look::is_night();
        let upload_key = (
            battle.world.tick,
            view.eye.to_array().map(f32::to_bits),
            view.back.to_array().map(f32::to_bits),
            is_night,
            self.effects.len(),
            trailers.len(),
        );
        // Rebuild and upload the particle quad mesh at >=65 Hz (every frame at
        // 60 Hz VSync, and immediately on sim ticks, camera movement, tracers,
        // extrusions, or battle events) so 300-600 FPS frames do not re-upload
        // the GPU vertex buffer every 2 ms when only idle ambient quads exist.
        let quads_due = self.first_frame
            || !self.tracers.is_empty()
            || !self.extrusions.is_empty()
            || !battle.frame_events.is_empty()
            || self.quads_upload_key != Some(upload_key)
            || (self.shore_clock - self.quads_upload_clock).abs() >= (1.0 / 65.0);
        if !quads_due {
            self.draw_decals(view, frustum, spawn, transforms);
            return self.quads.len();
        }
        self.quads_upload_key = Some(upload_key);
        self.quads_upload_clock = self.shore_clock;
        let viewer = battle.view_kingdom();
        let pos_visible = |p: Vec3| -> bool {
            aa_play::fog::point_view(&battle.world, viewer, Vec2::new(p.x, -p.z)) == aa_play::fog::TileView::Visible
        };
        let reach = effect_reach(&view, self.focus);
        let reach_sq = reach * reach;
        let focus = self.focus;
        let mut quads = std::mem::take(&mut self.quads);
        quads.clear();
        for e in &self.effects {
            if quads.len() >= MAX_QUADS {
                break;
            }
            if e.nightonly && !is_night {
                continue;
            }
            let origin = e.player.origin();
            if origin.distance_squared(focus) > reach_sq {
                continue;
            }
            if let Some(f) = frustum
                && !f.intersects_sphere(&Sphere { center: origin.into(), radius: 28.0 }, true)
            {
                continue;
            }
            if let Some(owner) = e.owner {
                if self.fog_hidden_vec.get(owner as usize).copied().unwrap_or(false) {
                    continue;
                }
            } else if !pos_visible(origin) {
                continue;
            }
            let start = quads.len();
            e.player.render(&view, &mut quads, MAX_QUADS);
            if e.lamp_mounts > 0 {
                lamp_overlap(&mut quads[start..], e.lamp_mounts);
            }
            if e.permanent && e.nightonly && e.attach.is_some()
                && let Some((rgb, _)) = e.owner.and_then(|id| self.frame_tints.get(&id))
            {
                for q in &mut quads[start..] {
                    for i in 0..3 {
                        q.color[i] *= rgb[i];
                    }
                }
            }
        }
        for &(id, pose) in trailers {
            if quads.len() >= MAX_QUADS {
                break;
            }
            if pose.w_axis.truncate().distance_squared(focus) > reach_sq {
                continue;
            }
            let Some(a) = battle.world.actor(id) else { continue };
            if !a.alive || matches!(a.activity, Activity::Dying | Activity::Dead) || !crate::ui::fog::drawn(battle, id) {
                continue;
            }
            let lamps = self.trailer_lamps.entry(a.def).or_insert_with(|| {
                trailer_fixtures(&self.tables, self.nif, &mut self.bones, self.white, &battle.world.data.def(a.def).id)
            });
            let tint = self.frame_tints.get(&id).map_or(Vec4::ONE, |(rgb, _)| Vec3::from(*rgb).extend(1.0));
            for (local, player) in lamps {
                player.set_placement(pose * *local);
                player.tint = tint;
                let start = quads.len();
                player.render(&view, &mut quads, MAX_QUADS);
                lamp_overlap(&mut quads[start..], 1);
            }
        }
        // Ribbon extrusions (contrails, grenade streaks).
        let now = self.time;
        for ex in &self.extrusions {
            if quads.len() >= MAX_QUADS {
                break;
            }
            if ex.nightonly && !is_night {
                continue;
            }
            if ex.owner.is_some_and(|a| self.fog_hidden_vec.get(a as usize).copied().unwrap_or(false)) || ex.samples.len() < 2 {
                continue;
            }
            if let Some((_, pts)) = ex.samples.back()
                && let Some(&p) = pts.first()
                && p.distance_squared(focus) > (reach + 60.0) * (reach + 60.0)
            {
                continue;
            }
            for w in 0..ex.samples.len() - 1 {
                if quads.len() >= MAX_QUADS {
                    break;
                }
                let (t0, ref p0) = ex.samples[w];
                let (_, ref p1) = ex.samples[w + 1];
                let age = (now - t0).max(0.0);
                let fade = if age <= ex.def.segment_lifetime {
                    1.0
                } else {
                    (1.0 - (age - ex.def.segment_lifetime) / ex.def.segment_fadetime).clamp(0.0, 1.0)
                };
                if fade <= 0.001 {
                    continue;
                }
                for &(a, b) in &ex.def.edges {
                    if quads.len() >= MAX_QUADS {
                        break;
                    }
                    let (_, col, base_a) = ex.def.points[a];
                    quads.push(Quad {
                        corners: [p0[a], p0[b], p1[a], p1[b]],
                        uv: [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]],
                        color: [col[0], col[1], col[2], base_a * fade],
                        layer: self.white,
                        blend: 0,
                        vertex_lit: false,
                        continues_system: false,
                    });
                }
            }
        }
        self.weather.render(&view, &mut quads, MAX_QUADS);
        // The shore's models, near what the camera looks at: all on one clock, so one
        // that comes back into view is where the others are.
        let clock = self.shore_clock;
        if is_night {
            let books = &battle.world.books;
            for (pid, player) in &mut self.lamps {
                if quads.len() >= MAX_QUADS {
                    break;
                }
                let at = player.origin();
                if at.distance_squared(focus) > reach_sq || !pos_visible(at) || books.cleared_doodads.contains(pid)
                    || books.doodad_breakable.contains_key(&(*pid as u32)) {
                    continue;
                }
                player.age = clock;
                player.update(0.0, 0);
                player.render(&view, &mut quads, MAX_QUADS);
            }
        }
        for (at, player) in &mut self.shore {
            if quads.len() >= MAX_QUADS {
                break;
            }
            if at.distance_squared(focus) > reach_sq {
                continue;
            }
            player.age = clock;
            player.update(0.0, 0);
            player.render(&view, &mut quads, MAX_QUADS);
        }
        for t in &self.tracers {
            if quads.len() >= MAX_QUADS {
                break;
            }
            let head_d = (t.t * t.speed).min(t.dist);
            let tail_d = (t.t * t.speed - t.length).max(0.0);
            if head_d <= tail_d {
                continue;
            }
            let head = t.from + t.dir * head_d;
            let tail = t.from + t.dir * tail_d;
            let mid = (head + tail) * 0.5;
            if mid.distance_squared(focus) > reach_sq {
                continue;
            }
            if let Some(f) = frustum
                && !f.intersects_sphere(&Sphere { center: mid.into(), radius: (head_d - tail_d) * 0.5 + 4.0 }, true)
            {
                continue;
            }
            if !pos_visible(head) && !pos_visible(tail) {
                continue;
            }
            // About 1.5 pixels wide, like a line primitive (with a small floor so
            // close/low-res views never vanish below visibility).
            let width = (view.eye.distance(head) * view.pixel * 1.5).max(0.06);
            quads.push(Quad::streak(&view, tail, head, width, t.color, self.white, 1));
        }
        self.flash = render::take_flash(&mut quads);
        if let Some(sun) = self.particle_sun.as_ref() {
            light_particles(&mut quads, sun, view.back);
        }
        let n = quads.len();
        if n > 0 || !self.quads_empty {
            self.quads_empty = n == 0;
            // The particles sort after every other transparent object (their
            // entity sits at the eye); vertices are relative to it.
            let origin = view.eye - view.back * 0.5;
            if let Some(mut mesh) = spawn.meshes.get_mut(&self.quads_mesh) {
                for q in quads.iter_mut() {
                    for c in q.corners.iter_mut() {
                        *c -= origin;
                    }
                }
                render::write(&mut mesh, &quads, Some(view.back));
            }
            if let Ok((mut t, _)) = transforms.get_mut(self.quads_entity) && t.translation != origin {
                t.translation = origin;
            }
        }
        self.quads = quads;
        self.draw_decals(view, frustum, spawn, transforms);
        n
    }

    fn draw_decals(&mut self, view: View, frustum: Option<&Frustum>, spawn: &mut Spawn, transforms: &mut Query<(&mut Transform, Option<&mut Mesh3d>), Without<ActorView>>) {
        // Rebuilt only when needed: decals added or removed, fading, or the
        // camera far from where the meshes were last placed.
        let projection = frustum.map(|_| (view.back, view.up, view.tan_half_y, view.aspect));
        let moved = view.eye.distance(self.decal_eye) > 50.0 || projection != self.decal_projection;
        // A building footprint is drawn without shadow casting. Keep a wide
        // margin beyond the 50 m rebuild distance for panning between ticks.
        // Fog, decal lifetimes and the ordering of visible triangles stay intact.
        let near_camera = |d: &Decal| frustum.is_none_or(|f| {
            f.intersects_sphere(&Sphere {
                center: d.geometry.center.into(),
                radius: d.geometry.radius + 100.0,
            }, false)
        });
        let fading = self.decals.iter().any(|d| (d.fade[0] > 0.0 && d.age < d.fade[0]) || d.age > d.duration);
        // Fades alone refresh at 10 Hz.
        let fade_due = fading && self.time - self.decal_time >= 0.1;
        let rebuild_all = self.decals_dirty || moved || fade_due;
        if !rebuild_all && !self.unlit_decals_moved {
            return;
        }
        self.unlit_decals_moved = false;
        if rebuild_all {
            self.decal_time = self.time;
            self.decals_dirty = false;
            self.decal_eye = view.eye;
            self.decal_projection = projection;
        }
        // Unlit decals: drawn first among the transparent objects (their
        // entity sits far ahead along the view), in decal_type order.
        let far = view.eye - view.back * 2000.0;
        let mut order = std::mem::take(&mut self.decal_order);
        order.clear();
        let mut changed = false;
        for (i, d) in self.decals.iter_mut().enumerate() {
            if d.lit {
                continue;
            }
            let visible = d.visible_dense(self.decals_night, &self.fog_hidden_vec) && near_camera(d);
            changed |= d.visit(visible, order.len());
            if visible {
                order.push(i);
            }
        }
        let stamp = BatchStamp::new(order.len(), far);
        if changed || self.decal_upload != Some(stamp) {
            self.decal_upload = None;
            if let Some(mut mesh) = spawn.meshes.get_mut(&self.decal_mesh) {
                order.sort_by_key(|&i| self.decals[i].order);
                render::write_decals(&mut mesh, &self.decals, &order, far);
                self.decal_upload = Some(stamp);
            }
        }
        self.decal_order = order;
        if let Ok((mut t, _)) = transforms.get_mut(self.decal_entity)
            && t.translation != far
        {
            t.translation = far;
        }
        if !rebuild_all {
            return;
        }
        // A fading scorch mark or a newly visible model need not resend
        // the terrain mesh for every building. Keep the old refresh times,
        // and check each texture independently at those same refreshes.
        let far_lit = view.eye - view.back * 3000.0;
        let mut by_texture: HashMap<String, (Vec<usize>, bool)> = HashMap::new();
        for (i, d) in self.decals.iter_mut().enumerate() {
            if !d.lit {
                continue;
            }
            if !d.visible_dense(self.decals_night, &self.fog_hidden_vec) || !near_camera(d) {
                d.visit(false, 0);
                continue;
            }
            let (members, dirty) = by_texture.entry(d.texture.to_ascii_lowercase()).or_default();
            *dirty |= d.visit(true, members.len());
            members.push(i);
        }
        // Include textures with no remaining visible members so the last
        // removal still clears their previous geometry.
        for key in self.lit.keys() {
            by_texture.entry(key.clone()).or_default();
        }
        for (key, (members, dirty)) in by_texture {
            if !self.lit.contains_key(&key) {
                let Some(batch) = self.lit_batch(&key, spawn) else { continue };
                self.lit.insert(key.clone(), batch);
            }
            let Some(batch) = self.lit.get_mut(&key) else { continue };
            let stamp = BatchStamp::new(members.len(), far_lit);
            if dirty || batch.upload != Some(stamp) {
                batch.upload = None;
                if let Some(mut mesh) = spawn.meshes.get_mut(&batch.mesh) {
                    let n: usize = members.iter().map(|&i| self.decals[i].geometry.vertices.len()).sum();
                    let count: usize = members.iter().map(|&i| self.decals[i].geometry.indices.len()).sum();
                    let mut indices = Vec::with_capacity(count);
                    let mut pos = Vec::with_capacity(n);
                    let mut normals = Vec::with_capacity(n);
                    let mut uvs = Vec::with_capacity(n);
                    let mut colors = Vec::with_capacity(n);
                    for i in members {
                        let d = &self.decals[i];
                        let a = decal_alpha(d);
                        let base = pos.len() as u32;
                        indices.extend(d.geometry.indices.iter().map(|&index| base + index));
                        for v in &d.geometry.vertices {
                            pos.push((v.pos - far_lit).to_array());
                            normals.push(v.normal.to_array());
                            uvs.push(v.uv);
                            colors.push([d.color[0], d.color[1], d.color[2], a]);
                        }
                    }
                    lit_mesh(&mut mesh, pos, normals, uvs, colors, indices);
                    batch.upload = Some(stamp);
                }
            }
            if let Ok((mut t, _)) = transforms.get_mut(batch.entity)
                && t.translation != far_lit
            {
                t.translation = far_lit;
            }
        }
    }

    fn lit_batch(&mut self, texture: &str, spawn: &mut Spawn) -> Option<LitBatch> {
        let store = self.store.as_ref()?;
        let rel = texture.replace('\\', "/");
        let stem = rel.rsplit_once('.').map_or(rel.as_str(), |(s, _)| s);
        let url = format!("/assets/converted/textures/{stem}.png");
        let image = match crate::textures::load(store, &url, crate::textures::Kind::Color) {
            Ok(i) => spawn.images.add(i),
            Err(e) => {
                if self.warned.insert(url.clone()) {
                    warn!("effects: ground texture {url}: {e:#}");
                }
                return None;
            }
        };
        let mut material = crate::look::terrain_material(Some(image), [1.0; 4], None, 0, &self.cloud_maps);
        material.base.alpha_mode = AlphaMode::Blend;
        // Draw after terrain overlays (slots 1..=8) and water, before tire
        // tracks (-1e8 + 20_000), tree shadow footprints (+12.0), and dust/units.
        material.base.depth_bias = -1.0e8 + 16_000.0;
        let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::RENDER_WORLD);
        lit_mesh(&mut mesh, Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mesh = spawn.meshes.add(mesh);
        let entity = spawn
            .commands
            .spawn((Mesh3d(mesh.clone()), MeshMaterial3d(spawn.materials.add(material)), Transform::default(), NoFrustumCulling, NotShadowCaster))
            .id();
        Some(LitBatch { entity, mesh, upload: None })
    }
}

fn decal_alpha(d: &Decal) -> f32 {
    let mut alpha = 1.0;
    if d.fade[0] > 0.0 && d.age < d.fade[0] {
        alpha = d.age / d.fade[0];
    }
    if d.age > d.duration && d.fade[1] > 0.0 {
        alpha = (1.0 - (d.age - d.duration) / d.fade[1]).max(0.0);
    }
    alpha
}

fn lit_mesh(mesh: &mut Mesh, mut pos: Vec<[f32; 3]>, mut normals: Vec<[f32; 3]>, mut uvs: Vec<[f32; 2]>, mut colors: Vec<[f32; 4]>, mut indices: Vec<u32>) {
    if pos.is_empty() {
        indices.extend([0, 1, 2]);
        for _ in 0..3 {
            pos.push([0.0, -1.0e4, 0.0]);
            normals.push([0.0, 1.0, 0.0]);
            uvs.push([0.0, 0.0]);
            colors.push([0.0; 4]);
        }
    }
    *mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(bevy::mesh::Indices::U32(indices));
}

/// The armed general ability's target_location_vfx under the cursor
/// (GameUIStates `621B20`: only an ability with an area, 2 x area wide);
/// FxState::update_cursor draws it. The modern interface has a circle of its
/// own there (ui/modern/flags.rs).
fn target_cursor(
    state: Option<ResMut<FxState>>,
    battle: Option<Res<Battle>>,
    selecting: Option<Res<crate::input::Selecting>>,
    front: Option<Res<crate::ui::front::Front>>,
    settings: Option<Res<crate::visual_settings::VisualSettings>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<crate::camera::NativeCamera>>,
) {
    let (Some(mut state), Some(battle)) = (state, battle) else { return };
    let want = (|| {
        if settings.as_ref().is_some_and(|s| s.modern_ui()) {
            return None;
        }
        let index = match &selecting.as_ref()?.armed {
            Some(crate::ui::hud::TargetOrder::Ability(i)) => *i,
            _ => return None,
        };
        let op = aa_play::special_ops::general(&battle.world, battle.local)?.abilities.get(index)?;
        if op.area <= 0.0 {
            return None;
        }
        let ids = op.target_location_vfx.as_ref()?.to_ascii_lowercase();
        let front = front.as_ref()?;
        let cursor = front.pointer.pos?;
        let window = windows.single().ok()?;
        let (camera, tf) = cameras.single().ok()?;
        let ray = camera.viewport_to_world(tf, cursor / window.scale_factor()).ok()?;
        let point = ground_hit(&battle.world, ray)?;
        Some((ids, op.area * 2.0, point))
    })();
    if state.cursor_request != want {
        state.cursor_request = want;
    }
}

/// Where a render-space ray meets the ground (native point), like
/// input.rs's picking.
fn ground_hit(world: &World, ray: Ray3d) -> Option<Vec3> {
    let native = |v: Vec3| Vec3::new(v.x, -v.z, v.y);
    let o = native(ray.origin);
    let d = native(*ray.direction);
    let above = |p: Vec3| p.z - world.map.height_at(p.truncate());
    let (mut t0, mut t) = (0.0, 2.0);
    while t < 2000.0 {
        if above(o + d * t) < 0.0 {
            let (mut lo, mut hi) = (t0, t);
            for _ in 0..24 {
                let m = (lo + hi) * 0.5;
                if above(o + d * m) < 0.0 { hi = m } else { lo = m }
            }
            return Some(o + d * hi);
        }
        t0 = t;
        t += 2.0;
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn run(
    mut commands: Commands,
    time: Res<Time>,
    battle: Option<Res<Battle>>,
    state: Option<ResMut<FxState>>,
    mut sfx: ResMut<SfxQueue>,
    mut stats: ResMut<FxStats>,
    cameras: Query<(&GlobalTransform, &crate::camera::NativeCamera, Option<&Frustum>, Option<&Projection>)>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    (drawn, actor_map): (Query<(&ActorView, &Transform)>, Res<crate::battle_view::ActorEntityMap>),
    mut transforms: Query<(&mut Transform, Option<&mut Mesh3d>), Without<ActorView>>,
    (mut meshes, mut materials, mut images): (
        ResMut<Assets<Mesh>>,
        ResMut<Assets<OriginalMaterial>>,
        ResMut<Assets<Image>>,
    ),
    (ground, terrain): (Option<Res<crate::camera::Ground>>, Option<Res<crate::scene::TerrainQuality>>),
    mut object_animations: ResMut<crate::session::ObjectAnimations>,
    mut trailers: Local<Vec<(ActorId, Mat4)>>,
) {
    let (Some(battle), Some(mut state)) = (battle, state) else { return };
    let _profile = crate::frame_profile::span(crate::frame_profile::EFFECTS);
    // AA_BEVY_NO_FX=1: no effects at all (frame-cost comparison runs).
    static NO_FX: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *NO_FX.get_or_init(|| std::env::var_os("AA_BEVY_NO_FX").is_some()) {
        return;
    }
    let fx_stats = fx_stats_enabled();
    let started = Instant::now();
    let state = &mut *state;
    let mut cam_frustum: Option<Frustum> = None;
    if let Some((cam, native, frustum, proj)) = cameras.iter().next() {
        let (width, height) = windows.iter().next().map_or((1600.0, 900.0), |w| (w.physical_width().max(1) as f32, w.physical_height().max(1) as f32));
        let tan_half_y = proj
            .map(|p| {
                p.get_frustum_corners(-1.0, -1.0)[..4]
                    .iter()
                    .map(|c| c.y.abs())
                    .fold(0.0f32, f32::max)
            })
            .filter(|v| *v > 1e-4 && v.is_finite())
            .unwrap_or_else(|| (crate::camera::FOV_DEG.to_radians() * 0.5).tan());
        state.view = View {
            eye: cam.translation(),
            right: cam.right().as_vec3(),
            up: cam.up().as_vec3(),
            back: cam.back().as_vec3(),
            pixel: tan_half_y * 2.0 / height,
            tan_half_y,
            aspect: width / height,
        };
        state.focus = to_render(native.target);
        cam_frustum = frustum.copied();
    }
    trailers.clear();
    let is_night = crate::look::is_night();
    if is_night {
        // The original query order determines trailer light draw order.
        for (view, _) in &drawn {
            if (view.id as usize) < battle.world.actors.len() && let Some(pose) = view.trailer_matrix() {
                trailers.push((view.id, pose));
            }
        }
    }
    state.bone_cache.clear();
    state.shore_clock += time.delta_secs();
    let frame = Frame {
        world: &battle.world,
        ground: ground.as_deref(),
        surface: terrain.as_deref().and_then(|q| q.surface.as_ref()),
        drawn: &|id| {
            if id as usize >= battle.world.actors.len() {
                return None;
            }
            let (view, transform) = drawn.get(actor_map.get(id)?).ok()?;
            (view.id == id).then_some(*transform)
        },
        turret_pose: &|id, i| {
            let (view, _) = drawn.get(actor_map.get(id)?).ok()?;
            view.turret_pose(i)
        },
        local: battle.local,
        supply_told: battle.world.kingdoms.iter().map(|k| battle.knows_supply(Some(k.id))).collect(),
    };
    let _ = frame.local;
    // Object animations of removed actors are forgotten on simulation changes.
    let mut spawn = Spawn { commands: &mut commands, meshes: &mut meshes, materials: &mut materials, images: &mut images, sfx: &mut sfx, object_animations: &mut object_animations };
    let t0 = Instant::now();
    state.update_cursor(&frame);
    let scan_key = (
        battle.world.tick,
        battle.world.actors.len(),
        battle.world.orgs.len(),
        battle.world.books.notices.len(),
    );
    if state.first_frame || battle.is_added() || !battle.frame_events.is_empty() || state.last_scan_key != Some(scan_key) {
        spawn.object_animations.0.retain(|a, _| battle.world.actor(*a).is_some());
        state.scan(&frame, &mut spawn);
        state.last_scan_key = Some(scan_key);
    }
    // Point VFX the UI asked for (the move order marker, 43DB10): unattached
    // at a render-space point.
    for (ids, at) in std::mem::take(&mut state.point_requests) {
        let fxc = Fxc { kind: "CREATE_VFX".into(), ids, at: "SELF".into(), attached: false, frequency: 1, ..Default::default() };
        let ctx = Ctx { actor: None, target: None, at: Some(at), target_ground: None, shooter_ground: None, kingdom: None, hit: None };
        state.run_fxc(&fxc, ctx, &frame, &mut spawn, ListKind::Other, false);
    }
    for t in std::mem::take(&mut state.transport_requests) {
        state.trigger_transport(t, &frame, &mut spawn);
    }
    state.update_waypoints(&mut spawn, &mut transforms);
    state.update_arrow(&frame);
    let t1 = Instant::now();
    for ev in &battle.frame_events {
        match *ev {
            Event::Fired { shooter, target, weapon } => state.fired(shooter, Some(target), None, weapon as usize, &frame, &mut spawn),
            Event::FiredAt { shooter, at, weapon } => state.fired(shooter, None, Some(at), weapon as usize, &frame, &mut spawn),
            Event::Died { actor } => state.died(actor, &frame, &mut spawn),
            Event::OrgDestroyed { org } => state.org_destroyed(org, &frame, &mut spawn),
            Event::SpecialOperation { kingdom, ref ability, at, target } => {
                let t = Instant::now();
                state.special_op(kingdom, ability, at, target, &frame, &mut spawn);
                if fx_stats {
                    info!("fx: special operation {ability} of kingdom {kingdom} at {at:?}: {} us", t.elapsed().as_micros());
                }
            }
            _ => {}
        }
    }
    let t2 = Instant::now();
    // Fog of war: effects of actors the local player cannot see are hidden too.
    // Dense ActorId-indexed check deduplicated per owner via generation stamp.
    let fog_key = (
        battle.world.tick,
        battle.world.fog.revision,
        battle.view_kingdom(),
        state.decals.len(),
        state.models.len(),
        state.effects.len(),
        state.extrusions.len(),
    );
    if state.first_frame || battle.is_added() || state.last_fog_key != Some(fog_key) {
        state.last_fog_key = Some(fog_key);
        let n = battle.world.actors.len();
        state.fog_hidden_vec.resize(n, false);
        state.fog_next_vec.clear();
        state.fog_next_vec.resize(n, false);
        state.fog_checked_gen.resize(n, 0);
        state.fog_gen = state.fog_gen.wrapping_add(1).max(1);
        let fgen = state.fog_gen;
        let checked = &mut state.fog_checked_gen;
        let next = &mut state.fog_next_vec;
        for a in state
            .decals
            .iter()
            .filter_map(|d| d.owner)
            .chain(state.models.iter().filter_map(|m| m.owner))
            .chain(state.effects.iter().filter_map(|e| e.owner))
            .chain(state.extrusions.iter().filter_map(|e| e.owner))
        {
            let idx = a as usize;
            if idx < n && checked[idx] != fgen {
                checked[idx] = fgen;
                next[idx] = !crate::ui::fog::drawn(&battle, a);
            }
        }
        if state.fog_next_vec != state.fog_hidden_vec {
            std::mem::swap(&mut state.fog_hidden_vec, &mut state.fog_next_vec);
            state.decals_dirty = true;
        }
    }
    for m in &mut state.models {
        let show = (!m.nightonly || is_night)
            && !m.owner.is_some_and(|a| state.fog_hidden_vec.get(a as usize).copied().unwrap_or(false));
        if show != m.visible {
            m.visible = show;
            spawn.commands.entity(m.entity).insert(if show { Visibility::Inherited } else { Visibility::Hidden });
        }
    }
    let dt = if battle.paused { 0.0 } else { time.delta_secs() * battle.speed };
    let particle_dt = state.particle_clock.advance(battle.world.tick, crate::session::tick_fraction(&battle), battle.paused, dt);
    state.step(dt, particle_dt, &frame, &mut spawn, &mut transforms);
    state.flush_pending(&frame, &mut spawn);
    let t3 = Instant::now();
    let quads = state.draw(&battle, cam_frustum.as_ref(), &trailers, &mut spawn, &mut transforms);
    let t4 = Instant::now();
    for (k, d) in [t1 - t0, t2 - t1, t3 - t2, t4 - t3].into_iter().enumerate() {
        stats.phases[k] += d.as_secs_f32() * 1e6;
    }
    state.first_frame = false;
    let micros = started.elapsed().as_secs_f32() * 1e6;
    stats.effects = state.effects.len();
    stats.quads = quads;
    stats.tracers = state.tracers.len();
    stats.micros = micros;
    stats.peak_micros = stats.peak_micros.max(micros);
    stats.frames += 1;
    stats.total += micros;
    stats.average_micros = stats.total / stats.frames as f32;
    // AA_BEVY_FX_STATS=1: the frame cost of effects every 2 s (measurement).
    let phases = stats.phases;
    let w = &mut stats.window;
    w.0 += micros;
    w.1 += 1;
    w.2 = w.2.max(micros);
    w.3 += time.delta_secs();
    if w.3 >= 2.0 {
        if fx_stats {
            let shooting = battle.world.actors.iter().filter(|a| a.alive && !a.removed && a.activity == Activity::Attacking).count();
            let mut trails = 0;
            let mut emitting = 0;
            for e in &state.effects {
                if let ListKind::Projectile(_) = e.list {
                    trails += 1;
                    emitting += usize::from(e.player.age < e.player.emit_until);
                }
            }
            info!("fx lifetimes: tick {} flights {} trails {trails} emitting {emitting} wrecks {} models {} pending {}",
                battle.world.tick, state.flights.len(), state.wrecks.len(), state.models.len(), state.pending_spawns.len());
            // Object animations (recoil) started in the last 2 s, by name.
            let mut recent: Vec<&str> = object_animations.0.values().filter(|(_, t)| battle.world.time - *t < 2.0).map(|(n, _)| n.as_str()).collect();
            recent.sort_unstable();
            recent.dedup();
            let recent_count = object_animations.0.values().filter(|(_, t)| battle.world.time - *t < 2.0).count();
            info!(
                "fx stats: {:.0} us/frame average (scan {:.0}, events {:.0}, step {:.0}, draw {:.0}), {:.0} us peak over {} frames; {} effects, {} quads, {} tracers, {} decals, {} attacking actors, {} alive actors, {} object animations started {:?}",
                w.0 / w.1.max(1) as f32,
                phases[0] / w.1.max(1) as f32,
                phases[1] / w.1.max(1) as f32,
                phases[2] / w.1.max(1) as f32,
                phases[3] / w.1.max(1) as f32,
                w.2,
                w.1,
                state.effects.len(),
                quads,
                state.tracers.len(),
                state.decals.len(),
                shooting,
                battle.world.actors.iter().filter(|a| a.alive && !a.removed).count(),
                recent_count,
                recent
            );
        }
        *w = (0.0, 0, 0.0, 0.0);
        stats.phases = [0.0; 4];
    }
}

/// The loader cache key of a model (animated bakes apart from still loads).
fn model_key(path: &str, animated: bool) -> String {
    let p = path.to_ascii_lowercase();
    if animated { format!("anim:{p}") } else { p }
}

/// The model effects played as animated models (the client's particle
/// extractor leaves them to the model pipeline).
fn animated_model(key: &str) -> bool {
    key.starts_with("deathdebris/")
        || key.starts_with("flags/")
        || key.starts_with("specialops/")
        || key.starts_with("waypoints/")
        || key.starts_with("parachute/")
        || key.starts_with("transportunits/")
        || key == "construction/construction.nif"
        || key == "construction/deconstruction.nif"
        || key == "markers/recruitrallypoint.nif"
}

#[cfg(test)]
mod state_stop_tests {
    use super::*;

    #[test]
    fn parallel_actor_scan_preserves_changed_slot_order_and_supply_visibility() {
        let data = aa_play::GameData {
            defs: vec![aa_play::Def { health: 100., ..Default::default() }, Default::default()],
            ..Default::default()
        };
        let mut world = World::empty(Arc::new(data), Default::default(), 1);
        world.spawn_actor(0, None, Vec3::ZERO, 0.);
        let first = world.actors[0].clone();
        let n = 2051;
        world.actors.resize(n, first);
        for (i, a) in world.actors.iter_mut().enumerate() {
            a.id = i as ActorId;
        }
        let mut seen = vec![true; n];
        seen[1] = false;
        world.actors[2].removed = true;
        world.actors[512].activity = Activity::Moving;
        world.actors[1025].health = 75.;
        world.actors[1026].retained = true;
        world.actors[1111].def = 1;
        world.actors[1700].kingdom = Some(0);
        world.books.actor_mut(1700).out_of_supply = true;
        world.books.actor_mut(1701).out_of_supply = true;
        world.actors[n - 1].alive = false;
        let rules = data::ActorFx { health: vec![Fxc::default()], stop_moving: vec![Fxc::default()], ..Default::default() };
        let unbuilt = HashMap::from([(1540, PendingBuild::Unpacking)]);
        let scan = ActorScan {
            world: &world, supply_told: &[false], defs: &[Some(Arc::new(rules))], def_masks: &[(1 << 1) | (1 << 7)],
            seen: &seen, states: &vec![0; n], moving: &vec![false; n], health: &vec![1.; n],
        };
        for workers in [1, 4] {
            let mut changes = vec![true; n + 10];
            rayon::ThreadPoolBuilder::new().num_threads(workers).build().unwrap().install(|| scan.collect(&mut changes, &unbuilt));
            let rows = changes.iter().enumerate().filter_map(|(i, changed)| changed.then_some(i)).collect::<Vec<_>>();
            assert_eq!(rows, [1, 2, 512, 1025, 1026, 1111, 1540, 1701, 2050]);
        }
    }

    #[test]
    fn particle_time_follows_playback_debt_stalls_pause_and_state_entry() {
        let mut clock = ParticleClock::default();
        let tick = aa_play::DT;
        assert_eq!(clock.advance(320, 0.0, false, 0.01), 0.01);
        assert_eq!(clock.advance(320, 0.0, false, 4.0), 0.0);
        let dt = clock.advance(324, 0.5, false, 2.0);
        assert_eq!(dt, 4.5 * tick);
        assert_eq!(clock.elapsed(dt, Some(324.0 * tick)), 0.5 * tick);
        assert_eq!(clock.elapsed(dt, None), dt);
        assert_eq!(clock.advance(324, 0.25, false, 1.0), 0.0);
        assert_eq!(clock.advance(324, 0.5, false, 1.0), 0.0);
        assert_eq!(clock.advance(324, 0.5, true, 4.0), 0.0);
        assert_eq!(clock.advance(325, 0.0, false, 0.0), 0.5 * tick);
        assert_eq!(clock.advance(325, 1.0, false, 2.0), tick);
        assert_eq!(clock.advance(326, 0.0, false, 2.0), 0.0);
    }

    #[test]
    fn moving_on_first_draw_restores_dust_without_engine_start_or_bursts() {
        let mut tables = FxTables::default();
        tables.vfx.insert("dust".into(), VfxDef { permanent: true, ..Default::default() });
        let mut f = create("", "dust", "SELF");
        assert!(lasting_self_vfx(&f, &tables));
        f.duration = 1.0;
        assert!(!lasting_self_vfx(&f, &tables));
        f.duration = 0.0;
        f.kind = "PLAY_SFX".into();
        assert!(!lasting_self_vfx(&f, &tables));
    }

    #[test]
    fn a_single_projector_keeps_its_four_sheet_beam_and_real_coverage() {
        let color = Vec4::new(0.204, 0.2, 0.188, 0.7);
        let beam = Quad::billboard(&View::default(), Vec3::ZERO, 1., 0., color, 0, 2 + 4);
        let mut sheets = [beam; 8];
        lamp_overlap(&mut sheets, 1);
        assert!(sheets.iter().all(|q| q.blend == 2 + 4 && q.color == color.to_array()));
    }

    #[test]
    fn paired_headlights_share_beam_overlap_but_each_bulb_has_three_full_sheets() {
        let bulb = Quad::billboard(&View::default(), Vec3::ZERO, 1., 0., Vec4::new(0.26, 0.26, 0.13, 0.19), 0, 2);
        let beam = Quad { blend: 2 + 4, color: [0.204, 0.2, 0.188, 0.7], ..bulb };
        let mut lamp = [beam; 11];
        lamp[..3].fill(bulb);
        lamp_overlap(&mut lamp, 2);
        assert!(lamp[..3].iter().all(|q| q.blend == 2 + 3 && q.color == [0.26, 0.26, 0.13, 1.0]));
        assert!(lamp[3..].iter().all(|q| q.blend == 2 + 8 && q.color == beam.color));
        let mut tail = [bulb; 2];
        lamp_overlap(&mut tail, 2);
        assert!(tail.iter().all(|q| q.blend == 2 + 2 && q.color[3] == 1.0));
    }

    #[test]
    fn trailer_fixtures_are_permanent_attached_night_models_only() {
        let mut tables = FxTables::default();
        tables.vfx.insert("lamp".into(), VfxDef {
            category: "VFXMODEL".into(), permanent: true, nightonly: true, ..Default::default()
        });
        let mut f = create("", "lamp", "SELF");
        assert!(night_fixture(&f, &tables).is_some());
        f.attached = false;
        assert!(night_fixture(&f, &tables).is_none());
        f.attached = true;
        f.duration = 2.0;
        assert!(night_fixture(&f, &tables).is_none());
        f.duration = 0.0;
        tables.vfx.get_mut("lamp").unwrap().nightonly = false;
        assert!(night_fixture(&f, &tables).is_none());
    }

    #[test]
    #[ignore = "requires the original actor definitions and trailer NIFs"]
    fn infantry_trailers_draw_both_tail_lights_on_their_own_sockets() {
        let root = reconstruction_root().unwrap();
        let mut sources = aa_play::data::Sources::open(root.parent().unwrap()).unwrap();
        let catalog = aa_rules::actors::ActorCatalog::load_v14(&mut sources.files).unwrap();
        let trucks = ["rus", "ger", "gbr", "usa", "jpn"].map(|id| format!("{id}_truck_infantry"));
        let tables = data::extract(&catalog, &trucks);
        let assets = root.join("assets/original/Data");
        let models = [tables.vfx["taillight_01"].model.clone()];
        let nif: &'static NifTable = Box::leak(Box::new(extract::build(&assets, &models, std::env::temp_dir())));
        let mut bones = bones::Bones::new(None, assets);
        let turn = Mat4::from_rotation_translation(Quat::from_rotation_y(1.4), Vec3::new(30., 1., -40.));
        for truck in trucks {
            let mut mounts = trailer_fixtures(&tables, nif, &mut bones, 0, &truck);
            assert_eq!(mounts.len(), 2, "{truck}");
            assert!(mounts[0].0.w_axis.distance(mounts[1].0.w_axis) > 0.1);
            let mut quads = Vec::new();
            for (socket, player) in &mut mounts {
                player.set_placement(turn * *socket);
                player.render(&View::default(), &mut quads, MAX_QUADS);
                assert!(player.origin().distance(turn.transform_point3(socket.w_axis.truncate())) < 1e-4);
            }
            assert_eq!(quads.len(), 4);
            assert!(quads.iter().all(|q| q.blend == 2 && q.color[0] > q.color[1]));
        }
    }

    fn fixture_decal() -> Decal {
        Decal {
            uploaded: None,
            geometry: Default::default(), center: Vec3::ZERO, size: 1.0, angle: 0.0, nightonly: true, mount: None, layer: 0,
            texture: String::new(), lit: false, order: 0, color: [1.0; 3],
            additive: false, age: 0.0, duration: f32::INFINITY, fade: [0.0; 2],
            owner: Some(8), permanent: true, list: ListKind::Created, enchant: None,
        }
    }

    #[test]
    fn decal_uploads_follow_visibility_order_opacity_geometry_and_origin() {
        let mut decal = fixture_decal();
        assert!(decal.visit(true, 0));
        assert!(!decal.visit(true, 0));
        decal.age = 0.25;
        assert!(!decal.visit(true, 0));
        decal.fade[0] = 1.0;
        assert!(decal.visit(true, 0));
        assert!(!decal.visit(true, 0));
        assert!(decal.visit(true, 1));
        decal.visit(false, 0);
        assert!(decal.visit(true, 1));
        decal.reproject(Vec::new());
        assert!(decal.visit(true, 1));
        assert!(fixture_decal().visit(true, 1));
        let stamp = BatchStamp::new(3, Vec3::X);
        assert_ne!(stamp, BatchStamp::new(2, Vec3::X));
        assert_ne!(stamp, BatchStamp::new(3, Vec3::Y));
    }

    #[test]
    fn decal_triangles_match_quad_stream_without_its_degenerate_faces() {
        use bevy::mesh::{Indices, VertexAttributeValues};
        let origin = Vec3::new(10.25, 25.5, -2500.0);
        let mut decals = [fixture_decal(), fixture_decal()];
        let mut source = Vec::new();
        for (i, d) in decals.iter_mut().enumerate() {
            d.layer = i as u16 + 2;
            d.additive = i == 1;
            d.fade[0] = 1.0;
            d.age = 0.25 * (i + 1) as f32;
            d.color = [1.0, 0.5, 0.2 * i as f32];
            // Terrain rows extend along negative render Z.
            let verts = decal::build(Vec3::new(2.0 + i as f32, 0.0, -1.5), 2.0, 0.31, 1.0, &|x, z| 0.5 * x + z);
            assert!(!verts.is_empty());
            d.reproject(verts.clone());
            source.push(verts);
        }
        let order = [1usize, 0];
        let mut old = Vec::new();
        for &i in &order {
            let d = &decals[i];
            for tri in source[i].chunks_exact(3) {
                old.push(Quad {
                    corners: [0, 1, 2, 2].map(|n| tri[n].pos - origin),
                    uv: [0, 1, 2, 2].map(|n| tri[n].uv),
                    color: [d.color[0], d.color[1], d.color[2], decal_alpha(d)],
                    layer: d.layer, blend: u8::from(d.additive),
                    vertex_lit: false, continues_system: false,
                });
            }
        }
        let mut mesh = render::empty_mesh();
        render::write_decals(&mut mesh, &decals, &order, origin);
        let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else { panic!() };
        let Some(VertexAttributeValues::Float32x2(params)) = mesh.attribute(Mesh::ATTRIBUTE_UV_1) else { panic!() };
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR) else { panic!() };
        let Some(Indices::U32(indices)) = mesh.indices() else { panic!() };
        assert_eq!(indices.len(), old.len() * 3);
        for (q, face) in old.iter().zip(indices.chunks_exact(3)) {
            for (k, &idx) in face.iter().enumerate() {
                let i = idx as usize;
                assert_eq!(pos[i], q.corners[k].to_array());
                assert_eq!(uv[i], q.uv[k]);
                assert_eq!(params[i], [q.layer as f32, q.blend as f32]);
                assert_eq!(colors[i], q.color);
            }
        }
        render::write_decals(&mut mesh, &decals, &[], origin);
        assert_eq!(mesh.indices().unwrap().len(), 3);
    }

    #[test]
    fn projected_headlights_follow_daylight_and_fog() {
        let mut decal = fixture_decal();
        let mut hidden = HashSet::new();
        assert!(!decal.visible(false, &hidden));
        assert!(decal.visible(true, &hidden));
        hidden.insert(8);
        assert!(!decal.visible(true, &hidden));
        hidden.clear();
        assert!(!decal.visible(false, &hidden));
        decal.nightonly = false;
        assert!(decal.visible(false, &hidden));
    }

    #[test]
    fn moving_and_turning_headlight_reprojects_on_the_terrain() {
        let initial = Mat4::from_translation(Vec3::new(10.0, 2.0, -12.0));
        let mut mount = DecalMount {
            bone: "headlight_projection_01".into(), offset: Vec3::Z, size: 3.0,
            pose: initial * Mat4::from_translation(Vec3::Z),
        };
        let ground = |x: f32, z: f32| x * 0.25 - z * 0.5;
        assert!(mount.follow(initial, 1.0, &ground).is_none());
        let moved = Mat4::from_rotation_translation(
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2), Vec3::new(31.0, 1.0, -36.0),
        );
        let verts = mount.follow(moved, 1.0, &ground).unwrap();
        assert!(!verts.is_empty());
        for v in verts {
            let offset = v.pos - Vec3::new(32.0, 0.0, -36.0);
            // Rotated +90 deg around Y: socket forward (+Z -> +X) maps to v = 0 (beam front).
            assert!((offset.z - (v.uv[0] - 0.5) * 3.0).abs() < 1e-4);
            assert!((offset.x + (v.uv[1] - 0.5) * 3.0).abs() < 1e-4);
            assert!((v.pos.y - ground(v.pos.x, v.pos.z) - 0.015).abs() < 1e-4);
        }
        assert!(mount.follow(moved, 1.0, &ground).is_none());
    }

    #[test]
    fn unpacking_dust_lights_the_vertex_before_saturation_without_changing_alpha() {
        let sun = crate::look::OriginalVars::default().sun;
        let pitch = 40.0f32.to_radians();
        let x = pitch.cos() * std::f32::consts::FRAC_1_SQRT_2;
        let back = Vec3::new(x, pitch.sin(), x);
        // Pack.nif NiColorData at 35% life and the default daytime sun.
        let source = Vec4::new(0.7803923, 0.7176471, 0.59607846, 0.7254902);
        let plain = Quad::billboard(&View::default(), Vec3::ZERO, 4., 0., source, 0, 0);
        let mut dust = plain;
        dust.vertex_lit = true;
        let mut additive = plain;
        additive.blend = 1;
        let mut quads = [dust, plain, additive];
        light_particles(&mut quads, &sun, back);
        let [r, g, b, alpha] = quads[0].color;
        assert_eq!([r, g, alpha], [1., 1., source.w]);
        assert!((b - 0.908921).abs() < 1e-5);
        assert_eq!(quads[1].color, plain.color);
        assert_eq!(quads[2].color, additive.color);
        let mut away = [dust];
        light_particles(&mut away, &sun, -back);
        assert_eq!(away[0].color, source.to_array());
    }

    #[test]
    fn particle_lighting_follows_sun_colour_and_dimmer() {
        let mut sun = crate::look::OriginalVars::default().sun;
        assert_eq!(particle_sun_tint(&sun.current(None)), [1.0; 3]);
        sun.diffuse = [0.4, 0.4, 0.7];
        sun.ambient = [0.4, 0.4, 0.7];
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
        assert!(close(particle_sun_tint(&sun), [0.72, 0.72, 1.0]));
        sun.dimmer = 0.5;
        let world = World::empty(Arc::new(aa_play::GameData::default()), Default::default(), 1);
        let mut battle = Battle::new(world, 0);
        let tint = |b: &Battle| particle_sun_tint(&sun.current(Some(b)));
        let unpaused = [0.36, 0.36, 0.63];
        battle.paused = true;
        assert!(close(tint(&battle), unpaused.map(|c| c * crate::look::vars().sun_dimmer_when_paused)));
        battle.paused = false;
        assert!(close(tint(&battle), unpaused));
    }

    #[test]
    fn construction_stop_cancels_only_the_latest_matching_model_even_while_loading() {
        let source = |actor, src, born| ModelSource { actor, src, born, ids: "bunker_construction".into(), hitch: None };
        let ready = |s: ModelSource| ModelFx {
            entity: Entity::PLACEHOLDER, owner: Some(s.actor), source: Some(s), life: None,
            list: ListKind::Construction, enchant: None, nightonly: false, visible: true, anim: None,
        };
        let waiting = |s: ModelSource| PendingSpawn {
            key: ("anim:construction.nif".into(), [0;3]), transform: Transform::default(), since: 0.0,
            use_: PendingUse::Model {
                owner: Some(s.actor), source: Some(s), life: None, list: ListKind::Construction,
                nightonly: false, enchant: None, auto_end_nonloop: false,
            },
        };
        let mut live = vec![ready(source(4, 1, 1)), ready(source(4, 2, 3)), ready(source(5, 1, 4))];
        let mut pending = vec![waiting(source(4, 1, 2)), waiting(source(5, 1, 5))];
        assert_eq!(stop_model(&mut live, &mut pending, 4, Some(1), "bunker_construction"), None);
        assert_eq!((live.len(), pending.len()), (3, 1));
        assert_eq!(stop_model(&mut live, &mut pending, 4, Some(1), "bunker_construction"), Some(Entity::PLACEHOLDER));
        assert_eq!((live.len(), pending.len()), (2, 1));
        assert!(live.iter().all(|m| m.source.as_ref().is_some_and(|s| s.src != 1 || s.actor != 4)));
        assert_eq!(stop_model(&mut live, &mut pending, 4, None, "bunker_deconstruction"), None);
        assert_eq!((live.len(), pending.len()), (2, 1));
    }

    #[test]
    fn cargo_and_construction_states_end_with_their_owners() {
        let data = aa_play::GameData { defs: vec![aa_play::Def::default()], ..Default::default() };
        let mut world = World::empty(Arc::new(data), Default::default(), 1);
        let id = world.spawn_actor(0, None, Vec3::ZERO, 0.0);
        let active = |world: &World, state| actor_state(world, &world.actors[id as usize], state);
        assert!(active(&world, "structure_normal"));
        assert!(!active(&world, "dead"));
        world.books.actor_mut(id).constructing = true;
        assert!(!active(&world, "active_construction"));
        world.books.actor_mut(id).active_construction = true;
        assert!(active(&world, "active_construction"));
        world.books.actor_mut(id).constructing = false;
        assert!(!active(&world, "active_construction"));
        world.actors[id as usize].alive = false;
        assert!(!active(&world, "structure_normal"));
        assert!(active(&world, "dead"));
        let all_bits = state_bit("structure_normal").unwrap() | state_bit("dead").unwrap() | state_bit("construction").unwrap() | state_bit("active_construction").unwrap();
        assert_eq!(eval_state_mask(&world, &world.actors[id as usize], all_bits), state_bit("dead").unwrap());
    }

    #[test]
    fn fx_part_frames_uploads_lazily_on_first_display() {
        let tri = || {
            let mut m = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::RENDER_WORLD);
            m.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
            m.insert_indices(bevy::mesh::Indices::U32(vec![0, 1, 2]));
            m
        };
        let mut meshes = Assets::<Mesh>::default();
        let part = FxPartFrames::new(vec![tri(), tri(), tri()], Handle::default());
        assert_eq!(meshes.len(), 0);
        let h0 = part.frame(0, &mut meshes).unwrap();
        assert_eq!(meshes.len(), 1);
        assert_eq!(part.frame(0, &mut meshes).unwrap().id(), h0.id());
        let h2 = part.frame(99, &mut meshes).unwrap();
        assert_ne!(h2.id(), h0.id());
        assert_eq!(meshes.len(), 2);
    }

    #[test]
    fn damage_starts_at_the_threshold_and_healing_must_pass_it() {
        assert!(health_triggered("ABSOLUTE_BELOW", 0.8, 1.0, 0.8));
        assert!(!health_triggered("ABSOLUTE_BELOW", 0.8, 0.8, 0.7));
        assert!(health_triggered("ABSOLUTE_BELOW", 0.0, 0.01, 0.0));
        assert!(!health_triggered("ABSOLUTE_ABOVE", 0.8, 0.7, 0.8));
        assert!(health_triggered("ABSOLUTE_ABOVE", 0.8, 0.8, 0.81));
        assert!(!health_triggered("RELATIVE_INCREASE", 0.25, 0.5, 0.75));
        assert!(health_triggered("RELATIVE_INCREASE", 0.25, 0.5, 0.9));
        assert!(health_triggered("RELATIVE_DECREASE", 0.25, 0.9, 0.5));
    }

    fn create(state: &str, ids: &str, at: &str) -> Fxc {
        Fxc { kind: "CREATE_VFX".into(), state: state.into(), ids: ids.into(), at: at.into(), attached: true, frequency: 1, health: -1.0, health_trigger: "ABSOLUTE_BELOW".into(), ..Default::default() }
    }

    #[test]
    fn cargo_follows_the_hitch_without_scaling_the_model() {
        let mut f = create("structure_normal", "cargo", "SELF");
        f.location = "hitch".into();
        f.translation = [0.0, -1.0, 0.0];
        let offset = cargo_hitch(&f, &VfxDef::default()).unwrap();
        let moved = Mat4::from_scale_rotation_translation(
            Vec3::splat(2.0), Quat::from_rotation_y(std::f32::consts::FRAC_PI_2), Vec3::new(42.0, 3.0, -7.0),
        );
        let pose = cargo_pose(moved, offset);
        assert!(pose.w_axis.truncate().abs_diff_eq(Vec3::new(44.0, 3.0, -7.0), 1e-5));
        assert!(pose.transform_vector3(Vec3::Z).abs_diff_eq(Vec3::X, 1e-5));
        f.attached = false;
        assert!(cargo_hitch(&f, &VfxDef::default()).is_none());
    }

    #[test]
    fn only_site_decals_can_start_on_truck_takeover() {
        let mut tables = FxTables::default();
        tables.vfx.insert("ground".into(), VfxDef { category: "VFXPROJECTEDTEXTURE".into(), ..Default::default() });
        tables.vfx.insert("mounted".into(), VfxDef { category: "VFXMODEL".into(), ..Default::default() });
        let mut effect = create("", "ground", "SELF");
        assert!(is_unpack_decal(&effect, &tables));
        effect.location = "position".into();
        assert!(is_unpack_decal(&effect, &tables));
        effect.location = "flag_ae_01".into();
        assert!(!is_unpack_decal(&effect, &tables));
        assert!(!is_unpack_decal(&create("", "ground", "TARGET_GROUND"), &tables));
        assert!(!is_unpack_decal(&create("", "mounted", "SELF"), &tables));
    }

    #[test]
    fn attached_projectile_loops_follow_the_shot_and_end_at_impact() {
        let path = FlightPath { from: Vec3::X, to: Vec3::X * 9.0, start: 10.0, end: 10.5 };
        assert_eq!(path.position(10.25), Vec3::X * 5.0);
        assert_eq!(path.position(20.0), path.to);
        assert_eq!(path.trail_life(10.0, 0.0), 0.5);
        assert_eq!(path.trail_life(10.25, 3.0), 0.25);
        assert_eq!(path.trail_life(10.0, 0.1), 0.1);
        assert_eq!(path.trail_life(11.0, 0.0), 0.0);
    }

    #[test]
    fn resuming_damage_keeps_smoke_but_does_not_replay_explosions() {
        let mut tables = FxTables::default();
        tables.vfx.insert("smoke".into(), VfxDef { permanent: true, ..Default::default() });
        tables.vfx.insert("blast".into(), VfxDef::default());
        let mut effect = create("", "smoke", "SELF");
        effect.health = 0.4;
        assert!(active_damage_vfx(&effect, &tables, 0.4));
        assert!(!active_damage_vfx(&effect, &tables, 0.41));
        effect.duration = 1.0;
        assert!(!active_damage_vfx(&effect, &tables, 0.3));
        effect.duration = 0.0;
        effect.ids = "blast".into();
        assert!(!active_damage_vfx(&effect, &tables, 0.3));
    }

    /// 0x42B8E0 / 0x42B3B0 / 0x42C5E0 on hand-made lists: chains first, the
    /// copied fields, the BELOW / ABOVE swap and the commands that get none.
    #[test]
    fn stops_follow_the_load_rules() {
        let mut vfx = std::collections::BTreeMap::new();
        vfx.insert("loop".to_owned(), VfxDef { permanent: true, ..Default::default() });
        vfx.insert("once".to_owned(), VfxDef { permanent: false, ..Default::default() });
        let mut a = create("structure_packing", "loop", "SELF");
        a.frequency = 3;
        a.delay = 0.5;
        a.health = 0.25;
        a.target_flags = "+infantry".into();
        a.chain = vec![create("", "loop", "TARGET_THING")];
        a.chain_immediate = vec![create("", "loop", "SELF")];
        let ground = create("structure_packing", "loop", "SOURCE_GROUND");
        let once = create("structure_packing", "once", "SELF");
        let mut timed = create("structure_packing", "loop", "SELF");
        timed.duration = 2.0;
        let mut relative = create("structure_packing", "loop", "SELF");
        relative.health_trigger = "RELATIVE_DECREASE".into();
        let mut above = create("structure_unpacking", "loop", "TARGET_THING");
        above.health_trigger = "ABSOLUTE_ABOVE".into();
        let enter = vec![a, ground, once, timed, relative, above];
        let mut out = Vec::new();
        state_stops(&enter, &vfx, &mut out);
        let at = |f: &Fxc| f as *const Fxc as usize;
        let made: Vec<usize> = out.iter().map(|(_, c, _)| *c).collect();
        assert_eq!(made, vec![at(&enter[0].chain_immediate[0]), at(&enter[0].chain[0]), at(&enter[0]), at(&enter[5])]);
        assert_eq!(out.iter().map(|(_, _, a)| *a).collect::<Vec<_>>(), vec![0, 1, 0, 1]);
        let s = &out[2].0;
        assert_eq!((s.kind.as_str(), s.state.as_str(), s.frequency, s.delay, s.health), ("STOP_VFX", "structure_packing", 3, 0.5, 0.25));
        assert_eq!((s.target_flags.as_str(), s.health_trigger.as_str()), ("+infantry", "ABSOLUTE_ABOVE"));
        assert_eq!(out[3].0.health_trigger, "ABSOLUTE_BELOW");
        assert!(out[0].0.state.is_empty());
    }

    /// 0x42C900: a StopVFX acts on the first CREATE_VFX of its VFX loaded
    /// before it (chains before their command), across WhenEnter then WhenLeave.
    #[test]
    fn data_stops_take_the_first_creator() {
        let mut first_enter = create("structure_packing", "pack", "SELF");
        first_enter.chain_immediate = vec![create("", "pack", "TARGET_THING")];
        let enter = vec![first_enter, create("structure_unpacking", "pack", "SELF")];
        let mut early = Fxc { kind: "STOP_VFX".into(), state: "structure_normal".into(), ids: "late".into(), ..Default::default() };
        early.chain = vec![create("", "late", "SELF")];
        let leave = vec![Fxc { kind: "STOP_VFX".into(), state: "structure_unpacking".into(), ids: "pack".into(), ..Default::default() }, early];
        let mut first = HashMap::new();
        let mut out = HashMap::new();
        for list in [&enter, &leave] {
            stop_targets(list, &mut first, &mut out);
        }
        let at = |f: &Fxc| f as *const Fxc as usize;
        assert_eq!(out.get(&at(&leave[0])), Some(&(at(&enter[0].chain_immediate[0]), 1)));
        assert_eq!(out.get(&at(&leave[1])), Some(&(at(&leave[1].chain[0]), 0)));
    }

    /// The shipped buildings (AA_GAME_ROOT): every StopVFX of their WhenLeave
    /// finds a creator, and the load-made stops are the permanent attached
    /// WhenEnter VFX, building_pack among them.
    #[test]
    fn shipped_building_state_stops() {
        let Some(root) = std::env::var_os("AA_GAME_ROOT") else {
            eprintln!("state stop test skipped: no AA_GAME_ROOT");
            return;
        };
        let mut sources = aa_play::data::Sources::open(Path::new(&root)).unwrap();
        let catalog = aa_rules::actors::ActorCatalog::load_v14(&mut sources.files).unwrap();
        let ids = ["gbr_depot_ammo".to_owned(), "gbr_airfield".to_owned()];
        let transports: Vec<_> = ["gbr", "ger", "jpn", "rus", "usa"].into_iter()
            .flat_map(|nation| [format!("{nation}_transport_water"), format!("{nation}_transport_water_hq")]).collect();
        let t = data::extract(&catalog, &ids.iter().chain(&transports).cloned().collect::<Vec<_>>());
        for id in &transports {
            let fx = &t.actors[id];
            let payload = fx.enter.iter().find(|f| f.state == "structure_normal" && f.kind == "CREATE_VFX").unwrap();
            let model = &t.vfx[&payload.ids];
            assert!(model.permanent && model.model.starts_with("effects/transportunits/"));
            assert_eq!(cargo_hitch(payload, model), Some(Vec3::ZERO));
            assert!(fx.enter.iter().any(|f| f.state == "dead" && f.kind == "STOP_VFX" && f.ids == payload.ids));
        }
        for id in &ids {
            let Some(fx) = t.actors.get(id) else { continue };
            let mut out = Vec::new();
            state_stops(&fx.enter, &t.vfx, &mut out);
            for (s, _, at) in &out {
                eprintln!("{id}: stop {} at leave of {} (AT {at})", s.ids, s.state);
            }
            let mut first = HashMap::new();
            let mut targets = HashMap::new();
            for list in [&fx.enter, &fx.leave] {
                stop_targets(list, &mut first, &mut targets);
            }
            for f in fx.leave.iter().filter(|f| f.kind == "STOP_VFX") {
                eprintln!("{id}: data stop {} at leave of {}", f.ids, f.state);
                assert!(targets.contains_key(&(f as *const Fxc as usize)), "{id}: {} has no creator", f.ids);
            }
            if id == "gbr_depot_ammo" {
                assert!(out.iter().any(|(s, _, _)| s.ids == "building_pack" && s.state == "structure_unpacking"));
                let resumed: Vec<_> = fx.health.iter().filter(|f| active_damage_vfx(f, &t, 0.4)).map(|f| f.ids.as_str()).collect();
                assert!(resumed.contains(&"smoke_oil"));
                assert!(resumed.contains(&"rising_flame"));
                assert!(resumed.iter().all(|&id| matches!(id, "smoke_oil" | "rising_flame")));
            }
        }
    }

    #[test]
    fn effect_reach_scales_across_near_mid_and_max_zoom_without_cutoff() {
        let focus = Vec3::new(150.0, 4.0, -150.0);
        // Uninitialized eye falls back to DISCARD_DISTANCE.
        let uninit = View { eye: Vec3::ZERO, ..View::default() };
        assert_eq!(effect_reach(&uninit, focus), DISCARD_DISTANCE);

        // Legacy near (zoom 0.7 -> ~109 m), mid (1.0 -> ~156 m), max (2.1 -> ~327 m).
        let legacy_tan = (crate::camera::FOV_DEG.to_radians() * 0.5).tan();
        let near = effect_reach(&View { eye: focus + Vec3::new(0.0, 70.0, 83.0), tan_half_y: legacy_tan, ..View::default() }, focus);
        let mid = effect_reach(&View { eye: focus + Vec3::new(0.0, 100.0, 119.0), tan_half_y: legacy_tan, ..View::default() }, focus);
        let max_leg = effect_reach(&View { eye: focus + Vec3::new(0.0, 210.0, 250.0), tan_half_y: legacy_tan, ..View::default() }, focus);
        assert!(near >= DISCARD_DISTANCE);
        assert!(mid >= near);
        // At Legacy max zoom (2.1), upper viewport ground lies ~370 m from focus:
        // gunfire/smoke/explosions spawned there must never be discarded at 220 m!
        assert!(max_leg > 400.0, "Legacy max zoom reach {max_leg} too small for visible upper viewport");

        // Modern wide-FOV max zoom (zoom 2.35, 55 deg FOV -> eye ~105 m, tan_half_y ~0.52):
        let modern_tan = (55.0_f32.to_radians() * 0.5).tan();
        let max_mod = effect_reach(&View { eye: focus + Vec3::new(0.0, 70.0, 78.0), tan_half_y: modern_tan, ..View::default() }, focus);
        assert!(max_mod > 300.0, "Modern max zoom reach {max_mod} too small for wide-FOV upper viewport");
    }
}
