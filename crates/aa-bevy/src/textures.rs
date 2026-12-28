//! Original textures (as the converted PNGs the wgpu client also reads),
//! decoded in parallel. Scenery keeps the matching DDS mip chain, with
//! box-filtering for converted images without matching source levels.
use aa_assets::AssetStore;
use anyhow::{Context as ContextExt, Result};
use bevy::asset::RenderAssetUsages;
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use rayon::prelude::*;
use std::collections::{BTreeSet, HashMap};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Mutex, RwLock};

/// The current biome texture subfolder: the original's ResourceManager+80,
/// copied from the map's Biome texture_subfolder_name at world init
/// (43F0EE/5AE0A0). Every texture lookup tries `<folder>/<subfolder>/<file>`
/// before the named file (5A77E0), so Arctic, Desert and Tropical maps show
/// their texture variants.
static SUBFOLDER: RwLock<String> = RwLock::new(String::new());

/// Only publish a battle's biome once it becomes the active scene.
pub fn set_biome_subfolder(subfolder: Option<&str>) {
    if let Ok(mut current) = SUBFOLDER.write() {
        *current = subfolder.unwrap_or_default().to_owned();
    }
}

/// The biome variant of `url`, when the current subfolder has one.
fn biome_variant(store: &AssetStore, url: &str, subfolder: &str) -> Option<(String, PathBuf)> {
    if subfolder.is_empty() {
        return None;
    }
    let (folder, file) = url.rsplit_once('/')?;
    let variant = format!("{folder}/{subfolder}/{file}");
    let path = store.resolve_url(&variant).ok()?;
    Some((variant, path))
}

/// Converted models occasionally bake a biome subfolder texture path (for
/// example `.../Arctic/PortraitSnowBase.png`) when the original NIF names only
/// the base filename and non-Arctic maps fall back to `Shared/SharedTextures/`.
/// Resolve those paths for the active biome following `0x5A77E0`.
fn resolve_biome_url(store: &AssetStore, url: &str, subfolder: &str) -> Option<(String, PathBuf)> {
    const BIOMES: [&str; 3] = ["Arctic", "Desert", "Tropical"];
    if let Some((dir, file)) = url.rsplit_once('/')
        && let Some((parent, tail)) = dir.rsplit_once('/')
        && BIOMES.iter().any(|b| tail.eq_ignore_ascii_case(b))
    {
        if tail.eq_ignore_ascii_case(subfolder) {
            return store.resolve_url(url).ok().map(|p| (url.to_owned(), p));
        }
        if !subfolder.is_empty() {
            let candidate = format!("{parent}/{subfolder}/{file}");
            if let Ok(path) = store.resolve_url(&candidate) {
                return Some((candidate, path));
            }
        }
        let base = format!("{parent}/{file}");
        if let Ok(path) = store.resolve_url(&base) {
            return Some((base, path));
        }
        let shared = format!("/assets/converted/textures/Shared/SharedTextures/{file}");
        if let Ok(path) = store.resolve_url(&shared) {
            return Some((shared, path));
        }
        return None;
    }
    biome_variant(store, url, subfolder)
}

/// How a texture is sampled and what its alpha means.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Kind {
    /// Diffuse colour, repeating, alpha kept.
    Color,
    /// Diffuse colour whose alpha is the team-colour mask: the team colour is
    /// mixed in where alpha is low (scene.wgsl `mix(team, texel, texel.a)`).
    Team([u8; 3]),
    /// Terrain transition mask: linear, clamped, only alpha is read.
    Mask,
}

#[derive(Default)]
pub struct Requests(BTreeSet<(String, Kind)>);
impl Requests {
    pub fn add(&mut self, url: &str, kind: Kind) {
        self.0.insert((url.to_owned(), kind));
    }
}

pub struct Loaded {
    pub handles: HashMap<(String, Kind), Handle<Image>>,
    pub failures: Vec<String>,
}

pub fn decode(store: &AssetStore, requests: Requests) -> (Vec<((String, Kind), Image)>, Vec<String>) {
    let active = SUBFOLDER.read().map(|s| s.clone()).unwrap_or_default();
    decode_for_biome(store, requests, &active)
}

/// A background restore may still fail or be cancelled. Its texture lookup
/// must not change the biome of the battle that the player can return to.
pub fn decode_for_biome(store: &AssetStore, requests: Requests, subfolder: &str) -> (Vec<((String, Kind), Image)>, Vec<String>) {
    let results: Vec<_> = requests
        .0
        .into_par_iter()
        .map(|(url, kind)| {
            let image = load_for_biome(store, &url, kind, subfolder).with_context(|| format!("texture {url}"));
            ((url, kind), image)
        })
        .collect();
    let mut images = Vec::new();
    let mut failures = Vec::new();
    for (key, result) in results {
        match result {
            Ok(image) => images.push((key, image)),
            Err(e) => failures.push(format!("{e:#}")),
        }
    }
    (images, failures)
}

/// Image bytes handed to the renderer per frame ([`stream`]).
const UPLOAD_PER_FRAME: usize = 32 << 20;

/// Images waiting for their frame, with the handles that keep their slots.
static STREAM: Mutex<VecDeque<(Handle<Image>, Image)>> = Mutex::new(VecDeque::new());

/// The handles at once, the images over the next frames ([`stream`]). A
/// material waits for its texture.
pub fn upload(images: Vec<((String, Kind), Image)>, failures: Vec<String>, assets: &mut Assets<Image>) -> Loaded {
    let mut stream = STREAM.lock().unwrap_or_else(|e| e.into_inner());
    let handles = images
        .into_iter()
        .map(|(key, image)| {
            let handle = assets.reserve_handle();
            stream.push_back((handle.clone(), image));
            (key, handle)
        })
        .collect();
    Loaded { handles, failures }
}

/// Spread a new battle's textures over the frames the loading screen still
/// covers (a whole map in one frame took about 0.3 s).
///
/// Not Bevy's `RenderAssetBytesPerFrame`: what it defers goes wrong in two ways
/// in Bevy 0.19. An entity whose mesh is deferred is passed over by
/// `specialize_material_meshes` / `specialize_material2d_meshes` and stays
/// undrawn until its mesh or material changes (the loading screen's batches);
/// and a rewritten image that is deferred loses its GPU texture, so its upload
/// makes a new one while the materials keep the old (the letters of a new glyph
/// on a font page, the fog).
pub fn stream(mut assets: ResMut<Assets<Image>>) {
    let mut stream = STREAM.lock().unwrap_or_else(|e| e.into_inner());
    let mut bytes = 0;
    while bytes < UPLOAD_PER_FRAME {
        let Some((handle, image)) = stream.pop_front() else { break };
        bytes += image.data.as_ref().map_or(0, Vec::len);
        let _ = assets.insert(handle.id(), image);
    }
}

pub fn load(store: &AssetStore, url: &str, kind: Kind) -> Result<Image> {
    let active = SUBFOLDER.read().map(|s| s.clone()).unwrap_or_default();
    load_for_biome(store, url, kind, &active)
}

/// Keep authored DDS mip chains for foliage, buildings, and non-team units.
/// Look up the same biome variant and active art overlay as the PNG. The
/// scene's Requests deduplicate this work across all instances.
fn scenery_mips(store: &AssetStore, url: &str, width: u32, height: u32, base: &[u8]) -> Option<Vec<u8>> {
    let rel = url.strip_prefix("/assets/converted/textures/")?;
    let (folder, _) = rel.split_once('/')?;
    let (stem, ext) = rel.rsplit_once('.')?;
    let want = folder.eq_ignore_ascii_case("Doodads")
        || folder.eq_ignore_ascii_case("Buildings")
        || folder.eq_ignore_ascii_case("Units");
    if !want || !ext.eq_ignore_ascii_case("png") {
        return None;
    }
    let source = store.resolve_url(&format!("/assets/original/Data/{stem}.dds")).ok()?;
    let bytes = std::fs::read(source).ok()?;
    aa_assets::convert::matching_dds_mips(&bytes, width, height, base).ok()
}

fn load_for_biome(store: &AssetStore, url: &str, kind: Kind, subfolder: &str) -> Result<Image> {
    let variant = resolve_biome_url(store, url, subfolder);
    let (url, path) = match &variant {
        Some((variant, path)) => (variant.as_str(), path.clone()),
        None => (url, store.resolve_url(url)?),
    };
    let rgba = image::open(&path)?.to_rgba8();
    let (width, height) = rgba.dimensions();
    let raw = rgba.into_raw();
    // Preserve authored DDS mip chains for both Kind::Color and Kind::Team(_):
    // match against the untinted base mip first, then apply team tinting across
    // every mip level (mirroring D3D9 BLENDTEXTUREALPHA over the DDS mip chain).
    let authored = matches!(kind, Kind::Color | Kind::Team(_))
        .then(|| scenery_mips(store, url, width, height, &raw))
        .flatten();
    let (mut data, levels) = match authored {
        Some(mips) => (mips, width.max(height).ilog2() + 1),
        None => (raw, 1),
    };
    if let Kind::Team(team) = kind {
        for p in data.chunks_exact_mut(4) {
            let a = p[3] as f32 / 255.0;
            for c in 0..3 {
                p[c] = (team[c] as f32 * (1.0 - a) + p[c] as f32 * a).round() as u8;
            }
            p[3] = 255;
        }
    }
    let levels = if levels > 1 {
        levels
    } else {
        append_box_mips(&mut data, width, height)
    };
    Ok(texture_image(width, height, data, levels, kind))
}

pub(crate) fn append_box_mips(data: &mut Vec<u8>, width: u32, height: u32) -> u32 {
    let mut levels = 1;
    let (mut w, mut h) = (width, height);
    let mut level = data.clone();
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(w - 1);
                        let sy = (y * 2 + dy).min(h - 1);
                        sum += level[((sy * w + sx) * 4 + c) as usize] as u32;
                    }
                    next[((y * nw + x) * 4 + c) as usize] = ((sum + 2) / 4) as u8;
                }
            }
        }
        data.extend_from_slice(&next);
        level = next;
        (w, h) = (nw, nh);
        levels += 1;
    }
    levels
}

pub(crate) fn texture_image(width: u32, height: u32, data: Vec<u8>, levels: u32, kind: Kind) -> Image {
    // D3D9 fixed-function samples non-sRGB textures so bilinear/trilinear
    // filtering averages in gamma space rather than inflating contrast via
    // linear-space mip/bilerp filtering followed by gamma re-encoding.
    let format = if kind == Kind::Mask || crate::look::fixed_function() {
        TextureFormat::Rgba8Unorm
    } else {
        TextureFormat::Rgba8UnormSrgb
    };
    let mut image = Image::new(
        Extent3d { width, height, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data[..(width * height * 4) as usize].to_vec(),
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.data = Some(data);
    image.texture_descriptor.mip_level_count = levels;
    let address = ImageAddressMode::Repeat;
    let filter = if kind == Kind::Mask { ImageFilterMode::Nearest } else { ImageFilterMode::Linear };
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: address,
        address_mode_v: address,
        address_mode_w: address,
        mag_filter: filter,
        min_filter: filter,
        mipmap_filter: filter,
        // Masks: native compositor point sampling, no mip filtering (8A0830(0)).
        lod_max_clamp: if kind == Kind::Mask { 0.0 } else { 32.0 },
        // No anisotropic filtering: the Gamebryo 10.1 NiTexturingProperty
        // filter modes are nearest / bilerp / trilerp (UVar
        // TerrainTrilinearFilter), and the shipped dgVoodoo.conf leaves
        // Filtering "appdriven".
        anisotropy_clamp: 1,
        ..default()
    });
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converted_texture_fallback_keeps_the_box_filter() {
        let mut pixels = vec![3, 15, 28, 0, 8, 8, 12, 255];
        assert_eq!(append_box_mips(&mut pixels, 2, 1), 2);
        assert_eq!(&pixels[8..], &[6, 12, 20, 128]);
    }

    #[test]
    fn chaparral_uses_the_shipped_leaf_and_shrub_mips() {
        let Some(root) = crate::ui::reconstruction_root() else { return };
        let Ok(store) = AssetStore::open(root) else { return };
        for (stem, levels, alpha) in [
            ("ChaparralTrees/ChapparalTreeBase", 10, 176),
            ("ChaparralBushesDry/ChaparralBushes", 9, 187),
        ] {
            let url = format!("/assets/converted/textures/Doodads/Chaparral/{stem}.png");
            if store.resolve_url(&url).is_err() || store.resolve_url(&format!("/assets/original/Data/Doodads/Chaparral/{stem}.dds")).is_err() {
                continue;
            }
            let image = load_for_biome(&store, &url, Kind::Color, "").unwrap();
            assert_eq!(image.texture_descriptor.mip_level_count, levels);
            assert_eq!(image.data.unwrap().last(), Some(&alpha));
        }
    }

    #[test]
    fn non_arctic_portraits_resolve_snow_and_breath_to_transparent_shared_textures() {
        let Some(root) = crate::ui::reconstruction_root() else { return };
        let Ok(store) = AssetStore::open(root) else { return };
        for file in ["PortraitSnowBase.png", "PortraitBreathBase.png"] {
            let url = format!("/assets/converted/textures/Units/GER/GERInfantryCO/Arctic/{file}");
            if store.resolve_url(&url).is_err() {
                continue;
            }
            let non_arctic = load_for_biome(&store, &url, Kind::Color, "").unwrap();
            let raw = non_arctic.data.as_deref().unwrap();
            assert!(raw.chunks_exact(4).all(|px| px[3] == 0), "{file} must be transparent outside Arctic");
            let arctic = load_for_biome(&store, &url, Kind::Color, "Arctic").unwrap();
            let arctic_raw = arctic.data.as_deref().unwrap();
            assert!(arctic_raw.chunks_exact(4).any(|px| px[3] > 0), "{file} must stay visible in Arctic");
        }
    }
}
