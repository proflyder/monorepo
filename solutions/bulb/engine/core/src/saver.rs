use crate::audio::{AudioSource, Silent, station};
use crate::config::{self, Config};
use crate::engine::{Engine, ViewId};
use crate::fetch::Poller;
use crate::host::gpu::{self, Gpu};
use crate::hud::text::Fonts;
use crate::render::pick_format;
use crate::stage::Viewport;
use crate::wallpaper::Registry;
use crate::{logfile, media};
use block2::RcBlock;
use objc2::encode::{Encode, Encoding, RefEncode};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
use objc2::{msg_send, sel};
use objc2_foundation::NSString;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::time::Instant;
use wgpu as w;
use winit::raw_window_handle::{
    AppKitDisplayHandle, AppKitWindowHandle, RawDisplayHandle, RawWindowHandle,
};

pub const CLASS_NAME: &std::ffi::CStr = c"BulbSaverView";
const WILL_STOP: &str = "com.apple.screensaver.willstop";

static REGISTRY: std::sync::OnceLock<fn() -> Registry> = std::sync::OnceLock::new();

fn registry() -> Registry {
    REGISTRY.get().map_or_else(Registry::core, |make| make())
}

#[link(name = "ScreenSaver", kind = "framework")]
unsafe extern "C" {}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

unsafe impl Encode for Point {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl RefEncode for Point {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}
unsafe impl Encode for Size {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl RefEncode for Size {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}
unsafe impl Encode for Rect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
}
unsafe impl RefEncode for Rect {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}

#[must_use]
pub fn frame_interval(fps: u32) -> f64 {
    1. / f64::from(fps.clamp(1, 120))
}

#[must_use]
pub fn backing_size(points: Size, backing: Size) -> (u32, u32, f32) {
    let w = backing.width.round().max(1.);
    let h = backing.height.round().max(1.);
    let dpr = if points.width > 0. {
        (backing.width / points.width) as f32
    } else {
        1.
    };
    (w as u32, h as u32, dpr.clamp(0.5, 4.))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopAction {
    Exit,
    DropFullScreen,
}

#[must_use]
pub fn on_will_stop(previews_alive: usize) -> StopAction {
    if previews_alive == 0 {
        StopAction::Exit
    } else {
        StopAction::DropFullScreen
    }
}

#[must_use]
pub fn real_home() -> Option<PathBuf> {
    #[repr(C)]
    struct Passwd {
        name: *mut i8,
        passwd: *mut i8,
        uid: u32,
        gid: u32,
        change: i64,
        class: *mut i8,
        gecos: *mut i8,
        dir: *mut i8,
        shell: *mut i8,
        expire: i64,
    }
    unsafe extern "C" {
        fn getuid() -> u32;
        fn getpwuid(uid: u32) -> *mut Passwd;
    }
    let entry = unsafe { getpwuid(getuid()) };
    if entry.is_null() || unsafe { (*entry).dir.is_null() } {
        return None;
    }
    let dir = unsafe { std::ffi::CStr::from_ptr((*entry).dir) };
    Some(PathBuf::from(dir.to_string_lossy().into_owned()))
}

#[must_use]
pub fn config_path() -> Option<PathBuf> {
    real_home()
        .map(|h| {
            h.join("Library/Application Support")
                .join(config::APP_DIR)
                .join(config::FILE_NAME)
        })
        .or_else(config::default_path)
}

fn load_config() -> Config {
    let Some(path) = config_path() else {
        return Config::default();
    };
    registry().load(&path).unwrap_or_else(|e| {
        logfile::error(&format!("saver config {}: {e:#}", path.display()));
        Config::default()
    })
}

fn station_source(config: &Config) -> Box<dyn AudioSource> {
    station::target(&config.audio.station, &config.server.url, config.token()).map_or_else(
        || Box::new(Silent) as Box<dyn AudioSource>,
        |t| Box::new(station::StationSource::spawn(t)),
    )
}

struct Screen {
    surface: w::Surface<'static>,
    config: w::SurfaceConfiguration,
    id: ViewId,
    dpr: f32,
}

struct Shared {
    engine: Engine,
    gpu: Option<Gpu>,
    instance: w::Instance,
    _poller: Poller,
    start: Instant,
    screens: HashMap<usize, Screen>,
}

#[derive(Default)]
struct Views {
    preview: HashMap<usize, bool>,
    shared: Option<Shared>,
    observer: Option<(Retained<AnyObject>, Retained<AnyObject>)>,
}

thread_local! {
    static VIEWS: RefCell<Views> = RefCell::new(Views::default());
}

fn new_shared() -> Shared {
    logfile::init(logfile::default_path());
    let config = load_config();
    let poller = Poller::start(&config);
    let source = station_source(&config);
    let mut sources = media::Sources::default();
    if config.media.enabled && media::station::url(&config.server.url).is_some() {
        media::station::spawn(&config.server.url, config.token(), sources.add());
    }
    let mut engine = Engine::new(
        config,
        registry(),
        source,
        poller.shared.clone(),
        Fonts::system(),
    );
    if !sources.is_empty() {
        engine.set_media(sources);
    }
    Shared {
        engine,
        gpu: None,
        instance: gpu::instance(),
        _poller: poller,
        start: Instant::now(),
        screens: HashMap::new(),
    }
}

fn sizes(view: *mut AnyObject) -> (u32, u32, f32) {
    unsafe {
        let bounds: Rect = msg_send![view, bounds];
        let backing: Rect = msg_send![view, convertRectToBacking: bounds];
        backing_size(bounds.size, backing.size)
    }
}

fn attach(shared: &mut Shared, view: *mut AnyObject) -> anyhow::Result<()> {
    let key = view as usize;
    if shared.screens.contains_key(&key) {
        return Ok(());
    }
    let ptr = NonNull::new(view.cast()).ok_or_else(|| anyhow::anyhow!("null view"))?;
    let surface = unsafe {
        shared
            .instance
            .create_surface_unsafe(w::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(RawDisplayHandle::AppKit(AppKitDisplayHandle::new())),
                raw_window_handle: RawWindowHandle::AppKit(AppKitWindowHandle::new(ptr)),
            })?
    };
    if shared.gpu.is_none() {
        shared.gpu = Some(pollster::block_on(gpu::open(
            shared.instance.clone(),
            Some(&surface),
        ))?);
    }
    let gpu = shared
        .gpu
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("no gpu"))?;
    let caps = surface.get_capabilities(&gpu.adapter);
    let format = pick_format(&caps.formats)
        .ok_or_else(|| anyhow::anyhow!("no 8-bit UNORM surface format"))?;
    let (width, height, dpr) = sizes(view);
    let config = w::SurfaceConfiguration {
        usage: w::TextureUsages::RENDER_ATTACHMENT,
        format,
        width,
        height,
        present_mode: w::PresentMode::AutoVsync,
        desired_maximum_frame_latency: 1,
        alpha_mode: caps
            .alpha_modes
            .first()
            .copied()
            .unwrap_or(w::CompositeAlphaMode::Auto),
        view_formats: vec![],
        color_space: w::SurfaceColorSpace::Auto,
    };
    surface.configure(&gpu.device, &config);
    let id = shared.engine.attach(&gpu.device, format);
    shared.screens.insert(
        key,
        Screen {
            surface,
            config,
            id,
            dpr,
        },
    );
    Ok(())
}

fn draw(shared: &mut Shared, view: *mut AnyObject) {
    let Some(gpu) = shared.gpu.as_ref() else {
        return;
    };
    let Some(screen) = shared.screens.get_mut(&(view as usize)) else {
        return;
    };
    let (width, height, dpr) = sizes(view);
    if (width, height) != (screen.config.width, screen.config.height) {
        screen.config.width = width;
        screen.config.height = height;
        screen.surface.configure(&gpu.device, &screen.config);
    }
    screen.dpr = dpr;
    let now = shared.start.elapsed().as_secs_f64();
    shared.engine.advance(now);
    let frame = match screen.surface.get_current_texture() {
        w::CurrentSurfaceTexture::Success(f) | w::CurrentSurfaceTexture::Suboptimal(f) => f,
        w::CurrentSurfaceTexture::Outdated | w::CurrentSurfaceTexture::Lost => {
            screen.surface.configure(&gpu.device, &screen.config);
            return;
        }
        _ => return,
    };
    let v = Viewport {
        width: screen.config.width,
        height: screen.config.height,
        dpr: screen.dpr,
    };
    let target = frame
        .texture
        .create_view(&w::TextureViewDescriptor::default());
    shared
        .engine
        .panels(screen.id, &gpu.device, &gpu.queue, v, now, false);
    let mut encoder = gpu
        .device
        .create_command_encoder(&w::CommandEncoderDescriptor::default());
    shared
        .engine
        .encode(screen.id, &gpu.queue, &mut encoder, &target, v, now);
    gpu.queue.submit([encoder.finish()]);
    gpu.queue.present(frame);
}

fn detach(views: &mut Views, key: usize) {
    if let Some(shared) = views.shared.as_mut()
        && let Some(screen) = shared.screens.remove(&key)
    {
        shared.engine.detach(screen.id);
        drop(screen.surface);
        if shared.screens.is_empty() {
            views.shared = None;
        }
    }
}

fn will_stop() {
    VIEWS.with_borrow_mut(|views| {
        let previews = views.preview.values().filter(|p| **p).count();
        match on_will_stop(previews) {
            StopAction::Exit => std::process::exit(0),
            StopAction::DropFullScreen => {
                let full: Vec<usize> = views
                    .preview
                    .iter()
                    .filter(|(_, p)| !**p)
                    .map(|(k, _)| *k)
                    .collect();
                for key in full {
                    detach(views, key);
                }
            }
        }
    });
}

fn observe_will_stop(views: &mut Views) {
    if views.observer.is_some() {
        return;
    }
    let Some(class) = AnyClass::get(c"NSDistributedNotificationCenter") else {
        return;
    };
    let block = RcBlock::new(|_: NonNull<AnyObject>| will_stop());
    let name = NSString::from_str(WILL_STOP);
    unsafe {
        let center: *mut AnyObject = msg_send![class, defaultCenter];
        let token: *mut AnyObject = msg_send![
            center,
            addObserverForName: &*name,
            object: std::ptr::null_mut::<AnyObject>(),
            queue: std::ptr::null_mut::<AnyObject>(),
            usingBlock: &*block
        ];
        if let (Some(c), Some(t)) = (Retained::retain(center), Retained::retain(token)) {
            views.observer = Some((c, t));
        }
    }
}

fn superclass() -> &'static AnyClass {
    AnyClass::get(c"ScreenSaverView")
        .unwrap_or_else(|| AnyClass::get(c"NSView").unwrap_or_else(|| std::process::abort()))
}

unsafe extern "C-unwind" fn init_with_frame(
    this: *mut AnyObject,
    _: Sel,
    frame: Rect,
    preview: Bool,
) -> *mut AnyObject {
    let this: *mut AnyObject =
        unsafe { msg_send![super(this, superclass()), initWithFrame: frame, isPreview: preview] };
    if this.is_null() {
        return this;
    }
    let fps = VIEWS.with_borrow_mut(|views| {
        views.preview.insert(this as usize, preview.as_bool());
        observe_will_stop(views);
        views.shared.as_ref().map(|s| s.engine.config.render.fps)
    });
    let fps = fps.unwrap_or_else(|| load_config().render.fps);
    unsafe {
        let _: () = msg_send![this, setAnimationTimeInterval: frame_interval(fps)];
    }
    this
}

unsafe extern "C-unwind" fn start_animation(this: *mut AnyObject, _: Sel) {
    unsafe {
        let _: () = msg_send![super(this, superclass()), startAnimation];
    }
    VIEWS.with_borrow_mut(|views| {
        let shared = views.shared.get_or_insert_with(new_shared);
        if let Err(e) = attach(shared, this) {
            logfile::error(&format!("saver: {e:#}"));
        }
    });
}

unsafe extern "C-unwind" fn stop_animation(this: *mut AnyObject, _: Sel) {
    VIEWS.with_borrow_mut(|views| detach(views, this as usize));
    unsafe {
        let _: () = msg_send![super(this, superclass()), stopAnimation];
    }
}

unsafe extern "C-unwind" fn animate_one_frame(this: *mut AnyObject, _: Sel) {
    VIEWS.with_borrow_mut(|views| {
        if let Some(shared) = views.shared.as_mut() {
            draw(shared, this);
        }
    });
}

unsafe extern "C-unwind" fn draw_rect(_: *mut AnyObject, _: Sel, _: Rect) {}

unsafe extern "C-unwind" fn has_configure_sheet(_: *mut AnyObject, _: Sel) -> Bool {
    Bool::NO
}

unsafe extern "C-unwind" fn dealloc(this: *mut AnyObject, _: Sel) {
    VIEWS.with_borrow_mut(|views| {
        detach(views, this as usize);
        views.preview.remove(&(this as usize));
    });
    unsafe {
        let _: () = msg_send![super(this, superclass()), dealloc];
    }
}

pub fn register(make: fn() -> Registry) {
    REGISTRY.get_or_init(|| make);
    if AnyClass::get(CLASS_NAME).is_some() {
        return;
    }
    let Some(mut builder) = ClassBuilder::new(CLASS_NAME, superclass()) else {
        return;
    };
    unsafe {
        builder.add_method(
            sel!(initWithFrame:isPreview:),
            init_with_frame as unsafe extern "C-unwind" fn(_, _, _, _) -> _,
        );
        builder.add_method(
            sel!(startAnimation),
            start_animation as unsafe extern "C-unwind" fn(_, _),
        );
        builder.add_method(
            sel!(stopAnimation),
            stop_animation as unsafe extern "C-unwind" fn(_, _),
        );
        builder.add_method(
            sel!(animateOneFrame),
            animate_one_frame as unsafe extern "C-unwind" fn(_, _),
        );
        builder.add_method(
            sel!(drawRect:),
            draw_rect as unsafe extern "C-unwind" fn(_, _, _),
        );
        builder.add_method(
            sel!(hasConfigureSheet),
            has_configure_sheet as unsafe extern "C-unwind" fn(_, _) -> _,
        );
        builder.add_method(sel!(dealloc), dealloc as unsafe extern "C-unwind" fn(_, _));
    }
    builder.register();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_follows_fps() {
        assert!((frame_interval(30) - 1. / 30.).abs() < 1e-9);
        assert!((frame_interval(0) - 1.).abs() < 1e-9);
        assert!((frame_interval(1000) - 1. / 120.).abs() < 1e-9);
    }

    #[test]
    fn backing_size_and_scale() {
        let points = Size {
            width: 1512.,
            height: 982.,
        };
        let backing = Size {
            width: 3024.,
            height: 1964.,
        };
        assert_eq!(backing_size(points, backing), (3024, 1964, 2.));
        assert_eq!(backing_size(Size::default(), Size::default()), (1, 1, 1.));
    }

    #[test]
    fn will_stop_exits_unless_a_preview_is_alive() {
        assert_eq!(on_will_stop(0), StopAction::Exit);
        assert_eq!(on_will_stop(1), StopAction::DropFullScreen);
    }

    #[test]
    fn config_comes_from_the_real_home() {
        let path = config_path().unwrap();
        assert!(path.ends_with("Library/Application Support/bulb/engine.toml"));
        assert!(!path.to_string_lossy().contains("/Containers/"));
    }
}
