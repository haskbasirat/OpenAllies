use super::*;

#[derive(Default)]
struct TestBackend {
    logins: Vec<Request>,
    logouts: Vec<(Request, Account)>,
    queries: Vec<(Request, Account)>,
    lookups: Vec<(Request, Lookup)>,
    ids: Vec<Account>,
    names: HashMap<Account, String>,
    statuses: HashMap<Account, Presence>,
}

impl Backend for TestBackend {
    fn login(&mut self, request: Request) {
        self.logins.push(request);
    }
    fn logout(&mut self, request: Request, local: Account) {
        self.logouts.push((request, local));
    }
    fn query_friends(&mut self, request: Request, local: Account) {
        self.queries.push((request, local));
    }
    fn lookup(&mut self, request: Request, _: Account, lookup: Lookup) {
        self.lookups.push((request, lookup));
    }
    fn friends(&self, _: Account) -> Vec<Account> {
        self.ids.clone()
    }
    fn name(&self, _: Account, target: Account) -> Option<String> {
        self.names.get(&target).cloned()
    }
    fn status(&self, _: Account, target: Account) -> Presence {
        self.statuses
            .get(&target)
            .copied()
            .unwrap_or(Presence::Unknown)
    }
}

fn session() -> Social<TestBackend> {
    Social::new(TestBackend::default(), Arc::new(Shared::default()))
}

impl Social<TestBackend> {
    fn events(&self) -> Vec<SocialEvent> {
        std::mem::take(&mut *self.shared.social_events.lock().unwrap())
    }

    fn sign_in_as(&mut self, local: Account) {
        self.login();
        let login = *self.sdk.logins.last().unwrap();
        self.reply(login, OK, local);
        let (request, lookup) = self.sdk.lookups.pop().unwrap();
        assert_eq!(
            lookup,
            Lookup {
                account: local,
                field: Field::Name
            }
        );
        self.sdk.names.insert(local, "Local".into());
        self.reply(request, OK, 0);
        assert_eq!(
            self.events(),
            [SocialEvent::SignedIn {
                display_name: "Local".into()
            }]
        );
        assert_eq!(self.sdk.queries.last(), Some(&(self.request, local)));
    }

    fn list(&mut self, ids: Vec<Account>) {
        self.sdk.ids = ids;
        self.reply(self.sdk.queries.last().unwrap().0, OK, 0);
        self.tick();
    }
}

#[test]
fn account_login_then_out_of_order_lookups_then_coalesced_presence_changes() {
    let mut s = session();
    s.sign_in_as(1);
    s.list(vec![2, 3, 2]);
    assert_eq!(s.sdk.lookups.len(), 4);
    assert!(s.events().is_empty());
    s.sdk.names.insert(2, "Tess".into());
    s.sdk.names.insert(3, "June".into());
    s.sdk.statuses.insert(2, Presence::Online);
    while let Some((request, lookup)) = s.sdk.lookups.pop() {
        let hidden = lookup
            == Lookup {
                account: 3,
                field: Field::Presence,
            };
        s.reply(
            request,
            if hidden {
                sys::EOS_EResult_EOS_NotFound
            } else {
                OK
            },
            0,
        );
    }
    s.tick();
    assert_eq!(
        s.events(),
        [SocialEvent::Friends(vec![
            EpicFriend {
                display_name: "Tess".into(),
                presence: Presence::Online
            },
            EpicFriend {
                display_name: "June".into(),
                presence: Presence::Unknown
            },
        ])]
    );
    s.sdk.statuses.insert(3, Presence::Away);
    s.complete(Completion::PresenceChanged(1, 3));
    s.tick();
    s.sdk.statuses.insert(3, Presence::Offline);
    s.complete(Completion::PresenceChanged(1, 3));
    s.tick();
    assert!(
        matches!(&*s.events(), [SocialEvent::Friends(rows)] if rows[1].presence == Presence::Offline)
    );
    s.sdk.ids.clear();
    s.complete(Completion::FriendsChanged(1));
    s.tick();
    assert_eq!(s.events(), [SocialEvent::Friends(vec![])]);
    assert_eq!(s.sdk.queries.len(), 1);
}

#[test]
fn refresh_requeries_cached_profiles_and_rejects_overlapping_requests() {
    let mut s = session();
    s.sign_in_as(1);
    s.sdk.names.insert(2, "Tess".into());
    s.sdk.statuses.insert(2, Presence::Online);
    s.list(vec![2]);
    assert!(s.sdk.lookups.is_empty());
    assert!(matches!(&*s.events(), [SocialEvent::Friends(rows)] if rows.len() == 1));
    s.refresh();
    s.refresh();
    assert_eq!(s.sdk.queries.len(), 1);
    assert_eq!(s.sdk.lookups.len(), 2);
    s.sdk.names.insert(2, "June".into());
    while let Some((request, lookup)) = s.sdk.lookups.pop() {
        s.reply(
            request,
            if lookup.field == Field::Name {
                OK
            } else {
                sys::EOS_EResult_EOS_NotFound
            },
            0,
        );
    }
    s.tick();
    assert_eq!(
        s.events(),
        [SocialEvent::Friends(vec![EpicFriend {
            display_name: "June".into(),
            presence: Presence::Unknown
        }])]
    );
}

#[test]
fn refresh_retries_a_failed_initial_query_and_caches_even_an_empty_roster() {
    let mut s = session();
    s.sign_in_as(1);
    let first = s.request;
    s.reply(first, sys::EOS_EResult_EOS_NoConnection, 0);
    assert!(matches!(&*s.events(), [SocialEvent::FriendsFailed(_)]));
    s.refresh();
    assert_eq!(s.sdk.queries.len(), 2);
    assert_ne!(s.request, first);
    s.list(vec![]);
    assert_eq!(s.events(), [SocialEvent::Friends(vec![])]);

    s.refresh();
    s.tick();
    assert_eq!(s.events(), [SocialEvent::Friends(vec![])]);
    assert_eq!(s.sdk.queries.len(), 2);
    assert!(s.sdk.lookups.is_empty());

    // A cache change while the player has the panel open should appear on
    // refresh even if the SDK notification is still queued.
    s.sdk.ids = vec![7];
    s.refresh();
    assert_eq!(s.sdk.lookups.len(), 2);
    s.sdk.names.insert(7, "Jamie".into());
    s.sdk.statuses.insert(7, Presence::Away);
    while let Some((request, _)) = s.sdk.lookups.pop() {
        s.reply(request, OK, 0);
    }
    s.tick();
    assert_eq!(
        s.events(),
        [SocialEvent::Friends(vec![EpicFriend {
            display_name: "Jamie".into(),
            presence: Presence::Away,
        }])]
    );
    s.sdk.statuses.insert(7, Presence::Online);
    s.complete(Completion::PresenceChanged(1, 7));
    s.tick();
    assert!(
        matches!(&*s.events(), [SocialEvent::Friends(rows)] if rows[0].presence == Presence::Online)
    );
    // A removal mid-refresh must take effect before publishing the new list.
    s.refresh();
    s.sdk.ids.clear();
    s.complete(Completion::FriendsChanged(1));
    s.tick();
    assert!(s.events().is_empty());
    while let Some((request, _)) = s.sdk.lookups.pop() {
        s.reply(request, OK, 0);
    }
    s.tick();
    assert_eq!(s.events(), [SocialEvent::Friends(vec![])]);
    assert_eq!(s.sdk.queries.len(), 2);
}

#[test]
fn timed_out_or_cancelled_login_may_retry_but_the_old_account_cannot_leak() {
    let mut s = session();
    s.login();
    s.login();
    assert_eq!(s.sdk.logins.len(), 1);
    let old = s.request;
    s.started -= LOGIN_TIMEOUT;
    s.tick();
    assert!(matches!(&*s.events(), [SocialEvent::SignInFailed(text)]
        if text.contains("timed out") && text.contains("Epic 27") && text.contains("new tab")));
    s.login();
    assert_eq!(s.sdk.logins.len(), 2);
    assert_ne!(s.request, old);
    s.tick();
    s.reply(old, OK, 7);
    assert_eq!(s.local, 0);
    assert!(s.events().is_empty());
    s.reply(s.request, sys::EOS_EResult_EOS_Canceled, 0);
    assert!(matches!(&*s.events(), [SocialEvent::SignInFailed(text)] if text.contains("Canceled")));
    s.sign_in_as(8);
    s.list(vec![]);
    assert_eq!(s.events(), [SocialEvent::Friends(vec![])]);
    assert_eq!(s.sdk.queries.len(), 1);
}

#[test]
fn portal_failures_offer_a_fresh_tab_and_ignore_stale_callbacks_on_retry() {
    for (result, reason) in [
        (sys::EOS_EResult_EOS_TimedOut, "timed out"),
        (sys::EOS_EResult_EOS_Auth_Expired, "expired"),
        (sys::EOS_EResult_EOS_Auth_PinGrantExpired, "expired"),
        (sys::EOS_EResult_EOS_Auth_ExternalAuthExpired, "expired"),
        (
            sys::EOS_EResult_EOS_Auth_OriginatingExchangeCodeSessionExpired,
            "expired",
        ),
        (sys::EOS_EResult_EOS_Auth_ExchangeCodeNotFound, "code"),
        (sys::EOS_EResult_EOS_InvalidAuth, "verify"),
        (sys::EOS_EResult_EOS_InvalidCredentials, "verify"),
        (sys::EOS_EResult_EOS_Auth_InvalidToken, "verify"),
    ] {
        let mut s = session();
        s.login();
        let first = s.request;
        s.reply(first, result, 0);
        assert_ne!(s.request, first);
        assert!(
            matches!(&*s.events(), [SocialEvent::SignInFailed(text)]
            if text.contains(reason) && text.contains("Sign in with Epic")
                && text.contains("new tab") && !text.contains("connection")),
            "{result}"
        );
        s.login();
        let second = s.request;
        assert_ne!(first, second);
        assert_eq!(s.sdk.logins, [first, second]);
        s.reply(first, OK, 7);
        s.reply(first, result, 0);
        assert!(s.sdk.lookups.is_empty() && s.events().is_empty());
        s.reply(second, OK, 8);
        s.reply(s.request, OK, 0);
        assert!(matches!(&*s.events(), [SocialEvent::SignedIn { .. }]));
        assert_eq!(s.sdk.queries, [(s.request, 8)]);
    }
    for code in [
        sys::EOS_EResult_EOS_NoConnection,
        sys::EOS_EResult_EOS_NetworkDisconnected,
    ] {
        assert!(sign_in_problem(code).contains("connection"));
        assert!(!sign_in_problem(code).contains("new tab"));
    }
}

#[test]
fn failed_query_does_not_report_an_empty_list_or_resurrect_cached_data() {
    let mut s = session();
    s.sign_in_as(1);
    // No snapshot from this session yet. Ignore old cache entries and
    // notifications until a query for the current session succeeds.
    s.sdk.ids = vec![2];
    s.sdk.names.insert(2, "Previous".into());
    s.sdk.statuses.insert(2, Presence::Online);
    let old = s.request;
    s.complete(Completion::FriendsChanged(1));
    s.started -= QUERY_TIMEOUT;
    s.tick();
    s.reply(old, OK, 0);
    s.complete(Completion::FriendsChanged(1));
    s.tick();
    assert!(
        matches!(&*s.events(), [SocialEvent::FriendsFailed(message)] if message.contains("connection"))
    );
    s.refresh();
    s.reply(s.request, sys::EOS_EResult_EOS_MissingPermissions, 0);
    assert!(
        matches!(&*s.events(), [SocialEvent::FriendsFailed(message)] if message.contains("permissions"))
    );
    s.refresh();
    s.reply(s.request, sys::EOS_EResult_EOS_InvalidAuth, 0);
    assert!(matches!(&*s.events(), [SocialEvent::SignedOut(_)]));
}

#[test]
fn pending_lookups_are_bounded_and_slow_friends_do_not_block_forever() {
    let mut s = session();
    s.sign_in_as(1);
    s.list((2..102).collect());
    assert_eq!(s.active.len(), MAX_ACTIVE);
    assert_eq!(s.sdk.lookups.len(), MAX_ACTIVE);
    let request = s.sdk.lookups[0].0;
    s.reply(request, OK, 0);
    s.reply(request, OK, 0);
    assert_eq!(s.sdk.lookups.len(), MAX_ACTIVE + 1);
    s.started -= QUERY_TIMEOUT;
    s.tick();
    assert!(s.active.is_empty() && s.pending.is_empty());
    assert!(matches!(&*s.events(), [SocialEvent::Friends(rows)] if rows.len() == 100));
}

#[test]
fn sign_out_invalidates_pending_callbacks_even_if_the_same_account_returns() {
    let mut s = session();
    s.sign_in_as(1);
    s.list(vec![2]);
    let stale = s.sdk.lookups[0].0;
    s.logout();
    assert_eq!(s.sdk.logouts, [(s.request, 1)]);
    let logout = s.request;
    s.complete(Completion::Lost(1));
    s.reply(logout, OK, 0);
    assert_eq!(
        s.events(),
        [SocialEvent::SignedOut("Signed out of Epic.".into())]
    );
    s.sign_in_as(1);
    assert_eq!(s.sdk.queries.len(), 2);
    s.reply(stale, OK, 0);
    s.complete(Completion::Lost(9));
    s.list(vec![]);
    assert_eq!(s.events(), [SocialEvent::Friends(vec![])]);
    s.logout();
    s.reply(s.request, sys::EOS_EResult_EOS_NoConnection, 0);
    assert!(matches!(&*s.events(), [SocialEvent::SignOutFailed(_)]));
    s.complete(Completion::Lost(1));
    assert!(matches!(&*s.events(), [SocialEvent::SignedOut(_)]));
    assert!(s.rows.is_empty());
}
