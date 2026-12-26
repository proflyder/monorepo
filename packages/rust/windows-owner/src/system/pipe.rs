use std::ffi::OsStr;
use std::io;
use std::time::Duration;

use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use tokio::time::sleep;
use windows::Win32::Foundation::ERROR_PIPE_BUSY;
use windows::Win32::Security::Authorization::SE_KERNEL_OBJECT;
use windows::Win32::Security::{RevertToSelf, TOKEN_QUERY};
use windows::Win32::System::Pipes::ImpersonateNamedPipeClient;
use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

use super::error::failure;
use super::handle::{opened, raw};
use super::process::{own_sid, token_user};
use super::security::{Descriptor, protection};
use crate::sid::Sid;

const BUSY_ATTEMPTS: u32 = 40;
const BUSY_PAUSE: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Instance {
    First,
    Further,
}

pub fn listen(name: impl AsRef<OsStr>, instance: Instance) -> io::Result<NamedPipeServer> {
    let owner = own_sid()?;
    listen_with(name, instance, &format!("O:{owner}D:P(A;;GA;;;{owner})"))
}

pub fn listen_with(
    name: impl AsRef<OsStr>,
    instance: Instance,
    access: &str,
) -> io::Result<NamedPipeServer> {
    let descriptor = Descriptor::parse(access)?;
    let mut attributes = descriptor.attributes()?;
    // SAFETY: the attributes and the descriptor they point to live until the call returns.
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(instance == Instance::First)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, (&raw mut attributes).cast())
    }
}

pub fn client_sid(pipe: &NamedPipeServer) -> io::Result<Sid> {
    // SAFETY: the handle is an open pipe; the thread returns to its own rights below, before anything else runs on it.
    unsafe { ImpersonateNamedPipeClient(raw(pipe)) }.map_err(|error| failure(&error))?;
    // SAFETY: the pseudo handle is always valid; the call returns a new handle.
    let token =
        opened(|token| unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, token) });
    // SAFETY: the call takes no arguments and only drops the rights taken above.
    if unsafe { RevertToSelf() }.is_err() {
        std::process::abort();
    }
    token_user(&token?)
}

pub async fn connect(name: impl AsRef<OsStr>, owner: Sid) -> io::Result<NamedPipeClient> {
    let mut attempts = 0;
    let pipe = loop {
        match ClientOptions::new().open(&name) {
            Err(error) if is_busy(&error) && attempts < BUSY_ATTEMPTS => {
                attempts += 1;
                sleep(BUSY_PAUSE).await;
            }
            result => break result?,
        }
    };
    if protection(&pipe, SE_KERNEL_OBJECT)?.owner == owner {
        Ok(pipe)
    } else {
        Err(io::ErrorKind::PermissionDenied.into())
    }
}

fn is_busy(error: &io::Error) -> bool {
    error.raw_os_error().map(i32::cast_unsigned) == Some(ERROR_PIPE_BUSY.0)
}
