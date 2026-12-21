pub fn sync() {
    // SAFETY: sync() takes no arguments, touches no process memory and cannot fail.
    unsafe { libc::sync() }
}
