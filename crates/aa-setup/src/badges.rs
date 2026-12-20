//! Build the extra HQ badges from the player's stock nation files and textures.
use crate::{Result, SetupError};
use aa_formats::RwdArchive;
use image::codecs::png::{PngDecoder, PngEncoder};
use image::{DynamicImage, ImageEncoder, Limits};
use std::fs::File;
use std::io::Cursor;

const NATIONS: [(&str, usize); 5] = [("GBR", 20), ("GER", 20), ("JPN", 20), ("RUS", 20), ("USA", 28)];
const BADGES_PER_NATION: usize = 40;

fn read(archive: &mut RwdArchive<File>, path: &str) -> Result<Vec<u8>> {
    let index = archive
        .find(path)?
        .ok_or_else(|| SetupError::InvalidSource(format!("Missing {path} in Data.rwd")))?;
    if archive.entries()[index].size() > 1024 * 1024 {
        return Err(SetupError::InvalidSource(format!("Oversized badge input {path}")));
    }
    let mut bytes = Vec::new();
    archive.copy_entry(index, &mut bytes)?;
    Ok(bytes)
}

fn gold_badge(path: &str, bytes: &[u8]) -> Result<Vec<u8>> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(64);
    limits.max_image_height = Some(64);
    limits.max_alloc = Some(1024 * 1024);
    let mut rgba = PngDecoder::with_limits(Cursor::new(bytes), limits)
        .and_then(DynamicImage::from_decoder)
        .map_err(|err| SetupError::InvalidSource(format!("Invalid badge {path}: {err}")))?
        .into_rgba8();
    if rgba.dimensions() != (64, 64) {
        return Err(SetupError::InvalidSource(format!("Expected a 64×64 badge at {path}")));
    }
    // Match the HQ40 generator's 45% gold blend over inverted RGB. Alpha is
    // the silhouette used when the renderer stamps the badge onto the banner.
    for pixel in rgba.pixels_mut() {
        for (channel, gold) in pixel.0[..3].iter_mut().zip([230., 180., 40.]) {
            *channel = (f64::from(255 - *channel) * 0.55 + gold * 0.45).round_ties_even() as u8;
        }
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&rgba, 64, 64, image::ExtendedColorType::Rgba8)
        .map_err(|err| SetupError::Format(format!("Encoding badge for {path}: {err}")))?;
    Ok(png)
}

fn extra_texture(nation: &str, slot: usize) -> String {
    format!("{nation}/{nation}Badge{slot:02}_extra.png")
}

fn extend_nation(nation: &str, count: usize, mut bytes: Vec<u8>) -> Result<Vec<u8>> {
    // aa-play::hq draws from the entries before the first _extra.png.
    // Keep the original sequence intact, including the USA's eight extra slots.
    let text = String::from_utf8_lossy(&bytes);
    let lines = text.lines().map(|s| s.split(';').next().unwrap_or_default().trim());
    let mut textures = lines.clone().filter_map(|line| {
        let (key, value) = line.split_once('=')?;
        key.trim().eq_ignore_ascii_case("badge_texture").then(|| value.trim())
    });
    if lines.filter(|s| s.eq_ignore_ascii_case("[Badge]")).count() != count
        || !(1..=count).all(|i| {
            textures
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case(&format!("{nation}/{nation}Badge{i:02}.png")))
        })
        || textures.next().is_some()
    {
        return Err(SetupError::InvalidSource(format!(
            "Expected {count} stock badges for {nation}"
        )));
    }
    let body = bytes
        .trim_ascii_end()
        .strip_suffix(b"}")
        .filter(|body| body.ends_with(b"\n"))
        .ok_or_else(|| SetupError::InvalidSource(format!("Invalid nation definition for {nation}")))?;
    let newline = if body.ends_with(b"\r\n") { "\r\n" } else { "\n" };
    let mut additions = String::new();
    for slot in count + 1..=BADGES_PER_NATION {
        let texture = extra_texture(nation, slot);
        additions.push_str(&format!("\t[Badge]{newline}\tbadge_texture = {texture}{newline}"));
        if slot < BADGES_PER_NATION {
            additions.push_str(newline);
        }
    }
    bytes.splice(body.len()..body.len(), additions.bytes());
    Ok(bytes)
}

pub(crate) fn generate(archive: &mut RwdArchive<File>) -> Result<Vec<(String, Vec<u8>)>> {
    let mut files = Vec::new();
    for (nation, count) in NATIONS {
        let path = format!("Nations/{}.tgi", nation.to_ascii_lowercase());
        let definition = extend_nation(nation, count, read(archive, &path)?)?;
        files.push((path, definition));
        for slot in count + 1..=BADGES_PER_NATION {
            let source = format!("Nations/{nation}/{nation}Badge{:02}.png", slot - count);
            let png = gold_badge(&source, &read(archive, &source)?)?;
            files.push((format!("Nations/{}", extra_texture(nation, slot)), png));
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn originals_stay_first_and_all_five_nations_reach_forty() {
        for (nation, count) in NATIONS {
            let mut base = String::from("[Nation]\r\n{\r\n");
            for i in 1..=count {
                base.push_str(&format!(
                    "\t[Badge]\r\n\tbadge_texture = {nation}/{nation}Badge{i:02}.png\r\n"
                ));
            }
            let bytes = format!("{base}}}\r\n").into_bytes();
            let extended = String::from_utf8(extend_nation(nation, count, bytes).unwrap()).unwrap();
            assert!(extended.starts_with(&base));
            assert_eq!(extended.matches("[Badge]").count(), 40);
            assert_eq!(extended.matches("_extra.png").count(), 40 - count);
            assert!(extended[base.len()..].starts_with(&format!(
                "\t[Badge]\r\n\tbadge_texture = {nation}/{nation}Badge{:02}_extra.png\r\n",
                count + 1
            )));
            assert!(extended.ends_with("Badge40_extra.png\r\n}\r\n"));
            assert!(extend_nation(nation, count, extended.into_bytes()).is_err());
        }
    }

    #[test]
    fn gold_blend_keeps_alpha_and_rounds_ties_to_even() {
        let pixels = [255, 0, 255, 63].repeat(64 * 64);
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(&pixels, 64, 64, image::ExtendedColorType::Rgba8)
            .unwrap();
        let gold = gold_badge("test.png", &png).unwrap();
        let decoded = image::load_from_memory(&gold).unwrap().into_rgba8();
        assert_eq!(decoded.dimensions(), (64, 64));
        assert!(decoded.pixels().all(|p| p.0 == [104, 221, 18, 63]));
        assert!(gold_badge("broken.png", b"bad").is_err());
    }
}
