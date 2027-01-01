//! Draws the aa-play battle world: every actor with its original model, the
//! original animation clip for what it is doing, its kingdom's team colour,
//! and smooth motion between the 16 Hz ticks. Owner: lead.
//!
//! Animation frames are sampled once per (rig, clip, frame) at FRAME_RATE and
//! cached, so any number of soldiers playing the same clip share meshes.
//!
//! The original's view animation on top (effects/view.rs; effects and sound
//! owner): the ground tilt of terrain-conforming things
//! (aa_play::movement::orientation, interpolated between ticks), tank treads
//! and tires turning with the distance moved, the towed trailers of trucks
//! (KKC_VTrailer), crew equipment shown and hidden by FXC_Equipment, and the
//! buildings' aspects: the packing, unpacking and death models with their
//! own timelines and the normal model's own animation.
use crate::dots::{DotsMaterialId, DotsMeshId, DotsSceneBridge, DotsSlotId, flags as dots_flags};
use crate::effects::view::{self, AnimModel, Running, Trailer};
use crate::look::OriginalMaterial;
use crate::model_fixes::ModelFixes;
use crate::scene::{NEUTRAL_TEAM, kind, model_mesh};
use crate::session::{Battle, tick_fraction};
use crate::textures::{self, Kind};
use aa_animation::{AnimatedAsset, PlaybackMode};
use aa_assets::AssetStore;
use aa_play::{Activity, ActorId, DefClass, World};
use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::{Aabb, Frustum, Sphere};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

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

/// Dense `ActorId -> Entity` index for O(1) lookups in `apply_tints` and
/// other per-actor systems without iterating all `ActorView` entities.
#[derive(Resource, Default)]
pub struct ActorEntityMap(pub Vec<Option<Entity>>);

impl ActorEntityMap {
    #[inline]
    fn set(&mut self, id: ActorId, entity: Entity) {
        let idx = id as usize;
        if self.0.len() <= idx {
            self.0.resize(idx + 1, None);
        }
        self.0[idx] = Some(entity);
    }

    #[inline]
    fn remove(&mut self, id: ActorId) {
        if let Some(slot) = self.0.get_mut(id as usize) {
            *slot = None;
        }
    }

    #[inline]
    pub(crate) fn get(&self, id: ActorId) -> Option<Entity> {
        self.0.get(id as usize).copied().flatten()
    }
}

/// Cached per-`DefId` render/FX metadata so `sync_actors` and `corpse_sink`
/// never allocate lowercase `String` keys or probe `tables.actors` per frame.
#[derive(Clone)]
struct DefRenderMeta {
    fx: Option<Arc<crate::effects::data::ActorFx>>,
    size_height: f32,
    normal_skin: Option<String>,
    falling_model: Option<String>,
}

/// Animation sampling rate for the frame cache.
const FRAME_RATE: f32 = crate::effects::anim::RATE;

/// Activity starts in aa-play are stamped with world.time (the end of
/// the tick). Sample the elapsed fraction of that same tick as well.
/// This keeps the 20 Hz frames between 16 Hz updates, including when
/// the simulation is slowed down or paused.
fn animation_time(time: f32, alpha: f32) -> f32 {
    time + alpha * aa_play::DT
}

pub struct BattleViewPlugin;
impl Plugin for BattleViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ActorEntityMap>().init_resource::<PendingActors>();
        app.add_systems(Update, sync_actors.after(crate::session::step_battle).run_if(in_state(crate::session::AppState::Battle)));
        app.add_systems(Update, draw_ghost.after(crate::input::battle_input).run_if(in_state(crate::session::AppState::Battle)));
        app.init_resource::<ActorTints>().add_systems(
            Update,
            (
                crate::effects::publish_tints.after(crate::effects::EffectsSet),
                apply_tints
                    .after(crate::effects::publish_tints)
                    .after(crate::ui::fog::hide_unseen),
            )
                .run_if(in_state(crate::session::AppState::Battle)),
        );
        app.add_systems(OnExit(crate::session::AppState::Battle), leave_battle);
    }
}

/// Leaving a battle takes its actor views with it.
fn leave_battle(mut commands: Commands, views: Query<(Entity, &ActorView)>, mut actor_map: ResMut<ActorEntityMap>) {
    for (entity, view) in &views {
        if let Some(te) = view.look.trailer.as_ref().and_then(|t| t.entity) {
            commands.entity(te).despawn();
        }
        commands.entity(entity).despawn();
    }
    actor_map.0.clear();
}

/// Register a newly uploaded `Handle<Mesh>` into `DotsSceneBridge` while its CPU
/// vertex data is still resident in `Assets<Mesh>` (before `ExtractSchedule`).
#[inline]
fn register_mesh_dots(dots: &mut Option<&mut DotsSceneBridge>, handle: &Handle<Mesh>, meshes: &Assets<Mesh>) -> Option<DotsMeshId> {
    let d = dots.as_deref_mut()?;
    if let Some(id) = d.mesh_id(handle.id()) {
        return Some(id);
    }
    let m = meshes.get(handle)?;
    d.register_mesh(handle.id(), m)
}

#[inline]
fn register_mat_dots(dots: &mut DotsSceneBridge, handle: &Handle<OriginalMaterial>, materials: &Assets<OriginalMaterial>) -> Option<DotsMaterialId> {
    let m = materials.get(handle)?;
    Some(dots.register_original_material(handle.id(), m))
}

type Parts = Arc<Vec<(Handle<Mesh>, Handle<OriginalMaterial>)>>;

/// What the original's view animates on a model (effects/view.rs): its
/// parts in the original scene graph and the tread meshes at every
/// texture offset.
pub struct Extras {
    pub info: view::ModelInfo,
    pub treads: Vec<(usize, Arc<Vec<Handle<Mesh>>>, view::Tread)>,
}

/// Models, rigs, textures and materials loaded on first use.
#[derive(Resource)]
pub struct Library {
    store: Arc<AssetStore>,
    fixes: Arc<ModelFixes>,
    /// World::spawn_actor_inner appends an actor and never reuses its slot.
    /// Resume at the first unprocessed slot after a load-budget break.
    next_actor: usize,
    /// Lower-case original NIF path -> rig file.
    rig_files: HashMap<String, PathBuf>,
    models: HashMap<(String, [u8; 3]), Option<Parts>>,
    rigs: HashMap<(String, [u8; 3]), Option<Arc<Rig>>>,
    textures: HashMap<(String, Kind), Option<Handle<Image>>>,
    surface_maps: HashMap<AssetId<Image>, Handle<Image>>,
    extras: HashMap<String, Option<Arc<Extras>>>,
    /// Cached `0x878790` ground-slice half-extents `(half_x, half_y)` in render-local
    /// space (`x` = side / native X, `z` = forward / native -Y), computed once on model load.
    ground_extents: HashMap<String, (f32, f32)>,
    /// Cached model-space tight `Aabb` (union of all meshes) for lightweight Mode C picking proxies.
    model_aabbs: HashMap<String, Aabb>,
    /// KF clips baked on the models (the character animations a rig lacks),
    /// by model, KF, parts and the nodes held from before.
    kf: HashMap<(String, String, bool, Option<Held>), KfSlot>,
    /// When each clip baked for held nodes was last asked for.
    held_used: HashMap<(String, String, bool, Option<Held>), f32>,
    /// Blends between character animations (`blend_clip`) and when each was
    /// last asked for (unused ones are dropped with bounded LRU eviction).
    blends: HashMap<BlendKey, (KfSlot, f32)>,
    /// Last battle time when blend/held eviction ran (avoids scanning every miss).
    last_blend_prune: f32,
    /// Number of brand-new blend bakes spawned during the current frame.
    new_blends_this_frame: usize,
    /// Reusable per-frame map of actors that fired this frame.
    fired_buf: HashMap<ActorId, u32>,
    /// Cached per-`DefId` FX & render metadata (populated once when FxTables arrive).
    // A building can keep its metadata while mutating other caches. Share
    // the record so each tick avoids copying skin and falling-model paths.
    def_meta: Vec<Option<Arc<DefRenderMeta>>>,
    def_meta_tables: Option<usize>,
    /// What the bakes of a model share (`BakeBase`), shared with the loader
    /// threads.
    bases: Bases,
    /// "model|kf" and parts a loader thread was asked to read (`read_tracks`).
    tracks_asked: HashSet<(String, bool)>,
    /// Aspect models with their own timelines (buildings).
    pub animated: view::AnimatedModels,
    data_root: PathBuf,
    pub failures: Vec<String>,
    /// Per static model: each drawn part's texture path and material (the
    /// aspect skins replace the texture).
    parts_src: HashMap<(String, [u8; 3]), Arc<Vec<(Option<String>, aa_assets::Material)>>>,
    /// (model, team, skin) -> the parts' materials with that skin.
    skins: HashMap<(String, [u8; 3], String), Arc<Vec<Handle<OriginalMaterial>>>>,
    /// Def IDS -> its Character data.
    characters: HashMap<String, Arc<CharacterDef>>,
    /// Static building NIF path (lower case) -> authored `Sg`/`Sg2`/`Sgv` shadow meshes.
    shadow_models: HashMap<String, Option<Arc<Vec<(Handle<Mesh>, Vec<String>)>>>>,
    /// Deduplicated actor materials keyed by `(scenery_material_key, team)`.
    material_cache: HashMap<((Option<AssetId<Image>>, u8, bool, [u32; 3], [u32; 3], [u32; 3], u32, u32, u32), [u8; 3]), Handle<OriginalMaterial>>,
}

pub struct Rig {
    asset: AnimatedAsset,
    materials: Vec<Handle<OriginalMaterial>>,
    /// clip index -> frames -> one mesh per rig mesh.
    frames: std::sync::Mutex<HashMap<(usize, u32), Arc<Vec<Handle<Mesh>>>>>,
    idle: Option<usize>,
    moving: Option<usize>,
    attack: Option<usize>,
    deaths: Vec<usize>,
    extras: Option<Arc<Extras>>,
}

fn is_animated_node_name(name: &str) -> bool {
    const ANIMATED_TOKENS: [&str; 10] = [
        "wheel",
        "tire",
        "turret",
        "track",
        "tred",
        "bip01",
        "prop",
        "rotor",
        "barrel",
        "hitch",
    ];
    let lower = name.to_ascii_lowercase();
    ANIMATED_TOKENS.iter().any(|tok| lower.contains(tok))
}

fn can_merge_static_parts(drawn_len: usize, extras: Option<&Extras>) -> bool {
    if drawn_len <= 1 {
        return false;
    }
    let Some(e) = extras else {
        return false;
    };
    e.treads.is_empty()
        && e.info.parts.len() == drawn_len
        && !e.info.nodes.keys().any(|n| is_animated_node_name(n))
        && e.info.parts.iter().all(|p| {
            p.tread.is_none()
                && p.equipment.is_none()
                && !p.path.iter().any(|n| is_animated_node_name(n))
        })
}

impl Library {
    /// `rig_dir` is assets-cache/animation (it holds game/*.rig.json too).
    pub fn new(store: Arc<AssetStore>, rig_dir: &Path, fixes: Arc<ModelFixes>) -> Self {
        let rig_files = crate::effects::bones::rig_index(rig_dir);
        let data_root = crate::effects::reconstruction_root().map(|r| r.join("assets/original/Data")).unwrap_or_default();
        let animated = view::AnimatedModels::new(store.clone(), fixes.clone());
        Self {
            store,
            fixes,
            rig_files,
            models: HashMap::new(),
            next_actor: 0,
            rigs: HashMap::new(),
            textures: HashMap::new(),
            surface_maps: HashMap::new(),
            extras: HashMap::new(),
            ground_extents: HashMap::new(),
            model_aabbs: HashMap::new(),
            kf: HashMap::new(),
            held_used: HashMap::new(),
            blends: HashMap::new(),
            last_blend_prune: f32::NEG_INFINITY,
            new_blends_this_frame: 0,
            fired_buf: HashMap::new(),
            def_meta: Vec::new(),
            def_meta_tables: None,
            bases: Bases::default(),
            tracks_asked: HashSet::new(),
            animated,
            data_root,
            failures: Vec::new(),
            parts_src: HashMap::new(),
            skins: HashMap::new(),
            characters: HashMap::new(),
            shadow_models: HashMap::new(),
            material_cache: HashMap::new(),
        }
    }

    /// The materials of a static model's parts with an aspect skin (View
    /// Aspect `skin`, e.g. aspect_disabled's %sDisabledBase.dds): the parts
    /// textured with the normal aspect's skin take it, the others keep
    /// theirs. None until the model is loaded.
    fn skinned(&mut self, path: &str, team: [u8; 3], normal_skin: &str, skin: &str, materials: &mut Assets<OriginalMaterial>, images: &mut Assets<Image>) -> Option<Arc<Vec<Handle<OriginalMaterial>>>> {
        let key = (path.to_ascii_lowercase(), team, skin.to_ascii_lowercase());
        if let Some(s) = self.skins.get(&key) {
            return Some(s.clone());
        }
        let src = self.parts_src.get(&(key.0.clone(), team))?.clone();
        let parts = self.models.get(&(key.0.clone(), team)).cloned().flatten()?;
        let from = texture_stem(normal_skin);
        let to = texture_stem(skin);
        let mut list = Vec::with_capacity(src.len());
        for ((url, material), (_, original)) in src.iter().zip(parts.iter()) {
            let handle = match url.as_deref().filter(|u| texture_stem(u) == from) {
                Some(u) => match self.texture(&with_stem(u, &to), kind(material, team), images) {
                    Some(t) => {
                        let detail = self.surface_maps.get(&t.id()).cloned();
                        materials.add(crate::look::surface::material(material, Some(t), detail))
                    }
                    None => original.clone(),
                },
                None => original.clone(),
            };
            list.push(handle);
        }
        let list = Arc::new(list);
        self.skins.insert(key, list.clone());
        Some(list)
    }

    /// The same for an aspect model's parts (an HQ's normal aspect after it
    /// unpacked).
    fn skinned_anim(&mut self, model: &Arc<AnimModel>, team: [u8; 3], normal_skin: &str, skin: &str, materials: &mut Assets<OriginalMaterial>, images: &mut Assets<Image>) -> Arc<Vec<Handle<OriginalMaterial>>> {
        let key = (format!("anim:{:p}", Arc::as_ptr(model)), team, skin.to_ascii_lowercase());
        if let Some(s) = self.skins.get(&key) {
            return s.clone();
        }
        let from = texture_stem(normal_skin);
        let to = texture_stem(skin);
        let mut list = Vec::with_capacity(model.parts.len());
        for ((url, material), part) in model.src.iter().zip(model.parts.iter()) {
            let handle = match url.as_deref().filter(|u| texture_stem(u) == from) {
                Some(u) => match self.texture(&with_stem(u, &to), kind(material, team), images) {
                    Some(t) => {
                        let detail = self.surface_maps.get(&t.id()).cloned();
                        materials.add(crate::look::surface::material(material, Some(t), detail))
                    }
                    None => part.material.clone(),
                },
                None => part.material.clone(),
            };
            list.push(handle);
        }
        let list = Arc::new(list);
        self.skins.insert(key, list.clone());
        list
    }

    fn texture(&mut self, url: &str, kind: Kind, images: &mut Assets<Image>) -> Option<Handle<Image>> {
        let key = (url.to_owned(), kind);
        if let Some(h) = self.textures.get(&key) {
            return h.clone();
        }
        let handle = match textures::load(&self.store, url, kind) {
            Ok(image) => {
                let detail = crate::look::surface::bake(url, &image);
                let diffuse = images.add(image);
                if let Some(map) = detail {
                    self.surface_maps.insert(diffuse.id(), images.add(map));
                }
                Some(diffuse)
            }
            Err(e) => {
                self.failures.push(format!("texture {url}: {e:#}"));
                None
            }
        };
        self.textures.insert(key, handle.clone());
        handle
    }

    /// The model's view-animation data, from its original NIF (once per path).
    fn make_extras(&mut self, path: &str, meshes: &[&aa_assets::PreparedMesh], assets: &mut Assets<Mesh>, mut dots: Option<&mut DotsSceneBridge>) -> Option<Arc<Extras>> {
        let key = path.to_ascii_lowercase().replace('\\', "/");
        if let Some(e) = self.extras.get(&key) {
            return e.clone();
        }
        let nif = crate::effects::bones::find_file(&self.data_root, path).and_then(|p| std::fs::read(p).ok()).and_then(|b| aa_formats::nif::load(&b).ok());
        let extras = nif.map(|nif| {
            let info = view::model_info(&nif, meshes);
            let treads: Vec<_> = info
                .parts
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    p.tread.map(|t| {
                        let variants = view::tread_variants(meshes[i], t, assets);
                        if dots.is_some() {
                            for h in variants.iter() {
                                register_mesh_dots(&mut dots, h, assets);
                            }
                        }
                        (i, variants, t)
                    })
                })
                .collect();
            Arc::new(Extras { info, treads })
        });
        self.extras.insert(key, extras.clone());
        extras
    }

    /// Reads on a loader thread, once per model, KF and parts, the tracks of
    /// KFs a Character may switch into later (fidgets, summons, deaths), so the
    /// switch's held-node check (`held_of`) does not read them on the main
    /// thread.
    fn read_tracks(&mut self, model: &str, all_meshes: bool, kfs: Vec<String>) {
        let lower = model.to_ascii_lowercase();
        let kfs: Vec<String> = kfs.into_iter().filter(|kf| self.tracks_asked.insert((format!("{lower}|{}", kf.to_ascii_lowercase()), all_meshes))).collect();
        if kfs.is_empty() {
            return;
        }
        let (bases, store, fixes, root, model) = (self.bases.clone(), self.store.clone(), self.fixes.clone(), self.data_root.clone(), model.to_owned());
        rayon::spawn(move || {
            if let Some(base) = base_of(&bases, &store, &fixes, &root, &model, all_meshes) {
                for kf in &kfs {
                    let _ = base.tracks(kf);
                }
            }
        });
    }

    fn def_meta(&mut self, world: &World, tables: &crate::effects::data::FxTables, def_id: aa_play::DefId) -> &Arc<DefRenderMeta> {
        let ptr = tables as *const crate::effects::data::FxTables as usize;
        if self.def_meta_tables != Some(ptr) {
            self.def_meta.clear();
            self.def_meta_tables = Some(ptr);
        }
        let idx = def_id as usize;
        if self.def_meta.len() <= idx {
            self.def_meta.resize(idx + 1, None);
        }
        if self.def_meta[idx].is_none() {
            let key = world.data.def(def_id).id.to_ascii_lowercase();
            let fx = tables.actors.get(&key).cloned().map(Arc::new);
            let size_height = fx.as_deref().map_or(0.0, |f| f.size_height);
            let normal_skin = fx
                .as_deref()
                .and_then(|f| f.view.aspects.iter().find(|a| a.ids == "aspect_normal"))
                .and_then(|a| a.skin.clone());
            let falling_model = fx
                .as_deref()
                .and_then(|f| aspect_model(f, "falling"))
                .map(str::to_owned);
            self.def_meta[idx] = Some(Arc::new(DefRenderMeta {
                fx,
                size_height,
                normal_skin,
                falling_model,
            }));
        }
        self.def_meta[idx].as_ref().unwrap()
    }

    /// A character animation's KF clip baked on `model` (effects/anim.rs
    /// bake_clip) on a loader thread: None while baking, Some(None) if the
    /// clip cannot be played. `all_meshes`: the parts are every converted
    /// mesh (a rig's), else the drawn ones. `held`: nodes the KF does not
    /// drive that keep the pose they had (`held_of`), and when it is asked.
    /// Per-frame GPU `Mesh` uploads happen lazily when a frame is first drawn.
    #[allow(clippy::too_many_arguments)]
    fn kf_clip(&mut self, model: &str, kf: &str, looping: bool, all_meshes: bool, held: Option<(&Held, f32)>) -> Option<Option<Arc<KfClip>>> {
        let key = (model.to_ascii_lowercase(), kf.to_ascii_lowercase(), all_meshes, held.map(|(h, _)| h.clone()));
        if let Some((_, now)) = held {
            if !self.kf.contains_key(&key) && now - self.last_blend_prune >= BLEND_PRUNE_INTERVAL {
                // Client memory rule, not the original's: a clip baked for
                // held nodes nobody has shown for BLEND_KEEP seconds is
                // dropped with its meshes.
                let used = &self.held_used;
                self.kf.retain(|k, _| k.3.is_none() || used.get(k).is_some_and(|u| now - *u < BLEND_KEEP));
                let kept = &self.kf;
                self.held_used.retain(|k, _| kept.contains_key(k));
            }
            self.held_used.insert(key.clone(), now);
        }
        let held = held.map(|(h, _)| h);
        if !self.kf.contains_key(&key) {
            let slot = Arc::new(std::sync::Mutex::new(None));
            let out = slot.clone();
            let (bases, store, fixes, root, model, kf, held) = (self.bases.clone(), self.store.clone(), self.fixes.clone(), self.data_root.clone(), model.to_owned(), kf.to_owned(), held.cloned());
            rayon::spawn(move || {
                let decoded = (|| -> Option<KfDecoded> {
                    let base = base_of(&bases, &store, &fixes, &root, &model, all_meshes)?;
                    let clip = base.tracks(&kf)?;
                    let mut tracks = clip.0.clone();
                    if let Some(h) = &held {
                        let driven = base.driven_cached(&kf)?;
                        tracks.extend(held_tracks(&driven.nodes, h, clip.1));
                    }
                    base.bake(&tracks, clip.1, looping)
                })();
                *out.lock().unwrap() = Some(decoded);
            });
            self.kf.insert(key.clone(), KfSlot::Loading(slot));
        }
        let decoded = match self.kf.get(&key)? {
            KfSlot::Ready(c) => return Some(c.clone()),
            KfSlot::Loading(slot) => slot.lock().unwrap().take()?,
        };
        let clip = decoded.map(|(frames, duration)| Arc::new(KfClip::from_decoded(frames, duration)));
        if clip.is_none() {
            self.failures.push(format!("animation {kf} on {model} could not be baked"));
        }
        self.kf.insert(key, KfSlot::Ready(clip.clone()));
        Some(clip)
    }

    /// The blend from `from` into the KF `to` over `time` seconds, baked on
    /// `model` like `kf_clip` (None while baking, Some(None) if it cannot be
    /// played). Keyed by snapped source KF frame or quantized canonical pose so
    /// 1,000+ soldiers share a compact, bounded blend cache with lazy GPU mesh
    /// uploads instead of thrashing `Assets<Mesh>` and `r_prep`.
    #[allow(clippy::too_many_arguments)]
    fn blend_clip(&mut self, model: &str, from: &BlendFrom, to: &str, time: f32, all_meshes: bool, now: f32) -> Option<Option<Arc<KfClip>>> {
        let key = BlendKey { model: model.to_ascii_lowercase(), from: from.clone(), to: to.to_ascii_lowercase(), time: time.to_bits(), all_meshes };
        if !self.blends.contains_key(&key) {
            if self.new_blends_this_frame >= MAX_NEW_BLENDS_PER_FRAME {
                // Smoothly fall back to playing the target KF directly under
                // extreme transition bursts instead of queuing hundreds of bakes.
                return Some(None);
            }
            if now - self.last_blend_prune >= BLEND_PRUNE_INTERVAL || self.blends.len() >= MAX_CACHED_BLENDS {
                self.last_blend_prune = now;
                self.blends.retain(|_, (_, used)| now - *used < BLEND_KEEP);
                if self.blends.len() >= MAX_CACHED_BLENDS {
                    let drop_n = self.blends.len() - (MAX_CACHED_BLENDS * 3 / 4);
                    let mut oldest: Vec<(f32, BlendKey)> = self.blends.iter().map(|(k, (_, u))| (*u, k.clone())).collect();
                    oldest.sort_by(|a, b| a.0.total_cmp(&b.0));
                    for (_, k) in oldest.into_iter().take(drop_n) {
                        self.blends.remove(&k);
                    }
                }
            }
            self.new_blends_this_frame += 1;
            let slot = Arc::new(std::sync::Mutex::new(None));
            let out = slot.clone();
            let (bases, store, fixes, root, model, from, to) = (self.bases.clone(), self.store.clone(), self.fixes.clone(), self.data_root.clone(), model.to_owned(), from.clone(), to.to_owned());
            rayon::spawn(move || {
                let decoded = (|| -> Option<KfDecoded> {
                    let base = base_of(&bases, &store, &fixes, &root, &model, all_meshes)?;
                    let target = base.driven_cached(&to)?;
                    let pose = from.resolve_pose(&base)?;
                    let tracks = blend_tracks_fast(&base, &target, &pose, time);
                    base.bake(&tracks, time, false)
                })();
                *out.lock().unwrap() = Some(decoded);
            });
            self.blends.insert(key.clone(), (KfSlot::Loading(slot), now));
        }
        let (slot, used) = self.blends.get_mut(&key)?;
        *used = now;
        let decoded = match slot {
            KfSlot::Ready(c) => return Some(c.clone()),
            KfSlot::Loading(slot) => slot.lock().unwrap().take()?,
        };
        let clip = decoded.map(|(frames, duration)| Arc::new(KfClip::from_decoded(frames, duration)));
        if clip.is_none() {
            self.failures.push(format!("blend into {to} on {model} could not be baked"));
        }
        self.blends.insert(key, (KfSlot::Ready(clip.clone()), now));
        Some(clip)
    }

    /// A model's bake data once a loader thread has read it.
    fn ready_base(&self, model: &str, all_meshes: bool) -> Option<Arc<BakeBase>> {
        self.bases.lock().unwrap().get(&(model.to_ascii_lowercase(), all_meshes))?.get()?.clone()
    }

    fn extras_of(&self, path: &str) -> Option<Arc<Extras>> {
        self.extras.get(&path.to_ascii_lowercase().replace('\\', "/")).cloned().flatten()
    }

    /// `0x878790` ground-slice model half-extents `(half_x, half_y)` in render-local
    /// space (`x` = side / native model X, `z` = forward / native model -Y).
    pub fn ground_half_extents(&self, path: &str) -> Option<(f32, f32)> {
        self.ground_extents.get(&path.to_ascii_lowercase().replace('\\', "/")).copied()
    }

    fn record_ground_extents(&mut self, path: &str, meshes: &[aa_assets::PreparedMesh]) {
        const GROUND_SLICE: f32 = 0.1; // 0x9FE0C0
        let key = path.to_ascii_lowercase().replace('\\', "/");
        if self.ground_extents.contains_key(&key) {
            return;
        }
        let mut min_y = f32::MAX;
        let mut all_x = 0.0f32;
        let mut all_z = 0.0f32;
        let mut any = false;
        for m in meshes.iter().filter(|m| !m.indices.is_empty()) {
            for v in &m.vertices {
                let p = v.position;
                min_y = min_y.min(p[1]);
                all_x = all_x.max(p[0].abs());
                all_z = all_z.max(p[2].abs());
                any = true;
            }
        }
        if !any {
            return;
        }
        let base_y = min_y.max(0.0); // 0x87AC6B
        let mut slice_x = 0.0f32;
        let mut slice_z = 0.0f32;
        let mut any_slice = false;
        for m in meshes.iter().filter(|m| !m.indices.is_empty()) {
            for v in &m.vertices {
                let p = v.position;
                if p[1] - base_y < GROUND_SLICE {
                    slice_x = slice_x.max(p[0].abs());
                    slice_z = slice_z.max(p[2].abs());
                    any_slice = true;
                }
            }
        }
        let ext = if any_slice && (slice_x > 0.0 || slice_z > 0.0) { (slice_x, slice_z) } else { (all_x, all_z) };
        self.ground_extents.insert(key, ext);
    }

    fn record_model_aabb(&mut self, path: &str, meshes: &[aa_assets::PreparedMesh]) {
        let key = path.to_ascii_lowercase().replace('\\', "/");
        if self.model_aabbs.contains_key(&key) {
            return;
        }
        let mut min = Vec3::splat(f32::MAX);
        let mut max = Vec3::splat(f32::MIN);
        let mut any = false;
        for m in meshes.iter().filter(|m| !m.indices.is_empty()) {
            for v in &m.vertices {
                let p = Vec3::from_array(v.position);
                min = min.min(p);
                max = max.max(p);
                any = true;
            }
        }
        let aabb = if any { Aabb::from_min_max(min, max) } else { Aabb::from_min_max(Vec3::splat(-0.5), Vec3::splat(0.5)) };
        self.model_aabbs.insert(key, aabb);
    }

    fn record_rig_aabb(&mut self, path: &str, asset: &AnimatedAsset) {
        let key = path.to_ascii_lowercase().replace('\\', "/");
        if self.model_aabbs.contains_key(&key) {
            return;
        }
        let mut min = Vec3::splat(f32::MAX);
        let mut max = Vec3::splat(f32::MIN);
        let mut any = false;
        for m in &asset.meshes {
            for &pos in &m.positions {
                let p = Vec3::from_array(pos);
                min = min.min(p);
                max = max.max(p);
                any = true;
            }
        }
        let aabb = if any { Aabb::from_min_max(min, max) } else { Aabb::from_min_max(Vec3::splat(-0.5), Vec3::splat(0.5)) };
        self.model_aabbs.insert(key, aabb);
    }

    fn model_aabb(&self, path: &str) -> Aabb {
        self.model_aabbs
            .get(&path.to_ascii_lowercase().replace('\\', "/"))
            .copied()
            .unwrap_or_else(|| Aabb::from_min_max(Vec3::splat(-0.5), Vec3::splat(0.5)))
    }

    /// Authored NIF `Sg`/`Sg2`/`Sgv` shadow-caster meshes for static buildings
    /// (`0x879A90`). Static helpers are merged into one mesh while turret-mounted
    /// helpers stay separate. Cached once per model path; `None` falls back to visible meshes.
    fn shadow_model(&mut self, path: &str, moving_nodes: &[String], assets: &mut Assets<Mesh>, mut dots: Option<&mut DotsSceneBridge>) -> Option<Arc<Vec<(Handle<Mesh>, Vec<String>)>>> {
        let key = path.to_ascii_lowercase().replace('\\', "/");
        if let Some(cached) = self.shadow_models.get(&key) {
            return cached.clone();
        }
        let extracted = crate::effects::bones::find_file(&self.data_root, path)
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| crate::scene::ground_shadow::extract_shadow_meshes(&bytes))
            .map(|list| crate::scene::ground_shadow::merge_static_shadow_meshes(list, moving_nodes))
            .map(|list| {
                Arc::new(
                    list.into_iter()
                        .map(|sm| {
                            let h = assets.add(sm.mesh);
                            register_mesh_dots(&mut dots, &h, assets);
                            (h, sm.path)
                        })
                        .collect::<Vec<_>>(),
                )
            });
        self.shadow_models.insert(key, extracted.clone());
        extracted
    }

    fn shared_material(
        &mut self,
        m: &aa_assets::Material,
        texture: Option<Handle<Image>>,
        team: [u8; 3],
        materials: &mut Assets<OriginalMaterial>,
    ) -> Handle<OriginalMaterial> {
        let key = (crate::look::scenery_material_key(m, texture.as_ref().map(Handle::id)), team);
        self.material_cache
            .entry(key)
            .or_insert_with(|| {
                let detail = texture.as_ref().and_then(|t| self.surface_maps.get(&t.id())).cloned();
                materials.add(crate::look::surface::material(m, texture, detail))
            })
            .clone()
    }

    fn static_model(&mut self, path: &str, team: [u8; 3], assets: &mut Assets<Mesh>, materials: &mut Assets<OriginalMaterial>, images: &mut Assets<Image>, mut dots: Option<&mut DotsSceneBridge>) -> Option<Parts> {
        let key = (path.to_ascii_lowercase(), team);
        if let Some(m) = self.models.get(&key) {
            return m.clone();
        }
        let loaded = self.store.load_model(path).map_err(|e| e.to_string()).and_then(|m| m.prepare_serial().map_err(|e| e.to_string()));
        let parts = match loaded {
            Ok(mut model) => {
                if let Err(e) = self.fixes.apply(&self.store, &mut model) {
                    self.failures.push(format!("model fixes {path}: {e:#}"));
                }
                self.record_ground_extents(path, &model.meshes);
                self.record_model_aabb(path, &model.meshes);
                let drawn: Vec<&aa_assets::PreparedMesh> = model.meshes.iter().filter(|m| !m.indices.is_empty()).collect();
                let extras = self.make_extras(path, &drawn, assets, dots.as_deref_mut());
                let can_merge = can_merge_static_parts(drawn.len(), extras.as_deref());
                let mut parts = Vec::new();
                let mut src = Vec::new();
                if can_merge {
                    let mut by_mat: std::collections::BTreeMap<usize, (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<u32>, Handle<OriginalMaterial>, (Option<String>, aa_assets::Material))> = std::collections::BTreeMap::new();
                    let mut key_to_slot: HashMap<_, usize> = HashMap::new();
                    let mut order: Vec<usize> = Vec::new();
                    for mesh in &drawn {
                        let texture = mesh.material.texture.clone().and_then(|t| self.texture(&t, kind(&mesh.material, team), images));
                        let mat_key = crate::look::scenery_material_key(&mesh.material, texture.as_ref().map(Handle::id));
                        let slot = *key_to_slot.entry(mat_key).or_insert_with(|| {
                            let s = order.len();
                            order.push(s);
                            let handle = self.shared_material(&mesh.material, texture.clone(), team, materials);
                            by_mat.insert(s, (Vec::new(), Vec::new(), Vec::new(), Vec::new(), handle, (mesh.material.texture.clone(), mesh.material.clone())));
                            s
                        });
                        let entry = by_mat.get_mut(&slot).unwrap();
                        let vbase = entry.0.len() as u32;
                        entry.0.extend(mesh.vertices.iter().map(|v| v.position));
                        entry.1.extend(mesh.vertices.iter().map(|v| v.normal));
                        entry.2.extend(mesh.vertices.iter().map(|v| crate::scene::model_uv(v.uv)));
                        entry.3.extend(mesh.indices.iter().map(|&i| vbase + i));
                    }
                    for s in order {
                        let (pos, nrm, uv, idx, mat, meta) = by_mat.remove(&s).unwrap();
                        let mut merged = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
                        merged.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
                        merged.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nrm);
                        merged.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
                        merged.insert_indices(Indices::U32(idx));
                        let h = assets.add(merged);
                        register_mesh_dots(&mut dots, &h, assets);
                        parts.push((h, mat));
                        src.push(meta);
                    }
                    if parts.len() < drawn.len() {
                        self.extras.insert(path.to_ascii_lowercase().replace('\\', "/"), None);
                    }
                } else {
                    for mesh in &drawn {
                        let texture = mesh.material.texture.clone().and_then(|t| self.texture(&t, kind(&mesh.material, team), images));
                        let mat = self.shared_material(&mesh.material, texture, team, materials);
                        let h = assets.add(model_mesh(mesh));
                        register_mesh_dots(&mut dots, &h, assets);
                        parts.push((h, mat));
                        src.push((mesh.material.texture.clone(), mesh.material.clone()));
                    }
                }
                self.parts_src.insert(key.clone(), Arc::new(src));
                Some(Arc::new(parts))
            }
            Err(e) => {
                self.failures.push(format!("model {path}: {e}"));
                None
            }
        };
        self.models.insert(key, parts.clone());
        parts
    }

    fn rig(&mut self, path: &str, team: [u8; 3], assets: &mut Assets<Mesh>, materials: &mut Assets<OriginalMaterial>, images: &mut Assets<Image>, mut dots: Option<&mut DotsSceneBridge>) -> Option<Arc<Rig>> {
        let key = (path.to_ascii_lowercase().replace('\\', "/"), team);
        if let Some(r) = self.rigs.get(&key) {
            return r.clone();
        }
        let rig = self.rig_files.get(&key.0).cloned().and_then(|file| match AnimatedAsset::load(&file) {
            Ok(mut asset) => {
                // Same material source as the client's animation path: the static model.
                let mut extras = None;
                if let Ok(mut model) = self.store.load_model(&asset.source).map_err(|e| e.to_string()).and_then(|m| m.prepare_serial().map_err(|e| e.to_string())) {
                    let _ = self.fixes.apply(&self.store, &mut model);
                    self.record_ground_extents(path, &model.meshes);
                    self.record_model_aabb(path, &model.meshes);
                    if model.meshes.len() == asset.meshes.len() {
                        for (rig, mesh) in asset.meshes.iter_mut().zip(&model.meshes) {
                            rig.material = mesh.material.clone();
                        }
                        // The rig meshes are the model's: the same view data.
                        if asset.meshes.iter().zip(&model.meshes).all(|(r, m)| r.positions.len() == m.vertices.len()) {
                            let all: Vec<&aa_assets::PreparedMesh> = model.meshes.iter().collect();
                            extras = self.make_extras(path, &all, assets, dots.as_deref_mut());
                        }
                    }
                }
                self.record_rig_aabb(path, &asset);
                let mats = asset
                    .meshes
                    .iter()
                    .map(|m| {
                        let texture = m.material.texture.clone().and_then(|t| self.texture(&t, kind(&m.material, team), images));
                        self.shared_material(&m.material, texture, team, materials)
                    })
                    .collect();
                let find = |names: &[&str]| asset.clips.iter().position(|c| names.iter().any(|n| c.name.eq_ignore_ascii_case(n)));
                let idle = find(&["idle", "InfantryIdle"]);
                let moving = find(&["move", "InfantryJog", "InfantryWalk"]);
                let attack = find(&["attack", "InfantryAttack1"]);
                let deaths = asset
                    .clips
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.name.to_ascii_lowercase().starts_with("die") || c.name.contains("Die"))
                    .map(|(i, _)| i)
                    .collect();
                Some(Arc::new(Rig { asset, materials: mats, frames: Default::default(), idle, moving, attack, deaths, extras }))
            }
            Err(e) => {
                self.failures.push(format!("rig {}: {e:#}", file.display()));
                None
            }
        });
        self.rigs.insert(key, rig.clone());
        rig
    }
}

impl Rig {
    /// The clip and playback time for an activity.
    /// `death` is the original death clip combat chose (Def::death_clips id).
    /// `object` is an object animation an FX command started (e.g. a tank's
    /// `recoil1` on firing): (clip IDS, start time); it plays once, then the
    /// normal clip returns.
    fn clip_for(&self, actor: ActorId, activity: Activity, since: f32, now: f32, death: Option<&str>, object: Option<(&str, f32)>) -> Option<(usize, f32, PlaybackMode)> {
        let phase = (actor as f32 * 0.618_034).fract() * 4.0;
        if let Some((name, start)) = object {
            if let Some(c) = self.asset.clips.iter().position(|c| c.name.eq_ignore_ascii_case(name)) {
                let t = now - start;
                if (0.0..self.asset.clips[c].duration).contains(&t) && !matches!(activity, Activity::Dying | Activity::Dead) {
                    return Some((c, t, PlaybackMode::Clamp));
                }
            }
        }
        // Rigs with only object clips (tank recoil): rest on their first frame.
        let rest = || (self.idle.is_none() && self.moving.is_none()).then(|| self.asset.clips.iter().position(|c| c.name.to_ascii_lowercase().starts_with("recoil"))).flatten().map(|c| (c, 0.0, PlaybackMode::Clamp));
        let normal = match activity {
            Activity::Moving => self.moving.or(self.idle).map(|c| (c, now + phase, PlaybackMode::Loop)),
            Activity::Attacking => self.attack.or(self.idle).map(|c| (c, now - since, PlaybackMode::Loop)),
            Activity::Dying | Activity::Dead => {
                let chosen = death.and_then(|name| self.asset.clips.iter().position(|c| c.name.eq_ignore_ascii_case(name)));
                let clip = match chosen {
                    Some(c) => c,
                    None => *self.deaths.get(actor as usize % self.deaths.len().max(1))?,
                };
                let t = if activity == Activity::Dead { f32::MAX / 4.0 } else { now - since };
                Some((clip, t, PlaybackMode::Clamp))
            }
            _ => self.idle.map(|c| (c, now + phase, PlaybackMode::Loop)),
        };
        normal.or_else(rest)
    }

    fn frame(&self, clip: usize, time: f32, mode: PlaybackMode, meshes: &mut Assets<Mesh>, mut dots: Option<&mut DotsSceneBridge>) -> Option<Arc<Vec<Handle<Mesh>>>> {
        let duration = self.asset.clips.get(clip)?.duration.max(1.0 / FRAME_RATE);
        let t = match mode {
            PlaybackMode::Loop => time.rem_euclid(duration),
            PlaybackMode::Clamp => time.clamp(0.0, duration),
        };
        let index = (t * FRAME_RATE).floor() as u32;
        let mut frames = self.frames.lock().unwrap();
        if let Some(f) = frames.get(&(clip, index)) {
            return Some(f.clone());
        }
        let pose = self.asset.sample(clip, index as f32 / FRAME_RATE, PlaybackMode::Clamp).ok()?;
        let handles: Vec<_> = self
            .asset
            .meshes
            .iter()
            .zip(pose.meshes)
            .map(|(rig, posed)| {
                let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
                mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, posed.positions);
                mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, posed.normals);
                mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, rig.uvs.iter().map(|uv| crate::scene::model_uv(*uv)).collect::<Vec<_>>());
                mesh.insert_indices(Indices::U32(rig.indices.clone()));
                let h = meshes.add(mesh);
                register_mesh_dots(&mut dots, &h, meshes);
                h
            })
            .collect();
        let handles = Arc::new(handles);
        frames.insert((clip, index), handles.clone());
        Some(handles)
    }
}

enum KfFrameSlot {
    Pending(Vec<Mesh>),
    Uploaded(Arc<Vec<Handle<Mesh>>>),
}

/// A KF clip baked on a model: per frame (20 Hz) one mesh per part, uploaded
/// lazily to `Assets<Mesh>` on the first frame an on-screen actor displays it.
struct KfClip {
    frames: std::sync::Mutex<Vec<KfFrameSlot>>,
    frame_count: usize,
    duration: f32,
}

impl KfClip {
    fn from_decoded(frames: Vec<Vec<Mesh>>, duration: f32) -> Self {
        let frame_count = frames.len();
        let slots = frames.into_iter().map(KfFrameSlot::Pending).collect();
        Self { frames: std::sync::Mutex::new(slots), frame_count, duration }
    }

    #[cfg(test)]
    fn from_handles(frames: Vec<Vec<Handle<Mesh>>>, duration: f32) -> Self {
        let frame_count = frames.len();
        let slots = frames.into_iter().map(|list| KfFrameSlot::Uploaded(Arc::new(list))).collect();
        Self { frames: std::sync::Mutex::new(slots), frame_count, duration }
    }

    #[inline]
    fn len(&self) -> usize {
        self.frame_count
    }

    /// Upload frame `index` to `Assets<Mesh>` on first access and return its
    /// shared per-part mesh handles.
    fn frame(&self, index: usize, meshes: &mut Assets<Mesh>, mut dots: Option<&mut DotsSceneBridge>) -> Option<Arc<Vec<Handle<Mesh>>>> {
        let mut slots = self.frames.lock().unwrap_or_else(|e| e.into_inner());
        let slot = slots.get_mut(index)?;
        if let KfFrameSlot::Uploaded(handles) = slot {
            return Some(handles.clone());
        }
        let pending = match std::mem::replace(slot, KfFrameSlot::Pending(Vec::new())) {
            KfFrameSlot::Pending(m) => m,
            KfFrameSlot::Uploaded(h) => return Some(h),
        };
        let handles = Arc::new(
            pending
                .into_iter()
                .map(|m| {
                    let h = meshes.add(m);
                    register_mesh_dots(&mut dots, &h, meshes);
                    h
                })
                .collect::<Vec<_>>(),
        );
        *slot = KfFrameSlot::Uploaded(handles.clone());
        Some(handles)
    }

    /// The bake rounds a looping sequence to a whole number of frames.
    /// Wrap at the KF's actual length so rounding does not change its
    /// cadence, particularly when the same walk repeats for many cycles.
    fn frame_at(&self, looping: bool, elapsed: f32) -> usize {
        let age = if looping && self.duration > 0.0 {
            elapsed.max(0.0) % self.duration
        } else {
            elapsed
        };
        crate::effects::anim::frame_at(self.frame_count, false, age)
    }
}

type KfDecoded = (Vec<Vec<Mesh>>, f32);

type Node = crate::effects::nif::Node;
type Tracks = Vec<(String, crate::effects::nif::Keyframes)>;
/// A node's local translation, rotation and uniform scale.
type Trs = (Vec3, Quat, f32);

/// Precomputed driven scene-node cache for one `(model, kf)`, eliminating
/// per-transition `Vec<Node>` + `Keyframes` clones and O(N^2) name scans.
struct DrivenClip {
    nodes: Vec<Node>,
    driven: Vec<bool>,
    /// Fast bitset of driven node indices `< 128` (plus fallback flag for large rigs).
    mask_lo: u64,
    mask_hi: u64,
    has_high_nodes: bool,
    first_frame_trs: Vec<Trs>,
}

/// What every bake on a model shares, read once on a loader thread: the
/// model NIF and its scene nodes, the parts' prepared meshes and each KF's
/// tracks with its length.
struct BakeBase {
    file: aa_formats::nif::NifFile,
    nodes: Vec<Node>,
    first_of_name: Vec<bool>,
    bind_bits: Vec<[u32; 8]>,
    name_to_node: HashMap<String, usize>,
    parts: Vec<aa_assets::PreparedMesh>,
    converted: Vec<(String, usize)>,
    root: PathBuf,
    kfs: std::sync::Mutex<HashMap<String, Option<Arc<(Tracks, f32)>>>>,
    driven_cache: std::sync::Mutex<HashMap<String, Option<Arc<DrivenClip>>>>,
}

/// (model, all meshes) -> its BakeBase, read by the first thread that needs it.
type Bases = Arc<std::sync::Mutex<HashMap<(String, bool), Arc<std::sync::OnceLock<Option<Arc<BakeBase>>>>>>>;

fn read_nif(root: &Path, rel: &str) -> Option<aa_formats::nif::NifFile> {
    crate::effects::bones::find_file(root, rel).and_then(|p| std::fs::read(p).ok()).and_then(|b| aa_formats::nif::load(&b).ok())
}

/// The BakeBase of `model`, read here if no thread has read it yet.
fn base_of(bases: &Bases, store: &AssetStore, fixes: &ModelFixes, root: &Path, model: &str, all_meshes: bool) -> Option<Arc<BakeBase>> {
    let cell = bases.lock().unwrap().entry((model.to_ascii_lowercase(), all_meshes)).or_default().clone();
    cell.get_or_init(|| BakeBase::load(store, fixes, root, model, all_meshes).map(Arc::new)).clone()
}

impl BakeBase {
    fn load(store: &AssetStore, fixes: &ModelFixes, root: &Path, model: &str, all_meshes: bool) -> Option<Self> {
        // Already on a Rayon worker inside this model's OnceLock. A
        // nested parallel iterator can steal a second bake that waits on
        // this same initializer, deadlocking the pool and the renderer.
        let mut prepared = store.load_model(model).ok()?.prepare_serial().ok()?;
        let _ = fixes.apply(store, &mut prepared);
        let parts: Vec<aa_assets::PreparedMesh> = prepared.meshes.into_iter().filter(|m| all_meshes || !m.indices.is_empty()).collect();
        let converted = parts.iter().map(|m| (m.name.clone(), m.vertices.len())).collect();
        let file = read_nif(root, model)?;
        let nodes = crate::effects::extract::scene(&file).nodes;
        let mut name_to_node = HashMap::with_capacity(nodes.len());
        let mut first_of_name = Vec::with_capacity(nodes.len());
        let mut bind_bits = Vec::with_capacity(nodes.len());
        for (i, n) in nodes.iter().enumerate() {
            let is_first = if n.name.is_empty() {
                false
            } else {
                let lower = n.name.to_ascii_lowercase();
                if let std::collections::hash_map::Entry::Vacant(e) = name_to_node.entry(lower) {
                    e.insert(i);
                    true
                } else {
                    false
                }
            };
            first_of_name.push(is_first);
            bind_bits.push(trs_bits(trs(n.local(0.0))));
        }
        Some(BakeBase {
            file,
            nodes,
            first_of_name,
            bind_bits,
            name_to_node,
            parts,
            converted,
            root: root.to_path_buf(),
            kfs: Default::default(),
            driven_cache: Default::default(),
        })
    }

    /// A KF's tracks and length (extract::kf_tracks), read once.
    fn tracks(&self, kf: &str) -> Option<Arc<(Tracks, f32)>> {
        let key = kf.to_ascii_lowercase();
        if let Some(t) = self.kfs.lock().unwrap().get(&key) {
            return t.clone();
        }
        let bind = |name: &str| {
            self.name_to_node
                .get(&name.to_ascii_lowercase())
                .map(|&i| &self.nodes[i])
                .map_or(Mat3::IDENTITY, |n| Mat3::from_quat(Quat::from_xyzw(n.q[0], n.q[1], n.q[2], n.q[3]).normalize()))
        };
        // KF sequences store the quaternions one way (checked against the
        // exported rigs: identical poses).
        let t = read_nif(&self.root, kf).map(|f| Arc::new(crate::effects::extract::kf_tracks(&f, &bind, Some(1.0))));
        self.kfs.lock().unwrap().insert(key, t.clone());
        t
    }

    /// Cached driven nodes and pre-evaluated first frame for a KF.
    fn driven_cached(&self, kf: &str) -> Option<Arc<DrivenClip>> {
        let key = kf.to_ascii_lowercase();
        if let Some(cached) = self.driven_cache.lock().unwrap().get(&key) {
            return cached.clone();
        }
        let built = self.tracks(kf).map(|clip| {
            let mut nodes = self.nodes.clone();
            let mut driven = vec![false; nodes.len()];
            let mut mask_lo = 0u64;
            let mut mask_hi = 0u64;
            let mut has_high_nodes = false;
            for (name, k) in &clip.0 {
                if let Some(&i) = self.name_to_node.get(&name.to_ascii_lowercase()) {
                    nodes[i].kf = Some(k.clone());
                    if self.first_of_name[i] {
                        driven[i] = true;
                        if i < 64 {
                            mask_lo |= 1u64 << i;
                        } else if i < 128 {
                            mask_hi |= 1u64 << (i - 64);
                        } else {
                            has_high_nodes = true;
                        }
                    }
                }
            }
            let first_frame_trs = nodes.iter().map(|n| trs(n.local(0.0))).collect();
            Arc::new(DrivenClip { nodes, driven, mask_lo, mask_hi, has_high_nodes, first_frame_trs })
        });
        self.driven_cache.lock().unwrap().insert(key, built.clone());
        built
    }

    /// The parts' meshes at every 20 Hz frame of `tracks` (bake_clip).
    fn bake(&self, tracks: &Tracks, length: f32, looping: bool) -> Option<KfDecoded> {
        let baked = crate::effects::anim::bake_clip(&self.file, tracks, length, looping, &self.converted)?;
        let mut frames = Vec::with_capacity(baked.frames);
        if std::env::var_os("AA_BEVY_FX_STATS").is_some() {
            let bytes = baked.frames * self.parts.iter().map(|p| 32 * p.vertices.len() + 4 * p.indices.len()).sum::<usize>();
            info!("character geometry: {} frames, {bytes} vertex and index bytes", baked.frames);
        }
        for f in 0..baked.frames {
            let mut list = Vec::with_capacity(self.parts.len());
            for (i, mesh) in self.parts.iter().enumerate() {
                let mut m = model_mesh(mesh);
                if let Some((pos, nrm)) = baked.parts.get(i).and_then(|p| p.frames.as_ref()).and_then(|fr| fr.get(f)) {
                    m.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos.clone());
                    m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nrm.clone());
                }
                list.push(m);
            }
            frames.push(list);
        }
        Some((frames, length))
    }
}

fn trs_bits(p: Trs) -> [u32; 8] {
    let (t, r, s) = p;
    [t.x.to_bits(), t.y.to_bits(), t.z.to_bits(), r.x.to_bits(), r.y.to_bits(), r.z.to_bits(), r.w.to_bits(), s.to_bits()]
}

fn bits_trs(b: &[u32; 8]) -> Trs {
    let f = |i: usize| f32::from_bits(b[i]);
    (Vec3::new(f(0), f(1), f(2)), Quat::from_xyzw(f(3), f(4), f(5), f(6)), f(7))
}

fn norm_quat(q: Quat) -> Quat {
    if q.length_squared() > 1e-12 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

/// Quantize a node's TRS into compact integers (~4 mm translation, ~0.45 deg
/// canonicalized rotation, ~0.8% scale) so nearby poses share blend meshes.
fn quantize_trs(p: Trs) -> [i32; 8] {
    let (t, mut r, s) = p;
    r = norm_quat(r);
    if r.w < 0.0 || (r.w == 0.0 && (r.x < 0.0 || (r.x == 0.0 && (r.y < 0.0 || (r.y == 0.0 && r.z < 0.0))))) {
        r = -r;
    }
    let qt = |v: f32| (v * 256.0).round().clamp(-1_000_000.0, 1_000_000.0) as i32;
    let qr = |v: f32| (v * 128.0).round().clamp(-128.0, 128.0) as i32;
    let qs = |v: f32| (v * 128.0).round().clamp(-100_000.0, 100_000.0) as i32;
    [qt(t.x), qt(t.y), qt(t.z), qr(r.x), qr(r.y), qr(r.z), qr(r.w), qs(s)]
}

fn dequantize_trs(q: &[i32; 8]) -> Trs {
    let t = Vec3::new(q[0] as f32 / 256.0, q[1] as f32 / 256.0, q[2] as f32 / 256.0);
    let r = norm_quat(Quat::from_xyzw(q[3] as f32 / 128.0, q[4] as f32 / 128.0, q[5] as f32 / 128.0, q[6] as f32 / 128.0));
    let s = q[7] as f32 / 128.0;
    (t, r, s)
}

/// A node's local transform as translation, rotation and uniform scale.
fn trs(m: Mat4) -> Trs {
    let (s, r, t) = m.to_scale_rotation_translation();
    (t, r, s.x)
}

/// Every scene node's quantized pose (scene order), used as a deduplicated
/// cache key when blending out of a held pose or interrupted mid-blend.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PoseBits(Arc<Vec<[i32; 8]>>);

impl PoseBits {
    fn of(pose: &[Trs]) -> Self {
        PoseBits(Arc::new(pose.iter().map(|p| quantize_trs(*p)).collect()))
    }
    fn pose(&self) -> Vec<Trs> {
        self.0.iter().map(dequantize_trs).collect()
    }
}

/// Compact key describing the starting pose of a character animation blend.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum BlendFrom {
    /// Blend starting from a regular KF clip frame (snapped to 10 Hz steps so
    /// 100+ soldiers share ~8-12 cached blend clips with zero main-thread pose
    /// evaluation on cache hits).
    KfFrame { kf: String, frame: u32 },
    /// Blend starting from a quantized general pose (held nodes or mid-blend).
    Pose(PoseBits),
}

impl BlendFrom {
    fn resolve_pose(&self, base: &BakeBase) -> Option<Vec<Trs>> {
        match self {
            BlendFrom::KfFrame { kf, frame } => {
                let driven = base.driven_cached(kf)?;
                let t = *frame as f32 / crate::effects::anim::RATE;
                Some(driven.nodes.iter().map(|n| trs(n.local(t))).collect())
            }
            BlendFrom::Pose(bits) => Some(bits.pose()),
        }
    }
}

/// The nodes the playing KF does not drive that keep a pose an earlier
/// animation left them in (scene order; None: as bound). The original
/// leaves a node no active sequence drives where it was: the old sequence
/// is deactivated (0x8827D0) and nothing writes the node again.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Held(Arc<Vec<Option<[u32; 8]>>>);

/// What the parts show.
#[derive(Clone, Debug)]
enum Shown {
    /// A 20 Hz frame of a KF clip with the nodes it holds.
    Kf { anim: Anim, frame: u32, held: Option<Held> },
    /// A frame of a blend.
    Blend { from: BlendFrom, anim: Anim, time: f32, frame: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct BlendKey {
    model: String,
    from: BlendFrom,
    to: String,
    time: u32,
    all_meshes: bool,
}

/// Seconds a baked blend, or a clip baked for held nodes, is kept after it
/// was last shown (longer LRU window prevents 10 s combat re-bake thrashing).
const BLEND_KEEP: f32 = 45.0;
const BLEND_PRUNE_INTERVAL: f32 = 2.0;
const MAX_CACHED_BLENDS: usize = 384;
const MAX_NEW_BLENDS_PER_FRAME: usize = 8;

/// Whether a scene node takes the first track of its name (bake_clip), so
/// a track can move it.
fn first_of_name(nodes: &[Node], i: usize) -> bool {
    let n = &nodes[i];
    !n.name.is_empty() && !nodes[..i].iter().any(|m| m.name.eq_ignore_ascii_case(&n.name))
}

/// A two-key track from `a` at 0 to `b` at `time`, linear.
fn line_track(a: Trs, b: Trs, time: f32) -> crate::effects::nif::Keyframes {
    use crate::effects::nif::{KeyGroup, Keyframes, Timing};
    let key = |v: &[f32], t: f32| std::iter::once(t).chain(v.iter().copied()).collect::<Vec<f32>>();
    Keyframes {
        timing: Timing { start: 0.0, stop: time, freq: 1.0, phase: 0.0, cycle: 2 },
        t: Some(KeyGroup { i: 1, k: vec![key(&a.0.to_array(), 0.0), key(&b.0.to_array(), time)] }),
        q: Some(KeyGroup { i: 1, k: vec![key(&a.1.to_array(), 0.0), key(&b.1.to_array(), time)] }),
        s: Some(KeyGroup { i: 1, k: vec![key(&[a.2], 0.0), key(&[b.2], time)] }),
        e: None,
    }
}

/// The pose the parts show in `shown`, per scene node (using cached `DrivenClip`).
fn pose_now(base: &BakeBase, shown: &Shown) -> Option<Vec<Trs>> {
    match shown {
        Shown::Kf { anim, frame, held } => {
            let driven = base.driven_cached(&anim.kf)?;
            let t = *frame as f32 / crate::effects::anim::RATE;
            Some(
                driven
                    .nodes
                    .iter()
                    .enumerate()
                    .map(|(i, n)| match held.as_ref().and_then(|h| h.0.get(i).copied().flatten()) {
                        Some(b) if !driven.driven[i] && base.first_of_name[i] => bits_trs(&b),
                        _ => trs(n.local(t)),
                    })
                    .collect(),
            )
        }
        Shown::Blend { from, anim, time, frame } => {
            let driven = base.driven_cached(&anim.kf)?;
            let from_pose = from.resolve_pose(base)?;
            // Quantize interrupted mid-blend fraction to quarters to bound unique poses.
            let raw_s = (*frame as f32 / crate::effects::anim::RATE / time.max(1.0e-6)).clamp(0.0, 1.0);
            let s = (raw_s * 4.0).round() * 0.25;
            Some(
                driven
                    .nodes
                    .iter()
                    .enumerate()
                    .map(|(i, _)| {
                        let a = from_pose.get(i).copied().unwrap_or(driven.first_frame_trs[i]);
                        if !driven.driven[i] {
                            return a;
                        }
                        let d = driven.first_frame_trs[i];
                        (a.0 + (d.0 - a.0) * s, a.1.slerp(d.1, s), a.2 + (d.2 - a.2) * s)
                    })
                    .collect(),
            )
        }
    }
}

/// Fast check: if `from_kf` has no held nodes and every node driven by
/// `from_kf` is also driven by `to_kf`, `held_of` is guaranteed `None`.
fn fast_no_held(base: &BakeBase, from_kf: &str, to_kf: &str) -> bool {
    let (Some(from_d), Some(to_d)) = (base.driven_cached(from_kf), base.driven_cached(to_kf)) else {
        return false;
    };
    if from_d.has_high_nodes || to_d.has_high_nodes {
        return from_d.driven.iter().zip(&to_d.driven).all(|(&f, &t)| !f || t);
    }
    (from_d.mask_lo & !to_d.mask_lo) == 0 && (from_d.mask_hi & !to_d.mask_hi) == 0
}

/// The nodes of `pose` that the KF `to` does not drive and that are not as
/// bound: they keep their pose while `to` plays. None: there are none.
fn held_of(base: &BakeBase, pose: &[Trs], to: &str) -> Option<Held> {
    let target = base.driven_cached(to)?;
    let mut any = false;
    let mut list = Vec::with_capacity(base.nodes.len());
    for i in 0..base.nodes.len() {
        let Some(&p) = pose.get(i) else {
            list.push(None);
            continue;
        };
        if !target.driven[i] && base.first_of_name[i] {
            let bits = trs_bits(p);
            if bits != base.bind_bits[i] {
                any = true;
                list.push(Some(bits));
                continue;
            }
        }
        list.push(None);
    }
    any.then(|| Held(Arc::new(list)))
}

/// `held_of` on the model's nodes with the new KF's tracks.
#[cfg(test)]
fn held_in(nodes: &[Node], pose: &[Trs]) -> Option<Held> {
    let list: Vec<Option<[u32; 8]>> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let p = *pose.get(i)?;
            (n.kf.is_none() && first_of_name(nodes, i) && trs_bits(p) != trs_bits(trs(n.local(0.0)))).then(|| trs_bits(p))
        })
        .collect();
    list.iter().any(Option::is_some).then(|| Held(Arc::new(list)))
}

/// Constant tracks over `length` for the held nodes of `nodes` (a KF's).
fn held_tracks(nodes: &[Node], held: &Held, length: f32) -> Tracks {
    let mut tracks = Vec::new();
    for (i, n) in nodes.iter().enumerate() {
        if let Some(b) = held.0.get(i).copied().flatten()
            && n.kf.is_none()
            && first_of_name(nodes, i)
        {
            let p = bits_trs(&b);
            tracks.push((n.name.clone(), line_track(p, p, length.max(1.0e-6))));
        }
    }
    tracks
}

/// Fast blend track construction using precomputed `DrivenClip` and `BakeBase`.
fn blend_tracks_fast(base: &BakeBase, target: &DrivenClip, from: &[Trs], time: f32) -> Tracks {
    let mut tracks = Vec::new();
    for (i, n) in target.nodes.iter().enumerate() {
        let Some(&p) = from.get(i) else { continue };
        if !base.first_of_name[i] {
            continue;
        }
        if target.driven[i] {
            tracks.push((n.name.clone(), line_track(p, target.first_frame_trs[i], time)));
        } else if trs_bits(p) != base.bind_bits[i] {
            tracks.push((n.name.clone(), line_track(p, p, time)));
        }
    }
    tracks
}

/// The tracks that bake a blend (`Library::blend_clip`) on `target`, the
/// model's nodes with the new KF's tracks: per node the new KF drives, a
/// straight line from its pose in `from` to the KF's first frame over
/// `time`; a node it does not drive stays where `from` has it.
#[cfg(test)]
fn blend_tracks(target: &[Node], from: &[Trs], time: f32) -> Tracks {
    let mut tracks = Vec::new();
    for (i, n) in target.iter().enumerate() {
        let Some(&p) = from.get(i) else { continue };
        if !first_of_name(target, i) {
            continue;
        }
        if n.kf.is_some() {
            tracks.push((n.name.clone(), line_track(p, trs(n.local(0.0)), time)));
        } else if trs_bits(p) != trs_bits(trs(n.local(0.0))) {
            tracks.push((n.name.clone(), line_track(p, p, time)));
        }
    }
    tracks
}

enum KfSlot {
    Loading(Arc<std::sync::Mutex<Option<Option<KfDecoded>>>>),
    Ready(Option<Arc<KfClip>>),
}

use crate::effects::data::{AbilityAnims, AnimFx};

/// One animation of a Character's sets (shared by every actor of a def).
type Anim = Arc<AnimFx>;

/// A def's Character data, built once per def and shared by its actors:
/// the base set, the aspect sets, the abilities'
/// animations and View idle_loops.
pub struct CharacterDef {
    base: Vec<Anim>,
    sets: Vec<(String, Vec<Anim>)>,
    abilities: Vec<AbilityAnims>,
    idle_loops: [i32; 2],
    /// CharacterComponent animation_blend_time (component +0x1C8).
    blend_time: f32,
}

impl CharacterDef {
    fn new(fx: &crate::effects::data::ActorFx) -> Self {
        // All instances of this definition play cues in the same order.
        // Keep file order for ties, just as the former per-frame sort did.
        let list = |l: &[AnimFx]| l.iter().cloned().map(|mut a| {
            a.at_time.sort_by(|x, y| x.time.total_cmp(&y.time));
            Arc::new(a)
        }).collect::<Vec<_>>();
        CharacterDef {
            base: list(&fx.view.animations),
            sets: fx.view.anim_sets.iter().map(|(a, l)| (a.clone(), list(l))).collect(),
            abilities: fx.view.abilities.clone(),
            idle_loops: fx.view.idle_loops,
            blend_time: fx.view.blend_time,
        }
    }

    /// Prepare each set's first idle, its moves and ability animations.
    /// Read the remaining tracks for blends without baking them yet.
    fn preload(&self, model: &str, all_meshes: bool, library: &mut Library) {
        let mut wanted = HashSet::new();
        for list in std::iter::once(&self.base).chain(self.sets.iter().map(|(_, l)| l)) {
            let first_idle = list.iter().find(|a| a.kind == "IDLE");
            let named = |ids: &str| list.iter().find(|a| a.ids == ids);
            let abilities = self.abilities.iter().flat_map(|ab| ab.animations.iter().chain(ab.idle.iter())).filter_map(|i| named(i));
            for a in first_idle.into_iter().chain(list.iter().filter(|a| a.kind == "MOVE")).chain(abilities) {
                if !a.kf.is_empty() && wanted.insert(a.kf.as_str()) {
                    let looping = matches!(a.kind.as_str(), "MOVE" | "IDLE");
                    let _ = library.kf_clip(model, &a.kf, looping, all_meshes, None);
                }
            }
        }
        let mut later = Vec::new();
        for a in self.base.iter().chain(self.sets.iter().flat_map(|(_, l)| l.iter())) {
            if !a.kf.is_empty() && wanted.insert(a.kf.as_str()) {
                later.push(a.kf.clone());
            }
        }
        library.read_tracks(model, all_meshes, later);
    }
}

/// View variable 16 "AnimationBlending" (registered at 0x420048 with 1;
/// console.txt ships it as 1), which 7170F0 tests before any blend.
const ANIMATION_BLENDING: bool = true;

/// 0x9FC0BC (1e-4): the speed change that asks for the move animation again
/// (5774A0), and the speed a move animation needs to start (563770).
const MOVE_SPEED_STEP: f32 = 1.0e-4;

/// A ground mover can be active while still turning or waiting to start.
/// 563770 does not start a move at or below the speed threshold. Apply
/// that rule to the fallback rig as well as the authored moves.
fn animation_activity(actor: &aa_play::Actor) -> Activity {
    match actor.activity {
        Activity::Moving if actor.motion.speed <= MOVE_SPEED_STEP => Activity::Idle,
        activity => activity,
    }
}

fn move_rate(speed: f32, distance: f32) -> f32 {
    let rate = speed / distance;
    if rate.is_finite() { rate } else { 0.0 }
}

/// 57ED20 selects the animation *before* the use frame. The simulation's
/// Performer stores (ability << 16) | clip and a tick-begin timestamp.
/// Stages 1 and 2 are the two sides of that same use frame.
fn performer_animation(world: &World, actor: &aa_play::Actor) -> Option<(u32, f32)> {
    if !actor.alive || actor.activity != Activity::Attacking {
        return None;
    }
    let run = &world.combat.actor(actor.id)?.performer;
    let state = run.state.as_ref()?;
    if !run.current || !matches!(state.stage, 1 | 2) {
        return None;
    }
    let handle = state.animation?;
    if state.active_ability != Some(handle >> 16) {
        return None;
    }
    // Activity and Character times in the view use the tick end.
    Some((handle, f32::from_bits(state.started_at.0) + aa_play::DT))
}

/// 497020 over the type list 499FF0 builds: idle, fidget, move, die,
/// ability, summon, hit; a name matches the first type it starts with.
fn anim_type(name: &str) -> Option<usize> {
    const TYPES: [&str; 7] = ["idle", "fidget", "move", "die", "ability", "summon", "hit"];
    TYPES.iter().position(|t| name.get(..t.len()).is_some_and(|p| p.eq_ignore_ascii_case(t)))
}

/// What the Character is playing (its state +28 and the event it waits for).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    None,
    /// The idle, repeated idle_loops times (563BA0), then a fidget.
    Idle,
    /// A fidget (563CA0), then the idle again.
    Fidget,
    /// The move of the current speed (5774A0 -> 45DA00).
    Move,
    /// An ability's animation, once per use (57ED20).
    Ability,
    /// The ability's idle animation between uses (563BA0, Performer busy).
    AbilityIdle,
    /// A summon animation (563D50, state 2): a paratrooper's landing once
    /// its fall ends (0x577E04 clears actor state 24, then 4D64A0), then the
    /// idle again (563E10 event 2). Only another 563770 cuts it: a move
    /// (5774A0), a shot (57ED20, then 563640: mode 0 and the Character's
    /// events dropped) or the death; or the Character leaving mode 2
    /// through 563BA0 (a Mind state's 4CFC80), which the sim's Character
    /// mirrors. A Performer that only has a target does not: its event
    /// handler 0x57F040 (case 2: the ability idle through 0x4DB0A0 ->
    /// 0x4CE700 -> 563770) returns at once unless actor+0xE4 is the
    /// Performer, and 563D50 made the Character the active component.
    Summon,
    Die,
}

/// The original Character of a biped (KKC_CharacterComponent): its
/// animation sets (464BD0: the base set and one per AspectAnimationSet,
/// merged by 463F10), the set of the active stance (45E620, 45E690), what
/// plays for what the actor does, its playback rate (44F7B0: KF length /
/// gameplay length; a move also speed / walk_distance, 4DB170) and its
/// FXC_Equipment lists.
struct Character {
    def: Arc<CharacterDef>,
    /// The set in use (None: the base set) and the animation playing.
    set: Option<usize>,
    current: Option<Anim>,
    /// Shared regular clip, valid until the next animation switch. Blends
    /// and held poses still use the library's timed cache.
    ready_clip: Option<Arc<KfClip>>,
    ready_frame: Option<usize>,
    /// Only the visible walk clip chosen on the last full update. Holding
    /// the shared clip also covers a timed blend or a pose with held nodes.
    walk_sample: Option<(f32, Arc<KfClip>)>,
    mode: Mode,
    /// When the idle repetitions, the fidget or the ability use end.
    until: f32,
    started: f32,
    cues: usize,
    /// The game RNG stand-in for 49B4D0 / 45DA40 / 4BE5C0 (85D840 LCG).
    rng: u32,
    /// A KF frame has been drawn (later clips keep the last frame while
    /// they bake instead of falling back to the rig).
    drawn: bool,
    weapon: Option<u32>,
    /// The pose the parts show (None: no KF frame yet).
    shown: Option<Shown>,
    /// An animation started since the last frame: the pose shown then, and
    /// whether 44F7B0 / 7170F0 blend into it (from when).
    pending: Option<(Option<Shown>, Option<f32>)>,
    /// A blend into `current` running: the starting pose key and when it began.
    blend: Option<(BlendFrom, f32)>,
    /// When the blend into `current` ended (or ends).
    blend_end: Option<f32>,
    /// Nodes the current KF does not drive that keep an earlier pose.
    held: Option<Held>,
    /// The animation state (0x44F5B0's record): +4 the start (4DB120 /
    /// 4DB170), +0xC the rate (1, or a move's speed / walk_distance), and
    /// the Mover's +0x1C, the speed at the previous update (5774A0 stores
    /// it every update).
    anim_start: f32,
    state_rate: f32,
    anim_speed: f32,
    /// The playing sequence as 7170F0 left it: the start and rate it was
    /// given (+0x84, +0x88), its offset (sequence +100; KF time = rate x
    /// (now + offset)), and whether it has not been given them yet.
    seq_start: f32,
    seq_rate: f32,
    offset: f32,
    seq_new: bool,
    /// The sim's Character was landing (active in mode 2) at the last update.
    landing: bool,
}

impl Character {
    fn new(def: Arc<CharacterDef>, actor: ActorId, now: f32) -> Self {
        Character {
            def,
            set: None,
            current: None,
            ready_clip: None,
            ready_frame: None,
            walk_sample: None,
            mode: Mode::None,
            until: 0.0,
            started: now,
            cues: 0,
            rng: (actor as u32).wrapping_mul(2_654_435_761) ^ 0x5eed,
            drawn: false,
            weapon: None,
            shown: None,
            pending: None,
            blend: None,
            blend_end: None,
            held: None,
            anim_start: now,
            state_rate: 1.0,
            anim_speed: 0.0,
            seq_start: now,
            seq_rate: 0.0,
            offset: -now,
            seq_new: true,
            landing: false,
        }
    }

    /// 85D840.
    fn next(&mut self) -> u32 {
        self.rng = self.rng.wrapping_mul(0x41c6_4e6d).wrapping_add(0x3039);
        self.rng >> 16
    }

    fn list(&self) -> &[Anim] {
        self.set.map_or(&self.def.base, |i| &self.def.sets[i].1)
    }

    /// 45EC00: the animation of this IDS and type in the set.
    fn lookup(&self, ids: &str, kind: &str) -> Option<Anim> {
        self.list().iter().find(|a| a.kind == kind && a.ids == ids).cloned()
    }

    fn first(&self, kind: &str) -> Option<Anim> {
        self.list().iter().find(|a| a.kind == kind).cloned()
    }

    /// 45DA00 over the thresholds of 461190: each move of the set in order
    /// takes the speeds up to the mean of its walk_distance and the next
    /// one's; the last takes the rest.
    fn move_for(&self, speed: f32) -> Option<Anim> {
        let mut moves = self.list().iter().filter(|a| a.kind == "MOVE").peekable();
        while let Some(m) = moves.next() {
            let threshold = moves.peek().map_or(f32::MAX, |n| (m.walk_distance + n.walk_distance) * 0.5);
            if speed <= threshold {
                return Some(m.clone());
            }
        }
        None
    }

    /// 45DA40 weighted: a random point in the total weight, the first
    /// animation whose weight takes it to zero.
    fn fidget(&mut self) -> Option<Anim> {
        self.pick("FIDGET")
    }

    /// 45EB70: a weighted random animation of a type (fidget 563CA0 and
    /// summon 563D50 pick the same way).
    fn pick(&mut self, kind: &str) -> Option<Anim> {
        let fidgets: Vec<Anim> = self.list().iter().filter(|a| a.kind == kind).cloned().collect();
        if fidgets.len() <= 1 {
            return fidgets.into_iter().next();
        }
        let total: f32 = fidgets.iter().map(|f| f.weight).sum();
        let r = self.next() as f64 / 65536.0 * total as f64;
        let mut left = r;
        for f in &fidgets {
            left -= f.weight as f64;
            if left <= 0.0 {
                return Some(f.clone());
            }
        }
        None
    }

    /// 49B4D0: idle repetitions in [idle_loops_min, idle_loops_max).
    fn idle_loops(&mut self) -> f32 {
        let [min, max] = self.def.idle_loops;
        let width = max.wrapping_sub(min).max(1) as u32;
        (self.next() % width) as f32 + min as f32
    }

    /// The stance's aspect picks the animation set (45E690: none -> the
    /// base set).
    fn stance_set(&self, world: &World, actor: &aa_play::Actor) -> Option<usize> {
        if self.def.sets.is_empty() {
            return None;
        }
        let aspect = stance_aspect(world, actor)?;
        self.def.sets.iter().position(|(a, _)| a == aspect)
    }

    /// Some(false) means the selected clip is already playing. An
    /// unbound clip leaves the event-based fallback available.
    fn play_performer(&mut self, handle: u32, start: f32, hidden: &mut HashSet<String>) -> Option<bool> {
        let weapon = handle >> 16;
        if self.mode == Mode::Ability && self.started == start && self.weapon == Some(weapon) {
            return Some(false);
        }
        let ids = self.def.abilities.get(weapon as usize)?.animations.get((handle & 0xffff) as usize)?;
        let anim = self.lookup(ids, "ABILITY")?;
        self.weapon = Some(weapon);
        self.until = start + anim.length.max(0.05);
        self.switch(Some(anim), Mode::Ability, start, hidden);
        Some(true)
    }

    /// Decide what plays now; returns whether the animation (re)started.
    fn update(&mut self, actor: &aa_play::Actor, world: &World, fired: Option<u32>, death: Option<&str>, hidden: &mut HashSet<String>) -> bool {
        let now = world.time;
        // The death plays in the set of the stance the actor died in.
        let set = if matches!(actor.activity, Activity::Dying | Activity::Dead) { self.set } else { self.stance_set(world, actor) };
        let mut restart = false;
        if set != self.set {
            self.set = set;
            // 5638B0: a looping animation is looked up again in the new set
            // at once (by IDS, else the set's own animation of that type).
            if let Some(c) = self.current.clone()
                && matches!(c.kind.as_str(), "IDLE" | "MOVE")
            {
                let again = self.lookup(&c.ids, &c.kind).or_else(|| self.first(&c.kind));
                if let Some(a) = again {
                    // 5638B0 re-enters 563770 even if the speed did not
                    // change. The new stance can give the same KF a
                    // different stride or gameplay length.
                    if a.kind == "MOVE" && actor.motion.speed > MOVE_SPEED_STEP {
                        self.state_rate = move_rate(actor.motion.speed, a.walk_distance);
                    }
                    self.switch(Some(a), self.mode, now, hidden);
                    restart = true;
                }
            }
        }
        // 0x577A70 on touching the ground clears actor state 24 and calls
        // 4D64A0, which plays a summon animation of the set (563D50) on a
        // living Character: aa-play's character::landed makes the sim's
        // Character active in mode 2. A fall that ends on an error does not.
        let landing = world.books.actor(actor.id).is_some_and(|b| b.character.active && b.character.mode == 2);
        let was_landing = std::mem::replace(&mut self.landing, landing);
        if landing && !was_landing
            && actor.alive
            && !matches!(actor.activity, Activity::Dying | Activity::Dead)
            && let Some(s) = self.pick("SUMMON")
        {
            self.until = now + s.length.max(0.05);
            self.switch(Some(s), Mode::Summon, now, hidden);
            return true;
        }
        let activity = animation_activity(actor);
        if activity != Activity::Moving {
            // The Mover's +0x1C is 0 again once it stops (5774A0).
            self.anim_speed = 0.0;
        }
        if let Some((handle, start)) = performer_animation(world, actor)
            && let Some(played) = self.play_performer(handle, start, hidden)
        {
            return restart || played;
        }
        if fired.is_some() {
            self.weapon = fired;
        }
        let (want, mode): (Option<Anim>, Mode) = match activity {
            Activity::Dying | Activity::Dead => {
                if self.mode == Mode::Die {
                    return restart;
                }
                let a = death.and_then(|d| self.lookup(&d.to_ascii_lowercase(), "DIE")).or_else(|| self.first("DIE"));
                (a, Mode::Die)
            }
            Activity::Moving => {
                // 5774A0: the move animation is asked again (45DA00 ->
                // 4CE700 -> 563770) when the speed moved by 1e-4 or more
                // since the previous update, and Mover +0x1C takes the speed
                // on every update whether or not it asked; 563770 starts no
                // move at a speed of 1e-4 or less. A move started this way
                // also cuts a landing: the Mover turning active (0x576B20 ->
                // 0x4CFC10) drops the Character's events (0x4DB080).
                let speed = actor.motion.speed;
                let asked = (speed - self.anim_speed).abs() >= MOVE_SPEED_STEP;
                self.anim_speed = speed;
                if !asked {
                    return restart;
                }
                let m = self.move_for(speed);
                // 4DB170: rate = speed / walk_distance (every shipped move
                // has a walk_distance).
                if let Some(w) = &m {
                    self.state_rate = move_rate(speed, w.walk_distance);
                }
                (m, Mode::Move)
            }
            Activity::Attacking => {
                // The shared definition outlives the RNG draw and switch.
                // Do not copy all the animation names on every attack frame.
                let def = self.def.clone();
                let empty = AbilityAnims::default();
                let ability = self.weapon.and_then(|w| def.abilities.get(w as usize)).unwrap_or(&empty);
                if fired.is_some() {
                    // Paths without a scheduled Performer (e.g. bombard).
                    let found: Vec<Anim> = ability.animations.iter().filter_map(|i| self.lookup(i, "ABILITY")).collect();
                    let pick = (!found.is_empty()).then(|| {
                        let n = found.len() as u32;
                        found[(self.next() % n) as usize].clone()
                    });
                    match pick {
                        Some(a) => {
                            self.until = now + a.length.max(0.05);
                            self.switch(Some(a), Mode::Ability, now, hidden);
                            return true;
                        }
                        None => (ability.idle.as_ref().and_then(|i| self.lookup(i, "IDLE")).or_else(|| self.first("IDLE")), Mode::AbilityIdle),
                    }
                } else if self.mode == Mode::Ability && now < self.until {
                    return restart;
                } else if self.mode == Mode::Summon && landing && now < self.until {
                    // With no shot the landing plays on: the Performer's
                    // other way to 563770, its event handler 0x57F040, returns
                    // at once while the Character is the active component
                    // (actor+0xE4, set by 563D50). The landing's end (563E10
                    // event 2 -> 563BA0) starts the ability idle.
                    return restart;
                } else {
                    (ability.idle.as_ref().and_then(|i| self.lookup(i, "IDLE")).or_else(|| self.first("IDLE")), Mode::AbilityIdle)
                }
            }
            _ => match self.mode {
                Mode::Idle | Mode::Fidget if now < self.until => return restart,
                // The landing ends with the sim's Character leaving mode 2
                // (its event 2, or 563BA0 from a Mind state) or at its length.
                Mode::Summon if now < self.until && landing => return restart,
                Mode::Idle => match world.data.rule_ci("CharacterFidget").is_none_or(|v| v != 0.0).then(|| self.fidget()).flatten() {
                    // 563CA0: the idle repetitions are over: a fidget.
                    Some(f) => {
                        self.until = now + f.length.max(0.05);
                        self.switch(Some(f), Mode::Fidget, now, hidden);
                        return true;
                    }
                    None => {
                        let a = self.first("IDLE");
                        self.until = now + self.idle_loops() * a.as_ref().map_or(3.0, |a| a.length);
                        (a, Mode::Idle)
                    }
                },
                _ => {
                    // 563BA0: the set's first idle, idle_loops times.
                    let a = self.first("IDLE");
                    self.until = now + self.idle_loops() * a.as_ref().map_or(3.0, |a| a.length);
                    (a, Mode::Idle)
                }
            },
        };
        let same = match (&self.current, &want) {
            (Some(c), Some(w)) => c.kf == w.kf && c.ids == w.ids,
            (None, None) => true,
            _ => false,
        };
        if same && self.mode == mode {
            return restart;
        }
        // 4DB120 / 4DB170: the same looping animation keeps its start time.
        let keep = same && matches!(mode, Mode::Idle | Mode::Move | Mode::AbilityIdle);
        if keep {
            self.mode = mode;
            return restart;
        }
        self.switch(want, mode, now, hidden);
        true
    }

    fn switch(&mut self, want: Option<Anim>, mode: Mode, now: f32, hidden: &mut HashSet<String>) {
        if let Some(c) = &self.current {
            equipment(&c.end, hidden);
        }
        if let Some(w) = &want {
            equipment(&w.start, hidden);
        }
        // 44F7B0: the new animation asks for a blend when its animation_blend
        // is set and nothing was shown before, it is the same animation, or
        // the animation shown is not of its sister_anim_type. 7170F0 blends
        // only into another sequence, with AnimationBlending on, a sequence
        // playing and a blend time above 0.
        let asks = want.as_ref().is_some_and(|w| {
            w.blend
                && match &self.current {
                    None => true,
                    Some(c) => Arc::ptr_eq(c, w) || anim_type(&c.kind) != w.sister.as_deref().and_then(anim_type),
                }
        });
        // 44F7B0 keeps one sequence per animation of the Character
        // (the view's +0x158 table, indexed by the animation's +4), so another animation is another
        // sequence even on the same KF.
        let other = match (&self.current, &want) {
            (Some(c), Some(w)) => !Arc::ptr_eq(c, w),
            _ => true,
        };
        let blends = ANIMATION_BLENDING && asks && other && self.shown.is_some() && self.def.blend_time > 0.0 && want.as_ref().is_some_and(|w| !w.kf.is_empty());
        // The pose on screen is worked out on the next frame (the blend's
        // start and the nodes the new KF leaves alone); a second switch
        // before it keeps that pose and takes the last blend decision.
        let shown = match self.pending.take() {
            Some((s, _)) => s,
            None => self.shown.clone(),
        };
        self.pending = Some((shown, blends.then_some(now)));
        self.blend = None;
        self.blend_end = None;
        // 4DB120: an animation starts now, a looping one again keeps its
        // start; 4DB170: a move keeps the start of a move before it. A move's
        // rate is set where it is asked for; every other type plays at 1.
        let was_move = self.current.as_ref().is_some_and(|c| c.kind == "MOVE");
        let is_move = want.as_ref().is_some_and(|w| w.kind == "MOVE");
        let same_loop = self.current.as_ref().zip(want.as_ref()).is_some_and(|(c, w)| Arc::ptr_eq(c, w) && matches!(w.kind.as_str(), "IDLE" | "MOVE"));
        if !(is_move && was_move) && !same_loop {
            self.anim_start = now;
        }
        if !is_move {
            self.state_rate = 1.0;
        }
        if other {
            self.seq_new = true;
        }
        self.current = want;
        self.ready_clip = None;
        self.ready_frame = None;
        self.walk_sample = None;
        self.mode = mode;
        self.started = now;
        self.cues = 0;
    }
}

/// FXC_Equipment HIDE / UNHIDE of one list.
fn equipment(list: &[crate::effects::data::Fxc], hidden: &mut HashSet<String>) {
    for f in list.iter().filter(|f| f.kind == "EQUIPMENT") {
        match f.action.as_str() {
            "HIDE" => {
                hidden.insert(f.ids.clone());
            }
            "UNHIDE" => {
                hidden.remove(&f.ids);
            }
            _ => {}
        }
    }
}

/// Logical per-part render state retained when DOTS asset registration is active
/// (Mode C `CustomGpu` and Mode D `Hybrid`), enabling zero-entity Mode C rendering
/// and seamless live `Hybrid` CPU <-> DOTS transitions.
#[derive(Clone)]
struct PartState {
    mesh: Handle<Mesh>,
    material: Handle<OriginalMaterial>,
    local_tf: Transform,
    local_visible: bool,
    base_flags: u32,
    slot: Option<DotsSlotId>,
}

/// Logical state for an authored NIF `Sg`/`Sg2`/`Sgv` shadow-only helper part.
#[derive(Clone)]
struct ShadowPartState {
    mesh: Handle<Mesh>,
    path: Vec<String>,
    local_tf: Transform,
    local_visible: bool,
    slot: Option<DotsSlotId>,
}

#[inline]
fn apply_tint_to_slot(dots: &mut DotsSceneBridge, slot: DotsSlotId, tint: Option<([f32; 3], [f32; 4])>) {
    match tint {
        Some((mul, lirp)) => dots.set_tint(slot, [mul[0], mul[1], mul[2], 1.0], lirp),
        None => dots.set_tint(slot, [1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 0.0]),
    }
}

fn alloc_part_slot(
    dots: &mut DotsSceneBridge,
    part: &mut PartState,
    root_mat: Mat4,
    parent_visible: bool,
    tint: Option<([f32; 3], [f32; 4])>,
    meshes: &Assets<Mesh>,
    materials: &Assets<OriginalMaterial>,
) {
    if part.slot.is_some() {
        return;
    }
    let mesh_id = match dots.mesh_id(part.mesh.id()) {
        Some(id) => id,
        None => match meshes.get(&part.mesh).and_then(|m| dots.register_mesh(part.mesh.id(), m)) {
            Some(id) => id,
            None => return,
        },
    };
    let Some(mat_id) = register_mat_dots(dots, &part.material, materials) else {
        return;
    };
    let mut inst_flags = part.base_flags;
    if !(parent_visible && part.local_visible) {
        inst_flags &= !dots_flags::VISIBLE;
    }
    let world = root_mat * part.local_tf.to_matrix();
    let slot = dots.alloc_slot(mesh_id, mat_id, world, inst_flags);
    if tint.is_some() {
        apply_tint_to_slot(dots, slot, tint);
    }
    part.slot = Some(slot);
}

fn alloc_shadow_slot(
    dots: &mut DotsSceneBridge,
    sp: &mut ShadowPartState,
    root_mat: Mat4,
    parent_visible: bool,
    meshes: &Assets<Mesh>,
) {
    if sp.slot.is_some() {
        return;
    }
    let mesh_id = match dots.mesh_id(sp.mesh.id()) {
        Some(id) => id,
        None => match meshes.get(&sp.mesh).and_then(|m| dots.register_mesh(sp.mesh.id(), m)) {
            Some(id) => id,
            None => return,
        },
    };
    let mat_id = dots.shadow_only_material_id();
    let mut inst_flags = dots_flags::SHADOW_HELPER;
    if !(parent_visible && sp.local_visible) {
        inst_flags &= !dots_flags::VISIBLE;
    }
    let world = root_mat * sp.local_tf.to_matrix();
    sp.slot = Some(dots.alloc_slot(mesh_id, mat_id, world, inst_flags));
}

fn free_actor_dots_slots(view: &mut ActorView, dots: &mut DotsSceneBridge) {
    for p in &mut view.part_states {
        if let Some(s) = p.slot.take() {
            dots.free_slot(s);
        }
    }
    for sp in &mut view.shadow_states {
        if let Some(s) = sp.slot.take() {
            dots.free_slot(s);
        }
    }
    if let Some(t) = view.look.trailer.as_mut() {
        for p in &mut t.part_states {
            if let Some(s) = p.slot.take() {
                dots.free_slot(s);
            }
        }
    }
    if let Some(f) = view.look.falling.as_mut() {
        for p in &mut f.part_states {
            if let Some(s) = p.slot.take() {
                dots.free_slot(s);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn switch_actor_to_dots(
    entity: Entity,
    view: &mut ActorView,
    root_mat: Mat4,
    parent_visible: bool,
    aabb: Aabb,
    commands: &mut Commands,
    meshes: &Assets<Mesh>,
    materials: &Assets<OriginalMaterial>,
    dots: &mut DotsSceneBridge,
) {
    for p in view.parts.drain(..) {
        commands.entity(p).despawn();
    }
    for (se, _) in view.shadow_parts.drain(..) {
        commands.entity(se).despawn();
    }
    if let Some(t) = view.look.trailer.as_mut() {
        t.parts.clear();
        if let Some(te) = t.entity.take() {
            commands.entity(te).despawn();
        }
    }
    if let Some(f) = view.look.falling.as_mut() {
        for p in f.parts.drain(..) {
            commands.entity(p).despawn();
        }
    }
    if view.pick_proxy.is_none() {
        view.pick_proxy = Some(commands.spawn((aabb, Transform::IDENTITY, ChildOf(entity))).id());
    }
    view.dots_active = true;
    view.dots_parent_visible = parent_visible;
    let tint = view.last_tint;
    for p in &mut view.part_states {
        alloc_part_slot(dots, p, root_mat, parent_visible, tint, meshes, materials);
    }
    for sp in &mut view.shadow_states {
        alloc_shadow_slot(dots, sp, root_mat, parent_visible, meshes);
    }
    if let Some(t) = view.look.trailer.as_mut() {
        let t_root = t.world_tf.to_matrix();
        let t_vis = parent_visible && t.visible;
        for p in &mut t.part_states {
            alloc_part_slot(dots, p, t_root, t_vis, tint, meshes, materials);
        }
    }
    if let Some(f) = view.look.falling.as_mut() {
        for p in &mut f.part_states {
            alloc_part_slot(dots, p, root_mat, parent_visible, tint, meshes, materials);
        }
    }
}

fn switch_actor_to_bevy(
    entity: Entity,
    view: &mut ActorView,
    parent_visible: bool,
    commands: &mut Commands,
    dots: &mut DotsSceneBridge,
) {
    free_actor_dots_slots(view, dots);
    if let Some(proxy) = view.pick_proxy.take() {
        commands.entity(proxy).despawn();
    }
    view.dots_active = false;
    view.dots_parent_visible = parent_visible;
    for p in &view.part_states {
        let vis = if p.local_visible { Visibility::Inherited } else { Visibility::Hidden };
        let mut e = commands.spawn((
            Mesh3d(p.mesh.clone()),
            MeshMaterial3d(p.material.clone()),
            p.local_tf,
            vis,
            ChildOf(entity),
        ));
        if (p.base_flags & dots_flags::CAST_SHADOW) == 0 {
            e.insert(bevy::light::NotShadowCaster);
        }
        view.parts.push(e.id());
    }
    for sp in &view.shadow_states {
        let vis = if sp.local_visible { Visibility::Inherited } else { Visibility::Hidden };
        let se = commands
            .spawn((
                Mesh3d(sp.mesh.clone()),
                MeshMaterial3d(crate::look::SHADOW_ONLY_MATERIAL.clone()),
                bevy::light::NotShadowReceiver,
                sp.local_tf,
                vis,
                ChildOf(entity),
            ))
            .id();
        view.shadow_parts.push((se, sp.path.clone()));
    }
    if let Some(t) = view.look.trailer.as_mut() {
        let t_vis = if parent_visible && t.visible { Visibility::Inherited } else { Visibility::Hidden };
        let te = commands.spawn((t.world_tf, t_vis, TrailerRoot)).id();
        t.entity = Some(te);
        t.parts = t
            .part_states
            .iter()
            .map(|p| {
                commands
                    .spawn((
                        Mesh3d(p.mesh.clone()),
                        MeshMaterial3d(p.material.clone()),
                        p.local_tf,
                        ChildOf(te),
                    ))
                    .id()
            })
            .collect();
    }
    if let Some(f) = view.look.falling.as_mut() {
        f.parts = f
            .part_states
            .iter()
            .map(|p| {
                commands
                    .spawn((
                        Mesh3d(p.mesh.clone()),
                        MeshMaterial3d(p.material.clone()),
                        p.local_tf,
                        ChildOf(entity),
                    ))
                    .id()
            })
            .collect();
    }
}

fn sync_actor_dots_visibility(view: &ActorView, dots: &mut DotsSceneBridge) {
    let pv = view.dots_parent_visible;
    for p in &view.part_states {
        if let Some(slot) = p.slot {
            dots.set_visible(slot, pv && p.local_visible);
        }
    }
    for sp in &view.shadow_states {
        if let Some(slot) = sp.slot {
            dots.set_visible(slot, pv && sp.local_visible);
        }
    }
    if let Some(t) = &view.look.trailer {
        let tv = pv && t.visible;
        for p in &t.part_states {
            if let Some(slot) = p.slot {
                dots.set_visible(slot, tv && p.local_visible);
            }
        }
    }
    if let Some(f) = &view.look.falling {
        for p in &f.part_states {
            if let Some(slot) = p.slot {
                dots.set_visible(slot, pv && p.local_visible);
            }
        }
    }
}

/// Marker component on Bevy-mode towed trailer root entities so fog/visibility
/// and transform updates target trailer roots cleanly without query overlap.
#[derive(Component)]
struct TrailerRoot;

#[inline]
fn trailer_should_show(actor: &aa_play::Actor, in_hangar: bool) -> bool {
    actor.alive && !actor.removed && !in_hangar && !matches!(actor.activity, Activity::Dying | Activity::Dead)
}

/// A truck's towed trailer, drawn as its own model.
struct TrailerView {
    entity: Option<Entity>,
    parts: Vec<Entity>,
    part_states: Vec<PartState>,
    model_path: String,
    world_tf: Transform,
    visible: bool,
    state: Trailer,
    running: Option<Running>,
    /// The truck model's Hitch node (model space, NIF frame).
    truck_hitch: Vec3,
}

#[derive(Clone, Copy)]
struct TowSample {
    truck: Placement,
    registered: Option<(Vec2, Vec2)>,
    parked: bool,
}

impl TowSample {
    fn advance(self, prev: Placement, state: &mut Trailer, hitch: Vec3, ground: impl Fn(Vec2) -> f32) {
        let h = self.truck.matrix().transform_point3(hitch);
        let f = Vec2::from_angle(self.truck.facing);
        // A final orientation can be set *after* the movement commit. The
        // hitch swings around the cab without any travel along the new
        // heading. Use the registered drawbar for that pivot, within the
        // mover's 1e-4 m position tolerance.
        let travel = (self.truck.origin - prev.origin).truncate();
        let along = travel.dot(f);
        if self.truck.facing != prev.facing && along <= 1e-4
            && let Some((center, heading)) = self.registered
        {
            // A truck can turn back down its approach as it parks. The
            // collision trailer was committed on the incoming heading
            // (5771B0), before this final turn. Clamping that backwards
            // drawbar to 90° leaves it broadside. Re-seat it on the last
            // travel line behind the visible hitch.
            let reverse = along < -1e-4 && heading.dot(f) < 0.0
                && Vec2::from_angle(prev.facing).dot(f) < 0.0;
            // A quarter turn can leave the collision centre ahead of the
            // hitch even with a valid heading. Keep that heading, but take
            // both ground samples behind the drawn hitch (45CF48).
            let ahead = heading.dot(f) >= 0.0 && (center - h.truncate()).dot(heading) > 0.0;
            let pose = if self.parked && (reverse || ahead) {
                let dir = if reverse { (-travel).normalize_or(f) } else { heading.normalize_or(f) };
                (h.truncate() + view::rot2d(state.hitch.truncate(), dir), dir)
            } else {
                (center, heading)
            };
            state.pivot(h, f, pose, ground);
        } else {
            state.advance(h, f, ground);
        }
    }
}

/// Only catch-up frames need history. Actor IDs are append-only during a
/// battle, so discover newly created trucks once and revisit just those.
#[derive(Default)]
pub(crate) struct TrailerSamples {
    next_actor: usize,
    steps: usize,
    by_truck: HashMap<ActorId, Vec<TowSample>>,
}

impl TrailerSamples {
    pub(crate) fn begin_frame(&mut self) {
        if self.steps > 1 {
            for poses in self.by_truck.values_mut() {
                poses.clear();
            }
        }
        self.steps = 0;
    }

    pub(crate) fn before_step(&mut self, world: &World) {
        self.steps += 1;
        if self.steps == 1 {
            return;
        }
        // This is the pose the next step would overwrite. The last pose
        // of the frame is always read directly by sync_actors.
        for actor in &world.actors[self.next_actor..] {
            if actor.on_map() && world.data.def(actor.def).trailer.is_some() {
                self.by_truck.entry(actor.id).or_default();
            }
        }
        self.next_actor = world.actors.len();
        self.by_truck.retain(|id, poses| {
            let Some(actor) = world.actor_on_map(*id) else { return false };
            poses.push(TowSample {
                truck: Placement::of(world, actor),
                registered: aa_play::movement::trailer_pose(world, *id),
                parked: actor.activity == Activity::Idle,
            });
            true
        });
    }
}

/// A building aspect being drawn from its own model and timeline.
struct AspectPlay {
    ids: String,
    model: Arc<AnimModel>,
    start: f32,
    looping: bool,
    shown: usize,
}

impl AspectPlay {
    fn new(ids: &str, model: Arc<AnimModel>, since: f32, now: f32) -> Self {
        let normal = ids == "aspect_normal";
        let start = if normal { 0.0 } else { since };
        let looping = normal && model.looping;
        let shown = crate::effects::anim::frame_at(model.frames, looping, now - start);
        Self { ids: ids.to_owned(), model, start, looping, shown }
    }
}

/// Aim from the last completed tick. Presentation-only frames never query
/// the actor, its weapon, or the target in the running simulation.
struct TurretMotion {
    mount: view::TurretView,
    yaw: f32,
    target: Option<Vec3>,
    def: Option<aa_play::data::TurretDef>,
}

/// The original view-animation state of one drawn actor.
#[derive(Default)]
struct Look {
    setup: bool,
    /// A stationary mover can start moving while the worker owns the world.
    mobile: bool,
    /// Most recent worker endpoint already bound to prev/cur, if any.
    preview_tick: Option<u64>,
    model: String,
    team: [u8; 3],
    extras: Option<Arc<Extras>>,
    running: Option<Running>,
    /// Parts the rig frames leave alone (the tread meshes).
    own_mesh: Vec<bool>,
    /// Per part: its equipment type.
    equipment: Vec<Option<String>>,
    hidden: HashSet<String>,
    applied: Option<HashSet<String>>,
    trailer: Option<TrailerView>,
    aspect: Option<AspectPlay>,
    building: bool,
    waiting_aspect: bool,
    static_normal: bool,
    construction_raise: bool,
    character: Option<Character>,
    /// The aspect skin the parts wear (None: the model's own textures).
    skin: Option<String>,
    /// Per Performer turret: its node's parts, turned by the sim's yaw.
    turrets: Vec<Option<TurretMotion>>,
    /// Vertical displacement for construction and corpses on this tick.
    sink: f32,
    /// An aircraft waiting in its hangar (parts hidden).
    in_hangar: bool,
    /// What falls (StanceFalling, actor state 24): AspectFalling's own model, shown over
    /// the hidden parts, with the time it started and the frame shown.
    falling: Option<FallingView>,
    /// True while outside the padded camera frustum or fog-hidden, so per-frame
    /// mesh/bone/turret updates skip cleanly until re-entering view.
    culled: bool,
    /// Last terrain edit count observed for building and parked vehicle placement.
    terrain_changes: usize,
    /// The sampled origin can be above the simulation's Z on a slope.
    /// Keep the source Z and type so even a vertical-only move invalidates it.
    ground_source: Option<(aa_play::DefId, f32)>,
}

impl Look {
    /// The camera keeps panning between full frustum tests. Keep movers
    /// near the edge on the live clock, including their walking samples.
    fn presentation_radius(&self, worker_motion: bool) -> f32 {
        if self.building || (worker_motion && self.mobile) { 24.0 } else { 12.0 }
    }

    fn needs_skin(&self, skin: Option<&str>) -> bool {
        self.aspect.as_ref().is_none_or(|a| a.ids == "aspect_normal") && skin != self.skin.as_deref()
    }

    fn needs_model(&self, want: &str) -> bool {
        self.aspect.as_ref().map_or(want != "aspect_normal" || !self.static_normal, |a| a.ids != want)
    }

    fn equipment_needs_update(&self) -> bool {
        !self.in_hangar && !self.waiting_aspect && self.falling.is_none()
            && !self.equipment.is_empty() && self.applied.as_ref() != Some(&self.hidden)
    }

    /// Cache the terrain projection only. Interpolation, sinking, wheel and
    /// turret animation, visibility and model changes still run every tick.
    fn next_placement(
        &mut self,
        world: &World,
        actor: &aa_play::Actor,
        previous: Placement,
        terrain_changes: usize,
    ) -> Placement {
        let stationary = self.terrain_changes == terrain_changes
            && previous.origin.x == actor.pos.x
            && previous.origin.y == actor.pos.y
            && previous.facing == actor.facing;
        if stationary && (self.building || self.ground_source == Some((actor.def, actor.pos.z))) {
            return previous;
        }
        let def = world.data.def(actor.def);
        // The placement of a generated city block can depend on its
        // parent's height. Never introduce a new cache hit for those.
        let tracked = !def.conform_to_terrain || world.map.native_terrain.is_some() || world.map.heights.is_empty();
        self.ground_source = (tracked && !def.structure).then_some((actor.def, actor.pos.z));
        self.terrain_changes = terrain_changes;
        Placement::with_def(world, actor, def)
    }

    fn initial_visibility(&self, index: usize) -> Visibility {
        if self.in_hangar || self.waiting_aspect || self.equipment.get(index).and_then(Option::as_ref).is_some_and(|eq| self.hidden.contains(eq)) {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        }
    }
}

struct FallingView {
    model: Arc<AnimModel>,
    parts: Vec<Entity>,
    part_states: Vec<PartState>,
    start: f32,
    shown: usize,
}

/// An aircraft created in its airfield's or carrier's hangar waits there
/// unseen until the runway releases it (CreateDenizen 0x56CC10 sets actor
/// +8 flag 0x40000000 and virtual +0x50(0) through 0x4D04B0; the release
/// 0x5695B0 / 0x4D7EA0 shows it again): no model, so no shadow either.
fn in_hangar(world: &World, id: ActorId) -> bool {
    world.books.actor(id).and_then(|b| b.aircraft.as_ref()).is_some_and(|x| x.hidden)
}

/// How far a corpse has sunk into the ground (view update 0x459E10 ->
/// 0x457DF0): its Size height (0x469AC0) x the body's sink fraction
/// 0x5617E0, (t - death - rot_time) / sink_time once rot_time has passed
/// (sink_time >= 0.0001). The death time is the sim's dead_at, whose corpse
/// timer (rot + sink, capped at 10 s, 0x562380) removes it, so the sink and
/// the removal stay together; with rot + sink > 10 s the corpse is removed
/// before it sinks, as in the original.
fn corpse_sink(world: &World, actor: &aa_play::Actor, size_height: f32, alpha: f32) -> f32 {
    let def = world.data.def(actor.def);
    let Some(c) = world.combat.actor(actor.id) else { return 0.0 };
    if def.sink_time < 1.0e-4 {
        return 0.0;
    }
    let t = world.time - (1.0 - alpha) * aa_play::DT - c.dead_at - def.rot_time;
    if t <= 0.0 {
        return 0.0;
    }
    let height = if size_height > 0.0 { size_height } else { 2.0 };
    height * (t / def.sink_time).min(1.0)
}

/// One drawn actor: a parent with its transform and either per-part Bevy child
/// entities (Mode A/B) or persistent GPU-resident DOTS slots + 1 lightweight
/// picking proxy (Mode C/D).
#[derive(Component)]
pub struct ActorView {
    // (see `apply_tints` for the parts' tinted materials)
    pub id: ActorId,
    rig: Option<Arc<Rig>>,
    parts: Vec<Entity>,
    /// Authored `Sg`/`Sg2`/`Sgv` shadow-only children (and their NIF node ancestry)
    /// when a static building casts stencil shadows from helper geometry.
    shadow_parts: Vec<(Entity, Vec<String>)>,
    /// True when this actor's parts are currently driven by `DotsSceneBridge` slots.
    dots_active: bool,
    /// Last synced parent `Visibility != Visibility::Hidden` (fog / wreck hide).
    dots_parent_visible: bool,
    /// Cached `ActorTints` value for seamless Mode D Hybrid transitions.
    last_tint: Option<([f32; 3], [f32; 4])>,
    /// Single lightweight `(Aabb, Transform, ChildOf)` entity for Mode C picking/selection.
    pick_proxy: Option<Entity>,
    /// Logical per-part backing state (populated whenever `should_register_dots_assets()`).
    part_states: Vec<PartState>,
    /// Logical authored shadow-helper backing state.
    shadow_states: Vec<ShadowPartState>,
    /// The simulation's terrain placement at the last two ticks.
    prev: Placement,
    cur: Placement,
    /// Last interpolated inputs and their native model matrix. The root
    /// transform is owned here. Child animations keep running while it rests.
    pose: Placement,
    model_matrix: Mat4,
    tick: u64,
    look: Look,
}

impl ActorView {
    /// A partially seen regiment's banner can use a member under fog.
    /// Sample its position without moving that hidden hierarchy.
    pub(crate) fn presentation_position(&self, tf: &Transform, vis: &Visibility, alpha: f32) -> Vec3 {
        if *vis == Visibility::Hidden && self.prev != self.cur && self.look.trailer.is_none() {
            let origin = self.prev.origin.lerp(self.cur.origin, alpha.clamp(0.0, 1.0));
            to_render(origin - Vec3::Z * self.look.sink)
        } else {
            tf.translation
        }
    }

    /// The exact actor-local transform already applied to the drawn barrel.
    /// Non-instanced models may have no part state to read it from.
    pub(crate) fn turret_pose(&self, i: usize) -> Option<Mat4> {
        let t = &self.look.turrets.get(i)?.as_ref()?.mount;
        if !t.shown.is_finite() {
            return None;
        }
        let tf = match self.part_states.get(*t.parts.first()?) {
            Some(part) => part.local_tf,
            None => t.transform(t.shown, t.shown_pitch),
        };
        Some(tf.to_matrix())
    }

    /// A trailer has its own wheel tracks but no independent ActorView.
    pub(crate) fn trailer_track_positions(&self) -> Option<(Vec3, Vec2)> {
        Some(self.look.trailer.as_ref()?.state.track_positions())
    }

    /// Render-space placement of the interpolated trailer, for its own sockets.
    pub(crate) fn trailer_matrix(&self) -> Option<Mat4> {
        let model = self.look.trailer.as_ref()?.state.matrix();
        let c = view::to_render_basis();
        Some(c * model * c.inverse())
    }
}

/// The actors' colours from VFXTintModifier (`effects::publish_tints`, `0x717E40`):
/// `(mul_rgb, lirp_rgba)` where `lirp_rgba.a > 0` blends the final colour toward `lirp_rgba.rgb`.
#[derive(Resource, Default)]
pub struct ActorTints(pub HashMap<ActorId, ([f32; 3], [f32; 4])>);

/// Only a full Update changes actor membership, fog or the pair of tick
/// samples. Collect eligible roots in that pass rather than scanning all
/// actors again on every intervening presentation frame.
#[derive(Resource, Default)]
pub(crate) struct PendingActors {
    pub(crate) watched: Vec<ActorId>,
    moving: Vec<Entity>,
    // Small subset still sampling worker motion when background interpolation
    // has reached its endpoint. Trailers and turrets remain in animated.
    moving_in_view: Vec<Entity>,
    animated: Vec<Entity>,
    /// Once the background pose holds, only visible part animation can
    /// still advance. The drawbar itself always uses the background clock.
    animated_held: Vec<Entity>,
    last_sample: Option<(f32, f32)>,
}

impl PendingActors {
    fn sample_clocks(&mut self, alpha: f32, motion: f32, new_frame: bool) -> (bool, bool) {
        let last = self.last_sample.replace((alpha, motion));
        let background_held = last.is_some_and(|(a, _)| a == alpha);
        let all_held = !new_frame && last == Some((alpha, motion));
        (background_held, all_held)
    }
}

/// Only the transforms of the units already drawn for the local player.
/// No commands, events, AI state or world references cross this boundary.
pub(crate) struct MotionFrame {
    pub(crate) tick: u64,
    actors: HashMap<ActorId, Placement>,
    pub(crate) anchors: HashMap<u32, Vec2>,
}

impl MotionFrame {
    pub(crate) fn capture(b: &Battle, watched: &[ActorId]) -> Self {
        let w = &b.world;
        let mut actors = HashMap::with_capacity(watched.len());
        let mut anchors = HashMap::new();
        for &id in watched {
            let Some(a) = w.actor_on_map(id) else { continue };
            if !a.alive || !crate::ui::fog::sees(b, id) {
                continue;
            }
            actors.insert(id, Placement::of(w, a));
            if let Some(org) = a.org && !anchors.contains_key(&org)
                && let Some(c) = aa_play::combat::org_state(w, org)
                && c.position.length_squared() > 0.0
            {
                anchors.insert(org, c.position);
            }
        }
        Self { tick: w.tick, actors, anchors }
    }

    pub(crate) fn len(&self) -> usize {
        self.actors.len()
    }
}

impl ActorView {
    // Towing uses its own drawbar history. Foundations and sinking wrecks
    // must retain their full-update ground and construction adjustments.
    fn streams_motion(&self) -> bool {
        !self.look.culled && self.look.trailer.is_none() && !self.look.building && self.look.sink == 0.0
    }
}

/// A part wearing a copy of its material with the actor's tint.
#[derive(Component)]
struct TintedPart {
    plain: Handle<OriginalMaterial>,
    tinted: Handle<OriginalMaterial>,
    last: ([f32; 3], [f32; 4]),
}

/// The tint multiplies the material's colours or blends via `lirp` (`0x717E40`):
/// each part of a tinted actor gets its own copy for as long as the tint lasts
/// (Mode A/B) or updates its GPU instance tint in place (Mode C/D).
/// Also syncs post-fog / post-effects parent `Visibility` changes into
/// `DotsSceneBridge` on the exact same frame with zero pop-in.
#[allow(clippy::too_many_arguments)]
fn apply_tints(
    mut commands: Commands,
    (tints, actor_map): (Res<ActorTints>, Res<ActorEntityMap>),
    (render_mode, mut dots): (
        Option<Res<crate::render_mode::RenderModeState>>,
        Option<ResMut<DotsSceneBridge>>,
    ),
    mut views: Query<(Entity, &mut ActorView, &Visibility)>,
    mut pending: ResMut<PendingActors>,
    mut trailer_vis: Query<&mut Visibility, (With<TrailerRoot>, Without<ActorView>)>,
    mut parts: Query<(&mut MeshMaterial3d<OriginalMaterial>, Option<&mut TintedPart>)>,
    mut materials: ResMut<Assets<OriginalMaterial>>,
    (mut prev_tinted, mut next_tinted): (Local<Vec<ActorId>>, Local<Vec<ActorId>>),
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::TINTS);
    let use_dots = render_mode
        .as_deref()
        .is_some_and(crate::render_mode::RenderModeState::use_dots_renderer)
        && dots.is_some();
    pending.moving.clear();
    pending.moving_in_view.clear();
    pending.animated.clear();
    pending.animated_held.clear();
    pending.watched.clear();
    pending.last_sample = None;
    for (entity, mut view, vis) in &mut views {
        let pv = *vis != Visibility::Hidden;
        let in_view = pv && !view.look.culled;
        let walking = in_view && view.look.character.as_ref().is_some_and(|ch| ch.walk_sample.is_some());
        let turret = in_view && !view.look.turrets.is_empty();
        let moving = pv && view.prev != view.cur;
        // A unit can receive a move order before it has a nonzero stride.
        // Collect such roots for both capture and playback on this very turn.
        let watched = pv && (moving || turret || walking || view.look.mobile) && view.streams_motion();
        if watched {
            pending.watched.push(view.id);
        }
        // A turret can keep pitching after interpolation reaches the end
        // of a tick. Drawbars have a separate pose and wheel state.
        if view.look.trailer.is_some() || turret {
            pending.animated.push(entity);
            if turret || walking || (in_view && view.look.running.is_some()) {
                pending.animated_held.push(entity);
            }
        } else if moving || walking || watched {
            // A stride can continue while a placement is stationary.
            // Include off-camera moving roots: they can still cast shadows.
            pending.moving.push(entity);
            if !view.look.culled {
                pending.moving_in_view.push(entity);
            }
        }
        if view.dots_active {
            if use_dots
                && let Some(dots) = dots.as_deref_mut()
                && pv != view.dots_parent_visible
            {
                view.dots_parent_visible = pv;
                sync_actor_dots_visibility(&view, dots);
            }
        } else if let Some(t) = &view.look.trailer
            && let Some(te) = t.entity
            && let Ok(mut tv) = trailer_vis.get_mut(te)
        {
            // Keep Bevy-mode trailers strictly synchronized with their parent
            // truck's fog-of-war visibility on the exact same frame so enemy
            // trailers never remain visible or cast directional shadows under fog.
            let want = if pv && t.visible { Visibility::Inherited } else { Visibility::Hidden };
            if *tv != want {
                *tv = want;
            }
        }
    }
    if tints.0.is_empty() && prev_tinted.is_empty() {
        return;
    }
    // Untint actors that were tinted last frame and are no longer in `tints.0`.
    for &id in prev_tinted.iter() {
        if tints.0.contains_key(&id) {
            continue;
        }
        let Some(entity) = actor_map.get(id) else { continue };
        let Ok((_, mut view, _)) = views.get_mut(entity) else { continue };
        view.last_tint = None;
        if view.dots_active {
            if let Some(dots) = dots.as_deref_mut() {
                for p in &view.part_states {
                    if let Some(slot) = p.slot {
                        apply_tint_to_slot(dots, slot, None);
                    }
                }
                if let Some(t) = &view.look.trailer {
                    for p in &t.part_states {
                        if let Some(slot) = p.slot {
                            apply_tint_to_slot(dots, slot, None);
                        }
                    }
                }
                if let Some(f) = &view.look.falling {
                    for p in &f.part_states {
                        if let Some(slot) = p.slot {
                            apply_tint_to_slot(dots, slot, None);
                        }
                    }
                }
            }
            continue;
        }
        let trailer_parts = view.look.trailer.as_ref().map(|t| t.parts.as_slice()).unwrap_or(&[]);
        for &p in view.parts.iter().chain(trailer_parts.iter()) {
            let Ok((mut mat, Some(t))) = parts.get_mut(p) else { continue };
            if mat.0 == t.tinted {
                mat.0 = t.plain.clone();
            }
            materials.remove(&t.tinted);
            commands.entity(p).remove::<TintedPart>();
        }
    }
    next_tinted.clear();
    for (&id, &(mul, lirp)) in &tints.0 {
        next_tinted.push(id);
        let Some(entity) = actor_map.get(id) else { continue };
        let Ok((_, mut view, _)) = views.get_mut(entity) else { continue };
        view.last_tint = Some((mul, lirp));
        if view.dots_active {
            if let Some(dots) = dots.as_deref_mut() {
                for p in &view.part_states {
                    if let Some(slot) = p.slot {
                        apply_tint_to_slot(dots, slot, Some((mul, lirp)));
                    }
                }
                if let Some(t) = &view.look.trailer {
                    for p in &t.part_states {
                        if let Some(slot) = p.slot {
                            apply_tint_to_slot(dots, slot, Some((mul, lirp)));
                        }
                    }
                }
                if let Some(f) = &view.look.falling {
                    for p in &f.part_states {
                        if let Some(slot) = p.slot {
                            apply_tint_to_slot(dots, slot, Some((mul, lirp)));
                        }
                    }
                }
            }
            continue;
        }
        let trailer_parts = view.look.trailer.as_ref().map(|t| t.parts.as_slice()).unwrap_or(&[]);
        for &p in view.parts.iter().chain(trailer_parts.iter()) {
            let Ok((mut mat, tinted)) = parts.get_mut(p) else { continue };
            match tinted {
                None => {
                    let Some(mut copy) = materials.get(&mat.0).cloned() else { continue };
                    let plain = mat.0.clone();
                    let p3 = Vec4::new(mul[0], mul[1], mul[2], 1.0);
                    copy.extension.params.ambient *= p3;
                    copy.extension.params.diffuse *= p3;
                    copy.extension.params.lirp = Vec4::from_array(lirp);
                    let new = materials.add(copy);
                    mat.0 = new.clone();
                    commands.entity(p).insert(TintedPart { plain, tinted: new, last: (mul, lirp) });
                }
                Some(mut t) if mat.0 == t.tinted => {
                    if t.last == (mul, lirp) {
                        continue;
                    }
                    let Some(base) = materials.get(&t.plain).map(|m| (m.extension.params.ambient, m.extension.params.diffuse)) else { continue };
                    let p3 = Vec4::new(mul[0], mul[1], mul[2], 1.0);
                    if let Some(mut m) = materials.get_mut(&t.tinted) {
                        m.extension.params.ambient = base.0 * p3;
                        m.extension.params.diffuse = base.1 * p3;
                        m.extension.params.lirp = Vec4::from_array(lirp);
                    }
                    t.last = (mul, lirp);
                }
                _ => {}
            }
        }
    }
    std::mem::swap(&mut *prev_tinted, &mut *next_tinted);
}

/// Native (x, y ground, z up) -> render (x, z, -y).
pub fn to_render(p: Vec3) -> Vec3 {
    Vec3::new(p.x, p.z, -p.y)
}

/// Render yaw for a native facing angle (0 = native +X); models face native -Y.
pub fn render_yaw(facing: f32) -> f32 {
    facing + std::f32::consts::FRAC_PI_2
}

/// The death clip combat chose for this actor, by its original clip id.
fn death_clip<'w>(world: &'w World, actor: &aa_play::Actor) -> Option<&'w str> {
    let index = world.combat.actor(actor.id)?.death_clip?;
    world.data.def(actor.def).death_clips.get(index).map(|c| c.id.as_str())
}

fn team_of(world: &World, actor: &aa_play::Actor) -> [u8; 3] {
    // A map's independent kingdom (cities, farms) is drawn neutral.
    actor.kingdom.and_then(|k| world.kingdoms.get(k as usize)).filter(|k| !k.independent).map_or(NEUTRAL_TEAM, |k| k.color)
}

#[derive(Clone, Copy, PartialEq)]
struct Placement {
    origin: Vec3,
    up: Vec3,
    facing: f32,
    rise: Option<f32>,
}

impl Placement {
    fn of(world: &World, actor: &aa_play::Actor) -> Self {
        Self::with_def(world, actor, world.data.def(actor.def))
    }

    fn with_def(world: &World, actor: &aa_play::Actor, def: &aa_play::Def) -> Self {
        let mut result = Self { origin: actor.pos, up: Vec3::Z, facing: actor.facing, rise: None };
        // Upright actors already have the exact position, up and yaw. The
        // forward vector built by orientation() is unused on this path.
        if !def.conform_to_terrain && !(def.structure && def.thing_flags & 0x2000 != 0) {
            return result;
        }
        if let Some(o) = aa_play::movement::orientation(world, actor.id) {
            result.origin = o.position;
            result.up = o.up.normalize_or(Vec3::Z);
            // In a generated city layout (5644F0, creation mode 6), 4EB500
            // levels each block's ground to its parent's Z. replay_generated
            // preserves the actor's earlier, pre-brush Z for simulation. Draw
            // the building on its platform. A structure merely captured in
            // the city's zone need not belong to that layout.
            if def.structure && def.thing_flags & 0x2000 != 0
                && let Some(layout) = &world.map.generated
                && let Some(block) = world.books.actor(actor.id)
                && let (Some(city), Some(index)) = (block.block_of, block.placed)
                && let Some(parent) = world.books.actor(city).and_then(|c| c.placed)
                && layout.blocks.contains(&(parent, index))
                && let Some(center) = world.actor(city)
            {
                result.origin.z = center.pos.z;
            }
            if def.conform_to_terrain && !def.axis_locked && def.class != Some(DefClass::Building) {
                // 715E90 measures the height one metre ahead, keeping the
                // horizontal direction. Orthogonal projection onto the
                // slope also rotates the vehicle sideways on a cross slope.
                let horizontal = o.forward.truncate().length();
                if horizontal > 1.0e-6 {
                    result.rise = Some(o.forward.z / horizontal);
                }
            }
        }
        result
    }

    fn between(self, next: Self, alpha: f32) -> Self {
        if self == next || alpha <= 0.0 {
            return self;
        }
        if alpha >= 1.0 {
            return next;
        }
        let mut turn = (next.facing - self.facing).rem_euclid(std::f32::consts::TAU);
        if turn > std::f32::consts::PI {
            turn -= std::f32::consts::TAU;
        }
        Self {
            origin: self.origin.lerp(next.origin, alpha),
            up: self.up.lerp(next.up, alpha).normalize_or(Vec3::Z),
            facing: self.facing + turn * alpha,
            rise: self.rise.zip(next.rise).map(|(a, b)| a + (b - a) * alpha),
        }
    }

    fn matrix(self) -> Mat4 {
        let flat = Vec3::new(self.facing.cos(), self.facing.sin(), 0.0);
        let forward = match self.rise {
            Some(rise) => (flat + Vec3::Z * rise).normalize_or(flat),
            None => (flat - self.up * flat.dot(self.up)).normalize_or(flat),
        };
        view::model_matrix(self.origin, forward, self.up)
    }
}

/// Use the simulation's 45E620 selection, including combined conditions,
/// disabled structures and deferred changes during non-looping animations.
fn stance_aspect<'a>(world: &'a World, actor: &aa_play::Actor) -> Option<&'a str> {
    aa_play::movement::stance(world, actor.id)?.aspect.as_deref()
}

fn construction_sink(world: &World, actor: &aa_play::Actor, raise: bool) -> f32 {
    if !raise || !actor.alive || !world.books.actor(actor.id).is_some_and(|b| b.constructing) {
        return 0.0;
    }
    let max = world.combat.actor(actor.id).map_or(0.0, |c| c.max_health);
    let max = if max > 0.0 { max } else { world.data.def(actor.def).health };
    if max > 0.0 { (1.0 - actor.health / max).clamp(0.0, 1.0) * 2.5 } else { 0.0 }
}

/// The file name of a texture path without its extension, lower case.
fn texture_stem(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(s, _)| s).to_ascii_lowercase()
}

/// The same path with another file name (its folder and extension kept).
fn with_stem(path: &str, stem: &str) -> String {
    let (folder, name) = path.rsplit_once(['/', '\\']).map_or(("", path), |(f, n)| (f, n));
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    let file = if ext.is_empty() { stem.to_owned() } else { format!("{stem}.{ext}") };
    if folder.is_empty() { file } else { format!("{folder}/{file}") }
}

/// The aspect a building shows for what it is doing (StancePacking,
/// StanceUnpacking, StanceDeath; else AspectNormal), for data without a
/// stance list.
fn building_aspect(activity: Activity) -> &'static str {
    match activity {
        Activity::Packing => "aspect_packing",
        Activity::Unpacking => "aspect_unpacking",
        Activity::Dying | Activity::Dead => "aspect_death",
        _ => "aspect_normal",
    }
}

/// The model of an aspect (FxTables view aspects), Data-relative.
fn aspect_model<'a>(fx: &'a crate::effects::data::ActorFx, ids: &str) -> Option<&'a str> {
    fx.view.aspects.iter().find(|a| a.ids == ids).and_then(|a| a.model.as_deref())
}

/// A different model replaces the building. A skin-only stance keeps
/// the normal model and its current animation.
struct BuildingAspect<'a> {
    ids: &'a str,
    path: Option<&'a str>,
    skin: Option<&'a str>,
}

fn active_building_aspect<'a>(world: &World, actor: &aa_play::Actor, fx: &'a crate::effects::data::ActorFx) -> BuildingAspect<'a> {
    let stance = if world.data.def(actor.def).stances.is_empty() {
        building_aspect(actor.activity)
    } else {
        stance_aspect(world, actor).unwrap_or("aspect_normal")
    };
    let normal = aspect_model(fx, "aspect_normal");
    if stance != "aspect_normal" && let Some(a) = fx.view.aspects.iter().find(|a| a.ids == stance) {
        if let Some(path) = a.model.as_deref() && Some(path) != normal {
            return BuildingAspect { ids: &a.ids, path: Some(path), skin: None };
        }
        return BuildingAspect { ids: "aspect_normal", path: normal, skin: a.skin.as_deref() };
    }
    BuildingAspect { ids: "aspect_normal", path: normal, skin: None }
}

/// A Defender assigns targets per weapon. A building's anti-air turret
/// can be tracking a plane while the actor has no general combat target.
fn turret_target(world: &World, actor: &aa_play::Actor, index: usize) -> Option<Vec3> {
    let live_position = |id| world.actor(id).filter(|a| a.alive).map(|a| a.pos);
    let combat = world.combat.actor(actor.id);
    if let Some(c) = combat.filter(|c| !c.defender.targets.is_empty()) {
        let weapons = &world.data.def(actor.def).weapons;
        let mut defender_mount = false;
        for &(weapon, target) in &c.defender.targets {
            if weapons.get(weapon).and_then(|w| usize::try_from(w.turret).ok()) != Some(index) {
                continue;
            }
            defender_mount = true;
            if let Some(pos) = target.and_then(live_position) {
                return Some(pos);
            }
        }
        if defender_mount {
            return None;
        }
    }
    actor.combat.target.and_then(live_position).or_else(|| {
        use aa_play::combat::tasks::Aim;
        match combat?.aim? {
            Aim::Actor(id) | Aim::Repair(id) => live_position(id),
            Aim::Point(p) => Some(p.extend(world.map.height_at(p))),
        }
    })
}

/// Once the effect tables are loaded: the view data of a drawn actor
/// (tires and treads, equipment, the truck's trailer).
#[allow(clippy::too_many_arguments)]
fn set_up(
    look: &mut Look,
    actor: &aa_play::Actor,
    world: &World,
    tables: &crate::effects::data::FxTables,
    library: &mut Library,
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<OriginalMaterial>,
    images: &mut Assets<Image>,
    rig_meshes: bool,
    use_dots: bool,
    should_register: bool,
    parent_visible: bool,
    mut dots: Option<&mut DotsSceneBridge>,
) {
    look.setup = true;
    let def = world.data.def(actor.def);
    look.mobile = def.speed_max > 0.0 || matches!(def.class, Some(DefClass::Member | DefClass::Truck));
    look.building = def.class == Some(DefClass::Building);
    let Some(fx) = tables.actors.get(&def.id.to_ascii_lowercase()) else { return };
    look.construction_raise = look.building && fx.enter.iter().any(|f| {
        f.kind == "CREATE_VFX" && f.state == "construction" && f.ids == "construction_raise_vfx"
    });
    let node = |bone: &str| tables.bones.get(bone).map(|n| n.to_ascii_lowercase()).unwrap_or_else(|| bone.to_owned());
    if let Some(extras) = look.extras.clone() {
        let tires: Vec<(String, bool)> = fx.view.tires.iter().map(|(b, front)| (node(b), *front)).collect();
        look.running = Running::new(&extras.info, &tires, fx.view.tire_circumference, extras.treads.clone());
        look.own_mesh = (0..extras.info.parts.len()).map(|i| extras.treads.iter().any(|(p, _, _)| *p == i)).collect();
        look.equipment = extras.info.parts.iter().map(|p| p.equipment.clone()).collect();
        // The Performer turrets (turret_ids -> Bone node, 453BF0).
        look.turrets = fx
            .turrets
            .iter()
            .enumerate()
            .map(|(i, ids)| {
                let mut t = view::TurretView::new(&extras.info, &node(ids))?;
                let td = def.turrets.get(i).cloned();
                t.pitch = td.as_ref().map_or(0.0, |d| d.pitch_start);
                Some(TurretMotion { mount: t, yaw: 0.0, target: None, def: td })
            })
            .collect();
        // View WhenCreated FXC_Equipment (e.g. a mortar team carries its tube).
        equipment(&fx.created, &mut look.hidden);
        // The towed trailer (MoverComponent trailer_actor, 4D6F10).
        if let (Some(tid), Some((hitch_bone, truck_offset))) = (fx.view.trailer.as_ref(), fx.view.hitch.as_ref())
            && let Some(tfx) = tables.actors.get(tid)
            && let Some(prefix) = tfx.resource_prefix.as_ref()
        {
            let truck_hitch = extras
                .info
                .nodes
                .get(&node(hitch_bone))
                .map_or(Vec3::from(*truck_offset), |b| b.global.w_axis.truncate());
            let path = format!("{prefix}.nif");
            let reg_dots = if should_register { dots.as_deref_mut() } else { None };
            if let Some(parts) = library.static_model(&path, look.team, meshes, materials, images, reg_dots) {
                let textras = library.extras_of(&path);
                let trailer_bone = tfx.view.hitch.as_ref().map_or("hitch".to_owned(), |(b, _)| node(b));
                let trailer_offset = tfx.view.hitch.as_ref().map_or([0.0; 3], |(_, o)| *o);
                let hitch = textras
                    .as_ref()
                    .and_then(|te| te.info.nodes.get(&trailer_bone))
                    .map_or(Vec3::new(0.0, -1.0, 0.5), |b| b.global.w_axis.truncate());
                let f = Vec2::new(actor.facing.cos(), actor.facing.sin());
                let mut state = Trailer::spawn(actor.pos, f, *truck_offset, trailer_offset, hitch, [Vec2::from(tfx.view.rear[0]), Vec2::from(tfx.view.rear[1])]);
                let h = Placement::of(world, actor).matrix().transform_point3(truck_hitch);
                state.seed(h, f, aa_play::movement::trailer_pose(world, actor.id), |p| world.map.height_at(p));
                let tires: Vec<(String, bool)> = tfx.view.tires.iter().map(|(b, front)| (node(b), *front)).collect();
                let running = textras
                    .as_ref()
                    .and_then(|te| Running::new(&te.info, &tires, tfx.view.tire_circumference, te.treads.clone()));
                let world_tf = view::render_transform(state.matrix());
                let visible = trailer_should_show(actor, look.in_hangar);
                let mut part_states = Vec::new();
                if should_register {
                    part_states.reserve(parts.len());
                    for (mesh, material) in parts.iter() {
                        part_states.push(PartState {
                            mesh: mesh.clone(),
                            material: material.clone(),
                            local_tf: Transform::IDENTITY,
                            local_visible: true,
                            base_flags: dots_flags::ACTOR_DEFAULT,
                            slot: None,
                        });
                    }
                }
                let (entity, bevy_parts) = if use_dots {
                    if let Some(d) = dots.as_deref_mut() {
                        let t_root = world_tf.to_matrix();
                        let t_vis = parent_visible && visible;
                        for p in &mut part_states {
                            alloc_part_slot(d, p, t_root, t_vis, None, meshes, materials);
                        }
                    }
                    (None, Vec::new())
                } else {
                    let t_vis = if parent_visible && visible { Visibility::Inherited } else { Visibility::Hidden };
                    let entity = commands.spawn((world_tf, t_vis, TrailerRoot)).id();
                    let bevy_parts: Vec<Entity> = parts
                        .iter()
                        .map(|(mesh, material)| commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()), ChildOf(entity))).id())
                        .collect();
                    (Some(entity), bevy_parts)
                };
                look.trailer = Some(TrailerView {
                    entity,
                    parts: bevy_parts,
                    part_states,
                    model_path: path,
                    world_tf,
                    visible,
                    state,
                    running,
                    truck_hitch,
                });
            }
        }
    }
    if fx_stats_enabled() && (look.running.is_some() || look.trailer.is_some() || look.equipment.iter().any(Option::is_some)) {
        info!(
            "view: actor {} {} ({}): {} tires, {} treads, equipment {:?} hidden {:?}, trailer {}",
            actor.id,
            def.id,
            look.model,
            fx.view.tires.len(),
            look.extras.as_ref().map_or(0, |e| e.treads.len()),
            look.equipment.iter().flatten().collect::<Vec<_>>(),
            look.hidden,
            look.trailer.is_some()
        );
    }
    if !look.building && !fx.view.animations.is_empty() {
        let key = def.id.to_ascii_lowercase();
        let cdef = if let Some(cached) = library.characters.get(&key) {
            cached.clone()
        } else {
            let cdef = Arc::new(CharacterDef::new(fx));
            // The KF bakes are shared across teams and live for the battle.
            // Schedule them once per definition, not once per recruit.
            cdef.preload(&look.model, rig_meshes, library);
            library.characters.insert(key, cdef.clone());
            cdef
        };
        look.character = Some(Character::new(cdef, actor.id, world.time));
    }
    // A truck that unpacks: its building's unpacking aspect is decoded now,
    // so the camp starts from its first frame when the truck deploys.
    if let Some(target) = def.unpacks_to
        && let Some(tfx) = tables.actors.get(&world.data.def(target).id.to_ascii_lowercase())
        && let Some(m) = aspect_model(tfx, "aspect_unpacking")
    {
        library.animated.request(m, look.team);
    }
    // Buildings: start decoding the aspects they may show.
    if look.building {
        look.waiting_aspect = active_building_aspect(world, actor, fx).ids != "aspect_normal";
        for ids in ["aspect_normal", "aspect_packing", "aspect_unpacking", "aspect_death"] {
            if let Some(m) = aspect_model(fx, ids) {
                library.animated.request(m, look.team);
            }
        }
    }
    if let Some(m) = aspect_model(fx, "falling") {
        library.animated.request(m, look.team);
    }
}

/// The actor-local part of animation playback, with no shared asset writes.
/// Report changes to the ordered pass so profiling uses the same workers.
fn advance_character(
    ch: &mut Character,
    actor: &aa_play::Actor,
    world: &World,
    now: f32,
    tick_changed: bool,
    fired: Option<u32>,
    hidden: &mut HashSet<String>,
) -> bool {
    ch.walk_sample = None;
    let mut changed = false;
    // Character::update only inspects tick-rate simulation state (`world.time`,
    // activity, speed, stance, performer, fired). Skip it on interpolated frames
    // between 16 Hz ticks once initialized.
    if tick_changed || fired.is_some() || ch.current.is_none() {
        let death = death_clip(world, actor);
        changed = ch.update(actor, world, fired, death, hidden);
        if changed && ch.mode == Mode::Die {
            ch.started = actor.activity_since;
            ch.anim_start = actor.activity_since;
        }
    }
    let Some(a) = ch.current.as_ref() else { return changed };
    // WhenDoAtTime cues (gameplay seconds into the animation) run even off-screen
    // so equipment visibility stays synchronized when panning back into view.
    let cues = &a.at_time;
    if ch.cues < cues.len() {
        let elapsed = now - ch.started;
        while ch.cues < cues.len() && elapsed >= cues[ch.cues].time {
            equipment(std::slice::from_ref(&cues[ch.cues]), hidden);
            ch.cues += 1;
        }
    }
    changed
}

fn report_character(ch: &Character, actor: &aa_play::Actor, world: &World) {
    let c = ch.current.as_ref();
    info!(
        "character: actor {} {} [{}] {:?} speed {:.2} -> {:?} {} {} ({}) length {} blend {}",
        actor.id,
        world.data.def(actor.def).id,
        ch.set.map_or("normal", |i| ch.def.sets[i].0.as_str()),
        actor.activity,
        actor.motion.speed,
        ch.mode,
        c.map_or("-", |a| a.kind.as_str()),
        c.map_or("-", |a| a.ids.as_str()),
        c.map_or("-", |a| a.kf.as_str()),
        c.map_or(0.0, |a| a.length),
        if ch.pending.as_ref().is_some_and(|p| p.1.is_some()) { ch.def.blend_time } else { 0.0 }
    );
}

fn finish_culled_character(ch: &mut Character) -> bool {
    if ch.current.is_none() {
        return false;
    }
    if ch.pending.take().is_some() {
        ch.held = None;
        ch.blend = None;
        ch.blend_end = None;
    }
    ch.ready_frame = None;
    ch.drawn
}

/// Sample the same animation both when spawning a unit's parts and on
/// later frames. Returns false when the fallback rig needs to be drawn.
#[allow(clippy::too_many_arguments)]
fn animate_character(
    ch: &mut Character,
    actor: &aa_play::Actor,
    world: &World,
    now: f32,
    walk_now: f32,
    in_view: bool,
    log: bool,
    all_meshes: bool,
    model: &str,
    library: &mut Library,
    meshes: &mut Assets<Mesh>,
    dots: Option<&mut DotsSceneBridge>,
    draw: impl FnOnce(&[Handle<Mesh>], Option<&mut DotsSceneBridge>),
) -> bool {
    // Off-screen or fog-hidden actors never trigger blend bakes, lazy GPU mesh
    // uploads, or `Mesh3d` component mutations.
    if !in_view {
        return finish_culled_character(ch);
    }
    let Some(a) = ch.current.as_ref() else { return false };
    // The animation started: determine held nodes and compact blend start key.
    if let Some((shown, blend_at)) = ch.pending.take() {
        let base = library.ready_base(model, all_meshes);
        match (&base, &shown) {
            (Some(b), Some(Shown::Kf { anim: old_anim, frame: old_frame, held: None }))
                if !a.kf.is_empty() && fast_no_held(b, &old_anim.kf, &a.kf) =>
            {
                // Fast path: target KF drives every node the previous KF moved,
                // so no held-node clip or main-thread `pose_now` evaluation is needed.
                ch.held = None;
                ch.blend = blend_at.map(|at| {
                    (BlendFrom::KfFrame { kf: old_anim.kf.to_ascii_lowercase(), frame: old_frame & !1 }, at)
                });
                ch.blend_end = ch.blend.as_ref().map(|(_, at)| at + ch.def.blend_time);
            }
            (Some(b), Some(s)) => {
                let from = pose_now(b, s);
                ch.held = match &from {
                    Some(p) if !a.kf.is_empty() => held_of(b, p, &a.kf),
                    _ => None,
                };
                ch.blend = from.zip(blend_at).map(|(p, at)| (BlendFrom::Pose(PoseBits::of(&p)), at));
                ch.blend_end = ch.blend.as_ref().map(|(_, at)| at + ch.def.blend_time);
                if log && ch.held.is_some() {
                    info!("character: actor {} keeps the pose of nodes {} does not drive", actor.id, a.kf);
                }
            }
            _ => {
                ch.held = None;
                ch.blend = None;
                ch.blend_end = None;
                if log && base.is_none() && shown.is_some() {
                    info!("character: actor {} switches to {} without a blend: the model's data is still loading", actor.id, a.kf);
                }
            }
        }
    }
    // 499FF0: idle and move loop, the other types play once.
    let looping = matches!(a.kind.as_str(), "MOVE" | "IDLE");
    let length = a.length.max(0.05);
    // The KF clip, asked for during a blend too so it is baked by its end.
    let clip = if let Some(c) = &ch.ready_clip {
        Some(c.clone())
    } else if a.kf.is_empty() {
        None
    } else {
        let clip = library.kf_clip(model, &a.kf, looping, all_meshes, ch.held.as_ref().map(|h| (h, now))).flatten();
        if ch.held.is_none() {
            ch.ready_clip.clone_from(&clip);
        }
        clip
    };
    // 44F7B0 -> 7170F0 on every view update: the rate is KF length /
    // length x the state's rate; a new sequence, or a new start or rate of
    // the same one, puts the sequence offset at -start.
    if let Some(c) = &clip {
        let rate = c.duration.max(1.0 / FRAME_RATE) / length * ch.state_rate;
        if ch.seq_new || rate != ch.seq_rate || ch.anim_start != ch.seq_start {
            ch.seq_start = ch.anim_start;
            ch.seq_rate = rate;
            ch.offset = match ch.blend_end {
                // The clip came after its blend ended: 884060 left the offset there.
                Some(end) if ch.seq_new => -end,
                _ => -ch.anim_start,
            };
            ch.seq_new = false;
        }
    }
    let walking = ch.mode == Mode::Move && a.kind == "MOVE";
    let sample_time = if walking { walk_now } else { now };
    if let Some((_, start)) = &ch.blend {
        let end = start + ch.def.blend_time;
        ch.offset = -end;
        if sample_time >= end {
            ch.blend = None;
        }
    }
    // 7170F0 / 884060: a blend into this animation is running.
    let mut blended = None;
    if let Some((from, start)) = ch.blend.clone() {
        let time = ch.def.blend_time;
        match library.blend_clip(model, &from, &a.kf, time, all_meshes, now) {
            Some(Some(c)) => {
                let f = crate::effects::anim::frame_at(c.len(), false, sample_time - start);
                if f < c.len() {
                    blended = Some((c, f));
                    ch.shown = Some(Shown::Blend { from, anim: a.clone(), time, frame: f as u32 });
                }
            }
            // Still baking (a frame or two): the parts keep their pose.
            None => {
                if log {
                    info!("character: actor {} waits {:.3} s for the blend into {}", actor.id, now - start, a.kf);
                }
                return ch.drawn;
            }
            // It cannot be baked (or burst cap reached): the KF plays from its start at once.
            Some(None) => {
                ch.blend = None;
                ch.blend_end = None;
                ch.offset = -ch.anim_start;
            }
        }
    }
    if walking {
        let active = blended.as_ref().map(|(clip, _)| clip).or(clip.as_ref());
        ch.walk_sample = active.map(|clip| (world.time, clip.clone()));
    }
    let mut dots = dots;
    let frame = if let Some((c, f)) = &blended {
        ch.ready_frame = None;
        c.frame(*f, meshes, dots.as_deref_mut())
    } else {
        let Some(c) = clip.as_ref() else { return ch.drawn };
        let t = ch.seq_rate * (sample_time + ch.offset);
        let f = c.frame_at(looping, t);
        if ch.ready_frame == Some(f) {
            return true;
        }
        let frame = c.frame(f, meshes, dots.as_deref_mut());
        if frame.is_some() {
            ch.ready_frame = ch.ready_clip.is_some().then_some(f);
            ch.shown = Some(Shown::Kf { anim: a.clone(), frame: f as u32, held: ch.held.clone() });
        }
        frame
    };
    let Some(frame) = frame else { return ch.drawn };
    ch.drawn = true;
    draw(&frame, dots);
    true
}

/// A one-tick segment displays tick - 1 + alpha, while the animation
/// convention samples tick + alpha. A buffered segment can span several
/// ticks, so use its displayed position rather than its newest endpoint.
fn walk_progress(displayed_tick: f64, full_tick: u64) -> f32 {
    (displayed_tick - full_tick as f64 + 1.0) as f32
}

/// Present only the sampled geometry. The full update still owns clip
/// selection, blend transitions, random draws, equipment and event cues.
fn sample_walk(
    ch: &mut Character,
    alpha: f32,
    meshes: &mut Assets<Mesh>,
    dots: Option<&mut DotsSceneBridge>,
) -> Option<Arc<Vec<Handle<Mesh>>>> {
    let (time, clip) = ch.walk_sample.as_ref()?;
    let now = animation_time(*time, alpha);
    let (shown, index) = match ch.shown.as_mut()? {
        Shown::Kf { frame, .. } => (frame, clip.frame_at(true, ch.seq_rate * (now + ch.offset))),
        Shown::Blend { frame, .. } => {
            let (_, start) = ch.blend.as_ref()?;
            (frame, crate::effects::anim::frame_at(clip.len(), false, now - *start))
        }
    };
    if *shown as usize == index {
        return None;
    }
    let frame = clip.frame(index, meshes, dots)?;
    // A subsequent blend must start from the pose the player actually saw.
    *shown = index as u32;
    if ch.ready_frame.is_some() {
        ch.ready_frame = Some(index);
    }
    Some(frame)
}

/// Both full updates and worker presentations use identical part ownership
/// and mesh registration rules. Treads and other independent parts stay put.
fn draw_actor_frame(
    frame: &[Handle<Mesh>],
    own_mesh: &[bool],
    part_states: &mut [PartState],
    parts: &[Entity],
    dots_active: bool,
    mut dots: Option<&mut DotsSceneBridge>,
    parts_q: &mut Query<(&mut Mesh3d, &mut Transform, &mut Visibility), Without<ActorView>>,
) {
    for (i, mesh) in frame.iter().enumerate() {
        if own_mesh.get(i).copied().unwrap_or(false) {
            continue;
        }
        if let Some(ps) = part_states.get_mut(i)
            && ps.mesh != *mesh
        {
            ps.mesh = mesh.clone();
            if dots_active
                && let Some(slot) = ps.slot
                && let Some(dots) = dots.as_deref_mut()
                && let Some(mid) = dots.mesh_id(mesh.id())
            {
                dots.set_mesh(slot, mid);
            }
        }
        if !dots_active
            && let Some(&part) = parts.get(i)
            && let Ok((mut m, _, _)) = parts_q.get_mut(part)
            && m.0 != *mesh
        {
            m.0 = mesh.clone();
        }
    }
}

/// Interpolate only the last two committed placements. A delayed worker
/// holds the end pose rather than extrapolating or steering the trailer.
pub(crate) fn interpolate_pending(
    clock: Res<crate::session::PresentationClock>,
    mut pending: ResMut<PendingActors>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    render_mode: Option<Res<crate::render_mode::RenderModeState>>,
    mut dots: Option<ResMut<DotsSceneBridge>>,
    mut views: Query<(&mut ActorView, &mut Transform, &Visibility)>,
    mut parts_q: Query<(&mut Mesh3d, &mut Transform, &mut Visibility), Without<ActorView>>,
    mut trailers: Query<(&mut Transform, &mut Visibility), (Without<ActorView>, Without<Mesh3d>)>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::VIEWS);
    let alpha = clock.alpha.clamp(0.0, 1.0);
    let motion = clock.motion_fraction().unwrap_or(alpha);
    // The two clocks can settle on different frames. Always display the
    // final worker pose, even when the background was already at 1.0.
    let (background_held, held) = pending.sample_clocks(alpha, motion, clock.frame.is_some());
    let register = render_mode.as_deref().is_some_and(crate::render_mode::RenderModeState::should_register_dots_assets);
    let moving = if held {
        &[][..]
    } else if background_held {
        pending.moving_in_view.as_slice()
    } else {
        pending.moving.as_slice()
    };
    let animated = if background_held { &pending.animated_held } else { &pending.animated };
    let mut active = views.iter_many_mut(animated.iter().chain(moving));
    while let Some(item) = active.fetch_next() {
        // A despawn can invalidate one entry without retiring the rest of the list.
        let Ok((mut view, mut transform, visibility)) = item else { continue };
        let in_view = !view.look.culled && *visibility != Visibility::Hidden;
        let view = &mut *view;
        let stream = in_view && view.streams_motion();
        if stream && let Some(frame) = clock.frame.as_ref() {
            view.accept_preview(frame);
        }
        let root_alpha = if stream { motion } else { alpha };
        let root_mat = if held || (background_held && !stream) {
            // The sampled endpoints and this root's interpolation fraction
            // are unchanged. Turret pitch can still advance on frame time.
            transform.to_matrix()
        } else {
            let pose = view.root_pose(root_alpha);
            apply_root_pose(view, &mut transform, pose, dots.as_deref_mut())
        };
        if in_view && !held
            && let Some(ch) = view.look.character.as_mut()
            && ch.walk_sample.is_some()
            && let Some(meshes) = meshes.as_deref_mut()
        {
            let mut d = if register { dots.as_deref_mut() } else { None };
            let progress = if stream && clock.motion_fraction().is_some() {
                walk_progress(clock.motion.displayed_tick(), view.tick)
            } else {
                clock.motion.tick.saturating_sub(view.tick) as f32 + root_alpha
            };
            if let Some(frame) = sample_walk(ch, progress, meshes, d.as_deref_mut()) {
                draw_actor_frame(&frame, &view.look.own_mesh, &mut view.part_states, &view.parts, view.dots_active, d, &mut parts_q);
            }
        }
        if in_view && (view.look.running.is_some() || !view.look.turrets.is_empty()) {
            sample_vehicle(view, root_mat, alpha, clock.delta_seconds, None, false, dots.as_deref_mut(), &mut parts_q);
        }
        if !background_held && let Some(t) = &view.look.trailer {
            let alive = t.visible;
            sample_trailer(view, alpha, visibility, alive, dots.as_deref_mut(), &mut parts_q, &mut trailers);
        }
    }
}

impl ActorView {
    fn accept_preview(&mut self, frame: &MotionFrame) {
        if frame.tick <= self.look.preview_tick.unwrap_or(self.tick) {
            return;
        }
        // Carry the last displayed pose once per new endpoint. A missing
        // actor stays where it was last visible until authoritative fog.
        self.prev = self.pose;
        self.cur = frame.actors.get(&self.id).copied().unwrap_or(self.pose);
        self.look.preview_tick = Some(frame.tick);
        self.look.ground_source = None;
    }

    #[inline]
    fn root_pose(&self, alpha: f32) -> Placement {
        let mut pose = self.prev.between(self.cur, alpha);
        pose.origin -= Vec3::Z * self.look.sink;
        pose
    }

    /// A camera pan may move an actor between the two interpolation clocks.
    /// Test the actor's padded sphere, then start the new clock at
    /// the last displayed pose, before writing any transforms or GPU slots.
    fn full_update_pose(
        &mut self,
        alpha: f32,
        motion: Option<f32>,
        visible: bool,
        frustum: Option<&Frustum>,
    ) -> (Placement, bool) {
        let was_culled = self.look.culled;
        let streaming = visible && self.streams_motion();
        let mut pose = self.root_pose(if streaming { motion.unwrap_or(alpha) } else { alpha });
        let radius = self.look.presentation_radius(motion.is_some());
        self.look.culled = !visible || frustum.is_some_and(|f| {
            !f.intersects_sphere(&Sphere { center: to_render(pose.origin).into(), radius }, true)
        });
        let now_streaming = self.streams_motion();
        if let Some(motion) = motion && now_streaming != streaming {
            self.prev = self.pose;
            pose = self.root_pose(if now_streaming { motion } else { alpha });
        }
        (pose, was_culled && !self.look.culled)
    }
}

fn apply_root_pose(view: &mut ActorView, transform: &mut Mut<'_, Transform>, pose: Placement, dots: Option<&mut DotsSceneBridge>) -> Mat4 {
    let changed = update_root_transform(view, transform, pose);
    publish_root_pose(view, transform, changed, dots)
}

fn update_root_transform(view: &mut ActorView, transform: &mut Mut<'_, Transform>, pose: Placement) -> bool {
    let mut root_changed = false;
    if view.pose != pose {
        // Matrix orientation is independent of position. Keep the same
        // basis on straight, level movement and vertical construction.
        let next_tf = if pose.facing == view.pose.facing && pose.up == view.pose.up && pose.rise == view.pose.rise {
            view.model_matrix.w_axis = pose.origin.extend(1.0);
            Transform { translation: to_render(pose.origin), ..**transform }
        } else {
            view.model_matrix = pose.matrix();
            view::render_transform(view.model_matrix)
        };
        view.pose = pose;
        if **transform != next_tf {
            **transform = next_tf;
            root_changed = true;
        }
    }
    root_changed
}

fn publish_root_pose(view: &ActorView, transform: &Transform, root_changed: bool, dots: Option<&mut DotsSceneBridge>) -> Mat4 {
    let root_mat = transform.to_matrix();
    if root_changed && view.dots_active && let Some(d) = dots {
        for p in &view.part_states {
            if let Some(slot) = p.slot {
                d.set_transform(slot, root_mat * p.local_tf.to_matrix());
            }
        }
        for sp in &view.shadow_states {
            if let Some(slot) = sp.slot {
                d.set_transform(slot, root_mat * sp.local_tf.to_matrix());
            }
        }
        if let Some(f) = &view.look.falling {
            for p in &f.part_states {
                if let Some(slot) = p.slot {
                    d.set_transform(slot, root_mat * p.local_tf.to_matrix());
                }
            }
        }
    }
    root_mat
}

#[allow(clippy::too_many_arguments)]
fn sample_vehicle(
    view: &mut ActorView,
    root_mat: Mat4,
    alpha: f32,
    frame_dt: f32,
    sim: Option<(&World, &aa_play::Actor)>,
    log_now: bool,
    mut dots: Option<&mut DotsSceneBridge>,
    parts_q: &mut Query<(&mut Mesh3d, &mut Transform, &mut Visibility), Without<ActorView>>,
) {
    let model = view.model_matrix;
    // Tires and treads (453600 / 73D1E0): update only when visible on screen.
    if let Some(r) = view.look.running.as_mut() {
        let changes = r.update(model);
        if log_now && let Some((_, actor)) = sim && actor.activity == Activity::Moving {
            info!("view: actor {} moving: {}", actor.id, r.state());
        }
        for (i, tf) in changes.transforms {
            if let Some(ps) = view.part_states.get_mut(i)
                && ps.local_tf != tf
            {
                ps.local_tf = tf;
                if view.dots_active
                    && let Some(slot) = ps.slot
                    && let Some(d) = dots.as_deref_mut()
                {
                    d.set_transform(slot, root_mat * tf.to_matrix());
                }
            }
            if !view.dots_active
                && let Some(&part) = view.parts.get(i)
                && let Ok((_, mut t, _)) = parts_q.get_mut(part)
                && *t != tf
            {
                *t = tf;
            }
        }
        for (i, h) in changes.meshes {
            if let Some(ps) = view.part_states.get_mut(i)
                && ps.mesh != h
            {
                ps.mesh = h.clone();
                if view.dots_active
                    && let Some(slot) = ps.slot
                    && let Some(d) = dots.as_deref_mut()
                    && let Some(mid) = d.mesh_id(h.id())
                {
                    d.set_mesh(slot, mid);
                }
            }
            if !view.dots_active
                && let Some(&part) = view.parts.get(i)
                && let Ok((mut m, _, _)) = parts_q.get_mut(part)
                && m.0 != h
            {
                m.0 = h;
            }
        }
    }
    // Turrets turned to the sim's yaw, raised by the view's own pitch
    // (453130 / 4521D0). Skip when off-screen.
    if !view.look.turrets.is_empty() {
        for (i, t) in view.look.turrets.iter_mut().enumerate() {
            let Some(aim) = t else { continue };
            let t = &mut aim.mount;
            if let Some((world, actor)) = sim {
                aim.yaw = view::turret_turn(world, actor.id, i).unwrap_or(0.0);
                aim.target = turret_target(world, actor, i);
            } else if !t.shown.is_finite() {
                // Newly spawned or just revealed, without a sampled turn yet.
                continue;
            }
            let rel = t.sample_turn(view.tick, aim.yaw, alpha);
            if let Some(td) = aim.def.as_ref() {
                let want = aim.target.map(|pos| t.pitch_to(model, pos));
                t.step_pitch(td, want, frame_dt);
            }
            let pitch_moved = (t.pitch - t.shown_pitch).abs() > 1e-4;
            if log_now && let (Some((world, actor)), Some(pos)) = (sim, aim.target) {
                let d = pos.truncate() - actor.pos.truncate();
                let want = (d.y.atan2(d.x) - actor.facing).to_degrees().rem_euclid(360.0);
                info!("turret: actor {} {} turret {i} at {:.1} deg from the hull, target at {:?} deg, {:?}", actor.id, world.data.def(actor.def).id, rel.to_degrees().rem_euclid(360.0), want, actor.activity);
            }
            if (rel - t.shown).abs() > 1e-4 || t.shown.is_nan() || pitch_moved {
                t.shown = rel;
                t.shown_pitch = t.pitch;
                let tf = t.transform(rel, t.pitch);
                let world_tf = root_mat * tf.to_matrix();
                for &p in &t.parts {
                    if let Some(ps) = view.part_states.get_mut(p)
                        && ps.local_tf != tf
                    {
                        ps.local_tf = tf;
                        if view.dots_active
                            && let Some(slot) = ps.slot
                            && let Some(d) = dots.as_deref_mut()
                        {
                            d.set_transform(slot, world_tf);
                        }
                    }
                    if !view.dots_active
                        && let Some(&part) = view.parts.get(p)
                        && let Ok((_, mut pt, _)) = parts_q.get_mut(part)
                        && *pt != tf
                    {
                        *pt = tf;
                    }
                }
                for sp in &mut view.shadow_states {
                    if sp.path.iter().any(|n| n == &t.node) && sp.local_tf != tf {
                        sp.local_tf = tf;
                        if view.dots_active
                            && let Some(slot) = sp.slot
                            && let Some(d) = dots.as_deref_mut()
                        {
                            d.set_transform(slot, world_tf);
                        }
                    }
                }
                if !view.dots_active {
                    for (se, path) in &view.shadow_parts {
                        if path.iter().any(|n| n == &t.node)
                            && let Ok((_, mut pt, _)) = parts_q.get_mut(*se)
                            && *pt != tf
                        {
                            *pt = tf;
                        }
                    }
                }
            }
        }
    }
}

fn sample_trailer(
    view: &mut ActorView,
    alpha: f32,
    visibility: &Visibility,
    alive_vis: bool,
    mut dots: Option<&mut DotsSceneBridge>,
    parts_q: &mut Query<(&mut Mesh3d, &mut Transform, &mut Visibility), Without<ActorView>>,
    trailers: &mut Query<(&mut Transform, &mut Visibility), (Without<ActorView>, Without<Mesh3d>)>,
) {
    let model = view.model_matrix;
    let facing = view.pose.facing;
    // The towed trailer follows the truck's Hitch (45CC40).
    if let Some(t) = view.look.trailer.as_mut() {
        let h = model.transform_point3(t.truck_hitch);
        let moved = t.state.mirror(h, Vec2::from_angle(facing), alpha);
        let m = t.state.matrix();
        let next = view::render_transform(m);
        let tf_changed = t.world_tf != next;
        if tf_changed {
            t.world_tf = next;
        }
        let vis_changed = t.visible != alive_vis;
        t.visible = alive_vis;
        let t_root = t.world_tf.to_matrix();
        if view.dots_active {
            if (tf_changed || vis_changed) && let Some(d) = dots.as_deref_mut() {
                let show = view.dots_parent_visible && t.visible;
                for ps in &t.part_states {
                    if let Some(slot) = ps.slot {
                        if tf_changed {
                            d.set_transform(slot, t_root * ps.local_tf.to_matrix());
                        }
                        if vis_changed {
                            d.set_visible(slot, show && ps.local_visible);
                        }
                    }
                }
            }
        } else if let Some(te) = t.entity
            && let Ok((mut tf, mut vis)) = trailers.get_mut(te)
        {
            if *tf != next {
                *tf = next;
            }
            let want = if alive_vis && *visibility != Visibility::Hidden { Visibility::Inherited } else { Visibility::Hidden };
            if *vis != want {
                *vis = want;
            }
        }
        if !view.look.culled && moved && let Some(r) = t.running.as_mut() {
            let changes = r.update(m);
            for (i, tf) in changes.transforms {
                if let Some(ps) = t.part_states.get_mut(i)
                    && ps.local_tf != tf
                {
                    ps.local_tf = tf;
                    if view.dots_active
                        && let Some(slot) = ps.slot
                        && let Some(d) = dots.as_deref_mut()
                    {
                        d.set_transform(slot, t_root * tf.to_matrix());
                    }
                }
                if !view.dots_active
                    && let Some(&part) = t.parts.get(i)
                    && let Ok((_, mut pt, _)) = parts_q.get_mut(part)
                    && *pt != tf
                {
                    *pt = tf;
                }
            }
        }
    }
}

/// Inputs shared read-only by the existing actor roots on a full update.
/// Each root owns its clock, random sequence, equipment and tow history.
struct FullViewFrame<'a> {
    world: &'a World,
    trailers: &'a TrailerSamples,
    fired: &'a HashMap<ActorId, u32>,
    frustum: Option<&'a Frustum>,
    terrain_changes: usize,
    alpha: f32,
    motion: Option<f32>,
    now: f32,
    log: bool,
}

#[derive(Clone, Copy)]
struct PreparedView {
    tick_changed: bool,
    reentered: bool,
    root_changed: bool,
    hangar: bool,
    falling: bool,
    report_sink: bool,
    report_character: bool,
    culled_complete: bool,
}

impl PreparedView {
    /// An ordinary culled actor has no visible animation sample, no part
    /// changes and no renderer or asset work. Finish its local playback in
    /// the same worker. Changed DOTS roots still publish in query order.
    fn finish_culled(
        &self,
        look: &mut Look,
        parent_visible: bool,
        world: &World,
        actor: &aa_play::Actor,
        meta: Option<&DefRenderMeta>,
    ) -> bool {
        if !look.culled || look.trailer.is_some() || look.waiting_aspect
            || self.hangar || look.in_hangar || self.falling || look.falling.is_some()
            || self.report_sink || self.report_character || look.equipment_needs_update()
        {
            return false;
        }
        // A building can change stance even outside the frustum. Check the
        // actual selected skin and model. Cold caches and all replacements
        // stay with the renderer, including requests for a still-loading KF.
        if look.building && (self.tick_changed || look.aspect.is_some()) {
            let Some(meta) = meta else { return false };
            if (self.tick_changed || !look.static_normal) && let Some(fx) = meta.fx.as_deref() {
                let want = active_building_aspect(world, actor, fx);
                if look.needs_skin(want.skin) || (want.path.is_some() && look.needs_model(want.ids)) {
                    return false;
                }
            }
        }
        if parent_visible && let Some(ch) = look.character.as_mut() {
            finish_culled_character(ch);
        }
        true
    }
}

type ViewRoot<'w> = ((Entity, Mut<'w, ActorView>, Mut<'w, Transform>, &'w Visibility), Option<PreparedView>);

impl FullViewFrame<'_> {
    fn prepare_batch(&self, batch: &mut [ViewRoot<'_>], use_dots: bool, cached: &[Option<Arc<DefRenderMeta>>]) {
        use rayon::prelude::*;
        let chunk = batch.len().div_ceil(rayon::current_num_threads().min(8) * 2).max(96);
        batch.par_chunks_mut(chunk).for_each(|group| {
            for ((_, view, transform, visibility), prepared) in group {
                let Some(actor) = self.world.actor_on_map(view.id) else { continue };
                if !view.look.setup || view.dots_active != use_dots
                    || (view.tick != self.world.tick && view.look.team != team_of(self.world, actor))
                {
                    continue;
                }
                let meta = cached.get(actor.def as usize).and_then(Option::as_deref);
                let height = if actor.activity == Activity::Dead {
                    let Some(meta) = meta else { continue };
                    meta.size_height
                } else {
                    0.0
                };
                let was_towing = view.look.trailer.is_some();
                let parent_visible = **visibility != Visibility::Hidden;
                let mut sample = self.prepare(view, transform, actor, parent_visible, was_towing, false, height);
                sample.culled_complete = sample.finish_culled(&mut view.look, parent_visible, self.world, actor, meta);
                *prepared = Some(sample);
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare(
        &self,
        view: &mut ActorView,
        transform: &mut Mut<'_, Transform>,
        actor: &aa_play::Actor,
        parent_visible: bool,
        was_towing: bool,
        just_setup: bool,
        size_height: f32,
    ) -> PreparedView {
        let world = self.world;
        let tick_changed = view.tick != world.tick;
        if tick_changed {
            let next = view.look.next_placement(world, actor, view.cur, self.terrain_changes);
            let streamed = self.motion.is_some() && view.streams_motion() && parent_visible;
            // A preview can return as a full world at the same clock tick.
            // Rebasing again would apply the same fraction twice.
            let same_preview = view.look.preview_tick.take() == Some(world.tick) && view.cur == next;
            if !streamed || !same_preview {
                view.prev = if streamed { view.pose } else { view.cur };
            }
            view.cur = next;
            if was_towing && let Some(t) = view.look.trailer.as_mut() {
                let skipped = self.trailers.by_truck.get(&actor.id).map(Vec::as_slice).unwrap_or_default();
                let ground = |p| world.map.height_at(p);
                let registered = aa_play::movement::trailer_pose(world, actor.id);
                if view.tick + skipped.len() as u64 + 1 == world.tick {
                    for &pose in skipped {
                        pose.advance(view.prev, &mut t.state, t.truck_hitch, ground);
                        view.prev = pose.truck;
                    }
                    TowSample { truck: view.cur, registered, parked: actor.activity == Activity::Idle }
                        .advance(view.prev, &mut t.state, t.truck_hitch, ground);
                } else {
                    let h = view.cur.matrix().transform_point3(t.truck_hitch);
                    t.state.seed(h, Vec2::from_angle(view.cur.facing), registered, ground);
                    view.prev = view.cur;
                }
            }
            view.tick = world.tick;
            if let Some(r) = view.look.running.as_mut() {
                r.tick(view.cur.origin);
            }
        }
        let sink = if actor.activity == Activity::Dead {
            corpse_sink(world, actor, size_height, self.alpha)
        } else if view.look.construction_raise {
            construction_sink(world, actor, true)
        } else {
            0.0
        };
        let report_sink = self.log && sink > 0.0 && world.tick % 5 == 0 && tick_changed;
        view.look.sink = sink;
        let (pose, reentered) = view.full_update_pose(
            self.alpha, self.motion, parent_visible, self.frustum,
        );
        let root_changed = update_root_transform(view, transform, pose);
        if reentered {
            if let Some(ch) = view.look.character.as_mut() {
                ch.ready_frame = None;
            }
            if let Some(a) = view.look.aspect.as_mut() {
                a.shown = usize::MAX;
            }
            for t in view.look.turrets.iter_mut().flatten() {
                t.mount.shown = f32::NAN;
            }
        }
        let mut report_character = false;
        if parent_visible && let Some(ch) = view.look.character.as_mut() {
            let weapon = if self.fired.is_empty() { None } else { self.fired.get(&actor.id).copied() };
            let changed = advance_character(ch, actor, world, self.now, tick_changed || reentered || just_setup, weapon, &mut view.look.hidden);
            report_character = self.log && changed;
        }
        let hangar = (tick_changed || view.look.in_hangar || just_setup) && in_hangar(world, actor.id);
        let falling = (tick_changed || view.look.falling.is_some()) && aa_play::transport::is_falling(world, actor.id);
        PreparedView { tick_changed, reentered, root_changed, hangar, falling, report_sink, report_character, culled_complete: false }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn sync_actors(
    mut commands: Commands,
    clock: Option<Res<crate::session::PresentationClock>>,
    (battle, library, fx): (
        Option<Res<Battle>>,
        Option<ResMut<Library>>,
        Option<Res<crate::effects::FxData>>,
    ),
    (render_mode, mut dots): (
        Option<Res<crate::render_mode::RenderModeState>>,
        Option<ResMut<DotsSceneBridge>>,
    ),
    mut actor_map: ResMut<ActorEntityMap>,
    cameras: Query<&Frustum, With<crate::camera::NativeCamera>>,
    mut views: Query<(Entity, &mut ActorView, &mut Transform, &Visibility)>,
    mut parts_q: Query<(&mut Mesh3d, &mut Transform, &mut Visibility), Without<ActorView>>,
    mut trailers: Query<(&mut Transform, &mut Visibility), (Without<ActorView>, Without<Mesh3d>)>,
    mut mats_q: Query<&mut MeshMaterial3d<OriginalMaterial>, Without<ActorView>>,
    (mut meshes, mut materials, mut images): (
        ResMut<Assets<Mesh>>,
        ResMut<Assets<OriginalMaterial>>,
        ResMut<Assets<Image>>,
    ),
    (object_animations, time): (Option<Res<crate::session::ObjectAnimations>>, Res<Time<Virtual>>),
    mut log_timer: Local<f32>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::VIEWS);
    let log_characters = fx_stats_enabled();
    *log_timer += time.delta_secs();
    let log_now = *log_timer >= 2.0 && log_characters;
    if *log_timer >= 2.0 {
        *log_timer = 0.0;
    }
    let (Some(battle), Some(mut library)) = (battle, library) else { return };
    library.new_blends_this_frame = 0;
    let use_dots = render_mode
        .as_deref()
        .is_some_and(crate::render_mode::RenderModeState::use_dots_renderer)
        && dots.is_some();
    let should_register = render_mode
        .as_deref()
        .is_some_and(crate::render_mode::RenderModeState::should_register_dots_assets)
        && dots.is_some();
    let world = &battle.world;
    let cam_frustum = cameras.iter().next().copied();
    let terrain_changes = world.map.native_terrain.as_ref().map_or(0, |n| n.changes.len());
    let object = |id: ActorId| object_animations.as_ref().and_then(|o| o.0.get(&id)).map(|(n, t)| (n.as_str(), *t));
    let alpha = tick_fraction(&battle);
    let now = animation_time(world.time, alpha);
    let walk_now = clock.as_deref()
        .filter(|c| !battle.paused && battle.motion_fraction().is_some() && c.motion.tick == world.tick)
        .map_or(now, |c| animation_time(world.time, walk_progress(c.motion.displayed_tick(), world.tick)));
    let tables = fx.as_ref().map(|f| f.0.clone());
    let frame_dt = if battle.paused { 0.0 } else { battle.display_delta(time.delta_secs() * battle.speed) };
    // An ability used at an actor or at a ground point (a bombard) plays the
    // same fire animation. Reuse the map across frames to avoid allocations.
    let mut fired = std::mem::take(&mut library.fired_buf);
    fired.clear();
    for e in &battle.frame_events {
        match *e {
            aa_play::Event::Fired { shooter, weapon, .. } | aa_play::Event::FiredAt { shooter, weapon, .. } => {
                fired.insert(shooter, weapon);
            }
            _ => {}
        }
    }
    let frame = FullViewFrame {
        world,
        trailers: &battle.trailer_samples,
        fired: &fired,
        frustum: cam_frustum.as_ref(),
        terrain_changes,
        alpha,
        motion: battle.motion_fraction(),
        now,
        log: log_characters,
    };
    // Bevy's compute pool runs inline here. Split only large rosters on
    // Rayon using the disjoint root borrows returned by the query. Keep
    // cache misses, renderer changes, logging and all uploads in query order.
    let mut roots = views.iter_mut().map(|entry| (entry, None::<PreparedView>));
    let mut batch = Vec::new();
    if roots.len() >= 384 && rayon::current_num_threads() > 1 {
        batch.extend(roots.by_ref());
        // Read only entries for this exact FX table, following def_meta's
        // invalidation rule. The ordered pass owns cache fills and resets.
        let cached = match tables.as_deref() {
            Some(t) if library.def_meta_tables == Some(std::ptr::from_ref(t) as usize) => library.def_meta.as_slice(),
            _ => &[],
        };
        frame.prepare_batch(&mut batch, use_dots, cached);
    }
    // Ordered effects consume the same iterator, including exceptions
    // that need setup, a new team material, or a corpse height lookup.
    for ((entity, mut view, mut transform, visibility), prepared) in batch.into_iter().chain(roots) {
        if let Some(sample) = prepared && sample.culled_complete {
            if sample.root_changed && view.dots_active {
                publish_root_pose(&view, &transform, true, dots.as_deref_mut());
            }
            continue;
        }
        let Some(actor) = world.actor_on_map(view.id) else {
            actor_map.remove(view.id);
            if let Some(d) = dots.as_deref_mut() {
                free_actor_dots_slots(&mut view, d);
            }
            if let Some(te) = view.look.trailer.take().and_then(|t| t.entity) {
                commands.entity(te).despawn();
            }
            commands.entity(entity).despawn();
            continue;
        };
        let view = &mut *view;
        let parent_visible = *visibility != Visibility::Hidden;
        if use_dots && !view.dots_active && let Some(d) = dots.as_deref_mut() {
            let aabb = library.model_aabb(&view.look.model);
            switch_actor_to_dots(entity, view, transform.to_matrix(), parent_visible, aabb, &mut commands, &meshes, &materials, d);
        } else if !use_dots && view.dots_active && let Some(d) = dots.as_deref_mut() {
            switch_actor_to_bevy(entity, view, parent_visible, &mut commands, d);
        }
        let tick_changed = view.tick != world.tick;
        let was_towing = view.look.trailer.is_some();
        let just_setup = if !view.look.setup
            && let Some(tables) = tables.as_deref()
        {
            set_up(
                &mut view.look,
                actor,
                world,
                tables,
                &mut library,
                &mut commands,
                &mut meshes,
                &mut materials,
                &mut images,
                view.rig.is_some(),
                view.dots_active,
                should_register,
                parent_visible,
                if should_register { dots.as_deref_mut() } else { None },
            );
            true
        } else {
            false
        };
        if prepared.is_none() && (tick_changed || just_setup) {
            let current_team = team_of(world, actor);
            if current_team != view.look.team {
                view.look.team = current_team;
                view.look.skin = None;
                let reg_dots = if should_register { dots.as_deref_mut() } else { None };
                if view.rig.is_some() {
                    if let Some(rig) = library.rig(&view.look.model, current_team, &mut meshes, &mut materials, &mut images, reg_dots) {
                        for (i, m) in rig.materials.iter().enumerate() {
                            if let Some(ps) = view.part_states.get_mut(i) {
                                ps.material = m.clone();
                                if view.dots_active
                                    && let Some(slot) = ps.slot
                                    && let Some(d) = dots.as_deref_mut()
                                    && let Some(mat_id) = register_mat_dots(d, m, &materials)
                                {
                                    d.set_material(slot, mat_id);
                                }
                            }
                            if !view.dots_active
                                && let Some(&part) = view.parts.get(i)
                                && let Ok(mut mm) = mats_q.get_mut(part)
                            {
                                mm.0 = m.clone();
                            }
                        }
                        view.rig = Some(rig);
                    }
                } else if view.look.aspect.is_some() {
                    // Reload the active building aspect with the new kingdom's
                    // team colour in the aspect block below.
                    view.look.aspect = None;
                    view.look.static_normal = false;
                } else if let Some(list) = library.static_model(&view.look.model, current_team, &mut meshes, &mut materials, &mut images, reg_dots) {
                    for (i, (_, m)) in list.iter().enumerate() {
                        if let Some(ps) = view.part_states.get_mut(i) {
                            ps.material = m.clone();
                            if view.dots_active
                                && let Some(slot) = ps.slot
                                && let Some(d) = dots.as_deref_mut()
                                && let Some(mat_id) = register_mat_dots(d, m, &materials)
                            {
                                d.set_material(slot, mat_id);
                            }
                        }
                        if !view.dots_active
                            && let Some(&part) = view.parts.get(i)
                            && let Ok(mut mm) = mats_q.get_mut(part)
                        {
                            mm.0 = m.clone();
                        }
                    }
                }
                if let Some(t) = view.look.trailer.as_mut() {
                    let t_reg_dots = if should_register { dots.as_deref_mut() } else { None };
                    if let Some(list) = library.static_model(&t.model_path, current_team, &mut meshes, &mut materials, &mut images, t_reg_dots) {
                        for (i, (_, m)) in list.iter().enumerate() {
                            if let Some(ps) = t.part_states.get_mut(i) {
                                ps.material = m.clone();
                                if view.dots_active
                                    && let Some(slot) = ps.slot
                                    && let Some(d) = dots.as_deref_mut()
                                    && let Some(mat_id) = register_mat_dots(d, m, &materials)
                                {
                                    d.set_material(slot, mat_id);
                                }
                            }
                            if !view.dots_active
                                && let Some(&part) = t.parts.get(i)
                                && let Ok(mut mm) = mats_q.get_mut(part)
                            {
                                mm.0 = m.clone();
                            }
                        }
                    }
                }
            }
        }
        let PreparedView { tick_changed, reentered, root_changed, hangar, falling, report_sink, report_character: changed, .. } = prepared.unwrap_or_else(|| {
            let height = if actor.activity == Activity::Dead {
                tables.as_deref().map_or(0.0, |t| library.def_meta(world, t, actor.def).size_height)
            } else {
                0.0
            };
            frame.prepare(view, &mut transform, actor, parent_visible, was_towing, just_setup, height)
        });
        if report_sink {
            let sink = view.look.sink;
            info!("corpse: actor {} {} sunk {sink:.2} m at {:.2}", actor.id, world.data.def(actor.def).id, world.time);
        }
        if changed && let Some(ch) = &view.look.character {
            report_character(ch, actor, world);
        }
        let root_mat = publish_root_pose(view, &transform, root_changed, dots.as_deref_mut());
        let hidden = !parent_visible;
        let in_view = !view.look.culled;
        if !hidden {
            let mut draw = |frame: &[Handle<Mesh>], d: Option<&mut DotsSceneBridge>| {
                draw_actor_frame(frame, &view.look.own_mesh, &mut view.part_states, &view.parts, view.dots_active, d, &mut parts_q);
            };
            let drawn = view.look.character.as_mut().is_some_and(|ch| {
                animate_character(
                    ch,
                    actor,
                    world,
                    now,
                    walk_now,
                    in_view,
                    log_characters,
                    view.rig.is_some(),
                    &view.look.model,
                    &mut library,
                    &mut meshes,
                    if should_register { dots.as_deref_mut() } else { None },
                    &mut draw,
                )
            });
            if in_view
                && !drawn
                && let Some(rig) = &view.rig
                && let Some((clip, t, mode)) = rig.clip_for(actor.id, animation_activity(actor), actor.activity_since, now, death_clip(world, actor), object(actor.id))
                && let Some(frame) = rig.frame(clip, t, mode, &mut meshes, if should_register { dots.as_deref_mut() } else { None })
            {
                draw(&frame, if should_register { dots.as_deref_mut() } else { None });
            }
        }
        // Buildings: the aspect for what they do, from its own model.
        if view.look.building
            && (tick_changed || view.look.waiting_aspect || view.look.aspect.is_some() || just_setup || reentered)
            && let Some(tables) = tables.as_deref()
        {
            let meta = library.def_meta(world, tables, actor.def).clone();
            if let Some(fx) = meta.fx.as_deref() {
                if tick_changed || view.look.waiting_aspect || just_setup || !view.look.static_normal {
                    let BuildingAspect { ids: want, path, skin } = active_building_aspect(world, actor, fx);
                    if view.look.needs_skin(skin) {
                        let normal_skin = meta.normal_skin.as_deref();
                        let team = view.look.team;
                        let list = match (skin, normal_skin, view.look.aspect.as_ref()) {
                            (Some(s), Some(n), Some(a)) => Some(library.skinned_anim(&a.model, team, n, s, &mut materials, &mut images)),
                            (Some(s), Some(n), None) => library.skinned(&view.look.model, team, n, s, &mut materials, &mut images),
                            (_, _, Some(a)) => Some(Arc::new(a.model.parts.iter().map(|p| p.material.clone()).collect())),
                            (_, _, None) => library.models.get(&(view.look.model.to_ascii_lowercase(), team)).cloned().flatten().map(|p| Arc::new(p.iter().map(|(_, m)| m.clone()).collect())),
                        };
                        if let Some(list) = list {
                            for (i, m) in list.iter().enumerate() {
                                if let Some(ps) = view.part_states.get_mut(i) {
                                    ps.material = m.clone();
                                    if view.dots_active
                                        && let Some(slot) = ps.slot
                                        && let Some(d) = dots.as_deref_mut()
                                        && let Some(mat_id) = register_mat_dots(d, m, &materials)
                                    {
                                        d.set_material(slot, mat_id);
                                    }
                                }
                                if !view.dots_active
                                    && let Some(&part) = view.parts.get(i)
                                    && let Ok(mut mm) = mats_q.get_mut(part)
                                {
                                    mm.0 = m.clone();
                                }
                            }
                            view.look.skin = skin.map(str::to_owned);
                        }
                    }
                    // Hide the original parts only while a replacement decodes.
                    // Cancelling packing or a failed decode must bring them back.
                    let requested = path.filter(|_| view.look.needs_model(want));
                    let loaded = requested.and_then(|p| library.animated.get(p, view.look.team, &mut meshes, &mut materials, &mut images));
                    let waiting = want != "aspect_normal" && requested.is_some() && loaded.is_none();
                    if waiting || view.look.waiting_aspect {
                        view.look.waiting_aspect = waiting;
                        let part_count = view.parts.len().max(view.part_states.len());
                        for i in 0..part_count {
                            let vis = view.look.initial_visibility(i);
                            let local_vis = vis != Visibility::Hidden;
                            if let Some(ps) = view.part_states.get_mut(i) {
                                ps.local_visible = local_vis;
                                if view.dots_active
                                    && let Some(slot) = ps.slot
                                    && let Some(d) = dots.as_deref_mut()
                                {
                                    d.set_visible(slot, view.dots_parent_visible && local_vis);
                                }
                            }
                            if !view.dots_active
                                && let Some(&p) = view.parts.get(i)
                                && let Ok((_, _, mut v)) = parts_q.get_mut(p)
                                && *v != vis
                            {
                                *v = vis;
                            }
                        }
                        let shadow_vis = if waiting || view.look.in_hangar || view.look.aspect.as_ref().is_some_and(|a| a.ids != "aspect_normal") {
                            Visibility::Hidden
                        } else {
                            Visibility::Inherited
                        };
                        let shadow_local = shadow_vis != Visibility::Hidden;
                        for sp in &mut view.shadow_states {
                            sp.local_visible = shadow_local;
                            if view.dots_active
                                && let Some(slot) = sp.slot
                                && let Some(d) = dots.as_deref_mut()
                            {
                                d.set_visible(slot, view.dots_parent_visible && shadow_local);
                            }
                        }
                        if !view.dots_active {
                            for &(se, _) in &view.shadow_parts {
                                if let Ok((_, _, mut v)) = parts_q.get_mut(se) && *v != shadow_vis {
                                    *v = shadow_vis;
                                }
                            }
                        }
                    }
                    if want == "aspect_normal" && view.look.aspect.is_none() && matches!(&loaded, Some(Some(m)) if m.frames <= 1) {
                        view.look.static_normal = true;
                    } else if let (Some(path), Some(Some(m))) = (requested, loaded) {
                        for p in view.parts.drain(..) {
                            commands.entity(p).despawn();
                        }
                        if let Some(d) = dots.as_deref_mut() {
                            for p in &mut view.part_states {
                                if let Some(s) = p.slot.take() {
                                    d.free_slot(s);
                                }
                            }
                        }
                        view.part_states.clear();
                        if log_characters {
                            info!("aspect: actor {} {} {:?} -> {want} ({path}) {} frames, start {:.2} now {:.2}, at {:?}", actor.id, world.data.def(actor.def).id, actor.activity, m.frames, actor.activity_since, world.time, actor.pos);
                        }
                        // Children only enter the query next frame. Spawn directly
                        // on the current pose, including a completed one-shot.
                        let play = AspectPlay::new(want, m, actor.activity_since, now);
                        let use_shadow_helpers = want == "aspect_normal" && (!view.shadow_parts.is_empty() || !view.shadow_states.is_empty());
                        let base_flags = if use_shadow_helpers { dots_flags::ACTOR_NO_SHADOW_CASTER } else { dots_flags::ACTOR_DEFAULT };
                        for part in &play.model.parts {
                            if let Some(mesh) = part.frame(play.shown, &mut meshes) {
                                if should_register {
                                    let mut reg_dots = dots.as_deref_mut();
                                    register_mesh_dots(&mut reg_dots, &mesh, &meshes);
                                    let mut ps = PartState {
                                        mesh: mesh.clone(),
                                        material: part.material.clone(),
                                        local_tf: Transform::IDENTITY,
                                        local_visible: true,
                                        base_flags,
                                        slot: None,
                                    };
                                    if view.dots_active && let Some(d) = dots.as_deref_mut() {
                                        alloc_part_slot(d, &mut ps, root_mat, view.dots_parent_visible, view.last_tint, &meshes, &materials);
                                    }
                                    view.part_states.push(ps);
                                }
                                if !view.dots_active {
                                    let mut e = commands.spawn((Mesh3d(mesh), MeshMaterial3d(part.material.clone()), ChildOf(entity)));
                                    if use_shadow_helpers {
                                        e.insert(bevy::light::NotShadowCaster);
                                    }
                                    view.parts.push(e.id());
                                }
                            }
                        }
                        let shadow_vis = if use_shadow_helpers && !view.look.in_hangar { Visibility::Inherited } else { Visibility::Hidden };
                        let shadow_local = shadow_vis != Visibility::Hidden;
                        for sp in &mut view.shadow_states {
                            sp.local_visible = shadow_local;
                            if view.dots_active
                                && let Some(slot) = sp.slot
                                && let Some(d) = dots.as_deref_mut()
                            {
                                d.set_visible(slot, view.dots_parent_visible && shadow_local);
                            }
                        }
                        if !view.dots_active {
                            for &(se, _) in &view.shadow_parts {
                                if let Ok((_, _, mut v)) = parts_q.get_mut(se) && *v != shadow_vis {
                                    *v = shadow_vis;
                                }
                            }
                        }
                        view.look.aspect = Some(play);
                        view.look.running = None;
                        view.look.equipment.clear();
                        // The new parts wear their own textures.
                        view.look.skin = None;
                    }
                }
                if in_view && let Some(a) = view.look.aspect.as_mut() {
                    let f = crate::effects::anim::frame_at(a.model.frames, a.looping, now - a.start);
                    if f != a.shown {
                        a.shown = f;
                        for (i, part) in a.model.parts.iter().enumerate() {
                            if let Some(h) = part.frame(f, &mut meshes) {
                                if should_register {
                                    let mut reg_dots = dots.as_deref_mut();
                                    let mid = register_mesh_dots(&mut reg_dots, &h, &meshes);
                                    if let Some(ps) = view.part_states.get_mut(i)
                                        && ps.mesh != h
                                    {
                                        ps.mesh = h.clone();
                                        if view.dots_active
                                            && let Some(slot) = ps.slot
                                            && let Some(mid) = mid
                                            && let Some(d) = dots.as_deref_mut()
                                        {
                                            d.set_mesh(slot, mid);
                                        }
                                    }
                                }
                                if !view.dots_active
                                    && let Some(&pe) = view.parts.get(i)
                                    && let Ok((mut m, _, _)) = parts_q.get_mut(pe)
                                    && m.0 != h
                                {
                                    m.0 = h;
                                }
                            }
                        }
                    }
                }
            }
        }
        if in_view && (view.look.running.is_some() || !view.look.turrets.is_empty()) {
            sample_vehicle(view, root_mat, alpha, frame_dt, Some((world, actor)), log_now, dots.as_deref_mut(), &mut parts_q);
        }
        // An aircraft in its hangar: every part hidden (the fog system owns
        // the root's visibility); released, the parts come back and the
        // equipment state below is applied again.
        if tick_changed || view.look.in_hangar || just_setup {
            if hangar || view.look.in_hangar {
                let want = if hangar { Visibility::Hidden } else { Visibility::Inherited };
                let local_vis = !hangar;
                for ps in &mut view.part_states {
                    ps.local_visible = local_vis;
                    if view.dots_active
                        && let Some(slot) = ps.slot
                        && let Some(d) = dots.as_deref_mut()
                    {
                        d.set_visible(slot, view.dots_parent_visible && local_vis);
                    }
                }
                if !view.dots_active {
                    for p in &view.parts {
                        if let Ok((_, _, mut v)) = parts_q.get_mut(*p) && *v != want {
                            *v = want;
                        }
                    }
                }
                if !hangar {
                    view.look.applied = None;
                }
                view.look.in_hangar = hangar;
            }
        }
        // A paratrooper's fall: the stance's AspectFalling is a model of its own, soldier
        // and parachute, with `disable_animations` (template_aspect_aa.tgi); the
        // WhenLeave parachute_close plays where it ends.
        if tick_changed || view.look.falling.is_some() {
            if falling && view.look.falling.is_none()
                && let Some(tables) = tables.as_deref()
                && let Some(path) = library.def_meta(world, tables, actor.def).falling_model.clone()
                && let Some(Some(m)) = library.animated.get(&path, view.look.team, &mut meshes, &mut materials, &mut images)
            {
                let mut parts = Vec::new();
                let mut part_states = Vec::new();
                for part in &m.parts {
                    if let Some(first) = part.frame(0, &mut meshes) {
                        if should_register {
                            let mut reg_dots = dots.as_deref_mut();
                            register_mesh_dots(&mut reg_dots, &first, &meshes);
                            let mut ps = PartState {
                                mesh: first.clone(),
                                material: part.material.clone(),
                                local_tf: Transform::IDENTITY,
                                local_visible: true,
                                base_flags: dots_flags::ACTOR_DEFAULT,
                                slot: None,
                            };
                            if view.dots_active && let Some(d) = dots.as_deref_mut() {
                                alloc_part_slot(d, &mut ps, root_mat, view.dots_parent_visible, view.last_tint, &meshes, &materials);
                            }
                            part_states.push(ps);
                        }
                        if !view.dots_active {
                            parts.push(commands.spawn((Mesh3d(first), MeshMaterial3d(part.material.clone()), ChildOf(entity))).id());
                        }
                    }
                }
                view.look.falling = Some(FallingView { model: m, parts, part_states, start: world.time, shown: 0 });
                for ps in &mut view.part_states {
                    ps.local_visible = false;
                    if view.dots_active
                        && let Some(slot) = ps.slot
                        && let Some(d) = dots.as_deref_mut()
                    {
                        d.set_visible(slot, false);
                    }
                }
                if !view.dots_active {
                    for p in &view.parts {
                        if let Ok((_, _, mut v)) = parts_q.get_mut(*p) {
                            *v = Visibility::Hidden;
                        }
                    }
                }
            }
            if let Some(f) = view.look.falling.as_mut() {
                if falling {
                    if in_view {
                        let shown = crate::effects::anim::frame_at(f.model.frames, f.model.looping, now - f.start);
                        if shown != f.shown {
                            f.shown = shown;
                            for (i, part) in f.model.parts.iter().enumerate() {
                                if let Some(h) = part.frame(shown, &mut meshes) {
                                    if should_register {
                                        let mut reg_dots = dots.as_deref_mut();
                                        let mid = register_mesh_dots(&mut reg_dots, &h, &meshes);
                                        if let Some(ps) = f.part_states.get_mut(i)
                                            && ps.mesh != h
                                        {
                                            ps.mesh = h.clone();
                                            if view.dots_active
                                                && let Some(slot) = ps.slot
                                                && let Some(mid) = mid
                                                && let Some(d) = dots.as_deref_mut()
                                            {
                                                d.set_mesh(slot, mid);
                                            }
                                        }
                                    }
                                    if !view.dots_active
                                        && let Some(&pe) = f.parts.get(i)
                                        && let Ok((mut m, _, _)) = parts_q.get_mut(pe)
                                        && m.0 != h
                                    {
                                        m.0 = h;
                                    }
                                }
                            }
                        }
                    }
                } else {
                    if let Some(d) = dots.as_deref_mut() {
                        for ps in &mut f.part_states {
                            if let Some(s) = ps.slot.take() {
                                d.free_slot(s);
                            }
                        }
                    }
                    for p in f.parts.drain(..) {
                        commands.entity(p).despawn();
                    }
                    view.look.falling = None;
                    for ps in &mut view.part_states {
                        ps.local_visible = true;
                        if view.dots_active
                            && let Some(slot) = ps.slot
                            && let Some(d) = dots.as_deref_mut()
                        {
                            d.set_visible(slot, view.dots_parent_visible);
                        }
                    }
                    if !view.dots_active {
                        for p in &view.parts {
                            if let Ok((_, _, mut v)) = parts_q.get_mut(*p) {
                                *v = Visibility::Inherited;
                            }
                        }
                    }
                    // (the equipment's parts are hidden again below)
                    view.look.applied = None;
                }
            }
        }
        // Equipment shown / hidden (FXC_Equipment).
        if view.look.equipment_needs_update() {
            for (i, eq) in view.look.equipment.iter().enumerate() {
                let Some(eq) = eq else { continue };
                let local_vis = !view.look.hidden.contains(eq);
                if let Some(ps) = view.part_states.get_mut(i)
                    && ps.local_visible != local_vis
                {
                    ps.local_visible = local_vis;
                    if view.dots_active
                        && let Some(slot) = ps.slot
                        && let Some(d) = dots.as_deref_mut()
                    {
                        d.set_visible(slot, view.dots_parent_visible && local_vis);
                    }
                }
                if !view.dots_active
                    && let Some(&part) = view.parts.get(i)
                    && let Ok((_, _, mut v)) = parts_q.get_mut(part)
                {
                    let want = if local_vis { Visibility::Inherited } else { Visibility::Hidden };
                    if *v != want {
                        *v = want;
                    }
                }
            }
            view.look.applied = Some(view.look.hidden.clone());
        }
        if view.look.trailer.is_some() {
            let alive = trailer_should_show(actor, view.look.in_hangar);
            sample_trailer(view, alpha, visibility, alive, dots.as_deref_mut(), &mut parts_q, &mut trailers);
        }
    }
    // Spawn views for new actors.
    let spawn_started = std::time::Instant::now();
    let mut new_count = 0;
    while let Some(actor) = world.actors.get(library.next_actor) {
        // Loading a model is slow the first time: past a frame budget the
        // rest wait for the next frames (a battle's first actors appear
        // behind the loading screen).
        if new_count > 0 && spawn_started.elapsed().as_secs_f32() > 0.008 {
            break;
        }
        library.next_actor += 1;
        if !actor.on_map() {
            continue;
        }
        new_count += 1;
        let def = world.data.def(actor.def);
        if def.invisible {
            continue;
        }
        let Some(model) = def.model.clone() else {
            continue;
        };
        let team = team_of(world, actor);
        let placement = Placement::of(world, actor);
        let rig = library.rig(&model, team, &mut meshes, &mut materials, &mut images, if should_register { dots.as_deref_mut() } else { None });
        let list = if rig.is_none() {
            library.static_model(&model, team, &mut meshes, &mut materials, &mut images, if should_register { dots.as_deref_mut() } else { None })
        } else {
            None
        };
        let extras = match &rig {
            Some(r) => r.extras.clone(),
            None => library.extras_of(&model),
        };
        let parent_visible = crate::ui::fog::drawn(&battle, actor.id);
        let mut look = Look { model: model.clone(), team, extras, in_hangar: in_hangar(world, actor.id), terrain_changes, ..Default::default() };
        if let Some(tables) = tables.as_deref() {
            set_up(
                &mut look,
                actor,
                world,
                tables,
                &mut library,
                &mut commands,
                &mut meshes,
                &mut materials,
                &mut images,
                rig.is_some(),
                use_dots,
                should_register,
                parent_visible,
                if should_register { dots.as_deref_mut() } else { None },
            );
        }
        let sink = if actor.activity == Activity::Dead {
            let h = tables.as_deref().map_or(0.0, |t| library.def_meta(world, t, actor.def).size_height);
            corpse_sink(world, actor, h, alpha)
        } else {
            construction_sink(world, actor, look.construction_raise)
        };
        look.sink = sink;
        let drawn = Placement { origin: placement.origin - Vec3::Z * sink, ..placement };
        let model_matrix = drawn.matrix();
        let transform = view::render_transform(model_matrix);
        let root_mat = transform.to_matrix();
        let spawn_cull_radius = look.presentation_radius(frame.motion.is_some());
        let spawn_in_view = cam_frustum.as_ref().is_none_or(|f| {
            f.intersects_sphere(&Sphere { center: transform.translation.into(), radius: spawn_cull_radius }, true)
        });
        look.culled = !spawn_in_view;
        // Consume the creation tick's events now. A ready KF can provide
        // the very first pose, including equipment changes at time zero.
        let mut pose = Vec::new();
        if let Some(ch) = look.character.as_mut() {
            let fw = if fired.is_empty() { None } else { fired.get(&actor.id).copied() };
            if advance_character(ch, actor, world, now, true, fw, &mut look.hidden) && log_characters {
                report_character(ch, actor, world);
            }
            animate_character(
                ch,
                actor,
                world,
                now,
                walk_now,
                spawn_in_view,
                log_characters,
                rig.is_some(),
                &model,
                &mut library,
                &mut meshes,
                if should_register { dots.as_deref_mut() } else { None },
                |frame, _| pose.extend_from_slice(frame),
            );
        }
        let mut parts = Vec::new();
        let mut shadow_parts = Vec::new();
        let mut part_states = Vec::new();
        let mut shadow_states = Vec::new();
        let parent_vis_comp = if parent_visible { Visibility::default() } else { Visibility::Hidden };
        let parent = commands.spawn((transform, parent_vis_comp)).id();
        actor_map.set(actor.id, parent);
        let moving_nodes: Vec<String> = tables
            .as_deref()
            .and_then(|t| library.def_meta(world, t, actor.def).fx.as_deref())
            .map(|fx| {
                fx.turrets
                    .iter()
                    .map(|ids| tables.as_deref().and_then(|t| t.bones.get(ids)).unwrap_or(ids).to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default();
        let shadow_helpers = (rig.is_none() && def.class == Some(DefClass::Building))
            .then(|| library.shadow_model(&model, &moving_nodes, &mut meshes, if should_register { dots.as_deref_mut() } else { None }))
            .flatten();
        let use_shadow_helpers = shadow_helpers.as_ref().is_some_and(|s| !s.is_empty());
        let base_flags = if use_shadow_helpers { dots_flags::ACTOR_NO_SHADOW_CASTER } else { dots_flags::ACTOR_DEFAULT };
        let mut part_idx = 0usize;
        let mut add = |mesh: &Handle<Mesh>, material: &Handle<OriginalMaterial>, dots_arg: &mut Option<&mut DotsSceneBridge>, meshes_arg: &Assets<Mesh>| {
            let vis = look.initial_visibility(part_idx);
            part_idx += 1;
            let local_visible = vis != Visibility::Hidden;
            if should_register {
                let mut ps = PartState {
                    mesh: mesh.clone(),
                    material: material.clone(),
                    local_tf: Transform::IDENTITY,
                    local_visible,
                    base_flags,
                    slot: None,
                };
                if use_dots && let Some(d) = dots_arg.as_deref_mut() {
                    alloc_part_slot(d, &mut ps, root_mat, parent_visible, None, meshes_arg, &materials);
                }
                part_states.push(ps);
            }
            if !use_dots {
                let mut e = commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()), vis, ChildOf(parent)));
                if use_shadow_helpers {
                    e.insert(bevy::light::NotShadowCaster);
                }
                parts.push(e.id());
            }
        };
        if let Some(rig) = &rig {
            let fallback = pose.is_empty().then(|| {
                let (clip, t, mode) = rig.clip_for(actor.id, animation_activity(actor), actor.activity_since, now, death_clip(world, actor), object(actor.id))
                    .unwrap_or((0, 0.0, PlaybackMode::Clamp));
                rig.frame(clip, t, mode, &mut meshes, if should_register { dots.as_deref_mut() } else { None })
            }).flatten();
            let mut dots_arg = if should_register { dots.as_deref_mut() } else { None };
            for (mesh, material) in fallback.as_deref().unwrap_or(&pose).iter().zip(&rig.materials) {
                add(mesh, material, &mut dots_arg, &meshes);
            }
        } else if let Some(list) = list {
            let mut dots_arg = if should_register { dots.as_deref_mut() } else { None };
            for (i, (mesh, material)) in list.iter().enumerate() {
                add(pose.get(i).unwrap_or(mesh), material, &mut dots_arg, &meshes);
            }
        }
        if let Some(helpers) = shadow_helpers {
            let shadow_vis = if look.in_hangar || look.waiting_aspect { Visibility::Hidden } else { Visibility::Inherited };
            let shadow_local = shadow_vis != Visibility::Hidden;
            for (mesh, path) in helpers.iter() {
                if should_register {
                    let mut sp = ShadowPartState {
                        mesh: mesh.clone(),
                        path: path.clone(),
                        local_tf: Transform::IDENTITY,
                        local_visible: shadow_local,
                        slot: None,
                    };
                    if use_dots && let Some(d) = dots.as_deref_mut() {
                        alloc_shadow_slot(d, &mut sp, root_mat, parent_visible, &meshes);
                    }
                    shadow_states.push(sp);
                }
                if !use_dots {
                    let se = commands
                        .spawn((
                            Mesh3d(mesh.clone()),
                            MeshMaterial3d(crate::look::SHADOW_ONLY_MATERIAL.clone()),
                            bevy::light::NotShadowReceiver,
                            shadow_vis,
                            ChildOf(parent),
                        ))
                        .id();
                    shadow_parts.push((se, path.clone()));
                }
            }
        }
        let pick_proxy = if use_dots {
            let aabb = library.model_aabb(&model);
            Some(commands.spawn((aabb, Transform::IDENTITY, ChildOf(parent))).id())
        } else {
            None
        };
        commands.entity(parent).insert(ActorView {
            id: actor.id,
            rig,
            parts,
            shadow_parts,
            dots_active: use_dots,
            dots_parent_visible: parent_visible,
            last_tint: None,
            pick_proxy,
            part_states,
            shadow_states,
            prev: placement,
            cur: placement,
            pose: drawn,
            model_matrix,
            tick: world.tick,
            look,
        });
    }
    library.fired_buf = fired;
    let spawn_ms = spawn_started.elapsed().as_secs_f32() * 1000.0;
    if spawn_ms > 20.0 && fx_frames_enabled() {
        info!("battle_view: {new_count} new actor views in {spawn_ms:.0} ms");
    }
    for f in library.failures.drain(..) {
        warn!("{f}");
    }
    for f in library.animated.failures.drain(..) {
        warn!("{f}");
    }
}

/// The Unpack placement ghost (SharedUIStates placement 0x6895B0; ghost
/// list 0x693AE0 / 0x693D10): the building's model in its kingdom's colour,
/// drawn through AVar VFXGhosting `ghost_vfx` (VFXAlphaModifier alpha 0.5),
/// and while the spot is illegal also AVar VFXIllegalPlacement
/// `illegal_placement_vfx` (VFXTintModifier colour 1,0,0, instantaneous,
/// 0x693A10 / 0x693A80). A preview: no shadow, no fog, no ActorView (not
/// picked).
#[derive(Default)]
pub struct GhostView {
    key: Option<(aa_play::DefId, [u8; 3])>,
    entity: Option<Entity>,
    parts: Vec<Entity>,
    /// Per part: the ghost material and the tinted one.
    plain: Vec<Handle<OriginalMaterial>>,
    tinted: Vec<Handle<OriginalMaterial>>,
    shown_tint: bool,
    shown: Option<(Vec3, f32)>,
}

#[allow(clippy::too_many_arguments)]
pub fn draw_ghost(
    mut commands: Commands,
    ghost: Option<Res<crate::ui::placement::Ghost>>,
    (battle, library): (Option<Res<Battle>>, Option<ResMut<Library>>),
    (render_mode, mut dots): (
        Option<Res<crate::render_mode::RenderModeState>>,
        Option<ResMut<DotsSceneBridge>>,
    ),
    (mut meshes, mut materials, mut images): (
        ResMut<Assets<Mesh>>,
        ResMut<Assets<OriginalMaterial>>,
        ResMut<Assets<Image>>,
    ),
    mut state: Local<GhostView>,
    mut roots: Query<(&mut Transform, &mut Visibility), Without<ActorView>>,
    mut mats: Query<&mut MeshMaterial3d<OriginalMaterial>, Without<ActorView>>,
) {
    let (Some(battle), Some(mut library)) = (battle, library) else { return };
    if battle.is_added() {
        // A new battle: the last one's ghost went with its world.
        *state = GhostView::default();
    }
    let want = ghost.as_ref().and_then(|g| g.model.clone());
    let Some(g) = want else {
        if let Some(e) = state.entity
            && let Ok((_, mut v)) = roots.get_mut(e)
            && *v != Visibility::Hidden
        {
            *v = Visibility::Hidden;
        }
        return;
    };
    let world = &battle.world;
    let team = world.kingdoms.get(g.kingdom as usize).filter(|k| !k.independent).map_or(NEUTRAL_TEAM, |k| k.color);
    let key = (g.def, team);
    if state.key != Some(key) {
        if let Some(e) = state.entity.take() {
            commands.entity(e).despawn();
        }
        state.parts.clear();
        state.plain.clear();
        state.tinted.clear();
        state.shown = None;
        state.key = None;
        let Some(model) = world.data.def(g.def).model.clone() else { return };
        let should_register = render_mode
            .as_deref()
            .is_some_and(crate::render_mode::RenderModeState::should_register_dots_assets);
        let Some(parts) = library.static_model(&model, team, &mut meshes, &mut materials, &mut images, if should_register { dots.as_deref_mut() } else { None }) else { return };
        let parent = commands.spawn((Transform::default(), Visibility::Hidden)).id();
        for (mesh, material) in parts.iter() {
            let Some(base) = materials.get(material).cloned() else { continue };
            // Placement preview (0x693AE0 -> 0x6938B0 -> 0x43CD00 -> 0x444EF0):
            // the original renders the unpack/build preview solid opaque (no fog,
            // no shadow; VFXGhosting is rejected on the fresh ghost VObject whose
            // fog state +0x18 is 0), and multiplies ambient/diffuse/emissive by
            // (1, 0, 0) while illegal (`0x693A10` VFXIllegalPlacement).
            let mut plain = base;
            if g.alpha < 0.999 {
                plain.base.alpha_mode = AlphaMode::Blend;
                let a = plain.base.base_color.alpha();
                plain.base.base_color.set_alpha(a * g.alpha);
            }
            plain.extension.params.sun.w = 1.0;
            // illegal_placement_vfx: TINT colour 1,0,0 (KKC_VFXMaterialModifier
            // 0x449920 -> 0x717E40, lirp off, pct 1: factor = lerp(white,
            // colour, pct); 0x716620 multiplies every material's ambient,
            // diffuse, specular and emissive by it). A multiply, not an
            // added glow: only the red channel is left, alpha unchanged.
            const TINT: Vec4 = Vec4::new(1.0, 0.0, 0.0, 1.0);
            let mut tinted = plain.clone();
            let c = tinted.base.base_color.to_linear();
            tinted.base.base_color = Color::LinearRgba(LinearRgba::new(c.red * TINT.x, c.green * TINT.y, c.blue * TINT.z, c.alpha));
            let e = tinted.base.emissive;
            tinted.base.emissive = LinearRgba::new(e.red * TINT.x, e.green * TINT.y, e.blue * TINT.z, e.alpha);
            let p = &mut tinted.extension.params;
            p.ambient = Vec4::new(p.ambient.x * TINT.x, p.ambient.y * TINT.y, p.ambient.z * TINT.z, p.ambient.w);
            p.diffuse = Vec4::new(p.diffuse.x * TINT.x, p.diffuse.y * TINT.y, p.diffuse.z * TINT.z, p.diffuse.w);
            p.emissive = Vec4::new(p.emissive.x * TINT.x, p.emissive.y * TINT.y, p.emissive.z * TINT.z, p.emissive.w);
            let plain = materials.add(plain);
            let tinted = materials.add(tinted);
            let child = commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(plain.clone()), bevy::light::NotShadowCaster, ChildOf(parent))).id();
            state.parts.push(child);
            state.plain.push(plain);
            state.tinted.push(tinted);
        }
        state.entity = Some(parent);
        state.key = Some(key);
        state.shown_tint = false;
    }
    let Some(e) = state.entity else { return };
    if state.shown != Some((g.at, g.facing)) {
        let flat = Vec3::new(g.facing.cos(), g.facing.sin(), 0.0);
        let tf = view::render_transform(view::model_matrix(g.at, flat, Vec3::Z));
        if let Ok((mut t, mut v)) = roots.get_mut(e) {
            *t = tf;
            *v = Visibility::Inherited;
            state.shown = Some((g.at, g.facing));
        }
    } else if let Ok((_, mut v)) = roots.get_mut(e)
        && *v == Visibility::Hidden
    {
        *v = Visibility::Inherited;
    }
    if state.shown_tint != g.illegal {
        let list = if g.illegal { &state.tinted } else { &state.plain };
        // A part spawned this frame is not there yet: the tint is shown when all took it
        // (0x693A10 / 0x693A80 act on the ghost's every update).
        let mut all = true;
        for (part, m) in state.parts.iter().zip(list.iter()) {
            match mats.get_mut(*part) {
                Ok(mut mm) => mm.0 = m.clone(),
                Err(_) => all = false,
            }
        }
        if all {
            state.shown_tint = g.illegal;
        }
    }
}

#[cfg(test)]
mod blend_tests {
    use super::*;

    #[test]
    fn concurrent_clip_requests_complete_on_a_small_model_loader_pool() {
        let Some(root) = crate::effects::reconstruction_root() else {
            eprintln!("model loader test skipped: no original data");
            return;
        };
        let model = "Units/RUS/RUSInfantry/RUSInfantry.nif";
        let store = crate::preload::store(&root).unwrap();
        let fixes = crate::preload::fixes(&root).unwrap();
        let data = root.join("assets/original/Data");
        // One new regiment can request many clips of the same multi-mesh
        // model at once. A worker initializing the base must never steal
        // a dependent job and block on its own OnceLock (Berlin replay).
        assert!(store.load_model(model).unwrap().meshes.len() > 1);
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
        let bases = Bases::default();
        let (tx, rx) = std::sync::mpsc::channel();
        for _ in 0..32 {
            let (tx, bases, store, fixes, data) = (tx.clone(), bases.clone(), store.clone(), fixes.clone(), data.clone());
            pool.spawn(move || {
                let loaded = base_of(&bases, &store, &fixes, &data, model, true);
                let _ = tx.send(loaded);
            });
        }
        drop(tx);
        let mut first = None;
        for _ in 0..32 {
            let loaded = rx.recv_timeout(std::time::Duration::from_secs(10))
                .expect("model load stalled with dependent clip requests")
                .expect("model must load");
            assert!(Arc::ptr_eq(first.get_or_insert_with(|| loaded.clone()), &loaded));
        }
    }

    fn actor_world(def: aa_play::Def) -> World {
        let data = aa_play::GameData { defs: vec![def], ..Default::default() };
        let mut world = World::empty(Arc::new(data), Default::default(), 1);
        world.spawn_actor(0, None, Vec3::ZERO, 0.0);
        world
    }

    #[test]
    fn turret_pitch_uses_the_defender_weapon_target_for_each_mount() {
        let weapon = |turret| aa_play::data::Weapon { defender: true, turret, ..Default::default() };
        let mut world = actor_world(aa_play::Def {
            weapons: vec![weapon(-1), weapon(1), weapon(0), weapon(1)], ..Default::default()
        });
        let air = Vec3::new(8.0, 16.0, 25.0);
        let ground = Vec3::new(4.0, 3.0, 0.0);
        let plane = world.spawn_actor(0, None, air, 0.0);
        let tank = world.spawn_actor(0, None, ground, 0.0);
        world.combat.actors[0].defender.targets = vec![(1, None), (2, Some(tank)), (3, Some(plane))];
        assert_eq!(turret_target(&world, &world.actors[0], 1), Some(air));
        world.actors[0].combat.target = Some(tank);
        assert_eq!(turret_target(&world, &world.actors[0], 0), Some(ground));
        assert_eq!(turret_target(&world, &world.actors[0], 1), Some(air));
        assert_eq!(turret_target(&world, &world.actors[0], 2), Some(ground));
        world.actors[plane as usize].removed = true;
        assert_eq!(turret_target(&world, &world.actors[0], 1), None);
    }

    #[test]
    fn parked_vehicle_projection_revalidates_movement_terrain_and_model() {
        let mut world = actor_world(aa_play::Def {
            conform_to_terrain: true, ..Default::default()
        });
        let mut look = Look::default();
        let original = Placement::of(&world, &world.actors[0]);
        let _ = look.next_placement(&world, &world.actors[0], original, 5);
        // Emulate a projected model origin above its simulation position.
        let projected = Placement { origin: original.origin + Vec3::Z, ..original };
        assert_eq!(look.next_placement(&world, &world.actors[0], projected, 5).origin, projected.origin);
        assert_eq!(look.next_placement(&world, &world.actors[0], projected, 6).origin, original.origin);
        world.actors[0].pos.z += 3.0;
        let raised = look.next_placement(&world, &world.actors[0], projected, 6);
        assert_eq!(raised.origin, world.actors[0].pos);
        world.actors[0].pos.x += 2.0;
        world.actors[0].facing = 0.75;
        let moved = look.next_placement(&world, &world.actors[0], raised, 6);
        assert_eq!(moved.origin, world.actors[0].pos);
        assert_eq!(moved.facing, 0.75);
        Arc::make_mut(&mut world.data).defs.push(aa_play::Def::default());
        world.actors[0].def = 1;
        let changed = look.next_placement(&world, &world.actors[0], Placement {
            origin: moved.origin + Vec3::Z, ..moved
        }, 6);
        assert_eq!(changed.origin, moved.origin);
        assert_eq!(look.ground_source, Some((1, moved.origin.z)));
    }

    #[test]
    fn upright_actor_placement_keeps_exact_height_and_facing() {
        let mut world = actor_world(aa_play::Def::default());
        world.actors[0].pos = Vec3::new(9.25, 2.5, 11.75);
        world.actors[0].facing = -0.73;
        let pose = Placement::of(&world, &world.actors[0]);
        let expected = aa_play::movement::orientation(&world, 0).unwrap();
        assert_eq!(pose.origin, expected.position);
        assert_eq!(pose.up, expected.up);
        assert_eq!(pose.facing, world.actors[0].facing);
        assert_eq!(pose.rise, None);
    }

    #[test]
    fn generated_city_blocks_draw_at_the_layout_level_without_moving_actors() {
        let mut world = actor_world(aa_play::Def { city: true, ..Default::default() });
        world.actors[0].pos.z = 3.0;
        world.books.actor_mut(0).placed = Some(12);
        Arc::make_mut(&mut world.data).defs.push(aa_play::Def {
            structure: true, thing_flags: 0x2000, ..Default::default()
        });
        Arc::make_mut(&mut world.map).generated = Some(aa_play::map::GeneratedWorld {
            blocks: vec![(12, 14), (12, 15)], ..Default::default()
        });
        for (index, z, drawn) in [(14, 4.5, 3.0), (15, 2.25, 3.0), (16, 6.0, 6.0)] {
            let pos = Vec3::new(index as f32, 1.0, z);
            let id = world.spawn_actor(1, None, pos, 0.0);
            world.books.actor_mut(id).placed = Some(index);
            world.books.actor_mut(id).block_of = Some(0);
            let actor = world.actor(id).unwrap();
            let pose = Placement::of(&world, actor);
            assert_eq!(pose.origin, Vec3::new(pos.x, pos.y, drawn));
            assert_eq!(actor.pos, pos);
        }
    }

    #[test]
    fn trailer_samples_capture_only_intermediate_truck_poses() {
        let mut world = actor_world(Default::default());
        let data = Arc::make_mut(&mut world.data);
        data.defs.push(aa_play::Def { trailer: Some(0), ..Default::default() });
        let mut samples = TrailerSamples::default();
        samples.begin_frame();
        samples.before_step(&world);
        assert_eq!(samples.next_actor, 0, "one step requires no scan or copies");
        let truck = world.spawn_actor(1, None, Vec3::X, 0.0);
        samples.before_step(&world);
        world.actors[truck as usize].pos = Vec3::Y;
        samples.before_step(&world);
        world.actors[truck as usize].pos = Vec3::ZERO;
        assert_eq!(samples.by_truck.len(), 1);
        let skipped = &samples.by_truck[&truck];
        assert_eq!(skipped.len(), 2);
        assert_eq!(skipped[0].truck.origin, Vec3::X);
        assert_eq!(skipped[1].truck.origin, Vec3::Y);
        samples.begin_frame();
        assert!(samples.by_truck[&truck].is_empty());
        samples.before_step(&world);
        world.actors[truck as usize].removed = true;
        samples.before_step(&world);
        assert!(samples.by_truck.is_empty());
    }

    #[test]
    fn reverse_parking_reseats_the_trailer_but_preserves_a_moving_pivot() {
        // Southern Europe film, ticks 1824/1825. The second division
        // approaches westward, then parks facing almost due east.
        let before = Placement {
            origin: Vec3::new(350.407_01, 131.060_65, 5.062_53),
            facing: 3.091_417_3, up: Vec3::Z, rise: None,
        };
        let after = Placement {
            origin: Vec3::new(350.228_4, 131.069_63, 5.046_567_4),
            facing: -0.248_759_1, ..before
        };
        let hitch = Vec3::new(-0.018, 1.771, 0.528);
        let h = after.matrix().transform_point3(hitch);
        let f = Vec2::from_angle(after.facing);
        let sample = TowSample {
            truck: after, parked: true,
            registered: Some((after.origin.truncate() + Vec2::new(1.78, -1.09), Vec2::Y)),
        };
        let run = |s: TowSample| {
            let mut state = Trailer::spawn(
                before.origin, Vec2::from_angle(before.facing), [0., -1.8, 0.5], [0., 1., 0.5],
                Vec3::new(0., -1.029, 0.5), [Vec2::new(-0.75, -1.25), Vec2::new(0.75, -1.25)],
            );
            s.advance(before, &mut state, hitch, |p| {
                if s.parked {
                    assert!((p - h.truncate()).dot(f) < 0., "sampled ahead of the hitch");
                }
                after.origin.z
            });
            state.mirror(h, f, 1.);
            let m = state.matrix();
            assert!(m.transform_point3(state.hitch).distance(h) < 1e-4);
            if s.parked {
                s.advance(after, &mut state, hitch, |_| panic!("stationary trailer steered again"));
                state.mirror(h, f, 1.);
                assert_eq!(m, state.matrix());
            }
            m.transform_vector3(Vec3::NEG_Y).truncate().normalize()
        };
        let parked = run(sample);
        assert!(parked.distance(Vec2::from_angle(-0.050_175)) < 0.001);
        assert!(run(TowSample { parked: false, ..sample }).dot(f).abs() < 1e-5);
    }

    #[test]
    fn parked_turn_samples_the_drawn_axle_slope_and_keeps_its_heading() {
        // Southern Europe, ticks 2579/2580. The collision centre still
        // lies on the high side of the slope after a 90° stop turn.
        let before = Placement {
            origin: Vec3::new(350.910_92, 157.755_1, 5.21),
            facing: -2.883_37, up: Vec3::Z, rise: None,
        };
        let after = Placement {
            origin: Vec3::new(350.853_88, 157.740_04, 5.169_018),
            facing: 1.829_023_1, ..before
        };
        let hitch = Vec3::new(-0.018, 1.771, 0.528);
        let h = after.matrix().transform_point3(hitch);
        let f = Vec2::from_angle(after.facing);
        let dir = Vec2::from_angle(112.04_f32.to_radians());
        let registered = Some((after.origin.truncate() + Vec2::new(2.116, -0.467), dir));
        let run = |parked| {
            let mut state = Trailer::spawn(
                before.origin, Vec2::from_angle(before.facing), [0., -1.8, 0.5], [0., 1., 0.5],
                Vec3::new(0., -1.029, 0.5), [Vec2::new(-0.75, -1.25), Vec2::new(0.75, -1.25)],
            );
            let sample = TowSample { truck: after, parked, registered };
            sample.advance(before, &mut state, hitch, |p| if p.y < 155.0 { 4.9 } else { 5.5 });
            state.mirror(h, f, 1.);
            let m = state.matrix();
            assert!(m.transform_point3(state.hitch).distance(h) < 1e-4);
            let forward = m.transform_vector3(Vec3::NEG_Y);
            assert!(forward.truncate().normalize().distance(dir) < 1e-4);
            forward.z
        };
        assert!(run(true) > 0.1);
        assert!(run(false) < -0.1);
    }

    #[test]
    fn stop_turn_interpolates_from_the_prior_drawbar_and_holds_when_parked() {
        let prev = Placement { origin: Vec3::ZERO, up: Vec3::Z, facing: std::f32::consts::FRAC_PI_2, rise: None };
        let hitch = Vec3::new(0.0, 1.8, 0.5);
        let ground = |_: Vec2| 0.0;
        let mut state = Trailer::spawn(
            prev.origin, Vec2::Y, [0.0, -1.8, 0.5], [0.0, 1.0, 0.5],
            Vec3::new(0.0, -1.0, 0.5), [Vec2::new(-0.75, -1.25), Vec2::new(0.75, -1.25)],
        );
        let start = prev.matrix().transform_point3(hitch);
        state.seed(start, Vec2::Y, None, ground);
        let initial = state.matrix();
        let parked = Placement { origin: Vec3::Y * 0.05, facing: 0.0, ..prev };
        let h = parked.matrix().transform_point3(hitch);
        let dir = Vec2::ONE.normalize();
        let sample = TowSample { truck: parked, registered: Some((h.truncate() - dir, dir)), parked: true };
        sample.advance(prev, &mut state, hitch, ground);
        state.mirror(start, Vec2::Y, 0.0);
        assert_eq!(state.matrix(), initial);
        let middle = prev.between(parked, 0.5);
        let halfway = middle.matrix().transform_point3(hitch);
        state.mirror(halfway, Vec2::from_angle(middle.facing), 0.5);
        assert!(state.matrix().transform_point3(state.hitch).distance(halfway) < 1e-5);
        let forward = state.matrix().transform_vector3(Vec3::NEG_Y);
        assert!(forward.x > 0.0 && forward.x < dir.x);
        state.mirror(h, Vec2::X, 1.0);
        assert!(state.matrix().transform_vector3(Vec3::NEG_Y).distance(dir.extend(0.0)) < 1e-5);
        let stopped = state.matrix();
        sample.advance(parked, &mut state, hitch, ground);
        state.mirror(h, Vec2::X, 1.0);
        assert_eq!(state.matrix(), stopped);
    }

    fn character_fx() -> crate::effects::data::ActorFx {
        let mut fx = crate::effects::data::ActorFx::default();
        for kind in ["IDLE", "MOVE", "SUMMON"] {
            fx.view.animations.push(AnimFx {
                kind: kind.into(), ids: kind.to_ascii_lowercase(), kf: kind.into(), walk_distance: 2.0,
                length: 1.0, ..Default::default()
            });
        }
        fx.view.idle_loops = [3, 4];
        fx
    }

    #[test]
    fn batched_full_views_match_serial_clocks_character_state_and_query_order() {
        use bevy::camera::{CameraProjection, PerspectiveProjection};
        let mut world = actor_world(Default::default());
        for i in 1..401 {
            world.spawn_actor(0, None, Vec3::new(i as f32, 1., 0.), i as f32 * 0.03);
        }
        world.tick = 3;
        world.time = 0.1875;
        for actor in &mut world.actors {
            if actor.id % 3 == 0 {
                actor.activity = Activity::Moving;
                actor.motion.speed = 2.;
            }
        }
        world.actors[17].activity = Activity::Dead;
        let def = Arc::new(CharacterDef::new(&character_fx()));
        let frustum = PerspectiveProjection::default()
            .compute_frustum(&GlobalTransform::from_translation(Vec3::new(10., 0., 30.)));
        let cached = [Some(Arc::new(DefRenderMeta {
            fx: None, size_height: 0., normal_skin: None, falling_model: None,
        }))];
        let run = |parallel: bool, log: bool, warm: bool| {
            let frame = FullViewFrame {
                world: &world, trailers: &TrailerSamples::default(), fired: &HashMap::new(), frustum: Some(&frustum),
                terrain_changes: 0, alpha: 0.25, motion: Some(0.75), now: animation_time(world.time, 0.25), log,
            };
            let mut ecs = bevy::ecs::world::World::new();
            let initial = Placement { origin: Vec3::ZERO, up: Vec3::Z, facing: 0., rise: None };
            for actor in world.actors.iter().rev() {
                let id = actor.id;
                let visibility = if id % 5 == 0 { Visibility::Hidden } else { Visibility::Inherited };
                let look = Look {
                    setup: id != 99, team: team_of(&world, actor), culled: id % 7 == 0,
                    character: Some(Character::new(def.clone(), id, 0.)), ..Default::default()
                };
                ecs.spawn((visibility, Transform::IDENTITY, ActorView {
                    id, rig: None, parts: vec![], shadow_parts: vec![], dots_active: false,
                    dots_parent_visible: true, last_tint: None, pick_proxy: None, part_states: vec![], shadow_states: vec![],
                    prev: initial, cur: initial, pose: initial, model_matrix: initial.matrix(), tick: 1, look,
                }));
            }
            let mut q = ecs.query::<(Entity, &mut ActorView, &mut Transform, &Visibility)>();
            let mut batch: Vec<ViewRoot<'_>> = q.iter_mut(&mut ecs).map(|entry| (entry, None)).collect();
            if parallel {
                let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap();
                pool.install(|| frame.prepare_batch(&mut batch, false, if warm { &cached } else { &[] }));
                assert!(batch.iter().any(|(_, s)| s.is_some_and(|s| s.culled_complete)));
                assert_eq!(batch.iter().any(|(_, s)| s.is_some_and(|s| s.report_character)), log);
            }
            batch.into_iter().map(|((_, mut view, mut transform, visible), prepared)| {
                let actor = &world.actors[view.id as usize];
                assert_eq!(prepared.is_some(), parallel && actor.id != 99 && (warm || actor.id != 17));
                let sample = prepared.unwrap_or_else(|| {
                    frame.prepare(&mut view, &mut transform, actor, *visible != Visibility::Hidden, false, false, 0.)
                });
                if !sample.culled_complete && *visible != Visibility::Hidden && view.look.culled {
                    finish_culled_character(view.look.character.as_mut().unwrap());
                }
                let ch = view.look.character.as_ref().unwrap();
                let matrix = publish_root_pose(&view, &transform, sample.root_changed, None);
                (
                    view.id, view.tick, sample.tick_changed, sample.reentered, sample.root_changed, view.look.culled,
                    matrix.to_cols_array().map(f32::to_bits), view.model_matrix.to_cols_array().map(f32::to_bits),
                    (ch.mode, ch.rng, ch.started.to_bits(), ch.state_rate.to_bits(), ch.pending.is_some()),
                    (sample.report_character, sample.report_sink),
                )
            }).collect::<Vec<_>>()
        };
        for log in [false, true] {
            let serial = run(false, log, false);
            assert_eq!(serial, run(true, log, false));
            assert_eq!(serial, run(true, log, true));
        }
    }

    #[test]
    fn culled_completion_preserves_pending_diagnostics_and_equipment_changes() {
        let world = actor_world(Default::default());
        let def = Arc::new(CharacterDef::new(&character_fx()));
        let mut ch = Character::new(def.clone(), 0, 0.);
        ch.current = Some(def.base[0].clone());
        ch.ready_frame = Some(7);
        ch.pending = Some((None, Some(0.25)));
        ch.blend_end = Some(0.5);
        let mut look = Look { culled: true, character: Some(ch), ..Default::default() };
        let sample = PreparedView {
            tick_changed: true, reentered: false, root_changed: true, hangar: false, falling: false,
            report_sink: false, report_character: false, culled_complete: false,
        };
        let finish = |s: PreparedView, look: &mut Look, visible| {
            s.finish_culled(look, visible, &world, &world.actors[0], None)
        };
        assert!(!finish(PreparedView { report_character: true, ..sample }, &mut look, true));
        assert!(!finish(PreparedView { report_sink: true, ..sample }, &mut look, true));
        assert!(!finish(PreparedView { hangar: true, ..sample }, &mut look, true));
        assert!(!finish(PreparedView { falling: true, ..sample }, &mut look, true));
        look.equipment.push(Some("kit".to_owned()));
        look.hidden.insert("kit".to_owned());
        assert!(!finish(sample, &mut look, true));
        look.applied = Some(look.hidden.clone());
        assert!(finish(sample, &mut look, false));
        let ch = look.character.as_ref().unwrap();
        assert!(ch.pending.is_some());
        assert_eq!(ch.ready_frame, Some(7));
        assert_eq!(ch.blend_end, Some(0.5));
        assert!(finish(sample, &mut look, true));
        let ch = look.character.as_ref().unwrap();
        assert!(ch.pending.is_none() && ch.ready_frame.is_none() && ch.blend_end.is_none());
    }

    #[test]
    fn culled_buildings_still_request_new_models_and_restore_normal_skins() {
        use crate::effects::data::{ActorFx, AspectFx};
        let mut world = actor_world(Default::default());
        let mut fx = ActorFx::default();
        for name in ["aspect_normal", "aspect_packing"] {
            fx.view.aspects.push(AspectFx { ids: name.into(), model: Some(format!("{name}.nif")), skin: None });
        }
        let meta = DefRenderMeta {
            fx: Some(Arc::new(fx)), size_height: 0., normal_skin: None, falling_model: None,
        };
        let mut look = Look { culled: true, building: true, static_normal: true, ..Default::default() };
        let sample = PreparedView {
            tick_changed: true, reentered: false, root_changed: false, hangar: false, falling: false,
            report_sink: false, report_character: false, culled_complete: false,
        };
        let finish = |w: &World, look: &mut Look| {
            sample.finish_culled(look, true, w, &w.actors[0], Some(&meta))
        };
        assert!(!sample.finish_culled(&mut look, true, &world, &world.actors[0], None));
        assert!(finish(&world, &mut look));
        look.skin = Some("damaged".to_owned());
        assert!(!finish(&world, &mut look));
        look.skin = None;
        world.actors[0].activity = Activity::Packing;
        assert!(!finish(&world, &mut look));
        world.actors[0].activity = Activity::Idle;
        look.waiting_aspect = true;
        assert!(!finish(&world, &mut look));
        look.waiting_aspect = false;
        look.static_normal = false;
        assert!(!finish(&world, &mut look));
    }

    #[test]
    fn projected_vehicle_heading_matches_native_cross_slope_and_hq_is_unchanged() {
        use bevy::camera::CameraProjection;
        use crate::camera::{HEIGHT, NativeProjection, PITCH_DEG, YAW_DEG, ZOOM_DEFAULT};

        let mut world = actor_world(aa_play::Def {
            conform_to_terrain: true, blocking_shape: Some("CIRCLE".into()), blocking_size: Some([1.0, 1.0]),
            ..Default::default()
        });
        let map = Arc::make_mut(&mut world.map);
        map.width = 1;
        map.height = 1;
        map.cell_size = 8.0;
        map.heights = vec![0.0, 4.0, 2.0, 6.0];
        world.actors[0].pos = Vec3::new(4.0, 4.0, 3.0);
        let o = aa_play::movement::orientation(&world, 0).unwrap();
        let pose = Placement::of(&world, &world.actors[0]);
        let nose = pose.matrix().transform_point3(Vec3::NEG_Y);
        let reference = o.position + o.forward;
        assert!((nose - reference).length() < 1.0e-5);
        let (yaw, pitch) = (YAW_DEG.to_radians(), PITCH_DEG.to_radians());
        let dir = Vec3::new(yaw.sin() * pitch.cos(), yaw.cos() * pitch.cos(), -pitch.sin());
        let eye = o.position - dir * (HEIGHT * ZOOM_DEFAULT / pitch.sin());
        let projection = NativeProjection::new().get_clip_from_view()
            * glam::camera::rh::view::look_at_mat4(to_render(eye), to_render(o.position), Vec3::Y);
        let screen = |p: Vec3| projection.project_point3(to_render(p)).truncate() * Vec2::new(640.0, 480.0);
        assert!(screen(nose).distance(screen(reference)) < 0.01);
        let old = Placement { rise: None, ..pose }.matrix();
        assert!(screen(old.transform_point3(Vec3::NEG_Y)).distance(screen(reference)) > 1.0);
        let def = &mut Arc::make_mut(&mut world.data).defs[0];
        def.class = Some(DefClass::Building);
        def.axis_locked = true;
        def.conform_to_terrain = false;
        world.actors[0].facing = 0.75;
        let hq = Placement::of(&world, &world.actors[0]);
        let flat = Vec3::new(hq.facing.cos(), hq.facing.sin(), 0.0);
        assert_eq!(hq.matrix(), view::model_matrix(world.actors[0].pos, flat.normalize_or(flat), Vec3::Z));
    }

    #[test]
    fn facing_wraps_along_the_short_arc_while_advancing() {
        let a = Placement { origin: Vec3::ZERO, up: Vec3::Z, facing: 179f32.to_radians(), rise: Some(0.0) };
        let b = Placement { origin: Vec3::X, facing: -a.facing, ..a };
        for halfway in [a.between(b, 0.5), b.between(a, 0.5)] {
            assert_eq!(halfway.origin, Vec3::X * 0.5);
            let forward = halfway.matrix().transform_vector3(Vec3::NEG_Y);
            assert!(forward.distance(Vec3::NEG_X) < 1.0e-5);
        }
    }

    #[test]
    fn pose_sampling_uses_subticks_and_preserves_authored_loop_length() {
        let clip = KfClip::from_handles(vec![Vec::new(); 20], 1.0);
        let mut shown = Vec::new();
        // At 64 Hz rendering each simulation tick spans four frames.
        for frame in 0..64 {
            let now = animation_time((frame / 4) as f32 * aa_play::DT, (frame % 4) as f32 * 0.25);
            shown.push(clip.frame_at(true, now));
        }
        shown.dedup();
        assert_eq!(shown, (0..20).collect::<Vec<_>>());
        let short = KfClip::from_handles(vec![Vec::new(); 8], 0.375);
        assert_eq!(short.frame_at(true, 0.375), 0);
        assert_eq!(short.frame_at(true, 0.375 * 31.0 + 0.125), 2);
        assert_eq!(short.frame_at(false, 0.375), 7);
    }

    #[test]
    fn pending_walk_blends_hold_the_last_frame_and_stop_on_a_clip_switch() {
        let def = Arc::new(CharacterDef::new(&character_fx()));
        let mut ch = Character::new(def.clone(), 1, 8.0);
        let from = BlendFrom::KfFrame { kf: "IDLE".into(), frame: 2 };
        ch.mode = Mode::Move;
        ch.current = Some(def.base[1].clone());
        ch.blend = Some((from.clone(), 8.0));
        ch.shown = Some(Shown::Blend { from, anim: def.base[1].clone(), time: 0.1, frame: 0 });
        ch.walk_sample = Some((8.0, Arc::new(KfClip::from_handles(vec![vec![]; 2], 0.1))));
        let mut meshes = Assets::default();
        assert!(sample_walk(&mut ch, 0.25, &mut meshes, None).is_none());
        assert!(sample_walk(&mut ch, 1.0, &mut meshes, None).is_some());
        assert!(sample_walk(&mut ch, 1.0, &mut meshes, None).is_none());
        assert!(matches!(&ch.shown, Some(Shown::Blend { frame: 1, .. })));
        assert_eq!(ch.ready_frame, None);
        ch.switch(Some(def.base[0].clone()), Mode::Idle, 8.1, &mut HashSet::new());
        assert!(ch.walk_sample.is_none());
    }

    #[test]
    fn kf_clip_uploads_frames_lazily_and_pose_quantization_canonicalizes_quats() {
        let tri = || {
            let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
            m.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
            m.insert_indices(Indices::U32(vec![0, 1, 2]));
            m
        };
        let mut meshes = Assets::<Mesh>::default();
        let mut dots = DotsSceneBridge::default();
        let clip = KfClip::from_decoded(vec![vec![tri(), tri()], vec![tri(), tri()], vec![tri(), tri()]], 0.15);
        assert_eq!(meshes.len(), 0);
        let f1 = clip.frame(1, &mut meshes, Some(&mut dots)).unwrap();
        assert_eq!(f1.len(), 2);
        assert_eq!(meshes.len(), 2);
        assert!(dots.mesh_id(f1[0].id()).is_some());
        assert!(dots.mesh_id(f1[1].id()).is_some());
        let f1_again = clip.frame(1, &mut meshes, Some(&mut dots)).unwrap();
        assert_eq!(f1[0].id(), f1_again[0].id());
        assert_eq!(meshes.len(), 2);
        let f2 = clip.frame(2, &mut meshes, Some(&mut dots)).unwrap();
        assert_eq!(meshes.len(), 4);
        assert!(dots.mesh_id(f2[0].id()).is_some());

        // Exercise PartState -> DotsSceneBridge slot allocation, visibility, tint, and free.
        let mut materials = Assets::<OriginalMaterial>::default();
        let mat_handle = materials.add(crate::scene::standard(&aa_assets::Material::default(), None));
        let mut ps = PartState {
            mesh: f1[0].clone(),
            material: mat_handle,
            local_tf: Transform::IDENTITY,
            local_visible: true,
            base_flags: dots_flags::ACTOR_DEFAULT,
            slot: None,
        };
        alloc_part_slot(&mut dots, &mut ps, Mat4::from_translation(Vec3::new(10.0, 0.0, -5.0)), true, Some(([0.5, 0.5, 0.5], [1.0, 0.0, 0.0, 0.5])), &meshes, &materials);
        let slot = ps.slot.expect("slot allocated");
        assert_eq!(dots.resident_count(), 1);
        dots.set_visible(slot, false);
        apply_tint_to_slot(&mut dots, slot, None);
        dots.free_slot(slot);
        assert_eq!(dots.resident_count(), 0);

        // Opposite-sign quaternions represent the same rotation and must hash identically.
        let q = Quat::from_rotation_y(0.75).normalize();
        let neg_q = Quat::from_xyzw(-q.x, -q.y, -q.z, -q.w);
        assert_eq!(quantize_trs((Vec3::new(1.0, 2.0, 3.0), q, 1.0)), quantize_trs((Vec3::new(1.0, 2.0, 3.0), neg_q, 1.0)));
        // Sub-millimeter noise collapses to the same quantized key.
        assert_eq!(
            quantize_trs((Vec3::new(1.0, 2.0, 3.0), q, 1.0)),
            quantize_trs((Vec3::new(1.0005, 1.9996, 3.0004), q, 1.0))
        );
    }

    #[test]
    fn stationary_movers_idle_then_resume_their_stride() {
        let mut world = actor_world(Default::default());
        let mut ch = Character::new(Arc::new(CharacterDef::new(&character_fx())), 0, 0.0);
        let mut hidden = HashSet::new();
        world.actors[0].activity = Activity::Moving;
        for (speed, mode, rate) in [
            (0.0, Mode::Idle, 1.0),
            (MOVE_SPEED_STEP, Mode::Idle, 1.0),
            (1.0, Mode::Move, 0.5),
            (3.0, Mode::Move, 1.5),
            (0.0, Mode::Idle, 1.0),
            (3.0, Mode::Move, 1.5),
        ] {
            world.time += aa_play::DT;
            world.actors[0].motion.speed = speed;
            ch.update(&world.actors[0], &world, None, None, &mut hidden);
            assert_eq!((ch.mode, ch.state_rate), (mode, rate));
        }
        assert_eq!(ch.anim_start, world.time);
    }

    #[test]
    fn movement_uses_the_sim_stance_and_retimes_a_shared_clip_at_constant_speed() {
        let stance = aa_play::data::StanceDef {
            states: vec!["disabled".into(), "construction".into()],
            aspect: Some("changed".into()), health: 1.0, ..Default::default()
        };
        let mut world = actor_world(aa_play::Def { stances: vec![stance], ..Default::default() });
        world.actors[0].activity = Activity::Moving;
        world.actors[0].motion.speed = 2.0;
        let mut fx = character_fx();
        let mut moves = fx.view.animations.clone();
        moves[1].walk_distance = 1.0;
        fx.view.anim_sets.push(("changed".into(), moves));
        let mut ch = Character::new(Arc::new(CharacterDef::new(&fx)), 0, 0.0);
        let mut hidden = HashSet::new();
        world.books.actor_mut(0).constructing = true;
        ch.update(&world.actors[0], &world, None, None, &mut hidden);
        assert_eq!((ch.set, ch.state_rate), (None, 1.0));
        world.time += aa_play::DT;
        world.books.actor_mut(0).disabled = true;
        ch.update(&world.actors[0], &world, None, None, &mut hidden);
        assert_eq!((ch.set, ch.state_rate, ch.anim_start), (Some(0), 2.0, 0.0));
        world.books.actor_mut(0).deferred_stance = Some(None);
        ch.update(&world.actors[0], &world, None, None, &mut hidden);
        assert_eq!((ch.set, ch.state_rate), (None, 1.0));
    }

    #[test]
    fn scheduled_animation_starts_before_use_and_does_not_restart_at_use() {
        let mut world = actor_world(Default::default());
        let mut fx = character_fx();
        fx.view.abilities.push(AbilityAnims { animations: vec!["one".into(), "two".into()], idle: None });
        for id in ["one", "two"] {
            fx.view.animations.push(AnimFx { kind: "ABILITY".into(), ids: id.into(), length: 1.0, ..Default::default() });
        }
        let mut ch = Character::new(Arc::new(CharacterDef::new(&fx)), 0, 0.0);
        let mut hidden = HashSet::new();
        world.actors[0].activity = Activity::Attacking;
        world.time = 1.0 + aa_play::DT;
        let run = &mut world.combat.actors[0].performer;
        run.current = true;
        run.state = Some(serde_json::from_value(serde_json::json!({
            "owner": 0, "stage": 1, "abilities": [0], "mana": 0, "target_id": 1, "target_position": [0,0],
            "active_ability": 0, "active_index": 0, "started_at": 1.0f32.to_bits(), "animation_length": 1.0f32.to_bits(),
            "event_kind": 1, "animation": 1, "turret_index": -1
        })).unwrap());
        let rng = ch.rng;
        assert!(ch.update(&world.actors[0], &world, None, None, &mut hidden));
        assert_eq!(ch.current.as_ref().unwrap().ids, "two");
        assert_eq!(ch.started, world.time);
        world.time += 0.5;
        world.combat.actors[0].performer.state.as_mut().unwrap().stage = 2;
        assert!(!ch.update(&world.actors[0], &world, Some(0), None, &mut hidden));
        assert_eq!(ch.started, 1.0 + aa_play::DT);
        assert_eq!(ch.rng, rng);
        world.time += 0.5;
        world.combat.actors[0].performer.state.as_mut().unwrap().stage = 3;
        assert!(ch.update(&world.actors[0], &world, None, None, &mut hidden));
        assert_eq!(ch.mode, Mode::AbilityIdle);
    }

    #[test]
    fn landing_can_play_again_after_the_character_leaves_summon() {
        let mut world = actor_world(Default::default());
        let mut ch = Character::new(Arc::new(CharacterDef::new(&character_fx())), 0, 0.0);
        let mut hidden = HashSet::new();
        for active in [true, false, true] {
            world.time += aa_play::DT;
            let state = &mut world.books.actor_mut(0).character;
            state.active = active;
            state.mode = 2;
            assert!(ch.update(&world.actors[0], &world, None, None, &mut hidden));
            assert_eq!(ch.mode, if active { Mode::Summon } else { Mode::Idle });
            assert!(!ch.update(&world.actors[0], &world, None, None, &mut hidden));
        }
    }

    #[test]
    fn spawn_applies_hidden_equipment_and_hangar_visibility() {
        let mut look = Look { equipment: vec![None, Some("kit".into())], ..Default::default() };
        look.hidden.insert("kit".into());
        assert_eq!(look.initial_visibility(0), Visibility::Inherited);
        assert_eq!(look.initial_visibility(1), Visibility::Hidden);
        look.in_hangar = true;
        assert_eq!(look.initial_visibility(0), Visibility::Hidden);
    }

    #[test]
    fn late_aspect_decode_keeps_its_timeline_and_cancellation_reveals_the_building() {
        use crate::effects::data::{ActorFx, AspectFx};
        let mut world = actor_world(Default::default());
        let mut fx = ActorFx::default();
        for name in ["aspect_normal", "aspect_packing"] {
            fx.view.aspects.push(AspectFx { ids: name.into(), model: Some(format!("{name}.nif")), skin: None });
        }
        let mut look = Look::default();
        world.actors[0].activity = Activity::Packing;
        let aspect = active_building_aspect(&world, &world.actors[0], &fx);
        assert_eq!(aspect.path, Some("aspect_packing.nif"));
        look.waiting_aspect = aspect.ids != "aspect_normal";
        assert_eq!(look.initial_visibility(0), Visibility::Hidden);
        let model = Arc::new(AnimModel { parts: Vec::new(), src: Vec::new(), frames: 7, looping: true, duration: 0.3 });
        let play = AspectPlay::new(aspect.ids, model, 2.0, 3.0);
        assert_eq!(play.shown, 6);
        assert!(!play.looping);
        world.actors[0].activity = Activity::Idle;
        look.waiting_aspect = active_building_aspect(&world, &world.actors[0], &fx).ids != "aspect_normal";
        assert_eq!(look.initial_visibility(0), Visibility::Inherited);
    }

    #[test]
    fn construction_progress_uses_the_live_cap_only_for_authored_rises() {
        let mut world = actor_world(aa_play::Def { health: 100.0, ..Default::default() });
        world.books.actor_mut(0).constructing = true;
        world.actors[0].health = 50.0;
        assert_eq!(construction_sink(&world, &world.actors[0], true), 1.25);
        world.combat.actors[0].max_health = 200.0;
        assert_eq!(construction_sink(&world, &world.actors[0], true), 1.875);
        assert_eq!(construction_sink(&world, &world.actors[0], false), 0.0);
        world.books.actor_mut(0).constructing = false;
        assert_eq!(construction_sink(&world, &world.actors[0], true), 0.0);
    }

    /// 497020 matches the type names in 499FF0's order by prefix.
    #[test]
    fn animation_types() {
        assert_eq!(anim_type("IDLE"), Some(0));
        assert_eq!(anim_type("MOVE"), Some(2));
        assert_eq!(anim_type("ABILITY"), Some(4));
        assert_eq!(anim_type("SUMMON"), Some(5));
        assert_eq!(anim_type("HIT"), Some(6));
        assert_eq!(anim_type("null"), None);
    }

    #[test]
    fn shared_cues_keep_ties_and_switching_invalidates_the_drawn_frame() {
        use crate::effects::data::{ActorFx, Fxc};
        let cue = |time, ids: &str| Fxc { time, ids: ids.to_owned(), ..Default::default() };
        let mut fx = ActorFx::default();
        fx.view.animations.push(AnimFx {
            at_time: vec![cue(1.0, "last"), cue(0.5, "first"), cue(0.5, "second")],
            ..Default::default()
        });
        let def = Arc::new(CharacterDef::new(&fx));
        let anim = def.base[0].clone();
        assert_eq!(anim.at_time.iter().map(|c| c.ids.as_str()).collect::<Vec<_>>(), ["first", "second", "last"]);
        assert_eq!(fx.view.animations[0].at_time[0].ids, "last");
        let mut ch = Character::new(def, 0, 0.0);
        ch.ready_clip = Some(Arc::new(KfClip::from_handles(vec![Vec::new()], 1.0)));
        ch.ready_frame = Some(0);
        ch.switch(Some(anim), Mode::Idle, 1.0, &mut HashSet::new());
        assert!(ch.ready_clip.is_none() && ch.ready_frame.is_none());
    }

    #[test]
    fn move_selection_preserves_order_and_midpoint_ties() {
        let mut fx = crate::effects::data::ActorFx::default();
        for (kind, distance) in [("MOVE", 1.0), ("IDLE", 0.0), ("MOVE", 3.0)] {
            fx.view.animations.push(AnimFx { kind: kind.into(), walk_distance: distance, ..Default::default() });
        }
        let ch = Character::new(Arc::new(CharacterDef::new(&fx)), 0, 0.0);
        assert_eq!(ch.move_for(2.0).unwrap().walk_distance, 1.0);
        assert_eq!(ch.move_for(2.01).unwrap().walk_distance, 3.0);
    }

    /// A blend from frame 7 of the rifleman's Walk into his Idle, baked on
    /// the original model: its first frame is the walk's frame 7 and its
    /// last the idle's first frame (0x8BFD30 at weight 0 and 1); between,
    /// the skinned vertices are neither.
    #[test]
    fn blend_runs_from_the_shown_pose_to_the_first_frame() {
        let Some(root) = crate::effects::reconstruction_root().map(|r| r.join("assets/original/Data")) else {
            eprintln!("blend test skipped: no original data");
            return;
        };
        let read = |rel: &str| crate::effects::bones::find_file(&root, rel).and_then(|p| std::fs::read(p).ok()).and_then(|b| aa_formats::nif::load(&b).ok());
        let Some(file) = read("Units/RUS/RUSInfantry/RUSInfantry.nif") else {
            eprintln!("blend test skipped: no RUSInfantry.nif");
            return;
        };
        let scene = crate::effects::extract::scene(&file);
        let converted: Vec<(String, usize)> = scene
            .geometry
            .iter()
            .filter_map(|&(obj, _, _)| {
                let o = &file.objects[obj].fields;
                let name = o.string("name").flatten().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
                let data = o.link("data").and_then(|l| file.target(l))?;
                Some((name, file.objects[data].fields.f32s("vertices").map_or(0, |v| v.len() / 3)))
            })
            .collect();
        let bind = |name: &str| scene.nodes.iter().find(|n| n.name.eq_ignore_ascii_case(name)).map_or(Mat3::IDENTITY, |n| Mat3::from_quat(Quat::from_xyzw(n.q[0], n.q[1], n.q[2], n.q[3]).normalize()));
        let tracks_of = |kf: &str| read(kf).map(|f| crate::effects::extract::kf_tracks(&f, &bind, Some(1.0)));
        let walk = "Shared/Animations/Units/Infantry/Walk.kf";
        let idle = "Shared/Animations/Units/Infantry/Idle.kf";
        let (walk_tracks, walk_len) = tracks_of(walk).unwrap();
        let (idle_tracks, idle_len) = tracks_of(idle).unwrap();
        let old = crate::effects::anim::bake_clip(&file, &walk_tracks, walk_len, true, &converted).unwrap();
        let new = crate::effects::anim::bake_clip(&file, &idle_tracks, idle_len, true, &converted).unwrap();
        let drive = |tracks: &Tracks| {
            let mut nodes = scene.nodes.clone();
            for (name, k) in tracks {
                if let Some(n) = nodes.iter_mut().find(|n| n.name.eq_ignore_ascii_case(name)) {
                    n.kf = Some(k.clone());
                }
            }
            nodes
        };
        let from: Vec<Trs> = drive(&walk_tracks).iter().map(|n| trs(n.local(7.0 / crate::effects::anim::RATE))).collect();
        let tracks = blend_tracks(&drive(&idle_tracks), &from, 0.25);
        let blend = crate::effects::anim::bake_clip(&file, &tracks, 0.25, false, &converted).unwrap();
        assert_eq!(blend.frames, 6);
        let gap = |a: &crate::effects::anim::Baked, fa: usize, b: &crate::effects::anim::Baked, fb: usize| {
            let mut worst = 0.0f32;
            for (pa, pb) in a.parts.iter().zip(&b.parts) {
                if let (Some(x), Some(y)) = (&pa.frames, &pb.frames) {
                    for (u, v) in x[fa].0.iter().zip(&y[fb].0) {
                        worst = worst.max((Vec3::from(*u) - Vec3::from(*v)).length());
                    }
                }
            }
            worst
        };
        eprintln!(
            "blend test: {} parts, walk {} frames, start gap {:e}, end gap {:e}, walk-idle gap {:e}, middle {:e} / {:e}",
            converted.len(),
            old.frames,
            gap(&blend, 0, &old, 7),
            gap(&blend, 5, &new, 0),
            gap(&old, 7, &new, 0),
            gap(&blend, 2, &old, 7),
            gap(&blend, 2, &new, 0)
        );
        assert!(gap(&blend, 0, &old, 7) < 1e-3, "start {}", gap(&blend, 0, &old, 7));
        assert!(gap(&blend, 5, &new, 0) < 1e-3, "end {}", gap(&blend, 5, &new, 0));
        assert!(gap(&old, 7, &new, 0) > 1e-2, "walk and idle differ");
        assert!(gap(&blend, 2, &old, 7) > 1e-3 && gap(&blend, 2, &new, 0) > 1e-3);

        // A node the new KF does not drive keeps the walk's pose through the
        // blend and the whole new KF (no sequence writes it again): here the
        // idle without its track for one bone the walk has moved.
        let bone = idle_tracks
            .iter()
            .map(|(name, _)| name.clone())
            .find(|name| {
                let i = scene.nodes.iter().position(|n| n.name.eq_ignore_ascii_case(name)).unwrap();
                trs_bits(from[i]) != trs_bits(trs(scene.nodes[i].local(0.0)))
            })
            .unwrap();
        let reduced: Tracks = idle_tracks.iter().filter(|(n, _)| *n != bone).cloned().collect();
        let nodes = drive(&reduced);
        let i = nodes.iter().position(|n| n.name.eq_ignore_ascii_case(&bone)).unwrap();
        let held = held_in(&nodes, &from).unwrap();
        assert_eq!(held.0[i], Some(trs_bits(from[i])));
        assert!(nodes.iter().zip(held.0.iter()).all(|(n, h)| n.kf.is_none() || h.is_none()), "driven nodes are not held");
        let mut tracks = reduced.clone();
        tracks.extend(held_tracks(&nodes, &held, idle_len));
        let played = drive(&tracks);
        for t in [0.0, 0.5, 1.0, idle_len] {
            let (p, q, s) = trs(played[i].local(t));
            assert!((p - from[i].0).length() < 1e-5 && q.dot(from[i].1).abs() > 1.0 - 1e-5 && (s - from[i].2).abs() < 1e-5, "{bone} at {t}");
        }
        let blend = blend_tracks(&nodes, &from, 0.25);
        assert!(blend.iter().any(|(n, k)| *n == bone && k.t.as_ref().is_some_and(|g| g.k[0][1..] == g.k[1][1..])), "{bone} stays during the blend");
        eprintln!("held test: {bone} keeps the walk's pose through the idle");

        // Which shipped infantry KFs drive bones their idle leaves alone (the
        // case where the held pose shows).
        for folder in ["Infantry", "InfantryMG", "InfantrySMG"] {
            let rel = format!("Shared/Animations/Units/{folder}");
            let Some((idle_tracks, _)) = tracks_of(&format!("{rel}/Idle.kf")) else { continue };
            let idle_set: HashSet<String> = idle_tracks.iter().map(|(n, _)| n.to_ascii_lowercase()).collect();
            let mut extra = Vec::new();
            for entry in std::fs::read_dir(root.join(&rel)).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.to_ascii_lowercase().ends_with(".kf") {
                    continue;
                }
                let Some((t, _)) = tracks_of(&format!("{rel}/{name}")) else { continue };
                let more: Vec<String> = t.iter().map(|(n, _)| n.to_ascii_lowercase()).filter(|n| !idle_set.contains(n)).collect();
                if !more.is_empty() {
                    extra.push(format!("{name}: {more:?}"));
                }
            }
            eprintln!("{folder} KFs driving bones the idle does not: {extra:?}");
        }
    }

    #[test]
    fn static_model_does_not_merge_wheeled_or_animated_models() {
        let plain_part = |path: &[&str], eq: Option<&str>| view::PartInfo {
            path: path.iter().map(|s| s.to_string()).collect(),
            tread: None,
            equipment: eq.map(str::to_string),
            origin: Vec3::ZERO,
        };
        let dummy_bind = view::NodeBind { pivot: Mat4::IDENTITY, r0: Mat3::IDENTITY, global: Mat4::IDENTITY };

        // None extras -> never merge blindly.
        assert!(!can_merge_static_parts(2, None));
        // Single mesh -> no need to merge.
        let single = Extras {
            info: view::ModelInfo { parts: vec![plain_part(&["root", "body"], None)], nodes: HashMap::new() },
            treads: Vec::new(),
        };
        assert!(!can_merge_static_parts(1, Some(&single)));

        // Plain multi-mesh static building -> safe to merge.
        let plain_building = Extras {
            info: view::ModelInfo {
                parts: vec![plain_part(&["scene root", "walls"], None), plain_part(&["scene root", "roof"], None)],
                nodes: [("scene root".to_string(), dummy_bind), ("walls".to_string(), dummy_bind)].into_iter().collect(),
            },
            treads: Vec::new(),
        };
        assert!(can_merge_static_parts(2, Some(&plain_building)));

        // Mismatched parts count -> unsafe.
        assert!(!can_merge_static_parts(3, Some(&plain_building)));

        // Animated node names in part path -> unsafe.
        for bad in ["wheelback", "wheelfrontleft", "turret", "tire", "trackleft", "bip01", "propeller", "rotor", "barrel", "hitch"] {
            let mut info = plain_building.info.clone();
            info.parts[1] = plain_part(&["scene root", bad], None);
            assert!(!can_merge_static_parts(2, Some(&Extras { info, treads: Vec::new() })), "should not merge part path containing {bad}");

            let mut info = plain_building.info.clone();
            info.nodes.insert(bad.to_string(), dummy_bind);
            assert!(!can_merge_static_parts(2, Some(&Extras { info, treads: Vec::new() })), "should not merge model with node {bad}");
        }

        // Equipment-tagged part -> unsafe.
        let mut info = plain_building.info.clone();
        info.parts[0] = plain_part(&["scene root", "crate"], Some("eq_cargo"));
        assert!(!can_merge_static_parts(2, Some(&Extras { info, treads: Vec::new() })));
    }

    #[test]
    fn german_truck_keeps_unmerged_wheel_parts() {
        let Some(root) = crate::effects::reconstruction_root() else {
            eprintln!("german truck test skipped: no original data");
            return;
        };
        let store = crate::preload::store(&root).unwrap();
        let data = root.join("assets/original/Data");
        let rel = "Units/GER/GERTruck/GERTruck.NIF";
        let model = store.load_model(rel).expect("load GERTruck.NIF").prepare_serial().expect("prepare GERTruck.NIF");
        let drawn: Vec<&aa_assets::PreparedMesh> = model.meshes.iter().filter(|m| !m.indices.is_empty()).collect();
        assert!(drawn.len() > 1, "expected multi-part GERTruck.NIF");
        let nif_bytes = std::fs::read(crate::effects::bones::find_file(&data, rel).expect("find GERTruck.NIF")).expect("read GERTruck.NIF");
        let nif = aa_formats::nif::load(&nif_bytes).expect("parse GERTruck.NIF");
        let info = view::model_info(&nif, &drawn);
        assert!(
            info.nodes.keys().any(|n| n.contains("wheelback") || n.contains("wheelfront")),
            "expected wheel bones in GERTruck.NIF: {:?}",
            info.nodes.keys().collect::<Vec<_>>()
        );
        let extras = Extras { info, treads: Vec::new() };
        assert!(!can_merge_static_parts(drawn.len(), Some(&extras)));
    }

    #[test]
    fn trailer_should_show_hides_when_dead_dying_removed_or_in_hangar() {
        let mut world = actor_world(Default::default());
        assert!(trailer_should_show(&world.actors[0], false));
        assert!(!trailer_should_show(&world.actors[0], true));
        world.actors[0].activity = Activity::Dying;
        assert!(!trailer_should_show(&world.actors[0], false));
        world.actors[0].activity = Activity::Dead;
        assert!(!trailer_should_show(&world.actors[0], false));
        world.actors[0].activity = Activity::Idle;
        world.actors[0].alive = false;
        assert!(!trailer_should_show(&world.actors[0], false));
        world.actors[0].alive = true;
        world.actors[0].removed = true;
        assert!(!trailer_should_show(&world.actors[0], false));
    }

    fn truck_views() -> (bevy::ecs::world::World, [Entity; 3], [DotsSlotId; 3]) {
        let mut app_world = bevy::ecs::world::World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<OriginalMaterial>::default();
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 3]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; 3]);
        mesh.insert_indices(Indices::U32(vec![0, 1, 2]));
        let mesh_h = meshes.add(mesh);
        let mat_h = materials.add(crate::look::model_material(&aa_assets::Material::default(), None));

        let mut dots = DotsSceneBridge::default();
        dots.register_mesh(mesh_h.id(), meshes.get(&mesh_h).unwrap());
        let render_mode = crate::render_mode::RenderModeState::new(crate::render_mode::RenderMode::CustomGpu, true);
        let zero_place = Placement { origin: Vec3::ZERO, up: Vec3::Z, facing: 0.0, rise: None };

        let dummy_trailer_state = || {
            Trailer::spawn(
                Vec3::ZERO,
                Vec2::X,
                [0.0, -1.8, 0.5],
                [0.0, 1.0, 0.5],
                Vec3::new(0.0, -1.0, 0.5),
                [Vec2::new(-0.75, -1.25), Vec2::new(0.75, -1.25)],
            )
        };

        let bevy_trailer_root = app_world.spawn((Transform::IDENTITY, Visibility::Inherited, TrailerRoot)).id();
        let bevy_truck = app_world
            .spawn((
                Visibility::Hidden,
                ActorView {
                    id: 1,
                    rig: None,
                    parts: Vec::new(),
                    shadow_parts: Vec::new(),
                    dots_active: false,
                    dots_parent_visible: true,
                    last_tint: None,
                    pick_proxy: None,
                    part_states: Vec::new(),
                    shadow_states: Vec::new(),
                    prev: zero_place,
                    cur: zero_place,
                    pose: zero_place,
                    model_matrix: Mat4::IDENTITY,
                    tick: 0,
                    look: Look {
                        trailer: Some(TrailerView {
                            entity: Some(bevy_trailer_root),
                            parts: Vec::new(),
                            part_states: Vec::new(),
                            model_path: "Trailers/GER/GERTrailerArtillery.nif".into(),
                            world_tf: Transform::IDENTITY,
                            visible: true,
                            state: dummy_trailer_state(),
                            running: None,
                            truck_hitch: Vec3::new(0.0, 1.8, 0.5),
                        }),
                        ..Default::default()
                    },
                },
            ))
            .id();

        let mut truck_ps = PartState {
            mesh: mesh_h.clone(),
            material: mat_h.clone(),
            local_tf: Transform::IDENTITY,
            local_visible: true,
            base_flags: dots_flags::ACTOR_DEFAULT,
            slot: None,
        };
        let mut shadow_sp = ShadowPartState {
            mesh: mesh_h.clone(),
            path: vec!["sg".into()],
            local_tf: Transform::IDENTITY,
            local_visible: true,
            slot: None,
        };
        let mut trailer_ps = PartState {
            mesh: mesh_h.clone(),
            material: mat_h.clone(),
            local_tf: Transform::IDENTITY,
            local_visible: true,
            base_flags: dots_flags::ACTOR_DEFAULT,
            slot: None,
        };
        alloc_part_slot(&mut dots, &mut truck_ps, Mat4::IDENTITY, true, None, &meshes, &materials);
        alloc_shadow_slot(&mut dots, &mut shadow_sp, Mat4::IDENTITY, true, &meshes);
        alloc_part_slot(&mut dots, &mut trailer_ps, Mat4::IDENTITY, true, None, &meshes, &materials);
        let truck_slot = truck_ps.slot.unwrap();
        let shadow_slot = shadow_sp.slot.unwrap();
        let trailer_slot = trailer_ps.slot.unwrap();

        let dots_truck = app_world
            .spawn((
                Visibility::Hidden,
                ActorView {
                    id: 2,
                    rig: None,
                    parts: Vec::new(),
                    shadow_parts: Vec::new(),
                    dots_active: true,
                    dots_parent_visible: true,
                    last_tint: None,
                    pick_proxy: None,
                    part_states: vec![truck_ps],
                    shadow_states: vec![shadow_sp],
                    prev: zero_place,
                    cur: zero_place,
                    pose: zero_place,
                    model_matrix: Mat4::IDENTITY,
                    tick: 0,
                    look: Look {
                        trailer: Some(TrailerView {
                            entity: None,
                            parts: Vec::new(),
                            part_states: vec![trailer_ps],
                            model_path: "Trailers/GER/GERTrailerArtillery.nif".into(),
                            world_tf: Transform::IDENTITY,
                            visible: true,
                            state: dummy_trailer_state(),
                            running: None,
                            truck_hitch: Vec3::new(0.0, 1.8, 0.5),
                        }),
                        ..Default::default()
                    },
                },
            ))
            .id();

        let mut actor_map = ActorEntityMap::default();
        actor_map.set(1, bevy_truck);
        actor_map.set(2, dots_truck);
        app_world.insert_resource(ActorTints::default());
        app_world.init_resource::<PendingActors>();
        app_world.insert_resource(actor_map);
        app_world.insert_resource(render_mode);
        app_world.insert_resource(dots);
        app_world.insert_resource(meshes);
        app_world.insert_resource(materials);
        (app_world, [bevy_truck, bevy_trailer_root, dots_truck], [truck_slot, shadow_slot, trailer_slot])
    }

    #[test]
    fn pending_walk_advances_bevy_and_dots_once_per_pose_without_a_battle() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::session::PresentationClock;

        let (mut app, [cpu, _, gpu], _) = truck_views();
        let first = app.get::<ActorView>(gpu).unwrap().part_states[0].mesh.clone();
        let triangle = app.resource::<Assets<Mesh>>().get(&first).unwrap().clone();
        let clip = Arc::new(KfClip::from_decoded(vec![vec![], vec![triangle.clone()], vec![triangle]], 0.15));
        let part = app.spawn((Mesh3d(first.clone()), Transform::IDENTITY, Visibility::Inherited)).id();
        let mut fx = character_fx();
        fx.view.animations[1].at_time.push(crate::effects::data::Fxc { time: 0.01, ..Default::default() });
        let def = Arc::new(CharacterDef::new(&fx));
        let rng = Character::new(def.clone(), 1, 8.0).rng;
        for id in [gpu, cpu] {
            let mut walk = Character::new(def.clone(), 1, 8.0);
            walk.current = Some(def.base[1].clone());
            walk.mode = Mode::Move;
            walk.seq_rate = 2.0;
            walk.ready_frame = Some(0);
            walk.ready_clip = Some(clip.clone());
            walk.walk_sample = Some((8.0, clip.clone()));
            walk.shown = Some(Shown::Kf { anim: def.base[1].clone(), frame: 0, held: None });
            app.entity_mut(id).insert((Transform::IDENTITY, Visibility::Inherited));
            let mut v = app.get_mut::<ActorView>(id).unwrap();
            v.look.trailer = None;
            v.look.character = Some(walk);
            if id == cpu {
                v.parts.push(part);
            }
        }
        app.init_resource::<PresentationClock>();
        app.run_system_once(apply_tints).unwrap();
        assert_eq!(app.resource::<PendingActors>().moving.len(), 2);
        for (alpha, index) in [(0.25, 0), (0.5, 1), (0.75, 1), (1.0, 2), (1.25, 2)] {
            app.resource_mut::<PresentationClock>().alpha = alpha;
            app.run_system_once(interpolate_pending).unwrap();
            for id in [gpu, cpu] {
                let ch = app.get::<ActorView>(id).unwrap().look.character.as_ref().unwrap();
                assert_eq!(ch.ready_frame, Some(index));
                assert!(matches!(&ch.shown, Some(Shown::Kf { frame, .. }) if *frame as usize == index));
                assert_eq!((ch.rng, ch.cues, ch.started), (rng, 0, 8.0));
            }
            let current = &app.get::<Mesh3d>(part).unwrap().0;
            assert_eq!(current, &app.get::<ActorView>(gpu).unwrap().part_states[0].mesh);
            assert!(app.resource::<DotsSceneBridge>().mesh_id(current.id()).is_some());
            assert_eq!(app.resource::<Assets<Mesh>>().len(), 1 + index);
        }
        app.entity_mut(cpu).insert(Visibility::Hidden);
        app.get_mut::<ActorView>(gpu).unwrap().look.culled = true;
        app.run_system_once(apply_tints).unwrap();
        assert!(app.resource::<PendingActors>().moving.is_empty());
    }

    #[test]
    fn camera_reentry_starts_at_the_displayed_pose_on_the_worker_clock() {
        use bevy::camera::{CameraProjection, PerspectiveProjection};

        let (mut app, [cpu, _, gpu], _) = truck_views();
        let at = |x| Placement { origin: Vec3::new(x, 0., 0.), up: Vec3::Z, facing: 0., rise: None };
        let camera = |x| PerspectiveProjection::default()
            .compute_frustum(&GlobalTransform::from_translation(Vec3::new(x, 0., 30.)));
        let near = camera(0.);
        let far = camera(500.);
        for entity in [cpu, gpu] {
            let mut v = app.get_mut::<ActorView>(entity).unwrap();
            v.look.trailer = None;
            v.prev = at(1.);
            v.cur = at(5.);
            v.pose = at(2.);
            v.look.culled = true;
            let (off, entered) = v.full_update_pose(0., Some(0.25), true, Some(&far));
            assert!(!entered && v.look.culled);
            assert_eq!(off.origin.x, 1.);
            let (on, entered) = v.full_update_pose(0., Some(0.25), true, Some(&near));
            assert!(entered && !v.look.culled);
            assert_eq!(on.origin.x, 2.75);
            assert_eq!(v.root_pose(0.25).origin, on.origin);
            assert_eq!(v.root_pose(1.).origin, v.cur.origin);
            v.pose = on;
            let (exit, entered) = v.full_update_pose(0., Some(0.5), true, Some(&far));
            assert!(!entered && v.look.culled);
            assert_eq!(exit.origin, on.origin);
            let (_, entered) = v.full_update_pose(0.3, Some(0.5), false, Some(&near));
            assert!(!entered && v.look.culled, "panning never reveals a fog-hidden actor");
            let (ordinary, entered) = v.full_update_pose(0.5, None, true, Some(&near));
            assert!(entered);
            assert_eq!(ordinary.origin, on.between(at(5.), 0.5).origin);
        }
    }

    #[test]
    fn held_background_does_not_skip_last_worker_sample_or_new_endpoints() {
        let mut pending = PendingActors::default();
        assert_eq!(pending.sample_clocks(1., 0.5, false), (false, false));
        assert_eq!(pending.sample_clocks(1., 0.75, false), (true, false));
        assert_eq!(pending.sample_clocks(1., 1., false), (true, false));
        assert_eq!(pending.sample_clocks(1., 1., false), (true, true));
        assert_eq!(pending.sample_clocks(1., 1., true), (true, false));
        assert_eq!(pending.sample_clocks(0., 1., false), (false, false));
    }

    #[test]
    fn idle_movers_receive_the_first_worker_step_without_reapplying_a_preview() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::session::PresentationClock;

        let (mut app, [cpu, _, gpu], _) = truck_views();
        let mut world = actor_world(Default::default());
        let mut actors = HashMap::new();
        for entity in [cpu, gpu] {
            app.entity_mut(entity).insert((Transform::IDENTITY, Visibility::Inherited));
            let mut view = app.get_mut::<ActorView>(entity).unwrap();
            view.look.trailer = None;
            view.look.mobile = true;
            assert!(view.prev == view.cur);
            let id = world.spawn_actor(0, None, Vec3::X * 4., 0.);
            assert_eq!(id, view.id);
            actors.insert(id, Placement::of(&world, &world.actors[id as usize]));
        }
        app.init_resource::<PresentationClock>();
        app.run_system_once(apply_tints).unwrap();
        assert_eq!(app.resource::<PendingActors>().watched.len(), 2);
        app.resource_mut::<PresentationClock>().frame = Some(MotionFrame { tick: 1, actors, anchors: HashMap::new() });
        // A repeated publication changes the fraction, not the endpoints.
        for alpha in [0.25, 0.5] {
            app.resource_mut::<PresentationClock>().alpha = alpha;
            app.run_system_once(interpolate_pending).unwrap();
            for entity in [cpu, gpu] {
                assert_eq!(app.get::<Transform>(entity).unwrap().translation.x, 4. * alpha);
            }
        }
        world.tick = 1;
        let frame = FullViewFrame {
            world: &world, trailers: &TrailerSamples::default(), fired: &HashMap::new(), frustum: None,
            terrain_changes: 0, alpha: 0., motion: Some(0.75), now: aa_play::DT, log: false,
        };
        let mut q = app.query::<(&mut ActorView, &mut Transform)>();
        for (mut view, mut transform) in q.iter_mut(&mut app) {
            let actor = &world.actors[view.id as usize];
            frame.prepare(&mut view, &mut transform, actor, true, false, false, 0.);
            assert_eq!(transform.translation.x, 3.);
            assert_eq!(view.look.preview_tick, None);
        }
    }

    #[test]
    fn buffered_walk_time_is_continuous_when_the_world_catches_up() {
        assert_eq!(walk_progress(99.25, 100), 0.25);
        for displayed in [100.25, 100.5, 101.75, 102.5] {
            let at = |tick| animation_time(tick as f32 * aa_play::DT, walk_progress(displayed, tick));
            assert_eq!(at(100), at(104));
            assert_eq!(at(104), (displayed as f32 + 1.) * aa_play::DT);
        }
    }

    #[test]
    fn intermediate_steps_start_at_the_displayed_pose_for_both_renderers() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::session::PresentationClock;
        let (mut app, [cpu, _, gpu], _) = truck_views();
        let p = Placement { origin: Vec3::ZERO, up: Vec3::Z, facing: 0.0, rise: None };
        let at = |x| Placement { origin: Vec3::new(x, 0., 0.), ..p };
        let mut actors = HashMap::new();
        for entity in [cpu, gpu] {
            app.entity_mut(entity).insert((Transform::IDENTITY, Visibility::Inherited));
            let mut v = app.get_mut::<ActorView>(entity).unwrap();
            v.look.trailer = None;
            v.look.culled = false;
            v.prev = p;
            v.cur = at(2.);
            v.pose = at(1.);
            v.model_matrix = v.pose.matrix();
            actors.insert(v.id, at(3.));
        }
        app.init_resource::<PresentationClock>();
        app.run_system_once(apply_tints).unwrap();
        assert_eq!(app.resource::<PendingActors>().watched.len(), 2);
        let mut c = app.resource_mut::<PresentationClock>();
        c.alpha = 0.25;
        c.frame = Some(MotionFrame { tick: 2, actors, anchors: HashMap::new() });
        app.run_system_once(interpolate_pending).unwrap();
        for entity in [cpu, gpu] {
            let v = app.get::<ActorView>(entity).unwrap();
            assert_eq!(v.pose.origin.x, 1.5);
            assert_eq!(v.tick, 0);
            assert_eq!(app.get::<Transform>(entity).unwrap().translation.x, 1.5);
        }
    }

    #[test]
    fn pending_frames_interpolate_both_renderers_and_keep_the_hitch_attached_without_a_battle() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::dots::buffers::GpuInstance;
        use crate::session::PresentationClock;

        let (mut app, [truck, trailer, gpu_truck], [body_slot, shadow_slot, trailer_slot]) = truck_views();
        let from = Placement { origin: Vec3::ZERO, up: Vec3::Z, facing: -0.1, rise: None };
        let to = Placement { origin: Vec3::new(4.0, 1.0, 0.0), facing: 0.1, ..from };
        for id in [truck, gpu_truck] {
            app.entity_mut(id).insert((view::render_transform(from.matrix()), Visibility::Inherited));
            let mut v = app.get_mut::<ActorView>(id).unwrap();
            v.prev = from;
            v.cur = to;
            v.pose = from;
            v.model_matrix = from.matrix();
            let t = v.look.trailer.as_mut().unwrap();
            t.state.seed(from.matrix().transform_point3(t.truck_hitch), Vec2::from_angle(from.facing), None, |_| 0.0);
            t.state.advance(to.matrix().transform_point3(t.truck_hitch), Vec2::from_angle(to.facing), |_| 0.0);
        }
        app.init_resource::<PresentationClock>();
        app.run_system_once(apply_tints).unwrap();
        assert_eq!(app.resource::<PendingActors>().animated.len(), 2);
        assert!(app.resource::<PendingActors>().animated_held.is_empty());
        for alpha in [0.25_f32, 0.5, 0.75, 1.0, 1.25] {
            app.resource_mut::<PresentationClock>().alpha = alpha;
            app.run_system_once(interpolate_pending).unwrap();
            let expected = from.between(to, alpha.min(1.0));
            let body = view::render_transform(expected.matrix());
            assert_eq!(*app.get::<Transform>(truck).unwrap(), body);
            assert_eq!(*app.get::<Transform>(gpu_truck).unwrap(), body);
            for id in [truck, gpu_truck] {
                let v = app.get::<ActorView>(id).unwrap();
                assert!(v.prev == from && v.cur == to && v.pose == expected);
                let t = v.look.trailer.as_ref().unwrap();
                let hitch = v.model_matrix.transform_point3(t.truck_hitch);
                assert!(hitch.distance(t.state.matrix().transform_point3(t.state.hitch)) < 1e-5);
                assert_eq!(*app.get::<Transform>(trailer).unwrap(), t.world_tf);
            }
            let delta = app.resource_mut::<DotsSceneBridge>().take_delta(true, true);
            let all = delta.fallback_all_instances.unwrap();
            for (slot, tf) in [(body_slot, body), (shadow_slot, body), (trailer_slot, *app.get::<Transform>(trailer).unwrap())] {
                let instance = &all[slot.0 as usize];
                assert_eq!((instance.world_row0, instance.world_row1, instance.world_row2), GpuInstance::rows_from_mat4(tf.to_matrix()));
            }
            if alpha > 1.0 {
                assert_eq!(delta.dirty_slot_count, 0, "waiting at the last completed pose");
            }
        }
    }

    #[test]
    fn pending_frames_skip_hidden_roots_but_keep_banner_positions_and_off_camera_shadows() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::dots::buffers::GpuInstance;
        use crate::session::PresentationClock;

        let (mut app, [truck, _, gpu_truck], [body, shadow, _]) = truck_views();
        let from = Placement { origin: Vec3::new(10.0, 7.0, 3.0), up: Vec3::Z, facing: 0.75, rise: Some(0.125) };
        let to = Placement { origin: Vec3::new(12.0, 0.0, 5.0), ..from };
        for id in [truck, gpu_truck] {
            app.entity_mut(id).insert(view::render_transform(from.matrix()));
            let mut v = app.get_mut::<ActorView>(id).unwrap();
            v.prev = from;
            v.cur = to;
            v.pose = from;
            v.model_matrix = from.matrix();
            v.look.culled = true;
            v.look.trailer = None;
        }
        app.init_resource::<PresentationClock>();
        app.resource_mut::<PresentationClock>().alpha = 0.5;
        app.run_system_once(apply_tints).unwrap();
        assert!(app.resource::<PendingActors>().moving.is_empty());
        app.run_system_once(interpolate_pending).unwrap();
        let half = from.between(to, 0.5);
        for id in [truck, gpu_truck] {
            let v = app.get::<ActorView>(id).unwrap();
            let tf = app.get::<Transform>(id).unwrap();
            assert_eq!(*tf, view::render_transform(from.matrix()));
            assert_eq!(v.presentation_position(tf, &Visibility::Hidden, 0.5), to_render(half.origin));
            app.entity_mut(id).insert(Visibility::Inherited);
        }
        // Reusing the same alpha after a new Update must still sample the
        // newly visible roots. Their camera frustum status hasn't changed.
        app.run_system_once(apply_tints).unwrap();
        assert_eq!(app.resource::<PendingActors>().moving.len(), 2);
        assert!(app.resource::<PendingActors>().moving_in_view.is_empty());
        for alpha in [0.5, 1.0, 1.0] {
            app.resource_mut::<PresentationClock>().alpha = alpha;
            app.run_system_once(interpolate_pending).unwrap();
            let expected = from.between(to, alpha).matrix();
            let tf = view::render_transform(expected);
            for id in [truck, gpu_truck] {
                assert_eq!(app.get::<ActorView>(id).unwrap().model_matrix, expected);
                assert_eq!(*app.get::<Transform>(id).unwrap(), tf);
            }
            let all = app.resource_mut::<DotsSceneBridge>().take_delta(true, true).fallback_all_instances.unwrap();
            for slot in [body, shadow] {
                let i = &all[slot.0 as usize];
                assert_eq!((i.world_row0, i.world_row1, i.world_row2), GpuInstance::rows_from_mat4(tf.to_matrix()));
            }
        }
    }

    #[test]
    fn pending_frames_turn_a_stationary_turret_and_its_shadow_from_the_last_tick() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::dots::buffers::GpuInstance;
        use crate::session::PresentationClock;

        let (mut app, [truck, _, gpu_truck], [gun_slot, shadow_slot, _]) = truck_views();
        let mut info = view::ModelInfo::default();
        info.parts.push(view::PartInfo { path: vec!["gun".into()], ..Default::default() });
        info.nodes.insert("gun".into(), view::NodeBind { pivot: Mat4::IDENTITY, r0: Mat3::IDENTITY, global: Mat4::IDENTITY });
        let gun = app.spawn((Mesh3d::default(), Transform::IDENTITY, Visibility::Inherited)).id();
        let shadow = app.spawn((Mesh3d::default(), Transform::IDENTITY, Visibility::Inherited)).id();
        for id in [truck, gpu_truck] {
            app.entity_mut(id).insert((Transform::IDENTITY, Visibility::Inherited));
            let mut v = app.get_mut::<ActorView>(id).unwrap();
            v.look.trailer = None;
            if v.dots_active {
                v.shadow_states[0].path = vec!["gun".into()];
            } else {
                v.parts.push(gun);
                v.shadow_parts.push((shadow, vec!["gun".into()]));
            }
            v.tick = 22;
            let mut mount = view::TurretView::new(&info, "gun").unwrap();
            mount.sample_turn(21, 0.0, 1.0);
            mount.shown = mount.sample_turn(22, 1.0, 0.0);
            v.look.turrets.push(Some(TurretMotion {
                mount,
                yaw: 1.0,
                target: Some(Vec3::Z * 10.0),
                def: Some(aa_play::data::TurretDef { pitch_rate: 2.0, pitch_max: 1.0, ..Default::default() }),
            }));
        }
        app.init_resource::<PresentationClock>();
        app.run_system_once(apply_tints).unwrap();
        app.resource_mut::<PresentationClock>().delta_seconds = 0.01;
        // A repeated background fraction still advances turret pitch.
        for (alpha, pitch) in [(0.25, 0.02), (0.75, 0.04), (0.75, 0.06)] {
            app.resource_mut::<PresentationClock>().alpha = alpha;
            app.run_system_once(interpolate_pending).unwrap();
            let v = app.get::<ActorView>(truck).unwrap();
            let mount = &v.look.turrets[0].as_ref().unwrap().mount;
            assert_eq!(mount.shown, alpha);
            assert!((mount.shown_pitch - pitch).abs() < 1e-6);
            let tf = mount.transform(alpha, mount.shown_pitch);
            assert_eq!(*app.get::<Transform>(gun).unwrap(), tf);
            assert_eq!(*app.get::<Transform>(shadow).unwrap(), tf);
            assert_eq!(app.get::<ActorView>(gpu_truck).unwrap().turret_pose(0), Some(tf.to_matrix()));
            let all = app.resource_mut::<DotsSceneBridge>().take_delta(true, true).fallback_all_instances.unwrap();
            for slot in [gun_slot, shadow_slot] {
                let instance = &all[slot.0 as usize];
                assert_eq!((instance.world_row0, instance.world_row1, instance.world_row2), GpuInstance::rows_from_mat4(tf.to_matrix()));
            }
        }
    }

    #[test]
    fn trailer_fog_visibility_and_shadow_sync_has_zero_leaks_in_bevy_and_dots() {
        use bevy::ecs::system::RunSystemOnce;

        let (mut app_world, [bevy_truck, bevy_trailer_root, _], [truck_slot, shadow_slot, trailer_slot]) = truck_views();
        app_world.run_system_once(apply_tints).unwrap();

        assert_eq!(*app_world.get::<Visibility>(bevy_trailer_root).unwrap(), Visibility::Hidden);
        let delta = app_world.resource_mut::<DotsSceneBridge>().take_delta(true, true);
        let all = delta.fallback_all_instances.expect("fallback instances");
        assert_eq!(all[truck_slot.0 as usize].flags & dots_flags::VISIBLE, 0);
        assert_eq!(all[shadow_slot.0 as usize].flags & dots_flags::VISIBLE, 0);
        assert_eq!(all[trailer_slot.0 as usize].flags & dots_flags::VISIBLE, 0);

        *app_world.get_mut::<Visibility>(bevy_truck).unwrap() = Visibility::Inherited;
        app_world.run_system_once(apply_tints).unwrap();
        assert_eq!(*app_world.get::<Visibility>(bevy_trailer_root).unwrap(), Visibility::Inherited);

        app_world.get_mut::<ActorView>(bevy_truck).unwrap().look.trailer.as_mut().unwrap().visible = false;
        app_world.run_system_once(apply_tints).unwrap();
        assert_eq!(*app_world.get::<Visibility>(bevy_trailer_root).unwrap(), Visibility::Hidden);
    }

    #[test]
    fn all_shipped_towing_trucks_resolve_trailer_models_and_hitch_nodes() {
        let Some(root) = std::env::var_os("AA_GAME_ROOT").map(PathBuf::from) else {
            eprintln!("towing trailer audit skipped: no AA_GAME_ROOT");
            return;
        };
        let data_dir = root.join("reconstruction/assets/original/Data");
        if !data_dir.is_dir() {
            return;
        }
        let game_data = aa_play::GameData::load(&root).expect("load GameData");
        let ids: Vec<String> = game_data.defs.iter().map(|d| d.id.clone()).collect();
        let mut sources = aa_play::data::Sources::open(&root).expect("open Sources");
        let catalog = aa_rules::actors::ActorCatalog::load_v14(&mut sources.files).expect("load ActorCatalog");
        let tables = crate::effects::data::extract(&catalog, &ids);
        let mut towing = 0usize;
        for (actor_id, fx) in &tables.actors {
            let Some(tid) = fx.view.trailer.as_ref() else { continue };
            towing += 1;
            assert!(fx.view.hitch.is_some(), "towing truck {actor_id} missing TrailerHitch");
            let tfx = tables.actors.get(tid).unwrap_or_else(|| panic!("towing truck {actor_id} missing trailer def {tid}"));
            let prefix = tfx.resource_prefix.as_ref().unwrap_or_else(|| panic!("trailer {tid} missing resource_prefix"));
            let nif_path = format!("{prefix}.nif");
            assert!(
                crate::effects::bones::find_file(&data_dir, &nif_path).is_some(),
                "towing truck {actor_id} trailer NIF missing on disk: {nif_path}"
            );
        }
        eprintln!("towed trailer audit: {towing} towing trucks verified with authentic hitch + trailer NIF models");
        assert!(towing >= 40, "expected >= 40 towing trucks across 5 nations, found {towing}");
    }
}
