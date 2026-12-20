//! The mark and navigation icons are vectors. Scale them with the viewport.
use super::*;
use egui::{Painter, Shape, TextureHandle, TextureOptions};
use std::f32::consts::TAU;

pub struct Slide {
    pub name: &'static str,
    pub texture: TextureHandle,
    pub crop: Rect,
}

pub struct Artwork {
    pub faces: Vec<Option<TextureHandle>>,
    pub bulletin: Option<TextureHandle>,
    pub slides: Vec<Slide>,
    pub selected: usize,
    pub expanded: bool,
    pub choosing: bool,
    pub editor: TextureHandle,
}

impl Artwork {
    pub fn new(ctx: &egui::Context, root: Option<&std::path::Path>) -> Self {
        let load = |name: &'static str, bytes: &[u8]| {
            let image = image::load_from_memory(bytes).ok()?.into_rgba8();
            Some(ctx.load_texture(
                name,
                egui::ColorImage::from_rgba_unmultiplied(
                    [image.width() as usize, image.height() as usize],
                    image.as_raw(),
                ),
                TextureOptions::LINEAR,
            ))
        };
        let mut slides = Vec::new();
        let full = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
        if let Some(root) = root {
            let art = root.join("reconstruction/release/Expanded-v16.1/game/launcher-art");
            let video = root.join("rust-rebuild/assets-cache/video/MainMenu");
            for (name, path) in [
                ("Air raid", art.join("hero-1.jpg")),
                ("London", video.join("GBRIntroMovie/0158.jpg")),
                ("North Africa", art.join("hero-2.jpg")),
                ("Armor", video.join("../Campaign/AxisIntro/0890.jpg")),
            ] {
                if let Some(texture) = std::fs::read(path).ok().and_then(|b| load(name, &b)) {
                    slides.push(Slide {
                        name,
                        texture,
                        crop: if name == "Armor" {
                            Rect::from_min_max(pos2(0., 0.195), pos2(1., 0.806))
                        } else {
                            full
                        },
                    });
                }
            }
        }
        // Keep the gallery usable before the player's local artwork is available.
        slides.push(Slide {
            name: "Agrinion",
            texture: load(
                "Agrinion",
                include_bytes!("../../../../docs/screenshots/battle.jpg"),
            )
            .unwrap(),
            crop: Rect::from_min_max(pos2(0.06, 0.061), pos2(1., 0.696)),
        });
        if slides.len() == 1 {
            slides.push(Slide {
                name: "Banners",
                texture: load(
                    "Banners",
                    include_bytes!("../../../../docs/screenshots/banners.jpg"),
                )
                .unwrap(),
                crop: Rect::from_min_max(pos2(0.06, 0.061), pos2(1., 0.696)),
            });
        }
        let editor = load(
            "Editor",
            include_bytes!("../../../../docs/screenshots/editor.jpg"),
        )
        .unwrap();
        let faces = [
            "USA/Patton",
            "GBR/Montgomery",
            "USA/Nimitz",
            "RUS/Zhukov",
            "GBR/Wingate",
        ]
        .into_iter()
        .map(|key| {
            let folder = root?
                .join("reconstruction/assets/converted/textures/Generals")
                .join(key);
            let name = key.split('/').next_back()?;
            let bytes = std::fs::read(folder.join(format!("{name}Portrait.png"))).ok()?;
            load(name, &bytes)
        })
        .collect();
        let bulletin = root
            .and_then(|root| {
                std::fs::read(
                    root.join("reconstruction/release/Expanded-v16.1/game/launcher-art/hero-2.jpg"),
                )
                .ok()
            })
            .and_then(|bytes| load("Campaign map", &bytes));
        Self {
            faces,
            bulletin,
            selected: std::env::var("OA_PREVIEW_SLIDE")
                .ok()
                .and_then(|it| it.parse::<usize>().ok())
                .filter(|n| *n < slides.len())
                .unwrap_or(0),
            slides,
            expanded: std::env::var_os("OA_PREVIEW_EXPANDED").is_some(),
            choosing: std::env::var_os("OA_PREVIEW_CHOOSER").is_some(),
            editor,
        }
    }
    pub fn change(&mut self, step: isize) {
        self.selected =
            (self.selected as isize + step).rem_euclid(self.slides.len() as isize) as usize;
    }
}

/// Preserve the captured frame's aspect ratio at any window size.
pub fn picture(ui: &Ui, tex: &TextureHandle, rect: Rect, source: Rect, corner: u8) {
    let aspect = rect.aspect_ratio() / (tex.aspect_ratio() * source.aspect_ratio());
    let size = vec2(
        source.width() * aspect.min(1.),
        source.height() * aspect.recip().min(1.),
    );
    let uv = Rect::from_center_size(source.center(), size);
    egui::Image::new((tex.id(), tex.size_vec2()))
        .uv(uv)
        .corner_radius(corner)
        .paint_at(ui, rect);
}

fn star_path(c: Pos2, r: f32) -> [Pos2; 10] {
    std::array::from_fn(|i| {
        c + Vec2::angled(TAU * (i as f32 / 10. - 0.25)) * r * if i % 2 == 0 { 1. } else { 0.45 }
    })
}
pub fn star(p: &Painter, c: Pos2, r: f32, color: Color32) {
    let pts = star_path(c, r);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(c, color);
    for point in pts {
        mesh.colored_vertex(point, color);
    }
    for i in 0..10 {
        mesh.add_triangle(0, i + 1, (i + 1) % 10 + 1);
    }
    p.add(mesh);
}
pub fn insignia(p: &Painter, c: Pos2, s: f32) {
    for dir in [-1., 1.] {
        for i in 0..3 {
            let y = -0.33 + 0.22 * i as f32;
            let x = 1. - 0.15 * i as f32;
            let pt = |x: f32, y: f32| c + vec2(x * dir, y) * s;
            p.add(Shape::convex_polygon(
                vec![
                    pt(0.51, y),
                    pt(x, y),
                    pt(x - 0.095, y + 0.15),
                    pt(0.51, y + 0.15),
                ],
                GOLD,
                Stroke::NONE,
            ));
        }
    }
    p.circle_stroke(c, s * 0.415, Stroke::new(s * 0.075, GOLD));
    star(p, c, s * 0.34, GOLD);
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
    Play,
    Left,
    Right,
    Picture,
    Bell,
    Expand,
    UpRight,
    Folder,
    Gear,
    Info,
    Refresh,
    Download,
    Copy,
    Check,
    Back,
    Group,
    Home,
    Display,
    Cancel,
    Tool,
}
pub fn icon(p: &Painter, kind: Icon, c: Pos2, size: f32, color: Color32) {
    let pt = |x: f32, y: f32| c + vec2(x - 12., y - 12.) * (size / 24.);
    let s = Stroke::new((size * 0.082).max(1.45), color);
    let line = |points: &[(f32, f32)]| {
        p.add(Shape::line(
            points.iter().map(|&(x, y)| pt(x, y)).collect(),
            s,
        ));
    };
    let rect = |x, y, w, h| {
        p.rect_stroke(
            Rect::from_min_max(pt(x, y), pt(x + w, y + h)),
            2,
            s,
            StrokeKind::Middle,
        );
    };
    let circle = |x, y, r| {
        p.circle_stroke(pt(x, y), r * size / 24., s);
    };
    match kind {
        Icon::Play => {
            p.add(Shape::convex_polygon(
                vec![pt(5., 2.), pt(22., 12.), pt(5., 22.)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Left => line(&[(15., 5.), (8., 12.), (15., 19.)]),
        Icon::Bell => {
            line(&[
                (3., 17.5),
                (5.5, 14.),
                (5.5, 9.),
                (6., 6.5),
                (8., 4.),
                (10., 3.),
                (14., 3.),
                (16., 4.),
                (18., 6.5),
                (18.5, 9.),
                (18.5, 14.),
                (21., 17.5),
                (3., 17.5),
            ]);
            line(&[(9.5, 20.), (10.5, 21.), (13.5, 21.), (14.5, 20.)]);
        }
        Icon::Picture => {
            rect(2., 3., 20., 18.);
            circle(8., 9., 1.8);
            line(&[(3., 18.), (9., 13.), (12., 16.), (16., 11.), (22., 17.)]);
        }
        Icon::Expand => {
            for (x, y) in [(1., 1.), (-1., 1.), (-1., -1.), (1., -1.)] {
                line(&[
                    (12. + x * 3., 12. + y * 9.),
                    (12. + x * 9., 12. + y * 9.),
                    (12. + x * 9., 12. + y * 3.),
                ]);
            }
        }
        Icon::Right => line(&[(9., 5.), (16., 12.), (9., 19.)]),
        Icon::Back => {
            line(&[(20., 12.), (4., 12.)]);
            line(&[(11., 5.), (4., 12.), (11., 19.)]);
        }
        Icon::UpRight => {
            line(&[(5., 19.), (19., 5.)]);
            line(&[(5., 5.), (19., 5.), (19., 19.)]);
        }
        Icon::Folder => {
            line(&[
                (2., 10.),
                (2., 6.),
                (3., 4.),
                (9., 4.),
                (12., 7.),
                (21., 7.),
                (22., 9.),
                (22., 18.),
                (21., 20.),
                (3., 20.),
                (2., 18.),
                (2., 9.),
            ]);
            line(&[(2., 10.), (22., 10.)]);
        }
        Icon::Gear => {
            circle(12., 12., 3.2);
            let pts = (0..8)
                .flat_map(|i| {
                    [-0.39, -0.22, -0.14, 0.14, 0.22]
                        .into_iter()
                        .zip([8., 8., 10.4, 10.4, 8.])
                        .map(move |(offset, r)| {
                            c + Vec2::angled(i as f32 * TAU / 8. + offset) * (r * size / 24.)
                        })
                })
                .collect();
            p.add(Shape::closed_line(pts, s));
        }
        Icon::Info => {
            circle(12., 12., 9.5);
            line(&[(12., 11.), (12., 17.)]);
            p.circle_filled(pt(12., 7.5), s.width * 0.7, color);
        }
        Icon::Refresh => {
            let pts = (0..26)
                .map(|i| c + Vec2::angled((i as f32 * 0.034 + 0.015) * TAU) * (size * 0.37))
                .collect();
            p.add(Shape::line(pts, s));
            line(&[(19., 3.), (19., 9.), (13., 9.)]);
        }
        Icon::Download => {
            line(&[(12., 2.), (12., 15.)]);
            line(&[(6., 9.), (12., 15.), (18., 9.)]);
            line(&[(3., 15.), (3., 20.), (21., 20.), (21., 15.)]);
        }
        Icon::Copy => {
            rect(8., 8., 13., 13.);
            line(&[(15., 5.), (15., 3.), (3., 3.), (3., 15.), (5., 15.)]);
        }
        Icon::Check => line(&[(3., 13.), (9., 19.), (21., 5.)]),
        Icon::Cancel => {
            line(&[(5., 5.), (19., 19.)]);
            line(&[(5., 19.), (19., 5.)]);
        }
        Icon::Group => {
            circle(9., 8., 3.7);
            line(&[
                (2., 21.),
                (2., 18.),
                (4., 15.),
                (14., 15.),
                (16., 18.),
                (16., 21.),
            ]);
            line(&[(15., 4.5), (18., 6.), (18., 10.), (15., 11.5)]);
            line(&[(18., 15.), (21., 17.), (22., 21.)]);
        }
        Icon::Home => {
            line(&[(2., 11.), (12., 3.), (22., 11.)]);
            line(&[
                (4., 9.5),
                (4., 21.),
                (10., 21.),
                (10., 14.),
                (14., 14.),
                (14., 21.),
                (20., 21.),
                (20., 9.5),
            ]);
        }
        Icon::Display => {
            rect(2., 3., 20., 14.);
            line(&[(12., 17.), (12., 21.)]);
            line(&[(7., 21.), (17., 21.)]);
        }
        Icon::Tool => {
            line(&[
                (17., 2.),
                (15., 6.),
                (18., 9.),
                (22., 7.),
                (21., 11.),
                (18., 13.),
                (14., 13.),
                (6., 21.),
                (3., 21.),
                (3., 18.),
                (11., 10.),
                (11., 6.),
                (13., 3.),
                (17., 2.),
            ]);
        }
    }
}

/// Cut from the same 60 by 90 unit grid as a painted vehicle stencil.
/// Disconnected strokes leave bridges for the counters of the O, P and A.
pub fn title(p: &Painter, center: Pos2, width: f32) {
    let letters = [
        ('O', 60.),
        ('P', 58.),
        ('E', 53.),
        ('N', 61.),
        ('A', 66.),
        ('L', 50.),
        ('L', 50.),
        ('I', 20.),
        ('E', 53.),
        ('S', 59.),
    ];
    let total = letters.iter().map(|(_, w)| w).sum::<f32>() + 9. * 7.;
    let k = width / total;
    for (offset, ink) in [
        (vec2(0., 3.), Color32::from_black_alpha(108)),
        (Vec2::ZERO, PAPER),
    ] {
        let mut origin = center + offset - vec2(width / 2., 45. * k);
        for (letter, w) in letters {
            let shape = |coords: &[(f32, f32)]| {
                p.add(Shape::convex_polygon(
                    coords
                        .iter()
                        .map(|&(x, y)| origin + vec2(x, y) * k)
                        .collect(),
                    ink,
                    Stroke::NONE,
                ));
            };
            let bar = |x, y, r, b| {
                p.rect_filled(
                    Rect::from_min_max(origin + vec2(x, y) * k, origin + vec2(r, b) * k),
                    0,
                    ink,
                );
            };
            match letter {
                'O' | 'P' => {
                    let bottom = if letter == 'O' { 90. } else { 56. };
                    shape(&[
                        (0., 10.),
                        (10., 0.),
                        (20., 0.),
                        (20., bottom),
                        (10., bottom),
                        (0., bottom - 10.),
                    ]);
                    bar(18., 0., w / 2. - 1.65, 17.);
                    bar(w / 2. + 1.65, 0., w - 18., 17.);
                    shape(&[
                        (w - 20., 0.),
                        (w - 10., 0.),
                        (w, 10.),
                        (w, bottom - 10.),
                        (w - 10., bottom),
                        (w - 20., bottom),
                    ]);
                    bar(18., bottom - 17., w / 2. - 1.65, bottom);
                    bar(w / 2. + 1.65, bottom - 17., w - 18., bottom);
                    if letter == 'P' {
                        bar(0., 38., 20., 90.);
                    }
                }
                'E' | 'L' => {
                    bar(0., 0., 20., 90.);
                    bar(19., 73., w, 90.);
                    if letter == 'E' {
                        bar(19., 0., w, 17.);
                        bar(19., 36., w - 6., 53.);
                    }
                }
                'N' => {
                    bar(0., 0., 17., 90.);
                    bar(44., 0., 61., 90.);
                    shape(&[
                        (15., 0.),
                        (20., 0.),
                        (46., 54.),
                        (46., 90.),
                        (41., 90.),
                        (15., 36.),
                    ]);
                }
                'A' => {
                    shape(&[(0., 90.), (19., 0.), (31.5, 0.), (31.5, 32.), (20., 90.)]);
                    shape(&[(34.5, 0.), (47., 0.), (66., 90.), (46., 90.), (34.5, 32.)]);
                    bar(18., 55., 48., 71.);
                }
                'I' => bar(0., 0., w, 90.),
                'S' => {
                    shape(&[(0., 10.), (10., 0.), (28., 0.), (28., 17.), (0., 17.)]);
                    shape(&[(31., 0.), (49., 0.), (w, 10.), (w, 17.), (31., 17.)]);
                    bar(31., 10., w, 17.);
                    bar(40., 16., w, 27.);
                    bar(0., 16., 19., 36.);
                    shape(&[
                        (0., 32.),
                        (19., 30.),
                        (w, 47.),
                        (w, 60.),
                        (40., 60.),
                        (0., 43.),
                    ]);
                    bar(40., 58., w, 75.);
                    bar(0., 63., 19., 75.);
                    shape(&[(0., 73.), (28., 73.), (28., 90.), (10., 90.), (0., 80.)]);
                    shape(&[(31., 73.), (w, 73.), (w, 80.), (49., 90.), (31., 90.)]);
                }
                _ => unreachable!(),
            }
            origin.x += (w + 7.) * k;
        }
    }
}

pub fn portrait(ui: &Ui, art: &Artwork, index: usize, center: Pos2, r: f32, fallback: &str) {
    let p = ui.painter();
    let square = Rect::from_center_size(center, Vec2::splat(r * 2.));
    p.circle_filled(center, r, Color32::from_rgb(52, 68, 87));
    if let Some(Some(tex)) = art.faces.get(index) {
        picture(
            ui,
            tex,
            square,
            Rect::from_min_max(pos2(0.042, 0.042), pos2(0.958, 0.958)),
            r.round() as u8,
        );
    } else {
        p.text(
            center,
            egui::Align2::CENTER_CENTER,
            fallback,
            font_text_semibold(13.),
            PAPER,
        );
    }
    p.circle_stroke(
        center,
        r,
        Stroke::new(1.0_f32, Color32::from_white_alpha(48)),
    );
}
