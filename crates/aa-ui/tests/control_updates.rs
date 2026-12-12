//! Frame traversal and callback refresh must address the same rows as picking.
use aa_ui::controls::{Control, Listbox};
use aa_ui::fs::DataRoot;
use aa_ui::layout::Screen;
use aa_ui::state::widget_flag::ACTIVE;
use aa_ui::ui::Ui;
use aa_ui::widget::{Widget, WidgetClass as C};

fn list(name: &str, active: bool) -> Widget {
    let mut w = Widget::new(C::Listbox, name, false);
    w.control = Some(Box::new(Control::Listbox(Listbox { first_dirty: 0, ..Default::default() })));
    if active { w.flags |= ACTIVE; } else { w.flags &= !ACTIVE; }
    w
}

#[test]
fn update_preserves_duplicate_indices_and_refreshes_closed_dropdown_rows() {
    let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1280, height: 720 });
    let mut row = Widget::new(C::Panel, "/ROW", false);
    row.children.push(list("/Players", false));
    row.children.push(list("players", true));
    // An opened and subsequently closed list can still be active without
    // being in the overlay. Its pending row changes must be flushed.
    let mut dropdown = Widget::new(C::DropDown, "Country", false);
    dropdown.flags |= ACTIVE;
    dropdown.children.push(list("Listbox", true));
    row.children.push(dropdown);
    ui.root.children.push(Widget::new(C::Panel, "row", false));
    ui.root.children.push(row);

    let dirty = |ui: &Ui, path: &str| ui.widget(path).unwrap().listbox().unwrap().first_dirty;
    let active = "Root/ROW#1/players#1";
    let detached = "Root/ROW#1/Country/Listbox";
    ui.update(1);
    assert_eq!(dirty(&ui, active), -1);
    assert_eq!(dirty(&ui, "Root/ROW#1/Players"), 0);
    assert_eq!(dirty(&ui, detached), -1);
    ui.update(2);
    assert_eq!(dirty(&ui, active), -1);
    ui.widget_mut(active).unwrap().listbox_mut().unwrap().first_dirty = 0;
    ui.run_queue();
    assert_eq!(dirty(&ui, active), -1);
}
