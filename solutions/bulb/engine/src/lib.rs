pub use wallpaper_engine::*;

use wallpaper_engine::wallpaper::Registry;

#[must_use]
pub fn registry() -> Registry {
    Registry::core()
        .register(bulb_wallpaper::entry())
        .with_default(bulb_wallpaper::NAME)
}
