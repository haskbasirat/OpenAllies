//! Original UI artwork as Bevy images.
//!
//! Paths arrive from aa-ui's draw list already resolved (`/UI/%s/...` ->
//! the resolution folder). Lookup order follows the egui client
//! (aa-client `ui_tex.rs`): the nation skin (`Skins/<NATION>/...`) first
//! when the draw list names one, then the original Data file, its converted
//! PNG copy (TGAs), and the 1280/800 resolution folders.
//!
//! Sampling is POINT with clamp addressing like the original UI samplers
//! (AA.exe 0x742200); `Address::Wrap` quads get repeat addressing. Quads
//! drawn without `alpha_blending` use the ALPHATEST variant: texels with
//! alpha 0 are discarded and the rest drawn opaque (0x742CC0 / 0x743750),
//! which a 0/255 alpha drawn with blending reproduces exactly.
use bevy::asset::RenderAssetUsages;
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use std::sync::{Arc, Mutex, mpsc};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Variant {
    /// Alpha reduced to 0/255 (non-blended UI sprites).
    pub alpha_test: bool,
    pub wrap_u: bool,
    pub wrap_v: bool,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Key {
    pub path: String,
    pub skin: Option<String>,
    pub variant: Variant,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub image: Handle<Image>,
    pub size: [u32; 2],
}

type Pixels = (u32, u32, Vec<u8>);

enum TextureState {
    Waiting { in_draw_list: bool },
    Ready(Entry),
    Missing,
}

pub struct UiTextures {
    entries: HashMap<Key, TextureState>,
    missing_logged: std::collections::HashSet<String>,
    requests: mpsc::Sender<Key>,
    decoded: Mutex<mpsc::Receiver<(Key, Option<Pixels>)>>,
    warm: Mutex<mpsc::Receiver<Key>>,
    pending: usize,
}

/// Prefetch the common menu button states and backgrounds. The file names
/// and available resolutions come from the installed data. Actual draw-list
/// requests always take priority over further speculation.
fn menu_keys(root: &Path, tx: mpsc::Sender<Key>) {
    let dirs = [
        ("Default/PushButton", false),
        ("Default/Menus/MainMenu", false),
        ("1280/Default/Menus/MainMenu", false),
        ("800/Default/Menus/MainMenu", false),
        ("Default/Menus/Lobby", true),
        ("1280/Default/Menus/Lobby", true),
        ("Default/DropDown", true),
        ("Default/Menus/Staging", true),
        ("1280/Default/Menus/Staging", true),
    ];
    for (dir, alpha_test) in dirs {
        let Ok(files) = std::fs::read_dir(root.join("assets/original/Data/UI").join(dir)) else { continue };
        for entry in files.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
            if !name.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("tga") || ext.eq_ignore_ascii_case("png")) {
                continue;
            }
            let key = Key { path: format!("/UI/{dir}/{name}"), skin: None, variant: Variant { alpha_test, ..default() } };
            if tx.send(key).is_err() { return; }
        }
    }
}

fn png_name(rel: &str) -> String {
    match rel.rsplit_once('.') {
        Some((stem, _)) => format!("{stem}.png"),
        None => format!("{rel}.png"),
    }
}

impl UiTextures {
    /// `root` is the reconstruction folder.
    pub fn new(root: &Path) -> Self {
        // Don't join the shared Rayon pool here. During startup it is busy
        // loading the battlefield, even when the UI asks for one tiny icon.
        let (requests, jobs) = mpsc::channel::<Key>();
        let jobs = Arc::new(Mutex::new(jobs));
        let (results, decoded) = mpsc::sync_channel(32);
        for worker in 0..2 {
            let (root, jobs, results) = (root.to_owned(), jobs.clone(), results.clone());
            std::thread::Builder::new().name(format!("ui-textures-{worker}")).spawn(move || loop {
                // Hold the receiver only while taking a job, never during I/O.
                let job = jobs.lock().expect("UI texture queue").recv();
                let Ok(key) = job else { break };
                let pixels = Self::decode(&root, &key);
                if results.send((key, pixels)).is_err() { break; }
            }).expect("UI texture worker");
        }
        let (tx, warm) = mpsc::channel();
        let source = root.to_owned();
        std::thread::spawn(move || menu_keys(&source, tx));
        Self {
            entries: HashMap::new(), missing_logged: Default::default(), requests,
            decoded: Mutex::new(decoded), warm: Mutex::new(warm), pending: 0,
        }
    }

    fn candidates(root: &Path, path: &str, skin: Option<&str>) -> Vec<PathBuf> {
        let rel = path.trim_start_matches('/').replace('\\', "/");
        let mut out = Vec::new();
        if let Some(s) = skin {
            out.push(root.join("assets/original/Skins").join(s).join(&rel));
            out.push(root.join("assets/converted/skins").join(s).join(png_name(&rel)));
            out.push(root.join("assets/original/Skins").join(s).join(png_name(&rel)));
        }
        let png = png_name(&rel);
        // a PNG is read as shipped; a TGA / DDS from its converted copy
        // (the converted folder holds PNG conversions of TGAs that can share
        // a shipped PNG's name, e.g. SliderBar/GripUnpressed.tga/.png)
        if rel.to_ascii_lowercase().ends_with(".png") {
            out.push(root.join("assets/original/Data").join(&rel));
            out.push(root.join("assets/converted/textures").join(&png));
        } else {
            out.push(root.join("assets/converted/textures").join(&png));
            out.push(root.join("assets/original/Data").join(&rel));
            out.push(root.join("assets/original/Data").join(&png));
        }
        if let Some(r) = rel.strip_prefix("UI/") {
            for res in ["1280/Default", "800/Default"] {
                out.push(root.join("assets/converted/textures/UI").join(res).join(png_name(r)));
                out.push(root.join("assets/original/Data/UI").join(res).join(r));
            }
        }
        out
    }

    fn decode(root: &Path, key: &Key) -> Option<(u32, u32, Vec<u8>)> {
        // a skinned path only when the skin has the file (aa-client get_skinned)
        let mut lists = Vec::new();
        if key.skin.is_some() {
            lists.push(Self::candidates(root, &key.path, key.skin.as_deref()).into_iter().take(3).collect::<Vec<_>>());
        }
        lists.push(Self::candidates(root, &key.path, None));
        for list in lists {
            for c in list {
                if !c.is_file() {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&c) else { continue };
                let Ok(img) = image::load_from_memory(&bytes) else { continue };
                let mut rgba = img.into_rgba8();
                if key.variant.alpha_test {
                    for p in rgba.pixels_mut() {
                        p[3] = if p[3] > 0 { 255 } else { 0 };
                    }
                }
                return Some((rgba.width(), rgba.height(), rgba.into_raw()));
            }
        }
        None
    }

    /// A miss queues exactly one decode. A later visible lookup can promote
    /// an already queued prefetch without duplicating it.
    pub fn request(&mut self, key: Key, visible: bool) -> Option<&Entry> {
        let state = self.entries.entry(key).or_insert_with_key(|key| {
            if self.requests.send(key.clone()).is_err() {
                error!("UI texture workers stopped");
                return TextureState::Missing;
            }
            self.pending += 1;
            TextureState::Waiting { in_draw_list: visible }
        });
        match state {
            TextureState::Ready(entry) => Some(entry),
            TextureState::Waiting { in_draw_list } => {
                *in_draw_list |= visible;
                None
            }
            TextureState::Missing => None,
        }
    }

    /// Poll even on a static menu. A visible texture arrival invalidates the
    /// cached geometry, whereas a cursor frame or a speculative fetch does not.
    pub fn poll(&mut self, images: &mut Assets<Image>) -> bool {
        let mut redraw = false;
        let mut upload_bytes = 0;
        let rx = self.decoded.get_mut().expect("UI texture results");
        for _ in 0..64 {
            let Ok((key, decoded)) = rx.try_recv() else { break };
            self.pending -= 1;
            let Some(state) = self.entries.get_mut(&key) else { continue };
            *state = if let Some((w, h, data)) = decoded {
                redraw |= matches!(state, TextureState::Waiting { in_draw_list: true });
                upload_bytes += data.len();
                let image = images.add(make_image(w, h, data, key.variant, false));
                TextureState::Ready(Entry { image, size: [w,h] })
            } else {
                if self.missing_logged.insert(key.path.clone()) {
                    warn!("UI image not found: {}", key.path);
                }
                TextureState::Missing
            };
            if upload_bytes >= 4 * 1024 * 1024 { break; }
        }
        while self.pending < 8 {
            let Ok(key) = self.warm.get_mut().expect("menu artwork queue").try_recv() else { break };
            self.request(key, false);
        }
        redraw
    }
}

pub fn sampler(variant: Variant) -> ImageSampler {
    let mode = |w: bool| if w { ImageAddressMode::Repeat } else { ImageAddressMode::ClampToEdge };
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: mode(variant.wrap_u),
        address_mode_v: mode(variant.wrap_v),
        mag_filter: ImageFilterMode::Nearest,
        min_filter: ImageFilterMode::Nearest,
        mipmap_filter: ImageFilterMode::Nearest,
        ..default()
    })
}

/// `dynamic` keeps the pixels in the main world so they can be rewritten
/// (glyph atlas pages, video frames).
pub fn make_image(w: u32, h: u32, data: Vec<u8>, variant: Variant, dynamic: bool) -> Image {
    let mut image = Image::new(
        Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        if dynamic { RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD } else { RenderAssetUsages::RENDER_WORLD },
    );
    image.sampler = sampler(variant);
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_texture_promotes_prefetch_and_invalidates_a_static_draw_once() {
        let root = std::env::temp_dir().join(format!(
            "aa-texture-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let data = root.join("assets/original/Data");
        std::fs::create_dir_all(&data).unwrap();
        let file = data.join("test.png");
        image::RgbaImage::from_pixel(2, 1, image::Rgba([11, 12, 13, 127])).save(&file).unwrap();
        let mut textures = UiTextures::new(&root);
        let mut images = Assets::<Image>::default();
        let key = Key { path: "/test.png".into(), skin: None, variant: Variant::default() };
        assert!(textures.request(key.clone(), false).is_none());
        assert!(textures.request(key.clone(), true).is_none());
        assert_eq!(textures.pending, 1);
        let mut opaque = key.clone();
        opaque.variant.alpha_test = true;
        assert!(textures.request(opaque.clone(), false).is_none());
        let missing = Key { path: "/absent.png".into(), ..key.clone() };
        assert!(textures.request(missing.clone(), true).is_none());
        assert_eq!(textures.pending, 3);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut redraws = 0;
        while textures.pending != 0 {
            assert!(std::time::Instant::now() < deadline, "decode worker stalled");
            redraws += usize::from(textures.poll(&mut images));
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(redraws, 1);
        for (lookup, alpha) in [(key, 127), (opaque, 255)] {
            let entry = textures.request(lookup, true).unwrap();
            assert_eq!(entry.size, [2, 1]);
            assert_eq!(images.get(&entry.image).unwrap().data.as_ref().unwrap()[3], alpha);
        }
        assert!(textures.request(missing, true).is_none());
        assert_eq!(textures.pending, 0);
        assert!(!textures.poll(&mut images));
        drop(textures);
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(data).unwrap();
        std::fs::remove_dir(root.join("assets/original")).unwrap();
        std::fs::remove_dir(root.join("assets")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
