use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const ROTATE_BYTES: u64 = 1 << 20;
pub const FILE_NAME: &str = "bulb-engine.log";
pub const LOG_ENV: &str = "BULB_ENGINE_LOG";
pub const TEST_DIR_ENV: &str = "TEST_TMPDIR";

static SINK: Mutex<Option<PathBuf>> = Mutex::new(None);

#[must_use]
pub fn default_path() -> Option<PathBuf> {
    path_from(|name| std::env::var_os(name))
}

#[must_use]
pub fn dev_path() -> Option<PathBuf> {
    override_path(&|name| std::env::var_os(name))
}

fn override_path(env: &impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    if let Some(path) = env(LOG_ENV).filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    if let Some(dir) = env(TEST_DIR_ENV).filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(dir).join(FILE_NAME));
    }
    None
}

#[must_use]
pub fn path_from(env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    override_path(&env).or_else(|| user_path(env))
}

fn user_path(env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        env("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Bulb").join(FILE_NAME))
    }
    #[cfg(target_os = "macos")]
    {
        env("HOME").map(|h| PathBuf::from(h).join("Library/Logs").join(FILE_NAME))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = env;
        None
    }
}

#[must_use]
pub fn rotated(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".1");
    PathBuf::from(name)
}

pub fn rotate_if_needed(path: &Path, limit: u64) -> std::io::Result<bool> {
    let size = std::fs::metadata(path).map_or(0, |m| m.len());
    if size < limit {
        return Ok(false);
    }
    let old = rotated(path);
    std::fs::remove_file(&old).ok();
    std::fs::rename(path, old)?;
    Ok(true)
}

fn open(path: &Path) -> std::io::Result<File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}

#[must_use]
pub fn format_line(stamp: &str, pid: u32, level: &str, message: &str) -> String {
    let message = message.trim_end().replace('\n', "\n    ");
    format!("{stamp} [{pid}] {level} {message}\n")
}

pub fn append(path: &Path, limit: u64, line: &str) -> std::io::Result<()> {
    rotate_if_needed(path, limit)?;
    open(path)?.write_all(line.as_bytes())
}

pub fn init(path: Option<PathBuf>) {
    if let Ok(mut sink) = SINK.lock() {
        *sink = path;
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        write("PANIC", &info.to_string());
        previous(info);
    }));
}

fn stamp() -> String {
    let now = jiff::Timestamp::now();
    let local = now.to_zoned(crate::time::zone());
    local.strftime("%Y-%m-%d %H:%M:%S%:z").to_string()
}

fn write(level: &str, message: &str) {
    let Some(path) = SINK.lock().ok().and_then(|s| s.clone()) else {
        return;
    };
    let line = format_line(&stamp(), std::process::id(), level, message);
    append(&path, ROTATE_BYTES, &line).ok();
}

pub fn info(message: &str) {
    write("INFO", message);
}

pub fn error(message: &str) {
    eprintln!("bulb-engine: {message}");
    write("ERROR", message);
}

pub fn say(message: &str) {
    println!("{message}");
    write("INFO", message);
}

#[derive(Debug, Default)]
pub struct ChangeLog {
    last: Option<String>,
}

impl ChangeLog {
    pub fn fresh(&mut self, line: &str) -> bool {
        if self.last.as_deref() == Some(line) {
            return false;
        }
        self.last = Some(line.to_owned());
        true
    }

    pub fn turn(&mut self, failure: Option<String>, recovered: &str) -> Option<String> {
        let Some(line) = failure else {
            return self.last.take().map(|_| recovered.to_owned());
        };
        self.fresh(&line).then_some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_line_is_logged_once() {
        let mut log = ChangeLog::default();
        assert!(log.fresh("wallpaper on 1 screen(s)"));
        assert!(!log.fresh("wallpaper on 1 screen(s)"));
        assert!(log.fresh("wallpaper on 2 screen(s)"));
        assert!(log.fresh("wallpaper on 1 screen(s)"));
    }

    #[test]
    fn line_has_level_pid_and_indented_continuation() {
        assert_eq!(
            format_line("2026-12-19 04:44:00+05:00", 7, "ERROR", "a\nb\n"),
            "2026-12-19 04:44:00+05:00 [7] ERROR a\n    b\n"
        );
    }

    #[test]
    fn explicit_and_test_paths_beat_the_user_log() {
        const ALL: [(&str, &str); 4] = [
            (LOG_ENV, "/tmp/x.log"),
            (TEST_DIR_ENV, "/tmp/t"),
            ("HOME", "/Users/u"),
            ("LOCALAPPDATA", "C:/u"),
        ];
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| std::ffi::OsString::from(v))
            }
        };
        assert_eq!(path_from(env(&ALL[..])), Some(PathBuf::from("/tmp/x.log")));
        assert_eq!(
            path_from(env(&ALL[1..])),
            Some(PathBuf::from("/tmp/t").join(FILE_NAME))
        );
        assert!(path_from(env(&[(LOG_ENV, ""), (TEST_DIR_ENV, "")])).is_none());
    }

    #[test]
    fn rotates_once_over_the_limit() {
        let dir = std::env::temp_dir().join(format!("bulb-log-test-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let path = dir.join(FILE_NAME);
        append(&path, 16, "0123456789\n").unwrap();
        assert!(!rotated(&path).exists());
        append(&path, 16, "0123456789\n").unwrap();
        append(&path, 16, "x\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "x\n");
        assert_eq!(std::fs::read_to_string(rotated(&path)).unwrap().len(), 22);
        std::fs::remove_dir_all(&dir).ok();
    }
}
