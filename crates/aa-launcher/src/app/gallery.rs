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
