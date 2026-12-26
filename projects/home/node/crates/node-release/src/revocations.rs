use std::fs::File;
use std::io::Read as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use android_attestation::{MAX_REVOCATION_LIST_BYTES, REVOCATION_LIST_URL, RevocationList};
use anyhow::{Context, ensure};

use crate::root::Root;
use crate::system::{System, remove_if_present, replace_file};

const SECONDS: &str = "60";

#[derive(Clone, Copy, Debug)]
pub struct Places {
    pub directory: &'static str,
    pub list: &'static str,
    pub download: &'static str,
}

pub fn fetch(
    root: &Root,
    places: Places,
    system: &dyn System,
    now: SystemTime,
) -> anyhow::Result<usize> {
    let download = root.path(places.download);
    remove_if_present(&download)?;
    let stored =
        download_to(&download, system).and_then(|()| store(root, places, system, &download, now));
    remove_if_present(&download)?;
    stored.context("the revocation list was not replaced")
}

fn download_to(path: &Path, system: &dyn System) -> anyhow::Result<()> {
    let limit = MAX_REVOCATION_LIST_BYTES.to_string();
    let output = path.to_str().context("the path is not text")?;
    system
        .run(
            "curl",
            &[
                "--disable",
                "--fail",
                "--silent",
                "--show-error",
                "--proto",
                "=https",
                "--max-time",
                SECONDS,
                "--max-filesize",
                &limit,
                "--output",
                output,
                REVOCATION_LIST_URL,
            ],
        )
        .context("cannot fetch the revocation list")?;
    Ok(())
}

fn store(
    root: &Root,
    places: Places,
    system: &dyn System,
    download: &Path,
    now: SystemTime,
) -> anyhow::Result<usize> {
    let mut content = Vec::new();
    File::open(download)
        .context("nothing was fetched")?
        .take(MAX_REVOCATION_LIST_BYTES + 1)
        .read_to_end(&mut content)?;
    ensure!(
        content.len() as u64 <= MAX_REVOCATION_LIST_BYTES,
        "the revocation list is too large"
    );
    let fetched_at = now.duration_since(UNIX_EPOCH)?.as_secs();
    let list = RevocationList::from_published(&content, fetched_at)?;
    std::fs::create_dir_all(root.path(places.directory))?;
    replace_file(
        &root.path(places.list),
        &list.to_stored(),
        0o644,
        |staged| system.own(staged, 0, 0),
    )
    .context("cannot write the revocation list")?;
    Ok(list.len())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::system::CommandError;

    const PLACES: Places = Places {
        directory: "/lists",
        list: "/lists/revocations.json",
        download: "/state/download",
    };
    const PUBLISHED: &[u8] = br#"{"entries":{"0ab1":{"status":"REVOKED"}}}"#;
    const NOW: u64 = 1_800_000_000;

    struct Web(Option<Vec<u8>>);

    impl System for Web {
        fn run(&self, program: &str, arguments: &[&str]) -> Result<String, CommandError> {
            assert_eq!(program, "curl");
            assert!(arguments.contains(&"=https") && arguments.contains(&REVOCATION_LIST_URL));
            assert!(!arguments.contains(&"--location"));
            let output = arguments
                .iter()
                .skip_while(|argument| **argument != "--output")
                .nth(1)
                .expect("output");
            let Some(content) = &self.0 else {
                std::fs::write(output, "half").expect("write");
                return Err(CommandError::Failed {
                    program: program.to_owned(),
                    status: "exit status: 22".to_owned(),
                    message: "503".to_owned(),
                });
            };
            std::fs::write(output, content).expect("write");
            Ok(String::new())
        }

        fn own(&self, _: &Path, user: u32, group: u32) -> std::io::Result<()> {
            assert_eq!((user, group), (0, 0));
            Ok(())
        }
    }

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    #[test]
    fn a_fetched_list_is_stored_with_its_time() {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        std::fs::create_dir_all(root.path("/state")).expect("state");
        let count = fetch(&root, PLACES, &Web(Some(PUBLISHED.to_vec())), at(NOW)).expect("fetch");
        assert_eq!(count, 1);
        let stored = std::fs::read(root.path(PLACES.list)).expect("list");
        let list = RevocationList::from_stored(&stored).expect("form");
        assert!(list.contains_any(&["ab1".to_owned()]));
        assert!(list.check_age(NOW).is_ok() && list.check_age(NOW - 1).is_err());
        assert!(!root.path(PLACES.download).exists());
    }

    #[test]
    fn a_failed_or_strange_answer_keeps_the_old_list() {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        std::fs::create_dir_all(root.path("/state")).expect("state");
        fetch(&root, PLACES, &Web(Some(PUBLISHED.to_vec())), at(NOW)).expect("fetch");
        let kept = std::fs::read(root.path(PLACES.list)).expect("list");
        let large = vec![b' '; usize::try_from(MAX_REVOCATION_LIST_BYTES).expect("size") + 1];
        for answer in [
            None,
            Some(Vec::new()),
            Some(b"<html>".to_vec()),
            Some(br#"{"entries":{}}"#.to_vec()),
            Some(large),
        ] {
            fetch(&root, PLACES, &Web(answer), at(NOW + 60)).expect_err("refused");
            assert_eq!(std::fs::read(root.path(PLACES.list)).expect("list"), kept);
            assert!(!root.path(PLACES.download).exists());
        }
    }
}
