//! Windows glyphs for the two bold menu and HUD faces. One off-screen
//! strip per face and size supplies the English UI. Only the masks survive
//! the batch, so Bevy can use them on any thread.
use super::{CellKey, FontFace};
use aa_ui::fs::DataRoot;
use std::{collections::HashMap, ptr::null_mut};
use windows_sys::Win32::Graphics::{Gdi as gdi, GdiPlus as plus};

// Printable ASCII and the legal label's copyright glyph. Special glyph
// IDs 128..159 are images and are handled by the renderer separately.
const CHARS: &[u8] = b"!\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~\xa9";
const PRIVATE: &str = "fonts/truetype/A&A.TTF";

#[derive(Default)]
pub(super) struct TextMasks {
    // Only bold, upright Arial and A&A.ttf enter this cache. Remember
    // failures too, so a missing face doesn't retry on every new glyph.
    strips: HashMap<(bool, i32), Option<Strip>>,
}

struct Strip {
    side: usize,
    // Foreground coverage and the exposed part of the one-pixel shadow.
    mask: Vec<[u8; 2]>,
}

impl TextMasks {
    pub(super) fn cell(&mut self, data: &DataRoot, face: &FontFace, key: &CellKey) -> Option<(u32, u32, Vec<u8>)> {
        let ch = u8::try_from(key.c).ok()?;
        let index = CHARS.iter().position(|&c| c == ch)?;
        let expected = if face.gdiplus { PRIVATE } else { "Arial" };
        if !face.face.trim_start_matches('/').eq_ignore_ascii_case(expected)
            || !face.bold
            || face.italic
            || face.outline
            || !(4..=64).contains(&face.px)
        {
            return None;
        }
        let strip = self.strips.entry((face.gdiplus, face.px)).or_insert_with(|| Strip::new(data, face)).as_ref()?;
        let side = strip.side;
        let mut rgba = vec![0; side * side * 4];
        let mask = &strip.mask[index * side * side..][..side * side];
        if !mask.iter().any(|m| m[0] != 0) {
            return None;
        }
        for (&[a, shadow], pixel) in mask.iter().zip(rgba.chunks_exact_mut(4)) {
            if a != 0 {
                pixel.copy_from_slice(&[255, 255, 255, a]);
            } else if key.shadow && shadow != 0 {
                let alpha = (u16::from(shadow) * u16::from(key.opacity) / 255) as u8;
                pixel.copy_from_slice(&[key.brightness, key.brightness, key.brightness, alpha]);
            }
        }
        // aa-ui's own glyph quads still determine the advance and crop.
        Some((side as u32, side as u32, rgba))
    }
}

impl Strip {
    fn new(data: &DataRoot, face: &FontFace) -> Option<Self> {
        let side = face.px as usize * 2 + 4;
        // Separate cells with a guard on each side for negative bearings.
        let stride = side + 2;
        let width = stride * CHARS.len();
        let mut dc = MemoryDc::default();
        let mut bits = null_mut();
        let mut info = gdi::BITMAPINFO::default();
        info.bmiHeader = gdi::BITMAPINFOHEADER {
            biSize: size_of::<gdi::BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(side as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: gdi::BI_RGB,
            ..Default::default()
        };
        // SAFETY: a private top-down 32-bit DIB, with a tightly packed row
        // of width * 4 bytes. Size is bounded above by the 64px face check.
        unsafe {
            dc.hdc = gdi::CreateCompatibleDC(null_mut());
            if dc.hdc.is_null() {
                return None;
            }
            dc.bitmap = gdi::CreateDIBSection(dc.hdc, &info, gdi::DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if dc.bitmap.is_null() || bits.is_null() || gdi::SelectObject(dc.hdc, dc.bitmap).is_null() {
                return None;
            }
            bits.cast::<u8>().write_bytes(0, width * side * 4);
        }
        if face.gdiplus {
            dc.draw_private(&data.read(PRIVATE).ok()?, face.px, stride)?;
        } else {
            dc.draw_arial(face.px, stride)?;
        }
        // SAFETY: both drawing paths have finished. The DIB stays selected
        // and alive until this local DC drops.
        let pixels = unsafe {
            if gdi::GdiFlush() == 0 {
                return None;
            }
            std::slice::from_raw_parts(bits.cast::<u8>(), width * side * 4)
        };
        let mut mask = Vec::with_capacity(side * side * CHARS.len());
        for i in 0..CHARS.len() {
            for y in 0..side {
                let start = (y * width + i * stride + 1) * 4;
                for offset in (start..start + side * 4).step_by(4) {
                    // The 16.1 HUD uses blue for coverage. A GDI+ pixel
                    // with only red or green still suppresses the shadow.
                    // Include the left bearing in the shifted mask.
                    let shadow = if y > 0 && pixels[offset..offset + 3] == [0; 3] { pixels[offset - (width + 1) * 4] } else { 0 };
                    mask.push([pixels[offset], shadow]);
                }
            }
        }
        Some(Self { side, mask })
    }
}

#[derive(Default)]
struct MemoryDc {
    hdc: gdi::HDC,
    bitmap: gdi::HBITMAP,
    font: gdi::HFONT,
}

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: the DC and both objects are private to this batch.
        // Destroy the DC first so the objects are no longer selected.
        unsafe {
            if !self.hdc.is_null() {
                gdi::DeleteDC(self.hdc);
            }
            if !self.font.is_null() {
                gdi::DeleteObject(self.font);
            }
            if !self.bitmap.is_null() {
                gdi::DeleteObject(self.bitmap);
            }
        }
    }
}

impl MemoryDc {
    fn draw_arial(&mut self, px: i32, stride: usize) -> Option<()> {
        // SAFETY: the memory DC owns its font and all drawing is synchronous
        // on this thread. Parameters match research/phase8-ui/gdi_metrics.py.
        unsafe {
            self.font = gdi::CreateFontW(
                -px,
                0,
                0,
                0,
                gdi::FW_BOLD as i32,
                0,
                0,
                0,
                gdi::DEFAULT_CHARSET.into(),
                gdi::OUT_TT_ONLY_PRECIS.into(),
                0,
                gdi::ANTIALIASED_QUALITY.into(),
                gdi::VARIABLE_PITCH.into(),
                windows_sys::w!("Arial"),
            );
            if self.font.is_null()
                || gdi::SelectObject(self.hdc, self.font).is_null()
                || gdi::SetTextColor(self.hdc, 0xffffff) == gdi::CLR_INVALID
                || gdi::SetBkMode(self.hdc, gdi::TRANSPARENT as i32) == 0
            {
                return None;
            }
            for (i, &ch) in CHARS.iter().enumerate() {
                if gdi::TextOutW(self.hdc, (i * stride + 1) as i32, 0, &u16::from(ch), 1) == 0 {
                    return None;
                }
            }
        }
        Some(())
    }

    fn draw_private(&self, bytes: &[u8], px: i32, stride: usize) -> Option<()> {
        let mut batch = PrivateBatch::default();
        let input = plus::GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
        let mut family = null_mut();
        let mut count = 0;
        let mut base = null_mut();
        let mut flags = 0;
        // SAFETY: all GDI+ resources are local to this scope. The borrowed
        // font bytes and DC outlive the private collection and graphics.
        // The family list and GenericTypographic return borrowed handles.
        unsafe {
            if plus::GdiplusStartup(&mut batch.token, &input, null_mut()) != plus::Ok {
                return None;
            }
            ok(plus::GdipNewPrivateFontCollection(&mut batch.collection))?;
            ok(plus::GdipPrivateAddMemoryFont(batch.collection, bytes.as_ptr().cast(), bytes.len().try_into().ok()?))?;
            ok(plus::GdipGetFontCollectionFamilyList(batch.collection, 1, &mut family, &mut count))?;
            if count != 1 || family.is_null() {
                return None;
            }
            // UnitPoint at the original 96 dpi, independent of desktop DPI.
            let em = px as f32 * 96.0 / 72.0;
            ok(plus::GdipCreateFont(family, em, plus::FontStyleBold, plus::UnitPixel, &mut batch.font))?;
            ok(plus::GdipCreateFromHDC(self.hdc, &mut batch.graphics))?;
            ok(plus::GdipSetSmoothingMode(batch.graphics, plus::SmoothingModeAntiAlias))?;
            ok(plus::GdipStringFormatGetGenericTypographic(&mut base))?;
            ok(plus::GdipCloneStringFormat(base, &mut batch.format))?;
            ok(plus::GdipGetStringFormatFlags(batch.format, &mut flags))?;
            ok(plus::GdipSetStringFormatFlags(batch.format, flags | plus::StringFormatFlagsMeasureTrailingSpaces))?;
            ok(plus::GdipCreateSolidFill(0xffffffff, &mut batch.brush))?;
            for (i, &ch) in CHARS.iter().enumerate() {
                let rect = plus::RectF { X: (i * stride + 1) as f32, ..Default::default() };
                ok(plus::GdipDrawString(batch.graphics, &u16::from(ch), 1, batch.font, &rect, batch.format, batch.brush.cast()))?;
            }
            ok(plus::GdipFlush(batch.graphics, plus::FlushIntentionSync))
        }
    }
}

fn ok(status: plus::Status) -> Option<()> {
    (status == plus::Ok).then_some(())
}

#[derive(Default)]
struct PrivateBatch {
    token: usize,
    collection: *mut plus::GpFontCollection,
    font: *mut plus::GpFont,
    graphics: *mut plus::GpGraphics,
    format: *mut plus::GpStringFormat,
    brush: *mut plus::GpSolidFill,
}

impl Drop for PrivateBatch {
    fn drop(&mut self) {
        // SAFETY: each non-null object was allocated by the matching GDI+
        // call and is released before the collection and startup token.
        unsafe {
            if !self.brush.is_null() {
                plus::GdipDeleteBrush(self.brush.cast());
            }
            if !self.format.is_null() {
                plus::GdipDeleteStringFormat(self.format);
            }
            if !self.graphics.is_null() {
                plus::GdipDeleteGraphics(self.graphics);
            }
            if !self.font.is_null() {
                plus::GdipDeleteFont(self.font);
            }
            if !self.collection.is_null() {
                plus::GdipDeletePrivateFontCollection(&mut self.collection);
            }
            if self.token != 0 {
                plus::GdiplusShutdown(self.token);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::GlyphAtlas;
    use super::*;
    use bevy::prelude::{Assets, Image};

    fn face(gdiplus: bool) -> FontFace {
        FontFace {
            face: if gdiplus { format!("/{PRIVATE}") } else { "Arial".into() },
            px: 14,
            em_px: if gdiplus { 14. * 96. / 72. } else { 14. },
            gdiplus,
            bold: true,
            italic: false,
            outline: false,
            shadow: true,
            shadow_opacity: 0.4,
            shadow_brightness: 25. / 255.,
        }
    }

    #[test]
    fn number_batch_is_shared_across_digits_and_shadow_settings() {
        let mut atlas = GlyphAtlas::new(DataRoot::new("."));
        let mut images = Assets::<Image>::default();
        let mut face = face(false);
        let first = atlas.cell(&face, '8' as u32, &mut images).unwrap();
        let mask = |atlas: &GlyphAtlas| atlas.text.strips[&(false, 14)].as_ref().unwrap().mask.as_ptr();
        let initial = mask(&atlas);
        for &ch in CHARS {
            atlas.cell(&face, u32::from(ch), &mut images).unwrap();
            atlas.finish_frame();
        }
        let again = atlas.cell(&face, '8' as u32, &mut images).unwrap();
        assert_eq!((first.page, first.x, first.y), (again.page, again.x, again.y));
        face.shadow = false;
        let plain = atlas.cell(&face, '8' as u32, &mut images).unwrap();
        assert_eq!(initial, mask(&atlas));
        assert_eq!(atlas.text.strips.len(), 1);
        assert!(atlas.fonts.is_empty());
        let image = atlas.page_image(first.page).unwrap();
        let pixels = images.get(&image).unwrap().data.as_ref().unwrap();
        let at = |cell: super::super::Cell, x, y| {
            let i = (((cell.y + y) * super::super::PAGE + cell.x + x) * 4) as usize;
            &pixels[i..i + 4]
        };
        let mut shadows = 0;
        for y in 0..first.h {
            for x in 0..first.w {
                let lit = at(first, x, y);
                let bare = at(plain, x, y);
                if lit != bare {
                    assert_eq!(bare[3], 0);
                    assert_eq!(&lit[..3], &[25; 3]);
                    assert!(lit[3] <= 102);
                    shadows += 1;
                }
            }
        }
        assert!(shadows > 0);
        face.px = 16;
        face.em_px = 16.;
        atlas.cell(&face, '8' as u32, &mut images).unwrap();
        assert_eq!(atlas.text.strips.len(), 2);
    }

    #[test]
    fn unsupported_faces_and_missing_private_font_take_the_portable_path() {
        let mut atlas = GlyphAtlas::new(DataRoot::new("."));
        let mut images = Assets::<Image>::default();
        let mut arial = face(false);
        atlas.cell(&arial, '\u{20ac}' as u32, &mut images);
        arial.italic = true;
        atlas.cell(&arial, '0' as u32, &mut images);
        assert!(atlas.text.strips.is_empty());
        assert!(!atlas.fonts.is_empty());
        for ch in ['1', '2'] {
            assert!(atlas.cell(&face(true), ch as u32, &mut images).is_none());
        }
        assert!(atlas.text.strips[&(true, 14)].is_none());
    }

    #[test]
    #[ignore = "requires the supplied A&A.TTF"]
    fn resource_numbers_use_the_private_font_batch() {
        let mut atlas = GlyphAtlas::new(DataRoot::workspace_default());
        let mut images = Assets::<Image>::default();
        for ch in "0123456789(+)/".chars() {
            atlas.cell(&face(true), ch as u32, &mut images).unwrap();
        }
        assert!(atlas.fonts.is_empty());
        assert!(atlas.text.strips[&(true, 14)].is_some());
        assert_eq!(atlas.text.strips.len(), 1);
    }

    #[test]
    #[ignore = "requires the supplied A&A.TTF"]
    fn menu_letters_and_numbers_share_one_batch_per_size() {
        let mut atlas = GlyphAtlas::new(DataRoot::workspace_default());
        let mut images = Assets::<Image>::default();
        let mut f = face(true);
        for px in [12, 14, 17, 19, 23] {
            f.px = px;
            f.em_px = px as f32 * 96. / 72.;
            let first = atlas.cell(&f, '1' as u32, &mut images).unwrap();
            for ch in "1.0.5.16 AA © 2004, Atari, Inc. Battle of Kursk Finished Loading".chars().filter(|c| !c.is_whitespace()) {
                atlas.cell(&f, ch as u32, &mut images).unwrap();
            }
            atlas.finish_frame();
            let last = atlas.cell(&f, '1' as u32, &mut images).unwrap();
            assert_eq!((first.page, first.x, first.y), (last.page, last.x, last.y));
        }
        assert!(atlas.fonts.is_empty());
        assert_eq!(atlas.text.strips.len(), 5);
    }
}
