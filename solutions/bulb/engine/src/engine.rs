use crate::audio::AudioSource;
use crate::config::Config;
use crate::feed::{self, Feed, Input};
use crate::fetch::{Shared, unix_now};
use crate::hud::format::{HudView, WeatherView, hud_view, weather_view};
use crate::hud::layout::{self, ClockInput, Metrics};
use crate::hud::paint::{self, Panel};
use crate::hud::text::Fonts;
use crate::media::{self, TrackLine};
use crate::pacing::Pacer;
use crate::render::{Frame, PANELS, Place, Renderer};
use crate::stage::{self, Viewport};
use crate::time::{Local, local_hms};
use bulb::{Look, Scene};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use wgpu as w;

pub const HUD_SLOT: usize = 0;
pub const CLOCK_SLOT: usize = 1;
pub const TRACK_SLOT: usize = 2;
const TINT_EVERY: f64 = 2.;
const PANEL_CHECK: f64 = 0.5;
pub const DEFAULT_TINT: [f32; 3] = [167. / 255., 120. / 255., 1.];

#[must_use]
pub fn wallpaper_look() -> Look {
    Look {
        glow: 1.08,
        clarity: 0.43,
        reflections: 1.,
        ..Look::default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Contents {
    pub hud: Option<HudView>,
    pub time: String,
    pub date: String,
    pub weather: Option<WeatherView>,
    pub snap: Option<String>,
    pub track: Option<TrackLine>,
}

struct View {
    renderer: Renderer,
    keys: [u64; PANELS],
    checked_at: f64,
}

pub type ViewId = usize;

pub struct Engine {
    pub config: Config,
    scene: Scene,
    feed: Feed,
    clock: feed::Clock,
    ticks: u64,
    source: Box<dyn AudioSource>,
    link: Shared,
    fonts: Fonts,
    pub pacer: Pacer,
    views: Vec<Option<View>>,
    tint: [f32; 3],
    tint_at: f64,
    media: Option<media::Sources>,
    track_key: Option<(String, bool)>,
    timeline: media::Timeline,
    inputs: Vec<Input>,
    pub snapshot_stamp: Option<String>,
    pub show_clock: bool,
    pub frames: u64,
}

fn key<T: std::fmt::Debug>(value: &T, extra: &[u32]) -> u64 {
    let mut h = DefaultHasher::new();
    format!("{value:?}").hash(&mut h);
    extra.hash(&mut h);
    h.finish()
}

impl Engine {
    #[must_use]
    pub fn new(config: Config, source: Box<dyn AudioSource>, link: Shared, fonts: Fonts) -> Self {
        let mut scene = Scene::new();
        scene.look = wallpaper_look();
        if !config.scene.reflections {
            scene.look.reflections = 0.;
        }
        let pacer = Pacer::new(
            config.render.fps,
            config.render.idle_fps,
            f64::from(config.render.idle_after_secs),
        );
        let show_clock = config.clock.enabled;
        Self {
            config,
            scene,
            feed: Feed::new(),
            clock: feed::Clock::default(),
            ticks: 0,
            source,
            link,
            fonts,
            pacer,
            views: Vec::new(),
            tint: DEFAULT_TINT,
            tint_at: f64::NEG_INFINITY,
            media: None,
            track_key: None,
            timeline: media::Timeline::default(),
            inputs: Vec::new(),
            snapshot_stamp: None,
            show_clock,
            frames: 0,
        }
    }

    pub fn attach(&mut self, device: &w::Device, format: w::TextureFormat) -> ViewId {
        let view = View {
            renderer: Renderer::new(device, format),
            keys: [0; PANELS],
            checked_at: f64::NEG_INFINITY,
        };
        if let Some(i) = self.views.iter().position(Option::is_none) {
            self.views[i] = Some(view);
            i
        } else {
            self.views.push(Some(view));
            self.views.len() - 1
        }
    }

    pub fn detach(&mut self, id: ViewId) {
        if let Some(slot) = self.views.get_mut(id) {
            *slot = None;
        }
    }

    #[must_use]
    pub fn has_panel(&self, id: ViewId, slot: usize) -> bool {
        self.views
            .get(id)
            .and_then(Option::as_ref)
            .is_some_and(|v| v.renderer.panel_size(slot).is_some())
    }

    pub fn set_media(&mut self, media: media::Sources) {
        self.media = Some(media);
    }

    fn sync_track(&mut self) -> Option<TrackLine> {
        let now = self.media.as_ref().and_then(media::Sources::get);
        let key = now.as_ref().map(|n| (n.key(), n.energetic()));
        if key != self.track_key {
            if let Some((k, energetic)) = &key {
                self.scene.set_track(
                    bulb::pipeline::track_seed(k.as_bytes()),
                    bulb::pipeline::track_energy(*energetic, 0.5),
                );
            }
            self.track_key = key;
        }
        now.and_then(|n| n.line())
    }

    pub fn track_progress(&mut self, now: f64) -> Option<f32> {
        let playing = self.media.as_ref().and_then(media::Sources::get);
        self.timeline.update(playing.as_ref(), now);
        playing
            .and_then(|n| n.line())
            .and(self.timeline.progress(now))
    }

    #[must_use]
    pub fn source_status(&self) -> String {
        self.source.status()
    }

    pub fn advance(&mut self, now: f64) {
        self.source.drain(&mut self.inputs);
        for input in self.inputs.drain(..) {
            self.feed.accept(input, now);
        }
        if self.pacer.interval(0.).is_none() {
            return;
        }
        let (scene, feed, ticks) = (&mut self.scene, &mut self.feed, &mut self.ticks);
        self.clock.advance(now, |at| {
            feed.step(scene, at);
            *ticks += 1;
        });
    }

    pub fn warm_up(&mut self, steps: u32) {
        for i in 0..steps {
            self.feed
                .step(&mut self.scene, f64::from(i) * feed::STEP_SECS);
            self.ticks += 1;
        }
    }

    #[must_use]
    pub fn quiet_for(&self, now: f64) -> f64 {
        self.feed.quiet_for(now)
    }

    #[must_use]
    pub fn live_ticks(&self) -> u64 {
        self.feed.live_ticks
    }

    #[must_use]
    pub fn palette(&self) -> [f32; 9] {
        self.scene.palette()
    }

    fn scene_time(&self, now: f64) -> f32 {
        let fraction = self.clock.fraction(now);
        ((self.ticks.max(1) - 1) as f32 + fraction) * 0.01
    }

    #[must_use]
    pub fn contents(&mut self, wall: f64) -> Contents {
        let link = self.link.link();
        let local = Local::now();
        let hud = self.config.hud.enabled.then(|| {
            let mut v = hud_view(&link, wall, &|t| {
                jiff::Timestamp::from_microsecond((t * 1e6) as i64)
                    .map_or_else(|_| "--:--:--".into(), local_hms)
            });
            v.snap.clone_from(&self.snapshot_stamp);
            v
        });
        let weather = (self.config.weather.enabled && self.config.clock.enabled)
            .then(|| {
                link.data
                    .as_ref()
                    .and_then(|d| d.weather.as_ref())
                    .map(weather_view)
            })
            .flatten();
        let track = self.sync_track();
        Contents {
            track,
            hud,
            time: local.hm(),
            date: local.long_date(),
            weather,
            snap: if self.config.hud.enabled {
                None
            } else {
                self.snapshot_stamp.clone()
            },
        }
    }

    fn refresh_tint(&mut self, now: f64) {
        if now - self.tint_at < TINT_EVERY {
            return;
        }
        self.tint_at = now;
        let p = self.scene.palette();
        let q = |v: f32| (v.clamp(0., 1.) * 255.).round() / 255.;
        self.tint = [q(p[6]), q(p[7]), q(p[8])];
    }

    #[allow(clippy::too_many_lines)]
    pub fn panels(
        &mut self,
        id: ViewId,
        device: &w::Device,
        queue: &w::Queue,
        v: Viewport,
        now: f64,
        force: bool,
    ) {
        let Some(Some(view)) = self.views.get(id) else {
            return;
        };
        if !force && now - view.checked_at < PANEL_CHECK {
            return;
        }
        self.refresh_tint(now);
        let contents = self.contents(unix_now());
        let (css_w, _) = v.css();
        let metrics = Metrics::for_viewport(css_w);
        let scale = v.dpr * self.config.hud.scale / 100.;
        let tint_bits: Vec<u32> = self.tint.iter().map(|x| x.to_bits()).collect();
        let size = [v.width, v.height, v.dpr.to_bits(), scale.to_bits()];
        let hud_key = key(&contents.hud, &[tint_bits.clone(), size.to_vec()].concat());
        let show_time = self.show_clock;
        let clock_input = (show_time || contents.weather.is_some()).then(|| {
            (
                contents.time.clone(),
                contents.date.clone(),
                contents.weather.clone(),
                contents.snap.clone(),
            )
        });
        let right = self.config.clock_corner().right();
        let hud_right = self.config.hud.corner.right();
        let clock_key = key(
            &(&clock_input, show_time, right),
            &[tint_bits.clone(), size.to_vec()].concat(),
        );
        let track_key = key(&contents.track, &[tint_bits, size.to_vec()].concat());
        let Some(Some(view)) = self.views.get_mut(id) else {
            return;
        };
        view.checked_at = now;
        let renderer = &mut view.renderer;
        if force || hud_key != view.keys[HUD_SLOT] {
            view.keys[HUD_SLOT] = hud_key;
            let panel = contents.hud.as_ref().and_then(|view| {
                let block = layout::hud(&mut self.fonts, view, metrics, self.tint, hud_right);
                paint::paint(&block, scale, &mut self.fonts)
            });
            renderer.set_panel(device, queue, HUD_SLOT, panel.as_ref());
        }
        if force || clock_key != view.keys[CLOCK_SLOT] {
            view.keys[CLOCK_SLOT] = clock_key;
            let panel: Option<Panel> =
                clock_input
                    .as_ref()
                    .and_then(|(time, date, weather, snap)| {
                        let input = ClockInput {
                            show_time,
                            time,
                            date,
                            weather: weather.as_ref(),
                            snap: snap.as_deref(),
                        };
                        let block =
                            layout::clock(&mut self.fonts, &input, metrics, self.tint, right);
                        paint::paint(&block, scale, &mut self.fonts)
                    });
            renderer.set_panel(device, queue, CLOCK_SLOT, panel.as_ref());
        }
        if force || track_key != view.keys[TRACK_SLOT] {
            view.keys[TRACK_SLOT] = track_key;
            let (css_w, css_h) = v.css();
            let panel = contents.track.as_ref().and_then(|t| {
                let block =
                    layout::track(&mut self.fonts, &t.song, t.artist.as_deref(), css_w, css_h);
                paint::paint(&block, v.dpr, &mut self.fonts)
            });
            renderer.set_panel(device, queue, TRACK_SLOT, panel.as_ref());
        }
    }

    fn place(&self, id: ViewId, slot: usize, v: Viewport, gap: f32, now: f64) -> Option<Place> {
        let r = &self.views.get(id)?.as_ref()?.renderer;
        let (w, h) = r.panel_size(slot)?;
        let (mx, my) = r.panel_origin(slot)?;
        if slot == TRACK_SLOT {
            let bw = w as f32 - 2. * mx;
            return Some(Place {
                x: ((v.width as f32 - bw) / 2. - mx).round(),
                y: (layout::TRACK_TOP * v.height as f32 - my).round(),
                opacity: 1.,
                pulse: 0.,
            });
        }
        let corner = if slot == HUD_SLOT {
            self.config.hud.corner
        } else {
            self.config.clock_corner()
        };
        let block = (w as f32 - 2. * mx, h as f32 - 2. * my);
        let (x, y) = stage::place(corner, v, gap, block);
        let pulse = r.panel_period(slot).map_or(0., |period| {
            if self.snapshot_stamp.is_some() {
                1.
            } else {
                paint::pulse_alpha(period, now as f32)
            }
        });
        Some(Place {
            x: (x - mx).round(),
            y: (y - my).round(),
            opacity: self.config.hud.opacity / 100.,
            pulse,
        })
    }

    pub fn encode(
        &mut self,
        id: ViewId,
        queue: &w::Queue,
        encoder: &mut w::CommandEncoder,
        view: &w::TextureView,
        v: Viewport,
        now: f64,
    ) {
        let progress = self.track_progress(now);
        let Some(Some(slot)) = self.views.get(id) else {
            return;
        };
        let renderer = &slot.renderer;
        let geo = stage::layout(v);
        let t = self.scene_time(now);
        let tide = self.scene.sample(t, 1.);
        let spill = (self.config.scene.reflections).then(|| bulb::spill(&tide, geo.spill));
        let wave = stage::wave_uniform(
            geo.wave,
            v.dpr,
            self.feed.wave(),
            self.scene.palette(),
            progress,
        );
        let frame = Frame {
            size: (v.width, v.height),
            stage: stage::stage_uniform(v, now, self.config.scene.black_background),
            tide: &tide,
            spill: spill.as_ref(),
            orb: geo.orb,
            wave: &wave,
            panels: [
                self.place(id, HUD_SLOT, v, geo.gap, now),
                self.place(id, CLOCK_SLOT, v, geo.gap, now),
                self.place(id, TRACK_SLOT, v, geo.gap, now),
            ],
        };
        renderer.draw(queue, encoder, view, &frame);
        self.frames += 1;
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.pacer.set_paused(paused);
        self.clock.reset();
    }

    pub fn set_occluded(&mut self, occluded: bool) {
        self.pacer.set_occluded(occluded);
        self.clock.reset();
    }
}
