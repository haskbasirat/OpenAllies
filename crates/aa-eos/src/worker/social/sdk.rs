//! Epic's handles are owned by the worker's platform. No SDK call is made on
//! the launcher thread. The unsigned request ID is opaque ClientData, never
//! dereferenced or used as a callback allocation.
use super::{Account, Backend, Completion, Field, Lookup, Request};
use crate::Presence;
use crate::api::{Api, SocialApi};
use crate::worker::{Done, done, retrying, text};
use eos_sys as sys;
use std::ffi::c_void;
use std::ptr;

pub(in crate::worker) struct Sdk {
    api: SocialApi,
    auth: sys::EOS_HAuth,
    friends: sys::EOS_HFriends,
    user_info: sys::EOS_HUserInfo,
    presence: sys::EOS_HPresence,
    login_notify: sys::EOS_NotificationId,
    friends_notify: sys::EOS_NotificationId,
    presence_notify: sys::EOS_NotificationId,
}

impl Sdk {
    pub(super) fn new(api: &Api, platform: sys::EOS_HPlatform) -> Result<Self, String> {
        let api = api.social().map_err(|name| {
            format!("The Epic SDK lacks {name}. Repair the launcher installation.")
        })?;
        // SAFETY: the worker creates this after Platform_Create, and drops it
        // before Platform_Release.
        let (auth, friends, user_info, presence) = unsafe {
            (
                (api.EOS_Platform_GetAuthInterface)(platform),
                (api.EOS_Platform_GetFriendsInterface)(platform),
                (api.EOS_Platform_GetUserInfoInterface)(platform),
                (api.EOS_Platform_GetPresenceInterface)(platform),
            )
        };
        if auth.is_null() || friends.is_null() || user_info.is_null() || presence.is_null() {
            return Err(
                "Epic account services are unavailable. Repair the launcher installation.".into(),
            );
        }
        let status = sys::EOS_Auth_AddNotifyLoginStatusChangedOptions {
            ApiVersion: sys::EOS_AUTH_ADDNOTIFYLOGINSTATUSCHANGED_API_LATEST as i32,
        };
        let roster = sys::EOS_Friends_AddNotifyFriendsUpdateOptions {
            ApiVersion: sys::EOS_FRIENDS_ADDNOTIFYFRIENDSUPDATE_API_LATEST as i32,
        };
        let changed = sys::EOS_Presence_AddNotifyOnPresenceChangedOptions {
            ApiVersion: sys::EOS_PRESENCE_ADDNOTIFYONPRESENCECHANGED_API_LATEST as i32,
        };
        // SAFETY: handles checked above. Static callbacks only queue copied
        // values. All three registrations are removed in Drop.
        let (login_notify, friends_notify, presence_notify) = unsafe {
            (
                (api.EOS_Auth_AddNotifyLoginStatusChanged)(
                    auth,
                    &status,
                    ptr::null_mut(),
                    Some(login_status),
                ),
                (api.EOS_Friends_AddNotifyFriendsUpdate)(
                    friends,
                    &roster,
                    ptr::null_mut(),
                    Some(friends_changed),
                ),
                (api.EOS_Presence_AddNotifyOnPresenceChanged)(
                    presence,
                    &changed,
                    ptr::null_mut(),
                    Some(presence_changed),
                ),
            )
        };
        let sdk = Self {
            api,
            auth,
            friends,
            user_info,
            presence,
            login_notify,
            friends_notify,
            presence_notify,
        };
        if login_notify == 0 {
            return Err(
                "Epic could not monitor the account session. Restart the launcher and try again."
                    .into(),
            );
        }
        Ok(sdk)
    }
}

impl Drop for Sdk {
    fn drop(&mut self) {
        // SAFETY: Social is dropped before platform release and DLL unload.
        unsafe {
            if self.login_notify != 0 {
                (self.api.EOS_Auth_RemoveNotifyLoginStatusChanged)(self.auth, self.login_notify);
            }
            if self.friends_notify != 0 {
                (self.api.EOS_Friends_RemoveNotifyFriendsUpdate)(self.friends, self.friends_notify);
            }
            if self.presence_notify != 0 {
                (self.api.EOS_Presence_RemoveNotifyOnPresenceChanged)(
                    self.presence,
                    self.presence_notify,
                );
            }
        }
    }
}

fn portal_credentials() -> sys::EOS_Auth_Credentials {
    sys::EOS_Auth_Credentials {
        ApiVersion: sys::EOS_AUTH_CREDENTIALS_API_LATEST as i32,
        Type: sys::EOS_ELoginCredentialType_EOS_LCT_AccountPortal,
        ..Default::default()
    }
}

const SCOPES: i32 = sys::EOS_EAuthScopeFlags_EOS_AS_BasicProfile
    | sys::EOS_EAuthScopeFlags_EOS_AS_FriendsList
    | sys::EOS_EAuthScopeFlags_EOS_AS_Presence;

impl Backend for Sdk {
    fn login(&mut self, request: Request) {
        let credentials = portal_credentials();
        let options = sys::EOS_Auth_LoginOptions {
            ApiVersion: sys::EOS_AUTH_LOGIN_API_LATEST as i32,
            Credentials: &credentials,
            ScopeFlags: SCOPES,
            LoginFlags: 0,
        };
        // SAFETY: SDK copies the options and credentials before returning.
        unsafe {
            (self.api.EOS_Auth_Login)(self.auth, &options, request as *mut c_void, Some(logged_in))
        };
    }

    fn logout(&mut self, request: Request, local: Account) {
        let options = sys::EOS_Auth_LogoutOptions {
            ApiVersion: sys::EOS_AUTH_LOGOUT_API_LATEST as i32,
            LocalUserId: local as sys::EOS_EpicAccountId,
        };
        // SAFETY: local is the SDK's Epic account handle for this session.
        unsafe {
            (self.api.EOS_Auth_Logout)(
                self.auth,
                &options,
                request as *mut c_void,
                Some(logged_out),
            )
        };
    }

    fn query_friends(&mut self, request: Request, local: Account) {
        let options = sys::EOS_Friends_QueryFriendsOptions {
            ApiVersion: sys::EOS_FRIENDS_QUERYFRIENDS_API_LATEST as i32,
            LocalUserId: local as sys::EOS_EpicAccountId,
        };
        // SAFETY: as for logout.
        unsafe {
            (self.api.EOS_Friends_QueryFriends)(
                self.friends,
                &options,
                request as *mut c_void,
                Some(queried),
            )
        };
    }

    fn friends(&self, local: Account) -> Vec<Account> {
        let local = local as sys::EOS_EpicAccountId;
        let count = sys::EOS_Friends_GetFriendsCountOptions {
            ApiVersion: sys::EOS_FRIENDS_GETFRIENDSCOUNT_API_LATEST as i32,
            LocalUserId: local,
        };
        // SAFETY: the worker calls this after a successful query or a cache
        // change. Only accepted friends are eligible for presence queries.
        let total = unsafe { (self.api.EOS_Friends_GetFriendsCount)(self.friends, &count) };
        let mut result = Vec::new();
        for index in 0..total {
            let at = sys::EOS_Friends_GetFriendAtIndexOptions {
                ApiVersion: sys::EOS_FRIENDS_GETFRIENDATINDEX_API_LATEST as i32,
                LocalUserId: local,
                Index: index,
            };
            // SAFETY: index is within the cached list.
            let id = unsafe { (self.api.EOS_Friends_GetFriendAtIndex)(self.friends, &at) };
            if id.is_null() || id == local {
                continue;
            }
            let status = sys::EOS_Friends_GetStatusOptions {
                ApiVersion: sys::EOS_FRIENDS_GETSTATUS_API_LATEST as i32,
                LocalUserId: local,
                TargetUserId: id,
            };
            // SAFETY: both IDs came from the SDK and are non-null.
            if unsafe { (self.api.EOS_Friends_GetStatus)(self.friends, &status) }
                == sys::EOS_EFriendsStatus_EOS_FS_Friends
            {
                result.push(id as Account);
            }
        }
        result
    }

    fn lookup(&mut self, request: Request, local: Account, lookup: Lookup) {
        let local = local as sys::EOS_EpicAccountId;
        let target = lookup.account as sys::EOS_EpicAccountId;
        let tag = request as *mut c_void;
        // SAFETY: both handles belong to the current platform. Options are
        // copied on entry. The SDK returns tag unchanged to the callback.
        unsafe {
            match lookup.field {
                Field::Name => {
                    let options = sys::EOS_UserInfo_QueryUserInfoOptions {
                        ApiVersion: sys::EOS_USERINFO_QUERYUSERINFO_API_LATEST as i32,
                        LocalUserId: local,
                        TargetUserId: target,
                    };
                    (self.api.EOS_UserInfo_QueryUserInfo)(
                        self.user_info,
                        &options,
                        tag,
                        Some(user_info),
                    );
                }
                Field::Presence => {
                    let options = sys::EOS_Presence_QueryPresenceOptions {
                        ApiVersion: sys::EOS_PRESENCE_QUERYPRESENCE_API_LATEST as i32,
                        LocalUserId: local,
                        TargetUserId: target,
                    };
                    (self.api.EOS_Presence_QueryPresence)(
                        self.presence,
                        &options,
                        tag,
                        Some(presence),
                    );
                }
            }
        }
    }

    fn name(&self, local: Account, target: Account) -> Option<String> {
        let options = sys::EOS_UserInfo_CopyUserInfoOptions {
            ApiVersion: sys::EOS_USERINFO_COPYUSERINFO_API_LATEST as i32,
            LocalUserId: local as sys::EOS_EpicAccountId,
            TargetUserId: target as sys::EOS_EpicAccountId,
        };
        let mut data = ptr::null_mut();
        // SAFETY: the copied user information and its strings are valid until
        // Release. Prefer the SDK's sanitized display name.
        unsafe {
            let result = (self.api.EOS_UserInfo_CopyUserInfo)(self.user_info, &options, &mut data);
            if result != sys::EOS_EResult_EOS_Success || data.is_null() {
                return None;
            }
            let name = [(*data).DisplayNameSanitized, (*data).DisplayName]
                .into_iter()
                .map(|p| text(p))
                .find_map(clean_name);
            (self.api.EOS_UserInfo_Release)(data);
            name
        }
    }

    fn status(&self, local: Account, target: Account) -> Presence {
        let options = sys::EOS_Presence_CopyPresenceOptions {
            ApiVersion: sys::EOS_PRESENCE_COPYPRESENCE_API_LATEST as i32,
            LocalUserId: local as sys::EOS_EpicAccountId,
            TargetUserId: target as sys::EOS_EpicAccountId,
        };
        let mut data = ptr::null_mut();
        // SAFETY: the copied presence data is valid until Release.
        unsafe {
            let result = (self.api.EOS_Presence_CopyPresence)(self.presence, &options, &mut data);
            if result != sys::EOS_EResult_EOS_Success || data.is_null() {
                return Presence::Unknown;
            }
            let value = basic_status((*data).Status);
            (self.api.EOS_Presence_Info_Release)(data);
            value
        }
    }
}

fn clean_name(name: String) -> Option<String> {
    let name: String = name.trim().chars().filter(|c| !c.is_control()).collect();
    (!name.is_empty()).then_some(name)
}

fn basic_status(value: i32) -> Presence {
    match value {
        sys::EOS_Presence_EStatus_EOS_PS_Online => Presence::Online,
        sys::EOS_Presence_EStatus_EOS_PS_DoNotDisturb => Presence::DoNotDisturb,
        sys::EOS_Presence_EStatus_EOS_PS_Away => Presence::Away,
        sys::EOS_Presence_EStatus_EOS_PS_ExtendedAway => Presence::ExtendedAway,
        sys::EOS_Presence_EStatus_EOS_PS_Offline => Presence::Offline,
        _ => Presence::Unknown,
    }
}

fn reply(request: *mut c_void, result: i32, account: Account) {
    if !retrying(result) {
        done(Done::Social(Completion::Reply {
            request: request as Request,
            result,
            account,
        }));
    }
}

unsafe extern "C" fn logged_in(info: *const sys::EOS_Auth_LoginCallbackInfo) {
    // SAFETY: Epic provides the callback record for the duration of the call.
    let data = unsafe { &*info };
    if !matches!(
        data.ResultCode,
        sys::EOS_EResult_EOS_Auth_PinGrantCode | sys::EOS_EResult_EOS_Auth_PinGrantPending
    ) {
        reply(
            data.ClientData,
            data.ResultCode,
            data.LocalUserId as Account,
        );
    }
}

macro_rules! callback {
    ($name:ident, $info:ty) => {
        unsafe extern "C" fn $name(info: *const $info) {
            // SAFETY: same lifetime as logged_in.
            let data = unsafe { &*info };
            reply(data.ClientData, data.ResultCode, 0);
        }
    };
}

callback!(logged_out, sys::EOS_Auth_LogoutCallbackInfo);
callback!(queried, sys::EOS_Friends_QueryFriendsCallbackInfo);
callback!(user_info, sys::EOS_UserInfo_QueryUserInfoCallbackInfo);
callback!(presence, sys::EOS_Presence_QueryPresenceCallbackInfo);

unsafe extern "C" fn login_status(info: *const sys::EOS_Auth_LoginStatusChangedCallbackInfo) {
    // SAFETY: same lifetime as logged_in.
    let info = unsafe { &*info };
    if info.CurrentStatus != sys::EOS_ELoginStatus_EOS_LS_LoggedIn {
        done(Done::Social(Completion::Lost(info.LocalUserId as Account)));
    }
}
unsafe extern "C" fn friends_changed(info: *const sys::EOS_Friends_OnFriendsUpdateInfo) {
    // SAFETY: same lifetime as logged_in.
    let info = unsafe { &*info };
    done(Done::Social(Completion::FriendsChanged(
        info.LocalUserId as Account,
    )));
}
unsafe extern "C" fn presence_changed(info: *const sys::EOS_Presence_PresenceChangedCallbackInfo) {
    // SAFETY: same lifetime as logged_in.
    let info = unsafe { &*info };
    done(Done::Social(Completion::PresenceChanged(
        info.LocalUserId as Account,
        info.PresenceUserId as Account,
    )));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the runtime EOS library and local client configuration"]
    fn installed_sdk_supports_the_social_interfaces_without_signing_in() {
        use crate::worker::{Shared, Worker};
        use std::sync::Arc;
        let config = crate::Config::load("OpenAllies", env!("CARGO_PKG_VERSION"), None).unwrap();
        let api = crate::api::load().unwrap();
        let mut worker = Worker::create(api, config, Arc::new(Shared::default())).unwrap();
        let sdk = Sdk::new(&worker.api, worker.platform);
        if let Ok(handles) = &sdk {
            assert_ne!(handles.friends_notify, 0);
            assert_ne!(handles.presence_notify, 0);
            worker.turn();
        }
        let result = sdk.map(drop);
        worker.shutdown();
        result.unwrap();
    }

    #[test]
    fn the_portal_owns_credentials_and_only_read_scopes_are_requested() {
        let c = portal_credentials();
        assert_eq!(c.Type, sys::EOS_ELoginCredentialType_EOS_LCT_AccountPortal);
        assert!(c.Id.is_null() && c.Token.is_null());
        assert_eq!(SCOPES, 1 | 2 | 4);
    }

    #[test]
    fn hidden_presence_is_not_offline_and_names_are_single_line() {
        assert_eq!(basic_status(0), Presence::Offline);
        assert_eq!(basic_status(1), Presence::Online);
        assert_eq!(basic_status(2), Presence::Away);
        assert_eq!(basic_status(3), Presence::ExtendedAway);
        assert_eq!(basic_status(4), Presence::DoNotDisturb);
        assert_eq!(basic_status(1234), Presence::Unknown);
        assert_eq!(clean_name(" \nZoë\t ".into()).as_deref(), Some("Zoë"));
        assert_eq!(clean_name("   ".into()), None);
    }
}
