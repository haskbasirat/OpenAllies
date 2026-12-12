//! The staging input is delivered after the session pump. A roster refresh
//! in the same frame as a click must not consume that click.
use aa_ui::fs::DataRoot;
use aa_ui::layout::Screen;
use aa_ui::staging::{LaunchType, Occupant, Staging, StagingState, placeholder_state};
use aa_ui::state::widget_flag as wf;
use aa_ui::ui::{MouseButton, Ui, UiEvent};

const ROWS: &str = "Root/StagingMenu/WorldParamsPanel/Slots/ItemPanel";

#[test]
fn network_version_is_available_without_reopening_the_archive() {
    let ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1280, height: 720 });
    let value = |id| aa_ui::node::unquote(ui.avars.get(id).unwrap());
    let expected = if aa_rules::runtime::historical() { "1.0.5.0" } else { "1.0.5.16" };
    assert_eq!(value("Version"), expected);
    assert_eq!(value("ApplicationIDS"), "A&A");
}

fn lobby(host: bool, screen: Screen) -> (Ui, Staging, StagingState) {
    let mut ui = Ui::new(DataRoot::workspace_default(), screen);
    let mut state = placeholder_state();
    state.networked = true;
    state.local_is_host = host;
    state.launch_type = LaunchType::RandomMap;
    state.players = (2, 4);
    for team in &mut state.teams {
        team.kingdoms.truncate(2);
        for k in &mut team.kingdoms {
            k.fixed_nation = None;
            k.fixed_faction = None;
            k.nation = None;
            k.faction = None;
        }
    }
    for (team, on_host) in state.teams.iter_mut().zip([true, false]) {
        let local = host == on_host;
        team.kingdoms[0].occupant = Occupant::Human {
            name: if on_host { "Host".into() } else { "Guest".into() },
            local, on_host, ready: false, ping_ms: 0, download: None, swap_from: false, swap_to: false,
        };
        team.kingdoms[1].occupant = Occupant::Ai { name: "Computer".into(), client: "Owner".into(), sai: None, local };
    }
    let staging = Staging::show(&mut ui, state.clone());
    ui.take_events();
    (ui, staging, state)
}

fn click(ui: &mut Ui, path: &str) {
    // The flag is on the left of the nation dropdown. Its popup is wider
    // than the flag, so the center of the *popup* is under the general.
    let target = if path.ends_with("/Nation") { format!("{path}/SelectedItem") } else { path.to_owned() };
    let rect = ui.widget(&target).unwrap().root.outer.rect;
    let (x, y) = ((rect.l + rect.r) / 2., (rect.t + rect.b) / 2.);
    assert_eq!(ui.pick(x, y).as_deref(), Some(path));
    ui.mouse_down(x, y, MouseButton::Left);
    ui.mouse_up(x, y, MouseButton::Left);
}

#[test]
fn prepared_staging_matches_cold_roster_and_guest_hit_targets() {
    use aa_ui::staging::PreparedStaging;
    let screen = Screen { width: 1280, height: 720 };
    let (mut cold, cold_staging, state) = lobby(false, screen);
    let mut ui = Ui::new(DataRoot::workspace_default(), screen);
    let loader = ui.widget_loader();
    let prepared = std::thread::spawn(move || PreparedStaging::load(loader, |loader| {
        let art = loader.take_prepared_art();
        assert!(!art.is_empty());
        assert!(art.iter().all(|(path, _, _)| !path.contains("%s")));
    })).join().unwrap();
    let staging = Staging::show_prepared(&mut ui, state.clone(), Some(prepared));
    assert_eq!(staging.selected_slot(), cold_staging.selected_slot());
    assert!(ui.draw_list() == cold.draw_list());
    let path = format!("{ROWS}/PlayerSlot#2/Nation");
    click(&mut ui, &path);
    click(&mut cold, &path);
    assert_ne!(ui.widget(&path).unwrap().flags & wf::DROPDOWN_OPEN, 0);
    assert!(ui.draw_list() == cold.draw_list());

    // A size change while preparing should fall back to the current layout.
    let old_size = PreparedStaging::load(ui.widget_loader(), |_| {});
    let resized = Screen { width: 1440, height: 900 };
    ui.set_screen(resized);
    Staging::show_prepared(&mut ui, state, Some(old_size));
    let (mut reference, _, _) = lobby(false, resized);
    assert!(ui.draw_list() == reference.draw_list());
    click(&mut ui, &path);
}

#[test]
fn guest_country_and_general_clicks_survive_a_roster_update() {
    let (mut ui, mut staging, mut state) = lobby(false, Screen { width: 1280, height: 720 });
    let row = format!("{ROWS}/PlayerSlot#2");
    for (control, param) in [("Nation", "usa"), ("Faction", "nimitz")] {
        let path = format!("{row}/{control}");
        click(&mut ui, &path);
        // A remote country update must leave the local dropdown open.
        state.teams[0].kingdoms[0].nation = Some(if control == "Nation" { "ger" } else { "rus" }.into());
        staging.set_state(&mut ui, state.clone());
        assert_ne!(ui.widget(&path).unwrap().flags & wf::DROPDOWN_OPEN, 0);
        let list = format!("{path}/Listbox");
        let index = ui.listbox_entries(&list).iter().position(|e| e.param == param).unwrap();
        let item = if index == 0 { "ItemLook".into() } else { format!("ItemLook#{index}") };
        click(&mut ui, &format!("{list}/{item}"));
        // Force a full rebuild before the frame dispatches our click.
        state.observers.push(state.teams[0].kingdoms[0].occupant.clone());
        staging.set_state(&mut ui, state.clone());
        let events = ui.take_events();
        assert!(events.iter().any(|e| matches!(e, UiEvent::Select { widget, param: id, .. }
            if widget == &path && id == param)), "{events:?}");
        state.observers.pop();
        // The server has now accepted our choice.
        let k = &mut state.teams[1].kingdoms[0];
        if control == "Nation" {
            k.nation = Some(param.into());
        } else {
            k.faction = Some(param.into());
        }
        staging.set_state(&mut ui, state.clone());
        assert_eq!(ui.listbox_selected(&list), Some(index));
    }
}

#[test]
fn host_nation_arrow_and_owned_ai_flag_open_country_choices() {
    let (mut ui, _, _) = lobby(true, Screen { width: 1280, height: 720 });
    for suffix in ["", "#1"] {
        let path = format!("{ROWS}/PlayerSlot{suffix}/Nation");
        // The visible 18-unit arrow is immediately to the right of the flag.
        if suffix.is_empty() {
            let rect = ui.widget(&format!("{path}/SelectedItem")).unwrap().root.outer.rect;
            let (x, y) = (rect.r + 9. * ui.geo().sx, (rect.t + rect.b) / 2.);
            assert_eq!(ui.pick(x, y).as_deref(), Some(path.as_str()));
            ui.mouse_down(x, y, MouseButton::Left);
            ui.mouse_up(x, y, MouseButton::Left);
        } else {
            click(&mut ui, &path);
        }
        assert_ne!(ui.widget(&path).unwrap().flags & wf::DROPDOWN_OPEN, 0);
        assert_eq!(ui.listbox_entries(&format!("{path}/Listbox")).len(), 6);
        ui.dropdown_close(&path);
    }
}

#[test]
fn country_controls_match_lan_authority_and_map_locks() {
    for host in [false, true] {
        let (mut ui, mut staging, mut state) = lobby(host, Screen { width: 1440, height: 900 });
        for (suffix, local) in [("", host), ("#1", host), ("#2", !host), ("#3", !host)] {
            let path = format!("{ROWS}/PlayerSlot{suffix}/Nation");
            assert_ne!(ui.widget(&path).unwrap().flags & wf::SHOWN, 0);
            assert_eq!(ui.widget(&path).unwrap().flags & wf::ENABLED != 0, host || local);
        }
        let path = format!("{ROWS}/PlayerSlot#2/Nation");
        state.countdown = true;
        staging.set_state(&mut ui, state.clone());
        assert_eq!(ui.widget(&path).unwrap().flags & wf::ENABLED, 0);
        state.countdown = false;
        state.teams[1].kingdoms[0].fixed_nation = Some("ger".into());
        staging.set_state(&mut ui, state);
        assert_eq!(ui.widget(&path).unwrap().flags & wf::SHOWN, 0);
    }
}

#[test]
fn team_format_updates_when_custom_layout_replaces_another() {
    let (mut ui, mut staging, mut state) = lobby(true, Screen { width: 1280, height: 720 });
    let list = "Root/StagingMenu/InfoPanel/TeamFormatDropdown/Listbox";
    for layout in ["2v1", "1v2"] {
        state.team_formats = vec![(layout.into(), layout.into())];
        state.team_format = Some(layout.into());
        staging.set_state(&mut ui, state.clone());
        let index = ui.listbox_selected(list).unwrap();
        assert_eq!(ui.listbox_entries(list)[index].param, layout);
    }
}

#[test]
fn staging_chat_rows_and_icons_fit_between_the_frame_and_entry_bar() {
    use aa_ui::draw::DrawKind;
    const CHAT: &str = "Root/StagingMenu/StagingChatPanel";
    for screen in [Screen { width: 1280, height: 720 }, Screen { width: 1920, height: 1080 }] {
        let (mut ui, _, _) = lobby(true, screen);
        let people = format!("{CHAT}/PlayersListBoxPanel/PlayersListbox");
        let log = format!("{CHAT}/MessageLogPanel/MessageLog");
        ui.listbox_add(&people, "Guest", "2");
        let vars = ui.uvars.clone();
        for line in ["Guest has joined the game", "Guest: hello", "Game starting"] {
            ui.messages.send(&vars, "GENERIC_EVENT", line, None).unwrap();
        }
        ui.update(100);
        let first_y = ui.widget(&format!("{people}/ItemLook")).unwrap().root.outer.rect.t;
        let bar_y = ui.widget(&format!("{log}Separation")).unwrap().root.outer.rect.t;
        let panel = ui.widget(&format!("{log}/ItemPanel")).unwrap();
        let rect = panel.root.outer.rect;
        assert!((rect.t - first_y).abs() < 0.1, "expected y={first_y}, got {rect:?}");
        assert!(rect.b <= bar_y + 0.1, "panel {rect:?} extends past the bar at y={bar_y}");
        let mut bottom = first_y;
        assert_eq!(panel.children.len(), 3);
        for row in &panel.children {
            let r = row.root.outer.rect;
            assert!(r.t >= bottom - 0.1 && r.b > r.t);
            bottom = r.b;
            let decal = row.child("MessageWidgetButton").unwrap().child("MessageWidgetButtonDecal").unwrap();
            let icon = decal.root.outer.rect;
            assert!((icon.b - icon.t - decal.root.outer.raw[3] * ui.geo().sy).abs() < 0.1, "cropped icon {icon:?}");
        }
        // After overflowing the log the newest message must remain in view
        // and older entries must be clipped to the same content area.
        for pass in 0..2 {
            if pass == 1 {
                for n in 0..20 {
                    ui.messages.send(&vars, "GENERIC_EVENT", &format!("Message {n}"), None).unwrap();
                }
                ui.update(200);
            }
            let (mut icons, mut lines) = (0, Vec::new());
            let draw = ui.draw_list();
            for cmd in draw.commands.iter().filter(|cmd| cmd.widget.starts_with(&format!("{log}/ItemPanel/"))) {
                let r = match &cmd.kind {
                    DrawKind::Text(t) => {
                        lines.push(t.text.as_str());
                        assert!(t.glyphs.iter().all(|g| g.rect.t >= first_y.floor() && g.rect.b <= bar_y.ceil()));
                        t.rect
                    }
                    DrawKind::Quad(q) if cmd.widget.ends_with("/MessageWidgetButtonDecal") => {
                        icons += 1;
                        q.rect
                    }
                    _ => continue,
                };
                assert!(r.t >= first_y - 0.1 && r.b <= bar_y + 0.6, "outside chat area {first_y}..{bar_y}: {r:?}");
            }
            assert!(icons >= 3, "{icons} message icons");
            assert_eq!(lines.last().copied(), Some(if pass == 0 { "Game starting" } else { "Message 19" }));
        }
    }
}
