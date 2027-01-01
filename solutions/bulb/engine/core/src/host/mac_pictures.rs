use super::gpu::Gpu;
use super::wallpaper::Chore;
use crate::config::Config;
use crate::fetch::{Shared, unix_now};
use crate::hud::text::Fonts;
use crate::pictures::{self, KEEP_PER_SCREEN, ORIGINALS_FILE, Originals};
use crate::wallpaper::Registry;
use crate::{lockscreen, logfile, snapshot};
use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2_foundation::NSString;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{NonNull, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

const SLEEP_NOTIFICATIONS: [&str; 2] = [
    "NSWorkspaceWillSleepNotification",
    "NSWorkspaceScreensDidSleepNotification",
];
const LOCK_NOTIFICATION: &str = "com.apple.screenIsLocked";

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayCopyDisplayMode(display: u32) -> *mut c_void;
    fn CGDisplayModeGetPixelWidth(mode: *mut c_void) -> usize;
    fn CGDisplayModeGetPixelHeight(mode: *mut c_void) -> usize;
    fn CGDisplayModeRelease(mode: *mut c_void);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenInfo {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

fn class(name: &std::ffi::CStr) -> anyhow::Result<&'static AnyClass> {
    AnyClass::get(name).ok_or_else(|| anyhow::anyhow!("class {name:?} is missing"))
}

fn ns_to_string(s: *mut AnyObject) -> Option<String> {
    (!s.is_null()).then(|| unsafe { &*s.cast::<NSString>() }.to_string())
}

fn mode_pixels(id: u32) -> Option<(u32, u32)> {
    unsafe {
        let mode = CGDisplayCopyDisplayMode(id);
        if mode.is_null() {
            return None;
        }
        let size = (
            CGDisplayModeGetPixelWidth(mode),
            CGDisplayModeGetPixelHeight(mode),
        );
        CGDisplayModeRelease(mode);
        let w = u32::try_from(size.0).ok()?;
        let h = u32::try_from(size.1).ok()?;
        (w > 0 && h > 0).then_some((w, h))
    }
}

fn each_screen<T>(mut f: impl FnMut(*mut AnyObject, ScreenInfo) -> T) -> anyhow::Result<Vec<T>> {
    let screen_class = class(c"NSScreen")?;
    let key = NSString::from_str("NSScreenNumber");
    let mut out = Vec::new();
    unsafe {
        let screens: *mut AnyObject = msg_send![screen_class, screens];
        if screens.is_null() {
            return Ok(out);
        }
        let count: usize = msg_send![screens, count];
        for i in 0..count {
            let screen: *mut AnyObject = msg_send![screens, objectAtIndex: i];
            let description: *mut AnyObject = msg_send![screen, deviceDescription];
            let number: *mut AnyObject = msg_send![description, objectForKey: &*key];
            if number.is_null() {
                continue;
            }
            let id: u32 = msg_send![number, unsignedIntValue];
            let scale: f64 = msg_send![screen, backingScaleFactor];
            let Some((width, height)) = mode_pixels(id) else {
                continue;
            };
            out.push(f(
                screen,
                ScreenInfo {
                    id,
                    width,
                    height,
                    scale,
                },
            ));
        }
    }
    Ok(out)
}

fn current_picture(screen: *mut AnyObject) -> Option<String> {
    unsafe {
        let ws: *mut AnyObject = msg_send![class(c"NSWorkspace").ok()?, sharedWorkspace];
        let url: *mut AnyObject = msg_send![ws, desktopImageURLForScreen: screen];
        if url.is_null() {
            return None;
        }
        let path: *mut AnyObject = msg_send![url, path];
        ns_to_string(path)
    }
}

fn set_picture(screen: *mut AnyObject, path: &Path) -> anyhow::Result<()> {
    let text = NSString::from_str(&path.to_string_lossy());
    unsafe {
        let ws: *mut AnyObject = msg_send![class(c"NSWorkspace")?, sharedWorkspace];
        let url: *mut AnyObject = msg_send![class(c"NSURL")?, fileURLWithPath: &*text];
        let options: *mut AnyObject = msg_send![class(c"NSDictionary")?, dictionary];
        let mut error: *mut AnyObject = null_mut();
        let ok: Bool = msg_send![
            ws,
            setDesktopImageURL: url,
            forScreen: screen,
            options: options,
            error: &raw mut error
        ];
        if ok.as_bool() {
            return Ok(());
        }
        let reason = if error.is_null() {
            None
        } else {
            let d: *mut AnyObject = msg_send![error, localizedDescription];
            ns_to_string(d)
        };
        anyhow::bail!(
            "setDesktopImageURL {}: {}",
            path.display(),
            reason.unwrap_or_else(|| "failed".into())
        )
    }
}

fn free_bytes(dir: &Path) -> Option<u64> {
    let existing = dir.ancestors().find(|p| p.exists())?;
    let path = NSString::from_str(&existing.to_string_lossy());
    let key = NSString::from_str("NSFileSystemFreeSize");
    autoreleasepool(|_| unsafe {
        let manager: *mut AnyObject = msg_send![class(c"NSFileManager").ok()?, defaultManager];
        let attributes: *mut AnyObject = msg_send![
            manager,
            attributesOfFileSystemForPath: &*path,
            error: null_mut::<*mut AnyObject>()
        ];
        if attributes.is_null() {
            return None;
        }
        let size: *mut AnyObject = msg_send![attributes, objectForKey: &*key];
        if size.is_null() {
            return None;
        }
        Some(msg_send![size, unsignedLongLongValue])
    })
}

#[must_use]
pub fn picture_dir() -> Option<PathBuf> {
    crate::config::default_path().and_then(|p| p.parent().map(|d| d.join(pictures::DIR_NAME)))
}

pub fn restore_originals() -> anyhow::Result<()> {
    let Some(dir) = picture_dir() else {
        return Ok(());
    };
    if !dir.exists() {
        return Ok(());
    }
    let originals = Originals::load(&dir.join(ORIGINALS_FILE));
    autoreleasepool(|_| {
        let screens = each_screen(|s, info| (s, info.id, current_picture(s)))?;
        let seen: Vec<(u32, Option<String>)> =
            screens.iter().map(|(_, id, c)| (*id, c.clone())).collect();
        for (id, original) in originals.restore_plan(&seen, &dir) {
            let Some((screen, _, _)) = screens.iter().find(|(_, s, _)| *s == id) else {
                continue;
            };
            match set_picture(*screen, Path::new(&original)) {
                Ok(()) => logfile::say(&format!("screen {id}: desktop picture {original}")),
                Err(e) => logfile::error(&format!("screen {id}: {e:#}")),
            }
        }
        anyhow::Ok(())
    })?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

struct Observers {
    tokens: Vec<(Retained<AnyObject>, Retained<AnyObject>)>,
}

impl Drop for Observers {
    fn drop(&mut self) {
        for (center, token) in &self.tokens {
            unsafe {
                let _: () = msg_send![&**center, removeObserver: &**token];
            }
        }
    }
}

fn observe(flag: &Arc<AtomicBool>) -> anyhow::Result<Observers> {
    let mut tokens = Vec::new();
    unsafe {
        let ws: *mut AnyObject = msg_send![class(c"NSWorkspace")?, sharedWorkspace];
        let local: *mut AnyObject = msg_send![ws, notificationCenter];
        let distributed: *mut AnyObject =
            msg_send![class(c"NSDistributedNotificationCenter")?, defaultCenter];
        let names = SLEEP_NOTIFICATIONS
            .iter()
            .map(|n| (local, *n))
            .chain(std::iter::once((distributed, LOCK_NOTIFICATION)));
        for (center, name) in names {
            let f = flag.clone();
            let block = RcBlock::new(move |_: NonNull<AnyObject>| f.store(true, Ordering::Relaxed));
            let name = NSString::from_str(name);
            let token: *mut AnyObject = msg_send![
                center,
                addObserverForName: &*name,
                object: null_mut::<AnyObject>(),
                queue: null_mut::<AnyObject>(),
                usingBlock: &*block
            ];
            if let (Some(c), Some(t)) = (Retained::retain(center), Retained::retain(token)) {
                tokens.push((c, t));
            }
        }
    }
    Ok(Observers { tokens })
}

type Rendered = Vec<(u32, anyhow::Result<PathBuf>)>;

pub struct DesktopPictures {
    config: Config,
    registry: Registry,
    shared: Shared,
    dir: PathBuf,
    forced: Arc<AtomicBool>,
    job: Option<Receiver<Rendered>>,
    _observers: Option<Observers>,
}

impl DesktopPictures {
    #[must_use]
    pub fn new(config: Config, registry: Registry, shared: Shared) -> Option<Self> {
        let dir = picture_dir()?;
        let forced = Arc::new(AtomicBool::new(false));
        let observers = observe(&forced)
            .inspect_err(|e| logfile::error(&format!("lock screen events: {e:#}")))
            .ok();
        Some(Self {
            config,
            registry,
            shared,
            dir,
            forced,
            job: None,
            _observers: observers,
        })
    }

    fn remember(&self) -> anyhow::Result<Vec<ScreenInfo>> {
        let path = self.dir.join(ORIGINALS_FILE);
        let mut originals = Originals::load(&path);
        let mut changed = false;
        let screens = each_screen(|s, info| {
            changed |= originals.remember(info.id, current_picture(s).as_deref(), &self.dir);
            info
        })?;
        if changed {
            originals.save(&path)?;
        }
        Ok(screens)
    }

    fn start(&mut self, gpu: &Gpu) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let screens = self.remember()?;
        let (tx, rx) = channel();
        let device = gpu.device.clone();
        let queue = gpu.queue.clone();
        let config = self.config.clone();
        let registry = self.registry.clone();
        let shared = self.shared.clone();
        let dir = self.dir.clone();
        std::thread::Builder::new()
            .name("bulb-desktop-picture".into())
            .spawn(move || {
                let stamp = unix_now() as u64;
                let out: Rendered = screens
                    .iter()
                    .map(|s| {
                        (
                            s.id,
                            render(
                                &device,
                                &queue,
                                (&config, &registry),
                                &shared,
                                &dir,
                                *s,
                                stamp,
                            ),
                        )
                    })
                    .collect();
                tx.send(out).ok();
            })?;
        self.job = Some(rx);
        Ok(())
    }

    fn finish(&self, rendered: &Rendered) {
        let applied = autoreleasepool(|_| {
            each_screen(|screen, info| {
                let Some((_, result)) = rendered.iter().find(|(id, _)| *id == info.id) else {
                    return;
                };
                let outcome = match result {
                    Ok(path) => set_picture(screen, path).map(|()| path.clone()),
                    Err(e) => Err(anyhow::anyhow!("{e:#}")),
                };
                match outcome {
                    Ok(path) => {
                        pictures::prune(&self.dir, info.id, &path, KEEP_PER_SCREEN).ok();
                    }
                    Err(e) => logfile::error(&format!("desktop picture {}: {e:#}", info.id)),
                }
            })
        });
        if let Err(e) = applied {
            logfile::error(&format!("desktop picture: {e:#}"));
        }
    }
}

fn render(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    (config, registry): (&Config, &Registry),
    shared: &Shared,
    dir: &Path,
    screen: ScreenInfo,
    stamp: u64,
) -> anyhow::Result<PathBuf> {
    let opts = snapshot::Options {
        width: screen.width,
        height: screen.height,
        scale: (screen.scale as f32).clamp(0.5, 4.),
        clock: false,
        fetch: false,
    };
    let rgba = snapshot::render_on(
        device,
        queue,
        config.clone(),
        registry.clone(),
        shared.clone(),
        Fonts::system(),
        &opts,
    )?;
    let png = lockscreen::encode_png(screen.width, screen.height, &rgba)?;
    Ok(pictures::write_picture(dir, screen.id, stamp, &png)?)
}

impl Chore for DesktopPictures {
    fn poll(&mut self, gpu: &Gpu) {
        if let Some(rx) = &self.job {
            match rx.try_recv() {
                Ok(rendered) => {
                    self.job = None;
                    self.finish(&rendered);
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.job = None,
            }
        }
        let now = unix_now() as u64;
        if !self.forced.swap(false, Ordering::Relaxed)
            || !pictures::refresh_due(pictures::last_written(&self.dir), now)
        {
            return;
        }
        if !pictures::enough_space(free_bytes(&self.dir)) {
            logfile::info("desktop picture skipped: low disk space");
            return;
        }
        if let Err(e) = autoreleasepool(|_| self.start(gpu)) {
            logfile::error(&format!("desktop picture: {e:#}"));
        }
    }
}
