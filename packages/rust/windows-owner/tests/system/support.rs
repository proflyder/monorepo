use std::ffi::OsString;
use std::io::{BufRead as _, BufReader};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};

pub const SOON: Duration = Duration::from_secs(20);

pub fn required(name: &str) -> OsString {
    std::env::var_os(name).unwrap_or_else(|| panic!("{name} is not set"))
}

pub fn probe(arguments: &[&str]) -> Command {
    let mut command = Command::new(required("OWNER_PROBE_BIN"));
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    command
}

pub struct Lines(BufReader<ChildStdout>);

impl Lines {
    pub fn of(child: &mut Child) -> Self {
        Self(BufReader::new(child.stdout.take().expect("output")))
    }

    pub fn next(&mut self) -> String {
        let mut line = String::new();
        self.0.read_line(&mut line).expect("line");
        line.trim_end().to_owned()
    }

    pub fn next_process(&mut self) -> Watched {
        Watched::new(self.next().parse().expect("process number"))
    }
}

pub struct Watched(OwnedHandle);

impl Watched {
    pub fn new(process: u32) -> Self {
        // SAFETY: the call takes no pointers and returns a new handle.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, process) }.expect("process");
        // SAFETY: the handle is new and nothing else closes it.
        Self(unsafe { OwnedHandle::from_raw_handle(handle.0) })
    }

    pub fn ends_within(&self, time: Duration) -> bool {
        let time = u32::try_from(time.as_millis()).expect("time");
        // SAFETY: the handle is open and has the right to wait.
        unsafe { WaitForSingleObject(HANDLE(self.0.as_raw_handle()), time) == WAIT_OBJECT_0 }
    }

    pub fn is_running(&self) -> bool {
        !self.ends_within(Duration::from_millis(500))
    }
}
