use crate::common::VersionRange;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Versions {
    min: u32,
    max: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VersionError {
    #[error("the peer sent no valid version range")]
    Invalid,
    #[error("no common version: this side speaks {}-{}, the peer {}-{}", ours.min, ours.max, theirs.min, theirs.max)]
    Unsupported { ours: Versions, theirs: Versions },
}

impl Versions {
    #[must_use]
    pub const fn new(min: u32, max: u32) -> Self {
        assert!(min > 0 && min <= max, "a version range starts at 1");
        Self { min, max }
    }

    pub fn negotiate(self, peer: Option<&VersionRange>) -> Result<u32, VersionError> {
        let peer = peer.ok_or(VersionError::Invalid)?;
        if peer.min == 0 || peer.min > peer.max {
            return Err(VersionError::Invalid);
        }
        let common = self.max.min(peer.max);
        if common < self.min || common < peer.min {
            return Err(VersionError::Unsupported {
                ours: self,
                theirs: Self {
                    min: peer.min,
                    max: peer.max,
                },
            });
        }
        Ok(common)
    }
}

impl From<Versions> for VersionRange {
    fn from(versions: Versions) -> Self {
        Self {
            min: versions.min,
            max: versions.max,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn negotiate(ours: (u32, u32), theirs: (u32, u32)) -> Result<u32, VersionError> {
        let theirs = VersionRange {
            min: theirs.0,
            max: theirs.1,
            ..VersionRange::default()
        };
        Versions::new(ours.0, ours.1).negotiate(Some(&theirs))
    }

    #[test]
    fn the_highest_common_version_wins() {
        assert_eq!(negotiate((1, 2), (1, 1)), Ok(1));
        assert_eq!(negotiate((1, 3), (2, 5)), Ok(3));
        assert_eq!(negotiate((2, 2), (1, 2)), Ok(2));
    }

    #[test]
    fn ranges_without_overlap_are_a_typed_error() {
        assert!(matches!(
            negotiate((1, 1), (2, 3)),
            Err(VersionError::Unsupported { .. })
        ));
        assert!(matches!(
            negotiate((3, 4), (1, 2)),
            Err(VersionError::Unsupported { .. })
        ));
    }

    #[test]
    fn a_missing_zero_or_inverted_range_is_refused() {
        assert_eq!(
            Versions::new(1, 1).negotiate(None),
            Err(VersionError::Invalid)
        );
        assert_eq!(negotiate((1, 1), (0, 1)), Err(VersionError::Invalid));
        assert_eq!(negotiate((1, 1), (2, 1)), Err(VersionError::Invalid));
    }
}
