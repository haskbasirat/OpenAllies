//! The OpenAllies interface look: dark umber plates, linen text, webbing gold,
//! coloured icons and one warm lamp behind whatever is hovered or selected.
//!
//! Every modern screen takes its colours, icons, plates and flags from here.
//! Sizes are given at 1920x1080 and multiplied by the screen's own scale.

use super::field_icons::FIELD_ICONS;
use super::theme::ModernFonts;
use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::widget::NodeImageMode;
use std::collections::HashMap;

pub const SOOT: Color = Color::srgb_u8(0x17, 0x14, 0x10);
pub const UMBER2: Color = Color::srgb_u8(0x2F, 0x29, 0x21);
pub const TROUGH: Color = Color::srgb_u8(0x40, 0x38, 0x2D);
pub const LINEN: Color = Color::srgb_u8(0xF2, 0xEA, 0xDB);
pub const DIM: Color = Color::srgb_u8(0xBD, 0xB2, 0x9E);
pub const OFF: Color = Color::srgb_u8(0x85, 0x7B, 0x6B);
pub const WEB: Color = Color::srgb_u8(0xCB, 0xBA, 0x90);
pub const GOOD: Color = Color::srgb_u8(0x9B, 0xBB, 0x6C);
pub const WARN: Color = Color::srgb_u8(0xE3, 0xA5, 0x42);
pub const BAD: Color = Color::srgb_u8(0xE4, 0x64, 0x4A);
pub const MORAL: Color = Color::srgb_u8(0xA9, 0xC3, 0xD2);
/// The hotkey letter inside an order's name.
pub const KEY: Color = Color::srgb_u8(0xF1, 0xCF, 0x8B);
/// Message, tooltip and menu ground.
pub const GROUND: Color = Color::srgba(0.094, 0.078, 0.063, 0.985);
/// An order cell, and one without an order.
pub const CELL: Color = Color::srgba(1.0, 0.925, 0.80, 0.0094);
pub const CELL_EMPTY: Color = Color::srgba(1.0, 0.925, 0.80, 0.0040);
/// The hairline round a plate.
pub const HAIR: Color = Color::srgba(1.0, 0.925, 0.80, 0.022);
pub const CLEAR: Color = Color::NONE;

/// The interface is blended in linear light, where a little white weighs much
/// more and a little black much less than the eye expects. These two take the
/// share as it looks: a touch of warm light on the dark panels, or a dark veil
/// over whatever is behind.
pub fn light(a: f32) -> Color {
    let lin = |c: f32| c.powf(2.2);
    let (bg, fg) = (0.086f32, 0.915f32);
    let want = lin(bg + (fg - bg) * a);
    Color::srgba(1.0, 0.925, 0.80, ((want - lin(bg)) / (lin(fg) - lin(bg))).clamp(0.0, 1.0))
}

pub fn shade(a: f32) -> Color {
    Color::srgba(0.059, 0.047, 0.035, 1.0 - (1.0 - a.clamp(0.0, 1.0)).powf(2.2))
}

pub fn health(frac: f32) -> Color {
    if frac > 0.60 {
        GOOD
    } else if frac > 0.30 {
        WARN
    } else {
        BAD
    }
}

pub fn morale(frac: f32) -> Color {
    if frac < 0.35 { BAD } else { MORAL }
}

/// Design pixels (1920x1080) to interface pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale(pub f32);

impl Scale {
    /// The whole design fits every screen; small screens get relatively larger
    /// pieces, so the words stay readable.
    pub fn of(window: Vec2) -> Self {
        let full = (window.x / 1920.0).min(window.y / 1080.0);
        let readable = (window.x / 1600.0).min(window.y / 860.0).min(0.85);
        Self(full.max(readable).clamp(0.5, 3.0))
    }

    /// No larger than what still fits `window`, whatever interface size the
    /// player chose.
    pub fn within(self, window: Vec2) -> Self {
        Self(self.0.min(window.x / 1500.0).min(window.y / 840.0))
    }

    /// The largest interface size `window` has room for ([`Scale::within`]), in
    /// steps of 5 %.
    pub fn largest(window: Vec2) -> f32 {
        let room = (window.x / 1500.0).min(window.y / 840.0) / Self::of(window).0;
        ((room * 20.0 + 0.01).floor() / 20.0).clamp(1.0, crate::visual_settings::UI_SCALE_RANGE.1)
    }

    pub fn px(self, v: f32) -> Val {
        Val::Px(self.f(v))
    }

    pub fn f(self, v: f32) -> f32 {
        let x = v * self.0;
        // Hairlines never vanish on a small screen.
        if v > 0.0 && x < 1.0 { 1.0 } else { x }
    }
}

/// How strong each face stands (`editor/sheet.rs` measures with the same).
pub const SHOW_WEIGHT: u16 = 600;
pub const TEXT_WEIGHT: u16 = 500;
pub const BOLD_WEIGHT: u16 = 650;

fn face(font: &Handle<Font>, weight: u16, px: f32) -> TextFont {
    TextFont::default().with_font(font.clone()).with_font_weight(bevy::text::FontWeight(weight)).with_font_size(px.max(9.0))
}

/// Words: the display face for names and figures, the text face for the rest.
/// The type can change here for the whole game.
pub fn disp(fonts: &ModernFonts, s: Scale, px: f32) -> TextFont {
    face(&fonts.show, SHOW_WEIGHT, px * s.0)
}

/// The node of a line of words. In both faces capitals stand in the middle of
/// the line, level with the signs beside them.
pub fn level() -> Node {
    Node { flex_shrink: 0.0, ..default() }
}

pub fn text(fonts: &ModernFonts, s: Scale, px: f32) -> TextFont {
    face(&fonts.words, TEXT_WEIGHT, px * s.0)
}

pub fn bold(fonts: &ModernFonts, s: Scale, px: f32) -> TextFont {
    face(&fonts.words, BOLD_WEIGHT, px * s.0)
}

/// OpenAllies' own icons, flags and pictures.
#[derive(Resource, Clone)]
pub struct FieldArt {
    icons: HashMap<&'static str, Handle<Image>>,
    /// Coloured icons and pictures without their colour, for what cannot be used now.
    off: HashMap<&'static str, Handle<Image>>,
    pub lamp: Handle<Image>,
    /// The lamp behind words that stand free on a page, and the faint light
    /// behind the name on the main menu.
    pub glow: Handle<Image>,
    pub halo: Handle<Image>,
    /// A strap of webbing, and the light along a chosen row.
    pub strap: Handle<Image>,
    pub band: Handle<Image>,
    /// The pictures behind the menus, shaded for the words on them.
    scenes: HashMap<&'static str, Handle<Image>>,
}

const SCENES: [(&str, &[u8]); 11] = [
    ("menu", include_bytes!("art/scene/menu.jpg")),
    ("setup", include_bytes!("art/scene/setup.jpg")),
    ("loading", include_bytes!("art/scene/loading.jpg")),
    ("loading2", include_bytes!("art/scene/loading2.jpg")),
    ("loading3", include_bytes!("art/scene/loading3.jpg")),
    ("loading4", include_bytes!("art/scene/loading4.jpg")),
    ("score", include_bytes!("art/scene/score.jpg")),
    ("lan", include_bytes!("art/scene/lan.jpg")),
    ("options", include_bytes!("art/scene/options.jpg")),
    ("quiet", include_bytes!("art/scene/quiet.jpg")),
    ("lobby", include_bytes!("art/scene/lobby.jpg")),
];

impl FieldArt {
    pub fn load(images: &mut Assets<Image>) -> Self {
        let mut icons = HashMap::with_capacity(FIELD_ICONS.len());
        let mut off = HashMap::new();
        let made: Vec<_> = std::thread::scope(|s| {
            let jobs: Vec<_> = FIELD_ICONS.chunks(FIELD_ICONS.len().div_ceil(8)).map(|part| s.spawn(move || part.iter().map(|&(name, bytes)| (name, decode_icon(name, bytes))).collect::<Vec<_>>())).collect();
            jobs.into_iter().flat_map(|job| job.join().expect("an icon decoder runs")).collect()
        });
        for (name, (img, grey)) in made {
            if let Some(grey) = grey {
                off.insert(name, images.add(grey));
            }
            icons.insert(name, images.add(img));
        }
        let decoded: Vec<_> = std::thread::scope(|s| {
            let jobs: Vec<_> = SCENES.iter().map(|&(name, bytes)| (name, s.spawn(move || image::load_from_memory(bytes).expect("an embedded scene decodes").to_rgba8()))).collect();
            jobs.into_iter().map(|(name, job)| (name, job.join().expect("a scene decoder runs"))).collect()
        });
        let scenes = decoded
            .into_iter()
            .map(|(name, img)| {
                let size = Extent3d { width: img.width(), height: img.height(), depth_or_array_layers: 1 };
                let mut img = Image::new(size, TextureDimension::D2, img.into_raw(), TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::RENDER_WORLD);
                img.sampler = ImageSampler::linear();
                (name, images.add(img))
            })
            .collect();
        Self { icons, off, lamp: images.add(lamp_image()), glow: images.add(glow_image(0.50, 0.22)), halo: images.add(halo_image([54, 46, 35], 0.85, 2.0)), strap: images.add(strap_image()), band: images.add(band_image()), scenes }
    }

    /// A menu's scene picture (16:9).
    pub fn scene(&self, name: &str) -> Handle<Image> {
        self.scenes.get(name).cloned().unwrap_or_default()
    }

    pub fn get(&self, name: &str) -> Handle<Image> {
        self.icons.get(name).or_else(|| self.icons.get("f_square")).cloned().unwrap_or_default()
    }

    pub fn off(&self, name: &str) -> Handle<Image> {
        self.off.get(name).cloned().unwrap_or_else(|| self.get(name))
    }

    pub fn has(&self, name: &str) -> bool {
        self.icons.contains_key(name)
    }

    /// Our drawing for a picture of the game data, by its file's name.
    pub fn drawn(&self, texture: &str) -> Option<Handle<Image>> {
        drawn(texture).map(|n| self.get(n))
    }
}

/// An icon with its smaller copies, and in grey where an order can be out of reach.
fn decode_icon(name: &str, bytes: &[u8]) -> (Image, Option<Image>) {
    let img = image::load_from_memory(bytes).expect("an embedded icon decodes").to_rgba8();
    let grey = ["c_", "o_", "p_"].iter().any(|k| name.starts_with(k)).then(|| {
        let k = if name.starts_with("p_") { 0.5 } else { 0.62 };
        let mut grey = img.clone();
        for p in grey.pixels_mut() {
            let y = (0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])) * k;
            p.0[..3].fill(y as u8);
        }
        with_mips(grey)
    });
    (with_mips(img), grey)
}

/// The name of our own drawing for a picture of the game data: orders, regiments,
/// buildings and signs (`IconRaze`), research (`IconGarand`), soldiers and
/// vehicles (`GERInfantryIcon`).
pub fn drawn(texture: &str) -> Option<&'static str> {
    static NAMES: std::sync::OnceLock<HashMap<String, &'static str>> = std::sync::OnceLock::new();
    let names = NAMES.get_or_init(|| {
        FIELD_ICONS
            .iter()
            .filter_map(|&(n, _)| match n.split_once('_')? {
                ("o" | "t", k) => Some((format!("icon{k}"), n)),
                ("u", k) => Some((format!("{k}icon"), n)),
                _ => None,
            })
            .collect()
    });
    names.get(&file_stem(texture)).copied()
}

/// A picture with all its smaller copies, so it stays clean at any size.
/// Averaged with alpha, in linear light.
pub fn with_mips(top: image::RgbaImage) -> Image {
    let lut: Vec<f32> = (0..256)
        .map(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        })
        .collect();
    let enc = |c: f32| -> u8 {
        let c = c.clamp(0.0, 1.0);
        let v = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0 + 0.5) as u8
    };
    let (w0, h0) = top.dimensions();
    let levels = 32 - w0.max(h0).leading_zeros();
    let mut data = top.as_raw().clone();
    let mut prev = top;
    for _ in 1..levels {
        let (pw, ph) = prev.dimensions();
        let (w, h) = ((pw / 2).max(1), (ph / 2).max(1));
        let mut next = image::RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                // The exact source box: sides are not always even.
                let (x0, x1) = (x * pw / w, ((x + 1) * pw).div_ceil(w).min(pw));
                let (y0, y1) = (y * ph / h, ((y + 1) * ph).div_ceil(h).min(ph));
                let (mut rgb, mut a, mut n) = ([0f32; 3], 0f32, 0f32);
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let p = prev.get_pixel(sx, sy).0;
                        let pa = f32::from(p[3]) / 255.0;
                        for (c, v) in rgb.iter_mut().zip(p) {
                            *c += lut[v as usize] * pa;
                        }
                        a += pa;
                        n += 1.0;
                    }
                }
                let px = if a > 0.0 {
                    [enc(rgb[0] / a), enc(rgb[1] / a), enc(rgb[2] / a), (a / n * 255.0 + 0.5) as u8]
                } else {
                    [0; 4]
                };
                next.put_pixel(x, y, image::Rgba(px));
            }
        }
        data.extend_from_slice(next.as_raw());
        prev = next;
    }
    let size = Extent3d { width: w0, height: h0, depth_or_array_layers: 1 };
    let mut img = Image::new_uninit(size, TextureDimension::D2, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::RENDER_WORLD);
    img.texture_descriptor.mip_level_count = levels;
    img.data = Some(data);
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });
    img
}

fn lamp_image() -> Image {
    let n = 64u32;
    let img = image::RgbaImage::from_fn(n, n, |x, y| {
        let c = (n as f32 - 1.0) * 0.5;
        let r = (((x as f32 - c) / c).powi(2) + ((y as f32 - c) / c).powi(2)).sqrt() / 1.18;
        // .42 in the middle, .19 at 45 %, nothing at the rim.
        let a = if r < 0.45 { 0.42 + (0.19 - 0.42) * r / 0.45 } else { 0.19 * (1.0 - (r - 0.45) / 0.55).max(0.0) };
        image::Rgba([255, 226, 172, (light(a).alpha() * 255.0).round() as u8])
    });
    with_mips(img)
}

/// The lamp behind free-standing words. The design gives it for a screen that
/// mixes colours as they are written; this one mixes light. So each point's
/// colour is worked out to come out the same over the dark pages, and kept in
/// half floats, or the fall to nothing would show as rings.
fn glow_image(middle: f32, half_way: f32) -> Image {
    let n = 128u32;
    let lin = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let half = |v: f32| -> u16 {
        let b = v.max(0.0).to_bits();
        let e = ((b >> 23) & 0xFF) as i32 - 112;
        if e <= 0 { 0 } else { ((e as u16) << 10) | ((b >> 13) & 0x3FF) as u16 }
    };
    let ground = [20.0, 16.0, 12.0].map(|v: f32| v / 255.0);
    let mut data = Vec::with_capacity((n * n * 8) as usize);
    for y in 0..n {
        for x in 0..n {
            let c = (n as f32 - 1.0) * 0.5;
            let r = (((x as f32 - c) / c).powi(2) + ((y as f32 - c) / c).powi(2)).sqrt();
            let a = if r < 0.45 { middle + (half_way - middle) * r / 0.45 } else { half_way * (1.0 - (r - 0.45) / 0.55).max(0.0) };
            for (i, lamp) in [255.0, 226.0, 172.0].into_iter().enumerate() {
                let want = lin(ground[i] + (lamp / 255.0 - ground[i]) * a);
                let c = if a > 1e-4 { (want - lin(ground[i]) * (1.0 - a)) / a } else { 0.0 };
                data.extend_from_slice(&half(c).to_le_bytes());
            }
            data.extend_from_slice(&half(a).to_le_bytes());
        }
    }
    let size = Extent3d { width: n, height: n, depth_or_array_layers: 1 };
    let mut img = Image::new(size, TextureDimension::D2, data, TextureFormat::Rgba16Float, RenderAssetUsages::RENDER_WORLD);
    img.sampler = ImageSampler::linear();
    img
}

/// A dim colour laid on strongly, so its rings are too fine to be seen.
fn halo_image(colour: [u8; 3], strength: f32, fall: f32) -> Image {
    let n = 128u32;
    let img = image::RgbaImage::from_fn(n, n, |x, y| {
        let c = (n as f32 - 1.0) * 0.5;
        let r = (((x as f32 - c) / c).powi(2) + ((y as f32 - c) / c).powi(2)).sqrt().min(1.0);
        let a = (1.0 - r * r).powf(fall) * strength;
        image::Rgba([colour[0], colour[1], colour[2], (a * 255.0).round() as u8])
    });
    with_mips(img)
}

/// Cotton webbing: ribs, a weave, and a stitched edge above and below.
fn strap_image() -> Image {
    let (w, h) = (280u32, 64u32);
    with_mips(image::RgbaImage::from_fn(w, h, |x, y| {
        let t = y as f32 / (h - 1) as f32;
        let (top, low) = ([214.0, 198.0, 158.0], [191.0, 174.0, 130.0]);
        let mut c: [f32; 3] = std::array::from_fn(|i| top[i] + (low[i] - top[i]) * t);
        let mut over = |rgb: [f32; 3], a: f32| {
            for (c, o) in c.iter_mut().zip(rgb) {
                *c += (o - *c) * a;
            }
        };
        if y % 3 == 0 {
            over([255.0, 250.0, 230.0], 0.10);
        }
        if x % 4 == 0 {
            over([60.0, 44.0, 16.0], 0.10);
        }
        match y {
            0..=2 => over([74.0, 56.0, 24.0], 0.35),
            61.. => over([74.0, 56.0, 24.0], 0.45),
            _ => {}
        }
        image::Rgba([c[0] as u8, c[1] as u8, c[2] as u8, 255])
    }))
}

fn band_image() -> Image {
    const VEIL: f32 = 0.8;
    let w = 256u32;
    let peak = light(0.22).alpha() / VEIL;
    let ink = |ground: f32, warm: f32| ((ground + (warm - ground) * peak).powf(1.0 / 2.2) * 255.0).round() as u8;
    with_mips(image::RgbaImage::from_fn(w, 2, |x, _| {
        let t = x as f32 / (w - 1) as f32;
        let a = if t < 0.20 {
            0.22 * t / 0.20
        } else if t < 0.64 {
            0.22 + (0.09 - 0.22) * (t - 0.20) / 0.44
        } else {
            0.09 * (1.0 - (t - 0.64) / 0.36)
        };
        // A strong veil of a colour just above the plate's own, and not a thin
        // one of white: that would leave steps to be seen.
        let share = light(a).alpha() / light(0.22).alpha() * VEIL;
        image::Rgba([ink(0.0075, 1.0), ink(0.0063, 0.925 * 0.823), ink(0.0050, 0.80 * 0.62), (share * 255.0).round() as u8])
    }))
}

/// The one "selected" sign there is: the lamp behind a button. Full when on,
/// softer under the pointer, dimmed while pressed.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct Lamp {
    pub on: bool,
    /// A tutorial points here.
    pub flash: bool,
}

/// What makes a node a lamp button. Add a `Node` and the action.
pub fn lamp(art: &FieldArt, on: bool) -> impl Bundle {
    (
        super::theme::interactive_btn(),
        ImageNode {
            image: art.lamp.clone(),
            color: Color::WHITE.with_alpha(if on { 1.0 } else { 0.0 }),
            image_mode: NodeImageMode::Stretch,
            ..default()
        },
        Lamp { on, flash: false },
    )
}

/// How much of its way a light goes in `dt` seconds, however many pictures
/// the computer draws in them.
pub fn ease(dt: f32) -> f32 {
    1.0 - (-dt / 0.055).exp()
}

#[allow(deprecated)]
pub fn light_lamps(time: Res<Time>, mut lamps: Query<(&Interaction, &Lamp, &mut ImageNode)>) {
    let step = ease(time.delta_secs());
    for (at, lamp, mut img) in &mut lamps {
        let want = match at {
            Interaction::Pressed => 0.20,
            _ if lamp.on || lamp.flash => 1.0,
            Interaction::Hovered => 0.46,
            Interaction::None => 0.0,
        };
        let now = img.color.alpha();
        if (now - want).abs() > 0.004 {
            let next = if (now - want).abs() < 0.02 { want } else { now + (want - now) * step };
            img.color.set_alpha(next);
        }
    }
}

/// A plate: the dark ground every piece of the interface lies on.
pub fn plate(s: Scale) -> impl Bundle {
    let at = |c: Color, p: f32| ColorStop::percent(c, p);
    (
        BackgroundColor(SOOT),
        BackgroundGradient::from(LinearGradient::to_bottom(vec![
            at(Color::srgb_u8(0x26, 0x20, 0x19), 0.0),
            at(Color::srgb_u8(0x1A, 0x16, 0x11), 46.0),
            at(Color::srgb_u8(0x14, 0x11, 0x0D), 100.0),
        ])),
        BoxShadow(vec![
            ShadowStyle {
                color: shade(0.55),
                x_offset: Val::Px(0.0),
                y_offset: Val::Px(0.0),
                spread_radius: Val::Px(2.0),
                blur_radius: Val::Px(1.0),
            },
            ShadowStyle {
                color: shade(0.38),
                x_offset: Val::Px(0.0),
                y_offset: s.px(10.0),
                spread_radius: Val::Px(0.0),
                blur_radius: s.px(22.0),
            },
        ]),
        Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: HAIR },
        super::ModernUiBlocksWorld,
    )
}

/// An icon drawn `px` wide (design pixels). `c_` icons keep their own colours.
pub fn icon(art: &FieldArt, s: Scale, name: &str, px: f32, color: Color) -> impl Bundle {
    icon_from(art.get(name), s, name, px, color)
}

pub fn icon_off(art: &FieldArt, s: Scale, name: &str, px: f32) -> impl Bundle {
    icon_from(art.off(name), s, name, px, Color::WHITE)
}

/// The exported files keep a rim of one unit, so outlines are never cut.
fn icon_from(image: Handle<Image>, s: Scale, name: &str, px: f32, color: Color) -> impl Bundle {
    let own = ["c_", "o_", "u_"].iter().any(|k| name.starts_with(k));
    let units = if own { 48.0 } else { 32.0 };
    let side = s.f(px);
    let rim = side / units;
    (
        ImageNode {
            image,
            color: if own { Color::WHITE.with_alpha(color.alpha()) } else { color },
            image_mode: NodeImageMode::Stretch,
            ..default()
        },
        Node {
            width: Val::Px(side + 2.0 * rim),
            height: Val::Px(side + 2.0 * rim),
            margin: UiRect::all(Val::Px(-rim)),
            flex_shrink: 0.0,
            ..default()
        },
        bevy::ui::FocusPolicy::Pass,
    )
}

/// Any picture at a fixed size.
pub fn picture(image: Handle<Image>, w: Val, h: Val, color: Color) -> impl Bundle {
    (
        ImageNode { image, color, image_mode: NodeImageMode::Stretch, ..default() },
        Node { width: w, height: h, flex_shrink: 0.0, ..default() },
        bevy::ui::FocusPolicy::Pass,
    )
}

/// A regiment's flag, `w` wide: waving cloth in the owner's colour, the
/// regiment's silhouette on it.
pub fn flag(p: &mut ChildSpawnerCommands, art: &FieldArt, s: Scale, w: f32, kind: &str, cloth: Color, margin: UiRect) {
    let w = s.f(w);
    let u = w / 84.0;
    p.spawn((
        Node { width: Val::Px(w), height: Val::Px(w * 52.0 / 84.0), flex_shrink: 0.0, margin, ..default() },
        bevy::ui::FocusPolicy::Pass,
    ))
    .with_children(|f| {
        let mut layer = |name: &str, color: Color, l: f32, t: f32, w: f32, h: f32| {
            f.spawn((
                ImageNode { image: art.get(name), color, image_mode: NodeImageMode::Stretch, ..default() },
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(l * u),
                    top: Val::Px(t * u),
                    width: Val::Px(w * u),
                    height: Val::Px(h * u),
                    ..default()
                },
                bevy::ui::FocusPolicy::Pass,
            ));
        };
        layer("b_cloth", cloth, -1.0, -4.0, 86.0, 60.0);
        layer("b_fold", Color::WHITE, -1.0, -4.0, 86.0, 60.0);
        layer("b_edge", Color::srgba(0.07, 0.055, 0.04, 0.75), -1.0, -4.0, 86.0, 60.0);
        let ink = if kind == "s_hq" { Color::srgb_u8(0xFF, 0xD8, 0x4A) } else { Color::WHITE };
        layer(kind, ink, 9.33, 9.33, 65.33, 33.33);
    });
}

/// The silhouette for a unit's icon in the game data: the same kind the
/// original's flags show for it (their `banner_icon`).
pub fn silhouette(icon: &str) -> &'static str {
    let f = file_stem(icon);
    let has = |w: &[&str]| w.iter().any(|w| f.contains(w));
    if has(&["hq", "corps", "brigade"]) {
        "s_hq"
    } else if has(&["engineer"]) {
        "s_engineer"
    } else if has(&["infantryaa", "halftrackaa", "tankaa", "antiair"]) {
        "s_aa"
    } else if has(&["infantryat", "halftrackat", "tankat", "antitank", "goliath", "banzai"]) {
        "s_at"
    } else if has(&["artillery", "rocket"]) {
        "s_gun"
    } else if has(&["parat", "airborne"]) {
        "s_para"
    } else if has(&["kingtiger", "tankheavy", "tankflame", "armorheavy"]) {
        "s_heavy"
    } else if has(&["tankette", "tanklight", "armorlight"]) {
        "s_light"
    } else if has(&["truck", "motorpool"]) {
        "s_truck"
    } else if has(&["tank", "armor"]) {
        "s_medium"
    } else if has(&["halftrack", "mechan", "mobile"]) {
        "s_half"
    } else {
        "s_rifle"
    }
}

/// Whether a unit walks, by its icon in the game data.
pub fn on_foot(icon: &str) -> bool {
    let f = file_stem(icon);
    !["hq", "corps", "brigade", "track", "tank", "armor", "truck", "motorpool", "mechan", "mobile"].iter().any(|w| f.contains(w))
}

/// What is counted in a unit: men, tanks, or simply its strength.
pub fn counted(icon: &str) -> &'static str {
    match silhouette(icon) {
        "s_gun" | "s_aa" => "strong",
        _ if on_foot(icon) => "men",
        "s_light" | "s_medium" | "s_heavy" if !file_stem(icon).contains("mechan") && !file_stem(icon).contains("infantry") => "tanks",
        _ => "strong",
    }
}

/// A data path's file name, small letters, without its ending.
pub fn file_stem(path: &str) -> String {
    let f = path.rsplit(['/', '\\', ':']).next().unwrap_or(path);
    f.rsplit_once('.').map_or(f, |(a, _)| a).to_ascii_lowercase()
}

/// Our icon and its short name for an order button of the game data
/// (`UI/Game/ActionButtons`, `UI/Game/BuildingButtons`).
pub fn order_icon(texture: &str) -> Option<(&'static str, &'static str)> {
    Some(match file_stem(texture).as_str() {
        "iconmove" => ("c_move", "Move"),
        "iconattack" => ("c_attack", "Attack"),
        "iconteamattack" | "iconteamattackselected" => ("o_teamattack", "Attack"),
        "iconretreat" => ("c_retreat", "Retreat"),
        "iconrout" => ("o_rout", "Break off"),
        "iconstop" => ("c_stop", "Stop"),
        "iconguard" => ("c_guard", "Guard"),
        "iconteamdefend" | "iconteamdefendselected" => ("o_teamdefend", "Defend"),
        "iconexplore" => ("c_explore", "Explore"),
        "iconteamexplore" => ("o_teamexplore", "Explore"),
        "iconattach" | "iconhqattach" => ("c_attach", "Attach"),
        "icondetach" | "iconhqdetach" => ("c_detach", "Detach"),
        "iconteamcommands" => ("c_team", "Team"),
        "iconalliedteamcommand" => ("o_alliedteamcommand", "Team"),
        "iconsetrallypoint" => ("c_rally", "Rally"),
        "iconresearch" => ("c_research", "Research"),
        "iconpack" => ("c_pack", "Pack"),
        "iconunpack" => ("c_unpack", "Unpack"),
        "iconsell" => ("c_sell", "Sell"),
        "iconcancel" => ("c_back", "Back"),
        "iconbombard" => ("c_bombard", "Bombard"),
        "iconupgrade" => ("c_upgrade", "Upgrade"),
        "icongroupbehaviorenable" | "icongroupbehaviordisable" => ("c_group", "Group"),
        "iconrecruitlocation" | "iconcommission" => ("c_deploy", "Deploy"),
        "iconcorps" => ("o_corps", "Deploy"),
        "iconcommandall" => ("o_commandall", "All"),
        "icondepotsupply" => ("o_depotsupply", "Supply"),
        "icondepotammo" => ("o_depotammo", "Ammo"),
        "icondepotoil" => ("o_depotoil", "Oil"),
        "iconbrigadeengineer" => ("o_brigadeengineer", "Engineers"),
        "iconbrigadeartillery" => ("o_brigadeartillery", "Artillery"),
        "iconmotorpool" => ("o_motorpool", "Motor pool"),
        "iconairfield" => ("o_airfield", "Airfield"),
        "icongerkingtiger" => ("o_gerkingtiger", "King Tiger"),
        "iconhqinfantry" => ("c_hq_rifle", "Infantry"),
        "iconhqairborne" => ("c_hq_para", "Airborne"),
        "iconhqmechanized" => ("c_hq_half", "Mechanized"),
        "iconhqarmor" => ("c_hq_medium", "Armor"),
        "iconteamgiveresources" => ("o_teamgiveresources", "Give"),
        "iconteamrequestresources" => ("o_teamrequestresources", "Request"),
        _ => return None,
    })
}

/// Our picture for a special operation of the game data (`UI/.../SpecialOps`).
pub fn op_picture(texture: &str) -> Option<&'static str> {
    Some(match file_stem(texture).as_str() {
        "iconcarpetbomb" => "p_carpet",
        "iconmaskirovka" => "p_decoy",
        "iconassemblyline" => "p_assembly",
        "iconreorganizehq" | "iconcorps" => "p_corps",
        "iconblitzkrieg" => "p_blitzkrieg",
        "iconsupplydrop" => "p_supplydrop",
        "iconmilitarygearup" => "p_gearup",
        "iconvweapons" => "p_vweapons",
        "iconpropagandawar" => "p_propaganda",
        "iconespionage" => "p_espionage",
        "iconpanzerhohle" => "p_panzerhohle",
        "iconforcedmarch" | "icontroopmovement" => "p_march",
        "iconfear" => "p_fear",
        "iconresupplytank" => "p_resupplytank",
        "iconcourage" => "p_courage",
        "iconcodebreaker" => "p_codebreaker",
        "iconsabotage" => "p_sabotage",
        "iconsmokebarrage" => "p_smoke",
        "iconradarscan" => "p_radar",
        "iconsandbagging" => "p_sandbag",
        "iconsecretagent" => "p_agent",
        "iconeconomicaid" => "p_aid",
        "iconresupply" => "p_resupply",
        "iconresupplymech" => "p_resupplymech",
        "iconbanzaicharge" => "p_banzai",
        "iconlendlease" => "p_lendlease",
        "iconrapiddeployment" => "p_rapid",
        "iconkamikaze" => "p_kamikaze",
        "iconindustrialsabotage" => "p_industrial",
        "iconcommunistzeal" => "p_zeal",
        "icondoubleguard" => "p_guard2",
        "iconpurge" => "p_purge",
        "iconmechanizedadvance" => "p_mechadvance",
        "iconatomicbomb" => "p_atom",
        _ => return None,
    })
}

/// Minutes and seconds, as a wait is written.
pub fn wait(seconds: f32) -> String {
    let t = seconds.max(0.0).ceil() as u32;
    format!("{}:{:02}", t / 60, t % 60)
}

/// A player's colour as cloth: the original's pure screen colours, taken down to
/// what dyed wool can be. The hue stays, so nobody is mistaken for another.
pub fn rgb(c: [u8; 3]) -> Color {
    let c = Color::srgb_u8(c[0], c[1], c[2]);
    let mut k = bevy::color::Oklcha::from(c);
    k.chroma = k.chroma.min(0.185);
    k.lightness = k.lightness.clamp(0.30, 0.86);
    let c = c.with_alpha(1.0).to_srgba();
    let k = Color::from(k).to_srgba();
    if k.red.is_finite() && k.green.is_finite() && k.blue.is_finite() {
        Color::srgb(k.red.clamp(0.0, 1.0), k.green.clamp(0.0, 1.0), k.blue.clamp(0.0, 1.0))
    } else {
        c.into()
    }
}

/// The same for pictures made of bytes.
pub fn rgb8(c: [u8; 3]) -> [u8; 3] {
    let k = rgb(c).to_srgba();
    [k.red, k.green, k.blue].map(|v| (v * 255.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_named_icon_is_embedded() {
        let have: std::collections::HashSet<&str> = FIELD_ICONS.iter().map(|(n, _)| *n).collect();
        let src = include_str!("look.rs");
        let mut seen = 0;
        for part in src.split('"').skip(1).step_by(2) {
            let named = part.len() > 3
                && ["c_", "f_", "p_", "s_", "b_"].iter().any(|p| part.starts_with(p))
                && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
            if named {
                seen += 1;
                assert!(have.contains(part), "{part} has no picture");
            }
        }
        assert!(seen > 70, "only {seen} names were checked");
    }

    #[test]
    fn a_picture_carries_every_smaller_copy() {
        let img = with_mips(image::RgbaImage::from_pixel(288, 184, image::Rgba([200, 100, 50, 255])));
        assert_eq!(img.texture_descriptor.mip_level_count, 9);
        let (mut w, mut h, mut want) = (288usize, 184usize, 0);
        for _ in 0..9 {
            want += w * h * 4;
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
        }
        let data = img.data.as_ref().unwrap();
        assert_eq!(data.len(), want);
        // A plain colour stays that colour down to the last pixel.
        for (a, b) in data[data.len() - 4..].iter().zip([200u8, 100, 50, 255]) {
            assert!(a.abs_diff(b) <= 1);
        }
    }

    #[test]
    fn clear_pixels_do_not_darken_an_edge() {
        let mut top = image::RgbaImage::new(2, 2);
        top.put_pixel(0, 0, image::Rgba([255, 255, 255, 255]));
        let data = with_mips(top).data.unwrap();
        assert_eq!(&data[16..20], &[255, 255, 255, 64]);
    }

    #[test]
    fn the_scale_keeps_the_design_and_small_screens_readable() {
        assert_eq!(Scale::of(Vec2::new(1920.0, 1080.0)).0, 1.0);
        assert_eq!(Scale::of(Vec2::new(3840.0, 2160.0)).0, 2.0);
        // The whole choice of interface sizes makes a difference, on every screen.
        for (w, h) in [(1024.0, 768.0), (1280.0, 720.0), (1920.0, 1080.0), (1920.0, 1200.0), (2560.0, 1440.0), (3440.0, 1440.0)] {
            let (whole, top) = (Vec2::new(w, h), Scale::largest(Vec2::new(w, h)));
            let drawn = |size: f32| Scale::of(whole).within(whole / size).0 * size;
            assert!((drawn(top) - Scale::of(whole).0 * top).abs() < 0.001, "{w}x{h} at {top}");
        }
        assert_eq!(Scale::largest(Vec2::new(2560.0, 1440.0)), 1.25);
        let small = Scale::of(Vec2::new(1280.0, 720.0)).0;
        assert!((small - 0.8).abs() < 1e-4, "{small}");
    }

    #[test]
    fn units_get_their_silhouettes() {
        for (icon, want) in [
            ("UI/Game/RegimentButtons/IconInfantry.png", "s_rifle"),
            ("UI/Game/RegimentButtons/IconInfantryArmored.png", "s_medium"),
            ("UI/Game/RegimentButtons/IconInfantryAT.png", "s_at"),
            ("UI/Game/RegimentButtons/IconInfantryArtillery.png", "s_gun"),
            ("UI/Game/RegimentButtons/IconTankHeavy.png", "s_heavy"),
            ("UI/Game/RegimentButtons/IconGERKingTiger.png", "s_heavy"),
            ("UI/Game/RegimentButtons/IconTankMedium.png", "s_medium"),
            ("UI/Game/RegimentButtons/IconJPNTankette.png", "s_light"),
            ("UI/Game/RegimentButtons/IconHalftrackAT.png", "s_at"),
            ("UI/Game/RegimentButtons/IconHalftrackAA.png", "s_aa"),
            ("UI/Game/RegimentButtons/IconHalftrackArtillery.png", "s_gun"),
            ("UI/Game/RegimentButtons/IconHalftrack.png", "s_half"),
            ("UI/Game/RegimentButtons/IconInfantryMechanized.png", "s_half"),
            ("UI/Game/RegimentButtons/IconInfantryAA.png", "s_aa"),
            ("UI/Game/RegimentButtons/IconInfantryAssault.png", "s_rifle"),
            ("UI/Game/RegimentButtons/IconInfantryGoliath.png", "s_at"),
            ("UI/Game/RegimentButtons/IconJPNInfantryBanzai.png", "s_at"),
            ("UI/Game/RegimentButtons/IconUSAInfantryFlame.png", "s_rifle"),
            ("UI/Game/RegimentButtons/IconTankAA.png", "s_aa"),
            ("UI/Game/RegimentButtons/IconTankAT.png", "s_at"),
            ("UI/Game/RegimentButtons/IconTankArtillery.png", "s_gun"),
            ("UI/Game/RegimentButtons/IconTankLight.png", "s_light"),
            ("UI/Game/RegimentButtons/IconTankMechanized.png", "s_medium"),
            ("UI/Game/RegimentButtons/IconGBRTankFlame.png", "s_heavy"),
            ("UI/Game/RegimentButtons/IconParatrooperBanzai.png", "s_at"),
            ("UI/Game/RegimentButtons/IconGBRSASParatroopers.png", "s_para"),
            ("UI/Game/RegimentButtons/IconRUSRocketTank.png", "s_gun"),
            ("UI/Game/RegimentButtons/IconEngineer.png", "s_engineer"),
            ("UI/Icons/Truck.png", "s_truck"),
            ("UI/Game/RegimentButtons/IconParatrooper.png", "s_para"),
            ("UI/Game/RegimentButtons/IconRUSRocketTruck.png", "s_gun"),
            ("UI/Game/BuildingButtons/IconHQArmor.png", "s_hq"),
        ] {
            assert_eq!(silhouette(icon), want, "{icon}");
            assert!(super::super::field_icons::FIELD_ICONS.iter().any(|(n, _)| *n == want), "{want} is drawn");
        }
        for (icon, foot, what) in [("IconEngineer.png", true, "men"), ("IconInfantryAT.png", true, "men"), ("IconInfantryAA.png", true, "strong"), ("IconTankAT.png", false, "strong"), ("IconTankMedium.png", false, "tanks"), ("IconHalftrack.png", false, "strong"), ("IconInfantryMechanized.png", false, "strong")] {
            assert_eq!((on_foot(icon), counted(icon)), (foot, what), "{icon}");
        }
    }

    #[test]
    fn pictures_of_the_game_data_have_our_drawings() {
        for (texture, want) in [
            ("UI/Game/ActionButtons/IconRaze.tga", "o_raze"),
            ("UI/Game/RegimentButtons/IconInfantryArmored.png", "o_infantryarmored"),
            ("UI/Game/BuildingButtons/IconDepotOil.png", "o_depotoil"),
            ("UI/Game/PropertyIcons/IconPropertyEntrenched.tga", "o_propertyentrenched"),
            ("UI/Game/AbilityIcons/IconAbilityDamageFire.tga", "o_abilitydamagefire"),
            ("UI/Game/TechIcons/IconGarand.tga", "t_garand"),
            ("GERTankKingTigerIcon.tga", "u_gertankkingtiger"),
        ] {
            assert_eq!(drawn(texture), Some(want), "{texture}");
        }
        for nation in ["GBR", "GER", "JPN", "RUS", "USA"] {
            for unit in ["Infantry", "InfantryAT", "InfantryMG", "InfantryMortar", "Engineer", "Paratrooper", "TankLight", "TankHeavy", "Halftrack", "Truck", "Fighter", "Bomber", "Battleship"] {
                assert!(drawn(&format!("{nation}{unit}Icon.tga")).is_some(), "{nation} {unit}");
            }
        }
        assert_eq!(drawn("IconSomethingElse.tga"), None);
        assert_eq!(drawn(""), None);
    }

    #[test]
    fn waits_read_as_minutes() {
        assert_eq!(wait(352.0), "5:52");
        assert_eq!(wait(0.2), "0:01");
        assert_eq!(wait(3600.0), "60:00");
    }
}
