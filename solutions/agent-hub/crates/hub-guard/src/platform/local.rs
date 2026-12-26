use std::io;
use std::path::Path;

use hub_identity::account::Account;
use hub_transport::ByteStream;

pub struct LocalStream {
    pub stream: Box<dyn ByteStream>,
    pub user: Account,
}

#[cfg(unix)]
pub use unix::{Caller, LocalListener, connect, remove};
#[cfg(windows)]
pub use windows::{Caller, LocalListener, connect, remove};

#[cfg(unix)]
mod unix {
    use std::fs::Permissions;
    use std::os::unix::fs::{FileTypeExt as _, PermissionsExt as _, chown};

    use tokio::net::{UnixListener, UnixStream};

    use super::{Account, ByteStream, LocalStream, Path, io};

    const PRIVATE_MODE: u32 = 0o600;
    const GROUP_MODE: u32 = 0o660;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Caller {
        pub user: Account,
        pub group: u32,
    }

    impl Caller {
        #[must_use]
        pub fn is(self, user: Account) -> bool {
            self.user == user
        }
    }

    #[derive(Debug)]
    pub struct LocalListener(UnixListener);

    impl LocalListener {
        pub fn private(path: &Path) -> io::Result<Self> {
            Self::bind(path, None, PRIVATE_MODE)
        }

        pub fn for_caller(path: &Path, caller: Caller) -> io::Result<Self> {
            Self::bind(path, Some(caller.group), GROUP_MODE)
        }

        fn bind(path: &Path, group: Option<u32>, mode: u32) -> io::Result<Self> {
            remove(path)?;
            let listener = UnixListener::bind(path)?;
            if group.is_some() {
                chown(path, None, group)?;
            }
            std::fs::set_permissions(path, Permissions::from_mode(mode))?;
            Ok(Self(listener))
        }

        pub async fn accept(&self) -> io::Result<LocalStream> {
            let (stream, _) = self.0.accept().await?;
            let user = stream.peer_cred()?.uid();
            Ok(LocalStream {
                stream: Box::new(stream),
                user,
            })
        }
    }

    pub async fn connect(path: &Path) -> io::Result<Box<dyn ByteStream>> {
        Ok(Box::new(UnixStream::connect(path).await?))
    }

    pub fn remove(path: &Path) -> io::Result<()> {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_socket() => std::fs::remove_file(path),
            Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[cfg(windows)]
mod windows {
    use hub_identity::account::own_account;
    use windows_owner::endpoint;

    use super::{Account, ByteStream, LocalStream, Path, io};

    pub use windows_owner::endpoint::remove;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Caller;

    impl Caller {
        #[must_use]
        pub fn is(self, user: Account) -> bool {
            own_account().is_ok_and(|own| own == user)
        }
    }

    #[derive(Debug)]
    pub struct LocalListener(endpoint::Listener);

    impl LocalListener {
        pub fn private(path: &Path) -> io::Result<Self> {
            endpoint::Listener::bind(path).map(Self)
        }

        pub fn for_caller(path: &Path, _caller: Caller) -> io::Result<Self> {
            Self::private(path)
        }

        pub async fn accept(&self) -> io::Result<LocalStream> {
            let (stream, user) = self.0.accept().await?;
            Ok(LocalStream {
                stream: Box::new(stream),
                user,
            })
        }
    }

    pub async fn connect(path: &Path) -> io::Result<Box<dyn ByteStream>> {
        Ok(Box::new(endpoint::connect(path, own_account()?).await?))
    }
}
