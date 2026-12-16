use aa_ui::fs::DataRoot;
use aa_ui::layout::{Precision, Screen};
use aa_ui::message_box::{self, MessageBoxRequest};
use aa_ui::options::Options;
use aa_ui::screens;
use aa_ui::staging::{self, Staging};
use aa_ui::state::widget_flag as wf;
use aa_ui::ui::{DepthMode, MouseButton, Ui};
use aa_ui::ui_controls::UiKey;
use aa_ui::widget::{Widget, WidgetClass as C};

fn make_ui(width: i32, height: i32) -> Option<Ui> {
    let data = DataRoot::workspace_default();
    if !data.root().is_dir() {
        return None;
    }
    Some(Ui::new(data, Screen { width, height }))
}

#[test]
fn idle_battle_hud_update_and_mouse_move_keep_visual_generation_stable() {
    let Some(mut ui) = make_ui(1600, 900) else { return };
    screens::game_hud(&mut ui);
    ui.update(2500);
    assert!(!ui.is_layout_dirty());

    let baseline_gen = ui.visual_generation();
    let baseline_list = ui.draw_list();
    assert_eq!(ui.visual_generation(), baseline_gen, "draw_list() must not bump generation");

    // Repeated idle frames over the world (empty space) with stationary cursor
    // and advancing clock must keep layout clean and visual_generation stable.
    ui.mouse_move(800.0, 200.0);
    let settled_gen = ui.visual_generation();
    for frame in 1..=60 {
        ui.mouse_move(800.0, 200.0);
        ui.update(2500 + frame * 16);
        assert!(!ui.is_layout_dirty(), "idle frame {frame} dirtied layout");
        assert_eq!(ui.visual_generation(), settled_gen, "idle frame {frame} bumped visual_generation");
        assert!(!ui.layout_if_dirty(), "layout_if_dirty() ran on clean frame {frame}");
    }
    // Read-only queries, take_events, and idempotent layout/draw_list must not bump.
    let _ = ui.pick(800.0, 200.0);
    let _ = ui.pick_tooltip(800.0, 200.0);
    let _ = ui.over_world_5c3bc0(800, 200);
    let _ = ui.take_events();
    ui.layout();
    assert_eq!(ui.visual_generation(), settled_gen);
    assert_eq!(ui.draw_list(), baseline_list);
}

#[test]
fn hover_press_release_and_no_op_setters_track_visual_changes_precisely() {
    let Some(mut ui) = make_ui(1600, 900) else { return };
    screens::main_menu(&mut ui);
    ui.update(100);
    let g0 = ui.visual_generation();
    let list0 = ui.draw_list();

    // Moving over empty background (not over any interactive button) stays clean.
    ui.mouse_move(20.0, 20.0);
    ui.update(116);
    assert_eq!(ui.visual_generation(), g0);

    // Find SinglePlayer button center.
    let btn = ui.widget("Root/MainMenuInterface/MainMenu/MainMenuButtonSinglePlayer").unwrap().root.outer.rect;
    let (bx, by) = ((btn.l + btn.r) * 0.5, (btn.t + btn.b) * 0.5);

    // Hover enter bumps generation and updates draw_list.
    ui.mouse_move(bx, by);
    let g_hover = ui.visual_generation();
    assert_ne!(g_hover, g0, "hover enter must bump generation");
    ui.update(132);
    let list_hover = ui.draw_list();
    assert_ne!(list_hover, list0);

    // Moving slightly within the same hovered button must NOT bump generation.
    let g_hover_settled = ui.visual_generation();
    ui.mouse_move(bx + 1.0, by + 1.0);
    ui.update(148);
    assert_eq!(ui.visual_generation(), g_hover_settled, "same-widget hover motion must not bump");

    // Pressing button bumps generation.
    ui.mouse_down(bx, by, MouseButton::Left);
    let g_press = ui.visual_generation();
    assert_ne!(g_press, g_hover_settled, "mouse_down on button must bump");
    let list_press = ui.draw_list();
    assert_ne!(list_press, list_hover);

    // Releasing button bumps generation.
    ui.mouse_up(bx, by, MouseButton::Left);
    let g_release = ui.visual_generation();
    assert_ne!(g_release, g_press, "mouse_up on button must bump");

    // Hover leave bumps generation.
    ui.mouse_move(20.0, 20.0);
    let g_leave = ui.visual_generation();
    assert_ne!(g_leave, g_release, "hover leave must bump");

    // No-op set_label / set_flag / set_visible / set_screen must NOT bump.
    ui.update(164);
    let g_clean = ui.visual_generation();
    let ver = ui
        .widget_by("MainMenuLabelVersion")
        .and_then(|w| w.sub_ve.as_ref())
        .and_then(|v| match &v.kind {
            aa_ui::ve::VeKind::Label(l) => Some(l.text.clone()),
            _ => None,
        })
        .unwrap();
    assert!(ui.set_label("MainMenuLabelVersion", &ver));
    assert!(ui.set_visible("MainMenuLabelVersion", true));
    ui.set_flag("Root/MainMenuLabelVersion", 1, true);
    ui.set_screen(Screen { width: 1600, height: 900 });
    ui.set_render_level(0);
    ui.set_depth_mode(DepthMode::Layers);
    assert_eq!(ui.visual_generation(), g_clean, "no-op setters must not bump");

    // Real label text change, visibility toggle, screen resize, and skin change MUST bump.
    assert!(ui.set_label("MainMenuLabelVersion", "changed-version"));
    let g_lbl = ui.visual_generation();
    assert_ne!(g_lbl, g_clean);

    assert!(ui.set_visible("MainMenuLabelVersion", false));
    let g_vis = ui.visual_generation();
    assert_ne!(g_vis, g_lbl);

    ui.set_screen(Screen { width: 1280, height: 720 });
    let g_scr = ui.visual_generation();
    assert_ne!(g_scr, g_vis);

    ui.set_skin(Some("GER"), DataRoot::workspace_skins());
    assert_ne!(ui.visual_generation(), g_scr);
}

#[test]
fn direct_public_field_edits_and_root_mutations_are_detected() {
    let Some(mut ui) = make_ui(1600, 900) else { return };
    screens::main_menu(&mut ui);
    ui.update(100);
    let g0 = ui.visual_generation();

    // Direct render_level edit (as in letterbox hide/restore) immediately changes generation.
    ui.render_level = 0x14;
    let g_lb = ui.visual_generation();
    assert_ne!(g_lb, g0);
    assert!(ui.is_layout_dirty());
    ui.layout_if_dirty();
    assert!(!ui.is_layout_dirty());

    // Restoring render_level changes generation again so cached draw_list invalidates.
    ui.render_level = 0;
    assert_ne!(ui.visual_generation(), g_lb);
    ui.layout_if_dirty();

    // Direct depth_mode and precision edits immediately change generation.
    let g1 = ui.visual_generation();
    ui.depth_mode = DepthMode::TwoLists;
    assert_ne!(ui.visual_generation(), g1);
    ui.depth_mode = DepthMode::Layers;

    let g2 = ui.visual_generation();
    ui.precision = Precision::Pc53;
    assert_ne!(ui.visual_generation(), g2);
    ui.precision = Precision::Pc24;
    ui.layout_if_dirty();

    // Direct mutation to ui.root via with_root_mut bumps generation.
    let g3 = ui.visual_generation();
    ui.with_root_mut(|root| {
        if let Some(c) = root.children.first_mut() {
            c.flags ^= wf::TARGETED;
        }
    });
    assert_ne!(ui.visual_generation(), g3);

    // Direct mutation to ui.root visibility followed by explicit ui.layout() is caught by layout().
    ui.layout();
    let g4 = ui.visual_generation();
    ui.root.children.last_mut().unwrap().set_visible(false);
    ui.layout();
    assert_ne!(ui.visual_generation(), g4, "explicit layout() must bump when direct root edit changed SHOWN");
}

#[test]
fn editbox_caret_blink_typing_and_unfocused_idle_track_dirty_gen() {
    let Some(mut ui) = make_ui(1280, 720) else { return };
    let _st = Staging::show(&mut ui, staging::StagingState::default());
    ui.update(1000);

    // Unfocused editbox in staging stays clean across updates.
    let g_idle = ui.visual_generation();
    for t in [1100, 1500, 2000, 2600] {
        ui.update(t);
        assert_eq!(ui.visual_generation(), g_idle, "unfocused staging editbox bumped at {t}");
    }

    // Focus the chat editbox: bumps generation and turns caret on at t=3000.
    let eb = "Root/StagingMenu/StagingChatPanel/MessageLogPanel/MessageEditbox";
    ui.focus_editbox(eb);
    assert_ne!(ui.visual_generation(), g_idle);
    ui.update(3000);
    let g_on = ui.visual_generation();
    let list_on = ui.draw_list();

    // Within the first 500 ms half-period, caret stays ON and generation stays constant.
    for t in [3050, 3200, 3499] {
        ui.update(t);
        assert_eq!(ui.visual_generation(), g_on, "caret steady ON bumped at {t}");
    }

    // At 3500 ms, caret blinks OFF -> MUST bump generation and change draw_list.
    ui.update(3500);
    let g_off = ui.visual_generation();
    assert_ne!(g_off, g_on, "caret blink OFF must bump");
    assert_ne!(ui.draw_list(), list_on);

    // Within the OFF half-period, generation stays constant.
    for t in [3600, 3999] {
        ui.update(t);
        assert_eq!(ui.visual_generation(), g_off, "caret steady OFF bumped at {t}");
    }

    // At 4000 ms, caret blinks ON again -> MUST bump generation.
    ui.update(4000);
    let g_on2 = ui.visual_generation();
    assert_ne!(g_on2, g_off, "caret blink ON must bump");

    // Typing, cursor navigation, Insert mode, and Escape unfocus all bump generation.
    ui.text_input("hello");
    let g_typed = ui.visual_generation();
    assert_ne!(g_typed, g_on2);

    ui.key_down(UiKey::Left);
    let g_left = ui.visual_generation();
    assert_ne!(g_left, g_typed);

    ui.key_down(UiKey::Insert);
    let g_ins = ui.visual_generation();
    assert_ne!(g_ins, g_left);

    ui.key_down(UiKey::Escape);
    let g_unfocus = ui.visual_generation();
    assert_ne!(g_unfocus, g_ins);
    ui.update(4100);
    let g_after_unfocus = ui.visual_generation();
    ui.update(4700);
    assert_eq!(ui.visual_generation(), g_after_unfocus, "unfocused editbox must stay clean");
}

#[test]
fn message_log_fades_movers_sliders_dropdowns_and_message_box_track_dirty_gen() {
    let Some(mut ui) = make_ui(1280, 720) else { return };
    screens::game_hud(&mut ui);
    ui.update(1000);
    let g_quiet = ui.visual_generation();

    // 1. MessageLog: send message -> bump; steady before fade -> clean; fade -> bump every step; done -> clean.
    let uv = ui.uvars.clone();
    let fade_ms = ui.uvars.get_i32("UIMessageLogFadeTime").max(0) as u64;
    ui.messages.send(&uv, "BUILDING_DESTROYED", "Test message", None);
    ui.update(2000);
    let g_msg = ui.visual_generation();
    assert_ne!(g_msg, g_quiet, "new message log row must bump");

    // Before fade time elapses, no visual change.
    ui.update(2000 + fade_ms / 2);
    assert_eq!(ui.visual_generation(), g_msg, "steady message row before fade must not bump");

    // During the 1000 ms fade window, advancing time fades alpha and bumps every step.
    ui.update(2000 + fade_ms + 250);
    let g_fade1 = ui.visual_generation();
    assert_ne!(g_fade1, g_msg, "fading message row must bump");
    ui.update(2000 + fade_ms + 500);
    let g_fade2 = ui.visual_generation();
    assert_ne!(g_fade2, g_fade1, "continued message fade must bump");

    // After fade finishes (> 1000 ms), row hides and next update recycles it, then stays clean.
    ui.update(2000 + fade_ms + 1100);
    let g_hidden = ui.visual_generation();
    assert_ne!(g_hidden, g_fade2);
    ui.update(2000 + fade_ms + 1200);
    let g_recycled = ui.visual_generation();
    ui.update(2000 + fade_ms + 1300);
    assert_eq!(ui.visual_generation(), g_recycled, "idle message log after recycle must stay clean");

    // 2. Mover animation bumps while moving, then stays clean after settling.
    let panel = "Root/Game/ControlPanel";
    let start_pos = ui.raw_position(panel).unwrap();
    ui.move_widget(panel, start_pos, (start_pos.0, start_pos.1 + 10.0), 0.5);
    let t0 = ui.now_ms;
    ui.update(t0 + 100);
    let g_m1 = ui.visual_generation();
    ui.update(t0 + 250);
    let g_m2 = ui.visual_generation();
    assert_ne!(g_m2, g_m1, "active mover must bump each step");
    ui.update(t0 + 600);
    let g_m_done = ui.visual_generation();
    assert_ne!(g_m_done, g_m2, "mover completion must bump");
    ui.update(t0 + 700);
    assert_eq!(ui.visual_generation(), g_m_done, "finished mover must stay clean");

    // 3. MessageBox show / no-op text / changed text / close.
    ui.show_message_box(
        message_box::GAME,
        MessageBoxRequest { text: "Countdown 5".into(), buttons: vec![("OK".into(), "Close".into())] },
    );
    ui.update(t0 + 716);
    let g_mb = ui.visual_generation();
    assert_ne!(g_mb, g_m_done);
    ui.set_message_box_text("Countdown 5");
    assert_eq!(ui.visual_generation(), g_mb, "same message box text must not bump");
    ui.set_message_box_text("Countdown 4");
    let g_mb2 = ui.visual_generation();
    assert_ne!(g_mb2, g_mb, "changed message box text must bump");
    ui.close_message_box();
    assert_ne!(ui.visual_generation(), g_mb2, "closing message box must bump");

    // 4. Options dialog: toggle, slider, and dropdown stay clean when idle and bump on changes.
    screens::main_menu(&mut ui);
    let mut opts = Options::new(&mut ui);
    opts.video_modes = vec![(1440, 900, 32), (1024, 768, 32)];
    opts.current_mode = (1440, 900);
    opts.show(&mut ui, "");
    ui.update(10_000);
    let g_opt_idle = ui.visual_generation();
    ui.update(10_050);
    assert_eq!(ui.visual_generation(), g_opt_idle, "idle options dialog must stay clean");

    // Switch to Audio tab and test real slider value set + no-op.
    opts.command(&mut ui, "OptionsPanelSelectTab Audio").unwrap();
    ui.update(10_100);
    let g_audio_idle = ui.visual_generation();
    let slider = format!("{}/AudioPage/VolumeOptionsPanel/AudioMusicVolumeSlider", aa_ui::options::PATH);
    let cur = ui.slider_value(&slider).expect("AudioMusicVolumeSlider missing");
    assert!(!ui.slider_set_value(&slider, cur, true));
    assert_eq!(ui.visual_generation(), g_audio_idle, "same slider value must not bump");
    let next = if cur > 0.5 { 0.25 } else { 0.75 };
    assert!(ui.slider_set_value(&slider, next, true));
    assert_ne!(ui.visual_generation(), g_audio_idle, "new slider value must bump");

    // Switch to Video tab and test real dropdown open + Escape close.
    opts.command(&mut ui, "OptionsPanelSelectTab Video").unwrap();
    ui.update(10_200);
    let dd = format!("{}/VideoPage/ResolutionOptionsPanel/DropDownGraphicsPreset", aa_ui::options::PATH);
    let g_dd0 = ui.visual_generation();
    ui.dropdown_close(&dd);
    assert_eq!(ui.visual_generation(), g_dd0, "closing already-closed dropdown must not bump");
    let dd_rect = ui.widget(&dd).unwrap().root.outer.rect;
    let (dx, dy) = ((dd_rect.l + dd_rect.r) * 0.5, (dd_rect.t + dd_rect.b) * 0.5);
    ui.mouse_down(dx, dy, MouseButton::Left);
    assert!(ui.widget(&dd).unwrap().flags & wf::OPEN != 0, "dropdown should open on click");
    let g_dd_open = ui.visual_generation();
    assert_ne!(g_dd_open, g_dd0, "opening dropdown must bump");
    ui.key_down(UiKey::Escape);
    assert!(ui.widget(&dd).unwrap().flags & wf::OPEN == 0, "dropdown should close on Escape");
    assert_ne!(ui.visual_generation(), g_dd_open, "closing open dropdown must bump");

    // 5. Staging listbox: idle clean, add/select/clear bump iff changed.
    let _st = Staging::show(&mut ui, staging::StagingState::default());
    ui.update(11_000);
    let lb = "Root/StagingMenu/StagingChatPanel/PlayersListBoxPanel/PlayersListbox";
    ui.update(11_100);
    let g_lb_idle = ui.visual_generation();
    ui.update(11_200);
    assert_eq!(ui.visual_generation(), g_lb_idle, "idle populated/empty listbox must stay clean");
    let idx = ui.listbox_add(lb, "PlayerOne", "p1");
    let g_lb_add = ui.visual_generation();
    assert_ne!(g_lb_add, g_lb_idle);
    ui.update(11_300);
    let g_lb_bound = ui.visual_generation();
    ui.update(11_400);
    assert_eq!(ui.visual_generation(), g_lb_bound, "settled listbox after add must stay clean");
    assert!(ui.listbox_select(lb, idx, false));
    let g_lb_sel = ui.visual_generation();
    assert_ne!(g_lb_sel, g_lb_bound);
    // Out-of-bounds select returns false and must not bump.
    assert!(!ui.listbox_select(lb, 999, false));
    assert_eq!(ui.visual_generation(), g_lb_sel, "out-of-bounds listbox_select must not bump");
    // Single-select redundant select (when ignore_redundant_select is true) must not bump.
    let single_select_ignore = ui
        .widget(lb)
        .and_then(|w| w.listbox())
        .is_some_and(|l| !l.multiselect && l.ignore_redundant_select);
    if single_select_ignore {
        assert!(!ui.listbox_select(lb, idx, false));
        assert_eq!(ui.visual_generation(), g_lb_sel, "redundant listbox_select must not bump");
    }
    ui.listbox_clear(lb);
    let g_lb_clr = ui.visual_generation();
    assert_ne!(g_lb_clr, g_lb_sel);
    ui.listbox_clear(lb);
    assert_eq!(ui.visual_generation(), g_lb_clr, "clearing already-empty listbox must not bump");
}

#[test]
fn synthetic_viewport_and_slider_range_without_assets() {
    // Runs even if workspace game data is absent.
    let mut ui = Ui::new(DataRoot::new(""), Screen { width: 1024, height: 768 });
    let mut panel = Widget::new(C::Panel, "Panel", false);
    let mut s = Widget::composite(C::Slider, "Volume", false);
    s.root.outer.raw = [10.0, 10.0, 200.0, 20.0];
    s.root.outer.flags = 0x300;
    panel.add_child(s);
    ui.connect(panel);
    ui.update(100);
    let g0 = ui.visual_generation();
    ui.update(200);
    assert_eq!(ui.visual_generation(), g0);

    // Changing slider max (even without clamping value) moves grip -> must bump.
    ui.slider_set_range("Root/Panel/Volume", 0.0, 10.0);
    let g1 = ui.visual_generation();
    assert_ne!(g1, g0);
    // Setting identical range again -> must NOT bump.
    ui.slider_set_range("Root/Panel/Volume", 0.0, 10.0);
    assert_eq!(ui.visual_generation(), g1);

    // Explicit mark_dirty always bumps.
    ui.mark_dirty();
    assert_ne!(ui.visual_generation(), g1);
}
