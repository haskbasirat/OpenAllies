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
        Draw {
            chunk: [x, 0],
            slot,
            texture: Some("land".to_owned()),
            color: [1.; 4],
            mask: Some(Mask {
                texture: name.to_owned(),
                rows: [[1., 0., 0., 0.], [0., 1., 0., 0.]],
            }),
            positions: vec![[0.; 3]; 4],
            normals: vec![[0.; 3]; 4],
            uvs: vec![[0.; 2]; 4],
            cell_uvs: vec![[0.75, 0.25], [0.75, 0.75], [0.25, 0.25], [0.25, 0.75]],
            indices: vec![0, 1, 2, 1, 3, 2],
        }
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
            assert_eq!(draws[0].mask.as_ref().unwrap().texture, name);
        }
    }
}
