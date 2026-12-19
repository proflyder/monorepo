use super::{NowPlaying, Playback, Shared, TimelineSample};
use serde::Deserialize;
use std::time::Duration;

pub const PATH: &str = "/v1/player";
const POLL: Duration = Duration::from_secs(2);
const BACKOFF: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct PlayerView {
    pub available: bool,
    pub state: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: i64,
    pub position_ms: i64,
    pub position_at: i64,
    pub server_time: i64,
}

#[must_use]
pub fn playback(state: &str, has_title: bool) -> Playback {
    match state {
        "playing" | "buffering" => Playback::Playing,
        "paused" => Playback::Paused,
        "idle" | "on" if has_title => Playback::Paused,
        "idle" | "on" | "off" | "standby" => Playback::Stopped,
        _ => Playback::Unknown,
    }
}

#[must_use]
pub fn now_playing(view: &PlayerView) -> Option<NowPlaying> {
    if !view.available {
        return None;
    }
    let state = playback(&view.state, !view.title.trim().is_empty());
    let mut n = NowPlaying::new(&view.title, &view.artist, &view.album, state);
    n.timeline = sample(view, state);
    n.has_media().then_some(n)
}

#[must_use]
pub fn sample(view: &PlayerView, state: Playback) -> Option<TimelineSample> {
    if view.duration_ms <= 0 {
        return None;
    }
    let drift = if state == Playback::Playing && view.position_at > 0 {
        (view.server_time - view.position_at).max(0)
    } else {
        0
    };
    let duration = view.duration_ms as f64 / 1000.;
    let position = (view.position_ms + drift) as f64 / 1000.;
    Some(TimelineSample {
        position: position.clamp(0., duration),
        duration,
    })
}

#[must_use]
pub fn url(server: &str) -> Option<String> {
    let base = server.trim().trim_end_matches('/');
    (base.starts_with("https://") || base.starts_with("http://")).then(|| format!("{base}{PATH}"))
}

fn fetch(agent: &ureq::Agent, url: &str, token: Option<&str>) -> Result<PlayerView, String> {
    let mut request = agent.get(url).header("accept", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let body = request
        .call()
        .map_err(|e| e.to_string())?
        .into_body()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&body).map_err(|e| e.to_string())
}

pub fn spawn(server: &str, token: &str, shared: Shared) {
    let Some(url) = url(server) else {
        return;
    };
    let token = (!token.trim().is_empty()).then(|| token.trim().to_owned());
    std::thread::Builder::new()
        .name("bulb-station-media".into())
        .spawn(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(5)))
                .http_status_as_error(true)
                .build()
                .into();
            let mut failing = false;
            loop {
                match fetch(&agent, &url, token.as_deref()) {
                    Ok(view) => {
                        failing = false;
                        shared.set(now_playing(&view));
                        std::thread::sleep(POLL);
                    }
                    Err(e) => {
                        if !failing {
                            crate::logfile::info(&format!("station media {url}: {e}"));
                        }
                        failing = true;
                        shared.set(None);
                        std::thread::sleep(BACKOFF);
                    }
                }
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(state: &str, title: &str) -> PlayerView {
        PlayerView {
            available: true,
            state: state.into(),
            title: title.into(),
            artist: "Band".into(),
            album: "LP".into(),
            duration_ms: 200_000,
            position_ms: 30_000,
            position_at: 1_000_000,
            server_time: 1_004_000,
        }
    }

    #[test]
    fn parses_the_player_json() {
        let v: PlayerView = serde_json::from_str(
            r#"{"configured":true,"available":true,"state":"playing","title":"Song","artist":"Band","durationMs":200000,"positionMs":30000,"positionAt":1000000,"serverTime":1004000,"volume":30,"muted":false,"actions":["seek"]}"#,
        )
        .unwrap();
        assert_eq!(v.title, "Song");
        assert_eq!(v.album, "");
        assert_eq!(v.server_time, 1_004_000);
    }

    #[test]
    fn maps_states_like_the_android_player() {
        assert_eq!(playback("playing", true), Playback::Playing);
        assert_eq!(playback("buffering", false), Playback::Playing);
        assert_eq!(playback("paused", true), Playback::Paused);
        assert_eq!(playback("idle", true), Playback::Paused);
        assert_eq!(playback("idle", false), Playback::Stopped);
        assert_eq!(playback("off", true), Playback::Stopped);
        assert_eq!(playback("weird", true), Playback::Unknown);
    }

    #[test]
    fn projects_position_to_server_time_only_while_playing() {
        let n = now_playing(&view("playing", "Song")).unwrap();
        assert_eq!(n.playback, Playback::Playing);
        assert_eq!(
            n.timeline,
            Some(TimelineSample {
                position: 34.,
                duration: 200.
            })
        );
        let paused = now_playing(&view("paused", "Song")).unwrap();
        assert!((paused.timeline.unwrap().position - 30.).abs() < 1e-9);
        let mut long = view("playing", "Song");
        long.server_time = 9_000_000;
        assert!((now_playing(&long).unwrap().timeline.unwrap().position - 200.).abs() < 1e-9);
        let mut live = view("playing", "Song");
        live.duration_ms = 0;
        assert_eq!(now_playing(&live).unwrap().timeline, None);
    }

    #[test]
    fn idle_with_saved_track_is_paused_and_unavailable_is_nothing() {
        let saved = now_playing(&view("idle", "Song")).unwrap();
        assert_eq!(saved.playback, Playback::Paused);
        assert!(saved.line().is_some());
        let mut gone = view("playing", "Song");
        gone.available = false;
        assert_eq!(now_playing(&gone), None);
        let mut empty = view("idle", "");
        empty.artist.clear();
        assert_eq!(now_playing(&empty), None);
    }

    #[test]
    fn url_uses_the_server_base() {
        assert_eq!(
            url("https://home.example/ ").as_deref(),
            Some("https://home.example/v1/player")
        );
        assert_eq!(
            url("http://192.0.2.1:8080").as_deref(),
            Some("http://192.0.2.1:8080/v1/player")
        );
        assert_eq!(url(""), None);
        assert_eq!(url("ftp://x"), None);
    }
}
