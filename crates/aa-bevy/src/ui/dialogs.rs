//! The staging launch-type dialogs (SelectLaunchType 0x65C1C0 ->
//! 0x68DB60): the Scenario Map file dialog (StagingFileDialog, ctor
//! 0x68B0D0, Init 0x68D280, Activate 0x68B6B0, list 0x68E340, preview
//! 0x68A820 / 0x6612E0, Commit 0x68EF50) and the Random Map dialog
//! (RandomMapDialog, ctor 0x6846C0, Init 0x684880, Activate 0x685240,
//! types 0x6880B0, apply 0x686B10, description 0x683920, Commit 0x6875A0),
//! the Film mode of the file dialog ([`FilmDialog`], mode 5 in
//! StagingFileLoadSavedDialog, setup 0x68BB70, delete 0x68C5B0), with the shared world-rules panel (KKC_WorldRulesPanel 0x6A2D80,
//! ConfigureUI 0x6A3070, rule widgets 0x6A2580 / 0x6A2730 / 0x6A29F0 /
//! 0x6A2B90 / 0x6A28A0, read back 0x6A0240).
//!
//! Widgets are built in the native AddChild order and laid out from the
//! original TGI nodes; the data comes from [`super::gamedata`].
use super::gamedata::{GameData, MapInfo, Rmc, WorldRule};
use aa_parity::playback::{FailureArgument, FilmData, FilmDir, FilmFailure, FilmRow, check_film_choice, list_films_named};
use aa_ui::controls::{Control, ListCallback, SliderCallback};
use aa_ui::ui::Ui;
use aa_ui::widget::{Widget, WidgetClass as C};

pub const FILE_DIALOG: &str = "UI/Shared/staging_file_dialog.tgi:StagingFileDialog";
pub const RMC_DIALOG: &str = "/UI/Shared/random_map_dialog.tgi:RandomMapDialog";

fn w(class: C, name: &str) -> Widget {
    Widget::new(class, name, false)
}

/// Push button whose client is a code-set label (0x5F3410 + 0x5CF4F0).
pub(crate) fn label_button(name: &str, command: &str) -> Widget {
    let mut b = w(C::PushButton, name);
    b.command = Some(command.into());
    b.add_child(w(C::Label, "Client"));
    b
}

fn listbox(name: &str) -> Widget {
    let mut lb = Widget::composite(C::Listbox, name, false);
    if let Some(l) = lb.listbox_mut() {
        l.on_select = ListCallback::Command("Select \"%s\"".into());
        l.on_double = ListCallback::Command("SelectFromDouble \"%s\"".into());
    }
    lb
}

fn dropdown(name: &str, command: Option<&str>) -> Widget {
    let mut d = Widget::composite(C::DropDown, name, false);
    if let Some(Control::DropDown(x)) = d.control.as_deref_mut() {
        x.command = command.map(str::to_string);
    }
    d
}

fn slider(name: &str) -> Widget {
    let mut s = Widget::composite(C::SliderAdvanced, name, false);
    if let Some(x) = s.slider_mut() {
        x.callback = SliderCallback::None;
    }
    s
}

/// Load a code-built item against `parent_node` (a `file:node/...` path)
/// as the native item pools do (staging `0x6919D0`).
pub(crate) fn load_item(ui: &mut Ui, item: &mut Widget, parent_node: &str) {
    if let Ok(n) = ui.store.node(parent_node) {
        let strings = &ui.strings;
        let resolve = |v: &str| strings.resolve(v);
        let root = std::sync::Arc::new(n);
        item.load(&mut ui.store, Some((&root, &root)), Some(10), &resolve);
    }
}

fn set_text(ui: &mut Ui, path: &str, text: &str) {
    ui.set_label(path, text);
}

/// `(int)((UIMapPreviewTabWidth + 15) * sx)` (0x6612E0 tab stop).
fn tab_x(ui: &Ui) -> i32 {
    let tab = ui.avars.float("UIMapPreviewTabWidth").unwrap_or(100.0);
    let sx = ui.screen.width as f32 / ui.reference.width.max(1.0);
    ((tab + 15.0) * sx) as i32
}

fn line(ui: &Ui, label_key: &str, value: &str) -> String {
    format!("{}<SetX={}>{}", ui.strings.resolve(label_key), tab_x(ui), value)
}

fn gem(ui: &Ui) -> char {
    ui.strings.glyphs.get(&ui.avars.get("KingdomGlyphInfo").unwrap_or("ch_gem").to_ascii_lowercase()).copied().unwrap_or('#')
}

/// Format a map-preview kingdom row (`0x50F970`): random-map (RMC) records
/// have an empty prefix slot (`+0x0C`) and emit `<color=...>G <rc>name` with a
/// space; scenario `.RMP` records emit the colored glyph directly before `<rc>`.
fn kingdom_row(ui: &Ui, color: [f32; 3], name: &str, spaced: bool) -> String {
    let g = |v: f32| aa_ui::staging::fmt_g(v as f64);
    let sep = if spaced { " " } else { "" };
    format!("<color={},{},{}>{}{sep}<rc>{}", g(color[0]), g(color[1]), g(color[2]), gem(ui), name)
}

/// A world rule's current value (as its ids / number text).
#[derive(Clone, Debug, PartialEq)]
pub struct RuleValue {
    pub ids: String,
    pub value: String,
}

/// The value line of a rule (0x65E360: bool true/false name, int "%d",
/// fixed "%.0f", enum value name).
fn rule_value_text(ui: &Ui, rule: &WorldRule, value: &str) -> String {
    match rule.kind.as_str() {
        "bool" => {
            let t = value.eq_ignore_ascii_case("true");
            ui.strings.resolve(if t { &rule.true_name } else { &rule.false_name })
        }
        "int" => value.parse::<f32>().map(|v| format!("{}", v as i32)).unwrap_or_else(|_| value.to_string()),
        "fixed" => value.parse::<f32>().map(|v| format!("{v:.0}")).unwrap_or_else(|_| value.to_string()),
        _ => rule.enum_values.iter().find(|(i, _)| i.eq_ignore_ascii_case(value)).map(|(_, n)| ui.strings.resolve(n)).unwrap_or_else(|| value.to_string()),
    }
}

/// A map's stored world rules as rule values (bool byte, int, fixed f32,
/// enum index into the rule's values).
fn map_rules(data: &GameData, m: &MapInfo) -> Vec<RuleValue> {
    m.rules
        .iter()
        .filter_map(|(ids, kind, raw)| {
            let rule = data.rules.iter().find(|r| r.ids.eq_ignore_ascii_case(ids))?;
            let value = match kind {
                0 => (*raw != 0).to_string(),
                1 => (*raw as i32).to_string(),
                2 => format!("{}", f32::from_bits(*raw)),
                _ => rule.enum_values.get(*raw as usize)?.0.clone(),
            };
            Some(RuleValue { ids: rule.ids.clone(), value })
        })
        .collect()
}

/// Rule lines whose value differs from the default (0x511460).
pub fn rule_lines(ui: &Ui, data: &GameData, values: &[RuleValue]) -> Vec<String> {
    let mut out = Vec::new();
    for v in values {
        let Some(rule) = data.rules.iter().find(|r| r.ids.eq_ignore_ascii_case(&v.ids)) else { continue };
        let same = match (v.value.parse::<f32>(), rule.default.parse::<f32>()) {
            (Ok(a), Ok(b)) => a == b,
            _ => v.value.eq_ignore_ascii_case(&rule.default),
        };
        if !same {
            out.push(format!("{}<SetX={}>{}", ui.strings.resolve(&rule.name), tab_x(ui), rule_value_text(ui, rule, &v.value)));
        }
    }
    out
}

/// The world-rules panel (KKC_WorldRulesPanel): one rule widget per
/// editable rule in its WorldRulesViewport.
struct RulesPanel {
    /// Widget path of the panel.
    path: String,
    /// Data node of the panel (`file:Dialog/WorldRulesPanel`).
    node: String,
    shown: Vec<(String, String)>,
    /// Two rules per row (ctor argument, +0xB9: the Scenario Map dialog's
    /// panel, `0x68D280` passes 1): each WorldRuleSlot row holds a rule in
    /// its Left then its Right half (`0x6A1360` / `0x69FE30`).
    columns: bool,
}

impl RulesPanel {
    fn widget() -> Widget {
        let mut p = w(C::Panel, "WorldRulesPanel");
        p.add_child(Widget::composite(C::Viewport, "WorldRulesViewport", false));
        p
    }

    /// ConfigureUI 0x6A3070: rules not never_editable; mode 0 shows the
    /// unlocked ones, mode 1 also always_editable ones.
    fn configure(&mut self, ui: &mut Ui, data: &GameData, values: &[RuleValue], locked: &[String], mode: u8) {
        let vp = format!("{}/WorldRulesViewport", self.path);
        let _ = ui.viewport_clear(&vp);
        self.shown.clear();
        // All controls and both halves of each slot share the same parent
        // data. Fetch it once and assemble rows off-tree before activation.
        let parent = ui.store.node(&self.node).ok().map(std::sync::Arc::new);
        let load = |ui: &mut Ui, item: &mut Widget| {
            if let Some(root) = &parent {
                let strings = &ui.strings;
                item.load(&mut ui.store, Some((root, root)), Some(10), &|v| strings.resolve(v));
            }
        };
        let mut rows = Vec::new();
        for v in values {
            let Some(rule) = data.rules.iter().find(|r| r.ids.eq_ignore_ascii_case(&v.ids)) else { continue };
            if rule.never_editable {
                continue;
            }
            let is_locked = locked.iter().any(|l| l.eq_ignore_ascii_case(&rule.ids));
            let show = match mode {
                0 => !is_locked,
                _ => !is_locked || rule.always_editable,
            };
            if !show {
                continue;
            }
            let (class_name, mut item) = if rule.use_slider {
                let mut it = w(C::Panel, "WorldRuleSlider");
                it.add_child(w(C::Label, "Name"));
                it.add_child(slider("RangeSlider"));
                ("WorldRuleSlider", it)
            } else {
                match rule.kind.as_str() {
                    "bool" => {
                        let mut it = w(C::Panel, "WorldRuleBool");
                        it.add_child(w(C::Label, "Name"));
                        it.add_child(Widget::toggle_button("Checkbox", false, ""));
                        ("WorldRuleBool", it)
                    }
                    "int" | "fixed" => {
                        let n = if rule.kind == "int" { "WorldRuleInt" } else { "WorldRuleFixed" };
                        let mut it = w(C::Panel, n);
                        it.add_child(w(C::Label, "Name"));
                        it.add_child(Widget::composite(C::Editbox, "Editbox", false));
                        (n, it)
                    }
                    _ => {
                        let mut it = w(C::Panel, "WorldRuleEnum");
                        it.add_child(w(C::Label, "Name"));
                        it.add_child(dropdown("Dropdown", None));
                        ("WorldRuleEnum", it)
                    }
                }
            };
            load(ui, &mut item);
            item.tag = 7000 + self.shown.len() as u64;
            if self.columns {
                // a new WorldRuleSlot when there is none or the last is full
                let n = self.shown.len();
                if n % 2 == 0 {
                    let mut slot = w(C::Panel, "WorldRuleSlot");
                    slot.add_child(w(C::Panel, "Left"));
                    slot.add_child(w(C::Panel, "Right"));
                    load(ui, &mut slot);
                    slot.tag = 7500 + (n / 2) as u64;
                    rows.push(slot);
                }
                let half = if n % 2 == 0 { "Left" } else { "Right" };
                if let Some(panel) = rows.last_mut().and_then(|slot| slot.child_mut(half)) {
                    panel.add_child(item);
                }
            } else {
                rows.push(item);
            }
            self.shown.push((rule.ids.clone(), class_name.to_string()));
        }
        ui.viewport_fill_rows(&vp, rows);
        // values and labels
        for (i, (ids, class_name)) in self.shown.iter().enumerate() {
            let Some(rule) = data.rules.iter().find(|r| r.ids == *ids) else { continue };
            let Some(item) = ui.find_tag(7000 + i as u64) else { continue };
            let value = values.iter().find(|v| v.ids.eq_ignore_ascii_case(ids)).map(|v| &v.value).unwrap_or(&rule.default);
            set_text(ui, &format!("{}/Name", rel(&item)), &ui.strings.resolve(&rule.name));
            match class_name.as_str() {
                "WorldRuleSlider" => {
                    let sp = format!("{item}/RangeSlider");
                    ui.slider_set_range(&sp, rule.slider.0, rule.slider.1);
                    if let Some(s) = ui.widget_mut(&sp).and_then(|w| w.slider_mut()) {
                        s.step = rule.slider.2;
                    }
                    ui.slider_set_value(&sp, value.parse().unwrap_or(0.0), true);
                }
                "WorldRuleBool" => {
                    let on = value.eq_ignore_ascii_case("true");
                    ui.with_widget(&format!("{}/Checkbox", rel(&item)), |w| {
                        if on {
                            w.flags |= aa_ui::state::widget_flag::SELECTED;
                        } else {
                            w.flags &= !aa_ui::state::widget_flag::SELECTED;
                        }
                    });
                }
                "WorldRuleInt" | "WorldRuleFixed" => {
                    let ep = format!("{item}/Editbox");
                    let text = match value.parse::<f32>() {
                        Ok(v) if class_name == "WorldRuleInt" => format!("{}", v as i32),
                        // "%f" with the trailing zeros and '.' removed
                        Ok(v) => {
                            let s = format!("{v:.6}");
                            s.trim_end_matches('0').trim_end_matches('.').to_string()
                        }
                        Err(_) => value.clone(),
                    };
                    if let Some(max) = rule.editbox_max {
                        if let Some(e) = ui.widget_mut(&ep).and_then(|w| w.editbox_mut()) {
                            e.integer_max = max as i32;
                        }
                    }
                    ui.editbox_set_text(&ep, &text);
                }
                _ => {
                    let dd = format!("{item}/Dropdown");
                    let lb = format!("{dd}/Listbox");
                    ui.listbox_clear(&lb);
                    for (eid, ename) in &rule.enum_values {
                        let t = ui.strings.resolve(ename);
                        ui.listbox_add(&lb, &t, eid);
                    }
                    if let Some(i) = rule.enum_values.iter().position(|(e, _)| e.eq_ignore_ascii_case(value)) {
                        ui.dropdown_select_laid_out(&dd, i);
                    }
                }
            }
        }
        ui.viewport_refresh(&vp);
        ui.layout();
    }

    /// Read the shown widgets back into `values` (0x6A0240).
    fn read(&self, ui: &Ui, values: &mut [RuleValue]) {
        for (i, (ids, class_name)) in self.shown.iter().enumerate() {
            let Some(item) = ui.find_tag(7000 + i as u64) else { continue };
            let v = match class_name.as_str() {
                "WorldRuleSlider" => ui.slider_value(&format!("{item}/RangeSlider")).map(|v| format!("{v}")),
                "WorldRuleBool" => ui.widget(&format!("{item}/Checkbox")).map(|w| (w.flags & aa_ui::state::widget_flag::SELECTED != 0).to_string()),
                "WorldRuleInt" | "WorldRuleFixed" => ui.editbox_text(&format!("{item}/Editbox")),
                _ => {
                    let lb = format!("{item}/Dropdown/Listbox");
                    ui.listbox_selected(&lb).and_then(|s| ui.listbox_entries(&lb).get(s).map(|e| e.param.clone()))
                }
            };
            if let (Some(v), Some(slot)) = (v, values.iter_mut().find(|x| x.ids.eq_ignore_ascii_case(ids))) {
                slot.value = v;
            }
        }
    }
}

fn rel(path: &str) -> &str {
    path.strip_prefix("Root/").unwrap_or(path)
}

/// Result of a dialog command.
pub enum Outcome {
    /// Still open.
    Open,
    /// Closed without changes (Cancel).
    Cancelled,
    /// Scenario Map chosen.
    Map { map: MapInfo, rules: Vec<RuleValue> },
    /// Random Map settings chosen.
    Random {
        rmc: String,
        size: (f32, f32),
        terrain: Vec<f32>,
        objects: std::collections::BTreeMap<String, f32>,
        rules: Vec<RuleValue>,
        prefs: std::collections::HashMap<String, RmcPrefs>,
    },
    /// A film chosen (mode 5 of the file dialog).
    Film { row: FilmRow },
}

/// The world rule values a setup starts from (rule defaults).
pub fn default_rules(data: &GameData) -> Vec<RuleValue> {
    data.rules.iter().map(|r| RuleValue { ids: r.ids.clone(), value: r.default.clone() }).collect()
}

// ------------------------------------------------------------ Scenario Map

pub struct FileDialog {
    maps: Vec<MapInfo>,
    selected: Option<usize>,
    rules_panel: RulesPanel,
    rules: Vec<RuleValue>,
}

const FD: &str = "Root/StagingFileDialog";

impl FileDialog {
    /// Init 0x68D280 + Activate 0x68B6B0 + FillList / PopulateFromScan.
    pub fn open(ui: &mut Ui, data: &GameData, current_map: Option<&str>, rules: Vec<RuleValue>, mut maps: Vec<MapInfo>) -> Self {
        let mut d = Widget::new(C::TopLevel, FILE_DIALOG, true);
        let mut sp = w(C::Panel, "SelectPanel");
        sp.add_child(listbox("SelectListBox"));
        d.add_child(sp);
        d.add_child(label_button("SelectButton", "Commit"));
        d.add_child(Widget::push_button("CancelButton", false, "Cancel"));
        let mut mp = w(C::Panel, "MapPreviewPanel");
        mp.add_child(Widget::composite(C::Viewport, "MapPreviewViewport", false));
        d.add_child(mp);
        d.add_child(RulesPanel::widget());
        let mut del = Widget::push_button("DeleteButton", false, "Delete");
        let mut edit = Widget::composite(C::Editbox, "DescriptionEditBox", false);
        // Activate: offline LOAD_MAP hides and disables both
        del.set_visible(false);
        del.set_enabled(false);
        edit.set_visible(false);
        edit.set_enabled(false);
        d.add_child(del);
        d.add_child(edit);
        let mut notice = w(C::Panel, "NoticeDialog");
        notice.add_child(w(C::Label, "StatLabel"));
        notice.set_visible(false);
        d.add_child(notice);
        aa_ui::screens::show(ui, d);
        let load = ui.strings.resolve("#staging_file_load_button");
        set_text(ui, "StagingFileDialog/SelectButton/Client", &load);
        // MapPreviewLabel (Activate, viewport AddItem 0x5ED730)
        let mut label = w(C::Label, "MapPreviewLabel");
        load_item(ui, &mut label, &format!("{FILE_DIALOG}/MapPreviewPanel/MapPreviewViewport/ItemPanel"));
        ui.viewport_add(&format!("{FD}/MapPreviewPanel/MapPreviewViewport"), label);
        // the scan (0x68E340): Maps/*.RMP, directories skipped; entry text
        // = the map name
        maps.sort_by_key(|m| m.name.to_lowercase());
        // duplicates get "%s [%s]" (text, file title)
        let names: Vec<String> = maps.iter().map(|m| m.name.clone()).collect();
        let lb = format!("{FD}/SelectPanel/SelectListBox");
        ui.listbox_clear(&lb);
        for (i, m) in maps.iter().enumerate() {
            let dup = (i > 0 && names[i - 1] == names[i]) || (i + 1 < names.len() && names[i + 1] == names[i]);
            let text = if dup { format!("{} [{}]", m.name, m.title) } else { m.name.clone() };
            ui.listbox_add(&lb, &text, &m.path);
        }
        let mut dlg = FileDialog {
            maps,
            selected: None,
            rules_panel: RulesPanel { path: format!("{FD}/WorldRulesPanel"), node: format!("{FILE_DIALOG}/WorldRulesPanel"), shown: Vec::new(), columns: true },
            rules,
        };
        // pre-selection: the session's map, else the first entry
        let entries = ui.listbox_entries(&lb);
        let pre = current_map.and_then(|cur| entries.iter().position(|e| e.param.eq_ignore_ascii_case(cur))).or((!entries.is_empty()).then_some(0));
        if let Some(i) = pre {
            ui.listbox_select(&lb, i, false);
            dlg.select_path(ui, data, &entries[i].param.clone());
        }
        ui.layout();
        dlg
    }

    fn select_path(&mut self, ui: &mut Ui, data: &GameData, path: &str) {
        self.selected = self.maps.iter().position(|m| m.path.eq_ignore_ascii_case(path));
        let text = match self.selected.map(|i| self.maps[i].clone()) {
            Some(m) => self.preview_text(ui, data, &m),
            None => String::new(),
        };
        let lp = format!("{FD}/MapPreviewPanel/MapPreviewViewport/ItemPanel/MapPreviewLabel");
        ui.set_label(rel(&lp), &text);
        aa_ui::staging::label_fit_height(ui, &lp);
        ui.viewport_refresh(&format!("{FD}/MapPreviewPanel/MapPreviewViewport"));
        // WorldRulesPanel: mode 1, the map's rules (no locks known)
        let rules = self.rules.clone();
        self.rules_panel.configure(ui, data, &rules, &[], 1);
        ui.layout();
    }

    /// 0x6612E0 case 2: title, File, Size, Sides, rules, blank, kingdom
    /// rows, description.
    fn preview_text(&self, ui: &Ui, data: &GameData, m: &MapInfo) -> String {
        let mut lines = vec![m.name.clone()];
        let file = m.path.rsplit('/').next().unwrap_or(&m.path).to_string();
        lines.push(line(ui, "#staging_map_preview_file_name", &file));
        let size = ui.strings.format("staging_map_preview_map_size_format_string|dd", &[&m.size.0.to_string(), &m.size.1.to_string()]);
        lines.push(line(ui, "#staging_map_preview_map_size", &size));
        let playable: Vec<_> = m.kingdoms.iter().filter(|k| !k.independent && k.playable).collect();
        let avail = playable.len() as i32;
        let mut req = playable.iter().filter(|k| k.required).count() as i32;
        if req < 1 && avail > 0 {
            req = 1;
        }
        let sides = if req == avail { avail.to_string() } else { ui.strings.format("staging_map_preview_num_req_kingdoms_format_string|dd", &[&req.to_string(), &avail.to_string()]) };
        lines.push(line(ui, "#staging_map_preview_num_kingdoms_format_string", &sides));
        // case 2: the map's own world rules that differ from the rule
        // defaults (0x65EF50), then a blank line
        lines.extend(rule_lines(ui, data, &map_rules(data, m)));
        lines.push(String::new());
        for k in &playable {
            lines.push(kingdom_row(ui, data.color(&k.color), &k.name, false));
        }
        // the side rows' line end and 0x65EBB0's: a blank line, then the
        // description (0x65E360)
        if !m.description.is_empty() {
            lines.push(String::new());
            lines.push(m.description.clone());
        }
        lines.join("\n")
    }

    pub fn command(&mut self, ui: &mut Ui, data: &GameData, cmd: &str) -> Option<Outcome> {
        let arg = |c: &str| c.split_once(' ').map(|(_, a)| a.trim().trim_matches('"').to_string());
        if cmd.starts_with("Select \"") || cmd.starts_with("Select ") {
            if let Some(p) = arg(cmd) {
                self.select_path(ui, data, &p);
            }
            return Some(Outcome::Open);
        }
        if cmd.starts_with("SelectFromDouble") {
            if let Some(p) = arg(cmd) {
                self.select_path(ui, data, &p);
            }
            return Some(self.commit(ui));
        }
        match cmd {
            "Commit" => Some(self.commit(ui)),
            "Cancel" => {
                close(ui, "StagingFileDialog");
                Some(Outcome::Cancelled)
            }
            "Delete" | "EditBoxChanged" => Some(Outcome::Open),
            _ => None,
        }
    }

    fn commit(&mut self, ui: &mut Ui) -> Outcome {
        let Some(m) = self.selected.map(|i| self.maps[i].clone()) else { return Outcome::Open };
        let mut rules = self.rules.clone();
        self.rules_panel.read(ui, &mut rules);
        close(ui, "StagingFileDialog");
        Outcome::Map { map: m, rules }
    }
}

// ------------------------------------------------------------ Film

/// Mode 5 of the file dialog (`0x68DB60(5, ..)`, setup `0x68BB70`): PathFilms
/// of each folder, no subfolders, extension RFM. `Commit` hands the row back;
/// the caller runs what 0x68EF50 runs for its route.
pub struct FilmDialog {
    dirs: Vec<FilmDir>,
    /// The install, for the check of a film's source.
    game_root: std::path::PathBuf,
    /// The staging flag of `0x68DB60` (+0x12A): the staging's Film button, or
    /// the main menu's route (off).
    staging: bool,
    rows: Vec<FilmRow>,
    selected: Option<usize>,
    /// +0xE4 once the edit box was typed in (`EditBoxChanged`): the name
    /// Commit opens instead of the selected row's file.
    typed: Option<String>,
}

/// Every mode but 1 and 2 opens this dialog (`0x68DB60`), the same class over
/// its own node: the list and preview are longer, the edit box and the three
/// buttons have their places ([O] 03-film-file-dialog.png).
pub const FILM_DIALOG: &str = "UI/Shared/staging_file_dialog.tgi:StagingFileLoadSavedDialog";
pub(super) const FILM_ROOT: &str = "StagingFileLoadSavedDialog";
pub(super) const FILM_FD: &str = "Root/StagingFileLoadSavedDialog";
pub(super) const FILM_LIST: &str = "Root/StagingFileLoadSavedDialog/SelectPanel/SelectListBox";
pub(super) const FILM_EDIT: &str = "Root/StagingFileLoadSavedDialog/DescriptionEditBox";

impl FilmDialog {
    /// Init 0x68D280 + Activate 0x68B6B0 in mode 5: the Scenario Map dialog's
    /// widgets without its rules panel, with Delete and the edit box.
    pub fn open(ui: &mut Ui, data: &GameData, dirs: Vec<FilmDir>, game_root: std::path::PathBuf, staging: bool, remembered: Option<&std::path::Path>) -> Self {
        Self::mount(ui, false);
        let mut dlg = FilmDialog { dirs, game_root, staging, rows: Vec::new(), selected: None, typed: None };
        dlg.fill(ui, data, remembered);
        ui.layout();
        dlg
    }

    /// The same file chooser is used for films and custom battle saves.
    pub(super) fn mount(ui: &mut Ui, saving: bool) {
        let mut d = Widget::new(C::TopLevel, FILM_DIALOG, true);
        let mut sp = w(C::Panel, "SelectPanel");
        sp.add_child(listbox("SelectListBox"));
        d.add_child(sp);
        d.add_child(label_button("SelectButton", "Commit"));
        d.add_child(Widget::push_button("CancelButton", false, "Cancel"));
        let mut mp = w(C::Panel, "MapPreviewPanel");
        mp.add_child(Widget::composite(C::Viewport, "MapPreviewViewport", false));
        d.add_child(mp);
        let mut rules = RulesPanel::widget();
        rules.set_visible(false);
        d.add_child(rules);
        d.add_child(Widget::push_button("DeleteButton", false, "Delete"));
        d.add_child(Widget::composite(C::Editbox, "DescriptionEditBox", false));
        let mut notice = w(C::Panel, "NoticeDialog");
        notice.add_child(w(C::Label, "StatLabel"));
        notice.set_visible(false);
        d.add_child(notice);
        aa_ui::screens::show(ui, d);
        let load = ui.strings.resolve(if saving { "#staging_file_save_button" } else { "#staging_file_load_button" });
        set_text(ui, &format!("{FILM_ROOT}/SelectButton/Client"), &load);
        let mut label = w(C::Label, "MapPreviewLabel");
        load_item(ui, &mut label, &format!("{FILM_DIALOG}/MapPreviewPanel/MapPreviewViewport/ItemPanel"));
        ui.viewport_add(&format!("{FILM_FD}/MapPreviewPanel/MapPreviewViewport"), label);
        if let Some(e) = ui.widget_mut(FILM_EDIT).and_then(|x| x.editbox_mut()) {
            e.change_command = Some("EditBoxChanged".into());
        }
    }

    /// List 0x68E340, then the preselected row: the remembered name (+0x120)
    /// if it is in the list, else the newest by 0x59E210 (+0x11C is set in
    /// mode 5), else the first.
    fn fill(&mut self, ui: &mut Ui, data: &GameData, remembered: Option<&std::path::Path>) {
        // the row text rule compares with the localized last_film_filename
        self.rows = list_films_named(&self.dirs, &ui.strings.resolve("#last_film_filename"));
        ui.listbox_clear(FILM_LIST);
        for r in &self.rows {
            ui.listbox_add(FILM_LIST, &r.text, &r.path.to_string_lossy());
        }
        match preselected(&self.rows, remembered) {
            Some(i) => {
                ui.listbox_select(FILM_LIST, i, false);
                self.select_row(ui, data, i);
            }
            None => self.select_none(ui),
        }
    }

    fn select_none(&mut self, ui: &mut Ui) {
        self.selected = None;
        ui.set_label(&format!("{}/MapPreviewPanel/MapPreviewViewport/ItemPanel/MapPreviewLabel", FILM_ROOT), "");
        ui.editbox_set_text(FILM_EDIT, "");
        ui.with_widget(&format!("{FILM_ROOT}/DeleteButton"), |x| x.set_enabled(false));
    }

    /// A row picked: its preview (0x68A820 -> 0x6612E0), its text in the edit
    /// box, fully selected with the focus ([O] 03-film-file-dialog). Delete
    /// only for the client's own films (lead's decision 6: nothing is ever
    /// written in the folder the original writes to).
    fn select_row(&mut self, ui: &mut Ui, data: &GameData, index: usize) {
        self.selected = Some(index);
        self.typed = None;
        let row = self.rows[index].clone();
        let lp = format!("{FILM_FD}/MapPreviewPanel/MapPreviewViewport/ItemPanel/MapPreviewLabel");
        let text = film_preview_text(ui, data, &row);
        ui.set_label(rel(&lp), &text);
        aa_ui::staging::label_fit_height(ui, &lp);
        ui.viewport_refresh(&format!("{FILM_FD}/MapPreviewPanel/MapPreviewViewport"));
        ui.editbox_set_text(FILM_EDIT, &row.text);
        ui.focus_editbox(FILM_EDIT);
        let own = !row.read_only;
        ui.with_widget(&format!("{FILM_ROOT}/DeleteButton"), |x| x.set_enabled(own));
        ui.layout();
    }

    pub fn command(&mut self, ui: &mut Ui, data: &GameData, cmd: &str) -> Option<Outcome> {
        let arg = |c: &str| c.split_once(' ').map(|(_, a)| a.trim().trim_matches('"').to_string());
        let row_of = |p: &str| self.rows.iter().position(|r| r.path.to_string_lossy() == p);
        if cmd.starts_with("SelectFromDouble") {
            if let Some(i) = arg(cmd).and_then(|p| row_of(&p)) {
                self.select_row(ui, data, i);
            }
            return Some(self.commit(ui));
        }
        if cmd.starts_with("Select ") {
            if let Some(i) = arg(cmd).and_then(|p| row_of(&p)) {
                self.select_row(ui, data, i);
            }
            return Some(Outcome::Open);
        }
        // the Delete handler before 0x68C5B0: `delete_confirm|s` with the
        // row, Ok runs `FileDelete "%s"`
        if cmd == "Delete" {
            if let Some(r) = self.selected.and_then(|i| self.rows.get(i)).filter(|r| !r.read_only) {
                let text = ui.strings.resolve("#delete_confirm|s").replacen("%s", &r.text, 1);
                let ok = ui.strings.resolve("#button_ok");
                let cancel = ui.strings.resolve("#button_cancel");
                let command = format!("FileDelete \"{}\"", r.path.to_string_lossy());
                ui.show_message_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(ok, command), (cancel, String::new())] });
            }
            return Some(Outcome::Open);
        }
        if cmd.starts_with("FileDelete") {
            if let Some(path) = arg(cmd) {
                self.delete(ui, data, &path);
            }
            return Some(Outcome::Open);
        }
        match cmd {
            "Commit" => Some(self.commit(ui)),
            "Cancel" => {
                close(ui, FILM_ROOT);
                Some(Outcome::Cancelled)
            }
            "EditBoxChanged" => {
                self.typed = ui.editbox_text(FILM_EDIT);
                Some(Outcome::Open)
            }
            _ => None,
        }
    }

    /// `0x68C5B0`: the film and the text table beside it go, the list is read
    /// again. A failure shows `ui_file_dialog_file_delete_failed|s`. Only ever
    /// a row of a writable folder.
    fn delete(&mut self, ui: &mut Ui, data: &GameData, path: &str) {
        let Some(row) = self.rows.iter().find(|r| r.path.to_string_lossy() == path).filter(|r| !r.read_only).cloned() else { return };
        if let Err(e) = std::fs::remove_file(&row.path) {
            bevy::log::warn!("film delete {}: {e}", row.path.display());
            let text = ui.strings.resolve("#ui_file_dialog_file_delete_failed|s").replacen("%s", &row.text, 1);
            let ok = ui.strings.resolve("#button_ok");
            ui.show_message_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(ok, String::new())] });
            return;
        }
        let _ = std::fs::remove_file(row.path.with_extension("TGI"));
        self.fill(ui, data, None);
    }

    /// Commit 0x68EF50: what was typed cannot be opened, as natively for a
    /// bare name (`File missing`, [O]); a name with a folder crashes the
    /// original, here it gets the same box (lead's decision 4).
    fn commit(&mut self, ui: &mut Ui) -> Outcome {
        if let Some(name) = self.typed.clone() {
            let text = ui.strings.resolve("#load_error_missing_map|s").replacen("%s", &name, 1);
            let ok = ui.strings.resolve("#button_ok");
            ui.show_message_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(ok, String::new())] });
            return Outcome::Open;
        }
        let Some(row) = self.selected.and_then(|i| self.rows.get(i)).cloned() else { return Outcome::Open };
        // 0x59F570: a film gone since the list was read is the same box
        if !row.path.is_file() {
            let name = row.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let text = ui.strings.resolve("#load_error_missing_map|s").replacen("%s", &name, 1);
            let ok = ui.strings.resolve("#button_ok");
            ui.show_message_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(ok, String::new())] });
            return Outcome::Open;
        }
        // the film's source: 0x75F470 on the staging's order writes the text to
        // the message log (channel 0x11) and the session stays as it was;
        // `FilmOK` 0x645200 shows it in a box over the open dialog
        if let Err(failure) = check_film_choice(&row.path, &FilmData::for_film(self.game_root.clone(), &row.path)) {
            let text = film_failure_text(ui, &failure);
            bevy::log::warn!("film: {failure:?}");
            if self.staging {
                let uv = ui.uvars.clone();
                ui.messages.send(&uv, "GENERIC_ERROR", &text, None);
                close(ui, FILM_ROOT);
                return Outcome::Cancelled;
            }
            let ok = ui.strings.resolve("#button_ok");
            ui.show_message_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(ok, String::new())] });
            return Outcome::Open;
        }
        close(ui, FILM_ROOT);
        Outcome::Film { row }
    }
}

/// The text of a film's failure: its string with the argument.
pub fn film_failure_text(ui: &Ui, failure: &FilmFailure) -> String {
    let key = failure.key();
    match failure.argument() {
        FailureArgument::Text(a) => ui.strings.resolve(&format!("#{key}")).replacen("%s", &a, 1),
        FailureArgument::Number(v) => ui.strings.resolve(&format!("#{key}")).replacen("%g", &aa_ui::staging::fmt_g(f64::from(v)), 1),
        // the literal text of 0x5A3980
        FailureArgument::None => key.to_string(),
    }
}

/// The preselected row (0x68E340): the remembered film, else the newest,
/// else nothing to select.
fn preselected(rows: &[FilmRow], remembered: Option<&std::path::Path>) -> Option<usize> {
    remembered.and_then(|p| rows.iter().position(|r| r.path == p)).or_else(|| {
        // the first of the newest, as a scan that keeps a strictly newer one
        let mut best: Option<usize> = None;
        for (i, r) in rows.iter().enumerate() {
            if best.is_none_or(|b| r.time > rows[b].time) {
                best = Some(i);
            }
        }
        best
    })
}

/// The preview on the right, `0x6612E0` for a film ([O]
/// 03-film-file-dialog.png): `<name> (Film)` (`0x65F9D0`), Source, File, Time,
/// Size, a blank line, then one row per kingdom with its colour pip.
pub(crate) fn film_preview_text(ui: &Ui, data: &GameData, row: &FilmRow) -> String {
    let p = &row.preview;
    let source = if p.source_map.starts_with('#') { ui.strings.resolve(&p.source_map) } else { p.source_map.clone() };
    let mut lines = vec![ui.strings.format("staging_map_preview_append_film|s", &[&p.name])];
    lines.push(line(ui, "#staging_map_preview_source_of_a_saved_game", &source));
    lines.push(line(ui, "#staging_map_preview_file_name", &p.file));
    lines.push(line(ui, "#staging_map_preview_time", &p.time));
    lines.push(line(ui, "#staging_map_preview_map_size", &p.size));
    lines.push(String::new());
    for k in &p.kingdoms {
        lines.push(kingdom_row(ui, data.color(&k.color_id), &k.name, true));
    }
    lines.join("\n")
}

// ------------------------------------------------------------ Random Map

pub struct RandomDialog {
    rmcs: Vec<Rmc>,
    selected: Option<usize>,
    rules_panel: RulesPanel,
    rules: Vec<RuleValue>,
    /// Shown terrain sliders: index into the RMC's terrains, item tag.
    sliders: Vec<(usize, u64)>,
    /// Shown object sliders: index into the RMC's objects, item tag.
    obj_sliders: Vec<(usize, u64)>,
    /// The profile's RMC preferences (0x41F140): size and slider values
    /// per RMC, saved by Commit.
    prefs: std::collections::HashMap<String, RmcPrefs>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RmcPrefs {
    pub size: (f32, f32),
    pub terrain: Vec<f32>,
    pub objects: std::collections::BTreeMap<String, f32>,
}

const RD: &str = "Root/RandomMapDialog";

impl RandomDialog {
    /// Init 0x684880 + Activate 0x685240 + FillList 0x6880B0.
    pub fn open(ui: &mut Ui, data: &GameData, current: Option<&str>, prefs: std::collections::HashMap<String, RmcPrefs>, rules: Vec<RuleValue>) -> Self {
        let mut d = Widget::new(C::TopLevel, RMC_DIALOG, true);
        let mut sp = w(C::Panel, "SelectPanel");
        sp.add_child(listbox("SelectListBox"));
        d.add_child(sp);
        let mut mp = w(C::Panel, "MapPreviewPanel");
        mp.add_child(Widget::composite(C::Viewport, "MapPreviewViewport", false));
        d.add_child(mp);
        d.add_child(RulesPanel::widget());
        d.add_child(label_button("SelectButton", "Commit"));
        d.add_child(Widget::push_button("CancelButton", false, "Cancel"));
        let mut ms = w(C::Panel, "MapSizePanel");
        ms.add_child(w(C::Label, "MapSizeLabel"));
        // native name MapSizeDropdown; the TGI node is MapSizeDropDown
        // (node lookup is case-insensitive)
        ms.add_child(dropdown("MapSizeDropdown", Some("SelectMapSize")));
        d.add_child(ms);
        let mut mk = w(C::Panel, "MaxKingdomsPanel");
        mk.add_child(w(C::Label, "MaxKingdomsLabel"));
        mk.add_child(dropdown("MaxKingdomsDropDown", None));
        // Activate: only in the editor
        mk.set_visible(false);
        d.add_child(mk);
        let mut tp = w(C::Panel, "TerrainsSlidersPanel");
        tp.add_child(Widget::composite(C::Viewport, "TerrainsSliders", false));
        d.add_child(tp);
        let mut op = w(C::Panel, "ObjectsSlidersPanel");
        op.add_child(Widget::composite(C::Viewport, "ObjectsSliders", false));
        d.add_child(op);
        let mut notice = w(C::Panel, "NoticeDialog");
        notice.add_child(w(C::Label, "StatLabel"));
        notice.set_visible(false);
        d.add_child(notice);
        aa_ui::screens::show(ui, d);
        let ok = ui.strings.resolve("#staging_file_ok_button");
        set_text(ui, "RandomMapDialog/SelectButton/Client", &ok);
        let mut label = w(C::Label, "MapPreviewLabel");
        load_item(ui, &mut label, &format!("{RMC_DIALOG}/MapPreviewPanel/MapPreviewViewport/ItemPanel"));
        ui.viewport_add(&format!("{RD}/MapPreviewPanel/MapPreviewViewport"), label);
        // the types: RMCs listed in staging, sorted by name
        let mut rmcs: Vec<Rmc> = data.rmcs.iter().filter(|r| r.list_in_staging).cloned().collect();
        rmcs.sort_by_key(|r| ui.strings.resolve(&r.name).to_lowercase());
        let lb = format!("{RD}/SelectPanel/SelectListBox");
        ui.listbox_clear(&lb);
        for r in &rmcs {
            let t = ui.strings.resolve(&r.name);
            ui.listbox_add(&lb, &t, &r.ids);
        }
        let mut dlg = RandomDialog {
            rmcs,
            selected: None,
            rules_panel: RulesPanel { path: format!("{RD}/WorldRulesPanel"), node: format!("{RMC_DIALOG}/WorldRulesPanel"), shown: Vec::new(), columns: false },
            rules,
            sliders: Vec::new(),
            obj_sliders: Vec::new(),
            prefs,
        };
        let entries = ui.listbox_entries(&lb);
        let pre = current.and_then(|ids| entries.iter().position(|e| e.param.eq_ignore_ascii_case(ids))).or((!entries.is_empty()).then_some(0));
        if let Some(i) = pre {
            ui.listbox_select(&lb, i, false);
            let ids = entries[i].param.clone();
            dlg.select(ui, data, &ids);
        }
        ui.layout();
        dlg
    }

    fn rmc(&self) -> Option<&Rmc> {
        self.selected.map(|i| &self.rmcs[i])
    }

    /// 0x688020: map sizes 0x683E00, then 0x686B10 (sliders, rules) and
    /// the description 0x683920.
    fn select(&mut self, ui: &mut Ui, data: &GameData, ids: &str) {
        // The list sends Select before SelectFromDouble. Selecting the
        // active type again should commit the controls the player just
        // edited, without resetting the size and sliders to preferences.
        if self.rmc().is_some_and(|r| r.ids.eq_ignore_ascii_case(ids)) {
            return;
        }
        self.selected = self.rmcs.iter().position(|r| r.ids.eq_ignore_ascii_case(ids));
        let Some(rmc) = self.rmc().cloned() else { return };
        // the profile's preferences for this RMC, else the first size and
        // the slider midpoints (0x506370)
        let pref = self.prefs.get(&rmc.ids).cloned();
        let size = pref.as_ref().map(|p| p.size);
        // sizes: "%d x %d", sorted (string order)
        let dd = format!("{RD}/MapSizePanel/MapSizeDropdown");
        let lb = format!("{dd}/Listbox");
        ui.listbox_clear(&lb);
        let mut texts: Vec<String> = rmc.sizes.iter().map(|s| format!("{} x {}", s.0 as i32, s.1 as i32)).collect();
        texts.sort();
        texts.dedup();
        for t in &texts {
            ui.listbox_add(&lb, t, t);
        }
        let want = size.map(|s| format!("{} x {}", s.0 as i32, s.1 as i32));
        let first = rmc.sizes.first().map(|s| format!("{} x {}", s.0 as i32, s.1 as i32));
        let pick = want.and_then(|w| texts.iter().position(|t| *t == w)).or_else(|| first.and_then(|f| texts.iter().position(|t| *t == f))).unwrap_or(0);
        if !texts.is_empty() {
            ui.dropdown_select(&dd, pick);
        }
        // terrain sliders (shown, unlocked enabled; step 0.1 for spans <= 1)
        let vp = format!("{RD}/TerrainsSlidersPanel/TerrainsSliders");
        let _ = ui.viewport_clear(&vp);
        self.sliders.clear();
        for (i, _) in rmc.terrains.iter().enumerate().filter(|(_, t)| t.show_ui) {
            let mut item = w(C::Panel, "Slider");
            item.add_child(w(C::Label, "NameLabel"));
            item.add_child(slider("RangeSlider"));
            load_item(ui, &mut item, &format!("{RMC_DIALOG}/TerrainsSlidersPanel/TerrainsSliders/ItemPanel"));
            let tag = 8000 + self.sliders.len() as u64;
            item.tag = tag;
            ui.viewport_add(&vp, item);
            self.sliders.push((i, tag));
        }
        ui.layout();
        for (i, tag) in self.sliders.clone() {
            let t = &rmc.terrains[i];
            let Some(p) = ui.find_tag(tag) else { continue };
            set_text(ui, &format!("{}/NameLabel", rel(&p)), &ui.strings.resolve(&t.name));
            let sp = format!("{p}/RangeSlider");
            ui.slider_set_range(&sp, t.range.0, t.range.1);
            if let Some(s) = ui.widget_mut(&sp).and_then(|w| w.slider_mut()) {
                s.step = if (t.range.1 - t.range.0).abs() <= 1.0 { 0.1 } else { 1.0 };
            }
            // no saved preference: the midpoint (0x506370)
            let v = pref.as_ref().and_then(|p| p.terrain.get(i).copied()).unwrap_or(t.range.0 + 0.5 * (t.range.1 - t.range.0));
            ui.slider_set_value(&sp, v, true);
            let locked = t.locked;
            ui.with_widget(&format!("{}/RangeSlider", rel(&p)), |w| w.set_enabled(!locked));
        }
        ui.viewport_refresh(&vp);
        // object sliders (ActorGroup / DoodadGroup entries with show_ui)
        let ovp = format!("{RD}/ObjectsSlidersPanel/ObjectsSliders");
        let _ = ui.viewport_clear(&ovp);
        self.obj_sliders.clear();
        for (i, _) in rmc.objects.iter().enumerate().filter(|(_, o)| o.show_ui && !o.ids.is_empty()) {
            let mut item = w(C::Panel, "Slider");
            item.add_child(w(C::Label, "NameLabel"));
            item.add_child(slider("RangeSlider"));
            load_item(ui, &mut item, &format!("{RMC_DIALOG}/ObjectsSlidersPanel/ObjectsSliders/ItemPanel"));
            let tag = 9000 + self.obj_sliders.len() as u64;
            item.tag = tag;
            ui.viewport_add(&ovp, item);
            self.obj_sliders.push((i, tag));
        }
        ui.layout();
        for (i, tag) in self.obj_sliders.clone() {
            let o = &rmc.objects[i];
            let Some(p) = ui.find_tag(tag) else { continue };
            set_text(ui, &format!("{}/NameLabel", rel(&p)), &ui.strings.resolve(&o.name));
            let sp = format!("{p}/RangeSlider");
            ui.slider_set_range(&sp, o.range.0, o.range.1);
            if let Some(s) = ui.widget_mut(&sp).and_then(|w| w.slider_mut()) {
                s.step = if (o.range.1 - o.range.0).abs() <= 1.0 { 0.1 } else { 1.0 };
            }
            let v = pref.as_ref().and_then(|p| p.objects.get(&o.ids).copied()).unwrap_or(o.range.0 + 0.5 * (o.range.1 - o.range.0));
            ui.slider_set_value(&sp, v, true);
            let locked = o.locked;
            ui.with_widget(&format!("{}/RangeSlider", rel(&p)), |w| w.set_enabled(!locked));
        }
        ui.viewport_refresh(&ovp);
        // world rules (mode 0): the RMC's hidden rules are locked
        let locked: Vec<String> = rmc.rules.iter().filter(|r| !r.2).map(|r| r.0.clone()).collect();
        for (ids, default, _) in &rmc.rules {
            if let Some(v) = self.rules.iter_mut().find(|v| v.ids.eq_ignore_ascii_case(ids)) {
                v.value = default.clone();
            }
        }
        let rules = self.rules.clone();
        self.rules_panel.configure(ui, data, &rules, &locked, 0);
        self.describe(ui, data);
    }

    fn size(&self, ui: &Ui) -> Option<(f32, f32)> {
        let lb = format!("{RD}/MapSizePanel/MapSizeDropdown/Listbox");
        let s = ui.listbox_selected(&lb).and_then(|i| ui.listbox_entries(&lb).get(i).map(|e| e.param.clone()))?;
        let (a, b) = s.split_once('x')?;
        Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
    }

    /// 0x683920 -> 0x6612E0 case 1.
    fn describe(&mut self, ui: &mut Ui, data: &GameData) {
        let Some(rmc) = self.rmc().cloned() else { return };
        let size = self.size(ui).unwrap_or((0.0, 0.0));
        let mut lines = vec![ui.strings.resolve(&rmc.name)];
        let st = ui.strings.format("staging_map_preview_map_size_format_string|dd", &[&(size.0 as i32).to_string(), &(size.1 as i32).to_string()]);
        lines.push(line(ui, "#staging_map_preview_map_size", &st));
        if let Some(s) = rmc.sizes.iter().find(|s| s.0 == size.0 && s.1 == size.1).filter(|s| s.2 >= 0 && s.3 >= 0) {
            let range = if s.2 == s.3 { s.2.to_string() } else { ui.strings.format("staging_map_preview_recommended_range|dd", &[&s.2.to_string(), &s.3.to_string()]) };
            let rec = ui.strings.format("staging_map_preview_recommended|s", &[&range]);
            lines.push(line(ui, "#staging_map_preview_recommended_label_generic", &rec));
        }
        let mut rules = self.rules.clone();
        self.rules_panel.read(ui, &mut rules);
        lines.extend(rule_lines(ui, data, &rules));
        // case 1 runs the side rows straight on (0x65FB20 after 0x65D050)
        for k in rmc.kingdoms.iter().filter(|k| k.playable && !k.independent) {
            lines.push(kingdom_row(ui, data.color(&k.color), &ui.strings.resolve(&k.name), true));
        }
        let desc = ui.strings.resolve(&rmc.description);
        if !desc.is_empty() {
            lines.push(String::new());
            lines.push(desc);
        }
        let lp = format!("{RD}/MapPreviewPanel/MapPreviewViewport/ItemPanel/MapPreviewLabel");
        ui.set_label(rel(&lp), &lines.join("\n"));
        aa_ui::staging::label_fit_height(ui, &lp);
        ui.viewport_refresh(&format!("{RD}/MapPreviewPanel/MapPreviewViewport"));
        ui.layout();
    }

    pub fn command(&mut self, ui: &mut Ui, data: &GameData, cmd: &str) -> Option<Outcome> {
        let arg = |c: &str| c.split_once(' ').map(|(_, a)| a.trim().trim_matches('"').to_string());
        if cmd.starts_with("SelectMapSize") {
            self.describe(ui, data);
            return Some(Outcome::Open);
        }
        if cmd.starts_with("SelectFromDouble") {
            if let Some(p) = arg(cmd) {
                self.select(ui, data, &p);
            }
            return Some(self.commit(ui));
        }
        if cmd.starts_with("Select ") {
            if let Some(p) = arg(cmd) {
                self.select(ui, data, &p);
            }
            return Some(Outcome::Open);
        }
        match cmd {
            "Commit" => Some(self.commit(ui)),
            "Cancel" => {
                close(ui, "RandomMapDialog");
                Some(Outcome::Cancelled)
            }
            _ => None,
        }
    }

    /// Commit 0x6875A0: slider values (hidden or locked terrains are left
    /// to the generator's seed), size, rules.
    fn commit(&mut self, ui: &mut Ui) -> Outcome {
        let Some(rmc) = self.rmc().cloned() else { return Outcome::Open };
        let size = self.size(ui).or(rmc.sizes.first().map(|s| (s.0, s.1))).unwrap_or((384.0, 384.0));
        let mut terrain: Vec<f32> = rmc.terrains.iter().map(|t| t.range.0 + 0.5 * (t.range.1 - t.range.0)).collect();
        for (i, tag) in &self.sliders {
            if let Some(p) = ui.find_tag(*tag) {
                if let Some(v) = ui.slider_value(&format!("{p}/RangeSlider")) {
                    terrain[*i] = v;
                }
            }
        }
        let mut objects: std::collections::BTreeMap<String, f32> = std::collections::BTreeMap::new();
        for o in &rmc.objects {
            if o.show_ui && !o.ids.is_empty() {
                objects.insert(o.ids.clone(), o.range.0 + 0.5 * (o.range.1 - o.range.0));
            }
        }
        for (i, tag) in &self.obj_sliders {
            if let Some(p) = ui.find_tag(*tag) {
                if let Some(v) = ui.slider_value(&format!("{p}/RangeSlider")) {
                    objects.insert(rmc.objects[*i].ids.clone(), v);
                }
            }
        }
        let mut rules = self.rules.clone();
        self.rules_panel.read(ui, &mut rules);
        // the host stores the profile RMCPreferences (0x41F140)
        self.prefs.insert(rmc.ids.clone(), RmcPrefs { size, terrain: terrain.clone(), objects: objects.clone() });
        close(ui, "RandomMapDialog");
        Outcome::Random { rmc: rmc.ids, size, terrain, objects, rules, prefs: self.prefs.clone() }
    }
}

fn close(ui: &mut Ui, name: &str) {
    ui.disconnect(name);
    ui.layout();
}

#[cfg(test)]
mod tests {
    use super::*;
    use aa_parity::playback::FilmPreview;
    use std::path::PathBuf;

    #[test]
    fn batched_world_rules_preserve_columns_selection_and_readback() {
        let mut ui = Ui::new(aa_ui::fs::DataRoot::workspace_default(), aa_ui::layout::Screen { width: 1600, height: 900 });
        let mut data = GameData::load(&ui.store.root);
        data.rules = vec![
            WorldRule { ids: "first".into(), kind: "bool".into(), ..Default::default() },
            WorldRule { ids: "hidden".into(), never_editable: true, ..Default::default() },
            WorldRule {
                ids: "choice".into(), kind: "enum".into(),
                enum_values: vec![("a".into(), "A".into()), ("b".into(), "B".into())],
                ..Default::default()
            },
            WorldRule { ids: "last".into(), kind: "bool".into(), ..Default::default() },
        ];
        let values = [("first", "true"), ("hidden", "false"), ("choice", "b"), ("last", "false")]
            .map(|(id, value)| RuleValue { ids: id.into(), value: value.into() });
        for (columns, dialog, path) in [(true, FILE_DIALOG, FD), (false, RMC_DIALOG, RD)] {
            ui.clear();
            let mut screen = Widget::new(C::TopLevel, dialog, true);
            screen.add_child(RulesPanel::widget());
            aa_ui::screens::show(&mut ui, screen);
            let mut panel = RulesPanel {
                path: format!("{path}/WorldRulesPanel"), node: format!("{dialog}/WorldRulesPanel"),
                shown: Vec::new(), columns,
            };
            panel.configure(&mut ui, &data, &values, &[], 0);
            let list = format!("{}/WorldRulesViewport/ItemPanel", panel.path);
            assert_eq!(ui.widget(&list).unwrap().children.len(), if columns { 2 } else { 3 });
            let first = ui.find_tag(7000).unwrap();
            let choice = ui.find_tag(7001).unwrap();
            let last = ui.find_tag(7002).unwrap();
            if columns {
                assert!(first.ends_with("/WorldRuleSlot/Left/WorldRuleBool"));
                assert!(choice.ends_with("/WorldRuleSlot/Right/WorldRuleEnum"));
                assert!(last.ends_with("/WorldRuleSlot#1/Left/WorldRuleBool"));
            } else {
                assert!(last.ends_with("/WorldRuleBool#1"));
            }
            let dd = format!("{choice}/Dropdown");
            assert_eq!(ui.listbox_selected(&format!("{dd}/Listbox")), Some(1));
            ui.dropdown_select(&dd, 0);
            let mut output = values.clone();
            output[0].value.clear();
            output[3].value.clear();
            panel.read(&ui, &mut output);
            assert_eq!(output[0].value, "true");
            assert_eq!(output[1].value, "false");
            assert_eq!(output[2].value, "a");
            assert_eq!(output[3].value, "false");
            panel.configure(&mut ui, &data, &values, &["last".to_string()], 0);
            assert!(ui.find_tag(7002).is_none());
            assert_eq!(ui.listbox_selected(&format!("{dd}/Listbox")), Some(1));
        }
    }

    fn row(name: &str, time: u64) -> FilmRow {
        FilmRow { path: PathBuf::from(name), text: name.to_string(), preview: FilmPreview::default(), read_only: false, time }
    }

    /// 0x68E340: the remembered film if it is listed, else the newest, the
    /// first of equals; nothing on an empty list.
    #[test]
    fn the_preselected_film_is_the_remembered_one_else_the_newest() {
        let rows = vec![row("a", 5), row("b", 9), row("c", 9), row("d", 1)];
        assert_eq!(preselected(&rows, None), Some(1));
        assert_eq!(preselected(&rows, Some(std::path::Path::new("d"))), Some(3));
        assert_eq!(preselected(&rows, Some(std::path::Path::new("gone"))), Some(1));
        assert_eq!(preselected(&[], None), None);
    }

    #[test]
    fn scenario_kingdom_row_omits_space_while_rmc_keeps_it() {
        let data = aa_ui::fs::DataRoot::new(std::env::temp_dir());
        let ui = Ui::new(data, aa_ui::layout::Screen { width: 1024, height: 768 });
        let scenario = kingdom_row(&ui, [1.0, 0.0, 0.0], "Side 1", false);
        let rmc = kingdom_row(&ui, [1.0, 0.0, 0.0], "Side 1", true);
        assert!(scenario.ends_with("#<rc>Side 1"), "{scenario}");
        assert!(rmc.ends_with("# <rc>Side 1"), "{rmc}");
    }
}
