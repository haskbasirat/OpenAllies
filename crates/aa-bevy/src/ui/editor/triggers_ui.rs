//! The Scenario Editor's Triggers and Areas layers.
//!
//! * Triggers: the original `UI/Editor/layer_triggers.tgi` panel (its widget
//!   rectangles are read from the installed layout; the panel spans the bottom
//!   of the screen as in the original, with the map above it), element names,
//!   sentences and help text from `Game/trigger_elements.tgi`, and the
//!   original trigger-editing strings (`actorstrings_*`, `less_than`, `ma_*`,
//!   `location_format`, `unknown_*` ...).
//! * Areas: the `UI/Editor/layer_areas.tgi` widgets (area list, New Box, New
//!   Circle, Delete, Center, name, Size or Width / Height) in the editor's
//!   right column, plus the areas drawn on the map, dragged to move.
//!
//! Every edit goes through `aa_editor::terrain::Document` and is pushed onto
//! the editor's one undo history as an `EditDelta`.
use super::{
    AQUA, CORAL, CREAM, Canvas, EditorTab, FRAME, GOLD, INK, MINT,
    art::{EditorArt, Rgba},
    label, outline, rect, short_name,
};
use crate::ui::{datafile, datafile::Node, front::PointerInput};
use aa_editor::{
    terrain::EditDelta,
    triggers::{
        self as tr, AreaInfo, AreaShape, ComparisonOp, ConditionMode, ElementKind, ElementSection,
        TriggerElement, TriggerParameter, TypedParamValue,
    },
};
use aa_ui::{
    draw::{DrawCmd, DrawKind, DrawList, GlyphQuad, Text, TextFace},
    layout::{Bounds, Rect},
    ui::{LabelSpec, Ui},
    ve::Justify,
};
use bevy::prelude::KeyCode;
use std::collections::HashMap;

/// Visible rows of the trigger and element list boxes (`num_visible_items`).
const LIST_ROWS: usize = 11;
/// Visible rows of an open drop-down (`[ListBox] num_visible_items`).
const DROP_ROWS: usize = 7;
/// Rows of the area list in the right column.
const AREA_ROWS: usize = 6;

pub(super) const SECTIONS: [ElementSection; 3] =
    [ElementSection::Events, ElementSection::Conditions, ElementSection::Actions];

/// `layer_triggers.tgi` widgets and their authored rectangles (used when the
/// installed layout does not give one).
const TRIGGER_WIDGETS: &[(&str, [&str; 4])] = &[
    ("TriggerListBox", ["21", "41", "+220", "+247"]),
    ("TriggerAddButton", ["26", "286", "+100", "+35"]),
    ("TriggerRemoveButton", ["137", "286", "+98", "+35"]),
    ("TriggerActiveButton", ["26", "335", "+24", "+24"]),
    ("TriggerActiveButtonLabel", ["56", "335", "+72", "+20"]),
    ("TriggerRepeatsButton", ["135", "335", "+24", "+24"]),
    ("TriggerRepeatsButtonLabel", ["171", "335", "+72", "+20"]),
    ("TriggerElementText", ["496", "243", "+506", "+45"]),
    ("TriggersElementsListBox", ["245", "41", "+220", "+247"]),
    ("TriggerNameEditbox", ["484", "41", "+506", "+35"]),
    ("TriggerOrConditionsButton", ["493", "184", "+24", "+24"]),
    ("TriggerOrConditionsLabel", ["530", "184", "+220", "+20"]),
    ("TriggerElementTypeDropDown", ["490", "210", "+300", "+35"]),
    ("TriggerElementToEditDropDown", ["814", "208", "+170", "+35"]),
    ("TriggerDescriptionEditbox", ["484", "80", "+506", "+90"]),
    ("TriggerAddEventPushButton", ["248", "286", "+100", "+35"]),
    ("TriggerAddConditionPushButton", ["362", "286", "+100", "+35"]),
    ("TriggerAddEffectPushButton", ["248", "325", "+100", "+35"]),
    ("TriggerDeleteElementPushbutton", ["362", "325", "+100", "+35"]),
    ("ElementSpecificPanel", ["490", "160", "+550", "+200"]),
];

/// `ElementSpecificPanel` children (rectangles relative to that panel).
const SPECIFIC_WIDGETS: &[(&str, [&str; 4])] = &[
    ("TEPDropDown", ["0", "78b", "+300", "+35"]),
    ("TEPEditBox", ["5", "65b", "+250", "+30"]),
    ("SelectActorPushButton", ["5", "35b", "+116", "+35"]),
    ("SelectAreaPushButton", ["5", "35b", "+116", "+35"]),
    ("SelectCameraPushButton", ["5", "35b", "+116", "+35"]),
    ("SelectLocationPushButton", ["5", "35b", "+116", "+35"]),
    ("CenterActorPushButton", ["135", "35b", "+116", "+35"]),
    ("CenterAreaPushButton", ["135", "35b", "+116", "+35"]),
    ("CenterCameraPushButton", ["135", "35b", "+116", "+35"]),
    ("CenterLocationPushButton", ["135", "35b", "+116", "+35"]),
];

/// Strings the two layers show: (key, text when the installed tables lack it).
const STRINGS: &[(&str, &str)] = &[
    ("layer_triggers_Child_text", "Trigger List"),
    ("layer_triggers_Child_text_2", "Trigger Elements"),
    ("layer_triggers_TriggerAddButton_ToolTip", "Create Trigger"),
    ("layer_triggers_TriggerAddButton_Client_View_text", "New"),
    ("layer_triggers_TriggerRemoveButton_ToolTip", "Remove Trigger"),
    ("layer_triggers_TriggerRemoveButton_Client_View_text", "Delete"),
    ("layer_triggers_TriggerActiveButton_ToolTip", "Active Trigger"),
    ("layer_triggers_TriggerActiveButtonLabel_Label_text", "Active"),
    ("layer_triggers_TriggerRepeatsButton_ToolTip", "Trigger Repeats"),
    ("layer_triggers_TriggerRepeatsButtonLabel_Label_text", "Repeats"),
    ("layer_triggers_TriggerNameEditbox_text", "Trigger Name"),
    ("layer_triggers_TriggerOrConditionsButton_ToolTip", "OR trigger conditions"),
    ("layer_triggers_TriggerOrConditionsLabel_Label_text", "OR trigger conditions"),
    ("layer_triggers_TriggerElementTypeDropDown_ToolTip", "Trigger Elements"),
    ("layer_triggers_TriggerElementToEditDropDown_ToolTip", "Trigger Parameters"),
    ("layer_triggers_TriggerDescriptionEditbox_text", "Trigger Description"),
    ("layer_triggers_TriggerAddEventPushButton_ToolTip", "Adds a new event"),
    ("layer_triggers_TriggerAddEventPushButton_Client_View_text", "+ Event"),
    ("layer_triggers_TriggerAddConditionPushButton_ToolTip", "Adds a new condition"),
    ("layer_triggers_TriggerAddConditionPushButton_Client_View_text", "+ Condition"),
    ("layer_triggers_TriggerAddEffectPushButton_ToolTip", "Adds a new effect"),
    ("layer_triggers_TriggerAddEffectPushButton_Client_View_text", "+ Effect"),
    ("layer_triggers_TriggerDeleteElementPushbutton_ToolTip", "Delete selected element"),
    ("layer_triggers_TriggerDeleteElementPushbutton_Client_View_text", "Delete"),
    ("layer_triggers_ElementSpecificPanel_TEPDropDown_ToolTip", "Trigger Parameter Specifics"),
    ("layer_triggers_ElementSpecificPanel_SelectActorPushButton_ToolTip", "Select Actor"),
    ("layer_triggers_ElementSpecificPanel_SelectActorPushButton_Client_View_text", "Select"),
    ("layer_triggers_ElementSpecificPanel_SelectAreaPushButton_ToolTip", "Select Area"),
    ("layer_triggers_ElementSpecificPanel_SelectAreaPushButton_Client_View_text", "Select"),
    ("layer_triggers_ElementSpecificPanel_SelectCameraPushButton_Tooltip", "Select Camera"),
    ("layer_triggers_ElementSpecificPanel_SelectCameraPushButton_Client_View_text", "Select"),
    ("layer_triggers_ElementSpecificPanel_SelectLocationPushButton_ToolTip", "Select Location"),
    ("layer_triggers_ElementSpecificPanel_SelectLocationPushButton_Client_View_text", "Select"),
    ("layer_triggers_ElementSpecificPanel_CenterActorPushButton_Tooltip", "Center Actor"),
    ("layer_triggers_ElementSpecificPanel_CenterActorPushButton_Client_View_text", "Center"),
    ("layer_triggers_ElementSpecificPanel_CenterAreaPushButton_ToolTip", "Center Area"),
    ("layer_triggers_ElementSpecificPanel_CenterAreaPushButton_Client_View_text", "Center"),
    ("layer_triggers_ElementSpecificPanel_CenterCameraPushButton_ToolTip", "Center Camera"),
    ("layer_triggers_ElementSpecificPanel_CenterCameraPushButton_Client_View_text", "Center"),
    ("layer_triggers_ElementSpecificPanel_CenterLocationPushButton_ToolTip", "Center Location"),
    ("layer_triggers_ElementSpecificPanel_CenterLocationPushButton_Client_View_text", "Center"),
    ("layer_areas_AreaAddSquareAreaButton_ToolTip", "Create Box Area"),
    ("layer_areas_AreaAddSquareAreaButton_Client_View_text", "New Box"),
    ("layer_areas_AreaAddCircleAreaButton_ToolTip", "Create Circle Area"),
    ("layer_areas_AreaAddCircleAreaButton_Client_View_text", "New Circle"),
    ("layer_areas_AreaDeleteAreaButton_ToolTip", "Delete Area"),
    ("layer_areas_AreaDeleteAreaButton_Client_View_text", "Delete"),
    ("layer_areas_Child_text", "Size"),
    ("layer_areas_Child_text_2", "Width"),
    ("layer_areas_Child_text_3", "Height"),
    ("layer_areas_AreaCenterOnAreaButton_ToolTip", "Center on Area"),
    ("layer_areas_AreaCenterOnAreaButton_Client_View_text", "Center"),
    ("menu_panel_ItemEntry_text_6", "Triggers"),
    ("menu_panel_ItemEntry_text_8", "Areas"),
    ("actorstrings_any", "Any"),
    ("actorstrings_byid", "By ID"),
    ("actorstrings_condition", "Condition"),
    ("actorstrings_event", "Event"),
    ("actordatastrings_any", "Any"),
    ("kingdomstrings_all", "All"),
    ("kingdomstrings_any", "Any"),
    ("kingdomstrings_byid", "By ID"),
    ("kingdomstrings_condition", "Condition"),
    ("kingdomstrings_event", "Event"),
    ("herostrings_random", "Random"),
    ("herostrings_byname", "By Name"),
    ("less_than", "Less Than"),
    ("less_than_or_equal_to", "Less Than or Equal To"),
    ("equal_to", "Equal To"),
    ("greater_than_or_equal_to", "Greater Than or Equal To"),
    ("greater_than", "Greater Than"),
    ("not_equal_to", "Not Equal To"),
    ("event", "Event"),
    ("condition", "Condition"),
    ("effect", "Effect"),
    ("trigger|d", "Trigger %d"),
    ("trigger_get_from_map", "From Map"),
    ("unknown_thing_id", "[nothing]"),
    ("unknown_objective", "[objective]"),
    ("unknown_data", "[data]"),
    ("unknown_state", "[state]"),
    ("unknown_command", "[command]"),
];

/// Original element texts from `Game/trigger_elements.tgi`.
#[derive(Clone, Debug, Default)]
pub(super) struct ElementText {
    pub name: String,
    pub format: String,
    pub help: String,
}

/// Layout, strings and element catalog of the Triggers and Areas layers.
pub(super) struct TriggerArt {
    widgets: HashMap<String, Bounds>,
    specific: HashMap<String, Bounds>,
    strings: HashMap<String, String>,
    /// events, conditions, effects, then their three title colours.
    colors: [Rgba; 6],
    elements: Vec<ElementText>,
    /// Opcodes of each kind sorted by display name (drop-down order).
    pub sorted: [Vec<u32>; 3],
}

fn parse_color(v: Option<&str>, fallback: Rgba) -> Rgba {
    let Some(v) = v else { return fallback };
    let mut it = v.split(',').map(|n| n.trim().parse::<f32>().ok());
    match (it.next().flatten(), it.next().flatten(), it.next().flatten()) {
        (Some(r), Some(g), Some(b)) => [r, g, b, 1.],
        _ => fallback,
    }
}

/// The authored L/T/R/B of a widget node: on the node itself, its `[View]` or
/// its `[Label]` (breadth first), missing R/B taken from `fallback`.
fn widget_bounds(node: Option<&Node>, fallback: [&str; 4]) -> Bounds {
    let mut found: Option<[String; 4]> = None;
    if let Some(node) = node {
        let mut queue = std::collections::VecDeque::from([node]);
        while let Some(n) = queue.pop_front() {
            if let (Some(l), Some(t)) = (n.get("L"), n.get("T")) {
                found = Some([
                    l.to_owned(),
                    t.to_owned(),
                    n.get("R").unwrap_or(fallback[2]).to_owned(),
                    n.get("B").unwrap_or(fallback[3]).to_owned(),
                ]);
                break;
            }
            for name in ["View", "Label"] {
                if let Some(child) = n.child(name) {
                    queue.push_back(child);
                }
            }
        }
    }
    let mut bounds = Bounds::default();
    if let Some([l, t, r, b]) = &found
        && aa_ui::layout::parse_bounds(&mut bounds, l, t, r, b)
    {
        return bounds;
    }
    let mut bounds = Bounds::default();
    aa_ui::layout::parse_bounds(&mut bounds, fallback[0], fallback[1], fallback[2], fallback[3]);
    bounds
}

impl TriggerArt {
    pub fn load(ui: &Ui) -> Self {
        let root = &ui.store.root;
        let layout = datafile::load(root, "UI/Editor/layer_triggers.tgi");
        let top = layout
            .iter()
            .find(|n| n.name.eq_ignore_ascii_case("EditorLayerTriggers"));
        let widgets = TRIGGER_WIDGETS
            .iter()
            .map(|&(name, fb)| (name.to_owned(), widget_bounds(top.and_then(|t| t.child(name)), fb)))
            .collect();
        let esp = top.and_then(|t| t.child("ElementSpecificPanel"));
        let specific = SPECIFIC_WIDGETS
            .iter()
            .map(|&(name, fb)| (name.to_owned(), widget_bounds(esp.and_then(|t| t.child(name)), fb)))
            .collect();
        let colors = [
            parse_color(top.and_then(|t| t.get("trigger_events_highlight_color")), [1., 0., 0., 1.]),
            parse_color(top.and_then(|t| t.get("trigger_conditions_highlight_color")), [1., 1., 0., 1.]),
            parse_color(top.and_then(|t| t.get("trigger_effects_highlight_color")), [0., 1., 0., 1.]),
            parse_color(top.and_then(|t| t.get("trigger_events_title_highlight_color")), [1.; 4]),
            parse_color(top.and_then(|t| t.get("trigger_conditions_title_highlight_color")), [1.; 4]),
            parse_color(top.and_then(|t| t.get("trigger_effects_title_highlight_color")), [1.; 4]),
        ];
        let mut strings: HashMap<String, String> = STRINGS
            .iter()
            .map(|&(k, fb)| (k.to_owned(), ui.strings.get(k).unwrap_or(fb).to_owned()))
            .collect();
        for a in tr::ARGUMENTS {
            let pretty = ui
                .strings
                .get(a.name)
                .map(str::to_owned)
                .unwrap_or_else(|| a.name.strip_prefix("ma_").unwrap_or(a.name).replace('_', " "));
            strings.insert(a.name.to_owned(), pretty);
        }

        // Element catalog: names, sentences and help of every element.
        let lookup = |v: Option<&str>| -> Option<String> {
            let k = v?.trim().strip_prefix('#')?;
            ui.strings
                .get(k)
                .or_else(|| ui.strings.get(k.split('|').next()?))
                .map(str::to_owned)
        };
        let catalog = datafile::load(root, "Game/trigger_elements.tgi");
        let mut elements = vec![ElementText::default(); tr::ELEMENTS.len()];
        for (i, spec) in tr::ELEMENTS.iter().enumerate() {
            let node = catalog.iter().find(|n| {
                n.name.eq_ignore_ascii_case("TriggerElement")
                    && n.get("ids").is_some_and(|ids| ids.trim().eq_ignore_ascii_case(spec.name))
            });
            elements[i] = ElementText {
                name: lookup(node.and_then(|n| n.get("name"))).unwrap_or_else(|| spec.name.replace('_', " ")),
                format: lookup(node.and_then(|n| n.get("format_string"))).unwrap_or_default(),
                help: lookup(node.and_then(|n| n.get("help_string"))).unwrap_or_default(),
            };
        }
        let sorted = [ElementKind::Event, ElementKind::Condition, ElementKind::Action].map(|kind| {
            let mut ops: Vec<u32> = tr::elements_of_kind(kind).map(|s| s.opcode).collect();
            ops.sort_by_key(|&op| elements[op as usize].name.to_ascii_lowercase());
            ops
        });
        Self { widgets, specific, strings, colors, elements, sorted }
    }

    pub fn s<'a>(&'a self, key: &'a str) -> &'a str {
        self.strings.get(key).map_or(key, String::as_str)
    }

    pub fn element(&self, opcode: u32) -> Option<&ElementText> {
        self.elements.get(opcode as usize)
    }

    fn rect_in(map: &HashMap<String, Bounds>, name: &str, parent: Rect, s: f32, ui: &Ui) -> Rect {
        let mut b = map.get(name).cloned().unwrap_or_default();
        aa_ui::layout::resolve_bounds(&mut b, &parent, s, s, false, ui.precision);
        b.rect
    }
}

/// Which drop-down of the trigger panel is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Dropdown {
    ElementType,
    Param,
    Specific,
}

/// A map click a Select button waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickKind {
    Actor,
    Area,
    Camera,
    Location,
}

/// Selection and widget state of the Triggers layer.
#[derive(Clone, Debug, Default)]
pub(super) struct TriggerUiState {
    pub selected: Option<usize>,
    pub list_first: usize,
    pub element: Option<(ElementSection, usize)>,
    pub element_first: usize,
    pub param: usize,
    pub open: Option<Dropdown>,
    pub drop_first: usize,
    pub pick: Option<PickKind>,
}

/// The text field being typed into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TextTarget {
    TriggerName(usize),
    TriggerDescription(usize),
    Param { trigger: usize, section: ElementSection, element: usize, param: usize },
    AreaName(usize),
    AreaSize(usize),
    AreaWidth(usize),
    AreaHeight(usize),
}

#[derive(Clone, Debug)]
pub(super) struct TextEdit {
    pub target: TextTarget,
    pub buffer: String,
    /// The first typed character replaces the text (it was just focused).
    pub replace: bool,
}

impl TextEdit {
    pub fn new(target: TextTarget, value: String) -> Self {
        Self { target, buffer: value, replace: true }
    }

    /// One key of the focused field: `Some(true)` commit, `Some(false)` cancel.
    pub fn key(&mut self, key: KeyCode, text: Option<&str>, ctrl: bool) -> Option<bool> {
        match key {
            KeyCode::Enter | KeyCode::NumpadEnter => return Some(true),
            KeyCode::Escape => return Some(false),
            KeyCode::Backspace => {
                if self.replace {
                    self.buffer.clear();
                } else {
                    self.buffer.pop();
                }
                self.replace = false;
            }
            KeyCode::KeyA if ctrl => self.replace = true,
            _ => {
                if let Some(t) = text {
                    for ch in t.chars().filter(|c| !c.is_control() && !matches!(c, '<' | '>')) {
                        if self.replace {
                            self.buffer.clear();
                            self.replace = false;
                        }
                        if self.buffer.chars().count() < 240 {
                            self.buffer.push(ch);
                        }
                    }
                }
            }
        }
        None
    }
}

/// Converts the editor's 1016x768 layout units to the window.
#[derive(Clone, Copy)]
pub(super) struct Px {
    pub l: f32,
    pub t: f32,
    pub s: f32,
}

impl Px {
    pub fn area(self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::new(self.l + x * self.s, self.t + y * self.s, self.l + (x + w) * self.s, self.t + (y + h) * self.s)
    }
}

/// Left-justified (optionally wrapped) label of one fixed face.
fn text(ui: &mut Ui, list: &mut DrawList, area: Rect, text: &str, font: &str, color: Rgba, multiline: bool) {
    let text = text.replace(['<', '>'], "");
    if text.is_empty() {
        return;
    }
    let spec = LabelSpec {
        font,
        rect: area,
        clip: [0.; 4],
        justify: Justify::Left,
        multiline,
        color,
        background: [0.; 4],
        scroll: 0.,
    };
    let drawn = ui.label_rebuild(&text, &spec);
    let Some(first) = drawn.quads.first() else { return };
    let dy = if multiline {
        0.
    } else {
        let top = drawn.quads.iter().map(|q| q.geo[1]).fold(f32::INFINITY, f32::min);
        let bottom = drawn.quads.iter().map(|q| q.geo[3]).fold(f32::NEG_INFINITY, f32::max);
        ((area.b + area.t - top - bottom) * 0.5).round()
    };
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
            justify: Justify::Left,
            multiline,
            color,
            clip: Some(area),
        }),
    });
}

/// Immediate-mode widgets of the two layers (same look as the other tabs).
struct Widgets<'a> {
    input: &'a PointerInput,
    /// An open drop-down list: nothing under it takes the pointer.
    blocked: Option<Rect>,
    s: f32,
}

impl Widgets<'_> {
    fn hot(&self, r: Rect) -> bool {
        self.input
            .pos
            .is_some_and(|p| r.contains(p.x, p.y) && !self.blocked.is_some_and(|b| b.contains(p.x, p.y)))
    }

    fn clicked(&self, r: Rect) -> bool {
        self.input.left_pressed && self.hot(r)
    }

    fn button(&self, ui: &mut Ui, list: &mut DrawList, r: Rect, label_text: &str, selected: bool, enabled: bool) -> bool {
        let hot = enabled && self.hot(r);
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
        label(ui, list, r, label_text, "small", if enabled { CREAM } else { [0.58, 0.58, 0.53, 1.] });
        hot && self.input.left_pressed
    }

    /// A ToggleButtonWidget: a box, checked or not.
    fn toggle(&self, list: &mut DrawList, r: Rect, on: bool, enabled: bool) -> bool {
        let hot = enabled && self.hot(r);
        rect(list, r, if enabled { [0.12, 0.14, 0.13, 1.] } else { [0.16, 0.18, 0.17, 1.] });
        outline(list, r, if hot { GOLD } else { FRAME });
        if on {
            let m = 5. * self.s;
            rect(list, Rect::new(r.l + m, r.t + m, r.r - m, r.b - m), if enabled { GOLD } else { FRAME });
        }
        hot && self.input.left_pressed
    }

    /// An edit box: its text, or the typed buffer with a caret while focused.
    #[allow(clippy::too_many_arguments)]
    fn edit_box(
        &self,
        ui: &mut Ui,
        list: &mut DrawList,
        r: Rect,
        value: &str,
        placeholder: &str,
        focused: Option<&TextEdit>,
        multiline: bool,
        enabled: bool,
    ) -> bool {
        let hot = enabled && self.hot(r);
        rect(list, r, if focused.is_some() { [0.07, 0.09, 0.08, 1.] } else { [0.10, 0.12, 0.11, 1.] });
        outline(list, r, if focused.is_some() || hot { GOLD } else { FRAME });
        let pad = 6. * self.s;
        let inner = Rect::new(r.l + pad, r.t + if multiline { 4. * self.s } else { 0. }, r.r - pad, r.b);
        let (shown, color) = match focused {
            Some(e) => (format!("{}|", e.buffer), if e.replace { GOLD } else { CREAM }),
            None if value.is_empty() => (placeholder.to_owned(), [0.55, 0.55, 0.5, 1.]),
            None => (value.to_owned(), if enabled { CREAM } else { [0.58, 0.58, 0.53, 1.] }),
        };
        let shown = if multiline { shown } else { ui.ellipsis_text("small", &shown, inner.width()).1 };
        text(ui, list, inner, &shown, "small", color, multiline);
        hot && self.input.left_pressed
    }

    /// A closed drop-down box showing `current`; true when clicked.
    fn dropdown(&self, ui: &mut Ui, list: &mut DrawList, r: Rect, current: &str, open: bool, enabled: bool) -> bool {
        let hot = enabled && self.hot(r);
        rect(list, r, if enabled { [0.62, 0.62, 0.58, 1.] } else { [0.36, 0.36, 0.34, 1.] });
        rect(list, Rect::new(r.l + 2., r.t + 2., r.r - 2., r.b - 2.), [0.19, 0.21, 0.19, 1.]);
        outline(list, r, if hot || open { GOLD } else { FRAME });
        let arrow_w = 26. * self.s;
        let inner = Rect::new(r.l + 7. * self.s, r.t, r.r - arrow_w, r.b);
        let shown = ui.ellipsis_text("small", current, inner.width()).1;
        text(ui, list, inner, &shown, "small", if enabled { CREAM } else { [0.58, 0.58, 0.53, 1.] }, false);
        label(ui, list, Rect::new(r.r - arrow_w, r.t, r.r, r.b), if open { "v" } else { "^" }, "small", GOLD);
        hot && self.input.left_pressed
    }
}

/// One entry of an open drop-down.
#[derive(Clone, Debug)]
pub(super) enum Choice {
    Opcode(u32),
    Param(usize),
    Typed(TypedParamValue),
}

#[derive(Clone, Debug)]
pub(super) struct Item {
    pub label: String,
    pub choice: Choice,
    pub selected: bool,
}

fn compare_key(op: ComparisonOp) -> &'static str {
    match op {
        ComparisonOp::Less => "less_than",
        ComparisonOp::LessOrEqual => "less_than_or_equal_to",
        ComparisonOp::Equal => "equal_to",
        ComparisonOp::GreaterOrEqual => "greater_than_or_equal_to",
        ComparisonOp::Greater => "greater_than",
        ComparisonOp::NotEqual => "not_equal_to",
    }
}

pub(super) fn section_index(section: ElementSection) -> usize {
    match section {
        ElementSection::Events => 0,
        ElementSection::Conditions => 1,
        ElementSection::Actions => 2,
    }
}

pub(super) fn arg_index(p: &TriggerParameter) -> u32 {
    p.argument_spec().map_or(0, |a| a.index)
}

pub(super) fn fmt_num(v: f32) -> String {
    if v.fract() == 0.0 && v.abs() < 1e7 { format!("{v:.0}") } else { format!("{v:.2}") }
}

impl Canvas {
    fn trigger_name(&self, id: u32, ta: &TriggerArt) -> String {
        self.doc
            .triggers()
            .find_trigger_by_id(id)
            .map(|(_, t)| t.name())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| ta.s("trigger|d").replace("%d", &id.to_string()))
    }

    fn thing_label(&self, gtid: u32) -> Option<String> {
        let actors = self.doc.actors()?;
        let r = actors.records().iter().find(|r| !r.deleted && r.serialized_id == gtid)?;
        let name = r.current_thing_name();
        Some(if name.is_empty() {
            format!("{} #{}", r.current_thing_id(), gtid & 0xffff)
        } else {
            name.to_owned()
        })
    }

    /// The original `TriggerElementParameter::GetAsString` text of a parameter.
    pub(super) fn param_text(&self, ta: &TriggerArt, p: &TriggerParameter) -> String {
        let strings = Some(self.doc.triggers().map_strings());
        match p.as_typed() {
            Some(TypedParamValue::Int(v)) => v.to_string(),
            Some(TypedParamValue::Float(v)) => fmt_num(v),
            Some(TypedParamValue::Variable(v)) => v,
            Some(TypedParamValue::Comparison(op)) => ta.s(compare_key(op)).to_owned(),
            Some(TypedParamValue::Bool(b)) => if b { "True" } else { "False" }.to_owned(),
            Some(TypedParamValue::ActorId(id)) => self.thing_label(id).unwrap_or_else(|| format!("ID: {id}")),
            Some(TypedParamValue::ActorNamed(n)) => n,
            Some(TypedParamValue::ActorAny) => ta.s("actorstrings_any").to_owned(),
            Some(TypedParamValue::ActorEvent) => ta.s("actorstrings_event").to_owned(),
            Some(TypedParamValue::ActorCondition) => ta.s("actorstrings_condition").to_owned(),
            Some(TypedParamValue::KingdomNamed(n)) => self
                .doc
                .kingdoms()
                .iter()
                .find(|k| k.id.eq_ignore_ascii_case(&n))
                .map_or(n, |k| k.display_name.clone()),
            Some(TypedParamValue::KingdomId(id)) => format!("ID: {id}"),
            Some(TypedParamValue::KingdomAny) => ta.s("kingdomstrings_any").to_owned(),
            Some(TypedParamValue::KingdomAll) => ta.s("kingdomstrings_all").to_owned(),
            Some(TypedParamValue::KingdomEvent) => ta.s("kingdomstrings_event").to_owned(),
            Some(TypedParamValue::KingdomCondition) => ta.s("kingdomstrings_condition").to_owned(),
            Some(TypedParamValue::Area(id)) => self
                .doc
                .areas()
                .into_iter()
                .find(|a| a.serialized_id == id)
                .map_or_else(|| ta.s("unknown_thing_id").to_owned(), |a| a.label),
            Some(TypedParamValue::Camera(id)) => self
                .doc
                .cameras()
                .into_iter()
                .find(|c| c.serialized_id == id)
                .map_or_else(|| ta.s("unknown_thing_id").to_owned(), |c| c.label),
            Some(TypedParamValue::Trigger(id)) => self.trigger_name(id, ta),
            Some(TypedParamValue::Location([x, y, z])) => format!("{x:.2}, {y:.2}, {z:.2}"),
            Some(TypedParamValue::State(s)) => s.to_string(),
            Some(TypedParamValue::ActorDataAny) => ta.s("actordatastrings_any").to_owned(),
            Some(TypedParamValue::DifficultyMap) => ta.s("trigger_get_from_map").to_owned(),
            Some(TypedParamValue::HeroRandom) => ta.s("herostrings_random").to_owned(),
            Some(TypedParamValue::Text(t)) if arg_index(p) == 13 => self
                .doc
                .objectives()
                .iter()
                .find(|o| o.name == t)
                .map(|o| if o.text.is_empty() { o.name.clone() } else { o.text.clone() })
                .unwrap_or_else(|| if t.is_empty() { ta.s("unknown_objective").to_owned() } else { t }),
            Some(TypedParamValue::Text(t)) if t.is_empty() => ta.s("unknown_data").to_owned(),
            Some(TypedParamValue::Text(t)) => t,
            Some(TypedParamValue::LocalizedKey(k)) => match strings.and_then(|s| s.get(&k)) {
                Some(v) => format!("\"{v}\""),
                None if k.is_empty() => ta.s("unknown_data").to_owned(),
                None => format!("#{k}"),
            },
            None => p.display_value(strings),
        }
    }

    /// The raw value an edit box starts with.
    pub(super) fn param_edit_value(&self, p: &TriggerParameter) -> String {
        match p.as_typed() {
            Some(TypedParamValue::Int(v)) => v.to_string(),
            Some(TypedParamValue::Float(v)) => fmt_num(v),
            Some(TypedParamValue::Variable(v) | TypedParamValue::ActorNamed(v) | TypedParamValue::KingdomNamed(v)) => v,
            Some(TypedParamValue::Text(t)) => t,
            Some(
                TypedParamValue::ActorId(id)
                | TypedParamValue::KingdomId(id)
                | TypedParamValue::Area(id)
                | TypedParamValue::Camera(id)
                | TypedParamValue::Trigger(id)
                | TypedParamValue::State(id),
            ) => id.to_string(),
            Some(TypedParamValue::Location([x, y, z])) => format!("{x:.2}, {y:.2}, {z:.2}"),
            Some(TypedParamValue::LocalizedKey(k)) => {
                self.doc.triggers().map_strings().get(&k).unwrap_or("").to_owned()
            }
            _ => String::new(),
        }
    }

    /// The element's sentence: its format string with `%1`.. replaced.
    pub(super) fn element_sentence(&self, ta: &TriggerArt, e: &TriggerElement) -> String {
        let format = ta.element(e.opcode).map(|t| t.format.as_str()).unwrap_or("");
        if format.is_empty() {
            return e.summary(Some(self.doc.triggers().map_strings()));
        }
        let mut out = String::new();
        let mut chars = format.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '%' {
                if let Some(d) = chars.peek().and_then(|c| c.to_digit(10)) {
                    chars.next();
                    match e.parameters.get((d as usize).wrapping_sub(1)) {
                        Some(p) => out.push_str(&self.param_text(ta, p)),
                        None => out.push_str("?"),
                    }
                    continue;
                }
                if chars.peek() == Some(&'%') {
                    chars.next();
                }
            }
            out.push(ch);
        }
        out
    }

    /// Variables a value parameter can name: the chunk's and those used.
    fn variable_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.doc.triggers().variables().iter().map(|v| v.name()).collect();
        for t in self.doc.triggers().triggers() {
            for e in t.all_elements() {
                for p in &e.parameters {
                    if let Some(TypedParamValue::Variable(v)) = p.as_typed()
                        && !v.is_empty()
                        && !names.iter().any(|n| n.eq_ignore_ascii_case(&v))
                    {
                        names.push(v);
                    }
                }
            }
        }
        names.sort_by_key(|n| n.to_ascii_lowercase());
        names
    }

    /// TEPDropDown entries of a parameter.
    pub(super) fn param_choices(&self, ta: &TriggerArt, e: &TriggerElement, pi: usize) -> Vec<Item> {
        let Some(p) = e.parameters.get(pi) else { return Vec::new() };
        let arg = arg_index(p);
        let allowed = tr::allowed_items_for(arg, e.opcode, pi);
        let has = |name: &str| allowed.iter().any(|s| s.name == name);
        let current = p.as_typed();
        let mut out: Vec<(String, TypedParamValue)> = Vec::new();
        match arg {
            1 => {
                for v in self.variable_names() {
                    out.push((v.clone(), TypedParamValue::Variable(v)));
                }
            }
            3 => {
                for op in ComparisonOp::ALL {
                    out.push((ta.s(compare_key(op)).to_owned(), TypedParamValue::Comparison(op)));
                }
            }
            5 => {
                if has("mi_actor_any") {
                    out.push((ta.s("actorstrings_any").to_owned(), TypedParamValue::ActorAny));
                }
                out.push((ta.s("actorstrings_event").to_owned(), TypedParamValue::ActorEvent));
                out.push((ta.s("actorstrings_condition").to_owned(), TypedParamValue::ActorCondition));
                let mut named: Vec<_> = self
                    .doc
                    .named_things()
                    .into_iter()
                    .filter(|t| t.class_code == 3)
                    .collect();
                named.sort_by_key(|t| t.name.to_ascii_lowercase());
                for t in named {
                    out.push((format!("{} ({})", t.name, short_name(&t.thing_id, 18)), TypedParamValue::ActorId(t.serialized_id)));
                }
            }
            6 => {
                for k in self.doc.kingdoms() {
                    out.push((k.display_name.clone(), TypedParamValue::KingdomNamed(k.id.clone())));
                }
                if has("mi_kingdom_all") {
                    out.push((ta.s("kingdomstrings_all").to_owned(), TypedParamValue::KingdomAll));
                }
                if has("mi_kingdom_any") {
                    out.push((ta.s("kingdomstrings_any").to_owned(), TypedParamValue::KingdomAny));
                }
                out.push((ta.s("kingdomstrings_event").to_owned(), TypedParamValue::KingdomEvent));
                out.push((ta.s("kingdomstrings_condition").to_owned(), TypedParamValue::KingdomCondition));
            }
            8 => out.push((ta.s("herostrings_random").to_owned(), TypedParamValue::HeroRandom)),
            10 => {
                for a in self.doc.areas() {
                    out.push((a.label.clone(), TypedParamValue::Area(a.serialized_id)));
                }
            }
            11 => {
                for cam in self.doc.cameras() {
                    out.push((cam.label.clone(), TypedParamValue::Camera(cam.serialized_id)));
                }
            }
            12 => {
                out.push(("True".into(), TypedParamValue::Bool(true)));
                out.push(("False".into(), TypedParamValue::Bool(false)));
            }
            13 => {
                for o in self.doc.objectives() {
                    let shown = if o.text.is_empty() { o.name.clone() } else { format!("{}: {}", o.name, o.text) };
                    out.push((shown, TypedParamValue::Text(o.name.clone())));
                }
            }
            23 => {
                for t in self.doc.triggers().triggers() {
                    out.push((self.trigger_name(t.id, ta), TypedParamValue::Trigger(t.id)));
                }
            }
            28 if has("mi_actor_data_any") => {
                out.push((ta.s("actordatastrings_any").to_owned(), TypedParamValue::ActorDataAny));
            }
            38 => {
                for d in ["easy", "medium", "hard"] {
                    out.push((d.to_owned(), TypedParamValue::Text(d.to_owned())));
                }
                out.push((ta.s("trigger_get_from_map").to_owned(), TypedParamValue::DifficultyMap));
            }
            _ => {}
        }
        out.into_iter()
            .map(|(label, v)| Item { selected: current.as_ref() == Some(&v), label, choice: Choice::Typed(v) })
            .collect()
    }

    /// Commit a typed field. Errors leave the document unchanged.
    pub(super) fn commit_text(&mut self, edit: TextEdit) -> Result<String, String> {
        let value = edit.buffer.trim().to_owned();
        let delta = match edit.target {
            TextTarget::TriggerName(ti) => self.doc.rename_trigger(ti, &value)?,
            TextTarget::TriggerDescription(ti) => self.doc.set_trigger_description(ti, &value)?,
            TextTarget::Param { trigger, section, element, param } => {
                let p = self
                    .doc
                    .triggers()
                    .trigger_at(trigger)
                    .and_then(|t| t.elements(section).get(element))
                    .and_then(|e| e.parameters.get(param))
                    .cloned()
                    .ok_or("The parameter no longer exists")?;
                let arg = arg_index(&p);
                if arg == 37 {
                    let clean = tr::sanitize_map_string_value(&value);
                    self.doc.set_trigger_localized_text(trigger, section, element, param, &clean)?.1
                } else {
                    let typed = match arg {
                        1 => {
                            if let Ok(i) = value.parse::<i32>() {
                                TypedParamValue::Int(i)
                            } else if let Ok(f) = value.parse::<f32>() {
                                TypedParamValue::Float(f)
                            } else if value.is_empty() || !value.is_ascii() {
                                return Err("Type a number or an ASCII variable name".into());
                            } else {
                                TypedParamValue::Variable(value.clone())
                            }
                        }
                        5 => value.parse::<u32>().map_or_else(|_| TypedParamValue::ActorNamed(value.clone()), TypedParamValue::ActorId),
                        6 => value.parse::<u32>().map_or_else(|_| TypedParamValue::KingdomNamed(value.clone()), TypedParamValue::KingdomId),
                        10 => TypedParamValue::Area(value.parse().map_err(|_| "Type an area ID")?),
                        11 => TypedParamValue::Camera(value.parse().map_err(|_| "Type a camera ID")?),
                        16 => TypedParamValue::State(value.parse().map_err(|_| "Type a state number")?),
                        18 => {
                            let n: Vec<f32> = value
                                .split(|c: char| c == ',' || c.is_whitespace())
                                .filter(|s| !s.is_empty())
                                .map(|s| s.parse::<f32>())
                                .collect::<Result<_, _>>()
                                .map_err(|_| "Type a location as x, y[, z]")?;
                            match n.as_slice() {
                                [x, y] => TypedParamValue::Location([*x, *y, self.doc.ground_height_at_world(*x, *y)]),
                                [x, y, z] => TypedParamValue::Location([*x, *y, *z]),
                                _ => return Err("Type a location as x, y[, z]".into()),
                            }
                        }
                        23 => TypedParamValue::Trigger(value.parse().map_err(|_| "Type a trigger ID")?),
                        _ => TypedParamValue::Text(value.clone()),
                    };
                    let new_variable = match &typed {
                        TypedParamValue::Variable(v) => !self.variable_names().iter().any(|n| n.eq_ignore_ascii_case(v)),
                        _ => false,
                    };
                    self.doc
                        .edit_triggers(|t| {
                            t.set_parameter(trigger, section, element, param, &typed)?;
                            if new_variable && let TypedParamValue::Variable(v) = &typed {
                                t.set_variable(v, 0.0)?;
                            }
                            Ok(())
                        })?
                        .1
                }
            }
            TextTarget::AreaName(pi) => self.doc.rename_area(pi, &value)?,
            TextTarget::AreaSize(pi) => {
                let radius: f32 = value.parse().map_err(|_| "Type a radius in metres")?;
                self.doc.resize_area(pi, AreaShape::Circle { radius })?
            }
            TextTarget::AreaWidth(pi) | TextTarget::AreaHeight(pi) => {
                let v: f32 = value.parse().map_err(|_| "Type a size in metres")?;
                let info = self.doc.areas().into_iter().find(|a| a.placement_index == pi).ok_or("No such area")?;
                let (w, h) = match info.shape {
                    AreaShape::Box { width, height } => (width, height),
                    AreaShape::Circle { radius } => (radius * 2., radius * 2.),
                    AreaShape::Raw(_) => (v, v),
                };
                let shape = if matches!(edit.target, TextTarget::AreaWidth(_)) {
                    AreaShape::Box { width: v, height: h }
                } else {
                    AreaShape::Box { width: w, height: v }
                };
                self.doc.resize_area(pi, shape)?
            }
        };
        let changed = !delta.is_empty();
        self.commit_instant_delta(delta, None);
        Ok(if changed { "Updated (Ctrl+Z to undo).".into() } else { String::new() })
    }

    pub(super) fn apply(&mut self, result: Result<EditDelta, String>, ok: &str, status: &mut String) -> bool {
        match result {
            Ok(d) => {
                let changed = !d.is_empty();
                self.commit_instant_delta(d, None);
                if !ok.is_empty() {
                    *status = ok.to_owned();
                }
                changed
            }
            Err(e) => {
                *status = e;
                false
            }
        }
    }

    pub(super) fn center_on_world(&mut self, x: f32, y: f32) {
        let cell = self.doc.tile_size().max(1.0);
        if self.zoom < 2 {
            self.zoom = 2;
        }
        let (w, h) = self.doc.dimensions();
        self.center_on_tile(((x / cell).max(0.) as usize).min(w - 1), ((y / cell).max(0.) as usize).min(h - 1));
    }

    /// Clamp the trigger panel selection after edits, undo or redo.
    pub(super) fn clamp_trigger_selection(&mut self) {
        let n = self.doc.triggers().triggers().len();
        let st = &mut self.trig;
        st.selected = match st.selected {
            _ if n == 0 => None,
            Some(i) => Some(i.min(n - 1)),
            None => Some(0),
        };
        let lens = st
            .selected
            .and_then(|ti| self.doc.triggers().trigger_at(ti))
            .map(|t| SECTIONS.map(|s| t.elements(s).len()));
        st.element = match (st.element, lens) {
            (Some((sec, i)), Some(l)) if i < l[section_index(sec)] => Some((sec, i)),
            (Some((sec, _)), Some(l)) if l[section_index(sec)] > 0 => Some((sec, l[section_index(sec)] - 1)),
            _ => None,
        };
        let params = st
            .element
            .zip(st.selected)
            .and_then(|((sec, ei), ti)| self.doc.triggers().trigger_at(ti)?.elements(sec).get(ei).map(|e| e.parameters.len()))
            .unwrap_or(0);
        if st.param >= params {
            st.param = 0;
        }
        if n > 0 {
            st.list_first = st.list_first.min(n.saturating_sub(LIST_ROWS));
        } else {
            st.list_first = 0;
        }
    }

    pub(super) fn select_trigger(&mut self, ti: usize) {
        self.trig.selected = Some(ti);
        self.trig.element = None;
        self.trig.element_first = 0;
        self.trig.param = 0;
        self.trig.open = None;
        self.trig.pick = None;
        if ti < self.trig.list_first {
            self.trig.list_first = ti;
        } else if ti >= self.trig.list_first + LIST_ROWS {
            self.trig.list_first = ti + 1 - LIST_ROWS;
        }
    }

    /// Keys of the Triggers and Areas layers; `Some(status)` when handled.
    /// The layer's own keys are taken even when nothing is selected, so they
    /// never fall through to another layer's selection.
    pub(super) fn layer_key(&mut self, key: KeyCode, ctrl: bool) -> Option<String> {
        let owned = matches!(
            (self.tab, key),
            (EditorTab::Triggers, KeyCode::Delete | KeyCode::BracketLeft | KeyCode::BracketRight | KeyCode::KeyN)
                | (EditorTab::Areas, KeyCode::Delete | KeyCode::KeyQ | KeyCode::KeyE)
        ) || (self.tab == EditorTab::Triggers && ctrl && key == KeyCode::KeyD);
        self.layer_key_inner(key, ctrl).or_else(|| owned.then(String::new))
    }

    fn layer_key_inner(&mut self, key: KeyCode, ctrl: bool) -> Option<String> {
        let mut status = String::new();
        match (self.tab, key) {
            (EditorTab::Triggers, KeyCode::Delete) => {
                let (ti, (sec, ei)) = self.trig.selected.zip(self.trig.element)?;
                let r = self.doc.remove_trigger_element(ti, sec, ei);
                self.apply(r, "Removed the element (Ctrl+Z to undo).", &mut status);
            }
            (EditorTab::Triggers, KeyCode::BracketLeft | KeyCode::BracketRight) => {
                let up = key == KeyCode::BracketLeft;
                let ti = self.trig.selected?;
                if let Some((sec, ei)) = self.trig.element {
                    let len = self.doc.triggers().trigger_at(ti)?.elements(sec).len();
                    let to = if up { ei.checked_sub(1)? } else { (ei + 1 < len).then_some(ei + 1)? };
                    let r = self.doc.reorder_trigger_element(ti, sec, ei, to);
                    if self.apply(r, "Moved the element.", &mut status) {
                        self.trig.element = Some((sec, to));
                    }
                } else {
                    let len = self.doc.triggers().triggers().len();
                    let to = if up { ti.checked_sub(1)? } else { (ti + 1 < len).then_some(ti + 1)? };
                    let r = self.doc.reorder_trigger(ti, to);
                    if self.apply(r, "Moved the trigger.", &mut status) {
                        self.select_trigger(to);
                    }
                }
            }
            (EditorTab::Triggers, KeyCode::KeyN) => {
                let (ti, (sec, ei)) = self.trig.selected.zip(self.trig.element)?;
                if sec != ElementSection::Conditions {
                    return None;
                }
                match self.doc.invert_trigger_condition(ti, ei) {
                    Ok((true, d)) => {
                        self.commit_instant_delta(d, None);
                        status = "Condition negated (Ctrl+Z to undo).".into();
                    }
                    Ok((false, _)) => status = "This condition has no negated form.".into(),
                    Err(e) => status = e,
                }
            }
            (EditorTab::Triggers, KeyCode::KeyD) if ctrl => {
                let ti = self.trig.selected?;
                match self.doc.duplicate_trigger(ti) {
                    Ok((ni, d)) => {
                        self.commit_instant_delta(d, None);
                        self.select_trigger(ni);
                        status = "Duplicated the trigger (Ctrl+Z to undo).".into();
                    }
                    Err(e) => status = e,
                }
            }
            (EditorTab::Areas, KeyCode::Delete) => self.delete_selected_area(&mut status),
            (EditorTab::Areas, KeyCode::KeyQ | KeyCode::KeyE) => {
                let sel = self.selected_area?;
                let yaw = self.doc.areas().into_iter().find(|a| a.placement_index == sel)?.yaw;
                let step = (if key == KeyCode::KeyE { -15f32 } else { 15. }).to_radians();
                let r = self.doc.rotate_area(sel, yaw + step);
                self.apply(r, "", &mut status);
            }
            _ => return None,
        }
        Some(status)
    }

    pub(super) fn delete_selected_area(&mut self, status: &mut String) {
        let Some(sel) = self.selected_area else { return };
        let force = self.area_force_delete == Some(sel);
        match self.doc.delete_area(sel, force) {
            Ok(d) => {
                self.area_force_delete = None;
                self.selected_area = None;
                self.commit_instant_delta(d, None);
                *status = "Deleted the area (Ctrl+Z to undo).".into();
            }
            Err(e) => {
                self.area_force_delete = Some(sel);
                *status = format!("{e}. Delete again to remove it anyway.");
            }
        }
    }

    // -----------------------------------------------------------------------
    // Areas on the map

    pub(super) fn area_at(&self, wx: f32, wy: f32, near_m: f32) -> Option<usize> {
        let areas = self.doc.areas();
        let inside = areas
            .iter()
            .filter(|a| area_contains(a, wx, wy))
            .min_by(|a, b| area_size(a).total_cmp(&area_size(b)));
        if let Some(a) = inside {
            return Some(a.placement_index);
        }
        areas
            .iter()
            .map(|a| ((a.position[0] - wx).hypot(a.position[1] - wy), a.placement_index))
            .filter(|(d, _)| *d <= near_m)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, i)| i)
    }

    /// Pointer on the map in the Areas layer: select, then drag to move.
    pub(super) fn areas_pointer(&mut self, wx: f32, wy: f32, mouse: &PointerInput, held: bool, near_m: f32, status: &mut String) {
        if mouse.left_pressed {
            self.area_force_delete = None;
            self.selected_area = self.area_at(wx, wy, near_m);
            if let Some(sel) = self.selected_area
                && let Some(a) = self.doc.areas().into_iter().find(|a| a.placement_index == sel)
            {
                self.area_grab = (a.position[0] - wx, a.position[1] - wy);
                self.dragging_area = true;
                *status = format!("Selected area \"{}\". Drag to move, Q/E to rotate.", a.label);
            }
        } else if self.dragging_area
            && (held || mouse.left_released)
            && let Some(sel) = self.selected_area
        {
            let (gx, gy) = self.area_grab;
            if let Ok(d) = self.doc.move_area(sel, wx + gx, wy + gy) {
                self.stroke.merge(d);
            }
        }
    }

    /// Areas (and, on the Triggers layer, the referenced area, camera or
    /// location) drawn over the map.
    pub(super) fn draw_overlay(&self, list: &mut DrawList, bounds: Rect, to_screen: &dyn Fn(f32, f32) -> (f32, f32)) {
        let referenced = if self.tab == EditorTab::Triggers { self.current_param_value() } else { None };
        for a in self.doc.areas() {
            let selected = match &referenced {
                Some(TypedParamValue::Area(id)) => *id == a.serialized_id,
                _ => self.tab == EditorTab::Areas && self.selected_area == Some(a.placement_index),
            };
            let color = if selected { GOLD } else { AQUA };
            let thick = if selected { 3. } else { 2. };
            let (fx, fy) = (a.yaw.cos(), a.yaw.sin());
            let (cx, cy) = (a.position[0], a.position[1]);
            let pts = area_outline(&a, to_screen);
            for w in pts.windows(2) {
                dotted(list, bounds, w[0], w[1], color, thick);
            }
            let (sx, sy) = to_screen(cx, cy);
            if bounds.contains(sx, sy) {
                let h = if selected { 4. } else { 3. };
                rect(list, Rect::new(sx - h, sy - h, sx + h, sy + h), color);
            }
            // Facing tick of a box (its local +Y).
            if matches!(a.shape, AreaShape::Box { .. }) && selected {
                let (ex, ey) = to_screen(cx + fx * 8., cy + fy * 8.);
                dotted(list, bounds, (sx, sy), (ex, ey), GOLD, 2.);
            }
        }
        if self.tab == EditorTab::Triggers {
            for cam in self.doc.cameras() {
                let (sx, sy) = to_screen(cam.position[0], cam.position[1]);
                if !bounds.contains(sx, sy) {
                    continue;
                }
                let selected = matches!(&referenced, Some(TypedParamValue::Camera(id)) if *id == cam.serialized_id);
                let h = if selected { 5. } else { 3. };
                rect(list, Rect::new(sx - h, sy - h, sx + h, sy + h), if selected { GOLD } else { MINT });
            }
            match &referenced {
                Some(TypedParamValue::Location([x, y, _])) => {
                    let (sx, sy) = to_screen(*x, *y);
                    if bounds.contains(sx, sy) {
                        rect(list, Rect::new(sx - 6., sy - 1., sx + 6., sy + 1.), CORAL);
                        rect(list, Rect::new(sx - 1., sy - 6., sx + 1., sy + 6.), CORAL);
                    }
                }
                Some(TypedParamValue::ActorId(id)) => {
                    if let Some(r) = self.doc.active_placements().find(|(_, r)| r.serialized_id == *id).map(|(_, r)| r) {
                        let p = r.position();
                        let (sx, sy) = to_screen(p[0], p[1]);
                        if bounds.contains(sx, sy) {
                            outline(list, Rect::new(sx - 8., sy - 8., sx + 8., sy + 8.), CORAL);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn current_param(&self) -> Option<(usize, ElementSection, usize, usize)> {
        let (ti, (sec, ei)) = self.trig.selected.zip(self.trig.element)?;
        Some((ti, sec, ei, self.trig.param))
    }

    pub(super) fn current_param_value(&self) -> Option<TypedParamValue> {
        let (ti, sec, ei, pi) = self.current_param()?;
        self.doc.triggers().trigger_at(ti)?.elements(sec).get(ei)?.parameters.get(pi)?.as_typed()
    }

    /// A map click requested by a Select button.
    pub(super) fn resolve_pick(&mut self, kind: PickKind, wx: f32, wy: f32, status: &mut String) {
        let Some((ti, sec, ei, pi)) = self.current_param() else { return };
        let value = match kind {
            PickKind::Location => Some(TypedParamValue::Location([wx, wy, self.doc.ground_height_at_world(wx, wy)])),
            PickKind::Area => self
                .area_at(wx, wy, 48.)
                .and_then(|i| self.doc.areas().into_iter().find(|a| a.placement_index == i))
                .map(|a| TypedParamValue::Area(a.serialized_id)),
            PickKind::Camera => self
                .doc
                .cameras()
                .into_iter()
                .map(|c| ((c.position[0] - wx).hypot(c.position[1] - wy), c.serialized_id))
                .filter(|(d, _)| *d < 48.)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, id)| TypedParamValue::Camera(id)),
            PickKind::Actor => self
                .doc
                .active_placements()
                .filter(|(_, r)| r.class_code == 3 && !r.thing_id.eq_ignore_ascii_case("placeholder_corpsunpacked"))
                .map(|(_, r)| {
                    let p = r.position();
                    ((p[0] - wx).hypot(p[1] - wy), r.serialized_id)
                })
                .filter(|(d, _)| *d < 48.)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, id)| TypedParamValue::ActorId(id)),
        };
        match value {
            Some(v) => {
                let r = self.doc.set_trigger_parameter(ti, sec, ei, pi, &v);
                self.apply(r, "Picked from the map (Ctrl+Z to undo).", status);
            }
            None => *status = "Nothing of that kind there; click closer.".into(),
        }
    }
}

/// The corners of an area's outline on the screen, the first one again at the end.
pub(super) fn area_outline(a: &AreaInfo, to_screen: &dyn Fn(f32, f32) -> (f32, f32)) -> Vec<(f32, f32)> {
    let (fx, fy) = (a.yaw.cos(), a.yaw.sin());
    let (cx, cy) = (a.position[0], a.position[1]);
    match a.shape {
        AreaShape::Circle { radius } => (0..=48)
            .map(|i| {
                let t = i as f32 / 48. * std::f32::consts::TAU;
                to_screen(cx + radius * t.cos(), cy + radius * t.sin())
            })
            .collect(),
        AreaShape::Box { width, height } => {
            let (hx, hy) = (width * 0.5, height * 0.5);
            [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy), (-hx, -hy)]
                .into_iter()
                .map(|(lx, ly)| to_screen(cx + lx * fy + ly * fx, cy - lx * fx + ly * fy))
                .collect()
        }
        AreaShape::Raw(_) => vec![to_screen(cx, cy)],
    }
}

fn area_contains(a: &AreaInfo, wx: f32, wy: f32) -> bool {
    let (dx, dy) = (wx - a.position[0], wy - a.position[1]);
    match a.shape {
        AreaShape::Circle { radius } => dx * dx + dy * dy <= radius * radius,
        AreaShape::Box { width, height } => {
            let (fx, fy) = (a.yaw.cos(), a.yaw.sin());
            let lx = dx * fy - dy * fx;
            let ly = dy * fy + dx * fx;
            lx.abs() <= width * 0.5 && ly.abs() <= height * 0.5
        }
        AreaShape::Raw(_) => dx * dx + dy * dy <= 1.0,
    }
}

fn area_size(a: &AreaInfo) -> f32 {
    match a.shape {
        AreaShape::Circle { radius } => radius * radius * std::f32::consts::PI,
        AreaShape::Box { width, height } => width * height,
        AreaShape::Raw(_) => 0.,
    }
}

pub(super) fn dotted(list: &mut DrawList, bounds: Rect, a: (f32, f32), b: (f32, f32), color: Rgba, thick: f32) {
    let len = (b.0 - a.0).hypot(b.1 - a.1);
    let steps = (len / 2.).ceil().clamp(1., 2000.) as usize;
    let h = thick * 0.5;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        if bounds.contains(x, y) {
            rect(list, Rect::new(x - h, y - h, x + h, y + h), color);
        }
    }
}

fn shape_text(shape: AreaShape) -> String {
    match shape {
        AreaShape::Circle { radius } => format!("r {}", fmt_num(radius)),
        AreaShape::Box { width, height } => format!("{} x {}", fmt_num(width), fmt_num(height)),
        AreaShape::Raw(_) => "point".into(),
    }
}

// ---------------------------------------------------------------------------
// The Triggers layer panel

#[allow(clippy::too_many_arguments)]
pub(super) fn trigger_panel(
    ui: &mut Ui,
    list: &mut DrawList,
    px: Px,
    input: &PointerInput,
    c: &mut Canvas,
    art: &EditorArt,
    ta: &TriggerArt,
    status: &mut String,
    tooltip: &mut Option<String>,
) {
    c.clamp_trigger_selection();
    let s = px.s;
    let panel = px.area(0., 352., 1016., 378.);
    art.panel_box(ui, list, panel);
    // Keep the bottom row of buttons (B=360) and checkboxes (B=359) clear of
    // the metallic frame rail while preserving every relative TGI offset.
    let inner_box = Rect::new(panel.l, panel.t - 6. * s, panel.r, panel.t + 356. * s);
    let w = |name: &str, ui: &Ui| TriggerArt::rect_in(&ta.widgets, name, inner_box, s, ui);
    let esp = w("ElementSpecificPanel", ui);
    let sp = |name: &str, ui: &Ui| TriggerArt::rect_in(&ta.specific, name, esp, s, ui);

    let ti = c.trig.selected;
    let elem = ti
        .zip(c.trig.element)
        .and_then(|(ti, (sec, ei))| c.doc.triggers().trigger_at(ti)?.elements(sec).get(ei).cloned());

    // Parameter editors of the selected parameter.
    let param = elem.as_ref().and_then(|e| e.parameters.get(c.trig.param).cloned());
    let arg = param.as_ref().map_or(0, arg_index);
    let choices = match (&elem, &param) {
        (Some(e), Some(_)) => c.param_choices(ta, e, c.trig.param),
        _ => Vec::new(),
    };
    let wants_edit = param.is_some() && !matches!(arg, 3 | 10 | 11 | 12 | 23);
    let wants_drop = !choices.is_empty();
    let dd_full = sp("TEPDropDown", ui);
    let (spec_drop, spec_edit) = match (wants_drop, wants_edit) {
        (true, true) => (
            Rect::new(dd_full.l, dd_full.t, dd_full.l + 240. * s, dd_full.b),
            Rect::new(dd_full.l + 250. * s, dd_full.t, esp.r.min(panel.r - 16. * s), dd_full.b),
        ),
        _ => (dd_full, sp("TEPEditBox", ui)),
    };
    let type_dd = w("TriggerElementTypeDropDown", ui);
    let param_dd = w("TriggerElementToEditDropDown", ui);

    // The open drop-down's entries and list rectangle.
    let popup = c.trig.open.and_then(|kind| {
        let (anchor, items): (Rect, Vec<Item>) = match kind {
            Dropdown::ElementType => {
                let e = elem.as_ref()?;
                let kind = e.kind()?;
                let ops = &ta.sorted[kind as usize];
                (
                    type_dd,
                    ops.iter()
                        .map(|&op| Item {
                            label: ta.element(op).map_or_else(String::new, |t| t.name.clone()),
                            choice: Choice::Opcode(op),
                            selected: op == e.opcode,
                        })
                        .collect(),
                )
            }
            Dropdown::Param => {
                let e = elem.as_ref()?;
                (
                    param_dd,
                    e.parameters
                        .iter()
                        .enumerate()
                        .map(|(i, p)| Item {
                            label: format!("{}: {}", i + 1, ta.s(p.argument_spec().map_or("ma_invalid", |a| a.name))),
                            choice: Choice::Param(i),
                            selected: i == c.trig.param,
                        })
                        .collect(),
                )
            }
            Dropdown::Specific => (spec_drop, choices.clone()),
        };
        if items.is_empty() {
            return None;
        }
        let rows = items.len().min(DROP_ROWS);
        let rh = 22. * s;
        let width = anchor.width().max(240. * s);
        let left = anchor.l.min(panel.r - 8. * s - width).max(panel.l + 4. * s);
        let r = Rect::new(left, anchor.t - rows as f32 * rh, left + width, anchor.t);
        Some((kind, anchor, items, r, rh))
    });
    if popup.is_none() {
        c.trig.open = None;
    }
    let wd = Widgets { input, blocked: popup.as_ref().map(|p| p.3), s };

    // Titles.
    let tl = Rect::new(panel.l + 40. * s, panel.t + 16. * s, panel.l + 240. * s, panel.t + 34. * s);
    text(ui, list, tl, ta.s("layer_triggers_Child_text"), "small", GOLD, false);
    let te = Rect::new(panel.l + 260. * s, panel.t + 16. * s, panel.l + 470. * s, panel.t + 34. * s);
    text(ui, list, te, ta.s("layer_triggers_Child_text_2"), "small", GOLD, false);

    // Trigger list.
    let lb = w("TriggerListBox", ui);
    let rh = (lb.height() - 6. * s) / LIST_ROWS as f32;
    rect(list, lb, INK);
    outline(list, lb, FRAME);
    let triggers: Vec<(String, bool)> = c
        .doc
        .triggers()
        .triggers()
        .iter()
        .map(|t| (t.name(), t.is_enabled()))
        .collect();
    if input.wheel != 0.0 && wd.hot(lb) {
        let max = triggers.len().saturating_sub(LIST_ROWS);
        c.trig.list_first = if input.wheel < 0. { (c.trig.list_first + 1).min(max) } else { c.trig.list_first.saturating_sub(1) };
    }
    for (row, (i, (name, enabled))) in triggers.iter().enumerate().skip(c.trig.list_first).take(LIST_ROWS).enumerate() {
        let r = Rect::new(lb.l + 3. * s, lb.t + 3. * s + row as f32 * rh, lb.r - 3. * s, lb.t + 3. * s + (row + 1) as f32 * rh);
        let selected = c.trig.selected == Some(i);
        if selected {
            rect(list, r, [0.31, 0.33, 0.23, 1.]);
        } else if wd.hot(r) {
            rect(list, r, [0.22, 0.24, 0.21, 1.]);
        }
        let shown = if name.is_empty() { ta.s("trigger|d").replace("%d", &(i + 1).to_string()) } else { name.clone() };
        let inner = Rect::new(r.l + 4. * s, r.t, r.r - 4. * s, r.b);
        let shown = ui.ellipsis_text("small", &shown, inner.width()).1;
        text(ui, list, inner, &shown, "small", if *enabled { CREAM } else { [0.6, 0.6, 0.55, 1.] }, false);
        if wd.clicked(r) {
            c.select_trigger(i);
        }
    }
    if triggers.len() > LIST_ROWS {
        let max = triggers.len().saturating_sub(LIST_ROWS).max(1);
        let bar_h = (lb.height() - 6. * s) * LIST_ROWS as f32 / triggers.len() as f32;
        let at = lb.t + 3. * s + (lb.height() - 6. * s - bar_h) * c.trig.list_first as f32 / max as f32;
        rect(list, Rect::new(lb.r - 4. * s, at, lb.r - 1., at + bar_h), FRAME);
    }

    let r = w("TriggerAddButton", ui);
    if wd.hot(r) {
        *tooltip = Some(ta.s("layer_triggers_TriggerAddButton_ToolTip").to_owned());
    }
    if wd.button(ui, list, r, ta.s("layer_triggers_TriggerAddButton_Client_View_text"), false, true) {
        let n = c.doc.triggers().triggers().len() + 1;
        let (i, d) = c.doc.add_trigger(&ta.s("trigger|d").replace("%d", &n.to_string()), "");
        c.commit_instant_delta(d, None);
        c.select_trigger(i);
        *status = "New trigger: add events, conditions and effects (Ctrl+Z to undo).".into();
    }
    let r = w("TriggerRemoveButton", ui);
    if wd.hot(r) {
        *tooltip = Some(ta.s("layer_triggers_TriggerRemoveButton_ToolTip").to_owned());
    }
    if wd.button(ui, list, r, ta.s("layer_triggers_TriggerRemoveButton_Client_View_text"), false, ti.is_some())
        && let Some(i) = ti
    {
        let refs = c
            .doc
            .triggers()
            .trigger_at(i)
            .map(|t| c.doc.triggers().triggers_referencing_trigger(t.id))
            .unwrap_or_default();
        let r = c.doc.delete_trigger(i);
        let msg = if refs.is_empty() {
            "Deleted the trigger (Ctrl+Z to undo).".to_owned()
        } else {
            format!("Deleted the trigger; still named by: {}", refs.iter().map(|r| r.2.as_str()).collect::<Vec<_>>().join(", "))
        };
        c.apply(r, &msg, status);
        c.trig.element = None;
    }

    // Active / Repeats / OR conditions toggles.
    let flags = ti.and_then(|i| c.doc.triggers().trigger_at(i)).map(|t| (t.is_enabled(), t.is_repeat(), t.condition_mode()));
    let (active, repeats, mode) = flags.unwrap_or((false, false, ConditionMode::All));
    for (button, label_key, tip, on, which) in [
        ("TriggerActiveButton", "TriggerActiveButtonLabel", "layer_triggers_TriggerActiveButton_ToolTip", active, 0),
        ("TriggerRepeatsButton", "TriggerRepeatsButtonLabel", "layer_triggers_TriggerRepeatsButton_ToolTip", repeats, 1),
        ("TriggerOrConditionsButton", "TriggerOrConditionsLabel", "layer_triggers_TriggerOrConditionsButton_ToolTip", mode == ConditionMode::Any, 2),
    ] {
        let r = w(button, ui);
        let lr = w(label_key, ui);
        let label_text = match which {
            0 => ta.s("layer_triggers_TriggerActiveButtonLabel_Label_text"),
            1 => ta.s("layer_triggers_TriggerRepeatsButtonLabel_Label_text"),
            _ => ta.s("layer_triggers_TriggerOrConditionsLabel_Label_text"),
        };
        text(ui, list, lr, label_text, "small", if flags.is_some() { CREAM } else { FRAME }, false);
        if wd.hot(r) || wd.hot(lr) {
            *tooltip = Some(ta.s(tip).to_owned());
        }
        let hit = wd.toggle(list, r, on, flags.is_some()) || (flags.is_some() && wd.clicked(lr));
        if hit && let Some(i) = ti {
            let res = match which {
                0 => c.doc.set_trigger_enabled(i, !on),
                1 => c.doc.set_trigger_repeat(i, !on),
                _ => c.doc.set_trigger_condition_mode(i, if on { ConditionMode::All } else { ConditionMode::Any }),
            };
            c.apply(res, "", status);
        }
    }

    // Element list: events, conditions, effects, each under its title.
    let eb = w("TriggersElementsListBox", ui);
    rect(list, eb, INK);
    outline(list, eb, FRAME);
    let mut rows: Vec<(Option<(ElementSection, usize)>, String, Rgba, String)> = Vec::new();
    if let Some(t) = ti.and_then(|i| c.doc.triggers().trigger_at(i)) {
        for (k, (sec, key)) in SECTIONS.into_iter().zip(["event", "condition", "effect"]).enumerate() {
            rows.push((None, format!("- {} -", ta.s(key)), ta.colors[3 + k], String::new()));
            for (i, e) in t.elements(sec).iter().enumerate() {
                let help = ta.element(e.opcode).map(|t| t.help.clone()).unwrap_or_default();
                rows.push((Some((sec, i)), c.element_sentence(ta, e), ta.colors[k], help));
            }
        }
    }
    if input.wheel != 0.0 && wd.hot(eb) {
        let max = rows.len().saturating_sub(LIST_ROWS);
        c.trig.element_first = if input.wheel < 0. { (c.trig.element_first + 1).min(max) } else { c.trig.element_first.saturating_sub(1) };
    }
    c.trig.element_first = c.trig.element_first.min(rows.len().saturating_sub(LIST_ROWS));
    for (row, (key, line, color, help)) in rows.iter().skip(c.trig.element_first).take(LIST_ROWS).enumerate() {
        let r = Rect::new(eb.l + 3. * s, eb.t + 3. * s + row as f32 * rh, eb.r - 3. * s, eb.t + 3. * s + (row + 1) as f32 * rh);
        let selected = key.is_some() && *key == c.trig.element;
        if selected {
            rect(list, r, [0.31, 0.33, 0.23, 1.]);
        } else if key.is_some() && wd.hot(r) {
            rect(list, r, [0.22, 0.24, 0.21, 1.]);
        }
        let indent = if key.is_some() { 10. } else { 2. } * s;
        let inner = Rect::new(r.l + indent, r.t, r.r - 4. * s, r.b);
        let shown = ui.ellipsis_text("small", line, inner.width()).1;
        text(ui, list, inner, &shown, "small", *color, false);
        if key.is_some() && wd.hot(r) {
            *tooltip = Some(if help.is_empty() { line.clone() } else { format!("{line}  -  {help}") });
        }
        if let Some(k) = key
            && wd.clicked(r)
        {
            c.trig.element = Some(*k);
            c.trig.param = 0;
            c.trig.open = None;
            c.trig.pick = None;
        }
    }
    if rows.len() > LIST_ROWS {
        let max = rows.len().saturating_sub(LIST_ROWS).max(1);
        let bar_h = (eb.height() - 6. * s) * LIST_ROWS as f32 / rows.len() as f32;
        let at = eb.t + 3. * s + (eb.height() - 6. * s - bar_h) * c.trig.element_first as f32 / max as f32;
        rect(list, Rect::new(eb.r - 4. * s, at, eb.r - 1., at + bar_h), FRAME);
    }

    // + Event / + Condition / + Effect / Delete.
    for (button, label_key, tip, sec, opcode) in [
        ("TriggerAddEventPushButton", "layer_triggers_TriggerAddEventPushButton_Client_View_text", "layer_triggers_TriggerAddEventPushButton_ToolTip", ElementSection::Events, 5),
        ("TriggerAddConditionPushButton", "layer_triggers_TriggerAddConditionPushButton_Client_View_text", "layer_triggers_TriggerAddConditionPushButton_ToolTip", ElementSection::Conditions, 0),
        ("TriggerAddEffectPushButton", "layer_triggers_TriggerAddEffectPushButton_Client_View_text", "layer_triggers_TriggerAddEffectPushButton_ToolTip", ElementSection::Actions, 36),
    ] {
        let r = w(button, ui);
        if wd.hot(r) {
            *tooltip = Some(ta.s(tip).to_owned());
        }
        if wd.button(ui, list, r, ta.s(label_key), false, ti.is_some())
            && let Some(i) = ti
        {
            match c.doc.add_trigger_element(i, sec, opcode) {
                Ok((ei, d)) => {
                    c.commit_instant_delta(d, None);
                    c.trig.element = Some((sec, ei));
                    c.trig.param = 0;
                    c.trig.open = None;
                    // Keep the new row visible.
                    if let Some(t) = c.doc.triggers().trigger_at(i) {
                        let mut at = 0;
                        for s2 in SECTIONS {
                            at += 1;
                            if s2 == sec {
                                at += ei;
                                break;
                            }
                            at += t.elements(s2).len();
                        }
                        if at >= c.trig.element_first + LIST_ROWS {
                            c.trig.element_first = at + 1 - LIST_ROWS;
                        }
                    }
                    *status = "Added; choose its type and parameters on the right (Ctrl+Z to undo).".into();
                }
                Err(e) => *status = e,
            }
        }
    }
    let r = w("TriggerDeleteElementPushbutton", ui);
    if wd.hot(r) {
        *tooltip = Some(ta.s("layer_triggers_TriggerDeleteElementPushbutton_ToolTip").to_owned());
    }
    if wd.button(ui, list, r, ta.s("layer_triggers_TriggerDeleteElementPushbutton_Client_View_text"), false, elem.is_some())
        && let Some((i, (sec, ei))) = ti.zip(c.trig.element)
    {
        let r = c.doc.remove_trigger_element(i, sec, ei);
        c.apply(r, "Removed the element (Ctrl+Z to undo).", status);
    }

    // Name and description.
    let (name, desc) = ti
        .and_then(|i| c.doc.triggers().trigger_at(i))
        .map(|t| (t.name(), t.description()))
        .unwrap_or_default();
    let focus = |target: TextTarget, c: &Canvas| c.text_edit.as_ref().filter(|e| e.target == target).cloned();
    if let Some(i) = ti {
        let r = w("TriggerNameEditbox", ui);
        let f = focus(TextTarget::TriggerName(i), c);
        if wd.edit_box(ui, list, r, &name, ta.s("layer_triggers_TriggerNameEditbox_text"), f.as_ref(), false, true) {
            c.text_edit = Some(TextEdit::new(TextTarget::TriggerName(i), name.clone()));
        }
        let r = w("TriggerDescriptionEditbox", ui);
        let f = focus(TextTarget::TriggerDescription(i), c);
        if wd.edit_box(ui, list, r, &desc, ta.s("layer_triggers_TriggerDescriptionEditbox_text"), f.as_ref(), true, true) {
            c.text_edit = Some(TextEdit::new(TextTarget::TriggerDescription(i), desc.clone()));
        }
    } else {
        let r = w("TriggerNameEditbox", ui);
        wd.edit_box(ui, list, r, "", ta.s("layer_triggers_TriggerNameEditbox_text"), None, false, false);
        let r = w("TriggerDescriptionEditbox", ui);
        wd.edit_box(ui, list, r, "", ta.s("layer_triggers_TriggerDescriptionEditbox_text"), None, true, false);
    }

    // Element type and parameter drop-downs, the sentence, the specifics.
    if let Some(e) = &elem {
        let open = c.trig.open == Some(Dropdown::ElementType);
        let current = ta.element(e.opcode).map_or_else(|| e.name(), |t| t.name.clone());
        if wd.hot(type_dd) {
            *tooltip = Some(ta.s("layer_triggers_TriggerElementTypeDropDown_ToolTip").to_owned());
        }
        if wd.dropdown(ui, list, type_dd, &current, open, true) {
            c.trig.open = if open { None } else { Some(Dropdown::ElementType) };
            c.trig.drop_first = ta.sorted[e.kind().map_or(0, |k| k as usize)]
                .iter()
                .position(|&op| op == e.opcode)
                .unwrap_or(0)
                .saturating_sub(DROP_ROWS / 2);
        }
        let open = c.trig.open == Some(Dropdown::Param);
        let current = e
            .parameters
            .get(c.trig.param)
            .map(|p| format!("{}: {}", c.trig.param + 1, ta.s(p.argument_spec().map_or("ma_invalid", |a| a.name))))
            .unwrap_or_else(|| "-".into());
        if wd.hot(param_dd) {
            *tooltip = Some(ta.s("layer_triggers_TriggerElementToEditDropDown_ToolTip").to_owned());
        }
        if wd.dropdown(ui, list, param_dd, &current, open, !e.parameters.is_empty()) {
            c.trig.open = if open { None } else { Some(Dropdown::Param) };
            c.trig.drop_first = 0;
        }
        let tr_rect = w("TriggerElementText", ui);
        let sentence = c.element_sentence(ta, e);
        text(ui, list, tr_rect, &sentence, "small", CREAM, true);

        if let Some(p) = &param
            && let Some((i, sec, ei, pi)) = c.current_param()
        {
            if wants_drop {
                let open = c.trig.open == Some(Dropdown::Specific);
                if wd.hot(spec_drop) {
                    *tooltip = Some(ta.s("layer_triggers_ElementSpecificPanel_TEPDropDown_ToolTip").to_owned());
                }
                let current = c.param_text(ta, p);
                if wd.dropdown(ui, list, spec_drop, &current, open, true) {
                    c.trig.open = if open { None } else { Some(Dropdown::Specific) };
                    c.trig.drop_first = choices.iter().position(|it| it.selected).unwrap_or(0).saturating_sub(DROP_ROWS / 2);
                }
            }
            if wants_edit {
                let target = TextTarget::Param { trigger: i, section: sec, element: ei, param: pi };
                let f = focus(target, c);
                let value = c.param_edit_value(p);
                if wd.edit_box(ui, list, spec_edit, &value, ta.s(p.argument_spec().map_or("ma_value", |a| a.name)), f.as_ref(), false, true) {
                    c.text_edit = Some(TextEdit::new(target, value));
                }
            }
            // Select (pick on the map) and Center buttons.
            let pick = match arg {
                5 => Some((PickKind::Actor, "Actor", "ToolTip", "Tooltip")),
                10 => Some((PickKind::Area, "Area", "ToolTip", "ToolTip")),
                11 => Some((PickKind::Camera, "Camera", "Tooltip", "ToolTip")),
                18 => Some((PickKind::Location, "Location", "ToolTip", "ToolTip")),
                _ => None,
            };
            if let Some((kind, what, select_tip, center_tip)) = pick {
                let sr = sp(&format!("Select{what}PushButton"), ui);
                let cr = sp(&format!("Center{what}PushButton"), ui);
                let select_text = ta.s(&format!("layer_triggers_ElementSpecificPanel_Select{what}PushButton_Client_View_text")).to_owned();
                let center_text = ta.s(&format!("layer_triggers_ElementSpecificPanel_Center{what}PushButton_Client_View_text")).to_owned();
                if wd.hot(sr) {
                    *tooltip = Some(ta.s(&format!("layer_triggers_ElementSpecificPanel_Select{what}PushButton_{select_tip}")).to_owned());
                }
                if wd.hot(cr) {
                    *tooltip = Some(ta.s(&format!("layer_triggers_ElementSpecificPanel_Center{what}PushButton_{center_tip}")).to_owned());
                }
                let picking = c.trig.pick == Some(kind);
                if wd.button(ui, list, sr, &select_text, picking, true) {
                    c.trig.pick = if picking { None } else { Some(kind) };
                    if !picking {
                        *status = "Click on the map above to choose it (right-click cancels).".into();
                    }
                }
                let target = match p.as_typed() {
                    Some(TypedParamValue::Location([x, y, _])) => Some((x, y)),
                    Some(TypedParamValue::Area(id)) => c.doc.areas().into_iter().find(|a| a.serialized_id == id).map(|a| (a.position[0], a.position[1])),
                    Some(TypedParamValue::Camera(id)) => c.doc.cameras().into_iter().find(|a| a.serialized_id == id).map(|a| (a.position[0], a.position[1])),
                    Some(TypedParamValue::ActorId(id)) => c
                        .doc
                        .active_placements()
                        .find(|(_, r)| r.serialized_id == id)
                        .map(|(_, r)| (r.position()[0], r.position()[1])),
                    _ => None,
                };
                if wd.button(ui, list, cr, &center_text, false, target.is_some())
                    && let Some((x, y)) = target
                {
                    c.center_on_world(x, y);
                }
            }
        }
    } else {
        let tr_rect = w("TriggerElementText", ui);
        let hint = if ti.is_some() {
            "Select an element, or add one with + Event, + Condition or + Effect."
        } else {
            "Create a trigger with New."
        };
        text(ui, list, tr_rect, hint, "small", [0.7, 0.7, 0.64, 1.], true);
    }

    // A map click for a Select button.
    if let Some((wx, wy)) = c.pick_click.take()
        && let Some(kind) = c.trig.pick.take()
    {
        c.resolve_pick(kind, wx, wy, status);
    }

    // The open drop-down list, over everything else.
    if let Some((kind, anchor, items, pr, rh)) = popup {
        let max = items.len().saturating_sub(DROP_ROWS);
        if input.wheel != 0.0 && input.pos.is_some_and(|p| pr.contains(p.x, p.y)) {
            c.trig.drop_first = if input.wheel < 0. { (c.trig.drop_first + 1).min(max) } else { c.trig.drop_first.saturating_sub(1) };
        }
        c.trig.drop_first = c.trig.drop_first.min(max);
        rect(list, pr, [0.08, 0.09, 0.08, 1.]);
        outline(list, pr, GOLD);
        let mut chosen = None;
        for (row, item) in items.iter().enumerate().skip(c.trig.drop_first).take(DROP_ROWS) {
            let i = row - c.trig.drop_first;
            let r = Rect::new(pr.l + 1., pr.t + i as f32 * rh, pr.r - 1., pr.t + (i + 1) as f32 * rh);
            let hot = input.pos.is_some_and(|p| r.contains(p.x, p.y));
            if item.selected {
                rect(list, r, [0.31, 0.33, 0.23, 1.]);
            } else if hot {
                rect(list, r, [0.25, 0.27, 0.23, 1.]);
            }
            let inner = Rect::new(r.l + 6. * s, r.t, r.r - 6. * s, r.b);
            let shown = ui.ellipsis_text("small", &item.label, inner.width()).1;
            text(ui, list, inner, &shown, "small", if hot { GOLD } else { CREAM }, false);
            if hot {
                if let Choice::Opcode(op) = item.choice
                    && let Some(t) = ta.element(op)
                    && !t.help.is_empty()
                {
                    *tooltip = Some(t.help.clone());
                }
                if input.left_pressed {
                    chosen = Some(item.choice.clone());
                }
            }
        }
        if items.len() > DROP_ROWS {
            let bar_h = pr.height() * DROP_ROWS as f32 / items.len() as f32;
            let at = pr.t + (pr.height() - bar_h) * c.trig.drop_first as f32 / max.max(1) as f32;
            rect(list, Rect::new(pr.r - 4. * s, at, pr.r - 1., at + bar_h), FRAME);
        }
        if let Some(choice) = chosen {
            c.trig.open = None;
            if let Some((i, sec, ei, pi)) = c.current_param().or_else(|| ti.zip(c.trig.element).map(|(i, (sec, ei))| (i, sec, ei, 0))) {
                match choice {
                    Choice::Opcode(op) => {
                        let r = c.doc.replace_trigger_element(i, sec, ei, op);
                        if c.apply(r, "Changed the element type (Ctrl+Z to undo).", status) {
                            c.trig.param = 0;
                        }
                    }
                    Choice::Param(p) => c.trig.param = p,
                    Choice::Typed(v) => {
                        let r = c.doc.set_trigger_parameter(i, sec, ei, pi, &v);
                        c.apply(r, "", status);
                    }
                }
            }
        } else if input.left_pressed
            && c.trig.open == Some(kind)
            && !input.pos.is_some_and(|p| pr.contains(p.x, p.y) || anchor.contains(p.x, p.y))
        {
            c.trig.open = None;
        }
    }
}

/// Lines of the right column on the Triggers layer: counts, variables, timers,
/// validation summary, and quick Copy/Negate authoring buttons.
pub(super) fn trigger_summary(
    ui: &mut Ui,
    list: &mut DrawList,
    px: Px,
    input: &PointerInput,
    c: &mut Canvas,
    status: &mut String,
) {
    let wd = Widgets { input, blocked: None, s: px.s };
    let (n_trigs, active, vars_text, timers, areas_len) = {
        let t = c.doc.triggers();
        let active = t.triggers().iter().filter(|t| t.is_enabled()).count();
        let vars: Vec<String> = t.variables().iter().map(|v| format!("{} = {}", v.name(), fmt_num(v.value()))).collect();
        let vars = if vars.is_empty() { "No variables".to_owned() } else { vars.join(", ") };
        (t.triggers().len(), active, vars, c.doc.timers().len(), c.doc.areas().len())
    };
    label(
        ui,
        list,
        px.area(684., 246., 312., 20.),
        &format!("{n_trigs} triggers ({active} active)  |  {areas_len} areas  |  {timers} timers"),
        "small",
        GOLD,
    );
    let shown = ui.ellipsis_text("small", &vars_text, 306. * px.s).1;
    label(ui, list, px.area(684., 268., 312., 20.), &shown, "small", CREAM);

    let can_copy = c.trig.selected.is_some();
    let can_negate = matches!(c.trig.element, Some((ElementSection::Conditions, _)));
    if wd.button(ui, list, px.area(684., 292., 96., 24.), "Copy Trig", false, can_copy)
        && let Some(ti) = c.trig.selected
    {
        match c.doc.duplicate_trigger(ti) {
            Ok((ni, d)) => {
                c.commit_instant_delta(d, None);
                c.select_trigger(ni);
                *status = "Duplicated the trigger (Ctrl+Z to undo).".into();
            }
            Err(e) => *status = e,
        }
    }
    if wd.button(ui, list, px.area(786., 292., 96., 24.), "Negate (N)", false, can_negate)
        && let Some((ti, (ElementSection::Conditions, ei))) = c.trig.selected.zip(c.trig.element)
    {
        match c.doc.invert_trigger_condition(ti, ei) {
            Ok((true, d)) => {
                c.commit_instant_delta(d, None);
                *status = "Condition negated (Ctrl+Z to undo).".into();
            }
            Ok((false, _)) => *status = "This condition has no negated form.".into(),
            Err(e) => *status = e,
        }
    }
    let val = c.doc.validate();
    let (vtxt, vcol) = if val.is_valid() {
        (format!("OK ({}w)", val.warning_count()), MINT)
    } else {
        (format!("{} ERR", val.error_count()), CORAL)
    };
    label(ui, list, px.area(888., 292., 108., 24.), &vtxt, "small", vcol);
}

// ---------------------------------------------------------------------------
// The Areas layer panel (right column)

#[allow(clippy::too_many_arguments)]
pub(super) fn areas_panel(
    ui: &mut Ui,
    list: &mut DrawList,
    px: Px,
    input: &PointerInput,
    c: &mut Canvas,
    ta: &TriggerArt,
    status: &mut String,
    tooltip: &mut Option<String>,
) {
    let wd = Widgets { input, blocked: None, s: px.s };
    let s = px.s;
    let areas = c.doc.areas();
    if let Some(sel) = c.selected_area
        && !areas.iter().any(|a| a.placement_index == sel)
    {
        c.selected_area = None;
    }
    let has_layer = c.doc.actors().is_some();
    let max_first = areas.len().saturating_sub(1) / AREA_ROWS * AREA_ROWS;
    c.area_first = c.area_first.min(max_first);

    // Header with paging.
    if wd.button(ui, list, px.area(684., 84., 44., 26.), "Prev", false, c.area_first > 0) {
        c.area_first = c.area_first.saturating_sub(AREA_ROWS);
    }
    label(
        ui,
        list,
        px.area(731., 84., 218., 26.),
        &format!("{}  {}   {} / {}", ta.s("menu_panel_ItemEntry_text_8"), areas.len(), c.area_first / AREA_ROWS + 1, areas.len().div_ceil(AREA_ROWS).max(1)),
        "small",
        GOLD,
    );
    if wd.button(ui, list, px.area(951., 84., 45., 26.), "Next", false, c.area_first + AREA_ROWS < areas.len()) {
        c.area_first += AREA_ROWS;
    }

    // Area list.
    let lb = px.area(684., 114., 312., AREA_ROWS as f32 * 28.);
    if input.wheel != 0.0 && wd.hot(lb) {
        c.area_first = if input.wheel < 0. { (c.area_first + AREA_ROWS).min(max_first) } else { c.area_first.saturating_sub(AREA_ROWS) };
    }
    for (row, a) in areas.iter().skip(c.area_first).take(AREA_ROWS).enumerate() {
        let r = px.area(684., 114. + row as f32 * 28., 312., 26.);
        let caption = format!("{}  ({})", short_name(&a.label, 22), shape_text(a.shape));
        if wd.button(ui, list, r, &caption, c.selected_area == Some(a.placement_index), true) {
            c.selected_area = Some(a.placement_index);
            c.area_force_delete = None;
            if c.zoom > 1 {
                c.center_on_world(a.position[0], a.position[1]);
            }
        }
    }
    if areas.is_empty() {
        label(ui, list, px.area(684., 126., 312., 28.), "No areas on this map.", "small", CREAM);
    }

    // New Box / New Circle / Delete / Center.
    let (cw, ch) = {
        let cell = c.doc.tile_size();
        let view = c.view();
        ((c.origin.0 as f32 + view.0 as f32 * 0.5) * cell, (c.origin.1 as f32 + view.1 as f32 * 0.5) * cell)
    };
    for (r, key, tip, which) in [
        (px.area(684., 286., 154., 30.), "layer_areas_AreaAddSquareAreaButton_Client_View_text", "layer_areas_AreaAddSquareAreaButton_ToolTip", 0),
        (px.area(842., 286., 154., 30.), "layer_areas_AreaAddCircleAreaButton_Client_View_text", "layer_areas_AreaAddCircleAreaButton_ToolTip", 1),
    ] {
        if wd.hot(r) {
            *tooltip = Some(ta.s(tip).to_owned());
        }
        if wd.button(ui, list, r, ta.s(key), false, has_layer) {
            let name = format!("Area {}", c.doc.areas().len() + 1);
            let res = if which == 0 {
                c.doc.add_box_area(&name, cw, ch, 32., 24., -std::f32::consts::FRAC_PI_2)
            } else {
                c.doc.add_circle_area(&name, cw, ch, 16.)
            };
            match res {
                Ok((idx, d)) => {
                    c.commit_instant_delta(d, None);
                    c.selected_area = Some(idx);
                    c.area_first = (c.doc.areas().len().saturating_sub(1) / AREA_ROWS) * AREA_ROWS;
                    *status = format!("Created \"{name}\" at the view centre; drag it on the map (Ctrl+Z to undo).");
                }
                Err(e) => *status = e,
            }
        }
    }
    let sel = c.selected_area.and_then(|i| areas.iter().find(|a| a.placement_index == i).cloned());
    let r = px.area(684., 320., 154., 30.);
    if wd.hot(r) {
        *tooltip = Some(ta.s("layer_areas_AreaDeleteAreaButton_ToolTip").to_owned());
    }
    let del_text = if sel.is_some() && c.area_force_delete == c.selected_area { "Delete anyway" } else { ta.s("layer_areas_AreaDeleteAreaButton_Client_View_text") };
    if wd.button(ui, list, r, del_text, c.area_force_delete.is_some() && c.area_force_delete == c.selected_area, sel.is_some()) {
        c.delete_selected_area(status);
    }
    let r = px.area(842., 320., 154., 30.);
    if wd.hot(r) {
        *tooltip = Some(ta.s("layer_areas_AreaCenterOnAreaButton_ToolTip").to_owned());
    }
    if wd.button(ui, list, r, ta.s("layer_areas_AreaCenterOnAreaButton_Client_View_text"), false, sel.is_some())
        && let Some(a) = &sel
    {
        c.center_on_world(a.position[0], a.position[1]);
    }

    // Name and size of the selected area.
    let focus = |target: TextTarget, c: &Canvas| c.text_edit.as_ref().filter(|e| e.target == target).cloned();
    if let Some(a) = sel {
        let pi = a.placement_index;
        let f = focus(TextTarget::AreaName(pi), c);
        if wd.edit_box(ui, list, px.area(684., 356., 312., 28.), &a.label, "Area name", f.as_ref(), false, true) {
            c.text_edit = Some(TextEdit::new(TextTarget::AreaName(pi), a.label.clone()));
        }
        match a.shape {
            AreaShape::Circle { radius } => {
                text(ui, list, px.area(690., 388., 80., 28.), ta.s("layer_areas_Child_text"), "small", CREAM, false);
                let f = focus(TextTarget::AreaSize(pi), c);
                if wd.edit_box(ui, list, px.area(774., 388., 222., 28.), &fmt_num(radius), "", f.as_ref(), false, true) {
                    c.text_edit = Some(TextEdit::new(TextTarget::AreaSize(pi), fmt_num(radius)));
                }
            }
            AreaShape::Box { width, height } => {
                text(ui, list, px.area(690., 388., 60., 28.), ta.s("layer_areas_Child_text_2"), "small", CREAM, false);
                let f = focus(TextTarget::AreaWidth(pi), c);
                if wd.edit_box(ui, list, px.area(752., 388., 84., 28.), &fmt_num(width), "", f.as_ref(), false, true) {
                    c.text_edit = Some(TextEdit::new(TextTarget::AreaWidth(pi), fmt_num(width)));
                }
                text(ui, list, px.area(846., 388., 60., 28.), ta.s("layer_areas_Child_text_3"), "small", CREAM, false);
                let f = focus(TextTarget::AreaHeight(pi), c);
                if wd.edit_box(ui, list, px.area(910., 388., 86., 28.), &fmt_num(height), "", f.as_ref(), false, true) {
                    c.text_edit = Some(TextEdit::new(TextTarget::AreaHeight(pi), fmt_num(height)));
                }
            }
            AreaShape::Raw(_) => {}
        }
        let deg = a.yaw.to_degrees().rem_euclid(360.);
        let rot = |c: &mut Canvas, step: f32, status: &mut String| {
            let r = c.doc.rotate_area(pi, a.yaw + step.to_radians());
            c.apply(r, "", status);
        };
        if wd.button(ui, list, px.area(684., 422., 84., 30.), "Rot -15", false, true) {
            rot(c, 15., status);
        }
        label(ui, list, px.area(772., 422., 136., 30.), &format!("Yaw {deg:.0} deg  ({:.0}, {:.0})", a.position[0], a.position[1]), "small", CREAM);
        if wd.button(ui, list, px.area(912., 422., 84., 30.), "Rot +15", false, true) {
            rot(c, -15., status);
        }
        let refs = c.doc.triggers().triggers_referencing_area(a.serialized_id);
        if !refs.is_empty() {
            let names: Vec<&str> = refs.iter().map(|r| r.2.as_str()).collect();
            let shown = ui.ellipsis_text("small", &format!("Used by: {}", names.join(", ")), 306. * s).1;
            label(ui, list, px.area(684., 456., 312., 24.), &shown, "small", MINT);
        }
    } else {
        label(ui, list, px.area(684., 370., 312., 30.), "Click an area on the map or list.", "small", CREAM);
    }
}
