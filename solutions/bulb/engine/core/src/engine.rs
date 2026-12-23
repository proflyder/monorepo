use crate::audio::AudioSource;
use crate::config::Config;
use crate::feed::{self, Feed, Input};
use crate::fetch::{Shared, unix_now};
use crate::hud::format::{HudView, WeatherView, hud_view, weather_view};
use crate::hud::layout::{self, Block, ClockInput, Metrics};
use crate::hud::paint::{self, Panel};
use crate::hud::palette::{Adapt, Palette, STATIC_LEVEL};
use crate::hud::text::Fonts;
use crate::media::{self, TrackLine};
use crate::pacing::Pacer;
use crate::render::probe::{Probe, Region};
use crate::render::{PANELS, PanelLayer, Place, begin_pass, resume_pass};
use crate::stage::{self, Viewport};
use crate::time::{Local, local_hms};
use crate::wallpaper::{FrameContext, Registry, Signal, Slots, Wallpaper};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use wgpu as w;

pub const HUD_SLOT: usize = 0;
pub const CLOCK_SLOT: usize = 1;
pub const TRACK_SLOT: usize = 2;
const PANEL_CHECK: f64 = 0.5;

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
    panels: PanelLayer,
    wallpaper: usize,
    slot: usize,
    viewport: Option<Viewport>,
    keys: [u64; PANELS],
    blocks: [Option<Block>; PANELS],
    checked_at: f64,
    probe: Probe,
    adapt: [Adapt; 2],
}

struct Loaded {
    key: String,
    wallpaper: Box<dyn Wallpaper>,
}

pub type ViewId = usize;

pub struct Engine {
    pub config: Config,
    registry: Registry,
    wallpapers: Vec<Loaded>,
    signal: Signal,
    feed: Feed,
    clock: feed::Clock,
    ticks: u64,
    source: Box<dyn AudioSource>,
    link: Shared,
    fonts: Fonts,
    pub pacer: Pacer,
    views: Slots<View>,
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
    pub fn new(
        config: Config,
        registry: Registry,
        source: Box<dyn AudioSource>,
        link: Shared,
        fonts: Fonts,
    ) -> Self {
        let pacer = Pacer::new(
            config.render.fps,
            config.render.idle_fps,
            f64::from(config.render.idle_after_secs),
        );
        let show_clock = config.clock.enabled;
        let mut names: Vec<&str> = vec![registry.selector(&config.wallpaper.name)];
        for name in config.wallpaper.screens.values() {
            let name = registry.selector(name);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let wallpapers = names
            .into_iter()
            .map(|name| Loaded {
                key: name.to_owned(),
                wallpaper: registry.build(name, &config),
            })
            .collect();
        Self {
            config,
            registry,
            wallpapers,
            signal: Signal::default(),
            feed: Feed::new(),
            clock: feed::Clock::default(),
            ticks: 0,
            source,
            link,
            fonts,
            pacer,
            views: Slots::default(),
            media: None,
            track_key: None,
            timeline: media::Timeline::default(),
            inputs: Vec::new(),
            snapshot_stamp: None,
            show_clock,
            frames: 0,
        }
    }

    fn wallpaper_index(&self, name: &str) -> usize {
        let key = self.registry.selector(name);
        self.wallpapers
            .iter()
            .position(|l| l.key == key)
            .unwrap_or_default()
    }

    fn fallback_index(&mut self) -> usize {
        let key = self.registry.default_name();
        if let Some(i) = self.wallpapers.iter().position(|l| l.key == key) {
            return i;
        }
        self.wallpapers.push(Loaded {
            key: key.to_owned(),
            wallpaper: self.registry.fallback(&self.config),
        });
        self.wallpapers.len() - 1
    }

    pub fn attach(&mut self, device: &w::Device, format: w::TextureFormat) -> ViewId {
        self.attach_screen(device, format, None)
    }

    pub fn attach_screen(
        &mut self,
        device: &w::Device,
        format: w::TextureFormat,
        screen: Option<&str>,
    ) -> ViewId {
        let name = self.config.wallpaper.for_screen(screen).to_owned();
        let mut index = self.wallpaper_index(&name);
        let slot = match self.wallpapers[index].wallpaper.attach(device, format) {
            Ok(slot) => slot,
            Err(e) => {
                crate::logfile::error(&format!(
                    "wallpaper {:?}: {e:#}, using {:?}",
                    self.wallpapers[index].key,
                    self.registry.default_name()
                ));
                index = self.fallback_index();
                self.wallpapers[index]
                    .wallpaper
                    .attach(device, format)
                    .unwrap_or_else(|e| {
                        crate::logfile::error(&format!("fallback wallpaper: {e:#}"));
                        usize::MAX
                    })
            }
        };
        self.views.insert(View {
            panels: PanelLayer::new(device, format),
            wallpaper: index,
            slot,
            viewport: None,
            keys: [0; PANELS],
            blocks: [None, None, None],
            checked_at: f64::NEG_INFINITY,
            probe: Probe::default(),
            adapt: [Adapt::default(); 2],
        })
    }

    pub fn detach(&mut self, id: ViewId) {
        if let Some(view) = self.views.get(id) {
            let (index, slot) = (view.wallpaper, view.slot);
            if let Some(loaded) = self.wallpapers.get_mut(index) {
                loaded.wallpaper.detach(slot);
            }
        }
        self.views.remove(id);
    }

    #[must_use]
    pub fn wallpaper_name(&self, id: ViewId) -> Option<&str> {
        let view = self.views.get(id)?;
        Some(self.wallpapers.get(view.wallpaper)?.wallpaper.name())
    }

    #[must_use]
    pub fn has_panel(&self, id: ViewId, slot: usize) -> bool {
        self.views
            .get(id)
            .is_some_and(|v| v.panels.panel_size(slot).is_some())
    }

    pub fn set_media(&mut self, media: media::Sources) {
        self.media = Some(media);
    }

    fn sync_track(&mut self) -> Option<TrackLine> {
        let now = self.media.as_ref().and_then(media::Sources::get);
        let key = now.as_ref().map(|n| (n.key(), n.energetic()));
        if key != self.track_key {
            if let Some((k, energetic)) = &key {
                for loaded in &mut self.wallpapers {
                    loaded.wallpaper.set_track(k, *energetic);
                }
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
        let Some(frame) = self.pacer.interval(self.quiet_for(now)) else {
            return;
        };
        let mut clock = std::mem::take(&mut self.clock);
        clock.advance(now, frame, |at| self.step(at));
        self.clock = clock;
    }

    fn step(&mut self, at: f64) {
        let controls = self.feed.step(at);
        self.signal.update(self.feed.wave(), controls.is_some());
        for loaded in &mut self.wallpapers {
            loaded.wallpaper.step(controls, &self.signal);
        }
        self.ticks += 1;
    }

    pub fn warm_up(&mut self, steps: u32) {
        for i in 0..steps {
            self.step(f64::from(i) * feed::STEP_SECS);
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

    fn scene_time(&self, now: f64) -> f64 {
        let fraction = f64::from(self.clock.fraction(now));
        ((self.ticks.max(1) - 1) as f64 + fraction) * 0.01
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

    fn level(&self, view: &View, slot: usize) -> usize {
        if self.config.hud.adaptive {
            view.adapt[slot].level
        } else {
            STATIC_LEVEL
        }
    }

    fn palette(&self, level: usize) -> Palette {
        Palette::at_level(
            self.config.hud.palette,
            level,
            self.config.hud.opacity / 100.,
        )
    }

    fn sample(&mut self, id: ViewId, device: &w::Device, now: f64, wait: bool) -> bool {
        let Some(view) = self.views.get_mut(id) else {
            return false;
        };
        let Some(samples) = view.probe.take(device, wait) else {
            return false;
        };
        let mut changed = false;
        let mut holds = true;
        for (slot, y) in samples {
            if let Some(adapt) = view.adapt.get_mut(slot) {
                changed |= if wait {
                    adapt.jump(y, now)
                } else {
                    adapt.feed(y, now)
                };
                holds &= adapt.holds(y);
            }
        }
        view.probe.pace(holds);
        changed
    }

    pub fn submitted(&mut self, id: ViewId) {
        if let Some(view) = self.views.get_mut(id) {
            view.probe.submitted();
            view.panels.submitted();
            if let Some(loaded) = self.wallpapers.get_mut(view.wallpaper) {
                loaded.wallpaper.submitted(view.slot);
            }
        }
    }

    pub fn settle(
        &mut self,
        id: ViewId,
        device: &w::Device,
        queue: &w::Queue,
        v: Viewport,
        now: f64,
    ) {
        if self.sample(id, device, now, true) {
            self.panels(id, device, queue, v, now, true);
        }
    }

    fn regions(&self, id: ViewId, v: Viewport, now: f64) -> Vec<Region> {
        let Some(view) = self.views.get(id) else {
            return Vec::new();
        };
        let gap = stage::panel_gap(v);
        [HUD_SLOT, CLOCK_SLOT]
            .into_iter()
            .filter_map(|slot| {
                let place = self.place(id, slot, v, gap, now)?;
                let (w, h) = view.panels.panel_size(slot)?;
                let (mx, my) = view.panels.panel_origin(slot)?;
                let x = (place.x + mx).max(0.);
                let y = (place.y + my).max(0.);
                Some(Region {
                    slot,
                    x: x as u32,
                    y: y as u32,
                    w: (w as f32 - 2. * mx).max(0.) as u32,
                    h: (h as f32 - 2. * my).max(0.) as u32,
                })
            })
            .collect()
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
        let adapted = self.config.hud.adaptive && self.sample(id, device, now, false);
        let Some(view) = self.views.get(id) else {
            return;
        };
        if !force && !adapted && now - view.checked_at < PANEL_CHECK {
            return;
        }
        let hud_level = self.level(view, HUD_SLOT);
        let clock_level = self.level(view, CLOCK_SLOT);
        let hud_palette = self.palette(hud_level);
        let clock_palette = self.palette(clock_level);
        let contents = self.contents(unix_now());
        let (css_w, _) = v.css();
        let metrics = Metrics::for_viewport(css_w);
        let scale = v.dpr * self.config.hud.scale / 100.;
        let size = [v.width, v.height, v.dpr.to_bits(), scale.to_bits()];
        let scheme = self.config.hud.palette;
        let hud_key = key(&(&contents.hud, scheme, hud_level), &size);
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
            &(&clock_input, show_time, right, scheme, clock_level),
            &size,
        );
        let track_key = key(&contents.track, &size);
        let Some(view) = self.views.get_mut(id) else {
            return;
        };
        view.checked_at = now;
        let renderer = &mut view.panels;
        if force || hud_key != view.keys[HUD_SLOT] {
            view.keys[HUD_SLOT] = hud_key;
            let block = contents
                .hud
                .as_ref()
                .map(|hud| layout::hud(&mut self.fonts, hud, metrics, &hud_palette, hud_right));
            let panel = block
                .as_ref()
                .and_then(|block| paint::paint(block, scale, &mut self.fonts));
            view.blocks[HUD_SLOT] = block;
            renderer.set_panel(device, queue, HUD_SLOT, panel.as_ref());
        }
        if force || clock_key != view.keys[CLOCK_SLOT] {
            view.keys[CLOCK_SLOT] = clock_key;
            let block: Option<Block> = clock_input.as_ref().map(|(time, date, weather, snap)| {
                let input = ClockInput {
                    show_time,
                    time,
                    date,
                    weather: weather.as_ref(),
                    snap: snap.as_deref(),
                };
                layout::clock(&mut self.fonts, &input, metrics, &clock_palette, right)
            });
            let panel: Option<Panel> = block
                .as_ref()
                .and_then(|block| paint::paint(block, scale, &mut self.fonts));
            view.blocks[CLOCK_SLOT] = block;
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
        if self.config.hud.adaptive {
            let regions = self.regions(id, v, now);
            if let Some(view) = self.views.get_mut(id) {
                view.probe.prepare(device, &regions, (v.width, v.height));
            }
        }
    }

    fn place(&self, id: ViewId, slot: usize, v: Viewport, gap: f32, now: f64) -> Option<Place> {
        let r = &self.views.get(id)?.panels;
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

    #[must_use]
    pub fn panel_blocks(&self, id: ViewId, now: f64) -> Vec<(usize, (f32, f32), f32, Block)> {
        let Some(view) = self.views.get(id) else {
            return Vec::new();
        };
        let Some(v) = view.viewport else {
            return Vec::new();
        };
        let gap = stage::panel_gap(v);
        let scale = v.dpr * self.config.hud.scale / 100.;
        [HUD_SLOT, CLOCK_SLOT]
            .into_iter()
            .filter_map(|slot| {
                let block = view.blocks[slot].clone()?;
                let place = self.place(id, slot, v, gap, now)?;
                let (mx, my) = view.panels.panel_origin(slot)?;
                Some((slot, (place.x + mx, place.y + my), scale, block))
            })
            .collect()
    }

    pub fn encode(
        &mut self,
        id: ViewId,
        queue: &w::Queue,
        encoder: &mut w::CommandEncoder,
        target: &w::Texture,
        v: Viewport,
        now: f64,
    ) {
        let target_view = target.create_view(&w::TextureViewDescriptor::default());
        let progress = self.track_progress(now);
        let gap = stage::panel_gap(v);
        let places = [
            self.place(id, HUD_SLOT, v, gap, now),
            self.place(id, CLOCK_SLOT, v, gap, now),
            self.place(id, TRACK_SLOT, v, gap, now),
        ];
        let scene_time = self.scene_time(now);
        let Some(view) = self.views.get_mut(id) else {
            return;
        };
        let Some(loaded) = self.wallpapers.get_mut(view.wallpaper) else {
            return;
        };
        if view.viewport != Some(v) {
            view.viewport = Some(v);
            loaded.wallpaper.resize(view.slot, v);
        }
        let frame = FrameContext {
            viewport: v,
            now,
            scene_time,
            signal: &self.signal,
            progress,
        };
        loaded.wallpaper.encode(view.slot, queue, encoder, &frame);
        let probing = self.config.hud.adaptive && view.probe.due(now) && view.probe.ready(target);
        let mut pass = begin_pass(encoder, &target_view);
        loaded.wallpaper.render(view.slot, queue, &mut pass, &frame);
        if probing {
            drop(pass);
            view.probe.copy(encoder, target, now);
            pass = resume_pass(encoder, &target_view);
        }
        view.panels
            .draw(queue, &mut pass, (v.width, v.height), places);
        drop(pass);
        self.frames += 1;
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.pacer.set_paused(paused);
        self.rest();
    }

    pub fn set_occluded(&mut self, occluded: bool) {
        self.pacer.set_occluded(occluded);
        self.rest();
    }

    fn rest(&mut self) {
        self.clock.reset();
        if let Some(media) = &self.media {
            media.set_idle(self.pacer.stopped());
        }
    }
}
