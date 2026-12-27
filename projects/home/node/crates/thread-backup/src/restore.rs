use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use node_release::bundle::archive::{Hashing, relative};
use node_release::system::{create_private, create_private_directory, remove_if_present};
use tar::{Archive, EntryType};

use crate::archive::{MANIFEST, Manifest, VERSION};
use crate::keys::PrivateKey;
use crate::snapshot::Entry;

const LARGEST_MANIFEST: u64 = 64 * 1024 * 1024;

fn open(copy: &Path, key: &PrivateKey) -> anyhow::Result<Archive<impl Read>> {
    let file = File::open(copy).with_context(|| format!("cannot open {}", copy.display()))?;
    let opened = age::Decryptor::new(BufReader::new(file))
        .context("this is not a copy of T3 threads")?
        .decrypt(std::iter::once(key.identity()));
    let opened = match opened {
        Ok(opened) => opened,
        Err(age::DecryptError::NoMatchingKeys) => bail!("this key does not open the copy"),
        Err(error) => return Err(error).context("the copy is damaged"),
    };
    Ok(Archive::new(zstd::stream::read::Decoder::new(opened)?))
}

fn walk(
    copy: &Path,
    key: &PrivateKey,
    mut each: impl FnMut(&Entry, &mut dyn Read) -> anyhow::Result<()>,
) -> anyhow::Result<Manifest> {
    let mut archive = open(copy, key)?;
    let mut entries = archive.entries()?;
    let mut first = entries.next().context("the copy is empty")??;
    ensure!(
        first.path_bytes().as_ref() == MANIFEST.as_bytes() && first.size() <= LARGEST_MANIFEST,
        "the copy does not begin with its list"
    );
    let mut text = Vec::new();
    first.read_to_end(&mut text)?;
    let manifest: Manifest = serde_json::from_slice(&text).context("the list is damaged")?;
    ensure!(
        manifest.version == VERSION,
        "the copy has format {}, this program knows {VERSION}",
        manifest.version
    );
    let mut expected: BTreeMap<&str, &Entry> = manifest
        .files
        .iter()
        .map(|entry| (entry.name.as_str(), entry))
        .collect();
    for entry in entries {
        let mut entry = entry?;
        let name = String::from_utf8(entry.path_bytes().into_owned())?;
        let known = expected
            .remove(name.as_str())
            .with_context(|| format!("{name} is not in the list or comes twice"))?;
        ensure!(
            entry.header().entry_type() == EntryType::Regular && entry.size() == known.size,
            "{name} is not the file from the list"
        );
        let mut content = Hashing::new(&mut entry);
        each(known, &mut content)?;
        ensure!(content.finish()? == known.sha256, "{name} is damaged");
    }
    ensure!(expected.is_empty(), "{} files are missing", expected.len());
    Ok(manifest)
}

pub fn check(copy: &Path, key: &PrivateKey) -> anyhow::Result<Manifest> {
    walk(copy, key, |_, _| Ok(()))
}

pub fn unpack(copy: &Path, key: &PrivateKey, target: &Path) -> anyhow::Result<Manifest> {
    ensure!(
        target.symlink_metadata().is_err(),
        "{} is there already: name a new folder",
        target.display()
    );
    let name = target.file_name().context("name a new folder")?;
    let part = target.with_file_name(format!(".{}.part", name.to_string_lossy()));
    ensure!(
        part.symlink_metadata().is_err(),
        "{} is left from another restore: delete it",
        part.display()
    );
    create_private_directory(&part).with_context(|| format!("cannot create {}", part.display()))?;
    let unpacked = walk(copy, key, |entry, content| store(&part, entry, content))
        .and_then(|manifest| Ok(std::fs::rename(&part, target).map(|()| manifest)?));
    if unpacked.is_err() {
        remove_if_present(&part)?;
    }
    unpacked
}

fn store(folder: &Path, entry: &Entry, content: &mut dyn Read) -> anyhow::Result<()> {
    let name = Path::new(&entry.name);
    ensure!(
        relative(name)?.as_os_str() == entry.name.as_str(),
        "{} is not a plain name",
        entry.name
    );
    let path = folder.join(name);
    let parent = path.parent().context("an entry has no folder")?;
    std::fs::create_dir_all(parent)?;
    let mut file =
        create_private(&path).with_context(|| format!("cannot create {}", path.display()))?;
    std::io::copy(content, &mut file)?;
    file.flush()?;
    Ok(())
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn shown(text: &str) -> String {
    text.chars().filter(|char| !char.is_control()).collect()
}

#[must_use]
pub fn instructions(manifest: &Manifest, folder: &Path, home: &Path) -> String {
    let mut text = String::new();
    let mut line = |line: String| writeln!(text, "{line}").unwrap_or_default();
    line(format!("The files are in {}.", folder.display()));
    line("Nothing outside of this folder was changed. To bring the threads back:".to_owned());
    line(String::new());
    line("1. Copy the sessions to the agents. Files that are there already stay:".to_owned());
    for (agent, place) in [("claude", ".claude"), ("codex", ".codex")] {
        if folder.join(agent).is_dir() {
            let from = quoted(&format!("{}/.", folder.join(agent).display()));
            let to = quoted(&home.join(place).display().to_string());
            line(format!("   mkdir -p {to} && cp -Rn {from} {to}"));
        }
    }
    line("2. Every project has to be in its old folder. T3 finds a thread by it:".to_owned());
    for project in &manifest.projects {
        line(format!(
            "   {}",
            quoted(&shown(&project.folder.display().to_string()))
        ));
    }
    let copies = worktrees(manifest);
    if !copies.is_empty() {
        line(
            "   These threads ran in a working copy. Create the ones that are missing:".to_owned(),
        );
        copies.into_iter().for_each(&mut line);
    }
    line("3. In T3 add the projects, then Settings, Projects, \"Import projects and their threads\".".to_owned());
    line(
        "   T3 imports only sessions whose files changed within 30 days, so do it soon.".to_owned(),
    );
    line(
        "   Imported threads run with full access: set the mode before you go on in one."
            .to_owned(),
    );
    line("4. T3 takes titles from the sessions. The old titles were:".to_owned());
    for thread in manifest
        .projects
        .iter()
        .flat_map(|project| &project.threads)
    {
        for session in &thread.sessions {
            let archived = if thread.archived { " (archived)" } else { "" };
            let agent = session.agent.name();
            line(format!(
                "   {agent} {}  {}{archived}",
                session.id,
                shown(&thread.title)
            ));
        }
    }
    if !manifest.missing.is_empty() {
        line("Not in this copy:".to_owned());
        for missing in &manifest.missing {
            line(format!("   {}", shown(missing)));
        }
    }
    text
}

fn worktrees(manifest: &Manifest) -> Vec<String> {
    let mut commands = BTreeMap::<PathBuf, String>::new();
    for project in &manifest.projects {
        for thread in &project.threads {
            let Some(place) = &thread.worktree else {
                continue;
            };
            let path = quoted(&shown(&place.display().to_string()));
            let folder = quoted(&shown(&project.folder.display().to_string()));
            let branch = thread.branch.as_deref().map_or_else(
                || format!("--detach {path}"),
                |branch| format!("{path} {}", quoted(&shown(branch))),
            );
            let command = format!("   git -C {folder} worktree add {branch}");
            commands.insert(place.clone(), command);
        }
    }
    commands.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{append, seal};
    use crate::catalog::{Agent, Project, Session, Thread};

    fn entry(name: &str, text: &str) -> Entry {
        Entry {
            name: name.to_owned(),
            size: text.len() as u64,
            sha256: Hashing::new(text.as_bytes()).finish().expect("digest"),
            modified: 0,
        }
    }

    fn manifest(files: Vec<Entry>) -> Manifest {
        Manifest {
            version: VERSION,
            created: 0,
            projects: Vec::new(),
            files,
            missing: Vec::new(),
        }
    }

    fn unpacked(list: &Manifest, files: &[(&str, &str)]) -> anyhow::Result<Vec<PathBuf>> {
        let directory = tempfile::tempdir()?;
        let copy = directory.path().join("copy.age");
        let key = PrivateKey::generate();
        seal(&key.public(), &copy, |archive| {
            let text = serde_json::to_vec(list)?;
            append(archive, MANIFEST, text.len() as u64, 0, text.as_slice())?;
            for (name, text) in files {
                let mut header = tar::Header::new_gnu();
                header.set_size(text.len() as u64);
                header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
                header.set_cksum();
                archive.append(&header, text.as_bytes())?;
            }
            Ok(())
        })?;
        let target = directory.path().join("restored");
        let result = unpack(&copy, &key, &target);
        let mut left: Vec<_> = std::fs::read_dir(directory.path())?
            .map(|entry| entry.map(|entry| PathBuf::from(entry.file_name())))
            .collect::<Result<_, _>>()?;
        left.sort();
        if result.is_err() {
            assert_eq!(left, [PathBuf::from("copy.age")], "something stays");
        }
        result.map(|_| left)
    }

    #[test]
    fn only_exactly_what_the_list_names_is_unpacked() {
        let good = entry("claude/projects/a/b.jsonl", "text");
        let name = good.name.as_str();
        unpacked(&manifest(vec![good.clone()]), &[(name, "text")]).expect("good");
        let list = manifest(vec![good.clone()]);
        assert!(unpacked(&list, &[]).is_err(), "missing");
        assert!(unpacked(&list, &[(name, "tent")]).is_err(), "damaged");
        assert!(
            unpacked(&list, &[(name, "text"), (name, "text")]).is_err(),
            "twice"
        );
        assert!(
            unpacked(&list, &[(name, "text"), ("other", "")]).is_err(),
            "unknown"
        );
        let newer = Manifest {
            version: VERSION + 1,
            ..list
        };
        assert!(unpacked(&newer, &[(name, "text")]).is_err(), "format");
        for name in ["../outside", "/tmp/outside", "a/../../b", "./a", "a//b"] {
            let list = manifest(vec![entry(name, "text")]);
            assert!(unpacked(&list, &[(name, "text")]).is_err(), "{name}");
        }
    }

    #[test]
    fn a_folder_that_exists_is_left_alone() {
        let directory = tempfile::tempdir().expect("directory");
        let key = PrivateKey::generate();
        let error = unpack(&directory.path().join("copy"), &key, directory.path());
        assert!(
            error
                .expect_err("exists")
                .to_string()
                .contains("there already")
        );
    }

    #[test]
    fn the_instructions_can_be_pasted() {
        let directory = tempfile::tempdir().expect("directory");
        std::fs::create_dir(directory.path().join("claude")).expect("create");
        let mut list = manifest(Vec::new());
        list.projects.push(Project {
            title: "App".to_owned(),
            folder: "/work/it's app".into(),
            threads: vec![Thread {
                id: "one".to_owned(),
                title: "Fix\u{1b}[2J the build".to_owned(),
                archived: true,
                worktree: Some("/hub/worktrees/one".into()),
                branch: Some("fix; rm -rf /".to_owned()),
                sessions: vec![Session {
                    agent: Agent::Claude,
                    id: "aa-1".to_owned(),
                    files: Vec::new(),
                }],
            }],
        });
        let text = instructions(&list, directory.path(), Path::new("/Users/owner"));
        assert!(text.contains("cp -Rn"));
        assert!(!text.contains(".codex"));
        assert!(text.contains(
            r"git -C '/work/it'\''s app' worktree add '/hub/worktrees/one' 'fix; rm -rf /'"
        ));
        assert!(text.contains("claude aa-1  Fix[2J the build (archived)"));
    }
}
