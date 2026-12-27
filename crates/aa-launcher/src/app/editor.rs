//! The scenario editor: what it does, and the player's own maps.
use super::sheet::{Sheet, place};
use super::*;

const PARTS: [(&str, &str); 3] = [
    (
        "Shape the land",
        "Raise hills, cut rivers and paint fields, woods and roads. Start from an empty map or from any map of the game.",
    ),
    (
        "Place the armies",
        "Set towns, buildings and regiments on both sides, and where each player begins.",
    ),
    (
        "Tell the story",
        "Name areas and set triggers: what happens when a town falls, reinforcements arrive or the time runs out.",
    ),
];

/// The names of the maps the player has made, from the game's own folder.
pub(super) fn own_maps() -> Vec<String> {
    let files = library::profile().and_then(|dir| dir.join("data").join("Maps").read_dir().ok());
    let mut names: Vec<String> = files
        .into_iter()
        .flatten()
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("rmp")))
        .filter_map(|p| Some(p.file_stem()?.to_string_lossy().into_owned()))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

impl LauncherApp {
    pub(super) fn editor(&mut self, ui: &mut Ui, s: &Sheet) {
        let ctx = ui.ctx().clone();
        // The map stands in its frame at the right, as high as the page allows.
        let room = s.page.with_max_y(s.open.bottom() - if s.small { 20. } else { 34. });
        let side = room.height().min(s.page.width() * 0.44).min(520.);
        let map = Rect::from_min_size(
            pos2(s.page.right() - side, room.top()),
            Vec2::splat(side),
        );
        let t = self.risen(&ctx, 1.5);
        if let Some(tex) = self.backdrop.scenes.get(&ctx, Scene::Editor) {
            let p = ui.painter();
            let frame = map.expand(6.);
            p.add(
                egui::Shadow {
                    offset: [0, 10],
                    blur: 40,
                    spread: 0,
                    color: Color32::from_black_alpha((150. * t) as u8),
                }
                .as_shape(frame, 0),
            );
            p.rect_filled(frame, 0, Color32::from_rgb(0x0E, 0x0C, 0x09).gamma_multiply(t));
            cover(p, &tex, map, vec2(0.5, 0.5), 1., Color32::WHITE.gamma_multiply(t));
            let pen = egui::Stroke::new(1.0_f32, light(0.16 * t));
            p.rect_stroke(frame, 0, pen, egui::StrokeKind::Outside);
        }
        let words = s
            .page
            .with_max_x(map.left() - if s.small { 30. } else { 72. });
        place(ui, words, "words", |ui| {
            ui.set_opacity(self.risen(&ctx, 0.));
            headline(ui, "Make your own battles");
            ui.label(text("The editor is in the game’s main menu."));
            for (i, (name, about)) in PARTS.into_iter().enumerate() {
                ui.set_opacity(self.risen(&ctx, 1. + i as f32));
                ui.add_space(if s.small { 3. } else { 16. });
                ui.label(part(name));
                ui.label(text(about));
            }
            if !s.small && !self.own_maps.is_empty() {
                ui.add_space(18.);
                ui.label(part("Your maps"));
                let n = self.own_maps.len();
                let mut line = self.own_maps.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
                if n > 4 {
                    line += &format!(" and {} more", n - 4);
                }
                ui.label(text(line));
            }
        });
    }
}
