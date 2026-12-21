use super::plan::{Rect, Status};
use super::wallpaper::Desktop;
use block2::RcBlock;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;
use std::ptr::NonNull;
use std::sync::Once;
use std::sync::atomic::{AtomicUsize, Ordering};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

const DESKTOP_WINDOW_LEVEL_KEY: i32 = 2;
const CAN_JOIN_ALL_SPACES: usize = 1 << 0;
const STATIONARY: usize = 1 << 4;
const IGNORES_CYCLE: usize = 1 << 6;
const FULL_SCREEN_NONE: usize = 1 << 9;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowLevelForKey(key: i32) -> i32;
    fn CGSessionCopyCurrentDictionary() -> *mut AnyObject;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const std::ffi::c_void);
}

const SCREEN_LOCKED_KEY: &str = "CGSSessionScreenIsLocked";

const NO_EVENT: usize = usize::MAX;
static LAST_EVENT: AtomicUsize = AtomicUsize::new(NO_EVENT);
static OBSERVE: Once = Once::new();
static NO_APP_NAP: Once = Once::new();
const ACTIVITY_USER_INITIATED_ALLOWING_IDLE_SYSTEM_SLEEP: u64 = 0x00FF_FFFF & !(1 << 20);

fn opt_out_of_app_nap() {
    let reason = NSString::from_str("wallpaper frames on every screen");
    unsafe {
        let info: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
        let activity: *mut AnyObject = msg_send![
            info,
            beginActivityWithOptions: ACTIVITY_USER_INITIATED_ALLOWING_IDLE_SYSTEM_SLEEP,
            reason: &*reason
        ];
        if activity.is_null() {
            crate::logfile::error("App Nap opt-out failed; wallpaper frames may slow down");
        } else {
            let _: *mut AnyObject = msg_send![activity, retain];
        }
    }
}

struct Watched {
    name: &'static str,
    workspace: bool,
    reason: &'static str,
}

const WATCHED: [Watched; 3] = [
    Watched {
        name: "NSWorkspaceDidWakeNotification",
        workspace: true,
        reason: "system woke",
    },
    Watched {
        name: "NSWorkspaceScreensDidWakeNotification",
        workspace: true,
        reason: "screens woke",
    },
    Watched {
        name: "NSApplicationDidChangeScreenParametersNotification",
        workspace: false,
        reason: "screen parameters changed",
    },
];

fn observe() {
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let workspace_center: *mut AnyObject = msg_send![workspace, notificationCenter];
        let default_center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
        for (index, watched) in WATCHED.iter().enumerate() {
            let center = if watched.workspace {
                workspace_center
            } else {
                default_center
            };
            if center.is_null() {
                continue;
            }
            let block = RcBlock::new(move |_: NonNull<AnyObject>| {
                LAST_EVENT.store(index, Ordering::Relaxed);
            });
            let name = NSString::from_str(watched.name);
            let _: *mut AnyObject = msg_send![
                center,
                addObserverForName: &*name,
                object: std::ptr::null_mut::<AnyObject>(),
                queue: std::ptr::null_mut::<AnyObject>(),
                usingBlock: &*block
            ];
        }
    }
}

#[must_use]
pub fn session_locked() -> bool {
    unsafe {
        let session = CGSessionCopyCurrentDictionary();
        if session.is_null() {
            return false;
        }
        let key = NSString::from_str(SCREEN_LOCKED_KEY);
        let value: *mut AnyObject = msg_send![session, objectForKey: &*key];
        let locked = !value.is_null() && {
            let on: bool = msg_send![value, boolValue];
            on
        };
        CFRelease(session.cast());
        locked
    }
}

#[derive(Default)]
pub struct MacDesktop;

impl Desktop for MacDesktop {
    fn adopt(&mut self, window: &Window, _: Rect) -> anyhow::Result<()> {
        let RawWindowHandle::AppKit(handle) = window.window_handle()?.as_raw() else {
            anyhow::bail!("not an AppKit window");
        };
        let view = handle.ns_view.as_ptr().cast::<AnyObject>();
        unsafe {
            let ns_window: *mut AnyObject = msg_send![view, window];
            anyhow::ensure!(!ns_window.is_null(), "NSView has no window");
            let level = isize::try_from(CGWindowLevelForKey(DESKTOP_WINDOW_LEVEL_KEY))?;
            let _: () = msg_send![ns_window, setLevel: level];
            let behavior = CAN_JOIN_ALL_SPACES | STATIONARY | IGNORES_CYCLE | FULL_SCREEN_NONE;
            let _: () = msg_send![ns_window, setCollectionBehavior: behavior];
            let _: () = msg_send![ns_window, setIgnoresMouseEvents: true];
            let _: () = msg_send![ns_window, setHasShadow: false];
            let _: () = msg_send![ns_window, setCanHide: false];
        }
        Ok(())
    }

    fn poll(&mut self) -> Status {
        OBSERVE.call_once(observe);
        NO_APP_NAP.call_once(opt_out_of_app_nap);
        Status {
            paused: session_locked() || crate::platform::displays_asleep(),
            ..Status::default()
        }
    }

    fn layout_event(&mut self) -> Option<&'static str> {
        let index = LAST_EVENT.swap(NO_EVENT, Ordering::Relaxed);
        WATCHED.get(index).map(|w| w.reason)
    }
}
