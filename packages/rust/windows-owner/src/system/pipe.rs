use std::ffi::OsStr;
use std::io;
use std::os::windows::io::AsRawHandle;

use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows::Win32::Security::{
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, RevertToSelf, TOKEN_QUERY,
};
use windows::Win32::System::Pipes::ImpersonateNamedPipeClient;
use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

use super::error::failure;
use super::handle::{opened, raw};
use super::process::{own_sid, sid_text, token_user};
use super::security::Descriptor;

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

pub fn client_sid(pipe: &NamedPipeServer) -> io::Result<String> {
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

pub fn connect(name: impl AsRef<OsStr>) -> io::Result<NamedPipeClient> {
    let pipe = ClientOptions::new().open(name)?;
    if owner_sid(&pipe)? == own_sid()? {
        Ok(pipe)
    } else {
        Err(io::ErrorKind::PermissionDenied.into())
    }
}

fn owner_sid(object: &impl AsRawHandle) -> io::Result<String> {
    let mut owner = PSID::default();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the handle is open and both results go to live locals.
    unsafe {
        GetSecurityInfo(
            raw(object),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&raw mut owner),
            None,
            None,
            None,
            Some(&raw mut descriptor),
        )
    }
    .ok()
    .map_err(|error| failure(&error))?;
    // SAFETY: the owner points into the descriptor, which is freed only after this call.
    let sid = unsafe { sid_text(owner) };
    // SAFETY: Windows allocated the descriptor for this call and nothing uses it any more.
    unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    sid
}
