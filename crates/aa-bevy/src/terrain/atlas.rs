//! Batch the point-sampled transition masks within each terrain chunk.
//! All visible geometry, texture scales, overlay slots and quad indices
//! stay local to that chunk. Ground flattening can still update one quad.
use super::Draw;
use crate::textures::{Kind, texture_image};
use bevy::prelude::Image;
use std::collections::BTreeMap;

const NAME: &str = "internal:terrain-mask-atlas";
type Texture = ((String, Kind), Image);

struct Atlas {
    image: Image,
    offsets: BTreeMap<String, [u32; 2]>,
    scale: [f32; 2],
}

fn pack(images: &[Texture]) -> Option<Atlas> {
    let masks: Vec<_> = images
        .iter()
        .filter(|((_, k), _)| *k == Kind::Mask)
        .collect();
    if masks.len() < 2 {
        return None;
    }
    let (w, h) = (masks[0].1.width(), masks[0].1.height());
    let count = u32::try_from(masks.len()).ok()?;
    let cols = count.isqrt().next_power_of_two();
    let rows = count.div_ceil(cols).next_power_of_two();
    let (width, height) = (cols.checked_mul(w)?, rows.checked_mul(h)?);
    // Keep unusual modded textures on their independent handles if packing
    // would need dimensions beyond WebGPU's baseline texture support.
    if width > 8192 || height > 8192 || w == 0 || h == 0 {
        return None;
    }
    let mut pixels = vec![0; (width * height * 4) as usize];
    let mut offsets = BTreeMap::new();
    for (i, ((name, _), img)) in masks.into_iter().enumerate() {
        if img.width() != w || img.height() != h || name == NAME {
            return None;
        }
        let src = img.data.as_deref()?.get(..(w * h * 4) as usize)?;
        let col = i as u32 % cols;
        let row = i as u32 / cols;
        for (y, bytes) in src.chunks_exact((w * 4) as usize).enumerate() {
            let to = (((row * h + y as u32) * width + col * w) * 4) as usize;
            pixels[to..to + bytes.len()].copy_from_slice(bytes);
        }
        offsets.insert(name.clone(), [col, row]);
    }
    Some(Atlas {
        image: texture_image(width, height, pixels, 1, Kind::Mask),
        offsets,
        scale: [1. / cols as f32, 1. / rows as f32],
    })
}

// Rotations may put all four UVs in the previous repeat interval. Each
// axis must stay within one repeat for the translation to preserve the
// interpolation inside the triangles.
fn fits_atlas(uvs: &[[f32; 2]]) -> bool {
    uvs.len().is_multiple_of(4)
        && uvs.chunks_exact(4).all(|quad| {
            (0..2).all(|axis| {
                let start = quad[0][axis].floor();
                quad.iter().all(|p| p[axis] > start && p[axis] < start + 1.)
            })
        })
}

pub fn batch_transitions(draws: Vec<Draw>, images: &mut Vec<Texture>) -> Vec<Draw> {
    let Some(atlas) = pack(images) else {
        return draws;
    };
    // Every source mask must be present, with UVs already transformed to
    // texel centres. Point sampling at level zero needs no padding.
    for draw in &draws {
        if let Some(mask) = &draw.mask
            && (!atlas.offsets.contains_key(&mask.texture) || !fits_atlas(&draw.cell_uvs))
        {
            return draws;
        }
    }
    images.retain(|((_, kind), _)| *kind != Kind::Mask);
    images.push(((NAME.to_owned(), Kind::Mask), atlas.image));
    let mut batches = BTreeMap::new();
    let before = draws.len();
    let mut out: Vec<Draw> = Vec::with_capacity(before);
    for mut draw in draws {
        if let Some(mask) = &mut draw.mask {
            let [u, v] = atlas.offsets[&mask.texture];
            for point in &mut draw.cell_uvs {
                point[0] = (u as f32 + (point[0] - point[0].floor())) * atlas.scale[0];
                point[1] = (v as f32 + (point[1] - point[1].floor())) * atlas.scale[1];
            }
            mask.texture = NAME.to_owned();
        }
        let key = (
            draw.chunk,
            draw.slot,
            draw.texture.clone(),
            draw.color.map(f32::to_bits),
            draw.mask.is_some(),
        );
        let target = *batches.entry(key).or_insert(out.len());
        if target == out.len() {
            out.push(draw);
        } else {
            let batch = &mut out[target];
            let base = batch.positions.len() as u32;
            batch.positions.append(&mut draw.positions);
            batch.normals.append(&mut draw.normals);
            batch.uvs.append(&mut draw.uvs);
            batch.cell_uvs.append(&mut draw.cell_uvs);
            batch
                .indices
                .extend(draw.indices.into_iter().map(|i| i + base));
        }
    }
    bevy::log::info!(
        "terrain masks: {} images, {} layers combined into {} chunks",
        atlas.offsets.len(),
        before,
        out.len()
    );
    out
}

/// Pack terrain diffuse textures of matching `(width, height, mips, format)` into
/// `Texture2DArray`s and merge per-chunk draws while preserving exact slot order.
/// Source 2D images are retained because scenery, water, or tracks may share them.
pub fn pack_terrain_arrays(draws: Vec<Draw>, images: &mut Vec<Texture>) -> Vec<Draw> {
    if !crate::look::fixed_function() || draws.len() < 2 {
        return draws;
    }
    use bevy::asset::RenderAssetUsages;
    use bevy::render::render_resource::{
        Extent3d, TextureDataOrder, TextureDimension, TextureFormat, TextureViewDescriptor,
        TextureViewDimension,
    };
    use std::collections::BTreeSet;

    // Collect referenced terrain diffuse texture names in deterministic order.
    let mut referenced = BTreeSet::new();
    for draw in &draws {
        if draw.color == [1.0; 4]
            && let Some(tex) = draw.texture.as_deref()
        {
            referenced.insert(tex.to_owned());
        }
    }
    if referenced.len() < 2 {
        return draws;
    }

    type BucketKey = (u32, u32, u32, u8);
    let mut buckets: BTreeMap<BucketKey, (TextureFormat, Vec<(String, &Image)>)> = BTreeMap::new();
    for ((name, kind), img) in images.iter() {
        if *kind != Kind::Color || !referenced.contains(name) {
            continue;
        }
        let mips = img.texture_descriptor.mip_level_count;
        let fmt = img.texture_descriptor.format;
        let fmt_tag = match fmt {
            TextureFormat::Rgba8Unorm => 0u8,
            TextureFormat::Rgba8UnormSrgb => 1u8,
            _ => continue,
        };
        if img.width() == 0 || img.height() == 0 || mips == 0 || img.data.is_none() {
            continue;
        }
        // Only pack standard 2D RGBA textures (not already arrays).
        if img.texture_descriptor.size.depth_or_array_layers != 1 {
            continue;
        }
        buckets.entry((img.width(), img.height(), mips, fmt_tag)).or_insert_with(|| (fmt, Vec::new())).1.push((name.clone(), img));
    }

    let mut tex_to_array: BTreeMap<String, (usize, u32)> = BTreeMap::new();
    let mut new_arrays: Vec<Texture> = Vec::new();
    let mut array_names: Vec<String> = Vec::new();
    let mut array_tex_count = 0usize;
    for ((w, h, mips, fmt_tag), (fmt, entries)) in buckets {
        if entries.len() < 2 {
            continue;
        }
        let count = entries.len() as u32;
        let array_idx = array_names.len();
        let array_name = format!("internal:terrain-diffuse-array-{w}x{h}x{mips}-{fmt_tag}");
        let mut data = Vec::new();
        for (layer, (name, img)) in entries.iter().enumerate() {
            let Some(src) = img.data.as_deref() else { continue };
            data.extend_from_slice(src);
            tex_to_array.insert(name.clone(), (array_idx, layer as u32 | super::surface_bits(name)));
        }
        let mut array_img = Image::new_uninit(
            Extent3d { width: w, height: h, depth_or_array_layers: count },
            TextureDimension::D2,
            fmt,
            RenderAssetUsages::RENDER_WORLD,
        );
        array_img.data = Some(data);
        array_img.data_order = TextureDataOrder::LayerMajor;
        array_img.texture_descriptor.mip_level_count = mips;
        array_img.texture_view_descriptor = Some(TextureViewDescriptor {
            dimension: Some(TextureViewDimension::D2Array),
            ..Default::default()
        });
        array_img.sampler = entries[0].1.sampler.clone();
        new_arrays.push(((array_name.clone(), Kind::Color), array_img));
        array_names.push(array_name);
        array_tex_count += entries.len();
    }
    if new_arrays.is_empty() {
        return draws;
    }
    let array_count = new_arrays.len();
    images.extend(new_arrays);

    // Pair arrays two-per-material (bit 31 of TERRAIN_LAYER selects array B)
    // so 128x128 and 256x256 terrain textures collapse into ONE draw per chunk
    // with exact slot ordering preserved strictly in the index buffer.
    let pair_of = |array_idx: usize| -> (usize, (String, Option<String>), u32) {
        let pair_id = array_idx / 2;
        let base = pair_id * 2;
        let a = array_names[base].clone();
        let b = array_names.get(base + 1).cloned();
        let bit = if array_idx % 2 == 1 { 0x8000_0000u32 } else { 0u32 };
        (pair_id, (a, b), bit)
    };

    let before = draws.len();
    // Group draws by spatial chunk, preserving base (slot == 0) vs ordered overlays (slot >= 1).
    let mut by_chunk: BTreeMap<[u16; 2], Vec<(usize, Draw)>> = BTreeMap::new();
    for (idx, draw) in draws.into_iter().enumerate() {
        by_chunk.entry(draw.chunk).or_default().push((idx, draw));
    }

    let append_into = |dst: &mut Draw, mut src: Draw, layer_id: u32| {
        let base = dst.positions.len() as u32;
        let src_quads = src.positions.len() / 4;
        dst.positions.append(&mut src.positions);
        dst.normals.append(&mut src.normals);
        dst.uvs.append(&mut src.uvs);
        dst.cell_uvs.append(&mut src.cell_uvs);
        dst.layers.extend(std::iter::repeat_n(layer_id, src_quads));
        dst.indices.extend(src.indices.into_iter().map(|i| i + base));
    };

    let mut out = Vec::with_capacity(by_chunk.len() * 2);
    for (_chunk, mut items) in by_chunk {
        // Stable sort by slot (0 first, then ascending overlay slots preserving original order).
        items.sort_by_key(|(orig, d)| (d.slot, *orig));

        // Merge base tiles (slot == 0) by pair_id (unordered since base tiles never overlap).
        let mut base_groups: BTreeMap<usize, Draw> = BTreeMap::new();
        let mut base_singles: Vec<Draw> = Vec::new();
        let mut overlays: Vec<Draw> = Vec::new();
        for (_orig, mut draw) in items {
            let mapped = if draw.color == [1.0; 4] {
                draw.texture.as_deref().and_then(|t| tex_to_array.get(t)).cloned()
            } else {
                None
            };
            if draw.slot == 0 {
                if let Some((arr_idx, layer)) = mapped {
                    let (pair_id, pair, bit) = pair_of(arr_idx);
                    let encoded = layer | bit;
                    let quads = draw.positions.len() / 4;
                    if let Some(dst) = base_groups.get_mut(&pair_id) {
                        append_into(dst, draw, encoded);
                    } else {
                        draw.array_tex = Some(pair);
                        draw.layers = vec![encoded; quads];
                        draw.overlay_order = 0;
                        base_groups.insert(pair_id, draw);
                    }
                } else {
                    base_singles.push(draw);
                }
            } else {
                if let Some((arr_idx, layer)) = mapped {
                    let (_pair_id, pair, bit) = pair_of(arr_idx);
                    let quads = draw.positions.len() / 4;
                    draw.array_tex = Some(pair);
                    draw.layers = vec![layer | bit; quads];
                }
                overlays.push(draw);
            }
        }
        out.extend(base_groups.into_values());
        out.extend(base_singles);

        // Merge consecutive overlay draws sharing `(array_tex_pair, mask_texture)` to
        // preserve exact painter's slot order across all overlapping terrain layers.
        let mut overlay_run = 0usize;
        for draw in overlays {
            let can_merge = if let Some(prev) = out.last() {
                prev.slot >= 1
                    && prev.chunk == draw.chunk
                    && prev.array_tex.is_some()
                    && prev.array_tex == draw.array_tex
                    && prev.mask.as_ref().map(|m| &m.texture) == draw.mask.as_ref().map(|m| &m.texture)
                    && prev.mask.as_ref().map(|m| m.rows) == draw.mask.as_ref().map(|m| m.rows)
            } else {
                false
            };
            if can_merge {
                let dst = out.last_mut().unwrap();
                let base = dst.positions.len() as u32;
                dst.positions.extend(draw.positions);
                dst.normals.extend(draw.normals);
                dst.uvs.extend(draw.uvs);
                dst.cell_uvs.extend(draw.cell_uvs);
                dst.layers.extend(draw.layers);
                dst.indices.extend(draw.indices.into_iter().map(|i| i + base));
            } else {
                overlay_run += 1;
                let mut d = draw;
                d.overlay_order = overlay_run;
                out.push(d);
            }
        }
    }
    bevy::log::info!(
        "terrain arrays: {} textures packed into {} arrays; {} chunks combined into {} chunks",
        array_tex_count,
        array_count,
        before,
        out.len()
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::Mask;

    fn mask(name: &str, value: u8) -> Texture {
        let data = (0..4).flat_map(|i| [0, 0, 0, value + i]).collect();
        (
            (name.to_owned(), Kind::Mask),
            texture_image(2, 2, data, 1, Kind::Mask),
        )
    }

    fn quad(name: &str, x: u16, slot: u8) -> Draw {
        let mut draw = Draw {
            chunk: [x, 0],
            slot,
            overlay_order: slot as usize,
            texture: Some("land".to_owned()),
            array_tex: None,
            color: [1.; 4],
            mask: Some(Mask {
                texture: name.to_owned(),
                rows: [[1., 0., 0., 0.], [0., 1., 0., 0.]],
            }),
            positions: vec![[0.; 3]; 4],
            normals: vec![[0.; 3]; 4],
            uvs: vec![[0.; 2]; 4],
            cell_uvs: vec![[0.75, 0.25], [0.75, 0.75], [0.25, 0.25], [0.25, 0.75]],
            layers: Vec::new(),
            indices: vec![0, 1, 2, 1, 3, 2],
        };
        let _ = &mut draw;
        draw
    }

    #[test]
    fn atlas_keeps_rotated_samples_chunk_boundaries_and_layer_order() {
        let mut textures = vec![mask("a", 4), mask("b", 12), mask("c", 20)];
        let draws = batch_transitions(
            vec![
                quad("a", 0, 1),
                quad("b", 0, 1),
                quad("c", 0, 1),
                quad("a", 1, 1),
                quad("b", 0, 2),
            ],
            &mut textures,
        );
        assert_eq!(draws.len(), 3);
        assert_eq!(draws[0].positions.len(), 12);
        assert_eq!(&draws[0].indices[12..], &[8, 9, 10, 9, 11, 10]);
        assert_eq!(draws[1].chunk, [1, 0]);
        assert_eq!(draws[2].slot, 2);
        assert_eq!(textures.len(), 1);
        let img = &textures[0].1;
        let pixels = img.data.as_ref().unwrap();
        let samples = draws[0]
            .cell_uvs
            .iter()
            .map(|&[u, v]| {
                let x = (u * img.width() as f32) as u32;
                let y = (v * img.height() as f32) as u32;
                pixels[((y * img.width() + x) * 4 + 3) as usize]
            })
            .collect::<Vec<_>>();
        assert_eq!(samples, [5, 7, 4, 6, 13, 15, 12, 14, 21, 23, 20, 22]);
    }

    #[test]
    fn negative_axes_keep_the_repeated_mask_sample() {
        let mut first = quad("a", 0, 1);
        for uv in &mut first.cell_uvs {
            uv[0] -= 1.;
        }
        let mut textures = vec![mask("a", 1), mask("b", 8)];
        let draws = batch_transitions(vec![first, quad("b", 0, 1)], &mut textures);
        assert_eq!(draws.len(), 1);
        assert_eq!(draws[0].cell_uvs[0], [0.75, 0.125]);
        let mut mixed = quad("a", 0, 1);
        mixed.cell_uvs[1][0] -= 1.;
        assert!(!fits_atlas(&mixed.cell_uvs));
    }

    #[test]
    fn missing_or_wrapping_masks_leave_source_draws_untouched() {
        for name in ["a", "missing"] {
            let mut textures = vec![mask("a", 1), mask("b", 8)];
            let mut first = quad(name, 0, 1);
            if name == "a" {
                first.cell_uvs[0][0] = 1.0;
            }
            let draws = batch_transitions(vec![first, quad("b", 0, 1)], &mut textures);
            assert_eq!((draws.len(), textures.len()), (2, 2));
            assert!(draws[0].mask.as_ref().unwrap().texture == name);
        }
    }

    #[test]
    fn terrain_arrays_pack_matching_textures_and_preserve_slot_order() {
        let img = |name: &str, v: u8, size: u32| -> Texture {
            let px = (0..(size * size)).flat_map(|_| [v, v, v, 255]).collect();
            (
                (name.to_owned(), Kind::Color),
                texture_image(size, size, px, 1, Kind::Color),
            )
        };
        let make = |tex: &str, chunk: [u16; 2], slot: u8, mask: Option<&str>| Draw {
            chunk,
            slot,
            overlay_order: slot as usize,
            texture: Some(tex.to_owned()),
            array_tex: None,
            color: [1.0; 4],
            mask: mask.map(|m| Mask { texture: m.to_owned(), rows: [[1., 0., 0., 0.], [0., 1., 0., 0.]] }),
            positions: vec![[0.; 3]; 4],
            normals: vec![[0.; 3]; 4],
            uvs: vec![[0.; 2]; 4],
            cell_uvs: vec![[0.5; 2]; 4],
            layers: Vec::new(),
            indices: vec![0, 1, 2, 1, 3, 2],
        };
        let mut textures = vec![
            img("grass", 10, 4),
            img("dirt", 20, 4),
            img("sand", 30, 8),
        ];
        let draws = vec![
            make("grass", [0, 0], 0, None),
            make("dirt", [0, 0], 0, None),
            make("sand", [0, 0], 0, None),
            make("dirt", [0, 0], 1, Some("m")),
            make("grass", [0, 0], 2, Some("m")),
            make("sand", [0, 0], 3, Some("m")),
            make("dirt", [0, 0], 4, Some("m")),
        ];
        let out = pack_terrain_arrays(draws, &mut textures);
        // 1 merged base array draw (grass+dirt) + 1 singleton base (sand)
        // + 3 overlay runs: [dirt(s1), grass(s2)], [sand(s3)], [dirt(s4)]
        assert_eq!(out.len(), 5);
        assert_eq!(out[0].slot, 0);
        assert_eq!(out[0].layers.len(), 2);
        assert_eq!(out[0].layers[0] >> 16, 1);
        assert_eq!(out[0].layers[1] >> 16, 5);
        assert_eq!(out[1].slot, 0);
        assert!(out[1].array_tex.is_none());
        assert_eq!(out[2].overlay_order, 1);
        assert_eq!(out[2].layers.len(), 2);
        assert_eq!(out[3].overlay_order, 2);
        assert!(out[3].array_tex.is_none());
        assert_eq!(out[4].overlay_order, 3);
        assert_eq!(out[4].layers.len(), 1);
        // Original 2D images kept + 1 array image added.
        assert_eq!(textures.len(), 4);
    }

    #[test]
    fn terrain_arrays_pair_two_resolutions_into_one_overlay_draw_per_chunk() {
        let img = |name: &str, v: u8, size: u32| -> Texture {
            let px = (0..(size * size)).flat_map(|_| [v, v, v, 255]).collect();
            ((name.to_owned(), Kind::Color), texture_image(size, size, px, 1, Kind::Color))
        };
        let make = |tex: &str, slot: u8, mask: Option<&str>| Draw {
            chunk: [0, 0],
            slot,
            overlay_order: slot as usize,
            texture: Some(tex.to_owned()),
            array_tex: None,
            color: [1.0; 4],
            mask: mask.map(|m| Mask { texture: m.to_owned(), rows: [[1., 0., 0., 0.], [0., 1., 0., 0.]] }),
            positions: vec![[0.; 3]; 4],
            normals: vec![[0.; 3]; 4],
            uvs: vec![[0.; 2]; 4],
            cell_uvs: vec![[0.5; 2]; 4],
            layers: Vec::new(),
            indices: vec![0, 1, 2, 1, 3, 2],
        };
        let mut textures = vec![img("a0", 1, 4), img("a1", 2, 4), img("b0", 3, 8), img("b1", 4, 8)];
        let draws = vec![
            make("a0", 0, None),
            make("b0", 0, None),
            make("a1", 1, Some("m")),
            make("b1", 2, Some("m")),
            make("a0", 3, Some("m")),
            make("b0", 4, Some("m")),
        ];
        let out = pack_terrain_arrays(draws, &mut textures);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].slot, 0);
        assert_eq!(out[0].layers, vec![0, 0x8000_0000]);
        assert_eq!(out[1].slot, 1);
        assert_eq!(out[1].layers, vec![1, 0x8000_0001, 0, 0x8000_0000]);
    }
}
