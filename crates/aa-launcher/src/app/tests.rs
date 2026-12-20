//! Exercise the same widget tree as the native launcher without opening a
//! game, making network requests, or writing to a player's installation.
use super::*;
use crate::cli::ScreenshotArgs;
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};

fn create(demo: bool) -> (egui::Context, LauncherApp) {
    let ctx = egui::Context::default();
    let mut app = LauncherApp::create(
        &ctx,
        GuiLaunchOptions {
            initial_page: Some(Page::Play),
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
    click(&mut app, &ctx, 38., 292.);
    assert_eq!(app.page, Page::Files);
    click(&mut app, &ctx, 38., 121.);
    assert_eq!(app.page, Page::Play);
    click(&mut app, &ctx, 751., 41.);
    assert_eq!(app.page, Page::Editor);
    click(&mut app, &ctx, 1061., 41.);
    assert_eq!(app.page, Page::Updates);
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
fn friends_design_is_an_explicit_mock_with_no_login() {
    let (ctx, mut app) = create(false);
    let size = vec2(1160., 760.);
    frame(&mut app, &ctx, size, vec![]);
    click(&mut app, &ctx, 560., 575.);
    assert_eq!(app.page, Page::Friends);
    for size in [vec2(720., 510.), size] {
        let labels = frame(&mut app, &ctx, size, vec![]);
        if size.x > 1024. {
            assert!(labels.iter().any(|s| s == "Play"));
        }
        for label in ["Sample names and activity", "Playing OpenAllies", "Offline"] {
            assert!(labels.iter().any(|x| x == label), "{labels:?}");
        }
    }
    click(&mut app, &ctx, 1114., 117.);
    assert_eq!(app.page, Page::Play);
    assert!(!app.queried_network);
}

#[test]
fn overview_cards_are_navigable_and_announcements_open_for_review() {
    let (ctx, mut app) = create(false);
    let size = vec2(1160., 760.);
    let labels = frame(&mut app, &ctx, size, vec![]);
    for caption in [
        "Overview",
        "What's new",
        "Friends",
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
