//! Scenario terrain editor. A full-screen modal over the main menu, drawn by
//! the game's existing UI renderer and operated by the regular input path.
use super::{
    datafile::{self, Node},
    front::PointerInput,
    gamedata,
};
use aa_editor::terrain::{Document, save_as};
use aa_ui::{
    draw::{Blend, DrawCmd, DrawKind, DrawList, GlyphQuad, Quad, Text, TextFace},
    layout::Rect,
    ui::{LabelSpec, Ui},
    ve::Justify,
};
use bevy::prelude::{KeyCode, Vec2};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

type Rgba = [f32; 4];
const CREAM: Rgba = [0.96, 0.92, 0.79, 1.];
const GOLD: Rgba = [0.92, 0.73, 0.40, 1.];
const INK: Rgba = [0.10, 0.13, 0.13, 1.];
const FRAME: Rgba = [0.45, 0.43, 0.32, 1.];
const ROWS: usize = 7;

/// Art is resolved in the installed data tree just like other menu widgets.
/// No baked image paths or copies are carried in a saved scenario.
struct Image {
    path: String,
    size: (u32, u32),
}

impl Image {
    fn from(ui: &Ui, path: &str) -> Option<Self> {
        let root = &ui.store.root;
        let path = aa_ui::fs::resolve_resolution_path(path, ui.screen.width, |p| root.exists(p));
        let path = root.canonical(&path)?;
        let size = aa_ui::fs::image_size(&root.read(&path).ok()?)?;
        Some(Self { path, size })
    }

    fn draw(&self, ui: &Ui, list: &mut DrawList, r: Rect, uv: [f32; 4], tile: (bool, bool)) {
        let mut pieces = Vec::new();
        aa_ui::sprite::piece_quads(
            &mut pieces,
            Some(&self.path),
            Some(self.size),
            r,
            uv,
            tile,
            &aa_ui::sprite::PieceStyle {
                color: [1.; 4],
                blend: Blend::Alpha,
            },
            ui.screen,
            ui.reference,
            ui.precision,
        );
        list.commands.extend(pieces.into_iter().map(|q| DrawCmd {
            widget: "TerrainEditor".into(),
            ve: String::new(),
            kind: DrawKind::Quad(q),
        }));
    }
}

struct ShapeButton {
    bounds: aa_ui::layout::Bounds,
    images: [Option<Image>; 2],
    tooltip: String,
}

impl ShapeButton {
    fn read(ui: &Ui, group: &Node, name: &str) -> Option<Self> {
        let node = group.child(name)?;
        let view = node.child("View")?;
        let mut bounds = aa_ui::layout::Bounds::default();
        if !aa_ui::layout::parse_bounds(&mut bounds, view.get("L")?, view.get("T")?, view.get("R")?, view.get("B")?) {
            return None;
        }
        let images = ["UNSELECTED", "SELECTED"].map(|state| {
            let child = view.children_named("Child").find(|c| c.get("when") == Some(state))?;
            Image::from(ui, child.get("texture")?)
        });
        Some(Self {
            bounds,
            images,
            tooltip: ui.strings.resolve(node.get("ToolTip").unwrap_or("")),
        })
    }
}

struct Variation {
    name: String,
    texture: Option<String>,
    color: Option<Rgba>,
}

struct EditorArt {
    header: [Option<Image>; 2],
    panel: [Option<Image>; 6],
    shapes: [Option<ShapeButton>; 2],
    variations: std::collections::HashMap<String, Variation>,
    brush_label: String,
    size_label: String,
}

impl EditorArt {
    fn load(ui: &Ui) -> Self {
        let root = &ui.store.root;
        let header = datafile::load(root, "UI/Editor/menu_panel.tgi");
        let header =
            ["ends_texture", "center_texture"].map(|field| Image::from(ui, header.first()?.child("View")?.get(field)?));
        let templates = datafile::load(root, "UI/Editor/editor_templates.tgi");
        let panel = [
            "corners_texture",
            "left_border_texture",
            "right_border_texture",
            "top_border_texture",
            "bottom_border_texture",
            "center_texture",
        ]
        .map(|field| {
            let group = templates
                .iter()
                .find(|n| n.args.first().is_some_and(|v| v == "EditorBackgroundPanelGroupVE"))?;
            Image::from(ui, group.child("Child")?.get(field)?)
        });
        let layer = datafile::load(root, "UI/Editor/layer_terrain.tgi");
        let layer = layer.first();
        let group = layer.and_then(|n| n.child("BrushShapeWidget"));
        let shapes = ["CircleBrushButton", "SquareBrushButton"].map(|b| ShapeButton::read(ui, group?, b));
        let brush_label = ui.strings.resolve(
            group
                .and_then(|g| g.child("View")?.child("Child")?.get("text"))
                .unwrap_or("Brush Type"),
        );
        let size_label = ui.strings.resolve(
            layer
                .and_then(|n| n.child("BrushSizeLabel")?.child("Label")?.get("text"))
                .unwrap_or("Size"),
        );
        let mut variations = std::collections::HashMap::new();
        for path in gamedata::files_with(root, "Terrain", ".tgi", true) {
            let Some((folder, _)) = path.rsplit_once('/') else {
                continue;
            };
            for terrain in datafile::load(root, &path)
                .iter()
                .filter(|n| n.name.eq_ignore_ascii_case("Terrain"))
            {
                for v in terrain.children_named("Variation") {
                    let Some(id) = v.get("IDS") else {
                        continue;
                    };
                    let name = v
                        .get("name")
                        .and_then(|k| ui.strings.get(k.trim_start_matches('#')))
                        .unwrap_or(id);
                    let texture = v.get("texture").and_then(|p| root.canonical(&format!("{folder}/{p}")));
                    let color = v
                        .get("terrain_color")
                        .or_else(|| terrain.get("terrain_color"))
                        .and_then(|rgb| {
                            let mut values = rgb.split(',').map(|n| n.trim().parse::<f32>().ok());
                            Some([values.next()??, values.next()??, values.next()??, 1.])
                        });
                    variations.insert(
                        id.to_ascii_lowercase(),
                        Variation {
                            name: name.to_owned(),
                            texture,
                            color,
                        },
                    );
                }
            }
        }
        Self {
            header,
            panel,
            shapes,
            variations,
            brush_label,
            size_label,
        }
    }

    fn background(&self, ui: &Ui, list: &mut DrawList, header: Rect, panel: Rect) {
        use aa_ui::sprite::{NINE_SLICE_PIECES, directional_pieces, nine_slice_rects};
        let sizes = self.panel.each_ref().map(|tex| tex.as_ref().map(|t| t.size));
        let rects = nine_slice_rects(panel, sizes);
        for ((i, uv, tx, ty), r) in NINE_SLICE_PIECES.into_iter().zip(rects) {
            if let Some(t) = &self.panel[i] {
                t.draw(ui, list, r, uv, (tx, ty));
            }
        }
        let ends = self.header[0].as_ref().map(|t| t.size);
        for (i, r, uv, tx, ty) in directional_pieces(header, ends, true) {
            if let Some(t) = &self.header[i] {
                t.draw(ui, list, r, uv, (tx, ty));
            }
        }
    }
}

type Stroke = Vec<(usize, u16)>;
struct Canvas {
    doc: Document,
    colors: Vec<Rgba>,
    starts: Vec<Vec2>,
    brushes: Vec<u16>,
    brush: u16,
    first: usize,
    radius: usize,
    square: bool,
    undo: Vec<Stroke>,
    redo: Vec<Stroke>,
    painting: Option<(usize, usize)>,
    stroke: Stroke,
    saved: Option<Vec<u16>>,
    zoom: usize,
    origin: (usize, usize),
}

impl Canvas {
    fn open(data: &aa_play::GameData, ui: &Ui, path: &str, art: &EditorArt) -> Result<Self, String> {
        let bytes = gamedata::read_resource(&ui.store.root, path).ok_or("Cannot read scenario")?;
        let doc = Document::open(bytes.clone(), |id| {
            data.terrain
                .find(id)
                .is_some_and(|v| v.native_type == 0 && v.land && !v.water)
        })?;
        let map = aa_play::GameMap::load_file(stem(path), bytes, data, None).map_err(|e| e.to_string())?;
        let starts = map
            .start_locations
            .iter()
            .map(|p| Vec2::new(p.x, p.y) / map.cell_size)
            .collect();
        // Use only variations that the source scenario's tiles actually use.
        let mut brushes: Vec<_> = doc.cells().iter().copied().filter(|&v| doc.editable(v)).collect();
        brushes.sort_unstable();
        brushes.dedup();
        brushes.sort_by_key(|&v| {
            let n = &doc.palette()[v as usize];
            (n.contains("trans"), n.to_ascii_lowercase())
        });
        let brush = brushes
            .iter()
            .copied()
            .find(|&v| doc.palette()[v as usize].contains("grass01"))
            .or_else(|| brushes.first().copied())
            .ok_or("No editable land in this scenario")?;
        let colors = doc
            .palette()
            .iter()
            .map(|name| {
                art.variations
                    .get(&name.to_ascii_lowercase())
                    .and_then(|v| v.color)
                    // Same fallback as the battle minimap for unresolved terrain.
                    .unwrap_or([0.5, 0.5, 0.5, 1.0])
            })
            .collect();
        let mut canvas = Self {
            doc,
            colors,
            starts,
            brushes,
            brush,
            first: 0,
            radius: 3,
            square: false,
            undo: Vec::new(),
            redo: Vec::new(),
            stroke: Vec::new(),
            painting: None,
            saved: None,
            zoom: 1,
            origin: (0, 0),
        };
        canvas.select(brush);
        Ok(canvas)
    }

    fn dirty(&self) -> bool {
        self.doc.changes() != 0 && self.saved.as_deref() != Some(self.doc.cells())
    }

    fn select(&mut self, brush: u16) {
        if let Some(i) = self.brushes.iter().position(|&v| v == brush) {
            self.brush = brush;
            if !(self.first..self.first + ROWS).contains(&i) {
                self.first = (i / ROWS) * ROWS;
            }
        }
    }

    fn page(&mut self, down: bool) {
        self.first = if down {
            (self.first + ROWS).min(((self.brushes.len() - 1) / ROWS) * ROWS)
        } else {
            self.first.saturating_sub(ROWS)
        };
    }

    fn covers(&self, dx: usize, dy: usize) -> bool {
        if self.square {
            dx.max(dy) <= self.radius
        } else {
            dx * dx + dy * dy <= self.radius * self.radius
        }
    }

    fn stamp(&mut self, x: usize, y: usize) {
        let (w, h) = self.doc.dimensions();
        let r = self.radius;
        for j in y.saturating_sub(r)..=(y + r).min(h - 1) {
            for i in x.saturating_sub(r)..=(x + r).min(w - 1) {
                if self.covers(x.abs_diff(i), y.abs_diff(j)) {
                    let idx = j * w + i;
                    if let Some(prev) = self.doc.paint(idx, self.brush) {
                        self.stroke.push((idx, prev));
                    }
                }
            }
        }
    }

    fn line_to(&mut self, x: usize, y: usize) {
        let (u, v) = self.painting.unwrap_or((x, y));
        let steps = x.abs_diff(u).max(y.abs_diff(v)).max(1);
        for i in 1..=steps {
            let at = |a: usize, b: usize| (a * (steps - i) + b * i + steps / 2) / steps;
            self.stamp(at(u, x), at(v, y));
        }
        self.painting = Some((x, y));
    }

    fn finish_stroke(&mut self) {
        self.painting = None;
        if self.stroke.is_empty() {
            return;
        }
        self.redo.clear();
        self.undo.push(std::mem::take(&mut self.stroke));
        if self.undo.len() > 64 {
            self.undo.remove(0);
        }
    }

    fn history(&mut self, redo: bool) {
        self.finish_stroke();
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(mut stroke) = from.pop() {
            for (i, v) in &mut stroke {
                if let Some(prev) = self.doc.paint(*i, *v) {
                    *v = prev;
                }
            }
            to.push(stroke);
        }
    }

    fn view(&self) -> (usize, usize) {
        let (w, h) = self.doc.dimensions();
        (w.div_ceil(self.zoom), h.div_ceil(self.zoom))
    }

    fn zoom_at(&mut self, cell: (usize, usize), closer: bool) {
        let before = self.view();
        self.zoom = if closer {
            (self.zoom * 2).min(8)
        } else {
            (self.zoom / 2).max(1)
        };
        let after = self.view();
        let (w, h) = self.doc.dimensions();
        let anchor =
            |p: usize, o: usize, from: usize, to: usize, bound: usize| p.saturating_sub((p - o) * to / from).min(bound - to);
        self.origin = (
            anchor(cell.0, self.origin.0, before.0, after.0, w),
            anchor(cell.1, self.origin.1, before.1, after.1, h),
        );
    }

    fn canvas(&mut self, list: &mut DrawList, bounds: Rect, mouse: &PointerInput, held: bool) {
        let (w, h) = self.doc.dimensions();
        let unit = (bounds.width() / w as f32).min(bounds.height() / h as f32);
        let left = bounds.l + (bounds.width() - w as f32 * unit) * 0.5;
        let top = bounds.t + (bounds.height() - h as f32 * unit) * 0.5;
        let area = Rect::new(left, top, left + w as f32 * unit, top + h as f32 * unit);
        let hover = |view: (usize, usize), origin: (usize, usize)| {
            mouse.pos.filter(|p| area.contains(p.x, p.y)).map(|p| {
                let x = ((p.x - left) / area.width() * view.0 as f32) as usize;
                let y = ((p.y - top) / area.height() * view.1 as f32) as usize;
                (origin.0 + x.min(view.0 - 1), origin.1 + view.1 - 1 - y.min(view.1 - 1))
            })
        };
        if let Some(cell) = hover(self.view(), self.origin) {
            if mouse.wheel != 0.0 {
                self.zoom_at(cell, mouse.wheel > 0.);
            }
        }
        let view = self.view();
        let (ox, oy) = self.origin;
        let pointed = hover(view, self.origin);
        if let Some((x, y)) = pointed {
            if mouse.right_pressed && !held {
                self.select(self.doc.cells()[y * w + x]);
            }
            if mouse.left_pressed || (self.painting.is_some() && (held || mouse.left_released)) {
                self.line_to(x, y);
            }
        }
        if !held || pointed.is_none() {
            self.finish_stroke();
        }
        let x_at = |x: usize| left + (x - ox) as f32 * area.width() / view.0 as f32;
        let y_at = |y: usize| top + (oy + view.1 - y) as f32 * area.height() / view.1 as f32;
        rect(list, inset(area, -2.), FRAME);
        // Contiguous tiles of the same terrain share a single quad.
        for y in oy..oy + view.1 {
            let row = &self.doc.cells()[y * w..(y + 1) * w];
            let mut start = ox;
            while start < ox + view.0 {
                let color = self.colors[row[start] as usize];
                let mut end = start + 1;
                while end < ox + view.0 && self.colors[row[end] as usize] == color {
                    end += 1;
                }
                rect(list, Rect::new(x_at(start), y_at(y + 1), x_at(end), y_at(y)), color);
                start = end;
            }
        }
        for p in &self.starts {
            let x = left + (p.x - ox as f32) * area.width() / view.0 as f32;
            let y = area.b - (p.y - oy as f32) * area.height() / view.1 as f32;
            if area.contains(x, y) {
                let r = Rect::new(x - 5., y - 5., x + 5., y + 5.);
                rect(list, r, INK);
                rect(list, inset(r, 2.), CREAM);
            }
        }
        if let Some((x, y)) = pointed {
            let r = self.radius;
            // Outline the exact cells reached by the round or square stamp.
            for j in y.saturating_sub(r).max(oy)..=(y + r).min(oy + view.1 - 1) {
                for i in x.saturating_sub(r).max(ox)..=(x + r).min(ox + view.0 - 1) {
                    let (dx, dy) = (x.abs_diff(i), y.abs_diff(j));
                    if !self.covers(dx, dy) {
                        continue;
                    }
                    let color = if self.doc.editable(self.doc.cells()[j * w + i]) {
                        CREAM
                    } else {
                        [1., 0.34, 0.22, 1.]
                    };
                    let (l, t, r, b) = (x_at(i), y_at(j + 1), x_at(i + 1), y_at(j));
                    if i == ox || !self.covers(x.abs_diff(i - 1), dy) {
                        rect(list, Rect::new(l, t, l + 1., b), color);
                    }
                    if i + 1 == ox + view.0 || !self.covers(x.abs_diff(i + 1), dy) {
                        rect(list, Rect::new(r - 1., t, r, b), color);
                    }
                    if j == oy || !self.covers(dx, y.abs_diff(j - 1)) {
                        rect(list, Rect::new(l, b - 1., r, b), color);
                    }
                    if j + 1 == oy + view.1 || !self.covers(dx, y.abs_diff(j + 1)) {
                        rect(list, Rect::new(l, t, r, t + 1.), color);
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Exit,
    Map(usize),
    Save,
    Rename,
    Undo,
    Redo,
    Size(bool),
    Page(bool),
    Brush(u16),
}

pub struct Editor {
    root: PathBuf,
    art: EditorArt,
    maps: Vec<String>,
    current: usize,
    canvas: Option<Canvas>,
    title: String,
    editing: bool,
    replace: bool,
    status: String,
    confirm: Option<Action>,
    painted_at: Option<((i32, i32), Option<Vec2>)>,
}

impl Editor {
    pub fn open(ui: &Ui, root: &Path) -> Self {
        let mut state = Self {
            root: root.to_owned(),
            art: EditorArt::load(ui),
            maps: gamedata::list_maps(&ui.store.root),
            current: 0,
            canvas: None,
            title: String::new(),
            editing: false,
            replace: false,
            status: String::new(),
            confirm: None,
            painted_at: None,
        };
        state.load(ui, 0);
        state
    }

    fn data(&self) -> Result<Arc<aa_play::GameData>, String> {
        crate::preload::game_data(self.root.parent().ok_or("Cannot locate game directory")?).map_err(|e| e.to_string())
    }

    fn next_title(&self) -> String {
        (1..).map(|i| format!("OpenAllies_{i:02}")).find(|s| !self.exists(s)).unwrap()
    }

    fn exists(&self, name: &str) -> bool {
        self.maps.iter().any(|p| stem(p).eq_ignore_ascii_case(name))
    }

    fn load(&mut self, ui: &Ui, index: usize) {
        self.current = index;
        self.title = self.next_title();
        self.editing = false;
        let loaded = self
            .maps
            .get(index)
            .ok_or_else(|| "No scenarios found".to_owned())
            .and_then(|path| Canvas::open(self.data()?.as_ref(), ui, path, &self.art));
        match loaded {
            Ok(canvas) => {
                self.canvas = Some(canvas);
                self.status = "Paint land with the left button. Right-click to sample. Scroll over the map to zoom.".into();
            }
            Err(e) => {
                self.canvas = None;
                self.status = e;
            }
        }
    }

    fn save(&mut self, ui: &Ui) -> Result<(), String> {
        if self.exists(&self.title) {
            return Err("That map name already exists. Choose a new name.".into());
        }
        let data = self.data()?;
        let c = self.canvas.as_mut().ok_or("Choose a scenario first")?;
        c.finish_stroke();
        if !c.dirty() {
            return Err("Paint an area of land before saving.".into());
        }
        let folder = gamedata::work_depot().ok_or("No profile directory")?.join("Maps");
        let bytes = c.doc.encode()?;
        // The same loader that creates a custom battle must accept the result.
        let map = aa_play::GameMap::load_file(&self.title, bytes.clone(), &data, None).map_err(|e| e.to_string())?;
        if map.start_locations.len() != c.starts.len() {
            return Err("Start location validation failed".into());
        }
        save_as(&folder, &self.title, &bytes)?;
        c.saved = Some(c.doc.cells().to_vec());
        self.status = format!("Saved {}. Choose it in Custom Game / Scenario Map.", self.title);
        bevy::log::info!("Editor saved {}.RMP with {} edited cells", self.title, c.doc.changes());
        let source = self.maps.get(self.current).cloned();
        self.maps = gamedata::list_maps(&ui.store.root);
        self.current = self.maps.iter().position(|path| Some(path) == source.as_ref()).unwrap_or(0);
        self.title = self.next_title();
        Ok(())
    }

    fn action(&mut self, ui: &Ui, action: Action) -> bool {
        self.editing = action == Action::Rename;
        self.replace = self.editing;
        if matches!(action, Action::Exit | Action::Map(_))
            && self.canvas.as_ref().is_some_and(Canvas::dirty)
            && self.confirm != Some(action)
        {
            self.confirm = Some(action);
            self.status = "Unsaved changes. Repeat to discard them, or save a copy first.".into();
            return true;
        }
        self.confirm = None;
        match action {
            Action::Exit => return false,
            Action::Map(index) => self.load(ui, index),
            Action::Save => {
                if let Err(e) = self.save(ui) {
                    self.status = e;
                }
            }
            Action::Rename => self.status = "Type a map name. Use letters, numbers, dashes or underscores.".into(),
            _ => {
                if let Some(c) = self.canvas.as_mut() {
                    match action {
                        Action::Undo => c.history(false),
                        Action::Redo => c.history(true),
                        Action::Size(more) => {
                            c.radius = if more {
                                (c.radius + 1).min(15)
                            } else {
                                c.radius.saturating_sub(1)
                            }
                        }
                        Action::Page(down) => c.page(down),
                        Action::Brush(v) => c.select(v),
                        _ => {}
                    }
                }
            }
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn frame(
        &mut self,
        ui: &mut Ui,
        list: &mut DrawList,
        size: (i32, i32),
        input: &PointerInput,
        held: bool,
        keys: &[(KeyCode, Option<String>)],
        ctrl: bool,
    ) -> bool {
        // Keep the last draw list while idle. A large map may have thousands
        // of separate bands of terrain even after adjacent cells are merged.
        if self.painted_at == Some((size, input.pos))
            && keys.is_empty()
            && !held
            && !input.left_pressed
            && !input.left_released
            && !input.right_pressed
            && input.wheel == 0.0
        {
            return true;
        }
        self.painted_at = None;
        for (key, text) in keys {
            let action = match key {
                KeyCode::Escape if self.editing => {
                    self.editing = false;
                    None
                }
                KeyCode::Escape => Some(Action::Exit),
                KeyCode::Enter | KeyCode::NumpadEnter => Some(Action::Save),
                KeyCode::KeyS if ctrl => Some(Action::Save),
                KeyCode::KeyZ if ctrl => Some(Action::Undo),
                KeyCode::KeyY if ctrl => Some(Action::Redo),
                _ if self.editing => {
                    if ctrl && *key == KeyCode::KeyA {
                        self.replace = true;
                    } else if *key == KeyCode::Backspace {
                        if self.replace {
                            self.title.clear();
                        } else {
                            self.title.pop();
                        }
                        self.replace = false;
                    } else if let Some(t) = text {
                        for ch in t.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-') {
                            if self.replace {
                                self.title.clear();
                                self.replace = false;
                            }
                            if self.title.len() < 32 {
                                self.title.push(ch);
                            }
                        }
                    }
                    None
                }
                KeyCode::ArrowLeft if !self.maps.is_empty() => {
                    Some(Action::Map((self.current + self.maps.len() - 1) % self.maps.len()))
                }
                KeyCode::ArrowRight if !self.maps.is_empty() => Some(Action::Map((self.current + 1) % self.maps.len())),
                KeyCode::PageDown => Some(Action::Page(true)),
                KeyCode::PageUp => Some(Action::Page(false)),
                _ => None,
            };
            if let Some(a) = action
                && !self.action(ui, a)
            {
                return false;
            }
        }
        if input.left_pressed {
            self.editing = false;
        }
        let (w, h) = (size.0 as f32, size.1 as f32);
        let s = (w / 1024.).min(h / 768.);
        let l = (w - 1016. * s) * 0.5;
        let t = (h - 768. * s) * 0.5;
        let area = |x: f32, y: f32, width: f32, height: f32| {
            Rect::new(l + x * s, t + y * s, l + (x + width) * s, t + (y + height) * s)
        };
        list.commands.clear();
        list.screen = [size.0, size.1];
        list.skin = None;
        rect(list, Rect::new(0., 0., w, h), INK);
        let mut tooltip = None;
        self.art
            .background(ui, list, area(4., 7., 1008., 62.), area(652., 63., 375., 649.));
        let strings = ui.strings.clone();
        label(
            ui,
            list,
            area(18., 15., 250., 40.),
            &strings.resolve("#layer_terrain_PaintModeWidget_PaintTerrainButton_ToolTip"),
            "large",
            GOLD,
        );
        let map_name = self.maps.get(self.current).map(|v| stem(v)).unwrap_or("-");
        label(ui, list, area(326., 16., 344., 37.), map_name, "medium", CREAM);

        let mut clicked = None;
        let mut button =
            |ui: &mut Ui, list: &mut DrawList, r: Rect, text: &str, action: Action, selected: bool, enabled: bool| {
                // Both the preview texture and its name select the variation.
                let mut hit = r;
                if matches!(action, Action::Brush(_)) {
                    hit.l -= 39. * s;
                }
                let hot = enabled && input.pos.is_some_and(|p| hit.contains(p.x, p.y));
                let fill = if selected {
                    [0.31, 0.33, 0.23, 1.]
                } else if hot {
                    [0.34, 0.35, 0.31, 1.]
                } else if enabled {
                    [0.23, 0.26, 0.23, 1.]
                } else {
                    [0.16, 0.18, 0.17, 1.]
                };
                rect(list, r, fill);
                outline(list, r, if hot || selected { GOLD } else { FRAME });
                label(
                    ui,
                    list,
                    r,
                    text,
                    "small",
                    if enabled { CREAM } else { [0.58, 0.58, 0.53, 1.] },
                );
                if hot && input.left_pressed {
                    clicked = Some(action);
                }
            };
        let n = self.maps.len().max(1);
        button(
            ui,
            list,
            area(278., 18., 48., 31.),
            "Prev",
            Action::Map((self.current + n - 1) % n),
            false,
            n > 1,
        );
        button(
            ui,
            list,
            area(670., 18., 48., 31.),
            "Next",
            Action::Map((self.current + 1) % n),
            false,
            n > 1,
        );
        let back = if self.confirm == Some(Action::Exit) {
            "Discard and exit"
        } else {
            strings.get("exit_editor").unwrap_or("Exit Editor")
        };
        button(ui, list, area(800., 18., 147., 31.), back, Action::Exit, false, true);
        if let Some(c) = &mut self.canvas {
            let bounds = area(10., 80., 642., 612.);
            if input.left_pressed && input.pos.is_some_and(|p| bounds.contains(p.x, p.y)) {
                self.confirm = None;
                self.status = "Paint land with the left button. Right-click to sample. Scroll over the map to zoom.".into();
            }
            c.canvas(list, bounds, input, held);
            let dims = c.doc.dimensions();
            label(
                ui,
                list,
                area(8., 695., 644., 28.),
                &format!(
                    "{} x {} tiles     |     {} starts     |     {}x zoom     |     {} edited",
                    dims.0,
                    dims.1,
                    c.starts.len(),
                    c.zoom,
                    c.doc.changes()
                ),
                "small",
                CREAM,
            );
            let panel = area(684., 126., 312., 276.);
            if input.wheel != 0.0 && input.pos.is_some_and(|p| panel.contains(p.x, p.y)) {
                c.page(input.wheel < 0.);
            }
            label(
                ui,
                list,
                area(731., 86., 218., 33.),
                &format!(
                    "{}   {} / {}",
                    strings.resolve("#menu_panel_ItemEntry_text_3"),
                    c.first / ROWS + 1,
                    c.brushes.len().div_ceil(ROWS)
                ),
                "medium",
                GOLD,
            );
            button(
                ui,
                list,
                area(684., 86., 44., 34.),
                "Prev",
                Action::Page(false),
                false,
                c.first > 0,
            );
            button(
                ui,
                list,
                area(951., 86., 45., 34.),
                "Next",
                Action::Page(true),
                false,
                c.first + ROWS < c.brushes.len(),
            );
            for (i, &id) in c.brushes.iter().skip(c.first).take(ROWS).enumerate() {
                let y = 130. + i as f32 * 38.;
                let name = &c.doc.palette()[id as usize];
                let variation = self.art.variations.get(&name.to_ascii_lowercase());
                let title = variation.map(|v| v.name.as_str()).unwrap_or(name);
                let sample = area(685., y + 2., 30., 30.);
                rect(list, sample, c.colors[id as usize]);
                if let Some(path) = variation.and_then(|v| v.texture.as_ref()) {
                    list.commands.push(DrawCmd {
                        widget: "TerrainEditor/PreviewWindow".into(),
                        ve: String::new(),
                        kind: DrawKind::Quad(Quad {
                            texture: Some(path.clone()),
                            rect: sample,
                            uv: [0., 0., 1., 1.],
                            color: [1.; 4],
                            blend: Blend::Opaque,
                            address: Default::default(),
                            clip: None,
                            effect: 0,
                            tint: [0.; 3],
                        }),
                    });
                }
                button(
                    ui,
                    list,
                    area(723., y, 273., 34.),
                    title,
                    Action::Brush(id),
                    c.brush == id,
                    true,
                );
            }
            label(ui, list, area(684., 399., 190., 36.), &self.art.brush_label, "small", CREAM);
            let shape_group = area(770., 397., 190., 41.);
            for (i, shape) in self.art.shapes.iter().enumerate() {
                let Some(shape) = shape else { continue };
                let mut bounds = shape.bounds;
                aa_ui::layout::resolve_bounds(&mut bounds, &shape_group, s, s, false, ui.precision);
                let r = bounds.rect;
                let hot = input.pos.is_some_and(|p| r.contains(p.x, p.y));
                if hot {
                    tooltip = Some(shape.tooltip.as_str());
                    if input.left_pressed {
                        c.square = i == 1;
                    }
                }
                let active = c.square == (i == 1);
                if let Some(image) = &shape.images[active as usize] {
                    image.draw(ui, list, r, [0., 1., 1., 0.], (false, false));
                } else {
                    label(ui, list, r, if i == 0 { "O" } else { "[]" }, "small", CREAM);
                }
                if hot || active {
                    outline(list, inset(r, -1.), GOLD);
                }
            }
            button(
                ui,
                list,
                area(684., 441., 50., 34.),
                "-",
                Action::Size(false),
                false,
                c.radius > 0,
            );
            button(
                ui,
                list,
                area(946., 441., 50., 34.),
                "+",
                Action::Size(true),
                false,
                c.radius < 15,
            );
            label(
                ui,
                list,
                area(736., 440., 208., 36.),
                &format!("{}   {} x {}", self.art.size_label, c.radius * 2 + 1, c.radius * 2 + 1),
                "small",
                CREAM,
            );
            button(
                ui,
                list,
                area(684., 485., 151., 34.),
                &strings.resolve("#undo"),
                Action::Undo,
                false,
                !c.undo.is_empty(),
            );
            button(
                ui,
                list,
                area(845., 485., 151., 34.),
                &strings.resolve("#redo"),
                Action::Redo,
                false,
                !c.redo.is_empty(),
            );
            label(
                ui,
                list,
                area(684., 522., 312., 30.),
                &strings.resolve("#save_as"),
                "medium",
                GOLD,
            );
            let name = if self.editing {
                format!("{}|", self.title)
            } else {
                self.title.clone()
            };
            button(
                ui,
                list,
                area(684., 552., 312., 40.),
                &name,
                Action::Rename,
                self.editing,
                true,
            );
            button(
                ui,
                list,
                area(684., 603., 312., 48.),
                &format!("{}   /   Enter", strings.resolve("#menu_file_dialog_button_save_text")),
                Action::Save,
                true,
                c.dirty(),
            );
            label(
                ui,
                list,
                area(682., 656., 316., 34.),
                "Water and mountains are locked",
                "small",
                CREAM,
            );
        }
        let status = ui.ellipsis_text("small", tooltip.unwrap_or(&self.status), 970. * s).1;
        label(ui, list, area(4., 728., 1008., 32.), &status, "small", GOLD);
        if let Some(a) = clicked {
            return self.action(ui, a);
        }
        self.painted_at = Some((size, input.pos));
        true
    }
}

fn stem(path: &str) -> &str {
    std::path::Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
}

fn inset(r: Rect, d: f32) -> Rect {
    Rect::new(r.l + d, r.t + d, r.r - d, r.b - d)
}

fn rect(list: &mut DrawList, rect: Rect, color: Rgba) {
    list.commands.push(DrawCmd {
        widget: String::new(),
        ve: String::new(),
        kind: DrawKind::Quad(Quad {
            texture: None,
            rect,
            uv: [0., 0., 1., 1.],
            color,
            blend: Blend::Opaque,
            address: Default::default(),
            clip: None,
            effect: 0,
            tint: [0.; 3],
        }),
    });
}

fn outline(list: &mut DrawList, r: Rect, color: Rgba) {
    rect(list, Rect::new(r.l, r.t, r.r, r.t + 1.), color);
    rect(list, Rect::new(r.l, r.b - 1., r.r, r.b), color);
    rect(list, Rect::new(r.l, r.t, r.l + 1., r.b), color);
    rect(list, Rect::new(r.r - 1., r.t, r.r, r.b), color);
}

// These labels have one fixed face. Keep their text literal so a custom
// scenario's filename is never interpreted as a font or image tag.
fn label(ui: &mut Ui, list: &mut DrawList, area: Rect, text: &str, font: &str, color: Rgba) {
    let text = text.replace(['<', '>'], "");
    let spec = LabelSpec {
        font,
        rect: area,
        clip: [0.; 4],
        justify: Justify::Center,
        multiline: false,
        color,
        background: [0.; 4],
        scroll: 0.,
    };
    let drawn = ui.label_rebuild(&text, &spec);
    let Some(first) = drawn.quads.first() else {
        return;
    };
    let top = drawn.quads.iter().map(|q| q.geo[1]).fold(f32::INFINITY, f32::min);
    let bottom = drawn.quads.iter().map(|q| q.geo[3]).fold(f32::NEG_INFINITY, f32::max);
    let dy = ((area.b + area.t - top - bottom) * 0.5).round();
    let fonts = ui.ui_fonts();
    let face = fonts.font(first.font).map(|f| f.face.clone());
    let glyphs = drawn
        .quads
        .iter()
        .map(|q| GlyphQuad {
            c: q.glyph,
            face: 0,
            rect: Rect::new(q.geo[0], q.geo[1] + dy, q.geo[2], q.geo[3] + dy),
            cell: [q.geo[4], q.geo[5]],
            color: q.color,
            highlight: false,
            image: None,
        })
        .collect();
    list.commands.push(DrawCmd {
        widget: "TerrainEditor".into(),
        ve: String::new(),
        kind: DrawKind::Text(Text {
            text,
            font: font.into(),
            face: face.clone(),
            faces: vec![TextFace { ids: font.into(), face }],
            glyphs,
            rect: area,
            justify: Justify::Center,
            multiline: false,
            color,
            clip: Some(area),
        }),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires AA_GAME_ROOT with the installed editor layouts and scenarios"]
    fn installed_brush_widgets_paint_and_undo_a_stroke() {
        let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap()).join("reconstruction");
        let mut ui = Ui::new(
            aa_ui::fs::DataRoot::with_overlay(
                root.join("assets/original/Data"),
                root.join("native-game/runtime-expanded-v14/Data"),
            ),
            aa_ui::layout::Screen {
                width: 1024,
                height: 768,
            },
        );
        let mut editor = Editor::open(&ui, &root);
        let berlin = editor
            .maps
            .iter()
            .position(|p| stem(p).eq_ignore_ascii_case("(2v2)Berlin"))
            .unwrap();
        editor.load(&ui, berlin);
        assert!(editor.canvas.is_some(), "{}", editor.status);
        assert!(editor.art.header.iter().all(Option::is_some));
        assert!(editor.art.panel.iter().all(Option::is_some));
        assert!(
            editor
                .art
                .shapes
                .iter()
                .all(|s| s.as_ref().is_some_and(|v| v.images.iter().all(Option::is_some)))
        );
        assert!(editor.art.variations["temperate_grass01"].texture.is_some());

        let mut draw = DrawList::default();
        let mut click = |editor: &mut Editor, x, y| {
            for pressed in [true, false] {
                let pointer = PointerInput {
                    pos: Some(Vec2::new(x, y)),
                    left_pressed: pressed,
                    left_released: !pressed,
                    ..Default::default()
                };
                assert!(editor.frame(&mut ui, &mut draw, (1024, 768), &pointer, pressed, &[], false));
            }
        };
        click(&mut editor, 947., 419.);
        assert!(editor.canvas.as_ref().unwrap().square);
        click(&mut editor, 908., 419.);
        let canvas = editor.canvas.as_mut().unwrap();
        assert!(!canvas.square);
        let original = canvas.doc.cells().to_vec();
        canvas.line_to(20, 20);
        canvas.line_to(100, 100);
        canvas.finish_stroke();
        let changed = canvas.doc.cells().to_vec();
        assert!(canvas.dirty());
        canvas.history(false);
        assert_eq!(canvas.doc.cells(), original);
        assert!(!canvas.dirty());
        canvas.history(true);
        assert_eq!(canvas.doc.cells(), changed);
    }
}
