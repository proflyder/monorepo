use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, HMENU, IDI_SHIELD, LoadIconW, MF_GRAYED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_DESTROY, WM_LBUTTONUP, WM_NULL,
    WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{Error, HSTRING, w};

use super::text::fill;
use crate::menu::{Entry, TrayCommand};
use crate::notice::Ui;

const ICON_ID: u32 = 1;
const WM_ICON: u32 = WM_APP + 1;
const WM_UPDATE: u32 = WM_APP + 2;
const WM_QUIT_TRAY: u32 = WM_APP + 3;
const MAX_WAITING_TEXTS: usize = 4;

type OnCommand = Box<dyn Fn(TrayCommand)>;

#[derive(Default)]
struct Content {
    tooltip: String,
    menu: Vec<Entry>,
    texts: VecDeque<String>,
}

struct Window {
    content: Arc<Mutex<Content>>,
    taskbar_created: u32,
    on_command: OnCommand,
}

thread_local! {
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
}

fn lock(content: &Mutex<Content>) -> MutexGuard<'_, Content> {
    content.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct TrayHandle {
    window: isize,
    content: Arc<Mutex<Content>>,
}

impl TrayHandle {
    fn post(&self, message: u32) {
        let window = HWND(self.window as *mut _);
        let posted = unsafe { PostMessageW(Some(window), message, WPARAM(0), LPARAM(0)) };
        if let Err(error) = posted {
            tracing::debug!(%error, "the tray is gone");
        }
    }
}

impl Ui for TrayHandle {
    fn show(&self, tooltip: String, menu: Vec<Entry>) {
        let mut content = lock(&self.content);
        content.tooltip = tooltip;
        content.menu = menu;
        drop(content);
        self.post(WM_UPDATE);
    }

    fn notify(&self, text: String) {
        let mut content = lock(&self.content);
        if content.texts.len() < MAX_WAITING_TEXTS {
            content.texts.push_back(text);
        }
        drop(content);
        self.post(WM_UPDATE);
    }

    fn quit(&self) {
        self.post(WM_QUIT_TRAY);
    }
}

pub struct Tray {
    window: HWND,
}

impl Tray {
    pub fn create(on_command: OnCommand) -> Result<(Self, TrayHandle), Error> {
        let instance = unsafe { GetModuleHandleW(None) }?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: instance,
            lpszClassName: w!("AgentHubTray"),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&raw const class) } == 0 {
            return Err(Error::from_thread());
        }
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class.lpszClassName,
                w!("Agent hub"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )
        }?;
        let content = Arc::<Mutex<Content>>::default();
        let state = Window {
            content: content.clone(),
            taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            on_command,
        };
        WINDOW.with(|cell| cell.replace(Some(state)));
        add_icon(window);
        let handle = TrayHandle {
            window: window.0 as isize,
            content,
        };
        Ok((Self { window }, handle))
    }

    pub fn run(self) {
        let mut message = MSG::default();
        while unsafe { GetMessageW(&raw mut message, None, 0, 0) }.0 > 0 {
            unsafe {
                let _translated = TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
        }
        let mut icon = icon(self.window);
        change(NIM_DELETE, &mut icon);
    }
}

fn icon(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: u32::try_from(size_of::<NOTIFYICONDATAW>()).unwrap_or(0),
        hWnd: window,
        uID: ICON_ID,
        ..Default::default()
    }
}

fn change(message: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE, icon: &mut NOTIFYICONDATAW) {
    if !unsafe { Shell_NotifyIconW(message, &raw const *icon) }.as_bool() {
        tracing::debug!("the tray icon was not changed");
    }
}

fn add_icon(window: HWND) {
    let mut icon = icon(window);
    icon.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    icon.uCallbackMessage = WM_ICON;
    icon.hIcon = unsafe { LoadIconW(None, IDI_SHIELD) }.unwrap_or_default();
    fill(&mut icon.szTip, "Agent hub");
    change(NIM_ADD, &mut icon);
}

fn content() -> Option<Arc<Mutex<Content>>> {
    WINDOW.with_borrow(|window| window.as_ref().map(|window| window.content.clone()))
}

fn update(window: HWND) {
    let Some(content) = content() else {
        return;
    };
    let mut content = lock(&content);
    let mut icon = icon(window);
    icon.uFlags = NIF_TIP;
    fill(&mut icon.szTip, &content.tooltip);
    if let Some(text) = content.texts.pop_front() {
        icon.uFlags |= NIF_INFO;
        fill(&mut icon.szInfoTitle, "Agent hub");
        fill(&mut icon.szInfo, &text);
    }
    drop(content);
    change(NIM_MODIFY, &mut icon);
}

struct Menu {
    handle: HMENU,
    attached: bool,
}

impl Drop for Menu {
    fn drop(&mut self) {
        if !self.attached
            && let Err(error) = unsafe { DestroyMenu(self.handle) }
        {
            tracing::debug!(%error, "a menu was not freed");
        }
    }
}

fn build(entries: &[Entry], commands: &mut Vec<TrayCommand>) -> Result<Menu, Error> {
    let menu = Menu {
        handle: unsafe { CreatePopupMenu() }?,
        attached: false,
    };
    for entry in entries {
        match entry {
            Entry::Text(text) => {
                unsafe { AppendMenuW(menu.handle, MF_STRING | MF_GRAYED, 0, &label(text)) }?;
            }
            Entry::Action { text, command } => {
                commands.push(command.clone());
                unsafe { AppendMenuW(menu.handle, MF_STRING, commands.len(), &label(text)) }?;
            }
            Entry::Submenu { text, entries } => {
                let mut inner = build(entries, commands)?;
                let id = inner.handle.0 as usize;
                unsafe { AppendMenuW(menu.handle, MF_POPUP, id, &label(text)) }?;
                inner.attached = true;
            }
            Entry::Separator => {
                unsafe { AppendMenuW(menu.handle, MF_SEPARATOR, 0, None) }?;
            }
        }
    }
    Ok(menu)
}

fn label(text: &str) -> HSTRING {
    HSTRING::from(text.replace('&', "&&"))
}

fn choose(window: HWND) -> Result<Option<TrayCommand>, Error> {
    let Some(content) = content() else {
        return Ok(None);
    };
    let entries = lock(&content).menu.clone();
    let mut commands = Vec::new();
    let menu = build(&entries, &mut commands)?;
    let mut place = POINT::default();
    let chosen = unsafe {
        GetCursorPos(&raw mut place)?;
        let _foreground = SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let chosen = TrackPopupMenu(menu.handle, flags, place.x, place.y, None, window, None);
        PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0))?;
        chosen.0
    };
    let place = usize::try_from(chosen)
        .ok()
        .and_then(|id| id.checked_sub(1));
    Ok(place.and_then(|place| commands.get(place).cloned()))
}

fn open_menu(window: HWND) {
    match choose(window) {
        Ok(Some(command)) => WINDOW.with_borrow(|window| {
            if let Some(window) = window {
                (window.on_command)(command);
            }
        }),
        Ok(None) => {}
        Err(error) => tracing::warn!(%error, "the menu cannot be shown"),
    }
}

fn is_taskbar_created(message: u32) -> bool {
    WINDOW.with_borrow(|window| {
        window
            .as_ref()
            .is_some_and(|window| window.taskbar_created == message)
    })
}

extern "system" fn on_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_ICON => {
            let event = u32::try_from(lparam.0 & 0xffff).unwrap_or(0);
            if event == WM_LBUTTONUP || event == WM_RBUTTONUP {
                open_menu(window);
            }
        }
        WM_UPDATE => update(window),
        WM_QUIT_TRAY => {
            if let Err(error) = unsafe { DestroyWindow(window) } {
                tracing::debug!(%error, "the tray window was not closed");
            }
        }
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        other if is_taskbar_created(other) => add_icon(window),
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}
