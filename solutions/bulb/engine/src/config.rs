use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "engine.toml";
pub const APP_DIR: &str = "bulb";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Corner {
    Tl,
    #[default]
    Tr,
    Bl,
    Br,
}

impl Corner {
    #[must_use]
    pub const fn mirror(self) -> Self {
        match self {
            Self::Tl => Self::Tr,
            Self::Tr => Self::Tl,
            Self::Bl => Self::Br,
            Self::Br => Self::Bl,
        }
    }

    #[must_use]
    pub const fn right(self) -> bool {
        matches!(self, Self::Tr | Self::Br)
    }

    #[must_use]
    pub const fn bottom(self) -> bool {
        matches!(self, Self::Bl | Self::Br)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClockCorner {
    #[default]
    Auto,
    Tl,
    Tr,
    Bl,
    Br,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    #[default]
    Auto,
    System,
    Station,
    Silent,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    pub url: String,
    pub token: String,
    pub token_file: Option<PathBuf>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Weather {
    pub enabled: bool,
    pub place: String,
}

impl Default for Weather {
    fn default() -> Self {
        Self {
            enabled: true,
            place: String::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hud {
    pub enabled: bool,
    pub corner: Corner,
    pub scale: f32,
    pub opacity: f32,
}

impl Default for Hud {
    fn default() -> Self {
        Self {
            enabled: true,
            corner: Corner::Tr,
            scale: 100.,
            opacity: 85.,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Clock {
    pub enabled: bool,
    pub corner: ClockCorner,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            enabled: true,
            corner: ClockCorner::Auto,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scene {
    pub black_background: bool,
    pub reflections: bool,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            black_background: false,
            reflections: true,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wallpaper {
    pub name: String,
    pub screens: BTreeMap<String, String>,
}

impl Default for Wallpaper {
    fn default() -> Self {
        Self {
            name: crate::wallpaper::BULB.into(),
            screens: BTreeMap::new(),
        }
    }
}

impl Wallpaper {
    #[must_use]
    pub fn for_screen(&self, screen: Option<&str>) -> &str {
        screen
            .and_then(|s| self.screens.get(s))
            .unwrap_or(&self.name)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Shader {
    pub file: Option<PathBuf>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Render {
    pub fps: u32,
    pub idle_fps: u32,
    pub idle_after_secs: u32,
    pub max_scale: f32,
}

impl Default for Render {
    fn default() -> Self {
        Self {
            fps: 30,
            idle_fps: 10,
            idle_after_secs: 5,
            max_scale: 2.,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Audio {
    pub source: SourceKind,
    pub station: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LockScreen {
    pub enabled: bool,
    pub minutes: u32,
    pub path: Option<PathBuf>,
}

impl Default for LockScreen {
    fn default() -> Self {
        Self {
            enabled: true,
            minutes: crate::lockscreen::DEFAULT_MINUTES,
            path: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Media {
    pub enabled: bool,
}

impl Default for Media {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Update {
    pub enabled: bool,
    pub hours: u32,
    pub logon_provider: bool,
}

impl Default for Update {
    fn default() -> Self {
        Self {
            enabled: true,
            hours: 6,
            logon_provider: false,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub server: Server,
    pub weather: Weather,
    pub hud: Hud,
    pub clock: Clock,
    pub wallpaper: Wallpaper,
    pub scene: Scene,
    pub shader: Shader,
    pub render: Render,
    pub audio: Audio,
    pub lockscreen: LockScreen,
    pub media: Media,
    pub update: Update,
}

impl Config {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let mut config: Self = toml::from_str(text)?;
        config.normalize();
        config.check_wallpapers()?;
        Ok(config)
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let mut config = match std::fs::read_to_string(path) {
            Ok(text) => {
                Self::parse(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(anyhow::anyhow!("{}: {e}", path.display())),
        };
        if config.server.token.trim().is_empty()
            && let Some(file) = &config.server.token_file
        {
            std::fs::read_to_string(file)
                .map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))?
                .trim()
                .clone_into(&mut config.server.token);
        }
        Ok(config)
    }

    fn check_wallpapers(&self) -> anyhow::Result<()> {
        let names = std::iter::once(&self.wallpaper.name).chain(self.wallpaper.screens.values());
        for name in names {
            anyhow::ensure!(
                crate::wallpaper::known(name),
                "unknown wallpaper {name:?}, expected one of {:?}",
                crate::wallpaper::NAMES
            );
        }
        Ok(())
    }

    fn normalize(&mut self) {
        self.hud.scale = self.hud.scale.clamp(50., 200.);
        self.hud.opacity = self.hud.opacity.clamp(20., 100.);
        self.render.fps = self.render.fps.clamp(1, 240);
        self.render.idle_fps = self.render.idle_fps.clamp(1, self.render.fps);
        self.render.max_scale = self.render.max_scale.clamp(1., 4.);
        self.lockscreen.minutes = self.lockscreen.minutes.clamp(1, 24 * 60);
        self.update.hours = self.update.hours.clamp(1, 24 * 7);
    }

    #[must_use]
    pub fn token(&self) -> &str {
        self.server.token.trim()
    }

    #[must_use]
    pub fn clock_corner(&self) -> Corner {
        let hud = self.hud.corner;
        let picked = match self.clock.corner {
            ClockCorner::Auto => hud.mirror(),
            ClockCorner::Tl => Corner::Tl,
            ClockCorner::Tr => Corner::Tr,
            ClockCorner::Bl => Corner::Bl,
            ClockCorner::Br => Corner::Br,
        };
        if self.hud.enabled && picked == hud {
            hud.mirror()
        } else {
            picked
        }
    }
}

#[must_use]
pub fn default_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join(APP_DIR).join(FILE_NAME))
}

#[must_use]
pub fn app_dir() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join(APP_DIR))
}

fn config_dir() -> Option<PathBuf> {
    let env = |key: &str| {
        std::env::var_os(key)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(target_os = "windows") {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|home| home.join("Library").join("Application Support"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|home| home.join(".config")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_wallpaper_properties() {
        let c = Config::parse("").unwrap();
        assert!(c.hud.enabled && c.clock.enabled && c.weather.enabled);
        assert_eq!(c.hud.corner, Corner::Tr);
        assert_eq!(c.clock_corner(), Corner::Tl);
        assert!((c.hud.scale - 100.).abs() < f32::EPSILON);
        assert!((c.hud.opacity - 85.).abs() < f32::EPSILON);
        assert_eq!(c.render.fps, 30);
        assert!(c.scene.reflections && !c.scene.black_background);
    }

    #[test]
    fn clock_never_shares_the_hud_corner() {
        let c = Config::parse("[hud]\ncorner = \"bl\"\n[clock]\ncorner = \"bl\"\n").unwrap();
        assert_eq!(c.clock_corner(), Corner::Br);
        let c =
            Config::parse("[hud]\nenabled = false\ncorner = \"bl\"\n[clock]\ncorner = \"bl\"\n")
                .unwrap();
        assert_eq!(c.clock_corner(), Corner::Bl);
    }

    #[test]
    fn clamps_ranges_and_rejects_unknown_keys() {
        let c =
            Config::parse("[hud]\nscale = 900\nopacity = 1\n[render]\nfps = 0\nidle_fps = 99\n")
                .unwrap();
        assert!((c.hud.scale - 200.).abs() < f32::EPSILON);
        assert!((c.hud.opacity - 20.).abs() < f32::EPSILON);
        assert_eq!((c.render.fps, c.render.idle_fps), (1, 1));
        assert!(Config::parse("[hud]\ncolour = 1\n").is_err());
    }

    #[test]
    fn audio_lockscreen_and_media_sections() {
        let c = Config::parse("").unwrap();
        assert_eq!(c.audio.source, SourceKind::Auto);
        assert!(c.lockscreen.enabled && c.media.enabled);
        assert_eq!(c.lockscreen.minutes, 5);
        let c = Config::parse(
            "[audio]\nsource = \"system\"\n[lockscreen]\nminutes = 0\npath = \"/tmp/l.png\"\n[media]\nenabled = false\n",
        )
        .unwrap();
        assert_eq!(c.audio.source, SourceKind::System);
        assert_eq!(c.lockscreen.minutes, 1);
        assert_eq!(c.lockscreen.path.unwrap(), PathBuf::from("/tmp/l.png"));
        assert!(!c.media.enabled);
        assert!(Config::parse("[audio]\nsource = \"mic\"\n").is_err());
    }

    #[test]
    fn wallpaper_section_picks_per_screen() {
        let c = Config::parse("").unwrap();
        assert_eq!(c.wallpaper.for_screen(Some("DELL U2720Q")), "bulb");
        let c = Config::parse(
            "[wallpaper]\nname = \"shader\"\n[wallpaper.screens]\n\"DELL U2720Q\" = \"bulb\"\n[shader]\nfile = \"/tmp/w.wgsl\"\n",
        )
        .unwrap();
        assert_eq!(c.wallpaper.for_screen(Some("DELL U2720Q")), "bulb");
        assert_eq!(c.wallpaper.for_screen(Some("Built-in")), "shader");
        assert_eq!(c.wallpaper.for_screen(None), "shader");
        assert_eq!(c.shader.file.unwrap(), PathBuf::from("/tmp/w.wgsl"));
        assert!(Config::parse("[wallpaper]\nname = \"aquarium\"\n").is_err());
        assert!(Config::parse("[wallpaper.screens]\nx = \"aquarium\"\n").is_err());
    }

    #[test]
    fn missing_file_gives_defaults() {
        let c = Config::load(Path::new("/nonexistent/bulb/engine.toml")).unwrap();
        assert!(c.server.url.is_empty());
    }
}
