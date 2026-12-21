//! Exercise the same widget tree as the native launcher without opening a
//! game, making network requests, or writing to a player's installation.
use super::*;
use crate::cli::ScreenshotArgs;
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};

fn create(demo: bool) -> (egui::Context, LauncherApp) {
    create_on_page(demo, Page::Play)
}

fn create_on_page(demo: bool, page: Page) -> (egui::Context, LauncherApp) {
    let ctx = egui::Context::default();
    let mut app = LauncherApp::create(
        &ctx,
        GuiLaunchOptions {
            initial_page: Some(page),
            install_dir: Some(std::env::temp_dir().join("oa-launcher-inert-snapshot")),
            screenshot: Some(ScreenshotArgs {
                output_path: PathBuf::new(),
                width: 1160.,
                height: 760.,
                demo_update: demo,
            }),
            ..Default::default()
        },
    );
    app.screenshot = None;
    app.last_poll = Instant::now();
    app.game_bin = Some(PathBuf::from("game"));
    app.game_root = Some(PathBuf::from("root"));
    app.refresh_play_status();
    (ctx, app)
}

fn frame(
    app: &mut LauncherApp,
    ctx: &egui::Context,
    size: Vec2,
    events: Vec<Event>,
) -> Vec<String> {
    let output = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..Default::default()
        },
        |ctx| app.render(ctx),
    );
    fn collect(shape: egui::Shape, labels: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => labels.push(t.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, labels)
                }
            }
            _ => (),
        }
    }
    let mut labels = Vec::new();
    for entry in output.shapes {
        collect(entry.shape, &mut labels);
    }
    labels
}

fn click(app: &mut LauncherApp, ctx: &egui::Context, x: f32, y: f32) {
    let size = vec2(1160., 760.);
    let pos = pos2(x, y);
    frame(app, ctx, size, vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(
            app,
            ctx,
            size,
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }],
        );
    }
}

#[test]
fn menu_navigation_and_automatic_update_toggle_are_interactive() {
    let (ctx, mut app) = create(false);
    let labels = frame(&mut app, &ctx, vec2(1160., 760.), vec![]);
    assert!(labels.iter().any(|s| s == "Play"));
    assert!(!labels.join(" ").contains("16.1"));
    click(&mut app, &ctx, 586., 41.);
    assert_eq!(app.page, Page::Online);
    click(&mut app, &ctx, 38., 719.);
    assert_eq!(app.page, Page::Settings);
    let before = app.settings.check_updates;
    click(&mut app, &ctx, 1038., 497.);
    assert_ne!(app.settings.check_updates, before);
    click(&mut app, &ctx, 38., 235.);
    assert_eq!(app.page, Page::Files);
    click(&mut app, &ctx, 38., 121.);
    assert_eq!(app.page, Page::Play);
    click(&mut app, &ctx, 751., 41.);
    assert_eq!(app.page, Page::Editor);
    click(&mut app, &ctx, 926., 41.);
    assert_eq!(app.page, Page::Updates);
    click(&mut app, &ctx, 980., 41.);
    assert_eq!(app.page, Page::Profile);
    for size in [vec2(720., 510.), vec2(1160., 760.)] {
        let labels = frame(&mut app, &ctx, size, vec![]);
        assert!(labels.iter().any(|s| s == "Campaign progress"));
        assert!(labels.iter().any(|s| s == "Recent sessions"));
    }
}

#[test]
fn update_notice_leads_to_review_before_any_installation() {
    let (ctx, mut app) = create(true);
    for size in [vec2(720., 510.), vec2(1160., 760.)] {
        let labels = frame(&mut app, &ctx, size, vec![]);
        for label in ["New update available", "Update", "Play installed version"] {
            assert!(labels.iter().any(|x| x == label), "{labels:?}");
        }
    }
    click(&mut app, &ctx, 220., 398.);
    assert_eq!(app.page, Page::Updates);
    let labels = frame(&mut app, &ctx, vec2(1160., 760.), vec![]);
    assert!(labels.iter().any(|x| x == "Update & restart"));
    assert!(!app.update_downloading);
}

#[test]
fn offline_and_unsigned_releases_do_not_authorize_downloads() {
    let (ctx, mut app) = create(false);
    app.update_outcome = Some(UpdateOutcome::Failed("offline".into()));
    let home = frame(&mut app, &ctx, vec2(1160., 760.), vec![]);
    assert!(home.iter().any(|s| s == "Play"));
    assert!(!home.iter().any(|s| s == "Up to date"));
    app.announcement = Some(releases::Announcement(CURRENT_BUILD + 1));
    app.navigate(Page::Updates);
    let labels = frame(&mut app, &ctx, vec2(1160., 760.), vec![]);
    assert!(labels.iter().any(|s| s == "View release"));
    assert!(!labels.iter().any(|s| s == "Update & restart"));
    assert!(app.available_update().is_none());
}

/// Run only on an isolated copy with its own profile and UI script that exits.
/// This tests a real game process with the production button and settings.
#[test]
#[ignore = "requires OA_TEST_INSTALL, OA_PROFILE_DIR, AA_UI_SCRIPT, and the paired game"]
fn play_opens_the_installed_game() {
    let install =
        PathBuf::from(std::env::var_os("OA_TEST_INSTALL").expect("isolated test directory"));
    let profile = PathBuf::from(std::env::var_os("OA_PROFILE_DIR").expect("test profile"));
    let script = PathBuf::from(std::env::var_os("AA_UI_SCRIPT").expect("test script"));
    assert!(profile.is_dir() && profile.starts_with(&install));
    assert!(script.is_file() && script.starts_with(&install));
    let (ctx, mut app) = create(false);
    app.install_dir = install.clone();
    app.screenshot_mode = false;
    app.settings = LauncherSettings::load(&install);
    app.refresh_install_state();
    assert!(app.game_root.is_some());
    assert_eq!(
        app.game_bin,
        Some(install.join(crate::runtime::game_binary_name()))
    );
    frame(&mut app, &ctx, vec2(1160., 760.), vec![]);
    click(&mut app, &ctx, 220., 398.);
    assert_eq!(app.tracked_children.len(), 1, "{:?}", app.play_error);
    let mut game = app.tracked_children.pop().unwrap();
    for _ in 0..600 {
        if let Some(status) = game.try_wait().unwrap() {
            assert!(status.success(), "{status:?}");
            assert!(install.join("game.png").is_file(), "no game screenshot");
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
    let _ = game.kill();
    let _ = game.wait();
    panic!("the UI script did not close the game");
}

#[test]
fn background_picker_preserves_home_and_wraps() {
    let (ctx, mut app) = create(false);
    assert!(app.art.slides.len() >= 2);
    let size = vec2(1160., 760.);
    frame(&mut app, &ctx, size, vec![]);

    assert!(!app.art.choosing);
    click(&mut app, &ctx, 349., 401.);
    assert!(app.art.choosing);
    click(&mut app, &ctx, 400., 399.);
    assert!(app.art.expanded);
    click(&mut app, &ctx, 683., 726.);
    assert_eq!(app.art.selected, 1);
    click(&mut app, &ctx, 1084., 113.);
    assert!(!app.art.expanded);
    assert!(app.art.choosing);
    click(&mut app, &ctx, 178., 565.);
    assert_eq!(app.art.selected, 0);
    app.art.change(-1);
    assert_eq!(app.art.selected, app.art.slides.len() - 1);
    click(&mut app, &ctx, 1099., 519.);
    assert!(!app.art.choosing);
    assert_eq!(app.page, Page::Play);
}

#[test]
fn unavailable_account_pages_fall_back_to_multiplayer_without_setup_prompts() {
    let crate::cli::CliAction::Gui(opts) = crate::cli::parse_args(["--page", "friends"]).unwrap()
    else {
        panic!("expected a GUI page");
    };
    let (ctx, mut app) = create_on_page(false, opts.initial_page.unwrap());
    assert_eq!(app.page, Page::Online);
    assert!(
        !crate::cli::help_text()
            .to_ascii_lowercase()
            .contains("friends")
    );
    app.eos_status.state = EosState::NotInThisCopy;
    for size in [vec2(720., 510.), vec2(1160., 760.)] {
        app.navigate(Page::Play);
        let home = frame(&mut app, &ctx, size, vec![]);
        assert!(home.iter().any(|s| s == "What's new"));
        assert!(
            home.iter()
                .any(|s| s == "Local library" || s == "Local files")
        );
        assert!(!home.iter().any(|s| s.contains("Friends")));
        app.navigate(Page::Friends);
        assert_eq!(app.page, Page::Online);
        let labels = frame(&mut app, &ctx, size, vec![]);
        assert!(labels.iter().any(|s| s == "This copy supports LAN and direct connections. Use the full download for Internet play."));
        assert!(!labels.iter().any(|s| s.contains("Friends")
            || s.contains("Epic")
            || s.contains("SDK")
            || s.contains("eos/")));
    }
}

#[cfg(feature = "eos")]
#[test]
fn internet_play_does_not_enable_account_features() {
    let (ctx, mut app) = create(false);
    app.eos_status.state = EosState::Ready;
    assert!(!app.friends_available());
    let size = vec2(1160., 760.);
    let home = frame(&mut app, &ctx, size, vec![]);
    assert!(!home.iter().any(|s| s.contains("Friends")));
    // Updates moves up one slot and its home card now fills half the row.
    click(&mut app, &ctx, 38., 178.);
    assert_eq!(app.page, Page::Updates);
    app.navigate(Page::Play);
    click(&mut app, &ctx, 560., 575.);
    assert_eq!(app.page, Page::Updates);
    app.navigate(Page::Friends);
    assert_eq!(app.page, Page::Online);
    let labels = frame(&mut app, &ctx, size, vec![]);
    assert!(
        labels
            .iter()
            .any(|s| s.contains("device ID") && s.contains("No account"))
    );
    assert!(
        !labels
            .iter()
            .any(|s| s.contains("Friends") || s.contains("Sign in"))
    );
    assert!(matches!(app.social.state, social::State::SignedOut));
}

#[cfg(feature = "eos")]
fn enable_friends(app: &mut LauncherApp) {
    app.eos_status.state = EosState::Ready;
    app.eos_status.friends_enabled = true;
    assert!(app.friends_available());
}

#[cfg(all(feature = "eos", feature = "release-gallery"))]
#[test]
fn offline_gallery_cannot_enable_friends_in_a_normal_window() {
    let (_, mut app) = create(false);
    app.eos_status.state = EosState::NotInThisCopy;
    app.preview_friends = gallery::preview_friends(&mut app.social, true, Some("1"));
    assert_eq!(app.available_page(Page::Friends), Page::Friends);
    app.screenshot_mode = false;
    assert_eq!(app.available_page(Page::Friends), Page::Online);
}

#[cfg(feature = "eos")]
#[test]
fn permitted_friends_page_requires_a_deliberate_sign_in() {
    let (ctx, mut app) = create(false);
    let size = vec2(1160., 760.);
    enable_friends(&mut app);
    let home = frame(&mut app, &ctx, size, vec![]);
    assert!(home.iter().any(|s| s == "Epic Friends"));
    click(&mut app, &ctx, 560., 575.);
    assert_eq!(app.page, Page::Friends);
    for size in [vec2(720., 510.), size] {
        let labels = frame(&mut app, &ctx, size, vec![]);
        if size.x > 1024. {
            assert!(labels.iter().any(|s| s == "Play"));
        }
        assert!(labels.iter().any(|s| s == "Epic Friends"));
        assert!(labels.iter().any(|s| s == "Sign in with Epic"));
        assert!(labels.iter().any(|s| s == "Privacy policy"));
        assert!(matches!(app.social.state, social::State::SignedOut));
        assert!(app.social.error.is_none());
    }
    click(&mut app, &ctx, 1114., 117.);
    assert_eq!(app.page, Page::Play);
    assert!(!app.queried_network);
}

#[cfg(feature = "eos")]
#[test]
fn friends_list_and_home_use_the_same_session_and_clear_on_logout() {
    use aa_eos::{EpicFriend, Presence, SocialEvent};
    let (ctx, mut app) = create(false);
    let size = vec2(1160., 760.);
    enable_friends(&mut app);
    app.social.state = social::State::SigningIn;
    app.social.event(SocialEvent::SignedIn {
        display_name: "Local account".into(),
    });
    let friends = vec![
        EpicFriend {
            display_name: "Available".into(),
            presence: Presence::Online,
        },
        EpicFriend {
            display_name: "On break".into(),
            presence: Presence::Away,
        },
        EpicFriend {
            display_name: "Disconnected".into(),
            presence: Presence::Offline,
        },
        EpicFriend {
            display_name: "Private".into(),
            presence: Presence::Unknown,
        },
    ];
    app.social.event(SocialEvent::Friends(friends.clone()));
    let home = frame(&mut app, &ctx, size, vec![]);
    for label in ["Available", "On break", "Disconnected"] {
        assert!(home.iter().any(|s| s == label), "{home:?}");
    }
    assert!(!home.iter().any(|s| s == "Private"));
    app.navigate(Page::Friends);
    let list = frame(&mut app, &ctx, size, vec![]);
    for label in [
        "Local account",
        "Refresh",
        "Sign out",
        "Online  ·  2",
        "Offline  ·  1",
        "Status unavailable",
        "Private",
    ] {
        assert!(list.iter().any(|s| s == label), "{list:?}");
    }
    app.social
        .event(SocialEvent::SignedOut("Session expired".into()));
    app.social.event(SocialEvent::Friends(friends));
    let signed_out = frame(&mut app, &ctx, size, vec![]);
    assert!(signed_out.iter().any(|s| s == "Session expired"));
    assert!(
        !signed_out
            .iter()
            .any(|s| s == "Private" || s == "Local account")
    );
    app.navigate(Page::Play);
    assert!(
        !frame(&mut app, &ctx, size, vec![])
            .iter()
            .any(|s| s == "Available")
    );
}

#[cfg(feature = "eos")]
#[test]
fn friends_distinguish_failed_sign_in_failed_refresh_and_empty_list() {
    use aa_eos::SocialEvent;
    let (ctx, mut app) = create(false);
    let size = vec2(720., 510.);
    enable_friends(&mut app);
    app.navigate(Page::Friends);
    app.social.state = social::State::SigningIn;
    app.social
        .event(SocialEvent::SignInFailed("Access denied".into()));
    let denied = frame(&mut app, &ctx, size, vec![]);
    assert!(denied.iter().any(|s| s == "Access denied"));
    assert!(denied.iter().any(|s| s == "Sign in with Epic"));
    app.social.state = social::State::SigningIn;
    app.social
        .event(SocialEvent::SignedOut("Login expired".into()));
    assert!(matches!(app.social.state, social::State::SignedOut));
    app.social.state = social::State::SigningIn;
    app.social.event(SocialEvent::SignedIn {
        display_name: "Account".into(),
    });
    let pending = frame(&mut app, &ctx, size, vec![]);
    assert!(pending.iter().any(|s| s == "Refreshing friends…"));
    app.social
        .event(SocialEvent::FriendsFailed("Connection lost".into()));
    let failed = frame(&mut app, &ctx, size, vec![]);
    assert!(failed.iter().any(|s| s == "Connection lost"));
    assert!(!failed.iter().any(|s| s == "No friends to show yet."));
    app.social.event(SocialEvent::Friends(Vec::new()));
    let empty = frame(&mut app, &ctx, size, vec![]);
    assert!(empty.iter().any(|s| s == "No friends to show yet."));
    assert!(empty.iter().any(|s| s.contains("also allowed OpenAllies")));
    assert!(!empty.iter().any(|s| s == "Connection lost"));
}

#[test]
fn overview_cards_are_navigable_and_announcements_open_for_review() {
    let (ctx, mut app) = create(false);
    let size = vec2(1160., 760.);
    let labels = frame(&mut app, &ctx, size, vec![]);
    for caption in [
        "Overview",
        "What's new",
        "Local library",
        "Ready to play",
        "Play",
    ] {
        assert!(labels.iter().any(|s| s == caption), "{labels:?}");
    }
    click(&mut app, &ctx, 200., 602.);
    assert_eq!(app.page, Page::Updates);
    click(&mut app, &ctx, 480., 41.);
    assert_eq!(app.page, Page::Play);
    app.announcement = Some(releases::Announcement(CURRENT_BUILD + 1));
    frame(&mut app, &ctx, size, vec![]);
    click(&mut app, &ctx, 180., 241.);
    assert_eq!(app.page, Page::Updates);
    assert!(!app.update_downloading);
}

fn input_key(code: Key) -> Event {
    Event::Key {
        key: code,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}
fn primary(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}
#[test]
fn switch_click_animates_and_keyboard_does_not_change_the_backdrop() {
    let (ctx, mut app) = create(false);
    let size = vec2(1160., 760.);
    frame(&mut app, &ctx, size, vec![]);
    click(&mut app, &ctx, 760., 41.);
    assert_eq!(app.page, Page::Editor);
    for _ in 0..4 {
        frame(&mut app, &ctx, size, vec![]);
    }
    assert!(app.switch_motion.position > 0. && app.switch_motion.position < 2.);
    for _ in 0..15 {
        frame(&mut app, &ctx, size, vec![]);
    }
    assert_eq!(app.switch_motion.position, 2.);
    ctx.memory_mut(|m| m.request_focus(egui::Id::new("primary-switch")));
    for _ in 0..2 {
        frame(&mut app, &ctx, size, vec![]);
    }
    let initial = app.art.selected;
    frame(&mut app, &ctx, size, vec![input_key(Key::Home)]);
    assert_eq!(app.page, Page::Play);
    frame(&mut app, &ctx, size, vec![input_key(Key::ArrowRight)]);
    assert_eq!(app.page, Page::Online);
    assert_eq!(app.art.selected, initial);
}
#[test]
fn switch_follows_drag_and_only_commits_on_release() {
    for (size, start, end) in [
        (vec2(1160., 760.), pos2(480., 41.), pos2(756., 41.)),
        (vec2(720., 510.), pos2(138., 32.), pos2(362., 32.)),
    ] {
        let (ctx, mut app) = create(false);
        frame(&mut app, &ctx, size, vec![Event::PointerMoved(start)]);
        frame(&mut app, &ctx, size, vec![primary(start, true)]);
        let mid = start.lerp(end, 0.5);
        frame(&mut app, &ctx, size, vec![Event::PointerMoved(mid)]);
        assert!(app.switch_motion.is_dragging());
        assert!((app.switch_motion.position - 1.).abs() < 0.03);
        assert_eq!(app.page, Page::Play);
        frame(&mut app, &ctx, size, vec![Event::PointerMoved(end)]);
        assert_eq!(app.page, Page::Play);
        frame(&mut app, &ctx, size, vec![primary(end, false)]);
        assert_eq!(app.page, Page::Editor);
        assert!(!app.queried_network);
        // Drag the selection back without committing and cancel with Escape.
        frame(&mut app, &ctx, size, vec![primary(end, true)]);
        frame(&mut app, &ctx, size, vec![Event::PointerMoved(mid)]);
        frame(&mut app, &ctx, size, vec![input_key(Key::Escape)]);
        frame(&mut app, &ctx, size, vec![primary(mid, false)]);
        assert_eq!(app.page, Page::Editor);
        assert!(!app.switch_motion.is_dragging());
    }
}

#[test]
fn resolution_choices_and_reset_are_real_controls() {
    let (ctx, mut app) = create(false);
    app.navigate(Page::Settings);
    let size = vec2(1160., 760.);
    for _ in 0..2 {
        frame(&mut app, &ctx, size, vec![]);
    }
    click(&mut app, &ctx, 988., 245.);
    assert!(egui::Popup::is_any_open(&ctx));
    for _ in 0..3 {
        frame(&mut app, &ctx, size, vec![]);
    }
    click(&mut app, &ctx, 932., 412.);
    assert_eq!(app.settings.window_size.as_deref(), Some("1920x1080"));
    assert!(!egui::Popup::is_any_open(&ctx));
    click(&mut app, &ctx, 1038., 313.);
    assert!(app.settings.vsync);
    click(&mut app, &ctx, 960., 182.);
    assert!(app.settings.window_size.is_none() && !app.settings.vsync);
    click(&mut app, &ctx, 988., 245.);
    frame(&mut app, &ctx, size, vec![]);
    frame(&mut app, &ctx, size, vec![input_key(Key::Escape)]);
    assert!(!egui::Popup::is_any_open(&ctx));
    assert_eq!(app.page, Page::Settings);
}

#[test]
fn window_menu_keyboard_choice_persists_and_outside_click_cancels() {
    let (ctx, mut app) = create(false);
    let size = vec2(1160., 760.);
    let tmp = std::env::temp_dir().join(format!(
        "oa-window-pref-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&tmp).unwrap();
    app.install_dir = tmp.clone();
    app.settings.check_updates = false;
    app.screenshot_mode = false;
    app.navigate(Page::Settings);
    for _ in 0..2 {
        frame(&mut app, &ctx, size, vec![]);
    }
    click(&mut app, &ctx, 965., 241.);
    for _ in 0..4 {
        frame(&mut app, &ctx, size, vec![]);
    }
    frame(&mut app, &ctx, size, vec![input_key(Key::ArrowDown)]);
    frame(&mut app, &ctx, size, vec![]);
    frame(&mut app, &ctx, size, vec![input_key(Key::Enter)]);
    let saved = LauncherSettings::load(&tmp);
    let _ = std::fs::remove_file(LauncherSettings::path_for(&tmp));
    let _ = std::fs::remove_dir(&tmp);
    assert_eq!(saved.window_size.as_deref(), Some("1280x720"));
    assert!(!egui::Popup::is_any_open(&ctx));
    app.screenshot_mode = true;
    click(&mut app, &ctx, 966., 240.);
    assert!(egui::Popup::is_any_open(&ctx));
    click(&mut app, &ctx, 350., 185.);
    assert!(!egui::Popup::is_any_open(&ctx));
    assert_eq!(app.settings.window_size.as_deref(), Some("1280x720"));
}

#[test]
fn setup_keeps_the_folder_chosen_in_game_files_without_replacing_play_data() {
    let (ctx, mut app) = create(false);
    app.scanned_sources = true;
    app.setup_source_input = "Detected game".into();
    app.settings_game_root_input = "Other games/Axis & Allies".into();
    let expected = app.install_dir.join(&app.settings_game_root_input);
    let active = app.game_root.clone();
    let target = app.setup_target_input.clone();
    app.open_setup_from_files();
    assert_eq!(app.page, Page::Setup);
    assert_eq!(PathBuf::from(&app.setup_source_input), expected);
    assert!(app.validate_after.is_some());
    assert_eq!(app.game_root, active);
    assert_eq!(app.setup_target_input, target);
    let labels = frame(&mut app, &ctx, vec2(1160., 760.), vec![]);
    assert!(labels.iter().any(|s| s.contains("Data.rwd")), "{labels:?}");
    assert!(!labels.iter().any(|s| s.contains("Expanded")));
}

#[test]
fn title_bar_gestures_and_native_controls_work_in_both_layouts() {
    use egui::{ResizeDirection, ViewportCommand as Cmd, ViewportId};
    for (size, blank, minimize, step) in [
        (vec2(720., 510.), pos2(450., 32.), 619., 36.),
        (vec2(1160., 760.), pos2(330., 41.), 1047., 40.),
    ] {
        let (ctx, mut app) = create(false);
        let mut send = |events: Vec<Event>, maximized: bool| {
            let mut input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&ViewportId::ROOT)
                .unwrap()
                .maximized = Some(maximized);
            let output = ctx.run(input, |ctx| app.render(ctx));
            output.viewport_output[&ViewportId::ROOT].commands.clone()
        };
        send(vec![Event::PointerMoved(blank)], false);
        for click in 1..=2 {
            send(vec![primary(blank, true)], false);
            let commands = send(vec![primary(blank, false)], false);
            assert_eq!(commands.contains(&Cmd::Maximized(true)), click == 2);
        }
        send(vec![primary(blank, true)], false);
        let end = blank + vec2(16., 0.);
        let drag = send(vec![Event::PointerMoved(end)], false);
        assert!(drag.contains(&Cmd::StartDrag), "{size:?} {drag:?}");
        send(vec![primary(end, false)], false);
        // The open strip directly above the selector also moves the window.
        // When maximized, even the very top edge can start the drag.
        for (y, maximized) in [(8., false), (1., true)] {
            let start = pos2(size.x * 0.46, y);
            let end = start + vec2(28., 22.);
            send(vec![Event::PointerMoved(start)], maximized);
            send(vec![primary(start, true)], maximized);
            let commands = send(vec![Event::PointerMoved(end)], maximized);
            assert!(
                commands.contains(&Cmd::StartDrag),
                "{size:?} y={y} {commands:?}"
            );
            send(vec![primary(end, false)], maximized);
        }
        for (index, maximized, expected) in [
            (0, false, Cmd::Minimized(true)),
            (1, false, Cmd::Maximized(true)),
            (1, true, Cmd::Maximized(false)),
            (2, false, Cmd::Close),
        ] {
            let pos = pos2(minimize + index as f32 * step, blank.y);
            send(vec![Event::PointerMoved(pos)], maximized);
            send(vec![primary(pos, true)], maximized);
            let commands = send(vec![primary(pos, false)], maximized);
            assert!(commands.contains(&expected), "{size:?} {commands:?}");
        }
        let edge = size.to_pos2() - vec2(1., 1.);
        send(vec![Event::PointerMoved(edge)], false);
        let resize = send(vec![primary(edge, true)], false);
        assert!(resize.contains(&Cmd::BeginResize(ResizeDirection::SouthEast)));
    }
}
