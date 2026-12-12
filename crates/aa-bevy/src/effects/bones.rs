//! FX attachment locations (Data/Game/bones*.tgi: Bone IDS -> NIF node
//! name) on the drawn actors. Animated actors use their original rig at the
//! very clip and frame battle_view draws (same clip choice, same 20 Hz frame
//! cache time); other models use the NIF node's bind transform read with the
//! native NiStream port (aa-formats::nif). Everything is render space
//! (native x, y, z -> x, z, -y).
use aa_animation::{AnimatedAsset, Channel, NodeTrack, RotationChannel};
use aa_play::{Activity, ActorId};
use bevy::math::{Mat3, Mat4, Vec3};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// battle_view's animation frame cache rate.
const FRAME_RATE: f32 = 20.0;

/// Native (x, y, z) -> render (x, z, -y) as a matrix.
const TO_RENDER: Mat4 = super::player::NIF_TO_RENDER;

pub struct RigBones {
    asset: AnimatedAsset,
    nodes: HashMap<String, usize>,
    /// Per clip: node -> its track index.
    tracks: Vec<Vec<Option<usize>>>,
    /// First skinned mesh: (mesh node, skin offset, skeleton root).
    skin: Option<(usize, Mat4, usize)>,
    idle: Option<usize>,
    moving: Option<usize>,
    attack: Option<usize>,
    deaths: Vec<usize>,
}

/// Bind-pose node transforms of a static model (render-space model matrices).
pub struct NifBones {
    nodes: HashMap<String, Mat4>,
    /// Node -> its parent node (lower case).
    parents: HashMap<String, String>,
}

pub enum Source {
    Rig(Box<RigBones>),
    Nif(NifBones),
    None,
}

#[derive(Default, Clone)]
pub struct Bones {
    /// Lower-case original NIF path -> rig file (game/ rigs preferred), the
    /// same index battle_view builds.
    rig_files: HashMap<String, PathBuf>,
    data_root: PathBuf,
    cache: HashMap<String, Arc<Source>>,
}

fn rig_source(text: &str) -> Option<String> {
    let at = text.find("\"source\"")?;
    let rest = &text[at + 8..];
    let start = rest.find('"')? + 1;
    let end = rest[start..].find('"')? + start;
    Some(rest[start..end].to_owned())
}

/// The actor and effect loaders must select the same file. Look up the
/// model name without reading entire animation tracks on the loading frame.
pub(crate) fn rig_index(rig_dir: &Path) -> HashMap<String, PathBuf> {
    let mut files = HashMap::new();
    for dir in [rig_dir.to_path_buf(), rig_dir.join("game")] {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.to_string_lossy().ends_with(".rig.json") {
                continue;
            }
            let Ok(file) = std::fs::File::open(&path) else { continue };
            if let Some(source) = read_source(file) {
                let key = source.to_ascii_lowercase().replace('\\', "/");
                // game/ rigs include the battle clips and take precedence.
                if dir.ends_with("game") || !files.contains_key(&key) {
                    files.insert(key, path);
                }
            }
        }
    }
    files
}

impl Bones {
    pub fn new(rig_dir: Option<&Path>, data_root: PathBuf) -> Self {
        let rig_files = rig_dir.map(rig_index).unwrap_or_default();
        Self { rig_files, data_root, cache: HashMap::new() }
    }

    /// Load every indexed rig now, in parallel (the loader thread), so the
    /// first shots do not stall a frame on JSON parsing.
    pub fn preload_rigs(&mut self) {
        use rayon::prelude::*;
        let files: Vec<(String, PathBuf)> = self.rig_files.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let loaded: Vec<(String, Arc<Source>)> = files
            .par_iter()
            .filter_map(|(key, file)| AnimatedAsset::load(file).ok().map(|a| (key.clone(), Arc::new(Source::Rig(Box::new(RigBones::new(a)))))))
            .collect();
        self.cache.extend(loaded);
    }

    /// Read the node tables of these (non-rig) models now, in parallel (the
    /// preload job), so a battle's first effects at bones do not read NIFs.
    pub fn preload_models(&mut self, models: &[String]) {
        use rayon::prelude::*;
        let mut keys: Vec<String> = models.iter().map(|m| m.to_ascii_lowercase().replace('\\', "/")).filter(|k| !self.cache.contains_key(k) && !self.rig_files.contains_key(k)).collect();
        keys.sort();
        keys.dedup();
        let root = self.data_root.clone();
        let loaded: Vec<(String, Arc<Source>)> = keys.par_iter().map(|k| (k.clone(), Arc::new(nif_bones(&root, k).map_or(Source::None, Source::Nif)))).collect();
        self.cache.extend(loaded);
    }

    /// The bone source of a model (loaded once).
    pub fn source(&mut self, model: &str) -> Arc<Source> {
        let key = model.to_ascii_lowercase().replace('\\', "/");
        if let Some(s) = self.cache.get(&key) {
            return s.clone();
        }
        let source = if let Some(file) = self.rig_files.get(&key) {
            match AnimatedAsset::load(file) {
                Ok(asset) => Source::Rig(Box::new(RigBones::new(asset))),
                Err(_) => Source::None,
            }
        } else {
            match nif_bones(&self.data_root, &key) {
                Some(b) => Source::Nif(b),
                None => Source::None,
            }
        };
        let source = Arc::new(source);
        self.cache.insert(key, source.clone());
        source
    }
}

fn read_source(mut file: impl std::io::Read) -> Option<String> {
    use std::io::Read;
    let mut buf = Vec::with_capacity(4096);
    file.by_ref().take(4096).read_to_end(&mut buf).ok()?;
    let source = rig_source(&String::from_utf8_lossy(&buf));
    if source.is_some() || buf.len() < 4096 {
        return source;
    }
    // Custom exports can place source after other fields or split a UTF-8
    // character at the boundary. Preserve the original bytes for the retry.
    file.read_to_end(&mut buf).ok()?;
    rig_source(std::str::from_utf8(&buf).ok()?)
}

#[test]
fn rig_index_skips_animation_tracks_and_handles_late_headers() {
    let mut head = std::io::Cursor::new(format!(r#"{{"source":"unit.nif","tracks":"{}"}}"#, "x".repeat(8192)));
    assert_eq!(read_source(&mut head).as_deref(), Some("unit.nif"));
    assert_eq!(head.position(), 4096);
    let late = format!(r#"{{"other":"{}","source":"custom.nif"}}"#, "x".repeat(4072));
    assert_eq!(read_source(late.as_bytes()).as_deref(), Some("custom.nif"));
}

impl RigBones {
    fn new(asset: AnimatedAsset) -> Self {
        let nodes = asset.nodes.iter().enumerate().map(|(i, n)| (n.name.to_ascii_lowercase(), i)).collect();
        let tracks = asset
            .clips
            .iter()
            .map(|c| {
                let mut t = vec![None; asset.nodes.len()];
                for (k, track) in c.tracks.iter().enumerate() {
                    if track.node < t.len() {
                        t[track.node] = Some(k);
                    }
                }
                t
            })
            .collect();
        let skin = asset.meshes.iter().find_map(|m| m.skin.as_ref().map(|s| (m.node, Mat4::from_cols_array_2d(&s.skin_offset), s.skeleton_root)));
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
        Self { asset, nodes, tracks, skin, idle, moving, attack, deaths }
    }

    /// battle_view's `Rig::clip_for` and frame quantisation.
    fn clip_time(&self, actor: ActorId, activity: Activity, since: f32, now: f32, death: Option<&str>) -> Option<(usize, f32)> {
        let phase = (actor as f32 * 0.618_034).fract() * 4.0;
        let (clip, t, looped) = match activity {
            Activity::Moving => (self.moving.or(self.idle)?, now + phase, true),
            Activity::Attacking => (self.attack.or(self.idle)?, now - since, true),
            Activity::Dying | Activity::Dead => {
                let chosen = death.and_then(|name| self.asset.clips.iter().position(|c| c.name.eq_ignore_ascii_case(name)));
                let clip = match chosen {
                    Some(c) => c,
                    None => *self.deaths.get(actor as usize % self.deaths.len().max(1))?,
                };
                let t = if activity == Activity::Dead { f32::MAX / 4.0 } else { now - since };
                (clip, t, false)
            }
            _ => (self.idle?, now + phase, true),
        };
        let duration = self.asset.clips.get(clip)?.duration.max(1.0 / FRAME_RATE);
        let t = if looped { t.rem_euclid(duration) } else { t.clamp(0.0, duration) };
        let index = (t * FRAME_RATE).floor();
        Some((clip, (index / FRAME_RATE).clamp(0.0, duration)))
    }

    /// Native-space global matrix of one node at a clip time (its parent
    /// chain only).
    fn global(&self, index: usize, clip: Option<usize>, time: f32) -> Mat4 {
        let tracks = clip.and_then(|c| Some((self.tracks.get(c)?, self.asset.clips.get(c)?)));
        let mut m = Mat4::IDENTITY;
        let mut chain = [0usize; 32];
        let mut n = 0;
        let mut i = Some(index);
        while let Some(k) = i {
            if n == chain.len() || k >= self.asset.nodes.len() {
                break;
            }
            chain[n] = k;
            n += 1;
            i = self.asset.nodes[k].parent.filter(|&p| p < k);
        }
        for &k in chain[..n].iter().rev() {
            let track: Option<&NodeTrack> = tracks.and_then(|(t, c)| t[k].map(|j| &c.tracks[j]));
            m *= local_matrix(&self.asset.nodes[k], track, time);
        }
        m
    }

    /// Render-space model matrix of a node for what battle_view draws.
    pub fn node(&self, name: &str, actor: ActorId, activity: Activity, since: f32, now: f32, death: Option<&str>) -> Option<Mat4> {
        let index = *self.nodes.get(&name.to_ascii_lowercase())?;
        let (clip, t) = self.clip_time(actor, activity, since, now, death).map_or((None, 0.0), |(c, t)| (Some(c), t));
        let mut m = self.global(index, clip, t);
        // Skinned geometry is drawn as G(mesh) * offset * G(root)^-1 * G(bone).
        if let Some((mesh, offset, root)) = self.skin
            && mesh < self.asset.nodes.len()
            && root < self.asset.nodes.len()
        {
            let g_root = self.global(root, clip, t);
            if g_root.determinant().abs() > 1e-12 {
                m = self.global(mesh, clip, t) * offset * g_root.inverse() * m;
            }
        }
        Some(TO_RENDER * m * TO_RENDER.inverse())
    }
}

/// aa-animation's linear key sampling (lib.rs `interval` / `local_matrix`).
fn interval<T>(channel: &Channel<T>, time: f32) -> Option<(&T, &T, f32)> {
    let keys = &channel.keys;
    let first = keys.first()?;
    let next = keys.partition_point(|k| k.time <= time);
    if next == 0 {
        return Some((&first.value, &first.value, 0.0));
    }
    if next == keys.len() {
        let last = &keys[next - 1].value;
        return Some((last, last, 0.0));
    }
    let a = &keys[next - 1];
    let b = &keys[next];
    Some((&a.value, &b.value, (time - a.time) / (b.time - a.time)))
}
fn quaternion_matrix([x, y, z, w]: [f32; 4]) -> Mat3 {
    Mat3::from_cols(
        Vec3::new(1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)),
        Vec3::new(2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)),
        Vec3::new(2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)),
    )
}
fn slerp(a: &[f32; 4], b: &[f32; 4], t: f32) -> [f32; 4] {
    if std::ptr::eq(a, b) {
        return *a;
    }
    let a = a.map(f64::from);
    let mut b = b.map(f64::from);
    let t = f64::from(t);
    let mut dot = a.iter().zip(b).map(|(v, w)| v * w).sum::<f64>();
    if dot < 0.0 {
        b = b.map(|v| -v);
        dot = -dot;
    }
    dot = dot.clamp(-1.0, 1.0);
    let q: [f64; 4] = if dot < 0.9995 {
        let theta = dot.acos();
        let sin = theta.sin();
        std::array::from_fn(|i| (((1.0 - t) * theta).sin() * a[i] + (t * theta).sin() * b[i]) / sin)
    } else {
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
    };
    let length = q.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-12);
    q.map(|v| (v / length) as f32)
}
fn local_matrix(node: &aa_animation::RigNode, track: Option<&NodeTrack>, time: f32) -> Mat4 {
    let mut translation = Vec3::from(node.translation);
    let mut scale = node.scale;
    let mut rotation = Mat3::from_cols_array_2d(&node.rotation);
    if let Some(track) = track {
        let time = time.clamp(track.start, track.stop);
        if let Some((a, b, t)) = interval(&track.translation, time) {
            translation = Vec3::from(*a).lerp(Vec3::from(*b), t);
        }
        if let Some((a, b, t)) = interval(&track.scale, time) {
            scale = a + (b - a) * t;
        }
        if let RotationChannel::Quaternion { channel } = &track.rotation
            && let Some((a, b, t)) = interval(channel, time)
        {
            rotation = quaternion_matrix(slerp(a, b, t));
        }
    }
    Mat4::from_cols((rotation.x_axis * scale).extend(0.0), (rotation.y_axis * scale).extend(0.0), (rotation.z_axis * scale).extend(0.0), translation.extend(1.0))
}

/// Case-insensitive file lookup below `root` for a Data-relative path.
/// The loose data folder the battle lies on (a profile's `data`, a mod): its files replace
/// the archive's, as the original's file system has them do (0x85B040). `None` for the stock
/// data. Set while a film on a folder loads, cleared when the battle ends.
static FOLDER: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

pub fn set_folder(folder: Option<PathBuf>) {
    if let Ok(mut f) = FOLDER.write() {
        *f = folder;
    }
}

pub fn folder() -> Option<PathBuf> {
    FOLDER.read().ok().and_then(|f| f.clone())
}

/// A file of the original data, by case-insensitive path: the battle's folder first.
pub fn find_file(root: &Path, rel: &str) -> Option<PathBuf> {
    if root.ends_with("assets/original/Data")
        && let Some(folder) = folder()
        && let Some(own) = find_in(&folder, rel)
    {
        return Some(own);
    }
    find_in(root, rel)
}

pub fn find_in(root: &Path, rel: &str) -> Option<PathBuf> {
    let direct = root.join(rel);
    if direct.exists() {
        return Some(direct);
    }
    let mut dir = root.to_path_buf();
    for part in rel.split(['/', '\\']).filter(|p| !p.is_empty()) {
        let entries = std::fs::read_dir(&dir).ok()?;
        let found = entries.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part))?;
        dir = found.path();
    }
    Some(dir)
}

/// Bind-pose node transforms of an original NIF (native NiStream port).
fn nif_bones(data_root: &Path, rel: &str) -> Option<NifBones> {
    use aa_formats::nif::Value;
    let path = find_file(data_root, rel)?;
    let bytes = std::fs::read(path).ok()?;
    let file = aa_formats::nif::load(&bytes).ok()?;
    let floats = |v: Option<&Value>| -> Option<Vec<f32>> {
        match v? {
            Value::F32s(w) => Some(w.iter().map(|b| f32::from_bits(*b)).collect()),
            Value::F32(b) => Some(vec![f32::from_bits(*b)]),
            _ => None,
        }
    };
    let mut nodes = HashMap::new();
    let mut parents = HashMap::new();
    let mut stack: Vec<(usize, Mat4, Option<String>)> = file.top_level.iter().flatten().map(|&i| (i, Mat4::IDENTITY, None)).collect();
    let mut seen = vec![false; file.objects.len()];
    while let Some((i, parent, parent_name)) = stack.pop() {
        if i >= file.objects.len() || seen[i] {
            continue;
        }
        seen[i] = true;
        let o = &file.objects[i];
        let t = floats(o.fields.get("translation")).filter(|v| v.len() >= 3);
        let r = floats(o.fields.get("rotation")).filter(|v| v.len() >= 9);
        let s = floats(o.fields.get("scale")).and_then(|v| v.first().copied()).unwrap_or(1.0);
        let local = match (t, r) {
            (Some(t), Some(r)) => {
                // Stored triples are rows of the column-vector matrix (extract.rs).
                let rot = Mat3::from_cols_array(&[r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7], r[8]]).transpose();
                Mat4::from_cols((rot.x_axis * s).extend(0.0), (rot.y_axis * s).extend(0.0), (rot.z_axis * s).extend(0.0), Vec3::new(t[0], t[1], t[2]).extend(1.0))
            }
            _ => Mat4::IDENTITY,
        };
        let world = parent * local;
        let mut own = parent_name.clone();
        if let Some(Value::Str(Some(name))) = o.fields.get("name") {
            let name = String::from_utf8_lossy(name).to_ascii_lowercase();
            nodes.entry(name.clone()).or_insert(TO_RENDER * world * TO_RENDER.inverse());
            if let Some(p) = parent_name {
                parents.entry(name.clone()).or_insert(p);
            }
            own = Some(name);
        }
        if let Some(children) = file.children.get(i) {
            for c in children.iter().flatten() {
                stack.push((*c, world, own.clone()));
            }
        }
    }
    (!nodes.is_empty()).then_some(NifBones { nodes, parents })
}

impl Source {
    /// Render-space model matrix of the bone `name` (NIF node name).
    pub fn node(&self, name: &str, actor: ActorId, activity: Activity, since: f32, now: f32, death: Option<&str>) -> Option<Mat4> {
        match self {
            Source::Rig(r) => r.node(name, actor, activity, since, now, death),
            Source::Nif(n) => n.nodes.get(&name.to_ascii_lowercase()).copied(),
            Source::None => None,
        }
    }

    /// Whether node `name` lies below node `ancestor` (NIF node names).
    pub fn under(&self, name: &str, ancestor: &str) -> bool {
        let (name, ancestor) = (name.to_ascii_lowercase(), ancestor.to_ascii_lowercase());
        match self {
            Source::Rig(r) => {
                let Some(&mut_index) = r.nodes.get(&name) else { return false };
                let mut i = Some(mut_index);
                while let Some(k) = i {
                    if r.asset.nodes[k].name.eq_ignore_ascii_case(&ancestor) {
                        return true;
                    }
                    i = r.asset.nodes[k].parent.filter(|&p| p < k);
                }
                false
            }
            Source::Nif(n) => {
                let mut cur = name;
                for _ in 0..64 {
                    if cur == ancestor {
                        return true;
                    }
                    match n.parents.get(&cur) {
                        Some(p) => cur = p.clone(),
                        None => return false,
                    }
                }
                false
            }
            Source::None => false,
        }
    }
}
