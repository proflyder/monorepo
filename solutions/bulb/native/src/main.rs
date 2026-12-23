use bulb_native::gpu;
#[cfg(windows)]
use bulb_native::loopback;
mod music;
use std::{sync::Arc, time::Instant};
use winit::{
    application::ApplicationHandler,
    event::{ElementState, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{Fullscreen, Window, WindowId},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Default)]
struct App {
    live: Option<Live>,
    track: Option<music::Track>,
    #[cfg(windows)]
    input: Option<loopback::Input>,
    smoke: bool,
    bench: bool,
    error: Option<Box<dyn std::error::Error>>,
}
struct Live {
    window: Arc<Window>,
    render: gpu::Renderer,
    start: Instant,
    visible: bool,
}
impl Live {
    fn configure(&mut self, scale: u32) -> Result<()> {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        self.render.resize(size, scale)?;
        self.window.set_title(&format!(
            "Bulb · {} × {} · {}%    |    Scale − / +   ·   Reset 0   ·   F11",
            size.width, size.height, scale
        ));
        self.window.request_redraw();
        Ok(())
    }
}
impl App {
    fn init(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        if self.live.is_some() {
            return Ok(());
        }
        let window = Arc::new(
            event_loop.create_window(
                Window::default_attributes()
                    .with_inner_size(winit::dpi::PhysicalSize::new(1280, 720))
                    .with_visible(!self.smoke && !self.bench)
                    .with_title("Bulb"),
            )?,
        );
        let render = pollster::block_on(gpu::Renderer::new(window.clone()))?;
        let mut live = Live {
            window,
            render,
            start: Instant::now(),
            visible: true,
        };
        live.configure(100)?;
        if self.bench {
            live.render.benchmark()?;
            event_loop.exit();
        } else if self.smoke {
            let mut probes = Vec::new();
            for (i, scale) in [100, 75, 150, 100, 100].into_iter().enumerate() {
                live.configure(scale)?;
                let scene = bulb::study([1.06, 2.78, 7.2, 9.5, 1.06][i], 16. / 9.);
                probes.push(live.render.probe(&scene)?);
                live.render.render(&scene)?;
            }
            if probes[0] != probes[4] || probes[0] == probes[3] {
                return Err("Smoke frame comparison failed".into());
            }
            println!("Smoke test succeeded");
            event_loop.exit();
        } else if let Some(track) = &mut self.track {
            track.start()?;
        }
        self.live = Some(live);
        Ok(())
    }
    fn event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) -> Result<()> {
        let Some(l) = &mut self.live else {
            return Ok(());
        };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Occluded(state) => {
                l.visible = !state;
                if !state {
                    l.window.request_redraw()
                }
            }
            WindowEvent::Resized(_) => l.configure(l.render.scale())?,
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                let PhysicalKey::Code(key) = event.physical_key else {
                    return Ok(());
                };
                let scale = l.render.scale();
                let next = match key {
                    KeyCode::Escape => {
                        event_loop.exit();
                        return Ok(());
                    }
                    KeyCode::F11 => {
                        l.window.set_fullscreen(
                            l.window
                                .fullscreen()
                                .is_none()
                                .then_some(Fullscreen::Borderless(None)),
                        );
                        return Ok(());
                    }
                    KeyCode::Equal | KeyCode::NumpadAdd => (scale + 25).min(200),
                    KeyCode::Minus | KeyCode::NumpadSubtract => (scale - 25).max(25),
                    KeyCode::Digit0 => 100,
                    _ => return Ok(()),
                };
                if scale != next {
                    if let Err(e) = l.configure(next) {
                        eprintln!("Scale rejected: {e}")
                    }
                }
            }
            WindowEvent::RedrawRequested if l.visible => {
                let size = l.window.inner_size();
                if size.width == 0 || size.height == 0 {
                    return Ok(());
                }
                let aspect = size.width as f32 / size.height as f32;
                #[cfg(windows)]
                let input = self.input.as_ref().map(|i| i.sample(aspect)).transpose()?;
                #[cfg(not(windows))]
                let input: Option<[f32; 64]> = None;
                let uniforms = if let Some(view) = input {
                    view
                } else if let Some(track) = &mut self.track {
                    let t = track.time();
                    if track.ended(t) {
                        event_loop.exit();
                        return Ok(());
                    }
                    track.sample(t, aspect)
                } else {
                    bulb::study(l.start.elapsed().as_secs_f64() % 12., aspect)
                };
                l.window.pre_present_notify();
                l.render.render(&uniforms)?;
                l.window.request_redraw()
            }
            _ => (),
        }
        Ok(())
    }
}
impl ApplicationHandler for App {
    fn resumed(&mut self, ev: &ActiveEventLoop) {
        if let Err(e) = self.init(ev) {
            self.error = Some(e);
            ev.exit()
        }
    }
    fn window_event(&mut self, ev: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Err(e) = self.event(ev, event) {
            self.error = Some(e);
            ev.exit()
        }
    }
}
fn main() -> Result<()> {
    let mut app = App::default();
    if let Some(arg) = std::env::args_os().nth(1) {
        if arg == "--pid" {
            #[cfg(windows)]
            {
                app.input = Some(loopback::Input::new(
                    std::env::args().nth(2).ok_or("Expected PID")?.parse()?,
                )?);
            }
            #[cfg(not(windows))]
            return Err("Process input requires Windows".into());
        } else if arg == "--bench" {
            app.bench = true
        } else if arg == "--smoke" {
            app.smoke = true
        } else {
            app.track = Some(music::Track::load(std::path::Path::new(&arg))?)
        }
    }
    EventLoop::new()?.run_app(&mut app)?;
    if let Some(e) = app.error {
        return Err(e);
    }
    Ok(())
}
