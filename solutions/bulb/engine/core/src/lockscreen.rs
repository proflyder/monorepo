use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_MINUTES: u32 = 5;
pub const FILE_NAME: &str = "lockscreen.png";
pub const KEEP_SNAPSHOTS: usize = 2;
pub const SKIPPED_LOCKED: &str = "lock screen refresh skipped: session locked";
const WTS_SESSIONSTATE_LOCK: i32 = 0;
const SNAPSHOT_PREFIX: &str = "lockscreen-";
const SNAPSHOT_SUFFIX: &str = ".png";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule {
    every: Duration,
    next: Option<u64>,
}

impl Schedule {
    #[must_use]
    pub fn new(minutes: u32) -> Self {
        Self {
            every: Duration::from_secs(u64::from(minutes.clamp(1, 24 * 60)) * 60),
            next: None,
        }
    }

    #[must_use]
    pub const fn every(&self) -> Duration {
        self.every
    }

    #[must_use]
    pub fn due(&self, now: u64) -> bool {
        self.next
            .is_none_or(|next| now >= next || next > now + self.every.as_secs())
    }

    pub fn done(&mut self, now: u64) {
        let step = self.every.as_secs();
        self.next = Some((now / step + 1) * step);
    }

    #[must_use]
    pub fn wait(&self, now: u64) -> Duration {
        match self.next {
            Some(next) if next > now && next <= now + self.every.as_secs() => {
                Duration::from_secs(next - now)
            }
            _ => Duration::ZERO,
        }
    }
}

#[must_use]
pub fn session_locked_from(session_flags: Option<i32>, input_desktop_open: bool) -> bool {
    session_flags == Some(WTS_SESSIONSTATE_LOCK) || !input_desktop_open
}

#[must_use]
pub const fn skip_refresh(touches_lock_screen: bool, session_locked: bool) -> bool {
    touches_lock_screen && session_locked
}

fn temp_name(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map_or_else(|| "image".into(), |n| n.to_string_lossy().into_owned());
    target.with_file_name(format!(".{name}.{}.tmp", std::process::id()))
}

pub fn atomic_write(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temp = temp_name(target);
    let result = (|| {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, target)
    })();
    if result.is_err() {
        std::fs::remove_file(&temp).ok();
    }
    result
}

#[must_use]
pub fn snapshot_name(unix: u64) -> String {
    format!("{SNAPSHOT_PREFIX}{unix}{SNAPSHOT_SUFFIX}")
}

#[must_use]
pub fn snapshot_stamp(name: &str) -> Option<u64> {
    let digits = name
        .strip_prefix(SNAPSHOT_PREFIX)?
        .strip_suffix(SNAPSHOT_SUFFIX)?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

pub fn write_snapshot(dir: &Path, unix: u64, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let mut stamp = unix;
    let mut target = dir.join(snapshot_name(stamp));
    while target.exists() {
        stamp += 1;
        target = dir.join(snapshot_name(stamp));
    }
    atomic_write(&target, bytes)?;
    Ok(target)
}

pub fn prune_snapshots(dir: &Path, current: &Path, keep: usize) -> std::io::Result<Vec<PathBuf>> {
    let mut stamped: Vec<(u64, PathBuf)> = Vec::new();
    let mut legacy = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some(stamp) = snapshot_stamp(name) {
            stamped.push((stamp, path));
        } else if name == FILE_NAME {
            legacy.push(path);
        }
    }
    stamped.sort_by_key(|a| std::cmp::Reverse(a.0));
    let stale = stamped
        .into_iter()
        .skip(keep.max(1))
        .map(|(_, p)| p)
        .chain(legacy)
        .filter(|p| p != current);
    let mut removed = Vec::new();
    for path in stale {
        if std::fs::remove_file(&path).is_ok() {
            removed.push(path);
        }
    }
    Ok(removed)
}

pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header()?;
        w.write_image_data(rgba)?;
    }
    Ok(out)
}

#[cfg(windows)]
pub mod windows_lock {
    use std::path::{Path, PathBuf};
    use windows::Storage::StorageFile;
    use windows::System::UserProfile::LockScreen;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE,
        REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegGetValueW,
        RegOpenKeyExW, RegSetValueExW,
    };
    use windows::Win32::System::RemoteDesktop::{
        WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOEXW,
        WTSQuerySessionInformationW, WTSSessionInfoEx,
    };
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, OpenInputDesktop,
    };
    use windows::core::{HSTRING, PCWSTR, w};

    pub const CSP_KEY: PCWSTR =
        w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\PersonalizationCSP");

    #[must_use]
    pub fn shared_path() -> PathBuf {
        let base = std::env::var_os("ProgramData")
            .map_or_else(|| PathBuf::from("C:\\ProgramData"), PathBuf::from);
        base.join("Bulb").join(super::FILE_NAME)
    }

    #[must_use]
    pub fn csp_path() -> Option<PathBuf> {
        let mut buf = vec![0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                CSP_KEY,
                w!("LockScreenImagePath"),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if status.is_err() {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn set_sz(key: HKEY, name: PCWSTR, value: &str) -> windows::core::Result<()> {
        let data = wide(value);
        let bytes =
            unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 2) };
        unsafe { RegSetValueExW(key, name, None, REG_SZ, Some(bytes)) }.ok()
    }

    fn write_csp(key: HKEY, path: &Path) -> windows::core::Result<()> {
        let text = path.to_string_lossy();
        set_sz(key, w!("LockScreenImagePath"), &text)?;
        set_sz(key, w!("LockScreenImageUrl"), &text)?;
        let one = 1u32.to_le_bytes();
        unsafe {
            RegSetValueExW(
                key,
                w!("LockScreenImageStatus"),
                None,
                REG_DWORD,
                Some(&one),
            )
        }
        .ok()
    }

    pub fn install_csp(path: &Path) -> windows::core::Result<()> {
        let mut key = HKEY::default();
        unsafe {
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                CSP_KEY,
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE | KEY_READ,
                None,
                &mut key,
                None,
            )
        }
        .ok()?;
        let result = write_csp(key, path);
        unsafe { RegCloseKey(key) }.ok().ok();
        result
    }

    pub fn point_csp(path: &Path) -> windows::core::Result<()> {
        let mut key = HKEY::default();
        unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, CSP_KEY, None, KEY_SET_VALUE, &mut key) }
            .ok()?;
        let result = write_csp(key, path);
        unsafe { RegCloseKey(key) }.ok().ok();
        result
    }

    pub const CSP_SUBKEY: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\PersonalizationCSP";

    #[must_use]
    pub fn csp_object_name() -> String {
        crate::acl::hklm_object_name(CSP_SUBKEY)
    }

    pub fn remove_csp() -> windows::core::Result<()> {
        let status = unsafe { RegDeleteKeyW(HKEY_LOCAL_MACHINE, CSP_KEY) };
        if status == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        status.ok()
    }

    const DESKTOP_SWITCHDESKTOP: u32 = 0x0100;

    fn session_flags() -> Option<i32> {
        let mut buffer = windows::core::PWSTR::null();
        let mut size = 0u32;
        unsafe {
            WTSQuerySessionInformationW(
                Some(WTS_CURRENT_SERVER_HANDLE),
                WTS_CURRENT_SESSION,
                WTSSessionInfoEx,
                &raw mut buffer,
                &raw mut size,
            )
        }
        .ok()?;
        if buffer.is_null() {
            return None;
        }
        let flags = (size as usize >= size_of::<WTSINFOEXW>()).then(|| {
            let info = unsafe { &*buffer.0.cast::<WTSINFOEXW>() };
            (info.Level == 1).then_some(unsafe { info.Data.WTSInfoExLevel1.SessionFlags })
        });
        unsafe { WTSFreeMemory(buffer.0.cast()) };
        flags.flatten()
    }

    fn input_desktop_open() -> bool {
        let desk = unsafe {
            OpenInputDesktop(
                DESKTOP_CONTROL_FLAGS(0),
                false,
                DESKTOP_ACCESS_FLAGS(DESKTOP_SWITCHDESKTOP),
            )
        };
        desk.is_ok_and(|d| {
            unsafe { CloseDesktop(d).ok() };
            true
        })
    }

    #[must_use]
    pub fn session_locked() -> bool {
        super::session_locked_from(session_flags(), input_desktop_open())
    }

    pub fn set_user_image(path: &Path) -> windows::core::Result<()> {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
        LockScreen::SetImageFileAsync(&file)?.join()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_aligns_to_the_interval() {
        let mut s = Schedule::new(5);
        assert!(s.due(1_000));
        s.done(1_000);
        assert_eq!(s.wait(1_000), Duration::from_secs(200));
        assert!(!s.due(1_199));
        assert!(s.due(1_200));
        s.done(1_200);
        assert_eq!(s.wait(1_200), Duration::from_secs(300));
    }

    #[test]
    fn schedule_survives_clock_jumps_and_clamps() {
        let mut s = Schedule::new(5);
        s.done(10_000);
        assert!(s.due(1_000));
        assert_eq!(s.wait(1_000), Duration::ZERO);
        assert!(s.due(1_000_000));
        assert_eq!(Schedule::new(0).every(), Duration::from_secs(60));
        assert_eq!(Schedule::new(100_000).every(), Duration::from_secs(86_400));
    }

    #[test]
    fn atomic_write_replaces_without_leftovers() {
        let dir = std::env::temp_dir().join(format!("bulb-lock-{}", std::process::id()));
        let target = dir.join("nested").join(FILE_NAME);
        atomic_write(&target, b"first").unwrap();
        atomic_write(&target, b"second-longer").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"second-longer");
        let names: Vec<_> = std::fs::read_dir(target.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from(FILE_NAME)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn atomic_write_keeps_the_old_file_on_failure() {
        let dir = std::env::temp_dir().join(format!("bulb-lock-fail-{}", std::process::id()));
        let target = dir.join(FILE_NAME);
        atomic_write(&target, b"good").unwrap();
        std::fs::create_dir_all(temp_name(&target)).unwrap();
        assert!(atomic_write(&target, b"bad").is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"good");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn snapshot_names_roundtrip() {
        assert_eq!(snapshot_name(1_766_000_000), "lockscreen-1766000000.png");
        assert_eq!(
            snapshot_stamp("lockscreen-1766000000.png"),
            Some(1_766_000_000)
        );
        assert_eq!(snapshot_stamp(FILE_NAME), None);
        assert_eq!(snapshot_stamp("lockscreen-.png"), None);
        assert_eq!(snapshot_stamp("lockscreen-12a.png"), None);
        assert_eq!(snapshot_stamp("other-12.png"), None);
    }

    #[test]
    fn snapshots_get_new_names_and_only_the_last_two_stay() {
        let dir = std::env::temp_dir().join(format!("bulb-lock-rotate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE_NAME), b"legacy").unwrap();
        std::fs::write(dir.join("keep.txt"), b"other").unwrap();
        let mut paths = Vec::new();
        for (i, unix) in [100u64, 400, 400, 700].into_iter().enumerate() {
            let path = write_snapshot(&dir, unix, format!("png{i}").as_bytes()).unwrap();
            prune_snapshots(&dir, &path, KEEP_SNAPSHOTS).unwrap();
            paths.push(path);
        }
        assert_eq!(paths[2], dir.join(snapshot_name(401)));
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec!["keep.txt", "lockscreen-401.png", "lockscreen-700.png"]
        );
        assert_eq!(std::fs::read(&paths[3]).unwrap(), b"png3");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn prune_never_removes_the_current_image() {
        let dir = std::env::temp_dir().join(format!("bulb-lock-current-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old = write_snapshot(&dir, 5, b"a").unwrap();
        write_snapshot(&dir, 6, b"b").unwrap();
        write_snapshot(&dir, 7, b"c").unwrap();
        prune_snapshots(&dir, &old, 1).unwrap();
        assert!(old.exists());
        assert!(dir.join(snapshot_name(7)).exists());
        assert!(!dir.join(snapshot_name(6)).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn wts_lock_flag_or_a_closed_input_desktop_means_locked() {
        assert!(session_locked_from(Some(0), true));
        assert!(!session_locked_from(Some(1), true));
        assert!(!session_locked_from(Some(-1), true));
        assert!(!session_locked_from(None, true));
        assert!(session_locked_from(None, false));
        assert!(session_locked_from(Some(1), false));
    }

    #[test]
    fn refresh_is_skipped_only_when_it_would_touch_a_locked_lock_screen() {
        assert!(skip_refresh(true, true));
        assert!(!skip_refresh(true, false));
        assert!(!skip_refresh(false, true));
        assert!(!skip_refresh(false, false));
    }

    #[test]
    fn png_roundtrip_header() {
        let png = encode_png(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }
}
