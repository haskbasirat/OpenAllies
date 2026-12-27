//! The editor's page in the modern interface style: the layers' names along the
//! top, the map at the left, the open layer's tools beside it, and what one does
//! with the whole map along the foot.
//!
//! Everything is laid out in design pixels (see `sheet.rs`) and works on the same
//! `Canvas` and `Action`s as the legacy page. The map itself and the small things
//! on it go into the legacy draw list; the rest is written down in a `Sheet`.
use super::{
    Action, ActorFilter, ActorMode, Canvas, Editor, EditorTab, TERRAIN_ROWS, TerrainMode, WATER_VAR_ROWS, WaterMode,
    art::{EditorArt, Rgba},
    rect,
    sheet::{Brush, Face, Faces, Grab, Ink, Pen, Piece, Sheet, grown},
    stem,
    surface::ViewMode,
    triggers_ui::{Choice, Dropdown, Item, PickKind, SECTIONS, TextEdit, TextTarget, TriggerArt, area_outline, arg_index, dotted, fmt_num, section_index},
};
use crate::ui::front::PointerInput;
use aa_editor::{
    actors::{PlacedRecord, PlacementKind},
    triggers::{AreaShape, ConditionMode, ElementSection, TriggerElement, TriggerParameter, TypedParamValue},
};
use aa_ui::{draw::DrawList, layout::Rect, ui::Ui};
use bevy::prelude::{KeyCode, Vec2};
use std::sync::Arc;

/// The map's place, and its smaller one beside the triggers.
const MAP: Rect = Rect { l: 96.0, t: 110.0, r: 932.0, b: 948.0 };
const MAP_SMALL: Rect = Rect { l: 96.0, t: 110.0, r: 656.0, b: 670.0 };
/// The column of the tools: its left and right edge, and where its settings end.
const COL: f32 = 1010.0;
const COL_END: f32 = 1824.0;
const RULE_END: f32 = 1440.0;
/// The trigger layer's two columns.
const LIST_L: f32 = 710.0;
const LIST_R: f32 = 1026.0;
const PART_L: f32 = 1072.0;
/// Where the trigger layer's lists open: the kind of an element, and a value.
const KIND: Rect = Rect { l: PART_L, t: 752.0, r: COL_END, b: 798.0 };
const VALUE_TOP: f32 = 854.0;

const TRIGGER_ROWS: usize = 19;
const PART_ROWS: usize = 9;
const ACTOR_LINES: usize = 7;
const PROP_LINES: usize = 8;
const AREA_LINES: usize = 7;
const LIST_LINES: usize = 12;

const LAYERS: [(EditorTab, &str, &str); 5] = [
    (EditorTab::Terrain, "Terrain", "The ground and its height."),
    (EditorTab::Water, "Water", "Rivers, lakes and the sea."),
    (EditorTab::Actors, "Actors", "Start locations, structures and props."),
    (EditorTab::Triggers, "Triggers", "What happens during the battle."),
    (EditorTab::Areas, "Areas", "Places on the map that triggers can name."),
];
const VIEWS: [(ViewMode, &str, &str); 3] = [
    (ViewMode::Shaded, "Shaded", "The ground with its hills in light and shade."),
    (ViewMode::Elevation, "Height", "How high the ground is."),
    (ViewMode::Water, "Water", "How deep the water is."),
];
const TOOLS: [(TerrainMode, &str, &str); 5] = [
    (TerrainMode::Paint, "Paint", "Lay the chosen ground. Key 1."),
    (TerrainMode::Raise, "Raise", "Raise the ground under the brush. Key 2."),
    (TerrainMode::Lower, "Lower", "Lower the ground under the brush. Key 3."),
    (TerrainMode::Plateau, "Plateau", "Bring the ground to one height. Key 4."),
    (TerrainMode::Smooth, "Smooth", "Soften the slopes under the brush. Key 5."),
];
const WATER_TOOLS: [(WaterMode, &str, &str); 7] = [
    (WaterMode::Level, "Level", "Raise or lower the surface of a body of water."),
    (WaterMode::Deepen, "Deepen", "Make the water deeper under the brush."),
    (WaterMode::Shallow, "Shallow", "Make the water shallower under the brush."),
    (WaterMode::Smooth, "Smooth", "Soften the bed under the brush."),
    (WaterMode::FlattenDepth, "Flatten", "Bring the bed to one depth."),
    (WaterMode::Paint, "Paint", "Lay new water."),
    (WaterMode::Drain, "Drain", "Turn water into dry land."),
];
/// The colours of the numbered start locations.
const SIDES: [[u8; 3]; 8] = [
    [0x2C, 0x60, 0xDC],
    [0x2E, 0x91, 0x50],
    [0xC2, 0x2B, 0x22],
    [0xD3, 0xA2, 0x1E],
    [0x7A, 0x4A, 0xB5],
    [0xD0, 0x6A, 0x24],
    [0x2A, 0x93, 0x98],
    [0x8C, 0x83, 0x74],
];

/// What the modern page keeps besides the editor's own state.
#[derive(Default)]
pub(super) struct Modern {
    pub on: bool,
    faces: Option<Arc<Faces>>,
    sheet: Sheet,
    grab: Option<Grab>,
    view_open: bool,
    /// The map just saved, until its message is read.
    saved: Option<String>,
    /// The foot shows the editor's last message rather than what the tool does.
    note: bool,
}

/// What a row of an open list chooses.
#[derive(Clone)]
enum Does {
    View(ViewMode),
    Value(Choice),
}

struct Open {
    at: Rect,
    row: f32,
    lines: Vec<(String, bool, Does, String)>,
}

/// The foot's message.
struct Told<'a> {
    status: &'a mut String,
    note: &'a mut bool,
}

impl Told<'_> {
    fn say(&mut self, words: &str) {
        if !words.is_empty() {
            *self.status = plain(words);
            *self.note = true;
        }
    }
}

/// A message of the editor's in the words of this page.
fn plain(words: &str) -> String {
    words.replace(" (Ctrl+Z to undo).", ". Ctrl+Z takes it back.")
}

/// A length with a true minus sign.
fn metres(v: f32, places: usize) -> String {
    let t = format!("{v:.places$}");
    let zero = t.chars().all(|c| matches!(c, '-' | '0' | '.'));
    if zero { format!("{:.places$} m", 0.0) } else { format!("{} m", t.replace('-', "\u{2212}")) }
}

fn thousands(n: usize) -> String {
    let t = n.to_string();
    let mut out = String::new();
    for (i, c) in t.chars().enumerate() {
        if i > 0 && (t.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `(2v2)Berlin` is shown as `Berlin`: the sides are counted in the foot.
fn title_of(name: &str) -> String {
    let name = name.trim();
    let short = name.strip_prefix('(').and_then(|r| r.split_once(')')).map(|(_, r)| r.trim()).filter(|r| !r.is_empty());
    short.unwrap_or(name).replace('_', " ")
}

/// A name of the game's data as words.
fn spoken(id: &str) -> String {
    let words = id.replace(['_', '-'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let mut c = words.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// "Actor Enters Area" as a sentence. Words in capitals stay as they are.
fn sentence(title: &str) -> String {
    let mut out = String::new();
    for (i, word) in title.split_whitespace().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let capitals = word.chars().filter(|c| c.is_alphabetic()).count() > 1 && !word.chars().any(char::is_lowercase);
        if i == 0 || capitals { out.push_str(word) } else { out.push_str(&word.to_lowercase()) }
    }
    out
}

fn degrees(yaw: f32) -> String {
    let d = yaw.to_degrees().rem_euclid(360.0).round();
    format!("{:.0}\u{b0}", if d >= 360.0 { 0.0 } else { d })
}

/// One dark ground from the top of the window to its foot.
fn ground(list: &mut DrawList, w: f32, h: f32) {
    const STEPS: usize = 40;
    let (top, low) = ([30.0, 26.0, 21.0], [20.0, 17.0, 13.0]);
    for i in 0..STEPS {
        let t = (i as f32 + 0.5) / STEPS as f32;
        let c: [f32; 3] = std::array::from_fn(|k| (top[k] + (low[k] - top[k]) * t) / 255.0);
        let y = |i: usize| (h * i as f32 / STEPS as f32).round();
        rect(list, Rect::new(0.0, y(i), w, y(i + 1)), [c[0], c[1], c[2], 1.0]);
    }
}

/// The map's frame: a fine light line, a dark edge and a fainter line outside.
fn frame(list: &mut DrawList, map: Rect, s: f32) {
    let line = s.round().max(1.0);
    let edge = (6.0 * s).round().max(2.0);
    rect(list, grown(map, edge + 2.0 * line, edge + 2.0 * line), [0.216, 0.196, 0.161, 1.0]);
    rect(list, grown(map, edge + line, edge + line), [0.071, 0.059, 0.047, 1.0]);
    rect(list, grown(map, line, line), [0.349, 0.318, 0.275, 1.0]);
}

const LIGHT: Rgba = [1.0, 0.914, 0.749, 1.0];
const RIM: Rgba = [0.12, 0.09, 0.05, 1.0];

/// A square on the map with a dark rim, no farther than the map's edge.
fn dot(list: &mut DrawList, map: Rect, x: f32, y: f32, half: f32, rim: f32, colour: Rgba) {
    for (h, c) in [(half + rim, RIM), (half, colour)] {
        let r = Rect::new((x - h).max(map.l), (y - h).max(map.t), (x + h).min(map.r), (y + h).min(map.b));
        if r.r > r.l && r.b > r.t {
            rect(list, r, c);
        }
    }
}

fn track(list: &mut DrawList, map: Rect, points: &[(f32, f32)], colour: Rgba, thick: f32) {
    for (extra, c) in [(2.0, RIM), (0.0, colour)] {
        for w in points.windows(2) {
            dotted(list, map, w[0], w[1], c, thick + extra);
        }
    }
}

impl Canvas {
    fn start_number(&self, record: usize) -> Option<usize> {
        self.doc.start_locations().iter().position(|(i, _)| *i == record).map(|n| n + 1)
    }

    /// What a placed thing is called.
    fn name_of(&self, record: usize, r: &PlacedRecord) -> String {
        if r.kind() == PlacementKind::StartLocation {
            return self.start_number(record).map_or_else(|| "Start".to_owned(), |n| format!("Start {n}"));
        }
        self.name_of_id(&r.thing_id)
    }

    fn name_of_id(&self, id: &str) -> String {
        match self.names.get(&id.to_ascii_lowercase()) {
            Some(name) => crate::ui::modern::theme::strip_legacy_markup(name).trim().to_owned(),
            None => spoken(id),
        }
    }

    /// What stands on the map, and the brush under the pointer.
    fn marks(&self, list: &mut DrawList, map: Rect, s: f32, out: &mut Vec<Piece>) -> Option<Brush> {
        let view = self.view();
        let (ox, oy) = (self.origin.0 as f32, self.origin.1 as f32);
        let cell = self.doc.tile_size();
        let (cw, ch) = (map.width() / view.0 as f32, map.height() / view.1 as f32);
        let to_screen = |x: f32, y: f32| (map.l + (x / cell - ox) * cw, map.b - (y / cell - oy) * ch);
        let line = s.max(1.0);

        if matches!(self.tab, EditorTab::Triggers | EditorTab::Areas) {
            self.mark_places(list, map, s, &to_screen);
        }
        let actors = self.tab == EditorTab::Actors;
        let facing = |list: &mut DrawList, r: &PlacedRecord, x: f32, y: f32, far: f32| {
            let yaw = r.yaw();
            dot(list, map, x + yaw.cos() * far * s, y - yaw.sin() * far * s, 3.0 * s, line, LIGHT);
        };
        let half = if self.tab == EditorTab::Triggers { 13.0 } else { 17.0 };
        let mut number = 0;
        for (i, r) in self.doc.active_placements() {
            let p = r.position();
            let (x, y) = to_screen(p[0], p[1]);
            let chosen = actors && self.selected_actor == Some(i);
            let seen = map.contains(x, y);
            match r.kind() {
                _ if r.thing_id.eq_ignore_ascii_case("placeholder_corpsunpacked") => {}
                PlacementKind::StartLocation => {
                    number += 1;
                    if !seen {
                        continue;
                    }
                    if chosen {
                        facing(list, r, x, y, 27.0);
                    }
                    let (l, t) = ((x - map.l) / s, (y - map.t) / s);
                    let at = Rect::new(l - half, t - half, l + half, t + half);
                    out.push(Piece::Start { at, number, colour: SIDES[(number - 1) % SIDES.len()], on: chosen });
                }
                kind if actors && seen => {
                    let prop = matches!(kind, PlacementKind::StaticObject | PlacementKind::DynamicDoodad);
                    if prop && self.actor_filter != ActorFilter::Props && !chosen {
                        continue;
                    }
                    let (size, colour) = match (chosen, prop) {
                        (true, _) => (5.0, LIGHT),
                        (_, true) => (2.5, [0.72, 0.83, 0.56, 1.0]),
                        _ => (3.5, [0.89, 0.73, 0.47, 1.0]),
                    };
                    dot(list, map, x, y, size * s, line, colour);
                    if chosen {
                        let h = 11.0 * s;
                        track(list, map, &[(x - h, y - h), (x + h, y - h), (x + h, y + h), (x - h, y + h), (x - h, y - h)], LIGHT, 1.6 * s);
                        facing(list, r, x, y, 18.0);
                    }
                }
                _ => {}
            }
        }

        let (x, y) = self.hover_tile?;
        let mid = Vec2::new((x as f32 + 0.5 - ox) * cw / s, (map.height() - (y as f32 + 0.5 - oy) * ch) / s);
        let ring = |half: Vec2, round: bool, ink: Ink| Brush { at: Rect::new(mid.x - half.x, mid.y - half.y, mid.x + half.x, mid.y + half.y), round, ink };
        let good = Ink::Rgb(0xFF, 0xF1, 0xCE);
        match self.tab {
            EditorTab::Terrain | EditorTab::Water => {
                let id = self.doc.cells()[y * self.doc.dimensions().0 + x];
                let info = self.doc.variation_info(id);
                let works = match (self.tab, self.terrain_mode, self.water_mode) {
                    (EditorTab::Terrain, TerrainMode::Paint, _) => self.doc.editable(id),
                    (EditorTab::Terrain, ..) => !(self.protect_water && info.is_water()),
                    (_, _, WaterMode::Level) => return None,
                    (_, _, WaterMode::Paint) => !info.is_mountain(),
                    _ => info.is_water(),
                };
                let reach = self.radius as f32 + 0.5;
                let half = Vec2::new(reach * cw / s, reach * ch / s).max(Vec2::splat(5.0));
                Some(ring(half, !self.square, if works { good } else { Ink::Warn }))
            }
            EditorTab::Actors if self.actor_mode == ActorMode::PlaceProp => Some(ring(Vec2::splat(9.0), true, good)),
            EditorTab::Triggers if self.trig.pick.is_some() => Some(ring(Vec2::splat(11.0), true, good)),
            _ => None,
        }
    }

    /// The areas, and in the triggers' layer the cameras and whatever the chosen
    /// part names.
    fn mark_places(&self, list: &mut DrawList, map: Rect, s: f32, to_screen: &dyn Fn(f32, f32) -> (f32, f32)) {
        let named = if self.tab == EditorTab::Triggers { self.current_param_value() } else { None };
        let line = s.max(1.0);
        for a in self.doc.areas() {
            let chosen = match &named {
                Some(TypedParamValue::Area(id)) => *id == a.serialized_id,
                _ => self.tab == EditorTab::Areas && self.selected_area == Some(a.placement_index),
            };
            let colour = if chosen { LIGHT } else { [0.80, 0.86, 0.90, 1.0] };
            track(list, map, &area_outline(&a, to_screen), colour, if chosen { 3.0 } else { 1.8 } * line);
            let (x, y) = to_screen(a.position[0], a.position[1]);
            if map.contains(x, y) {
                if chosen && matches!(a.shape, AreaShape::Box { .. }) {
                    let end = to_screen(a.position[0] + a.yaw.cos() * 8.0, a.position[1] + a.yaw.sin() * 8.0);
                    track(list, map, &[(x, y), end], LIGHT, 2.0 * line);
                }
                dot(list, map, x, y, if chosen { 4.5 } else { 3.0 } * s, line, colour);
            }
        }
        if self.tab != EditorTab::Triggers {
            return;
        }
        for cam in self.doc.cameras() {
            let (x, y) = to_screen(cam.position[0], cam.position[1]);
            if map.contains(x, y) {
                let chosen = matches!(&named, Some(TypedParamValue::Camera(id)) if *id == cam.serialized_id);
                dot(list, map, x, y, if chosen { 5.5 } else { 3.5 } * s, line, if chosen { LIGHT } else { [0.66, 0.76, 0.82, 1.0] });
            }
        }
        let at = match &named {
            Some(TypedParamValue::Location([x, y, _])) => Some((*x, *y)),
            Some(TypedParamValue::ActorId(id)) => self.doc.active_placements().find(|(_, r)| r.serialized_id == *id).map(|(_, r)| (r.position()[0], r.position()[1])),
            _ => None,
        };
        if let Some((x, y)) = at.map(|(x, y)| to_screen(x, y))
            && map.contains(x, y)
        {
            let h = 8.0 * s;
            track(list, map, &[(x - h, y), (x + h, y)], LIGHT, 2.0 * line);
            track(list, map, &[(x, y - h), (x, y + h)], LIGHT, 2.0 * line);
        }
    }

    /// The ground under the pointer, or the whole map and what the tool does.
    fn about(&self, art: &EditorArt) -> String {
        let (w, h) = self.doc.dimensions();
        if let Some((x, y)) = self.hover_tile {
            let mut out = match self.doc.tile_water_info(x, y) {
                Some((surface, depth)) => format!("Water at {x}, {y}, its surface at {}, {} deep.", metres(surface, 1), metres(depth, 1)),
                None => {
                    let id = &self.doc.palette()[self.doc.cells()[y * w + x] as usize];
                    let name = art.variations.get(&id.to_ascii_lowercase()).map_or(id.as_str(), |v| v.name.as_str());
                    format!("{name} at {x}, {y}, height {}.", metres(self.doc.tile_ground_height(x, y), 1))
                }
            };
            if self.zoom > 1 {
                out += &format!(" Zoom {}, W, A, S and D move the map.", self.zoom);
            }
            match self.doc.changes() {
                0 => {}
                1 => out += " 1 change so far.",
                n => out += &format!(" {} changes so far.", thousands(n)),
            }
            return out;
        }
        let starts = self.doc.start_locations().len();
        let what = match self.tab {
            EditorTab::Terrain => match self.terrain_mode {
                TerrainMode::Paint => "Drag to paint, right-click to sample, scroll to zoom.",
                TerrainMode::Raise => "Drag to raise the ground, scroll to zoom.",
                TerrainMode::Lower => "Drag to lower the ground, scroll to zoom.",
                TerrainMode::Plateau => "Drag to level the ground, right-click to take a height.",
                TerrainMode::Smooth => "Drag to soften the slopes, scroll to zoom.",
            },
            EditorTab::Water => match self.water_mode {
                WaterMode::Level => "Click water to choose it, scroll to zoom.",
                WaterMode::Deepen => "Drag over water to make it deeper.",
                WaterMode::Shallow => "Drag over water to make it shallower.",
                WaterMode::Smooth => "Drag over water to soften its bed.",
                WaterMode::FlattenDepth => "Drag over water to bring it to one depth.",
                WaterMode::Paint => "Drag to lay water, scroll to zoom.",
                WaterMode::Drain => "Drag over water to turn it into dry land.",
            },
            EditorTab::Actors if self.actor_mode == ActorMode::PlaceProp => "Click the map to place one.",
            EditorTab::Actors => "Click one to choose it, drag it to move it.",
            EditorTab::Triggers => "Choose a trigger, then its events, conditions and effects.",
            EditorTab::Areas => "Click an area to choose it, drag it to move it.",
        };
        format!("{w} by {h}, {starts} start{}. {what}", if starts == 1 { "" } else { "s" })
    }
}

impl Editor {
    /// Take the modern look or the legacy one.
    pub fn set_modern(&mut self, on: bool) {
        if self.modern.on != on {
            self.modern = Modern { on, faces: self.modern.faces.take(), ..Modern::default() };
            self.confirm = None;
            self.painted_at = None;
        }
    }

    /// The page as it was last laid out; none in the legacy look.
    pub fn sheet(&self) -> Option<&Sheet> {
        self.modern.on.then_some(&self.modern.sheet)
    }

    /// A key in the modern look: a question or an open list takes it first.
    fn modern_key(&mut self, ui: &Ui, key: KeyCode, text: Option<&str>, ctrl: bool) -> bool {
        let enter = matches!(key, KeyCode::Enter | KeyCode::NumpadEnter);
        if self.modern.saved.is_some() {
            if enter || key == KeyCode::Escape {
                self.modern.saved = None;
            }
            return true;
        }
        if let Some(asked) = self.confirm {
            return match key {
                KeyCode::Escape => {
                    self.confirm = None;
                    true
                }
                _ if enter => self.modern_act(ui, asked),
                _ => true,
            };
        }
        if self.modern.view_open {
            self.modern.view_open = false;
            if key == KeyCode::Escape {
                return true;
            }
        }
        let before = std::mem::take(&mut self.status);
        let action = self.key(key, text, ctrl);
        if self.status.is_empty() {
            self.status = before;
        } else {
            self.status = plain(&self.status);
            self.modern.note = true;
        }
        match action {
            Some(a) => self.modern_act(ui, a),
            None => true,
        }
    }

    /// An action of the editor's, its message in this page's words. False ends
    /// the editor.
    fn modern_act(&mut self, ui: &Ui, action: Action) -> bool {
        if action == Action::Save {
            self.editing = false;
            let name = self.title.clone();
            match self.save(ui) {
                Ok(()) => {
                    self.modern.saved = Some(name);
                    self.modern.note = false;
                }
                Err(e) => {
                    let same = self.canvas.as_ref().is_some_and(|c| !c.dirty());
                    self.status = if same && !name.is_empty() && !self.exists(&name) { "Change something before you save a new map.".into() } else { e };
                    self.modern.note = true;
                }
            }
            return true;
        }
        let before = self.canvas.as_ref().map(|c| (c.doc.changes(), c.undo.len()));
        if !self.action(ui, action) {
            return false;
        }
        if self.confirm.is_some() {
            self.modern.note = false;
            return true;
        }
        let changed = self.canvas.as_ref().map(|c| (c.doc.changes(), c.undo.len())) != before;
        let level = self.canvas.as_ref().and_then(|c| {
            let id = c.selected_water_area?;
            c.doc.water_areas().into_iter().find(|a| a.area_id == id).map(|a| a.surface_level)
        });
        let words = match action {
            Action::Map(_) if self.canvas.is_none() => Some(std::mem::take(&mut self.status)),
            Action::Rename => Some("Letters, numbers, dashes and underscores make a name.".into()),
            Action::WaterLevelNudge(_) => Some(match level {
                None => "Choose a body of water first.".into(),
                Some(l) if changed => format!("The water now stands at {}.", metres(l, 2)),
                Some(_) => "This water can go no further.".into(),
            }),
            Action::AddNoise => Some("Natural bumps added to the dry land. Ctrl+Z takes them back.".into()),
            Action::DeleteActor if changed => Some("Deleted. Ctrl+Z brings it back.".into()),
            Action::DeleteActor if self.canvas.as_ref().is_some_and(|c| c.selected_actor.is_some()) => Some("The map needs this one, so it cannot be deleted.".into()),
            _ => None,
        };
        self.modern.note = words.is_some();
        if let Some(words) = words {
            self.status = words;
        }
        true
    }

    /// The open list, where it lies and what it offers.
    fn open_list(&self) -> Option<Open> {
        let c = self.canvas.as_ref()?;
        if self.modern.view_open {
            let row = 46.0;
            let lines = VIEWS.iter().map(|&(v, words, tip)| (words.to_owned(), c.view_mode == v, Does::View(v), tip.to_owned())).collect();
            return Some(Open { at: Rect::new(1642.0, 70.0, 1842.0, 70.0 + 16.0 + 3.0 * row), row, lines });
        }
        if c.tab != EditorTab::Triggers {
            return None;
        }
        let ta = &self.trig_art;
        let open = c.trig.open?;
        let (ti, (sec, ei)) = c.trig.selected.zip(c.trig.element)?;
        let e = c.doc.triggers().trigger_at(ti)?.elements(sec).get(ei)?;
        let (under, items): (Rect, Vec<Item>) = match open {
            Dropdown::ElementType => {
                let kinds = &ta.sorted[e.kind()? as usize];
                let item = |&op: &u32| Item { label: sentence(&ta.element(op).map(|t| t.name.clone()).unwrap_or_default()), choice: Choice::Opcode(op), selected: op == e.opcode };
                (KIND, kinds.iter().map(item).collect())
            }
            Dropdown::Specific => (value_places(ta, c, e).0, c.param_choices(ta, e, c.trig.param)),
            Dropdown::Param => return None,
        };
        if items.is_empty() {
            return None;
        }
        let row = 40.0;
        let shown = items.len().min(LIST_LINES) as f32;
        let at = Rect::new(under.l - 18.0, under.t - 8.0 - 16.0 - shown * row, under.r.max(under.l + 420.0), under.t - 8.0);
        let help = |c: &Choice| match c {
            Choice::Opcode(op) => ta.element(*op).map(|t| t.help.clone()).unwrap_or_default(),
            _ => String::new(),
        };
        let lines = items.into_iter().map(|i| (i.label, i.selected, Does::Value(i.choice.clone()), help(&i.choice))).collect();
        Some(Open { at, row, lines })
    }

    fn shut_lists(&mut self) {
        self.modern.view_open = false;
        if let Some(c) = &mut self.canvas {
            c.trig.open = None;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn modern_frame(&mut self, ui: &mut Ui, list: &mut DrawList, size: (i32, i32), input: &PointerInput, held: bool, keys: &[(KeyCode, Option<String>)], ctrl: bool) -> bool {
        let still = keys.is_empty() && !held && !input.left_pressed && !input.left_released && !input.right_pressed && input.wheel == 0.0;
        if still && self.painted_at == Some((size, input.pos)) {
            return true;
        }
        self.painted_at = None;
        for (key, text) in keys {
            if !self.modern_key(ui, *key, text.as_deref(), ctrl) {
                return false;
            }
        }
        let faces = self.modern.faces.get_or_insert_with(|| Arc::new(Faces::load())).clone();
        let (w, h) = (size.0 as f32, size.1 as f32);
        let s = (w / 1920.0).min(h / 1080.0);
        let left = (w - 1920.0 * s) * 0.5;
        let tall = h / s;
        let mouse = input.pos.map(|p| Vec2::new((p.x - left) / s, p.y / s));
        let asking = self.confirm.is_some() || self.modern.saved.is_some();
        let mut pressed = input.left_pressed;
        if pressed && !asking {
            self.modern.note = false;
            self.editing = false;
            // A click anywhere ends the typing, as Enter does.
            if let Some(c) = self.canvas.as_mut()
                && let Some(edit) = c.text_edit.take()
                && let Err(e) = c.commit_text(edit)
            {
                self.status = e;
                self.modern.note = true;
            }
        }
        // A click beside an open list only shuts it.
        let mut open = if asking { None } else { self.open_list() };
        if open.is_none() {
            self.shut_lists();
        } else if pressed && !open.as_ref().zip(mouse).is_some_and(|(o, p)| o.at.contains(p.x, p.y)) {
            self.shut_lists();
            open = None;
            pressed = false;
        }

        let mut pen = Pen {
            faces: &faces,
            out: Vec::with_capacity(256),
            mouse: if asking { None } else { mouse },
            pressed: pressed && !asking,
            wheel: input.wheel,
            over: open.as_ref().map(|o| o.at),
            grab: self.modern.grab.take(),
            tip: None,
        };
        let mut act: Option<Action> = None;
        list.commands.clear();
        list.screen = [size.0, size.1];
        list.skin = None;
        ground(list, w, h);
        self.top_bar(&mut pen, &mut act);

        let (mut marks, mut brush, mut map) = (Vec::new(), None, Rect::default());
        if let Some(c) = self.canvas.as_mut() {
            let d = if c.tab == EditorTab::Triggers { MAP_SMALL } else { MAP };
            let bounds = Rect::new(left + d.l * s, d.t * s, left + d.r * s, d.b * s);
            let area = c.area_in(bounds);
            frame(list, area, s);
            let covered = asking || pen.grab.is_some() || pen.over.zip(mouse).is_some_and(|(o, p)| o.contains(p.x, p.y));
            let hand = if covered { PointerInput::default() } else { PointerInput { left_pressed: pressed, ..input.clone() } };
            let mut heard = String::new();
            c.canvas(list, bounds, &hand, held, &mut heard, false);
            let mut told = Told { status: &mut self.status, note: &mut self.modern.note };
            if heard.starts_with("Sampled") {
                told.say(&format!("Height {} taken from the map.", metres(c.target_height, 1)));
            } else if heard.starts_with("Placed") {
                told.say("Placed. Click again for another. Ctrl+Z takes it back.");
            } else if !heard.starts_with("Selected") {
                told.say(&heard);
            }
            map = Rect::new((area.l - left) / s, area.t / s, (area.r - left) / s, area.b / s);
            brush = c.marks(list, area, s, &mut marks);
            match c.tab {
                EditorTab::Terrain => terrain(&mut pen, c, &self.art, &mut act),
                EditorTab::Water => water(&mut pen, c, &self.art, &mut act),
                EditorTab::Actors => actors(&mut pen, c, &mut act),
                EditorTab::Triggers => triggers(&mut pen, c, &self.trig_art, &mut told),
                EditorTab::Areas => areas(&mut pen, c, &mut told),
            }
            if matches!(c.tab, EditorTab::Terrain | EditorTab::Water) && !(c.tab == EditorTab::Water && c.water_mode == WaterMode::Level) {
                brush_rules(&mut pen, c);
            }
            // The new map's name.
            let (l, mid) = if c.tab == EditorTab::Triggers { (96.0, 716.0) } else { (COL, 681.0) };
            pen.heading(l, mid, "Save as");
            let typed = self.editing.then_some((self.title.as_str(), self.replace));
            if pen.field(Rect::new(l, mid + 27.0, l + 430.0, mid + 73.0), &self.title, "", typed, 1, "The name of the new map. The one you opened stays as it is.") {
                act = Some(Action::Rename);
            }
        } else {
            pen.prose(96.0, 137.0, &plain(&self.status), 22.0, 32.0, 1000.0, 4, Ink::Prose);
        }

        // The foot: the last steps, a line about the map, and leaving.
        let mid = tall - 53.0;
        let (undo, redo) = self.canvas.as_ref().map_or((false, false), |c| (!c.undo.is_empty(), !c.redo.is_empty()));
        if pen.act(96.0, mid, "Undo", 25.0, undo, "Takes back the last step. Ctrl+Z.").0 {
            act = Some(Action::Undo);
        }
        if pen.act(200.0, mid, "Redo", 25.0, redo, "Does it again. Ctrl+Y.").0 {
            act = Some(Action::Redo);
        }
        let exit = COL_END - 220.0 - 28.0 - faces.wide(Face::Show, 25.0, "Exit editor");
        if pen.act(exit, mid, "Exit editor", 25.0, true, "").0 {
            act = Some(Action::Exit);
        }
        if pen.strap(Rect::new(COL_END - 220.0, tall - 86.0, COL_END, tall - 22.0), "Save", 30.0, self.canvas.is_some()) {
            act = Some(Action::Save);
        }

        if let Some(open) = open {
            self.draw_list(&mut pen, &open);
        }
        let line = match (&pen.tip, &self.canvas) {
            (Some(tip), _) => tip.clone(),
            (None, Some(c)) if !self.modern.note => c.about(&self.art),
            (None, Some(_)) => self.status.clone(),
            (None, None) => String::new(),
        };
        let line = faces.fit(Face::Text, 19.0, &line, exit - 24.0 - 305.0);

        if asking {
            pen.mouse = mouse;
            pen.pressed = pressed;
            pen.over = None;
            self.question(&mut pen, tall, &mut act);
        }
        self.modern.grab = pen.grab.filter(|_| held || input.left_pressed);
        self.modern.sheet.show(pen.out, marks, map, brush, line);
        if let Some(a) = act {
            return self.modern_act(ui, a);
        }
        if still {
            self.painted_at = Some((size, input.pos));
        }
        true
    }

    /// The layers at the left; the map to work on and its view at the right.
    fn top_bar(&mut self, pen: &mut Pen, act: &mut Option<Action>) {
        const MID: f32 = 42.0;
        let has = self.canvas.is_some();
        let tab = self.canvas.as_ref().map(|c| c.tab);
        let mut x = pen.words(96.0, MID, "Editor", Face::Show, 34.0, Ink::Linen) + 58.0;
        for (layer, words, tip) in LAYERS {
            let (hit, end) = pen.choice(x, MID, words, Face::Show, 25.0, (18.0, 25.0), tab == Some(layer), has, tip);
            if hit {
                *act = Some(Action::Tab(layer));
                self.shut_lists();
            }
            x = end + 40.0;
        }

        let view = self.canvas.as_ref().map_or(ViewMode::Shaded, |c| c.view_mode);
        let words = VIEWS.iter().find(|v| v.0 == view).map_or("", |v| v.1);
        let value_l = 1802.0 - pen.faces.wide(Face::Bold, 20.0, words);
        let label_l = value_l - 12.0 - pen.faces.wide(Face::Text, 20.0, "View");
        let reach = Rect::new(label_l - 8.0, MID - 24.0, COL_END + 8.0, MID + 24.0);
        let hot = pen.hot(reach) && has;
        if hot {
            pen.tip = Some("What the map shows. V changes it.".into());
        }
        pen.words(label_l, MID, "View", Face::Text, 20.0, Ink::Dim);
        pen.words(value_l, MID, words, Face::Bold, 20.0, if hot { Ink::Bright } else { Ink::Linen });
        pen.out.push(Piece::Icon { at: Rect::new(1812.0, MID - 6.0, 1824.0, MID + 6.0), name: "f_down", turn: 0.0, ink: Ink::Web });
        if hot && pen.pressed {
            self.modern.view_open = true;
        }

        let n = self.maps.len();
        let next = label_l - 61.0;
        let name = self.maps.get(self.current).map_or_else(|| "No maps".to_owned(), |m| title_of(stem(m)));
        let name = pen.faces.fit(Face::Show, 26.0, &name, (next - 29.0 - x - 60.0).max(120.0));
        let name_l = pen.words_to(next - 29.0, MID - 1.0, &name, Face::Show, 26.0, Ink::Linen);
        if pen.sign(next, MID, "f_down", -90.0, 18.0, n > 1, "The next map. The right arrow key does the same.") {
            *act = Some(Action::Map((self.current + 1) % n.max(1)));
        }
        if pen.sign(name_l - 29.0, MID, "f_down", 90.0, 18.0, n > 1, "The map before. The left arrow key does the same.") {
            *act = Some(Action::Map((self.current + n.max(1) - 1) % n.max(1)));
        }
    }

    /// The open list over everything else, and what is chosen from it.
    fn draw_list(&mut self, pen: &mut Pen, open: &Open) {
        pen.over = None;
        pen.out.push(Piece::Card { at: open.at });
        let inner = Rect::new(open.at.l, open.at.t + 8.0, open.at.r, open.at.b - 8.0);
        let shown = ((inner.height() / open.row).round() as usize).max(1);
        let first = if self.modern.view_open {
            0
        } else if let Some(c) = &mut self.canvas {
            c.trig.drop_first = pen.scroll(9, inner, c.trig.drop_first, shown, open.lines.len());
            c.trig.drop_first
        } else {
            0
        };
        let bar = if open.lines.len() > shown { 20.0 } else { 0.0 };
        let mut chosen = None;
        for (i, (words, on, does, tip)) in open.lines.iter().skip(first).take(shown).enumerate() {
            let t = inner.t + i as f32 * open.row;
            let at = Rect::new(inner.l, t, inner.r - bar, t + open.row);
            let (hit, hot) = pen.row(at, *on);
            if hot && !tip.is_empty() {
                pen.tip = Some(tip.clone());
            }
            let face = if *on { Face::Bold } else { Face::Text };
            let short = pen.faces.fit(face, 20.0, words, at.width() - 36.0);
            pen.words(at.l + 18.0, (at.t + at.b) * 0.5, &short, face, 20.0, if *on || hot { Ink::Bright } else { Ink::Row });
            if hit {
                chosen = Some(does.clone());
            }
        }
        let Some(does) = chosen else { return };
        self.shut_lists();
        let Some(c) = &mut self.canvas else { return };
        let mut told = Told { status: &mut self.status, note: &mut self.modern.note };
        match does {
            Does::View(v) => c.view_mode = v,
            Does::Value(choice) => {
                let Some((ti, sec, ei, pi)) = c.current_param() else { return };
                let mut heard = String::new();
                match choice {
                    Choice::Opcode(op) => {
                        let r = c.doc.replace_trigger_element(ti, sec, ei, op);
                        if c.apply(r, "Changed (Ctrl+Z to undo).", &mut heard) {
                            c.trig.param = 0;
                        }
                    }
                    Choice::Param(p) => c.trig.param = p,
                    Choice::Typed(v) => {
                        let r = c.doc.set_trigger_parameter(ti, sec, ei, pi, &v);
                        c.apply(r, "", &mut heard);
                    }
                }
                told.say(&heard);
            }
        }
    }

    /// A question or a message over the darkened page.
    fn question(&mut self, pen: &mut Pen, tall: f32, act: &mut Option<Action>) {
        let (title, body, go, stay) = match (&self.modern.saved, self.confirm) {
            (Some(name), _) => ("Map saved", format!("{name} is ready. Choose it in Custom battle, under Scenario map."), "OK", None),
            (_, Some(Action::Exit)) => ("Leave the editor?", "Unsaved changes to this map will be lost.".to_owned(), "Leave", Some("Stay")),
            _ => ("Open another map?", "Unsaved changes to this map will be lost.".to_owned(), "Open", Some("Stay")),
        };
        let lines = pen.faces.lines(Face::Text, 22.0, &body, 520.0, 4);
        let high = 32.0 + 44.0 + 14.0 + lines.len() as f32 * 30.0 + 26.0 + 56.0 + 28.0;
        let at = Rect::new(660.0, (tall - high) * 0.5, 1260.0, (tall + high) * 0.5);
        pen.out.push(Piece::Veil);
        pen.out.push(Piece::Card { at });
        pen.words(at.l + 40.0, at.t + 54.0, title, Face::Show, 36.0, Ink::Bright);
        for (i, line) in lines.iter().enumerate() {
            pen.words(at.l + 40.0, at.t + 105.0 + i as f32 * 30.0, line, Face::Text, 22.0, Ink::Prose);
        }
        let strap = Rect::new(at.r - 40.0 - 160.0, at.b - 84.0, at.r - 40.0, at.b - 28.0);
        if pen.strap(strap, go, 26.0, true) {
            match self.modern.saved.take() {
                Some(_) => {}
                None => *act = self.confirm,
            }
        }
        if let Some(stay) = stay {
            let l = strap.l - 26.0 - pen.faces.wide(Face::Show, 26.0, stay);
            if pen.act(l, (strap.t + strap.b) * 0.5, stay, 26.0, true, "").0 {
                self.confirm = None;
            }
        }
    }
}

/// The words of a layer's tools, the lamp behind the chosen one. Returns the one
/// that was clicked.
fn tools<T: Copy + PartialEq>(pen: &mut Pen, mid: f32, px: f32, pad: f32, list: &[(T, &str, &str)], chosen: T, can: impl Fn(T) -> bool) -> Option<T> {
    let mut x = COL;
    let mut hit = None;
    for &(tool, words, tip) in list {
        let (clicked, end) = pen.choice(x, mid, words, Face::Show, px, (pad, px * 0.9), tool == chosen, can(tool), tip);
        if clicked {
            hit = Some(tool);
        }
        x = end + pad * 2.0 + 4.0;
    }
    hit
}

/// "Previous 1 of 7 Next" at the column's right end. True asks for the next page.
fn pager(pen: &mut Pen, mid: f32, at: usize, of: usize, before: bool, after: bool) -> Option<bool> {
    let f = pen.faces;
    let end = COL_END - 12.0;
    let next = end - f.wide(Face::Show, 22.0, "Next");
    let count = format!("{at} of {of}");
    let count_l = next - 18.0 - f.wide(Face::Text, 20.0, &count);
    let prev = count_l - 18.0 - f.wide(Face::Show, 22.0, "Previous");
    pen.words(count_l, mid, &count, Face::Text, 20.0, Ink::Dim);
    let mut turn = None;
    if pen.act(prev, mid, "Previous", 22.0, before, "").0 {
        turn = Some(false);
    }
    if pen.act(next, mid, "Next", 22.0, after, "").0 {
        turn = Some(true);
    }
    turn
}

/// Kinds of ground to choose from, three in a row. Returns the clicked one.
#[allow(clippy::too_many_arguments)]
fn samples(pen: &mut Pen, c: &Canvas, art: &EditorArt, ids: &[u16], chosen: Option<u16>, top: f32, high: f32) -> Option<u16> {
    let wide = (COL_END - COL - 48.0) / 3.0;
    let mut hit = None;
    for (i, &id) in ids.iter().enumerate() {
        let (l, t) = (COL + (i % 3) as f32 * (wide + 24.0), top + (i / 3) as f32 * (high + 58.0));
        let at = Rect::new(l, t, l + wide, t + high);
        let name = &c.doc.palette()[id as usize];
        let kind = art.variations.get(&name.to_ascii_lowercase());
        let title = kind.map_or(name.as_str(), |v| v.name.as_str());
        let on = chosen == Some(id);
        let hot = pen.hot(Rect::new(at.l, at.t, at.r, at.b + 40.0));
        let colour = c.colors[id as usize];
        pen.out.push(Piece::Ground {
            at,
            picture: kind.and_then(|v| v.texture.clone()),
            colour: [colour[0], colour[1], colour[2]].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8),
            on,
        });
        let face = if on { Face::Bold } else { Face::Text };
        let short = pen.faces.fit(face, 20.0, title, wide);
        pen.words(l, at.b + 23.0, &short, face, 20.0, if on || hot { Ink::Bright } else { Ink::Row });
        if hot && pen.pressed {
            hit = Some(id);
        }
    }
    hit
}

/// A setting's name at the left of the column.
fn rule(pen: &mut Pen, mid: f32, name: &str) {
    pen.words(COL, mid, name, Face::Text, 20.0, Ink::Dim);
}

/// A setting with a slider and its value. Returns the share it was drawn to.
fn slide(pen: &mut Pen, mid: f32, name: &str, id: Grab, share: f32, value: &str, tip: &str) -> Option<f32> {
    rule(pen, mid, name);
    let new = pen.slider(id, 1224.0, mid, 136.0, share, tip);
    pen.words_to(RULE_END, mid, value, Face::Bold, 20.0, Ink::Linen);
    new
}

/// A setting that is on or off. True when clicked.
fn flip(pen: &mut Pen, mid: f32, name: &str, on: bool, tip: &str) -> bool {
    rule(pen, mid, name);
    pen.switch(RULE_END, mid, on, true, tip)
}

fn strength(pen: &mut Pen, c: &mut Canvas, mid: f32) {
    let share = (c.strength - 0.2) / 0.8;
    if let Some(v) = slide(pen, mid, "Strength", Grab::Strength, share, &format!("{:.0}%", c.strength * 100.0), "How much each stroke changes.") {
        c.strength = ((0.2 + v * 0.8) * 10.0).round().clamp(2.0, 10.0) / 10.0;
    }
}

fn slope(pen: &mut Pen, c: &mut Canvas, mid: f32, name: &str, tip: &str) {
    let share = (c.slope_falloff - 4.0) / 28.0;
    if let Some(v) = slide(pen, mid, name, Grab::Slope, share, &format!("{:.0} m", c.slope_falloff), tip) {
        c.slope_falloff = 4.0 + (v * 7.0).round() * 4.0;
    }
}

fn depth(pen: &mut Pen, c: &mut Canvas, mid: f32, tip: &str) {
    let share = (c.target_water_depth - 0.5) / 7.5;
    if let Some(v) = slide(pen, mid, "Depth", Grab::Depth, share, &metres(c.target_water_depth, 1), tip) {
        c.target_water_depth = 0.5 + (v * 15.0).round() * 0.5;
    }
}

/// The brush's shape and size.
fn brush_rules(pen: &mut Pen, c: &mut Canvas) {
    pen.heading(COL, 520.0, "Brush");
    rule(pen, 564.0, "Shape");
    let mut r = RULE_END;
    for (square, words, icon) in [(true, "Square", "f_square"), (false, "Round", "f_round")] {
        let l = r - 24.0 - 29.0 - pen.faces.wide(Face::Text, 20.0, words);
        let at = Rect::new(l, 543.0, r, 585.0);
        let on = c.square == square;
        let hot = pen.hot(at);
        pen.lamp(at, on, hot);
        let ink = if on || hot { Ink::Linen } else { Ink::Dim };
        pen.out.push(Piece::Icon { at: Rect::new(l + 12.0, 554.0, l + 32.0, 574.0), name: icon, turn: 0.0, ink });
        pen.words(l + 41.0, 564.0, words, Face::Text, 20.0, ink);
        if hot && pen.pressed {
            c.square = square;
        }
        r = l - 6.0;
    }
    let side = c.radius * 2 + 1;
    if let Some(v) = slide(pen, 610.0, "Size", Grab::Size, c.radius as f32 / 15.0, &format!("{side} \u{d7} {side}"), "How many squares of the map the brush covers.") {
        c.radius = (v * 15.0).round() as usize;
    }
}

fn terrain(pen: &mut Pen, c: &mut Canvas, art: &EditorArt, act: &mut Option<Action>) {
    if let Some(mode) = tools(pen, 137.0, 25.0, 16.0, &TOOLS, c.terrain_mode, |_| true) {
        *act = Some(Action::TerrainMode(mode));
    }
    if c.terrain_mode == TerrainMode::Paint {
        let pages = c.brushes.len().div_ceil(TERRAIN_ROWS).max(1);
        if let Some(down) = pager(pen, 137.0, c.first / TERRAIN_ROWS + 1, pages, c.first > 0, c.first + TERRAIN_ROWS < c.brushes.len()) {
            *act = Some(Action::Page(down));
        }
        if pen.wheel != 0.0 && pen.hot(Rect::new(COL, 160.0, COL_END, 480.0)) {
            c.page(pen.wheel < 0.0);
        }
        let ids: Vec<u16> = c.brushes.iter().copied().skip(c.first).take(TERRAIN_ROWS).collect();
        if let Some(id) = samples(pen, c, art, &ids, Some(c.brush), 169.0, 104.0) {
            *act = Some(Action::Brush(id));
        }
        return;
    }
    let mut mid = 200.0;
    let mut next = || {
        mid += 46.0;
        mid - 46.0
    };
    strength(pen, c, next());
    slope(pen, c, next(), "Slope", "How far the ground around follows, so that no cliffs are made.");
    let (lo, hi) = c.doc.base_height().map_or((-10.0, 14.0), |b| (b.min_height, b.max_height));
    if c.terrain_mode == TerrainMode::Plateau {
        let share = (c.target_height - lo) / (hi - lo).max(0.1);
        if let Some(v) = slide(pen, next(), "Height", Grab::Height, share, &metres(c.target_height, 1), "The height to bring the ground to. A right-click on the map takes it from there.") {
            c.target_height = (((lo + v * (hi - lo)) * 2.0).round() * 0.5).clamp(lo, hi);
            c.plateau_locked = true;
        }
        if flip(pen, next(), "Keep this height", c.plateau_locked, "Off: each stroke takes the height of the place where it begins.") {
            c.plateau_locked = !c.plateau_locked;
        }
    }
    if flip(pen, next(), "Spare the water", c.protect_water, "On: the ground under water and on its shore stays as it is.") {
        c.protect_water = !c.protect_water;
    }
    let mid = next();
    if pen.act(COL, mid, "Add noise", 22.0, c.doc.base_height().is_some(), "Adds natural bumps to all dry land.").0 {
        *act = Some(Action::AddNoise);
    }
    if let Some((min, max)) = c.doc.base_height().map(|b| b.value_range()) {
        let words = format!("The ground lies between {} and {}. It can go from {} to {}.", metres(min, 1), metres(max, 1), metres(lo, 0), metres(hi, 0));
        pen.words(1224.0, mid, &words, Face::Text, 18.0, Ink::Dim);
    }
}

fn water(pen: &mut Pen, c: &mut Canvas, art: &EditorArt, act: &mut Option<Action>) {
    let kinds = !c.water_brushes.is_empty();
    if let Some(mode) = tools(pen, 137.0, 23.0, 14.0, &WATER_TOOLS, c.water_mode, |m| m != WaterMode::Paint || kinds) {
        *act = Some(Action::WaterMode(mode));
    }
    match c.water_mode {
        WaterMode::Paint => {
            pen.heading(COL, 200.0, "Kind of water");
            let pages = c.water_brushes.len().div_ceil(WATER_VAR_ROWS).max(1);
            if let Some(down) = pager(pen, 200.0, c.water_first / WATER_VAR_ROWS + 1, pages, c.water_first > 0, c.water_first + WATER_VAR_ROWS < c.water_brushes.len()) {
                *act = Some(Action::WaterBrushPage(down));
            }
            if pen.wheel != 0.0 && pen.hot(Rect::new(COL, 225.0, COL_END, 390.0)) {
                c.page_water_brushes(pen.wheel < 0.0);
            }
            let ids: Vec<u16> = c.water_brushes.iter().copied().skip(c.water_first).take(WATER_VAR_ROWS).collect();
            if let Some(id) = samples(pen, c, art, &ids, c.water_brush, 232.0, 104.0) {
                *act = Some(Action::WaterBrush(id));
            }
            depth(pen, c, 420.0, "How deep the new water is.");
        }
        WaterMode::Drain => {
            pen.heading(COL, 200.0, "Dry land in its place");
            let pages = c.brushes.len().div_ceil(TERRAIN_ROWS).max(1);
            if let Some(down) = pager(pen, 200.0, c.first / TERRAIN_ROWS + 1, pages, c.first > 0, c.first + TERRAIN_ROWS < c.brushes.len()) {
                *act = Some(Action::Page(down));
            }
            if pen.wheel != 0.0 && pen.hot(Rect::new(COL, 225.0, COL_END, 490.0)) {
                c.page(pen.wheel < 0.0);
            }
            let ids: Vec<u16> = c.brushes.iter().copied().skip(c.first).take(TERRAIN_ROWS).collect();
            if let Some(id) = samples(pen, c, art, &ids, Some(c.brush), 232.0, 72.0) {
                *act = Some(Action::Brush(id));
            }
        }
        mode => {
            let bodies = c.doc.water_areas();
            let at = c.selected_water_area.and_then(|id| bodies.iter().position(|a| a.area_id == id));
            pen.heading(COL, 200.0, "Body of water");
            let Some(at) = at else {
                pen.words(COL, 246.0, "This map has no water yet. Lay some with Paint.", Face::Text, 20.0, Ink::Dim);
                return;
            };
            if let Some(next) = pager(pen, 200.0, at + 1, bodies.len(), bodies.len() > 1, bodies.len() > 1) {
                *act = Some(Action::WaterAreaStep(next));
            }
            let body = bodies[at].clone();
            let row = |pen: &mut Pen, mid: f32, name: &str, value: &str| {
                rule(pen, mid, name);
                pen.words_to(RULE_END, mid, value, Face::Bold, 20.0, Ink::Linen);
            };
            row(pen, 246.0, "Surface", &metres(body.surface_level, 2));
            row(pen, 292.0, "Depth", &format!("{}, at most {}", metres(body.mean_depth, 1), metres(body.max_depth, 1)));
            row(pen, 338.0, "Size", &format!("{} squares", thousands(body.tile_count)));
            if mode == WaterMode::Level {
                rule(pen, 384.0, "Raise or lower it by");
                let mut x = 1224.0;
                for (words, by) in [("\u{2212}1 m", -1.0), ("\u{2212}0.25 m", -0.25), ("+0.25 m", 0.25), ("+1 m", 1.0)] {
                    let (hit, end) = pen.act(x, 384.0, words, 21.0, true, "");
                    if hit {
                        *act = Some(Action::WaterLevelNudge(by));
                    }
                    x = end + 34.0;
                }
                slope(pen, c, 430.0, "Banks", "How far the land around slopes down to the water.");
            } else {
                strength(pen, c, 384.0);
                if mode == WaterMode::FlattenDepth {
                    depth(pen, c, 430.0, "The depth to bring the bed to.");
                }
            }
        }
    }
}

fn actors(pen: &mut Pen, c: &mut Canvas, act: &mut Option<Action>) {
    const MODES: [(ActorMode, &str, &str); 2] = [
        (ActorMode::SelectMove, "Select and move", "Choose what stands on the map, move it, turn it."),
        (ActorMode::PlaceProp, "Place a prop", "Put down another of the props this map has."),
    ];
    let props = !c.prop_templates.is_empty();
    if let Some(mode) = tools(pen, 137.0, 25.0, 16.0, &MODES, c.actor_mode, |m| m != ActorMode::PlaceProp || props) {
        *act = Some(Action::ActorMode(mode));
    }
    let turn = |pen: &mut Pen, mid: f32, act: &mut Option<Action>| {
        let (left, end) = pen.act(COL, mid, "Turn left", 22.0, true, "By 15 degrees. Q does the same.");
        let (right, end) = pen.act(end + 36.0, mid, "Turn right", 22.0, true, "By 15 degrees. E does the same.");
        if left || right {
            *act = Some(Action::RotateActor(right));
        }
        end + 36.0
    };
    if c.actor_mode == ActorMode::PlaceProp {
        let n = c.prop_templates.len();
        let at = Rect::new(COL - 18.0, 170.0, COL_END, 170.0 + PROP_LINES as f32 * 40.0);
        c.prop_first = pen.scroll(3, at, c.prop_first, PROP_LINES, n);
        for i in c.prop_first..(c.prop_first + PROP_LINES).min(n) {
            let t = at.t + (i - c.prop_first) as f32 * 40.0;
            let name = c.name_of_id(&c.prop_templates[i].1);
            if line(pen, Rect::new(at.l, t, at.r - 20.0, t + 40.0), &name, "", c.selected_prop_template == i) {
                *act = Some(Action::SelectProp(i));
            }
        }
        rule(pen, 528.0, "It will face");
        pen.words(1224.0, 528.0, &degrees(c.place_yaw), Face::Bold, 20.0, Ink::Linen);
        turn(pen, 574.0, act);
        return;
    }
    const FILTERS: [(ActorFilter, &str, &str); 3] = [
        (ActorFilter::Starts, "Start locations", "Where each side begins."),
        (ActorFilter::Structures, "Structures", "Cities, depots and other buildings."),
        (ActorFilter::Props, "Props", "Trees, walls and whatever else stands about."),
    ];
    let mut x = COL;
    for (filter, words, tip) in FILTERS {
        let (hit, end) = pen.choice(x, 190.0, words, Face::Text, 20.0, (14.0, 19.0), c.actor_filter == filter, true, tip);
        if hit {
            *act = Some(Action::ActorFilter(filter));
        }
        x = end + 34.0;
    }
    let items = c.filtered_actors();
    pen.words_to(COL_END - 12.0, 190.0, &format!("{} on this map", thousands(items.len())), Face::Text, 18.0, Ink::Dim);
    let at = Rect::new(COL - 18.0, 216.0, COL_END, 216.0 + ACTOR_LINES as f32 * 40.0);
    c.actor_first = pen.scroll(1, at, c.actor_first, ACTOR_LINES, items.len());
    for (row, &i) in items.iter().skip(c.actor_first).take(ACTOR_LINES).enumerate() {
        let Some(r) = c.doc.actors().and_then(|a| a.get(i)) else { continue };
        let p = r.position();
        let t = at.t + row as f32 * 40.0;
        if line(pen, Rect::new(at.l, t, at.r - 20.0, t + 40.0), &c.name_of(i, r), &format!("{:.0}, {:.0}", p[0], p[1]), c.selected_actor == Some(i)) {
            *act = Some(Action::SelectActor(i));
        }
    }
    let chosen = c.selected_actor.and_then(|i| c.doc.actors().and_then(|a| a.get(i)).map(|r| (i, r)));
    let Some((i, r)) = chosen else {
        pen.words(COL, 536.0, "Click one on the map or in the list.", Face::Text, 20.0, Ink::Dim);
        return;
    };
    let p = r.position();
    let name = pen.faces.fit(Face::Show, 25.0, &c.name_of(i, r), COL_END - COL);
    pen.words(COL, 530.0, &name, Face::Show, 25.0, Ink::Linen);
    pen.words(COL, 566.0, &format!("It stands at {:.0}, {:.0}, height {}, and faces {}.", p[0], p[1], metres(p[2], 1), degrees(r.yaw())), Face::Text, 19.0, Ink::Dim);
    let can = r.can_delete();
    let x = turn(pen, 608.0, act);
    if pen.act(x, 608.0, "Delete", 22.0, can, if can { "Delete does the same." } else { "The map needs this one, so it cannot be deleted." }).0 {
        *act = Some(Action::DeleteActor);
    }
}

/// A list's row with its words and, at the right, a few more.
fn line(pen: &mut Pen, at: Rect, words: &str, more: &str, on: bool) -> bool {
    let (hit, hot) = pen.row(at, on);
    let mid = (at.t + at.b) * 0.5;
    let end = if more.is_empty() { at.r - 12.0 } else { pen.words_to(at.r - 12.0, mid, more, Face::Text, 18.0, Ink::Dim) - 16.0 };
    let face = if on { Face::Bold } else { Face::Text };
    let short = pen.faces.fit(face, 20.0, words, end - at.l - 18.0);
    pen.words(at.l + 18.0, mid, &short, face, 20.0, if on || hot { Ink::Bright } else { Ink::Row });
    hit
}

/// What is being typed into `target`, and whether the next letter replaces it.
fn typed(c: &Canvas, target: TextTarget) -> Option<(String, bool)> {
    c.text_edit.as_ref().filter(|e| e.target == target).map(|e| (e.buffer.clone(), e.replace))
}

/// A field of the open layer; a click begins the typing.
#[allow(clippy::too_many_arguments)]
fn edit(pen: &mut Pen, c: &mut Canvas, at: Rect, target: TextTarget, value: &str, hint: &str, lines: usize, tip: &str) {
    let now = typed(c, target);
    if pen.field(at, value, hint, now.as_ref().map(|(t, r)| (t.as_str(), *r)), lines, tip) {
        c.text_edit = Some(TextEdit::new(target, value.to_owned()));
    }
}

fn areas(pen: &mut Pen, c: &mut Canvas, told: &mut Told) {
    let all = c.doc.areas();
    if c.selected_area.is_some_and(|sel| !all.iter().any(|a| a.placement_index == sel)) {
        c.selected_area = None;
    }
    pen.heading(COL, 137.0, "Areas");
    let at = Rect::new(COL - 18.0, 164.0, COL_END, 164.0 + AREA_LINES as f32 * 40.0);
    c.area_first = pen.scroll(4, at, c.area_first, AREA_LINES, all.len());
    if all.is_empty() {
        pen.words(COL, 184.0, "This map has no areas yet.", Face::Text, 20.0, Ink::Dim);
    }
    for (row, a) in all.iter().skip(c.area_first).take(AREA_LINES).enumerate() {
        let t = at.t + row as f32 * 40.0;
        let size = match a.shape {
            AreaShape::Circle { radius } => format!("circle, {} m across", fmt_num(radius * 2.0)),
            AreaShape::Box { width, height } => format!("box, {} by {} m", fmt_num(width), fmt_num(height)),
            AreaShape::Raw(_) => "a point".to_owned(),
        };
        if line(pen, Rect::new(at.l, t, at.r - 20.0, t + 40.0), &a.label, &size, c.selected_area == Some(a.placement_index)) {
            c.selected_area = Some(a.placement_index);
            c.area_force_delete = None;
            if c.zoom > 1 {
                c.center_on_world(a.position[0], a.position[1]);
            }
        }
    }

    let sel = c.selected_area.and_then(|i| all.iter().find(|a| a.placement_index == i).cloned());
    let mid = 474.0;
    let can = c.doc.actors().is_some();
    let (square, x) = pen.act(COL, mid, "New box", 22.0, can, "Makes one in the middle of the view.");
    let (circle, x) = pen.act(x + 32.0, mid, "New circle", 22.0, can, "Makes one in the middle of the view.");
    if square || circle {
        let cell = c.doc.tile_size();
        let view = c.view();
        let (x, y) = ((c.origin.0 as f32 + view.0 as f32 * 0.5) * cell, (c.origin.1 as f32 + view.1 as f32 * 0.5) * cell);
        let name = format!("Area {}", all.len() + 1);
        let made = if square { c.doc.add_box_area(&name, x, y, 32.0, 24.0, -std::f32::consts::FRAC_PI_2) } else { c.doc.add_circle_area(&name, x, y, 16.0) };
        match made {
            Ok((i, d)) => {
                c.commit_instant_delta(d, None);
                c.selected_area = Some(i);
                c.area_force_delete = None;
                c.area_first = c.doc.areas().len().saturating_sub(AREA_LINES);
                told.say(&format!("{name} lies in the middle of the view. Drag it to its place."));
            }
            Err(e) => told.say(&e),
        }
    }
    let sure = sel.is_some() && c.area_force_delete == c.selected_area;
    let (delete, x) = pen.act(x + 32.0, mid, if sure { "Delete it anyway" } else { "Delete" }, 22.0, sel.is_some(), "Delete does the same.");
    if delete {
        let mut heard = String::new();
        c.delete_selected_area(&mut heard);
        told.say(&heard);
    }
    let (show, _) = pen.act(x + 32.0, mid, "Show on the map", 22.0, sel.is_some(), "Brings it into the middle of the view.");
    let Some(a) = sel else {
        pen.words(COL, 530.0, "Click an area on the map or in the list.", Face::Text, 20.0, Ink::Dim);
        return;
    };
    if show {
        c.center_on_world(a.position[0], a.position[1]);
    }

    let i = a.placement_index;
    let label = |pen: &mut Pen, x: f32, mid: f32, words: &str| pen.words(x, mid, words, Face::Text, 20.0, Ink::Dim);
    label(pen, COL, 529.0, "Name");
    edit(pen, c, Rect::new(1090.0, 506.0, RULE_END, 552.0), TextTarget::AreaName(i), &a.label, "A name", 1, "Triggers find the area by this name.");
    match a.shape {
        AreaShape::Circle { radius } => {
            label(pen, COL, 585.0, "Radius");
            edit(pen, c, Rect::new(1090.0, 562.0, 1230.0, 608.0), TextTarget::AreaSize(i), &fmt_num(radius), "", 1, "In metres.");
        }
        AreaShape::Box { width, height } => {
            label(pen, COL, 585.0, "Width");
            edit(pen, c, Rect::new(1090.0, 562.0, 1220.0, 608.0), TextTarget::AreaWidth(i), &fmt_num(width), "", 1, "In metres.");
            label(pen, 1244.0, 585.0, "Height");
            edit(pen, c, Rect::new(1314.0, 562.0, RULE_END, 608.0), TextTarget::AreaHeight(i), &fmt_num(height), "", 1, "In metres.");
        }
        AreaShape::Raw(_) => {}
    }
    label(pen, 1490.0, 529.0, &format!("At {:.0}, {:.0}, facing {}", a.position[0], a.position[1], degrees(a.yaw)));
    let (left, x) = pen.act(1490.0, 585.0, "Turn left", 22.0, true, "By 15 degrees. Q does the same.");
    let (right, _) = pen.act(x + 32.0, 585.0, "Turn right", 22.0, true, "By 15 degrees. E does the same.");
    if left || right {
        let mut heard = String::new();
        let r = c.doc.rotate_area(i, a.yaw + if left { 15f32 } else { -15.0 }.to_radians());
        c.apply(r, "", &mut heard);
        told.say(&heard);
    }
    let users: Vec<String> = c.doc.triggers().triggers_referencing_area(a.serialized_id).into_iter().map(|r| r.2).collect();
    if !users.is_empty() {
        let words = pen.faces.fit(Face::Text, 19.0, &format!("Used by {}.", users.join(", ")), COL_END - COL);
        pen.words(COL, 636.0, &words, Face::Text, 19.0, Ink::Dim);
    }
}

/// Where a parameter's value is chosen from a list, and where it is typed.
fn value_places(ta: &TriggerArt, c: &Canvas, e: &TriggerElement) -> (Rect, Rect) {
    let arg = e.parameters.get(c.trig.param).map_or(0, arg_index);
    let both = typable(arg) && !c.param_choices(ta, e, c.trig.param).is_empty();
    let at = |l: f32, r: f32| Rect::new(l, VALUE_TOP, r, VALUE_TOP + 46.0);
    if both { (at(PART_L, 1438.0), at(1458.0, COL_END)) } else { (at(PART_L, 1560.0), at(PART_L, COL_END)) }
}

/// Whether a parameter's value can be typed.
fn typable(arg: u32) -> bool {
    !matches!(arg, 3 | 10 | 11 | 12 | 23)
}

/// What a parameter is, in plain words.
fn param_name(ta: &TriggerArt, p: &TriggerParameter) -> String {
    match p.argument_spec().map_or("ma_invalid", |a| a.name) {
        "ma_localized_string" => "Text".to_owned(),
        name => sentence(&ta.s(name)),
    }
}

/// The names of an element's parameters, told apart by a number where one
/// comes twice.
fn param_names(ta: &TriggerArt, e: &TriggerElement) -> Vec<String> {
    let names: Vec<String> = e.parameters.iter().map(|p| param_name(ta, p)).collect();
    names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let same = names.iter().filter(|m| *m == n).count();
            if same > 1 { format!("{n} {}", names[..=i].iter().filter(|m| *m == n).count()) } else { n.clone() }
        })
        .collect()
}

fn triggers(pen: &mut Pen, c: &mut Canvas, ta: &TriggerArt, told: &mut Told) {
    // A click on the map that one of the "Choose on the map" words waited for.
    if let Some((x, y)) = c.pick_click.take()
        && let Some(kind) = c.trig.pick.take()
    {
        let mut heard = String::new();
        c.resolve_pick(kind, x, y, &mut heard);
        told.say(&heard);
    }
    c.clamp_trigger_selection();
    trigger_counts(pen, c);

    // The list of triggers.
    let names: Vec<(String, bool)> = c.doc.triggers().triggers().iter().map(|t| (t.name(), t.is_enabled())).collect();
    pen.heading(LIST_L, 137.0, "Triggers");
    let at = Rect::new(LIST_L - 18.0, 164.0, LIST_R, 164.0 + TRIGGER_ROWS as f32 * 36.0);
    c.trig.list_first = pen.scroll(2, at, c.trig.list_first, TRIGGER_ROWS, names.len());
    let bar = if names.len() > TRIGGER_ROWS { 18.0 } else { 0.0 };
    for (i, (name, active)) in names.iter().enumerate().skip(c.trig.list_first).take(TRIGGER_ROWS) {
        let t = at.t + (i - c.trig.list_first) as f32 * 36.0;
        let on = c.trig.selected == Some(i);
        let r = Rect::new(at.l, t, at.r - bar, t + 36.0);
        let (hit, hot) = pen.row(r, on);
        let name = if name.is_empty() { ta.s("trigger|d").replace("%d", &(i + 1).to_string()) } else { name.clone() };
        let face = if on { Face::Bold } else { Face::Text };
        let short = pen.faces.fit(face, 19.0, &name, r.width() - 30.0);
        if hot {
            pen.tip = Some(if *active { name.clone() } else { format!("{name}, not active when the battle begins.") });
        }
        let ink = match (on || hot, *active) {
            (_, false) if !on => Ink::Off,
            (true, _) => Ink::Bright,
            _ => Ink::Row,
        };
        pen.words(LIST_L, (r.t + r.b) * 0.5, &short, face, 19.0, ink);
        if hit {
            let first = c.trig.list_first;
            c.select_trigger(i);
            c.trig.list_first = first;
        }
    }
    let ti = c.trig.selected;
    let mid = at.b + 32.0;
    let (new, x) = pen.act(LIST_L, mid, "New", 22.0, true, "Makes a new trigger.");
    let (copy, x) = pen.act(x + 26.0, mid, "Copy", 22.0, ti.is_some(), "Makes another like it. Ctrl+D.");
    let (delete, _) = pen.act(x + 26.0, mid, "Delete", 22.0, ti.is_some(), "Deletes the chosen trigger.");
    let up = pen.sign(LIST_R - 46.0, mid, "f_down", 180.0, 16.0, ti.is_some_and(|i| i > 0), "Moves the trigger up.");
    let down = pen.sign(LIST_R - 10.0, mid, "f_down", 0.0, 16.0, ti.is_some_and(|i| i + 1 < names.len()), "Moves the trigger down.");
    if new {
        let n = names.len() + 1;
        let (i, d) = c.doc.add_trigger(&ta.s("trigger|d").replace("%d", &n.to_string()), "");
        c.commit_instant_delta(d, None);
        c.select_trigger(i);
        c.trig.list_first = c.trig.list_first.max((i + 1).saturating_sub(TRIGGER_ROWS));
        told.say("A new trigger. Add what starts it and what it does.");
    }
    if copy {
        told.say(&c.layer_key(KeyCode::KeyD, true).unwrap_or_default());
    }
    if up || down {
        c.trig.element = None;
        told.say(&c.layer_key(if up { KeyCode::BracketLeft } else { KeyCode::BracketRight }, false).unwrap_or_default());
    }
    if delete && let Some(i) = ti {
        let users: Vec<String> = c.doc.triggers().trigger_at(i).map(|t| c.doc.triggers().triggers_referencing_trigger(t.id)).unwrap_or_default().into_iter().map(|r| r.2).collect();
        let words = if users.is_empty() { "Deleted the trigger (Ctrl+Z to undo).".to_owned() } else { format!("Deleted, though these still name it: {}. Ctrl+Z brings it back.", users.join(", ")) };
        let mut heard = String::new();
        let r = c.doc.delete_trigger(i);
        c.apply(r, &words, &mut heard);
        c.trig.element = None;
        c.trig.open = None;
        told.say(&heard);
        return;
    }
    if new || copy || up || down {
        return;
    }
    let Some(ti) = ti else {
        pen.words(PART_L, 137.0, "This map has no triggers yet. Make one with New.", Face::Text, 20.0, Ink::Dim);
        return;
    };
    trigger_parts(pen, c, ta, told, ti);
}

/// Under the small map: how much there is, and the map's variables.
fn trigger_counts(pen: &mut Pen, c: &Canvas) {
    let t = c.doc.triggers();
    let many = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    let active = t.triggers().iter().filter(|t| t.is_enabled()).count();
    let words = format!("{}, {active} of them active. {} and {}.", many(t.triggers().len(), "trigger"), many(c.doc.areas().len(), "area"), many(c.doc.timers().len(), "timer"));
    let mid = pen.prose(96.0, 828.0, &words, 19.0, 28.0, 560.0, 2, Ink::Dim);
    let vars: Vec<String> = t.variables().iter().map(|v| format!("{} is {}", v.name(), fmt_num(v.value()))).collect();
    if !vars.is_empty() {
        let most = ((948.0 - mid) / 28.0).max(1.0) as usize;
        pen.prose(96.0, mid, &format!("Variables: {}.", vars.join(", ")), 19.0, 28.0, 560.0, most, Ink::Dim);
    }
}

/// The chosen trigger: its name, when it works, and its events, conditions and
/// effects.
fn trigger_parts(pen: &mut Pen, c: &mut Canvas, ta: &TriggerArt, told: &mut Told, ti: usize) {
    let Some(t) = c.doc.triggers().trigger_at(ti) else { return };
    let (name, about) = (t.name(), t.description());
    let (active, repeats, any) = (t.is_enabled(), t.is_repeat(), t.condition_mode() == ConditionMode::Any);
    edit(pen, c, Rect::new(PART_L, 114.0, COL_END, 160.0), TextTarget::TriggerName(ti), &name, "Name of the trigger", 1, "The trigger's name.");
    edit(pen, c, Rect::new(PART_L, 170.0, COL_END, 246.0), TextTarget::TriggerDescription(ti), &about, "What it is for", 3, "A note about the trigger. Players do not see it.");
    for (which, l, r, words, on, tip) in [
        (0, PART_L, 1246.0, "Active", active, "Off: it waits until another trigger wakes it."),
        (1, 1290.0, 1480.0, "Repeats", repeats, "On: it can happen more than once."),
        (2, 1524.0, COL_END, "Any condition will do", any, "Off: all conditions must be true. On: one is enough."),
    ] {
        pen.words(l, 278.0, words, Face::Text, 20.0, Ink::Dim);
        if pen.switch(r, 278.0, on, true, tip) {
            let res = match which {
                0 => c.doc.set_trigger_enabled(ti, !on),
                1 => c.doc.set_trigger_repeat(ti, !on),
                _ => c.doc.set_trigger_condition_mode(ti, if on { ConditionMode::All } else { ConditionMode::Any }),
            };
            let mut heard = String::new();
            c.apply(res, "", &mut heard);
            told.say(&heard);
        }
    }

    // Events, conditions and effects under their headings.
    let mut rows: Vec<(Option<(ElementSection, usize)>, String, String)> = Vec::new();
    if let Some(t) = c.doc.triggers().trigger_at(ti) {
        for (sec, title) in SECTIONS.into_iter().zip(["Events", "Conditions", "Effects"]) {
            rows.push((None, title.to_owned(), String::new()));
            for (i, e) in t.elements(sec).iter().enumerate() {
                let help = ta.element(e.opcode).map(|t| t.help.clone()).unwrap_or_default();
                rows.push((Some((sec, i)), c.element_sentence(ta, e), help));
            }
        }
    }
    const ROW: f32 = 36.0;
    let at = Rect::new(PART_L - 18.0, 308.0, COL_END, 308.0 + PART_ROWS as f32 * ROW);
    c.trig.element_first = pen.scroll(5, at, c.trig.element_first, PART_ROWS, rows.len());
    for (row, (key, words, help)) in rows.iter().skip(c.trig.element_first).take(PART_ROWS).enumerate() {
        let top = at.t + row as f32 * ROW;
        let mid = top + ROW * 0.5;
        let Some(key) = key else {
            pen.words(PART_L, mid, words, Face::Show, 20.0, Ink::Web);
            continue;
        };
        let on = c.trig.element == Some(*key);
        let r = Rect::new(at.l, top, at.r - 20.0, top + ROW);
        let (hit, hot) = pen.row(r, on);
        let face = if on { Face::Bold } else { Face::Text };
        let short = pen.faces.fit(face, 19.0, words, r.r - PART_L - 34.0);
        pen.words(PART_L + 22.0, mid, &short, face, 19.0, if on || hot { Ink::Bright } else { Ink::Row });
        if hot {
            pen.tip = Some(if help.is_empty() { words.clone() } else { help.clone() });
        }
        if hit {
            c.trig.element = Some(*key);
            c.trig.param = 0;
            c.trig.pick = None;
        }
    }

    // Adding, moving and deleting them.
    let mid = 662.0;
    let mut x = PART_L;
    for (sec, words, tip, opcode) in [
        (ElementSection::Events, "Add event", "What can start the trigger.", 5),
        (ElementSection::Conditions, "Add condition", "What must be true for it to happen.", 0),
        (ElementSection::Actions, "Add effect", "What happens.", 36),
    ] {
        let (hit, end) = pen.act(x, mid, words, 21.0, true, tip);
        x = end + 26.0;
        if !hit {
            continue;
        }
        match c.doc.add_trigger_element(ti, sec, opcode) {
            Ok((ei, d)) => {
                c.commit_instant_delta(d, None);
                c.trig.element = Some((sec, ei));
                c.trig.param = 0;
                // Keep the new row in sight.
                if let Some(t) = c.doc.triggers().trigger_at(ti) {
                    let before: usize = SECTIONS[..section_index(sec)].iter().map(|s| t.elements(*s).len() + 1).sum();
                    let row = before + 1 + ei;
                    c.trig.element_first = c.trig.element_first.clamp((row + 1).saturating_sub(PART_ROWS), row);
                }
                told.say("Added. Say below what it is and what it is about.");
            }
            Err(e) => told.say(&e),
        }
        return;
    }
    let chosen = c.trig.element.and_then(|(sec, ei)| {
        let list = c.doc.triggers().trigger_at(ti)?.elements(sec);
        Some((sec, ei, list.len(), list.get(ei)?.clone()))
    });
    let place = chosen.as_ref().map(|(_, ei, n, _)| (*ei, *n));
    let down = pen.sign(COL_END - 10.0, mid, "f_down", 0.0, 16.0, place.is_some_and(|(i, n)| i + 1 < n), "Moves it down.");
    let up = pen.sign(COL_END - 46.0, mid, "f_down", 180.0, 16.0, place.is_some_and(|(i, _)| i > 0), "Moves it up.");
    let del_l = COL_END - 82.0 - pen.faces.wide(Face::Show, 21.0, "Delete");
    let (delete, _) = pen.act(del_l, mid, "Delete", 21.0, chosen.is_some(), "Deletes the chosen line. Delete does the same.");
    let not_l = del_l - 26.0 - pen.faces.wide(Face::Show, 21.0, "Negate");
    let can = chosen.as_ref().is_some_and(|(sec, _, _, e)| *sec == ElementSection::Conditions && e.can_invert_condition());
    let (negate, _) = pen.act(not_l, mid, "Negate", 21.0, can, "Turns a condition into its opposite. N does the same.");
    for (hit, key) in [(up, KeyCode::BracketLeft), (down, KeyCode::BracketRight), (delete, KeyCode::Delete), (negate, KeyCode::KeyN)] {
        if hit {
            told.say(&c.layer_key(key, false).unwrap_or_default());
            return;
        }
    }
    match chosen {
        Some((sec, ei, _, e)) => trigger_part(pen, c, ta, told, (ti, sec, ei), &e),
        None => {
            pen.words(PART_L, 712.0, "Choose a line above, or add one.", Face::Text, 20.0, Ink::Dim);
        }
    }
}

/// The chosen event, condition or effect: its kind, and each thing it names.
fn trigger_part(pen: &mut Pen, c: &mut Canvas, ta: &TriggerArt, told: &mut Told, (ti, sec, ei): (usize, ElementSection, usize), e: &TriggerElement) {
    let words = c.element_sentence(ta, e);
    let lines = pen.faces.lines(Face::Text, 19.0, &words, COL_END - PART_L, 2);
    let first = if lines.len() > 1 { 704.0 } else { 716.0 };
    for (i, l) in lines.iter().enumerate() {
        pen.words(PART_L, first + i as f32 * 25.0, l, Face::Text, 19.0, Ink::Prose);
    }

    let kind = ta.element(e.opcode).map_or_else(|| spoken(&e.name()), |t| sentence(&t.name));
    let open = c.trig.open == Some(Dropdown::ElementType);
    if pen.drop_well(KIND, &kind, open, true, "What kind of event, condition or effect this is.") {
        c.trig.open = Some(Dropdown::ElementType);
        let at = ta.sorted[e.kind().map_or(0, |k| k as usize)].iter().position(|&op| op == e.opcode).unwrap_or(0);
        c.trig.drop_first = at.saturating_sub(LIST_LINES / 2);
    }

    let mut x = PART_L;
    for (i, name) in param_names(ta, e).iter().enumerate() {
        let (hit, end) = pen.choice(x, 826.0, name, Face::Text, 20.0, (12.0, 18.0), c.trig.param == i, true, "What the line names. Its value is below.");
        if hit {
            c.trig.param = i;
            c.trig.pick = None;
        }
        x = end + 30.0;
    }
    let Some(p) = e.parameters.get(c.trig.param) else { return };
    let arg = arg_index(p);
    let (well, field) = value_places(ta, c, e);
    let choices = c.param_choices(ta, e, c.trig.param);
    if !choices.is_empty() {
        let open = c.trig.open == Some(Dropdown::Specific);
        if pen.drop_well(well, &c.param_text(ta, p), open, true, "Choose from what the map has.") {
            c.trig.open = Some(Dropdown::Specific);
            c.trig.drop_first = choices.iter().position(|i| i.selected).unwrap_or(0).saturating_sub(LIST_LINES / 2);
        }
    }
    if typable(arg) {
        let target = TextTarget::Param { trigger: ti, section: sec, element: ei, param: c.trig.param };
        let hint = param_name(ta, p);
        edit(pen, c, field, target, &c.param_edit_value(p), &hint, 1, "Type it here. Enter takes it over.");
    } else if choices.is_empty() {
        let none = match arg {
            10 => "This map has no areas. Make one in the Areas layer.",
            11 => "This map has no cameras.",
            _ => "There is nothing to choose.",
        };
        pen.words(PART_L, VALUE_TOP + 23.0, none, Face::Text, 20.0, Ink::Dim);
    }

    let pick = match arg {
        5 => PickKind::Actor,
        10 => PickKind::Area,
        11 => PickKind::Camera,
        18 => PickKind::Location,
        _ => return,
    };
    let picking = c.trig.pick == Some(pick);
    let mid = 928.0;
    let (hit, end) = pen.choice(PART_L, mid, "Choose on the map", Face::Show, 21.0, (12.0, 19.0), picking, true, "Then click it on the map. A right-click stops it.");
    if hit {
        c.trig.pick = if picking { None } else { Some(pick) };
        if !picking {
            told.say("Click it on the map. A right-click stops it.");
        }
    }
    let target = match p.as_typed() {
        Some(TypedParamValue::Location([x, y, _])) => Some((x, y)),
        Some(TypedParamValue::Area(id)) => c.doc.areas().into_iter().find(|a| a.serialized_id == id).map(|a| (a.position[0], a.position[1])),
        Some(TypedParamValue::Camera(id)) => c.doc.cameras().into_iter().find(|a| a.serialized_id == id).map(|a| (a.position[0], a.position[1])),
        Some(TypedParamValue::ActorId(id)) => c.doc.active_placements().find(|(_, r)| r.serialized_id == id).map(|(_, r)| (r.position()[0], r.position()[1])),
        _ => None,
    };
    if pen.act(end + 34.0, mid, "Show on the map", 21.0, target.is_some(), "Brings it into the middle of the view.").0
        && let Some((x, y)) = target
    {
        c.center_on_world(x, y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const SIZE: (i32, i32) = (1920, 1080);

    /// The editor with Berlin open, driven like a player: by the words on the page.
    struct Bench {
        ui: Ui,
        draw: DrawList,
        editor: Editor,
        size: (i32, i32),
    }

    impl Bench {
        fn new() -> Self {
            let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap()).join("reconstruction");
            let ui = Ui::new(aa_ui::fs::DataRoot::expanded(&root), aa_ui::layout::Screen { width: 1024, height: 768 });
            let mut editor = Editor::open(&ui, &root);
            editor.set_modern(true);
            let berlin = editor.maps.iter().position(|p| stem(p).eq_ignore_ascii_case("(2v2)Berlin")).unwrap();
            editor.load(&ui, berlin);
            assert!(editor.canvas.is_some(), "{}", editor.status);
            let mut b = Self { ui, draw: DrawList::default(), editor, size: SIZE };
            b.look();
            b
        }

        fn canvas(&self) -> &Canvas {
            self.editor.canvas.as_ref().unwrap()
        }

        fn frame(&mut self, input: &PointerInput, held: bool, keys: &[(KeyCode, Option<String>)], ctrl: bool) -> bool {
            self.editor.frame(&mut self.ui, &mut self.draw, self.size, input, held, keys, ctrl)
        }

        /// One frame with the pointer away from everything.
        fn look(&mut self) {
            assert!(self.frame(&PointerInput::default(), false, &[], false));
        }

        /// A design place as the window's pixels.
        fn at(&self, x: f32, y: f32) -> Vec2 {
            let (w, h) = (self.size.0 as f32, self.size.1 as f32);
            let s = (w / 1920.0).min(h / 1080.0);
            Vec2::new((w - 1920.0 * s) * 0.5 + x * s, y * s)
        }

        fn drag(&mut self, points: &[(f32, f32)]) -> bool {
            let mut stays = true;
            for (i, &(x, y)) in points.iter().enumerate() {
                let input = PointerInput { pos: Some(self.at(x, y)), left_pressed: i == 0, ..Default::default() };
                stays &= self.frame(&input, true, &[], false);
            }
            if stays {
                let &(x, y) = points.last().unwrap();
                let input = PointerInput { pos: Some(self.at(x, y)), left_released: true, ..Default::default() };
                stays &= self.frame(&input, false, &[], false);
            }
            if stays {
                self.look();
            }
            stays
        }

        fn click_at(&mut self, x: f32, y: f32) -> bool {
            self.drag(&[(x, y)])
        }

        fn find(&self, words: &str) -> Rect {
            self.editor
                .modern
                .sheet
                .page
                .iter()
                .rev()
                .find_map(|p| match p {
                    Piece::Words { at, words: t, .. } if t == words => Some(*at),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no {words:?} on the page, which says {:?}", self.words()))
        }

        fn words(&self) -> Vec<&str> {
            self.editor.modern.sheet.page.iter().filter_map(|p| if let Piece::Words { words, .. } = p { Some(words.as_str()) } else { None }).collect()
        }

        fn click(&mut self, words: &str) {
            let r = self.find(words);
            assert!(self.click_at((r.l + r.r) * 0.5, (r.t + r.b) * 0.5), "{words} ended the editor");
        }

        fn key(&mut self, key: KeyCode, text: &str, ctrl: bool) -> bool {
            let text = (!text.is_empty()).then(|| text.to_owned());
            self.frame(&PointerInput::default(), false, &[(key, text)], ctrl) && {
                self.look();
                true
            }
        }

        /// Every word lies on the page, is large enough, and stands clear of the
        /// others.
        fn tidy(&self, what: &str) {
            let page = &self.editor.modern.sheet.page;
            // What a question or an open list covers does not count.
            let from = page.iter().rposition(|p| matches!(p, Piece::Card { .. })).unwrap_or(0);
            let all: Vec<(Rect, &str)> = page[from..]
                .iter()
                .filter_map(|p| match p {
                    Piece::Words { at, words, px, .. } => {
                        assert!(*px >= 16.0, "{what}: {words:?} is only {px} high");
                        let mid = (at.t + at.b) * 0.5;
                        Some((Rect::new(at.l, mid - px * 0.5, at.r, mid + px * 0.5), words.as_str()))
                    }
                    _ => None,
                })
                .collect();
            for (i, (a, words)) in all.iter().enumerate() {
                assert!(a.l >= 90.0 && a.r <= 1830.0 && a.t >= 0.0 && a.b <= 1080.0, "{what}: {words:?} leaves the page at {a:?}");
                for (b, other) in &all[i + 1..] {
                    let apart = a.r <= b.l || b.r <= a.l || a.b <= b.t || b.b <= a.t;
                    assert!(apart, "{what}: {words:?} at {a:?} lies on {other:?} at {b:?}");
                }
            }
        }
    }

    #[test]
    #[ignore = "requires AA_GAME_ROOT with the installed editor layouts and scenarios"]
    fn installed_modern_editor_paints_undoes_and_takes_a_name() {
        let mut b = Bench::new();
        let original = b.canvas().doc.cells().to_vec();
        // The second kind of ground, then a stroke over the map's middle.
        b.click_at(1420.0, 220.0);
        let chosen = b.canvas().brush;
        assert_eq!(chosen, b.canvas().brushes[b.canvas().first + 1]);
        b.drag(&[(480.0, 480.0), (540.0, 520.0), (600.0, 560.0)]);
        assert!(b.canvas().dirty());
        assert_ne!(b.canvas().doc.cells(), original);
        b.click("Undo");
        assert_eq!(b.canvas().doc.cells(), original);
        b.click("Redo");
        assert!(b.canvas().dirty());
        assert!(b.key(KeyCode::KeyZ, "", true));
        assert!(!b.canvas().dirty());

        // The brush's shape, and its size on the slider.
        b.click("Square");
        assert!(b.canvas().square);
        b.click("Round");
        assert!(!b.canvas().square);
        b.drag(&[(1230.0, 610.0), (1300.0, 610.0), (1400.0, 610.0)]);
        assert_eq!(b.canvas().radius, 15);
        b.find("31 \u{d7} 31");

        // Every height tool and its settings.
        for (mode, words, _) in TOOLS {
            b.click(words);
            assert!(b.canvas().terrain_mode == mode);
            b.tidy(words);
        }
        b.click("Plateau");
        b.drag(&[(1300.0, 200.0), (1500.0, 200.0)]);
        assert!((b.canvas().strength - 1.0).abs() < 1e-5);
        let kept = b.canvas().plateau_locked;
        b.click_at(1410.0, 338.0);
        assert_ne!(b.canvas().plateau_locked, kept);

        // The new map's name.
        b.click_at(1200.0, 731.0);
        assert!(b.editor.editing);
        b.key(KeyCode::KeyN, "New front!", false);
        assert_eq!(b.editor.title, "Newfront");
        b.key(KeyCode::Backspace, "", false);
        assert_eq!(b.editor.title, "Newfron");
        b.key(KeyCode::Escape, "", false);
        assert!(!b.editor.editing);

        // Leaving with changes asks first; staying keeps them.
        b.click("Add noise");
        assert!(b.canvas().dirty());
        b.click("Exit editor");
        b.find("Leave the editor?");
        b.tidy("leaving");
        b.click("Stay");
        assert!(b.editor.confirm.is_none() && b.canvas().dirty());
        b.click("Exit editor");
        let go = b.find("Leave");
        assert!(!b.click_at((go.l + go.r) * 0.5, (go.t + go.b) * 0.5));
    }

    #[test]
    #[ignore = "requires AA_GAME_ROOT with the installed editor layouts and scenarios"]
    fn installed_modern_editor_edits_areas_and_triggers() {
        let mut b = Bench::new();
        let original = b.canvas().doc.encode().unwrap();
        b.click("Areas");
        let before = b.canvas().doc.areas().len();
        b.click("New box");
        assert_eq!(b.canvas().doc.areas().len(), before + 1, "{}", b.editor.status);
        let id = b.canvas().doc.areas().into_iter().find(|a| Some(a.placement_index) == b.canvas().selected_area).unwrap().serialized_id;
        b.click_at(1300.0, 529.0);
        b.key(KeyCode::KeyB, "BridgeZone", false);
        b.key(KeyCode::Enter, "", false);
        assert!(b.canvas().doc.areas().iter().any(|a| a.label == "BridgeZone"), "{}", b.editor.status);
        b.tidy("an area");

        b.click("Triggers");
        let before = b.canvas().doc.triggers().triggers().len();
        b.click("New");
        assert_eq!(b.canvas().doc.triggers().triggers().len(), before + 1);
        let ti = b.canvas().trig.selected.unwrap();
        b.click("Add event");
        assert_eq!(b.canvas().trig.element, Some((ElementSection::Events, 0)));
        b.tidy("an event");
        // The event's area, from the list of areas.
        b.click("Area");
        assert_eq!(b.canvas().trig.param, 1);
        b.click_at(1200.0, 877.0);
        assert_eq!(b.canvas().trig.open, Some(Dropdown::Specific));
        b.tidy("the areas' list");
        b.click("BridgeZone");
        let p = b.canvas().doc.triggers().trigger_at(ti).unwrap().events[0].parameters[1].as_typed();
        assert_eq!(p, Some(TypedParamValue::Area(id)), "{}", b.editor.status);
        // Its name, and an effect whose words are typed.
        b.click_at(1400.0, 137.0);
        b.key(KeyCode::KeyA, "Ambush", false);
        b.key(KeyCode::Enter, "", false);
        assert_eq!(b.canvas().doc.triggers().trigger_at(ti).unwrap().name(), "Ambush");
        b.click("Add effect");
        b.click_at(1400.0, 877.0);
        b.key(KeyCode::KeyH, "Hold the bridge!", false);
        b.key(KeyCode::Enter, "", false);
        let c = b.canvas();
        let Some(TypedParamValue::LocalizedKey(key)) = c.doc.triggers().trigger_at(ti).unwrap().actions[0].parameters[0].as_typed() else { panic!() };
        assert_eq!(c.doc.triggers().map_strings().get(&key), Some("Hold the bridge!"));
        b.tidy("an effect");
        // Another kind of effect, from the long list.
        b.click_at(1400.0, 775.0);
        assert_eq!(b.canvas().trig.open, Some(Dropdown::ElementType));
        b.tidy("the effects' list");
        // A click beside it only shuts it.
        b.click_at(300.0, 300.0);
        assert!(b.canvas().trig.open.is_none());

        // All the way back.
        for _ in 0..64 {
            if b.canvas().undo.is_empty() {
                break;
            }
            b.key(KeyCode::KeyZ, "", true);
        }
        assert_eq!(b.canvas().doc.changes(), 0);
        assert_eq!(b.canvas().doc.encode().unwrap(), original);
    }

    #[test]
    #[ignore = "requires AA_GAME_ROOT with the installed editor layouts and scenarios"]
    fn installed_modern_editor_words_never_overlap() {
        let mut b = Bench::new();
        let maps = b.editor.maps.len();
        for map in 0..maps {
            b.editor.load(&b.ui, map);
            if b.editor.canvas.is_none() {
                continue;
            }
            for size in [(1920, 1080), (1280, 720), (2560, 1080)] {
                b.size = size;
                b.editor.painted_at = None;
                b.look();
                let name = title_of(stem(&b.editor.maps[map]));
                for (_, layer, _) in LAYERS {
                    b.click(layer);
                    b.tidy(&format!("{name}, {layer}, {size:?}"));
                }
                b.click("Terrain");
                b.click("Water");
                for (mode, words, _) in WATER_TOOLS {
                    if mode == WaterMode::Paint && b.canvas().water_brushes.is_empty() {
                        continue;
                    }
                    b.editor.canvas.as_mut().unwrap().water_mode = mode;
                    b.editor.painted_at = None;
                    b.look();
                    b.tidy(&format!("{name}, water, {words}"));
                }
                b.click("Actors");
                for words in ["Start locations", "Structures", "Props"] {
                    b.click(words);
                    b.tidy(&format!("{name}, {words}"));
                    if let Some(&first) = b.canvas().filtered_actors().first() {
                        b.editor.canvas.as_mut().unwrap().selected_actor = Some(first);
                        b.editor.painted_at = None;
                        b.look();
                        b.tidy(&format!("{name}, one of the {words}"));
                    }
                }
                // Every line of every trigger, with each thing it names.
                b.click("Triggers");
                let count = b.canvas().doc.triggers().triggers().len();
                for ti in 0..count {
                    let lines: Vec<(ElementSection, usize, usize)> = {
                        let t = b.canvas().doc.triggers().trigger_at(ti).unwrap();
                        SECTIONS.iter().flat_map(|s| t.elements(*s).iter().enumerate().map(|(i, e)| (*s, i, e.parameters.len()))).collect()
                    };
                    for (sec, ei, params) in lines {
                        for param in 0..params.max(1) {
                            let c = b.editor.canvas.as_mut().unwrap();
                            c.trig.selected = Some(ti);
                            c.trig.element = Some((sec, ei));
                            c.trig.param = param;
                            b.editor.painted_at = None;
                            b.look();
                            b.tidy(&format!("{name}, trigger {ti}, {sec:?} {ei}, part {param}"));
                        }
                    }
                }
                let c = b.editor.canvas.as_mut().unwrap();
                c.trig.selected = None;
                c.trig.element = None;
            }
        }
    }
}
