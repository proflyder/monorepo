use agent_names::{AgentNames, NotOffered, Offer, Project, PromptTooLong, Refusal, Wish};
use agent_work::{AgentChoice, StartWork};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnAction {
    pub project: String,
    pub work: StartWork,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveError {
    TargetNotFound,
    TargetAmbiguous,
    ModelNotFound,
    EffortNotSupported,
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::TargetNotFound => "target not found",
            Self::TargetAmbiguous => "target ambiguous",
            Self::ModelNotFound => "model not found",
            Self::EffortNotSupported => "reasoning level not supported",
        })
    }
}

impl std::error::Error for ResolveError {}

fn unresolved(refusal: &Refusal) -> ResolveError {
    if refusal.ambiguous {
        ResolveError::TargetAmbiguous
    } else {
        ResolveError::TargetNotFound
    }
}

#[derive(Debug, Clone, Default)]
pub struct Resolver {
    names: AgentNames,
}

impl Resolver {
    pub fn load(path: &str) -> Result<Self, String> {
        let data = std::fs::read(path).map_err(|error| format!("agent names: {error}"))?;
        Self::parse(&data)
    }

    pub fn parse(data: &[u8]) -> Result<Self, String> {
        let names = AgentNames::parse(data)?;
        Ok(Self { names })
    }

    pub fn worker_prompt(&self, task: &str) -> Result<String, PromptTooLong> {
        self.names.worker_prompt(task)
    }

    pub fn target<'a>(
        &self,
        targets: &'a [agent_work::Target],
        spoken: &str,
    ) -> Result<&'a agent_work::Target, ResolveError> {
        let live: Vec<Project<'_>> = targets
            .iter()
            .map(|target| Project {
                id: &target.id,
                name: &target.name,
            })
            .collect();
        let index = self
            .names
            .project(&live, spoken)
            .map_err(|refusal| unresolved(&refusal))?;
        targets.get(index).ok_or(ResolveError::TargetNotFound)
    }

    pub fn agent(
        &self,
        target: &agent_work::Target,
        model: &str,
        effort: &str,
    ) -> Result<AgentChoice, ResolveError> {
        let said = |word: &'_ str| !word.trim().is_empty();
        let wish = Wish {
            provider: None,
            model: Some(model).filter(|word| said(word)),
            effort: Some(effort).filter(|word| said(word)),
        };
        let offers: Vec<Offer<'_>> = target
            .agents
            .iter()
            .map(|agent| Offer {
                provider: &agent.provider,
                model: &agent.model,
                efforts: &agent.efforts,
            })
            .collect();
        let chosen = self
            .names
            .choice(&offers, wish)
            .map_err(|error| match error {
                NotOffered::Agent => ResolveError::ModelNotFound,
                NotOffered::Effort => ResolveError::EffortNotSupported,
            })?;
        Ok(
            chosen.map_or_else(AgentChoice::default, |chosen| AgentChoice {
                provider: Some(chosen.provider),
                model: Some(chosen.model),
                effort: chosen.effort,
                machine: None,
            }),
        )
    }
}
