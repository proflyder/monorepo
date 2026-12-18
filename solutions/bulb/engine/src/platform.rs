use crate::audio::AudioSource;
use crate::host::wallpaper::Desktop;
use crate::media;
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub fn attach_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS).ok();
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).ok();
    }
}

#[cfg(not(windows))]
pub const fn attach_console() {}

#[cfg(windows)]
pub fn system_audio() -> Result<Box<dyn AudioSource>, String> {
    Ok(Box::new(crate::audio::wasapi::LoopbackSource::spawn()))
}

#[cfg(target_os = "macos")]
pub fn system_audio() -> Result<Box<dyn AudioSource>, String> {
    crate::audio::sck::ScreenCaptureSource::spawn().map(|s| Box::new(s) as Box<dyn AudioSource>)
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn system_audio() -> Result<Box<dyn AudioSource>, String> {
    Err("system audio capture is not available on this OS".into())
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

#[must_use]
pub fn now_playing() -> Option<media::Shared> {
    #[cfg(windows)]
    {
        let shared = media::Shared::default();
        media::gsmtc::spawn(shared.clone());
        Some(shared)
    }
    #[cfg(not(windows))]
    {
        None
    }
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

pub fn apply_lock(target: &LockTarget) -> anyhow::Result<()> {
    #[cfg(windows)]
    if let LockTarget::User(path) = target {
        crate::lockscreen::windows_lock::set_user_image(path)
            .map_err(|e| anyhow::anyhow!("LockScreen.SetImageFileAsync: {e}"))?;
    }
    let _ = target;
    Ok(())
}

#[cfg(windows)]
pub fn lock_setup(remove: bool) -> anyhow::Result<()> {
    use crate::lockscreen::windows_lock;
    if remove {
        windows_lock::remove_csp().map_err(|e| anyhow::anyhow!("{e} (run as administrator)"))?;
        println!("removed the PersonalizationCSP lock screen policy");
        return Ok(());
    }
    let path = windows_lock::shared_path();
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let status = std::process::Command::new("icacls.exe")
        .arg(dir)
        .args(["/grant", "*S-1-5-32-545:(OI)(CI)M", "/T", "/Q"])
        .status()?;
    anyhow::ensure!(status.success(), "icacls failed: {status}");
    windows_lock::install_csp(&path).map_err(|e| anyhow::anyhow!("{e} (run as administrator)"))?;
    println!("lock screen policy points to {}", path.display());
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
