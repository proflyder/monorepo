use super::plan::{self, Monitor, Rect, Status};
use super::{DesktopHost, gpu};
use crate::engine::{Engine, ViewId};
use crate::logfile::ChangeLog;
use crate::pacing::{Cadence, FrameMeter};
use crate::render::{pick_format, surface_usage};
use crate::stage::Viewport;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use wgpu as w;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::monitor::MonitorHandle;
use winit::window::{Window, WindowId, WindowLevel};

pub const UNEXPECTED_EXIT: i32 = 75;
const POLL: Duration = Duration::from_millis(1000);
const FRAME_LOG_SECS: f64 = 60.;

pub trait Desktop {
    fn adopt(&mut self, window: &Window, monitor: Rect) -> anyhow::Result<()>;
    fn poll(&mut self) -> Status;
    fn resumed(&mut self) {}
    fn shows_adopted(&self) -> bool {
        false
    }
    fn layout_event(&mut self) -> Option<&'static str> {
        None
    }
    fn reposition(&mut self, window: &Window, monitor: &Monitor) -> anyhow::Result<()> {
        move_window(window, monitor);
        Ok(())
    }
}

pub trait Chore {
    fn poll(&mut self, gpu: &gpu::Gpu);
}

pub struct WallpaperHost {
    pub desktop: Box<dyn Desktop>,
    pub exit_after: Option<Duration>,
    pub chores: Vec<Box<dyn Chore>>,
}

struct Screen {
    window: Arc<Window>,
    surface: w::Surface<'static>,
    config: w::SurfaceConfiguration,
    view: ViewId,
    rect: Rect,
    occluded: bool,
    active: bool,
    repositioned: bool,
    cadence: Cadence,
}

struct App {
    engine: Engine,
    desktop: Box<dyn Desktop>,
    exit_after: Option<Duration>,
    chores: Vec<Box<dyn Chore>>,
    instance: w::Instance,
    gpu: Option<gpu::Gpu>,
    screens: Vec<Screen>,
    monitors: Vec<Monitor>,
    start: Instant,
    polled: Option<(Instant, SystemTime)>,
    error: Option<anyhow::Error>,
    log: ChangeLog,
    rebuilds: ChangeLog,
    failures: ChangeLog,
    layout: plan::LayoutWatch,
    events: plan::EventWatch,
    retry: plan::Backoff,
    exit_requested: bool,
    meter: FrameMeter,
}

fn monitor_rect(m: &MonitorHandle) -> Rect {
    let p = m.position();
    let s = m.size();
    Rect::new(p.x, p.y, s.width, s.height)
}

#[cfg(target_os = "macos")]
fn monitor_id(m: &MonitorHandle) -> u64 {
    use winit::platform::macos::MonitorHandleExtMacOS;
    u64::from(m.native_id())
}

#[cfg(windows)]
fn monitor_id(m: &MonitorHandle) -> u64 {
    use winit::platform::windows::MonitorHandleExtWindows;
    m.hmonitor() as u64
}

#[cfg(not(any(windows, target_os = "macos")))]
fn monitor_id(_: &MonitorHandle) -> u64 {
    0
}

#[cfg(target_os = "macos")]
fn move_window(window: &Window, info: &Monitor) {
    use winit::dpi::{LogicalPosition, LogicalSize};
    let f = plan::points_frame(info);
    window.set_outer_position(LogicalPosition::new(f.x, f.y));
    let _ = window.request_inner_size(LogicalSize::new(f.w, f.h));
}

#[cfg(not(target_os = "macos"))]
fn move_window(window: &Window, info: &Monitor) {
    use winit::dpi::{PhysicalPosition, PhysicalSize};
    window.set_outer_position(PhysicalPosition::new(info.rect.x, info.rect.y));
    let _ = window.request_inner_size(PhysicalSize::new(info.rect.w, info.rect.h));
}

fn window_frame(window: &Window) -> Option<Rect> {
    let p = window.outer_position().ok()?;
    let s = window.outer_size();
    Some(Rect::new(p.x, p.y, s.width, s.height))
}

#[cfg(target_os = "macos")]
fn frame_fits(frame: Rect, window: &Window, info: &Monitor) -> bool {
    plan::window_on_screen(frame, window.scale_factor(), info)
}

#[cfg(not(target_os = "macos"))]
fn frame_fits(frame: Rect, _: &Window, info: &Monitor) -> bool {
    plan::frame_matches(frame, info.rect)
}

fn on_its_screen(window: &Window, info: &Monitor) -> bool {
    let frame_ok = window_frame(window).is_some_and(|f| frame_fits(f, window, info));
    let screen_ok = window
        .current_monitor()
        .is_some_and(|m| plan::frame_matches(monitor_rect(&m), info.rect));
    frame_ok && screen_ok
}

#[cfg(target_os = "macos")]
fn place(
    attrs: winit::window::WindowAttributes,
    _: &MonitorHandle,
    info: &Monitor,
) -> winit::window::WindowAttributes {
    use winit::dpi::{LogicalPosition, LogicalSize};
    let f = plan::points_frame(info);
    attrs
        .with_position(LogicalPosition::new(f.x, f.y))
        .with_inner_size(LogicalSize::new(f.w, f.h))
}

#[cfg(not(target_os = "macos"))]
fn place(
    attrs: winit::window::WindowAttributes,
    handle: &MonitorHandle,
    _: &Monitor,
) -> winit::window::WindowAttributes {
    attrs
        .with_position(handle.position())
        .with_inner_size(handle.size())
}

fn describe(event_loop: &ActiveEventLoop) -> Vec<(MonitorHandle, Monitor)> {
    let mut handles: Vec<MonitorHandle> = event_loop.available_monitors().collect();
    if handles.is_empty() {
        handles.extend(event_loop.primary_monitor());
    }
    let mut all: Vec<(MonitorHandle, Monitor)> = handles
        .into_iter()
        .map(|m| {
            let info = Monitor {
                id: monitor_id(&m),
                rect: monitor_rect(&m),
                scale: m.scale_factor(),
            };
            (m, info)
        })
        .collect();
    all.sort_by_key(|(_, m)| (m.rect.x, m.rect.y));
    all
}

impl App {
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn clear(&mut self) {
        if self.screens.is_empty() {
            return;
        }
        for s in self.screens.drain(..) {
            self.engine.detach(s.view);
            drop(s.surface);
            drop(s.window);
        }
        if let Some(gpu) = &self.gpu {
            gpu.device.poll(w::PollType::wait_indefinitely()).ok();
        }
    }

    fn build(&mut self, event_loop: &ActiveEventLoop) -> anyhow::Result<()> {
        self.clear();
        let monitors = describe(event_loop);
        self.monitors = monitors.iter().map(|(_, m)| m.clone()).collect();
        let mut placed = Vec::new();
        for (handle, info) in monitors {
            let attrs = Window::default_attributes()
                .with_title("Bulb")
                .with_decorations(false)
                .with_resizable(false)
                .with_visible(false)
                .with_window_level(WindowLevel::AlwaysOnBottom);
            let attrs = place(attrs, &handle, &info);
            let window = Arc::new(event_loop.create_window(attrs)?);
            window.set_cursor_hittest(false).ok();
            if !self.desktop.shows_adopted() {
                window.set_visible(true);
            }
            self.desktop.adopt(&window, info.rect)?;
            let surface = self.instance.create_surface(window.clone())?;
            if self.gpu.is_none() {
                self.gpu = Some(pollster::block_on(gpu::open(
                    self.instance.clone(),
                    Some(&surface),
                ))?);
            }
            let gpu = self.gpu.as_ref().ok_or_else(|| anyhow::anyhow!("no gpu"))?;
            let caps = surface.get_capabilities(&gpu.adapter);
            let format = pick_format(&caps.formats)
                .ok_or_else(|| anyhow::anyhow!("no 8-bit UNORM surface format"))?;
            let size = window.inner_size();
            let config = w::SurfaceConfiguration {
                usage: surface_usage(&caps, &gpu.device),
                format,
                width: size.width.max(1),
                height: size.height.max(1),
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
            let screen = handle.name();
            let view = self
                .engine
                .attach_screen(&gpu.device, format, screen.as_deref());
            placed.push(format!(
                "{:?}={}",
                screen.unwrap_or_default(),
                self.engine.wallpaper_name(view).unwrap_or_default()
            ));
            self.screens.push(Screen {
                window,
                surface,
                config,
                view,
                rect: info.rect,
                occluded: false,
                active: true,
                repositioned: false,
                cadence: Cadence::default(),
            });
        }
        let now = self.now();
        self.meter.reset(self.screens.len(), now);
        if let Some(gpu) = &self.gpu {
            let info = gpu.adapter.get_info();
            let line = format!(
                "wallpaper on {} screen(s) [{}], {} ({:?}), {}",
                self.screens.len(),
                placed.join(", "),
                info.name,
                info.backend,
                self.engine.source_status()
            );
            if self.log.fresh(&line) {
                crate::logfile::info(&line);
            }
        }
        Ok(())
    }

    fn poll(&mut self, event_loop: &ActiveEventLoop) {
        let mono = Instant::now();
        let wall = SystemTime::now();
        if let Some((m, w)) = self.polled
            && mono.duration_since(m) < POLL
        {
            let _ = w;
            return;
        }
        let woke = self.polled.is_some_and(|(m, w)| {
            let wall_delta = wall.duration_since(w).map_or(0., |d| d.as_secs_f64());
            plan::slept(wall_delta, mono.duration_since(m).as_secs_f64())
        });
        self.polled = Some((mono, wall));
        let status = self.desktop.poll();
        let seen: Vec<Monitor> = describe(event_loop).into_iter().map(|(_, m)| m).collect();
        let now = self.now();
        let asleep = crate::platform::displays_asleep();
        let changed = self.layout.changed(&self.monitors, &seen, now, asleep);
        if woke {
            self.desktop.resumed();
        }
        if let Some(event) = self.desktop.layout_event() {
            crate::logfile::info(&format!(
                "wallpaper: {event}, rebuild in {}s",
                plan::LAYOUT_SETTLE_SECS
            ));
            self.events.note(event, now);
        }
        if !self.retry.ready(now) {
            self.engine.set_occluded(true);
            return;
        }
        let reason = plan::rebuild_reason(self.screens.is_empty(), status.rebuild, changed, woke)
            .or_else(|| self.events.due(now).map(plan::Rebuild::Event))
            .or_else(|| (!asleep && self.misplaced()).then_some(plan::Rebuild::Misplaced));
        if let Some(reason) = reason {
            let note = format!("wallpaper rebuild: {}", reason.label());
            if self.rebuilds.fresh(&note) {
                crate::logfile::info(&note);
            }
            if self.try_build(event_loop) {
                self.events = plan::EventWatch::default();
                self.rebuilds = ChangeLog::default();
            }
            self.engine.set_paused(false);
        }
        let screens: Vec<(Rect, bool)> =
            self.screens.iter().map(|s| (s.rect, s.occluded)).collect();
        let decision = plan::decide(&screens, &status);
        for (s, active) in self.screens.iter_mut().zip(&decision.active) {
            s.active = *active;
        }
        self.engine.set_occluded(decision.all_idle);
        if let Some(gpu) = &self.gpu {
            for chore in &mut self.chores {
                chore.poll(gpu);
            }
        }
    }

    fn try_build(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let Err(e) = self.build(event_loop) else {
            self.retry.succeeded();
            self.failures = ChangeLog::default();
            return true;
        };
        self.clear();
        let line = format!("rebuild failed: {e:#}");
        if self.failures.fresh(&line) {
            crate::logfile::error(&line);
        }
        if self.retry.failed(self.now()) == plan::Retry::GiveUp {
            self.error = Some(e.context(format!(
                "wallpaper rebuild failed {} times in a row",
                self.retry.failures()
            )));
            self.exit_requested = true;
            event_loop.exit();
        }
        false
    }

    fn misplaced(&mut self) -> bool {
        let mut rebuild = false;
        for (i, s) in self.screens.iter_mut().enumerate() {
            let Some(info) = self.monitors.get(i) else {
                return true;
            };
            match plan::placement(on_its_screen(&s.window, info), s.repositioned) {
                plan::Placement::Fine => s.repositioned = false,
                plan::Placement::Rebuild => rebuild = true,
                plan::Placement::Reposition => {
                    crate::logfile::info(&format!(
                        "wallpaper window {i} at {:?} (scale {}) is off its screen {:?}, repositioning to {:?}",
                        window_frame(&s.window),
                        s.window.scale_factor(),
                        info.rect,
                        plan::points_frame(info)
                    ));
                    s.repositioned = true;
                    if let Err(e) = self.desktop.reposition(&s.window, info) {
                        crate::logfile::error(&format!("reposition failed: {e:#}"));
                        rebuild = true;
                    }
                }
            }
        }
        rebuild
    }

    fn draw_all(&mut self) {
        let now = self.now();
        let quiet = self.engine.quiet_for(now);
        let Some(interval) = self.engine.pacer.interval(quiet) else {
            for s in &mut self.screens {
                s.cadence.reset();
            }
            return;
        };
        let Some(gpu) = self.gpu.as_ref() else {
            return;
        };
        for (i, s) in self.screens.iter_mut().enumerate() {
            if !s.active {
                s.cadence.reset();
                continue;
            }
            let now = self.start.elapsed().as_secs_f64();
            if !s.cadence.due(now, interval) {
                continue;
            }
            s.cadence.mark(now, interval);
            let asked = Instant::now();
            let acquired = s.surface.get_current_texture();
            let acquire = asked.elapsed().as_secs_f64();
            let frame = match acquired {
                w::CurrentSurfaceTexture::Success(f) | w::CurrentSurfaceTexture::Suboptimal(f) => f,
                w::CurrentSurfaceTexture::Outdated | w::CurrentSurfaceTexture::Lost => {
                    s.surface.configure(&gpu.device, &s.config);
                    continue;
                }
                _ => continue,
            };
            let v = Viewport {
                width: s.config.width,
                height: s.config.height,
                dpr: s.window.scale_factor() as f32,
            };
            self.engine
                .panels(s.view, &gpu.device, &gpu.queue, v, now, false);
            let mut encoder = gpu
                .device
                .create_command_encoder(&w::CommandEncoderDescriptor::default());
            self.engine
                .encode(s.view, &gpu.queue, &mut encoder, &frame.texture, v, now);
            gpu.queue.submit([encoder.finish()]);
            self.engine.submitted(s.view);
            s.window.pre_present_notify();
            gpu.queue.present(frame);
            self.meter.drawn(i, acquire);
        }
    }

    fn next_frame(&self, now: f64, quiet: f64) -> Option<f64> {
        let interval = self.engine.pacer.interval(quiet)?;
        self.screens
            .iter()
            .filter(|s| s.active)
            .map(|s| s.cadence.next(now, interval))
            .reduce(f64::min)
    }

    fn screen_mut(&mut self, id: WindowId) -> Option<&mut Screen> {
        self.screens.iter_mut().find(|s| s.window.id() == id)
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.screens.is_empty() && self.retry.ready(self.now()) {
            self.try_build(event_loop);
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if !self.exit_requested {
            crate::logfile::error(
                "wallpaper event loop stopped by the system; exiting non-zero for launchd",
            );
            std::process::exit(UNEXPECTED_EXIT);
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let device = self.gpu.as_ref().map(|g| g.device.clone());
        let Some(s) = self.screen_mut(id) else {
            return;
        };
        match event {
            WindowEvent::Resized(size) => {
                s.config.width = size.width.max(1);
                s.config.height = size.height.max(1);
                if let Some(d) = device {
                    s.surface.configure(&d, &s.config);
                }
            }
            WindowEvent::Occluded(on) => {
                s.occluded = on;
                self.polled = None;
            }
            WindowEvent::ScaleFactorChanged { .. } => self.polled = None,
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.exit_after.is_some_and(|d| self.start.elapsed() >= d) {
            self.exit_requested = true;
            event_loop.exit();
            return;
        }
        self.poll(event_loop);
        let now = self.now();
        self.engine.advance(now);
        self.draw_all();
        if let Some(line) = self.meter.report(self.now()) {
            crate::logfile::info(&line);
        }
        let now = self.now();
        let quiet = self.engine.quiet_for(now);
        let next = self.next_frame(now, quiet);
        let wake = next.map_or_else(
            || Instant::now() + Duration::from_millis(250),
            |at| self.start + Duration::from_secs_f64(at.max(now + 0.001)),
        );
        let poll_at = self.polled.map_or_else(Instant::now, |(m, _)| m + POLL);
        event_loop.set_control_flow(ControlFlow::WaitUntil(wake.min(poll_at)));
    }
}

impl DesktopHost for WallpaperHost {
    fn name(&self) -> &'static str {
        "wallpaper"
    }

    fn run(self: Box<Self>, engine: Engine) -> anyhow::Result<()> {
        let mut builder = EventLoop::builder();
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
            builder.with_activation_policy(ActivationPolicy::Accessory);
        }
        let event_loop = builder.build()?;
        let Self {
            desktop,
            exit_after,
            chores,
        } = *self;
        let mut app = App {
            engine,
            desktop,
            exit_after,
            chores,
            instance: gpu::instance(),
            gpu: None,
            screens: Vec::new(),
            monitors: Vec::new(),
            start: Instant::now(),
            polled: None,
            error: None,
            log: ChangeLog::default(),
            rebuilds: ChangeLog::default(),
            failures: ChangeLog::default(),
            layout: plan::LayoutWatch::default(),
            events: plan::EventWatch::default(),
            retry: plan::Backoff::default(),
            exit_requested: false,
            meter: FrameMeter::new(FRAME_LOG_SECS),
        };
        event_loop.run_app(&mut app)?;
        if let Some(e) = app.error {
            return Err(e);
        }
        anyhow::ensure!(
            app.exit_requested,
            "wallpaper event loop ended without a requested exit"
        );
        Ok(())
    }
}
