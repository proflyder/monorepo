use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, bail, ensure};
use node_release::agent::{Agent, names};
use node_release::root::Root;
use node_release::system::replace_file;
use t3_adapter::account::own_account;
use t3_adapter::app::list_projects;
use t3_adapter::auth::PairingSocket;
use t3_adapter::t3::{Mode, Project, ProjectId};
use t3_adapter::tasks::{self, AllowList, Effort, Rules as _, RulesFile, Target, Workspace};

use crate::config::NodeConfig;
use crate::launch::private_directory;
use crate::layout::{ASSISTANT_DIRECTORY, PAIRING_SOCKET, TARGETS};
use crate::process::wait;

const LONGEST_ALIAS: usize = 32;

pub fn load(root: &Root) -> anyhow::Result<AllowList> {
    let path = root.path(TARGETS);
    if !path.try_exists()? {
        return Ok(AllowList::default());
    }
    RulesFile::new(path, own_account()?).read().context(
        "the targets of the assistant are damaged: correct or delete assistant/targets.json",
    )
}

pub fn save(root: &Root, list: &AllowList) -> anyhow::Result<()> {
    list.check()?;
    private_directory(&root.path(ASSISTANT_DIRECTORY))?;
    let text = serde_json::to_string_pretty(list)? + "\n";
    replace_file(&root.path(TARGETS), text.as_bytes(), 0o600, |_| Ok(()))
        .context("cannot write the targets of the assistant")
}

pub fn ensure_present(root: &Root) -> anyhow::Result<()> {
    if root.path(TARGETS).try_exists()? {
        Ok(())
    } else {
        save(root, &AllowList::default())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub agent: Agent,
    model: String,
    efforts: Vec<String>,
}

impl FromStr for Offer {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.splitn(3, ':');
        let name = parts.next().unwrap_or_default();
        let agent = Agent::ALL.into_iter().find(|agent| agent.name() == name);
        let model = parts.next().unwrap_or_default();
        if model.is_empty() {
            return Err("it looks like claude:MODEL or claude:MODEL:low,high".to_owned());
        }
        Ok(Self {
            agent: agent.ok_or_else(|| format!("the agent is one of {}", names(&Agent::ALL)))?,
            model: model.to_owned(),
            efforts: parts
                .next()
                .map(|values| values.split(',').map(str::to_owned).collect())
                .unwrap_or_default(),
        })
    }
}

impl From<&Offer> for tasks::Agent {
    fn from(offer: &Offer) -> Self {
        let option = match offer.agent {
            Agent::Claude => "effort",
            Agent::Codex => "reasoningEffort",
        };
        Self {
            provider: offer.agent.driver().to_owned(),
            model: offer.model.clone(),
            effort: (!offer.efforts.is_empty()).then(|| Effort {
                option: option.to_owned(),
                values: offer.efforts.clone(),
            }),
        }
    }
}

pub fn target(
    config: &NodeConfig,
    project: ProjectId,
    offers: &[Offer],
    mode: Mode,
    workspace: Workspace,
) -> anyhow::Result<Target> {
    for offer in offers {
        ensure!(
            config.agents.contains_key(&offer.agent),
            "{} is not among the agents of node.json",
            offer.agent
        );
    }
    Ok(Target {
        project,
        agents: offers.iter().map(Into::into).collect(),
        mode,
        workspace,
    })
}

pub fn projects(root: &Root, config: &NodeConfig) -> anyhow::Result<Vec<Project>> {
    let origin = format!("http://{}", config.origin()).parse()?;
    let pairing = PairingSocket::new(root.path(PAIRING_SOCKET), own_account()?);
    wait(list_projects(&origin, pairing)).context("T3 did not name its projects")
}

pub fn project_in(projects: Vec<Project>, folder: &Path) -> anyhow::Result<ProjectId> {
    let wanted = folder
        .canonicalize()
        .with_context(|| format!("cannot open {}", folder.display()))?;
    let is_there = |project: &Project| {
        PathBuf::from(&project.folder)
            .canonicalize()
            .is_ok_and(|path| path == wanted)
    };
    let mut found = projects.into_iter().filter(is_there);
    match (found.next(), found.next()) {
        (Some(project), None) => Ok(project.id),
        (Some(_), Some(_)) => bail!("T3 has several projects in {}", wanted.display()),
        (None, _) => bail!(
            "T3 has no project in {}: add it in the T3 app first",
            wanted.display()
        ),
    }
}

pub fn alias_of(folder: &Path) -> anyhow::Result<String> {
    let name = folder.canonicalize()?;
    let name = name.file_name().unwrap_or_default().to_string_lossy();
    let words = name
        .to_ascii_lowercase()
        .split(|letter: char| !letter.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let alias: String = words.chars().take(LONGEST_ALIAS).collect();
    ensure!(
        !alias.is_empty(),
        "the folder has no usable name: give one with --name"
    );
    Ok(alias)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::example;

    fn project(id: &str, folder: &Path) -> Project {
        Project {
            id: ProjectId::parse(id).expect("id"),
            title: "Project".to_owned(),
            folder: folder.display().to_string(),
        }
    }

    #[test]
    fn a_project_is_found_by_its_folder() {
        let directory = tempfile::tempdir().expect("directory");
        let (one, two) = (directory.path().join("one"), directory.path().join("two"));
        for folder in [&one, &two] {
            std::fs::create_dir(folder).expect("create");
        }
        let projects = vec![
            project("p-1", &one),
            project("p-2", &directory.path().join("gone")),
        ];
        let found = project_in(projects.clone(), &directory.path().join("two/../one"));
        assert_eq!(found.expect("project").as_str(), "p-1");
        assert!(project_in(projects, &two).is_err());
        let twice = vec![project("p-1", &one), project("p-2", &one)];
        assert!(project_in(twice, &one).is_err());
    }

    #[test]
    fn an_offer_names_agent_model_and_efforts() {
        let offer: Offer = "codex:gpt-x:low,high".parse().expect("offer");
        let agent = tasks::Agent::from(&offer);
        assert_eq!(
            (agent.provider.as_str(), agent.model.as_str()),
            ("codex", "gpt-x")
        );
        let effort = agent.effort.expect("effort");
        assert_eq!(
            (effort.option.as_str(), effort.values.len()),
            ("reasoningEffort", 2)
        );
        let plain: Offer = "claude:model".parse().expect("offer");
        assert!(tasks::Agent::from(&plain).effort.is_none());
        for bad in ["claude", "claude:", "cursor:m", ""] {
            assert!(bad.parse::<Offer>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_agent_the_node_does_not_have_is_refused() {
        let mut config = example();
        config.agents.remove(&Agent::Codex);
        let add = |offer: &str| {
            let offers = [offer.parse().expect("offer")];
            let id = ProjectId::parse("p-1").expect("id");
            target(&config, id, &offers, Mode::Auto, Workspace::Worktree)
        };
        assert!(add("claude:m").is_ok());
        assert!(add("codex:m").is_err());
    }

    #[test]
    fn a_target_is_called_like_its_folder() {
        let directory = tempfile::tempdir().expect("directory");
        for (folder, alias) in [("My App_2", "my-app-2"), ("--", "")] {
            let path = directory.path().join(folder);
            std::fs::create_dir(&path).expect("create");
            assert_eq!(alias_of(&path).unwrap_or_default(), alias);
        }
    }
}
