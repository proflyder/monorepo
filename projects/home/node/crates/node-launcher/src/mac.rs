use core::ffi::{CStr, c_char, c_int};
use core::panic::PanicInfo;
use core::ptr::{null, null_mut};

const PROGRAM: &CStr = c"/current/bin/mac-node";
const FOLDER: &CStr = c"--folder";
const ACTION: &CStr = c"supervise";
const MARK: &CStr = c"AGENT_HUB_LAUNCHER";
const MARKED: &CStr = c"1";
const LONGEST_PATH: usize = 4096;

const SIGINT: c_int = 2;
const SIGTERM: c_int = 15;
const SIGCHLD: c_int = 20;
const SIG_BLOCK: c_int = 1;
const SIG_SETMASK: c_int = 3;
const WNOHANG: c_int = 1;
const SIGNAL_BITS: c_int = 0x7f;

const EXIT_BY_SIGNAL: c_int = 128;
const EXIT_NOT_STARTED: c_int = 127;
const EXIT_BROKEN: c_int = 71;

type Signals = u32;

#[link(name = "System")]
unsafe extern "C" {
    fn _NSGetExecutablePath(buffer: *mut c_char, size: *mut u32) -> c_int;
    fn _exit(status: c_int) -> !;
    fn execv(program: *const c_char, arguments: *const *const c_char) -> c_int;
    fn fork() -> c_int;
    fn kill(process: c_int, signal: c_int) -> c_int;
    fn setenv(name: *const c_char, value: *const c_char, overwrite: c_int) -> c_int;
    fn signal(signal: c_int, handler: extern "C" fn(c_int)) -> usize;
    fn sigprocmask(how: c_int, set: *const Signals, old: *mut Signals) -> c_int;
    fn sigwait(set: *const Signals, signal: *mut c_int) -> c_int;
    fn strlcat(target: *mut c_char, source: *const c_char, size: usize) -> usize;
    fn strrchr(text: *const c_char, character: c_int) -> *mut c_char;
    fn waitpid(process: c_int, status: *mut c_int, options: c_int) -> c_int;
}

#[panic_handler]
fn panicked(_: &PanicInfo<'_>) -> ! {
    unsafe { _exit(EXIT_BROKEN) }
}

extern "C" fn noted(_: c_int) {}

const fn bit(signal: c_int) -> Signals {
    1 << (signal - 1)
}

const fn exit_code(status: c_int) -> c_int {
    match status & SIGNAL_BITS {
        0 => (status >> 8) & 0xff,
        signal => EXIT_BY_SIGNAL + signal,
    }
}

unsafe fn own_folder(buffer: &mut [c_char; LONGEST_PATH]) -> bool {
    let mut size = LONGEST_PATH as u32;
    unsafe {
        if _NSGetExecutablePath(buffer.as_mut_ptr(), &raw mut size) != 0 {
            return false;
        }
        let name = strrchr(buffer.as_ptr(), c_int::from(b'/'));
        if name.is_null() {
            return false;
        }
        *name = 0;
    }
    true
}

unsafe fn run(folder: *const c_char, program: *const c_char) -> ! {
    let arguments = [
        program,
        FOLDER.as_ptr(),
        folder,
        ACTION.as_ptr(),
        null::<c_char>(),
    ];
    unsafe {
        setenv(MARK.as_ptr(), MARKED.as_ptr(), 1);
        execv(program, arguments.as_ptr());
        _exit(EXIT_NOT_STARTED)
    }
}

unsafe fn follow(child: c_int, signals: Signals) -> c_int {
    loop {
        let mut caught = 0;
        let mut status = 0;
        unsafe {
            if sigwait(&raw const signals, &raw mut caught) != 0 {
                return EXIT_BROKEN;
            }
            if caught != SIGCHLD {
                kill(child, caught);
            } else if waitpid(child, &raw mut status, WNOHANG) == child {
                return exit_code(status);
            }
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn main() -> c_int {
    let mut folder: [c_char; LONGEST_PATH] = [0; LONGEST_PATH];
    let mut program: [c_char; LONGEST_PATH] = [0; LONGEST_PATH];
    let signals = bit(SIGTERM) | bit(SIGINT) | bit(SIGCHLD);
    let mut before = 0;
    unsafe {
        if !own_folder(&mut folder) {
            return EXIT_BROKEN;
        }
        strlcat(program.as_mut_ptr(), folder.as_ptr(), LONGEST_PATH);
        if strlcat(program.as_mut_ptr(), PROGRAM.as_ptr(), LONGEST_PATH) >= LONGEST_PATH {
            return EXIT_BROKEN;
        }
        signal(SIGCHLD, noted);
        sigprocmask(SIG_BLOCK, &raw const signals, &raw mut before);
        match fork() {
            -1 => EXIT_BROKEN,
            0 => {
                sigprocmask(SIG_SETMASK, &raw const before, null_mut());
                run(folder.as_ptr(), program.as_ptr())
            }
            child => follow(child, signals),
        }
    }
}
