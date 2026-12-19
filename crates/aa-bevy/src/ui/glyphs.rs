//! The UI font atlas (`KKC_RFont`, SetupFont 0x708B30, AddGlyphs 0x7072F0)
//! rebuilt with a TrueType rasteriser.
//!
//! aa-ui lays out every label with the native-proven rebuild (glyph quads
//! with their cell offsets, `aa_ui::rdraw`); this module only supplies the
//! cell pixels. A cell is drawn like the original atlas: the glyph pen at
//! the cell's top-left (GDI+ `DrawString` / GDI `TextOut` with top
//! alignment: baseline at the ascent), white with antialiased coverage, and
//! the one-pixel drop shadow at (+1, +1) in `shadow_brightness` grey with
//! `shadow_opacity` (padding +1), or an outline around the glyph (padding
//! +2, glyph at (1, 1)). The quad modulates the cell with its vertex
//! colour.
//!
//! Faces: `.ttf` data files through GDI+ (em = px * 96 / 72; A&A.ttf is a
//! bold-flagged face, so GDI+ synthesises nothing), other faces are GDI
//! system fonts from %WINDIR%\Fonts (em = px; Arial / Arial Bold).
//! Windows uses the two original rasterisers for English menu and HUD
//! text. Other characters, faces and platforms use the portable path.
#[cfg(windows)]
mod windows;

use super::tex::{Variant, make_image};
use ab_glyph::{Font, FontArc, PxScale, point};
use aa_ui::text::FontFace;
use bevy::prelude::*;
use std::collections::HashMap;

pub const PAGE: u32 = 1024;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct CellKey {
    px: i32,
    gdiplus: bool,
    bold: bool,
    italic: bool,
    outline: bool,
    shadow: bool,
    opacity: u8,
    brightness: u8,
    c: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub page: usize,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

struct Page {
    image: Handle<Image>,
    x: u32,
    y: u32,
    row: u32,
    dirty: bool,
}

pub struct GlyphAtlas {
    data: aa_ui::fs::DataRoot,
    fonts: HashMap<(String, bool, bool), Option<FontArc>>,
    cells: HashMap<String, HashMap<CellKey, Option<Cell>>>,
    #[cfg(windows)]
    text: windows::TextMasks,
    pages: Vec<Page>,
}

impl GlyphAtlas {
    pub fn new(data: aa_ui::fs::DataRoot) -> Self {
        Self {
            data, fonts: HashMap::new(), cells: HashMap::new(), pages: Vec::new(),
            #[cfg(windows)]
            text: windows::TextMasks::default(),
        }
    }

    pub fn page_image(&self, page: usize) -> Option<Handle<Image>> {
        self.pages.get(page).map(|p| p.image.clone())
    }

    fn font(&mut self, face: &FontFace) -> Option<FontArc> {
        let key = (face.face.to_ascii_lowercase(), face.bold, face.italic);
        if let Some(f) = self.fonts.get(&key) {
            return f.clone();
        }
        let bytes = if face.gdiplus {
            self.data.read(face.face.trim_start_matches('/')).ok()
        } else {
            read_system_font(&face.face, face.bold, face.italic)
        };
        let font = bytes.and_then(|b| FontArc::try_from_vec(b).ok());
        if font.is_none() {
            warn!("UI font face not found: {}", face.face);
        }
        self.fonts.insert(key, font.clone());
        font
    }

    /// The atlas cell of a glyph, rendered on first use.
    pub fn cell(&mut self, face: &FontFace, c: u32, images: &mut Assets<Image>) -> Option<Cell> {
        let key = CellKey {
            px: face.px,
            gdiplus: face.gdiplus,
            bold: face.bold,
            italic: face.italic,
            outline: face.outline,
            shadow: face.shadow,
            opacity: (face.shadow_opacity * 255.0) as u8,
            brightness: (face.shadow_brightness * 255.0) as u8,
            c,
        };
        // Don't allocate a lowercase copy of the face name per visible glyph.
        if let Some(cell) = self.cells.get(&face.face).and_then(|cells| cells.get(&key)) {
            return *cell;
        }
        let rendered = self.rasterize(face, &key);
        let cell = rendered.map(|(w, h, rgba)| self.place(w, h, &rgba, images));
        self.cells.entry(face.face.clone()).or_default().insert(key, cell);
        cell
    }

    fn rasterize(&mut self, face: &FontFace, key: &CellKey) -> Option<(u32, u32, Vec<u8>)> {
        #[cfg(windows)]
        if let Some(cell) = self.text.cell(&self.data, face, key) {
            return Some(cell);
        }
        self.font(face).and_then(|f| render(&f, face, key.c))
    }

    fn place(&mut self, w: u32, h: u32, rgba: &[u8], images: &mut Assets<Image>) -> Cell {
        let (w, h) = (w.min(PAGE), h.min(PAGE));
        let fits = |p: &Page| {
            let (x, y) = if p.x + w + 1 > PAGE { (0, p.y + p.row + 1) } else { (p.x, p.y) };
            y + h + 1 <= PAGE && x + w + 1 <= PAGE
        };
        if !self.pages.last().is_some_and(fits) {
            let pixels = vec![0u8; (PAGE * PAGE * 4) as usize];
            let image = images.add(make_image(PAGE, PAGE, pixels, Variant::default(), true));
            self.pages.push(Page { image, x: 0, y: 0, row: 0, dirty: false });
        }
        let index = self.pages.len() - 1;
        let p = self.pages.last_mut().unwrap();
        if p.x + w + 1 > PAGE {
            p.x = 0;
            p.y += p.row + 1;
            p.row = 0;
        }
        let (x, y) = (p.x, p.y);
        // Dynamic pages retain their CPU data. Write the small cell directly
        // instead of cloning all 4 MiB every time a new character appears.
        // One tracked access per page is enough to schedule the GPU upload.
        let image = if p.dirty {
            images.get_mut_untracked(&p.image)
        } else {
            images.get_mut(&p.image).map(|image| image.into_inner())
        }.expect("glyph atlas image");
        let pixels = image.data.as_mut().expect("glyph atlas pixels");
        for row in 0..h {
            let src = (row * w * 4) as usize;
            let dst = (((y + row) * PAGE + x) * 4) as usize;
            pixels[dst..dst + (w * 4) as usize].copy_from_slice(&rgba[src..src + (w * 4) as usize]);
        }
        p.x += w + 1;
        p.row = p.row.max(h);
        p.dirty = true;
        Cell { page: index, x, y, w, h }
    }

    /// Start a fresh change-tracking interval for the next draw list.
    pub fn finish_frame(&mut self) {
        for p in &mut self.pages {
            p.dirty = false;
        }
    }
}

/// Loads a system font face across Windows, macOS, and Linux.
///
/// Windows keeps the exact `%WINDIR%\Fonts` suffix lookup (`bi`/`bd`/`i`/`.ttc`) with an
/// `aa_ui::ui::read_system_font` fallback; non-Windows reuses `aa_ui::ui::system_font_candidates`
/// and `aa_ui::ui::read_system_font` with italic preference when requested.
fn read_system_font(face: &str, bold: bool, italic: bool) -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let dir = std::path::Path::new(&windir).join("Fonts");
        let base = face.to_ascii_lowercase().replace(' ', "");
        let stem = match base.as_str() {
            "arial" => "arial",
            "gulimche" => "gulim",
            "mingliu" => "mingliu",
            "msgothic" => "msgothic",
            other => other,
        };
        let suffix = match (bold, italic) {
            (true, true) => "bi",
            (true, false) => "bd",
            (false, true) => "i",
            _ => "",
        };
        let found = [format!("{stem}{suffix}.ttf"), format!("{stem}.ttf"), format!("{stem}.ttc"), "arial.ttf".to_string()]
            .iter()
            .find_map(|n| std::fs::read(dir.join(n)).ok());
        found.or_else(|| aa_ui::ui::read_system_font(face, bold))
    }
    #[cfg(not(windows))]
    {
        if italic {
            let candidates = aa_ui::ui::system_font_candidates(face, bold);
            if let Some(bytes) = pick_italic_candidate(&candidates, bold)
                .into_iter()
                .find_map(|p| std::fs::read(p).ok())
            {
                return Some(bytes);
            }
        }
        aa_ui::ui::read_system_font(face, bold)
            .or_else(|| (!face.eq_ignore_ascii_case("arial")).then(|| aa_ui::ui::read_system_font("Arial", bold)).flatten())
    }
}

#[cfg_attr(windows, allow(dead_code))]
fn pick_italic_candidate(candidates: &[std::path::PathBuf], bold: bool) -> Vec<&std::path::PathBuf> {
    let mut ranked: Vec<(u8, usize, &std::path::PathBuf)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(idx, path)| {
            let lower = path.file_name()?.to_str()?.to_ascii_lowercase();
            let is_italic = lower.contains("italic")
                || lower.contains("oblique")
                || lower.contains("bi.")
                || lower.ends_with("-i.ttf")
                || lower.ends_with("i.ttf");
            if !is_italic {
                return None;
            }
            let is_bold = lower.contains("bold") || lower.contains("bd") || lower.contains("bi.");
            let tier = match (bold, is_bold) {
                (true, true) | (false, false) => 0,
                _ => 1,
            };
            Some((tier, idx, path))
        })
        .collect();
    ranked.sort_by_key(|&(tier, idx, _)| (tier, idx));
    ranked.into_iter().map(|(_, _, p)| p).collect()
}

/// Rasterise one atlas cell: (width, height, RGBA).
fn render(font: &FontArc, face: &FontFace, c: u32) -> Option<(u32, u32, Vec<u8>)> {
    let ch = char::from_u32(c)?;
    let upem = font.units_per_em().unwrap_or(1000.0);
    let em = if face.gdiplus { (face.px as f32 * 96.0) / 72.0 } else { face.px as f32 };
    let k = em / upem;
    let id = font.glyph_id(ch);
    let advance = font.h_advance_unscaled(id) * k;
    let pad = if face.outline { 2 } else if face.shadow { 1 } else { 0 };
    let ascent = font.ascent_unscaled() * k;
    let line = (font.ascent_unscaled() - font.descent_unscaled() + font.line_gap_unscaled()) * k;
    // the cell plus room for ink past the advance (cut by the quad anyway)
    let w = (advance.ceil() as u32 + pad + 4).max(1);
    let h = (line.ceil() as u32 + pad + 2).max(1);
    let mut cov = vec![0f32; (w * h) as usize];
    let origin = if face.outline { 1.0 } else { 0.0 };
    let scale = PxScale::from(em * font.height_unscaled() / upem);
    let glyph = id.with_scale_and_position(scale, point(origin, origin + ascent));
    if let Some(outlined) = font.outline_glyph(glyph) {
        let b = outlined.px_bounds();
        let (bx, by) = (b.min.x as i32, b.min.y as i32);
        outlined.draw(|x, y, v| {
            let (px, py) = (bx + x as i32, by + y as i32);
            if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                let i = (py as u32 * w + px as u32) as usize;
                cov[i] = (cov[i] + v).min(1.0);
            }
        });
    }
    let at = |x: i32, y: i32| -> f32 {
        if x < 0 || y < 0 || x as u32 >= w || y as u32 >= h { 0.0 } else { cov[(y as u32 * w + x as u32) as usize] }
    };
    let grey = face.shadow_brightness.clamp(0.0, 1.0);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let g = at(x, y);
            let s = if face.outline {
                let mut m = 0f32;
                for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                    m = m.max(at(x + dx, y + dy));
                }
                m * face.shadow_opacity
            } else if face.shadow {
                at(x - 1, y - 1) * face.shadow_opacity
            } else {
                0.0
            };
            // glyph (white) over the shadow / outline
            let a = g + s * (1.0 - g);
            let rgb = if a > 0.0 { (g + grey * s * (1.0 - g)) / a } else { 0.0 };
            let i = ((y as u32 * w + x as u32) * 4) as usize;
            let v = (rgb * 255.0 + 0.5) as u8;
            rgba[i] = v;
            rgba[i + 1] = v;
            rgba[i + 2] = v;
            rgba[i + 3] = (a * 255.0 + 0.5) as u8;
        }
    }
    Some((w, h, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atlas_edits_reuse_page_storage_and_keep_previous_cells() {
        let mut glyphs = GlyphAtlas::new(aa_ui::fs::DataRoot::new("."));
        let mut images = Assets::<Image>::default();
        let first = glyphs.place(1, 1, &[11; 4], &mut images);
        let image = glyphs.page_image(first.page).unwrap();
        let start = images.get(&image).unwrap().data.as_ref().unwrap().as_ptr();
        let second = glyphs.place(1, 1, &[22; 4], &mut images);
        glyphs.finish_frame();
        let third = glyphs.place(1, 1, &[33; 4], &mut images);
        glyphs.finish_frame();
        let pixels = images.get(&image).unwrap().data.as_ref().unwrap();
        assert_eq!(pixels.as_ptr(), start);
        for (cell, byte) in [(first, 11), (second, 22), (third, 33)] {
            let at = ((cell.y * PAGE + cell.x) * 4) as usize;
            assert_eq!(cell.page, first.page);
            assert_eq!(&pixels[at..at + 4], &[byte; 4]);
        }
    }

    #[test]
    fn italic_candidate_picker_prefers_matching_weight_italic() {
        use std::path::PathBuf;

        let list = vec![
            PathBuf::from("/usr/share/fonts/LiberationSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/LiberationSans-Italic.ttf"),
            PathBuf::from("/usr/share/fonts/LiberationSans-BoldItalic.ttf"),
        ];
        assert_eq!(
            pick_italic_candidate(&list, false).first().copied(),
            Some(&list[1])
        );
        assert_eq!(
            pick_italic_candidate(&list, true).first().copied(),
            Some(&list[2])
        );
    }
}
