use std::fs::Metadata;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Fingerprint {
    size: u64,
    modified: i64,
    changed: i64,
    inode: u64,
}

const NEVER: i64 = i64::MIN;

impl Fingerprint {
    pub(crate) const BYTES: usize = 32;
    pub(crate) const ABSENT: Self = Self {
        size: 0,
        modified: 0,
        changed: 0,
        inode: 0,
    };

    pub(crate) const fn size(&self) -> u64 {
        self.size
    }

    pub(crate) const fn untrusted(mut self) -> Self {
        self.changed = NEVER;
        self
    }

    pub(crate) fn of_file(path: &Path) -> Option<Self> {
        let metadata = path.symlink_metadata().ok()?;
        metadata.is_file().then(|| Self::new(&metadata))
    }

    pub(crate) fn of_dir(path: &Path) -> Option<Self> {
        let metadata = path.symlink_metadata().ok()?;
        metadata.is_dir().then(|| Self::new(&metadata))
    }

    pub(crate) fn of_target(path: &Path) -> Self {
        path.metadata()
            .map_or(Self::ABSENT, |metadata| Self::new(&metadata))
    }

    pub(crate) fn of_metadata(metadata: &Metadata) -> Option<Self> {
        metadata.is_file().then(|| Self::new(metadata))
    }

    #[cfg(unix)]
    fn new(metadata: &Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        let nanos =
            |seconds: i64, part: i64| seconds.saturating_mul(1_000_000_000).saturating_add(part);
        Self {
            size: metadata.len(),
            modified: nanos(metadata.mtime(), metadata.mtime_nsec()),
            changed: nanos(metadata.ctime(), metadata.ctime_nsec()),
            inode: metadata.ino(),
        }
    }

    #[cfg(not(unix))]
    fn new(metadata: &Metadata) -> Self {
        let modified = metadata.modified().map_or(0, nanos_since_epoch);
        Self {
            size: metadata.len(),
            modified,
            changed: modified,
            inode: 0,
        }
    }

    pub(crate) fn to_bytes(self) -> [u8; Self::BYTES] {
        let mut bytes = [0; Self::BYTES];
        let fields = [
            self.size.to_le_bytes(),
            self.modified.to_le_bytes(),
            self.changed.to_le_bytes(),
            self.inode.to_le_bytes(),
        ];
        for (target, field) in bytes.as_chunks_mut::<8>().0.iter_mut().zip(fields) {
            *target = field;
        }
        bytes
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Self {
        let field = |index: usize| {
            bytes
                .get(index * 8..index * 8 + 8)
                .and_then(|part| part.try_into().ok())
                .map_or(0, u64::from_le_bytes)
        };
        Self {
            size: field(0),
            modified: field(1).cast_signed(),
            changed: field(2).cast_signed(),
            inode: field(3),
        }
    }
}

fn nanos_since_epoch(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_nanos()).ok())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy)]
pub struct Clock {
    trusted_before: i64,
}

impl Clock {
    pub(crate) fn now(window: Duration) -> Self {
        if window.is_zero() {
            return Self {
                trusted_before: i64::MAX,
            };
        }
        let window = i64::try_from(window.as_nanos()).unwrap_or(i64::MAX);
        Self {
            trusted_before: nanos_since_epoch(SystemTime::now()).saturating_sub(window),
        }
    }

    pub(crate) const fn settle(self, fingerprint: Fingerprint) -> Fingerprint {
        if fingerprint.changed < self.trusted_before && fingerprint.modified < self.trusted_before {
            fingerprint
        } else {
            fingerprint.untrusted()
        }
    }
}
