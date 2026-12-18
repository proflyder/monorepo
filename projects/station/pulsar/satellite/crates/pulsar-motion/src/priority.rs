pub const BACKGROUND_NICE: i32 = 10;

#[cfg(target_os = "linux")]
pub fn lower_current_thread() -> bool {
    // SAFETY: setpriority only reads its integer arguments and changes the calling thread's nice value.
    unsafe { libc::setpriority(libc::PRIO_PROCESS as _, 0, BACKGROUND_NICE) == 0 }
}

#[cfg(not(target_os = "linux"))]
pub fn lower_current_thread() -> bool {
    false
}
