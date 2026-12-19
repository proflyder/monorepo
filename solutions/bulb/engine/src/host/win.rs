use super::plan::{self, Child, Monitor, Rect, Status};
use super::wallpaper::Desktop;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MapWindowPoints, MonitorFromWindow,
};
use windows::Win32::System::Power::{
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, POWERBROADCAST_SETTING, PowerSettingRegisterNotification,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, OpenInputDesktop,
};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_CALLBACK, EnumWindows, FindWindowExW, FindWindowW, GA_PARENT, GWL_EXSTYLE,
    GWL_STYLE, GetAncestor, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    IsWindow, SMTO_NORMAL, SWP_NOACTIVATE, SWP_SHOWWINDOW, SendMessageTimeoutW, SetParent,
    SetWindowLongPtrW, SetWindowPos, WS_CAPTION, WS_CHILD, WS_EX_APPWINDOW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP, WS_THICKFRAME, WS_VISIBLE,
};
use windows::core::{BOOL, w};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

const SPAWN_WORKER: u32 = 0x052C;
static DISPLAY_OFF: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn display_changed(
    _: *const core::ffi::c_void,
    _: u32,
    setting: *const core::ffi::c_void,
) -> u32 {
    if !setting.is_null() {
        let s = unsafe { &*setting.cast::<POWERBROADCAST_SETTING>() };
        if s.PowerSetting == GUID_CONSOLE_DISPLAY_STATE && s.DataLength >= 1 {
            DISPLAY_OFF.store(s.Data[0] == 0, Ordering::Relaxed);
        }
    }
    0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Target {
    parent: HWND,
    after: Option<HWND>,
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

unsafe extern "system" fn find_worker(top: HWND, out: LPARAM) -> BOOL {
    let def_view = unsafe { FindWindowExW(Some(top), None, w!("SHELLDLL_DefView"), None) };
    if let Ok(view) = def_view
        && !view.is_invalid()
    {
        let slot = unsafe { &mut *(out.0 as *mut (HWND, HWND)) };
        slot.0 = top;
        slot.1 = view;
        if let Ok(worker) = unsafe { FindWindowExW(None, Some(top), w!("WorkerW"), None) } {
            slot.0 = worker;
        }
    }
    BOOL(1)
}

fn locate() -> Option<Target> {
    let progman = unsafe { FindWindowW(w!("Progman"), None) }.ok()?;
    unsafe {
        SendMessageTimeoutW(
            progman,
            SPAWN_WORKER,
            WPARAM(0xD),
            LPARAM(1),
            SMTO_NORMAL,
            1000,
            None,
        );
        SendMessageTimeoutW(
            progman,
            SPAWN_WORKER,
            WPARAM(0),
            LPARAM(0),
            SMTO_NORMAL,
            1000,
            None,
        );
    }
    let inner = unsafe { FindWindowExW(Some(progman), None, w!("WorkerW"), None) }
        .ok()
        .filter(|h| !h.is_invalid());
    if inner.is_some() {
        let view = unsafe { FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None) }
            .ok()
            .filter(|h| !h.is_invalid());
        return Some(Target {
            parent: progman,
            after: view,
        });
    }
    let mut found = (HWND::default(), HWND::default());
    unsafe { EnumWindows(Some(find_worker), LPARAM(&raw mut found as isize)).ok() };
    if found.0.is_invalid() || class_of(found.0) != "WorkerW" {
        return Some(Target {
            parent: progman,
            after: None,
        });
    }
    Some(Target {
        parent: found.0,
        after: None,
    })
}

fn hwnd_of(window: &Window) -> anyhow::Result<HWND> {
    let RawWindowHandle::Win32(h) = window.window_handle()?.as_raw() else {
        anyhow::bail!("not a Win32 window");
    };
    Ok(HWND(h.hwnd.get() as *mut _))
}

fn monitor_rect(hwnd: HWND) -> Option<Rect> {
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) };
    if monitor.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    unsafe { GetMonitorInfoW(monitor, &raw mut info) }
        .ok()
        .ok()?;
    let r = info.rcMonitor;
    Some(Rect::new(
        r.left,
        r.top,
        (r.right - r.left).max(0) as u32,
        (r.bottom - r.top).max(0) as u32,
    ))
}

fn window_rect(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &raw mut r) }.ok()?;
    Some(Rect::new(
        r.left,
        r.top,
        (r.right - r.left).max(0) as u32,
        (r.bottom - r.top).max(0) as u32,
    ))
}

fn shell_window(hwnd: HWND) -> bool {
    matches!(
        class_of(hwnd).as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

fn foreground_fullscreen() -> Option<Rect> {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() || shell_window(fg) {
        return None;
    }
    let mut r = RECT::default();
    unsafe { GetWindowRect(fg, &raw mut r) }.ok()?;
    let window = Rect::new(
        r.left,
        r.top,
        (r.right - r.left).max(0) as u32,
        (r.bottom - r.top).max(0) as u32,
    );
    let monitor = monitor_rect(fg)?;
    let busy = matches!(
        unsafe { SHQueryUserNotificationState() },
        Ok(QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
    );
    (busy || monitor.covered_by(&window)).then_some(monitor)
}

fn locked() -> bool {
    let desk = unsafe {
        OpenInputDesktop(
            DESKTOP_CONTROL_FLAGS(0),
            false,
            DESKTOP_ACCESS_FLAGS(0x0100),
        )
    };
    desk.map_or(true, |d| {
        unsafe { CloseDesktop(d).ok() };
        false
    })
}

pub struct WinDesktop {
    target: Option<Target>,
    children: Vec<HWND>,
    subscribed: bool,
}

impl Default for WinDesktop {
    fn default() -> Self {
        Self::new()
    }
}

impl WinDesktop {
    #[must_use]
    pub fn new() -> Self {
        let mut me = Self {
            target: None,
            children: Vec::new(),
            subscribed: false,
        };
        me.subscribe();
        me
    }

    fn subscribe(&mut self) {
        let params: &'static mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS =
            Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
                Callback: Some(display_changed),
                Context: std::ptr::null_mut(),
            }));
        let mut handle = std::ptr::null_mut();
        let status = unsafe {
            PowerSettingRegisterNotification(
                &GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_CALLBACK,
                HANDLE(std::ptr::from_mut(params).cast()),
                &raw mut handle,
            )
        };
        self.subscribed = status.is_ok();
    }

    fn healthy(&self) -> bool {
        let Some(t) = self.target else {
            return true;
        };
        let children: Vec<Child<HWND>> = self
            .children
            .iter()
            .map(|c| Child {
                alive: unsafe { IsWindow(Some(*c)) }.as_bool(),
                ancestor: Some(unsafe { GetAncestor(*c, GA_PARENT) }).filter(|h| !h.is_invalid()),
            })
            .collect();
        plan::attached(
            unsafe { IsWindow(Some(t.parent)) }.as_bool(),
            &t.parent,
            &children,
        )
    }
}

impl Desktop for WinDesktop {
    fn shows_adopted(&self) -> bool {
        true
    }

    fn adopt(&mut self, window: &Window, monitor: Rect) -> anyhow::Result<()> {
        let hwnd = hwnd_of(window)?;
        if self.target.is_none() || !self.healthy() {
            self.target = locate();
            self.children.clear();
        }
        let target = self
            .target
            .ok_or_else(|| anyhow::anyhow!("no Progman window"))?;
        let parent = window_rect(target.parent);
        if !plan::parent_fits(parent, monitor) {
            self.target = None;
            self.children.clear();
            anyhow::bail!(
                "desktop parent {} {parent:?} does not cover monitor {monitor:?}",
                class_of(target.parent)
            );
        }
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let style = (style & !(WS_POPUP.0 | WS_CAPTION.0 | WS_THICKFRAME.0))
                | WS_CHILD.0
                | WS_VISIBLE.0;
            SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let ex = (ex & !WS_EX_APPWINDOW.0)
                | WS_EX_TOOLWINDOW.0
                | WS_EX_NOACTIVATE.0
                | WS_EX_TRANSPARENT.0
                | if target.after.is_some() {
                    WS_EX_LAYERED.0
                } else {
                    0
                };
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
            SetParent(hwnd, Some(target.parent))?;
            let mut origin = [POINT {
                x: monitor.x,
                y: monitor.y,
            }];
            MapWindowPoints(None, Some(target.parent), &mut origin);
            SetWindowPos(
                hwnd,
                target.after,
                origin[0].x,
                origin[0].y,
                monitor.w as i32,
                monitor.h as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
        }
        if target.after.is_some() {
            use windows::Win32::UI::WindowsAndMessaging::{LWA_ALPHA, SetLayeredWindowAttributes};
            unsafe {
                SetLayeredWindowAttributes(
                    hwnd,
                    windows::Win32::Foundation::COLORREF(0),
                    255,
                    LWA_ALPHA,
                )?;
            };
        }
        self.children.push(hwnd);
        Ok(())
    }

    fn reposition(&mut self, window: &Window, monitor: &Monitor) -> anyhow::Result<()> {
        let hwnd = hwnd_of(window)?;
        let target = self
            .target
            .ok_or_else(|| anyhow::anyhow!("no desktop parent"))?;
        let rect = monitor.rect;
        let mut origin = [POINT {
            x: rect.x,
            y: rect.y,
        }];
        unsafe {
            MapWindowPoints(None, Some(target.parent), &mut origin);
            SetWindowPos(
                hwnd,
                target.after,
                origin[0].x,
                origin[0].y,
                rect.w as i32,
                rect.h as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
        }
        Ok(())
    }

    fn poll(&mut self) -> Status {
        let rebuild = !self.healthy();
        if rebuild {
            self.target = None;
            self.children.clear();
        }
        Status {
            paused: locked() || DISPLAY_OFF.load(Ordering::Relaxed),
            covered: foreground_fullscreen().into_iter().collect(),
            rebuild,
        }
    }

    fn resumed(&mut self) {
        DISPLAY_OFF.store(false, Ordering::Relaxed);
        self.target = None;
        self.children.clear();
    }
}
