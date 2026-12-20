//! The launcher's view of Epic Account Services. Account handles, credentials,
//! user IDs and all other profile fields stay off the UI thread.

/// The basic status Epic shares with this application.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Presence {
    Online,
    DoNotDisturb,
    Away,
    ExtendedAway,
    Offline,
    /// The account does not share presence, or the lookup failed.
    Unknown,
}

impl Presence {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Online => "Online",
            Self::Away => "Away",
            Self::ExtendedAway => "Extended away",
            Self::DoNotDisturb => "Do not disturb",
            Self::Offline => "Offline",
            Self::Unknown => "Status unavailable",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EpicFriend {
    pub display_name: String,
    pub presence: Presence,
}

/// Events for [`crate::Service::poll_social`]. A successful sign-in starts a
/// friends query automatically. Sign-out invalidates every previous snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SocialEvent {
    SignedIn { display_name: String },
    SignInFailed(String),
    /// Accepted friends sorted by presence, then lowercase display name.
    Friends(Vec<EpicFriend>),
    FriendsFailed(String),
    SignedOut(String),
    SignOutFailed(String),
}
