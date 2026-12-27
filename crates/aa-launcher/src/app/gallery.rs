//! Offline fixtures for release screenshots. Feed only the launcher's in-memory
//! social view, without starting an Epic service or writing a player profile.
use super::social::{Session, State};
use aa_eos::{EpicFriend, Presence, SocialEvent};

pub(super) fn preview_friends(
    session: &mut Session,
    screenshot_mode: bool,
    opt_in: Option<&str>,
) -> bool {
    if !screenshot_mode || opt_in != Some("1") {
        return false;
    }

    session.state = State::SigningIn;
    session.event(SocialEvent::SignedIn {
        display_name: "Northstar".into(),
    });
    // Use the same ordering as the service, by presence and then display name.
    let friends = [
        ("CopperJay", Presence::Online),
        ("Marlin_72", Presence::Online),
        ("RookSix", Presence::DoNotDisturb),
        ("Elmwood", Presence::Away),
        ("BirchWing", Presence::Offline),
        ("KiteRunner9", Presence::Offline),
        ("WestHarbor", Presence::Offline),
    ]
    .into_iter()
    .map(|(name, presence)| EpicFriend {
        display_name: name.into(),
        presence,
    })
    .collect();
    session.event(SocialEvent::Friends(friends));
    true
}

/// Puts the launcher into one of its passing states for a picture of it.
pub(super) fn preview_state(app: &mut super::LauncherApp, state: &str) {
    use super::*;
    match state {
        "running" => app.game_running = true,
        "starting" => {
            app.game_running = true;
            app.launched = Some(Instant::now());
        }
        "broken" => app.play_error = Some("It closed right after it was started.".into()),
        "downloading" => {
            app.update_downloading = true;
            app.update_download_progress = Some(DownloadProgress {
                downloaded_bytes: 23_400_000,
                total_bytes: Some(48_640_000),
            });
        }
        "looking" => app.update_checking = true,
        "current" => {
            app.update_outcome = Some(UpdateOutcome::NoUpdate);
            app.settings.last_check = Some(utc_now_iso());
        }
        "offline" => app.update_outcome = Some(UpdateOutcome::Failed("No connection.".into())),
        "announced" => app.announcement = Some(releases::Announcement(CURRENT_BUILD + 1)),
        "checking" => {
            app.verify_running = true;
            app.verify_progress = Some(VerifyProgress {
                current: 1210,
                total: 3400,
            });
        }
        "checked" => {
            app.verify_summary = Some(verify_install_files(
                &app.install_dir,
                app.game_root.as_deref(),
                &AtomicBool::new(false),
                |_| {},
            ));
        }
        "working" => {
            app.setup_running = true;
            app.setup_progress = Some(SetupProgress {
                stage: aa_setup::SetupStage::ConvertingTextures,
                current: 1834,
                total: 4210,
                message: String::new(),
            });
        }
        "failed" => {
            app.setup_source_input = "D:/Games/Axis & Allies".into();
            app.setup_error = Some("There is not enough space on this disk.".into());
        }
        "internet" => app.eos_status.state = EosState::Ready,
        "lan" => app.versus = multiplayer::Versus::Lan,
        "second" => app.versus = multiplayer::Versus::Second,
        _ => {}
    }
}

#[test]
fn gallery_friends_require_both_screenshot_mode_and_explicit_opt_in() {
    let mut session = Session::default();
    for (capture, flag) in [
        (false, Some("1")),
        (true, None),
        (true, Some("0")),
        (true, Some("yes")),
    ] {
        assert!(!preview_friends(&mut session, capture, flag));
        assert!(matches!(session.state, State::SignedOut));
    }
    assert!(preview_friends(&mut session, true, Some("1")));
    let State::SignedIn(account) = session.state else {
        panic!("the opted-in capture needs a signed-in account");
    };
    assert_eq!(account.display_name, "Northstar");
    assert!(account.pending.is_none());
    assert_eq!(account.friends.len(), 7);
    assert!(
        account
            .friends
            .iter()
            .any(|f| f.presence == Presence::Online)
    );
    assert!(
        account
            .friends
            .iter()
            .any(|f| f.presence == Presence::Offline)
    );
}
