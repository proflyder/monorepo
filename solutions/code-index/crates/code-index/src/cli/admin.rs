use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

use code_index_core::source::{Content, Reason, git};
use code_index_core::{Error, Segment, Source, WorkingCopy};
use rayon::prelude::*;

use super::{ProjectCommand, Rules, check_root, note, print};
use crate::failure::{Failure, Result};
use crate::home::{Home, Lock, SegmentFile, copy_key, remove_if_present};
use crate::indexer::{self, CopyState, Index, Threads, WAIT, copies, lock_path, state};
use crate::registry::{Project, ProjectId, Registry};
use crate::render::clean;

const SHOWN_PER_REASON: usize = 20;

pub(super) fn run(home: &Home, threads: Threads, command: ProjectCommand) -> Result<()> {
    match command {
        ProjectCommand::Add { path, id, rules } => add(home, &path, id, rules),
        ProjectCommand::List => list(home),
        ProjectCommand::Show { id } => show(home, threads, &id),
        ProjectCommand::Set {
            id,
            rules,
            relocate,
        } => set(home, threads, &id, rules, relocate.as_deref()),
        ProjectCommand::Refresh { id, .. } => refresh(home, threads, id.as_ref()),
        ProjectCommand::Remove { id } => remove(home, &id),
    }
}

fn main_copy(path: &Path) -> Result<WorkingCopy> {
    let place = path.display();
    let bare = || {
        Failure::usage(format!(
            "{place} belongs to a bare repository; only repositories with a main working copy can be registered"
        ))
    };
    let copy = WorkingCopy::containing(path).map_err(|error| match error {
        Error::NotGit(_) if path.join("HEAD").is_file() && path.join("objects").is_dir() => bare(),
        Error::NotGit(_) => Failure::usage(format!(
            "{place} is not inside a git working copy; pass a path inside one"
        )),
        Error::Io { source, .. } => Failure::usage(format!("{place}: {source}")),
        error => error.into(),
    })?;
    let arguments = ["config", "--type=bool", "--default=false", "core.bare"];
    let is_bare = git(&copy.common_dir, "config", &arguments)?;
    if is_bare.starts_with(b"true") {
        return Err(bare());
    }
    if copy.is_main {
        return Ok(copy);
    }
    let main = copy
        .common_dir
        .parent()
        .filter(|_| copy.common_dir.ends_with(".git"))
        .and_then(|root| WorkingCopy::containing(root).ok())
        .filter(|main| main.is_main && main.common_dir == copy.common_dir);
    main.ok_or_else(|| {
        Failure::usage(format!(
            "cannot find the main working copy of {place}; run the command with its path"
        ))
    })
}

fn checked(rules: Rules) -> Result<Rules> {
    let globs = rules.include.iter().chain(&rules.exclude);
    for glob in globs.filter(|glob| !glob.is_empty()) {
        if glob.starts_with('!') {
            return Err(Failure::usage(format!(
                "invalid glob {glob:?}: use --exclude instead of '!'"
            )));
        }
        crate::search::path_filter(glob)
            .map_err(|_| Failure::usage(format!("invalid glob {glob:?}")))?;
    }
    Ok(rules)
}

fn without_empty(globs: Vec<String>) -> Vec<String> {
    globs.into_iter().filter(|glob| !glob.is_empty()).collect()
}

fn add(home: &Home, path: &Path, id: Option<ProjectId>, rules: Rules) -> Result<()> {
    let rules = checked(rules)?;
    let copy = main_copy(path)?;
    if copy.root.to_str().is_none() || copy.common_dir.to_str().is_none() {
        return Err(Failure::usage("the path of the project is not valid UTF-8"));
    }
    let root = copy.root.display();
    let (id, is_new) = Registry::update(home, |registry| {
        if let Some((known, _)) = registry.owner_of(&copy.common_dir) {
            return Ok((known.clone(), false));
        }
        let id = id.map_or_else(|| ProjectId::from_root(&copy.root), Ok)?;
        if let Some(other) = registry.projects.get(&id) {
            return Err(Failure::usage(format!(
                "id {id} is taken by {}; choose another with --id",
                other.root.display()
            )));
        }
        let project = Project {
            root: copy.root.clone(),
            common_dir: copy.common_dir.clone(),
            include: without_empty(rules.include),
            exclude: without_empty(rules.exclude),
        };
        registry.projects.insert(id.clone(), project);
        Ok((id, true))
    })?;
    print(&clean_lines(&if is_new {
        format!("Registered {root} as {id}. The first search builds the index.\n")
    } else {
        format!(
            "{root} is already registered as {id}; nothing changed. Use project set to change it.\n"
        )
    }))
}

fn clean_lines(text: &str) -> String {
    text.lines().map(|line| clean(line) + "\n").collect()
}

fn list(home: &Home) -> Result<()> {
    let registry = Registry::load(home)?;
    if registry.projects.is_empty() {
        return print("No projects are registered.\n");
    }
    let mut output = String::new();
    for (id, project) in &registry.projects {
        let dir = home.project(id)?;
        let files = SegmentFile::list(&dir).map_err(Failure::io(&dir))?;
        let bytes: u64 = files.iter().map(SegmentFile::bytes).sum();
        let state = describe(&state(&project.root, &project.common_dir));
        let _ = writeln!(
            output,
            "{id}  {}  {state}, indexes {}",
            project.root.display(),
            megabytes(bytes)
        );
    }
    print(&clean_lines(&output))
}

pub(super) const fn describe(state: &CopyState) -> &'static str {
    match state {
        CopyState::Present => "present",
        CopyState::Missing => "missing (moved, deleted or not mounted)",
        CopyState::Foreign => "another repository or none",
    }
}

pub(super) fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

fn show(home: &Home, threads: Threads, id: &ProjectId) -> Result<()> {
    let registry = Registry::load(home)?;
    let project = registry.get(id)?;
    let globs = |globs: &[String]| {
        if globs.is_empty() {
            "none".to_owned()
        } else {
            globs.join(" ")
        }
    };
    let mut output = format!(
        "id: {id}\nroot: {}\ngit directory: {}\ninclude: {}\nexclude: {}\n\nWorking copies:\n",
        project.root.display(),
        project.common_dir.display(),
        globs(&project.include),
        globs(&project.exclude)
    );
    let dir = home.project(id)?;
    let files = SegmentFile::list(&dir).map_err(Failure::io(&dir))?;
    let roots = copies(project).unwrap_or_else(|_| vec![project.root.clone()]);
    for root in roots {
        let key = copy_key(&root);
        let newest = files
            .iter()
            .find(|file| file.copy == key && file.is_own_version());
        let index = newest.map_or_else(
            || "no index yet".to_owned(),
            |file| match Segment::open(&file.path) {
                Ok(segment) => format!(
                    "index {} files, {}",
                    segment.file_count(),
                    megabytes(file.bytes())
                ),
                Err(error) => format!("index unusable: {error}"),
            },
        );
        let state = describe(&state(&root, &project.common_dir));
        let _ = writeln!(output, "  {}  {state}, {index}", root.display());
    }
    if state(&project.root, &project.common_dir) == CopyState::Present {
        let source = Source::open(&project.root, &indexer::options(project))?;
        let excluded = threads.search_pool()?.install(|| excluded(&source))?;
        output.push_str("\nLeft out in the main working copy:\n");
        if excluded.is_empty() {
            output.push_str("  nothing\n");
        }
        for (reason, paths) in excluded {
            let _ = writeln!(output, "  {reason}: {}", paths.len());
            for path in paths.iter().take(SHOWN_PER_REASON) {
                let _ = writeln!(output, "    {}", clean(path));
            }
            if paths.len() > SHOWN_PER_REASON {
                let _ = writeln!(output, "    and {} more", paths.len() - SHOWN_PER_REASON);
            }
        }
    }
    print(&clean_lines(&output))
}

fn excluded(source: &Source) -> Result<BTreeMap<&'static str, Vec<String>>> {
    let listing = source.list()?;
    let by_content: Vec<Option<(&'static str, String)>> = listing
        .files
        .into_par_iter()
        .map_init(Vec::new, |text, path| {
            let reason = match source.content(&path, text)? {
                Some(Content::Binary) => "binary file",
                Some(Content::TooLarge) => "larger than 400 KB",
                Some(Content::PrivateKey) => "private key inside",
                Some(Content::Unreadable) => "cannot be read",
                Some(Content::Text) | None => return Ok(None),
            };
            Ok(Some((reason, path)))
        })
        .collect::<code_index_core::Result<_>>()?;
    let by_name = listing.excluded.into_iter().map(|file| {
        let reason = match file.reason {
            Reason::RootSecrets => "secrets directory",
            Reason::SecretName => "name of a secret file",
            Reason::Rule => "include and exclude rules",
            Reason::NotUnicode => "name is not UTF-8",
        };
        (reason, file.path)
    });
    let mut groups: BTreeMap<_, Vec<String>> = BTreeMap::new();
    for (reason, path) in by_name.chain(by_content.into_iter().flatten()) {
        groups.entry(reason).or_default().push(path);
    }
    Ok(groups)
}

fn set(
    home: &Home,
    threads: Threads,
    id: &ProjectId,
    rules: Rules,
    relocate: Option<&Path>,
) -> Result<()> {
    if rules.include.is_empty() && rules.exclude.is_empty() && relocate.is_none() {
        return Err(Failure::usage(
            "nothing to change; pass --include, --exclude or --relocate",
        ));
    }
    let rules = checked(rules)?;
    let moved = relocate.map(main_copy).transpose()?;
    Registry::load(home)?.get(id)?;
    let dir = home.project(id)?;
    let lock = Lock::take(&lock_path(&dir), WAIT)?;
    let project = Registry::update(home, |registry| {
        if let Some(copy) = &moved
            && let Some((other, _)) = registry.owner_of(&copy.common_dir)
            && other != id
        {
            return Err(Failure::usage(format!(
                "{} is already registered as {other}",
                copy.root.display()
            )));
        }
        let project = registry.get_mut(id)?;
        if let Some(copy) = moved {
            project.root = copy.root;
            project.common_dir = copy.common_dir;
        }
        if !rules.include.is_empty() {
            project.include = without_empty(rules.include);
        }
        if !rules.exclude.is_empty() {
            project.exclude = without_empty(rules.exclude);
        }
        Ok(project.clone())
    })?;
    if relocate.is_some() {
        let known: Vec<String> = copies(&project)
            .map_err(Failure::io(&project.common_dir))?
            .iter()
            .map(|root| copy_key(root))
            .collect();
        for file in SegmentFile::list(&dir).map_err(Failure::io(&dir))? {
            if !known.contains(&file.copy) {
                remove_if_present(&file.path).map_err(Failure::io(&file.path))?;
            }
        }
    }
    let rebuilt = rebuild(home, threads, id, &project, &lock, false)?;
    print(&format!("Changed {id}. Indexes rebuilt: {rebuilt}.\n"))
}

fn rebuild(
    home: &Home,
    threads: Threads,
    id: &ProjectId,
    project: &Project,
    lock: &Lock,
    has_main: bool,
) -> Result<usize> {
    check_root(id, project)?;
    let mut rebuilt = 0;
    for root in copies(project).map_err(Failure::io(&project.common_dir))? {
        let is_main = root == project.root;
        let index = Index::new(home, id, project, root, threads)?;
        if index.segments()?.is_empty() && !(is_main && has_main) {
            continue;
        }
        if state(&index.root, &project.common_dir) == CopyState::Present {
            index.refresh_locked(lock)?;
            rebuilt += 1;
        } else {
            note(&format!(
                "note: skipped the missing working copy {}",
                index.root.display()
            ));
        }
    }
    Ok(rebuilt)
}

fn refresh(home: &Home, threads: Threads, id: Option<&ProjectId>) -> Result<()> {
    let registry = Registry::load(home)?;
    let ids: Vec<ProjectId> = match id {
        Some(id) => vec![id.clone()],
        None => registry.projects.keys().cloned().collect(),
    };
    let mut failures = Vec::new();
    for id in &ids {
        let result = registry.get(id).and_then(|_| {
            let lock = Lock::take(&lock_path(&home.project(id)?), WAIT)?;
            let current = Registry::load(home)?;
            rebuild(home, threads, id, current.get(id)?, &lock, true)
        });
        match result {
            Ok(count) => print(&format!("{id}: indexes rebuilt: {count}\n"))?,
            Err(failure) if ids.len() == 1 => return Err(failure),
            Err(failure) => failures.push(format!("{id}: {}", failure.message)),
        }
    }
    if failures.is_empty() {
        return Ok(());
    }
    for failure in &failures {
        note(failure);
    }
    Err(Failure::failed(format!(
        "{} of {} projects were not refreshed",
        failures.len(),
        ids.len()
    )))
}

fn remove(home: &Home, id: &ProjectId) -> Result<()> {
    Registry::load(home)?.get(id)?;
    let dir = home.project(id)?;
    let _lock = Lock::take(&lock_path(&dir), WAIT)?;
    let project = Registry::update(home, |registry| {
        let project = registry.get(id)?.clone();
        registry.projects.remove(id);
        Ok(project)
    })?;
    for file in SegmentFile::list(&dir).map_err(Failure::io(&dir))? {
        remove_if_present(&file.path).map_err(Failure::io(&file.path))?;
    }
    print(&clean_lines(&format!(
        "Removed {id} and its indexes. {} was not touched.\n",
        project.root.display()
    )))
}
