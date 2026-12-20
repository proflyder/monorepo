use super::{DesktopHost, Signal, apply, gpu};
use crate::engine::Engine;
use crate::render::pick_format;
use crate::stage::Viewport;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wgpu as w;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

pub struct WindowedHost {
    pub width: u32,
    pub height: u32,
    pub exit_after: Option<Duration>,
}

impl Default for WindowedHost {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            exit_after: None,
        }
    }
}

struct Surface {
    window: Arc<Window>,
    surface: w::Surface<'static>,
    gpu: gpu::Gpu,
    config: w::SurfaceConfiguration,
    view: crate::engine::ViewId,
}

struct App {
    engine: Engine,
    host: WindowedHost,
    surface: Option<Surface>,
    start: Instant,
    paused: bool,
    error: Option<anyhow::Error>,
}

impl App {
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn create(&mut self, event_loop: &ActiveEventLoop) -> anyhow::Result<()> {
        let attrs = Window::default_attributes()
            .with_title("Bulb")
            .with_inner_size(winit::dpi::LogicalSize::new(
                self.host.width,
                self.host.height,
            ));
        let window = Arc::new(event_loop.create_window(attrs)?);
        let instance = gpu::instance();
        let surface = instance.create_surface(window.clone())?;
        let gpu = pollster::block_on(gpu::open(instance, Some(&surface)))?;
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = pick_format(&caps.formats)
            .ok_or_else(|| anyhow::anyhow!("no 8-bit UNORM surface format"))?;
        let size = window.inner_size();
        let config = w::SurfaceConfiguration {
            usage: w::TextureUsages::RENDER_ATTACHMENT,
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
        let view = self.engine.attach(&gpu.device, format);
        let info = gpu.adapter.get_info();
        crate::logfile::info(&format!(
            "{} ({:?}), {}",
            info.name,
            info.backend,
            self.engine.source_status()
        ));
        self.surface = Some(Surface {
            window,
            surface,
            gpu,
            config,
            view,
        });
        Ok(())
    }

    fn resize(&mut self, width: u32, height: u32) {
        if let Some(s) = self.surface.as_mut() {
            s.config.width = width.max(1);
            s.config.height = height.max(1);
            s.surface.configure(&s.gpu.device, &s.config);
            s.window.request_redraw();
        }
    }

    fn draw(&mut self) {
        let now = self.now();
        let quiet = self.engine.quiet_for(now);
        if self.engine.pacer.begin(now, quiet).is_none() {
            return;
        }
        let Some(s) = self.surface.as_ref() else {
            return;
        };
        let frame = match s.surface.get_current_texture() {
            w::CurrentSurfaceTexture::Success(f) | w::CurrentSurfaceTexture::Suboptimal(f) => f,
            w::CurrentSurfaceTexture::Outdated | w::CurrentSurfaceTexture::Lost => {
                s.surface.configure(&s.gpu.device, &s.config);
                return;
            }
            _ => return,
        };
        let v = Viewport {
            width: s.config.width,
            height: s.config.height,
            dpr: s.window.scale_factor() as f32,
        };
        let view = frame
            .texture
            .create_view(&w::TextureViewDescriptor::default());
        self.engine
            .panels(s.view, &s.gpu.device, &s.gpu.queue, v, now, false);
        let mut encoder = s
            .gpu
            .device
            .create_command_encoder(&w::CommandEncoderDescriptor::default());
        self.engine
            .encode(s.view, &s.gpu.queue, &mut encoder, &view, v, now);
        s.gpu.queue.submit([encoder.finish()]);
        s.window.pre_present_notify();
        s.gpu.queue.present(frame);
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.surface.is_none()
            && let Err(e) = self.create(event_loop)
        {
            self.error = Some(e);
            event_loop.exit();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => self.resize(size.width, size.height),
            WindowEvent::Occluded(on) => apply(&mut self.engine, Signal::Occluded(on)),
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => match logical_key {
                Key::Named(NamedKey::Escape) => event_loop.exit(),
                Key::Named(NamedKey::F11) => {
                    if let Some(s) = &self.surface {
                        let next = if s.window.fullscreen().is_some() {
                            None
                        } else {
                            Some(Fullscreen::Borderless(None))
                        };
                        s.window.set_fullscreen(next);
                    }
                }
                Key::Character(c) if c.eq_ignore_ascii_case("p") => {
                    self.paused = !self.paused;
                    apply(&mut self.engine, Signal::Pause(self.paused));
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = self.now();
        if self
            .host
            .exit_after
            .is_some_and(|d| self.start.elapsed() >= d)
        {
            event_loop.exit();
            return;
        }
        self.engine.advance(now);
        let quiet = self.engine.quiet_for(now);
        match self.engine.pacer.next_wake(now, quiet) {
            Some(at) => {
                if at <= now + 0.0005
                    && let Some(s) = &self.surface
                {
                    s.window.request_redraw();
                }
                let wake = self.start + Duration::from_secs_f64(at.max(now + 0.001));
                event_loop.set_control_flow(ControlFlow::WaitUntil(wake));
            }
            None => event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(250),
            )),
        }
    }
}

impl DesktopHost for WindowedHost {
    fn name(&self) -> &'static str {
        "windowed"
    }

    fn run(self: Box<Self>, engine: Engine) -> anyhow::Result<()> {
        let event_loop = EventLoop::new()?;
        let mut app = App {
            engine,
            host: *self,
            surface: None,
            start: Instant::now(),
            paused: false,
            error: None,
        };
        event_loop.run_app(&mut app)?;
        app.error.map_or(Ok(()), Err)
    }
}
