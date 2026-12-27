//! Exercise the same widget tree as the native launcher without opening a
//! game, making network requests, or writing to a player's installation.
use super::*;
use crate::cli::ScreenshotArgs;
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};
use multiplayer::Versus;

const SMALL: Vec2 = vec2(720., 510.);
const USUAL: Vec2 = vec2(1200., 720.);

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
                width: USUAL.x,
                height: USUAL.y,
                demo_update: demo,
            }),
            ..Default::default()
        },
    );
    app.screenshot = None;
    app.last_poll = Instant::now();
    app.game_bin = Some(PathBuf::from("game"));
    app.game_root = Some(PathBuf::from("root"));
    (ctx, app)
}

/// The words of one picture with their places.
struct Seen(Vec<(String, Rect)>);

impl Seen {
    fn has(&self, label: &str) -> bool {
        self.0.iter().any(|(s, _)| s == label)
    }
    fn says(&self, part: &str) -> bool {
        self.0.iter().any(|(s, _)| s.contains(part))
    }
    /// The last one drawn: a list lies over the page.
    fn at(&self, label: &str) -> Pos2 {
        let found = self.0.iter().rev().find(|(s, _)| s == label);
        let all = || self.0.iter().map(|(s, _)| s).collect::<Vec<_>>();
        found.unwrap_or_else(|| panic!("no {label:?} in {:?}", all())).1.center()
    }
}

fn frame(app: &mut LauncherApp, ctx: &egui::Context, size: Vec2, events: Vec<Event>) -> Seen {
    let output = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..Default::default()
        },
        |ctx| app.render(ctx),
    );
    fn collect(shape: egui::Shape, seen: &mut Vec<(String, Rect)>) {
        match shape {
            egui::Shape::Text(t) => {
                seen.push((t.galley.text().to_owned(), t.visual_bounding_rect()))
            }
            egui::Shape::Vec(shapes) => shapes.into_iter().for_each(|s| collect(s, seen)),
            _ => (),
        }
    }
    let mut seen = Vec::new();
    for entry in output.shapes {
        collect(entry.shape, &mut seen);
    }
    Seen(seen)
}

fn click(app: &mut LauncherApp, ctx: &egui::Context, size: Vec2, pos: Pos2) {
    frame(app, ctx, size, vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(app, ctx, size, vec![primary(pos, pressed)]);
    }
}

/// Clicks the words `label` where they are now.
fn press(app: &mut LauncherApp, ctx: &egui::Context, size: Vec2, label: &str) {
    let at = frame(app, ctx, size, vec![]).at(label);
    click(app, ctx, size, at);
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
fn every_page_is_reached_by_its_name() {
    for size in [SMALL, USUAL, vec2(1920., 800.)] {
        let (ctx, mut app) = create(false);
        let home = frame(&mut app, &ctx, size, vec![]);
        for label in ["OpenAllies", "Play", "Ready to play"] {
            assert!(home.has(label), "{label}");
        }
        assert!(!home.says("16.1"));
        for (name, page, there) in [
            ("Profile", Page::Profile, "Latest battles"),
            ("Multiplayer", Page::Online, "Second player"),
            ("Editor", Page::Editor, "Make your own battles"),
            ("Updates", Page::Updates, "Check again"),
            ("Options", Page::Settings, "Vertical sync"),
            ("Game files", Page::Files, "Use this folder"),
            ("Open setup", Page::Setup, "Set up OpenAllies"),
            ("Options", Page::Settings, "General"),
            ("About", Page::About, "Licences"),
            ("Home", Page::Play, "OpenAllies"),
        ] {
            press(&mut app, &ctx, size, name);
            assert_eq!(app.page, page);
            assert!(frame(&mut app, &ctx, size, vec![]).has(there), "{there} {size:?}");
        }
    }
}

#[test]
fn nothing_on_a_page_is_cut_off_at_the_smallest_window() {
    let (ctx, mut app) = create(true);
    let s = sheet::Sheet::new(Rect::from_min_size(Pos2::ZERO, SMALL));
    for page in [
        Page::Play,
        Page::Profile,
        Page::Online,
        Page::Editor,
        Page::Updates,
        Page::Settings,
        Page::Files,
        Page::About,
        Page::Setup,
    ] {
        app.navigate(page);
        for (words, r) in frame(&mut app, &ctx, SMALL, vec![]).0 {
            if words.is_empty() {
                continue;
            }
            // A page may go on below. Nothing may leave it at the sides.
            assert!(r.left() >= 0. && r.right() <= SMALL.x - 12., "{page:?} {words:?} {r:?}");
        }
    }
    assert!(s.page.width() > 600. && s.page.height() > 300.);
}

#[test]
fn automatic_updates_are_a_real_switch() {
    let (ctx, mut app) = create(false);
    app.navigate(Page::Settings);
    let before = app.settings.check_updates;
    let on = if before { "On" } else { "Off" };
    let at = frame(&mut app, &ctx, USUAL, vec![]).at(on);
    click(&mut app, &ctx, USUAL, at);
    assert_ne!(app.settings.check_updates, before);
    press(&mut app, &ctx, USUAL, "Restore defaults");
    assert!(app.settings.check_updates);
}

#[test]
fn an_update_is_looked_at_before_anything_is_installed() {
    for size in [SMALL, USUAL] {
        let (ctx, mut app) = create(true);
        let home = frame(&mut app, &ctx, size, vec![]);
        assert!(home.has("Play") && home.has("Update"));
        press(&mut app, &ctx, size, "Update");
        assert_eq!(app.page, Page::Updates);
        assert!(!app.update_downloading);
        let page = frame(&mut app, &ctx, size, vec![]);
        let next = CURRENT_BUILD + 1;
        for label in [
            format!("Development {next} is out"),
            format!("New in Development {next}"),
            "Update".into(),
            "Play without it".into(),
        ] {
            assert!(page.has(&label), "{label}");
        }
        assert_eq!(app.main_action().act, sheet::Act::Install);
    }
    let (ctx, mut app) = create(true);
    press(&mut app, &ctx, USUAL, "Look at the update");
    assert_eq!(app.page, Page::Updates);
    // The versions before it keep their notes.
    // The strip below names the installed version too, after the list does.
    let name = format!("Development {CURRENT_BUILD}");
    let seen = frame(&mut app, &ctx, USUAL, vec![]);
    let row = seen.0.iter().find(|(s, _)| *s == name).unwrap().1;
    click(&mut app, &ctx, USUAL, row.center());
    let known = history::version(CURRENT_BUILD).unwrap();
    assert!(frame(&mut app, &ctx, USUAL, vec![]).has(&known.title));
}

#[test]
fn offline_and_unsigned_releases_do_not_authorize_downloads() {
    let (ctx, mut app) = create(false);
    app.update_outcome = Some(UpdateOutcome::Failed("offline".into()));
    let home = frame(&mut app, &ctx, USUAL, vec![]);
    assert!(home.has("Play") && !home.says("up to date"));
    app.navigate(Page::Updates);
    let page = frame(&mut app, &ctx, USUAL, vec![]);
    assert!(page.has("Could not look for updates") && !page.says("up to date"));
    app.announcement = Some(releases::Announcement(CURRENT_BUILD + 1));
    let page = frame(&mut app, &ctx, USUAL, vec![]);
    assert!(page.has("Look at the release"));
    assert!(!page.has("Update"));
    assert!(app.available_update().is_none());
    assert_eq!(app.main_action().act, sheet::Act::Play);
    app.navigate(Page::Play);
    press(&mut app, &ctx, USUAL, "Look at the update");
    assert_eq!(app.page, Page::Updates);
    assert!(!app.update_downloading);
}

#[test]
fn the_main_action_follows_the_page_and_what_is_going_on() {
    let (_, mut app) = create(false);
    let label = |app: &LauncherApp| (app.main_action().label, app.main_action().enabled);
    let act = |app: &LauncherApp| app.main_action().act;
    use sheet::Act::*;
    // Every page has the same one, and it opens the game's main menu.
    for page in [
        Page::Play,
        Page::Profile,
        Page::Online,
        Page::Editor,
        Page::Updates,
        Page::Settings,
        Page::Files,
        Page::About,
    ] {
        app.navigate(page);
        for versus in [Versus::Internet, Versus::Lan, Versus::Second] {
            app.versus = versus;
            assert_eq!((label(&app), act(&app)), (("Play", true), Play), "{page:?}");
        }
    }
    app.game_running = true;
    app.navigate(Page::Online);
    assert_eq!(label(&app), ("Running", false));
    app.navigate(Page::Play);
    assert_eq!(label(&app), ("Running", false));
    app.game_running = false;
    app.verify_running = true;
    assert_eq!(label(&app), ("Checking", false));
    app.verify_running = false;
    app.game_bin = None;
    assert_eq!(act(&app), Go(Page::Files));
    app.game_root = None;
    assert_eq!(act(&app), Go(Page::Setup));
}

#[test]
fn a_second_window_opens_only_beside_a_running_game() {
    let (ctx, mut app) = create(false);
    // There is no game in this folder: an attempt to start one is an error.
    app.settings.check_updates = false;
    app.screenshot_mode = false;
    app.versus = Versus::Second;
    app.navigate(Page::Online);
    app.opened -= Duration::from_secs(1);
    press(&mut app, &ctx, USUAL, "Open a second window");
    assert!(app.play_error.is_none());
    app.game_running = true;
    press(&mut app, &ctx, USUAL, "Open a second window");
    assert!(app.play_error.is_some() && app.tracked_children.is_empty());
}

#[test]
fn a_running_job_is_shown_on_every_page_and_can_be_stopped() {
    let (ctx, mut app) = create(false);
    let stop = Arc::new(AtomicBool::new(false));
    app.verify_running = true;
    app.verify_cancel = Some(stop.clone());
    app.verify_progress = Some(VerifyProgress {
        current: 1210,
        total: 3400,
    });
    for page in [Page::Play, Page::Files, Page::Updates] {
        app.navigate(page);
        let seen = frame(&mut app, &ctx, USUAL, vec![]);
        assert!(seen.has("Checking game files") && seen.has("1,210 of 3,400"));
    }
    press(&mut app, &ctx, USUAL, "Cancel");
    assert!(stop.load(Ordering::Relaxed));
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
    press(&mut app, &ctx, USUAL, "Play");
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
fn unavailable_account_pages_fall_back_to_multiplayer_without_setup_prompts() {
    let crate::cli::CliAction::Gui(opts) = crate::cli::parse_args(["--page", "friends"]).unwrap()
    else {
        panic!("expected a GUI page");
    };
    let (ctx, mut app) = create_on_page(false, opts.initial_page.unwrap());
    assert_eq!(app.page, Page::Online);
    assert!(!crate::cli::help_text().to_ascii_lowercase().contains("friends"));
    app.eos_status.state = EosState::NotInThisCopy;
    for size in [SMALL, USUAL] {
        app.navigate(Page::Play);
        assert!(!frame(&mut app, &ctx, size, vec![]).says("Friends"));
        app.navigate(Page::Friends);
        assert_eq!(app.page, Page::Online);
        let seen = frame(&mut app, &ctx, size, vec![]);
        assert!(seen.has("This copy supports LAN and direct connections. Use the full download for Internet play."));
        for word in ["Friends", "Epic", "SDK", "eos/"] {
            assert!(!seen.says(word), "{word}");
        }
    }
}

#[cfg(feature = "eos")]
#[test]
fn internet_play_does_not_enable_account_features() {
    let (ctx, mut app) = create(false);
    app.eos_status.state = EosState::Ready;
    assert!(!app.friends_available());
    app.navigate(Page::Friends);
    assert_eq!(app.page, Page::Online);
    let seen = frame(&mut app, &ctx, USUAL, vec![]);
    assert!(seen.0.iter().any(|(s, _)| s.contains("device ID") && s.contains("No account")));
    assert!(!seen.says("Friends") && !seen.says("Sign in"));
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
    enable_friends(&mut app);
    app.navigate(Page::Online);
    press(&mut app, &ctx, USUAL, "Epic Friends");
    assert_eq!(app.page, Page::Friends);
    for size in [SMALL, USUAL] {
        let seen = frame(&mut app, &ctx, size, vec![]);
        for label in ["Epic Friends", "Sign in with Epic", "Privacy policy"] {
            assert!(seen.has(label), "{label}");
        }
        assert!(matches!(app.social.state, social::State::SignedOut));
        assert!(app.social.error.is_none());
    }
    press(&mut app, &ctx, USUAL, "LAN");
    assert_eq!((app.page, app.versus), (Page::Online, Versus::Lan));
}

#[cfg(feature = "eos")]
#[test]
fn friends_are_grouped_and_cleared_on_logout() {
    use aa_eos::{EpicFriend, Presence, SocialEvent};
    let (ctx, mut app) = create(false);
    enable_friends(&mut app);
    app.navigate(Page::Friends);
    app.social.state = social::State::SigningIn;
    app.social.event(SocialEvent::SignedIn {
        display_name: "Local account".into(),
    });
    let friends: Vec<_> = [
        ("Available", Presence::Online),
        ("On break", Presence::Away),
        ("Disconnected", Presence::Offline),
        ("Private", Presence::Unknown),
    ]
    .into_iter()
    .map(|(name, presence)| EpicFriend {
        display_name: name.into(),
        presence,
    })
    .collect();
    app.social.event(SocialEvent::Friends(friends.clone()));
    let list = frame(&mut app, &ctx, USUAL, vec![]);
    for label in [
        "Local account",
        "Refresh",
        "Sign out",
        "Online",
        "Available",
        "On break",
        "Offline",
        "Disconnected",
        "Status unavailable",
        "Private",
    ] {
        assert!(list.has(label), "{label}");
    }
    app.social.event(SocialEvent::SignedOut("Session expired".into()));
    app.social.event(SocialEvent::Friends(friends));
    let out = frame(&mut app, &ctx, USUAL, vec![]);
    assert!(out.has("Session expired"));
    assert!(!out.has("Private") && !out.has("Local account"));
}

#[cfg(feature = "eos")]
#[test]
fn friends_distinguish_failed_sign_in_failed_refresh_and_empty_list() {
    use aa_eos::SocialEvent;
    let (ctx, mut app) = create(false);
    enable_friends(&mut app);
    app.navigate(Page::Friends);
    app.social.state = social::State::SigningIn;
    app.social.event(SocialEvent::SignInFailed("Access denied".into()));
    let denied = frame(&mut app, &ctx, SMALL, vec![]);
    assert!(denied.has("Access denied") && denied.has("Sign in with Epic"));
    app.social.state = social::State::SigningIn;
    app.social.event(SocialEvent::SignedOut("Login expired".into()));
    assert!(matches!(app.social.state, social::State::SignedOut));
    app.social.state = social::State::SigningIn;
    app.social.event(SocialEvent::SignedIn {
        display_name: "Account".into(),
    });
    assert!(frame(&mut app, &ctx, SMALL, vec![]).has("Refreshing friends…"));
    app.social.event(SocialEvent::FriendsFailed("Connection lost".into()));
    let failed = frame(&mut app, &ctx, SMALL, vec![]);
    assert!(failed.has("Connection lost") && !failed.has("No friends to show yet."));
    app.social.event(SocialEvent::Friends(Vec::new()));
    let empty = frame(&mut app, &ctx, SMALL, vec![]);
    assert!(empty.has("No friends to show yet.") && empty.says("also allowed OpenAllies"));
    assert!(!empty.has("Connection lost"));
}

#[test]
fn window_sizes_the_home_picture_and_the_reset_are_real_controls() {
    let (ctx, mut app) = create(false);
    app.navigate(Page::Settings);
    press(&mut app, &ctx, USUAL, "Chosen by the game");
    assert!(egui::Popup::is_any_open(&ctx));
    press(&mut app, &ctx, USUAL, "1920 × 1080");
    assert_eq!(app.settings.window_size.as_deref(), Some("1920x1080"));
    assert!(!egui::Popup::is_any_open(&ctx));
    press(&mut app, &ctx, USUAL, "Film");
    press(&mut app, &ctx, USUAL, "Snow");
    assert_eq!(app.settings.backdrop.as_deref(), Some("snow"));
    assert_eq!(
        sheet::HomePicture::of(&app.settings),
        sheet::HomePicture::Still(Scene::Snow)
    );
    press(&mut app, &ctx, USUAL, "Off");
    assert!(app.settings.vsync);
    press(&mut app, &ctx, USUAL, "Restore defaults");
    assert!(app.settings.window_size.is_none() && app.settings.backdrop.is_none());
    assert!(!app.settings.vsync);
    press(&mut app, &ctx, USUAL, "Chosen by the game");
    frame(&mut app, &ctx, USUAL, vec![input_key(Key::Escape)]);
    frame(&mut app, &ctx, USUAL, vec![]);
    assert!(!egui::Popup::is_any_open(&ctx));
    // The same key leaves the page only once the list is closed.
    assert_eq!(app.page, Page::Settings);
    frame(&mut app, &ctx, USUAL, vec![input_key(Key::Escape)]);
    assert_eq!(app.page, Page::Play);
}

#[test]
fn a_size_chosen_with_the_keyboard_is_saved_and_a_click_outside_cancels() {
    let (ctx, mut app) = create(false);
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
    app.opened -= Duration::from_secs(1);
    press(&mut app, &ctx, USUAL, "Chosen by the game");
    for _ in 0..4 {
        frame(&mut app, &ctx, USUAL, vec![]);
    }
    for key in [Key::ArrowDown, Key::Enter] {
        frame(&mut app, &ctx, USUAL, vec![input_key(key)]);
        frame(&mut app, &ctx, USUAL, vec![]);
    }
    let saved = LauncherSettings::load(&tmp);
    let _ = std::fs::remove_file(LauncherSettings::path_for(&tmp));
    let _ = std::fs::remove_dir(&tmp);
    assert_eq!(saved.window_size.as_deref(), Some("1280x720"));
    assert!(!egui::Popup::is_any_open(&ctx));
    app.screenshot_mode = true;
    press(&mut app, &ctx, USUAL, "1280 × 720");
    assert!(egui::Popup::is_any_open(&ctx));
    click(&mut app, &ctx, USUAL, pos2(160., 520.));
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
    let seen = frame(&mut app, &ctx, USUAL, vec![]);
    assert!(seen.says("Data.rwd") && !seen.says("Expanded"));
}

#[test]
fn setup_starts_only_with_a_game_that_was_checked() {
    let (_, mut app) = create_on_page(false, Page::Setup);
    app.setup_target_input = "somewhere".into();
    assert!(!app.main_action().enabled);
    app.setup_source_validation = Some(Err("no".into()));
    assert!(!app.main_action().enabled);
    assert_eq!(app.main_action().act, sheet::Act::StartSetup);
}

#[test]
fn title_bar_gestures_and_native_controls_work_in_both_layouts() {
    use egui::{ResizeDirection, ViewportCommand as Cmd, ViewportId};
    for (size, blank, minimize, step) in [
        (SMALL, pos2(550., 24.), 605., 46.),
        (USUAL, pos2(860., 28.), 1085., 46.),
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
        // When maximized, even the very top edge can start the drag.
        for (y, maximized) in [(8., false), (1., true)] {
            let start = pos2(blank.x, y);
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
