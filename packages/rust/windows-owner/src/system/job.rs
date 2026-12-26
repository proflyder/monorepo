use std::io;
use std::mem::offset_of;
use std::os::windows::io::{AsRawHandle as _, OwnedHandle};
use std::os::windows::process::CommandExt as _;
use std::process::{Child, Command};

use windows::Win32::Foundation::{ERROR_MORE_DATA, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT,
    JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, GetCurrentProcess, OpenThread, ResumeThread,
    THREAD_SUSPEND_RESUME,
};
use windows::core::{BOOL, PCWSTR};

use super::error::failure;
use super::handle::{owned, raw};

const FIRST_ROOM: usize = 64;
const HEADER_WORDS: usize =
    offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList) / size_of::<usize>();
const ENDED: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Breakaway {
    Refused,
    Allowed,
}

#[derive(Debug)]
pub struct Job(OwnedHandle);

impl Job {
    pub fn ending_with_its_handle(breakaway: Breakaway) -> io::Result<Self> {
        // SAFETY: no attributes and no name are passed; the call returns a new handle.
        let job = Self(unsafe { owned(CreateJobObjectW(None, PCWSTR::null())) }?);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = match breakaway {
            Breakaway::Refused => JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            Breakaway::Allowed => {
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK
            }
        };
        let length = u32::try_from(size_of_val(&limits)).map_err(io::Error::other)?;
        // SAFETY: the pointer and the length describe the live local of the type that this class expects.
        unsafe {
            SetInformationJobObject(
                raw(&job.0),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                length,
            )
        }
        .map_err(|error| failure(&error))?;
        Ok(job)
    }

    pub fn hold_this_process(&self) -> io::Result<()> {
        // SAFETY: the pseudo handle of the current process is always valid.
        self.hold(unsafe { GetCurrentProcess() })
    }

    pub fn spawn(&self, command: &mut Command) -> io::Result<Child> {
        let mut child = command
            .creation_flags((CREATE_SUSPENDED | CREATE_NO_WINDOW).0)
            .spawn()?;
        let started = self
            .hold(HANDLE(child.as_raw_handle()))
            .and_then(|()| resume(child.id()));
        if let Err(error) = started {
            child.kill()?;
            child.wait()?;
            return Err(error);
        }
        Ok(child)
    }

    pub fn processes(&self) -> io::Result<Vec<u32>> {
        let mut room = FIRST_ROOM;
        loop {
            let mut buffer = vec![0_usize; HEADER_WORDS + room];
            let length = u32::try_from(size_of_val(&buffer[..])).map_err(io::Error::other)?;
            // SAFETY: the pointer and the length describe the live buffer, which is aligned for the structure.
            let result = unsafe {
                QueryInformationJobObject(
                    Some(raw(&self.0)),
                    JobObjectBasicProcessIdList,
                    buffer.as_mut_ptr().cast(),
                    length,
                    None,
                )
            };
            match result.map_err(|error| failure(&error)) {
                Err(error) if is_too_small(&error) => room *= 2,
                Err(error) => return Err(error),
                Ok(()) => {
                    // SAFETY: the call succeeded, so the buffer starts with this structure.
                    let count = unsafe {
                        (*buffer.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>())
                            .NumberOfProcessIdsInList
                    };
                    let ids = buffer[HEADER_WORDS..].iter().take(count as usize);
                    return Ok(ids.filter_map(|&id| u32::try_from(id).ok()).collect());
                }
            }
        }
    }

    pub fn end(&self) -> io::Result<()> {
        // SAFETY: the handle is open for the duration of the call.
        unsafe { TerminateJobObject(raw(&self.0), ENDED) }.map_err(|error| failure(&error))
    }

    fn hold(&self, process: HANDLE) -> io::Result<()> {
        // SAFETY: both handles are open for the duration of the call.
        unsafe { AssignProcessToJobObject(raw(&self.0), process) }.map_err(|error| failure(&error))
    }
}

fn is_too_small(error: &io::Error) -> bool {
    error.raw_os_error().map(i32::cast_unsigned) == Some(ERROR_MORE_DATA.0)
}

pub fn this_process_ends_with_its_job() -> io::Result<bool> {
    Ok(own_limits()?.is_some_and(|limits| limits.contains(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)))
}

pub(super) fn own_job_keeps_children() -> io::Result<bool> {
    Ok(own_limits()?.is_some_and(|limits| !limits.contains(JOB_OBJECT_LIMIT_BREAKAWAY_OK)))
}

fn own_limits() -> io::Result<Option<JOB_OBJECT_LIMIT>> {
    let mut inside = BOOL::default();
    // SAFETY: the pseudo handle is always valid and the result goes to a live local.
    unsafe { IsProcessInJob(GetCurrentProcess(), None, &raw mut inside) }
        .map_err(|error| failure(&error))?;
    if !inside.as_bool() {
        return Ok(None);
    }
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    let length = u32::try_from(size_of_val(&limits)).map_err(io::Error::other)?;
    // SAFETY: the pointer and the length describe a live local of the type that this class fills.
    unsafe {
        QueryInformationJobObject(
            None,
            JobObjectExtendedLimitInformation,
            (&raw mut limits).cast(),
            length,
            None,
        )
    }
    .map_err(|error| failure(&error))?;
    Ok(Some(limits.BasicLimitInformation.LimitFlags))
}

fn resume(process: u32) -> io::Result<()> {
    // SAFETY: the call takes no pointers and returns a new handle.
    let threads = unsafe { owned(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)) }?;
    let mut entry = THREADENTRY32 {
        dwSize: u32::try_from(size_of::<THREADENTRY32>()).map_err(io::Error::other)?,
        ..THREADENTRY32::default()
    };
    let mut resumed = false;
    // SAFETY: the snapshot is open and the entry carries its own size.
    let mut found = unsafe { Thread32First(raw(&threads), &raw mut entry) };
    while found.is_ok() {
        if entry.th32OwnerProcessID == process {
            resume_thread(entry.th32ThreadID)?;
            resumed = true;
        }
        // SAFETY: as for the first entry.
        found = unsafe { Thread32Next(raw(&threads), &raw mut entry) };
    }
    if resumed {
        Ok(())
    } else {
        Err(io::ErrorKind::NotFound.into())
    }
}

fn resume_thread(id: u32) -> io::Result<()> {
    // SAFETY: the call takes no pointers and returns a new handle.
    let thread = unsafe { owned(OpenThread(THREAD_SUSPEND_RESUME, false, id)) }?;
    // SAFETY: the handle is open and has the right to resume the thread.
    match unsafe { ResumeThread(raw(&thread)) } {
        u32::MAX => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}
