//! Unified Modern Remaster modals for all native file/map/film/save pickers:
//! - `StagingFileDialog` (Scenario Map & World Rules)
//! - `RandomMapDialog` (Random Map Generator, Map Size, Terrain/Object Sliders, World Rules)
//! - `StagingFileLoadSavedDialog` (Film Browser, Saved Battle Load/Save, Save Film, Saved Campaign Load)
//! - `StagingFileSavedDialog` (Campaign Save)
//! - `Page::ChooseFilm` full-screen backdrop behind the Film Browser

use super::art::RemasterArt;
use super::lobby::{editbox_is_focused, spawn_architectural_header, spawn_bottom_plinth_rail};
use super::menus::{
    self, MenuAction, ModernMenuRoot, ROW_BORDER_STEEL, ROW_WELL_EVEN, ROW_WELL_ODD,
    STAGING_FIELD_BRONZE, STAGING_FIELD_STEEL, TEXT_IVORY, TEXT_IVORY_BRIGHT, TEXT_WARM_SUB,
    TINT_DIMMED,
};
use super::theme::{self, ModernFonts};
use super::{ModernUiBlocksWorld, ModernUiState, modern_replaces_legacy};
use crate::ui::front::{Front, Page};
use crate::visual_settings::VisualSettings;
use aa_ui::controls::Control;
use aa_ui::state::widget_flag as wf;
use aa_ui::ve::VeKind;
use aa_ui::widget::Widget;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

#[derive(Resource, Default)]
pub struct ModernDialogsRefs {
    modal_root: Option<Entity>,
    last_sig: Option<u64>,
    last_click: Option<(String, String, f64)>,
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
    CycleDropdown {
        widget_path: String,
        delta: i32,
        command: Option<String>,
    },
    StepSlider {
        widget_path: String,
        delta: f32,
        command: Option<String>,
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

const DIALOG_CONFIRM_CANCEL_ORDER: [&str; 2] = ["CONFIRM", "CANCEL"];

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
        value_text: String,
        command: Option<String>,
    },
    Slider {
        path: String,
        value: f32,
        min: f32,
        max: f32,
        step: f32,
        command: Option<String>,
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
                let lb_path = format!("{abs_path}/Listbox");
                let text = if let Some(l) = w.children.iter().find(|c| c.name == "Listbox")
                    && let Some(Control::Listbox(lb)) = l.control.as_deref()
                {
                    lb.selection
                        .first()
                        .and_then(|&i| lb.items.get(i))
                        .map(|e| e.text.clone())
                        .unwrap_or_default()
                } else {
                    let _ = lb_path;
                    String::new()
                };
                out.push(DiscoveredRule {
                    label: pending_label.take().unwrap_or_else(|| w.name.clone()),
                    kind: DiscoveredRuleKind::Dropdown {
                        path: abs_path.to_string(),
                        value_text: text,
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
                        step: if s.step > 0.0 { s.step } else { (s.max - s.min).max(1.0) / 10.0 },
                        command: None,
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
        ActiveDialogKind::ScenarioMap => "SCENARIO MAP & WORLD RULES",
        ActiveDialogKind::RandomMap => "RANDOM MAP GENERATOR",
        ActiveDialogKind::SavedCampaign => "SAVE CAMPAIGN",
        ActiveDialogKind::LoadSavedFile => {
            if front.page == Page::ChooseFilm {
                "FILMS & REPLAYS"
            } else if front.is_save_film_open() {
                "SAVE BATTLE FILM"
            } else if front.is_battle_files_open() {
                let btn = read_label_at(front, "Root/StagingFileLoadSavedDialog/SelectButton/Client");
                if btn.to_ascii_lowercase().contains("save") {
                    "SAVE GAME"
                } else {
                    "LOAD SAVED GAME"
                }
            } else if front.campaign.saves_open() {
                "SAVED CAMPAIGNS"
            } else {
                "LOAD BATTLE FILM"
            }
        }
    }
}

fn compute_modal_size(vp_w: f32, vp_h: f32, target_w: f32, target_h: f32) -> (f32, f32) {
    let w = target_w.min((vp_w * 0.94).max(320.0));
    let h = target_h.min((vp_h * 0.90).max(260.0));
    (w, h)
}

#[allow(clippy::too_many_arguments)]
pub fn sync_modern_dialogs(
    mut commands: Commands,
    mut refs: ResMut<ModernDialogsRefs>,
    front: Res<Front>,
    state: Res<ModernUiState>,
    settings: Option<Res<VisualSettings>>,
    fonts: Option<Res<ModernFonts>>,
    art: Option<Res<RemasterArt>>,
    images: Res<Assets<Image>>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let (Some(settings), Some(fonts), Some(art)) = (settings, fonts, art) else { return };
    let active = modern_replaces_legacy(&settings, &front, &state) && !state.settings_open;
    let kind = if active { detect_active_dialog(&front) } else { None };

    let Some(kind) = kind else {
        if let Some(old) = refs.modal_root.take() {
            commands.entity(old).despawn();
            refs.last_sig = None;
        }
        return;
    };

    let (win_w, win_h) = windows
        .single()
        .map(|w| (w.width().max(1.0), w.height().max(1.0)))
        .unwrap_or((1600.0, 900.0));
    let scale_div = ui_scale.0.max(0.25);
    let vp_w = win_w / scale_div;
    let vp_h = win_h / scale_div;

    let rp = kind.root_path();
    let lb_path = format!("{rp}/SelectPanel/SelectListBox");
    let entries = front.ui.listbox_entries(&lb_path);
    let selected_idx = front.ui.listbox_selected(&lb_path);
    let preview_path = format!("{rp}/MapPreviewPanel/MapPreviewViewport/ItemPanel/MapPreviewLabel");
    let preview_raw = read_label_at(&front, &preview_path);
    let edit_path = format!("{rp}/DescriptionEditBox");
    let edit_visible = front.ui.widget(&edit_path).is_some_and(|w| w.flags & wf::SHOWN != 0);
    let edit_enabled = front.ui.widget(&edit_path).is_some_and(|w| w.flags & wf::ENABLED != 0);
    let edit_text = front.ui.editbox_text(&edit_path).unwrap_or_default();
    let edit_focused = editbox_is_focused(&front, &edit_path);
    let rules = discover_controls_under(&front, &format!("{rp}/WorldRulesPanel/WorldRulesViewport/ItemPanel"));
    let terrain_sliders = discover_controls_under(&front, &format!("{rp}/TerrainsSlidersPanel/TerrainsSliders/ItemPanel"));
    let obj_sliders = discover_controls_under(&front, &format!("{rp}/ObjectsSlidersPanel/ObjectsSliders/ItemPanel"));
    let size_dd_path = format!("{rp}/MapSizePanel/MapSizeDropdown");
    let size_lb_path = format!("{size_dd_path}/Listbox");
    let size_text = front
        .ui
        .listbox_selected(&size_lb_path)
        .and_then(|i| front.ui.listbox_entries(&size_lb_path).get(i).map(|e| e.text.clone()))
        .unwrap_or_default();
    let ok_label = read_label_at(&front, &format!("{rp}/SelectButton/Client"));
    let ok_enabled = front
        .ui
        .widget(&format!("{rp}/SelectButton"))
        .is_some_and(|w| w.flags & wf::ENABLED != 0);
    let del_visible = front
        .ui
        .widget(&format!("{rp}/DeleteButton"))
        .is_some_and(|w| w.flags & wf::SHOWN != 0);
    let del_enabled = front
        .ui
        .widget(&format!("{rp}/DeleteButton"))
        .is_some_and(|w| w.flags & wf::ENABLED != 0);
    let ok_cmd = front
        .ui
        .widget(&format!("{rp}/SelectButton"))
        .and_then(|w| w.command.clone())
        .unwrap_or_else(|| "Commit".into());
    let del_cmd = front
        .ui
        .widget(&format!("{rp}/DeleteButton"))
        .and_then(|w| w.command.clone())
        .unwrap_or_else(|| "Delete".into());
    let cancel_cmd = front
        .ui
        .widget(&format!("{rp}/CancelButton"))
        .and_then(|w| w.command.clone())
        .unwrap_or_else(|| "Cancel".into());

    let sig = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        kind.root_name().hash(&mut h);
        ((vp_w / 16.0).round() as i32, (vp_h / 16.0).round() as i32).hash(&mut h);
        entries.len().hash(&mut h);
        for e in &entries {
            e.text.hash(&mut h);
            e.param.hash(&mut h);
        }
        selected_idx.hash(&mut h);
        preview_raw.hash(&mut h);
        edit_visible.hash(&mut h);
        edit_enabled.hash(&mut h);
        edit_text.hash(&mut h);
        edit_focused.hash(&mut h);
        size_text.hash(&mut h);
        ok_label.hash(&mut h);
        ok_enabled.hash(&mut h);
        del_visible.hash(&mut h);
        del_enabled.hash(&mut h);
        for r in rules.iter().chain(terrain_sliders.iter()).chain(obj_sliders.iter()) {
            r.label.hash(&mut h);
            match &r.kind {
                DiscoveredRuleKind::Toggle { selected, .. } => selected.hash(&mut h),
                DiscoveredRuleKind::Dropdown { value_text, .. } => value_text.hash(&mut h),
                DiscoveredRuleKind::Slider { value, .. } => value.to_bits().hash(&mut h),
            }
        }
        h.finish()
    };

    if refs.modal_root.is_some() && refs.last_sig == Some(sig) {
        return;
    }
    if let Some(old) = refs.modal_root.take() {
        commands.entity(old).despawn();
    }

    let (target_w, target_h) = match kind {
        ActiveDialogKind::RandomMap => (1140.0, 700.0),
        ActiveDialogKind::ScenarioMap => (1120.0, 680.0),
        _ => (960.0, 640.0),
    };
    let (card_w, card_h) = compute_modal_size(vp_w, vp_h, target_w, target_h);
    let title = dialog_title(&front, kind);
    let preview_lines = parse_preview_lines(&preview_raw);

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(if front.page == Page::ChooseFilm {
                Color::srgba(0.02, 0.022, 0.026, 0.55)
            } else {
                theme::BG_BACKDROP_SCRIM
            }),
            GlobalZIndex(115),
            #[allow(deprecated)]
            Interaction::None,
            ModernDialogModalRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|p| {
        p.spawn((
            Node {
                width: Val::Px(card_w),
                height: Val::Px(card_h),
                ..default()
            },
            menus::panel_plate(&images, &art, 0.44),
            theme::panel_shadow(),
        ))
        .with_children(|outer| {
            outer
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    padding: UiRect::axes(Val::Px(26.0), Val::Px(22.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(12.0),
                    min_height: Val::Px(0.0),
                    ..default()
                })
                .with_children(|card| {
                    // Header
                    card.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(32.0),
                            flex_shrink: 0.0,
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::SpaceBetween,
                            border: UiRect::bottom(Val::Px(1.5)),
                            padding: UiRect::bottom(Val::Px(6.0)),
                            ..default()
                        },
                        BorderColor::all(theme::BRONZE_RIM),
                    ))
                    .with_children(|hdr| {
                        hdr.spawn(Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(10.0),
                            ..default()
                        })
                        .with_children(|l| {
                            l.spawn((
                                Node { width: Val::Px(20.0), height: Val::Px(20.0), ..default() },
                                ImageNode::new(art.star_medallion.clone()),
                            ));
                            l.spawn((
                                Text::new(title),
                                fonts.heading(16.5),
                                TextColor(theme::GOLD_BRIGHT),
                                menus::text_shadow_soft(),
                            ));
                        });
                        hdr.spawn((
                            Text::new(format!("{} ITEMS", entries.len())),
                            fonts.mono(11.0),
                            TextColor(TEXT_WARM_SUB),
                        ));
                    });

                    // Body
                    card.spawn(Node {
                        width: Val::Percent(100.0),
                        flex_grow: 1.0,
                        flex_direction: FlexDirection::Row,
                        column_gap: Val::Px(12.0),
                        min_height: Val::Px(0.0),
                        ..default()
                    })
                    .with_children(|body| {
                        let list_pct = match kind {
                            ActiveDialogKind::RandomMap => 26.0,
                            ActiveDialogKind::ScenarioMap => 30.0,
                            _ => 44.0,
                        };
                        // Column 1: List + optional Map Size or Filename Editbox
                        body.spawn(Node {
                            width: Val::Percent(list_pct),
                            height: Val::Percent(100.0),
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(8.0),
                            min_height: Val::Px(0.0),
                            ..default()
                        })
                        .with_children(|c1| {
                            c1.spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    flex_grow: 1.0,
                                    flex_direction: FlexDirection::Column,
                                    padding: UiRect::all(Val::Px(4.0)),
                                    row_gap: Val::Px(2.0),
                                    border: UiRect::all(Val::Px(1.0)),
                                    overflow: Overflow::scroll_y(),
                                    min_height: Val::Px(0.0),
                                    ..default()
                                },
                                BackgroundColor(theme::GUNMETAL_WELL),
                                BorderColor::all(ROW_BORDER_STEEL),
                            ))
                            .with_children(|list| {
                                if entries.is_empty() {
                                    list.spawn(Node {
                                        padding: UiRect::all(Val::Px(16.0)),
                                        ..default()
                                    })
                                    .with_children(|e| {
                                        e.spawn((Text::new("No entries found."), fonts.body(12.5), TextColor(TEXT_WARM_SUB)));
                                    });
                                } else {
                                    for (idx, ent) in entries.iter().enumerate() {
                                        let sel = selected_idx == Some(idx);
                                        list.spawn((
                                            theme::interactive_btn(),
                                            Node {
                                                width: Val::Percent(100.0),
                                                height: Val::Px(28.0),
                                                flex_shrink: 0.0,
                                                padding: UiRect::horizontal(Val::Px(8.0)),
                                                align_items: AlignItems::Center,
                                                border: UiRect::left(Val::Px(if sel { 3.0 } else { 0.0 })),
                                                overflow: Overflow::clip(),
                                                ..default()
                                            },
                                            BackgroundColor(if sel {
                                                Color::srgba(0.245, 0.200, 0.118, 0.96)
                                            } else if idx % 2 == 0 {
                                                ROW_WELL_EVEN
                                            } else {
                                                ROW_WELL_ODD
                                            }),
                                            BorderColor::all(theme::GOLD_BRIGHT),
                                            DialogAction::SelectRow {
                                                widget_path: lb_path.clone(),
                                                index: idx,
                                                param: ent.param.clone(),
                                                select_cmd: format!("Select \"{}\"", ent.param),
                                                double_cmd: if kind == ActiveDialogKind::ScenarioMap
                                                    || kind == ActiveDialogKind::RandomMap
                                                {
                                                    format!("SelectFromDouble \"{}\"", ent.param)
                                                } else {
                                                    ok_cmd.clone()
                                                },
                                            },
                                        ))
                                        .with_children(|r| {
                                            r.spawn((
                                                Text::new(theme::strip_legacy_markup(&ent.text)),
                                                fonts.label(12.0),
                                                TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                                TextColor(if sel { TEXT_IVORY_BRIGHT } else { TEXT_IVORY }),
                                            ));
                                        });
                                    }
                                }
                            });

                            if kind == ActiveDialogKind::RandomMap && !size_text.is_empty() {
                                c1.spawn(Node {
                                    width: Val::Percent(100.0),
                                    height: Val::Px(32.0),
                                    flex_shrink: 0.0,
                                    flex_direction: FlexDirection::Row,
                                    justify_content: JustifyContent::SpaceBetween,
                                    align_items: AlignItems::Center,
                                    ..default()
                                })
                                .with_children(|srow| {
                                    srow.spawn((Text::new("MAP SIZE"), fonts.mono(10.5), TextColor(TEXT_WARM_SUB)));
                                    srow.spawn(Node {
                                        flex_direction: FlexDirection::Row,
                                        align_items: AlignItems::Center,
                                        column_gap: Val::Px(4.0),
                                        ..default()
                                    })
                                    .with_children(|ctrl| {
                                        spawn_stepper_box(
                                            ctrl,
                                            &fonts,
                                            &size_text,
                                            DialogAction::CycleDropdown {
                                                widget_path: size_dd_path.clone(),
                                                delta: -1,
                                                command: Some("SelectMapSize".into()),
                                            },
                                            DialogAction::CycleDropdown {
                                                widget_path: size_dd_path.clone(),
                                                delta: 1,
                                                command: Some("SelectMapSize".into()),
                                            },
                                        );
                                    });
                                });
                            }

                            if edit_visible {
                                c1.spawn(Node {
                                    width: Val::Percent(100.0),
                                    flex_shrink: 0.0,
                                    flex_direction: FlexDirection::Column,
                                    row_gap: Val::Px(3.0),
                                    ..default()
                                })
                                .with_children(|eb| {
                                    eb.spawn((Text::new("FILE NAME"), fonts.mono(10.0), TextColor(TEXT_WARM_SUB)));
                                    let mut box_cmd = eb.spawn((
                                        Node {
                                            width: Val::Percent(100.0),
                                            height: Val::Px(30.0),
                                            padding: UiRect::horizontal(Val::Px(8.0)),
                                            align_items: AlignItems::Center,
                                            border: UiRect::all(Val::Px(1.2)),
                                            overflow: Overflow::clip(),
                                            ..default()
                                        },
                                        BackgroundColor(Color::srgba(0.036, 0.040, 0.046, 0.96)),
                                        BorderColor::all(if edit_focused {
                                            theme::GOLD_BRIGHT
                                        } else {
                                            theme::BRONZE_RIM
                                        }),
                                    ));
                                    if edit_enabled {
                                        box_cmd.insert((
                                            theme::interactive_btn(),
                                            DialogAction::FocusEditbox(edit_path.clone()),
                                        ));
                                    }
                                    box_cmd.with_children(|inp| {
                                        inp.spawn((
                                            Text::new(if edit_focused {
                                                format!("{edit_text}|")
                                            } else {
                                                edit_text.clone()
                                            }),
                                            fonts.body(12.5),
                                            TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                            TextColor(if edit_enabled { TEXT_IVORY_BRIGHT } else { TEXT_WARM_SUB }),
                                        ));
                                    });
                                });
                            }
                        });

                        // Column 2 (Preview): for RandomMap & ScenarioMap sits beside rules/sliders
                        let preview_pct = match kind {
                            ActiveDialogKind::RandomMap => 36.0,
                            ActiveDialogKind::ScenarioMap => 34.0,
                            _ => 56.0,
                        };
                        body.spawn((
                            Node {
                                width: Val::Percent(preview_pct),
                                height: Val::Percent(100.0),
                                flex_direction: FlexDirection::Column,
                                padding: UiRect::axes(Val::Px(14.0), Val::Px(12.0)),
                                row_gap: Val::Px(4.0),
                                border: UiRect::all(Val::Px(1.2)),
                                overflow: Overflow::scroll_y(),
                                min_height: Val::Px(0.0),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.042, 0.046, 0.040, 0.96)),
                            BorderColor::all(theme::BRONZE_RIM),
                        ))
                        .with_children(|pv| {
                            for (idx, (swatch, line)) in preview_lines.iter().enumerate() {
                                if line.is_empty() && swatch.is_none() {
                                    pv.spawn(Node { height: Val::Px(6.0), flex_shrink: 0.0, ..default() });
                                    continue;
                                }
                                if let Some(col) = *swatch {
                                    pv.spawn(Node {
                                        flex_direction: FlexDirection::Row,
                                        align_items: AlignItems::Center,
                                        column_gap: Val::Px(7.0),
                                        flex_shrink: 0.0,
                                        ..default()
                                    })
                                    .with_children(|row| {
                                        row.spawn((
                                            Node {
                                                width: Val::Px(9.0),
                                                height: Val::Px(12.0),
                                                border_radius: BorderRadius::all(Val::Px(1.5)),
                                                border: UiRect::all(Val::Px(0.8)),
                                                ..default()
                                            },
                                            BackgroundColor(col),
                                            BorderColor::all(Color::srgba(0.95, 0.92, 0.84, 0.45)),
                                        ));
                                        row.spawn((Text::new(line.clone()), fonts.label(12.5), TextColor(TEXT_IVORY_BRIGHT)));
                                    });
                                } else {
                                    let is_title = idx == 0;
                                    pv.spawn((
                                        Text::new(line.clone()),
                                        if is_title { fonts.heading(15.5) } else { fonts.body(12.2) },
                                        TextColor(if is_title { TEXT_IVORY_BRIGHT } else { TEXT_IVORY }),
                                    ));
                                }
                            }
                        });

                        // Column 3: World Rules & Sliders (ScenarioMap & RandomMap)
                        if matches!(kind, ActiveDialogKind::ScenarioMap | ActiveDialogKind::RandomMap) {
                            let c3_pct = if kind == ActiveDialogKind::RandomMap { 38.0 } else { 36.0 };
                            body.spawn((
                                Node {
                                    width: Val::Percent(c3_pct),
                                    height: Val::Percent(100.0),
                                    flex_direction: FlexDirection::Column,
                                    padding: UiRect::axes(Val::Px(10.0), Val::Px(8.0)),
                                    row_gap: Val::Px(5.0),
                                    border: UiRect::all(Val::Px(1.0)),
                                    overflow: Overflow::scroll_y(),
                                    min_height: Val::Px(0.0),
                                    ..default()
                                },
                                BackgroundColor(theme::GUNMETAL_WELL),
                                BorderColor::all(ROW_BORDER_STEEL),
                            ))
                            .with_children(|pane| {
                                if !terrain_sliders.is_empty() {
                                    pane.spawn((Text::new("TERRAIN"), fonts.mono(10.0), TextColor(theme::GOLD_BRASS)));
                                    spawn_rule_controls(pane, &fonts, &terrain_sliders);
                                }
                                if !obj_sliders.is_empty() {
                                    pane.spawn((
                                        Text::new("OBJECTS & RESOURCES"),
                                        fonts.mono(10.0),
                                        TextColor(theme::GOLD_BRASS),
                                        Node { margin: UiRect::top(Val::Px(6.0)), ..default() },
                                    ));
                                    spawn_rule_controls(pane, &fonts, &obj_sliders);
                                }
                                if !rules.is_empty() {
                                    pane.spawn((
                                        Text::new("WORLD RULES"),
                                        fonts.mono(10.0),
                                        TextColor(theme::GOLD_BRASS),
                                        Node {
                                            margin: UiRect::top(Val::Px(
                                                if terrain_sliders.is_empty() && obj_sliders.is_empty() { 0.0 } else { 6.0 }
                                            )),
                                            ..default()
                                        },
                                    ));
                                    spawn_rule_controls(pane, &fonts, &rules);
                                }
                            });
                        }
                    });

                    // Footer buttons
                    card.spawn(Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(44.0),
                        flex_shrink: 0.0,
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|foot| {
                        foot.spawn(Node { flex_direction: FlexDirection::Row, column_gap: Val::Px(10.0), ..default() })
                            .with_children(|left| {
                                if del_visible {
                                    if del_enabled {
                                        menus::spawn_plaque_button(
                                            left,
                                            &fonts,
                                            &art,
                                            &images,
                                            "DELETE",
                                            124.0,
                                            40.0,
                                            MenuAction::FrontCommand(del_cmd.clone()),
                                            false,
                                            true,
                                        );
                                    } else {
                                        left.spawn((
                                            Node {
                                                min_width: Val::Px(124.0),
                                                height: Val::Px(40.0),
                                                justify_content: JustifyContent::Center,
                                                align_items: AlignItems::Center,
                                                ..default()
                                            },
                                            menus::plaque_plate(&images, &art.btn_plaque_normal, 0.34)
                                                .with_color(TINT_DIMMED),
                                        ))
                                        .with_children(|b| {
                                            b.spawn((Text::new("DELETE"), fonts.heading(14.0), TextColor(theme::TEXT_MUTED)));
                                        });
                                    }
                                }
                            });

                        foot.spawn(Node { flex_direction: FlexDirection::Row, column_gap: Val::Px(12.0), ..default() })
                            .with_children(|right| {
                                let ok_txt = if ok_label.trim().is_empty() {
                                    "OK".to_string()
                                } else {
                                    theme::strip_legacy_markup(&ok_label).to_ascii_uppercase()
                                };
                                // Original dialog convention: primary confirm (OK/SELECT/LOAD/SAVE) left, CANCEL right.
                                for slot in DIALOG_CONFIRM_CANCEL_ORDER {
                                    if slot == "CONFIRM" {
                                        if ok_enabled {
                                            menus::spawn_plaque_button(
                                                right,
                                                &fonts,
                                                &art,
                                                &images,
                                                &ok_txt,
                                                148.0,
                                                40.0,
                                                MenuAction::FrontCommand(ok_cmd.clone()),
                                                true,
                                                false,
                                            );
                                        } else {
                                            right
                                                .spawn((
                                                    Node {
                                                        min_width: Val::Px(148.0),
                                                        height: Val::Px(40.0),
                                                        justify_content: JustifyContent::Center,
                                                        align_items: AlignItems::Center,
                                                        ..default()
                                                    },
                                                    menus::plaque_plate(&images, &art.btn_plaque_normal, 0.34)
                                                        .with_color(TINT_DIMMED),
                                                ))
                                                .with_children(|b| {
                                                    b.spawn((Text::new(ok_txt.clone()), fonts.heading(14.0), TextColor(theme::TEXT_MUTED)));
                                                });
                                        }
                                    } else {
                                        menus::spawn_plaque_button(
                                            right,
                                            &fonts,
                                            &art,
                                            &images,
                                            "CANCEL",
                                            132.0,
                                            40.0,
                                            MenuAction::FrontCommand(cancel_cmd.clone()),
                                            false,
                                            false,
                                        );
                                    }
                                }
                            });
                    });
                });
        });
    });

    refs.modal_root = Some(root);
    refs.last_sig = Some(sig);
}

fn spawn_rule_controls(
    pane: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    controls: &[DiscoveredRule],
) {
    for item in controls {
        let lbl = theme::strip_legacy_markup(&item.label);
        match &item.kind {
            DiscoveredRuleKind::Toggle { path, selected, command } => {
                pane.spawn((
                    theme::interactive_btn(),
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(28.0),
                        flex_shrink: 0.0,
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        padding: UiRect::horizontal(Val::Px(8.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(if *selected { STAGING_FIELD_BRONZE } else { ROW_WELL_ODD }),
                    BorderColor::all(if *selected { theme::GOLD_BRIGHT } else { ROW_BORDER_STEEL }),
                    DialogAction::ToggleRule {
                        widget_path: path.clone(),
                        command: command.clone(),
                    },
                ))
                .with_children(|r| {
                    r.spawn((
                        Text::new(lbl),
                        fonts.body(11.5),
                        TextLayout::new(Justify::Left, LineBreak::NoWrap),
                        TextColor(TEXT_IVORY),
                    ));
                    r.spawn((
                        Text::new(if *selected { "ON" } else { "OFF" }),
                        fonts.mono(10.5),
                        TextColor(if *selected { theme::GOLD_BRIGHT } else { theme::TEXT_MUTED }),
                    ));
                });
            }
            DiscoveredRuleKind::Dropdown { path, value_text, command } => {
                pane.spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(28.0),
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|r| {
                    r.spawn(Node { flex_grow: 1.0, min_width: Val::Px(0.0), overflow: Overflow::clip(), ..default() })
                        .with_children(|l| {
                            l.spawn((
                                Text::new(lbl),
                                fonts.body(11.5),
                                TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                TextColor(TEXT_IVORY),
                            ));
                        });
                    r.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(3.0),
                        flex_shrink: 0.0,
                        ..default()
                    })
                    .with_children(|ctrl| {
                        spawn_stepper_box(
                            ctrl,
                            fonts,
                            &theme::strip_legacy_markup(value_text),
                            DialogAction::CycleDropdown {
                                widget_path: path.clone(),
                                delta: -1,
                                command: command.clone(),
                            },
                            DialogAction::CycleDropdown {
                                widget_path: path.clone(),
                                delta: 1,
                                command: command.clone(),
                            },
                        );
                    });
                });
            }
            DiscoveredRuleKind::Slider { path, value, min, max, step, command } => {
                let frac = if max > min {
                    ((value - min) / (max - min)).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                pane.spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(30.0),
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|r| {
                    r.spawn(Node { width: Val::Percent(46.0), overflow: Overflow::clip(), ..default() })
                        .with_children(|l| {
                            l.spawn((
                                Text::new(lbl),
                                fonts.body(11.2),
                                TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                TextColor(TEXT_IVORY),
                            ));
                        });
                    r.spawn(Node {
                        flex_grow: 1.0,
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(4.0),
                        ..default()
                    })
                    .with_children(|ctrl| {
                        ctrl.spawn((
                            theme::interactive_btn(),
                            Node {
                                width: Val::Px(22.0),
                                height: Val::Px(22.0),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(STAGING_FIELD_STEEL),
                            BorderColor::all(theme::BRONZE_RIM),
                            DialogAction::StepSlider {
                                widget_path: path.clone(),
                                delta: -*step,
                                command: command.clone(),
                            },
                        ))
                        .with_children(|b| {
                            b.spawn((Text::new("−"), fonts.heading(13.0), TextColor(TEXT_IVORY_BRIGHT)));
                        });

                        ctrl.spawn((
                            Node {
                                flex_grow: 1.0,
                                height: Val::Px(10.0),
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(theme::BG_VOID),
                            BorderColor::all(ROW_BORDER_STEEL),
                        ))
                        .with_children(|track| {
                            track.spawn((
                                Node {
                                    width: Val::Percent(frac * 100.0),
                                    height: Val::Percent(100.0),
                                    ..default()
                                },
                                BackgroundColor(theme::GOLD_BRASS),
                            ));
                        });

                        ctrl.spawn((
                            theme::interactive_btn(),
                            Node {
                                width: Val::Px(22.0),
                                height: Val::Px(22.0),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(STAGING_FIELD_STEEL),
                            BorderColor::all(theme::BRONZE_RIM),
                            DialogAction::StepSlider {
                                widget_path: path.clone(),
                                delta: *step,
                                command: command.clone(),
                            },
                        ))
                        .with_children(|b| {
                            b.spawn((Text::new("+"), fonts.heading(13.0), TextColor(TEXT_IVORY_BRIGHT)));
                        });
                    });
                });
            }
        }
    }
}

fn spawn_stepper_box(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    text: &str,
    prev_action: DialogAction,
    next_action: DialogAction,
) {
    parent
        .spawn((
            theme::interactive_btn(),
            Node {
                width: Val::Px(22.0),
                height: Val::Px(24.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(STAGING_FIELD_STEEL),
            BorderColor::all(theme::BRONZE_RIM),
            prev_action,
        ))
        .with_children(|b| {
            b.spawn((Text::new("‹"), fonts.heading(13.5), TextColor(TEXT_IVORY_BRIGHT)));
        });
    parent
        .spawn((
            Node {
                min_width: Val::Px(78.0),
                height: Val::Px(24.0),
                padding: UiRect::horizontal(Val::Px(6.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(STAGING_FIELD_BRONZE),
            BorderColor::all(theme::BRONZE_RIM),
        ))
        .with_children(|v| {
            v.spawn((
                Text::new(text.to_string()),
                fonts.mono(10.5),
                TextLayout::new(Justify::Center, LineBreak::NoWrap),
                TextColor(TEXT_IVORY_BRIGHT),
            ));
        });
    parent
        .spawn((
            theme::interactive_btn(),
            Node {
                width: Val::Px(22.0),
                height: Val::Px(24.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(STAGING_FIELD_STEEL),
            BorderColor::all(theme::BRONZE_RIM),
            next_action,
        ))
        .with_children(|b| {
            b.spawn((Text::new("›"), fonts.heading(13.5), TextColor(TEXT_IVORY_BRIGHT)));
        });
}

#[allow(deprecated)]
pub fn handle_modern_dialog_interactions(
    mut front: ResMut<Front>,
    mut refs: ResMut<ModernDialogsRefs>,
    time: Res<Time>,
    q: Query<(&Interaction, &DialogAction), Changed<Interaction>>,
) {
    let now = time.elapsed_secs_f64();
    for (interaction, action) in &q {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match action {
            DialogAction::SelectRow { widget_path, index, param, select_cmd, double_cmd } => {
                super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                let is_double = refs.last_click.as_ref().is_some_and(|(wp, prm, t)| {
                    wp == widget_path && prm == param && now - *t < 0.45
                });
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
                front.ui.focus_editbox(path);
            }
            DialogAction::ToggleRule { widget_path, command } => {
                super::play_ui_sound(&mut front, super::UI_SFX_TOGGLE);
                toggle_rule_widget(&mut front.ui, widget_path);
                if let Some(cmd) = command
                    && !cmd.is_empty()
                {
                    front.queued_widget_commands.push((widget_path.clone(), cmd.clone()));
                }
            }
            DialogAction::CycleDropdown { widget_path, delta, command } => {
                super::play_ui_sound(&mut front, super::UI_SFX_DROPDOWN);
                let lb = format!("{widget_path}/Listbox");
                let len = front.ui.listbox_entries(&lb).len();
                if len > 0 {
                    let cur = front.ui.listbox_selected(&lb).unwrap_or(0) as i32;
                    let next = (cur + *delta).rem_euclid(len as i32) as usize;
                    front.ui.dropdown_select(widget_path, next);
                    front.ui.layout();
                    if let Some(cmd) = command
                        && !cmd.is_empty()
                    {
                        front.queued_widget_commands.push((widget_path.clone(), cmd.clone()));
                    }
                }
            }
            DialogAction::StepSlider { widget_path, delta, command } => {
                super::play_ui_sound(&mut front, super::UI_SFX_SLIDER);
                if let Some(s) = front.ui.widget(widget_path).and_then(|w| w.slider()) {
                    let next = (s.value + *delta).clamp(s.min, s.max);
                    front.ui.slider_set_value(widget_path, next, true);
                    if let Some(cmd) = command
                        && !cmd.is_empty()
                    {
                        front.queued_widget_commands.push((widget_path.clone(), cmd.clone()));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_modal_size_clamps_gracefully_for_small_and_large_viewports() {
        assert_eq!(compute_modal_size(1920.0, 1080.0, 1140.0, 700.0), (1140.0, 700.0));
        let (w, h) = compute_modal_size(1024.0, 720.0, 1140.0, 700.0);
        assert!(w <= 1024.0 * 0.94 + 0.1);
        assert!(h <= 720.0 * 0.90 + 0.1);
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
    fn dialog_footer_places_confirm_left_of_cancel() {
        assert_eq!(DIALOG_CONFIRM_CANCEL_ORDER, ["CONFIRM", "CANCEL"]);
    }
}
