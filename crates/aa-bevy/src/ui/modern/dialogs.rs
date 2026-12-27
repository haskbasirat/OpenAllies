//! Unified Modern Remaster modals for all native file/map/film/save pickers:
//! - `StagingFileDialog` (Scenario Map & World Rules)
//! - `RandomMapDialog` (Random Map Generator, Map Size, Terrain/Object Sliders, World Rules)
//! - `StagingFileLoadSavedDialog` (Film Browser, Saved Battle Load/Save, Save Film, Saved Campaign Load)
//! - `StagingFileSavedDialog` (Campaign Save)
//! - `Page::ChooseFilm` full-screen backdrop behind the Film Browser

use super::art::RemasterArt;
use super::atlas::{Atlas, Sheet};
use super::kit::{BRIGHT, Kit, PROSE};
use super::lobby::{editbox_is_focused, spawn_architectural_header, spawn_bottom_plinth_rail};
use super::look::{self, FieldArt};
use super::menus::{MenuAction, ModernMenuRoot};
use super::motion::How;
use super::pages::map_diamond;
use super::pages::parts::{self, PageAction, PageUi};
use super::theme::{self, ModernFonts};
use super::{ModernUiBlocksWorld, ModernUiState, modern_replaces_legacy};
use crate::ui::front::{Front, Page};
use crate::visual_settings::VisualSettings;
use aa_ui::controls::Control;
use aa_ui::state::widget_flag as wf;
use aa_ui::ve::VeKind;
use aa_ui::widget::Widget;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::window::PrimaryWindow;

#[derive(Resource, Default)]
pub struct ModernDialogsRefs {
    modal_root: Option<Entity>,
    /// Which one it is.
    title: String,
    last_sig: Option<u64>,
    last_click: Option<(String, String, f64)>,
    /// The slider that is held: its place, and where on the screen its left end
    /// and its width are.
    held: Option<(String, f32, f32)>,
}

#[derive(Component)]
pub struct ModernDialogModalRoot;

#[derive(Component, Clone, Debug)]
pub enum DialogAction {
    SelectRow {
        widget_path: String,
        index: usize,
        param: String,
        select_cmd: String,
        double_cmd: String,
    },
    FocusEditbox(String),
    ToggleRule {
        widget_path: String,
        command: Option<String>,
    },
    /// A row of a list that drops down.
    PickDropdown {
        widget_path: String,
        index: usize,
        command: Option<String>,
    },
    /// Takes hold of a slider.
    Slide {
        widget_path: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveDialogKind {
    ScenarioMap,
    RandomMap,
    LoadSavedFile,
    SavedCampaign,
}

impl ActiveDialogKind {
    pub fn root_name(self) -> &'static str {
        match self {
            Self::ScenarioMap => "StagingFileDialog",
            Self::RandomMap => "RandomMapDialog",
            Self::LoadSavedFile => "StagingFileLoadSavedDialog",
            Self::SavedCampaign => "StagingFileSavedDialog",
        }
    }

    pub fn root_path(self) -> &'static str {
        match self {
            Self::ScenarioMap => "Root/StagingFileDialog",
            Self::RandomMap => "Root/RandomMapDialog",
            Self::LoadSavedFile => "Root/StagingFileLoadSavedDialog",
            Self::SavedCampaign => "Root/StagingFileSavedDialog",
        }
    }
}

pub fn detect_active_dialog(front: &Front) -> Option<ActiveDialogKind> {
    for kind in [
        ActiveDialogKind::ScenarioMap,
        ActiveDialogKind::RandomMap,
        ActiveDialogKind::LoadSavedFile,
        ActiveDialogKind::SavedCampaign,
    ] {
        if front
            .ui
            .widget(kind.root_path())
            .is_some_and(|w| w.flags & wf::SHOWN != 0)
        {
            return Some(kind);
        }
    }
    None
}

/// Toggle a rule/checkbox widget via `Ui::with_widget`, stripping any leading
/// `"Root/"` prefix (since `with_widget` expects paths below `Root`).
pub(super) fn toggle_rule_widget(ui: &mut aa_ui::ui::Ui, widget_path: &str) -> bool {
    let rel = widget_path.strip_prefix("Root/").unwrap_or(widget_path);
    ui.with_widget(rel, |w| {
        if w.flags & wf::SELECTED != 0 {
            w.flags &= !wf::SELECTED;
        } else {
            w.flags |= wf::SELECTED;
        }
    })
}

fn widget_label_text(w: &Widget) -> Option<String> {
    for ve in w.sub_ve.iter().chain(w.view.iter()) {
        if let VeKind::Label(l) = &ve.kind
            && !l.text.trim().is_empty()
        {
            return Some(l.text.clone());
        }
    }
    for c in &w.children {
        if let Some(t) = widget_label_text(c) {
            return Some(t);
        }
    }
    None
}

fn read_label_at(front: &Front, path: &str) -> String {
    front
        .ui
        .widget(path)
        .and_then(widget_label_text)
        .unwrap_or_default()
}

fn parse_preview_lines(raw: &str) -> Vec<(Option<Color>, String)> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let mut color: Option<Color> = None;
        if let Some(rest) = line.strip_prefix("<color=")
            && let Some((rgb, _)) = rest.split_once('>')
        {
            let nums: Vec<f32> = rgb
                .split(',')
                .filter_map(|p| p.trim().parse::<f32>().ok())
                .collect();
            if nums.len() >= 3 {
                color = Some(Color::srgb(
                    nums[0].clamp(0.0, 1.0),
                    nums[1].clamp(0.0, 1.0),
                    nums[2].clamp(0.0, 1.0),
                ));
            }
        }
        // Replace `<SetX=...>` alignment tags with clean spaces
        let mut cleaned = line.to_string();
        while let Some(s) = cleaned.find("<SetX=") {
            if let Some(e) = cleaned[s..].find('>') {
                cleaned.replace_range(s..=s + e, ":  ");
            } else {
                break;
            }
        }
        let text = theme::strip_legacy_markup(&cleaned).trim().to_string();
        // Strip leading glyph placeholder char when a color swatch is rendered beside the line.
        let text = if color.is_some() {
            let mut chars = text.chars();
            let first = chars.next();
            if first.is_some_and(|c| !c.is_alphanumeric() && c != '(') {
                chars.as_str().trim_start().to_string()
            } else {
                text
            }
        } else {
            text
        };
        out.push((color, text));
    }
    out
}

#[derive(Clone, Debug)]
struct DiscoveredRule {
    label: String,
    kind: DiscoveredRuleKind,
}

#[derive(Clone, Debug)]
enum DiscoveredRuleKind {
    Toggle {
        path: String,
        selected: bool,
        command: Option<String>,
    },
    Dropdown {
        path: String,
        rows: Vec<String>,
        at: usize,
        command: Option<String>,
    },
    Slider {
        path: String,
        value: f32,
        min: f32,
        max: f32,
        enabled: bool,
    },
    Number {
        path: String,
        words: String,
        focused: bool,
    },
}

fn collect_widget_controls(
    w: &Widget,
    abs_path: &str,
    pending_label: &mut Option<String>,
    out: &mut Vec<DiscoveredRule>,
) {
    if w.flags & wf::SHOWN == 0 {
        return;
    }
    if let Some(ctrl) = w.control.as_deref() {
        match ctrl {
            Control::DropDown(d) => {
                let list = w.children.iter().find(|c| c.name == "Listbox").and_then(|l| l.listbox());
                out.push(DiscoveredRule {
                    label: pending_label.take().unwrap_or_else(|| w.name.clone()),
                    kind: DiscoveredRuleKind::Dropdown {
                        path: abs_path.to_string(),
                        rows: list.map(|l| l.items.iter().map(|e| theme::strip_legacy_markup(&e.text)).collect()).unwrap_or_default(),
                        at: list.and_then(|l| l.selection.first().copied()).unwrap_or(0),
                        command: d.command.clone(),
                    },
                });
                return;
            }
            Control::Slider(s) => {
                out.push(DiscoveredRule {
                    label: pending_label.take().unwrap_or_else(|| w.name.clone()),
                    kind: DiscoveredRuleKind::Slider {
                        path: abs_path.to_string(),
                        value: s.value,
                        min: s.min,
                        max: s.max,
                        enabled: w.flags & wf::ENABLED != 0,
                    },
                });
                return;
            }
            Control::Editbox(e) => {
                out.push(DiscoveredRule {
                    label: pending_label.take().unwrap_or_else(|| w.name.clone()),
                    kind: DiscoveredRuleKind::Number {
                        path: abs_path.to_string(),
                        words: e.text.clone(),
                        focused: w.flags & wf::EDIT_FOCUS != 0,
                    },
                });
                return;
            }
            _ => {}
        }
    }
    if matches!(w.class, aa_ui::widget::WidgetClass::ToggleButton) {
        let lbl = pending_label
            .take()
            .or_else(|| widget_label_text(w))
            .unwrap_or_else(|| w.name.clone());
        out.push(DiscoveredRule {
            label: lbl,
            kind: DiscoveredRuleKind::Toggle {
                path: abs_path.to_string(),
                selected: w.flags & wf::SELECTED != 0,
                command: w.command.clone(),
            },
        });
        return;
    }
    if matches!(w.class, aa_ui::widget::WidgetClass::Label) {
        if let Some(t) = widget_label_text(w) {
            *pending_label = Some(t);
        }
        return;
    }
    // Check if this panel itself carries a direct label + control pair
    let mut local_label: Option<String> = None;
    for (child, seg) in w.children.iter().zip(aa_ui::ui::child_segments(w)) {
        let child_path = format!("{abs_path}/{seg}");
        collect_widget_controls(child, &child_path, &mut local_label, out);
    }
}

fn discover_controls_under(front: &Front, vp_item_path: &str) -> Vec<DiscoveredRule> {
    let Some(root) = front.ui.widget(vp_item_path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut pending = None;
    for (child, seg) in root.children.iter().zip(aa_ui::ui::child_segments(root)) {
        let p = format!("{vp_item_path}/{seg}");
        collect_widget_controls(child, &p, &mut pending, &mut out);
    }
    out
}

/// Full-screen architectural backdrop for `Page::ChooseFilm` behind the Film Picker modal.
pub fn spawn_choose_film_screen(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
) -> Entity {
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.044, 0.048, 0.054)),
            BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom_right(vec![
                ColorStop::auto(Color::srgb(0.072, 0.074, 0.080)),
                ColorStop::auto(Color::srgb(0.036, 0.039, 0.044)),
                ColorStop::auto(Color::srgb(0.062, 0.054, 0.044)),
            ]))]),
            GlobalZIndex(40),
            ModernMenuRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|p| {
        spawn_architectural_header(p, fonts, art, "ARCHIVES", "FILMS & REPLAYS", "BATTLE RECORDER");
        p.spawn(Node {
            flex_grow: 1.0,
            width: Val::Percent(100.0),
            ..default()
        });
        spawn_bottom_plinth_rail(p);
    });

    root
}

fn dialog_title(front: &Front, kind: ActiveDialogKind) -> &'static str {
    match kind {
        ActiveDialogKind::ScenarioMap => "Choose a scenario map",
        ActiveDialogKind::RandomMap => "Random map",
        ActiveDialogKind::SavedCampaign if front.is_save_film_open() => "Save the film",
        ActiveDialogKind::SavedCampaign => "Save the campaign",
        ActiveDialogKind::LoadSavedFile => {
            if front.page == Page::ChooseFilm {
                "Films"
            } else if front.is_save_film_open() {
                "Save the film"
            } else if front.is_battle_files_open() {
                let btn = read_label_at(front, "Root/StagingFileLoadSavedDialog/SelectButton/Client");
                if btn.to_ascii_lowercase().contains("save") { "Save the game" } else { "Load a saved game" }
            } else if front.campaign.saves_open() {
                "Saved campaigns"
            } else {
                "Choose a film"
            }
        }
    }
}

/// How wide and high a dialog's contents may be: as designed, or what the
/// window leaves them, in design pixels.
fn compute_modal_size(room_w: f32, room_h: f32, target_w: f32, target_h: f32) -> (f32, f32) {
    // The sheet's own edges, its title and its buttons.
    (target_w.min((room_w - 80.0 - 40.0).max(320.0)), target_h.min((room_h - 200.0 - 40.0).max(200.0)))
}

/// `(2v2)Berlin` is `Berlin` for "2 against 2".
fn sides_and_name(entry: &str) -> (String, String) {
    let entry = theme::strip_legacy_markup(entry);
    let split = entry.trim().strip_prefix('(').and_then(|e| e.split_once(')'));
    match split.filter(|(s, _)| s.contains(['v', 'V']) && s.bytes().all(|b| b.is_ascii_digit() || b == b'v' || b == b'V')) {
        Some((sides, name)) if sides.len() <= 3 => (sides.replace(['v', 'V'], " against "), name.trim().to_string()),
        Some((sides, name)) => (sides.replace(['v', 'V'], " v "), name.trim().to_string()),
        None => (String::new(), entry.trim().to_string()),
    }
}

fn slider_words(name: &str, value: f32, min: f32, max: f32) -> String {
    if name == "Cities needed to win" {
        return if value < 0.5 { "Off".into() } else { format!("{value:.0}%") };
    }
    if (max - min).abs() <= 1.0 { format!("{:.0}%", value * 100.0) } else { format!("{value:.0}") }
}

/// The dialog's button of this name: its words, whether it is shown and can be
/// pressed, and its command.
fn button_of(front: &Front, root: &str, name: &str, usual: &str) -> (String, bool, bool, String) {
    let w = front.ui.widget(&format!("{root}/{name}"));
    let flag = |f: u32| w.is_some_and(|w| w.flags & f != 0);
    let command = w.and_then(|w| w.command.clone()).unwrap_or_else(|| usual.into());
    let words = theme::strip_legacy_markup(&read_label_at(front, &format!("{root}/{name}/Client")));
    (words.trim().to_string(), flag(wf::SHOWN), flag(wf::ENABLED), command)
}

/// What a dialog shows, read from the game's own one behind it.
struct Shown {
    kind: ActiveDialogKind,
    title: &'static str,
    list: String,
    entries: Vec<aa_ui::controls::ListEntry>,
    list_open: bool,
    selected: Option<usize>,
    preview: Vec<(Option<Color>, String)>,
    /// The name being typed: its place, whether it takes keys, and its words.
    edit: Option<(String, bool, String, bool)>,
    rules: Vec<DiscoveredRule>,
    land: Vec<DiscoveredRule>,
    objects: Vec<DiscoveredRule>,
    size: Option<DiscoveredRule>,
    ok: (String, bool, bool, String),
    delete: (String, bool, bool, String),
    cancel: (String, bool, bool, String),
}

impl Shown {
    fn read(front: &Front, kind: ActiveDialogKind) -> Self {
        let rp = kind.root_path();
        let list = format!("{rp}/SelectPanel/SelectListBox");
        let edit = format!("{rp}/DescriptionEditBox");
        let flag = |p: &str, f: u32| front.ui.widget(p).is_some_and(|w| w.flags & f != 0);
        let size = format!("{rp}/MapSizePanel/MapSizeDropdown");
        let sizes = front.ui.listbox_entries(&format!("{size}/Listbox"));
        Self {
            kind,
            title: dialog_title(front, kind),
            entries: front.ui.listbox_entries(&list),
            list_open: flag(&list, wf::ENABLED),
            selected: front.ui.listbox_selected(&list),
            list,
            preview: parse_preview_lines(&read_label_at(front, &format!("{rp}/MapPreviewPanel/MapPreviewViewport/ItemPanel/MapPreviewLabel"))),
            edit: flag(&edit, wf::SHOWN).then(|| {
                let (open, words, focus) = (flag(&edit, wf::ENABLED), front.ui.editbox_text(&edit).unwrap_or_default(), editbox_is_focused(front, &edit));
                (edit, open, words, focus)
            }),
            rules: discover_controls_under(front, &format!("{rp}/WorldRulesPanel/WorldRulesViewport/ItemPanel")),
            land: discover_controls_under(front, &format!("{rp}/TerrainsSlidersPanel/TerrainsSliders/ItemPanel")),
            objects: discover_controls_under(front, &format!("{rp}/ObjectsSlidersPanel/ObjectsSliders/ItemPanel")),
            size: (kind == ActiveDialogKind::RandomMap && !sizes.is_empty()).then(|| {
                let at = front.ui.listbox_selected(&format!("{size}/Listbox")).unwrap_or(0);
                let rows = sizes.iter().map(|e| e.text.replace(" x ", " by ")).collect();
                DiscoveredRule { label: "Map size".into(), kind: DiscoveredRuleKind::Dropdown { path: size, rows, at, command: Some("SelectMapSize".into()) } }
            }),
            ok: button_of(front, rp, "SelectButton", "Commit"),
            delete: button_of(front, rp, "DeleteButton", "Delete"),
            cancel: button_of(front, rp, "CancelButton", "Cancel"),
        }
    }

    fn controls(&self) -> impl Iterator<Item = &DiscoveredRule> {
        self.rules.iter().chain(&self.land).chain(&self.objects).chain(&self.size)
    }

    fn sign(&self, h: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        (self.kind.root_name(), self.title, self.list_open, self.selected, &self.edit).hash(h);
        self.entries.iter().for_each(|e| (&e.text, &e.param).hash(h));
        self.preview.iter().for_each(|(_, l)| l.hash(h));
        (&self.ok, &self.delete, &self.cancel).hash(h);
        for r in self.controls() {
            r.label.hash(h);
            match &r.kind {
                DiscoveredRuleKind::Toggle { selected, .. } => selected.hash(h),
                DiscoveredRuleKind::Dropdown { rows, at, .. } => (rows, at).hash(h),
                DiscoveredRuleKind::Slider { value, enabled, .. } => (value.to_bits(), enabled).hash(h),
                DiscoveredRuleKind::Number { words, focused, .. } => (words, focused).hash(h),
            }
        }
    }

    /// The chosen map's file, for its picture.
    fn map(&self) -> Option<&str> {
        (self.kind == ActiveDialogKind::ScenarioMap).then(|| self.selected.and_then(|i| self.entries.get(i)))?.map(|e| e.param.as_str())
    }

    /// This dialog writes a file, so its list may be empty.
    fn saves(&self) -> bool {
        self.title.starts_with("Save the")
    }

    fn nothing(&self) -> &'static str {
        match self.title {
            "Choose a film" | "Films" => "You have no films yet. The game keeps one of every battle.",
            "Saved campaigns" => "You have no saved campaigns yet.",
            "Load a saved game" => "You have no saved games yet.",
            _ => "Nothing is saved here yet.",
        }
    }

    /// What the button that does it says.
    fn ok_words(&self) -> String {
        match self.kind {
            ActiveDialogKind::ScenarioMap | ActiveDialogKind::RandomMap => "Use this map".into(),
            _ if !self.ok.0.is_empty() && !self.ok.0.eq_ignore_ascii_case("ok") => crate::ui::custom::page::sentence(&self.ok.0),
            _ if self.title.starts_with("Save the") => "Save".into(),
            _ if self.title == "Choose a film" => "Use this film".into(),
            _ => "Load".into(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn sync_modern_dialogs(
    mut commands: Commands,
    mut refs: ResMut<ModernDialogsRefs>,
    front: Res<Front>,
    state: Res<ModernUiState>,
    (settings, fonts, art): (Option<Res<VisualSettings>>, Option<Res<ModernFonts>>, Option<Res<FieldArt>>),
    mut atlas: ResMut<Atlas>,
    page_ui: Res<PageUi>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let (Some(settings), Some(fonts), Some(art)) = (settings, fonts, art) else { return };
    let active = modern_replaces_legacy(&settings, &front, &state) && !state.settings_open;
    // The page of the films shows its list itself.
    let own = front.page == Page::ChooseFilm && super::pages::films::READY;
    let kind = if active && !own { detect_active_dialog(&front) } else { None };

    let Some(kind) = kind else {
        if let Some(old) = refs.modal_root.take() {
            super::motion::leave(&mut commands, old, 0.12);
            refs.last_sig = None;
            refs.held = None;
        }
        return;
    };

    let scale = ui_scale.0.max(0.25);
    let window = windows.single().map(|w| Vec2::new(w.width().max(1.0), w.height().max(1.0)) / scale).unwrap_or(Vec2::new(1920.0, 1080.0));
    let shown = Shown::read(&front, kind);
    let sheet = shown.map().and_then(|path| atlas.bypass_change_detection().sheet(&front, path));
    let sig = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        ((window.x / 8.0).round() as i32, (window.y / 8.0).round() as i32, sheet.is_some()).hash(&mut h);
        page_ui.open.as_ref().map(|(id, at)| (id, at.min.x as i32, at.min.y as i32)).hash(&mut h);
        shown.sign(&mut h);
        h.finish()
    };
    if refs.modal_root.is_some() && refs.last_sig == Some(sig) {
        return;
    }
    let old = refs.modal_root.take();
    let k = Kit::new(window, scale, &fonts, &art);
    let new = spawn_dialog(&mut commands, &k, &front, &page_ui, &shown, sheet.as_ref());
    match old {
        Some(old) if refs.title == shown.title => super::motion::redraw(&mut commands, old, new),
        old => {
            if let Some(old) = old {
                super::motion::leave(&mut commands, old, 0.12);
            }
            super::motion::open(&mut commands, new, 0.0, 14.0);
        }
    }
    refs.modal_root = Some(new);
    refs.title = shown.title.to_string();
    refs.last_sig = Some(sig);
}

fn spawn_dialog(commands: &mut Commands, k: &Kit, front: &Front, ui: &PageUi, d: &Shown, map: Option<&Sheet>) -> Entity {
    let room = k.window / k.s.0;
    let maps = matches!(d.kind, ActiveDialogKind::ScenarioMap | ActiveDialogKind::RandomMap);
    let nothing = d.entries.is_empty() && !d.saves();
    let (wide, high) = if maps {
        (1160.0, 580.0)
    } else if nothing {
        (640.0, 90.0)
    } else {
        (840.0, 470.0)
    };
    let (wide, high) = compute_modal_size(room.x, room.y, wide, high);
    let list_wide = match d.kind {
        ActiveDialogKind::ScenarioMap => 320.0,
        ActiveDialogKind::RandomMap => 280.0,
        _ => 400.0,
    };
    const APART: f32 = 40.0;
    let rules_wide = if maps { 410.0 } else { 0.0 };
    let middle = wide - list_wide - rules_wide - APART * if maps { 2.0 } else { 1.0 };

    let root = k.dialog(
        commands,
        115,
        ModernDialogModalRoot,
        d.title,
        wide + 80.0,
        |b| {
            b.spawn(Node { width: k.px(wide), height: k.px(high), column_gap: k.px(APART), flex_shrink: 0.0, ..default() }).with_children(|b| {
                if nothing {
                    k.prose(b, d.nothing(), 20.0, PROSE, wide);
                    return;
                }
                rows(k, b, ui, d, list_wide, high);
                match d.kind {
                    ActiveDialogKind::RandomMap => making(k, b, ui, d, middle, high),
                    _ => preview(k, b, ui, d, map, middle, high),
                }
                if maps {
                    b.spawn(Node { width: k.px(rules_wide), height: k.px(high), ..k.column(8.0) }).with_children(|c| {
                        k.say(c, "Rules", k.disp(25.0), BRIGHT);
                        parts::scroll(k, c, ui, "dialog-rules", Node { width: Val::Percent(100.0), flex_grow: 1.0, min_height: Val::Px(0.0), ..default() }, |s| {
                            for r in &d.rules {
                                control(k, s, r, front.custom.rule_label(&front.ui, &theme::strip_legacy_markup(&r.label)), rules_wide - 24.0);
                            }
                        });
                    });
                }
            });
            if let Some((path, open, words, focused)) = &d.edit
                && !nothing
            {
                b.spawn(Node { height: k.px(18.0), ..default() });
                b.spawn(Node { width: k.px(wide), ..k.row(20.0) }).with_children(|r| {
                    k.say(r, "Name", k.text(20.0), look::DIM);
                    if *open {
                        k.field(r, words, "Type a name", *focused, Val::Percent(100.0), DialogAction::FocusEditbox(path.clone()));
                    } else {
                        k.say(r, words.clone(), k.bold(20.0), look::LINEN);
                    }
                });
            }
        },
        |b| {
            let run = |c: &str| MenuAction::FrontCommand(c.to_string());
            if d.delete.1 && !nothing {
                let e = k.words(b, "Delete", 26.0, d.delete.2, run(&d.delete.3));
                let back = Val::Px(-k.s.f(18.0));
                b.commands().entity(e).entry::<Node>().and_modify(move |mut n| n.margin.left = back);
            }
            k.spring(b);
            k.words(b, "Cancel", 26.0, d.cancel.2, run(&d.cancel.3));
            let words = d.ok_words();
            let wide = (words.chars().count() as f32 * 14.5 + 70.0).max(170.0);
            k.strap_sized(b, &words, wide, 56.0, 26.0, d.ok.2 && !nothing, run(&d.ok.3));
        },
    );
    // A list that is open lies over everything.
    let open = ui.open.as_ref().and_then(|(id, _)| Some((id, id.strip_prefix(LIST)?)));
    if let Some((id, path)) = open
        && let Some(DiscoveredRuleKind::Dropdown { rows, at, command, .. }) = d.controls().map(|r| &r.kind).find(|c| matches!(c, DiscoveredRuleKind::Dropdown { path: p, .. } if p == path))
    {
        let row = |(i, words): (usize, &String)| (words.clone(), i == *at, DialogAction::PickDropdown { widget_path: path.to_string(), index: i, command: command.clone() });
        let rows = rows.iter().enumerate().map(row).collect();
        commands.entity(root).with_children(|p| parts::drop_list(k, p, ui, id, 260.0, rows));
    }
    root
}

/// The ids of a dialog's lists begin so; the rest is their place in the game's
/// own dialog.
const LIST: &str = "dialog:";

/// The maps, films or saved games to choose from.
fn rows(k: &Kit, p: &mut ChildSpawnerCommands, ui: &PageUi, d: &Shown, wide: f32, high: f32) {
    let node = Node { width: k.px(wide), height: k.px(high), flex_shrink: 0.0, ..default() };
    if d.entries.is_empty() {
        p.spawn(node).with_children(|c| {
            k.prose(c, d.nothing(), 20.0, look::DIM, wide);
        });
        return;
    }
    parts::scroll(k, p, ui, &format!("dialog-list-{}", d.title), node, |l| {
        for (i, e) in d.entries.iter().enumerate() {
            let on = d.selected == Some(i);
            let (sides, name) = sides_and_name(&e.text);
            let words = |r: &mut ChildSpawnerCommands| {
                // Long names end at the row's edge.
                r.spawn((Node { flex_grow: 1.0, flex_shrink: 1.0, min_width: Val::Px(0.0), overflow: Overflow::clip(), ..default() }, FocusPolicy::Pass)).with_children(|c| {
                    if d.list_open {
                        k.line_words(c, name, on);
                    } else {
                        k.say(c, name, k.text(20.5), look::OFF);
                    }
                });
                if !sides.is_empty() {
                    k.say(r, sides, k.text(17.0), look::DIM);
                }
                gap(k, r);
            };
            if d.list_open {
                let action = DialogAction::SelectRow {
                    widget_path: d.list.clone(),
                    index: i,
                    param: e.param.clone(),
                    select_cmd: format!("Select \"{}\"", e.param),
                    double_cmd: if matches!(d.kind, ActiveDialogKind::ScenarioMap | ActiveDialogKind::RandomMap) { format!("SelectFromDouble \"{}\"", e.param) } else { d.ok.3.clone() },
                };
                k.line(l, 44.0, on, action, words);
            } else {
                l.spawn(Node { width: Val::Percent(100.0), height: k.px(44.0), flex_shrink: 0.0, padding: UiRect::horizontal(k.px(18.0)), ..k.row(16.0) }).with_children(words);
            }
        }
    });
}

/// Room for the bar of a list that scrolls.
fn gap(k: &Kit, p: &mut ChildSpawnerCommands) {
    p.spawn(Node { width: k.px(4.0), flex_shrink: 0.0, ..default() });
}

/// `448x448` is "448 by 448".
fn by(line: &str) -> String {
    let words = line.split(' ').map(|w| match w.split_once('x') {
        Some((a, b)) if !a.is_empty() && a.bytes().all(|c| c.is_ascii_digit()) && b.starts_with(|c: char| c.is_ascii_digit()) => format!("{a} by {b}"),
        _ => w.to_string(),
    });
    let line = words.collect::<Vec<_>>().join(" ");
    match line.split_once(':') {
        Some((name, value)) if name.len() < 30 => format!("{}:{value}", crate::ui::custom::page::sentence(name)),
        _ => line,
    }
}

/// What the game tells of the chosen one: its name, size and sides.
fn told(k: &Kit, p: &mut ChildSpawnerCommands, lines: &[(Option<Color>, String)], named: bool, wide: f32) {
    let mut first = named;
    // Sides without a name of their own say nothing.
    let plain = |l: &str| ["Side ", "Player "].iter().any(|p| l.strip_prefix(p).is_some_and(|n| n.trim().parse::<u32>().is_ok()));
    let unnamed = lines.iter().filter(|(c, _)| c.is_some()).all(|(_, l)| plain(l));
    for (swatch, line) in lines {
        if (swatch.is_some() && unnamed) || line.starts_with("File:") {
            continue;
        }
        let line = &by(line);
        if line.is_empty() {
            if !first {
                p.spawn(Node { height: k.px(12.0), flex_shrink: 0.0, ..default() });
            }
            continue;
        }
        if let Some(c) = swatch {
            p.spawn(Node { height: k.px(32.0), flex_shrink: 0.0, ..k.row(14.0) }).with_children(|r| {
                r.spawn((Node { width: k.px(36.0), height: k.px(16.0), flex_shrink: 0.0, ..default() }, BackgroundColor(*c), Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::shade(0.5) }));
                k.say(r, line.clone(), k.text(20.0), look::LINEN);
            });
        } else if first {
            let (_, name) = sides_and_name(line);
            p.spawn((Text::new(name), k.disp(30.0), TextColor(BRIGHT), Node { max_width: k.px(wide), margin: UiRect::bottom(k.px(8.0)), flex_shrink: 0.0, ..default() }));
        } else {
            p.spawn((Text::new(line.trim_end_matches(',')), k.text(19.0), TextColor(PROSE), Node { max_width: k.px(wide), margin: UiRect::bottom(k.px(5.0)), flex_shrink: 0.0, ..default() }));
        }
        first = false;
    }
}

fn preview(k: &Kit, p: &mut ChildSpawnerCommands, ui: &PageUi, d: &Shown, map: Option<&Sheet>, wide: f32, high: f32) {
    p.spawn(Node { width: k.px(wide), height: k.px(high), flex_shrink: 0.0, ..k.column(0.0) }).with_children(|c| {
        if d.kind == ActiveDialogKind::ScenarioMap {
            let size = (high * 0.52).min(wide);
            let marks: Vec<(Vec2, Color, String)> = map.map(|m| m.starts.iter().map(|(_, at)| (*at, Color::srgb_u8(0x8E, 0x33, 0x28), String::new())).collect()).unwrap_or_default();
            let picture = map.and_then(|m| m.picture.as_ref()).map(|p| p.id());
            let part = k.part("preview map", (d.selected, picture), (0, 0), How::Over).ready(map.is_some());
            c.spawn((Node { width: k.px(wide), justify_content: JustifyContent::Center, margin: UiRect::bottom(k.px(12.0)), flex_shrink: 0.0, ..default() }, part))
                .with_children(|m| map_diamond(k, m, Node::default(), map.and_then(|m| m.picture.clone()), size, &marks));
        }
        let row = d.selected.map_or(0, |i| i + 1);
        let key = format!("dialog-told-{}-{}", d.title, d.selected.unwrap_or(0));
        let told_part = k.part("preview", row, (0, row), How::Slide);
        let e = parts::scroll(k, c, ui, &key, Node { width: Val::Percent(100.0), flex_grow: 1.0, min_height: Val::Px(0.0), ..default() }, |s| {
            told(k, s, &d.preview, d.selected.is_some(), wide - 24.0);
            if let Some(text) = map.map(|m| m.text.trim()).filter(|t| !t.is_empty()) {
                s.spawn(Node { height: k.px(8.0), flex_shrink: 0.0, ..default() });
                k.prose(s, super::pages::loading::tidy(text), 19.0, look::DIM, wide - 24.0);
            }
        });
        c.commands().entity(e).insert(told_part);
    });
}

/// How a random map is made.
fn making(k: &Kit, p: &mut ChildSpawnerCommands, ui: &PageUi, d: &Shown, wide: f32, high: f32) {
    p.spawn(Node { width: k.px(wide), height: k.px(high), flex_shrink: 0.0, ..k.column(0.0) }).with_children(|c| {
        let row = d.selected.map_or(0, |i| i + 1);
        let key = format!("dialog-made-{}", d.selected.unwrap_or(0));
        let made_part = k.part("preview", row, (0, row), How::Slide);
        let e = parts::scroll(k, c, ui, &key, Node { width: Val::Percent(100.0), flex_grow: 1.0, min_height: Val::Px(0.0), ..default() }, |s| {
            told(k, s, &d.preview, true, wide - 24.0);
            s.spawn(Node { height: k.px(8.0), flex_shrink: 0.0, ..default() });
            if let Some(size) = &d.size {
                control(k, s, size, size.label.clone(), wide - 24.0);
            }
            for (head, sliders) in [("Land", &d.land), ("Objects", &d.objects)] {
                if !sliders.is_empty() {
                    let e = k.say(s, head, k.disp(23.0), BRIGHT);
                    let above = k.px(14.0);
                    s.commands().entity(e).entry::<Node>().and_modify(move |mut n| n.margin.top = above);
                    for r in sliders {
                        control(k, s, r, crate::ui::custom::page::sentence(&theme::strip_legacy_markup(&r.label)), wide - 24.0);
                    }
                }
            }
        });
        c.commands().entity(e).insert(made_part);
    });
}

/// One setting of a dialog: its name, and what changes it.
fn control(k: &Kit, p: &mut ChildSpawnerCommands, r: &DiscoveredRule, name: String, wide: f32) {
    p.spawn(Node { width: k.px(wide), flex_shrink: 0.0, ..default() }).with_children(|p| {
        k.rule(p, &name, 44.0, |v| match &r.kind {
            DiscoveredRuleKind::Toggle { path, selected, command } => {
                k.switch(v, *selected, DialogAction::ToggleRule { widget_path: path.clone(), command: command.clone() });
            }
            DiscoveredRuleKind::Dropdown { path, rows, at, .. } => {
                let words = rows.get(*at).cloned().unwrap_or_default();
                k.choice(v, words, k.bold(20.0), 14.0, PageAction::Open(format!("{LIST}{path}")));
            }
            DiscoveredRuleKind::Slider { path, value, min, max, enabled } => {
                v.spawn(k.row(14.0)).with_children(|v| {
                    if *enabled {
                        let frac = (value - min) / (max - min).max(f32::EPSILON);
                        k.slider(v, frac, 120.0, DialogAction::Slide { widget_path: path.clone() });
                    }
                    v.spawn(Node { width: k.px(50.0), justify_content: JustifyContent::FlexEnd, ..default() }).with_children(|w| {
                        k.say(w, slider_words(&name, *value, *min, *max), k.bold(20.0), if *enabled { look::LINEN } else { look::DIM });
                    });
                });
            }
            DiscoveredRuleKind::Number { path, words, focused } => {
                k.field(v, words, "0", *focused, k.px(130.0), DialogAction::FocusEditbox(path.clone()));
            }
        });
    });
}

/// The boxes under `at` that take keys now.
fn typing(w: &Widget, at: &str, out: &mut Vec<String>) {
    if w.flags & wf::EDIT_FOCUS != 0 {
        out.push(at.to_string());
    }
    for (child, seg) in w.children.iter().zip(aa_ui::ui::child_segments(w)) {
        typing(child, &format!("{at}/{seg}"), out);
    }
}

/// The keys go to this box, and to no other one of its dialog.
fn take_keys(ui: &mut aa_ui::ui::Ui, path: &str) {
    let dialog = path.match_indices('/').nth(1).map_or(path, |(i, _)| &path[..i]).to_string();
    let mut others = Vec::new();
    if let Some(w) = ui.widget(&dialog) {
        typing(w, &dialog, &mut others);
    }
    for other in others.iter().filter(|o| *o != path) {
        if let Some(w) = ui.widget_mut(other) {
            w.flags &= !wf::EDIT_FOCUS;
        }
    }
    ui.focus_editbox(path);
}

#[allow(clippy::type_complexity)]
pub fn handle_modern_dialog_interactions(
    mut front: ResMut<Front>,
    mut refs: ResMut<ModernDialogsRefs>,
    time: Res<Time>,
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    q: Query<(&Interaction, &DialogAction, &ComputedNode, &UiGlobalTransform), Changed<Interaction>>,
) {
    let now = time.elapsed_secs_f64();
    for (interaction, action, node, at) in &q {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match action {
            DialogAction::SelectRow { widget_path, index, param, select_cmd, double_cmd } => {
                super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                let is_double = refs.last_click.as_ref().is_some_and(|(wp, prm, t)| wp == widget_path && prm == param && now - *t < 0.45);
                front.ui.listbox_select(widget_path, *index, false);
                if is_double {
                    refs.last_click = None;
                    front.queued_commands.push(double_cmd.clone());
                } else {
                    refs.last_click = Some((widget_path.clone(), param.clone(), now));
                    front.queued_commands.push(select_cmd.clone());
                }
            }
            DialogAction::FocusEditbox(path) => {
                super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                take_keys(&mut front.ui, path);
            }
            DialogAction::ToggleRule { widget_path, command } => {
                super::play_ui_sound(&mut front, super::UI_SFX_TOGGLE);
                toggle_rule_widget(&mut front.ui, widget_path);
                run(&mut front, widget_path, command);
            }
            DialogAction::PickDropdown { widget_path, index, command } => {
                super::play_ui_sound(&mut front, super::UI_SFX_DROPDOWN);
                front.ui.dropdown_select(widget_path, *index);
                front.ui.layout();
                run(&mut front, widget_path, command);
            }
            DialogAction::Slide { widget_path } => {
                super::play_ui_sound(&mut front, super::UI_SFX_SLIDER);
                refs.held = Some((widget_path.clone(), at.translation.x - node.size().x * 0.5, node.size().x.max(1.0)));
            }
        }
    }
    // A slider follows the pointer until the button is let go, though the
    // dialog is drawn anew with every step.
    if !mouse.pressed(MouseButton::Left) {
        refs.held = None;
    }
    if let Some((path, left, wide)) = &refs.held
        && let Some(x) = windows.single().ok().and_then(|w| w.physical_cursor_position()).map(|c| c.x)
        && let Some((min, max)) = front.ui.widget(path).and_then(|w| w.slider()).map(|s| (s.min, s.max))
    {
        let to = min + ((x - left) / wide).clamp(0.0, 1.0) * (max - min);
        let step = front.ui.widget(path).and_then(|w| w.slider()).map_or(0.0, |s| s.step);
        let to = if step > 0.0 { (min + ((to - min) / step).round() * step).min(max) } else { to };
        if front.ui.widget(path).and_then(|w| w.slider()).is_some_and(|s| (s.value - to).abs() > 1e-4) {
            front.ui.slider_set_value(path, to, true);
        }
    }
}

fn run(front: &mut Front, widget: &str, command: &Option<String>) {
    if let Some(cmd) = command
        && !cmd.is_empty()
    {
        front.queued_widget_commands.push((widget.to_string(), cmd.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_modal_size_clamps_gracefully_for_small_and_large_viewports() {
        assert_eq!(compute_modal_size(1920.0, 1080.0, 1160.0, 580.0), (1160.0, 580.0));
        let (w, h) = compute_modal_size(1024.0, 720.0, 1160.0, 580.0);
        assert!(w + 80.0 <= 1024.0 && h + 200.0 <= 720.0);
    }

    #[test]
    fn parse_preview_lines_extracts_color_swatch_and_cleans_setx() {
        let raw = "Southern Europe\nFile<SetX=120>se.rmp\n<color=0,0,1>#<rc> Side 1";
        let parsed = parse_preview_lines(raw);
        assert_eq!(parsed.len(), 3);
        assert!(parsed[0].0.is_none());
        assert_eq!(parsed[0].1, "Southern Europe");
        assert!(parsed[1].1.contains("File:") && parsed[1].1.contains("se.rmp"));
        assert!(parsed[2].0.is_some());
        assert_eq!(parsed[2].1, "Side 1");
    }

    #[test]
    fn maps_say_their_sides_in_words() {
        assert_eq!(sides_and_name("(2v2)Berlin"), ("2 against 2".into(), "Berlin".into()));
        assert_eq!(sides_and_name("(2v2v2) Kursk"), ("2 v 2 v 2".into(), "Kursk".into()));
        assert_eq!(sides_and_name("Battle (old)"), (String::new(), "Battle (old)".into()));
    }

    #[test]
    fn toggle_rule_widget_handles_root_prefixed_and_relative_paths() {
        let dir = std::env::temp_dir().join("openallies_dialog_toggle_rule_test");
        let _ = std::fs::create_dir_all(&dir);
        let tex = crate::ui::tex::UiTextures::new(&dir, aa_ui::fs::DataRoot::expanded(&dir));
        let mut front = Front::new(&dir, tex.prefetch.clone(), None);

        let mut dlg = Widget::new(aa_ui::widget::WidgetClass::TopLevel, "RandomMapDialog", true);
        dlg.add_child(Widget::toggle_button("FogToggle", false, "ToggleFog"));
        aa_ui::screens::show(&mut front.ui, dlg);

        let is_on = |ui: &aa_ui::ui::Ui| {
            ui.widget("Root/RandomMapDialog/FogToggle")
                .is_some_and(|w| w.flags & wf::SELECTED != 0)
        };
        assert!(!is_on(&front.ui));
        assert!(toggle_rule_widget(&mut front.ui, "Root/RandomMapDialog/FogToggle"));
        assert!(is_on(&front.ui));
        assert!(toggle_rule_widget(&mut front.ui, "RandomMapDialog/FogToggle"));
        assert!(!is_on(&front.ui));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_number_is_one_setting_and_takes_the_keys_alone() {
        let dir = std::env::temp_dir().join("openallies_dialog_number_test");
        let _ = std::fs::create_dir_all(&dir);
        let tex = crate::ui::tex::UiTextures::new(&dir, aa_ui::fs::DataRoot::expanded(&dir));
        let mut front = Front::new(&dir, tex.prefetch.clone(), None);
        let mut dlg = Widget::new(aa_ui::widget::WidgetClass::TopLevel, "StagingFileDialog", true);
        dlg.add_child(Widget::composite(aa_ui::widget::WidgetClass::Editbox, "One", false));
        dlg.add_child(Widget::composite(aa_ui::widget::WidgetClass::Editbox, "Two", false));
        aa_ui::screens::show(&mut front.ui, dlg);
        let found = discover_controls_under(&front, "Root/StagingFileDialog");
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|r| matches!(r.kind, DiscoveredRuleKind::Number { .. })));
        for path in ["Root/StagingFileDialog/One", "Root/StagingFileDialog/Two"] {
            take_keys(&mut front.ui, path);
        }
        assert!(!editbox_is_focused(&front, "Root/StagingFileDialog/One"));
        assert!(editbox_is_focused(&front, "Root/StagingFileDialog/Two"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
