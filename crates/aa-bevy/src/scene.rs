//! Battle scene drawing: the original map, terrain layers, placed objects and
//! animation rigs from the user's install. Owner: lead (battle renderer).
//! The display-only HQ, soldiers and tank of the Development 12 test stay
//! until the aa-play world draws real units.
use crate::{camera, session, terrain, textures, units, water};

use aa_animation::AnimatedAsset;
use aa_parity::playback::FilmPlayer;
use aa_assets::{AssetStore, HeightMode, PreparedModel, PreparedScene};
use anyhow::{Context as ContextExt, Result};
use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::mesh::{Indices, PrimitiveTopology};
use crate::look::{self, OriginalMaterial};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, Face, ShaderType};
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use bevy::shader::{Shader, ShaderRef};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use textures::Kind;
use std::sync::Mutex;

mod breakables;
pub(crate) mod ground_shadow;
mod wind;
use breakables::clear_doodads;

pub const TITLE: &str = "OpenAllies - Development 49";
/// Team colours mixed into team-masked textures: the direct start's player
/// colour when the kingdom colour table is missing (display choice), and
/// the replacement colour of a thing without a kingdom colour: AVar 30
/// ReplacementColorDefault = 1,1,1 (Data/AVars.tgi; Game/kingdom_colors.tgi
/// lists the same white "default" last, for the code).
pub const PLAYER_TEAM: [u8; 3] = [178, 34, 30];
pub const NEUTRAL_TEAM: [u8; 3] = [255, 255, 255];


#[derive(Clone)]
struct Args {
    assets: PathBuf,
    rigs: PathBuf,
    map: String,
    shot: Option<(PathBuf, f32)>,
    focus: Option<Vec2>,
}

fn non_empty_env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn launcher_settings_game_root() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let raw = aa_updater::LauncherSettings::load(&exe_dir).game_root?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    Some(if path.is_relative() { exe_dir.join(path) } else { path })
}

fn path_under_root(root: &std::path::Path, rel: &str) -> Option<PathBuf> {
    let direct = root.join(rel);
    if direct.exists() {
        return Some(direct);
    }
    if rel.starts_with("assets-cache/") {
        let workspace = root.join("rust-rebuild").join(rel);
        if workspace.exists() {
            return Some(workspace);
        }
    }
    None
}

pub(crate) fn resolve_rel_with(
    rel: &str,
    oa_game_root: Option<&std::path::Path>,
    aa_game_root: Option<&std::path::Path>,
    search_starts: &[PathBuf],
    settings_game_root: Option<&std::path::Path>,
) -> Option<PathBuf> {
    if let Some(root) = oa_game_root
        && let Some(found) = path_under_root(root, rel)
    {
        return Some(found);
    }
    if let Some(root) = aa_game_root
        && let Some(found) = path_under_root(root, rel)
    {
        return Some(found);
    }
    if let Some(found) = search_starts
        .iter()
        .flat_map(|s| s.ancestors())
        .map(|a| a.join(rel))
        .find(|p| p.exists())
    {
        return Some(found);
    }
    if let Some(root) = settings_game_root
        && let Some(found) = path_under_root(root, rel)
    {
        return Some(found);
    }
    None
}

pub(crate) fn resolve_game_path(rel: &str) -> Option<PathBuf> {
    let mut starts = vec![];
    if let Ok(exe) = std::env::current_exe() {
        starts.push(exe);
    }
    if let Ok(cwd) = std::env::current_dir() {
        starts.push(cwd);
    }
    let oa = non_empty_env_path("OA_GAME_ROOT");
    let aa = non_empty_env_path("AA_GAME_ROOT");
    let settings = launcher_settings_game_root();
    resolve_rel_with(rel, oa.as_deref(), aa.as_deref(), &starts, settings.as_deref())
}

fn parse_args() -> Result<Args> {
    let mut argv = std::env::args().skip(1).peekable();
    let (mut assets, mut rigs, mut map, mut shot, mut focus) = (None, None, "(2v2)Berlin".to_owned(), None, None);
    while let Some(a) = argv.next() {
        let mut value = || argv.next().with_context(|| format!("{a} needs a value"));
        match a.as_str() {
            "--assets" => assets = Some(PathBuf::from(value()?)),
            "--rigs" => rigs = Some(PathBuf::from(value()?)),
            "--map" => map = value()?,
            "--screenshot" => {
                let path = PathBuf::from(value()?);
                let seconds: f32 = value()?.parse()?;
                shot = Some((path, seconds));
            }
            "--focus" => {
                let x: f32 = value()?.parse()?;
                let y: f32 = value()?.parse()?;
                focus = Some(Vec2::new(x, y));
            }
            "--perf" => {
                let _ = value()?;
            }
            "--mcp" => {
                if argv.peek().is_some_and(|next| !next.starts_with('-')) {
                    let _ = argv.next();
                }
            }
            "--dev" => {}
            other if other.starts_with("--perf=") || other.starts_with("--mcp=") => {}
            other => anyhow::bail!("unknown argument {other}"),
        }
    }
    let assets = match assets.or_else(|| non_empty_env_path("AA_RECONSTRUCTION")) {
        Some(a) => a,
        None => resolve_game_path("reconstruction/assets/converted")
            .and_then(|p| p.parent()?.parent().map(PathBuf::from))
            .context("the reconstruction folder (original converted assets) was not found; pass --assets")?,
    };
    let rigs = match rigs.or_else(|| non_empty_env_path("AA_RIGS")) {
        Some(r) => r,
        None => resolve_game_path("assets-cache/animation/RUSInfantry.rig.json")
            .and_then(|p| p.parent().map(PathBuf::from))
            .context("assets-cache/animation was not found; pass --rigs")?,
    };
    Ok(Args { assets, rigs, map, shot, focus })
}

/// Everything decoded before the window opens.
#[derive(Resource)]
pub(crate) struct Loaded {
    store: Arc<AssetStore>,
    /// CPU-only actor library. Opening the rig index belongs on the loader.
    library: Option<crate::battle_view::Library>,
    /// Native height at each grid corner, in row order for camera::Ground.
    corners: Vec<f32>,
    scene: PreparedScene,
    /// Scene instance and world placement indices of the visible scenery.
    scenery: Vec<(usize, usize)>,
    /// The generator's game map for a random map (an original map loads its own).
    game_map: Option<aa_play::GameMap>,
    terrain: Vec<terrain::Draw>,
    /// The terrain's water, until `prepare_scene` draws it.
    water: Option<water::Water>,
    images: Option<Vec<((String, Kind), Image)>>,
    surface_maps: Vec<((String, Kind), Image)>,
    failures: Vec<String>,
    hq_at: Vec2,
    focus: Option<Vec2>,
    seconds: f32,
    /// The battle world (aa-play) for this map and setup.
    world: Option<aa_play::World>,
    /// The film being played on that world.
    film: Option<FilmPlayer>,
    /// A verified, resumable local game already has a running decree stream.
    resumed: Option<ResumedBattle>,
    /// The battle's sun: the map's saved SUN chunk, or the SVars sun of a
    /// new (random) world.
    sun: look::SceneSun,
    /// Every thing's View shadow type (0x49DC40).
    shadows: Option<Arc<crate::preload::ShadowTypes>>,
}

fn resolve_ci_segments(base: &std::path::Path, segments: &[&str]) -> Option<PathBuf> {
    let mut cur = base.to_path_buf();
    for &seg in segments {
        let direct = cur.join(seg);
        if direct.exists() {
            cur = direct;
            continue;
        }
        let matched = std::fs::read_dir(&cur)
            .ok()?
            .flatten()
            .find(|e| e.file_name().to_str().is_some_and(|n| n.eq_ignore_ascii_case(seg)))?;
        cur = matched.path();
    }
    Some(cur)
}

fn find_map_rmp(reconstruction: &std::path::Path, id: &str) -> Option<PathBuf> {
    let maps = resolve_ci_segments(reconstruction, &["assets", "original", "Data", "Maps"])?;
    if let Some(exact) = ["RMP", "rmp"]
        .iter()
        .map(|ext| maps.join(format!("{id}.{ext}")))
        .find(|p| p.is_file())
    {
        return Some(exact);
    }
    let target = format!("{id}.rmp");
    std::fs::read_dir(&maps)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(&target))
        })
}

/// The saved Sun of an original map file (`<reconstruction>/assets/original/
/// Data/Maps/<id>.RMP`, chunk "SUN"), if the file has one.
fn map_sun(reconstruction: &std::path::Path, id: &str) -> Option<look::SceneSun> {
    let path = find_map_rmp(reconstruction, id)?;
    file_sun(&path)
}

/// The saved Sun of a map or saved game file, chunk "SUN".
fn file_sun(path: &std::path::Path) -> Option<look::SceneSun> {
    bytes_sun(std::fs::read(path).ok()?)
}

/// The saved Sun of a map file's bytes, chunk "SUN".
fn bytes_sun(bytes: Vec<u8>) -> Option<look::SceneSun> {
    let archive = aa_mapworld::MapArchive::from_bytes(bytes).ok()?;
    let chunk = archive.decode_chunk("SUN", 1 << 16).ok()?;
    look::SceneSun::from_map_chunk(&chunk.bytes)
}

/// `KKC_GWorld::StartMission` 0x4FDCE0: a Sun world rule away from its default
/// sets the sun's colours (0x48D500 finds `Data/Sun/<ids>`, 0x4EDB10 with no
/// transition); at its default the map's or the SVars' sun stays. The rule is
/// its EnumValue IDS or, in a film's header, its value index (0x512420). Returns
/// the Sun's IDS when it applies, for the world's own Sun (`set_rule_sun`).
fn apply_sun_rule(sun: &mut look::SceneSun, reconstruction: &std::path::Path, ids: Option<&str>, index: Option<u32>) -> Option<String> {
    let data = aa_ui::fs::DataRoot::expanded(reconstruction);
    let rules = crate::ui::datafile::load(&data, "Game/world_rules_aa.tgi");
    let rule = rules.iter().find(|n| n.name.eq_ignore_ascii_case("WorldRule") && n.get("ids").is_some_and(|i| i.eq_ignore_ascii_case("Sun")))?;
    let values: Vec<&str> = rule.children_named("EnumValue").filter_map(|v| v.get("ids")).collect();
    let chosen = ids.or_else(|| values.get(index? as usize).copied());
    let chosen = chosen.filter(|c| !rule.get("default").is_some_and(|d| d.eq_ignore_ascii_case(c)))?;
    let file = crate::ui::datafile::load(&data, &format!("Sun/{chosen}.tgi"));
    let Some(found) = file.iter().find(|n| n.name.eq_ignore_ascii_case("Sun")) else {
        warn!("World rule specified sun '{chosen}' no found - using default");
        return None;
    };
    let triple = |key: &str, into: &mut [f32; 3]| {
        let parts: Vec<f32> = found.get(key).map(|v| v.split(',').filter_map(|p| p.trim().parse().ok()).collect()).unwrap_or_default();
        if let [a, b, c] = parts[..] {
            *into = [a, b, c];
        }
    };
    triple("Diffuse", &mut sun.diffuse);
    triple("Ambient", &mut sun.ambient);
    triple("Specular", &mut sun.specular);
    Some(chosen.to_owned())
}

fn model(store: &AssetStore, path: &str) -> Result<PreparedModel> {
    Ok(store.load_model(path)?.prepare()?)
}

pub fn kind(m: &aa_assets::Material, team: [u8; 3]) -> Kind {
    if m.team_color_mask { Kind::Team(team) } else { Kind::Color }
}

/// Where the battle map comes from.
#[derive(Clone)]
enum MapSource {
    /// An original map, e.g. "(2v2)Berlin".
    File(String),
    /// The original random map generator with the setup screen's options.
    Random(aa_play::mapgen::RandomMapParams),
    /// A random-map film: the generator's run its world's map comes from.
    Generated(Box<aa_play::mapgen::GeneratedMap>),
}

/// A generated map as a scene: its terrain plus every scenery model.
fn generated_scene(store: &AssetStore, mut generated: aa_play::mapgen::GeneratedMap) -> Result<PreparedScene> {
    // A map file's own palette names ids `Data/translate.tgi` renames.
    store.fill_palette(&mut generated.terrain);
    let terrain = generated.terrain.prepare(HeightMode::NativeConditional)?;
    // Every distinct scenery model, read and prepared in parallel.
    let mut unique: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for g in &generated.scenery {
        if let Some(model) = &g.model {
            unique.entry(model.replace('\\', "/").to_lowercase()).or_insert_with(|| model.clone());
        }
    }
    let loaded: Vec<(String, String, Result<aa_assets::PreparedModel>)> = {
        use rayon::prelude::*;
        unique
            .into_par_iter()
            .map(|(key, model)| {
                let prepared = store.load_model(&model).map_err(anyhow::Error::from).and_then(|m| m.prepare().map_err(anyhow::Error::from));
                (key, model, prepared)
            })
            .collect()
    };
    let mut models = std::collections::BTreeMap::new();
    let mut warnings = Vec::new();
    for (key, model, prepared) in loaded {
        match prepared {
            Ok(m) => {
                models.insert(key, m);
            }
            Err(e) => warnings.push(aa_assets::AssetWarning { source: model, message: format!("{e:#}") }),
        }
    }
    let mut instances = Vec::new();
    for (i, g) in generated.scenery.iter().enumerate() {
        let Some(model) = &g.model else { continue };
        let key = model.replace('\\', "/").to_lowercase();
        if !models.contains_key(&key) {
            continue;
        }
        instances.push(aa_assets::PreparedInstance {
            source_index: i,
            instance_id: i as u32,
            thing_id: g.thing_id.clone(),
            position: aa_assets::native_to_render(g.position),
            yaw_radians: g.yaw,
            scale: g.scale,
            model_key: Some(key),
        });
    }
    let placements = aa_assets::PlacementMap {
        id: "random".into(),
        source: "generated".into(),
        expected_records: 0,
        actors: Vec::new(),
        types: std::collections::BTreeMap::new(),
        errors: Vec::new(),
        limitations: Vec::new(),
    };
    Ok(PreparedScene { map: aa_assets::MapAsset { terrain: generated.terrain, placements }, terrain, instances, models, warnings })
}

/// Direct start without the menus: you as Russia against a German computer
/// player on the first two start locations, original kingdom colours.
fn default_setup(map_id: &str, data: &aa_play::GameData) -> aa_play::SkirmishSetup {
    let colour = |i: usize, fallback: [u8; 3]| {
        data.kingdom_colors.get(i).map_or(fallback, |(_, c)| [(c[0] * 255.0).round() as u8, (c[1] * 255.0).round() as u8, (c[2] * 255.0).round() as u8])
    };
    aa_play::SkirmishSetup {
        map_id: map_id.to_owned(),
        players: vec![
            aa_play::PlayerSetup { name: "Player".into(), nation: "rus".into(), team: 0, color: colour(0, PLAYER_TEAM), controller: aa_play::Controller::Human, start: 0 },
            aa_play::PlayerSetup { name: "Computer".into(), nation: "ger".into(), team: 1, color: colour(1, NEUTRAL_TEAM), controller: aa_play::Controller::Computer(1), start: 1 },
        ],
        starting_resources: None,
        seed: 1,
    }
}

/// Loading step timings in the log (`load step <name>: <ms>`).
struct Steps(Instant);
impl Steps {
    fn mark(&mut self, name: &str) {
        info!("load step {name}: {:.0} ms", self.0.elapsed().as_secs_f64() * 1000.0);
        self.0 = Instant::now();
    }
}

/// Both authored and generated scenes use NativeConditional. TerrainMap::prepare
/// already evaluated native_height_at_grid for the entire lattice, including
/// the outside row and column. Each cell stores those four f32 heights in
/// (x, y), (x+1, y), (x, y+1), (x+1, y+1) order.
fn ground_corners(terrain: &aa_assets::PreparedTerrain) -> Vec<f32> {
    debug_assert_eq!(terrain.height_mode, HeightMode::NativeConditional);
    let (w, h) = (terrain.width as usize, terrain.height as usize);
    let mut corners = Vec::with_capacity((w + 1) * (h + 1));
    for y in 0..=h {
        let start = y.min(h - 1) * w * 4;
        let row = &terrain.vertices[start..start + w * 4];
        let left = if y == h { 2 } else { 0 };
        corners.extend(row.chunks_exact(4).map(|cell| cell[left].position[1]));
        corners.push(row[(w - 1) * 4 + left + 1].position[1]);
    }
    corners
}

#[allow(clippy::too_many_arguments)]
fn load(args: &Args, source: MapSource, setup: Option<aa_play::SkirmishSetup>, profiles: Vec<(usize, String)>, factions: Vec<(usize, Option<String>)>, film: Option<(aa_play::World, FilmPlayer)>, sun_rule: Option<String>) -> Result<Loaded> {
    let start = Instant::now();
    let mut steps = Steps(Instant::now());
    let store = crate::preload::store(&args.assets)?;
    steps.mark("asset store");
    let root = args.assets.parent().context("the install root above the reconstruction folder")?;
    let mut map_id = None;
    let mut random_generals = None;
    // A map of the work depot (one a LAN host sent, or one placed in the
    // profile's data): the resource lookup 0x59F570 finds it before the game's
    // own, and its world and scene come from the file, as a saved game's do.
    let mut depot_file = None;
    let (scene, game_map) = match source {
        MapSource::File(id) => {
            let scene = match crate::ui::gamedata::depot_map(&id) {
                Some(bytes) => {
                    info!("map {id}: the work depot's file ({} bytes)", bytes.len());
                    depot_file = Some(bytes);
                    None
                }
                None => Some(store.load_scene(&id, HeightMode::NativeConditional)?),
            };
            map_id = Some(id);
            (scene, None)
        }
        MapSource::Random(params) => {
            session::set_load_status("app_status_generating_map");
            // The battle starts as a film of it starts (0x513410): the creator's
            // lists, the kingdoms' picks on the world stream, then the generator.
            let maps = crate::preload::random_maps(root)?;
            let generated = match &setup {
                Some(setup) => {
                    let data = crate::preload::game_data(root)?;
                    let battle = aa_parity::recording::random_battle(&maps, &data, &params, setup, &factions)?;
                    random_generals = Some(battle.generals);
                    battle.generated
                }
                None => maps.generate(&params)?,
            };
            let map = generated.map.clone();
            let scene = generated_scene(&store, generated)?;
            session::set_load_status("app_status_verifying_map");
            (Some(scene), Some(map))
        }
        MapSource::Generated(generated) => {
            session::set_load_status("app_status_verifying_map");
            (Some(generated_scene(&store, *generated)?), None)
        }
    };
    steps.mark("map scene");
    let (mut world, film) = match film {
        // The film's own world (0x5A3980 made it from the film's map).
        Some((world, player)) => {
            session::set_load_status("app_status_loading_objects");
            (world, Some(player))
        }
        None => {
            // The battle world from the original rules and map.
            let data = crate::preload::game_data(root)?;
            steps.mark("game data");
            let random_map = game_map.is_some();
            let map_id = map_id.clone().unwrap_or_else(|| "random".to_owned());
            let world_map = match (&game_map, &depot_file) {
                (Some(m), _) => m.clone(),
                // The name the file gives itself, in its own text table.
                (None, Some(bytes)) => {
                    let name = aa_parity::film::read_header(bytes.clone()).ok().and_then(|h| {
                        let key = String::from_utf16_lossy(&h.header.map_header.name_key);
                        (!key.is_empty()).then(|| h.map_string(&key))
                    });
                    aa_play::GameMap::load_file(&map_id, bytes.clone(), &data, name)?
                }
                (None, None) => aa_play::GameMap::load_with(root, &map_id, &data)?,
            };
            steps.mark("game map");
            let setup = setup.unwrap_or_else(|| default_setup(&map_id, &data));
            session::set_load_status("app_status_loading_objects");
            // WorldParameters 0x50E8B0 draws the general of a kingdom staging left open,
            // during the map's restore (a film's replay draws the same way).
            let chosen = |i: usize| factions.iter().any(|(p, f)| *p == i && f.is_some());
            let picks: Vec<aa_play::creation::StartPick> =
                (0..setup.players.len()).map(|i| aa_play::creation::StartPick { random_nation: false, random_general: !random_map && !chosen(i) }).collect();
            let resources = data.resources.len();
            let mut world = aa_play::World::new_skirmish_with(data, Arc::new(world_map), &setup, &picks)?;
            // A random map's creator drew its picks before the generator.
            for (k, general) in random_generals.into_iter().flatten().enumerate() {
                if general.is_some() {
                    world.books.kingdom_mut(k as u32, resources).general = general;
                }
            }
            // The film tables, on this thread rather than in the battle's first frame.
            if let Err(e) = crate::preload::registries(root) {
                warn!("film registries: {e:#}");
            }
            if let Err(e) = crate::preload::film(root) {
                warn!("film metadata: {e:#}");
            }
            steps.mark("new skirmish");
            // The original computer players (Data/SAI profiles); cached after the first load.
            aa_play::ai::attach(&mut world, crate::preload::ai_data(root)?);
            // KKC_SAI seeds its RNG once from a millisecond clock (0x7A0AA0), so no two games
            // play alike. The launch seed varies the same way and is the same on every LAN node.
            aa_play::ai::set_seed(&mut world, setup.seed as u32);
            steps.mark("ai data");
            // The generals the setup screen chose for the computer slots (kingdom id = player index).
            for (player, profile) in &profiles {
                aa_play::ai::set_profile(&mut world, *player as u32, profile);
            }
            // The generals' special operations (Data/Generals; each kingdom's general
            // is set at battle start, ui/abilities.rs). Appended by the combat owner.
            match crate::preload::generals(root) {
                Ok(g) => aa_play::special_ops::attach(&mut world, g),
                Err(e) => warn!("generals: {e:#}"),
            }
            steps.mark("generals");
            (world, None)
        }
    };
    // A depot map's battlefield: its own terrain and the things its world left
    // as scenery (`RandomMapData::scene_of_file`, as for a saved game's film).
    let mut depot_sun = None;
    let from_depot = depot_file.is_some();
    let mut scene = match (scene, depot_file.take()) {
        (Some(scene), _) => scene,
        (None, Some(bytes)) => {
            depot_sun = Some(bytes_sun(bytes.clone()));
            let rmg = crate::preload::random_maps(root)?;
            let generated = rmg.scene_of_file(&world.map, bytes, &world.books.scenery)?;
            generated_scene(&store, generated)?
        }
        (None, None) => anyhow::bail!("no scene for the battle map"),
    };
    steps.mark("depot scene");
    // A crushed fence or hedge has its own authored mesh. Load it alongside
    // the standing models so it receives the same corrections and textures.
    breakables::load_aspects(&world, &store, &mut scene);
    // The audited original-NIF corrections (shadow helpers, team colour
    // flags, alpha states), exactly as the wgpu client applies them.
    let fixes = crate::preload::fixes(&args.assets)?;
    {
        use rayon::prelude::*;
        scene.models.par_iter_mut().for_each(|(key, model)| {
            if let Err(e) = fixes.apply(&store, model) {
                eprintln!("model fixes {key}: {e:#}");
            }
        });
    }
    steps.mark("model fixes");
    let terrain = terrain::build(&scene.map.terrain, &scene.terrain)?;
    steps.mark("terrain layers");
    let corners = ground_corners(&scene.terrain);
    let library = crate::battle_view::Library::new(store.clone(), &args.rigs, fixes);
    steps.mark("ground corners and rig index");
    // First start location: where the Test skirmish put the local HQ.
    let hq_at = scene
        .map
        .placements
        .actors
        .iter()
        .find(|p| p.thing_id == "start_loc")
        .map(|p| Vec2::new(p.render_position()[0], p.render_position()[2]))
        .or_else(|| game_map.as_ref().and_then(|m| m.start_locations.first()).map(|p| Vec2::new(p.x, -p.y)))
        .or_else(|| from_depot.then(|| world.map.start_locations.first().map(|p| Vec2::new(p.x, -p.y))).flatten())
        .unwrap_or(Vec2::new(scene.terrain.bounds.max[0] * 0.5, scene.terrain.bounds.min[2] * 0.5));
    session::set_load_status("app_status_loading_resources");
    // The map's Biome texture subfolder (Arctic, Desert, Tropical) for every
    // texture of this battle, as the original sets it at world init.
    let subfolder = world.data.terrain.texture_subfolder(&world.map.biome);
    info!("biome {:?}: texture subfolder {subfolder:?}", world.map.biome);
    let mut requests = textures::Requests::default();
    for draw in &terrain {
        if let Some(t) = &draw.texture {
            requests.add(t, Kind::Color);
        }
        if let Some(m) = &draw.mask {
            requests.add(&m.texture, Kind::Mask);
        }
    }
    for (key, m) in &scene.models {
        let _ = key;
        for mesh in &m.meshes {
            if let Some(t) = &mesh.material.texture {
                requests.add(t, kind(&mesh.material, NEUTRAL_TEAM));
            }
        }
    }
    let shadows = crate::preload::shadow_types(&args.assets).map_err(|e| warn!("shadow types: {e:#}")).ok();
    if let Some(shadows) = &shadows {
        // Generated and depot scenes have no placement type table.
        // Collect from the same instances that receive shadow geometry.
        let names: std::collections::BTreeSet<_> = scene.instances.iter().map(|p| p.thing_id.as_str()).collect();
        for name in names {
            if let Some(texture) = shadows.texture(name) {
                requests.add(texture, Kind::Color);
            }
        }
    }
    let saved_cells = water::saved_cells_of(&store, &scene.map.terrain);
    let water_built = match water::build(&store, &scene.map.terrain, world.map.native_terrain.as_deref(), &world.map.biome, saved_cells.as_ref(), &mut requests) {
        Ok(water) => Some(water),
        Err(e) => {
            warn!("water: {e:#}");
            None
        }
    };
    steps.mark("water");
    let (mut images, failures) = textures::decode_for_biome(&store, requests, subfolder.unwrap_or_default());
    let surface_maps = look::surface::scene_maps(&images);
    steps.mark("textures");
    let terrain = terrain::batch_transitions(terrain, &mut images);
    let terrain = terrain::pack_terrain_arrays(terrain, &mut images);
    steps.mark("terrain masks");
    // A loaded map keeps its saved Sun (4FC600 -> 4EDBD0); a generated world
    // has the SVars sun of 4EE1F0 (the RMCs list no suns for 5925E0).
    let source_file = film.as_ref().and_then(|p| p.scene().source_file.as_deref());
    let map_file_sun = match depot_sun {
        Some(sun) => sun,
        None => map_id.as_deref().and_then(|id| map_sun(&args.assets, id)),
    };
    let mut sun = map_file_sun.or_else(|| source_file.and_then(file_sun)).unwrap_or_else(|| look::vars().sun);
    let film_rule = film.as_ref().and_then(|p| p.film().header.map_header.creator.rules.rules.iter().find(|r| String::from_utf16_lossy(&r.key).eq_ignore_ascii_case("Sun")).map(|r| r.value));
    let env_sun_rule = std::env::var("AA_SUN_RULE").ok().filter(|s| !s.trim().is_empty());
    let chosen_sun_rule = sun_rule.as_deref().or(env_sun_rule.as_deref());
    if let Some(ids) = apply_sun_rule(&mut sun, &args.assets, chosen_sun_rule, film_rule) {
        aa_play::triggers::set_rule_sun(&mut world, &ids);
    }
    info!("battle sun: {sun:?}");
    Ok(Loaded {
        scenery: Vec::new(),
        store: store.clone(),
        library: Some(library),
        corners,
        scene,
        game_map,
        terrain,
        water: water_built,
        images: Some(images),
        surface_maps,
        failures,
        hq_at,
        focus: args.focus,
        seconds: start.elapsed().as_secs_f32(),
        world: Some(world),
        film,
        resumed: None,
        sun,
        shadows,
    })
}

/// The battle scene: loads the map in AppState::Loading (background thread)
/// and draws it in AppState::Battle.
pub struct ScenePlugin {
    args: Args,
}

/// Parse the command line (the map itself loads in AppState::Loading).
pub fn prepare() -> Result<ScenePlugin> {
    let args = parse_args()?;
    aa_rules::runtime::validate_install(args.assets.parent().context("game root")?)?;
    Ok(ScenePlugin { args })
}

#[derive(Resource, Clone)]
struct SceneArgs(Args);

/// The background load started on entering AppState::Loading.
#[derive(Resource)]
struct LoadTask(Arc<Mutex<Option<std::result::Result<Loaded, String>>>>);

struct ResumedBattle {
    local: aa_play::KingdomId,
    recorder: aa_parity::recording::Recorder,
    pending: Vec<aa_play::Command>,
    players: usize,
}

/// Build a replacement off the main thread, keeping the current battle paused
/// and intact until the new world has passed the replay checks.
pub(crate) struct ResumeTask {
    job: std::thread::JoinHandle<Result<(Loaded, aa_parity::battle_save::Launch)>>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
}

impl ResumeTask {
    pub(crate) fn begin(path: PathBuf) -> Result<Self> {
        let args = parse_args()?;
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = cancel.clone();
        let job = std::thread::Builder::new().name("resume battle".into()).spawn(move || {
            let save = aa_parity::battle_save::BattleSave::read(&path)?;
            let launch = &save.launch;
            let map = match &launch.random {
                Some(r) => MapSource::Random(r.clone()),
                None => MapSource::File(launch.setup.map_id.clone()),
            };
            let mut loaded = load(&args, map, Some(launch.setup.clone()), launch.profiles.clone(), launch.factions.clone(), None, launch.sun_rule.clone())?;
            let world = loaded.world.as_mut().context("No world in saved battle")?;
            let root = args.assets.parent().context("Missing game folder")?;
            let generals = crate::ui::abilities::PendingGenerals {
                factions: launch.factions.clone(),
                starting_experience: launch.starting_experience,
            };
            crate::ui::abilities::apply_generals(world, save.local, Some(&generals));
            if let Some(difficulty) = &launch.difficulty {
                aa_play::triggers::set_difficulty_ids(world, difficulty, root);
            }
            anyhow::ensure!(!stop.load(std::sync::atomic::Ordering::Relaxed), "Restore cancelled");
            let recorder = crate::film_record::restore(&save, world, root, &stop)?;
            loaded.resumed = Some(ResumedBattle {
                local: save.local, recorder, pending: save.pending, players: launch.setup.players.len(),
            });
            Ok((loaded, save.launch))
        })?;
        Ok(Self { job, cancel })
    }

    pub(crate) fn cancel(&self) {
        self.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn finished(&self) -> bool {
        self.job.is_finished()
    }

    pub(crate) fn queue(self, commands: &mut Commands) -> Result<aa_parity::battle_save::Launch> {
        let (loaded, launch) = self.job.join().map_err(|_| anyhow::anyhow!("Failed to rebuild the saved battle"))??;
        if std::env::var_os("AA_FRAME_PROFILE").is_some() {
            info!("scene transition: verified restore queued");
        }
        commands.insert_resource(LoadTask(Arc::new(Mutex::new(Some(Ok(loaded))))));
        Ok(launch)
    }
}

fn start_loading(
    mut commands: Commands,
    args: Res<SceneArgs>,
    setup: Option<Res<session::PendingSetup>>,
    random: Option<Res<session::PendingRandomMap>>,
    profiles: Option<Res<session::PendingAiProfiles>>,
    generals: Option<Res<crate::ui::abilities::PendingGenerals>>,
    pending_film: Option<Res<session::PendingFilm>>,
    sun_rule: Option<Res<session::PendingSunRule>>,
    mut progress: ResMut<session::LoadProgress>,
    ready: Option<Res<LoadTask>>,
) {
    if ready.is_some() {
        // ResumeTask already prepared and validated this scene.
        if std::env::var_os("AA_FRAME_PROFILE").is_some() {
            info!("scene transition: entered loading");
        }
        return;
    }
    let mut film = pending_film.and_then(|p| p.0.lock().ok().and_then(|mut f| f.take()));
    commands.remove_resource::<session::PendingFilm>();
    let generated = film.as_mut().and_then(|(_, player)| player.take_generated());
    let map = match (generated, &random, &setup) {
        (Some(g), _, _) => MapSource::Generated(Box::new(g)),
        (None, Some(r), _) => MapSource::Random(r.0.clone()),
        (None, None, Some(s)) => MapSource::File(s.0.map_id.clone()),
        (None, None, None) => MapSource::File(args.0.map.clone()),
    };
    let label = match &map {
        MapSource::File(id) => id.clone(),
        MapSource::Random(r) => format!("random map {}", r.rmc),
        MapSource::Generated(g) => format!("random map {}", g.params.rmc),
    };
    *progress = session::LoadProgress { fraction: 0.0, status: format!("Loading {label}"), error: None };
    session::set_load_status("app_status_loading_data");
    let slot = Arc::new(Mutex::new(None));
    let out = slot.clone();
    let args = args.0.clone();
    let setup = setup.map(|s| s.0.clone());
    let profiles = profiles.map(|p| p.0.clone()).unwrap_or_default();
    let factions: Vec<(usize, Option<String>)> = generals.map_or_else(Vec::new, |g| g.factions.clone());
    let sun_rule = sun_rule.map(|s| s.0.clone());
    std::thread::spawn(move || {
        let result = load(&args, map, setup, profiles, factions, film, sun_rule).map_err(|e| format!("{e:#}"));
        *out.lock().unwrap() = Some(result);
    });
    commands.insert_resource(LoadTask(slot));
}

fn poll_loading(mut commands: Commands, task: Option<Res<LoadTask>>, mut progress: ResMut<session::LoadProgress>, mut next: ResMut<NextState<session::AppState>>) {
    let Some(task) = task else { return };
    let Some(result) = task.0.lock().unwrap().take() else { return };
    commands.remove_resource::<LoadTask>();
    match result {
        Ok(loaded) => {
            commands.insert_resource(loaded);
        }
        Err(e) => {
            error!("battle load failed: {e}");
            progress.error = Some(e);
            next.set(session::AppState::Menu);
        }
    }
}

impl Plugin for ScenePlugin {
    fn build(&self, app: &mut App) {
        breakables::install_index_uploads(app);
        crate::preload::start(self.args.assets.clone());
        // the original lighting variables, before any material is made
        look::load_vars(&self.args.assets);
        app.add_plugins(look::LookPlugin)
            // Outside the map the original shows black (screenshot of
            // (2v2)Market_Garden at the map edge: (0,0,0); the map-edge skirt
            // Special/SkirtTexture.dds is near-black too).
            .insert_resource(ClearColor(Color::BLACK))
            // The fixed-function look takes the battle's sun at unit
            // intensity (look::apply_sun); the PBR comparison look
            // (AA_BEVY_PBR_LOOK) keeps the Development 12 tuning.
            .insert_resource(GlobalAmbientLight {
                color: Color::WHITE,
                brightness: if look::fixed_function() { 1.0 } else { env_f32("AA_BEVY_AMBIENT", 340.0) },
                ..default()
            })
            .insert_resource(bevy::light::DirectionalLightShadowMap { size: 2048 })
            .add_systems(Update, textures::stream)
            .insert_resource(SceneArgs(self.args.clone()))
            .init_resource::<session::LoadProgress>()
            .add_systems(OnEnter(session::AppState::Loading), start_loading)
            // Finish all static uploads before Battle publishes its camera,
            // starts the session or makes the multiplayer client ready.
            .add_systems(Update, (poll_loading, prepare_scene, stream_terrain).chain().run_if(in_state(session::AppState::Loading)))
            .add_systems(
                OnTransition { exited: session::AppState::Loading, entered: session::AppState::Menu },
                (cancel_loading, leave_battle),
            )
            .add_systems(OnEnter(session::AppState::Battle), setup)
            .add_systems(OnExit(session::AppState::Battle), leave_battle)
            .add_systems(PostUpdate, release_retired_views.run_if(resource_exists::<RetiredViews>))
            .add_plugins(crate::battle_view::BattleViewPlugin)
            .init_resource::<TerrainQuality>()
            .add_systems(
                PostUpdate,
                ground_shadow::prepare_cascades
                    .after(bevy::light::SimulationLightSystems::UpdateDirectionalLightCascades)
                    .before(bevy::light::SimulationLightSystems::UpdateLightFrusta)
                    .run_if(in_state(session::AppState::Battle)),
            )
            .add_systems(Update, (terrain::scroll_clouds.after(session::step_battle), wind::update, water::flip).chain().run_if(in_state(session::AppState::Battle)))
            .add_systems(Update, (hud, crate::debug_battle::spawn, clear_doodads, terrain_quality, look::apply_sun).run_if(in_state(session::AppState::Battle)))
            .add_systems(
                Update,
                follow_ground
                    .after(session::step_battle)
                    .after(crate::debug_battle::spawn)
                    .before(crate::effects::EffectsSet)
                    .before(crate::ui::selection::update)
                    .before(crate::ui::zone_border::update)
                    .before(crate::tracks::update)
                    .run_if(in_state(session::AppState::Battle)),
            );
        if std::env::var("AA_BEVY_TERRAIN_POOL").as_deref() == Ok("1") {
            app.add_systems(PostUpdate, update_terrain_pool.run_if(in_state(session::AppState::Battle)));
        }
        if let Some((path, seconds)) = self.args.shot.clone() {
            app.insert_resource(ShotPlan { path, seconds, taken: false, frames: 0 }).add_systems(Update, screenshot);
        }
    }
}

#[derive(Resource)]
struct ShotPlan {
    path: PathBuf,
    seconds: f32,
    taken: bool,
    frames: u32,
}

fn screenshot(mut commands: Commands, time: Res<Time>, mut plan: ResMut<ShotPlan>, mut exit: MessageWriter<AppExit>) {
    if !plan.taken && time.elapsed_secs() >= plan.seconds {
        plan.taken = true;
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(plan.path.clone()));
    } else if plan.taken {
        plan.frames += 1;
        if plan.frames > 30 {
            exit.write(AppExit::Success);
        }
    }
}

#[derive(Component)]
struct HudText;

/// What `prepare_scene`, `stream_terrain` and `setup` spawned: map objects, terrain layers,
/// the sun and the camera.
#[derive(Component, Clone)]
pub(crate) struct SceneEntity;

fn cancel_loading(mut commands: Commands) {
    // A cancelled worker can only finish into its own detached slot.
    // Loading -> Battle consumes these resources in poll_loading and setup.
    commands.remove_resource::<LoadTask>();
    commands.remove_resource::<session::PendingLocalKingdom>();
}

// Mark the actual application of deferred scene commands. Timing the
// scheduling loop alone misses all of the teardown and deallocation.
fn profile_exit(commands: &mut Commands, start: Option<Instant>, name: &'static str) {
    if let Some(start) = start {
        commands.queue(move |_: &mut World| {
            info!("scene transition: {name} at {:.2} ms", start.elapsed().as_secs_f64() * 1000.);
        });
    }
}

/// A verified restore prepares the next map in the very same Update.
/// Hold the detached caches until PostUpdate so large frees do not contend
/// with fresh map allocations. One worker drains both during streaming.
#[derive(Resource, Default)]
struct RetiredViews(Vec<Box<dyn FnOnce() + Send + Sync>>);

fn release_retired_views(mut commands: Commands, mut retired: ResMut<RetiredViews>) {
    let jobs = std::mem::take(&mut retired.0);
    commands.remove_resource::<RetiredViews>();
    rayon::spawn(move || {
        for release in jobs {
            release();
        }
    });
}

/// Remove the cache in command order so no later system can see the old
/// scene. Let a worker release the owned CPU allocations and asset handles.
/// Bevy handles notify their asset stores on last drop from any thread.
/// Keep this limited to view caches with no session or save side effects.
fn retire_view_cache<T: Resource>(commands: &mut Commands, start: Option<Instant>, name: &'static str) {
    commands.queue(move |world: &mut World| {
        let Some(cache) = world.remove_resource::<T>() else { return };
        let release_cache = move || {
            let release = Instant::now();
            drop(cache);
            if let Some(start) = start {
                info!("scene transition: released {name} in {:.2} ms off-thread, {:.2} ms after exit",
                    release.elapsed().as_secs_f64() * 1000., start.elapsed().as_secs_f64() * 1000.);
            }
        };
        if world.contains_resource::<LoadTask>() {
            world.get_resource_or_init::<RetiredViews>().0.push(Box::new(release_cache));
        } else {
            rayon::spawn(release_cache);
        }
    });
}

/// The battle ended (`RequestFinished` 0x6125A0, ui/front.rs): its drawing
/// and per-battle state go with its world, so the next launch (the staging's
/// Launch, the score screen's Replay) starts from nothing. The actor views
/// are battle_view's, the effects and sounds their owners'.
fn leave_battle(mut commands: Commands, scene: Query<Entity, With<SceneEntity>>, loaded: Option<Res<Loaded>>) {
    let start = std::env::var_os("AA_FRAME_PROFILE").map(|_| Instant::now());
    if start.is_some() {
        info!("scene transition: leaving battle, {} entities", scene.iter().len());
    }
    profile_exit(&mut commands, start, "before despawn");
    for e in &scene {
        commands.entity(e).despawn();
    }
    profile_exit(&mut commands, start, "after despawn");
    commands.remove_resource::<TerrainStream>();
    commands.insert_resource(TerrainQuality::default());
    commands.remove_resource::<ActiveGroundMaps>();
    commands.remove_resource::<terrain::CloudScroll>();
    commands.remove_resource::<wind::Wind>();
    commands.remove_resource::<water::WaterView>();
    commands.remove_resource::<water::ShoreDoodads>();
    profile_exit(&mut commands, start, "after terrain and water");
    retire_view_cache::<DoodadChunks>(&mut commands, start, "scenery chunks");
    commands.remove_resource::<Loaded>();
    profile_exit(&mut commands, start, "after loaded map");
    commands.remove_resource::<camera::Ground>();
    commands.remove_resource::<DrawnCorners>();
    profile_exit(&mut commands, start, "after camera");
    retire_view_cache::<crate::battle_view::Library>(&mut commands, start, "actor library");
    commands.remove_resource::<look::SceneSun>();
    commands.remove_resource::<ground_shadow::MapElevationBounds>();
    commands.insert_resource(session::ObjectAnimations::default());
    commands.insert_resource(crate::input::Selecting::default());
    commands.insert_resource(camera::CameraRequests::default());
    commands.insert_resource(crate::ui::placement::Placement::default());
    commands.insert_resource(crate::ui::placement::Ghost::default());
    commands.insert_resource(crate::ui::order_marks::PointVfx::default());
    commands.insert_resource(crate::ui::order_marks::Issued::default());
    profile_exit(&mut commands, start, "after scene resets");
    // A film on a profile's data has drawn its art (ui/front.rs launch_film).
    if let Some(loaded) = loaded {
        loaded.store.set_art_overlay(None);
    } else if crate::effects::bones::folder().is_some()
        && let Some(store) = crate::ui::reconstruction_root().and_then(|r| crate::preload::store(&r).ok())
    {
        store.set_art_overlay(None);
    }
    crate::effects::bones::set_folder(None);
}

pub fn standard(m: &aa_assets::Material, texture: Option<Handle<Image>>) -> OriginalMaterial {
    look::model_material(m, texture)
}

/// The recovered mesh files store (u, 1 - native v) for Three.js; restore the
/// native Direct3D coordinates, like the wgpu client's `loading::model_uv`.
pub fn model_uv(uv: [f32; 2]) -> [f32; 2] {
    [uv[0], 1.0 - uv[1]]
}

pub fn model_mesh(mesh: &aa_assets::PreparedMesh) -> Mesh {
    let mut out = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    out.insert_attribute(Mesh::ATTRIBUTE_POSITION, mesh.vertices.iter().map(|v| v.position).collect::<Vec<_>>());
    out.insert_attribute(Mesh::ATTRIBUTE_NORMAL, mesh.vertices.iter().map(|v| v.normal).collect::<Vec<_>>());
    out.insert_attribute(Mesh::ATTRIBUTE_UV_0, mesh.vertices.iter().map(|v| model_uv(v.uv)).collect::<Vec<_>>());
    out.insert_indices(Indices::U32(mesh.indices.clone()));
    out
}

/// Mesh and material handles for every mesh of a model.
fn model_parts(
    model: &PreparedModel,
    team: [u8; 3],
    tex: &HashMap<(String, Kind), Handle<Image>>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<OriginalMaterial>,
) -> Vec<(Handle<Mesh>, Handle<OriginalMaterial>)> {
    model
        .meshes
        .iter()
        .filter(|m| !m.indices.is_empty())
        .map(|m| {
            let texture = m.material.texture.as_ref().and_then(|t| tex.get(&(t.clone(), kind(&m.material, team))).cloned());
            (meshes.add(model_mesh(m)), materials.add(standard(&m.material, texture)))
        })
        .collect()
}

impl Loaded {
    pub(crate) fn scenery(&self) -> impl Iterator<Item = (usize, &aa_assets::PreparedInstance)> {
        self.scenery.iter().map(|&(i, placed)| (placed, &self.scene.instances[i]))
    }

    pub(crate) fn scenery_shadow(&self, id: &str) -> Option<crate::preload::ShadowType> {
        self.shadows.as_ref()?.get(id)
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_scene(
    mut commands: Commands,
    loaded: Option<ResMut<Loaded>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<OriginalMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut buffers: ResMut<Assets<bevy::render::storage::ShaderBuffer>>,
    mut modern_water: Option<ResMut<crate::graphics_modern::ModernWaterGeometry>>,
    front_quality: Option<Res<crate::ui::front::Front>>,
) {
    let Some(mut loaded) = loaded.filter(|l| l.is_added()) else { return };
    let setup_started = Instant::now();
    if std::env::var_os("AA_FRAME_PROFILE").is_some() {
        info!("scene transition: preparing map");
    }
    if let Some(world) = loaded.world.as_ref() {
        crate::ui::fog::prepare_texture(&mut images, world.map.width, world.map.height, world.map.cell_size);
    }
    textures::set_biome_subfolder(loaded.world.as_ref().and_then(|w| w.data.terrain.texture_subfolder(&w.map.biome)));
    let decoded = loaded.images.take().unwrap_or_default();
    let tex = textures::upload(decoded, std::mem::take(&mut loaded.failures), &mut images);
    for f in tex.failures.iter().take(20) {
        warn!("{f}");
    }
    let tex = tex.handles;
    let surface_maps = textures::upload(std::mem::take(&mut loaded.surface_maps), Vec::new(), &mut images).handles;
    if let Some(water) = loaded.water.take() {
        let order = loaded.terrain.iter().map(|d| (d.slot as usize).max(d.overlay_order)).max().unwrap_or(0) + 1;
        water::spawn(&mut commands, water, &tex, order, &mut meshes, &mut materials, modern_water.as_deref_mut(), SceneEntity);
    } else if let Some(mw) = modern_water.as_deref_mut() {
        mw.clear();
    }
    // Terrain layers stream in over the next frames (`stream_terrain`).
    let terrain_enabled = std::env::var_os("AA_BEVY_NO_TERRAIN").is_none();
    let mut surface = None;
    let ground = if terrain_enabled {
        let biome = loaded.world.as_ref().map(|w| w.map.biome.clone()).unwrap_or_default();
        // 431BC0 reads TerrainQuadSize once, when creating the visual heightfield.
        let step = front_quality.as_deref().map_or(1, |f| match f.ui.uvars.get_i32("TerrainQuadSize") {
            s @ (1 | 2) => s,
            _ => 1,
        });
        surface = loaded.world.as_ref().and_then(|w| {
            let mut s = terrain::Surface::new(&w.map, &loaded.scene.map.terrain, step)?;
            if let Some(native) = w.map.native_terrain.as_deref() {
                let pads = terrain::world_building_pads(w);
                s.level_building_pads(native, &pads);
            }
            Some(s)
        });
        let on = front_quality.as_deref().is_none_or(|f| f.ui.uvars.get_bool("TerrainExtraQuality"));
        let ground = crate::ui::reconstruction_root().map(|r| look::load_ground_maps(&r, &biome, &mut images, on)).unwrap_or_default();
        commands.insert_resource(terrain::CloudScroll::default());
        commands.insert_resource(ActiveGroundMaps(ground.clone()));
        info!("terrain effects of biome {biome:?}: detail {} macro {} on {on}", ground.detail.is_some(), ground.macro_map.is_some());
        ground
    } else {
        look::GroundMaps::default()
    };
    // Prepare deduplicated material handles so chunked doodads sharing the same
    // texture and render state merge into fewer spatial chunks and draw calls.
    let mut shared_mats: HashMap<_, Handle<OriginalMaterial>> = HashMap::new();
    let mut model_mats: HashMap<String, Vec<(usize, Handle<OriginalMaterial>, bool)>> = HashMap::new();
    for (key, model) in &loaded.scene.models {
        let list = model
            .meshes
            .iter()
            .enumerate()
            .filter(|(_, m)| !m.indices.is_empty())
            .map(|(mi, m)| {
                let texture = m.material.texture.as_ref().and_then(|t| tex.get(&(t.clone(), kind(&m.material, NEUTRAL_TEAM))).cloned());
                let mat_key = look::scenery_material_key(&m.material, texture.as_ref().map(Handle::id));
                let handle = shared_mats
                    .entry(mat_key)
                    .or_insert_with(|| {
                        let detail = m.material.texture.as_ref().and_then(|url| {
                            surface_maps.get(&(url.clone(), kind(&m.material, NEUTRAL_TEAM))).cloned()
                        });
                        materials.add(look::surface::material(&m.material, texture, detail))
                    })
                    .clone();
                let is_blend = materials.get(&handle).is_some_and(|mat| matches!(mat.base.alpha_mode, AlphaMode::Blend));
                (mi, handle, is_blend)
            })
            .collect();
        model_mats.insert(key.clone(), list);
    }
    let mut objects = 0usize;
    let mut shore = Vec::new();
    // Placements the world turned into actors (or removed with unused slots).
    let world = loaded.world.as_ref().expect("battle world");
    let scenery: std::collections::HashSet<usize> = world.books.scenery.iter().copied().collect();
    let key = |thing: &str, x: f32, y: f32| (thing.to_ascii_lowercase(), (x * 100.0).round() as i64, (y * 100.0).round() as i64);
    let not_scenery: std::collections::HashSet<_> = world
        .map
        .placed
        .iter()
        .enumerate()
        .filter(|(i, _)| !scenery.contains(i))
        .map(|(_, p)| key(&p.thing_id, p.position[0], p.position[1]))
        .collect();
    let placed_at: HashMap<_, usize> = world.books.scenery.iter().filter_map(|&i| world.map.placed.get(i).map(|p| (key(&p.thing_id, p.position[0], p.position[1]), i))).collect();
    let mut modes = std::collections::BTreeMap::new();
    let mut shadow_counts = std::collections::BTreeMap::new();
    let no_objects = std::env::var_os("AA_BEVY_NO_OBJECTS").is_some();
    let shadow_lod = front_quality.as_deref().map_or(1, |f| f.ui.uvars.get_i32("RenderLODShadows"));
    // Spatially chunk-merge static map doodads per 64m cell (32m for alpha-blended)
    // grouped by (material, casts_shadow) to cut ~8,500 individual entities to ~250 chunks.
    let mut chunk_builders: HashMap<(i32, i32, AssetId<OriginalMaterial>, bool), DoodadChunkBuilder> = HashMap::new();
    let mut doodad_chunks = DoodadChunks::default();
    doodad_chunks.cleared = world.books.cleared_doodads.len();
    let mut moving_models = breakables::Models::default();
    let mut wind = wind::Wind::default();
    let mut footprints = HashMap::new();
    let mut footprint_sizes = HashMap::new();
    let mut stencil_casters = HashMap::new();
    let light = loaded.sun.to_light();
    let shadow_step = surface.as_ref().map_or(world.map.cell_size, |s| s.step);
    let extent = Vec2::new(world.map.width as f32, world.map.height as f32) * world.map.cell_size;
    let mut scene_indices = Vec::new();
    for (instance, p) in loaded.scene.instances.iter().enumerate().filter(|_| !no_objects) {
        let category = loaded.scene.map.placements.types.get(&p.thing_id).and_then(|t| t.category.as_deref());
        // (AREA, CAMERA: Flags invisible, template_area / template_camera: the
        // script's markers show in the editor only)
        if matches!(category, Some("START_LOC" | "PLACEHOLDER" | "AREA" | "CAMERA")) {
            continue;
        }
        // Authored and generated maps normally retain placement order.
        // Depot maps and saves may contain only a subset. Prefer the exact
        // slot when possible, including trees stacked on one another.
        let location = key(&p.thing_id, p.position[0], -p.position[2]);
        let direct = world.map.placed.get(p.source_index).is_some_and(|record| {
            record.thing_id.eq_ignore_ascii_case(&p.thing_id)
                && record.position[0] == p.position[0] && record.position[1] == -p.position[2]
        });
        if (direct && !scenery.contains(&p.source_index)) || (!direct && not_scenery.contains(&location)) {
            continue;
        }
        // Flags invisible: the audio doodads' speakers show in the editor only
        if world.data.find(&p.thing_id).is_some_and(|d| world.data.def(d).invisible) {
            continue;
        }
        let Some(model_key) = p.model_key.as_deref() else { continue };
        let (Some(model), Some(mat_list)) = (loaded.scene.models.get(model_key), model_mats.get(model_key)) else { continue };
        let transform = Transform::from_translation(Vec3::from_array(p.position))
            .with_rotation(Quat::from_rotation_y(p.yaw_radians))
            .with_scale(Vec3::splat(p.scale));
        // The doodads of the water's edge play as effects (their quads are animated and
        // blended, with textures of their own).
        if let Some(key) = water::shore_model(model_key) {
            shore.push((key, transform.to_matrix()));
            continue;
        }
        // TEXTURE is the thing's own shadow type even at high shadow quality.
        // Render its authored footprint instead of a second hard silhouette.
        let shadow = loaded.shadows.as_ref().and_then(|s| s.get(&p.thing_id));
        *shadow_counts.entry(format!("{shadow:?}")).or_insert(0usize) += 1;
        let placed = if direct { Some(p.source_index) } else { placed_at.get(&location).copied() };
        if let Some(pid) = placed {
            scene_indices.push((instance, pid));
        }
        let texture = loaded.shadows.as_ref().and_then(|s| s.texture(&p.thing_id));
        let footprint = texture.and_then(|url| {
            let image = tex.get(&(url.to_owned(), Kind::Color))?;
            Some(footprints.entry(image.id()).or_insert_with(|| materials.add(look::texture_shadow(image.clone()))).clone())
        });
        // Chunks and moving breakables survive an options change. Only the
        // light and footprint visibility depend on the live shadow switch.
        let casts = ground_shadow::casts_geometry(shadow, footprint.is_some(), || {
            *stencil_casters.entry(model_key).or_insert_with(|| ground_shadow::casts_stencil(&loaded.store, model))
        });
        if let Some(material) = footprint {
            let size = *footprint_sizes.entry((p.thing_id.as_str(), model_key)).or_insert_with(|| {
                let radius = loaded.shadows.as_ref().and_then(|s| s.ground_radius(&p.thing_id, model_key));
                ground_shadow::dimensions(model, radius)
            });
            let cell = (transform.translation.xz() / 256.0).floor().as_ivec2();
            let batch = chunk_builders.entry((cell.x, cell.y, material.id(), false))
                .or_insert_with(|| DoodadChunkBuilder::new(material, false));
            ground_shadow::append(batch, placed, transform.translation.xz(), size * p.scale.abs(), light, shadow_step, extent, |xz| {
                match &surface {
                    Some(s) => s.corner(xz.x, xz.y),
                    None => world.map.height_at(Vec2::new(xz.x, -xz.y)),
                }
            });
        }
        if let Some(pid) = placed
            && let Some(def) = world.data.find(&p.thing_id).and_then(|d| world.data.def(d).doodad.as_ref())
            && def.breakable.is_some()
        {
            let mut get = |path: &str| moving_models.get(path, &loaded.scene, &model_mats, &mut meshes);
            if let Some(standing) = get(model_key) {
                let trampled = def.trampled_model.as_deref().and_then(get);
                doodad_chunks.dynamic.register(pid, transform, casts, standing, trampled);
            }
        }
        let mat_tf = transform.to_matrix();
        let rot = Quat::from_rotation_y(p.yaw_radians);
        let swivel = loaded.shadows.as_ref().and_then(|s| s.wind(&p.thing_id))
            .and_then(|spec| wind.register(spec, &transform, ground.cloud_motion));
        for &(mi, ref material, is_blend) in mat_list {
            let src = &model.meshes[mi];
            let cell_m = if is_blend { 96.0f32 } else { 256.0f32 };
            let cx = (p.position[0] / cell_m).floor() as i32;
            let cz = (p.position[2] / cell_m).floor() as i32;
            let b = chunk_builders.entry((cx, cz, material.id(), casts)).or_insert_with(|| DoodadChunkBuilder::new(material.clone(), casts));
            let vbase = b.positions.len() as u32;
            let istart = b.indices.len();
            b.append_swivel(swivel, src.vertices.len());
            b.positions.reserve(src.vertices.len());
            b.normals.reserve(src.vertices.len());
            b.uvs.reserve(src.vertices.len());
            for v in &src.vertices {
                b.positions.push(mat_tf.transform_point3(Vec3::from_array(v.position)).to_array());
                b.normals.push((rot * Vec3::from_array(v.normal)).normalize_or_zero().to_array());
                b.uvs.push(model_uv(v.uv));
            }
            b.indices.extend(src.indices.iter().map(|&idx| vbase + idx));
            if let Some(pid) = placed {
                b.placed_spans.entry(pid).or_default().push((istart, src.indices.len()));
            }
            let mode = materials.get(material).map(|m| format!("{:?}", m.base.alpha_mode)).unwrap_or_default();
            *modes.entry(mode).or_insert(0usize) += 1;
        }
        objects += 1;
    }
    info!("doodads: {objects} placed objects merged into {} spatial chunks", chunk_builders.len());
    info!("object meshes by alpha mode: {modes:?}");
    info!("map objects by shadow type: {shadow_counts:?}");
    info!("Bevy test: {objects} objects, {} terrain layers, {} textures, loaded in {:.1} s", loaded.terrain.len(), tex.len(), loaded.seconds);
    let scenery = chunk_builders.into_values().map(|chunk| {
        let footprint = footprints.values().any(|m| m == &chunk.material);
        (chunk, footprint)
    }).collect::<Vec<_>>();
    wind.bind(&scenery, &mut commands, &mut buffers, &mut materials);
    commands.insert_resource(TerrainStream {
        ground, textures: tex, material_cache: HashMap::new(), array_material_cache: HashMap::new(), next: 0, frames: 0,
        scenery: scenery.into_iter(), objects, shadow_on: shadow_lod > 0, terrain_enabled,
    });
    commands.insert_resource(doodad_chunks);
    let base_only = front_quality.as_deref().is_some_and(|f| !f.ui.uvars.get_bool("TerrainTrilinearFilter"));
    let pool = surface.as_ref().and_then(|_| terrain::GroundPool::enabled(front_quality.as_deref(), extent, &mut buffers));
    // Surface::new already sampled world.map.native_terrain (including starting
    // buildings and any restored-save history). Only the fallback mesh path
    // without a visual Surface still needs follow_ground to replay changes[0..].
    let ground_seen = if surface.is_some() {
        world.map.native_terrain.as_ref().map_or(0, |n| n.changes.len())
    } else {
        0
    };
    let actors_seen = world.actors.len();
    commands.insert_resource(TerrainQuality { surface, base_only, pool, ground_seen, actors_seen, ..default() });
    loaded.scenery = scene_indices;
    commands.insert_resource(water::ShoreDoodads::new(shore));
    info!("load step static scene preparation: {:.0} ms", setup_started.elapsed().as_secs_f64() * 1000.0);
}

/// Commit the world and camera together, after all geometry is registered.
fn setup(
    mut commands: Commands,
    mut loaded: ResMut<Loaded>,
    stream: Res<TerrainStream>,
    quality: Option<Res<TerrainQuality>>,
    pending_local: Option<Res<session::PendingLocalKingdom>>,
) {
    let setup_started = Instant::now();
    let objects = stream.objects;
    let world = loaded.world.take().expect("battle world");
    commands.remove_resource::<TerrainStream>();
    // Use the visual surface (which includes starting buildings, restored-save
    // flattening, and building-pad levelling) when available, else the world's
    // live heights or the loader's prepared terrain corners.
    let (gw, gh, cell) = {
        let map = &loaded.scene.map.terrain;
        (map.width, map.height, map.cell_size)
    };
    let corners = if let Some(surface) = quality.as_deref().and_then(|q| q.surface.as_ref()) {
        let mut live = Vec::with_capacity(((gw + 1) * (gh + 1)) as usize);
        for y in 0..=gh {
            for x in 0..=gw {
                live.push(surface.corner(x as f32 * cell, -(y as f32 * cell)));
            }
        }
        loaded.corners.clear();
        live
    } else if world.map.native_terrain.is_some() {
        let mut live = Vec::with_capacity(((gw + 1) * (gh + 1)) as usize);
        for y in 0..=gh {
            for x in 0..=gw {
                live.push(world.map.height_at(Vec2::new(x as f32 * cell, y as f32 * cell)));
            }
        }
        loaded.corners.clear();
        live
    } else {
        std::mem::take(&mut loaded.corners)
    };
    let map = &loaded.scene.map.terrain;
    // AA_BEVY_TERRAIN_CHECK=1: the drawn terrain against the world the units
    // stand on, and the scenery the world keeps against what is drawn (test runs).
    if std::env::var_os("AA_BEVY_TERRAIN_CHECK").is_some() {
        let mut worst = (0.0f32, 0u32, 0u32);
        let mut differ = 0u32;
        let mut kinds = std::collections::BTreeMap::<String, u32>::new();
        for y in 0..=gh {
            for x in 0..=gw {
                let drawn = corners[(y * (gw + 1) + x) as usize];
                let there = world.map.height_at(Vec2::new(x as f32 * cell, y as f32 * cell));
                let d = (drawn - there).abs();
                if d > 0.01 {
                    differ += 1;
                    let tile = map.tiles.get((y.min(gh - 1) * gw + x.min(gw - 1)) as usize);
                    let name = tile.and_then(|t| map.palette.get(t)).map_or("?".to_owned(), |p| p.id.clone());
                    *kinds.entry(name).or_default() += 1;
                }
                if d > worst.0 {
                    worst = (d, x, y);
                }
            }
        }
        info!(
            "terrain check: {}x{} cells of {cell} m, world {}x{} of {}, worst height difference {} at corner ({}, {}), {differ} corners differ, on {kinds:?}; {objects} objects drawn, {} placed on the world's map",
            gw, gh, world.map.width, world.map.height, world.map.cell_size, worst.0, worst.1, worst.2, world.map.placed.len()
        );
    }
    let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
    for &h in &corners {
        if h.is_finite() {
            min_y = min_y.min(h);
            max_y = max_y.max(h);
        }
    }
    if min_y.is_finite() && max_y.is_finite() {
        commands.insert_resource(ground_shadow::MapElevationBounds { min_y, max_y });
    } else {
        commands.remove_resource::<ground_shadow::MapElevationBounds>();
    }
    // The drawn ground as `follow_ground` keeps it.
    let corners = Arc::new(std::sync::RwLock::new(corners));
    commands.insert_resource(DrawnCorners(corners.clone()));
    let ground = move |x: f32, z: f32| {
        let corners = corners.read().unwrap_or_else(|e| e.into_inner());
        let (gx, gy) = ((x / cell).clamp(0.0, gw as f32), (-z / cell).clamp(0.0, gh as f32));
        let (x0, y0) = (gx.floor() as u32, gy.floor() as u32);
        let (x1, y1) = ((x0 + 1).min(gw), (y0 + 1).min(gh));
        let (tx, ty) = (gx - x0 as f32, gy - y0 as f32);
        let h = |a: u32, b: u32| corners[(b * (gw + 1) + a) as usize];
        (h(x0, y0) * (1.0 - tx) + h(x1, y0) * tx) * (1.0 - ty) + (h(x0, y1) * (1.0 - tx) + h(x1, y1) * tx) * ty
    };
    let hq_at = loaded.hq_at;
    // The camera starts on the local kingdom's start location (4F61A0
    // StartMission: Kingdom+1F8 position -> World+22C, 43F0A0 LookAt), else
    // over the local player's first building (its Corps HQ). A film's viewer
    // has no kingdom: half the map's width and height ([O]: lookat=(160,160)
    // on a 320x320 map).
    let local_kingdom = loaded.resumed.as_ref().map(|r| r.local).or_else(|| pending_local.as_ref().and_then(|l| l.0)).unwrap_or(0);
    let film_view = loaded.film.is_some().then(|| Vec2::new(world.map.width as f32 * world.map.cell_size * 0.5, world.map.height as f32 * world.map.cell_size * 0.5));
    let hq_at = film_view
        .or_else(|| camera::start_location(&world, local_kingdom))
        .or_else(|| {
            world
                .actors
                .iter()
                .find(|a| a.kingdom == Some(local_kingdom) && !a.removed && world.data.def(a.def).class == Some(aa_play::DefClass::Building) && !world.data.def(a.def).invisible)
                .map(|a| a.pos.truncate())
        })
        .map(|p| Vec2::new(p.x, -p.y))
        .unwrap_or(hq_at);
    let hq_y = ground(hq_at.x, hq_at.y);
    let mut battle = session::Battle::new(world, local_kingdom);
    if let Some(saved) = loaded.resumed.take() {
        // The local custom-battle loader restores an existing recorder.
        // It bypasses the new-match setup in film_record::start.
        battle.local_custom = true;
        battle.parallel_local = saved.players >= 8;
        battle.paused = true;
        battle.recorder = Some(saved.recorder);
        battle.pending = saved.pending;
    }
    if let Some(player) = loaded.film.take() {
        battle.attach_film(player);
    }
    // a session's observer: no kingdom of its own
    if pending_local.as_ref().is_some_and(|l| l.0.is_none()) {
        battle.observe();
    }
    // Match an original gameplay screenshot with the same player's HUD.
    // Only a local scripted replay can request this perspective. FilmPlayer
    // continues consuming the recorded commands, including on a UI click.
    if battle.in_film() && !battle.view_locked() && battle.lan.is_none()
        && std::env::var_os("AA_UI_SCRIPT").is_some()
        && let Ok(seat) = std::env::var("AA_QA_FILM_PLAYER").unwrap_or_default().parse::<u32>()
        && battle.world.kingdoms.iter().any(|k| k.id == seat && !k.independent)
    {
        battle.local = seat;
        battle.observer = false;
        info!("script: viewing recorded commands with player {seat} HUD");
    }
    commands.remove_resource::<session::PendingLocalKingdom>();
    commands.insert_resource(battle);
    commands.insert_resource(loaded.library.take().expect("battle actor library"));
    // The battle's sun (look::apply_sun hands it to this light every frame).
    let sun = loaded.sun.clone();
    look::set_sun_for_night(sun.diffuse);
    let to_light = if std::env::var_os("AA_BEVY_SUN_DIR").is_some() { sun_dir() } else { sun.to_light() };
    commands.insert_resource(look::SceneSun { direction: Vec3::new(-to_light.x, to_light.z, -to_light.y).normalize_or_zero(), ..sun });
    // Sun with cascaded shadows over the battlefield: Bevy's shadow map
    // stands in for the original's stencil shadow volumes.
    commands.spawn((
        DirectionalLight {
            illuminance: if look::fixed_function() { 1.0 } else { env_f32("AA_BEVY_SUN", 1300.0) },
            shadow_maps_enabled: stream.shadow_on,
            ..default()
        },
        Transform::default().looking_to(-to_light, Vec3::Y),
        ground_shadow::sun_cascades(),
        SceneEntity,
    ));
    let b = loaded.scene.terrain.bounds;
    let focus2 = loaded.focus.map(|f| Vec2::new(f.x, -f.y)).unwrap_or(hq_at);
    let focus = Vec3::new(focus2.x, ground(focus2.x, focus2.y), focus2.y);
    commands.spawn((
        Camera3d::default(),
        // The original is fixed-function lighting: keep authored colours.
        bevy::core_pipeline::tonemapping::Tonemapping::None,
        bevy::core_pipeline::tonemapping::DebandDither::Disabled,
        bevy::light::cluster::ClusterConfig::None,
        // No multisampling: the original's edges are aliased (its
        // screenshots; dgVoodoo.conf Antialiasing "appdriven").
        Msaa::Off,
        // The original's shadows are stencil volumes, hard edged: the least filtering
        // the shadow map has.
        bevy::light::ShadowFilteringMethod::Hardware2x2,
        Transform::default(),
        camera::RtsCamera {
            focus,
            home: Vec3::new(hq_at.x, hq_y, hq_at.y),
            yaw: 0.6,
            pitch: 0.78,
            distance: 42.0,
            min: Vec2::new(b.min[0], b.min[2]),
            max: Vec2::new(b.max[0], b.max[2]),
        },
        SceneEntity,
    ));
    commands.insert_resource(camera::Ground(Box::new(ground)));
    // Debug overlay only on request (AA_BEVY_DEBUG): the original shows no such text.
    if std::env::var_os("AA_BEVY_DEBUG").is_some() {
        commands.spawn((
            Text::new(format!("{} - {objects} map objects, {} terrain layers", loaded.scene.map.terrain.name, loaded.terrain.len())),
            TextFont { font_size: FontSize::Px(15.0), ..default() },
            TextColor(Color::WHITE),
            Node { position_type: PositionType::Absolute, top: Val::Px(8.0), left: Val::Px(10.0), ..default() },
            HudText,
            SceneEntity,
        ));
    }
    info!("load step battle scene setup: {:.0} ms", setup_started.elapsed().as_secs_f64() * 1000.0);
}

/// The corner heights of the drawn terrain behind `camera::Ground`.
#[derive(Resource)]
struct DrawnCorners(Arc<std::sync::RwLock<Vec<f32>>>);

/// Active battle biome ground maps (detail, macro, cloud shadow), shared with
/// tracks and lit ground decals so they darken under drifting clouds too.
#[derive(Resource, Default, Clone)]
pub struct ActiveGroundMaps(pub look::GroundMaps);

struct DoodadChunkBuilder {
    material: Handle<OriginalMaterial>,
    casts: bool,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    swivels: Vec<u32>,
    indices: Vec<u32>,
    placed_spans: HashMap<usize, Vec<(usize, usize)>>,
}

impl DoodadChunkBuilder {
    fn new(material: Handle<OriginalMaterial>, casts: bool) -> Self {
        Self { material, casts, positions: Vec::new(), normals: Vec::new(), uvs: Vec::new(), swivels: Vec::new(), indices: Vec::new(), placed_spans: HashMap::new() }
    }

    /// Static batches stay on the standard vertex path. Mixed batches can
    /// share the same material and draw call with a fixed-vertex sentinel.
    fn append_swivel(&mut self, joint: Option<u32>, count: usize) {
        if joint.is_some() || !self.swivels.is_empty() {
            self.swivels.resize(self.positions.len(), u32::MAX);
            self.swivels.resize(self.positions.len() + count, joint.unwrap_or(u32::MAX));
        }
    }
}

struct DoodadChunk {
    handle: Handle<Mesh>,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    swivels: Vec<u32>,
    indices: Vec<u32>,
    placed_spans: HashMap<usize, Vec<(usize, usize)>>,
}

#[derive(Resource, Default)]
struct DoodadChunks {
    chunks: Vec<DoodadChunk>,
    by_placed: HashMap<usize, Vec<usize>>,
    cleared: usize,
    dynamic: breakables::Dynamic,
}

impl DoodadChunks {
    fn upload(&mut self, b: DoodadChunkBuilder, footprint: bool, shadow_on: bool, commands: &mut Commands, meshes: &mut Assets<Mesh>) {
        let handle = meshes.add(build_doodad_chunk_mesh(&b.positions, &b.normals, &b.uvs, &b.indices, &b.swivels));
        let mut entity = commands.spawn((Mesh3d(handle.clone()), MeshMaterial3d(b.material), Transform::IDENTITY, SceneEntity));
        if footprint {
            entity.insert((ground_shadow::Footprint::new(self.chunks.len(), &b.positions), ground_shadow::visibility(shadow_on)));
        }
        if !b.casts {
            entity.insert(bevy::light::NotShadowCaster);
        }
        // Breakables refer to this index for the entire battle. Assign it
        // only when the chunk is appended, including across frame boundaries.
        let index = self.chunks.len();
        for &pid in b.placed_spans.keys() {
            self.by_placed.entry(pid).or_default().push(index);
        }
        self.chunks.push(DoodadChunk {
            handle,
            positions: b.positions,
            normals: b.normals,
            uvs: b.uvs,
            swivels: b.swivels,
            indices: b.indices,
            placed_spans: b.placed_spans,
        });
    }
}

fn build_doodad_chunk_mesh(positions: &[[f32; 3]], normals: &[[f32; 3]], uvs: &[[f32; 2]], indices: &[u32], swivels: &[u32]) -> Mesh {
    let mut out = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    out.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions.to_vec());
    out.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals.to_vec());
    out.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs.to_vec());
    if !swivels.is_empty() {
        debug_assert_eq!(positions.len(), swivels.len());
        out.insert_attribute(look::WIND_INDEX, swivels.to_vec());
    }
    out.insert_indices(Indices::U32(indices.to_vec()));
    out
}

/// Scenery and terrain still to be created. Every new mesh and material is
/// prepared by the renderer in the frame it appears; chunks sharing
/// `(slot, texture, color, mask)` reuse a single material handle.
#[derive(Resource, Default)]
struct TerrainStream {
    scenery: std::vec::IntoIter<(DoodadChunkBuilder, bool)>,
    objects: usize,
    shadow_on: bool,
    terrain_enabled: bool,
    /// The biome's texture effects (0x723E00).
    ground: look::GroundMaps,
    textures: HashMap<(String, Kind), Handle<Image>>,
    material_cache: HashMap<(u8, Option<String>, [u32; 4], Option<String>), Handle<OriginalMaterial>>,
    array_material_cache: HashMap<(usize, (String, Option<String>), Option<String>), Handle<look::TerrainMaterial>>,
    next: usize,
    frames: u32,
}

/// The terrain's materials and texture effects: 0x71FAC0 hands UVar TerrainExtraQuality
/// to 0x71D6A0 at every terrain update, so the options dialog turns them on and off
/// in a running battle.
#[derive(Resource, Default)]
pub(crate) struct TerrainQuality {
    pub(crate) surface: Option<terrain::Surface>,
    pool: Option<terrain::GroundPool>,
    /// 71CEF5 selects bilinear without mipmaps (1) or trilinear (2).
    base_only: bool,
    materials: Vec<Handle<OriginalMaterial>>,
    array_materials: Vec<Handle<look::TerrainMaterial>>,
    ground: look::GroundMaps,
    /// The mesh of every terrain layer created so far, in layer order.
    meshes: Vec<Handle<Mesh>>,
    /// Sparse overlays can intersect a dirty rectangle without changing.
    /// Keep just their variable vertex words, in the same order as meshes.
    overlay_vertices: Vec<Option<OverlayVertices>>,
    /// The spawned entity of every terrain layer created so far, in layer order.
    mesh_entities: Vec<Entity>,
    /// The world's ground changes the layers follow already.
    ground_seen: usize,
    /// The world's actor count checked for new `flatten_terrain` building pads.
    actors_seen: usize,
    /// Tile -> (layer, first vertex) of its quads, made when the ground first changes.
    quads: Vec<Vec<(u32, u32)>>,
}

// The quad list, XZ, UVs and topology are immutable after the scene streams.
// Surface::mesh derives Y, the three normal components and packed water
// depth from the live surface. Compare all of these bits, including the
// interior samples and signed zeros. The full base layer is not retained.
type OverlayVertices = Vec<[u32; 5]>;

fn overlay_vertices(mesh: &Mesh) -> Option<OverlayVertices> {
    use bevy::mesh::VertexAttributeValues::{Float32x3, Uint32};
    let Float32x3(points) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)? else { return None };
    let Float32x3(normals) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL)? else { return None };
    let Uint32(layers) = mesh.attribute(look::TERRAIN_LAYER)? else { return None };
    if points.len() != normals.len() || points.len() != layers.len() {
        return None;
    }
    Some(points.iter().zip(normals).zip(layers).map(|((p, n), &layer)| {
        [p[1].to_bits(), n[0].to_bits(), n[1].to_bits(), n[2].to_bits(), layer]
    }).collect())
}

/// Build immutable layers independently. The indexed collection keeps the
/// original sorted order even if workers finish in a different order.
fn stage_ground_layers(
    layers: &[usize],
    previous: &[Option<OverlayVertices>],
    build: impl Fn(usize) -> Mesh + Sync,
) -> Vec<Option<(Mesh, Option<OverlayVertices>)>> {
    use rayon::prelude::*;
    let stage = |&layer: &usize| {
        let mesh = build(layer);
        let old = previous.get(layer).and_then(Option::as_ref);
        let new = old.and_then(|_| overlay_vertices(&mesh));
        if old.is_some() && old == new.as_ref() {
            None
        } else {
            Some((mesh, new))
        }
    };
    if layers.len() > 1 && rayon::current_num_threads() > 1 {
        layers.par_iter().map(stage).collect()
    } else {
        layers.iter().map(stage).collect()
    }
}

/// One terrain layer's mesh from what the terrain plan made.
fn layer_mesh(draw: &terrain::Draw, surface: Option<&terrain::Surface>) -> Mesh {
    if let Some(surface) = surface {
        return surface.mesh(draw);
    }
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, draw.positions.clone());
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, draw.normals.clone());
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, draw.uvs.clone());
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, draw.cell_uvs.clone());
    if draw.layers.len() * 4 == draw.positions.len() && !draw.layers.is_empty() {
        let mut vert_layers = Vec::with_capacity(draw.positions.len());
        for &l in &draw.layers {
            vert_layers.extend_from_slice(&[l; 4]);
        }
        mesh.insert_attribute(look::TERRAIN_LAYER, vert_layers);
    }
    mesh.insert_indices(Indices::U32(draw.indices.clone()));
    mesh
}

fn build_terrain_quads(terrain: &[terrain::Draw], width: i32, height: i32, cell: f32) -> Vec<Vec<(u32, u32)>> {
    let mut quads = vec![Vec::new(); (width.max(0) * height.max(0)) as usize];
    for (layer, draw) in terrain.iter().enumerate() {
        for (quad, corner) in draw.positions.chunks_exact(4).enumerate() {
            let x = (corner[0][0] / cell).round() as i32;
            let y = (-corner[0][2] / cell).round() as i32;
            if x >= 0 && y >= 0 && x < width && y < height {
                quads[(y * width + x) as usize].push((layer as u32, quad as u32 * 4));
            }
        }
    }
    quads
}

/// The drawn ground follows the world's: the terrain's vertices are the base map
/// through the render query 0x122 (0x4F0E50), so a thing that flattened the base map
/// (`aa_play::ground`, 0x4EB500 -> 0x551140 -> 0x50C310 -> 0x71D270 marks the touched
/// terrain blocks) changes them. Only the layers that hold a touched tile are made again.
#[allow(clippy::too_many_arguments)]
fn follow_ground(mut commands: Commands, battle: Option<Res<session::Battle>>, loaded: Option<ResMut<Loaded>>, drawn_corners: Option<Res<DrawnCorners>>, mut quality: ResMut<TerrainQuality>, mut meshes: ResMut<Assets<Mesh>>, water_view: Option<ResMut<water::WaterView>>, mut modern_water: Option<ResMut<crate::graphics_modern::ModernWaterGeometry>>, chunks: Option<ResMut<DoodadChunks>>, footprints: Query<&ground_shadow::Footprint>) {
    let _profile = crate::frame_profile::span(crate::frame_profile::GROUND);
    let (Some(battle), Some(mut loaded)) = (battle, loaded) else { return };
    let Some(native) = battle.world.map.native_terrain.as_ref() else { return };
    let quality = &mut *quality;
    let changes_new = native.changes.len() > quality.ground_seen;
    let mut new_pad_rects = Vec::new();
    if battle.world.actors.len() < quality.actors_seen {
        quality.actors_seen = 0;
    }
    if battle.world.actors.len() > quality.actors_seen {
        if let Some(surface) = quality.surface.as_ref() {
            for actor in &battle.world.actors[quality.actors_seen..] {
                if let Some(pad) = terrain::building_pad(&battle.world, actor)
                    && let Some(rect) = surface.pad_tile_rect(native, &pad)
                {
                    new_pad_rects.push(rect);
                }
            }
        }
        quality.actors_seen = battle.world.actors.len();
    }
    if !changes_new && new_pad_rects.is_empty() {
        return;
    }
    let map = &loaded.scene.map.terrain;
    let (width, height, cell) = (map.width as i32, map.height as i32, map.cell_size);
    if quality.quads.is_empty() {
        quality.quads = build_terrain_quads(&loaded.terrain, width, height, cell);
    }
    let to_tile = |s: i32| {
        if native.tile_shift >= native.shift {
            s >> (native.tile_shift - native.shift)
        } else {
            s << (native.shift - native.tile_shift)
        }
    };
    let mut dirty_rects = Vec::new();
    if changes_new {
        for rect in &native.changes[quality.ground_seen..] {
            // A tile's corners, and the normals of the corners around a changed one.
            let (x0, y0) = ((to_tile(rect[0]) - 2).max(0), (to_tile(rect[1]) - 2).max(0));
            let (x1, y1) = ((to_tile(rect[2]) + 1).min(width - 1), (to_tile(rect[3]) + 1).min(height - 1));
            dirty_rects.push([x0, y0, x1, y1]);
            if let Some(surface) = &mut quality.surface {
                surface.refresh(native, [x0, y0, x1, y1]);
            }
        }
        quality.ground_seen = native.changes.len();
    }
    let mut pad_query_rects = dirty_rects.clone();
    pad_query_rects.extend(new_pad_rects);
    if let Some(surface) = &mut quality.surface
        && !pad_query_rects.is_empty()
    {
        let pads = terrain::world_building_pads(&battle.world);
        let pad_rects = surface.level_pads_near(native, &pads, &pad_query_rects);
        dirty_rects.extend(pad_rects);
    }
    if dirty_rects.is_empty() {
        return;
    }
    let h = |x: i32, y: i32| match &quality.surface {
        Some(surface) => surface.corner(x as f32 * cell, -(y as f32 * cell)),
        None => battle.world.map.height_at(Vec2::new(x as f32 * cell, y as f32 * cell)),
    };
    let normal = |x: i32, y: i32| {
        // The same normal as aa_assets' terrain preparation.
        let (xa, xb) = ((x - 1).max(0), (x + 1).min(width));
        let (ya, yb) = ((y - 1).max(0), (y + 1).min(height));
        Vec3::new(-(h(xb, y) - h(xa, y)) / ((xb - xa) as f32 * cell), 1.0, (h(x, yb) - h(x, ya)) / ((yb - ya) as f32 * cell)).normalize_or_zero().to_array()
    };
    let mut touched = std::collections::BTreeSet::new();
    for &[x0, y0, x1, y1] in &dirty_rects {
        if let Some(drawn) = &drawn_corners {
            let mut drawn = drawn.0.write().unwrap_or_else(|e| e.into_inner());
            for y in y0..=(y1 + 1) {
                for x in x0..=(x1 + 1) {
                    drawn[(y * (width + 1) + x) as usize] = h(x, y);
                }
            }
        }
        for y in y0..=y1 {
            for x in x0..=x1 {
                let corners = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)].map(|(cx, cy)| (h(cx, cy), normal(cx, cy)));
                for &(layer, first) in &quality.quads[(y * width + x) as usize] {
                    let draw = &mut loaded.terrain[layer as usize];
                    for (i, (height, normal)) in corners.iter().enumerate() {
                        let v = first as usize + i;
                        // A subdivided surface can change inside a quad even
                        // when its four original corners are unchanged.
                        if quality.surface.is_some() || draw.positions[v][1].to_bits() != height.to_bits()
                            || draw.normals[v].map(f32::to_bits) != normal.map(f32::to_bits)
                        {
                            draw.positions[v][1] = *height;
                            draw.normals[v] = *normal;
                            touched.insert(layer as usize);
                        }
                    }
                }
            }
        }
    }
    if let Some(mut chunks) = chunks && let Some(surface) = &quality.surface {
        ground_shadow::refresh(&mut chunks, &footprints, surface, &dirty_rects, cell, &mut meshes);
    }
    if let Some(mut view) = water_view {
        water::follow_ground(&mut view, native, &dirty_rects, &mut meshes, modern_water.as_deref_mut());
    }
    // A layer still to come takes the new heights when it is created.
    let layers: Vec<_> = touched.into_iter().take_while(|&layer| layer < quality.meshes.len()).collect();
    let terrain = &loaded.terrain;
    let surface = quality.surface.as_ref();
    let staged = stage_ground_layers(&layers, &quality.overlay_vertices, |layer| layer_mesh(&terrain[layer], surface));
    for (layer, update) in layers.into_iter().zip(staged) {
        let Some((mesh, vertices)) = update else { continue };
        if meshes.insert(&quality.meshes[layer], mesh).is_ok() {
            quality.overlay_vertices[layer] = vertices;
        }
        if let Some(&entity) = quality.mesh_entities.get(layer) {
            commands.entity(entity).remove::<bevy::camera::primitives::Aabb>();
        }
    }
}

fn update_terrain_pool(
    camera: Query<&camera::NativeCamera>,
    battle: Option<Res<session::Battle>>,
    mut quality: ResMut<TerrainQuality>,
    mut buffers: ResMut<Assets<bevy::render::storage::ShaderBuffer>>,
) {
    let (Ok(view), Some(battle), Some(pool)) = (camera.single(), battle, quality.pool.as_mut()) else { return };
    if let Some(map) = battle.world.map.native_terrain.as_deref() {
        pool.update(view, map, &mut buffers);
    }
}

#[allow(clippy::too_many_arguments)]
fn terrain_quality(
    front: Option<Res<crate::ui::front::Front>>,
    visual_settings: Option<Res<crate::visual_settings::VisualSettings>>,
    mut quality: ResMut<TerrainQuality>,
    mut materials: ResMut<Assets<OriginalMaterial>>,
    mut array_materials: ResMut<Assets<look::TerrainMaterial>>,
    mut lights: Query<(Entity, &mut DirectionalLight), With<SceneEntity>>,
    mut footprints: Query<&mut Visibility, With<ground_shadow::Footprint>>,
    mut previous_shadow: Local<Option<(bool, Option<Entity>)>>,
) {
    let Some(front) = front else { return };
    let shadow_on = match visual_settings.as_deref() {
        Some(vs) if vs.modern_graphics() => vs.dynamic_shadows,
        _ => front.ui.uvars.get_i32("RenderLODShadows") > 0,
    };
    let light_id = lights.iter().next().map(|(e, _)| e);
    let key = (shadow_on, light_id);
    if *previous_shadow != Some(key) {
        let toggled = previous_shadow.is_none_or(|(prev, _)| prev != shadow_on);
        *previous_shadow = Some(key);
        if toggled {
            for mut visible in &mut footprints {
                *visible = ground_shadow::visibility(shadow_on);
            }
        }
        for (_, mut light) in &mut lights {
            if light.shadow_maps_enabled != shadow_on {
                light.shadow_maps_enabled = shadow_on;
            }
        }
    }
    let on = front.ui.uvars.get_bool("TerrainExtraQuality");
    let base_only = !front.ui.uvars.get_bool("TerrainTrilinearFilter");
    if (on == quality.ground.on && base_only == quality.base_only) || (quality.materials.is_empty() && quality.array_materials.is_empty()) {
        return;
    }
    quality.ground.on = on;
    quality.base_only = base_only;
    let params = look::ground_params(&quality.ground);
    for m in &quality.materials {
        if let Some(mut material) = materials.get_mut(m) {
            material.extension.params.ground = params;
            terrain_filter(&mut material, base_only, quality.pool.as_ref());
        }
    }
    for m in &quality.array_materials {
        if let Some(mut material) = array_materials.get_mut(m) {
            material.params.ground = params;
            terrain_array_filter(&mut material, base_only, quality.pool.as_ref());
        }
    }
}

fn terrain_array_filter(material: &mut look::TerrainMaterial, base_only: bool, pool: Option<&terrain::GroundPool>) {
    material.params.cloud.z = if base_only {
        1.0
    } else if let Some(pool) = pool {
        material.pool = pool.buffer.clone();
        2.0
    } else {
        0.0
    };
}

/// Only terrain layer handles pass through here. Tracks, water and scenery
/// may share textures, so changing an image's sampler would affect those too.
fn terrain_filter(material: &mut OriginalMaterial, base_only: bool, pool: Option<&terrain::GroundPool>) {
    material.extension.params.cloud.z = if material.base.base_color_texture.is_none() {
        0.0
    } else if base_only {
        1.0
    } else if let Some(pool) = pool {
        material.extension.swivels = pool.buffer.clone();
        2.0
    } else {
        0.0
    };
}

/// One registration budget shared by scenery and terrain during loading.
const SCENE_CHUNKS_PER_FRAME: usize = 250;

fn scene_batch_counts(scenery: usize, terrain: usize) -> (usize, usize) {
    let count = scenery.min(SCENE_CHUNKS_PER_FRAME);
    (count, terrain.min(SCENE_CHUNKS_PER_FRAME - count))
}

#[allow(clippy::too_many_arguments)]
fn stream_terrain(
    mut commands: Commands,
    loaded: Option<Res<Loaded>>,
    stream: Option<ResMut<TerrainStream>>,
    chunks: Option<ResMut<DoodadChunks>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<OriginalMaterial>>,
    mut array_materials: ResMut<Assets<look::TerrainMaterial>>,
    mut quality: ResMut<TerrainQuality>,
    mut progress: ResMut<session::LoadProgress>,
    mut next: ResMut<NextState<session::AppState>>,
) {
    let (Some(loaded), Some(mut stream), Some(mut chunks)) = (loaded, stream, chunks) else { return };
    // The first frame already uploaded the texture set and the water.
    // Do not overwrite a cancellation requested by the front end.
    if stream.is_added() || !matches!(&*next, NextState::Unchanged) {
        return;
    }
    let terrain = if stream.terrain_enabled { loaded.terrain.as_slice() } else { &[] };
    if upload_scene_batch(&mut commands, &mut stream, &mut chunks, terrain, &mut meshes, &mut materials, &mut array_materials, &mut quality) {
        if quality.quads.is_empty() && stream.terrain_enabled && !loaded.terrain.is_empty() {
            let map = &loaded.scene.map.terrain;
            quality.quads = build_terrain_quads(&loaded.terrain, map.width as i32, map.height as i32, map.cell_size);
        }
        info!("scene: {} scenery and {} terrain chunks ({} terrain materials, {} array materials) registered over {} frames",
            chunks.chunks.len(), terrain.len(), quality.materials.len(), quality.array_materials.len(), stream.frames);
        progress.fraction = 1.0;
        next.set(session::AppState::Battle);
    }
}

/// Register scenery first, then the terrain overlays in their existing order.
/// Completion is independent of whether the map has either kind of geometry.
#[allow(clippy::too_many_arguments)]
fn upload_scene_batch(
    commands: &mut Commands,
    stream: &mut TerrainStream,
    chunks: &mut DoodadChunks,
    terrain: &[terrain::Draw],
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<OriginalMaterial>,
    array_materials: &mut Assets<look::TerrainMaterial>,
    quality: &mut TerrainQuality,
) -> bool {
    if stream.frames == 0 {
        quality.materials.clear();
        quality.array_materials.clear();
        quality.meshes.clear();
        quality.overlay_vertices.clear();
        quality.mesh_entities.clear();
        quality.quads.clear();
        if quality.surface.is_none() {
            quality.ground_seen = 0;
        }
        quality.ground = stream.ground.clone();
    }
    let (count, layers) = scene_batch_counts(stream.scenery.len(), terrain.len() - stream.next);
    for (chunk, footprint) in stream.scenery.by_ref().take(count) {
        chunks.upload(chunk, footprint, stream.shadow_on, commands, meshes);
    }
    let end = stream.next + layers;
    for draw in &terrain[stream.next..end] {
        let built = layer_mesh(draw, quality.surface.as_ref());
        let snapshot = if draw.slot != 0 && quality.surface.is_some() { overlay_vertices(&built) } else { None };
        quality.overlay_vertices.push(snapshot);
        let mesh = meshes.add(built);
        quality.meshes.push(mesh.clone());
        let entity = if let Some((array_a, array_b)) = draw.array_tex.as_ref()
            && let Some(diffuse) = stream.textures.get(&(array_a.clone(), Kind::Color)).cloned()
        {
            let diffuse_b = array_b
                .as_ref()
                .and_then(|b| stream.textures.get(&(b.clone(), Kind::Color)).cloned())
                .unwrap_or_else(|| diffuse.clone());
            let mask_name = draw.mask.as_ref().map(|m| m.texture.clone());
            let mat_key = (draw.overlay_order, (array_a.clone(), array_b.clone()), mask_name.clone());
            let material = stream
                .array_material_cache
                .entry(mat_key)
                .or_insert_with(|| {
                    let mask = mask_name.as_ref().and_then(|t| stream.textures.get(&(t.clone(), Kind::Mask)).cloned());
                    let mut layer = look::terrain_array_material(diffuse, diffuse_b, mask, draw.overlay_order, &stream.ground);
                    terrain_array_filter(&mut layer, quality.base_only, quality.pool.as_ref());
                    let handle = array_materials.add(layer);
                    quality.array_materials.push(handle.clone());
                    handle
                })
                .clone();
            commands.spawn((Mesh3d(mesh), MeshMaterial3d(material), bevy::light::NotShadowCaster, SceneEntity)).id()
        } else {
            let color_key = draw.color.map(f32::to_bits);
            let mask_tex_key = draw.mask.as_ref().map(|m| m.texture.clone());
            let mat_key = (draw.slot, draw.texture.clone(), color_key, mask_tex_key);
            let material = stream
                .material_cache
                .entry(mat_key)
                .or_insert_with(|| {
                    let texture = draw.texture.as_ref().and_then(|t| stream.textures.get(&(t.clone(), Kind::Color)).cloned());
                    let mask = draw.mask.as_ref().and_then(|m| stream.textures.get(&(m.texture.clone(), Kind::Mask)).cloned());
                    let mask = mask.zip(draw.mask.as_ref().map(|m| m.rows));
                    let mut layer = look::terrain_material(texture, draw.color, mask, draw.overlay_order, &stream.ground);
                    terrain_filter(&mut layer, quality.base_only, quality.pool.as_ref());
                    let handle = materials.add(layer);
                    quality.materials.push(handle.clone());
                    handle
                })
                .clone();
            commands.spawn((Mesh3d(mesh), MeshMaterial3d(material), bevy::light::NotShadowCaster, SceneEntity)).id()
        };
        quality.mesh_entities.push(entity);
    }
    stream.next = end;
    stream.frames += 1;
    stream.scenery.len() == 0 && end == terrain.len()
}

fn hud(time: Res<Time>, mut frames: Local<(f32, u32, f32)>, mut text: Query<&mut Text, With<HudText>>) {
    frames.0 += time.delta_secs();
    frames.1 += 1;
    if frames.0 >= 1.0 {
        frames.2 = frames.1 as f32 / frames.0;
        *frames = (0.0, 0, frames.2);
        info!("FPS {:.1} at {:.0} s", frames.2, time.elapsed_secs());
        for mut t in &mut text {
            let base = t.0.split("\nFPS").next().unwrap_or("").to_owned();
            t.0 = format!("{base}\nFPS {:.0}", frames.2);
        }
    }
}

/// A tuning value from the environment (display experiments), else `default`.
fn env_f32(name: &str, default: f32) -> f32 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Render-space direction to the sun: the original SunDirection, or
/// AA_BEVY_SUN_DIR="x,y,z" (native, the way the light travels) for tests.
fn sun_dir() -> Vec3 {
    std::env::var("AA_BEVY_SUN_DIR")
        .ok()
        .and_then(|v| {
            let p: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            (p.len() == 3).then(|| -Vec3::new(p[0], p[2], -p[1]).normalize())
        })
        .unwrap_or_else(look::sun_to_light)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn staged_ground_preserves_order_and_every_dynamic_vertex_bit() {
        // The centre sample of a subdivided quad can move while its four
        // original corners stay unchanged. Depth and normals can also change
        // independently of the height at that sample.
        let build = |change: usize| {
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
            let mut positions = vec![[0.0f32; 3]; 9];
            let mut normals = vec![[0.0f32, 1., 0.]; 9];
            let mut layers = vec![3u32; 9];
            match change {
                1 => positions[4][1] = f32::from_bits(1),
                2 => normals[4][2] = -0.0,
                3 => layers[4] |= 1 << 20,
                _ => {}
            }
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
            mesh.insert_attribute(look::TERRAIN_LAYER, layers);
            mesh
        };
        let base = overlay_vertices(&build(0)).unwrap();
        let mut previous = vec![Some(base.clone()); 8];
        previous[0] = None; // Base layers are never deduplicated by this cache.
        let layers = [0usize, 1, 3, 4, 6];
        let changes = [0, 3, 0, 2, 0, 0, 1, 0];
        for workers in [1, 4] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(workers).build().unwrap();
            let staged = pool.install(|| stage_ground_layers(&layers, &previous, |i| build(changes[i])));
            assert_eq!(staged.len(), layers.len());
            for (index, entry) in layers.into_iter().zip(staged) {
                if index == 4 {
                    assert!(entry.is_none());
                    continue;
                }
                let (mesh, snapshot) = entry.unwrap();
                let expected = overlay_vertices(&build(changes[index])).unwrap();
                assert_eq!(overlay_vertices(&mesh).unwrap(), expected);
                assert_eq!(snapshot, (index != 0).then_some(expected));
            }
        }
    }

    #[test]
    fn terrain_filter_switches_only_textured_ground_and_keeps_the_mask_and_cloud() {
        let maps = look::GroundMaps {
            cloud: Some(Handle::default()),
            cloud_per_metre: Vec2::new(0.125, 0.25),
            ..default()
        };
        let mask = Some((Handle::default(), [[1., 0., 0., 0.], [0., 1., 0., 0.]]));
        let mut layer = look::terrain_material(Some(Handle::default()), [1.; 4], mask, 1, &maps);
        let original = layer.extension.params.cloud;
        assert_eq!(original.z, 0.);
        terrain_filter(&mut layer, true, None);
        assert_eq!(layer.extension.params.cloud, Vec4::new(0.125, 0.25, 1., 0.));
        assert_eq!(layer.extension.params.flags.x, 1.);
        assert!(layer.extension.mask.is_some());
        terrain_filter(&mut layer, false, None);
        assert_eq!(layer.extension.params.cloud, original);
        let mut plain = look::terrain_material(None, [0.5; 4], None, 0, &maps);
        terrain_filter(&mut plain, true, None);
        assert_eq!(plain.extension.params.cloud, original);
    }

    #[test]
    fn wind_indices_keep_fixed_and_swaying_doodads_in_one_batch() {
        let mut chunk = DoodadChunkBuilder::new(Handle::default(), false);
        chunk.append_swivel(None, 2);
        assert!(chunk.swivels.is_empty());
        chunk.positions.resize(2, [0.0; 3]);
        chunk.append_swivel(Some(7), 3);
        chunk.positions.resize(5, [0.0; 3]);
        chunk.append_swivel(None, 1);
        assert_eq!(chunk.swivels, [u32::MAX, u32::MAX, 7, 7, 7, u32::MAX]);
    }

    #[test]
    fn scenery_and_terrain_share_one_registration_budget() {
        let max = SCENE_CHUNKS_PER_FRAME;
        assert_eq!(scene_batch_counts(max + 1, 10), (max, 0));
        assert_eq!(scene_batch_counts(max - 1, 10), (max - 1, 1));
        assert_eq!(scene_batch_counts(0, max + 1), (0, max));
        assert_eq!(scene_batch_counts(0, 0), (0, 0));
    }

    fn upload_without_terrain(
        mut commands: Commands,
        mut stream: ResMut<TerrainStream>,
        mut chunks: ResMut<DoodadChunks>,
        mut meshes: ResMut<Assets<Mesh>>,
        mut materials: ResMut<Assets<OriginalMaterial>>,
        mut array_materials: ResMut<Assets<look::TerrainMaterial>>,
        mut quality: ResMut<TerrainQuality>,
    ) -> bool {
        upload_scene_batch(&mut commands, &mut stream, &mut chunks, &[], &mut meshes, &mut materials, &mut array_materials, &mut quality)
    }

    fn scenery_load(count: usize) -> bevy::prelude::World {
        let mut world = bevy::prelude::World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<OriginalMaterial>>();
        world.init_resource::<Assets<look::TerrainMaterial>>();
        world.init_resource::<TerrainQuality>();
        world.init_resource::<DoodadChunks>();
        let chunks = (0..count).map(|index| {
            let footprint = index == 0;
            let mut chunk = DoodadChunkBuilder::new(Handle::default(), !footprint);
            chunk.positions = vec![[index as f32, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0]];
            chunk.normals = vec![[0.0, 1.0, 0.0]; 3];
            chunk.uvs = vec![[0.0, 0.0]; 3];
            chunk.indices = vec![0, 1, 2];
            chunk.placed_spans.insert(index % SCENE_CHUNKS_PER_FRAME, vec![(0, 3)]);
            (chunk, footprint)
        }).collect::<Vec<_>>();
        world.insert_resource(TerrainStream { scenery: chunks.into_iter(), ..Default::default() });
        world
    }

    #[test]
    fn streamed_placements_keep_mesh_indices_and_shadow_flags_across_frames() {
        let mut world = scenery_load(SCENE_CHUNKS_PER_FRAME + 1);
        assert!(!world.run_system_once(upload_without_terrain).unwrap());
        assert_eq!(world.resource::<DoodadChunks>().chunks.len(), SCENE_CHUNKS_PER_FRAME);
        assert!(world.run_system_once(upload_without_terrain).unwrap());
        let chunks = world.resource::<DoodadChunks>();
        assert_eq!(chunks.by_placed[&0], vec![0, SCENE_CHUNKS_PER_FRAME]);
        let last = &chunks.chunks[SCENE_CHUNKS_PER_FRAME];
        assert_eq!(last.placed_spans[&0], vec![(0, 3)]);
        assert_eq!(last.positions[0][0], SCENE_CHUNKS_PER_FRAME as f32);
        assert_eq!(world.resource::<Assets<Mesh>>().get(&last.handle).unwrap().count_vertices(), 3);
        let mut query = world.query_filtered::<(&Visibility, Has<bevy::light::NotShadowCaster>), With<ground_shadow::Footprint>>();
        assert_eq!(query.single(&world).unwrap(), (&Visibility::Hidden, true));
        let mut empty = scenery_load(0);
        assert!(empty.run_system_once(upload_without_terrain).unwrap());
    }

    #[test]
    fn cancelled_loading_drops_partial_meshes_and_pending_work() {
        let mut world = scenery_load(SCENE_CHUNKS_PER_FRAME + 1);
        let slot = Arc::new(Mutex::new(None));
        world.insert_resource(LoadTask(slot.clone()));
        world.insert_resource(session::PendingLocalKingdom(Some(0)));
        world.insert_resource(water::ShoreDoodads::new(Vec::new()));
        assert!(!world.run_system_once(upload_without_terrain).unwrap());
        world.run_system_once(cancel_loading).unwrap();
        world.run_system_once(leave_battle).unwrap();
        assert_eq!(Arc::strong_count(&slot), 1);
        assert!(!world.contains_resource::<LoadTask>());
        assert!(!world.contains_resource::<session::PendingLocalKingdom>());
        assert!(!world.contains_resource::<TerrainStream>());
        assert!(!world.contains_resource::<DoodadChunks>());
        assert!(!world.contains_resource::<water::ShoreDoodads>());
        assert_eq!(world.query::<&SceneEntity>().iter(&world).count(), 0);
    }

    #[test]
    fn camera_heights_match_the_native_sampler_at_every_corner() {
        let Some(root) = crate::ui::reconstruction_root() else { return };
        let store = AssetStore::open(root).unwrap();
        let map = store.load_map("(2v2)Kursk").unwrap().terrain;
        let terrain = map.prepare(HeightMode::NativeConditional).unwrap();
        let corners = ground_corners(&terrain);
        let metadata = aa_assets::TerrainMetadata::bundled().unwrap();
        assert_eq!(corners.len(), ((map.width + 1) * (map.height + 1)) as usize);
        for y in 0..=map.height {
            for x in 0..=map.width {
                let actual = corners[(y * (map.width + 1) + x) as usize];
                let expected = map.native_height_at_grid(x, y, &metadata).unwrap().0;
                assert_eq!(actual.to_bits(), expected.to_bits(), "corner {x},{y}");
            }
        }
    }

    /// 0x4FDCE0: a Sun rule away from its default takes the colours of its
    /// `Data/Sun/*.tgi`, by IDS or by a film's value index; the direction and
    /// the dimmer stay, and at the default nothing changes.
    #[test]
    fn a_sun_rule_away_from_its_default_sets_the_colours() {
        let Some(root) = crate::ui::reconstruction_root() else { return };
        let start = look::SceneSun { direction: Vec3::X, diffuse: [0.1; 3], ambient: [0.2; 3], specular: [0.3; 3], dimmer: 0.5 };
        let same = |s: &look::SceneSun| s.diffuse == [0.1; 3] && s.ambient == [0.2; 3] && s.specular == [0.3; 3];
        let mut sun = start.clone();
        apply_sun_rule(&mut sun, &root, Some("sun_default"), None);
        assert!(same(&sun));
        apply_sun_rule(&mut sun, &root, None, Some(0));
        assert!(same(&sun));
        apply_sun_rule(&mut sun, &root, None, None);
        assert!(same(&sun));
        apply_sun_rule(&mut sun, &root, Some("sun_dusk"), None);
        assert_eq!((sun.diffuse, sun.ambient, sun.specular), ([1.0, 0.8, 0.55], [0.8, 0.6, 0.4], [0.2, 0.1, 0.05]));
        assert_eq!((sun.direction, sun.dimmer), (Vec3::X, 0.5));
        let mut indexed = start.clone();
        apply_sun_rule(&mut indexed, &root, None, Some(2));
        assert_eq!(indexed.diffuse, [1.0, 0.8, 0.55]);
    }

    #[test]
    fn retiring_view_cache_releases_only_the_old_resource_off_thread() {
        use std::sync::mpsc::{self, Sender};
        use std::thread::{self, ThreadId};
        use std::time::Duration;

        #[derive(Resource)]
        struct Cache(u8, Sender<(u8, ThreadId)>);
        impl Drop for Cache {
            fn drop(&mut self) {
                let _ = self.1.send((self.0, thread::current().id()));
            }
        }

        for restoring in [false, true] {
            let mut world = World::new();
            if restoring {
                world.insert_resource(LoadTask(Arc::new(Mutex::new(None))));
            }
            let (tx, rx) = mpsc::channel();
            world.insert_resource(Cache(1, tx.clone()));
            let mut commands = world.commands();
            retire_view_cache::<Cache>(&mut commands, None, "test");
            commands.queue(|world: &mut World| assert!(!world.contains_resource::<Cache>()));
            commands.insert_resource(Cache(2, tx));
            world.flush();
            if restoring {
                assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
                world.run_system_once(release_retired_views).unwrap();
            }
            assert!(!world.contains_resource::<RetiredViews>());
            let (retired, worker) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(retired, 1);
            assert_ne!(worker, thread::current().id());
            assert_eq!(world.resource::<Cache>().0, 2);
        }
    }

    #[test]
    fn leaving_a_battle_clears_the_scene_and_its_state() {
        let mut world = bevy::prelude::World::new();
        let scene = world.spawn(SceneEntity).id();
        let other = world.spawn_empty().id();
        world.insert_resource(camera::Ground(Box::new(|_, _| 0.0)));
        world.insert_resource(session::ObjectAnimations([(1, ("recoil1".to_string(), 0.0))].into_iter().collect()));
        world.run_system_once(leave_battle).unwrap();
        assert!(world.get_entity(scene).is_err());
        assert!(world.get_entity(other).is_ok());
        assert!(!world.contains_resource::<camera::Ground>());
        assert!(world.resource::<session::ObjectAnimations>().0.is_empty());
        assert!(world.contains_resource::<crate::input::Selecting>());
        assert!(world.contains_resource::<camera::CameraRequests>());
    }

    #[test]
    fn title_matches_release() {
        assert_eq!(TITLE, "OpenAllies - Development 49");
    }

    #[test]
    fn find_map_rmp_matches_case_insensitively() {
        let dir = std::env::temp_dir().join(format!("oa-bevy-map-sun-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let maps = dir.join("assets").join("original").join("data").join("maps");
        std::fs::create_dir_all(&maps).unwrap();
        let map_file = maps.join("(2v2)berlin.RmP");
        std::fs::write(&map_file, b"stub").unwrap();

        let found = find_map_rmp(&dir, "(2v2)Berlin").expect("case-insensitive map lookup");
        assert!(found.is_file());
        assert!(
            found
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("(2v2)berlin.rmp"))
        );
        assert!(find_map_rmp(&dir, "(2v2)Missing").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn game_root_resolution_follows_priority_and_launcher_settings() {
        let root = std::env::temp_dir().join(format!("oa-bevy-game-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let oa_root = root.join("oa");
        let aa_root = root.join("aa");
        let up_root = root.join("up");
        let settings_root = root.join("settings");
        for d in [&oa_root, &aa_root, &up_root, &settings_root] {
            std::fs::create_dir_all(d.join("reconstruction/assets/converted")).unwrap();
        }
        std::fs::create_dir_all(aa_root.join("rust-rebuild/assets-cache/animation")).unwrap();
        std::fs::write(aa_root.join("rust-rebuild/assets-cache/animation/RUSInfantry.rig.json"), b"{}").unwrap();
        std::fs::create_dir_all(settings_root.join("assets-cache/video")).unwrap();

        let search_starts = vec![up_root.join("bin/exe")];

        // OA_GAME_ROOT > AA_GAME_ROOT > find_up > launcher-settings.txt game_root.
        let p1 = resolve_rel_with(
            "reconstruction/assets/converted",
            Some(&oa_root),
            Some(&aa_root),
            &search_starts,
            Some(&settings_root),
        )
        .unwrap();
        assert_eq!(p1, oa_root.join("reconstruction/assets/converted"));

        let p2 = resolve_rel_with(
            "reconstruction/assets/converted",
            None,
            Some(&aa_root),
            &search_starts,
            Some(&settings_root),
        )
        .unwrap();
        assert_eq!(p2, aa_root.join("reconstruction/assets/converted"));

        let p3 = resolve_rel_with(
            "reconstruction/assets/converted",
            None,
            None,
            &search_starts,
            Some(&settings_root),
        )
        .unwrap();
        assert_eq!(p3, up_root.join("reconstruction/assets/converted"));

        let p4 = resolve_rel_with(
            "reconstruction/assets/converted",
            None,
            None,
            &[],
            Some(&settings_root),
        )
        .unwrap();
        assert_eq!(p4, settings_root.join("reconstruction/assets/converted"));

        // Workspace rust-rebuild/assets-cache fallback works under AA_GAME_ROOT.
        let rig = resolve_rel_with(
            "assets-cache/animation/RUSInfantry.rig.json",
            None,
            Some(&aa_root),
            &[],
            None,
        )
        .unwrap();
        assert_eq!(rig, aa_root.join("rust-rebuild/assets-cache/animation/RUSInfantry.rig.json"));

        // LauncherSettings round-trip resolves assets-cache/video.
        let mut ls = aa_updater::LauncherSettings::default();
        ls.game_root = Some(settings_root.to_string_lossy().into_owned());
        assert!(ls.save(&root));
        let loaded = aa_updater::LauncherSettings::load(&root);
        let from_settings = PathBuf::from(loaded.game_root.unwrap());
        let video = resolve_rel_with("assets-cache/video", None, None, &[], Some(&from_settings)).unwrap();
        assert_eq!(video, settings_root.join("assets-cache/video"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scenery_trees_bind_fog_map_and_footprints_use_multiplicative_blending() {
        let tree_mat = aa_assets::Material {
            name: Some("pine_foliage".into()),
            double_sided: true,
            alpha_test: 0.5,
            color: [0.8, 0.9, 0.7],
            emissive: [0.0; 3],
            opacity: 1.0,
            ..Default::default()
        };
        let rendered = standard(&tree_mat, None);
        // Every standing/swaying tree material MUST sample FOG_IMAGE so unexplored
        // and shrouded trees tint accurately without glowing or popping.
        assert_eq!(rendered.extension.fog, Some(crate::look::FOG_IMAGE));
        assert!(matches!(rendered.base.alpha_mode, AlphaMode::Mask(_)));
        assert_eq!(rendered.extension.params.emissive.w, 0.0);

        // Tree ground shadow footprints multiply against terrain/fog so they never
        // brighten or glow over unexplored black fog tiles.
        let shadow_fp = crate::look::texture_shadow(Handle::default());
        assert_eq!(shadow_fp.base.alpha_mode, AlphaMode::Multiply);
    }
}
