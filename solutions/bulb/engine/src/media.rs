use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Playback {
    #[default]
    Unknown,
    Playing,
    Paused,
    Stopped,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playback: Playback,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TrackLine {
    pub song: String,
    pub artist: Option<String>,
}

#[must_use]
pub fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl NowPlaying {
    #[must_use]
    pub fn new(title: &str, artist: &str, album: &str, playback: Playback) -> Self {
        Self {
            title: clean(title),
            artist: clean(artist),
            album: clean(album),
            playback,
        }
    }

    #[must_use]
    pub fn key(&self) -> String {
        format!("{}|{}|{}", self.title, self.artist, self.album)
    }

    #[must_use]
    pub fn has_media(&self) -> bool {
        !self.title.is_empty() || !self.artist.is_empty()
    }

    #[must_use]
    pub fn energetic(&self) -> bool {
        matches!(self.playback, Playback::Playing | Playback::Unknown)
    }

    #[must_use]
    pub fn line(&self) -> Option<TrackLine> {
        if !self.has_media() || self.playback == Playback::Stopped {
            return None;
        }
        let song = if self.title.is_empty() {
            self.artist.clone()
        } else {
            self.title.clone()
        };
        let artist =
            (!self.title.is_empty() && !self.artist.is_empty()).then(|| self.artist.clone());
        Some(TrackLine { song, artist })
    }
}

#[derive(Clone, Default)]
pub struct Shared(Arc<Mutex<Option<NowPlaying>>>);

impl Shared {
    pub fn set(&self, value: Option<NowPlaying>) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = value.filter(NowPlaying::has_media);
        }
    }

    #[must_use]
    pub fn get(&self) -> Option<NowPlaying> {
        self.0.lock().ok().and_then(|s| s.clone())
    }
}

#[cfg(windows)]
pub mod gsmtc {
    use super::{NowPlaying, Playback, Shared};
    use std::time::Duration;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };

    const POLL: Duration = Duration::from_secs(1);

    fn read(manager: &Manager) -> windows::core::Result<Option<NowPlaying>> {
        let Ok(session) = manager.GetCurrentSession() else {
            return Ok(None);
        };
        let props = session.TryGetMediaPropertiesAsync()?.join()?;
        let playback = match session.GetPlaybackInfo()?.PlaybackStatus()? {
            Status::Playing => Playback::Playing,
            Status::Paused => Playback::Paused,
            Status::Stopped | Status::Closed => Playback::Stopped,
            _ => Playback::Unknown,
        };
        Ok(Some(NowPlaying::new(
            &props.Title()?.to_string_lossy(),
            &props.Artist()?.to_string_lossy(),
            &props.AlbumTitle()?.to_string_lossy(),
            playback,
        )))
    }

    pub fn spawn(shared: Shared) {
        std::thread::Builder::new()
            .name("bulb-gsmtc".into())
            .spawn(move || {
                let mut manager = None;
                loop {
                    if manager.is_none() {
                        manager = Manager::RequestAsync().and_then(|op| op.join()).ok();
                    }
                    match manager.as_ref().map(read) {
                        Some(Ok(value)) => shared.set(value),
                        Some(Err(_)) => {
                            shared.set(None);
                            manager = None;
                        }
                        None => shared.set(None),
                    }
                    std::thread::sleep(POLL);
                }
            })
            .ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_collapses_whitespace() {
        assert_eq!(clean("  a \n\t b  "), "a b");
        assert_eq!(clean(""), "");
    }

    #[test]
    fn line_follows_the_web_rules() {
        let both = NowPlaying::new("Song", "Band", "LP", Playback::Playing);
        assert_eq!(
            both.line(),
            Some(TrackLine {
                song: "Song".into(),
                artist: Some("Band".into())
            })
        );
        let artist_only = NowPlaying::new("", "Band", "", Playback::Paused);
        assert_eq!(
            artist_only.line(),
            Some(TrackLine {
                song: "Band".into(),
                artist: None
            })
        );
        let title_only = NowPlaying::new("Song", " ", "", Playback::Unknown);
        assert_eq!(title_only.line().unwrap().artist, None);
        assert_eq!(
            NowPlaying::new("Song", "Band", "", Playback::Stopped).line(),
            None
        );
        assert_eq!(
            NowPlaying::new(" ", "", "LP", Playback::Playing).line(),
            None
        );
    }

    #[test]
    fn key_and_energy() {
        let n = NowPlaying::new("a", "b", "c", Playback::Paused);
        assert_eq!(n.key(), "a|b|c");
        assert!(!n.energetic());
        assert!(NowPlaying::new("a", "", "", Playback::Unknown).energetic());
    }

    #[test]
    fn shared_drops_empty_media() {
        let s = Shared::default();
        s.set(Some(NowPlaying::new("", "", "x", Playback::Playing)));
        assert_eq!(s.get(), None);
        s.set(Some(NowPlaying::new("t", "", "", Playback::Playing)));
        assert_eq!(s.get().unwrap().title, "t");
    }
}
