use crate::lockscreen::atomic_write;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const DIR_NAME: &str = "lockscreen";
pub const ORIGINALS_FILE: &str = "originals.json";
pub const KEEP_PER_SCREEN: usize = 2;
pub const MIN_GAP_SECS: u64 = 3 * 60 * 60;
pub const MIN_FREE_BYTES: u64 = 20_000_000_000;
const PREFIX: &str = "screen-";
const SUFFIX: &str = ".png";

#[must_use]
pub fn picture_name(screen: u32, unix: u64) -> String {
    format!("{PREFIX}{screen}-{unix}{SUFFIX}")
}

#[must_use]
pub fn parse_name(name: &str) -> Option<(u32, u64)> {
    let rest = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let (screen, stamp) = rest.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(screen) || !digits(stamp) {
        return None;
    }
    Some((screen.parse().ok()?, stamp.parse().ok()?))
}

pub fn write_picture(dir: &Path, screen: u32, unix: u64, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let mut stamp = unix;
    let mut target = dir.join(picture_name(screen, stamp));
    while target.exists() {
        stamp += 1;
        target = dir.join(picture_name(screen, stamp));
    }
    atomic_write(&target, bytes)?;
    Ok(target)
}

pub fn prune(
    dir: &Path,
    screen: u32,
    current: &Path,
    keep: usize,
) -> std::io::Result<Vec<PathBuf>> {
    let mut mine: Vec<(u64, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let parsed = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(parse_name);
        if let Some((s, stamp)) = parsed
            && s == screen
        {
            mine.push((stamp, path));
        }
    }
    mine.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut removed = Vec::new();
    for (_, path) in mine.into_iter().skip(keep.max(1)) {
        if path != current && std::fs::remove_file(&path).is_ok() {
            removed.push(path);
        }
    }
    Ok(removed)
}

#[must_use]
pub fn last_written(dir: &Path) -> Option<u64> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| parse_name(entry.ok()?.file_name().to_str()?))
        .map(|(_, stamp)| stamp)
        .max()
}

#[must_use]
pub fn refresh_due(last: Option<u64>, now: u64) -> bool {
    last.is_none_or(|last| last > now || now - last >= MIN_GAP_SECS)
}

#[must_use]
pub fn enough_space(free: Option<u64>) -> bool {
    free.is_some_and(|free| free >= MIN_FREE_BYTES)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Originals {
    #[serde(default)]
    pub screens: BTreeMap<u32, String>,
    #[serde(default)]
    pub first: Option<String>,
}

fn is_ours(path: &str, ours: &Path) -> bool {
    Path::new(path).starts_with(ours)
}

impl Originals {
    #[must_use]
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        atomic_write(path, &serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    pub fn remember(&mut self, screen: u32, current: Option<&str>, ours: &Path) -> bool {
        if self.screens.contains_key(&screen) {
            return false;
        }
        let Some(current) = current.filter(|c| !c.is_empty() && !is_ours(c, ours)) else {
            return false;
        };
        self.screens.insert(screen, current.to_owned());
        if self.first.is_none() {
            self.first = Some(current.to_owned());
        }
        true
    }

    #[must_use]
    pub fn restore_plan(
        &self,
        screens: &[(u32, Option<String>)],
        ours: &Path,
    ) -> Vec<(u32, String)> {
        screens
            .iter()
            .filter(|(_, current)| current.as_deref().is_none_or(|c| is_ours(c, ours)))
            .filter_map(|(id, _)| {
                self.screens
                    .get(id)
                    .or(self.first.as_ref())
                    .map(|p| (*id, p.clone()))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bulb-pictures-{tag}-{}-{}",
            std::process::id(),
            crate::fetch::unix_now()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn names_round_trip_and_reject_strangers() {
        assert_eq!(picture_name(7, 100), "screen-7-100.png");
        assert_eq!(parse_name("screen-7-100.png"), Some((7, 100)));
        assert_eq!(parse_name("screen--100.png"), None);
        assert_eq!(parse_name("screen-7-.png"), None);
        assert_eq!(parse_name("screen-7-1x.png"), None);
        assert_eq!(parse_name("lockscreen-100.png"), None);
        assert_eq!(parse_name("originals.json"), None);
    }

    #[test]
    fn new_file_every_time_and_two_kept_per_screen() {
        let dir = scratch("rotate");
        let a = write_picture(&dir, 1, 100, b"a").unwrap();
        let b = write_picture(&dir, 1, 100, b"b").unwrap();
        assert_ne!(a, b);
        let c = write_picture(&dir, 1, 400, b"c").unwrap();
        let other = write_picture(&dir, 2, 50, b"o").unwrap();
        std::fs::write(dir.join(ORIGINALS_FILE), b"{}").unwrap();
        let removed = prune(&dir, 1, &c, KEEP_PER_SCREEN).unwrap();
        assert_eq!(removed, vec![a.clone()]);
        assert!(!a.exists() && b.exists() && c.exists() && other.exists());
        assert!(dir.join(ORIGINALS_FILE).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn prune_never_removes_the_current_picture() {
        let dir = scratch("current");
        let old = write_picture(&dir, 3, 10, b"o").unwrap();
        write_picture(&dir, 3, 20, b"n").unwrap();
        write_picture(&dir, 3, 30, b"n").unwrap();
        assert!(prune(&dir, 3, &old, 1).unwrap().len() == 1);
        assert!(old.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refresh_keeps_the_gap_and_survives_clock_jumps() {
        assert!(refresh_due(None, 1000));
        assert!(!refresh_due(Some(1000), 1000));
        assert!(!refresh_due(Some(1000), 1000 + MIN_GAP_SECS - 1));
        assert!(refresh_due(Some(1000), 1000 + MIN_GAP_SECS));
        assert!(refresh_due(Some(1000), 900));
    }

    #[test]
    fn last_written_is_the_newest_picture_of_any_screen() {
        let dir = scratch("last");
        assert_eq!(last_written(&dir.join("missing")), None);
        std::fs::write(dir.join(ORIGINALS_FILE), b"{}").unwrap();
        assert_eq!(last_written(&dir), None);
        write_picture(&dir, 1, 300, b"a").unwrap();
        write_picture(&dir, 2, 200, b"b").unwrap();
        assert_eq!(last_written(&dir), Some(300));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_full_or_unknown_disk_blocks_the_refresh() {
        assert!(!enough_space(None));
        assert!(!enough_space(Some(MIN_FREE_BYTES - 1)));
        assert!(enough_space(Some(MIN_FREE_BYTES)));
    }

    #[test]
    fn remember_keeps_the_first_foreign_picture_only() {
        let ours = Path::new("/home/u/bulb/lockscreen");
        let mut o = Originals::default();
        assert!(!o.remember(1, Some("/home/u/bulb/lockscreen/screen-1-1.png"), ours));
        assert!(!o.remember(1, None, ours));
        assert!(o.remember(1, Some("/System/Library/Desktop Pictures/Sky.heic"), ours));
        assert!(!o.remember(1, Some("/Users/u/Other.jpg"), ours));
        assert!(o.remember(2, Some("/Users/u/Other.jpg"), ours));
        assert_eq!(
            o.first.as_deref(),
            Some("/System/Library/Desktop Pictures/Sky.heic")
        );
        assert_eq!(o.screens.len(), 2);
    }

    #[test]
    fn restore_skips_screens_the_user_changed_and_falls_back_to_first() {
        let ours = Path::new("/b/lockscreen");
        let mut o = Originals::default();
        o.remember(1, Some("/p/one.heic"), ours);
        o.remember(2, Some("/p/two.heic"), ours);
        let plan = o.restore_plan(
            &[
                (1, Some("/b/lockscreen/screen-1-5.png".into())),
                (2, Some("/p/user-picked.jpg".into())),
                (9, Some("/b/lockscreen/screen-9-5.png".into())),
                (4, None),
            ],
            ours,
        );
        assert_eq!(
            plan,
            vec![
                (1, "/p/one.heic".to_owned()),
                (9, "/p/one.heic".to_owned()),
                (4, "/p/one.heic".to_owned()),
            ]
        );
        assert!(
            Originals::default()
                .restore_plan(&[(1, None)], ours)
                .is_empty()
        );
    }

    #[test]
    fn originals_survive_save_and_load() {
        let dir = scratch("originals");
        let path = dir.join(ORIGINALS_FILE);
        assert_eq!(Originals::load(&path), Originals::default());
        let mut o = Originals::default();
        o.remember(5, Some("/p/a.heic"), &dir);
        o.save(&path).unwrap();
        assert_eq!(Originals::load(&path), o);
        std::fs::write(&path, b"not json").unwrap();
        assert_eq!(Originals::load(&path), Originals::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
