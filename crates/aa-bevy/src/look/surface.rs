//! Small linear companions for the original model atlases. Keep the authored
//! colour and alpha mip chain intact for Legacy, depth and shadow passes.
use super::{OriginalMaterial, model_material};
use crate::textures::{self, Kind};
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use rayon::prelude::*;

#[derive(Clone, Copy, PartialEq)]
enum Finish {
    Leaves,
    Fabric,
    Wood,
    Masonry,
    Roof,
    PaintedSteel,
    Structure,
}

fn finish(url: &str) -> Option<Finish> {
    let path = url.to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|s| path.contains(s));
    if any(&["ground", "shadow", "icon", "portrait", "smoke", "ripple"]) {
        return None;
    }
    if path.contains("/doodads/") && !path.contains("streetlight")
        && any(&[
            "tree",
            "bush",
            "grass",
            "bamboo",
            "hedges",
            "reeds",
            "palm",
            "riverside",
        ])
    {
        return Some(Finish::Leaves);
    }
    if any(&["flag-", "cloth", "canvas", "tent", "paratrooper"])
        || path.contains("/units/") && any(&["infantry", "engineer"])
    {
        return Some(Finish::Fabric);
    }
    if any(&["fence", "wood", "log", "dock", "crate", "barn", "farm"]) {
        return Some(Finish::Wood);
    }
    if any(&["roof", "tile"]) {
        return Some(Finish::Roof);
    }
    if any(&[
        "brick",
        "rock",
        "wall",
        "ruin",
        "bunker",
        "pyramid",
        "/villages/",
    ]) {
        return Some(Finish::Masonry);
    }
    if path.contains("/units/") && !path.contains("/ambient/")
        || any(&[
            "steel",
            "turret",
            "tank",
            "metal",
            "engine",
            "barbedwire",
            "streetlight",
        ])
    {
        return Some(Finish::PaintedSteel);
    }
    any(&["/buildings/", "/bridges/"]).then_some(Finish::Structure)
}

/// Only run on the scene loader, in parallel and once per unique texture.
pub fn scene_maps(images: &[((String, Kind), Image)]) -> Vec<((String, Kind), Image)> {
    images
        .par_iter()
        .filter_map(|(key, image)| {
            if key.1 == Kind::Mask {
                return None;
            }
            Some((key.clone(), bake(&key.0, image)?))
        })
        .collect()
}

/// Use the model's otherwise empty terrain-detail slot. shadow.w is unused
/// by fixed-function lighting (1 = no map, 2 = solid, 3 = foliage).
pub fn material(
    m: &aa_assets::Material,
    texture: Option<Handle<Image>>,
    detail: Option<Handle<Image>>,
) -> OriginalMaterial {
    let mut out = model_material(m, texture);
    if let Some(map) = detail {
        let leaves = m.texture.as_deref().and_then(finish) == Some(Finish::Leaves);
        out.extension.params.shadow.w = if leaves { 3.0 } else { 2.0 };
        out.extension.detail = Some(map);
    }
    out
}

pub fn bake(url: &str, source: &Image) -> Option<Image> {
    let finish = finish(url)?;
    let desc = &source.texture_descriptor;
    if desc.size.depth_or_array_layers != 1
        || !matches!(
            desc.format,
            TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
        )
    {
        return None;
    }
    let (mut w, mut h) = (desc.size.width as usize, desc.size.height as usize);
    let mut src = source.data.as_deref()?;
    // Bound work for units streamed mid-match. Use a real authored mip
    // rather than subsampling the diffuse and aliasing painted markings.
    let limit = if finish == Finish::Leaves { 512 } else { 256 };
    while w.max(h) > limit {
        src = src.get(w * h * 4..)?;
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    if w < 2 || h < 2 {
        return None;
    }
    let pixels = src.get(..w * h * 4)?;
    let mut packed = Vec::with_capacity(w * h * 6);
    if finish == Finish::Leaves {
        // A coverage-weighted colour pyramid prevents transparent black
        // neighbours bleeding into the visible side of alpha-tested leaves.
        for p in pixels.chunks_exact(4) {
            let alpha = u16::from(p[3]);
            for c in &p[..3] {
                packed.push(((u16::from(*c) * alpha + 127) / 255) as u8);
            }
            packed.push(p[3]);
        }
    } else {
        let (strength, roughness, metal): (f32, f32, f32) = match finish {
            Finish::Fabric => (0.32, 0.91, 0.0),
            Finish::Wood => (0.86, 0.76, 0.0),
            Finish::Masonry => (1.15, 0.85, 0.0),
            Finish::Roof => (1.02, 0.63, 0.07),
            Finish::PaintedSteel => (0.60, 0.52, 0.42),
            Finish::Structure => (0.81, 0.68, 0.16),
            Finish::Leaves => unreachable!(),
        };
        let height: Vec<f32> = pixels
            .chunks_exact(4)
            .map(|p| (0.25 * p[0] as f32 + 0.625 * p[1] as f32 + 0.125 * p[2] as f32) / 255.0)
            .collect();
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let z = height[i];
                let l = height[y * w + x.saturating_sub(1)];
                let r = height[y * w + (x + 1).min(w - 1)];
                let u = height[y.saturating_sub(1) * w + x];
                let d = height[(y + 1).min(h - 1) * w + x];
                let ridge = (z - (l + r + u + d) * 0.25).clamp(-0.22, 0.22);
                let rgb = &pixels[i * 4..i * 4 + 3];
                let chroma = (*rgb.iter().max()? - *rgb.iter().min()?) as f32 / 255.0;
                // Prefer worn neutral edges for exposed metal. Pigmented
                // surfaces, in particular team paint, stay dielectric.
                let bare =
                    (1.0 - 2.5 * chroma).clamp(0.0, 1.0) * (z * 1.4 + ridge + 0.12).clamp(0.0, 1.0);
                let rough = (roughness + (0.45 - z) * 0.20 - ridge * 0.5 - metal * bare * 0.18)
                    .clamp(0.32, 0.97);
                // Store slopes, rather than normalised normals, for linear
                // mip filtering. Clamp steep seams between atlas islands.
                let slope =
                    |s: f32| (128.0 + (s * strength).clamp(-0.48, 0.48) * 254.0).round() as u8;
                packed.extend_from_slice(&[
                    slope(l - r),
                    slope(u - d),
                    (rough * 255.0) as u8,
                    (metal * bare * 255.0) as u8,
                ]);
            }
        }
    }
    let levels = textures::append_box_mips(&mut packed, w as u32, h as u32);
    let mut image = textures::texture_image(w as u32, h as u32, packed, levels, Kind::Color);
    image.texture_descriptor.format = TextureFormat::Rgba8Unorm;
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn surface_mips_preserve_leaf_colour_and_differentiate_neutral_materials() {
        let source = textures::texture_image(
            2,
            2,
            vec![120, 180, 40, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            1,
            Kind::Color,
        );
        let leaves = bake("/Doodads/Temperate/Trees.png", &source).unwrap();
        assert_eq!(&leaves.data.unwrap()[16..], &[30, 45, 10, 64]);
        let solid = textures::texture_image(2, 2, vec![160; 16], 1, Kind::Color);
        let metal = bake("/Units/RUS/Tank.png", &solid).unwrap().data.unwrap();
        let brick = bake("/Buildings/Brick.png", &solid).unwrap().data.unwrap();
        assert_eq!(&metal[..2], &[128, 128]);
        assert!(metal[2] < brick[2] && metal[3] > 0 && brick[3] == 0);
        assert!(bake("/Buildings/BrickGround.png", &solid).is_none());
    }
}
