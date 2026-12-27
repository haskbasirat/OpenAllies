//! Pictures: the game's own scenes behind the pages, the lamp and the strap,
//! and the few small signs, which are drawn as lines at any size.
use super::*;
use egui::{ColorImage, Shape, TextureHandle, TextureOptions};
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};

pub const WHOLE: Rect = Rect {
    min: Pos2::ZERO,
    max: Pos2 { x: 1., y: 1. },
};

/// What every control draws with.
pub struct Look {
    pub glow: TextureHandle,
    pub halo: TextureHandle,
    straps: Mutex<HashMap<[u32; 2], TextureHandle>>,
}

/// A round light, from `middle` to nothing at the rim. Fine grain in it keeps
/// the fall from showing as rings.
fn round(size: usize, ink: [f32; 3], strength: impl Fn(f32) -> f32) -> ColorImage {
    let half = (size as f32 - 1.) * 0.5;
    let pixels = (0..size * size)
        .map(|i| {
            let (x, y) = ((i % size) as f32, (i / size) as f32);
            let r = ((x - half) / half).hypot((y - half) / half).min(1.);
            let a = strength(r);
            let grain = ((i as u32).wrapping_mul(2_654_435_761) >> 24) as f32 / 255. - 0.5;
            let part = |v: f32| {
                if a <= 0. { 0 } else { (v * a + grain).round().clamp(0., 255.) as u8 }
            };
            let [r, g, b] = ink.map(part);
            Color32::from_rgba_premultiplied(r, g, b, part(255.).max(r))
        })
        .collect();
    ColorImage::new([size, size], pixels)
}

/// Cotton webbing: ribs, a weave, and a stitched edge above and below.
fn webbing([w, h]: [u32; 2]) -> ColorImage {
    let unit = (h as f32 / 64.).max(0.4);
    let edge = (2.6 * unit).round().max(1.) as u32;
    let every = |n: f32| (n * unit.max(0.67)).round().max(2.) as u32;
    let (rib, weave) = (every(3.), every(4.));
    let pixels = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let t = y as f32 / (h - 1).max(1) as f32;
            let (top, low) = ([214., 198., 158.], [191., 174., 130.]);
            let mut c: [f32; 3] = std::array::from_fn(|i| top[i] + (low[i] - top[i]) * t);
            let mut over = |ink: [f32; 3], a: f32| {
                for (c, o) in c.iter_mut().zip(ink) {
                    *c += (o - *c) * a;
                }
            };
            if y % rib == 0 {
                over([255., 250., 230.], 0.10);
            }
            if x % weave == 0 {
                over([60., 44., 16.], 0.10);
            }
            if y < edge {
                over([74., 56., 24.], 0.35);
            } else if y + edge >= h {
                over([74., 56., 24.], 0.45);
            }
            Color32::from_rgb(c[0] as u8, c[1] as u8, c[2] as u8)
        })
        .collect();
    ColorImage::new([w as usize, h as usize], pixels)
}

impl Look {
    pub(super) fn install(ctx: &egui::Context) {
        let load = |name, image| ctx.load_texture(name, image, TextureOptions::LINEAR);
        let look = Self {
            glow: load(
                "lamp",
                round(192, [255., 226., 172.], |r| {
                    if r < 0.45 {
                        0.50 + (0.22 - 0.50) * r / 0.45
                    } else {
                        0.22 * (1. - (r - 0.45) / 0.55).max(0.)
                    }
                }),
            ),
            halo: load(
                "halo",
                round(192, [54., 46., 35.], |r| (1. - r * r).powi(2) * 0.85),
            ),
            straps: Mutex::default(),
        };
        ctx.data_mut(|d| d.insert_temp(egui::Id::NULL, Arc::new(look)));
    }

    pub fn of(ctx: &egui::Context) -> Arc<Self> {
        ctx.data(|d| d.get_temp(egui::Id::NULL))
            .expect("the look is installed with the fonts")
    }

    /// A strap cut to size, so that its weave stays sharp.
    pub fn strap(&self, ctx: &egui::Context, size: Vec2) -> TextureHandle {
        let size = [size.x, size.y].map(|v| v.round().clamp(1., 2048.) as u32);
        let mut straps = self.straps.lock().unwrap_or_else(|e| e.into_inner());
        if straps.len() > 24 {
            // A window drawn at many sizes leaves old cuts behind.
            straps.clear();
        }
        straps
            .entry(size)
            .or_insert_with(|| ctx.load_texture("strap", webbing(size), TextureOptions::LINEAR))
            .clone()
    }
}

/// The game's own scenes, shaded for the words on them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scene {
    Town,
    Village,
    Snow,
    Woods,
    Score,
    Coast,
    Quiet,
    Camp,
    Line,
    Editor,
}

impl Scene {
    fn bytes(self) -> &'static [u8] {
        macro_rules! scene {
            ($name:literal) => {
                include_bytes!(concat!(
                    "../../../aa-bevy/src/ui/modern/art/scene/",
                    $name,
                    ".jpg"
                ))
            };
        }
        match self {
            Self::Town => scene!("menu"),
            Self::Village => scene!("loading"),
            Self::Snow => scene!("loading3"),
            Self::Woods => scene!("loading2"),
            Self::Score => scene!("score"),
            Self::Coast => scene!("lan"),
            Self::Quiet => scene!("quiet"),
            Self::Camp => scene!("lobby"),
            Self::Line => scene!("options"),
            Self::Editor => include_bytes!("../../assets/editor.jpg"),
        }
    }
}

pub fn decode(bytes: &[u8]) -> Option<ColorImage> {
    let image = image::load_from_memory(bytes).ok()?.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, image.as_raw()))
}

/// Scenes are read when a page first needs them, away from the window's own
/// thread.
#[derive(Default)]
pub struct Scenes {
    kept: HashMap<Scene, TextureHandle>,
    coming: Vec<(Scene, Receiver<Option<ColorImage>>)>,
    /// Read at once: for screenshots and tests.
    pub now: bool,
}

impl Scenes {
    pub fn get(&mut self, ctx: &egui::Context, scene: Scene) -> Option<TextureHandle> {
        let load =
            |image| ctx.load_texture(format!("{scene:?}"), image, TextureOptions::LINEAR);
        if let Some(t) = self.kept.get(&scene) {
            return Some(t.clone());
        }
        if self.now {
            let t = load(decode(scene.bytes())?);
            self.kept.insert(scene, t.clone());
            return Some(t);
        }
        if let Some(i) = self.coming.iter().position(|(s, _)| *s == scene) {
            let image = self.coming[i].1.try_recv().ok()?;
            self.coming.swap_remove(i);
            let t = load(image?);
            self.kept.insert(scene, t.clone());
            return Some(t);
        }
        let (tx, rx) = channel();
        self.coming.push((scene, rx));
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(decode(scene.bytes()));
            wake.request_repaint();
        });
        None
    }
}

/// Fills `rect` without stretching. `look` is the part of the picture kept in
/// view when some of it has to be cut, from 0 to 1 across and down.
pub fn cover(p: &Painter, tex: &TextureHandle, rect: Rect, look: Vec2, near: f32, tint: Color32) {
    let aspect = rect.aspect_ratio() / tex.aspect_ratio();
    let size = vec2(aspect.min(1.), aspect.recip().min(1.)) / near;
    let min = Pos2::ZERO + (Vec2::splat(1.) - size) * look;
    p.image(tex.id(), rect, Rect::from_min_size(min, size), tint);
}

pub fn window_icon() -> egui::IconData {
    let img = image::load_from_memory_with_format(
        include_bytes!("../../assets/launcher.ico"),
        image::ImageFormat::Ico,
    )
    .expect("bundled window icon")
    .into_rgba8();
    egui::IconData {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Down,
    Right,
    Up,
    Back,
    Folder,
    Check,
    Cross,
    Out,
}

/// A small sign in the middle of `c`, drawn on a field of 24 by 24.
pub fn icon(p: &Painter, kind: Icon, c: Pos2, size: f32, ink: Color32) {
    let pt = |(x, y): (f32, f32)| c + vec2(x - 12., y - 12.) * (size / 24.);
    let pen = Stroke::new((size * 0.10).max(1.5), ink);
    let line = |points: &[(f32, f32)]| {
        p.add(Shape::line(points.iter().copied().map(pt).collect(), pen));
    };
    let solid = |points: &[(f32, f32)]| {
        p.add(Shape::convex_polygon(
            points.iter().copied().map(pt).collect(),
            ink,
            Stroke::NONE,
        ));
    };
    match kind {
        Icon::Down => solid(&[(4., 8.), (20., 8.), (12., 17.)]),
        Icon::Right => solid(&[(8., 4.), (17., 12.), (8., 20.)]),
        Icon::Up => {
            line(&[(12., 20.), (12., 5.)]);
            line(&[(5., 12.), (12., 5.), (19., 12.)]);
        }
        Icon::Back => {
            line(&[(20., 12.), (5., 12.)]);
            line(&[(12., 5.), (5., 12.), (12., 19.)]);
        }
        Icon::Folder => {
            solid(&[(2., 6.), (9., 6.), (11., 8.), (22., 8.), (22., 20.), (2., 20.)]);
        }
        Icon::Check => line(&[(4., 13.), (10., 19.), (20., 5.)]),
        Icon::Cross => {
            line(&[(5., 5.), (19., 19.)]);
            line(&[(5., 19.), (19., 5.)]);
        }
        Icon::Out => {
            line(&[(6., 18.), (18., 6.)]);
            line(&[(8., 6.), (18., 6.), (18., 16.)]);
        }
    }
}

/// Turns slowly while something is under way.
pub fn waiting(ui: &Ui, c: Pos2, r: f32) {
    let t = ui.input(|i| i.time) as f32;
    let points = (0..=20)
        .map(|i| c + Vec2::angled(t * 4.6 + TAU * 0.68 * i as f32 / 20.) * r)
        .collect();
    ui.painter()
        .add(Shape::line(points, Stroke::new(2.0_f32, WEB)));
    ui.ctx().request_repaint();
}
