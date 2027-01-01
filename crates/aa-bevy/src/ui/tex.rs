//! Original UI artwork as Bevy images.
//!
//! Paths arrive from aa-ui's draw list already resolved (`/UI/%s/...` ->
//! the resolution folder). Lookup order follows the egui client
//! (aa-client `ui_tex.rs`): the nation skin (`Skins/<NATION>/...`) first
//! when the draw list names one, then the selected loose Data overlay,
//! the original Data file, its converted
//! PNG copy (TGAs), and the 1280/800 resolution folders.
//!
//! Sampling is POINT with clamp addressing like the original UI samplers
//! (AA.exe 0x742200); `Address::Wrap` quads get repeat addressing. Quads
//! drawn without `alpha_blending` use the ALPHATEST variant: texels with
//! alpha 0 are discarded and the rest drawn opaque (0x742CC0 / 0x743750),
//! which a 0/255 alpha drawn with blending reproduces exactly.
use aa_ui::fs::DataRoot;
use bevy::asset::RenderAssetUsages;
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use std::sync::{Arc, Mutex, mpsc};
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Variant {
    /// Alpha reduced to 0/255 (non-blended UI sprites).
    pub alpha_test: bool,
    pub wrap_u: bool,
    pub wrap_v: bool,
    pub finish: Finish,
}

/// What the Modern screens want of an original picture.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Finish {
    #[default]
    None,
    /// Smooth at any size.
    Smooth,
    /// The same, without the black it stands on.
    CutOut,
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
    upcoming: Mutex<mpsc::Receiver<Key>>,
    pub(super) prefetch: Prefetch,
    pending: usize,
}

/// Detached widget loaders can suggest textures without ever waiting on
/// the renderer. A full queue discards hints, never a visible request.
#[derive(Clone)]
pub(super) struct Prefetch(mpsc::SyncSender<Key>);

impl Prefetch {
    pub(super) fn prepared(&self, loader: &mut aa_ui::ui::Ui) {
        let skin = loader.store.root.skin().map(str::to_owned);
        for (path, blend, effect) in loader.take_prepared_art() {
            let variant = super::render::variant(blend, Default::default(), effect);
            if self.0.try_send(Key { path, skin: skin.clone(), variant }).is_err() {
                break;
            }
        }
    }
}

/// Prefetch the common menu button states and backgrounds. The file names
/// and available resolutions come from the installed data. Actual draw-list
/// requests always take priority over further speculation.
fn menu_keys(data: &DataRoot, tx: mpsc::Sender<Key>) {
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
        for name in data.list_dir(&format!("UI/{dir}")) {
            if !name.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("tga") || ext.eq_ignore_ascii_case("png")) {
                continue;
            }
            let key = Key { path: format!("/UI/{dir}/{name}"), skin: None, variant: Variant { alpha_test, ..default() } };
            if tx.send(key).is_err() { return; }
        }
    }
}

/// TGA lacks an identifying signature. Loose files need the same decoder
/// as stock banner layers, even when no converted PNG exists for them.
pub(super) fn read_art(file: &Path) -> Option<image::RgbaImage> {
    let bytes = std::fs::read(file).ok()?;
    let decoded = if file.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("tga")) {
        image::load_from_memory_with_format(&bytes, image::ImageFormat::Tga)
    } else {
        image::load_from_memory(&bytes)
    };
    decoded.ok().map(|img| img.into_rgba8())
}

fn png_name(rel: &str) -> String {
    match rel.rsplit_once('.') {
        Some((stem, _)) => format!("{stem}.png"),
        None => format!("{rel}.png"),
    }
}

impl UiTextures {
    /// `root` is the reconstruction folder.
    pub fn new(root: &Path, data: DataRoot) -> Self {
        // Don't join the shared Rayon pool here. During startup it is busy
        // loading the battlefield, even when the UI asks for one tiny icon.
        let (requests, jobs) = mpsc::channel::<Key>();
        let jobs = Arc::new(Mutex::new(jobs));
        let (results, decoded) = mpsc::sync_channel(32);
        let data = Arc::new(data);
        for worker in 0..2 {
            let (root, data, jobs, results) = (root.to_owned(), data.clone(), jobs.clone(), results.clone());
            std::thread::Builder::new().name(format!("ui-textures-{worker}")).spawn(move || loop {
                // Hold the receiver only while taking a job, never during I/O.
                let job = jobs.lock().expect("UI texture queue").recv();
                let Ok(key) = job else { break };
                let pixels = Self::decode(&root, &data, &key);
                if results.send((key, pixels)).is_err() { break; }
            }).expect("UI texture worker");
        }
        let (tx, warm) = mpsc::channel();
        std::thread::spawn(move || menu_keys(&data, tx));
        let (tx, upcoming) = mpsc::sync_channel(128);
        Self {
            entries: HashMap::new(), missing_logged: Default::default(), requests,
            decoded: Mutex::new(decoded), warm: Mutex::new(warm), pending: 0,
            upcoming: Mutex::new(upcoming), prefetch: Prefetch(tx),
        }
    }

    fn artwork(root: &Path, data: &DataRoot, path: &str, skin: Option<&str>) -> Option<image::RgbaImage> {
        let rel = path.trim_start_matches(['/', '\\']).replace('\\', "/");
        if let Some(s) = skin {
            let original = root.join("assets/original/Skins").join(s);
            let png = png_name(&rel);
            if let Some(img) = read_art(&original.join(&rel))
                .or_else(|| read_art(&root.join("assets/converted/skins").join(s).join(&png)))
                .or_else(|| read_art(&original.join(&png)))
            {
                return Some(img);
            }
        }
        // A converted archive texture can share the name of a different
        // shipped PNG. Resolve the active layer before considering that copy.
        let lookup = |rel: &str| {
            let source = data.locate(rel);
            let png = png_name(rel);
            let converted = root.join("assets/converted/textures").join(&png);
            let is_png = rel.eq_ignore_ascii_case(&png);
            let img = match source {
                Some((layer, file)) if layer != "data" || is_png => read_art(&file).or_else(|| read_art(&converted)),
                Some((_, file)) => read_art(&converted).or_else(|| read_art(&file)),
                None => read_art(&converted),
            };
            if img.is_some() || is_png { img } else { data.find(&png).and_then(|file| read_art(&file)) }
        };
        lookup(&rel).or_else(|| {
            let r = rel.strip_prefix("UI/")?;
            let r = r.strip_prefix("Default/").unwrap_or(r);
            ["1280/Default", "800/Default"].into_iter().find_map(|res| lookup(&format!("UI/{res}/{r}")))
        })
    }

    fn decode(root: &Path, data: &DataRoot, key: &Key) -> Option<Pixels> {
        let mut rgba = Self::artwork(root, data, &key.path, key.skin.as_deref())?;
        if key.variant.alpha_test {
            for p in rgba.pixels_mut() {
                p[3] = if p[3] > 0 { 255 } else { 0 };
            }
        }
        if key.variant.finish == Finish::CutOut {
            cut_out(&mut rgba);
        }
        Some((rgba.width(), rgba.height(), rgba.into_raw()))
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
                let image = images.add(match key.variant.finish {
                    // The window backend needs the original RGBA bytes when
                    // each animation frame is first used as a native cursor.
                    Finish::None => make_image(w, h, data, key.variant, key.path.starts_with("/Cursors/")),
                    _ => super::modern::look::with_mips(image::RgbaImage::from_raw(w, h, data).expect("a decoded picture fills its size")),
                });
                TextureState::Ready(Entry { image, size: [w,h] })
            } else {
                if self.missing_logged.insert(key.path.clone()) {
                    warn!("UI image not found: {}", key.path);
                }
                TextureState::Missing
            };
            if upload_bytes >= 4 * 1024 * 1024 { break; }
        }
        redraw
    }

    /// Called after visible requests. Bound both the number of keys visited
    /// (including cache hits) and outstanding work, leaving a decoder free.
    pub(super) fn prefetch_idle(&mut self) {
        for _ in 0..8 {
            if self.pending != 0 {
                break;
            }
            let Ok(key) = self.upcoming.get_mut().expect("widget artwork queue").try_recv()
                .or_else(|_| self.warm.get_mut().expect("menu artwork queue").try_recv()) else { break };
            self.request(key, false);
        }
    }
}

/// Clears the black round a figure: only what can be reached from the rim, so
/// a dark boot or barrel keeps its own.
fn cut_out(img: &mut image::RgbaImage) {
    let (w, h) = img.dimensions();
    let black = |p: &image::Rgba<u8>| p[3] == 0 || p.0[..3].iter().all(|&c| c <= 12);
    let mut seen = vec![false; (w * h) as usize];
    let mut todo: Vec<(u32, u32)> = (0..w).flat_map(|x| [(x, 0), (x, h - 1)]).chain((0..h).flat_map(|y| [(0, y), (w - 1, y)])).collect();
    while let Some((x, y)) = todo.pop() {
        let at = (y * w + x) as usize;
        if seen[at] || !black(img.get_pixel(x, y)) {
            continue;
        }
        seen[at] = true;
        img.get_pixel_mut(x, y).0 = [0; 4];
        if x > 0 { todo.push((x - 1, y)); }
        if y > 0 { todo.push((x, y - 1)); }
        if x + 1 < w { todo.push((x + 1, y)); }
        if y + 1 < h { todo.push((x, y + 1)); }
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

/// Retain CPU pixels for glyph pages, video frames and window cursors.
pub fn make_image(w: u32, h: u32, data: Vec<u8>, variant: Variant, keep_pixels: bool) -> Image {
    let mut image = Image::new(
        Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        if keep_pixels { RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD } else { RenderAssetUsages::RENDER_WORLD },
    );
    image.sampler = sampler(variant);
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loose_art_precedes_converted_data_and_supports_tga() {
        let temp = std::env::temp_dir().join(format!(
            "aa-loose-art-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let base = temp.join("assets/original/Data");
        let converted = temp.join("assets/converted/textures");
        let loose = temp.join("loose");
        for dir in [&base, &converted, &loose] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let data = DataRoot::with_overlay(&base, &loose);
        let key = Key { path: "/TEST.tga".into(), skin: None, variant: Variant::default() };
        let shipped = converted.join("TEST.png");
        let replacement = loose.join("test.tga");
        image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255])).save(&shipped).unwrap();
        image::RgbaImage::from_pixel(1, 1, image::Rgba([7, 8, 9, 127])).save(&replacement).unwrap();
        assert_eq!(UiTextures::decode(&temp, &data, &key), Some((1, 1, vec![7, 8, 9, 127])));
        std::fs::remove_file(replacement).unwrap();
        assert_eq!(UiTextures::decode(&temp, &data, &key), Some((1, 1, vec![1, 2, 3, 255])));
        std::fs::remove_file(shipped).unwrap();
        for dir in [base, converted, loose, temp.join("assets/original"), temp.join("assets/converted"), temp.join("assets"), temp] {
            std::fs::remove_dir(dir).unwrap();
        }
    }

    #[test]
    fn a_figure_loses_the_black_round_it_but_keeps_its_own() {
        // . black, # brown: the hole in the middle belongs to the figure.
        let rows = [".....", ".###.", ".#.#.", ".###.", "....."];
        let mut img = image::RgbaImage::from_fn(5, 5, |x, y| {
            image::Rgba(if rows[y as usize].as_bytes()[x as usize] == b'#' { [90, 60, 30, 255] } else { [4, 3, 2, 255] })
        });
        cut_out(&mut img);
        assert_eq!(img.get_pixel(0, 0)[3], 0);
        assert_eq!(img.get_pixel(4, 2)[3], 0);
        assert_eq!(img.get_pixel(2, 2).0, [4, 3, 2, 255]);
        assert_eq!(img.get_pixel(1, 1).0, [90, 60, 30, 255]);
    }

    #[test]
    #[ignore = "requires the supplied Expanded-v16.1 files"]
    fn expanded_lobby_art_is_decoded_from_the_selected_layer() {
        let root = DataRoot::reconstruction_dir();
        let loose = root.join("release/Expanded-v16.1/game/Data");
        let base = root.join("assets/original/Data");
        let data = DataRoot::with_overlay(&base, &loose);
        let name = "UI/Default/LobbyButtons/GamespyLogo.png";
        let key = Key { path: name.to_ascii_lowercase(), skin: None, variant: Variant::default() };
        let img = read_art(&loose.join(name)).unwrap();
        assert_ne!(img.as_raw(), read_art(&base.join(name)).unwrap().as_raw());
        assert_eq!(UiTextures::decode(&root, &data, &key), Some((img.width(), img.height(), img.into_raw())));
    }

    #[test]
    fn prepared_art_uses_the_skin_and_resolution_and_yields_to_visible_requests() {
        use aa_ui::{layout::Screen, ui::Ui};
        let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1280, height: 720 });
        ui.set_skin(Some("JPN"), DataRoot::workspace_skins());
        let mut loader = ui.widget_loader();
        let path = "/UI/%s/Game/ControlPanel/Background.tga";
        loader.prepare_texture(path);
        loader.prepare_texture(path);
        let (tx, rx) = mpsc::sync_channel(1);
        let queue = Prefetch(tx);
        queue.prepared(&mut loader);
        let key = rx.try_recv().unwrap();
        assert_eq!(key.skin.as_deref(), Some("JPN"));
        assert!(key.path.eq_ignore_ascii_case("/UI/1280/Game/ControlPanel/Background.tga"));
        assert_eq!(key.variant, Variant { alpha_test: true, ..default() });
        assert!(rx.try_recv().is_err());

        let root = DataRoot::reconstruction_dir();
        let mut textures = UiTextures::new(&root, DataRoot::workspace_default());
        let visible = Key { path: key.path.clone(), skin: None, variant: Variant::default() };
        textures.request(visible, true);
        textures.prefetch.0.try_send(key.clone()).unwrap();
        textures.prefetch_idle();
        assert_eq!(textures.pending, 1);
        assert!(!textures.entries.contains_key(&key));
        let mut images = Assets::<Image>::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while textures.pending > 0 {
            assert!(std::time::Instant::now() < deadline);
            textures.poll(&mut images);
            std::thread::yield_now();
        }
        textures.prefetch_idle();
        assert!(matches!(textures.entries.get(&key), Some(TextureState::Waiting { in_draw_list: false })));
        textures.request(key.clone(), true);
        assert!(matches!(textures.entries.get(&key), Some(TextureState::Waiting { in_draw_list: true })));
        assert_eq!(textures.pending, 1);
    }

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
        let mut textures = UiTextures::new(&root, DataRoot::new(&data));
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
