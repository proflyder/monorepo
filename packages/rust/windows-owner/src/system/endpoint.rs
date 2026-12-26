use std::io::{self, Read as _, Write as _};
use std::path::Path;

use tokio::net::windows::named_pipe::{NamedPipeClient, NamedPipeServer};
use tokio::sync::Mutex;

use super::file::{AccessError, create_private, open_private};
use super::pipe::{self, Instance};
use super::process::own_sid;
use crate::sid::Sid;

const PREFIX: &str = r"\\.\pipe\agent-hub-";
const RANDOM_BYTES: usize = 16;
const MAX_NAME_BYTES: u64 = 256;

#[derive(Debug)]
pub struct Listener {
    name: String,
    waiting: Mutex<NamedPipeServer>,
}

impl Listener {
    pub fn bind(path: &Path) -> io::Result<Self> {
        remove(path)?;
        let mut random = [0; RANDOM_BYTES];
        getrandom::fill(&mut random).map_err(io::Error::other)?;
        let name = format!("{PREFIX}{:032x}", u128::from_ne_bytes(random));
        let waiting = pipe::listen(&name, Instance::First)?;
        let mut file = create_private(path)?;
        file.write_all(name.as_bytes())?;
        Ok(Self {
            name,
            waiting: Mutex::new(waiting),
        })
    }

    pub async fn accept(&self) -> io::Result<(NamedPipeServer, Sid)> {
        let mut waiting = self.waiting.lock().await;
        if let Err(error) = waiting.connect().await {
            waiting.disconnect()?;
            return Err(error);
        }
        let next = pipe::listen(&self.name, Instance::Further)?;
        let connected = std::mem::replace(&mut *waiting, next);
        drop(waiting);
        let user = pipe::client_sid(&connected)?;
        Ok((connected, user))
    }
}

pub async fn connect(path: &Path, owner: Sid) -> io::Result<NamedPipeClient> {
    let mut name = String::new();
    open_private(path, owner)
        .map_err(denied)?
        .take(MAX_NAME_BYTES)
        .read_to_string(&mut name)?;
    if name.starts_with(PREFIX) {
        pipe::connect(name, owner).await
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

pub fn remove(path: &Path) -> io::Result<()> {
    match open_private(path, own_sid()?) {
        Ok(_) => std::fs::remove_file(path),
        Err(AccessError::Io(error)) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(AccessError::Io(error)) => Err(error),
        Err(AccessError::Insecure(_)) => Err(io::ErrorKind::AlreadyExists.into()),
    }
}

fn denied(error: AccessError) -> io::Error {
    match error {
        AccessError::Io(error) => error,
        AccessError::Insecure(reason) => io::Error::new(io::ErrorKind::PermissionDenied, reason),
    }
}
