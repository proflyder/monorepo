use crate::audio::AudioSource;
use crate::host::wallpaper::Desktop;
use crate::media;
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub fn dpi_aware() {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).ok();
    }
}

#[cfg(not(windows))]
pub const fn dpi_aware() {}

#[cfg(windows)]
pub fn attach_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS).ok();
    }
}

#[cfg(not(windows))]
pub const fn attach_console() {}

#[cfg(windows)]
#[must_use]
pub fn logon_session() -> Option<u64> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TOKEN_QUERY, TOKEN_STATISTICS, TokenStatistics,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut token = HANDLE::default();
    let mut stats = TOKEN_STATISTICS::default();
    let mut size = size_of::<TOKEN_STATISTICS>() as u32;
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token).ok()?;
        let got = GetTokenInformation(
            token,
            TokenStatistics,
            Some((&raw mut stats).cast()),
            size,
            &raw mut size,
        );
        CloseHandle(token).ok();
        got.ok()?;
    }
    let id = stats.AuthenticationId;
    Some(u64::from(id.HighPart.cast_unsigned()) << 32 | u64::from(id.LowPart))
}

#[cfg(not(windows))]
#[must_use]
pub const fn logon_session() -> Option<u64> {
    None
}

#[cfg(windows)]
pub fn system_audio(_: crate::audio::permission::Ask) -> Result<Box<dyn AudioSource>, String> {
    Ok(Box::new(crate::audio::wasapi::LoopbackSource::spawn()))
}

#[cfg(target_os = "macos")]
pub fn system_audio(ask: crate::audio::permission::Ask) -> Result<Box<dyn AudioSource>, String> {
    use crate::audio::tap::{Backend, TapSource, coreaudio};
    match coreaudio::backend() {
        Backend::ScreenCapture => Ok(crate::audio::sck::system_audio(ask)),
        Backend::ProcessTap if ask == crate::audio::permission::Ask::Never => {
            Err("system audio is captured only by run --wallpaper; using the station".into())
        }
        Backend::ProcessTap => Ok(Box::new(TapSource::spawn(coreaudio::CoreAudio)?)),
    }
}

#[cfg(target_os = "macos")]
pub fn request_permissions() -> anyhow::Result<()> {
    use crate::audio::tap::{Backend, CHECK_SETTING, coreaudio};
    if coreaudio::backend() == Backend::ProcessTap {
        crate::logfile::say(&format!(
            "macOS asks when the wallpaper agent first captures system audio; it cannot be asked again from here. To change the answer, {CHECK_SETTING}"
        ));
        return Ok(());
    }
    if crate::audio::sck::request_access(crate::audio::permission::Ask::Always) {
        crate::logfile::say("Screen & System Audio Recording permission is already granted");
    } else {
        crate::logfile::say(crate::audio::sck::NEEDS_PERMISSION);
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn request_permissions() -> anyhow::Result<()> {
    anyhow::bail!("request-permissions is only needed on macOS")
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn system_audio(_: crate::audio::permission::Ask) -> Result<Box<dyn AudioSource>, String> {
    Err("system audio capture is not available on this OS".into())
}

#[cfg(target_os = "macos")]
#[must_use]
pub fn displays_asleep() -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayIsAsleep(display: u32) -> u32;
    }
    unsafe { CGDisplayIsAsleep(CGMainDisplayID()) != 0 }
}

#[cfg(windows)]
#[must_use]
pub fn session_locked() -> bool {
    crate::lockscreen::windows_lock::session_locked()
}

#[cfg(not(windows))]
#[must_use]
pub const fn session_locked() -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
#[must_use]
pub const fn displays_asleep() -> bool {
    false
}

#[cfg(windows)]
pub fn desktop() -> anyhow::Result<Box<dyn Desktop>> {
    Ok(Box::new(crate::host::win::WinDesktop::new()))
}

#[cfg(target_os = "macos")]
pub fn desktop() -> anyhow::Result<Box<dyn Desktop>> {
    Ok(Box::new(crate::host::mac::MacDesktop))
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn desktop() -> anyhow::Result<Box<dyn Desktop>> {
    anyhow::bail!("wallpaper mode needs Windows or macOS")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Memory {
    pub resident: u64,
    pub private: u64,
}

impl Memory {
    #[must_use]
    pub fn describe(&self) -> String {
        format!(
            "memory: resident {} MB, private {} MB",
            self.resident >> 20,
            self.private >> 20
        )
    }
}

#[cfg(windows)]
#[must_use]
pub fn memory() -> Option<Memory> {
    use windows::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(),
            c.cb,
        )
        .ok()?;
    }
    Some(Memory {
        resident: c.WorkingSetSize as u64,
        private: c.PrivateUsage as u64,
    })
}

#[cfg(target_os = "macos")]
#[must_use]
pub fn memory() -> Option<Memory> {
    #[repr(C)]
    #[derive(Default)]
    struct RusageInfoV0 {
        uuid: [u8; 16],
        user_time: u64,
        system_time: u64,
        pkg_idle_wkups: u64,
        interrupt_wkups: u64,
        pageins: u64,
        wired_size: u64,
        resident_size: u64,
        phys_footprint: u64,
        proc_start_abstime: u64,
        proc_exit_abstime: u64,
    }
    unsafe extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut RusageInfoV0) -> i32;
    }
    let mut info = RusageInfoV0::default();
    let pid = i32::try_from(std::process::id()).ok()?;
    let rc = unsafe { proc_pid_rusage(pid, 0, &raw mut info) };
    (rc == 0).then_some(Memory {
        resident: info.resident_size,
        private: info.phys_footprint,
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
#[must_use]
pub const fn memory() -> Option<Memory> {
    None
}

pub fn report_memory() {
    std::thread::Builder::new()
        .name("bulb-memory".into())
        .spawn(|| {
            for wait in std::iter::once(60).chain(std::iter::repeat(6 * 3600)) {
                std::thread::sleep(std::time::Duration::from_secs(wait));
                if let Some(m) = memory() {
                    crate::logfile::info(&m.describe());
                }
            }
        })
        .ok();
}

#[must_use]
pub fn now_playing(server: &str, token: &str) -> Option<media::Sources> {
    let mut sources = media::Sources::default();
    #[cfg(windows)]
    media::gsmtc::spawn(sources.add());
    #[cfg(target_os = "macos")]
    media::apple::spawn(sources.add());
    if media::station::url(server).is_some() {
        media::station::spawn(server, token, sources.add());
    }
    (!sources.is_empty()).then_some(sources)
}

#[cfg(target_os = "macos")]
#[must_use]
pub fn wallpaper_chores(
    config: &crate::config::Config,
    registry: &crate::wallpaper::Registry,
    shared: crate::fetch::Shared,
) -> Vec<Box<dyn crate::host::wallpaper::Chore>> {
    if !config.lockscreen.enabled {
        return Vec::new();
    }
    crate::host::mac_pictures::DesktopPictures::new(config.clone(), registry.clone(), shared)
        .map(|p| Box::new(p) as Box<dyn crate::host::wallpaper::Chore>)
        .into_iter()
        .collect()
}

#[cfg(not(target_os = "macos"))]
#[must_use]
pub fn wallpaper_chores(
    _: &crate::config::Config,
    _: &crate::wallpaper::Registry,
    _: crate::fetch::Shared,
) -> Vec<Box<dyn crate::host::wallpaper::Chore>> {
    Vec::new()
}

#[cfg(windows)]
#[must_use]
pub fn primary_resolution() -> Option<(u32, u32)> {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    (w > 0 && h > 0).then_some((w as u32, h as u32))
}

#[cfg(target_os = "macos")]
#[must_use]
pub fn primary_resolution() -> Option<(u32, u32)> {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayPixelsWide(display: u32) -> usize;
        fn CGDisplayPixelsHigh(display: u32) -> usize;
    }
    let (w, h) = unsafe {
        let d = CGMainDisplayID();
        (CGDisplayPixelsWide(d), CGDisplayPixelsHigh(d))
    };
    (w > 0 && h > 0).then_some((w as u32, h as u32))
}

#[cfg(not(any(windows, target_os = "macos")))]
#[must_use]
pub const fn primary_resolution() -> Option<(u32, u32)> {
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockTarget {
    Machine(PathBuf),
    User(PathBuf),
    File(PathBuf),
}

#[must_use]
pub fn choose_lock_target(
    configured: Option<&Path>,
    machine: Option<PathBuf>,
    user_dir: Option<PathBuf>,
) -> Option<LockTarget> {
    if let Some(p) = configured {
        return Some(LockTarget::File(p.to_path_buf()));
    }
    if let Some(p) = machine {
        return Some(LockTarget::Machine(p));
    }
    user_dir.map(|d| LockTarget::User(d.join(crate::lockscreen::FILE_NAME)))
}

#[cfg(windows)]
#[must_use]
pub fn lock_target(configured: Option<&Path>) -> Option<LockTarget> {
    let user_dir = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Bulb"));
    choose_lock_target(
        configured,
        crate::lockscreen::windows_lock::csp_path(),
        user_dir,
    )
}

#[cfg(not(windows))]
#[must_use]
pub fn lock_target(configured: Option<&Path>) -> Option<LockTarget> {
    let dir = crate::config::default_path().and_then(|p| p.parent().map(Path::to_path_buf));
    choose_lock_target(configured, None, dir)
}

pub fn apply_lock(target: &LockTarget, image: &Path) -> anyhow::Result<()> {
    #[cfg(windows)]
    match target {
        LockTarget::User(_) => crate::lockscreen::windows_lock::set_user_image(image)
            .map_err(|e| anyhow::anyhow!("LockScreen.SetImageFileAsync: {e}"))?,
        LockTarget::Machine(_) => crate::lockscreen::windows_lock::point_csp(image).map_err(|e| {
            anyhow::anyhow!(
                "PersonalizationCSP: {e} (run bulb-engine.exe lockscreen-setup as administrator to let users update it)"
            )
        })?,
        LockTarget::File(_) => {}
    }
    let _ = (target, image);
    Ok(())
}

#[cfg(windows)]
pub fn lock_setup(remove: bool) -> anyhow::Result<()> {
    use crate::acl::{Object, windows_acl};
    use crate::lockscreen::windows_lock;
    let path = windows_lock::shared_path();
    let dir = path.parent().unwrap_or(Path::new("."));
    let key = windows_lock::csp_object_name();
    if remove {
        if windows_lock::csp_path().is_some() {
            windows_acl::revoke_users(&key, Object::RegistryKey).map_err(|e| {
                anyhow::anyhow!("revoking users access to PersonalizationCSP failed: {e}")
            })?;
        }
        windows_lock::remove_csp().map_err(|e| anyhow::anyhow!("{e} (run as administrator)"))?;
        if dir.exists() {
            windows_acl::revoke_users(&dir.to_string_lossy(), Object::Directory).map_err(|e| {
                anyhow::anyhow!("revoking users access to {} failed: {e}", dir.display())
            })?;
        }
        crate::logfile::say("removed the PersonalizationCSP lock screen policy");
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    windows_acl::grant_users(&dir.to_string_lossy(), Object::Directory).map_err(|e| {
        anyhow::anyhow!(
            "granting users write access to {} failed: {e}",
            dir.display()
        )
    })?;
    windows_lock::install_csp(&path).map_err(|e| anyhow::anyhow!("{e} (run as administrator)"))?;
    windows_acl::grant_users(&key, Object::RegistryKey).map_err(|e| {
        anyhow::anyhow!("granting users write access to PersonalizationCSP failed: {e}")
    })?;
    crate::logfile::say(&format!("lock screen policy points to {}", path.display()));
    Ok(())
}

#[cfg(not(windows))]
pub fn lock_setup(_: bool) -> anyhow::Result<()> {
    anyhow::bail!("lockscreen-setup is Windows only")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_target_prefers_config_then_machine_policy() {
        let user = Some(PathBuf::from("/u/Bulb"));
        assert_eq!(
            choose_lock_target(
                Some(Path::new("/x.png")),
                Some("/m.png".into()),
                user.clone()
            ),
            Some(LockTarget::File("/x.png".into()))
        );
        assert_eq!(
            choose_lock_target(None, Some("/m.png".into()), user.clone()),
            Some(LockTarget::Machine("/m.png".into()))
        );
        assert_eq!(
            choose_lock_target(None, None, user),
            Some(LockTarget::User(
                PathBuf::from("/u/Bulb").join("lockscreen.png")
            ))
        );
        assert_eq!(choose_lock_target(None, None, None), None);
    }
}
