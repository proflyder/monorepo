mod admin;
mod checks;

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use code_index_core::{Error, Query, Segment, Source, WorkingCopy};

use crate::answer::{self, Answer};
use crate::context;
use crate::failure::{FAILED, Failure, Result};
use crate::home::Home;
use crate::indexer::{self, CopyState, Index, REBUILD_COMMAND, Threads, Work};
use crate::registry::{Project, ProjectId, Registry};
use crate::render;
use crate::search::{Request, Results, path_filter, search};
use crate::show;

const MAX_LIMIT: u16 = 100;
const NO_WORDS: &str = "the query has no words of 2 to 40 letters or digits; use rg for symbols";
const EXIT_CODES: &str = "Exit codes:
  0  success, also when nothing was found
  2  wrong arguments
  3  the repository or project is not registered
  4  failure

Data lives in $CODE_INDEX_HOME, $XDG_DATA_HOME/code-index or ~/.local/share/code-index.";

const VERSION: &str = match option_env!("CODE_INDEX_VERSION") {
    Some(release) => release,
    None => env!("CARGO_PKG_VERSION"),
};

#[derive(Parser)]
#[command(
    name = "code-index",
    version = VERSION,
    about = "Find code by meaning-bearing words in registered git projects",
    after_help = EXIT_CODES,
    disable_help_subcommand = true,
    arg_required_else_help = true
)]
struct Cli {
    #[arg(
        long,
        global = true,
        env = "CODE_INDEX_THREADS",
        value_name = "N",
        value_parser = clap::value_parser!(u16).range(1..),
        help = "Upper limit for threads (default: 8 to build, 4 to search)"
    )]
    threads: Option<u16>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(
        about = "Search the current working copy",
        long_about = "Search the current working copy and print path:line with the matching line, \
best files first, then up to 2 tests and up to 3 documents (more of both with --path). Paths start at the root of the \
working copy. Edited, new and deleted files are taken into account. Output is limited to 4 KB.",
        after_help = "Examples:
  code-index search expired lease returned to queue
  code-index search retry backoff --path 'solutions/scheduler/**' --limit 5
  code-index search wake word --project my-project --json"
    )]
    Search(SearchArgs),
    #[command(
        about = "Print the code that answers one to four queries, with what it uses and who uses it",
        long_about = "Print the best functions and types for one to four quoted queries in full, with \
line numbers, the outline of their files, where used names are defined and who uses the shown ones. \
Each query should cover a different part of the question. Output is limited to 21,000 bytes.",
        after_help = "Examples:
  code-index context \"claim expired lease\" \"retry backoff limit\"
  code-index context \"wake word threshold\" --path 'projects/station/**'"
    )]
    Context(ContextArgs),
    #[command(
        about = "Print definitions, line ranges or file outlines, many in one call",
        long_about = "Print definitions, line ranges or files, many in one call. A file over 220 \
lines is printed as an outline. Paths are relative to the root of the working copy or to the current \
directory. Output is limited to 21,000 bytes; what did not fit is listed as the next command.",
        after_help = "Examples:
  code-index show claim_due store.rs:Lease src/api.rs:40-90
  code-index show src/api.rs:120 src/store.rs"
    )]
    Show(ShowArgs),
    #[command(subcommand, about = "Register, inspect and change projects")]
    Project(ProjectCommand),
    #[command(
        about = "Delete indexes of worktrees git no longer knows and of removed projects",
        long_about = "Delete indexes of worktrees git no longer knows and of removed projects. A \
missing root is only reported: the disk may be unmounted.",
        after_help = "Example:\n  code-index prune --dry-run"
    )]
    Prune {
        #[arg(long, help = "Show what would be deleted and delete nothing")]
        dry_run: bool,
    },
    #[command(
        about = "Check the data directory, the registry, git and every index",
        after_help = "Example:\n  code-index doctor"
    )]
    Doctor,
    #[command(name = REBUILD_COMMAND, hide = true)]
    Rebuild {
        id: ProjectId,
        root: PathBuf,
        known: u64,
    },
}

#[derive(Args)]
struct SearchArgs {
    #[arg(required = true, value_name = "WORDS", help = "Words to look for")]
    words: Vec<String>,
    #[arg(
        long,
        value_name = "ID",
        help = "Search this project from any directory (its main working copy unless you are in another)"
    )]
    project: Option<ProjectId>,
    #[arg(
        long,
        value_name = "GLOB",
        help = "Only paths matching this .gitignore-style glob, for example 'src/**' or '*.rs'"
    )]
    path: Option<String>,
    #[arg(
        long,
        value_name = "N",
        default_value_t = 10,
        value_parser = clap::value_parser!(u16).range(1..=i64::from(MAX_LIMIT)),
        help = "Code files to show; with --path also the most tests and the most documents"
    )]
    limit: u16,
    #[arg(long, help = "Print one JSON object instead of text")]
    json: bool,
}

#[derive(Args)]
struct ContextArgs {
    #[arg(
        required = true,
        value_name = "QUERY",
        help = "Quoted queries of 3 to 8 words the code itself would use"
    )]
    queries: Vec<String>,
    #[arg(
        long,
        value_name = "ID",
        help = "Use this project from any directory (its main working copy unless you are in another)"
    )]
    project: Option<ProjectId>,
    #[arg(
        long,
        value_name = "GLOB",
        help = "Only paths matching this .gitignore-style glob, for example 'src/**' or '*.rs'"
    )]
    path: Option<String>,
    #[arg(long, help = "Print one JSON object instead of text")]
    json: bool,
}

#[derive(Args)]
struct ShowArgs {
    #[arg(
        required = true,
        value_name = "PLACE",
        help = "name, path:name, path:from-to, path:line (the definition around it) or path"
    )]
    places: Vec<String>,
    #[arg(
        long,
        value_name = "ID",
        help = "Use this project from any directory (its main working copy unless you are in another)"
    )]
    project: Option<ProjectId>,
}

#[derive(Args)]
struct Rules {
    #[arg(
        long,
        value_name = "GLOB",
        help = "Index only matching paths; repeat for more globs"
    )]
    include: Vec<String>,
    #[arg(
        long,
        value_name = "GLOB",
        help = "Never index matching paths; repeat for more globs"
    )]
    exclude: Vec<String>,
}

#[derive(Subcommand)]
enum ProjectCommand {
    #[command(
        about = "Register the git project that contains a path",
        long_about = "Register the git project that contains a path. A subdirectory or a linked \
worktree registers the whole project. Adding a registered project again changes nothing.",
        after_help = "Example:\n  code-index project add ~/src/shop --id shop --exclude 'vendor/**'"
    )]
    Add {
        #[arg(default_value = ".", help = "Any path inside the project")]
        path: PathBuf,
        #[arg(
            long,
            help = "Name of the project: a-z, 0-9 and '-', up to 40 characters (default: directory name)"
        )]
        id: Option<ProjectId>,
        #[command(flatten)]
        rules: Rules,
    },
    #[command(
        about = "List registered projects",
        after_help = "Example:\n  code-index project list"
    )]
    List,
    #[command(
        about = "Show settings, working copies, indexes and files left out",
        after_help = "Example:\n  code-index project show shop"
    )]
    Show { id: ProjectId },
    #[command(
        about = "Change the rules or the place of a project",
        long_about = "Change the rules or the place of a project. --include and --exclude replace the \
whole list; an empty value clears it. Existing indexes are rebuilt with the new rules.",
        after_help = "Examples:
  code-index project set shop --exclude 'vendor/**' --exclude '*.snap'
  code-index project set shop --include ''
  code-index project set shop --relocate ~/work/shop"
    )]
    Set {
        id: ProjectId,
        #[command(flatten)]
        rules: Rules,
        #[arg(long, value_name = "PATH", help = "New place of a moved project")]
        relocate: Option<PathBuf>,
    },
    #[command(
        about = "Rebuild the indexes of a project now",
        after_help = "Examples:\n  code-index project refresh shop\n  code-index project refresh --all"
    )]
    Refresh {
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        id: Option<ProjectId>,
        #[arg(long, help = "Rebuild every registered project")]
        all: bool,
    },
    #[command(
        about = "Forget a project and delete its indexes; its files stay",
        after_help = "Example:\n  code-index project remove shop"
    )]
    Remove { id: ProjectId },
}

pub fn run() -> ExitCode {
    let cli = Cli::parse();
    match execute(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            failure.message.lines().for_each(note);
            ExitCode::from(failure.code)
        }
    }
}

fn execute(cli: Cli) -> Result<()> {
    let threads = Threads(cli.threads.map(usize::from));
    let home = Home::find();
    match cli.command {
        Command::Search(arguments) => run_search(&home?, threads, &arguments),
        Command::Context(arguments) => run_context(&home?, threads, &arguments),
        Command::Show(arguments) => run_show(&home?, threads, arguments),
        Command::Project(command) => admin::run(&home?, threads, command),
        Command::Prune { dry_run } => checks::prune(&home?, dry_run),
        Command::Doctor => checks::doctor(home),
        Command::Rebuild { id, root, known } => {
            let home = home?;
            let registry = Registry::load(&home)?;
            let project = registry.get(&id)?;
            Index::new(&home, &id, project, root, threads)?.rebuild_after(known)
        }
    }
}

fn run_search(home: &Home, threads: Threads, arguments: &SearchArgs) -> Result<()> {
    let request = Request {
        query: Query::new(&arguments.words.join(" ")),
        paths: arguments.path.as_deref().map(path_filter).transpose()?,
        limit: arguments.limit.into(),
    };
    if request.query.is_empty() {
        return Err(Failure::usage(NO_WORDS));
    }
    ask(
        home,
        threads,
        arguments.project.as_ref(),
        |source, segment, _| {
            let (Results { found, git_failure }, work) = search(source, segment, &request)?;
            Ok(((found, git_failure), work))
        },
        |id, root, found| {
            print(&if arguments.json {
                render::json(id.as_str(), root, found)
            } else {
                render::text(found)
            })
        },
    )
}

fn run_context(home: &Home, threads: Threads, arguments: &ContextArgs) -> Result<()> {
    let paths = arguments.path.as_deref().map(path_filter).transpose()?;
    let request = context::Request::new(&arguments.queries, paths);
    if request.is_empty() {
        return Err(Failure::usage(NO_WORDS));
    }
    ask(
        home,
        threads,
        arguments.project.as_ref(),
        |source, segment, id| {
            let print = |answer: &Answer| {
                if arguments.json {
                    answer.json(id.as_str(), source.root())
                } else if *answer == Answer::default() {
                    render::NOTHING.to_owned()
                } else {
                    answer.print()
                }
            };
            let mut budget = answer::MAX_BYTES;
            let ((mut answer, git_failure), work) =
                context::context(source, segment, &request, budget)?;
            let mut text = print(&answer);
            if text.len() > answer::MAX_BYTES {
                budget = budget * answer::MAX_BYTES / text.len() * 97 / 100;
                (answer, _) = context::context(source, segment, &request, budget)?.0;
                text = print(&answer);
            }
            while text.len() > answer::MAX_BYTES && answer.shrink() {
                text = print(&answer);
            }
            Ok(((text, git_failure), work))
        },
        |_, _, text| print(&text),
    )
}

fn run_show(home: &Home, threads: Threads, arguments: ShowArgs) -> Result<()> {
    let here = std::env::current_dir()
        .and_then(|here| here.canonicalize())
        .map_err(|error| Failure::failed(format!("no current directory: {error}")))?;
    let mut request = show::Request {
        names: arguments.places,
        root: PathBuf::new(),
        here,
    };
    ask(
        home,
        threads,
        arguments.project.as_ref(),
        |source, segment, _| {
            source.root().clone_into(&mut request.root);
            let (mut shows, work) = show::show(source, segment, &request)?;
            let git_failure = shows.git_failure.take();
            Ok(((shows, git_failure), work))
        },
        |_, _, shows| {
            if shows.text.is_empty() {
                return Err(Failure::failed(shows.notes.join("\n")));
            }
            print(&shows.text)
        },
    )
}

fn ask<T: Send>(
    home: &Home,
    threads: Threads,
    wanted: Option<&ProjectId>,
    mut question: impl FnMut(
        &Source,
        Option<&Segment>,
        &ProjectId,
    ) -> code_index_core::Result<((T, Option<String>), Work)>
    + Send,
    finish: impl FnOnce(&ProjectId, &Path, T) -> Result<()>,
) -> Result<()> {
    let registry = Registry::load(home)?;
    let (id, project, root) = choose(&registry, wanted)?;
    let source = Source::open(&root, &indexer::options(project))?;
    let index = Index::new(home, id, project, root, threads)?;
    let pool = threads.search_pool()?;
    let answer = index.ask(|segment| pool.install(|| question(&source, segment, id)))?;
    if let Some(reason) = &answer.memory_reason {
        note(&format!(
            "note: the index cannot be written ({reason}); searched in memory, which is slower"
        ));
    }
    let (value, git_failure) = answer.value;
    if let Some(reason) = git_failure {
        note(&format!(
            "warning: git failed ({reason}); searched with its last known file list, so ignored files added to git since may be missing"
        ));
    }
    finish(id, &index.root, value)?;
    if let Some(known) = answer.stale_after {
        index.rebuild_in_background(known);
    }
    Ok(())
}

fn choose<'a>(
    registry: &'a Registry,
    wanted: Option<&'a ProjectId>,
) -> Result<(&'a ProjectId, &'a Project, PathBuf)> {
    let here = std::env::current_dir()
        .map_err(|error| Failure::failed(format!("no current directory: {error}")))?;
    let copy = WorkingCopy::containing(&here);
    if let Some(id) = wanted {
        let project = registry.get(id)?;
        if let Ok(copy) = copy
            && copy.common_dir == project.common_dir
        {
            return Ok((id, project, copy.root));
        }
        check_root(id, project)?;
        return Ok((id, project, project.root.clone()));
    }
    let copy = match copy {
        Ok(copy) => copy,
        Err(Error::NotGit(_)) => {
            return Err(Failure::not_indexed(&format!(
                "{} (not a git working copy)",
                here.display()
            )));
        }
        Err(error) => return Err(error.into()),
    };
    registry.owner_of(&copy.common_dir).map_or_else(
        || Err(Failure::not_indexed(&copy.root.display().to_string())),
        |(id, project)| Ok((id, project, copy.root.clone())),
    )
}

fn check_root(id: &ProjectId, project: &Project) -> Result<()> {
    let root = project.root.display();
    match indexer::state(&project.root, &project.common_dir) {
        CopyState::Present => Ok(()),
        CopyState::Missing => Err(Failure::failed(format!(
            "{root} is missing; mount its disk, or run: code-index project set {id} --relocate <path>"
        ))),
        CopyState::Foreign => Err(Failure::failed(format!(
            "{root} is no longer the working copy registered as {id}; run: code-index project set {id} --relocate <path>"
        ))),
    }
}

fn print(text: &str) -> Result<()> {
    let mut output = std::io::stdout().lock();
    match output
        .write_all(text.as_bytes())
        .and_then(|()| output.flush())
    {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => Err(Failure {
            code: FAILED,
            message: format!("cannot write the answer: {error}"),
        }),
        _ => Ok(()),
    }
}

fn note(message: &str) {
    let message = render::clean(message);
    drop(writeln!(std::io::stderr(), "code-index: {message}"));
}
