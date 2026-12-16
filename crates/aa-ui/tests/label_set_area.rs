//! Native `TGC_LabelVE::Update` (`0x5E3910`) + `KKC_RScreenText::SetArea`
//! (`0x7311A0`) translation vs rebuild parity tests at `1600x900`.
//!
//! When an activated label builds text at its initial layout rect (`y = 0` in a
//! viewport) and `Viewport::Place` (`0x5ED1C0`) subsequently shifts the row,
//! `0x7311A0` translates existing glyph quads rigidly by `(rint(new) - rint(old))`
//! whenever the rounded pixel width and height (`ftol(v + 0.5)`) are unchanged,
//! and rebuilds at `floor(new)` when the rounded dimensions or clip change.

use aa_ui::controls::ListCallback;
use aa_ui::draw::{DrawKind, DrawList, Text};
use aa_ui::fs::DataRoot;
use aa_ui::layout::Screen;
use aa_ui::screens;
use aa_ui::staging::{Staging, placeholder_state};
use aa_ui::ui::Ui;
use aa_ui::widget::{Widget, WidgetClass as C};

fn w(class: C, name: &str) -> Widget {
    Widget::new(class, name, false)
}

fn load_against(ui: &mut Ui, item: &mut Widget, parent_node: &str) {
    let node = ui.store.node(parent_node).unwrap_or_else(|e| panic!("{parent_node}: {e}"));
    let root = std::sync::Arc::new(node);
    let strings = &ui.strings;
    item.load(&mut ui.store, Some((&root, &root)), Some(10), &|v| strings.resolve(v));
}

fn find_text<'a>(dl: &'a DrawList, text: &str) -> &'a Text {
    dl.commands
        .iter()
        .find_map(|c| match &c.kind {
            DrawKind::Text(t) if t.text == text => Some(t),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing drawn text {text:?}"))
}

fn label_origin_y(t: &Text) -> i32 {
    t.clip.expect("label clip").t as i32
}

fn glyph_top_y(t: &Text) -> f32 {
    t.glyphs.first().expect("at least one glyph").rect.t
}

#[test]
fn random_map_dialog_1600x900_matches_native_set_area_y_rounding() {
    let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1600, height: 900 });
    let dialog = "/UI/Shared/random_map_dialog.tgi:RandomMapDialog";
    let mut d = Widget::new(C::TopLevel, dialog, true);
    let mut tp = w(C::Panel, "TerrainsSlidersPanel");
    tp.add_child(Widget::composite(C::Viewport, "TerrainsSliders", false));
    d.add_child(tp);
    let mut rp = w(C::Panel, "WorldRulesPanel");
    rp.add_child(Widget::composite(C::Viewport, "WorldRulesViewport", false));
    d.add_child(rp);
    screens::show(&mut ui, d);

    // 1. TerrainsSliders: 6 rows added via viewport_add, then text set (mirrors dialogs.rs).
    let tvp = "Root/RandomMapDialog/TerrainsSlidersPanel/TerrainsSliders";
    let terrains = ["Grass", "Grass (Dry)", "Dirt", "Forest", "Mountain", "Water (Ocean)"];
    let mut tags = Vec::new();
    for (i, _) in terrains.iter().enumerate() {
        let mut item = w(C::Panel, "Slider");
        item.add_child(w(C::Label, "NameLabel"));
        item.add_child(Widget::composite(C::SliderAdvanced, "RangeSlider", false));
        load_against(&mut ui, &mut item, &format!("{dialog}/TerrainsSlidersPanel/TerrainsSliders/ItemPanel"));
        let tag = 8000 + i as u64;
        item.tag = tag;
        ui.viewport_add(tvp, item);
        tags.push(tag);
    }
    ui.layout();
    for (name, tag) in terrains.iter().zip(tags) {
        let p = ui.find_tag(tag).unwrap();
        let rel = p.strip_prefix("Root/").unwrap();
        ui.set_label(&format!("{rel}/NameLabel"), name);
    }
    ui.viewport_refresh(tvp);

    // 2. WorldRulesViewport (single column): 5 rows (bool, enum, fixed, fixed, enum).
    let rvp = "Root/RandomMapDialog/WorldRulesPanel/WorldRulesViewport";
    let rule_parent = format!("{dialog}/WorldRulesPanel");
    let specs = [
        ("WorldRuleBool", "City Control %", None),
        ("WorldRuleEnum", "Fog of War", Some(("enum", "Explored"))),
        ("WorldRuleFixed", "Money", Some(("edit", "500"))),
        ("WorldRuleFixed", "Starting Experience", Some(("edit", "200"))),
        ("WorldRuleEnum", "Time of Day", Some(("enum", "Default"))),
    ];
    let mut rows = Vec::new();
    for (i, (cls, _, _)) in specs.iter().enumerate() {
        let mut item = w(C::Panel, cls);
        item.add_child(w(C::Label, "Name"));
        match *cls {
            "WorldRuleBool" => item.add_child(Widget::toggle_button("Checkbox", false, "")),
            "WorldRuleFixed" => item.add_child(Widget::composite(C::Editbox, "Editbox", false)),
            "WorldRuleEnum" => item.add_child(Widget::composite(C::DropDown, "Dropdown", false)),
            _ => unreachable!(),
        };
        load_against(&mut ui, &mut item, &rule_parent);
        item.tag = 7000 + i as u64;
        rows.push(item);
    }
    ui.viewport_fill_rows(rvp, rows);
    for (i, (_, label, val)) in specs.iter().enumerate() {
        let p = ui.find_tag(7000 + i as u64).unwrap();
        let rel = p.strip_prefix("Root/").unwrap();
        ui.set_label(&format!("{rel}/Name"), label);
        match val {
            Some(("edit", s)) => ui.editbox_set_text(&format!("{p}/Editbox"), s),
            Some(("enum", s)) => {
                let dd = format!("{p}/Dropdown");
                let lb = format!("{dd}/Listbox");
                ui.listbox_clear(&lb);
                ui.listbox_add(&lb, s, s);
                ui.dropdown_select_laid_out(&dd, 0);
            }
            _ => {}
        }
    }

    let dl = ui.draw_list();

    // TerrainsSliders: rows 0, 2, 3, 5 preserve rounded height 29 and translate
    // rigidly (+0, +59, +88, +147 from 157); rows 1 and 4 grow to height 30 and
    // rebuild at floor(rect.t).
    let expected_terrains = [
        ("Grass", 157, 0),
        ("Grass (Dry)", 186, 0),
        ("Dirt", 216, 1),
        ("Forest", 245, 1),
        ("Mountain", 274, 0),
        ("Water (Ocean)", 304, 1),
    ];
    for (name, expected_y, expected_shift_vs_floor) in expected_terrains {
        let t = find_text(&dl, name);
        let floor_y = t.rect.t.floor() as i32;
        assert_eq!(label_origin_y(t), expected_y, "{name}: rect={:?} clip={:?}", t.rect, t.clip);
        assert_eq!(label_origin_y(t) - floor_y, expected_shift_vs_floor, "{name}: shift vs floor");
        let g0 = glyph_top_y(t);
        assert!((g0 - expected_y as f32).abs() <= 4.0, "{name}: glyph y={g0} expected near {expected_y}");
    }

    // WorldRulesViewport: Name labels all drop from height 36 to 35 -> rebuild at floor.
    // Editbox row 2 ("500") drops from height 26 to 25 -> rebuild at floor 597;
    // Editbox row 3 ("200") keeps height 26 -> translates +106 from 527 to 633 (+1 vs floor 632).
    // Dropdown row 1 ("Explored") keeps height 20 -> translates +35 from 525 to 560 (+0 vs floor 560);
    // Dropdown row 4 ("Default") keeps height 20 -> translates +141 from 525 to 666 (+1 vs floor 665).
    let expected_rules = [
        ("City Control %", 521, 0),
        ("Fog of War", 556, 0),
        ("Money", 591, 0),
        ("Starting Experience", 626, 0),
        ("Time of Day", 662, 0),
        ("Explored", 560, 0),
        ("500", 597, 0),
        ("200", 633, 1),
        ("Default", 666, 1),
    ];
    for (name, expected_y, expected_shift_vs_floor) in expected_rules {
        let t = find_text(&dl, name);
        let floor_y = t.rect.t.floor() as i32;
        assert_eq!(label_origin_y(t), expected_y, "{name}: rect={:?} clip={:?}", t.rect, t.clip);
        assert_eq!(label_origin_y(t) - floor_y, expected_shift_vs_floor, "{name}: shift vs floor");
    }
}

#[test]
fn scenario_map_dialog_two_column_rules_stay_at_native_floor_1600x900() {
    let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1600, height: 900 });
    let dialog = "UI/Shared/staging_file_dialog.tgi:StagingFileDialog";
    let mut d = Widget::new(C::TopLevel, dialog, true);
    let mut rp = w(C::Panel, "WorldRulesPanel");
    rp.add_child(Widget::composite(C::Viewport, "WorldRulesViewport", false));
    d.add_child(rp);
    screens::show(&mut ui, d);

    let rvp = "Root/StagingFileDialog/WorldRulesPanel/WorldRulesViewport";
    let rule_parent = format!("{dialog}/WorldRulesPanel");
    let specs = [
        ("WorldRuleBool", "City Control %", None),
        ("WorldRuleEnum", "Fog of War", Some(("enum", "Explored"))),
        ("WorldRuleFixed", "Money", Some(("edit", "500"))),
        ("WorldRuleEnum", "Time of Day", Some(("enum", "Default"))),
        ("WorldRuleFixed", "Starting Experience", Some(("edit", "200"))),
        ("WorldRuleEnum", "Supply", Some(("enum", "Normal"))),
    ];
    let mut rows: Vec<Widget> = Vec::new();
    for (i, (cls, _, _)) in specs.iter().enumerate() {
        let mut item = w(C::Panel, cls);
        item.add_child(w(C::Label, "Name"));
        match *cls {
            "WorldRuleBool" => item.add_child(Widget::toggle_button("Checkbox", false, "")),
            "WorldRuleFixed" => item.add_child(Widget::composite(C::Editbox, "Editbox", false)),
            "WorldRuleEnum" => item.add_child(Widget::composite(C::DropDown, "Dropdown", false)),
            _ => unreachable!(),
        };
        load_against(&mut ui, &mut item, &rule_parent);
        item.tag = 7000 + i as u64;
        if i % 2 == 0 {
            let mut slot = w(C::Panel, "WorldRuleSlot");
            slot.add_child(w(C::Panel, "Left"));
            slot.add_child(w(C::Panel, "Right"));
            load_against(&mut ui, &mut slot, &rule_parent);
            rows.push(slot);
        }
        let half = if i % 2 == 0 { "Left" } else { "Right" };
        rows.last_mut().unwrap().child_mut(half).unwrap().add_child(item);
    }
    ui.viewport_fill_rows(rvp, rows);
    for (i, (_, label, val)) in specs.iter().enumerate() {
        let p = ui.find_tag(7000 + i as u64).unwrap();
        let rel = p.strip_prefix("Root/").unwrap();
        ui.set_label(&format!("{rel}/Name"), label);
        match val {
            Some(("edit", s)) => ui.editbox_set_text(&format!("{p}/Editbox"), s),
            Some(("enum", s)) => {
                let dd = format!("{p}/Dropdown");
                let lb = format!("{dd}/Listbox");
                ui.listbox_clear(&lb);
                ui.listbox_add(&lb, s, s);
                ui.dropdown_select_laid_out(&dd, 0);
            }
            _ => {}
        }
    }

    let dl = ui.draw_list();
    for (_, label, val) in specs {
        let t = find_text(&dl, label);
        assert_eq!(label_origin_y(t), t.rect.t.floor() as i32, "scenario {label} must stay at floor");
        if let Some((_, s)) = val {
            let vt = find_text(&dl, s);
            assert_eq!(label_origin_y(vt), vt.rect.t.floor() as i32, "scenario value {s} must stay at floor");
        }
    }
}

#[test]
fn custom_staging_1600x900_has_zero_label_y_regression() {
    let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1600, height: 900 });
    // Standard Custom Battle staging (`03-custom-staging.png`): editable slots
    // with dropdowns (`fixed_faction = None`, `fixed_nation = None`).
    let mut state = placeholder_state();
    for team in &mut state.teams {
        for k in &mut team.kingdoms {
            k.fixed_faction = None;
            k.fixed_nation = None;
        }
    }
    let _st = Staging::show(&mut ui, state);
    let dl = ui.draw_list();
    let mut checked = 0;
    for cmd in &dl.commands {
        if let DrawKind::Text(t) = &cmd.kind {
            if cmd.widget.contains("/Slots/ItemPanel/") {
                assert_eq!(
                    label_origin_y(t),
                    t.rect.t.floor() as i32,
                    "staging slot label {} ({:?}) shifted from floor: rect={:?} clip={:?}",
                    cmd.widget,
                    t.text,
                    t.rect,
                    t.clip,
                );
                checked += 1;
            }
        }
    }
    assert!(checked >= 8, "expected staging slot labels, found {checked}");
}

#[test]
fn listbox_and_pooled_viewport_clear_reset_label_state() {
    let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1600, height: 900 });
    let dialog = "/UI/Shared/random_map_dialog.tgi:RandomMapDialog";
    let mut d = Widget::new(C::TopLevel, dialog, true);
    let mut sp = w(C::Panel, "SelectPanel");
    let mut lb = Widget::composite(C::Listbox, "SelectListBox", false);
    if let Some(l) = lb.listbox_mut() {
        l.on_select = ListCallback::Command("Select \"%s\"".into());
    }
    sp.add_child(lb);
    d.add_child(sp);
    screens::show(&mut ui, d);

    let lbp = "Root/RandomMapDialog/SelectPanel/SelectListBox";
    for name in ["Alpha", "Beta", "Gamma", "Delta", "Epsilon"] {
        ui.listbox_add(lbp, name, name);
    }
    ui.update(0);
    let dl = ui.draw_list();
    for name in ["Alpha", "Beta", "Gamma", "Delta", "Epsilon"] {
        let t = find_text(&dl, name);
        assert_eq!(label_origin_y(t), t.rect.t.floor() as i32, "listbox item {name}");
    }
}
