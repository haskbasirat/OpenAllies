//! Data every battle needs, loaded once per run and shared: the original
//! rules (GameData), the computer players' data, the random-map generator's
//! data, the asset store and the audited model fixes. `start` warms them on
//! background threads as soon as the game opens, so by the time the player
//! presses Launch in the menus a custom battle only has to generate its map
//! and place its objects. Owner: lead.
use aa_assets::AssetStore;
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

type Shared<T> = OnceLock<std::result::Result<Arc<T>, String>>;

static STORE: Shared<AssetStore> = OnceLock::new();
static ARCHIVE_FALLBACK: OnceLock<Option<Arc<aa_assets::ArchiveFallback>>> = OnceLock::new();
static FIXES: Shared<crate::model_fixes::ModelFixes> = OnceLock::new();
static GAME: Shared<aa_play::GameData> = OnceLock::new();
static AI: Shared<aa_play::ai::AiData> = OnceLock::new();
static RANDOM: Shared<aa_play::mapgen::RandomMapData> = OnceLock::new();
static FILM: Shared<aa_parity::recording::FilmData> = OnceLock::new();
static REGISTRIES: Shared<aa_parity::registries::Registries> = OnceLock::new();
// appended by the combat owner: the generals and their special operations
static GENERALS: Shared<aa_play::special_ops::GeneralData> = OnceLock::new();

fn get<T>(cell: &'static Shared<T>, init: impl FnOnce() -> Result<T>) -> Result<Arc<T>> {
    cell.get_or_init(|| init().map(Arc::new).map_err(|e| format!("{e:#}"))).clone().map_err(anyhow::Error::msg)
}

fn archive_cache_dir() -> Option<PathBuf> {
    crate::session::own_profile().map(|p| p.join("cache").join("archives"))
}

fn archive_fallback_for(game_root: &Path) -> Option<Arc<aa_assets::ArchiveFallback>> {
    let cache = archive_cache_dir()?;
    aa_assets::ArchiveFallback::open_from_game_root(game_root, cache)
}

/// Optional on-demand `.rwd`/`.res` archive fallback when `AA_GAME_ROOT` points directly at an
/// untouched Axis & Allies install without pre-extracted `reconstruction/assets/original/`.
pub fn archive_fallback() -> Option<Arc<aa_assets::ArchiveFallback>> {
    ARCHIVE_FALLBACK
        .get_or_init(|| {
            let root = std::env::var_os("AA_GAME_ROOT")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)?;
            archive_fallback_for(&root)
        })
        .clone()
}

/// Resolve an original game file under `mount` (e.g. `"Data"`, `"Video"`, `"Video_En"`):
/// checks the fast `aa-setup` extracted `reconstruction/assets/original/<mount>/<rel>` layout
/// first, then lazily extracts/caches from `.rwd`/`.res` archives into `<own_profile>/cache/`.
pub fn resolve_original(reconstruction: Option<&Path>, mount: &str, rel: &str) -> Option<PathBuf> {
    if let Some(recon) = reconstruction {
        let extracted = recon.join("assets/original").join(mount).join(rel);
        if extracted.is_file() {
            return Some(extracted);
        }
    }
    if let Some(fb) = archive_fallback()
        && let Some(p) = fb.extract_to_cache(mount, rel)
    {
        return Some(p);
    }
    // Also check sibling archives under `reconstruction.parent()` if AA_GAME_ROOT wasn't set.
    if let Some(parent) = reconstruction.and_then(Path::parent)
        && let Some(fb) = archive_fallback_for(parent)
        && let Some(p) = fb.extract_to_cache(mount, rel)
    {
        return Some(p);
    }
    None
}

/// `reconstruction` is the converted-assets root; its parent is the install.
pub fn store(reconstruction: &Path) -> Result<Arc<AssetStore>> {
    get(&STORE, || {
        let store = AssetStore::open(reconstruction)?;
        if let Some(cache) = archive_cache_dir() {
            let game_root = std::env::var_os("AA_GAME_ROOT")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .or_else(|| reconstruction.parent().map(Path::to_path_buf));
            if let Some(root) = game_root {
                let _ = store.set_archive_fallback(root, cache);
            }
        }
        Ok(store)
    })
}
pub fn fixes(reconstruction: &Path) -> Result<Arc<crate::model_fixes::ModelFixes>> {
    let store = store(reconstruction)?;
    get(&FIXES, || crate::model_fixes::ModelFixes::discover(&store))
}
pub fn game_data(root: &Path) -> Result<Arc<aa_play::GameData>> {
    get(&GAME, || aa_play::GameData::load(root))
}
pub fn ai_data(root: &Path) -> Result<Arc<aa_play::ai::AiData>> {
    get(&AI, || aa_play::ai::AiData::load(root))
}
pub fn random_maps(root: &Path) -> Result<Arc<aa_play::mapgen::RandomMapData>> {
    get(&RANDOM, || aa_play::mapgen::RandomMapData::load(root))
}
pub fn film(root: &Path) -> Result<Arc<aa_parity::recording::FilmData>> {
    get(&FILM, || aa_parity::recording::FilmData::load(root))
}
pub fn registries(root: &Path) -> Result<Arc<aa_parity::registries::Registries>> {
    get(&REGISTRIES, || aa_parity::registries::Registries::cached(root, None))
}
/// The generals (Data/Generals) with their special operations and the SAI
/// GeneralPowers (needs the GameData; cached after the first load).
pub fn generals(root: &Path) -> Result<Arc<aa_play::special_ops::GeneralData>> {
    let data = game_data(root)?;
    get(&GENERALS, || aa_play::special_ops::GeneralData::load(root, &data))
}

// appended by the effects and sound owner: the effect tables (FX catalog,
// NIF effect table, texture array, rig bones) and the sound data (audio
// variables, sound file index, every WAV decoded)
static EFFECTS: Shared<crate::effects::Preloaded> = OnceLock::new();
static SOUNDS: Shared<crate::audio::SoundBank> = OnceLock::new();
static SOUNDS_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// `root` is the install (the reconstruction folder's parent).
pub fn effects(root: &Path) -> Result<Arc<crate::effects::Preloaded>> {
    let data = game_data(root)?;
    get(&EFFECTS, || {
        let things: Vec<(String, Option<String>)> = data.defs.iter().map(|d| (d.id.clone(), d.model.clone())).collect();
        crate::effects::preload(&things)
    })
}
/// The effect data of a battle on a data folder: read once per folder in a run, and its
/// tables are cached on disk by what the folder holds.
pub fn effects_on(_root: &Path, folder: &Path, things: &[(String, Option<String>)]) -> Result<Arc<crate::effects::Preloaded>> {
    static ON: std::sync::Mutex<Vec<(std::path::PathBuf, Arc<crate::effects::Preloaded>)>> = std::sync::Mutex::new(Vec::new());
    let mut on = ON.lock().map_err(|_| anyhow::anyhow!("effect tables lock"))?;
    if let Some((_, loaded)) = on.iter().find(|(f, _)| f == folder) {
        return Ok(loaded.clone());
    }
    let loaded = Arc::new(crate::effects::preload_on(things, folder)?);
    on.push((folder.to_path_buf(), loaded.clone()));
    Ok(loaded)
}
pub fn sounds(reconstruction: &Path) -> Result<Arc<crate::audio::SoundBank>> {
    get(&SOUNDS, || crate::audio::SoundBank::load(reconstruction))
}
/// The effect data if its job has finished (never blocks).
pub fn effects_ready() -> Option<Arc<crate::effects::Preloaded>> {
    EFFECTS.get().and_then(|r| r.clone().ok())
}
/// The sound data if its job has finished (never blocks).
pub fn sounds_ready() -> Option<Arc<crate::audio::SoundBank>> {
    SOUNDS.get().and_then(|r| r.clone().ok())
}
/// Start the sound job if nothing has (a run that skipped `start`).
pub fn sounds_request(reconstruction: PathBuf) {
    if SOUNDS.get().is_none() && !SOUNDS_REQUESTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        std::thread::spawn(move || {
            let _ = sounds(&reconstruction);
        });
    }
}

// appended by the scene owner: every thing's View shadow type
static SHADOWS: Shared<ShadowTypes> = OnceLock::new();

/// A View's `shadow_type` as KKC_ObjectData::LoadData (0x49DC40) keeps it at
/// ObjectData+F8 (0 NONE, 1 TEXTURE, 2 PROJECTED, 3 STENCIL).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadowType {
    None,
    Texture,
    Projected,
    Stencil,
}

/// The parts of View.Swivel used by rooted wind-driven scenery (49DC40).
/// Motion and impact impulses on actors use separate systems.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WindSwivel {
    pub inertia: f32,
    pub spring: f32,
    pub speed: f32,
    pub strength: f32,
}

impl WindSwivel {
    fn parse(doc: &aa_rules::tgi::Document, node: &aa_rules::tgi::Node) -> Option<Self> {
        let value = |field: &str| node.items.iter().find_map(|item| {
            let aa_rules::tgi::Item::Property(p) = item else { return None };
            if !doc.property_name(p)?.eq_ignore_ascii_case(field) { return None; }
            Some(doc.property_value(p)?.split(';').next()?.trim().trim_matches('"'))
        });
        let number = |field| value(field)?.parse::<f32>().ok().filter(|v| v.is_finite());
        if !value("wind_sway")?.eq_ignore_ascii_case("true") || !value("swivel_node_ids")?.eq_ignore_ascii_case("base")
            || number("swivel_mass")? <= 0.0
        {
            return None;
        }
        let strength = number("sway_strength").unwrap_or(1.0);
        (strength > 0.0).then_some(Self {
            inertia: number("swivel_inertia")?,
            spring: number("spring_constant")?,
            speed: number("sway_speed").unwrap_or(1.0),
            strength,
        })
    }
}

/// Thing IDS (lower case) -> its View shadow type, with the template chain
/// resolved (`[template X Template=Y]`, `[Template X Inherit=Y]`, a thing's
/// `Template=`).
pub struct ShadowTypes {
    kinds: std::collections::HashMap<String, ShadowType>,
    textures: std::collections::HashMap<String, String>,
    swivels: std::collections::HashMap<String, WindSwivel>,
    ground_radii: std::collections::HashMap<String, Vec<(String, f32)>>,
}

impl ShadowTypes {
    pub fn get(&self, ids: &str) -> Option<ShadowType> {
        self.kinds.get(&ids.to_ascii_lowercase()).copied()
    }
    pub fn texture(&self, ids: &str) -> Option<&str> {
        self.textures.get(&ids.to_ascii_lowercase()).map(String::as_str)
    }
    pub(crate) fn wind(&self, ids: &str) -> Option<WindSwivel> {
        self.swivels.get(&ids.to_ascii_lowercase()).copied()
    }
    /// Different aspects of the same thing can use different ground_size
    /// values. Match the selected model against the View-relative path.
    pub(crate) fn ground_radius(&self, ids: &str, model: &str) -> Option<f32> {
        let aspects = self.ground_radii.get(&ids.to_ascii_lowercase())?;
        let path = model.replace('\\', "/").to_ascii_lowercase();
        aspects.iter().find_map(|(file, radius)| {
            let dir = path.strip_suffix(file.as_str())?;
            (dir.is_empty() || dir.ends_with('/')).then_some(*radius)
        })
    }
}

fn aspect_radii(doc: &aa_rules::tgi::Document, thing: &aa_rules::tgi::Node) -> Vec<(String, f32)> {
    use aa_rules::tgi::{Item, Node};
    let value = |node: &Node, field: &str| node.items.iter().find_map(|item| {
        let Item::Property(p) = item else { return None };
        if !doc.property_name(p)?.eq_ignore_ascii_case(field) { return None; }
        Some(doc.property_value(p)?.split(';').next()?.trim().trim_matches('"'))
    });
    let mut radii = Vec::new();
    for item in &thing.items {
        let Item::Node(view) = item else { continue };
        if !doc.header_name(&view.header).is_some_and(|n| n.eq_ignore_ascii_case("View")) { continue; }
        let prefix = value(view, "resource_prefix").unwrap_or("");
        for item in &view.items {
            let Item::Node(aspect) = item else { continue };
            let Some((x, z)) = value(aspect, "ground_size").and_then(|s| s.split_once(',')) else { continue };
            let (Ok(x), Ok(z)) = (x.trim().parse::<f32>(), z.trim().parse::<f32>()) else { continue };
            // 46A8A0 stores the length of the two half-extents. 469AC0
            // falls back to the NIF ground slice for a zero radius.
            let radius = x.hypot(z);
            if !radius.is_finite() || radius <= 0.0 { continue; }
            let suffix = value(aspect, "aspect_prefix").filter(|s| !s.eq_ignore_ascii_case("null")).unwrap_or("");
            let path = value(aspect, "model").unwrap_or("%s.nif")
                .replace("%s", &format!("{prefix}{suffix}")).replace('\\', "/");
            radii.push((path.trim_start_matches('/').to_ascii_lowercase(), radius));
        }
    }
    radii
}

/// The shadow types of every thing in Data/**/*.tgi (the v14 runtime's
/// replacement files first). 0x49DC40: an unknown name keeps -1 (no
/// shadow); a View without a shadow_texture has none (NONE), and a NONE View
/// with a texture becomes TEXTURE.
pub fn shadow_types(reconstruction: &Path) -> Result<Arc<ShadowTypes>> {
    get(&SHADOWS, || {
        let roots = [aa_rules::runtime::data_dir(reconstruction), reconstruction.join("assets/original/Data")];
        // relative path -> file, the first root winning
        let mut files: std::collections::BTreeMap<String, PathBuf> = std::collections::BTreeMap::new();
        for root in &roots {
            let mut stack = vec![root.clone()];
            while let Some(dir) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for e in entries.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("tgi"))
                        && let Ok(rel) = p.strip_prefix(root)
                    {
                        files.entry(rel.to_string_lossy().to_ascii_lowercase()).or_insert(p);
                    }
                }
            }
        }
        let mut sources: Vec<Vec<u8>> = files.values().filter_map(|path| std::fs::read(path).ok()).collect();
        // Optional on-demand fallback when `assets/original/Data` is not extracted yet.
        if sources.is_empty()
            && let Some(fb) = archive_fallback().or_else(|| reconstruction.parent().and_then(archive_fallback_for))
        {
            for member in fb.list_members("Data", "", "tgi") {
                if let Some(bytes) = fb.read_bytes("Data", &member) {
                    sources.push(bytes);
                }
            }
        }
        Ok(ShadowTypes::parse(sources))
    })
}

impl ShadowTypes {
    /// The table from the TGI sources (one chain resolves across files).
    fn parse(sources: Vec<Vec<u8>>) -> Self {
        use aa_rules::tgi::{Document, Item, Limits, Node, TokenKind};
        // (parent template, shadow_type, shadow_texture, optional Swivel)
        type Entry = (Option<String>, Option<String>, Option<String>, Option<Option<WindSwivel>>);
        let mut templates: std::collections::HashMap<String, Entry> = std::collections::HashMap::new();
        let mut things: Vec<(String, Entry)> = Vec::new();
        let mut ground_radii = std::collections::HashMap::new();
        for bytes in sources {
            let Ok(doc) = Document::parse_native(bytes, Limits::default()) else { continue };
            for item in &doc.items {
                let Item::Node(node) = item else { continue };
                let atoms: Vec<&str> = node.header.tokens.iter().filter(|t| t.kind == TokenKind::Atom).filter_map(|t| doc.text(t.span)).collect();
                let Some(kind) = atoms.first() else { continue };
                // a header's parent: `Template=Y` or `Inherit=Y`, past the
                // kind and a template's own name
                let parent_after = |skip: usize| atoms.iter().skip(skip).zip(atoms.iter().skip(skip + 1)).find(|(k, _)| k.eq_ignore_ascii_case("template") || k.eq_ignore_ascii_case("inherit")).map(|(_, v)| v.to_ascii_lowercase());
                let view = |node: &Node| {
                    let mut out = (None, None, None);
                    for item in &node.items {
                        let Item::Node(child) = item else { continue };
                        if !doc.header_name(&child.header).is_some_and(|h| h.eq_ignore_ascii_case("View")) {
                            continue;
                        }
                        for item in &child.items {
                            if let Item::Node(n) = item
                                && doc.header_name(&n.header).is_some_and(|h| h.eq_ignore_ascii_case("Swivel"))
                            {
                                // An explicit disabled block overrides inherited motion.
                                out.2 = Some(WindSwivel::parse(&doc, n));
                            }
                            let Item::Property(p) = item else { continue };
                            let (Some(name), Some(value)) = (doc.property_name(p), doc.property_value(p)) else { continue };
                            let value = value.split(';').next().unwrap_or("").trim().trim_matches('"').to_owned();
                            if name.eq_ignore_ascii_case("shadow_type") {
                                out.0 = Some(value);
                            } else if name.eq_ignore_ascii_case("shadow_texture") {
                                out.1 = Some(value);
                            }
                        }
                    }
                    out
                };
                if kind.eq_ignore_ascii_case("template") {
                    let Some(name) = atoms.get(1) else { continue };
                    let (t, x, s) = view(node);
                    templates.insert(name.to_ascii_lowercase(), (parent_after(2), t, x, s));
                } else {
                    let ids = node.items.iter().find_map(|item| match item {
                        Item::Property(p) if doc.property_name(p).is_some_and(|n| n.eq_ignore_ascii_case("ids")) => doc.property_value(p).map(|v| v.trim().trim_matches('"').to_ascii_lowercase()),
                        _ => None,
                    });
                    if let Some(ids) = ids.filter(|s| !s.is_empty()) {
                        let (t, x, s) = view(node);
                        if kind.eq_ignore_ascii_case("thing") {
                            let radii = aspect_radii(&doc, node);
                            if !radii.is_empty() {
                                ground_radii.insert(ids.clone(), radii);
                            } else {
                                ground_radii.remove(&ids);
                            }
                        }
                        things.push((ids, (parent_after(1), t, x, s)));
                    }
                }
            }
        }
        let mut out = std::collections::HashMap::new();
        let mut textures = std::collections::HashMap::new();
        let mut swivels = std::collections::HashMap::new();
        for (ids, (mut parent, mut kind, mut texture, mut swivel)) in things {
            let mut depth = 0;
            while (kind.is_none() || texture.is_none() || swivel.is_none()) && depth < 32 {
                let Some(p) = parent.as_ref().and_then(|p| templates.get(p)) else { break };
                kind = kind.or_else(|| p.1.clone());
                texture = texture.or_else(|| p.2.clone());
                swivel = swivel.or(p.3);
                parent = p.0.clone();
                depth += 1;
            }
            if let Some(s) = swivel.flatten() {
                swivels.insert(ids.clone(), s);
            } else {
                swivels.remove(&ids);
            }
            let mut shadow = match kind.as_deref().map(str::to_ascii_uppercase).as_deref() {
                Some("NONE") => Some(ShadowType::None),
                Some("TEXTURE") => Some(ShadowType::Texture),
                Some("PROJECTED") => Some(ShadowType::Projected),
                Some("STENCIL") => Some(ShadowType::Stencil),
                _ => None,
            };
            let has_texture = texture.as_deref().is_some_and(|t| !t.is_empty() && !t.eq_ignore_ascii_case("null"));
            if !has_texture {
                shadow = shadow.map(|_| ShadowType::None);
            } else if shadow == Some(ShadowType::None) {
                shadow = Some(ShadowType::Texture);
            }
            if shadow == Some(ShadowType::Texture) && let Some(path) = texture {
                let path = path.replace('\\', "/");
                let stem = path.trim_start_matches('/').rsplit_once('.').map(|(s, _)| s);
                if let Some(stem) = stem.filter(|p| !p.contains('%')) {
                    textures.insert(ids.clone(), format!("/assets/converted/textures/{stem}.png"));
                }
            } else {
                textures.remove(&ids);
            }
            out.insert(ids, shadow.unwrap_or(ShadowType::None));
        }
        ShadowTypes { kinds: out, textures, swivels, ground_radii }
    }
}

/// Warm everything in parallel in the background (called once at startup).
pub fn start(reconstruction: PathBuf) {
    let Some(root) = reconstruction.parent().map(Path::to_path_buf) else { return };
    let started = std::time::Instant::now();
    let jobs: Vec<Box<dyn FnOnce() + Send>> = vec![
        {
            let r = reconstruction.clone();
            Box::new(move || {
                let _ = fixes(&r);
            })
        },
        {
            let root = root.clone();
            Box::new(move || {
                let _ = game_data(&root);
                let _ = generals(&root);
            })
        },
        {
            let root = root.clone();
            Box::new(move || {
                let _ = ai_data(&root);
            })
        },
        {
            let root = root.clone();
            Box::new(move || {
                let _ = random_maps(&root);
            })
        },
        {
            let root = root.clone();
            Box::new(move || {
                let _ = film(&root);
                let _ = registries(&root);
            })
        },
        // appended by the effects and sound owner
        {
            let root = root.clone();
            Box::new(move || {
                let _ = effects(&root);
            })
        },
        {
            let r = reconstruction.clone();
            Box::new(move || {
                SOUNDS_REQUESTED.store(true, std::sync::atomic::Ordering::SeqCst);
                let _ = sounds(&r);
            })
        },
        // appended by the scene owner
        {
            let r = reconstruction.clone();
            Box::new(move || {
                let _ = shadow_types(&r);
            })
        },
    ];
    std::thread::spawn(move || {
        std::thread::scope(|s| {
            for job in jobs {
                s.spawn(job);
            }
        });
        bevy::log::info!("preload: battle data ready in {:.0} ms", started.elapsed().as_secs_f64() * 1000.0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(source: &str) -> ShadowTypes {
        ShadowTypes::parse(vec![source.as_bytes().to_vec()])
    }

    #[test]
    fn shadow_radius_uses_the_selected_aspect_and_its_prefix() {
        let t = table("[Thing]\n{\nIDS = pine\n[View]\n{\nresource_prefix = Pine/Tree\n\
                       [Aspect]\n{\nmodel = %s01.nif\nground_size = 0.5,0.5\n}\n\
                       [Aspect]\n{\naspect_prefix = 02\nground_size = 0.6, 0.8\n}\n\
                       [Aspect]\n{\nmodel = %s03.nif\nground_size = 0,0\n}\n}\n}\n");
        assert_eq!(t.ground_radius("PINE", "Doodads/Pine/Tree01.nif"), Some(0.5_f32.hypot(0.5)));
        assert_eq!(t.ground_radius("pine", "pine/tree02.nif"), Some(1.0));
        assert_eq!(t.ground_radius("pine", "pine/tree03.nif"), None);
        assert_eq!(t.ground_radius("pine", "alpine/tree01.nif"), None);
    }

    #[test]
    fn wind_swivel_inherits_only_an_enabled_base_pivot() {
        let t = table("[Template Pine]\n{\n[View]\n{\n[Swivel]\n{\nswivel_node_ids = base\nwind_sway = true\nswivel_inertia = 2.0\nspring_constant = .1\nswivel_mass = 1500\nsway_speed = .75\nsway_strength = 10\n}\n}\n}\n\
                       [Thing Template=Pine]\n{\nIDS = tree\n}\n\
                       [Thing Template=Pine]\n{\nIDS = stump\n[View]\n{\n[Swivel]\n{\nwind_sway = false\n}\n}\n}\n");
        assert_eq!(t.wind("Tree"), Some(WindSwivel { inertia: 2.0, spring: 0.1, speed: 0.75, strength: 10.0 }));
        assert_eq!(t.wind("stump"), None);
        assert_eq!(t.wind("house"), None);
    }

    /// The field rules of 0x49DC40 over a template chain.
    #[test]
    fn shadow_types_follow_the_chain_and_the_native_rules() {
        let t = table(
            "[Template Object]\n{\n\t[View]\n\t{\n\t\tstring shadow_texture = null\n\t\tstring shadow_type = NONE\n\t}\n}\n\
             [Template Actor Inherit=Object]\n{\n}\n\
             [Template Building Inherit=Actor]\n{\n\t[View]\n\t{\n\t\tshadow_type = STENCIL\n\t\tshadow_texture = /effects/shadows/UnitShadow.dds\n\t}\n}\n\
             [template Hut Template=Building]\n{\n}\n\
             [Thing Template=Hut]\n{\n\tIDS = hut\n}\n\
             [Thing Template=Actor]\n{\n\tIDS = rock\n}\n\
             [Thing Template=Actor]\n{\n\tIDS = grass\n\t[View]\n\t{\n\t\tshadow_type = NONE\n\t}\n}\n\
             [Thing Template=Hut]\n{\n\tIDS = docks\n\t[View]\n\t{\n\t\tshadow_type = NONE\n\t}\n}\n\
             [Thing Template=Actor]\n{\n\tIDS = stone\n\t[View]\n\t{\n\t\tshadow_type = STENCIL\n\t}\n}\n",
        );
        // through Template= and Inherit= to the template that sets them
        assert_eq!(t.get("HUT"), Some(ShadowType::Stencil));
        // nothing set on the way: Object's NONE
        assert_eq!(t.get("rock"), Some(ShadowType::None));
        assert_eq!(t.get("grass"), Some(ShadowType::None));
        // NONE with an inherited texture becomes TEXTURE
        assert_eq!(t.get("docks"), Some(ShadowType::Texture));
        assert_eq!(t.texture("DOCKS"), Some("/assets/converted/textures/effects/shadows/UnitShadow.png"));
        assert!(t.texture("stone").is_none());
        // a shadow without a texture has none
        assert_eq!(t.get("stone"), Some(ShadowType::None));
        assert_eq!(t.get("unknown"), None);
    }

    /// The shipped things, when the original data is present.
    #[test]
    fn shadow_types_of_the_shipped_things() {
        let Some(root) = crate::ui::reconstruction_root() else { return };
        let t = shadow_types(&root).unwrap();
        assert_eq!(t.get("temperate_bridge"), Some(ShadowType::Stencil));
        assert_eq!(t.get("arctic_grasstall"), Some(ShadowType::None));
    }

    #[test]
    fn resolve_original_prefers_extracted_file_before_archive() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let recon = std::env::temp_dir().join(format!("aa-preload-orig-{}-{nanos}", std::process::id()));
        let extracted = recon.join("assets/original/Video/Campaign/AlliesIntro.bik");
        std::fs::create_dir_all(extracted.parent().unwrap()).unwrap();
        std::fs::write(&extracted, b"extracted").unwrap();

        let got = resolve_original(Some(&recon), "Video", "Campaign/AlliesIntro.bik").unwrap();
        assert_eq!(got, extracted);

        let _ = std::fs::remove_dir_all(&recon);
    }
}
