use super::plan::{Rect, Status};
use super::wallpaper::Desktop;
use objc2::msg_send;
use objc2::runtime::AnyObject;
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
        Status::default()
    }
}
