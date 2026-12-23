use super::{NowPlaying, Playback, TimelineSample};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Player {
    pub name: &'static str,
    pub bundle: &'static str,
    pub duration_unit: u32,
}

pub const PLAYERS: [Player; 2] = [
    Player {
        name: "Spotify",
        bundle: "com.spotify.client",
        duration_unit: 1000,
    },
    Player {
        name: "Music",
        bundle: "com.apple.Music",
        duration_unit: 1,
    },
];

pub const NOT_AUTHORIZED: &str = "-1743";

#[must_use]
pub fn script(player: &Player) -> String {
    format!(
        "tell application id \"{bundle}\"\n\
         set s to (player state as text)\n\
         if s is \"stopped\" then return s\n\
         try\n\
         set t to current track\n\
         on error\n\
         return \"stopped\"\n\
         end try\n\
         set p to \"\"\n\
         try\n\
         set p to (player position as text)\n\
         end try\n\
         set d to \"\"\n\
         try\n\
         set d to ((duration of t) / {unit} as text)\n\
         end try\n\
         return s & linefeed & (name of t as text) & linefeed & (artist of t as text) & linefeed & (album of t as text) & linefeed & p & linefeed & d\n\
         end tell",
        bundle = player.bundle,
        unit = player.duration_unit,
    )
}

#[must_use]
pub fn playback(state: &str) -> Playback {
    match state.trim() {
        "playing" | "fast forwarding" | "rewinding" => Playback::Playing,
        "paused" => Playback::Paused,
        "stopped" => Playback::Stopped,
        _ => Playback::Unknown,
    }
}

#[must_use]
pub fn number(text: &str) -> Option<f64> {
    text.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

#[must_use]
pub fn parse(output: &str) -> Option<NowPlaying> {
    let mut lines = output.trim_end_matches(['\r', '\n']).split('\n');
    let state = playback(lines.next()?);
    if state == Playback::Stopped {
        return None;
    }
    let title = lines.next().unwrap_or("");
    let artist = lines.next().unwrap_or("");
    let album = lines.next().unwrap_or("");
    let position = lines.next().and_then(number);
    let duration = lines.next().and_then(number);
    let mut n = NowPlaying::new(title, artist, album, state);
    n.timeline = match (position, duration) {
        (Some(position), Some(duration)) if duration > 0. => Some(TimelineSample {
            position: position.clamp(0., duration),
            duration,
        }),
        _ => None,
    };
    n.has_media().then_some(n)
}

#[cfg(target_os = "macos")]
mod poll {
    use super::{NOT_AUTHORIZED, PLAYERS, Player, parse, script};
    use crate::media::{Shared, pick};
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::{class, msg_send};
    use objc2_foundation::{NSArray, NSString};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const POLL: Duration = Duration::from_secs(2);
    const DENIED_RETRY: Duration = Duration::from_secs(600);

    fn running(player: &Player) -> bool {
        autoreleasepool(|_| {
            let bundle = NSString::from_str(player.bundle);
            let apps: Retained<NSArray> = unsafe {
                msg_send![class!(NSRunningApplication), runningApplicationsWithBundleIdentifier: &*bundle]
            };
            apps.count() > 0
        })
    }

    enum Read {
        Value(Option<crate::media::NowPlaying>),
        Denied,
    }

    fn read(player: &Player) -> Read {
        let Ok(out) = Command::new("/usr/bin/osascript")
            .args(["-e", &script(player)])
            .stdin(Stdio::null())
            .output()
        else {
            return Read::Value(None);
        };
        if out.status.success() {
            return Read::Value(parse(&String::from_utf8_lossy(&out.stdout)));
        }
        if String::from_utf8_lossy(&out.stderr).contains(NOT_AUTHORIZED) {
            Read::Denied
        } else {
            Read::Value(None)
        }
    }

    pub fn spawn(shared: Shared) {
        std::thread::Builder::new()
            .name("bulb-apple-media".into())
            .spawn(move || {
                let mut denied: [Option<Instant>; PLAYERS.len()] = [None; PLAYERS.len()];
                loop {
                    let mut found = Vec::with_capacity(PLAYERS.len());
                    for (player, denied) in PLAYERS.iter().zip(denied.iter_mut()) {
                        if denied.is_some_and(|at| at.elapsed() < DENIED_RETRY) || !running(player)
                        {
                            found.push(None);
                            continue;
                        }
                        match read(player) {
                            Read::Value(value) => {
                                *denied = None;
                                found.push(value);
                            }
                            Read::Denied => {
                                if denied.is_none() {
                                    crate::logfile::info(&format!(
                                        "automation access to {} denied; enable it in System Settings > Privacy & Security > Automation",
                                        player.name
                                    ));
                                }
                                *denied = Some(Instant::now());
                                found.push(None);
                            }
                        }
                    }
                    shared.set(pick(found));
                    shared.rest(POLL);
                }
            })
            .ok();
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn an_app_that_is_not_installed_is_not_running() {
            assert!(!running(&Player {
                bundle: "home.bulb.no-such-player",
                ..PLAYERS[0]
            }));
        }

        #[test]
        #[ignore = "needs a desktop session"]
        fn the_finder_is_running() {
            assert!(running(&Player {
                bundle: "com.apple.finder",
                ..PLAYERS[0]
            }));
        }
    }
}

#[cfg(target_os = "macos")]
pub use poll::spawn;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_playing_track() {
        let n = parse("playing\nSong\nBand\nLP\n12,5\n200.25\n").unwrap();
        assert_eq!(n.title, "Song");
        assert_eq!(n.artist, "Band");
        assert_eq!(n.playback, Playback::Playing);
        assert_eq!(
            n.timeline,
            Some(TimelineSample {
                position: 12.5,
                duration: 200.25
            })
        );
    }

    #[test]
    fn stopped_empty_and_missing_timeline() {
        assert_eq!(parse("stopped"), None);
        assert_eq!(parse("stopped\nSong\nBand\nLP\n1\n2"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("playing\n\n\n\n\n"), None);
        let paused = parse("paused\nSong\n\n\n\n").unwrap();
        assert_eq!(paused.playback, Playback::Paused);
        assert_eq!(paused.timeline, None);
        let live = parse("playing\nSong\nBand\n\n10\n0").unwrap();
        assert_eq!(live.timeline, None);
        let over = parse("playing\nSong\nBand\n\n300\n200").unwrap();
        assert!((over.timeline.unwrap().position - 200.).abs() < 1e-9);
    }

    #[test]
    fn maps_player_states_and_numbers() {
        assert_eq!(playback("fast forwarding"), Playback::Playing);
        assert_eq!(playback("paused\r"), Playback::Paused);
        assert_eq!(playback("?"), Playback::Unknown);
        assert_eq!(number(" 3,25 "), Some(3.25));
        assert_eq!(number("NaN"), None);
        assert_eq!(number("x"), None);
    }

    #[test]
    fn script_targets_the_bundle_and_scales_duration() {
        let spotify = script(&PLAYERS[0]);
        assert!(spotify.contains("application id \"com.spotify.client\""));
        assert!(spotify.contains("/ 1000 as text"));
        assert!(script(&PLAYERS[1]).contains("/ 1 as text"));
    }
}
