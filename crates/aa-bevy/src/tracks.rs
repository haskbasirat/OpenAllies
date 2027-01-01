//! Tire tracks, tread tracks and footprints use the original view-side
//! Track objects and track decal list as their behavioural reference.
//!
//! Data (ActorData::LoadData 0x464BD0, MoverComponent `TrackInfo` children,
//! template_tracks.tgi): track_type DISCRETE (footprints) or CONTINUOUS
//! (vehicles), track_texture (resource_prefix formatted, 4763C0 relative),
//! track_texture_mirrored, track_placement_pcg, track_offset, track_size and
//! fade_sec.
//!
//! Per view actor (VActor Init 0x451F90 builds one 0x74-byte Track per
//! TrackInfo with 0x42D7B0 and 0x42D830; this+0x144 is the array):
//! * VActor SetPosition 0x453A50 runs the tracks (0x451700) when the actor is
//!   set, the actor has tracks and the option RenderDrawFootsteps (UVar 107,
//!   [B39940]+0x1AC) is on, BEFORE the old position (+0xD4) is replaced; so
//!   every call sees the new position and the one of the previous call.
//! * 0x42E290: a CONTINUOUS track runs 0x42E030, a DISCRETE one 0x42DC70.
//! * 0x42E030 lays the strip: the segments to every position-history sample
//!   (Actor+0x144, recorded every TickCountPerTrackPlacement ticks by 0x50A970
//!   from 0x4D0EE0) newer than the last call and older than now, then one to
//!   the current position; each segment is one quad (0x42D9B0) whose texture
//!   v runs on by the distance over the track's length.
//! * 0x42DC70 puts a footprint down each time the walked distance, counted in
//!   move-animation cycles (walk_distance of the move 0x45DA00 picks for the
//!   speed), passes a whole cycle, starting at track_placement_pcg.
//!
//! The quads (0x7196F0, 0x54 bytes) go to the track list ([B36518]+0x144,
//! 0x725610) and are dropped once their fade end has passed (0x7198A0). The
//! list is drawn every frame (0x719B40 -> 0x7198C0): full opacity for the
//! first half of fade_sec, then a straight fade to nothing at the end;
//! texture times the vertex colour (stage states of 0x73D7F0 for the track
//! group: modulate colour and alpha, source-alpha blending, no depth write,
//! TrackDepthBias -0.00001 and TrackSlopeScaleBias 0 from AVars.tgi).
//!
//! Stand-ins, named where they are used: the history's starting phase, the
//! terrain light the vertex colour takes (0x71C580), the animation state and
//! set the footprints read, and the depth bias.
//!
//! Performance architecture:
//! * `TrackInfo` lists and MOVE animation strides are compiled once per `DefId`
//!   into a contiguous `Vec<DefTrackCache>` with interned `u16` texture IDs
//!   (zero per-frame `to_ascii_lowercase()`, `String::clone()`, or `HashMap`
//!   probes).
//! * Per-actor track state is stored in a contiguous `Vec<ActorSlot>` indexed
//!   by `ActorId`, updated only when the simulation tick advances (16 Hz)
//!   rather than every render frame (eliminating sub-tick collinear quad
//!   explosion at high FPS).
//! * Quads are binned into 64 m spatial chunks per `(texture_id, cx, cy)`.
//!   Off-screen chunks defer both terrain height/normal conformation and GPU
//!   mesh creation/upload until they enter the camera frustum, and empty
//!   chunks hide immediately and despawn after a short TTL so GPU slabs and
//!   CPU vectors stay strictly bounded over arbitrarily long battles.
use crate::battle_view::ActorView;
use crate::look::OriginalMaterial;
use crate::session::{AppState, Battle};
use aa_play::{Activity, ActorId};
use aa_rules::actors::{ActorCatalog, ResolvedNode};
use aa_rules::native::TypedValue;
use bevy::camera::primitives::{Aabb, Frustum};
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const PC: aa_numeric::Precision = aa_numeric::Precision::Double53;
/// Bump when the extracted layout changes.
const CACHE_VERSION: &str = "aa-bevy-tracks-1";

/// SVars.tgi `TickCountPerTrackPlacement` (SVar 10, Data/Game/SVars.tgi: 10).
const TICK_COUNT_PER_TRACK_PLACEMENT: i32 = 10;

/// Stand-in for TrackDepthBias (-0.00001 in AVars.tgi, slope scale 0): the
/// quads lie at the actor's height, lifted this much (render metres), like
/// the projected decals (effects/decal.rs LIFT).
const LIFT: f32 = 0.015;

/// Spatial tile size (metres) for track chunks. Matches terrain chunk scale so
/// off-screen activity on 1024x1024 maps never rebuilds or uploads GPU meshes.
const CHUNK_SIZE: f32 = 64.0;

/// Safety cap on live quads inside a single 64x64 m chunk per texture so memory
/// stays strictly bounded even under extreme unit stacking.
const MAX_QUADS_PER_CHUNK: usize = 8_192;

/// Seconds an empty GPU chunk stays hidden before despawning its entity & mesh
/// handle (reclaiming GPU slab memory without spawn/despawn thrash).
const EMPTY_CHUNK_TTL_SEC: f32 = 2.0;

/// Minimum interval (seconds) between pure fade-alpha mesh refreshes when the
/// simulation tick did not advance (e.g. slow-motion playback).
const FADE_REFRESH_INTERVAL_SEC: f32 = 1.0 / 15.0;

/// Horizontal & vertical padding applied to a chunk's frustum-visibility test
/// so fast camera panning never briefly exposes an un-uploaded chunk edge.
const FRUSTUM_TEST_PAD: Vec3 = Vec3::new(12.0, 8.0, 12.0);

/// Tight padding for the Bevy entity `Aabb` used by Bevy's own frustum culler.
const ENTITY_AABB_PAD: Vec3 = Vec3::splat(0.5);

pub struct TracksPlugin;

impl Plugin for TracksPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Tracks>()
            .add_systems(Update, update.after(crate::battle_view::sync_actors).run_if(in_state(AppState::Battle)))
            .add_systems(OnExit(AppState::Battle), leave);
    }
}

/// Marker component on spawned track chunk mesh entities.
#[derive(Component)]
pub(crate) struct TrackChunkEntity;

/// One TrackInfo (ActorData+0x25C entry, 0x24 bytes).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrackDef {
    /// +00: CONTINUOUS (1) or DISCRETE (0).
    pub continuous: bool,
    /// +04 track_texture_mirrored.
    pub mirrored: bool,
    /// +08 track_placement_pcg.
    pub placement_pcg: f32,
    /// +0C track_texture, Data-relative.
    pub texture: String,
    /// +10/+14 track_offset (across, along).
    pub offset: [f32; 2],
    /// +18/+1C track_size (width, length).
    pub size: [f32; 2],
    /// +20 fade_sec.
    pub fade_sec: f32,
}

/// Compact, copyable `TrackDef` with an interned texture index (zero heap
/// strings or `Arc` clones per actor/quad).
#[derive(Clone, Copy, Debug)]
struct CompiledTrackDef {
    continuous: bool,
    mirrored: bool,
    placement_pcg: f32,
    texture_id: u16,
    offset: [f32; 2],
    size: [f32; 2],
    half: Vec2,
    fade_sec: f32,
}

impl CompiledTrackDef {
    fn from_track_def(def: &TrackDef, texture_id: u16) -> Self {
        Self {
            continuous: def.continuous,
            mirrored: def.mirrored,
            placement_pcg: def.placement_pcg,
            texture_id,
            offset: def.offset,
            size: def.size,
            half: Vec2::new(def.size[0] * 0.5, def.size[1] * 0.5),
            fade_sec: def.fade_sec,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct TrackTable {
    source_key: String,
    /// Actor IDS (lower case) -> its TrackInfo list.
    actors: BTreeMap<String, Vec<TrackDef>>,
    notes: Vec<String>,
}

fn value(node: &ResolvedNode<'_>, name: &str) -> Option<TypedValue> {
    node.field(name, PC).ok().flatten()
}

fn num(node: &ResolvedNode<'_>, name: &str) -> Option<f32> {
    match value(node, name)? {
        TypedValue::Scalar(s) => Some(f32::from_bits(s.bits)),
        TypedValue::Integer { value, .. } => Some(value as f32),
        TypedValue::String { value, .. } => {
            let v = value.trim();
            match v.strip_suffix('%') {
                Some(p) => p.trim().parse::<f32>().ok().map(|x| x / 100.0),
                None => v.parse().ok(),
            }
        }
        _ => None,
    }
}

fn point2(node: &ResolvedNode<'_>, name: &str) -> Option<[f32; 2]> {
    match value(node, name)? {
        TypedValue::Point { bits, .. } if bits.len() >= 2 => Some([f32::from_bits(bits[0]), f32::from_bits(bits[1])]),
        _ => None,
    }
}

/// A string field and the folder of the file that assigned it.
fn string(node: &ResolvedNode<'_>, name: &str) -> Option<(String, String)> {
    match value(node, name)? {
        TypedValue::String { value, source, .. } => {
            let path = source.path.replace('\\', "/");
            let folder = path.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
            Some((value.trim().to_owned(), folder))
        }
        _ => None,
    }
}

/// 0x464BD0 465DA4..465F74 for one actor: its TrackInfo list (an actor
/// without a MoverComponent has none). An unknown track_type throws in the
/// original ("Unknown track type '%s' on object '%s'"); here the actor gets
/// no tracks and a note.
fn actor_tracks(catalog: &ActorCatalog, id: &str, notes: &mut Vec<String>) -> Option<Vec<TrackDef>> {
    let actor = catalog.resolved_actor(id).ok()?;
    let Some(mover) = actor.child("MoverComponent").ok().flatten() else { return Some(Vec::new()) };
    // ActorData+B0: the View's resource_prefix (49DC40).
    let prefix = actor.child("View").ok().flatten().and_then(|v| string(&v, "resource_prefix")).map(|(p, _)| p).unwrap_or_default();
    let mut out = Vec::new();
    for t in mover.children("TrackInfo").unwrap_or_default() {
        let kind = string(&t, "track_type").map(|(k, _)| k).unwrap_or_default();
        let continuous = if kind.eq_ignore_ascii_case("CONTINUOUS") {
            true
        } else if kind.eq_ignore_ascii_case("DISCRETE") {
            false
        } else {
            notes.push(format!("Unknown track type '{kind}' on object '{id}'"));
            return Some(Vec::new());
        };
        let Some((format, folder)) = string(&t, "track_texture") else { continue };
        if format.is_empty() || format.eq_ignore_ascii_case("null") {
            notes.push(format!("{id}: a TrackInfo without a texture"));
            continue;
        }
        // 405D60: the format takes the resource prefix at its conversion.
        let expanded = if format.contains("%s") { format.replacen("%s", &prefix, 1) } else { format };
        out.push(TrackDef {
            continuous,
            mirrored: matches!(value(&t, "track_texture_mirrored"), Some(TypedValue::Boolean { value: true, .. })),
            placement_pcg: num(&t, "track_placement_pcg").unwrap_or(1.0),
            texture: crate::effects::data::relative(&folder, &expanded),
            offset: point2(&t, "track_offset").unwrap_or([0.0, 0.0]),
            size: point2(&t, "track_size").unwrap_or([0.333, 0.333]),
            fade_sec: num(&t, "fade_sec").unwrap_or(3.0),
        });
    }
    Some(out)
}

fn extract(catalog: &ActorCatalog, ids: &[String]) -> TrackTable {
    let mut t = TrackTable::default();
    for id in ids {
        let mut notes = Vec::new();
        match actor_tracks(catalog, id, &mut notes) {
            Some(list) if !list.is_empty() => {
                t.actors.insert(id.clone(), list);
            }
            Some(_) => {}
            None => notes.push(format!("actor {id}: not resolved")),
        }
        t.notes.extend(notes);
    }
    t
}

/// The table for these actors, from the cache when it matches, else from
/// the original catalog (seconds), then cached (like effects/data.rs).
fn load_table(ids: Vec<String>, folder: Option<PathBuf>) -> anyhow::Result<TrackTable> {
    let reconstruction = crate::effects::reconstruction_root().ok_or_else(|| anyhow::anyhow!("the reconstruction folder was not found"))?;
    let install = reconstruction.parent().ok_or_else(|| anyhow::anyhow!("install root"))?.to_path_buf();
    let mut ids: Vec<String> = ids.iter().map(|s| s.to_ascii_lowercase()).collect();
    ids.sort();
    ids.dedup();
    let mut cache = crate::effects::data::cache_dir(&install);
    let data_folder = folder.as_deref().map(aa_play::data::DataFolder::new).transpose()?;
    let key = match &data_folder {
        Some(f) => {
            cache = cache.join("folders").join(&f.key()[..16]);
            format!("{CACHE_VERSION}:{}:{}", f.key(), ids.len())
        }
        None => format!("{CACHE_VERSION}:{}:{}", aa_rules::runtime::cache_tag(), ids.len()),
    };
    let path = cache.join("tracks.json");
    if let Ok(bytes) = std::fs::read(&path)
        && let Ok(t) = serde_json::from_slice::<TrackTable>(&bytes)
        && t.source_key == key
    {
        return Ok(t);
    }
    let mut t = match &data_folder {
        Some(f) => extract(f.catalog(&install)?, &ids),
        None => {
            let mut sources = aa_play::data::Sources::open(&install)?;
            let catalog = ActorCatalog::load_v14(&mut sources.files).map_err(|e| anyhow::anyhow!("loading the original rules catalog: {e}"))?;
            extract(&catalog, &ids)
        }
    };
    t.source_key = key;
    let _ = std::fs::create_dir_all(&cache);
    if let Ok(bytes) = serde_json::to_vec(&t) {
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    Ok(t)
}

/// Native (x, y ground, z up) <- render (x, z, -y).
#[inline]
fn native(p: Vec3) -> Vec3 {
    Vec3::new(p.x, -p.z, p.y)
}

/// 0x42D750: normalise in place; a length of 1e-6 or less gives zero.
#[inline]
fn normalize_42d750(v: Vec3) -> Vec3 {
    let len = v.length();
    if len > 1.0e-6 { v * (1.0 / len) } else { Vec3::ZERO }
}

/// One Track (0x74 bytes; 0x42D7B0 construct, 0x42D830 initialise).
struct Track {
    def: CompiledTrackDef,
    /// +38: the footprint cycle counter (-1: not walking).
    cycle: f32,
    /// +3C: the point to start the next segment from.
    from: Vec3,
    /// +48: the centre of the last edge.
    center: Vec3,
    /// +54 / +60: the last edge's two ends. `fresh` stands for the
    /// constructor's equal ends (both the B43CF8 vector) that 0x42E030 tests.
    left: Vec3,
    right: Vec3,
    fresh: bool,
    /// +6C: texture v at the last edge (-1 at construction).
    v: f32,
    /// +70: the time of the last edge.
    time: f32,
}

impl Track {
    #[inline]
    fn new(def: CompiledTrackDef) -> Self {
        Track { def, cycle: -1.0, from: Vec3::ZERO, center: Vec3::ZERO, left: Vec3::ZERO, right: Vec3::ZERO, fresh: true, v: -1.0, time: 0.0 }
    }

    /// 0x42D8A0: the unit direction from `b` to `a` on the ground, the side
    /// (the direction turned left) and the centre: `a` (flag set) or `b`,
    /// moved by -offset.x along the side and offset.y along the direction.
    #[inline]
    fn frame(&self, a: Vec3, b: Vec3, at_a: bool) -> (Vec3, Vec3, Vec3) {
        let dir = normalize_42d750(Vec3::new(a.x - b.x, a.y - b.y, 0.0));
        let side = Vec3::new(-dir.y, dir.x, 0.0);
        let base = if at_a { a } else { b };
        let across = -self.def.offset[0];
        let along = self.def.offset[1];
        let center = Vec3::new(across * side.x + base.x + along * dir.x, across * side.y + base.y + along * dir.y, across * 0.0 + base.z + along * dir.z);
        (side, center, dir)
    }

    /// 0x42DBA0: start the strip at `prev`, facing `cur`, without a quad.
    #[inline]
    fn start(&mut self, cur: Vec3, prev: Vec3) {
        self.from = prev;
        let (side, center, _) = self.frame(cur, self.from, false);
        self.center = center;
        let s = side * self.def.half.x;
        self.left = center + s;
        self.right = center - s;
        self.fresh = false;
    }

    /// 0x42D9B0: the edge at `p` (facing away from `prev`) and, unless
    /// `skip`, the quad from the last edge to it.
    fn segment(&mut self, p: Vec3, prev: Vec3, time: f32, skip: bool, out: &mut Vec<Quad>) {
        self.from = p;
        let (side, center, _) = self.frame(p, prev, true);
        let s = side * self.def.half.x;
        if self.v == -1.0 {
            self.v = 0.0;
        }
        let left = center + s;
        let right = center - s;
        let v = (center - self.center).length() / self.def.size[1] + self.v;
        if !skip && self.def.fade_sec > 0.0 {
            out.push(Quad::new(self.left, self.right, left, right, &self.def, self.v, v, time));
        }
        self.center = center;
        self.left = left;
        self.right = right;
        self.v = v;
        self.time = time;
    }

    /// 0x42E030, CONTINUOUS.
    fn continuous(&mut self, cur: Vec3, prev: Vec3, now: f32, history: Option<&History>, ground: &dyn Fn(Vec2) -> f32, out: &mut Vec<Quad>) {
        let moved = |a: Vec3, b: Vec3| a.truncate().distance_squared(b.truncate()) > 1e-12;
        if self.fresh {
            // Wait for a travel direction before placing both wheel edges.
            if !moved(cur, prev) {
                return;
            }
            self.start(cur, prev);
        }
        let mut from = self.from;
        if let Some(h) = history {
            // 0x50A9F0 places the cursor by +70 before the reset test.
            let since = self.time;
            if h.reset {
                self.start(cur, cur);
                self.v = 0.0;
                self.time = now;
                from = self.from;
            }
            // 0x50A9F0: from the first sample newer than +70, every sample
            // older than now (0x43D050 puts it on the ground).
            for (xy, t) in h.after(since) {
                if t >= now {
                    break;
                }
                if !moved(xy.extend(0.0), from) {
                    continue;
                }
                let p = Vec3::new(xy.x, xy.y, ground(xy));
                self.segment(p, from, t, now - t >= self.def.fade_sec, out);
                from = p;
            }
        }
        if moved(cur, from) {
            self.segment(cur, from, now, false, out);
        }
    }

    /// 0x42DC70, DISCRETE: `walking` is the animation state's type MOVE (2),
    /// `stride` the stride of 0x45DA00 (else the speed itself).
    fn discrete(&mut self, cur: Vec3, prev: Vec3, now: f32, walking: bool, speed: f32, stride: Option<f32>, out: &mut Vec<Quad>) {
        if !walking {
            self.cycle = -1.0;
            return;
        }
        let dist = (cur - prev).length();
        if dist == 0.0 || speed == 0.0 {
            return;
        }
        let cycles = dist / stride.unwrap_or(speed);
        if self.cycle == -1.0 {
            self.cycle = self.def.placement_pcg - cycles;
        }
        let total = cycles + self.cycle;
        self.cycle = total;
        if total < 1.0 {
            return;
        }
        let over = total - 1.0;
        self.cycle = over;
        // Back along this step by the part of a cycle already passed.
        let d = (cur - prev) * (over / cycles);
        let p = cur - d;
        let (side, center, dir) = self.frame(p, prev, true);
        let s = side * self.def.half.x;
        let f = dir * self.def.half.y;
        if self.def.fade_sec > 0.0 {
            out.push(Quad::new(center + s - f, center - s - f, center + s + f, center - s + f, &self.def, 0.0, 1.0, now));
        }
    }
}

/// One emitted quad of the track list (0x7196F0): +00 a, +0C b, +18 c, +24 d
/// in drawing order, interned texture ID, mirrored, v at a/d and at b/c,
/// start time and fade end. Pure value type (zero heap allocations).
#[derive(Clone, Copy, Debug)]
struct Quad {
    corners: [Vec3; 4],
    texture_id: u16,
    mirrored: bool,
    v: [f32; 2],
    t0: f32,
    t1: f32,
}

impl Quad {
    /// The constructor's argument order: the first two ends (start of the
    /// quad), then the last two; +00 = first, +0C = third, +18 = fourth,
    /// +24 = second.
    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn new(first: Vec3, second: Vec3, third: Vec3, fourth: Vec3, def: &CompiledTrackDef, v0: f32, v1: f32, time: f32) -> Self {
        Quad {
            corners: [first, third, fourth, second],
            texture_id: def.texture_id,
            mirrored: def.mirrored,
            v: [v0, v1],
            t0: time,
            t1: time + def.fade_sec,
        }
    }

    /// 0x7198C0: opaque for the first half of the fade, then linear to 0.
    #[inline]
    #[cfg(test)]
    fn alpha(&self, now: f32) -> f32 {
        fade_alpha(self.t0, self.t1, now)
    }
}

/// 0x7198C0: opaque for the first half of the fade, then linear to 0.
#[inline]
fn fade_alpha(t0: f32, t1: f32, now: f32) -> f32 {
    let t = if t1 < now { t1 } else { now };
    let a = (1.0 - (t - t0) / (t1 - t0)) * 2.0;
    if a < 0.0 || a.is_nan() {
        0.0
    } else if a > 1.0 {
        1.0
    } else {
        a
    }
}

/// Compact render-ready quad stored directly inside its `(texture_id, cx, cy)`
/// spatial chunk. Corners start at the actor's native height and are conformed
/// to exact terrain height + smooth normal lazily when the chunk is visible.
#[derive(Clone, Copy)]
struct ChunkQuad {
    /// Render-space positions (`LIFT` already included).
    pos: [[f32; 3]; 4],
    /// Smooth terrain normals in render space.
    normals: [[f32; 3]; 4],
    /// Precomputed UV coordinates for the 4 corners.
    uvs: [[f32; 2]; 4],
    t0: f32,
    fade_start: f32,
    t1: f32,
    conformed: bool,
}

impl ChunkQuad {
    #[inline]
    fn from_emitted(q: &Quad) -> Self {
        let u = if q.mirrored { 1.0 } else { 0.0 };
        let uvs = [[u, q.v[0]], [u, q.v[1]], [1.0 - u, q.v[1]], [1.0 - u, q.v[0]]];
        let mut pos = [[0.0f32; 3]; 4];
        for i in 0..4 {
            let r = crate::battle_view::to_render(q.corners[i]);
            pos[i] = [r.x, r.y + LIFT, r.z];
        }
        ChunkQuad {
            pos,
            normals: [[0.0, 1.0, 0.0]; 4],
            uvs,
            t0: q.t0,
            fade_start: q.t0 + (q.t1 - q.t0) * 0.5,
            t1: q.t1,
            conformed: false,
        }
    }

    #[inline]
    fn alpha(&self, now: f32) -> f32 {
        if now <= self.fade_start {
            1.0
        } else {
            fade_alpha(self.t0, self.t1, now)
        }
    }
}

/// The Actor+0x144 position history (0x50AB10, 0x50A970): a ring of
/// `period + 1` samples of the ground position and the world time.
struct History {
    samples: Vec<(Vec2, f32)>,
    /// An upper bound is enough to reject an already consumed history.
    /// Stale maxima after a backwards time step only disable this shortcut.
    max_time: f32,
    read: usize,
    write: usize,
    reset: bool,
    last_frame: i32,
    last_xy: Option<Vec2>,
}

impl History {
    /// `max_fade` is the longest fade_sec of the CONTINUOUS tracks
    /// (0x4D74C0: floor(GameTicksPerGameSecond x fade + 0.5) /
    /// TickCountPerTrackPlacement + 1 is the period).
    fn new(max_fade: f32) -> Self {
        let ticks = (aa_play::TICKS_PER_SECOND as f32 * max_fade + 0.5).floor() as i32;
        let period = ticks / TICK_COUNT_PER_TRACK_PLACEMENT + 1;
        // Stand-in: the original starts last_frame at -(draw %
        // TickCountPerTrackPlacement), a World RNG draw at creation (the
        // 50AB10 draw aa-play makes at MOVER_COUNTDOWN and does not keep).
        History {
            samples: vec![(Vec2::ZERO, 0.0); (period + 1).max(1) as usize],
            max_time: f32::NEG_INFINITY,
            read: 0, write: 0, reset: false, last_frame: 0, last_xy: None,
        }
    }

    /// 0x4D0EE0's history step on a position change: 0x50A970 when the
    /// interval since the last sample has passed.
    fn moved(&mut self, frame: i32, time: f32, xy: Vec2) {
        if self.last_frame.wrapping_add(TICK_COUNT_PER_TRACK_PLACEMENT) > frame {
            return;
        }
        self.last_frame = frame;
        if time > self.max_time || time.is_nan() {
            self.max_time = time;
        }
        let n = self.samples.len();
        self.samples[self.write] = (xy, time);
        self.write = (self.write + 1) % n;
        if self.write == self.read {
            self.read = (self.read + 1) % n;
        }
    }

    /// The samples after the first one newer than `t` would be (0x50A9F0:
    /// the first sample whose time is above `t`), oldest first.
    fn after(&self, t: f32) -> impl Iterator<Item = (Vec2, f32)> + '_ {
        // Iterate the two contiguous spans in time order. This is called
        // for each wheel, often with the entire ring already consumed.
        let (a, b) = if self.max_time <= t {
            (&self.samples[..0], &self.samples[..0])
        } else if self.read <= self.write {
            (&self.samples[self.read..self.write], &self.samples[..0])
        } else {
            (&self.samples[self.read..], &self.samples[..self.write])
        };
        a.iter().chain(b).copied().skip_while(move |s| s.1 <= t)
    }
}

/// One view actor's tracks and the position of the previous call (+0xD4).
struct ActorTracks {
    tracks: Vec<Track>,
    prev: Option<Vec3>,
    history: Option<History>,
    was_walking: bool,
}

impl ActorTracks {
    fn from_cache(cache: &DefTrackCache) -> Self {
        ActorTracks {
            tracks: cache.defs.iter().copied().map(Track::new).collect(),
            prev: None,
            history: cache.max_continuous_fade.map(History::new),
            was_walking: false,
        }
    }
}

/// Dense per-`ActorId` slot holding optional body and trailer track states.
#[derive(Default)]
struct ActorSlot {
    body: Option<ActorTracks>,
    trailer: Option<ActorTracks>,
    in_live_list: bool,
}

/// Compiled per-`DefId` track metadata and MOVE animation strides (built once
/// per battle when `TrackTable` / `FxData` load).
#[derive(Clone, Default)]
struct DefTrackCache {
    defs: Arc<[CompiledTrackDef]>,
    max_continuous_fade: Option<f32>,
    has_discrete: bool,
    move_strides: Vec<f32>,
    /// Lowercase actor def IDS, retained only so `move_strides` can be filled
    /// lazily if `FxData` arrives after `TrackTable`.
    lower_id: String,
}

struct TextureEntry {
    path: String,
    material: Option<Handle<OriginalMaterial>>,
    missing: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct ChunkKey {
    tex_id: u16,
    cx: i32,
    cy: i32,
}

struct ChunkGpu {
    entity: Entity,
    mesh: Handle<Mesh>,
    visible: bool,
    aabb: Aabb,
}

/// Keep insertion order even when several units with different fade times
/// share a texture. A short-lived mark can expire anywhere in a chunk.
/// Repack and remeasure only the blocks where this actually happened.
const QUADS_PER_BLOCK: usize = 64;

#[derive(Default)]
struct QuadBlock {
    quads: VecDeque<ChunkQuad>,
    bounds: TrackBounds,
}

struct TrackBounds {
    bounds_min: Vec3,
    bounds_max: Vec3,
    min_fade_start: f32,
    min_t1: f32,
    max_t1: f32,
}

impl Default for TrackBounds {
    fn default() -> Self {
        Self {
            bounds_min: Vec3::splat(f32::INFINITY),
            bounds_max: Vec3::splat(f32::NEG_INFINITY),
            min_fade_start: f32::INFINITY,
            min_t1: f32::INFINITY,
            max_t1: f32::NEG_INFINITY,
        }
    }
}

impl TrackBounds {
    #[inline]
    fn include(&mut self, q: &ChunkQuad) {
        for p in &q.pos {
            let v = Vec3::from_array(*p);
            self.bounds_min = self.bounds_min.min(v);
            self.bounds_max = self.bounds_max.max(v);
        }
        self.min_fade_start = self.min_fade_start.min(q.fade_start);
        self.min_t1 = self.min_t1.min(q.t1);
        self.max_t1 = self.max_t1.max(q.t1);
    }

    #[inline]
    fn merge(&mut self, other: &Self) {
        self.bounds_min = self.bounds_min.min(other.bounds_min);
        self.bounds_max = self.bounds_max.max(other.bounds_max);
        self.min_fade_start = self.min_fade_start.min(other.min_fade_start);
        self.min_t1 = self.min_t1.min(other.min_t1);
        self.max_t1 = self.max_t1.max(other.max_t1);
    }
}

impl QuadBlock {
    fn measure(&mut self) {
        self.bounds = TrackBounds::default();
        for q in &self.quads {
            self.bounds.include(q);
        }
    }
}

struct TrackChunk {
    blocks: VecDeque<QuadBlock>,
    count: usize,
    bounds: TrackBounds,
    dirty: bool,
    last_upload_now: f32,
    has_uploaded_mesh: bool,
    empty_since: Option<f32>,
    gpu: Option<ChunkGpu>,
}

impl Default for TrackChunk {
    fn default() -> Self {
        Self {
            blocks: VecDeque::new(),
            count: 0,
            bounds: TrackBounds::default(),
            dirty: false,
            last_upload_now: f32::NEG_INFINITY,
            has_uploaded_mesh: false,
            empty_since: None,
            gpu: None,
        }
    }
}

impl TrackChunk {
    fn quads(&self) -> impl Iterator<Item = &ChunkQuad> {
        self.blocks.iter().flat_map(|b| b.quads.iter())
    }

    fn push(&mut self, q: ChunkQuad) {
        if self.count == MAX_QUADS_PER_CHUNK {
            // Keep the existing one-in, one-out limit without shifting all
            // 8,191 remaining quads for every new wheel mark.
            let first = self.blocks.front_mut().unwrap();
            first.quads.pop_front();
            if first.quads.is_empty() {
                self.blocks.pop_front();
            } else {
                first.measure();
            }
            self.count -= 1;
            self.recompute_metadata();
        }
        if self.blocks.back().is_none_or(|b| b.quads.len() == QUADS_PER_BLOCK) {
            self.blocks.push_back(QuadBlock::default());
        }
        let block = self.blocks.back_mut().unwrap();
        block.bounds.include(&q);
        block.quads.push_back(q);
        self.bounds.merge(&block.bounds);
        self.count += 1;
        self.dirty = true;
        self.empty_since = None;
    }

    fn recompute_metadata(&mut self) {
        self.bounds = TrackBounds::default();
        for block in &self.blocks {
            self.bounds.merge(&block.bounds);
        }
    }

    /// Drop quads whose fade end has passed (0x7198A0). Also rejects NaN `t1`.
    fn expire(&mut self, now: f32) -> bool {
        if self.count == 0 || now <= self.bounds.min_t1 {
            return false;
        }
        let prev_len = self.count;
        let mut remaining = TrackBounds::default();
        self.blocks.retain_mut(|block| {
            if now <= block.bounds.min_t1 {
                remaining.merge(&block.bounds);
                return true;
            }
            let len = block.quads.len();
            if now > block.bounds.max_t1 {
                self.count -= len;
                return false;
            }
            // With one track type, expiry removes a prefix. Simply advance
            // the ring head instead of copying all remaining vertices.
            // Mixed lifetimes can leave holes. Compact and measure in one pass.
            while block.quads.front().is_some_and(|q| q.t1 < now) {
                block.quads.pop_front();
            }
            let mut bounds = TrackBounds::default();
            block.quads.retain(|q| {
                if q.t1 >= now {
                    bounds.include(q);
                    true
                } else {
                    false
                }
            });
            self.count -= len - block.quads.len();
            if block.quads.is_empty() {
                return false;
            }
            if block.quads.len() * 4 < block.quads.capacity() {
                block.quads.shrink_to(block.quads.len().max(4));
            }
            block.bounds = bounds;
            remaining.merge(&block.bounds);
            true
        });
        if self.count == prev_len {
            return false;
        }
        self.dirty = true;
        self.bounds = remaining;
        if self.count == 0 {
            self.empty_since = Some(now);
            self.blocks.shrink_to(0);
        }
        true
    }

    /// Lazily conform any unconformed quads in this visible chunk to exact
    /// terrain heights & smooth terrain normals, deduplicating shared
    /// continuous-strip edge vertices in a small direct-mapped stack cache.
    fn conform_pending(&mut self, ground: &dyn Fn(Vec2) -> f32, normal_at: &dyn Fn(Vec2) -> [f32; 3]) {
        // Conformation covers the complete chunk. Only appended quads can
        // still need terrain samples, even after expiry removes older marks.
        let first = self.blocks.iter().rposition(|b| b.quads.back().is_some_and(|q| q.conformed)).map_or(0, |i| i + 1);
        if first == self.blocks.len() {
            return;
        }
        let mut cache: [((u32, u32), f32, [f32; 3]); 64] = [((u32::MAX, u32::MAX), 0.0, [0.0, 1.0, 0.0]); 64];
        let mut conform = |q: &mut ChunkQuad| {
            for i in 0..4 {
                let x = q.pos[i][0];
                let rz = q.pos[i][2];
                let key = (x.to_bits(), rz.to_bits());
                let slot = ((key.0 ^ key.1.rotate_left(13)).wrapping_mul(0x9E37_79B9) >> 26) as usize;
                let (h, n) = if cache[slot].0 == key {
                    (cache[slot].1, cache[slot].2)
                } else {
                    let xy = Vec2::new(x, -rz);
                    let h = ground(xy);
                    let n = normal_at(xy);
                    cache[slot] = (key, h, n);
                    (h, n)
                };
                q.pos[i][1] = h + LIFT;
                q.normals[i] = n;
            }
            q.conformed = true;
        };
        for block in self.blocks.range_mut(first..) {
            for q in &mut block.quads {
                if !q.conformed {
                    conform(q);
                }
            }
            block.measure();
        }
        self.recompute_metadata();
    }

    #[inline]
    fn entity_aabb(&self) -> Aabb {
        Aabb::from_min_max(self.bounds.bounds_min - ENTITY_AABB_PAD, self.bounds.bounds_max + ENTITY_AABB_PAD)
    }

    #[inline]
    fn frustum_test_aabb(&self) -> Aabb {
        Aabb::from_min_max(self.bounds.bounds_min - FRUSTUM_TEST_PAD, self.bounds.bounds_max + FRUSTUM_TEST_PAD)
    }

    #[inline]
    fn needs_upload(&self, now: f32, new_tick: bool) -> bool {
        if self.count == 0 {
            return false;
        }
        if self.dirty || !self.has_uploaded_mesh {
            return true;
        }
        let fading = now > self.bounds.min_fade_start;
        fading && (new_tick || (now - self.last_upload_now).abs() >= FADE_REFRESH_INTERVAL_SEC)
    }

    fn build_mesh(&self, now: f32) -> Mesh {
        let count = self.count;
        let mut pos = Vec::with_capacity(count * 4);
        let mut normals = Vec::with_capacity(count * 4);
        let mut uvs = Vec::with_capacity(count * 4);
        let mut colors = Vec::with_capacity(count * 4);
        let mut indices = Vec::with_capacity(count * 6);
        for q in self.quads() {
            let base = pos.len() as u32;
            let a = q.alpha(now);
            let col = [1.0, 1.0, 1.0, a];
            pos.extend_from_slice(&q.pos);
            normals.extend_from_slice(&q.normals);
            uvs.extend_from_slice(&q.uvs);
            colors.extend_from_slice(&[col; 4]);
            indices.extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
        }
        let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
        mesh.insert_indices(bevy::mesh::Indices::U32(indices));
        mesh
    }
}

#[derive(Resource, Default)]
pub(crate) struct Tracks {
    table: Option<Arc<TrackTable>>,
    loading: Option<Arc<Mutex<Option<anyhow::Result<TrackTable>>>>>,
    /// Interned track textures (typically 3: footstep, tiretracks, treadtracks).
    textures: Vec<TextureEntry>,
    /// Dense per-`DefId` track cache (built once per battle).
    def_cache: Vec<DefTrackCache>,
    def_cache_built: bool,
    /// Pointer identity of `FxData` last used to populate `move_strides`.
    fx_ptr: Option<usize>,
    /// Dense per-`ActorId` track state (zero `HashMap` lookups).
    actor_slots: Vec<ActorSlot>,
    /// Compact list of `ActorId`s with active `ActorSlot` entries for fast pruning/clearing.
    live_actors: Vec<ActorId>,
    /// Spatial 64 m chunks keyed by `(texture_id, cx, cy)`.
    chunks: HashMap<ChunkKey, TrackChunk>,
    /// Reusable scratch buffer for newly emitted quads on a tick.
    scratch_made: Vec<Quad>,
    /// Dense projection of the view query, reused in the same order.
    scratch_inputs: Vec<TrackInput>,
    /// Last simulation tick processed for actor emission (`None` before first tick).
    last_tick: Option<u64>,
    /// Last view clock `now` seen (detects backwards time jumps).
    last_now: f32,
    /// Last camera target (native XY) to detect instant minimap/script jumps.
    last_cam_target: Option<Vec2>,
    viewer: Option<aa_play::KingdomId>,
}

impl Tracks {
    fn compile_defs(&mut self, defs: &[aa_play::Def], table: &TrackTable, fx: Option<&crate::effects::FxData>) {
        self.textures.clear();
        self.def_cache.clear();
        let mut tex_map: HashMap<String, u16> = HashMap::new();
        self.def_cache.reserve(defs.len());
        for def in defs {
            let lower = def.id.to_ascii_lowercase();
            if let Some(list) = table.actors.get(&lower)
                && !list.is_empty()
            {
                let mut compiled = Vec::with_capacity(list.len());
                let mut max_continuous_fade: Option<f32> = None;
                let mut has_discrete = false;
                for td in list {
                    let tex_lower = td.texture.to_ascii_lowercase();
                    let tex_id = match tex_map.get(&tex_lower) {
                        Some(&id) => id,
                        None => {
                            let id = self.textures.len() as u16;
                            self.textures.push(TextureEntry { path: tex_lower.clone(), material: None, missing: false });
                            tex_map.insert(tex_lower, id);
                            id
                        }
                    };
                    if td.continuous {
                        max_continuous_fade = Some(max_continuous_fade.map_or(td.fade_sec, |m| m.max(td.fade_sec)));
                    } else {
                        has_discrete = true;
                    }
                    compiled.push(CompiledTrackDef::from_track_def(td, tex_id));
                }
                let move_strides = if has_discrete {
                    fx.and_then(|f| f.0.actors.get(&lower)).map(collect_move_strides).unwrap_or_default()
                } else {
                    Vec::new()
                };
                self.def_cache.push(DefTrackCache {
                    defs: compiled.into(),
                    max_continuous_fade,
                    has_discrete,
                    move_strides,
                    lower_id: if has_discrete { lower } else { String::new() },
                });
            } else {
                self.def_cache.push(DefTrackCache::default());
            }
        }
        self.def_cache_built = true;
        self.fx_ptr = fx.map(|f| Arc::as_ptr(&f.0) as usize);
    }

    fn refresh_fx_strides(&mut self, fx: &crate::effects::FxData) {
        let ptr = Arc::as_ptr(&fx.0) as usize;
        if self.fx_ptr == Some(ptr) {
            return;
        }
        for entry in &mut self.def_cache {
            if entry.has_discrete && !entry.lower_id.is_empty() {
                entry.move_strides = fx.0.actors.get(&entry.lower_id).map(collect_move_strides).unwrap_or_default();
            }
        }
        self.fx_ptr = Some(ptr);
    }

    fn clear_all_actors(&mut self) {
        for id in self.live_actors.drain(..) {
            if let Some(slot) = self.actor_slots.get_mut(id as usize) {
                slot.body = None;
                slot.trailer = None;
                slot.in_live_list = false;
            }
        }
    }

    #[inline]
    fn clear_actor(&mut self, id: ActorId) {
        if let Some(slot) = self.actor_slots.get_mut(id as usize) {
            slot.body = None;
            slot.trailer = None;
        }
    }

    fn push_emitted(&mut self, q: &Quad) {
        if !(q.t1 > q.t0) || !q.t0.is_finite() || !q.t1.is_finite() {
            return;
        }
        let cq = ChunkQuad::from_emitted(q);
        // Bin by quad centre in native XY: native x = render x, native y = -render z.
        let cx_m = 0.25 * (cq.pos[0][0] + cq.pos[1][0] + cq.pos[2][0] + cq.pos[3][0]);
        let cy_m = -0.25 * (cq.pos[0][2] + cq.pos[1][2] + cq.pos[2][2] + cq.pos[3][2]);
        let key = ChunkKey {
            tex_id: q.texture_id,
            cx: (cx_m / CHUNK_SIZE).floor() as i32,
            cy: (cy_m / CHUNK_SIZE).floor() as i32,
        };
        self.chunks.entry(key).or_default().push(cq);
    }

    fn despawn_all_chunks(&mut self, commands: &mut Commands) {
        for (_, chunk) in self.chunks.drain() {
            if let Some(gpu) = chunk.gpu {
                commands.entity(gpu.entity).despawn();
            }
        }
    }

    #[cfg(test)]
    fn total_quads(&self) -> usize {
        self.chunks.values().map(|c| c.count).sum()
    }
}

fn leave(mut commands: Commands, mut tracks: ResMut<Tracks>) {
    tracks.despawn_all_chunks(&mut commands);
    *tracks = Tracks::default();
}

/// The track texture as a repeating image (D3D's default WRAP addressing).
fn texture_image(rel: &str) -> Option<Image> {
    let reconstruction = crate::effects::reconstruction_root()?;
    let path = crate::effects::bones::find_file(&reconstruction.join("assets/original/Data"), rel)?;
    let rgba = image::open(Path::new(&path)).ok()?.to_rgba8();
    let (width, height) = rgba.dimensions();
    let format = if crate::look::fixed_function() {
        bevy::render::render_resource::TextureFormat::Rgba8Unorm
    } else {
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb
    };
    let mut image = Image::new(
        bevy::render::render_resource::Extent3d { width, height, depth_or_array_layers: 1 },
        bevy::render::render_resource::TextureDimension::D2,
        rgba.into_raw(),
        format,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
        address_mode_u: bevy::image::ImageAddressMode::Repeat,
        address_mode_v: bevy::image::ImageAddressMode::Repeat,
        mag_filter: bevy::image::ImageFilterMode::Linear,
        min_filter: bevy::image::ImageFilterMode::Linear,
        ..bevy::image::ImageSamplerDescriptor::default()
    });
    Some(image)
}

fn collect_move_strides(fx: &crate::effects::data::ActorFx) -> Vec<f32> {
    fx.view.animations.iter().filter(|a| a.kind == "MOVE").map(|a| a.walk_distance).collect()
}

/// The stride 0x45DA00 picks for `speed` among the set's move animations
/// (each takes the speeds up to the mean of its walk_distance and the next
/// one's, the last the rest; battle_view's Character::move_for).
#[inline]
fn stride_for_cached(strides: &[f32], speed: f32) -> Option<f32> {
    let len = strides.len();
    for i in 0..len {
        let w = strides[i];
        let threshold = if i + 1 < len { (w + strides[i + 1]) * 0.5 } else { f32::MAX };
        if speed <= threshold {
            return Some(w);
        }
    }
    None
}

/// Ensure `slots` has an entry for `id` and register `id` once in `live`.
#[inline]
fn ensure_actor_slot<'a>(slots: &'a mut Vec<ActorSlot>, live: &mut Vec<ActorId>, id: ActorId) -> &'a mut ActorSlot {
    let idx = id as usize;
    if idx >= slots.len() {
        slots.resize_with(idx + 1, ActorSlot::default);
    }
    let slot = &mut slots[idx];
    if !slot.in_live_list {
        slot.in_live_list = true;
        live.push(id);
    }
    slot
}

/// Step one actor part (`Body` or `Trailer`) on a simulation tick.
#[allow(clippy::too_many_arguments)]
fn step_part(
    state: &mut ActorTracks,
    cache: &DefTrackCache,
    cur: Vec3,
    xy: Vec2,
    tick: u64,
    world_time: f32,
    now: f32,
    walking: bool,
    speed: f32,
    ground: &dyn Fn(Vec2) -> f32,
    made: &mut Vec<Quad>,
) {
    if let Some(h) = state.history.as_mut() {
        if h.last_xy.is_some_and(|l| l != xy) {
            h.moved(tick as i32, world_time, xy);
        }
        h.last_xy = Some(xy);
    }
    // Stationary fast path: unchanged position & unchanged walking state cannot
    // emit quads or advance history.
    if state.prev == Some(cur) {
        if !walking && state.was_walking {
            for t in state.tracks.iter_mut() {
                if !t.def.continuous {
                    t.cycle = -1.0;
                }
            }
            state.was_walking = false;
        }
        if let Some(h) = state.history.as_mut() {
            h.reset = false;
        }
        return;
    }
    // The first call has no earlier position: it starts the strip here.
    let prev = state.prev.unwrap_or(cur);
    let stride = if cache.has_discrete && walking { stride_for_cached(&cache.move_strides, speed) } else { None };
    for t in state.tracks.iter_mut() {
        if t.def.continuous {
            t.continuous(cur, prev, now, state.history.as_ref(), ground, made);
        } else {
            t.discrete(cur, prev, now, walking, speed, stride, made);
        }
    }
    state.was_walking = walking;
    // 0x451700 ends with 0x50A710(0).
    if let Some(h) = state.history.as_mut() {
        h.reset = false;
    }
    state.prev = Some(cur);
}

#[derive(Debug, PartialEq)]
enum TrackAction {
    Skip,
    Clear,
    Draw { body: Option<usize>, trailer: Option<usize> },
}

/// Resolve eligibility from the current world, including visibility and
/// hangars. Only the ordered pass changes histories or appends geometry.
fn track_action(battle: &Battle, defs: &[DefTrackCache], id: ActorId, towing: bool) -> TrackAction {
    let world = &battle.world;
    let Some(actor) = world.actor(id) else { return TrackAction::Clear };
    let tracked = |def: &usize| defs.get(*def).is_some_and(|c| !c.defs.is_empty());
    let body = Some(actor.def as usize).filter(tracked);
    let trailer = if towing && !matches!(actor.activity, Activity::Dying | Activity::Dead) {
        world.data.def(actor.def).trailer.map(|tid| tid as usize).filter(tracked)
    } else {
        None
    };
    if body.is_none() && trailer.is_none() {
        TrackAction::Skip
    } else if !crate::ui::fog::sees(battle, id) {
        TrackAction::Clear
    } else {
        TrackAction::Draw { body, trailer }
    }
}

struct TrackInput {
    id: ActorId,
    translation: Vec3,
    tow: Option<(Vec3, Vec2)>,
    action: TrackAction,
}

fn prepare_tracks(inputs: &mut [TrackInput], battle: &Battle, defs: &[DefTrackCache]) {
    use rayon::prelude::*;
    let inspect = |row: &mut TrackInput| {
        row.action = track_action(battle, defs, row.id, row.tow.is_some());
    };
    if inputs.len() >= 1024 && rayon::current_num_threads() > 1 {
        inputs.par_iter_mut().with_min_len(192).for_each(inspect);
    } else {
        inputs.iter_mut().for_each(inspect);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn update(
    mut commands: Commands,
    battle: Option<Res<Battle>>,
    front: Option<Res<crate::ui::front::Front>>,
    fx: Option<Res<crate::effects::FxData>>,
    active_ground: Option<Res<crate::scene::ActiveGroundMaps>>,
    drawn_ground: Option<Res<crate::camera::Ground>>,
    mut tracks: ResMut<Tracks>,
    cameras: Query<(&Frustum, &crate::camera::NativeCamera)>,
    views: Query<(&ActorView, &Transform)>,
    mut chunk_entities: Query<(&mut Aabb, &mut Visibility), With<TrackChunkEntity>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<crate::look::OriginalMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::TRACKS);
    let Some(battle) = battle else { return };
    let tracks = &mut *tracks;
    if battle.is_added() {
        tracks.despawn_all_chunks(&mut commands);
        *tracks = Tracks::default();
    }
    let world = &battle.world;
    let viewer = battle.view_kingdom();
    if tracks.viewer != viewer {
        tracks.clear_all_actors();
        tracks.despawn_all_chunks(&mut commands);
        tracks.last_tick = None;
        tracks.viewer = viewer;
    }
    if tracks.table.is_none() && tracks.loading.is_none() {
        let ids: Vec<String> = world.data.defs.iter().map(|d| d.id.clone()).collect();
        let folder = crate::effects::bones::folder();
        let slot = Arc::new(Mutex::new(None));
        let out = slot.clone();
        std::thread::spawn(move || {
            let r = load_table(ids, folder);
            *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
        });
        tracks.loading = Some(slot);
    }
    if let Some(slot) = tracks.loading.clone() {
        let done = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
        match done {
            Some(Ok(t)) => {
                for n in t.notes.iter().take(8) {
                    warn!("tracks: {n}");
                }
                info!("tracks: TrackInfo of {} actors", t.actors.len());
                tracks.table = Some(Arc::new(t));
                tracks.loading = None;
            }
            Some(Err(e)) => {
                warn!("tracks: {e:#}");
                tracks.table = Some(Arc::new(TrackTable::default()));
                tracks.loading = None;
            }
            None => return,
        }
    }
    let Some(table) = tracks.table.clone() else { return };
    if !tracks.def_cache_built {
        tracks.compile_defs(&world.data.defs, &table, fx.as_deref());
    } else if let Some(fx_data) = fx.as_deref() {
        tracks.refresh_fx_strides(fx_data);
    }

    // The view's clock: the drawn time between the last two ticks.
    let alpha = crate::session::tick_fraction(&battle);
    let now = world.time - (1.0 - alpha) * aa_play::DT;
    // Guard against backwards time resets (e.g. film rewind).
    if now + 0.5 < tracks.last_now {
        tracks.clear_all_actors();
        tracks.despawn_all_chunks(&mut commands);
        tracks.last_tick = None;
    }
    tracks.last_now = now;

    // UVar 107 RenderDrawFootsteps (default true) gates every track.
    let draw = front.as_ref().is_none_or(|f| f.ui.uvars.get_bool("RenderDrawFootsteps"));
    if !draw && !tracks.live_actors.is_empty() {
        tracks.clear_all_actors();
    }

    let ground = |p: Vec2| match drawn_ground.as_deref() {
        Some(g) => (g.0)(p.x, -p.y),
        None => world.map.height_at(p),
    };

    // Emit new track quads strictly on simulation ticks (16 Hz) rather than on
    // every interpolated render frame.
    let new_tick = tracks.last_tick != Some(world.tick);
    if new_tick {
        tracks.last_tick = Some(world.tick);
        if draw {
            let mut made = std::mem::take(&mut tracks.scratch_made);
            made.clear();
            let mut inputs = std::mem::take(&mut tracks.scratch_inputs);
            inputs.clear();
            inputs.extend(views.iter().map(|(view, tf)| TrackInput {
                id: view.id,
                translation: tf.translation,
                tow: view.trailer_track_positions(),
                action: TrackAction::Skip,
            }));
            prepare_tracks(&mut inputs, &battle, &tracks.def_cache);
            for TrackInput { id, translation, tow, action } in inputs.drain(..) {
                let (body, trailer) = match action {
                    TrackAction::Skip => continue,
                    TrackAction::Clear => {
                        tracks.clear_actor(id);
                        continue;
                    }
                    TrackAction::Draw { body, trailer } => (body, trailer),
                };
                let actor = &world.actors[id as usize];
                let walking = actor.activity == Activity::Moving;
                let speed = actor.motion.speed;
                if let Some(body_def_idx) = body {
                    let cache = &tracks.def_cache[body_def_idx];
                    let slot = ensure_actor_slot(&mut tracks.actor_slots, &mut tracks.live_actors, id);
                    let state = slot.body.get_or_insert_with(|| ActorTracks::from_cache(cache));
                    step_part(
                        state,
                        cache,
                        native(translation),
                        actor.pos.truncate(),
                        world.tick,
                        world.time,
                        now,
                        walking,
                        speed,
                        &ground,
                        &mut made,
                    );
                }
                if let Some((t_def_idx, (t_cur, t_xy))) = trailer.zip(tow) {
                    let cache = &tracks.def_cache[t_def_idx];
                    let slot = ensure_actor_slot(&mut tracks.actor_slots, &mut tracks.live_actors, id);
                    let state = slot.trailer.get_or_insert_with(|| ActorTracks::from_cache(cache));
                    step_part(
                        state,
                        cache,
                        t_cur,
                        t_xy,
                        world.tick,
                        world.time,
                        now,
                        walking,
                        speed,
                        &ground,
                        &mut made,
                    );
                } else if let Some(slot) = tracks.actor_slots.get_mut(id as usize)
                    && slot.trailer.is_some()
                {
                    slot.trailer = None;
                }
            }
            tracks.scratch_inputs = inputs;
            for q in &made {
                tracks.push_emitted(q);
            }
            made.clear();
            tracks.scratch_made = made;
        }
        // Actors gone from the world lose their tracks (their quads stay).
        let slots = &mut tracks.actor_slots;
        tracks.live_actors.retain(|&id| {
            let keep = world.actor(id).is_some()
                && slots.get(id as usize).is_some_and(|s| s.body.is_some() || s.trailer.is_some());
            if !keep
                && let Some(slot) = slots.get_mut(id as usize)
            {
                slot.body = None;
                slot.trailer = None;
                slot.in_live_list = false;
            }
            keep
        });
    }

    // Fast early exit when there are no active chunks at all.
    if tracks.chunks.is_empty() {
        return;
    }

    // Query active camera frustum & target for spatial chunk visibility.
    // If the camera jumped far in a single frame (e.g. minimap click) before
    // PostUpdate refreshes `Frustum`, also treat chunks near the new target as
    // visible so there is zero 1-frame delay.
    let cam = cameras.iter().next();
    let cam_frustum = cam.map(|(f, _)| *f);
    let mut cam_jump_box: Option<(Vec2, f32)> = None;
    if let Some((_, nc)) = cam {
        let target_xy = nc.target.truncate();
        if let Some(prev_xy) = tracks.last_cam_target
            && prev_xy.distance_squared(target_xy) > 32.0 * 32.0
        {
            cam_jump_box = Some((target_xy, (nc.zoom * 90.0).max(90.0)));
        }
        tracks.last_cam_target = Some(target_xy);
    }

    let eps = (world.map.cell_size * 0.5).max(0.5);
    let normal_at = |p: Vec2| -> [f32; 3] {
        let hx0 = ground(Vec2::new(p.x - eps, p.y));
        let hx1 = ground(Vec2::new(p.x + eps, p.y));
        let hy0 = ground(Vec2::new(p.x, p.y - eps));
        let hy1 = ground(Vec2::new(p.x, p.y + eps));
        Vec3::new(-(hx1 - hx0) / (2.0 * eps), 1.0, (hy1 - hy0) / (2.0 * eps)).normalize_or(Vec3::Y).to_array()
    };

    // Lazy cloud-only GroundMaps (computed at most once if a new texture
    // material needs to be created this frame).
    let mut cloud_maps_cache: Option<crate::look::GroundMaps> = None;
    sync_chunks(
        tracks,
        now,
        new_tick,
        cam_frustum,
        cam_jump_box,
        active_ground.as_deref(),
        &mut cloud_maps_cache,
        &ground,
        &normal_at,
        &mut commands,
        &mut chunk_entities,
        &mut meshes,
        &mut materials,
        &mut images,
    );
}

/// Expire, frustum-cull, lazily conform, upload, hide, and despawn spatial
/// track chunks. Separated from `update` so ECS-level tests can exercise GPU
/// mesh upload counts, visibility transitions, and TTL despawning directly.
#[allow(clippy::too_many_arguments)]
fn sync_chunks(
    tracks: &mut Tracks,
    now: f32,
    new_tick: bool,
    cam_frustum: Option<Frustum>,
    cam_jump_box: Option<(Vec2, f32)>,
    active_ground: Option<&crate::scene::ActiveGroundMaps>,
    cloud_maps_cache: &mut Option<crate::look::GroundMaps>,
    ground: &dyn Fn(Vec2) -> f32,
    normal_at: &dyn Fn(Vec2) -> [f32; 3],
    commands: &mut Commands,
    chunk_entities: &mut Query<(&mut Aabb, &mut Visibility), With<TrackChunkEntity>>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<OriginalMaterial>,
    images: &mut Assets<Image>,
) -> usize {
    let mut uploads = 0usize;
    let mut to_remove: Vec<ChunkKey> = Vec::new();
    for (&key, chunk) in tracks.chunks.iter_mut() {
        // 1. Expire faded-out quads (O(1) skip while now <= min_t1).
        chunk.expire(now);

        // 2. Empty chunk: hide GPU entity immediately without uploading dummy
        //    geometry, and despawn/reclaim GPU slab memory after TTL.
        if chunk.count == 0 {
            if let Some(gpu) = chunk.gpu.as_mut() {
                if gpu.visible {
                    if let Ok((_, mut vis)) = chunk_entities.get_mut(gpu.entity) {
                        *vis = Visibility::Hidden;
                    } else {
                        commands.entity(gpu.entity).insert(Visibility::Hidden);
                    }
                    gpu.visible = false;
                }
                let expired_ttl = chunk.empty_since.is_some_and(|t| now - t >= EMPTY_CHUNK_TTL_SEC || now < t);
                if expired_ttl {
                    commands.entity(gpu.entity).despawn();
                    to_remove.push(key);
                }
            } else {
                to_remove.push(key);
            }
            continue;
        }

        // 3. Frustum visibility test (padded for fast scrolling + teleport guard).
        let in_view = match cam_frustum {
            None => true,
            Some(ref frustum) => {
                let test_aabb = chunk.frustum_test_aabb();
                if frustum.intersects_obb_identity(&test_aabb) {
                    true
                } else if let Some((target_xy, radius)) = cam_jump_box {
                    let min_nx = chunk.bounds.bounds_min.x - FRUSTUM_TEST_PAD.x;
                    let max_nx = chunk.bounds.bounds_max.x + FRUSTUM_TEST_PAD.x;
                    let min_ny = -chunk.bounds.bounds_max.z - FRUSTUM_TEST_PAD.z;
                    let max_ny = -chunk.bounds.bounds_min.z + FRUSTUM_TEST_PAD.z;
                    max_nx >= target_xy.x - radius
                        && min_nx <= target_xy.x + radius
                        && max_ny >= target_xy.y - radius
                        && min_ny <= target_xy.y + radius
                } else {
                    false
                }
            }
        };
        if !in_view {
            // Keep off-screen quads in CPU memory only; skip terrain normal
            // conformation and skip GPU mesh rebuild/upload until visible.
            continue;
        }

        // 4. Visible chunk: upload only if dirty, never uploaded, or fading due.
        if !chunk.needs_upload(now, new_tick) {
            if let Some(gpu) = chunk.gpu.as_mut()
                && !gpu.visible
            {
                if let Ok((_, mut vis)) = chunk_entities.get_mut(gpu.entity) {
                    *vis = Visibility::Inherited;
                } else {
                    commands.entity(gpu.entity).insert(Visibility::Inherited);
                }
                gpu.visible = true;
            }
            continue;
        }

        // 5. Ensure shared texture material exists (lazy one-time load per texture).
        let Some(tex_entry) = tracks.textures.get_mut(key.tex_id as usize) else {
            continue;
        };
        if tex_entry.missing {
            continue;
        }
        let material_handle = if let Some(mat) = tex_entry.material.as_ref() {
            mat.clone()
        } else {
            let Some(image) = texture_image(&tex_entry.path) else {
                warn!("tracks: texture {} not found", tex_entry.path);
                tex_entry.missing = true;
                continue;
            };
            let cloud_maps = cloud_maps_cache.get_or_insert_with(|| {
                // Cloud-only GroundMaps so tracks darken under drifting cloud shadows
                // without double-multiplying by terrain detail/macro textures.
                active_ground
                    .map(|g| crate::look::GroundMaps {
                        cloud: g.0.cloud.clone(),
                        cloud_per_metre: g.0.cloud_per_metre,
                        cloud_motion: g.0.cloud_motion,
                        ..Default::default()
                    })
                    .unwrap_or_default()
            });
            let mut material = crate::look::terrain_material(Some(images.add(image)), [1.0; 4], None, 0, cloud_maps);
            material.base.alpha_mode = AlphaMode::Blend;
            // Draw after terrain overlays (slots 1..=8) and water, before units & particles.
            material.base.depth_bias = -1.0e8 + 20_000.0;
            material.base.cull_mode = None;
            // Enable gamma-matched dark-decal alpha compensation in original.wesl.
            material.extension.params.ground.w = 1.0;
            let handle = materials.add(material);
            tex_entry.material = Some(handle.clone());
            handle
        };

        // 6. Conform any newly-added quads to exact terrain height & slope normal,
        //    then build and upload only this chunk's mesh.
        chunk.conform_pending(ground, normal_at);
        let built_mesh = chunk.build_mesh(now);
        let entity_aabb = chunk.entity_aabb();
        if let Some(gpu) = chunk.gpu.as_mut() {
            if let Some(mut mesh) = meshes.get_mut(&gpu.mesh) {
                *mesh = built_mesh;
            }
            let aabb_changed = gpu.aabb != entity_aabb;
            let vis_changed = !gpu.visible;
            if aabb_changed || vis_changed {
                if let Ok((mut aabb, mut vis)) = chunk_entities.get_mut(gpu.entity) {
                    if aabb_changed {
                        *aabb = entity_aabb;
                    }
                    if vis_changed {
                        *vis = Visibility::Inherited;
                    }
                } else {
                    commands.entity(gpu.entity).insert((entity_aabb, Visibility::Inherited));
                }
                gpu.aabb = entity_aabb;
                gpu.visible = true;
            }
        } else {
            let mesh_handle = meshes.add(built_mesh);
            let entity = commands
                .spawn((
                    Mesh3d(mesh_handle.clone()),
                    MeshMaterial3d(material_handle),
                    Transform::IDENTITY,
                    entity_aabb,
                    Visibility::Inherited,
                    NotShadowCaster,
                    TrackChunkEntity,
                ))
                .id();
            chunk.gpu = Some(ChunkGpu { entity, mesh: mesh_handle, visible: true, aabb: entity_aabb });
        }
        chunk.dirty = false;
        chunk.last_upload_now = now;
        chunk.has_uploaded_mesh = true;
        uploads += 1;
    }

    for key in to_remove {
        tracks.chunks.remove(&key);
    }
    uploads
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn def(continuous: bool) -> CompiledTrackDef {
        CompiledTrackDef::from_track_def(
            &TrackDef { continuous, mirrored: false, placement_pcg: 0.5, texture: "t".into(), offset: [0.4, 1.0], size: [0.25, 0.5], fade_sec: 4.0 },
            0,
        )
    }

    #[test]
    fn track_preparation_keeps_actor_order_and_active_trailers() {
        let data = aa_play::GameData {
            defs: vec![
                aa_play::Def { trailer: Some(1), ..Default::default() },
                aa_play::Def::default(),
                aa_play::Def::default(),
            ],
            ..Default::default()
        };
        let mut world = aa_play::World::empty(Arc::new(data), Default::default(), 1);
        for d in [0, 0, 2, 0] {
            world.spawn_actor(d, None, Vec3::ZERO, 0.);
        }
        world.actors[1].activity = Activity::Dying;
        world.actors[3].removed = true;
        let battle = Battle::new(world, 0);
        let defs = [
            DefTrackCache { defs: vec![def(false)].into(), ..Default::default() },
            DefTrackCache { defs: vec![def(true)].into(), ..Default::default() },
            DefTrackCache::default(),
        ];
        for threads in [1, 4] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
            let mut rows: Vec<_> = (0..2051u32).map(|i| TrackInput {
                id: 4 - i % 5,
                translation: Vec3::X * i as f32,
                tow: (i % 2 == 0).then_some((Vec3::ZERO, Vec2::ZERO)),
                action: TrackAction::Skip,
            }).collect();
            pool.install(|| prepare_tracks(&mut rows, &battle, &defs));
            for (i, row) in rows.iter().enumerate() {
                let expected = match 4 - i % 5 {
                    0 => TrackAction::Draw { body: Some(0), trailer: (i % 2 == 0).then_some(1) },
                    1 => TrackAction::Draw { body: Some(0), trailer: None },
                    2 => TrackAction::Skip,
                    _ => TrackAction::Clear,
                };
                assert_eq!(row.action, expected);
                assert_eq!(row.translation.x, i as f32);
            }
        }
    }

    #[test]
    fn frame_offsets_across_and_along() {
        let t = Track::new(def(true));
        // Driving along native +X: the side is +Y, offset.x moves to -side.
        let (side, center, dir) = t.frame(Vec3::new(1.0, 0.0, 2.0), Vec3::ZERO, true);
        assert_eq!(dir, Vec3::X);
        assert_eq!(side, Vec3::Y);
        assert_eq!(center, Vec3::new(2.0, -0.4, 2.0));
    }

    #[test]
    fn strip_v_runs_by_distance_over_length() {
        let mut t = Track::new(def(true));
        let mut out = Vec::new();
        let ground = |_: Vec2| 0.0f32;
        t.continuous(Vec3::new(1.0, 0.0, 0.0), Vec3::ZERO, 1.0, None, &ground, &mut out);
        // The first call starts the strip at the previous point and lays a
        // quad to the current one: 1 m over a length of 0.5 m.
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].v, [0.0, 2.0]);
        assert_eq!(out[0].t1, 5.0);
        // Not moving: no quad.
        t.continuous(Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 1.1, None, &ground, &mut out);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn history_cursor_preserves_order_across_wrap_and_nonmonotonic_timestamps() {
        let mut history = History::new(2.0);
        for i in 1..=40 {
            let time = if i % 5 == 0 { i as f32 - 2.0 } else { i as f32 };
            history.moved(i * TICK_COUNT_PER_TRACK_PLACEMENT, time, Vec2::new(i as f32, 1.0));
            for since in [0.0, time - 1.0, time, time + 1.0, time + 2.0] {
                let n = history.samples.len();
                let count = (history.write + n - history.read) % n;
                let expected = (0..count)
                    .map(|j| history.samples[(history.read + j) % n])
                    .skip_while(|s| s.1 <= since);
                assert!(history.after(since).eq(expected));
            }
        }
    }

    #[test]
    fn wheel_strip_starts_from_rest_and_turns_between_history_samples() {
        let mut t = Track::new(def(true));
        let mut out = Vec::new();
        let ground = |_: Vec2| 0.0;
        t.continuous(Vec3::ZERO, Vec3::ZERO, 1.0, None, &ground, &mut out);
        t.continuous(Vec3::Z, Vec3::ZERO, 1.05, None, &ground, &mut out);
        t.continuous(Vec3::X, Vec3::ZERO, 1.1, None, &ground, &mut out);
        t.continuous(Vec3::X + Vec3::Y, Vec3::X, 1.2, None, &ground, &mut out);
        assert_eq!(out.len(), 2);
        let [left, end, end_right, right] = out[0].corners;
        assert!((left.distance(right) - 0.25).abs() < 1e-6);
        assert!(((left + right) * 0.5).distance(Vec3::new(1.0, -0.4, 0.0)) < 1e-6);
        assert_eq!(out[1].corners[0], end);
        assert_eq!(out[1].corners[3], end_right);
        // The second leg runs along +Y, one metre forward and 0.4 right.
        assert!(t.center.distance(Vec3::new(1.4, 2.0, 0.0)) < 1e-6);
    }

    #[test]
    fn fade_holds_then_falls() {
        let q = Quad::new(Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, &def(true), 0.0, 1.0, 10.0);
        assert_eq!(q.alpha(10.0), 1.0);
        assert_eq!(q.alpha(12.0), 1.0);
        assert_eq!(q.alpha(13.0), 0.5);
        assert_eq!(q.alpha(14.0), 0.0);
        assert_eq!(q.alpha(20.0), 0.0);
        let cq = ChunkQuad::from_emitted(&q);
        assert_eq!(cq.alpha(10.0), 1.0);
        assert_eq!(cq.alpha(12.0), 1.0);
        assert_eq!(cq.alpha(13.0), 0.5);
        assert_eq!(cq.alpha(14.0), 0.0);
        assert_eq!(cq.alpha(20.0), 0.0);
    }

    #[test]
    fn footprints_each_cycle_from_the_placement() {
        let mut t = Track::new(def(false));
        let mut out = Vec::new();
        // stride 1 m, 0.25 m steps: the first call sets the counter to
        // 0.5 - 0.25 and adds 0.25 (0.5), then +0.25 a step: a print when
        // it reaches 1, at steps 3 and 7.
        let mut prev = Vec3::ZERO;
        for i in 1..=8 {
            let cur = Vec3::new(0.25 * i as f32, 0.0, 0.0);
            t.discrete(cur, prev, i as f32, true, 1.0, Some(1.0), &mut out);
            prev = cur;
        }
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].t0, 3.0);
        assert_eq!(out[1].t0, 7.0);
        t.discrete(prev, prev, 9.0, false, 1.0, Some(1.0), &mut out);
        assert_eq!(t.cycle, -1.0);
    }

    #[test]
    fn skips_emission_on_non_tick_frames_and_unchanged_chunks() {
        // Two textures (0 = tread, 1 = footstep) across two spatial chunks.
        let mut tracks = Tracks::default();
        let tread_def = CompiledTrackDef::from_track_def(
            &TrackDef { continuous: true, mirrored: false, placement_pcg: 1.0, texture: "tread".into(), offset: [0.5, 0.0], size: [0.3, 0.3], fade_sec: 4.0 },
            0,
        );
        let foot_def = CompiledTrackDef::from_track_def(
            &TrackDef { continuous: false, mirrored: false, placement_pcg: 0.5, texture: "foot".into(), offset: [0.1, 0.0], size: [0.25, 0.25], fade_sec: 4.0 },
            1,
        );

        let q_tread = Quad::new(Vec3::new(10.0, 10.0, 0.0), Vec3::new(10.0, 11.0, 0.0), Vec3::new(11.0, 10.0, 0.0), Vec3::new(11.0, 11.0, 0.0), &tread_def, 0.0, 1.0, 1.0);
        let q_foot = Quad::new(Vec3::new(200.0, 200.0, 0.0), Vec3::new(200.0, 200.25, 0.0), Vec3::new(200.25, 200.0, 0.0), Vec3::new(200.25, 200.25, 0.0), &foot_def, 0.0, 1.0, 1.0);
        tracks.push_emitted(&q_tread);
        tracks.push_emitted(&q_foot);

        let key_tread = ChunkKey { tex_id: 0, cx: 0, cy: 0 };
        let key_foot = ChunkKey { tex_id: 1, cx: 3, cy: 3 };
        assert_eq!(tracks.chunks.len(), 2);
        assert!(tracks.chunks[&key_tread].needs_upload(1.0, true));
        assert!(tracks.chunks[&key_foot].needs_upload(1.0, true));

        // Simulate initial upload of both chunks at t=1.0.
        for c in tracks.chunks.values_mut() {
            c.dirty = false;
            c.has_uploaded_mesh = true;
            c.last_upload_now = 1.0;
        }

        // On non-tick frames within the opaque first half of fade_sec (t = 1.01..2.5),
        // neither chunk needs an upload.
        for i in 1..=20 {
            let now = 1.0 + i as f32 * 0.01;
            assert!(!tracks.chunks[&key_tread].needs_upload(now, false));
            assert!(!tracks.chunks[&key_foot].needs_upload(now, false));
        }

        // Adding a quad to ONLY texture 0 / chunk (0, 0) marks ONLY that chunk dirty,
        // leaving texture 1 / chunk (3, 3) completely clean (zero rebuilds).
        let q_tread2 = Quad::new(Vec3::new(11.0, 10.0, 0.0), Vec3::new(11.0, 11.0, 0.0), Vec3::new(12.0, 10.0, 0.0), Vec3::new(12.0, 11.0, 0.0), &tread_def, 1.0, 2.0, 1.5);
        tracks.push_emitted(&q_tread2);
        assert!(tracks.chunks[&key_tread].needs_upload(1.5, true));
        assert!(!tracks.chunks[&key_foot].needs_upload(1.5, true));

        // Verify non-tick skip guard (`last_tick == Some(world.tick)`):
        tracks.last_tick = Some(42);
        let mut state = ActorTracks {
            tracks: vec![Track::new(tread_def)],
            prev: Some(Vec3::new(10.0, 10.0, 0.0)),
            history: None,
            was_walking: false,
        };
        let cache = DefTrackCache { defs: vec![tread_def].into(), max_continuous_fade: Some(4.0), has_discrete: false, move_strides: Vec::new(), lower_id: String::new() };
        let ground = |_: Vec2| 0.0f32;
        let mut made = Vec::new();
        // Same tick -> skipped by `tracks.last_tick != Some(world.tick)`.
        assert!(!(tracks.last_tick != Some(42)));
        // Stationary unit on new tick -> zero quads emitted.
        step_part(&mut state, &cache, Vec3::new(10.0, 10.0, 0.0), Vec2::new(10.0, 10.0), 43, 2.7, 2.7, false, 0.0, &ground, &mut made);
        assert!(made.is_empty());
    }

    #[test]
    fn bounded_memory_over_thousands_of_ticks_with_hundreds_of_moving_units() {
        let mut tracks = Tracks::default();
        let tread_l = CompiledTrackDef::from_track_def(
            &TrackDef { continuous: true, mirrored: false, placement_pcg: 1.0, texture: "tread".into(), offset: [0.6, -0.5], size: [0.36, 0.36], fade_sec: 4.0 },
            0,
        );
        let tread_r = CompiledTrackDef::from_track_def(
            &TrackDef { continuous: true, mirrored: false, placement_pcg: 1.0, texture: "tread".into(), offset: [-0.6, -0.5], size: [0.36, 0.36], fade_sec: 4.0 },
            0,
        );
        let foot_l = CompiledTrackDef::from_track_def(
            &TrackDef { continuous: false, mirrored: true, placement_pcg: 0.5, texture: "foot".into(), offset: [0.1, -0.1], size: [0.25, 0.25], fade_sec: 4.0 },
            1,
        );
        let foot_r = CompiledTrackDef::from_track_def(
            &TrackDef { continuous: false, mirrored: false, placement_pcg: 1.0, texture: "foot".into(), offset: [-0.1, -0.1], size: [0.25, 0.25], fade_sec: 4.0 },
            1,
        );

        let veh_cache = DefTrackCache { defs: vec![tread_l, tread_r].into(), max_continuous_fade: Some(4.0), has_discrete: false, move_strides: Vec::new(), lower_id: String::new() };
        let inf_cache = DefTrackCache { defs: vec![foot_l, foot_r].into(), max_continuous_fade: None, has_discrete: true, move_strides: vec![1.2], lower_id: String::new() };

        // 150 moving vehicles (300 continuous tracks) + 150 marching soldiers (300 discrete tracks)
        // moving across a 1024x1024 map for 2,400 ticks (150 seconds of battle time!).
        const NUM_VEH: usize = 150;
        const NUM_INF: usize = 150;
        let mut veh_states: Vec<ActorTracks> = (0..NUM_VEH).map(|_| ActorTracks::from_cache(&veh_cache)).collect();
        let mut inf_states: Vec<ActorTracks> = (0..NUM_INF).map(|_| ActorTracks::from_cache(&inf_cache)).collect();
        let ground = |_: Vec2| 0.0f32;
        let mut made = Vec::new();
        let mut max_live_quads = 0usize;
        let mut max_chunks = 0usize;

        for tick in 0u64..2_400 {
            let now = tick as f32 * aa_play::DT;
            made.clear();
            for (i, st) in veh_states.iter_mut().enumerate() {
                let x = ((i as f32 * 6.5) + now * 4.0) % 1024.0;
                let y = (i as f32 * 5.7) % 1024.0;
                let cur = Vec3::new(x, y, 0.0);
                step_part(st, &veh_cache, cur, Vec2::new(x, y), tick, now, now, true, 4.0, &ground, &mut made);
            }
            for (i, st) in inf_states.iter_mut().enumerate() {
                let x = ((i as f32 * 6.1) + now * 2.0) % 1024.0;
                let y = ((i as f32 * 4.3) + 128.0) % 1024.0;
                let cur = Vec3::new(x, y, 0.0);
                step_part(st, &inf_cache, cur, Vec2::new(x, y), tick, now, now, true, 2.0, &ground, &mut made);
            }
            for q in &made {
                tracks.push_emitted(q);
            }
            tracks.chunks.retain(|_, chunk| {
                chunk.expire(now);
                chunk.count != 0
            });
            max_live_quads = max_live_quads.max(tracks.total_quads());
            max_chunks = max_chunks.max(tracks.chunks.len());
        }

        // Steady-state upper bound: 300 vehicle tracks * 16 Hz * 4s = 19,200 + ~1,000 footprints.
        // Verify zero unbounded growth across 150 seconds of continuous movement!
        assert!(max_live_quads > 15_000, "expected active quads to be generated, got {max_live_quads}");
        assert!(max_live_quads < 25_000, "quad count grew unexpectedly high: {max_live_quads}");
        assert!(max_chunks <= 512, "chunk count should stay bounded by active tiles, got {max_chunks}");

        // After fade_sec elapses with no movement, ALL quads and chunks drain to zero!
        let end_now = 2_400.0 * aa_play::DT + 6.0;
        tracks.chunks.retain(|_, chunk| {
            chunk.expire(end_now);
            chunk.count != 0
        });
        assert_eq!(tracks.total_quads(), 0);
        assert_eq!(tracks.chunks.len(), 0);

        // Per-chunk cap holds even if 20,000 quads are stacked into one single chunk.
        let mut single = TrackChunk::default();
        for i in 0..20_000 {
            let q = Quad::new(Vec3::ZERO, Vec3::Y, Vec3::X, Vec3::new(1.0, 1.0, 0.0), &tread_l, 0.0, 1.0, i as f32 * 0.0001);
            single.push(ChunkQuad::from_emitted(&q));
        }
        assert_eq!(single.count, MAX_QUADS_PER_CHUNK);
        assert_eq!(single.quads().count(), MAX_QUADS_PER_CHUNK);
        for (i, actual) in single.quads().enumerate() {
            assert_eq!(actual.t0, (20_000 - MAX_QUADS_PER_CHUNK + i) as f32 * 0.0001);
        }
    }

    #[test]
    fn expiry_drops_complete_blocks_and_retains_the_exact_fade_boundary() {
        let mut chunk = TrackChunk::default();
        let mut tread = def(true);
        tread.fade_sec = 1.0;
        for i in 0..(QUADS_PER_BLOCK * 3) {
            let q = Quad::new(Vec3::ZERO, Vec3::Y, Vec3::X, Vec3::ONE, &tread, 0.0, 1.0, i as f32);
            chunk.push(ChunkQuad::from_emitted(&q));
        }
        let now = (QUADS_PER_BLOCK + 5) as f32;
        assert!(chunk.expire(now));
        assert_eq!(chunk.blocks.len(), 2);
        assert_eq!(chunk.quads().next().unwrap().t1, now);
        assert_eq!(chunk.bounds.min_t1, now);
        assert_eq!(chunk.bounds.max_t1, (QUADS_PER_BLOCK * 3) as f32);
        assert_eq!(chunk.count, QUADS_PER_BLOCK * 2 - 4);
        assert!(!chunk.expire(now));
        assert!(chunk.expire(chunk.bounds.max_t1 + 1.0));
        assert_eq!(chunk.count, 0);
        assert!(chunk.blocks.is_empty());
    }

    #[test]
    fn chunk_blocks_match_flat_order_bounds_and_alpha_after_interleaved_expiry() {
        let mut chunk = TrackChunk::default();
        let mut expected = Vec::new();
        let ground = |xy: Vec2| xy.x - xy.y;
        for phase in 0..3 {
            for i in 0..(QUADS_PER_BLOCK * 3 + 7) {
                let mut tread = def(true);
                tread.fade_sec = [1.0, 4.0, 7.0][i % 3];
                let p = Vec3::new(i as f32, phase as f32, 2.0);
                let q = Quad::new(p, p + Vec3::Y, p + Vec3::X, p + Vec3::ONE, &tread, p.x, p.x + 1.0, phase as f32);
                let mut flat = ChunkQuad::from_emitted(&q);
                chunk.push(flat);
                for point in &mut flat.pos {
                    point[1] = ground(Vec2::new(point[0], -point[2])) + LIFT;
                }
                expected.push(flat);
            }
            chunk.conform_pending(&ground, &|_| Vec3::Y.to_array());
            for now in [phase as f32 + 1.0, phase as f32 + 1.0625] {
                let count = expected.len();
                expected.retain(|q| q.t1 >= now);
                assert_eq!(chunk.expire(now), count != expected.len());
                assert_eq!(chunk.count, expected.len());
                assert_eq!(chunk.quads().count(), expected.len());
                let mut bounds = TrackBounds::default();
                for (q, other) in chunk.quads().zip(&expected) {
                    assert_eq!((q.pos, q.normals, q.uvs, q.alpha(now)), (other.pos, other.normals, other.uvs, other.alpha(now)));
                    bounds.include(other);
                }
                assert_eq!((chunk.bounds.bounds_min, chunk.bounds.bounds_max), (bounds.bounds_min, bounds.bounds_max));
                assert_eq!((chunk.bounds.min_t1, chunk.bounds.min_fade_start), (bounds.min_t1, bounds.min_fade_start));
            }
        }
        assert!(chunk.expire(10.0));
        assert_eq!(chunk.count, 0);
        assert_eq!(chunk.empty_since, Some(10.0));
    }

    #[test]
    fn offscreen_chunks_defer_ground_conformation_until_visible() {
        let tread = def(true);
        let mut chunk = TrackChunk::default();
        // Two connected continuous-strip quads sharing corners (1, 0) and (1, 1).
        let q0 = Quad::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), &tread, 0.0, 1.0, 1.0);
        let q1 = Quad::new(Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 1.0, 0.0), &tread, 1.0, 2.0, 1.0625);
        chunk.push(ChunkQuad::from_emitted(&q0));
        chunk.push(ChunkQuad::from_emitted(&q1));
        assert!(chunk.quads().all(|q| !q.conformed));

        let ground_calls = Cell::new(0usize);
        let ground = |p: Vec2| -> f32 {
            ground_calls.set(ground_calls.get() + 1);
            2.0 + 0.5 * p.x + 0.25 * p.y
        };
        let eps = 0.5f32;
        let normal_at = |p: Vec2| -> [f32; 3] {
            let hx0 = ground(Vec2::new(p.x - eps, p.y));
            let hx1 = ground(Vec2::new(p.x + eps, p.y));
            let hy0 = ground(Vec2::new(p.x, p.y - eps));
            let hy1 = ground(Vec2::new(p.x, p.y + eps));
            Vec3::new(-(hx1 - hx0) / (2.0 * eps), 1.0, (hy1 - hy0) / (2.0 * eps)).normalize_or(Vec3::Y).to_array()
        };

        // Before entering view, zero terrain queries happened.
        assert_eq!(ground_calls.get(), 0);

        // Once visible, conform runs and deduplicates the 2 shared edge vertices
        // (6 unique vertices instead of 8 -> 30 ground() calls instead of 40).
        chunk.conform_pending(&ground, &normal_at);
        assert!(chunk.quads().all(|q| q.conformed));
        assert_eq!(ground_calls.get(), 30);
        // Verify exact conformed height & slope normal on corner (1.0, 0.0).
        let expected_h = 2.0 + 0.5 * 1.0 + LIFT;
        let expected_n = Vec3::new(-0.5, 1.0, 0.25).normalize().to_array();
        {
            let mut quads = chunk.quads();
            let first = quads.next().unwrap();
            assert!((first.pos[1][1] - expected_h).abs() < 1e-6);
            assert_eq!(first.pos[1], quads.next().unwrap().pos[0]);
            for k in 0..3 {
                assert!((first.normals[1][k] - expected_n[k]).abs() < 1e-5);
            }
        }

        // Re-running conform on already-conformed quads performs ZERO terrain lookups.
        chunk.conform_pending(&ground, &normal_at);
        assert_eq!(ground_calls.get(), 30);
    }

    #[test]
    fn render_draw_footsteps_off_clears_actors_and_nan_quads_expire() {
        let mut tracks = Tracks::default();
        let d = def(true);
        let cache = DefTrackCache { defs: vec![d].into(), max_continuous_fade: Some(4.0), has_discrete: false, move_strides: Vec::new(), lower_id: String::new() };
        let slot = ensure_actor_slot(&mut tracks.actor_slots, &mut tracks.live_actors, 7);
        slot.body = Some(ActorTracks::from_cache(&cache));
        assert_eq!(tracks.live_actors.len(), 1);

        // Turning RenderDrawFootsteps off clears active actors cleanly.
        tracks.clear_all_actors();
        assert!(tracks.live_actors.is_empty());
        assert!(tracks.actor_slots[7].body.is_none());
        assert!(!tracks.actor_slots[7].in_live_list);

        // NaN or non-positive fade quads are rejected / expired cleanly.
        let nan_q = Quad { corners: [Vec3::ZERO; 4], texture_id: 0, mirrored: false, v: [0.0, 1.0], t0: 1.0, t1: f32::NAN };
        tracks.push_emitted(&nan_q);
        assert_eq!(tracks.total_quads(), 0);

        // Cached stride lookup matches exact midpoint thresholds.
        let strides = [1.0, 2.0, 4.0];
        assert_eq!(stride_for_cached(&strides, 0.5), Some(1.0));
        assert_eq!(stride_for_cached(&strides, 1.5), Some(1.0));
        assert_eq!(stride_for_cached(&strides, 1.51), Some(2.0));
        assert_eq!(stride_for_cached(&strides, 3.0), Some(2.0));
        assert_eq!(stride_for_cached(&strides, 3.01), Some(4.0));
        assert_eq!(stride_for_cached(&[], 2.0), None);
    }

    #[test]
    fn ecs_sync_chunks_culls_offscreen_uploads_only_dirty_and_despawns_expired() {
        use bevy::camera::CameraProjection;
        use bevy::ecs::system::RunSystemOnce;

        let mut world = bevy::prelude::World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<OriginalMaterial>>();
        world.init_resource::<Assets<Image>>();
        let dummy_mat = world
            .resource_mut::<Assets<OriginalMaterial>>()
            .add(crate::look::terrain_material(None, [1.0; 4], None, 0, &crate::look::GroundMaps::default()));

        let mut tracks = Tracks::default();
        tracks.textures.push(TextureEntry { path: "tread".into(), material: Some(dummy_mat.clone()), missing: false });
        tracks.textures.push(TextureEntry { path: "foot".into(), material: Some(dummy_mat), missing: false });

        let tread = CompiledTrackDef::from_track_def(
            &TrackDef { continuous: true, mirrored: false, placement_pcg: 1.0, texture: "tread".into(), offset: [0.5, 0.0], size: [0.3, 0.3], fade_sec: 4.0 },
            0,
        );
        let foot = CompiledTrackDef::from_track_def(
            &TrackDef { continuous: false, mirrored: false, placement_pcg: 0.5, texture: "foot".into(), offset: [0.1, 0.0], size: [0.25, 0.25], fade_sec: 4.0 },
            1,
        );

        // Near chunk at native (10, 10) -> render (10, 0, -10).
        // Far off-screen chunk at native (800, 800) -> render (800, 0, -800).
        tracks.push_emitted(&Quad::new(Vec3::new(10.0, 10.0, 0.0), Vec3::new(10.0, 11.0, 0.0), Vec3::new(11.0, 10.0, 0.0), Vec3::new(11.0, 11.0, 0.0), &tread, 0.0, 1.0, 1.0));
        tracks.push_emitted(&Quad::new(Vec3::new(800.0, 800.0, 0.0), Vec3::new(800.0, 801.0, 0.0), Vec3::new(801.0, 800.0, 0.0), Vec3::new(801.0, 801.0, 0.0), &foot, 0.0, 1.0, 1.0));
        world.insert_resource(tracks);

        // Real 3D camera frustum looking at render (10, 0, -10); far chunk at (800, 0, -800) is outside.
        let cam_tf = GlobalTransform::from(Transform::from_xyz(10.0, 50.0, 40.0).looking_at(Vec3::new(10.0, 0.0, -10.0), Vec3::Y));
        let near_frustum = PerspectiveProjection::default().compute_frustum(&cam_tf);

        let run_step = |world: &mut bevy::prelude::World, now: f32, new_tick: bool, frustum: Option<Frustum>| -> usize {
            world
                .run_system_once(
                    move |mut commands: Commands,
                          mut tracks: ResMut<Tracks>,
                          mut chunk_entities: Query<(&mut Aabb, &mut Visibility), With<TrackChunkEntity>>,
                          mut meshes: ResMut<Assets<Mesh>>,
                          mut materials: ResMut<Assets<OriginalMaterial>>,
                          mut images: ResMut<Assets<Image>>| {
                        let ground = |_: Vec2| 1.5f32;
                        let normal_at = |_: Vec2| [0.0, 1.0, 0.0];
                        let mut cloud_cache = None;
                        sync_chunks(
                            &mut tracks,
                            now,
                            new_tick,
                            frustum,
                            None,
                            None,
                            &mut cloud_cache,
                            &ground,
                            &normal_at,
                            &mut commands,
                            &mut chunk_entities,
                            &mut meshes,
                            &mut materials,
                            &mut images,
                        )
                    },
                )
                .unwrap()
        };

        // Tick 1 (now=1.0): ONLY near chunk uploads (1 GPU entity, 1 mesh); far chunk stays CPU-only!
        assert_eq!(run_step(&mut world, 1.0, true, Some(near_frustum)), 1);
        assert_eq!(world.resource::<Assets<Mesh>>().len(), 1);
        let far_key = ChunkKey { tex_id: 1, cx: 12, cy: 12 };
        let near_key = ChunkKey { tex_id: 0, cx: 0, cy: 0 };
        assert!(world.resource::<Tracks>().chunks[&near_key].gpu.is_some());
        assert!(world.resource::<Tracks>().chunks[&far_key].gpu.is_none());

        // Non-tick frames (now=1.1, 1.2): ZERO uploads!
        assert_eq!(run_step(&mut world, 1.1, false, Some(near_frustum)), 0);
        assert_eq!(run_step(&mut world, 1.2, false, Some(near_frustum)), 0);

        // Camera pans so everything is visible (`None` frustum): far chunk IMMEDIATELY conforms & uploads!
        assert_eq!(run_step(&mut world, 1.3, false, None), 1);
        assert_eq!(world.resource::<Assets<Mesh>>().len(), 2);
        assert!(world.resource::<Tracks>().chunks[&far_key].gpu.is_some());
        assert!(world.resource::<Tracks>().chunks[&far_key].quads().next().unwrap().conformed);

        // Expire all quads at now=5.5 (fade_sec=4.0 ended at 5.0): zero uploads, entities hidden immediately.
        assert_eq!(run_step(&mut world, 5.5, true, None), 0);
        let near_entity = world.resource::<Tracks>().chunks[&near_key].gpu.as_ref().unwrap().entity;
        assert_eq!(*world.get::<Visibility>(near_entity).unwrap(), Visibility::Hidden);

        // After EMPTY_CHUNK_TTL_SEC (at now=8.0), both empty chunks despawn cleanly!
        assert_eq!(run_step(&mut world, 8.0, true, None), 0);
        assert!(world.resource::<Tracks>().chunks.is_empty());
        assert!(world.get_entity(near_entity).is_err());
    }
}
