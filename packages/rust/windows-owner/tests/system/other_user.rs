use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::{
    ImpersonateLoggedOnUser, LOGON32_LOGON_NETWORK, LOGON32_PROVIDER_DEFAULT, LogonUserW,
    RevertToSelf,
};
use windows::core::{HSTRING, w};

use crate::support::required;

pub struct OtherUser(OwnedHandle);

impl OtherUser {
    pub fn log_on() -> Self {
        let name = HSTRING::from(required("OTHER_USER_NAME").as_os_str());
        let password = HSTRING::from(required("OTHER_USER_PASSWORD").as_os_str());
        let mut token = HANDLE::default();
        // SAFETY: the texts end with a zero and the new handle goes to a live local.
        unsafe {
            LogonUserW(
                &name,
                w!("."),
                &password,
                LOGON32_LOGON_NETWORK,
                LOGON32_PROVIDER_DEFAULT,
                &raw mut token,
            )
        }
        .expect("log on");
        // SAFETY: the handle is new and nothing else closes it.
        Self(unsafe { OwnedHandle::from_raw_handle(token.0) })
    }

    pub fn act<T>(&self, action: impl FnOnce() -> T) -> T {
        // SAFETY: the token is open; this thread returns to its own rights below.
        unsafe { ImpersonateLoggedOnUser(HANDLE(self.0.as_raw_handle())) }.expect("impersonate");
        let result = action();
        // SAFETY: the call takes no arguments and only drops the rights taken above.
        unsafe { RevertToSelf() }.expect("own rights");
        result
    }
}
