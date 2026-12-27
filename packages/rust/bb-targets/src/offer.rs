use crate::{BbTargets, normalize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub efforts: &'a [String],
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wish<'a> {
    pub provider: Option<&'a str>,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    pub provider: String,
    pub model: String,
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotOffered {
    Agent,
    Effort,
}

impl Wish<'_> {
    fn is_empty(self) -> bool {
        self == Self::default()
    }
}

impl BbTargets {
    pub fn choice(
        &self,
        offers: &[Offer<'_>],
        wish: Wish<'_>,
    ) -> Result<Option<Chosen>, NotOffered> {
        if wish.is_empty() {
            return Ok(None);
        }
        let named = [wish.provider, wish.model];
        let mut fitting: Vec<&Offer<'_>> = offers
            .iter()
            .filter(|offer| named.iter().flatten().all(|word| self.means(word, offer)))
            .collect();
        if named == [None, None] {
            fitting.truncate(1);
        }
        let first = fitting.first().ok_or(NotOffered::Agent)?;
        let Some(spoken) = wish.effort else {
            return Ok(Some(chosen(first, None)));
        };
        let level = self.effort(spoken).unwrap_or(spoken);
        fitting
            .iter()
            .find_map(|offer| {
                let effort = offer
                    .efforts
                    .iter()
                    .find(|effort| effort.eq_ignore_ascii_case(level))?;
                Some(chosen(offer, Some(effort.clone())))
            })
            .map(Some)
            .ok_or(NotOffered::Effort)
    }

    fn means(&self, word: &str, offer: &Offer<'_>) -> bool {
        let spoken = normalize(word);
        if [offer.provider, offer.model]
            .iter()
            .any(|name| normalize(name) == spoken)
        {
            return true;
        }
        self.agent(word).is_some_and(|agent| {
            agent.model.as_deref().map_or_else(
                || normalize(&agent.provider) == normalize(offer.provider),
                |model| model == offer.model,
            )
        })
    }
}

fn chosen(offer: &Offer<'_>, effort: Option<String>) -> Chosen {
    Chosen {
        provider: offer.provider.to_owned(),
        model: offer.model.to_owned(),
        effort,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
targets:
  - {project: one, aliases: ["один"]}
agents:
  - {aliases: ["опус"], provider: runner-a, model: model-large}
  - {aliases: ["кодекс"], provider: runner-b}
  - {aliases: ["сонет"], provider: runner-a, model: model-absent}
efforts:
  low: ["быстро"]
  high: ["серьезно"]
"#;

    fn choice(wish: Wish<'_>) -> Result<Option<(String, Option<String>)>, NotOffered> {
        let names = BbTargets::parse(FILE.as_bytes()).expect("targets");
        let (low, both) = (["low".to_owned()], ["low".to_owned(), "high".to_owned()]);
        let offers = [
            Offer {
                provider: "login-a",
                model: "model-small",
                efforts: &low,
            },
            Offer {
                provider: "login-a",
                model: "model-large",
                efforts: &both,
            },
            Offer {
                provider: "runner-b",
                model: "model-other",
                efforts: &[],
            },
        ];
        let chosen = names.choice(&offers, wish)?;
        Ok(chosen.map(|chosen| (chosen.model, chosen.effort)))
    }

    fn model(name: &str) -> Wish<'_> {
        Wish {
            model: Some(name),
            ..Wish::default()
        }
    }

    #[test]
    fn nothing_said_leaves_the_choice_to_the_node() {
        assert_eq!(choice(Wish::default()), Ok(None));
    }

    #[test]
    fn spoken_and_exact_names_find_the_offer() {
        for (spoken, found) in [
            ("опусом", "model-large"),
            ("model-large", "model-large"),
            ("кодекс", "model-other"),
            ("login-a", "model-small"),
        ] {
            let chosen = choice(model(spoken));
            assert_eq!(chosen, Ok(Some((found.to_owned(), None))), "{spoken}");
        }
    }

    #[test]
    fn an_effort_alone_belongs_to_the_first_agent() {
        let effort = |spoken| Wish {
            effort: Some(spoken),
            ..Wish::default()
        };
        let low = Some(("model-small".to_owned(), Some("low".to_owned())));
        assert_eq!(choice(effort("быстро")), Ok(low));
        assert_eq!(choice(effort("серьёзно")), Err(NotOffered::Effort));
    }

    #[test]
    fn what_the_node_does_not_offer_is_refused() {
        for spoken in ["сонет", "чайник"] {
            assert_eq!(choice(model(spoken)), Err(NotOffered::Agent), "{spoken}");
        }
        let both = Wish {
            provider: Some("runner-b"),
            model: Some("опус"),
            effort: None,
        };
        assert_eq!(choice(both), Err(NotOffered::Agent));
    }
}
