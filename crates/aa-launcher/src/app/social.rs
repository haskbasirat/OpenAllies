//! The launcher owns one Epic account session. The game signs in separately
//! as a device user in its own process. No account data enters launcher settings.
use super::{CURRENT_VERSION, Duration, egui, library};
use aa_eos::{Config, EpicFriend, Event, Presence, Service, SocialEvent, StartError};

#[derive(Default)]
pub(super) struct Session {
    service: Option<Service>,
    pub state: State,
    pub error: Option<String>,
}

#[derive(Default)]
pub(super) enum State {
    #[default]
    SignedOut,
    SigningIn,
    SignedIn(Account),
    Stopped,
}

pub(super) struct Account {
    pub display_name: String,
    pub friends: Vec<EpicFriend>,
    pub pending: Option<Action>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Refresh,
    SignOut,
}

// Keep unknown presence distinct from offline, even when a user has allowed
// access to their name but not to their activity.
pub(super) fn group(presence: &Presence) -> &'static str {
    match presence {
        Presence::Offline => "Offline",
        Presence::Unknown => "Status unavailable",
        _ => "Online",
    }
}

impl Session {
    /// Only called by the explicit sign-in button. The SDK cannot start a
    /// second time in this process, so reuse it across logouts and retries.
    pub fn sign_in(&mut self) {
        if !matches!(self.state, State::SignedOut) {
            return;
        }
        if self.service.is_none() {
            let cache = library::profile()
                .and_then(|dir| std::path::absolute(dir.join("eos-launcher")).ok());
            let started = Config::load("OpenAllies", CURRENT_VERSION, cache)
                .map_err(StartError::Config)
                .and_then(Service::start);
            match started {
                Ok(service) => self.service = Some(service),
                Err(error) => {
                    self.error = Some(
                        match error {
                            StartError::Config(_) | StartError::Library(_) => {
                                "Epic sign-in is unavailable in this copy."
                            }
                            StartError::AlreadyStarted => {
                                self.state = State::Stopped;
                                "Restart the launcher to reconnect to Epic."
                            }
                        }
                        .into(),
                    );
                    return;
                }
            }
        }
        if let Some(service) = &self.service {
            self.state = State::SigningIn;
            self.error = None;
            service.sign_in_epic();
        }
    }

    pub fn request(&mut self, action: Action) {
        let (State::SignedIn(account), Some(service)) = (&mut self.state, &self.service) else {
            return;
        };
        if account.pending == Some(Action::SignOut) || account.pending == Some(action) {
            return;
        }
        self.error = None;
        account.pending = Some(action);
        match action {
            Action::Refresh => service.refresh_friends(),
            Action::SignOut => service.sign_out_epic(),
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(service) = &self.service else {
            return;
        };
        // Drain both queues even off the Friends page. SDK diagnostics can
        // contain private data and must never be shown or logged here.
        if service
            .poll()
            .iter()
            .any(|e| matches!(e, Event::StartFailed(_)))
            || service.finished()
        {
            self.state = State::Stopped;
            self.error =
                Some("Epic Online Services stopped. Restart the launcher to reconnect.".into());
            self.service = None;
            return;
        }
        for event in service.poll_social() {
            self.event(event);
        }
        if matches!(
            self.state,
            State::SigningIn
                | State::SignedIn(Account {
                    pending: Some(_),
                    ..
                })
        ) {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }

    pub(super) fn event(&mut self, event: SocialEvent) {
        match (&mut self.state, event) {
            (State::SigningIn, SocialEvent::SignedIn { display_name }) => {
                self.state = State::SignedIn(Account {
                    display_name,
                    friends: Vec::new(),
                    // The service requests the first list on successful login.
                    pending: Some(Action::Refresh),
                });
                self.error = None;
            }
            (State::SigningIn, SocialEvent::SignInFailed(why) | SocialEvent::SignedOut(why)) => {
                self.state = State::SignedOut;
                self.error = Some(why);
            }
            (State::SignedIn(account), SocialEvent::Friends(friends))
                if account.pending != Some(Action::SignOut) =>
            {
                account.friends = friends;
                account.pending = None;
                self.error = None;
            }
            (State::SignedIn(account), SocialEvent::FriendsFailed(why))
                if account.pending != Some(Action::SignOut) =>
            {
                account.friends.clear();
                account.pending = None;
                self.error = Some(why);
            }
            (State::SignedIn(account), SocialEvent::SignOutFailed(why))
                if account.pending == Some(Action::SignOut) =>
            {
                account.pending = None;
                self.error = Some(why);
            }
            (State::SignedIn(account), SocialEvent::SignedOut(why)) => {
                self.error = (account.pending != Some(Action::SignOut)).then_some(why);
                self.state = State::SignedOut;
            }
            // Late query callbacks must never repopulate a signed-out list.
            _ => {}
        }
    }
}
