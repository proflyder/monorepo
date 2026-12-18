use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_MINUTES: u32 = 5;
pub const FILE_NAME: &str = "lockscreen.png";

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
        RegSetValueExW,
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
        let text = path.to_string_lossy();
        let result = (|| {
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
        })();
        unsafe { RegCloseKey(key) }.ok().ok();
        result
    }

    pub fn remove_csp() -> windows::core::Result<()> {
        unsafe { RegDeleteKeyW(HKEY_LOCAL_MACHINE, CSP_KEY) }.ok()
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
    fn png_roundtrip_header() {
        let png = encode_png(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }
}
