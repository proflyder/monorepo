pub mod package;
pub mod shader;

use crate::config::Config;
use crate::feed::{CONTROLS, WAVE_BANDS};
use crate::stage::Viewport;
use serde::de::DeserializeOwned;
use std::path::Path;
use wgpu as w;

pub const DEFAULT_ACCENT: [f32; 3] = [167. / 255., 120. / 255., 1.];
pub const SHADER: &str = "shader";

#[derive(Clone, Debug, PartialEq)]
pub struct Signal {
    pub bands: [f32; WAVE_BANDS],
    pub level: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
    pub beat: f32,
    pub live: bool,
    low_average: f32,
}

impl Default for Signal {
    fn default() -> Self {
        Self {
            bands: [0.; WAVE_BANDS],
            level: 0.,
            low: 0.,
            mid: 0.,
            high: 0.,
            beat: 0.,
            live: false,
            low_average: 0.,
        }
    }
}

fn mean(values: &[f32]) -> f32 {
    values.iter().sum::<f32>() / values.len() as f32
}

impl Signal {
    pub fn update(&mut self, bands: &[f32; WAVE_BANDS], live: bool) {
        self.bands = *bands;
        self.live = live;
        self.level = mean(bands);
        self.low = mean(&bands[..8]);
        self.mid = mean(&bands[8..32]);
        self.high = mean(&bands[32..]);
        let onset = self.low > self.low_average * 1.3 + 0.05;
        self.low_average += (self.low - self.low_average) * 0.02;
        self.beat = if onset { 1. } else { self.beat * 0.9 };
    }
}

pub struct FrameContext<'a> {
    pub viewport: Viewport,
    pub now: f64,
    pub scene_time: f32,
    pub signal: &'a Signal,
    pub progress: Option<f32>,
}

pub trait Wallpaper {
    fn name(&self) -> &str;

    fn step(&mut self, controls: Option<[f32; CONTROLS]>, signal: &Signal);

    fn set_track(&mut self, _key: &str, _energetic: bool) {}

    fn accent(&self) -> [f32; 3] {
        DEFAULT_ACCENT
    }

    fn attach(&mut self, device: &w::Device, format: w::TextureFormat) -> anyhow::Result<usize>;

    fn detach(&mut self, slot: usize);

    fn resize(&mut self, _slot: usize, _viewport: Viewport) {}

    fn encode(
        &mut self,
        _slot: usize,
        _queue: &w::Queue,
        _encoder: &mut w::CommandEncoder,
        _frame: &FrameContext,
    ) {
    }

    fn render(
        &mut self,
        slot: usize,
        queue: &w::Queue,
        pass: &mut w::RenderPass<'_>,
        frame: &FrameContext,
    );

    fn submitted(&mut self, _slot: usize) {}
}

pub type Build = fn(&Config) -> Box<dyn Wallpaper>;
pub type CheckSection = fn(&toml::Table) -> anyhow::Result<()>;

#[derive(Clone, Copy)]
pub struct Entry {
    pub name: &'static str,
    pub section: Option<(&'static str, CheckSection)>,
    pub build: Build,
}

fn check_section<T: DeserializeOwned>(table: &toml::Table) -> anyhow::Result<()> {
    toml::Value::Table(table.clone()).try_into::<T>()?;
    Ok(())
}

impl Entry {
    #[must_use]
    pub const fn new(name: &'static str, build: Build) -> Self {
        Self {
            name,
            section: None,
            build,
        }
    }

    #[must_use]
    pub fn with_section<T: DeserializeOwned>(mut self, section: &'static str) -> Self {
        self.section = Some((section, check_section::<T>));
        self
    }
}

fn build_shader(config: &Config) -> Box<dyn Wallpaper> {
    Box::new(shader::ShaderWallpaper::from_config(&config.shader))
}

#[derive(Clone)]
pub struct Registry {
    default: &'static str,
    entries: Vec<Entry>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::core()
    }
}

impl Registry {
    #[must_use]
    pub fn core() -> Self {
        Self {
            default: SHADER,
            entries: vec![Entry::new(SHADER, build_shader)],
        }
    }

    #[must_use]
    pub fn register(mut self, entry: Entry) -> Self {
        self.entries.retain(|e| e.name != entry.name);
        self.entries.push(entry);
        self
    }

    #[must_use]
    pub fn with_default(mut self, name: &'static str) -> Self {
        if self.entry(name).is_some() {
            self.default = name;
        }
        self
    }

    #[must_use]
    pub const fn default_name(&self) -> &'static str {
        self.default
    }

    #[must_use]
    pub fn names(&self) -> Vec<&'static str> {
        self.entries.iter().map(|e| e.name).collect()
    }

    #[must_use]
    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name == name)
    }

    #[must_use]
    pub fn selector<'a>(&'a self, name: &'a str) -> &'a str {
        if name.trim().is_empty() {
            self.default
        } else {
            name
        }
    }

    pub fn check(&self, config: &Config) -> anyhow::Result<()> {
        for (name, table) in &config.sections {
            let check = self
                .entries
                .iter()
                .find_map(|e| e.section.filter(|(s, _)| s == name))
                .map(|(_, check)| check);
            let Some(check) = check else {
                anyhow::bail!("unknown section [{name}]");
            };
            check(table).map_err(|e| anyhow::anyhow!("[{name}]: {e}"))?;
        }
        Ok(())
    }

    pub fn load(&self, path: &Path) -> anyhow::Result<Config> {
        let config = Config::load(path)?;
        self.check(&config)
            .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        Ok(config)
    }

    #[must_use]
    pub fn fallback(&self, config: &Config) -> Box<dyn Wallpaper> {
        self.entry(self.default)
            .map_or_else(|| build_shader(config), |e| (e.build)(config))
    }

    #[must_use]
    pub fn build(&self, name: &str, config: &Config) -> Box<dyn Wallpaper> {
        let selector = self.selector(name);
        if let Some(entry) = self.entry(selector) {
            return (entry.build)(config);
        }
        match package::PackageWallpaper::open(selector, config) {
            Ok(p) => Box::new(p),
            Err(e) => {
                crate::logfile::error(&format!(
                    "wallpaper {selector:?}: {e:#}, using {:?}",
                    self.default
                ));
                self.fallback(config)
            }
        }
    }
}

pub struct Slots<T> {
    items: Vec<Option<T>>,
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Self { items: Vec::new() }
    }
}

impl<T> Slots<T> {
    pub fn insert(&mut self, item: T) -> usize {
        if let Some(i) = self.items.iter().position(Option::is_none) {
            self.items[i] = Some(item);
            i
        } else {
            self.items.push(Some(item));
            self.items.len() - 1
        }
    }

    pub fn remove(&mut self, id: usize) {
        if let Some(slot) = self.items.get_mut(id) {
            *slot = None;
        }
    }

    #[must_use]
    pub fn get(&self, id: usize) -> Option<&T> {
        self.items.get(id).and_then(Option::as_ref)
    }

    pub fn get_mut(&mut self, id: usize) -> Option<&mut T> {
        self.items.get_mut(id).and_then(Option::as_mut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_splits_bands_and_flags_onsets() {
        let mut s = Signal::default();
        let quiet = [0.; WAVE_BANDS];
        for _ in 0..50 {
            s.update(&quiet, false);
        }
        assert!(s.beat < 1e-3);
        let mut kick = [0.; WAVE_BANDS];
        kick[..8].fill(0.8);
        s.update(&kick, true);
        assert!((s.beat - 1.).abs() < 1e-6);
        assert!((s.low - 0.8).abs() < 1e-6);
        assert!((s.level - 0.1).abs() < 1e-6);
        assert!(s.mid.abs() < 1e-6 && s.high.abs() < 1e-6);
        for _ in 0..400 {
            s.update(&kick, true);
        }
        assert!(s.beat < 0.1, "{}", s.beat);
    }

    #[test]
    fn slots_reuse_freed_ids() {
        let mut slots = Slots::default();
        let a = slots.insert(1);
        let b = slots.insert(2);
        slots.remove(a);
        assert_eq!(slots.insert(3), a);
        assert_eq!(slots.get(b), Some(&2));
        assert_eq!(slots.get(a), Some(&3));
    }

    #[test]
    fn registry_builds_names_and_falls_back_on_unknown_packages() {
        let mut config = Config::default();
        config.wallpaper.dir = Some("/nonexistent/wallpapers".into());
        let registry = Registry::core();
        for name in registry.names() {
            assert_eq!(registry.build(name, &config).name(), name);
        }
        assert_eq!(registry.build("", &config).name(), SHADER);
        assert_eq!(registry.build("aquarium", &config).name(), SHADER);
        assert_eq!(registry.with_default("aquarium").default_name(), SHADER);
    }

    #[derive(Default, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Fish {
        count: u32,
    }

    #[test]
    fn registry_checks_registered_sections() {
        fn fish(config: &Config) -> Box<dyn Wallpaper> {
            Box::new(shader::ShaderWallpaper::from_config(&config.shader))
        }
        let registry = Registry::core()
            .register(Entry::new("fish", fish).with_section::<Fish>("tank"))
            .with_default("fish");
        assert_eq!(registry.default_name(), "fish");
        let ok = Config::parse("[tank]\ncount = 3\n").unwrap();
        registry.check(&ok).unwrap();
        assert_eq!(ok.section::<Fish>("tank").count, 3);
        let bad = Config::parse("[tank]\ncolour = 3\n").unwrap();
        assert!(registry.check(&bad).is_err());
        let unknown = Config::parse("[pond]\ncount = 3\n").unwrap();
        assert!(registry.check(&unknown).is_err());
        assert!(Registry::core().check(&ok).is_err());
    }
}
