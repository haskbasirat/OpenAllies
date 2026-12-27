//! Scenario Editor: full-screen modal over the main menu driven by the game's
//! UI renderer (`aa-ui` draw list) and original `Data/UI/Editor/` artwork.
//!
//! Supports:
//! - Terrain variation painting (circle & square brushes)
//! - Native terrain height sculpting (Raise, Lower, Plateau, Smooth, Add Noise)
//!   with strength, slope falloff, water protection, and live chunked hillshade
//! - Water body surface level editing, waterbed depth sculpting, and water
//!   painting / draining
//! - Placed actor & start location moving, rotating, deleting, and static prop
//!   cloning with automatic ground-height snapping
//! - Unified multi-layer Undo / Redo and `.RMP` validation & saving
//!
//! In the modern interface style the page around the map is laid out by
//! `editor/modern_ui.rs` and drawn by `modern/pages/editor.rs`; tools, keys,
//! history and saving are the same.
mod art;
mod modern_ui;
mod sheet;
mod surface;
mod triggers_ui;

pub use self::sheet::{Brush, Face, Ink, Piece, Sheet, Side};

use self::{
    art::{EditorArt, Rgba},
    surface::{TerrainSurface, ViewMode},
    triggers_ui::{Px, TextEdit, TriggerArt, TriggerUiState},
};
use super::{front::PointerInput, gamedata};
use aa_editor::{
    actors::PlacementKind,
    height::{
        BrushShape, DEFAULT_MAX_SLOPE, DirtyRect, HeightBrush, HeightTool, WaterDepthBrush,
        WaterDepthTool,
    },
    terrain::{Document, EditDelta, VariationInfo, save_as},
};
use aa_ui::{
    draw::{Blend, DrawCmd, DrawKind, DrawList, GlyphQuad, Quad, Text, TextFace},
    layout::Rect,
    ui::{LabelSpec, Ui},
    ve::Justify,
};
use bevy::prelude::{KeyCode, Vec2};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const CREAM: Rgba = [0.96, 0.92, 0.79, 1.];
const GOLD: Rgba = [0.92, 0.73, 0.40, 1.];
const AQUA: Rgba = [0.42, 0.86, 0.94, 1.];
const CORAL: Rgba = [1.0, 0.34, 0.22, 1.];
const MINT: Rgba = [0.48, 0.92, 0.56, 1.];
const INK: Rgba = [0.10, 0.13, 0.13, 1.];
const FRAME: Rgba = [0.45, 0.43, 0.32, 1.];

const TERRAIN_ROWS: usize = 6;
const WATER_VAR_ROWS: usize = 3;
const ACTOR_ROWS: usize = 4;
const PROP_ROWS: usize = 6;
const HOLD_STAMP_INTERVAL: Duration = Duration::from_millis(70);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditorTab {
    Terrain,
    Water,
    Actors,
    Triggers,
    Areas,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TerrainMode {
    Paint,
    Raise,
    Lower,
    Plateau,
    Smooth,
}

impl TerrainMode {
    const ALL: [Self; 5] = [
        Self::Paint,
        Self::Raise,
        Self::Lower,
        Self::Plateau,
        Self::Smooth,
    ];

    fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or(Self::Paint)
    }

    fn index(self) -> usize {
        match self {
            Self::Paint => 0,
            Self::Raise => 1,
            Self::Lower => 2,
            Self::Plateau => 3,
            Self::Smooth => 4,
        }
    }

    fn height_tool(self) -> Option<HeightTool> {
        match self {
            Self::Paint => None,
            Self::Raise => Some(HeightTool::Raise),
            Self::Lower => Some(HeightTool::Lower),
            Self::Plateau => Some(HeightTool::Plateau),
            Self::Smooth => Some(HeightTool::Smooth),
        }
    }

    fn fallback_icon(self) -> &'static str {
        match self {
            Self::Paint => "P",
            Self::Raise => "^",
            Self::Lower => "v",
            Self::Plateau => "=",
            Self::Smooth => "~",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaterMode {
    Level,
    Deepen,
    Shallow,
    Smooth,
    FlattenDepth,
    Paint,
    Drain,
}

impl WaterMode {
    fn depth_tool(self) -> Option<WaterDepthTool> {
        match self {
            Self::Deepen => Some(WaterDepthTool::Deepen),
            Self::Shallow => Some(WaterDepthTool::Shallow),
            Self::Smooth => Some(WaterDepthTool::Smooth),
            Self::FlattenDepth => Some(WaterDepthTool::Flatten),
            Self::Level | Self::Paint | Self::Drain => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActorMode {
    SelectMove,
    PlaceProp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActorFilter {
    Starts,
    Structures,
    Props,
}

struct Canvas {
    doc: Document,
    surface: TerrainSurface,
    colors: Vec<Rgba>,
    brushes: Vec<u16>,
    water_brushes: Vec<u16>,
    brush: u16,
    water_brush: Option<u16>,
    first: usize,
    water_first: usize,
    radius: usize,
    square: bool,
    // Terrain / Height controls
    tab: EditorTab,
    terrain_mode: TerrainMode,
    view_mode: ViewMode,
    strength: f32,
    slope_falloff: f32,
    target_height: f32,
    plateau_locked: bool,
    protect_water: bool,
    noise_seed: u32,
    // Water controls
    water_mode: WaterMode,
    selected_water_area: Option<u8>,
    target_water_depth: f32,
    // Actor controls
    actor_mode: ActorMode,
    actor_filter: ActorFilter,
    actor_first: usize,
    selected_actor: Option<usize>,
    dragging_actor: bool,
    prop_templates: Vec<(usize, String)>,
    selected_prop_template: usize,
    prop_first: usize,
    place_yaw: f32,
    // History & stroke tracking
    undo: Vec<EditDelta>,
    redo: Vec<EditDelta>,
    painting: Option<(usize, usize)>,
    stroke: EditDelta,
    last_stamp: Option<Instant>,
    saved_fingerprint: Option<u64>,
    // Triggers & Areas layers
    trig: TriggerUiState,
    text_edit: Option<TextEdit>,
    /// A map click on the Triggers layer while a Select button waits.
    pick_click: Option<(f32, f32)>,
    selected_area: Option<usize>,
    area_first: usize,
    dragging_area: bool,
    area_grab: (f32, f32),
    /// The referenced area a second Delete removes anyway.
    area_force_delete: Option<usize>,
    // Viewport camera
    zoom: usize,
    origin: (usize, usize),
    hover_tile: Option<(usize, usize)>,
    /// The game's names of the placed things, by their ids in lower case.
    names: HashMap<String, String>,
}

impl Canvas {
    fn open(data: &aa_play::GameData, ui: &Ui, path: &str, art: &EditorArt) -> Result<Self, String> {
        let bytes = gamedata::read_resource(&ui.store.root, path).ok_or("Cannot read scenario")?;
        let doc = Document::open_with(bytes.clone(), |id| match data.terrain.find(id) {
            Some(def) if def.native_type == 1 => VariationInfo::mountain(def.max_slope, def.noise),
            Some(def) if def.native_type == 2 => {
                let max_depth = art
                    .variations
                    .get(&id.to_ascii_lowercase())
                    .map_or(3.0, |v| v.max_depth);
                VariationInfo::water(def.land, def.max_slope, max_depth)
            }
            Some(def) if def.land && !def.water => VariationInfo::land(),
            _ => VariationInfo::impassable(),
        })?;
        // Validate the source map loads cleanly through the game loader.
        let _map =
            aa_play::GameMap::load_file(stem(path), bytes, data, None).map_err(|e| e.to_string())?;

        // Use land variations present in this scenario's tiles.
        let mut brushes: Vec<_> = doc
            .cells()
            .iter()
            .copied()
            .filter(|&v| doc.editable(v))
            .collect();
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

        // Water variations present in this scenario's palette (for Paint Water mode).
        let mut water_brushes: Vec<u16> = (0..doc.palette().len() as u16)
            .filter(|&v| doc.water_editable(v))
            .collect();
        water_brushes.sort_by_key(|&v| doc.palette()[v as usize].to_ascii_lowercase());
        let water_brush = water_brushes
            .iter()
            .copied()
            .find(|&v| doc.palette()[v as usize].contains("river"))
            .or_else(|| water_brushes.first().copied());

        let colors: Vec<Rgba> = doc
            .palette()
            .iter()
            .map(|name| {
                art.variations
                    .get(&name.to_ascii_lowercase())
                    .and_then(|v| v.color)
                    .unwrap_or([0.5, 0.5, 0.5, 1.0])
            })
            .collect();

        let surface = TerrainSurface::new(&doc, &colors);
        let default_height = doc.base_height().map_or(2.0, |b| b.default_height);
        let selected_water_area = doc.water_areas().first().map(|a| a.area_id);
        let prop_templates = doc
            .actors()
            .map(|a| a.clone_templates())
            .unwrap_or_default();

        let mut ids: Vec<String> = doc
            .actors()
            .map(|a| a.records().iter().map(|r| r.thing_id.to_ascii_lowercase()).collect())
            .unwrap_or_default();
        ids.sort_unstable();
        ids.dedup();
        let names = ids
            .into_iter()
            .filter_map(|id| {
                let name = ui.strings.resolve(&data.def(data.find(&id)?).name);
                (!name.trim().is_empty()).then_some((id, name))
            })
            .collect();

        let mut canvas = Self {
            doc,
            surface,
            colors,
            brushes,
            water_brushes,
            brush,
            water_brush,
            first: 0,
            water_first: 0,
            radius: 3,
            square: false,
            tab: EditorTab::Terrain,
            terrain_mode: TerrainMode::Paint,
            view_mode: ViewMode::Shaded,
            strength: 0.5,
            slope_falloff: 16.0,
            target_height: default_height,
            plateau_locked: false,
            protect_water: true,
            noise_seed: 1,
            water_mode: WaterMode::Level,
            selected_water_area,
            target_water_depth: 2.5,
            actor_mode: ActorMode::SelectMove,
            actor_filter: ActorFilter::Starts,
            actor_first: 0,
            selected_actor: None,
            dragging_actor: false,
            prop_templates,
            selected_prop_template: 0,
            prop_first: 0,
            place_yaw: -std::f32::consts::FRAC_PI_2,
            undo: Vec::new(),
            redo: Vec::new(),
            painting: None,
            stroke: EditDelta::default(),
            last_stamp: None,
            saved_fingerprint: None,
            trig: TriggerUiState::default(),
            text_edit: None,
            pick_click: None,
            selected_area: None,
            area_first: 0,
            dragging_area: false,
            area_grab: (0., 0.),
            area_force_delete: None,
            zoom: 1,
            origin: (0, 0),
            hover_tile: None,
            names,
        };
        canvas.select(brush);
        Ok(canvas)
    }

    fn dirty(&self) -> bool {
        self.doc.changes() != 0 && self.saved_fingerprint != Some(self.doc.state_fingerprint())
    }

    fn brush_shape(&self) -> BrushShape {
        if self.square {
            BrushShape::Square
        } else {
            BrushShape::Circle
        }
    }

    fn select(&mut self, brush: u16) {
        if let Some(i) = self.brushes.iter().position(|&v| v == brush) {
            self.brush = brush;
            if !(self.first..self.first + TERRAIN_ROWS).contains(&i) {
                self.first = (i / TERRAIN_ROWS) * TERRAIN_ROWS;
            }
        }
    }

    fn page(&mut self, down: bool) {
        if self.brushes.is_empty() {
            return;
        }
        self.first = if down {
            (self.first + TERRAIN_ROWS).min(((self.brushes.len() - 1) / TERRAIN_ROWS) * TERRAIN_ROWS)
        } else {
            self.first.saturating_sub(TERRAIN_ROWS)
        };
    }

    fn page_water_brushes(&mut self, down: bool) {
        if self.water_brushes.is_empty() {
            return;
        }
        self.water_first = if down {
            (self.water_first + WATER_VAR_ROWS)
                .min(((self.water_brushes.len() - 1) / WATER_VAR_ROWS) * WATER_VAR_ROWS)
        } else {
            self.water_first.saturating_sub(WATER_VAR_ROWS)
        };
    }

    fn filtered_actors(&self) -> Vec<usize> {
        let Some(actors) = self.doc.actors() else {
            return Vec::new();
        };
        actors
            .records()
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                if r.deleted || r.thing_id.eq_ignore_ascii_case("placeholder_corpsunpacked") {
                    return false;
                }
                match self.actor_filter {
                    ActorFilter::Starts => r.kind() == PlacementKind::StartLocation,
                    ActorFilter::Structures => r.kind() == PlacementKind::Actor,
                    ActorFilter::Props => {
                        matches!(r.kind(), PlacementKind::StaticObject | PlacementKind::DynamicDoodad)
                    }
                }
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn covers(&self, dx: usize, dy: usize) -> bool {
        if self.square {
            dx.max(dy) <= self.radius
        } else {
            dx * dx + dy * dy <= self.radius * self.radius
        }
    }

    fn height_brush(&self, tool: HeightTool) -> HeightBrush {
        HeightBrush {
            tool,
            shape: self.brush_shape(),
            radius: self.radius,
            strength: self.strength,
            slope_falloff: self.slope_falloff,
            target_height: self.target_height,
            protect_water: self.protect_water,
            max_slope: DEFAULT_MAX_SLOPE,
        }
    }

    fn water_depth_brush(&self, tool: WaterDepthTool) -> WaterDepthBrush {
        WaterDepthBrush {
            tool,
            shape: self.brush_shape(),
            radius: self.radius,
            strength: self.strength,
            target_depth: self.target_water_depth,
        }
    }

    fn commit_instant_delta(&mut self, delta: EditDelta, dirty: Option<DirtyRect>) {
        if delta.is_empty() {
            return;
        }
        if let Some(d) = dirty {
            self.surface.mark_dirty(d);
            self.surface.rebuild_dirty(&self.doc, &self.colors);
        }
        self.redo.clear();
        self.undo.push(delta);
        if self.undo.len() > 64 {
            self.undo.remove(0);
        }
        self.refresh_water_selection();
    }

    fn refresh_water_selection(&mut self) {
        let areas = self.doc.water_areas();
        if let Some(sel) = self.selected_water_area {
            if !areas.iter().any(|a| a.area_id == sel) {
                self.selected_water_area = areas.first().map(|a| a.area_id);
            }
        } else {
            self.selected_water_area = areas.first().map(|a| a.area_id);
        }
    }

    fn stamp(&mut self, x: usize, y: usize) {
        let (w, h) = self.doc.dimensions();
        match self.tab {
            EditorTab::Terrain => match self.terrain_mode {
                TerrainMode::Paint => {
                    let r = self.radius;
                    let mut delta = EditDelta::default();
                    let mut dirty: Option<DirtyRect> = None;
                    for j in y.saturating_sub(r)..=(y + r).min(h - 1) {
                        for i in x.saturating_sub(r)..=(x + r).min(w - 1) {
                            if self.covers(x.abs_diff(i), y.abs_diff(j)) {
                                let idx = j * w + i;
                                if let Some(prev) = self.doc.paint(idx, self.brush) {
                                    delta.tiles.push((idx, prev));
                                    match &mut dirty {
                                        Some(d) => d.include(i, j),
                                        None => dirty = Some(DirtyRect::single(i, j)),
                                    }
                                }
                            }
                        }
                    }
                    if let Some(d) = dirty {
                        self.surface.mark_dirty(d);
                        self.surface.rebuild_dirty(&self.doc, &self.colors);
                    }
                    self.stroke.merge(delta);
                }
                mode => {
                    if let Some(tool) = mode.height_tool() {
                        let brush = self.height_brush(tool);
                        let (delta, dirty) = self.doc.apply_height_brush(x, y, &brush);
                        if let Some(d) = dirty {
                            self.surface.mark_dirty(d);
                            self.surface.rebuild_dirty(&self.doc, &self.colors);
                        }
                        self.stroke.merge(delta);
                    }
                }
            },
            EditorTab::Water => match self.water_mode {
                WaterMode::Level => {
                    let area = self.doc.tile_water_area(x, y);
                    if area != 0 {
                        self.selected_water_area = Some(area);
                    }
                }
                WaterMode::Paint => {
                    if let Some(wb) = self.water_brush {
                        let (delta, dirty) = self.doc.paint_water_brush(
                            x,
                            y,
                            wb,
                            self.brush_shape(),
                            self.radius,
                            self.target_water_depth,
                            None,
                        );
                        if let Some(d) = dirty {
                            self.surface.mark_dirty(d);
                            self.surface.rebuild_dirty(&self.doc, &self.colors);
                        }
                        self.stroke.merge(delta);
                        let area = self.doc.tile_water_area(x, y);
                        if area != 0 {
                            self.selected_water_area = Some(area);
                        }
                    }
                }
                WaterMode::Drain => {
                    let (delta, dirty) = self.doc.drain_water_brush(
                        x,
                        y,
                        self.brush,
                        self.brush_shape(),
                        self.radius,
                    );
                    if let Some(d) = dirty {
                        self.surface.mark_dirty(d);
                        self.surface.rebuild_dirty(&self.doc, &self.colors);
                    }
                    self.stroke.merge(delta);
                    self.refresh_water_selection();
                }
                mode => {
                    if let Some(tool) = mode.depth_tool() {
                        let brush = self.water_depth_brush(tool);
                        let (delta, dirty) = self.doc.apply_water_depth_brush(x, y, &brush);
                        if let Some(d) = dirty {
                            self.surface.mark_dirty(d);
                            self.surface.rebuild_dirty(&self.doc, &self.colors);
                        }
                        self.stroke.merge(delta);
                    }
                }
            },
            EditorTab::Actors | EditorTab::Triggers | EditorTab::Areas => {}
        }
    }

    fn line_to(&mut self, x: usize, y: usize) {
        let first_press = self.painting.is_none();
        if first_press
            && self.tab == EditorTab::Terrain
            && self.terrain_mode == TerrainMode::Plateau
            && !self.plateau_locked
        {
            self.target_height = self.doc.tile_ground_height(x, y);
        }
        let (u, v) = self.painting.unwrap_or((x, y));
        let same_cell = !first_press && u == x && v == y;
        let continuous_height = (self.tab == EditorTab::Terrain
            && matches!(
                self.terrain_mode,
                TerrainMode::Raise | TerrainMode::Lower | TerrainMode::Smooth
            ))
            || (self.tab == EditorTab::Water
                && matches!(
                    self.water_mode,
                    WaterMode::Deepen | WaterMode::Shallow | WaterMode::Smooth
                ));
        if same_cell {
            if !continuous_height {
                return;
            }
            if let Some(last) = self.last_stamp
                && last.elapsed() < HOLD_STAMP_INTERVAL
            {
                return;
            }
            self.stamp(x, y);
            self.last_stamp = Some(Instant::now());
            return;
        }
        let steps = x.abs_diff(u).max(y.abs_diff(v)).max(1);
        for i in 1..=steps {
            let at = |a: usize, b: usize| (a * (steps - i) + b * i + steps / 2) / steps;
            self.stamp(at(u, x), at(v, y));
        }
        self.painting = Some((x, y));
        self.last_stamp = Some(Instant::now());
    }

    fn finish_stroke(&mut self) {
        self.painting = None;
        self.dragging_actor = false;
        self.dragging_area = false;
        self.last_stamp = None;
        if self.stroke.is_empty() {
            return;
        }
        self.redo.clear();
        self.undo.push(std::mem::take(&mut self.stroke));
        if self.undo.len() > 64 {
            self.undo.remove(0);
        }
        self.refresh_water_selection();
    }

    fn history(&mut self, redo: bool) {
        self.finish_stroke();
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(mut delta) = from.pop() {
            if let Some(dirty) = self.doc.apply_delta(&mut delta) {
                self.surface.mark_dirty(dirty);
                self.surface.rebuild_dirty(&self.doc, &self.colors);
            }
            to.push(delta);
            self.refresh_water_selection();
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
        let anchor = |p: usize, o: usize, from: usize, to: usize, bound: usize| {
            p.saturating_sub((p - o) * to / from).min(bound - to)
        };
        self.origin = (
            anchor(cell.0, self.origin.0, before.0, after.0, w),
            anchor(cell.1, self.origin.1, before.1, after.1, h),
        );
    }

    fn pan(&mut self, dx: isize, dy: isize) {
        if self.zoom <= 1 {
            return;
        }
        let (w, h) = self.doc.dimensions();
        let view = self.view();
        let step = (view.0 / 6).max(4) as isize;
        let nx = (self.origin.0 as isize + dx * step).clamp(0, (w - view.0) as isize) as usize;
        let ny = (self.origin.1 as isize + dy * step).clamp(0, (h - view.1) as isize) as usize;
        self.origin = (nx, ny);
    }

    fn center_on_tile(&mut self, tx: usize, ty: usize) {
        let (w, h) = self.doc.dimensions();
        let view = self.view();
        self.origin = (
            tx.saturating_sub(view.0 / 2).min(w - view.0),
            ty.saturating_sub(view.1 / 2).min(h - view.1),
        );
    }

    fn pick_actor_near(&self, wx: f32, wy: f32, max_dist_m: f32) -> Option<usize> {
        let mut best: Option<(u8, f32, usize)> = None;
        for (idx, rec) in self.doc.active_placements() {
            if rec.thing_id.eq_ignore_ascii_case("placeholder_corpsunpacked") {
                continue;
            }
            let kind = rec.kind();
            let visible = match self.actor_filter {
                ActorFilter::Starts => matches!(kind, PlacementKind::StartLocation | PlacementKind::Actor),
                ActorFilter::Structures => matches!(kind, PlacementKind::StartLocation | PlacementKind::Actor),
                ActorFilter::Props => true,
            };
            if !visible {
                continue;
            }
            let p = rec.position();
            let d = (p[0] - wx).hypot(p[1] - wy);
            if d > max_dist_m {
                continue;
            }
            let priority = match kind {
                PlacementKind::StartLocation => 0,
                PlacementKind::Actor => 1,
                PlacementKind::StaticObject => 2,
                PlacementKind::DynamicDoodad => 3,
            };
            if best.is_none_or(|(bp, bd, _)| (priority, d) < (bp, bd)) {
                best = Some((priority, d, idx));
            }
        }
        best.map(|(_, _, idx)| idx)
    }

    /// Where the map lies within `bounds`: as large as fits, in the middle.
    fn area_in(&self, bounds: Rect) -> Rect {
        let (w, h) = self.doc.dimensions();
        let unit = (bounds.width() / w as f32).min(bounds.height() / h as f32);
        let left = bounds.l + (bounds.width() - w as f32 * unit) * 0.5;
        let top = bounds.t + (bounds.height() - h as f32 * unit) * 0.5;
        Rect::new(left, top, left + w as f32 * unit, top + h as f32 * unit)
    }

    /// The map: what the pointer does to it, and its picture. `marks` adds the
    /// frame, the placed things and the brush of the legacy look.
    fn canvas(
        &mut self,
        list: &mut DrawList,
        bounds: Rect,
        mouse: &PointerInput,
        held: bool,
        status: &mut String,
        marks: bool,
    ) {
        let (w, _) = self.doc.dimensions();
        let cell_size = self.doc.tile_size();
        let area = self.area_in(bounds);
        let (left, top) = (area.l, area.t);
        let hover = |view: (usize, usize), origin: (usize, usize)| {
            mouse.pos.filter(|p| area.contains(p.x, p.y)).map(|p| {
                let fx = ((p.x - left) / area.width() * view.0 as f32).clamp(0.0, view.0 as f32 - 0.001);
                let fy = ((p.y - top) / area.height() * view.1 as f32).clamp(0.0, view.1 as f32 - 0.001);
                let tx = origin.0 + (fx as usize).min(view.0 - 1);
                let ty = origin.1 + view.1 - 1 - (fy as usize).min(view.1 - 1);
                let wx = (origin.0 as f32 + fx) * cell_size;
                let wy = (origin.1 as f32 + view.1 as f32 - fy) * cell_size;
                (tx, ty, wx, wy)
            })
        };

        if let Some((tx, ty, _, _)) = hover(self.view(), self.origin)
            && mouse.wheel != 0.0
        {
            self.zoom_at((tx, ty), mouse.wheel > 0.);
        }

        let view = self.view();
        let (ox, oy) = self.origin;
        let pointed = hover(view, self.origin);
        self.hover_tile = pointed.map(|(x, y, _, _)| (x, y));

        if let Some((x, y, wx, wy)) = pointed {
            if mouse.right_pressed && !held {
                match self.tab {
                    EditorTab::Terrain => match self.terrain_mode {
                        TerrainMode::Paint => {
                            self.select(self.doc.cells()[y * w + x]);
                        }
                        _ => {
                            self.target_height = self.doc.tile_ground_height(x, y);
                            self.plateau_locked = true;
                            *status = format!(
                                "Sampled target elevation: {:+.2} m (locked for Plateau).",
                                self.target_height
                            );
                        }
                    },
                    EditorTab::Water => {
                        let a = self.doc.tile_water_area(x, y);
                        if a != 0 {
                            self.selected_water_area = Some(a);
                            *status = format!("Selected water area #{a}.");
                        }
                    }
                    EditorTab::Actors => {
                        self.selected_actor = None;
                    }
                    EditorTab::Triggers => {
                        if self.trig.pick.take().is_some() {
                            *status = "Selection cancelled.".into();
                        }
                    }
                    EditorTab::Areas => {
                        self.selected_area = None;
                    }
                }
            }

            if self.tab == EditorTab::Triggers {
                if mouse.left_pressed && self.trig.pick.is_some() {
                    self.pick_click = Some((wx, wy));
                }
            } else if self.tab == EditorTab::Areas {
                let near = (10.0 / area.width()) * (view.0 as f32) * cell_size;
                self.areas_pointer(wx, wy, mouse, held, near.max(cell_size * 2.0), status);
            } else if self.tab == EditorTab::Actors {
                match self.actor_mode {
                    ActorMode::SelectMove => {
                        if mouse.left_pressed {
                            let hit_m = (10.0 / area.width()) * (view.0 as f32) * cell_size;
                            if let Some(hit) = self.pick_actor_near(wx, wy, hit_m.max(cell_size * 2.0))
                            {
                                self.selected_actor = Some(hit);
                                self.dragging_actor = true;
                                if let Some(r) = self.doc.actors().and_then(|a| a.get(hit)) {
                                    *status = format!(
                                        "Selected {}. Drag to move, Q/E to rotate.",
                                        r.thing_id
                                    );
                                }
                            } else if let Some(sel) = self.selected_actor {
                                let d = self.doc.move_placement(sel, wx, wy);
                                self.stroke.merge(d);
                                self.dragging_actor = true;
                            }
                        } else if self.dragging_actor
                            && (held || mouse.left_released)
                            && let Some(sel) = self.selected_actor
                        {
                            let d = self.doc.move_placement(sel, wx, wy);
                            self.stroke.merge(d);
                        }
                    }
                    ActorMode::PlaceProp => {
                        if mouse.left_pressed
                            && let Some(&(tpl_idx, ref name)) =
                                self.prop_templates.get(self.selected_prop_template)
                        {
                            let name = name.clone();
                            match self.doc.clone_placement(tpl_idx, wx, wy, self.place_yaw) {
                                Ok((new_idx, delta)) => {
                                    self.selected_actor = Some(new_idx);
                                    self.commit_instant_delta(delta, None);
                                    *status = format!("Placed {name} at ({wx:.0}, {wy:.0}).");
                                }
                                Err(e) => *status = e,
                            }
                        }
                    }
                }
            } else if mouse.left_pressed
                || (self.painting.is_some() && (held || mouse.left_released))
            {
                self.line_to(x, y);
            }
        }
        if !held || pointed.is_none() {
            self.finish_stroke();
        }

        // Flush any pending chunk/normal rebuilds before drawing.
        self.surface.rebuild_dirty(&self.doc, &self.colors);

        let x_at = |x: usize| left + (x - ox) as f32 * area.width() / view.0 as f32;
        let y_at = |y: usize| top + (oy + view.1 - y) as f32 * area.height() / view.1 as f32;
        let world_to_screen = |wx: f32, wy: f32| {
            (
                left + (wx / cell_size - ox as f32) * area.width() / view.0 as f32,
                area.b - (wy / cell_size - oy as f32) * area.height() / view.1 as f32,
            )
        };

        if marks {
            rect(list, inset(area, -2.), FRAME);
        }
        let hl_area = (self.tab == EditorTab::Water || self.view_mode == ViewMode::Water)
            .then_some(self.selected_water_area)
            .flatten();
        self.surface
            .draw(list, self.view_mode, area, self.origin, view, hl_area, &self.doc);
        if !marks {
            return;
        }

        // Draw placed actors & start locations.
        let show_actors = self.tab == EditorTab::Actors;
        for (idx, rec) in self.doc.active_placements() {
            if rec.thing_id.eq_ignore_ascii_case("placeholder_corpsunpacked") {
                continue;
            }
            let kind = rec.kind();
            if !show_actors && kind != PlacementKind::StartLocation {
                continue;
            }
            if show_actors
                && self.actor_filter != ActorFilter::Props
                && matches!(kind, PlacementKind::StaticObject | PlacementKind::DynamicDoodad)
                && self.selected_actor != Some(idx)
            {
                continue;
            }
            let p = rec.position();
            let (sx, sy) = world_to_screen(p[0], p[1]);
            if !area.contains(sx, sy) {
                continue;
            }
            let selected = self.selected_actor == Some(idx);
            match kind {
                PlacementKind::StartLocation => {
                    let half = if selected { 7. } else { 5. };
                    let r = Rect::new(sx - half, sy - half, sx + half, sy + half);
                    rect(list, r, if selected { GOLD } else { INK });
                    rect(list, inset(r, 2.), CREAM);
                }
                PlacementKind::Actor => {
                    let half = if selected { 5.5 } else { 3.5 };
                    let r = Rect::new(sx - half, sy - half, sx + half, sy + half);
                    rect(list, r, INK);
                    rect(list, inset(r, 1.), if selected { GOLD } else { [0.85, 0.62, 0.30, 1.] });
                }
                PlacementKind::StaticObject | PlacementKind::DynamicDoodad => {
                    let half = if selected { 4.5 } else { 2.0 };
                    let r = Rect::new(sx - half, sy - half, sx + half, sy + half);
                    rect(list, r, if selected { MINT } else { [0.55, 0.85, 0.55, 1.] });
                }
            }
            if selected {
                let ring = Rect::new(sx - 9., sy - 9., sx + 9., sy + 9.);
                outline(list, ring, GOLD);
                // Facing direction tick (native +Y points up on canvas).
                let yaw = rec.yaw();
                let fx = sx + yaw.cos() * 12.0;
                let fy = sy - yaw.sin() * 12.0;
                let dot = Rect::new(fx - 2., fy - 2., fx + 2., fy + 2.);
                rect(list, dot, GOLD);
            }
        }

        // Map areas, cameras and the referenced trigger parameter.
        if matches!(self.tab, EditorTab::Triggers | EditorTab::Areas) {
            self.draw_overlay(list, area, &world_to_screen);
        }

        // Brush / cursor footprint overlay.
        if let Some((x, y, _, _)) = pointed {
            if self.tab == EditorTab::Actors {
                if self.actor_mode == ActorMode::PlaceProp {
                    let (cx, cy) = (x_at(x) + 0.5 * (x_at(x + 1) - x_at(x)), y_at(y) - 0.5 * (y_at(y) - y_at(y + 1)));
                    let r = Rect::new(cx - 6., cy - 6., cx + 6., cy + 6.);
                    outline(list, r, MINT);
                }
            } else if self.tab == EditorTab::Triggers && self.trig.pick.is_some() {
                let (cx, cy) = (x_at(x) + 0.5 * (x_at(x + 1) - x_at(x)), y_at(y) - 0.5 * (y_at(y) - y_at(y + 1)));
                rect(list, Rect::new(cx - 7., cy - 1., cx + 7., cy + 1.), GOLD);
                rect(list, Rect::new(cx - 1., cy - 7., cx + 1., cy + 7.), GOLD);
            } else if matches!(self.tab, EditorTab::Terrain | EditorTab::Water)
                && !(self.tab == EditorTab::Water && self.water_mode == WaterMode::Level)
            {
                let r = self.radius;
                for j in y.saturating_sub(r).max(oy)..=(y + r).min(oy + view.1 - 1) {
                    for i in x.saturating_sub(r).max(ox)..=(x + r).min(ox + view.0 - 1) {
                        let (dx, dy) = (x.abs_diff(i), y.abs_diff(j));
                        if !self.covers(dx, dy) {
                            continue;
                        }
                        let cell_var = self.doc.cells()[j * w + i];
                        let info = self.doc.variation_info(cell_var);
                        let color = match self.tab {
                            EditorTab::Terrain if self.terrain_mode == TerrainMode::Paint => {
                                if self.doc.editable(cell_var) { CREAM } else { CORAL }
                            }
                            EditorTab::Terrain => {
                                if self.protect_water && info.is_water() { AQUA } else { GOLD }
                            }
                            EditorTab::Water => match self.water_mode {
                                WaterMode::Paint => {
                                    if info.is_mountain() { CORAL } else { AQUA }
                                }
                                WaterMode::Drain => {
                                    if info.is_water() { MINT } else { FRAME }
                                }
                                _ => {
                                    if info.is_water() { AQUA } else { FRAME }
                                }
                            },
                            EditorTab::Actors | EditorTab::Triggers | EditorTab::Areas => CREAM,
                        };
                        let (l, t, rr, b) = (x_at(i), y_at(j + 1), x_at(i + 1), y_at(j));
                        if i == ox || !self.covers(x.abs_diff(i - 1), dy) {
                            rect(list, Rect::new(l, t, l + 1., b), color);
                        }
                        if i + 1 == ox + view.0 || !self.covers(x.abs_diff(i + 1), dy) {
                            rect(list, Rect::new(rr - 1., t, rr, b), color);
                        }
                        if j == oy || !self.covers(dx, y.abs_diff(j - 1)) {
                            rect(list, Rect::new(l, b - 1., rr, b), color);
                        }
                        if j + 1 == oy + view.1 || !self.covers(dx, y.abs_diff(j + 1)) {
                            rect(list, Rect::new(l, t, rr, t + 1.), color);
                        }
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
    Tab(EditorTab),
    CycleView,
    CycleSun,
    ValidateScenario,
    TerrainMode(TerrainMode),
    WaterMode(WaterMode),
    WaterAreaStep(bool),
    WaterLevelNudge(f32),
    WaterDepthStep(bool),
    WaterBrush(u16),
    WaterBrushPage(bool),
    Strength(bool),
    Slope(bool),
    TargetHeight(bool),
    TogglePlateauLock,
    ToggleProtectWater,
    AddNoise,
    ActorMode(ActorMode),
    ActorFilter(ActorFilter),
    ActorPage(bool),
    SelectActor(usize),
    RotateActor(bool),
    DeleteActor,
    PropPage(bool),
    SelectProp(usize),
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
    trig_art: TriggerArt,
    maps: Vec<String>,
    current: usize,
    canvas: Option<Canvas>,
    title: String,
    editing: bool,
    replace: bool,
    status: String,
    confirm: Option<Action>,
    painted_at: Option<((i32, i32), Option<Vec2>)>,
    /// The modern interface style, and what its page holds besides.
    modern: modern_ui::Modern,
}

impl Editor {
    pub fn open(ui: &Ui, root: &Path) -> Self {
        let mut state = Self {
            root: root.to_owned(),
            art: EditorArt::load(ui),
            trig_art: TriggerArt::load(ui),
            maps: gamedata::list_maps(&ui.store.root),
            current: 0,
            canvas: None,
            title: String::new(),
            editing: false,
            replace: false,
            status: String::new(),
            confirm: None,
            painted_at: None,
            modern: modern_ui::Modern::default(),
        };
        state.load(ui, 0);
        state
    }

    fn data(&self) -> Result<Arc<aa_play::GameData>, String> {
        crate::preload::game_data(self.root.parent().ok_or("Cannot locate game directory")?)
            .map_err(|e| e.to_string())
    }

    fn next_title(&self) -> String {
        (1..)
            .map(|i| format!("OpenAllies_{i:02}"))
            .find(|s| !self.exists(s))
            .unwrap()
    }

    fn exists(&self, name: &str) -> bool {
        self.maps
            .iter()
            .any(|p| stem(p).eq_ignore_ascii_case(name))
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
                self.status = "Terrain, Height, Water, Actors, Triggers & Areas ready. Left-drag to edit, right-click to sample, scroll to zoom.".into();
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
            return Err("Make an edit before saving a new scenario.".into());
        }
        let validation = c.doc.validate();
        if let Some(first_err) = validation.errors().next() {
            return Err(format!("Cannot save ({}): {}", first_err.category, first_err.message));
        }
        let folder = gamedata::work_depot()
            .ok_or("No profile directory")?
            .join("Maps");
        let bytes = c.doc.encode()?;
        // The same loader that creates a custom battle must accept the result.
        let map = aa_play::GameMap::load_file(&self.title, bytes.clone(), &data, None)
            .map_err(|e| e.to_string())?;
        if map.start_locations.len() != c.doc.start_locations().len() {
            return Err("Start location validation failed".into());
        }
        save_as(&folder, &self.title, &bytes)?;
        c.saved_fingerprint = Some(c.doc.state_fingerprint());
        let warnings = validation.warning_count();
        self.status = if warnings == 0 {
            format!("Saved {}. Choose it in Custom Game / Scenario Map.", self.title)
        } else {
            format!(
                "Saved {} ({warnings} warning{}). Choose it in Custom Game / Scenario Map.",
                self.title,
                if warnings == 1 { "" } else { "s" }
            )
        };
        bevy::log::info!(
            "Editor saved {}.RMP ({} total edits: {} terrain, {} height, {} actors, {} triggers, {} areas)",
            self.title,
            c.doc.changes(),
            c.doc.terrain_changes(),
            c.doc.height_changes(),
            c.doc.actor_changes(),
            c.doc.trigger_changes(),
            c.doc.areas().len()
        );
        let source = self.maps.get(self.current).cloned();
        self.maps = gamedata::list_maps(&ui.store.root);
        self.current = self
            .maps
            .iter()
            .position(|path| Some(path) == source.as_ref())
            .unwrap_or(0);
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
            Action::Rename => {
                self.status = "Type a map name. Use letters, numbers, dashes or underscores.".into();
            }
            _ => {
                if let Some(c) = self.canvas.as_mut() {
                    match action {
                        Action::Tab(tab) => {
                            c.finish_stroke();
                            c.tab = tab;
                            self.status = match tab {
                                EditorTab::Terrain => "Terrain layer: paint land or sculpt heights (Raise, Lower, Plateau, Smooth).".into(),
                                EditorTab::Water => "Water layer: adjust water surface levels, deepen/shallow waterbeds, or paint/drain water.".into(),
                                EditorTab::Actors => "Actors layer: select & drag starts/structures, rotate with Q/E, or place props.".into(),
                                EditorTab::Triggers => "Triggers layer: pick a trigger, add events, conditions and effects, then set their parameters.".into(),
                                EditorTab::Areas => "Areas layer: create box or circle areas, drag them on the map, Q/E rotate.".into(),
                            };
                        }
                        Action::CycleView => {
                            c.view_mode = c.view_mode.next();
                            self.status = format!("Switched viewport to {}.", c.view_mode.label());
                        }
                        Action::CycleSun => {
                            if let Some(sun) = c.doc.sun() {
                                let next = sun.preset_guess().next();
                                match c.doc.set_sun_preset(next) {
                                    Ok(d) => {
                                        c.commit_instant_delta(d, None);
                                        self.status = format!(
                                            "Scenario lighting set to {} (Ctrl+Z to undo).",
                                            next.label()
                                        );
                                    }
                                    Err(e) => self.status = e,
                                }
                            } else {
                                self.status = "This map has no SUN lighting chunk.".into();
                            }
                        }
                        Action::ValidateScenario => {
                            let report = c.doc.validate();
                            if let Some(first) = report.errors().next().or_else(|| report.warnings().next()) {
                                self.status = format!(
                                    "{} First [{}]: {}",
                                    report.summary(),
                                    first.category,
                                    first.message
                                );
                            } else {
                                self.status = format!(
                                    "{} Biome: {} | Starts: {} | Triggers: {}",
                                    report.summary(),
                                    c.doc.header_summary().biome,
                                    c.doc.start_locations().len(),
                                    c.doc.triggers().triggers().len()
                                );
                            }
                        }
                        Action::TerrainMode(mode) => {
                            c.finish_stroke();
                            c.terrain_mode = mode;
                            self.status = match mode {
                                TerrainMode::Paint => "Paint Terrain: left-drag to paint land, right-click to sample variation.".into(),
                                TerrainMode::Raise => "Raise Height: left-drag to sculpt hills with smooth slope propagation.".into(),
                                TerrainMode::Lower => "Lower Height: left-drag to carve valleys with smooth slope propagation.".into(),
                                TerrainMode::Plateau => "Create Plateau: left-drag to flatten to click height, or right-click to lock target height.".into(),
                                TerrainMode::Smooth => "Smooth Terrain: left-drag to soften slopes and height transitions.".into(),
                            };
                        }
                        Action::WaterMode(mode) => {
                            c.finish_stroke();
                            c.water_mode = mode;
                            self.status = match mode {
                                WaterMode::Level => "Water Level: click a water body to select it, then nudge its surface height.".into(),
                                WaterMode::Deepen => "Deepen Waterbed: left-drag over water to carve deeper channels.".into(),
                                WaterMode::Shallow => "Shallow Waterbed: left-drag over water to raise shoals and banks.".into(),
                                WaterMode::Smooth => "Smooth Waterbed: left-drag over water to blend riverbed depths.".into(),
                                WaterMode::FlattenDepth => "Flatten Depth: left-drag over water to set a uniform target depth.".into(),
                                WaterMode::Paint => "Paint Water: left-drag to paint new water tiles and carve riverbed depth.".into(),
                                WaterMode::Drain => "Drain Water: left-drag over water to reclaim it as dry land.".into(),
                            };
                        }
                        Action::WaterAreaStep(next) => {
                            let areas = c.doc.water_areas();
                            if !areas.is_empty() {
                                let cur = c
                                    .selected_water_area
                                    .and_then(|id| areas.iter().position(|a| a.area_id == id))
                                    .unwrap_or(0);
                                let next_i = if next {
                                    (cur + 1) % areas.len()
                                } else {
                                    (cur + areas.len() - 1) % areas.len()
                                };
                                c.selected_water_area = Some(areas[next_i].area_id);
                            }
                        }
                        Action::WaterLevelNudge(delta) => {
                            if let Some(area) = c.selected_water_area {
                                let (d, dirty) =
                                    c.doc.adjust_water_area_level(area, delta, c.slope_falloff);
                                if d.is_empty() {
                                    self.status = format!("Water area #{area} is already at elevation limit.");
                                } else {
                                    c.commit_instant_delta(d, dirty);
                                    if let Some(info) =
                                        c.doc.water_areas().into_iter().find(|a| a.area_id == area)
                                    {
                                        self.status = format!(
                                            "Water area #{area} surface set to {:+.2} m.",
                                            info.surface_level
                                        );
                                    }
                                }
                            } else {
                                self.status = "No water area selected. Paint water or click an existing water body.".into();
                            }
                        }
                        Action::WaterDepthStep(more) => {
                            c.target_water_depth = if more {
                                (c.target_water_depth + 0.5).min(8.0)
                            } else {
                                (c.target_water_depth - 0.5).max(0.5)
                            };
                        }
                        Action::WaterBrush(v) => c.water_brush = Some(v),
                        Action::WaterBrushPage(down) => c.page_water_brushes(down),
                        Action::Strength(more) => {
                            let step = if more { 0.1 } else { -0.1 };
                            c.strength = ((c.strength + step) * 10.0).round().clamp(2.0, 10.0) / 10.0;
                        }
                        Action::Slope(more) => {
                            c.slope_falloff = if more {
                                (c.slope_falloff + 4.0).min(32.0)
                            } else {
                                (c.slope_falloff - 4.0).max(4.0)
                            };
                        }
                        Action::TargetHeight(more) => {
                            let (lo, hi) = c
                                .doc
                                .base_height()
                                .map(|b| (b.min_height, b.max_height))
                                .unwrap_or((-10.0, 14.0));
                            let step = if more { 0.5 } else { -0.5 };
                            c.target_height = (c.target_height + step).clamp(lo, hi);
                            c.plateau_locked = true;
                        }
                        Action::TogglePlateauLock => {
                            c.plateau_locked = !c.plateau_locked;
                            self.status = if c.plateau_locked {
                                format!("Plateau target locked at {:+.2} m.", c.target_height)
                            } else {
                                "Plateau target set to Auto (samples elevation where each stroke begins).".into()
                            };
                        }
                        Action::ToggleProtectWater => {
                            c.protect_water = !c.protect_water;
                            self.status = if c.protect_water {
                                "Water vertices protected during land height sculpting.".into()
                            } else {
                                "Water protection OFF: height brushes can modify shoreline/water vertices.".into()
                            };
                        }
                        Action::AddNoise => {
                            let seed = c.noise_seed;
                            c.noise_seed = c.noise_seed.wrapping_add(1);
                            let (d, dirty) = c.doc.add_terrain_noise(seed, c.strength);
                            c.commit_instant_delta(d, dirty);
                            self.status = "Applied natural terrain noise to dry land (Undo with Ctrl+Z).".into();
                        }
                        Action::ActorMode(m) => {
                            c.finish_stroke();
                            c.actor_mode = m;
                        }
                        Action::ActorFilter(f) => {
                            c.actor_filter = f;
                            c.actor_first = 0;
                        }
                        Action::ActorPage(down) => {
                            let n = c.filtered_actors().len();
                            if n > 0 {
                                c.actor_first = if down {
                                    (c.actor_first + ACTOR_ROWS)
                                        .min(((n - 1) / ACTOR_ROWS) * ACTOR_ROWS)
                                } else {
                                    c.actor_first.saturating_sub(ACTOR_ROWS)
                                };
                            }
                        }
                        Action::SelectActor(idx) => {
                            c.selected_actor = Some(idx);
                            let info = c
                                .doc
                                .actors()
                                .and_then(|a| a.get(idx))
                                .map(|r| (r.thing_id.clone(), r.position()));
                            if let Some((thing_id, p)) = info {
                                let cell = c.doc.tile_size().max(1.0);
                                let tx = (p[0] / cell) as usize;
                                let ty = (p[1] / cell) as usize;
                                if c.zoom > 1 {
                                    c.center_on_tile(tx, ty);
                                }
                                self.status = format!(
                                    "Selected {thing_id} at ({:.0}, {:.0}, {:+.1}m).",
                                    p[0], p[1], p[2]
                                );
                            }
                        }
                        Action::RotateActor(cw) => {
                            let step = if cw { -15.0f32.to_radians() } else { 15.0f32.to_radians() };
                            if c.actor_mode == ActorMode::PlaceProp {
                                c.place_yaw += step;
                            } else if let Some(sel) = c.selected_actor
                                && let Some(r) = c.doc.actors().and_then(|a| a.get(sel))
                            {
                                let next_yaw = r.yaw() + step;
                                let d = c.doc.rotate_placement(sel, next_yaw);
                                c.commit_instant_delta(d, None);
                            }
                        }
                        Action::DeleteActor => {
                            if let Some(sel) = c.selected_actor {
                                let d = c.doc.delete_placement(sel);
                                if d.is_empty() {
                                    self.status = "This actor is protected and cannot be deleted.".into();
                                } else {
                                    c.selected_actor = None;
                                    c.commit_instant_delta(d, None);
                                    self.status = "Deleted placement (Ctrl+Z to undo).".into();
                                }
                            }
                        }
                        Action::PropPage(down) => {
                            let n = c.prop_templates.len();
                            if n > 0 {
                                c.prop_first = if down {
                                    (c.prop_first + PROP_ROWS)
                                        .min(((n - 1) / PROP_ROWS) * PROP_ROWS)
                                } else {
                                    c.prop_first.saturating_sub(PROP_ROWS)
                                };
                            }
                        }
                        Action::SelectProp(i) => {
                            if i < c.prop_templates.len() {
                                c.selected_prop_template = i;
                            }
                        }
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

    /// What a key does: typed into the open field, a layer's own key, or an
    /// action, which is returned.
    fn key(&mut self, key: KeyCode, text: Option<&str>, ctrl: bool) -> Option<Action> {
        // A focused trigger / area field takes every key.
        if let Some(c) = self.canvas.as_mut()
            && let Some(edit) = c.text_edit.as_mut()
        {
            match edit.key(key, text, ctrl) {
                Some(true) => {
                    let edit = c.text_edit.take().expect("focused field");
                    match c.commit_text(edit) {
                        Ok(msg) if !msg.is_empty() => self.status = msg,
                        Ok(_) => {}
                        Err(e) => self.status = e,
                    }
                }
                Some(false) => c.text_edit = None,
                None => {}
            }
            return None;
        }
        if !self.editing
            && let Some(c) = self.canvas.as_mut()
        {
            if key == KeyCode::Escape && (c.trig.open.is_some() || c.trig.pick.is_some()) {
                c.trig.open = None;
                c.trig.pick = None;
                return None;
            }
            if matches!(c.tab, EditorTab::Triggers | EditorTab::Areas)
                && let Some(msg) = c.layer_key(key, ctrl)
            {
                if !msg.is_empty() {
                    self.status = msg;
                }
                return None;
            }
        }
        match key {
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
                if ctrl && key == KeyCode::KeyA {
                    self.replace = true;
                } else if key == KeyCode::Backspace {
                    if self.replace {
                        self.title.clear();
                    } else {
                        self.title.pop();
                    }
                    self.replace = false;
                } else if let Some(t) = text {
                    for ch in t
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                    {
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
            KeyCode::ArrowRight if !self.maps.is_empty() => {
                Some(Action::Map((self.current + 1) % self.maps.len()))
            }
            KeyCode::PageDown => Some(Action::Page(true)),
            KeyCode::PageUp => Some(Action::Page(false)),
            KeyCode::KeyV => Some(Action::CycleView),
            KeyCode::KeyL => Some(Action::CycleSun),
            KeyCode::Digit1 => Some(Action::TerrainMode(TerrainMode::Paint)),
            KeyCode::Digit2 => Some(Action::TerrainMode(TerrainMode::Raise)),
            KeyCode::Digit3 => Some(Action::TerrainMode(TerrainMode::Lower)),
            KeyCode::Digit4 => Some(Action::TerrainMode(TerrainMode::Plateau)),
            KeyCode::Digit5 => Some(Action::TerrainMode(TerrainMode::Smooth)),
            KeyCode::KeyQ => Some(Action::RotateActor(false)),
            KeyCode::KeyE => Some(Action::RotateActor(true)),
            KeyCode::Delete => Some(Action::DeleteActor),
            KeyCode::KeyW => {
                if let Some(c) = self.canvas.as_mut() {
                    c.pan(0, 1);
                }
                None
            }
            KeyCode::KeyS => {
                if let Some(c) = self.canvas.as_mut() {
                    c.pan(0, -1);
                }
                None
            }
            KeyCode::KeyA => {
                if let Some(c) = self.canvas.as_mut() {
                    c.pan(-1, 0);
                }
                None
            }
            KeyCode::KeyD => {
                if let Some(c) = self.canvas.as_mut() {
                    c.pan(1, 0);
                }
                None
            }
            _ => None,
        }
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
        if self.modern.on {
            return self.modern_frame(ui, list, size, input, held, keys, ctrl);
        }
        // Keep the last draw list while idle.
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
            if let Some(a) = self.key(*key, text.as_deref(), ctrl)
                && !self.action(ui, a)
            {
                return false;
            }
        }
        if input.left_pressed {
            self.editing = false;
            // Clicking anywhere commits a focused field (as focus loss does).
            if let Some(c) = self.canvas.as_mut()
                && let Some(edit) = c.text_edit.take()
                && let Err(e) = c.commit_text(edit)
            {
                self.status = e;
            }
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
        let mut layer_tip: Option<String> = None;
        let active_tab = self.canvas.as_ref().map(|c| c.tab).unwrap_or(EditorTab::Terrain);
        let right_h = if active_tab == EditorTab::Triggers { 288. } else { 649. };
        self.art
            .background(ui, list, area(4., 7., 1008., 62.), area(652., 63., 375., right_h));
        let strings = ui.strings.clone();
        let px = Px { l, t, s };

        let mut clicked = None;
        let mut mode_clicked = None;
        let mut button =
            |ui: &mut Ui, list: &mut DrawList, r: Rect, text: &str, action: Action, selected: bool, enabled: bool| {
                let mut hit = r;
                if matches!(action, Action::Brush(_) | Action::WaterBrush(_)) {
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

        // Top bar: Layer Tabs (Terrain | Water | Actors | Triggers | Areas), Map picker, View Mode, Exit.
        let has_canvas = self.canvas.is_some();
        button(
            ui,
            list,
            area(14., 18., 64., 31.),
            &self.art.terrain_tab_label,
            Action::Tab(EditorTab::Terrain),
            active_tab == EditorTab::Terrain,
            has_canvas,
        );
        button(
            ui,
            list,
            area(82., 18., 54., 31.),
            "Water",
            Action::Tab(EditorTab::Water),
            active_tab == EditorTab::Water,
            has_canvas,
        );
        button(
            ui,
            list,
            area(140., 18., 58., 31.),
            &self.art.actors_tab_label,
            Action::Tab(EditorTab::Actors),
            active_tab == EditorTab::Actors,
            has_canvas,
        );
        button(
            ui,
            list,
            area(202., 18., 64., 31.),
            self.trig_art.s("menu_panel_ItemEntry_text_6"),
            Action::Tab(EditorTab::Triggers),
            active_tab == EditorTab::Triggers,
            has_canvas,
        );
        button(
            ui,
            list,
            area(270., 18., 52., 31.),
            self.trig_art.s("menu_panel_ItemEntry_text_8"),
            Action::Tab(EditorTab::Areas),
            active_tab == EditorTab::Areas,
            has_canvas,
        );

        let n = self.maps.len().max(1);
        button(
            ui,
            list,
            area(330., 18., 40., 31.),
            "Prev",
            Action::Map((self.current + n - 1) % n),
            false,
            n > 1,
        );
        let map_name = self.maps.get(self.current).map(|v| stem(v)).unwrap_or("-");
        let map_name = ui.ellipsis_text("medium", map_name, 200. * s).1;
        label(ui, list, area(372., 16., 204., 37.), &map_name, "medium", CREAM);
        button(
            ui,
            list,
            area(578., 18., 40., 31.),
            "Next",
            Action::Map((self.current + 1) % n),
            false,
            n > 1,
        );

        let view_label = self
            .canvas
            .as_ref()
            .map_or("View: Shaded", |c| c.view_mode.label());
        button(
            ui,
            list,
            area(624., 18., 102., 31.),
            view_label,
            Action::CycleView,
            false,
            has_canvas,
        );
        let sun_label = self
            .canvas
            .as_ref()
            .and_then(|c| c.doc.sun())
            .map_or("Sun: -".to_owned(), |s| format!("Sun: {}", s.preset_guess().label()));
        button(
            ui,
            list,
            area(730., 18., 86., 31.),
            &sun_label,
            Action::CycleSun,
            false,
            self.canvas.as_ref().is_some_and(|c| c.doc.sun().is_some()),
        );
        let check_label = self.canvas.as_ref().map_or("Check", |c| {
            if c.doc.validate().is_valid() { "Check" } else { "Check!" }
        });
        button(
            ui,
            list,
            area(820., 18., 66., 31.),
            check_label,
            Action::ValidateScenario,
            false,
            has_canvas,
        );
        let back = if self.confirm == Some(Action::Exit) {
            "Discard"
        } else {
            strings.get("exit_editor").unwrap_or("Exit Editor")
        };
        button(ui, list, area(890., 18., 106., 31.), back, Action::Exit, false, true);

        if let Some(c) = &mut self.canvas {
            let bounds = if c.tab == EditorTab::Triggers {
                area(10., 76., 642., 270.)
            } else {
                area(10., 80., 642., 612.)
            };
            if input.left_pressed && input.pos.is_some_and(|p| bounds.contains(p.x, p.y)) {
                self.confirm = None;
            }
            c.canvas(list, bounds, input, held, &mut self.status, true);

            // Live telemetry strip below the viewport.
            let dims = c.doc.dimensions();
            let telemetry = if let Some((hx, hy)) = c.hover_tile {
                let z = c.doc.tile_ground_height(hx, hy);
                if let Some((surf, depth)) = c.doc.tile_water_info(hx, hy) {
                    let a = c.doc.tile_water_area(hx, hy);
                    format!(
                        "({hx},{hy})  |  Z {z:+.1}m  |  Water {surf:+.1}m (depth {depth:.1}m A{a})  |  {}x  |  {} edits",
                        c.zoom,
                        c.doc.changes()
                    )
                } else {
                    let vname = &c.doc.palette()[c.doc.cells()[hy * dims.0 + hx] as usize];
                    let display = self
                        .art
                        .variations
                        .get(&vname.to_ascii_lowercase())
                        .map_or(vname.as_str(), |v| v.name.as_str());
                    format!(
                        "({hx},{hy}) {display}  |  Z {z:+.1}m  |  {}x zoom  |  {} edits",
                        c.zoom,
                        c.doc.changes()
                    )
                }
            } else {
                let (hmin, hmax) = c
                    .doc
                    .base_height()
                    .map(|b| b.value_range())
                    .unwrap_or((0.0, 0.0));
                format!(
                    "{}x{}  |  Z {hmin:+.1}..{hmax:+.1}m  |  {} starts  |  {} water  |  {}x  |  {} edits",
                    dims.0,
                    dims.1,
                    c.doc.start_locations().len(),
                    c.doc.water_areas().len(),
                    c.zoom,
                    c.doc.changes()
                )
            };
            if c.tab != EditorTab::Triggers {
                label(ui, list, area(8., 695., 644., 28.), &telemetry, "small", CREAM);
            }

            // Right panel tab-specific controls (`y = 82..392`, or `82..476` for Actors).
            match c.tab {
                EditorTab::Triggers => {
                    triggers_ui::trigger_summary(ui, list, px, input, c, &mut self.status);
                    triggers_ui::trigger_panel(
                        ui,
                        list,
                        px,
                        input,
                        c,
                        &self.art,
                        &self.trig_art,
                        &mut self.status,
                        &mut layer_tip,
                    );
                }
                EditorTab::Areas => {
                    triggers_ui::areas_panel(
                        ui,
                        list,
                        px,
                        input,
                        c,
                        &self.trig_art,
                        &mut self.status,
                        &mut layer_tip,
                    );
                }
                EditorTab::Terrain => {
                    // Original 5-button PaintModeWidget from layer_terrain.tgi.
                    let mode_group = area(736., 84., 200., 36.);
                    for (i, icon) in self.art.paint_modes.iter().enumerate() {
                        let mode = TerrainMode::from_index(i);
                        let r = if let Some(icon) = icon {
                            let mut b = icon.bounds;
                            aa_ui::layout::resolve_bounds(
                                &mut b,
                                &mode_group,
                                s,
                                s,
                                false,
                                ui.precision,
                            );
                            b.rect
                        } else {
                            area(696. + i as f32 * 58., 84., 48., 32.)
                        };
                        let hot = input.pos.is_some_and(|p| r.contains(p.x, p.y));
                        if hot {
                            if let Some(icon) = icon {
                                tooltip = Some(icon.tooltip.as_str());
                            }
                            if input.left_pressed {
                                mode_clicked = Some(Action::TerrainMode(mode));
                            }
                        }
                        let active = c.terrain_mode == mode;
                        if let Some(img) = icon.as_ref().and_then(|ic| ic.images[active as usize].as_ref()) {
                            img.draw(ui, list, r, [0., 1., 1., 0.], (false, false));
                        } else {
                            rect(list, r, if active { [0.31, 0.33, 0.23, 1.] } else { [0.23, 0.26, 0.23, 1.] });
                            label(ui, list, r, mode.fallback_icon(), "small", CREAM);
                        }
                        if hot || active {
                            outline(list, inset(r, -1.), GOLD);
                        }
                    }

                    if c.terrain_mode == TerrainMode::Paint {
                        let list_box = area(684., 158., 312., 234.);
                        if input.wheel != 0.0 && input.pos.is_some_and(|p| list_box.contains(p.x, p.y))
                        {
                            c.page(input.wheel < 0.);
                        }
                        button(
                            ui,
                            list,
                            area(684., 122., 44., 30.),
                            "Prev",
                            Action::Page(false),
                            false,
                            c.first > 0,
                        );
                        label(
                            ui,
                            list,
                            area(731., 122., 218., 30.),
                            &format!(
                                "{}  {} / {}",
                                self.art.terrain_tab_label,
                                c.first / TERRAIN_ROWS + 1,
                                c.brushes.len().div_ceil(TERRAIN_ROWS).max(1)
                            ),
                            "small",
                            GOLD,
                        );
                        button(
                            ui,
                            list,
                            area(951., 122., 45., 30.),
                            "Next",
                            Action::Page(true),
                            false,
                            c.first + TERRAIN_ROWS < c.brushes.len(),
                        );
                        for (i, &id) in c.brushes.iter().skip(c.first).take(TERRAIN_ROWS).enumerate()
                        {
                            let y = 158. + i as f32 * 38.;
                            let name = &c.doc.palette()[id as usize];
                            let variation = self.art.variations.get(&name.to_ascii_lowercase());
                            let title = variation.map(|v| v.name.as_str()).unwrap_or(name);
                            let sample = area(685., y + 2., 30., 30.);
                            rect(list, sample, c.colors[id as usize]);
                            if let Some(path) = variation.and_then(|v| v.texture.as_ref()) {
                                draw_preview_quad(list, sample, path);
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
                    } else {
                        // Height sculpting parameters (Strength, Slope, Plateau Target, Protect Water, Add Noise).
                        let mode_title = self.art.paint_modes[c.terrain_mode.index()]
                            .as_ref()
                            .map(|m| m.tooltip.as_str())
                            .unwrap_or("Height Brush");
                        label(ui, list, area(684., 124., 312., 28.), mode_title, "medium", GOLD);

                        // Strength (0.2 .. 1.0, matching BrushStrengthSlider).
                        button(
                            ui,
                            list,
                            area(684., 160., 50., 32.),
                            "-",
                            Action::Strength(false),
                            false,
                            c.strength > 0.21,
                        );
                        label(
                            ui,
                            list,
                            area(736., 160., 208., 32.),
                            &format!("{}  {:.0}%", self.art.strength_label, c.strength * 100.0),
                            "small",
                            CREAM,
                        );
                        button(
                            ui,
                            list,
                            area(946., 160., 50., 32.),
                            "+",
                            Action::Strength(true),
                            false,
                            c.strength < 0.99,
                        );

                        // Slope falloff (4 .. 32m, matching SlopeFalloffSlider).
                        button(
                            ui,
                            list,
                            area(684., 200., 50., 32.),
                            "-",
                            Action::Slope(false),
                            false,
                            c.slope_falloff > 4.5,
                        );
                        label(
                            ui,
                            list,
                            area(736., 200., 208., 32.),
                            &format!("{}  {:.0} m", self.art.slope_label, c.slope_falloff),
                            "small",
                            CREAM,
                        );
                        button(
                            ui,
                            list,
                            area(946., 200., 50., 32.),
                            "+",
                            Action::Slope(true),
                            false,
                            c.slope_falloff < 31.5,
                        );

                        // Target elevation (for Plateau / sampling).
                        let (lim_lo, lim_hi) = c
                            .doc
                            .base_height()
                            .map(|b| (b.min_height, b.max_height))
                            .unwrap_or((-10.0, 14.0));
                        button(
                            ui,
                            list,
                            area(684., 240., 50., 32.),
                            "-",
                            Action::TargetHeight(false),
                            false,
                            c.target_height > lim_lo + 0.05,
                        );
                        let target_txt = if c.plateau_locked {
                            format!("Target  {:+.1}m [Lock]", c.target_height)
                        } else {
                            format!("Target  {:+.1}m [Auto]", c.target_height)
                        };
                        label(ui, list, area(736., 240., 208., 32.), &target_txt, "small", CREAM);
                        button(
                            ui,
                            list,
                            area(946., 240., 50., 32.),
                            "+",
                            Action::TargetHeight(true),
                            false,
                            c.target_height < lim_hi - 0.05,
                        );

                        button(
                            ui,
                            list,
                            area(684., 280., 312., 30.),
                            if c.plateau_locked {
                                "Plateau Target: Locked (click for Auto)"
                            } else {
                                "Plateau Target: Auto-pick on click"
                            },
                            Action::TogglePlateauLock,
                            c.plateau_locked,
                            true,
                        );
                        button(
                            ui,
                            list,
                            area(684., 318., 154., 32.),
                            if c.protect_water {
                                "Water Lock: ON"
                            } else {
                                "Water Lock: OFF"
                            },
                            Action::ToggleProtectWater,
                            c.protect_water,
                            true,
                        );
                        button(
                            ui,
                            list,
                            area(842., 318., 154., 32.),
                            &self.art.add_noise_label,
                            Action::AddNoise,
                            false,
                            c.doc.base_height().is_some(),
                        );
                        let (hmin, hmax) = c
                            .doc
                            .base_height()
                            .map(|b| b.value_range())
                            .unwrap_or((0.0, 0.0));
                        label(
                            ui,
                            list,
                            area(684., 356., 312., 30.),
                            &format!("Map Z: {hmin:+.1}..{hmax:+.1}m  (limits {lim_lo:.0}..{lim_hi:.0}m)"),
                            "small",
                            CREAM,
                        );
                    }
                }
                EditorTab::Water => {
                    // Row 1: Level | Deepen | Shallow
                    button(
                        ui,
                        list,
                        area(684., 84., 101., 30.),
                        "Level",
                        Action::WaterMode(WaterMode::Level),
                        c.water_mode == WaterMode::Level,
                        true,
                    );
                    button(
                        ui,
                        list,
                        area(789., 84., 101., 30.),
                        "Deepen",
                        Action::WaterMode(WaterMode::Deepen),
                        c.water_mode == WaterMode::Deepen,
                        true,
                    );
                    button(
                        ui,
                        list,
                        area(895., 84., 101., 30.),
                        "Shallow",
                        Action::WaterMode(WaterMode::Shallow),
                        c.water_mode == WaterMode::Shallow,
                        true,
                    );
                    // Row 2: Smooth | Paint | Drain
                    button(
                        ui,
                        list,
                        area(684., 118., 101., 30.),
                        "Smooth",
                        Action::WaterMode(WaterMode::Smooth),
                        c.water_mode == WaterMode::Smooth,
                        true,
                    );
                    button(
                        ui,
                        list,
                        area(789., 118., 101., 30.),
                        "Paint",
                        Action::WaterMode(WaterMode::Paint),
                        c.water_mode == WaterMode::Paint,
                        !c.water_brushes.is_empty(),
                    );
                    button(
                        ui,
                        list,
                        area(895., 118., 101., 30.),
                        "Drain",
                        Action::WaterMode(WaterMode::Drain),
                        c.water_mode == WaterMode::Drain,
                        true,
                    );

                    // Water area selector bar.
                    let areas = c.doc.water_areas();
                    let active_area = c
                        .selected_water_area
                        .and_then(|id| areas.iter().find(|a| a.area_id == id).copied());
                    button(
                        ui,
                        list,
                        area(684., 156., 42., 30.),
                        "<",
                        Action::WaterAreaStep(false),
                        false,
                        areas.len() > 1,
                    );
                    let area_text = match active_area {
                        Some(a) => format!(
                            "Area #{} ({:+.1}m, {}t)",
                            a.area_id, a.surface_level, a.tile_count
                        ),
                        None => "No water bodies on map".into(),
                    };
                    label(ui, list, area(730., 156., 220., 30.), &area_text, "small", AQUA);
                    button(
                        ui,
                        list,
                        area(954., 156., 42., 30.),
                        ">",
                        Action::WaterAreaStep(true),
                        false,
                        areas.len() > 1,
                    );

                    match c.water_mode {
                        WaterMode::Level => {
                            let info_line = match active_area {
                                Some(a) => format!(
                                    "Surface {:+.2}m  |  Depth avg {:.1}m / max {:.1}m",
                                    a.surface_level, a.mean_depth, a.max_depth
                                ),
                                None => "Paint water tiles to create a water area.".into(),
                            };
                            label(ui, list, area(684., 196., 312., 28.), &info_line, "small", CREAM);
                            let has_area = active_area.is_some();
                            button(
                                ui,
                                list,
                                area(684., 232., 74., 36.),
                                "-1.0m",
                                Action::WaterLevelNudge(-1.0),
                                false,
                                has_area,
                            );
                            button(
                                ui,
                                list,
                                area(763., 232., 74., 36.),
                                "-0.25m",
                                Action::WaterLevelNudge(-0.25),
                                false,
                                has_area,
                            );
                            button(
                                ui,
                                list,
                                area(843., 232., 74., 36.),
                                "+0.25m",
                                Action::WaterLevelNudge(0.25),
                                false,
                                has_area,
                            );
                            button(
                                ui,
                                list,
                                area(922., 232., 74., 36.),
                                "+1.0m",
                                Action::WaterLevelNudge(1.0),
                                false,
                                has_area,
                            );
                            button(
                                ui,
                                list,
                                area(684., 280., 50., 32.),
                                "-",
                                Action::Slope(false),
                                false,
                                c.slope_falloff > 4.5,
                            );
                            label(
                                ui,
                                list,
                                area(736., 280., 208., 32.),
                                &format!("Bank Slope  {:.0} m", c.slope_falloff),
                                "small",
                                CREAM,
                            );
                            button(
                                ui,
                                list,
                                area(946., 280., 50., 32.),
                                "+",
                                Action::Slope(true),
                                false,
                                c.slope_falloff < 31.5,
                            );
                            label(
                                ui,
                                list,
                                area(684., 324., 312., 28.),
                                "Click any water tile to pick its area.",
                                "small",
                                GOLD,
                            );
                            label(
                                ui,
                                list,
                                area(684., 352., 312., 28.),
                                "Surrounding land banks slope smoothly.",
                                "small",
                                CREAM,
                            );
                        }
                        WaterMode::Deepen
                        | WaterMode::Shallow
                        | WaterMode::Smooth
                        | WaterMode::FlattenDepth => {
                            button(
                                ui,
                                list,
                                area(684., 198., 50., 32.),
                                "-",
                                Action::Strength(false),
                                false,
                                c.strength > 0.21,
                            );
                            label(
                                ui,
                                list,
                                area(736., 198., 208., 32.),
                                &format!("{}  {:.0}%", self.art.strength_label, c.strength * 100.0),
                                "small",
                                CREAM,
                            );
                            button(
                                ui,
                                list,
                                area(946., 198., 50., 32.),
                                "+",
                                Action::Strength(true),
                                false,
                                c.strength < 0.99,
                            );
                            button(
                                ui,
                                list,
                                area(684., 238., 50., 32.),
                                "-",
                                Action::WaterDepthStep(false),
                                false,
                                c.target_water_depth > 0.55,
                            );
                            label(
                                ui,
                                list,
                                area(736., 238., 208., 32.),
                                &format!("Target Depth  {:.1} m", c.target_water_depth),
                                "small",
                                CREAM,
                            );
                            button(
                                ui,
                                list,
                                area(946., 238., 50., 32.),
                                "+",
                                Action::WaterDepthStep(true),
                                false,
                                c.target_water_depth < 7.95,
                            );
                            button(
                                ui,
                                list,
                                area(684., 282., 312., 34.),
                                "Flatten Waterbed to Target Depth",
                                Action::WaterMode(WaterMode::FlattenDepth),
                                c.water_mode == WaterMode::FlattenDepth,
                                true,
                            );
                            label(
                                ui,
                                list,
                                area(684., 328., 312., 28.),
                                "Edits MOUNTAIN_HEIGHT_MAP waterbed depth.",
                                "small",
                                CREAM,
                            );
                        }
                        WaterMode::Paint => {
                            button(
                                ui,
                                list,
                                area(684., 196., 50., 30.),
                                "-",
                                Action::WaterDepthStep(false),
                                false,
                                c.target_water_depth > 0.55,
                            );
                            label(
                                ui,
                                list,
                                area(736., 196., 208., 30.),
                                &format!("Depth  {:.1} m", c.target_water_depth),
                                "small",
                                CREAM,
                            );
                            button(
                                ui,
                                list,
                                area(946., 196., 50., 30.),
                                "+",
                                Action::WaterDepthStep(true),
                                false,
                                c.target_water_depth < 7.95,
                            );
                            button(
                                ui,
                                list,
                                area(684., 232., 44., 26.),
                                "Prev",
                                Action::WaterBrushPage(false),
                                false,
                                c.water_first > 0,
                            );
                            label(
                                ui,
                                list,
                                area(731., 232., 218., 26.),
                                &format!(
                                    "Water Type  {} / {}",
                                    c.water_first / WATER_VAR_ROWS + 1,
                                    c.water_brushes.len().div_ceil(WATER_VAR_ROWS).max(1)
                                ),
                                "small",
                                GOLD,
                            );
                            button(
                                ui,
                                list,
                                area(951., 232., 45., 26.),
                                "Next",
                                Action::WaterBrushPage(true),
                                false,
                                c.water_first + WATER_VAR_ROWS < c.water_brushes.len(),
                            );
                            for (i, &id) in c
                                .water_brushes
                                .iter()
                                .skip(c.water_first)
                                .take(WATER_VAR_ROWS)
                                .enumerate()
                            {
                                let y = 264. + i as f32 * 40.;
                                let name = &c.doc.palette()[id as usize];
                                let variation = self.art.variations.get(&name.to_ascii_lowercase());
                                let title = variation.map(|v| v.name.as_str()).unwrap_or(name);
                                let sample = area(685., y + 2., 30., 30.);
                                rect(list, sample, c.colors[id as usize]);
                                if let Some(path) = variation.and_then(|v| v.texture.as_ref()) {
                                    draw_preview_quad(list, sample, path);
                                }
                                button(
                                    ui,
                                    list,
                                    area(723., y, 273., 34.),
                                    title,
                                    Action::WaterBrush(id),
                                    c.water_brush == Some(id),
                                    true,
                                );
                            }
                        }
                        WaterMode::Drain => {
                            button(
                                ui,
                                list,
                                area(684., 196., 44., 28.),
                                "Prev",
                                Action::Page(false),
                                false,
                                c.first > 0,
                            );
                            label(
                                ui,
                                list,
                                area(731., 196., 218., 28.),
                                "Fill Land Variation",
                                "small",
                                GOLD,
                            );
                            button(
                                ui,
                                list,
                                area(951., 196., 45., 28.),
                                "Next",
                                Action::Page(true),
                                false,
                                c.first + WATER_VAR_ROWS < c.brushes.len(),
                            );
                            for (i, &id) in c
                                .brushes
                                .iter()
                                .skip(c.first)
                                .take(WATER_VAR_ROWS)
                                .enumerate()
                            {
                                let y = 236. + i as f32 * 42.;
                                let name = &c.doc.palette()[id as usize];
                                let variation = self.art.variations.get(&name.to_ascii_lowercase());
                                let title = variation.map(|v| v.name.as_str()).unwrap_or(name);
                                let sample = area(685., y + 2., 30., 30.);
                                rect(list, sample, c.colors[id as usize]);
                                if let Some(path) = variation.and_then(|v| v.texture.as_ref()) {
                                    draw_preview_quad(list, sample, path);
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
                        }
                    }
                }
                EditorTab::Actors => {
                    button(
                        ui,
                        list,
                        area(684., 84., 152., 32.),
                        "Select / Move",
                        Action::ActorMode(ActorMode::SelectMove),
                        c.actor_mode == ActorMode::SelectMove,
                        true,
                    );
                    button(
                        ui,
                        list,
                        area(844., 84., 152., 32.),
                        "Place Prop",
                        Action::ActorMode(ActorMode::PlaceProp),
                        c.actor_mode == ActorMode::PlaceProp,
                        !c.prop_templates.is_empty(),
                    );
                    if c.actor_mode == ActorMode::SelectMove {
                        button(
                            ui,
                            list,
                            area(684., 122., 101., 28.),
                            "Starts",
                            Action::ActorFilter(ActorFilter::Starts),
                            c.actor_filter == ActorFilter::Starts,
                            true,
                        );
                        button(
                            ui,
                            list,
                            area(789., 122., 101., 28.),
                            "Structures",
                            Action::ActorFilter(ActorFilter::Structures),
                            c.actor_filter == ActorFilter::Structures,
                            true,
                        );
                        button(
                            ui,
                            list,
                            area(895., 122., 101., 28.),
                            "Props",
                            Action::ActorFilter(ActorFilter::Props),
                            c.actor_filter == ActorFilter::Props,
                            true,
                        );
                        let items = c.filtered_actors();
                        let max_first = if items.is_empty() {
                            0
                        } else {
                            ((items.len() - 1) / ACTOR_ROWS) * ACTOR_ROWS
                        };
                        if c.actor_first > max_first {
                            c.actor_first = max_first;
                        }
                        button(
                            ui,
                            list,
                            area(684., 156., 44., 28.),
                            "Prev",
                            Action::ActorPage(false),
                            false,
                            c.actor_first > 0,
                        );
                        label(
                            ui,
                            list,
                            area(731., 156., 218., 28.),
                            &format!(
                                "{} items   {} / {}",
                                items.len(),
                                c.actor_first / ACTOR_ROWS + 1,
                                items.len().div_ceil(ACTOR_ROWS).max(1)
                            ),
                            "small",
                            GOLD,
                        );
                        button(
                            ui,
                            list,
                            area(951., 156., 45., 28.),
                            "Next",
                            Action::ActorPage(true),
                            false,
                            c.actor_first + ACTOR_ROWS < items.len(),
                        );
                        for (row, &rec_idx) in
                            items.iter().skip(c.actor_first).take(ACTOR_ROWS).enumerate()
                        {
                            let y = 190. + row as f32 * 36.;
                            if let Some(r) = c.doc.actors().and_then(|a| a.get(rec_idx)) {
                                let p = r.position();
                                let caption = format!(
                                    "{} ({:.0},{:.0})",
                                    short_name(&r.thing_id, 20),
                                    p[0],
                                    p[1]
                                );
                                button(
                                    ui,
                                    list,
                                    area(684., y, 312., 32.),
                                    &caption,
                                    Action::SelectActor(rec_idx),
                                    c.selected_actor == Some(rec_idx),
                                    true,
                                );
                            }
                        }
                        let sel_rec = c
                            .selected_actor
                            .and_then(|idx| c.doc.actors().and_then(|a| a.get(idx)));
                        if let Some(r) = sel_rec {
                            let p = r.position();
                            let deg = r.yaw().to_degrees().rem_euclid(360.0);
                            label(
                                ui,
                                list,
                                area(684., 342., 312., 26.),
                                &short_name(&r.thing_id, 32),
                                "small",
                                GOLD,
                            );
                            label(
                                ui,
                                list,
                                area(684., 368., 312., 26.),
                                &format!(
                                    "Pos ({:.1}, {:.1}, {:+.1}m)   Yaw {:.0} deg",
                                    p[0], p[1], p[2], deg
                                ),
                                "small",
                                CREAM,
                            );
                            button(
                                ui,
                                list,
                                area(684., 402., 98., 34.),
                                "Rot -15",
                                Action::RotateActor(false),
                                false,
                                true,
                            );
                            button(
                                ui,
                                list,
                                area(790., 402., 98., 34.),
                                "Rot +15",
                                Action::RotateActor(true),
                                false,
                                true,
                            );
                            button(
                                ui,
                                list,
                                area(896., 402., 100., 34.),
                                "Delete",
                                Action::DeleteActor,
                                false,
                                r.can_delete(),
                            );
                            label(
                                ui,
                                list,
                                area(684., 442., 312., 28.),
                                "Drag on map to move. Q/E rotate.",
                                "small",
                                CREAM,
                            );
                        } else {
                            label(
                                ui,
                                list,
                                area(684., 366., 312., 32.),
                                "Click an actor on the map or list.",
                                "small",
                                CREAM,
                            );
                        }
                    } else {
                        button(
                            ui,
                            list,
                            area(684., 122., 44., 28.),
                            "Prev",
                            Action::PropPage(false),
                            false,
                            c.prop_first > 0,
                        );
                        label(
                            ui,
                            list,
                            area(731., 122., 218., 28.),
                            &format!(
                                "Props   {} / {}",
                                c.prop_first / PROP_ROWS + 1,
                                c.prop_templates.len().div_ceil(PROP_ROWS).max(1)
                            ),
                            "small",
                            GOLD,
                        );
                        button(
                            ui,
                            list,
                            area(951., 122., 45., 28.),
                            "Next",
                            Action::PropPage(true),
                            false,
                            c.prop_first + PROP_ROWS < c.prop_templates.len(),
                        );
                        for (row, (_, name)) in c
                            .prop_templates
                            .iter()
                            .skip(c.prop_first)
                            .take(PROP_ROWS)
                            .enumerate()
                        {
                            let idx = c.prop_first + row;
                            let y = 156. + row as f32 * 38.;
                            button(
                                ui,
                                list,
                                area(684., y, 312., 34.),
                                &short_name(name, 30),
                                Action::SelectProp(idx),
                                c.selected_prop_template == idx,
                                true,
                            );
                        }
                        let deg = c.place_yaw.to_degrees().rem_euclid(360.0);
                        button(
                            ui,
                            list,
                            area(684., 396., 84., 34.),
                            "Rot -15",
                            Action::RotateActor(false),
                            false,
                            true,
                        );
                        label(
                            ui,
                            list,
                            area(772., 396., 136., 34.),
                            &format!("Yaw {:.0} deg", deg),
                            "small",
                            CREAM,
                        );
                        button(
                            ui,
                            list,
                            area(912., 396., 84., 34.),
                            "Rot +15",
                            Action::RotateActor(true),
                            false,
                            true,
                        );
                        label(
                            ui,
                            list,
                            area(684., 438., 312., 30.),
                            "Left-click map to place prop copy.",
                            "small",
                            MINT,
                        );
                    }
                }
            }

            // Shared Brush Shape & Brush Size controls on Terrain and Water tabs.
            // Keep BrushShapeWidget at exact `area(770., 397., 190., 41.)`.
            if matches!(c.tab, EditorTab::Terrain | EditorTab::Water) {
                label(
                    ui,
                    list,
                    area(684., 399., 190., 36.),
                    &self.art.brush_label,
                    "small",
                    CREAM,
                );
                let shape_group = area(770., 397., 190., 41.);
                for (i, shape) in self.art.shapes.iter().enumerate() {
                    let Some(shape) = shape else { continue };
                    let mut bounds = shape.bounds;
                    aa_ui::layout::resolve_bounds(
                        &mut bounds,
                        &shape_group,
                        s,
                        s,
                        false,
                        ui.precision,
                    );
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
            }

            // Shared Undo / Redo + Save As footer (compact at the top of the
            // right column on the Triggers layer, whose panel takes the bottom).
            let trig = c.tab == EditorTab::Triggers;
            let (undo_y, undo_h, lbl_y, lbl_h, name_y, name_h, save_y, save_h, hint_y, hint_h) = if trig {
                (78., 30., 110., 24., 136., 34., 176., 40., 220., 24.)
            } else {
                (485., 34., 522., 30., 552., 40., 603., 48., 656., 34.)
            };
            button(
                ui,
                list,
                area(684., undo_y, 151., undo_h),
                &strings.resolve("#undo"),
                Action::Undo,
                false,
                !c.undo.is_empty(),
            );
            button(
                ui,
                list,
                area(845., undo_y, 151., undo_h),
                &strings.resolve("#redo"),
                Action::Redo,
                false,
                !c.redo.is_empty(),
            );
            label(
                ui,
                list,
                area(684., lbl_y, 312., lbl_h),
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
                area(684., name_y, 312., name_h),
                &name,
                Action::Rename,
                self.editing,
                true,
            );
            button(
                ui,
                list,
                area(684., save_y, 312., save_h),
                &format!("{}   /   Enter", strings.resolve("#menu_file_dialog_button_save_text")),
                Action::Save,
                true,
                c.dirty(),
            );
            let footer_hint = match c.tab {
                EditorTab::Terrain if c.terrain_mode == TerrainMode::Paint => {
                    "1-5 tools  |  V view  |  WASD pan"
                }
                EditorTab::Terrain => "Right-click samples target Z  |  V view",
                EditorTab::Water => "Water areas & riverbeds save to .RMP",
                EditorTab::Actors => "Placed Z auto-snaps to edited terrain",
                EditorTab::Triggers => "Triggers & map strings save to .RMP",
                EditorTab::Areas => "Drag areas on the map  |  Q/E rotate",
            };
            label(ui, list, area(682., hint_y, 316., hint_h), footer_hint, "small", CREAM);
        }
        let tip = layer_tip.or(tooltip.map(str::to_owned));
        let status = ui
            .ellipsis_text("small", tip.as_deref().unwrap_or(&self.status), 970. * s)
            .1;
        label(ui, list, area(4., 732., 1008., 30.), &status, "small", GOLD);
        if let Some(a) = clicked.or(mode_clicked) {
            return self.action(ui, a);
        }
        self.painted_at = Some((size, input.pos));
        true
    }
}

fn draw_preview_quad(list: &mut DrawList, sample: Rect, path: &String) {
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

fn short_name(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}...")
    } else {
        head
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
    let bottom = drawn
        .quads
        .iter()
        .map(|q| q.geo[3])
        .fold(f32::NEG_INFINITY, f32::max);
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
            faces: vec![TextFace {
                ids: font.into(),
                face,
            }],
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
            aa_ui::fs::DataRoot::expanded(&root),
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
        assert!(
            editor
                .art
                .paint_modes
                .iter()
                .all(|m| m.as_ref().is_some_and(|v| v.images.iter().all(Option::is_some)))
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
        canvas.history(false);

        // Height sculpting + chunked normal rebuild + undo/redo symmetry.
        let before_h = canvas.doc.tile_ground_height(60, 60);
        let before_n = canvas.surface.normal_at(62, 60);
        canvas.terrain_mode = TerrainMode::Raise;
        canvas.strength = 1.0;
        canvas.line_to(60, 60);
        canvas.finish_stroke();
        assert!(canvas.doc.tile_ground_height(60, 60) > before_h);
        assert_ne!(canvas.surface.normal_at(62, 60), before_n);
        assert!(canvas.dirty());
        canvas.history(false);
        assert!((canvas.doc.tile_ground_height(60, 60) - before_h).abs() < 1e-5);
        assert!(!canvas.dirty());

        // Water area surface level raise + undo symmetry.
        let area = canvas.doc.water_areas().first().copied().unwrap();
        let (d, dirty) = canvas.doc.adjust_water_area_level(area.area_id, 0.5, 16.0);
        canvas.commit_instant_delta(d, dirty);
        assert!(canvas.dirty());
        canvas.history(false);
        assert!(!canvas.dirty());
    }

    /// Drives the Areas and Triggers layers through the same clicks and keys
    /// a player uses (1024x768: layout unit x -> window x + 4), then checks
    /// the saved bytes reload in the editor and in the game's map loader.
    #[test]
    #[ignore = "requires AA_GAME_ROOT with the installed editor layouts and scenarios"]
    fn installed_trigger_and_area_layers_edit_save_and_undo() {
        use aa_editor::triggers::{ElementSection, TypedParamValue};
        let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap()).join("reconstruction");
        let mut ui = Ui::new(
            aa_ui::fs::DataRoot::expanded(&root),
            aa_ui::layout::Screen { width: 1024, height: 768 },
        );
        let mut editor = Editor::open(&ui, &root);
        let berlin = editor
            .maps
            .iter()
            .position(|p| stem(p).eq_ignore_ascii_case("(2v2)Berlin"))
            .unwrap();
        editor.load(&ui, berlin);
        assert!(editor.canvas.is_some(), "{}", editor.status);
        // The original layer layout and element catalog are installed.
        assert_eq!(editor.trig_art.s("layer_triggers_TriggerAddEventPushButton_Client_View_text"), "+ Event");
        assert_eq!(editor.trig_art.s("ma_area"), "Area");
        assert_eq!(editor.trig_art.s("ma_localized_string"), "Localized String");
        assert_eq!(editor.trig_art.element(14).unwrap().format, "%1 is inside %2.");
        let original = editor.canvas.as_ref().unwrap().doc.encode().unwrap();

        let mut draw = DrawList::default();
        let mut frame = |editor: &mut Editor, x: f32, y: f32, keys: &[(KeyCode, Option<String>)], ctrl: bool| {
            for pressed in [true, false] {
                let pointer = PointerInput {
                    pos: Some(Vec2::new(x, y)),
                    left_pressed: pressed && keys.is_empty(),
                    left_released: !pressed && keys.is_empty(),
                    ..Default::default()
                };
                let k: &[(KeyCode, Option<String>)] = if pressed { keys } else { &[] };
                assert!(editor.frame(&mut ui, &mut draw, (1024, 768), &pointer, false, k, ctrl));
            }
        };
        let ux = |x: f32| x + 4.;

        // Areas layer: New Box at the view centre.
        frame(&mut editor, ux(296.), 33., &[], false);
        assert_eq!(editor.canvas.as_ref().unwrap().tab, EditorTab::Areas);
        let areas_before = editor.canvas.as_ref().unwrap().doc.areas().len();
        frame(&mut editor, ux(761.), 301., &[], false);
        let c = editor.canvas.as_ref().unwrap();
        assert_eq!(c.doc.areas().len(), areas_before + 1, "{}", editor.status);
        let area = c.doc.areas().into_iter().find(|a| Some(a.placement_index) == c.selected_area).unwrap();
        // Rename it through its name box: focus, type, Enter.
        frame(&mut editor, ux(840.), 370., &[], false);
        frame(&mut editor, ux(840.), 370., &[(KeyCode::KeyB, Some("BridgeZone".into()))], false);
        frame(&mut editor, ux(840.), 370., &[(KeyCode::Enter, None)], false);
        let c = editor.canvas.as_ref().unwrap();
        assert!(c.doc.areas().iter().any(|a| a.label == "BridgeZone"), "{}", editor.status);

        // Triggers layer: New trigger, + Event (actor enters area), area parameter.
        frame(&mut editor, ux(234.), 33., &[], false);
        assert_eq!(editor.canvas.as_ref().unwrap().tab, EditorTab::Triggers);
        let triggers_before = editor.canvas.as_ref().unwrap().doc.triggers().triggers().len();
        frame(&mut editor, ux(76.), 649., &[], false);
        assert_eq!(editor.canvas.as_ref().unwrap().doc.triggers().triggers().len(), triggers_before + 1);
        frame(&mut editor, ux(298.), 649., &[], false);
        let c = editor.canvas.as_ref().unwrap();
        let ti = c.trig.selected.unwrap();
        assert_eq!(c.trig.element, Some((ElementSection::Events, 0)));
        // Parameter drop-down -> "2: Area", then the area in the specifics drop-down.
        frame(&mut editor, ux(899.), 571., &[], false);
        frame(&mut editor, ux(899.), 543., &[], false);
        assert_eq!(editor.canvas.as_ref().unwrap().trig.param, 1);
        frame(&mut editor, ux(640.), 645., &[], false);
        let rows = editor.canvas.as_ref().unwrap().doc.areas().len().min(7) as f32;
        let bridge_row = editor
            .canvas
            .as_ref()
            .unwrap()
            .doc
            .areas()
            .iter()
            .position(|a| a.label == "BridgeZone")
            .unwrap() as f32;
        frame(&mut editor, ux(640.), 628. - rows * 22. + bridge_row * 22. + 11., &[], false);
        let c = editor.canvas.as_ref().unwrap();
        let p = &c.doc.triggers().trigger_at(ti).unwrap().events[0].parameters[1];
        assert_eq!(p.as_typed(), Some(TypedParamValue::Area(area.serialized_id)), "{}", editor.status);
        // Trigger name through its edit box.
        frame(&mut editor, ux(737.), 404., &[], false);
        frame(&mut editor, ux(737.), 404., &[(KeyCode::KeyA, Some("Ambush".into()))], false);
        frame(&mut editor, ux(737.), 404., &[(KeyCode::Enter, None)], false);
        // + Effect: display banner with localized text typed in its edit box.
        frame(&mut editor, ux(298.), 688., &[], false);
        let c = editor.canvas.as_ref().unwrap();
        assert_eq!(c.trig.element, Some((ElementSection::Actions, 0)));
        assert_eq!(c.doc.triggers().trigger_at(ti).unwrap().name(), "Ambush");
        frame(&mut editor, ux(620.), 656., &[], false);
        frame(&mut editor, ux(620.), 656., &[(KeyCode::KeyH, Some("Hold the bridge!".into()))], false);
        frame(&mut editor, ux(620.), 656., &[(KeyCode::Enter, None)], false);
        let c = editor.canvas.as_ref().unwrap();
        let banner = &c.doc.triggers().trigger_at(ti).unwrap().actions[0];
        let Some(TypedParamValue::LocalizedKey(key)) = banner.parameters[0].as_typed() else { panic!() };
        assert_eq!(c.doc.triggers().map_strings().get(&key), Some("Hold the bridge!"));
        assert!(c.element_sentence(&editor.trig_art, banner).contains("Hold the bridge!"));

        // The saved bytes reload in the editor and in the custom game's loader.
        let bytes = c.doc.encode().unwrap();
        let reloaded = aa_editor::terrain::Document::open(bytes.clone(), |_| true).unwrap();
        assert!(reloaded.areas().iter().any(|a| a.label == "BridgeZone"));
        assert!(reloaded.triggers().triggers().iter().any(|t| t.name() == "Ambush"));
        let data = editor.data().unwrap();
        aa_play::GameMap::load_file("Edited", bytes, &data, None).unwrap();

        // Ctrl+Z all the way back gives the original map.
        for _ in 0..64 {
            if editor.canvas.as_ref().unwrap().undo.is_empty() {
                break;
            }
            frame(&mut editor, ux(300.), 200., &[(KeyCode::KeyZ, None)], true);
        }
        let c = editor.canvas.as_ref().unwrap();
        assert_eq!(c.doc.changes(), 0);
        assert_eq!(c.doc.encode().unwrap(), original);
    }
}
