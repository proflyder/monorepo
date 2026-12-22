use std::path::Path;

use rayon::prelude::*;

use super::repo::{EVERYTHING, Repo, search_changes};
use crate::segment::{HEADER_BYTES, reseal};
use crate::{Changes, Error, FileHit, Result, Segment, Source};

const QUERY: &str = "lease queue worker7 file rs";

fn sample() -> (Repo, Source, Vec<u8>, Vec<FileHit>) {
    let mut repo = Repo::new();
    for file in 0..12 {
        let text: String = (0..file * 20)
            .map(|line| format!("lease{line} queue worker{file}\n"))
            .collect();
        repo.write(&format!("dir{}/file{file}.rs", file % 3), text);
    }
    let source = repo.source();
    let segment = repo.index(&source);
    let hits = search_changes(
        &source,
        Some(&segment),
        Changes::default(),
        QUERY,
        EVERYTHING,
    );
    assert!(hits.len() == 12);
    let bytes = std::fs::read(repo.outside().join("1.segment")).unwrap();
    (repo, source, bytes, hits)
}

fn read(path: &Path, bytes: &[u8]) -> Result<Vec<FileHit>> {
    std::fs::write(path, bytes).unwrap();
    let segment = Segment::open(path)?;
    let query = crate::Query::new(QUERY);
    let delta = crate::Delta::default();
    let postings = crate::Postings::read(Some(&segment), &delta, &query)?;
    let limits = [EVERYTHING];
    let mut ranked = crate::top_files(Some(&segment), &delta, &postings, &limits, |_| Some(0));
    Ok(ranked.groups.remove(0))
}

fn for_each_damage(count: usize, check: impl Fn(usize, &Path) + Sync) {
    let dir = tempfile::tempdir().unwrap();
    (0..count).into_par_iter().for_each(|index| {
        let path = dir.path().join(format!("{index}"));
        check(index, &path);
        std::fs::remove_file(path).unwrap();
    });
}

#[test]
fn damaged_bytes_give_an_error_or_the_right_answer() {
    let (_repo, _source, bytes, hits) = sample();
    for_each_damage(bytes.len(), |at, path| {
        let mut damaged = bytes.clone();
        damaged[at] ^= 1 << (at % 8);
        match read(path, &damaged) {
            Ok(found) => assert_eq!(found, hits, "byte {at}"),
            Err(Error::Corrupt(_) | Error::Version { .. }) => {}
            Err(error) => panic!("byte {at}: {error}"),
        }
    });
}

#[test]
fn truncated_files_give_an_error() {
    let (_repo, _source, bytes, _) = sample();
    for_each_damage(bytes.len(), |length, path| {
        assert!(read(path, &bytes[..length]).is_err(), "length {length}");
    });
}

#[test]
fn damage_under_valid_checksums_does_not_panic() {
    let (_repo, source, bytes, _) = sample();
    for_each_damage((bytes.len() - HEADER_BYTES) * 2, |index, path| {
        let mut damaged = bytes.clone();
        let at = HEADER_BYTES + index / 2;
        damaged[at] = if index % 2 == 0 {
            0xff
        } else {
            damaged[at].wrapping_add(1)
        };
        reseal(&mut damaged);
        drop(read(path, &damaged));
        if index % 97 == 0
            && let Ok(segment) = Segment::open(path)
            && let Ok(changes) = source.changes(Some(&segment))
        {
            let query = crate::Query::new(QUERY);
            drop(crate::Delta::build(
                &source,
                Some(&segment),
                changes,
                &query,
            ));
        }
    });
}

#[test]
fn other_versions_are_reported_and_left_alone() {
    let (repo, _source, mut bytes, _) = sample();
    bytes[8] += 1;
    let path = repo.outside().join("newer");
    assert!(matches!(
        read(&path, &bytes),
        Err(Error::Version { format: 4, .. })
    ));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}
