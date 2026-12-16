//! The UI runtime: data, the Root widget, layout, draw list and input.
//!
//! * `KKC_UI` constructor `0x5CAE30` (render level +0xDC = 0), template lists
//!   `0x5C5060`, Root `"ui/shared/root.tgi:Root"` (`0x5F32F0`, `0x5C5C70`).
//! * Connect/Disconnect `0x5C0FB0`/`0x5C1920`: a shown top-level widget is a
//!   child of Root (append); "show" helpers re-append to bring it to front.
//! * Draw order: depth-first pre-order of the root view-element tree; each
//!   view element takes a layer number from a pre-order counter (`0x5E17E0`
//!   / group `0x5E1BA0`). Non-blended sprites form one render list and
//!   blended sprites a second one drawn after it (see `draw_list`).

use crate::draw::{DrawCmd, DrawKind, DrawList, Quad, Text, Video};
use crate::layout::{Precision, Rect, Reference, Screen, VeLayout, layout_ve};
use crate::resources::{AVars, StringTable, load_fonts};
use crate::sprite::{self, PieceStyle, blend_of, decal_fit, directional_pieces, nine_slice_rects, piece_quads};
use crate::state::{self, ve_visible, widget_flag};
use crate::text::{FontDef, FontFace, TtfMetrics};
use crate::tgi::TgiStore;
use crate::ve::{VeKind, ViewElement};
use crate::widget::{Widget, WidgetClass};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

/// Every input of one label text rebuild (bit patterns of the floats).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct LabelKey {
    text: String,
    font: String,
    rect: [u32; 4],
    clip: [u32; 4],
    justify: u8,
    multiline: bool,
    color: [u32; 4],
    background: [u32; 4],
    scroll: u32,
}

/// The label view element fields the text rebuild reads.
#[derive(Clone, Debug)]
pub struct LabelSpec<'a> {
    pub font: &'a str,
    pub rect: Rect,
    /// Clipped amounts (left, top, right, bottom) of the outer rect.
    pub clip: [f32; 4],
    pub justify: crate::ve::Justify,
    pub multiline: bool,
    pub color: [f32; 4],
    pub background: [f32; 4],
    /// Edit box horizontal scroll (text object +0x74 offset).
    pub scroll: f32,
}

#[cfg(test)]mod view_random_tests{
    use super::*;
    #[test]
    #[ignore="loads actual UI data; no native game/window/GPU"]
    fn actual_ui_constructor_random_state_is_not_current_before_reseed(){
        let fixture:serde_json::Value=serde_json::from_str(include_str!("../../../research/development10/view-object-init/native-ui-random.json")).unwrap();
        let rows=fixture["rows"].as_array().unwrap();assert_eq!(rows.len(),6);
        let mut ui=Ui::new(crate::fs::DataRoot::workspace_default(),Screen{width:1280,height:720});
        assert_eq!(ui.random_d4.state,rows[0]["seed"].as_u64().unwrap()as u32);
        for row in rows{assert_eq!(row["values"],rows[0]["values"]);}
        assert!(ui.next_view_random_word_d4().is_err());ui.clear();assert!(ui.next_view_random_word_d4().is_err());
        assert_eq!(ui.random_d4.state,rows[0]["seed"].as_u64().unwrap()as u32);
        //This separately verifies the integer primitive against the native
        //constructor stream; it does not substitute it for initialized UI+D4.
        let mut primitive=aa_simulation::NativeRng::default();
        for draw in rows[0]["values"].as_array().unwrap(){assert_eq!(primitive.next_u32(),draw["value"].as_u64().unwrap()as u32);assert_eq!(primitive.state,draw["state"].as_u64().unwrap()as u32);}
    }
}

/// A widget mover (`0x5C14A0`): from / to raw positions (reference
/// units), the start time and the duration `ftol(seconds * 1000)` ms.
#[derive(Clone, Debug, PartialEq)]
pub struct Mover {
    pub path: String,
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub start_ms: u64,
    pub duration_ms: u32,
}

impl Mover {
    /// `0x5C1510`: elapsed / duration (1 when the duration is 0).
    pub fn progress(&self, now_ms: u64) -> f32 {
        if self.duration_ms == 0 {
            return 1.0;
        }
        now_ms.saturating_sub(self.start_ms) as f32 / self.duration_ms as f32
    }
}

/// An event produced by input handling.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UiEvent {
    /// A button fired its console command string.
    Command { widget: String, command: String },
    /// A slider with a code functor changed its value (`SetValueNotify`).
    Value { widget: String, value: f32 },
    /// A sound the original plays here (`set_sound`, `sound_clicked`,
    /// `sound_open` ...), by audio IDS.
    Sound { name: String },
    /// An owned drop-down's functor (`0x5DC4B0`): the entry picked.
    Select { widget: String, index: usize, param: String },
    /// A selectable panel was selected (`0x5DC540` input, group
    /// `0x5DC6E0`).
    Selected { widget: String, tag: u64 },
    /// Text for the system clipboard (`EditboxCopy` / `EditboxCut`).
    Clipboard { text: String },
    /// A minimap press, double click or drag step: the world point as
    /// fractions of the map size (`0x5D77A0` / `0x5D7830` jump the camera).
    Minimap { widget: String, u: f32, v: f32 },
}

/// How the two render lists combine (see `Ui::draw_list`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DepthMode {
    /// Depth-tested layers: tree order.
    #[default]
    Layers,
    /// No depth test: all opaque sprites, then all blended ones.
    TwoLists,
}

/// Pointer buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
}

/// Snapshot of public scalar configuration fields that affect layout or
/// rendering, so direct edits to them are folded into [`Ui::visual_generation`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VisualConfig {
    screen: Screen,
    reference: [u32; 2],
    precision: Precision,
    render_level: i32,
    depth_mode: DepthMode,
}

impl VisualConfig {
    #[inline]
    fn mix(mut x: u64) -> u64 {
        x ^= x >> 30;
        x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x ^= x >> 27;
        x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }

    fn fingerprint(self) -> u64 {
        let mut h = Self::mix(((self.screen.width as u32 as u64) << 32) | (self.screen.height as u32 as u64));
        h = Self::mix(h ^ (((self.reference[0] as u64) << 32) | (self.reference[1] as u64)));
        let flags = ((self.precision as u64) << 8) | (self.depth_mode as u64);
        Self::mix(h ^ (((self.render_level as u32 as u64) << 16) | flags))
    }
}

pub struct Ui {
    ///Sole UI+D4 random stream.5CAFD0 invokes the actual85D870 constructor;
    ///it is distinct from the authoritative simulation RNG and is not reset
    ///by clearing widgets or beginning another VWorld.
    pub(crate) random_d4:aa_simulation::NativeRng,
    pub(crate) random_initialized:bool,
    pub(crate) random_identity:Arc<()>,
    pub store: TgiStore,
    pub strings: StringTable,
    pub avars: AVars,
    pub fonts: HashMap<String, FontDef>,
    pub screen: Screen,
    pub reference: Reference,
    pub precision: Precision,
    /// UI render level (`KKC_UI`+0xDC, 0 at construction).
    pub render_level: i32,
    pub root: Widget,
    ttf_cache: HashMap<String, Option<Arc<TtfMetrics>>>,
    /// Font atlas tables for the current screen (`0x708B30`), built on use.
    ui_fonts: Option<Arc<crate::fonts::UiFonts>>,
    /// `character_sets.tgi` (min, max, undisplayable, spacing standin).
    char_sets: Vec<(u32, u32, u32, u32)>,
    /// Ellipsis sizes per font id (`font+0x10/+0x14`).
    ellipsis_cache: HashMap<u32, [f32; 2]>,
    tex_size_cache: HashMap<String, Option<(u32, u32)>>,
    /// Raw texture path -> resolved canonical path and size. The data layers
    /// do not change while a screen size/skin is current, so the resolution
    /// (`0x490ED0`) and file lookups run once per path instead of per frame.
    tex_raw_cache: HashMap<String, (String, Option<(u32, u32)>)>,
    /// Image hints from detached widget preparation only. The render path
    /// still chooses the variant and owns all graphics resources.
    prepared_art: Vec<(String, crate::draw::Blend, u8)>,
    /// Label text rebuilds (`0x735B90`) of the last two draw lists, keyed by
    /// every input of the rebuild. The original keeps a label's text object
    /// until its text or area changes; a frame that draws the same label
    /// reuses the identical result instead of rebuilding it. Entries not
    /// drawn for a whole frame are dropped, so this never grows.
    label_cache: HashMap<LabelKey, Arc<crate::rdraw::DrawnText>>,
    label_cache_previous: HashMap<LabelKey, Arc<crate::rdraw::DrawnText>>,
    label_cache_precision: Precision,
    pub(crate) hovered: Option<String>,
    pub(crate) pressed: Option<String>,
    pub events: Vec<UiEvent>,
    /// Open drop-downs whose list box sits in the UI overlay
    /// (`[0xB3653C]+0x74`), by path.
    pub(crate) overlay: Vec<String>,
    /// Input capture stack (`0x5E0840`): open drop-downs, the focused
    /// edit box.
    pub(crate) capture: Vec<String>,
    /// Running grip drag: grip path and the press position (px).
    pub(crate) drag: Option<(String, f32, f32)>,
    /// Deferred callbacks (UI queue `0x5C3EB0`).
    pub(crate) queue: Vec<crate::ui_controls::Deferred>,
    /// Clock of the last `update` (ms).
    pub now_ms: u64,
    /// Render list combination (the loading screen uses `TwoLists`).
    pub depth_mode: DepthMode,
    /// The message system (`0xB399B0`) the message logs show.
    pub messages: crate::message_log::MessageSystem,
    /// User variables (`0xB39938`): defaults + the caller's saved values.
    pub uvars: crate::uvars::UVars,
    /// The minimap being dragged (its drag tracker, vt 0xA6F2C4).
    pub(crate) minimap_drag: Option<String>,
    /// Widget movers (UI+0xA4 list, `0x5C3260` / `0x5C28B0`).
    pub(crate) movers: Vec<Mover>,
    /// Registered edit boxes in activation order (UI+0x170).
    pub(crate) editboxes: Vec<String>,
    /// `hotkeys_ui.txt` entries (loaded on first use).
    pub(crate) hotkeys: Option<Vec<crate::hotkeys::Hotkey>>,
    /// Top-level widget that receives all input (message boxes).
    pub modal: Option<String>,
    /// The request of the message box on screen.
    pub message_box: Option<crate::message_box::MessageBoxRequest>,
    /// Unconnected game dialog for the current HUD. Contains no request or focus.
    pub(crate) prepared_game_box: Option<Box<crate::message_box::Template>>,
    /// Monotonic counter bumped whenever visual UI state mutates.
    visual_gen: u64,
    /// Generation and config snapshot after the last completed [`Self::layout`].
    laid_out: Option<(u64, VisualConfig)>,
    /// [`Self::visual_generation`] after the last completed `sync_labels`.
    labels_synced: Option<u64>,
    /// Cached idle `mouse_move` pick: `(visual_generation(), x.to_bits(), y.to_bits())`.
    pub(crate) last_hover_pick: Option<(u64, u32, u32)>,
}

/// Path segments of a widget's children: the name, with `#k` appended for
/// the k-th (k > 0) of several children sharing a name.
pub fn child_segments(w: &Widget) -> Vec<String> {
    child_occurrences(w)
        .map(|(_, name, k)| if k == 0 { name.to_owned() } else { format!("{name}#{k}") })
        .collect()
}

/// Hidden and detached siblings also count towards the path used by input.
/// Small groups (e.g. a button and its client) need no heap storage. Keep
/// large groups such as scroll lists linear in the number of entries.
fn child_occurrences(w: &Widget) -> impl Iterator<Item = (&Widget, &str, usize)> {
    let mut seen = HashMap::new();
    w.children.iter().enumerate().map(move |(i, child)| {
        let name = child.name.trim_start_matches('/');
        let k = if w.children.len() <= 8 {
            w.children[..i].iter().filter(|c| c.name.trim_start_matches('/').eq_ignore_ascii_case(name)).count()
        } else {
            let next = seen.entry(name.to_ascii_lowercase()).or_insert(0);
            let k = *next;
            *next += 1;
            k
        };
        (child, name, k)
    })
}

/// Resolve `A/B#2/C` below `w` (`#k` = the k-th child of that name).
pub(crate) fn path_mut<'a>(w: &'a mut Widget, path: &str) -> Option<&'a mut Widget> {
    let mut at = w;
    for part in path.split('/').filter(|p| !p.is_empty()) {
        let (name, k) = match part.split_once('#') {
            Some((n, k)) => (n, k.parse::<usize>().ok()?),
            None => (part, 0),
        };
        let name = name.trim_start_matches('/');
        at = at.children.iter_mut().filter(|c| c.name.trim_start_matches('/').eq_ignore_ascii_case(name)).nth(k)?;
    }
    Some(at)
}

pub(crate) fn path_ref<'a>(w: &'a Widget, path: &str) -> Option<&'a Widget> {
    let mut at = w;
    for part in path.split('/').filter(|p| !p.is_empty()) {
        let (name, k) = match part.split_once('#') {
            Some((n, k)) => (n, k.parse::<usize>().ok()?),
            None => (part, 0),
        };
        let name = name.trim_start_matches('/');
        at = at.children.iter().filter(|c| c.name.trim_start_matches('/').eq_ignore_ascii_case(name)).nth(k)?;
    }
    Some(at)
}

fn text_resolver(strings: &StringTable) -> impl Fn(&str) -> String + '_ {
    move |v: &str| strings.resolve(v)
}

impl Ui {
    /// Load templates, strings, AVars and fonts; create an empty Root.
    pub fn new(root: crate::fs::DataRoot, screen: Screen) -> Self {
        let mut store = TgiStore::new(root);
        store.load_ui_templates();
        let strings = StringTable::load(&mut store);
        let avars = AVars::load(&mut store);
        let fonts = load_fonts(&mut store);
        let reference = Reference {
            width: avars.float("InterfacePositioningWidth").unwrap_or(1024.0),
            height: avars.float("InterfacePositioningHeight").unwrap_or(768.0),
        };
        let mut ui = Self::empty(store, strings, avars, fonts, screen, reference);
        ui.messages = crate::message_log::MessageSystem::load(&mut ui.store);
        ui.uvars = crate::uvars::UVars::load(&mut ui.store);
        let mut root = std::mem::replace(&mut ui.root, Widget::new(WidgetClass::Static, "", false));
        ui.load_widget(&mut root, None);
        ui.root = root;
        ui
    }

    fn empty(store: TgiStore, strings: StringTable, avars: AVars, fonts: HashMap<String, FontDef>, screen: Screen, reference: Reference) -> Self {
        Ui {
            random_d4:aa_simulation::NativeRng::default(),
            random_initialized:false,
            random_identity:Arc::new(()),
            store,
            strings,
            avars,
            fonts,
            screen,
            reference,
            precision: Precision::Pc24,
            render_level: 0,
            root: Widget::new(WidgetClass::TopLevel, "ui/shared/root.tgi:Root", false),
            ttf_cache: HashMap::new(),
            ui_fonts: None,
            char_sets: Vec::new(),
            ellipsis_cache: HashMap::new(),
            tex_size_cache: HashMap::new(),
            tex_raw_cache: HashMap::new(),
            prepared_art: Vec::new(),
            label_cache: HashMap::new(),
            label_cache_previous: HashMap::new(),
            label_cache_precision: Precision::Pc24,
            hovered: None,
            pressed: None,
            events: Vec::new(),
            overlay: Vec::new(),
            capture: Vec::new(),
            drag: None,
            queue: Vec::new(),
            now_ms: 0,
            depth_mode: DepthMode::Layers,
            hotkeys: None,
            minimap_drag: None,
            movers: Vec::new(),
            editboxes: Vec::new(),
            messages: Default::default(),
            uvars: Default::default(),
            modal: None,
            message_box: None,
            prepared_game_box: None,
            visual_gen: 1,
            laid_out: None,
            labels_synced: None,
            last_hover_pick: None,
        }
    }

    #[inline]
    fn visual_config(&self) -> VisualConfig {
        VisualConfig {
            screen: self.screen,
            reference: [self.reference.width.to_bits(), self.reference.height.to_bits()],
            precision: self.precision,
            render_level: self.render_level,
            depth_mode: self.depth_mode,
        }
    }

    /// Generation token for all visual UI state (layout and [`DrawList`]).
    ///
    /// Changes whenever any layout- or render-visible state mutates, including
    /// direct edits to public visual config fields (`screen`, `reference`,
    /// `precision`, `render_level`, `depth_mode`). Remains stable across
    /// read-only queries and no-op `update()` / `mouse_move()` calls so
    /// callers can safely cache `layout()` and `draw_list()`.
    pub fn visual_generation(&self) -> u64 {
        let cfg = self.visual_config().fingerprint();
        VisualConfig::mix(self.visual_gen.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ cfg)
    }

    /// Mark visual UI state dirty (e.g. after mutating [`Self::root`] directly).
    pub fn mark_dirty(&mut self) {
        self.visual_gen = self.visual_gen.wrapping_add(1);
        self.last_hover_pick = None;
    }

    /// Whether [`Self::layout`] needs to run before reading rects or drawing.
    pub fn is_layout_dirty(&self) -> bool {
        self.laid_out != Some((self.visual_gen, self.visual_config()))
    }

    /// Run [`Self::layout`] only when visual state or configuration has changed
    /// since the last completed layout. Returns `true` if layout ran.
    pub fn layout_if_dirty(&mut self) -> bool {
        if !self.is_layout_dirty() {
            return false;
        }
        self.layout();
        true
    }

    /// Update [`Self::render_level`], marking visual state dirty if it changed.
    pub fn set_render_level(&mut self, level: i32) {
        if self.render_level != level {
            self.render_level = level;
            self.mark_dirty();
        }
    }

    /// Update [`Self::depth_mode`], marking visual state dirty if it changed.
    pub fn set_depth_mode(&mut self, mode: DepthMode) {
        if self.depth_mode != mode {
            self.depth_mode = mode;
            self.mark_dirty();
        }
    }

    /// Mutate [`Self::root`] directly while keeping [`Self::visual_generation`]
    /// coherent.
    pub fn with_root_mut<R>(&mut self, f: impl FnOnce(&mut Widget) -> R) -> R {
        let out = f(&mut self.root);
        self.mark_dirty();
        out
    }

    /// Set the requested visibility (flag bit 0) of the widget at
    /// `path` below Root, bumping [`Self::visual_generation`] only if it changed.
    pub fn set_visible(&mut self, path: &str, visible: bool) -> bool {
        let mut changed = false;
        let found = match path_mut(&mut self.root, path) {
            Some(w) => {
                let old = w.flags;
                w.set_visible(visible);
                changed = w.flags != old;
                true
            }
            None => false,
        };
        if changed {
            self.mark_dirty();
        }
        found
    }

    /// Set the requested enabled flag of the widget at `path` below Root,
    /// bumping [`Self::visual_generation`] only if it changed.
    pub fn set_enabled(&mut self, path: &str, enabled: bool) -> bool {
        let mut changed = false;
        let found = match path_mut(&mut self.root, path) {
            Some(w) => {
                let old = w.flags;
                w.set_enabled(enabled);
                changed = w.flags != old;
                true
            }
            None => false,
        };
        if changed {
            self.mark_dirty();
        }
        found
    }

    /// Static inputs only. Parsed templates and strings share immutable
    /// storage. This loader has no live controls, message log, user settings,
    /// platform font objects or application RNG state.
    pub fn widget_loader(&self) -> Self {
        Self::empty(self.store.clone(), self.strings.clone(), self.avars.clone(), HashMap::new(), self.screen, self.reference)
    }

    /// Resolve icons via the exact path and header reader used by draw_ve.
    /// This does not lay out, activate, draw or advance any widget.
    pub fn prepare_texture(&mut self, path: &str) {
        // Assigned ability, group and command icons use DecalVE's defaults.
        self.prepare_art(path, false, 0);
    }

    fn prepare_art(&mut self, path: &str, alpha_blending: bool, effect: u8) {
        let (canonical, size) = self.tex_size(path);
        if size.is_some() {
            let hint = (canonical, blend_of(alpha_blending), effect);
            if !self.prepared_art.contains(&hint) {
                self.prepared_art.push(hint);
            }
        }
    }

    /// Ordinary widget sprites use clamped addressing, including the pieces
    /// of tiled decals. These hints have already selected the resolution.
    pub fn take_prepared_art(&mut self) -> Vec<(String, crate::draw::Blend, u8)> {
        std::mem::take(&mut self.prepared_art)
    }

    pub fn prepare_widget_textures(&mut self, widget: &Widget) {
        fn visit(ui: &mut Ui, ve: &ViewElement) {
            let (paths, blend, effect): (&[Option<String>], _, _) = match &ve.kind {
                VeKind::Decal(d) => (std::slice::from_ref(&d.texture), d.alpha_blending, d.effect),
                VeKind::StatusBar(d) => (std::slice::from_ref(&d.texture), false, 0),
                VeKind::DecalTiled(d) => (d.textures.as_slice(), d.alpha_blending, 0),
                VeKind::DecalTiledDirectional(d) => (d.textures.as_slice(), d.alpha_blending, 0),
                _ => (&[], false, 0),
            };
            for path in paths.iter().flatten() {
                ui.prepare_art(path, blend, effect);
            }
            for child in &ve.children {
                visit(ui, child);
            }
        }
        widget.walk("", &mut |_, w| {
            for ve in w.view.iter().chain(&w.sub_ve) {
                visit(self, ve);
            }
        });
    }

    /// Startup can also prepare the CPU font table for the requested window.
    /// Leave existing metrics and all renderer-owned glyphs in place.
    pub fn accept_menu_loader(&mut self, loader: &mut Self) -> bool {
        if self.fonts != loader.fonts || self.strings.special != loader.strings.special || !self.accept_widget_loader(loader) {
            return false;
        }
        if self.ui_fonts.is_none() && loader.ui_fonts.is_some() {
            self.ui_fonts = loader.ui_fonts.take();
            if self.char_sets.is_empty() {
                self.char_sets = std::mem::take(&mut loader.char_sets);
            }
            for (key, value) in loader.ttf_cache.drain().filter(|(_, value)| value.is_some()) {
                self.ttf_cache.entry(key).or_insert(value);
            }
        }
        true
    }

    /// Accept the worker's headers only for the matching data and layout.
    /// A live UI keeps all its settings, font state and event queues.
    pub fn accept_widget_loader(&mut self, loader: &mut Self) -> bool {
        if self.screen != loader.screen || self.reference != loader.reference
            || !self.store.root.same_layers(&loader.store.root) || !self.strings.same_text(&loader.strings)
            || self.avars.values != loader.avars.values
        {
            return false;
        }
        self.tex_size_cache.extend(loader.tex_size_cache.drain().filter(|(_, v)| v.is_some()));
        self.tex_raw_cache.extend(loader.tex_raw_cache.drain().filter(|(_, v)| v.1.is_some()));
        if let Some(template) = loader.prepared_game_box.take() {
            self.prepared_game_box = Some(template);
        }
        true
    }

    ///The reached UI+D4 draw consumed by451F90 and49B900. Other native UI
    ///random consumers must borrow this same owner when they are ported.
    pub fn next_view_random_word_d4(&mut self)->Result<u32,String> {
        if !self.random_initialized{return Err("5C8650 actual application B39714 draw and85D880 UI+D4 reseed owner is required".into())}
        Ok(self.random_d4.next_u32())
    }

    /// Load a top-level widget (own `file:node`) or a child given its
    /// parent's data context.
    pub fn load_widget(&mut self, w: &mut Widget, parent_threshold: Option<i32>) {
        let strings = self.strings.clone();
        let resolve = text_resolver(&strings);
        // 0x5F2312: without a RenderThreshold node a widget takes its parent's; one
        // that has no parent yet keeps the constructor's 10 (so the letterbox's
        // render level 0x14 hides the game interface, not the root's 25)
        w.load(&mut self.store, None, parent_threshold, &resolve);
    }

    /// Connect a loaded top-level widget to Root (append = on top) and
    /// activate it (`0x5C0FB0` ShowDialog -> `0x5EE1D0`).
    pub fn connect(&mut self, w: Widget) {
        let seg = w.name.trim_start_matches('/').to_string();
        self.root.children.retain(|c| c.name != w.name || c.file != w.file);
        self.root.add_child(w);
        self.mark_dirty();
        let path = format!("{}/{seg}", self.root.name.trim_start_matches('/'));
        self.activate(&path);
    }

    /// Disconnect (`0x5C1920`): deactivate and remove from Root.
    pub fn disconnect(&mut self, name: &str) -> Option<Widget> {
        let i = self.root.children.iter().position(|c| c.name.trim_start_matches('/') == name.trim_start_matches('/'))?;
        let path = format!("{}/{}", self.root.name.trim_start_matches('/'), name.trim_start_matches('/'));
        self.deactivate(&path);
        if self.hovered.as_deref().is_some_and(|h| h == path || h.starts_with(&format!("{path}/"))) {
            self.hovered = None;
        }
        if self.pressed.as_deref().is_some_and(|h| h == path || h.starts_with(&format!("{path}/"))) {
            self.pressed = None;
        }
        let removed = self.root.children.remove(i);
        self.mark_dirty();
        Some(removed)
    }

    pub fn clear(&mut self) {
        self.root.children.clear();
        self.hovered = None;
        self.pressed = None;
        self.overlay.clear();
        self.capture.clear();
        self.drag = None;
        self.queue.clear();
        self.depth_mode = DepthMode::Layers;
        self.editboxes.clear();
        self.modal = None;
        self.message_box = None;
        self.prepared_game_box = None;
        self.mark_dirty();
    }

    /// Mutate the widget at `path` below Root (`Name/Child#k/...`).
    pub fn with_widget(&mut self, path: &str, f: impl FnOnce(&mut Widget)) -> bool {
        match path_mut(&mut self.root, path) {
            Some(w) => {
                f(w);
                self.mark_dirty();
                true
            }
            None => false,
        }
    }

    /// Set the text of a label widget (`[Label]` view element) or of a
    /// button's client label (label vtable+0xC8 SetText).
    pub fn set_label(&mut self, path: &str, text: &str) -> bool {
        let mut changed = false;
        let found = match path_mut(&mut self.root, path) {
            Some(w) => {
                let target = if w.class.is_button() {
                    let client = w.client_name.clone();
                    w.children.iter_mut().find(|c| c.name == client)
                } else {
                    Some(w)
                };
                if let Some(t) = target {
                    for ve in t.sub_ve.iter_mut().chain(t.view.iter_mut()) {
                        if let crate::ve::VeKind::Label(l) = &mut ve.kind
                            && l.text != text
                        {
                            l.text = text.to_string();
                            changed = true;
                        }
                    }
                }
                true
            }
            None => false,
        };
        if changed {
            self.mark_dirty();
        }
        found
    }

    /// The widget at `path` below Root.
    pub fn widget_by(&self, path: &str) -> Option<&Widget> {
        path_ref(&self.root, path)
    }

    /// TrueType metrics of a face (data file or system font).
    pub fn ttf_metrics(&mut self, face: &FontFace) -> Option<Arc<TtfMetrics>> {
        self.ttf(&face.face, face.bold)
    }

    pub fn set_screen(&mut self, screen: Screen) {
        if screen.width != self.screen.width || screen.height != self.screen.height {
            self.ui_fonts = None;
            self.ellipsis_cache.clear();
            self.label_cache.clear();
            self.label_cache_previous.clear();
            self.tex_size_cache.clear();
            self.tex_raw_cache.clear();
            self.prepared_art.clear();
            self.prepared_game_box = None;
            reset_label_states(&mut self.root);
            self.screen = screen;
            self.mark_dirty();
        }
    }

    /// The font atlas tables of the current screen size.
    pub fn ui_fonts(&mut self) -> Arc<crate::fonts::UiFonts> {
        if let Some(f) = &self.ui_fonts {
            return f.clone();
        }
        let defs = self.fonts.clone();
        let specials = self.strings.special.clone();
        let root = self.store.root.clone();
        let (screen, ih) = ((self.screen.width, self.screen.height), self.reference.height);
        let mut ttf = |face: &FontFace| self.ttf(&face.face, face.bold);
        let built = Arc::new(crate::fonts::UiFonts::build(&defs, &specials, screen, ih, &root, &mut ttf));
        self.ui_fonts = Some(built.clone());
        built
    }

    /// Font-system constants for the text measure (AVars, character sets).
    pub fn text_env(&mut self) -> crate::rtext::TextEnv {
        if self.char_sets.is_empty() {
            if let Ok(root) = self.store.load_file("Fonts/character_sets.tgi") {
                for s in root.children.iter().filter(|c| c.name.eq_ignore_ascii_case("Set")) {
                    let g = |k: &str| s.int(k).unwrap_or(0) as u32;
                    self.char_sets.push((g("range_min"), g("range_max"), g("undisplayable_character"), g("spacing_standin")));
                }
            }
        }
        let fonts = self.ui_fonts();
        let av = |k: &str, d: f32| self.avars.float(k).unwrap_or(d);
        let default_ids = self.avars.get("TextFontIDSDefault").unwrap_or("small").to_string();
        crate::rtext::TextEnv {
            precision: self.precision,
            default_font: fonts.id(&default_ids),
            undisplayable: av("TextDefaultUndisplayableCharacter", 149.0) as u32,
            fallback: av("TextFallbackDefaultUndisplayableCharacter", 35.0) as u32,
            standin: av("TextDefaultSpacingStandinCharacter", 116.0) as u32,
            sets: self.char_sets.clone(),
            // registration defaults 27.0f (0x402DF7 / 0x402E3D)
            world_scale: av("TextWorldScaleFactor", 27.0),
            baseline_scale: av("TextBaselineScaleFactor", 27.0),
            screen: (self.screen.width as f32, self.screen.height as f32),
            reference: (self.reference.width, self.reference.height),
            ellipsis: self.strings.resolve("#grammar_ellipsis"),
        }
    }

    /// `0x735C00`: size of `text` in reference units for the font IDS,
    /// wrapped at `wrap` reference units (0 = no wrap): (w, h, rows).
    pub fn measure_text(&mut self, font_ids: &str, text: &str, wrap: f32) -> (f32, f32, i32) {
        let env = self.text_env();
        let fonts = self.ui_fonts();
        let id = fonts.id(font_ids);
        let rt = crate::rtext::RText { env: &env, table: fonts.as_ref() };
        match rt.ref_extent(text, id, false, false, wrap) {
            crate::rtext::Measured::Done { size, rows, .. } => (size[0], size[1], rows.unwrap_or(0)),
            crate::rtext::Measured::Hang => (0.0, 0.0, 0),
        }
    }

    /// `0x735D50` for a font IDS: (truncated, text) fitting `w` pixels.
    pub fn ellipsis_text(&mut self, font_ids: &str, text: &str, w: f32) -> (bool, String) {
        let env = self.text_env();
        let fonts = self.ui_fonts();
        let id = fonts.id(font_ids);
        let mut cache = self.ellipsis_cache.get(&id).copied();
        let rt = crate::rtext::RText { env: &env, table: fonts.as_ref() };
        let r = rt.ellipsis(text, w, 0.0, id, &mut cache);
        if let Some(c) = cache {
            self.ellipsis_cache.insert(id, c);
        }
        r
    }

    /// The label text rebuild `0x735B90` as the view element sets it up
    /// (`0x5E2C90`): area = the clipped outer rect, origin = (-clip left -
    /// edit box scroll, -clip top), colour VE+0xD4, highlight colour
    /// VE+0xE4 (`background_color`).
    pub fn label_rebuild(&mut self, text: &str, l: &LabelSpec) -> crate::rdraw::DrawnText {
        let env = self.text_env();
        let fonts = self.ui_fonts();
        let params = crate::rdraw::DrawParams {
            font: fonts.id(l.font),
            color: l.color,
            highlight: l.background,
            origin: (-l.clip[0] - l.scroll, -l.clip[1]),
            area: [l.rect.l, l.rect.t, l.rect.r, l.rect.b],
            justify: match l.justify {
                crate::ve::Justify::Left => 0,
                crate::ve::Justify::Center => 1,
                crate::ve::Justify::Right => 2,
            },
            multiline: l.multiline,
            fixed: false,
            debug_tint: false,
        };
        crate::rdraw::RDraw { env: &env, table: fonts.as_ref() }.rebuild(text, &params)
    }

    /// Select the nation skin (`Skins/<NATION>`) used for in-game art.
    pub fn set_skin(&mut self, nation: Option<&str>, skins_root: impl Into<std::path::PathBuf>) {
        if nation.is_none() && self.store.root.skin().is_none() {
            return;
        }
        self.store.root.set_skin(nation, skins_root);
        self.tex_size_cache.clear();
        self.tex_raw_cache.clear();
        self.prepared_art.clear();
        self.prepared_game_box = None;
        self.label_cache.clear();
        self.label_cache_previous.clear();
        self.mark_dirty();
    }

    /// [`Ui::label_rebuild`] through the two-frame cache used by the draw list.
    fn label_rebuild_cached(&mut self, text: &str, l: &LabelSpec) -> Arc<crate::rdraw::DrawnText> {
        if self.label_cache_precision != self.precision {
            self.label_cache.clear();
            self.label_cache_previous.clear();
            self.label_cache_precision = self.precision;
        }
        let bits = |v: [f32; 4]| v.map(f32::to_bits);
        let key = LabelKey {
            text: text.to_string(),
            font: l.font.to_string(),
            rect: bits([l.rect.l, l.rect.t, l.rect.r, l.rect.b]),
            clip: bits(l.clip),
            justify: match l.justify {
                crate::ve::Justify::Left => 0,
                crate::ve::Justify::Center => 1,
                crate::ve::Justify::Right => 2,
            },
            multiline: l.multiline,
            color: bits(l.color),
            background: bits(l.background),
            scroll: l.scroll.to_bits(),
        };
        if let Some(hit) = self.label_cache.get(&key) {
            return hit.clone();
        }
        let drawn = match self.label_cache_previous.remove(&key) {
            Some(hit) => hit,
            None => Arc::new(self.label_rebuild(text, l)),
        };
        self.label_cache.insert(key, drawn.clone());
        drawn
    }

    // ------------------------------------------------------------ layout

    /// Lay out the whole tree (`0x5E34B0` per view element).
    pub fn layout(&mut self) {
        let mut changed = self.root.update_effective_changed(true, true);
        let (screen, reference, p) = (self.screen, self.reference, self.precision);
        changed |= layout_widget(&mut self.root, None, screen, reference, p);
        if changed {
            self.mark_dirty();
        }
        self.laid_out = Some((self.visual_gen, self.visual_config()));
    }

    // ------------------------------------------------------------ drawing

    fn tex_size(&mut self, raw: &str) -> (String, Option<(u32, u32)>) {
        if let Some(hit) = self.tex_raw_cache.get(raw) {
            return hit.clone();
        }
        let resolved = self.tex_size_uncached(raw);
        self.tex_raw_cache.insert(raw.to_string(), resolved.clone());
        resolved
    }

    fn tex_size_uncached(&mut self, raw: &str) -> (String, Option<(u32, u32)>) {
        let path = crate::fs::resolve_resolution_path(raw, self.screen.width, |p| self.store.root.exists(p));
        let Some((canonical, file)) = self.store.root.canonical_file(&path) else {
            return (if path.starts_with('/') { path } else { format!("/{path}") }, None);
        };
        if let Some(s) = self.tex_size_cache.get(&canonical) {
            return (canonical, *s);
        }
        let size = std::fs::File::open(file).ok().and_then(crate::fs::header_size);
        self.tex_size_cache.insert(canonical.clone(), size);
        (canonical, size)
    }

    fn ttf(&mut self, face: &str, bold: bool) -> Option<Arc<TtfMetrics>> {
        let key = format!("{face}|{bold}");
        if let Some(m) = self.ttf_cache.get(&key) {
            return m.clone();
        }
        let bytes = if face.to_ascii_lowercase().ends_with(".ttf") {
            self.store.root.read(face).ok()
        } else {
            // GDI face name: the system font file (Windows Fonts folder)
            let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
            let stem = face.to_ascii_lowercase().replace(' ', "");
            let candidates = if bold { vec![format!("{stem}bd.ttf"), format!("{stem}.ttf")] } else { vec![format!("{stem}.ttf")] };
            candidates.iter().find_map(|c| std::fs::read(std::path::Path::new(&windir).join("Fonts").join(c)).ok())
        };
        let m = bytes.and_then(TtfMetrics::parse).map(Arc::new);
        self.ttf_cache.insert(key, m.clone());
        m
    }

    /// Font face for an IDS at the current screen height.
    pub fn font_face(&self, ids: &str) -> Option<FontFace> {
        let def = self
            .fonts
            .get(&ids.to_ascii_lowercase())
            .or_else(|| self.fonts.get(&self.avars.get("TextFontIDSDefault").unwrap_or("small").to_ascii_lowercase()))?;
        def.face_for(self.screen.height, self.reference.height)
    }

    /// Synchronize persistent `TGC_LabelVE` / `KKC_RScreenText` area and
    /// translation state (`0x5E3910`, `0x7311A0`) for every visible label.
    pub(crate) fn sync_labels(&mut self) {
        let p = self.precision;
        let level = self.render_level;
        sync_widget_labels(&mut self.root, level, p);
        self.labels_synced = Some(self.visual_generation());
    }

    pub(crate) fn sync_labels_if_dirty(&mut self) {
        if self.labels_synced != Some(self.visual_generation()) {
            self.sync_labels();
        }
    }

    /// Build the draw list for the current state.
    pub fn draw_list(&mut self) -> DrawList {
        self.sync_labels();
        let mut out = DrawList {
            screen: [self.screen.width, self.screen.height],
            skin: self.store.root.skin().map(str::to_string),
            commands: Vec::new(),
        };
        let root = std::mem::replace(&mut self.root, Widget::new(WidgetClass::Static, "", false));
        // Reuse the path buffers during traversal. Only emitted commands
        // need to own their widget and view-element paths.
        let mut path = String::new();
        let mut ve_path = String::new();
        self.draw_widget(&root, &mut path, root.name.trim_start_matches('/'), 0, &mut ve_path, &mut out);
        // the UI overlay (open drop-down list boxes) draws above the tree
        for mut dd in self.overlay.clone() {
            let rel = dd.split_once('/').map(|(_, r)| r).unwrap_or("");
            if let Some(lb) = path_ref(&root, rel).and_then(|d| d.child("Listbox")) {
                self.draw_widget(lb, &mut dd, "Listbox", 0, &mut ve_path, &mut out);
            }
        }
        self.root = root;
        // labels this list drew stay cached for the next one; the rest leave
        std::mem::swap(&mut self.label_cache_previous, &mut self.label_cache);
        self.label_cache.clear();
        // Two render lists (0x743750): non-blended sprites (0x742CC0: blend
        // off, z-write on) render before blended ones (0x742630: blend on,
        // z-write off); every view element takes a layer from one pre-order
        // counter over the whole tree (0x5C2420 -> vtable+0x40, 0x5E17E0)
        // and sprites sit at z = far - layer * far * 2^-24 (0x744677,
        // 0x744BB0). In the menus a later layer always covers an earlier
        // one whatever its list (the original options dialog hides the main
        // menu and its drop-down fields cover the earlier label bars,
        // reconstruction/native-game/qa/controls-v12-original-default-video.png):
        // the depth test resolves the layers, which is tree (painter's)
        // order. The loading screen instead shows its earlier blended
        // briefing box over the later opaque loading art (03-launch.png):
        // INFERRED, it is drawn by the loader's own present path without the
        // depth test, i.e. the two lists in order ([`DepthMode::TwoLists`]).
        if self.depth_mode == DepthMode::TwoLists {
            let (opaque, blended): (Vec<DrawCmd>, Vec<DrawCmd>) = out.commands.drain(..).partition(|c| match &c.kind {
                DrawKind::Quad(q) => q.blend != crate::draw::Blend::Alpha,
                DrawKind::Text(_) => false,
                DrawKind::Video(_) | DrawKind::External { .. } => true,
            });
            out.commands = opaque;
            out.commands.extend(blended);
        }
        out
    }

    fn draw_widget(&mut self, w: &Widget, path: &mut String, seg: &str, occurrence: usize, ve_path: &mut String, out: &mut DrawList) {
        if w.flags & widget_flag::SHOWN == 0 || !w.loaded {
            return;
        }
        let parent_len = path.len();
        if parent_len > 0 {
            path.push('/');
        }
        path.push_str(seg);
        if occurrence > 0 {
            write!(path, "#{occurrence}").unwrap();
        }
        let sub = w.sub_ve.as_ref().map(|v| (v, v.name.as_str()));
        let view = w.view.as_ref().map(|v| (v, "View"));
        let layers = if w.sub_ve_under { [sub, view] } else { [view, sub] };
        for (v, name) in layers.into_iter().flatten() {
            ve_path.clear();
            ve_path.push_str(name);
            self.draw_ve(v, w, path, ve_path, out);
        }
        if w.class.internals_ported() {
            for (c, name, occurrence) in child_occurrences(w) {
                if detached(w, c) {
                    continue;
                }
                self.draw_widget(c, path, name, occurrence, ve_path, out);
            }
        }
        path.truncate(parent_len);
    }

    fn draw_ve(&mut self, ve: &ViewElement, w: &Widget, wpath: &str, vepath: &mut String, out: &mut DrawList) {
        if ve.layout.flags & crate::layout::ve_flag::VISIBLE == 0
            || ve.layout.flags & crate::layout::ve_flag::EMPTY != 0
            || !ve_visible(ve.when, w.flags, w.render_threshold, self.render_level)
        {
            return;
        }
        let rect = ve.layout.outer.rect;
        let (screen, reference) = (self.screen, self.reference);
        let push_quads = |quads: Vec<Quad>, out: &mut DrawList| {
            for q in quads {
                out.commands.push(DrawCmd { widget: wpath.to_string(), ve: vepath.to_string(), kind: DrawKind::Quad(q) });
            }
        };
        match &ve.kind {
            VeKind::Decal(d) => {
                let tex = d.texture.as_deref().map(|t| self.tex_size(t));
                let style = PieceStyle { color: d.color, blend: blend_of(d.alpha_blending) };
                let uv = match &tex {
                    Some((_, Some(size))) => decal_fit(rect, *size, d.tiled_x, d.tiled_y, d.stretch, self.precision),
                    _ => [0.0, 1.0, 1.0, 0.0],
                };
                let mut quads = Vec::new();
                piece_quads(
                    &mut quads,
                    tex.as_ref().map(|t| t.0.as_str()),
                    tex.as_ref().and_then(|t| t.1),
                    rect,
                    uv,
                    (d.tiled_x, d.tiled_y),
                    &style,
                    screen,
                    reference,
                    self.precision,
                );
                for q in &mut quads {
                    q.effect = d.effect;
                    q.tint = d.tint;
                }
                push_quads(quads, out);
            }
            VeKind::DecalTiled(t) => {
                let texes: Vec<Option<(String, Option<(u32, u32)>)>> =
                    t.textures.iter().map(|x| x.as_deref().map(|p| self.tex_size(p))).collect();
                let sizes: [Option<(u32, u32)>; 6] = std::array::from_fn(|i| texes[i].as_ref().and_then(|x| x.1));
                let rects = nine_slice_rects(rect, sizes);
                let style = PieceStyle { color: t.color, blend: blend_of(t.alpha_blending) };
                let mut quads = Vec::new();
                for (i, (tex_i, uv, tx, ty)) in sprite::NINE_SLICE_PIECES.iter().enumerate() {
                    let tex = texes[*tex_i].as_ref();
                    piece_quads(
                        &mut quads,
                        tex.map(|t| t.0.as_str()),
                        tex.and_then(|t| t.1),
                        rects[i],
                        *uv,
                        (*tx, *ty),
                        &style,
                        screen,
                        reference,
                        self.precision,
                    );
                }
                push_quads(quads, out);
            }
            VeKind::StatusBar(sb) => {
                // 0x5E3A00 / 0x5E2FE0 / 0x5E2100: one sprite in the value's
                // colour over the value's part of the rect
                let tex = sb.texture.as_deref().map(|t| self.tex_size(t));
                let style = PieceStyle { color: sb.color(), blend: blend_of(false) };
                let mut quads = Vec::new();
                piece_quads(
                    &mut quads,
                    tex.as_ref().map(|t| t.0.as_str()),
                    tex.as_ref().and_then(|t| t.1),
                    sb.rect(rect),
                    [0.0, 1.0, 1.0, 0.0],
                    (false, false),
                    &style,
                    screen,
                    reference,
                    self.precision,
                );
                push_quads(quads, out);
            }
            VeKind::DecalTiledDirectional(d) => {
                let texes: Vec<Option<(String, Option<(u32, u32)>)>> =
                    d.textures.iter().map(|x| x.as_deref().map(|p| self.tex_size(p))).collect();
                let ends = texes[0].as_ref().and_then(|t| t.1);
                let style = PieceStyle { color: d.color, blend: blend_of(d.alpha_blending) };
                let mut quads = Vec::new();
                for (tex_i, r, uv, tx, ty) in directional_pieces(rect, ends, d.horizontal) {
                    let tex = texes[tex_i].as_ref();
                    piece_quads(&mut quads, tex.map(|t| t.0.as_str()), tex.and_then(|t| t.1), r, uv, (tx, ty), &style, screen, reference, self.precision);
                }
                push_quads(quads, out);
            }
            VeKind::Label(l) => {
                let (text, font, justify, color, background) = effective_label(l, w.flags);
                if !text.is_empty() {
                    let (build_rect, build_clip, tx, ty) = if l.render.built {
                        (l.render.build_area, l.render.build_clip, l.render.translate[0], l.render.translate[1])
                    } else {
                        (rect, ve.layout.outer.clip, 0.0, 0.0)
                    };
                    let spec = LabelSpec {
                        font: &font,
                        rect: build_rect,
                        clip: build_clip,
                        justify,
                        multiline: l.multiline,
                        color,
                        background,
                        scroll: l.scroll_px,
                    };
                    let drawn = self.label_rebuild_cached(&text, &spec);
                    let fonts = self.ui_fonts();
                    let mut faces: Vec<crate::draw::TextFace> = Vec::new();
                    let mut glyphs = Vec::with_capacity(drawn.quads.len());
                    for q in &drawn.quads {
                        let f = fonts.font(q.font);
                        let ids = f.map(|f| f.ids.as_str()).unwrap_or_default();
                        let face = match faces.iter().position(|x| x.ids == ids) {
                            Some(i) => i,
                            None => {
                                faces.push(crate::draw::TextFace { ids: ids.to_owned(), face: f.map(|f| f.face.clone()) });
                                faces.len() - 1
                            }
                        };
                        glyphs.push(crate::draw::GlyphQuad {
                            c: q.glyph,
                            face,
                            rect: Rect::new(q.geo[0] + tx, q.geo[1] + ty, q.geo[2] + tx, q.geo[3] + ty),
                            cell: [q.geo[4], q.geo[5]],
                            color: q.color,
                            highlight: q.highlight,
                            image: f.and_then(|f| f.images.get(&q.glyph)).map(|i| i.path.clone()),
                        });
                    }
                    let clip = if tx != 0.0 || ty != 0.0 {
                        Rect::new(build_rect.l.floor() + tx, build_rect.t.floor() + ty, build_rect.r.floor() + tx, build_rect.b.floor() + ty)
                    } else {
                        rect
                    };
                    // justification comes from the Justify enum (no 0x404EA0
                    // error); a null-font crash case draws nothing
                    out.commands.push(DrawCmd {
                        widget: wpath.to_string(),
                        ve: vepath.to_string(),
                        kind: DrawKind::Text(Text {
                            text,
                            face: self.font_face(&font),
                            font,
                            faces,
                            glyphs,
                            rect,
                            justify,
                            multiline: l.multiline,
                            color,
                            clip: Some(clip),
                        }),
                    });
                }
            }
            VeKind::Video => {
                out.commands.push(DrawCmd {
                    widget: wpath.to_string(),
                    ve: vepath.to_string(),
                    kind: DrawKind::Video(Video { resources: w.videos.clone(), repeating: w.repeating_video, rect }),
                });
            }
            VeKind::Nif { .. } | VeKind::Unsupported(_) => {
                out.commands.push(DrawCmd {
                    widget: wpath.to_string(),
                    ve: vepath.to_string(),
                    kind: DrawKind::External {
                        ve_type: format!("{:?}", ve.ve_type),
                        rect,
                        model: match w.control.as_deref() {
                            Some(crate::controls::Control::Model(m)) => Some(m.clone()),
                            _ => None,
                        },
                    },
                });
            }
            VeKind::Group { .. } | VeKind::Dummy => {}
        }
        let parent_len = vepath.len();
        for (i, c) in ve.children.iter().enumerate() {
            write!(vepath, "/{}[{i}]", c.name).unwrap();
            self.draw_ve(c, w, wpath, vepath, out);
            vepath.truncate(parent_len);
        }
    }

    // ------------------------------------------------------------ input

    pub fn take_events(&mut self) -> Vec<UiEvent> {
        std::mem::take(&mut self.events)
    }
}

pub(crate) fn effective_label(l: &crate::ve::LabelData, widget_flags: u32) -> (String, String, crate::ve::Justify, [f32; 4], [f32; 4]) {
    let state = state::state_bits(widget_flags);
    // 0x5E2C10: the first override (list head = last declared) whose
    // when-mask matches supplies its attributes.
    let ov = l.overrides.iter().find(|o| o.when & state == o.when);
    let text = ov.and_then(|o| o.text.clone()).unwrap_or_else(|| l.text.clone());
    let font = ov.and_then(|o| o.font.clone()).unwrap_or_else(|| l.font.clone());
    let justify = ov.and_then(|o| o.justify).unwrap_or(l.justify);
    let color = ov.and_then(|o| o.color).unwrap_or(l.color);
    let background = ov.and_then(|o| o.background_color).unwrap_or(l.background_color);
    (text, font, justify, color, background)
}

/// `0x5E2C90` (`BuildRText`): initialize a label's `KKC_RScreenText` state on
/// activation once it has been laid out, or destroy it (`0x5E1EC0`) on
/// deactivation.
pub(crate) fn activate_ve_labels(ve: &mut ViewElement, widget_flags: u32, on: bool) {
    if on {
        ve.layout.flags |= crate::layout::ve_flag::ACTIVE;
        if let VeKind::Label(l) = &mut ve.kind
            && ve.layout.flags & crate::layout::ve_flag::LAID_OUT != 0
            && !l.render.built
        {
            let (text, font, justify, color, background) = effective_label(l, widget_flags);
            let rect = ve.layout.outer.rect;
            let clip = ve.layout.outer.clip;
            l.render = crate::ve::LabelRenderState {
                built: true,
                area: rect,
                clip,
                build_area: rect,
                build_clip: clip,
                translate: [0.0, 0.0],
                has_batches: !text.is_empty(),
                built_text: text,
                built_font: font,
                built_justify: justify,
                built_color: color,
                built_background: background,
                built_scroll: l.scroll_px,
            };
            ve.layout.flags &= !crate::layout::ve_flag::GEOMETRY_DIRTY;
        }
    } else {
        ve.layout.flags &= !crate::layout::ve_flag::ACTIVE;
        if let VeKind::Label(l) = &mut ve.kind {
            l.render = crate::ve::LabelRenderState::default();
        }
    }
    for c in &mut ve.children {
        activate_ve_labels(c, widget_flags, on);
    }
}

fn reset_ve_labels(ve: &mut ViewElement) {
    if let VeKind::Label(l) = &mut ve.kind {
        l.render = crate::ve::LabelRenderState::default();
    }
    for c in &mut ve.children {
        reset_ve_labels(c);
    }
}

pub(crate) fn reset_label_states(w: &mut Widget) {
    if let Some(v) = &mut w.view {
        reset_ve_labels(v);
    }
    if let Some(v) = &mut w.sub_ve {
        reset_ve_labels(v);
    }
    for c in &mut w.children {
        reset_label_states(c);
    }
}

/// `0x5E3910` (`LabelVE::Update`) + `0x7311A0` (`KKC_RScreenText::SetArea`).
fn sync_ve_labels(ve: &mut ViewElement, widget_flags: u32, render_threshold: i32, render_level: i32, p: Precision) {
    if ve.layout.flags & crate::layout::ve_flag::VISIBLE == 0
        || ve.layout.flags & crate::layout::ve_flag::EMPTY != 0
        || !ve_visible(ve.when, widget_flags, render_threshold, render_level)
    {
        return;
    }
    if let VeKind::Label(l) = &mut ve.kind {
        let (text, font, justify, color, background) = effective_label(l, widget_flags);
        let rect = ve.layout.outer.rect;
        let clip = ve.layout.outer.clip;
        let scroll = l.scroll_px;
        let dirty = ve.layout.flags & crate::layout::ve_flag::GEOMETRY_DIRTY != 0;
        if !l.render.built {
            l.render = crate::ve::LabelRenderState {
                built: true,
                area: rect,
                clip,
                build_area: rect,
                build_clip: clip,
                translate: [0.0, 0.0],
                has_batches: !text.is_empty(),
                built_text: text,
                built_font: font,
                built_justify: justify,
                built_color: color,
                built_background: background,
                built_scroll: scroll,
            };
            ve.layout.flags &= !crate::layout::ve_flag::GEOMETRY_DIRTY;
        } else {
            // Style/override changes mark full rebuild (0x5E13A0, 0x5E1420, 0x5E2C10).
            let mut full_rebuild = font != l.render.built_font
                || justify != l.render.built_justify
                || color != l.render.built_color
                || background != l.render.built_background;
            // 0x5E391E: pending text/scroll change runs SetText against the
            // current `rtext.area` BEFORE SetArea runs.
            if text != l.render.built_text || scroll != l.render.built_scroll {
                l.render.build_area = l.render.area;
                l.render.build_clip = l.render.clip;
                l.render.translate = [0.0, 0.0];
                l.render.has_batches = !text.is_empty();
                l.render.built_text = text.clone();
                l.render.built_scroll = scroll;
            }
            // 0x5E3952: if geometry is dirty and no full rebuild is pending,
            // call `KKC_RScreenText::SetArea` (0x7311A0).
            if !full_rebuild && dirty {
                ve.layout.flags &= !crate::layout::ve_flag::GEOMETRY_DIRTY;
                let rint = |v: f32| p.add(v as f64, 0.5).trunc() as i32;
                let (ol, ot, or_, ob) = (rint(l.render.area.l), rint(l.render.area.t), rint(l.render.area.r), rint(l.render.area.b));
                let (nl, nt, nr, nb) = (rint(rect.l), rint(rect.t), rint(rect.r), rint(rect.b));
                if ol == nl && or_ == nr && ot == nt && ob == nb {
                    // 0x731247..0x73127D: same rounded rect; clip mismatch triggers rebuild.
                    if clip != l.render.clip {
                        full_rebuild = true;
                    }
                } else {
                    l.render.clip = clip;
                    let dx = nl - ol;
                    let dy = nt - ot;
                    let dw = (nr - or_) - dx;
                    let dh = (nb - ob) - dy;
                    if l.render.has_batches && (dw != 0 || dh != 0) {
                        // 0x7312CF..0x7312E1: rounded size changed -> full rebuild.
                        full_rebuild = true;
                    } else {
                        // 0x7312E4..0x73136C: update area and translate existing quads.
                        l.render.area = rect;
                        if l.render.has_batches && (dx != 0 || dy != 0) {
                            l.render.translate[0] += dx as f32;
                            l.render.translate[1] += dy as f32;
                        }
                    }
                }
            }
            if full_rebuild {
                l.render = crate::ve::LabelRenderState {
                    built: true,
                    area: rect,
                    clip,
                    build_area: rect,
                    build_clip: clip,
                    translate: [0.0, 0.0],
                    has_batches: !text.is_empty(),
                    built_text: text,
                    built_font: font,
                    built_justify: justify,
                    built_color: color,
                    built_background: background,
                    built_scroll: scroll,
                };
                ve.layout.flags &= !crate::layout::ve_flag::GEOMETRY_DIRTY;
            }
        }
    }
    for c in &mut ve.children {
        sync_ve_labels(c, widget_flags, render_threshold, render_level, p);
    }
}

fn sync_widget_labels(w: &mut Widget, render_level: i32, p: Precision) {
    if w.flags & widget_flag::SHOWN == 0 || !w.loaded {
        return;
    }
    let flags = w.flags;
    let threshold = w.render_threshold;
    if let Some(v) = &mut w.view {
        sync_ve_labels(v, flags, threshold, render_level, p);
    }
    if let Some(v) = &mut w.sub_ve {
        sync_ve_labels(v, flags, threshold, render_level, p);
    }
    if w.class.internals_ported() {
        for c in &mut w.children {
            sync_widget_labels(c, render_level, p);
        }
    }
}

#[inline]
fn rect_bits(r: Rect) -> [u32; 4] {
    [r.l.to_bits(), r.t.to_bits(), r.r.to_bits(), r.b.to_bits()]
}

#[inline]
fn f4_bits(a: [f32; 4]) -> [u32; 4] {
    a.map(f32::to_bits)
}

fn layout_ve_changed(ve: &mut VeLayout, parent: Option<&VeLayout>, screen: Screen, reference: Reference, p: Precision) -> bool {
    const LAYOUT_BITS: u32 = crate::layout::ve_flag::EMPTY | crate::layout::ve_flag::LAID_OUT;
    let old_outer = rect_bits(ve.outer.rect);
    let old_clip = f4_bits(ve.outer.clip);
    let old_client = rect_bits(ve.client.rect);
    let old_flags = ve.flags & LAYOUT_BITS;
    layout_ve(ve, parent, screen, reference, p);
    rect_bits(ve.outer.rect) != old_outer
        || f4_bits(ve.outer.clip) != old_clip
        || rect_bits(ve.client.rect) != old_client
        || (ve.flags & LAYOUT_BITS) != old_flags
}

fn layout_tree(ve: &mut ViewElement, parent: &VeLayout, screen: Screen, reference: Reference, p: Precision) -> bool {
    let mut changed = layout_ve_changed(&mut ve.layout, Some(parent), screen, reference, p);
    let me = ve.layout;
    for c in &mut ve.children {
        changed |= layout_tree(c, &me, screen, reference, p);
    }
    changed
}

fn layout_widget(
    w: &mut Widget,
    parent: Option<&VeLayout>,
    screen: Screen,
    reference: Reference,
    p: Precision,
) -> bool {
    let mut changed = false;
    // a pressed button's client takes the pressed client bounds (0x5F2DF0)
    if w.class.is_button() {
        let is_pressed = w.flags & widget_flag::PRESSED != 0;
        let b = if is_pressed { w.pressed_client } else { w.client_bounds };
        if let Some(b) = b
            && let Some(c) = w.children.iter_mut().find(|c| c.name == w.client_name)
            && (f4_bits(c.root.outer.raw) != f4_bits(b.raw) || c.root.outer.flags != b.flags)
        {
            c.root.outer.raw = b.raw;
            c.root.outer.flags = b.flags;
            changed = true;
        }
    }
    changed |= layout_ve_changed(&mut w.root, parent, screen, reference, p);
    let me = w.root;
    if let Some(v) = &mut w.view {
        changed |= layout_tree(v, &me, screen, reference, p);
    }
    if let Some(v) = &mut w.sub_ve {
        changed |= layout_tree(v, &me, screen, reference, p);
    }
    let dropdown_active = w.class == WidgetClass::DropDown && w.flags & widget_flag::ACTIVE != 0;
    for c in &mut w.children {
        // an active drop-down's list box belongs to the UI overlay (0x5D4430)
        let parent = if dropdown_active && c.class == WidgetClass::Listbox { None } else { Some(&me) };
        changed |= layout_widget(c, parent, screen, reference, p);
    }
    changed
}

/// An active drop-down's list box is not its child for drawing and
/// picking (Activate `0x5D4430` removes it; while open it is drawn by the
/// UI overlay).
pub(crate) fn detached(parent: &Widget, child: &Widget) -> bool {
    parent.class == WidgetClass::DropDown && parent.flags & widget_flag::ACTIVE != 0 && child.class == WidgetClass::Listbox
}

/// Rect helper for tests and callers: the laid-out root rect of a widget.
pub fn widget_rect(w: &Widget) -> Rect {
    w.root.outer.rect
}

#[cfg(test)]
mod draw_path_tests {
    use super::*;

    fn view(name: &str) -> ViewElement {
        ViewElement {
            name: name.into(),
            ve_type: crate::ve::VeType::Video,
            kind: VeKind::Video,
            layout: VeLayout { flags: crate::layout::ve_flag::VISIBLE, ..Default::default() },
            bounds_text: Default::default(),
            when: 0,
            children: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn widget(class: WidgetClass, name: &str) -> Widget {
        let mut w = Widget::new(class, name, false);
        w.loaded = true;
        w.flags |= widget_flag::SHOWN;
        w.view = Some(view("View"));
        w
    }

    #[test]
    fn child_numbers_match_input_paths_in_small_and_large_groups() {
        for count in [3usize, 8, 9, 32] {
            let mut root = widget(WidgetClass::TopLevel, "Root");
            for i in 0..count {
                let name = ["/Flag", "Other", "FLAG", "Flag"][i % 4];
                root.children.push(widget(WidgetClass::Static, name));
            }
            let segments = child_segments(&root);
            assert_eq!(segments[0], "Flag");
            assert_eq!(segments[2], "FLAG#1");
            for (child, segment) in root.children.iter().zip(segments) {
                assert!(std::ptr::eq(child, path_ref(&root, &segment).unwrap()));
            }
        }
    }

    #[test]
    fn paths_and_layer_order_survive_hidden_siblings_and_dropdown_overlay() {
        let mut ui = Ui::empty(
            TgiStore::new(crate::fs::DataRoot::new("")),
            StringTable::default(), AVars::default(), HashMap::new(),
            Screen { width: 1280, height: 720 }, Reference::default(),
        );
        ui.root = widget(WidgetClass::TopLevel, "/Root");
        ui.root.view = None;
        let mut hidden = widget(WidgetClass::Static, "/Nation");
        hidden.flags &= !widget_flag::SHOWN;
        let mut country = widget(WidgetClass::DropDown, "NATION");
        country.flags |= widget_flag::ACTIVE;
        country.children.push(widget(WidgetClass::Listbox, "Listbox"));
        country.sub_ve = Some(view("Icon"));
        country.sub_ve_under = true;
        let mut nested = view("Border");
        nested.children.push(view("Edge"));
        country.view.as_mut().unwrap().children = vec![nested, view("Fill")];
        let mut next = widget(WidgetClass::Static, "Next");
        next.sub_ve = Some(view("Label"));
        ui.root.children = vec![hidden, country, next];
        ui.overlay.push("Root/NATION#1".to_owned());
        let list = ui.draw_list();
        assert_eq!(list, ui.draw_list());
        let paths: Vec<_> = list.commands.iter().map(|c| (c.widget.as_str(), c.ve.as_str())).collect();
        assert_eq!(paths, [
            ("Root/NATION#1", "Icon"),
            ("Root/NATION#1", "View"),
            ("Root/NATION#1", "View/Border[0]"),
            ("Root/NATION#1", "View/Border[0]/Edge[0]"),
            ("Root/NATION#1", "View/Fill[1]"),
            ("Root/Next", "View"),
            ("Root/Next", "Label"),
            ("Root/NATION#1/Listbox", "View"),
        ]);
    }
}
