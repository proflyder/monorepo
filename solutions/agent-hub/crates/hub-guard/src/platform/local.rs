use std::io;
use std::path::Path;

use hub_transport::ByteStream;

pub struct LocalStream {
    pub stream: Box<dyn ByteStream>,
    pub user: u32,
}

#[cfg(unix)]
pub use unix::{LocalListener, connect, remove};
#[cfg(not(unix))]
pub use unsupported::{LocalListener, connect, remove};

#[cfg(unix)]
mod unix {
    use std::fs::Permissions;
    use std::os::unix::fs::{FileTypeExt as _, PermissionsExt as _, chown};

    use tokio::net::{UnixListener, UnixStream};

    use super::{ByteStream, LocalStream, Path, io};

    const PRIVATE_MODE: u32 = 0o600;
    const GROUP_MODE: u32 = 0o660;

    #[derive(Debug)]
    pub struct LocalListener(UnixListener);

    impl LocalListener {
        pub fn private(path: &Path) -> io::Result<Self> {
            Self::bind(path, None, PRIVATE_MODE)
        }

        pub fn for_group(path: &Path, group: u32) -> io::Result<Self> {
            Self::bind(path, Some(group), GROUP_MODE)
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

#[cfg(not(unix))]
mod unsupported {
    use super::{ByteStream, LocalStream, Path, io};

    #[derive(Debug)]
    pub enum LocalListener {}

    impl LocalListener {
        pub fn private(_path: &Path) -> io::Result<Self> {
            Err(io::ErrorKind::Unsupported.into())
        }

        pub fn for_group(_path: &Path, _group: u32) -> io::Result<Self> {
            Err(io::ErrorKind::Unsupported.into())
        }

        pub async fn accept(&self) -> io::Result<LocalStream> {
            match *self {}
        }
    }

    pub fn remove(_path: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub async fn connect(_path: &Path) -> io::Result<Box<dyn ByteStream>> {
        Err(io::ErrorKind::Unsupported.into())
    }
}
