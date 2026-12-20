//! The launcher's Epic account session. Only the platform worker owns this.
//! Each operation gets a distinct opaque ID, so a late callback can never
//! populate a newer query or another account's list.
mod sdk;
#[cfg(test)]
mod tests;

use super::{Shared, Worker};
use crate::{EpicFriend, Presence, SocialEvent};
use eos_sys as sys;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

type Request = usize;
type Account = usize; // an EOS_EpicAccountId from this platform
const MAX_ACTIVE: usize = 8;
const LOGIN_TIMEOUT: Duration = Duration::from_secs(180);
const NAME_TIMEOUT: Duration = Duration::from_secs(8);
const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
const OK: i32 = sys::EOS_EResult_EOS_Success;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Name,
    Presence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Lookup {
    account: Account,
    field: Field,
}

/// Only the worker calls this backend. The unit tests drive the same request
/// and completion flow without a browser, network or SDK.
pub(super) trait Backend {
    fn login(&mut self, request: Request);
    fn logout(&mut self, request: Request, local: Account);
    fn query_friends(&mut self, request: Request, local: Account);
    fn lookup(&mut self, request: Request, local: Account, lookup: Lookup);
    fn friends(&self, local: Account) -> Vec<Account>;
    fn name(&self, local: Account, target: Account) -> Option<String>;
    fn status(&self, local: Account, target: Account) -> Presence;
}

pub(super) enum Completion {
    Reply {
        request: Request,
        result: i32,
        account: Account,
    },
    Lost(Account),
    FriendsChanged(Account),
    PresenceChanged(Account, Account),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Login,
    LocalName,
    Query,
    Details,
    Logout,
}

pub(super) struct Social<B = sdk::Sdk> {
    sdk: B,
    shared: Arc<Shared>,
    local: Account,
    phase: Phase,
    request: Request,
    started: Instant,
    rows: HashMap<Account, EpicFriend>,
    pending: VecDeque<Lookup>,
    active: HashMap<Request, Lookup>,
    has_list: bool,
    friends_changed: bool,
    dirty: bool,
}

impl Worker {
    pub(super) fn sign_in_epic(&mut self) {
        if self.social.is_none() {
            let sdk = match sdk::Sdk::new(&self.api, self.platform) {
                Ok(sdk) => sdk,
                Err(why) => {
                    self.shared.social_event(SocialEvent::SignInFailed(why));
                    return;
                }
            };
            // The portal may log login URLs or opaque request data. Only
            // structured result codes should reach the launcher.
            if let Some(set) = self.api.log_set_level {
                // SAFETY: EOS_LOG_Off (0) on this platform's log categories.
                unsafe {
                    let _ = set(crate::api::LOG_ALL_CATEGORIES, 0);
                }
            }
            self.social = Some(Social::new(sdk, self.shared.clone()));
        }
        if let Some(social) = &mut self.social {
            social.login();
        }
    }
}

impl<B: Backend> Social<B> {
    fn new(sdk: B, shared: Arc<Shared>) -> Self {
        Self {
            sdk,
            shared,
            local: 0,
            phase: Phase::Idle,
            request: 0,
            started: Instant::now(),
            rows: HashMap::new(),
            pending: VecDeque::new(),
            active: HashMap::new(),
            has_list: false,
            friends_changed: false,
            dirty: false,
        }
    }

    fn next(&mut self) -> Request {
        self.request = self.request.wrapping_add(1).max(1);
        self.request
    }

    fn start(&mut self, phase: Phase) {
        self.phase = phase;
        self.started = Instant::now();
        self.active.clear();
        self.pending.clear();
        self.next();
    }

    fn login(&mut self) {
        if self.phase != Phase::Idle {
            return;
        }
        if self.local != 0 {
            self.signed_in();
            return;
        }
        self.start(Phase::Login);
        self.sdk.login(self.request);
    }

    fn signed_in(&mut self) {
        let display_name = self
            .sdk
            .name(self.local, self.local)
            .unwrap_or_else(|| "Epic account".into());
        self.shared
            .social_event(SocialEvent::SignedIn { display_name });
        self.phase = Phase::Idle;
        self.refresh();
    }

    pub(super) fn refresh(&mut self) {
        if self.phase != Phase::Idle {
            return;
        }
        if self.local == 0 {
            self.shared.social_event(SocialEvent::FriendsFailed(
                "Sign in to Epic to see friends.".into(),
            ));
            return;
        }
        // Epic maintains the cached roster after the first successful query
        // of each sign-in. An empty roster is still a valid cache.
        if self.has_list {
            self.enumerate(true);
        } else {
            self.start(Phase::Query);
            self.sdk.query_friends(self.request, self.local);
        }
    }

    pub(super) fn logout(&mut self) {
        if self.phase == Phase::Logout {
            return;
        }
        if self.local == 0 {
            self.signed_out();
            return;
        }
        self.start(Phase::Logout);
        self.sdk.logout(self.request, self.local);
    }

    fn signed_out(&mut self) {
        let voluntary = self.phase == Phase::Logout || self.local == 0;
        self.start(Phase::Idle);
        self.local = 0;
        self.rows.clear();
        self.has_list = false;
        self.friends_changed = false;
        self.dirty = false;
        self.shared
            .social_event(SocialEvent::SignedOut(if voluntary {
                "Signed out of Epic.".into()
            } else {
                "Your Epic session ended. Sign in again to see friends.".into()
            }));
    }

    pub(super) fn complete(&mut self, event: Completion) {
        match event {
            Completion::Reply {
                request,
                result,
                account,
            } => self.reply(request, result, account),
            Completion::Lost(local) if local != 0 && local == self.local => self.signed_out(),
            Completion::FriendsChanged(local) if self.has_list && local == self.local => {
                self.friends_changed = true;
            }
            Completion::PresenceChanged(local, target) if local == self.local => {
                if let Some(friend) = self.rows.get_mut(&target) {
                    let updated = self.sdk.status(local, target);
                    self.dirty |= friend.presence != updated;
                    friend.presence = updated;
                }
            }
            _ => {}
        }
    }

    fn reply(&mut self, request: Request, result: i32, account: Account) {
        if self.phase == Phase::Details {
            let Some(task) = self.active.remove(&request) else {
                return;
            };
            if result == OK
                && let Some(friend) = self.rows.get_mut(&task.account)
            {
                match task.field {
                    Field::Name => {
                        if let Some(name) = self.sdk.name(self.local, task.account) {
                            friend.display_name = name;
                        }
                    }
                    Field::Presence => friend.presence = self.sdk.status(self.local, task.account),
                }
            }
            self.dispatch();
            return;
        }
        if self.request != request {
            return;
        }
        match self.phase {
            Phase::Login if result == OK && account != 0 => {
                self.local = account;
                self.start(Phase::LocalName);
                self.sdk.lookup(
                    self.request,
                    account,
                    Lookup {
                        account,
                        field: Field::Name,
                    },
                );
            }
            Phase::Login => {
                // Retire the portal request immediately, including when our
                // own timeout fires before the SDK sends its final callback.
                self.start(Phase::Idle);
                self.shared
                    .social_event(SocialEvent::SignInFailed(sign_in_problem(result)));
            }
            Phase::LocalName => self.signed_in(),
            Phase::Query if result == OK => {
                self.has_list = true;
                self.enumerate(false);
            }
            Phase::Query
                if matches!(
                    result,
                    sys::EOS_EResult_EOS_InvalidUser
                        | sys::EOS_EResult_EOS_InvalidAuth
                        | sys::EOS_EResult_EOS_Auth_Expired
                ) =>
            {
                self.signed_out()
            }
            Phase::Query => {
                self.phase = Phase::Idle;
                self.rows.clear();
                self.has_list = false;
                self.dirty = false;
                self.friends_changed = false;
                self.shared.social_event(SocialEvent::FriendsFailed(problem(
                    "Loading Epic Friends",
                    result,
                )));
            }
            Phase::Logout if result == OK || result == sys::EOS_EResult_EOS_NotFound => {
                self.signed_out()
            }
            Phase::Logout => {
                self.phase = Phase::Idle;
                self.shared
                    .social_event(SocialEvent::SignOutFailed(problem("Epic sign-out", result)));
            }
            _ => {}
        }
    }

    fn enumerate(&mut self, refresh: bool) {
        self.start(Phase::Details);
        self.friends_changed = false;
        self.rows.clear();
        for account in self.sdk.friends(self.local) {
            if self.rows.contains_key(&account) {
                continue;
            }
            let name = self.sdk.name(self.local, account);
            let presence = if refresh {
                Presence::Unknown
            } else {
                self.sdk.status(self.local, account)
            };
            if refresh || name.is_none() {
                self.pending.push_back(Lookup {
                    account,
                    field: Field::Name,
                });
            }
            if presence == Presence::Unknown {
                self.pending.push_back(Lookup {
                    account,
                    field: Field::Presence,
                });
            }
            self.rows.insert(
                account,
                EpicFriend {
                    display_name: name.unwrap_or_else(|| "Name unavailable".into()),
                    presence,
                },
            );
        }
        self.dispatch();
    }

    fn dispatch(&mut self) {
        while self.active.len() < MAX_ACTIVE {
            let Some(task) = self.pending.pop_front() else {
                break;
            };
            let request = self.next();
            self.active.insert(request, task);
            self.sdk.lookup(request, self.local, task);
        }
        if self.active.is_empty() {
            self.phase = Phase::Idle;
            self.dirty = true;
        }
    }

    /// Coalesce notifications from the same platform tick and read any
    /// membership changes from Epic's cache once pending lookups finish.
    pub(super) fn tick(&mut self) {
        let timeout = match self.phase {
            Phase::Login => LOGIN_TIMEOUT,
            Phase::LocalName => NAME_TIMEOUT,
            _ => QUERY_TIMEOUT,
        };
        if self.phase != Phase::Idle && self.started.elapsed() >= timeout {
            if self.phase == Phase::Details {
                // Keep any profiles already returned. A hidden or missing
                // status remains unknown, never "offline".
                self.start(Phase::Idle);
                self.dirty = true;
            } else {
                self.reply(self.request, sys::EOS_EResult_EOS_TimedOut, 0);
            }
        }
        if self.phase == Phase::Idle && self.friends_changed {
            self.enumerate(false);
        }
        if self.phase == Phase::Idle && self.dirty {
            self.dirty = false;
            let mut rows: Vec<_> = self.rows.values().cloned().collect();
            rows.sort_by_cached_key(|row| (row.presence, row.display_name.to_lowercase()));
            self.shared.social_event(SocialEvent::Friends(rows));
        }
    }
}

// Only portal sign-in opens a browser. Friends queries and sign-out use the
// same SDK result codes but require different recovery instructions.
fn sign_in_problem(code: i32) -> String {
    let reason = match code {
        sys::EOS_EResult_EOS_TimedOut => "Sign-in timed out",
        sys::EOS_EResult_EOS_Auth_Expired
        | sys::EOS_EResult_EOS_Auth_PinGrantExpired
        | sys::EOS_EResult_EOS_Auth_ExternalAuthExpired
        | sys::EOS_EResult_EOS_Auth_OriginatingExchangeCodeSessionExpired => {
            "The sign-in request expired"
        }
        sys::EOS_EResult_EOS_Auth_ExchangeCodeNotFound => "Epic couldn’t find the sign-in code",
        sys::EOS_EResult_EOS_InvalidAuth
        | sys::EOS_EResult_EOS_InvalidCredentials
        | sys::EOS_EResult_EOS_Auth_InvalidToken => "Epic couldn’t verify this sign-in",
        _ => return problem("Epic sign-in", code),
    };
    format!(
        "{reason} (Epic {code}). Close the old tab, select “Sign in with Epic” again and finish in the new tab."
    )
}

fn problem(operation: &str, code: i32) -> String {
    let hint = match code {
        sys::EOS_EResult_EOS_Canceled => "Canceled. Try again when ready.",
        sys::EOS_EResult_EOS_NoConnection
        | sys::EOS_EResult_EOS_NetworkDisconnected
        | sys::EOS_EResult_EOS_TimedOut => "Check your connection and try again.",
        sys::EOS_EResult_EOS_TooManyRequests => "Wait a minute and try again.",
        sys::EOS_EResult_EOS_Auth_AccountPortalLoadError => {
            "Check your default browser and try again."
        }
        sys::EOS_EResult_EOS_Auth_ScopeConsentRequired => {
            "Allow profile, friends list and presence access in Epic's sign-in window."
        }
        sys::EOS_EResult_EOS_AccessDenied
        | sys::EOS_EResult_EOS_MissingPermissions
        | sys::EOS_EResult_EOS_Auth_ApplicationNotFound
        | sys::EOS_EResult_EOS_Auth_WrongClient
        | sys::EOS_EResult_EOS_NotConfigured
        | sys::EOS_EResult_EOS_Auth_ScopeNotFound => {
            "Ask the developer to check Epic Account Services access and Friends permissions for this build."
        }
        _ => "Try again. If this continues, report the Epic error code.",
    };
    format!("{operation} failed (Epic {code}). {hint}")
}
