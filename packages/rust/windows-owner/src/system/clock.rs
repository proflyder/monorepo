use std::time::Duration;

use windows::Win32::System::SystemInformation::GetTickCount64;

#[must_use]
pub fn since_boot_with_suspend() -> Duration {
    // SAFETY: the call takes no arguments and cannot fail.
    Duration::from_millis(unsafe { GetTickCount64() })
}
