//! Mouse and tooltip path resolution, including hidden duplicate siblings.
use aa_ui::fs::DataRoot;
use aa_ui::hud::{Hud, PlaceholderScene, PlaceholderWorld};
use aa_ui::layout::{Rect, Screen};
use aa_ui::state::widget_flag::SHOWN;
use aa_ui::ui::Ui;
use aa_ui::widget::{Widget, WidgetClass};

fn widget(class: WidgetClass, name: &str) -> Widget {
    let mut w = Widget::new(class, name, false);
    w.loaded = true;
    w.flags |= SHOWN;
    w.root.outer.rect = Rect::new(10., 10., 90., 90.);
    w
}

#[test]
fn picking_counts_hidden_and_case_variant_siblings_at_each_level() {
    use WidgetClass::{Panel, PushButton};
    let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1280, height: 720 });
    let mut row = widget(Panel, "/Row");
    row.children.push(widget(PushButton, "/Flag"));
    row.children.push(widget(PushButton, "/FLAG"));
    row.children[1].flags &= !SHOWN;
    row.children.push(widget(PushButton, "flag"));
    let mut tip = widget(Panel, "Help");
    tip.tooltip_name = "details".into();
    row.children.push(tip);
    ui.root.children.push(widget(Panel, "row"));
    ui.root.children.push(row);
    ui.root.children.push(widget(PushButton, "ToolTipGame"));
    assert_eq!(ui.pick(25., 25.).as_deref(), Some("Root/Row#1/flag#2"));
    assert_eq!(ui.pick_tooltip(25., 25.).as_deref(), Some("Root/Row#1/Help"));
    ui.root.children[1].children[3].flags |= aa_ui::press_pick::INTERCEPT_PICK;
    assert_eq!(ui.pick(25., 25.), None);
    assert_eq!(ui.pick_tooltip(25., 25.).as_deref(), Some("Root/Row#1/Help"));
    ui.root.children[1].children[3].render_threshold = ui.render_level - 1;
    assert_eq!(ui.pick_tooltip(25., 25.).as_deref(), Some("Root/Row#1/flag#2"));
    assert_eq!(ui.pick(100., 100.), None);
}

#[test]
fn modal_picking_can_reach_a_child_outside_its_parent() {
    use WidgetClass::{Label, Panel, PushButton};
    let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1280, height: 720 });
    let mut dialog = widget(Panel, "/Options");
    dialog.root.outer.rect = Rect::new(100., 100., 200., 200.);
    dialog.children.push(widget(PushButton, "Accept"));
    let mut label = widget(Label, "Hint");
    label.tooltip = "Confirm".into();
    dialog.children.push(label);
    ui.root.children.push(dialog);
    ui.root.children.push(widget(PushButton, "Outside"));
    assert_eq!(ui.pick(30., 30.).as_deref(), Some("Root/Outside"));
    ui.modal = Some("Options".into());
    assert_eq!(ui.pick(30., 30.).as_deref(), Some("Root/Options/Accept"));
    assert_eq!(ui.pick_tooltip(30., 30.).as_deref(), Some("Root/Options/Hint"));
    ui.root.children[0].flags &= !SHOWN;
    assert_eq!(ui.pick(30., 30.), None);
    assert_eq!(ui.pick_tooltip(30., 30.), None);
}

/// Diagnostic for comparing full pointer paths and timings with the same
/// HUD and grid across builds. UI setup and checksumming are outside timing.
#[test]
#[ignore = "benchmark with original HUD assets; run with --ignored --nocapture"]
fn hud_pointer_grid() {
    let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1280, height: 720 });
    ui.set_skin(Some("USA"), DataRoot::workspace_skins());
    let world = PlaceholderWorld { scene: PlaceholderScene::Recruit };
    let mut hud = Hud::show(&mut ui, &world);
    for t in [0, 1000, 2000] {
        ui.update(t);
        hud.update(&mut ui, &world);
    }
    let _ = ui.draw_list();
    let mut hits = Vec::with_capacity(80 * 45);
    let started = std::time::Instant::now();
    for y in (8..720).step_by(16) {
        for x in (8..1280).step_by(16) {
            hits.push((ui.pick(x as f32, y as f32), ui.pick_tooltip(x as f32, y as f32)));
        }
    }
    let elapsed = started.elapsed();
    let paths = aa_rules::sources::sha256(&serde_json::to_vec(&hits).unwrap());
    assert!(hits.iter().any(|(a, b)| a.is_some() && b.is_some()));
    eprintln!("{} pointer + tooltip pairs in {elapsed:?}, paths {paths}", hits.len());
}
