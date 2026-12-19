use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const ROTATE_BYTES: u64 = 1 << 20;
pub const FILE_NAME: &str = "bulb-engine.log";

static SINK: Mutex<Option<PathBuf>> = Mutex::new(None);

#[must_use]
pub fn default_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Bulb").join(FILE_NAME))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Logs").join(FILE_NAME))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_has_level_pid_and_indented_continuation() {
        assert_eq!(
            format_line("2026-12-19 04:44:00+05:00", 7, "ERROR", "a\nb\n"),
            "2026-12-19 04:44:00+05:00 [7] ERROR a\n    b\n"
        );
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
