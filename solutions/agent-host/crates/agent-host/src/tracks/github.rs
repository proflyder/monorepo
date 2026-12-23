use std::sync::PoisonError;
use std::time::Duration;

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Track, TrackStatus, Tracks, text};
use crate::telegram::fill;

pub const DEFAULT_API_URL: &str = "https://api.github.com";
const CONCURRENCY: usize = 4;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const REVIEW_PAGE_SIZE: usize = 100;
const MAX_REVIEW_PAGES: usize = 5;
const MAX_ERRORS_SHOWN: usize = 10;
const SOURCE_PREFIX: &str = "github:";

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GithubConfig {
    pub owner_login: String,
    pub token_env: String,
    #[serde(default = "default_api_url")]
    pub api_url: String,
}

fn default_api_url() -> String {
    DEFAULT_API_URL.to_owned()
}

impl GithubConfig {
    pub fn check(&self) -> Result<(), String> {
        if self.owner_login.trim().is_empty() {
            return Err("tracks.github.owner_login must not be empty".into());
        }
        let valid_env = self
            .token_env
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_uppercase() || first == '_')
            && self
                .token_env
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if !valid_env {
            return Err("tracks.github.token_env must be an environment variable name".into());
        }
        if !(self.api_url.starts_with("https://") || self.api_url.starts_with("http://")) {
            return Err("tracks.github.api_url must be an http(s) URL".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRef {
    pub owner: String,
    pub repo: String,
    pub number: u64,
}

impl PullRef {
    #[must_use]
    pub fn parse(source: &str) -> Option<Self> {
        let rest = source.strip_prefix(SOURCE_PREFIX)?;
        let (path, number) = rest.split_once('#')?;
        let (owner, repo) = path.split_once('/')?;
        let number = number.parse().ok().filter(|number| *number > 0)?;
        let valid = |part: &str| {
            part.chars().any(|c| c != '.')
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        (valid(owner) && valid(repo)).then(|| Self {
            owner: owner.to_owned(),
            repo: repo.to_owned(),
            number,
        })
    }

    fn key(&self) -> String {
        format!(
            "{SOURCE_PREFIX}{}/{}#{}",
            self.owner, self.repo, self.number
        )
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Pull {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub merged: bool,
    #[serde(default)]
    pub merged_at: Option<String>,
    #[serde(default)]
    pub head: Head,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Head {
    #[serde(default)]
    pub sha: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Review {
    #[serde(default)]
    pub user: Option<User>,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub commit_id: Option<String>,
    #[serde(default)]
    pub submitted_at: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct User {
    #[serde(default)]
    pub login: String,
}

fn day(timestamp: Option<&str>) -> String {
    timestamp
        .and_then(|value| value.parse::<jiff::Timestamp>().ok())
        .map(|value| value.strftime("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

fn needs_reviews(pull: &Pull, status: TrackStatus) -> bool {
    pull.state == "open" && !pull.merged && status == TrackStatus::WaitingMe
}

#[must_use]
pub fn decide(pull: &Pull, reviews: &[Review], owner: &str, status: TrackStatus) -> Option<String> {
    if pull.merged {
        return Some(fill(
            text::GITHUB_MERGED_NOTE,
            &[("date", &day(pull.merged_at.as_deref()))],
        ));
    }
    if pull.state == "closed" {
        return Some(text::GITHUB_CLOSED_NOTE.to_owned());
    }
    if !needs_reviews(pull, status) {
        return None;
    }
    let head = pull.head.sha.trim();
    reviews
        .iter()
        .filter(|review| {
            review
                .user
                .as_ref()
                .is_some_and(|user| user.login.eq_ignore_ascii_case(owner.trim()))
        })
        .filter(|review| match review.state.as_str() {
            "APPROVED" | "CHANGES_REQUESTED" => true,
            "COMMENTED" => {
                !head.is_empty() && review.commit_id.as_deref().map(str::trim) == Some(head)
            }
            _ => false,
        })
        .filter_map(|review| review.submitted_at.as_deref())
        .max()
        .map(|submitted| {
            fill(
                text::GITHUB_REVIEWED_NOTE,
                &[("date", &day(Some(submitted)))],
            )
        })
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ResolverRun {
    pub at: i64,
    pub checked: usize,
    pub closed: usize,
    pub errors: usize,
    pub error_lines: Vec<String>,
}

enum Verdict {
    Missing,
    Open,
    Finished(String),
}

struct Client<'a> {
    http: reqwest::Client,
    api: String,
    token: &'a str,
}

impl Client<'_> {
    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<Option<T>, String> {
        let response = self
            .http
            .get(format!("{}{path}", self.api))
            .bearer_auth(self.token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("User-Agent", "agent-host")
            .send()
            .await
            .map_err(|error| error.without_url().to_string())?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(format!("HTTP {}", status.as_u16()));
        }
        let body = response
            .text()
            .await
            .map_err(|error| error.without_url().to_string())?;
        serde_json::from_str(&body)
            .map(Some)
            .map_err(|error| format!("bad JSON: {error}"))
    }

    async fn pull(&self, pull: &PullRef) -> Result<Option<Pull>, String> {
        self.get(&format!(
            "/repos/{}/{}/pulls/{}",
            pull.owner, pull.repo, pull.number
        ))
        .await
    }

    async fn reviews(&self, pull: &PullRef) -> Result<Vec<Review>, String> {
        let mut all = Vec::new();
        for page in 1..=MAX_REVIEW_PAGES {
            let batch: Vec<Review> = self
                .get(&format!(
                    "/repos/{}/{}/pulls/{}/reviews?per_page={REVIEW_PAGE_SIZE}&page={page}",
                    pull.owner, pull.repo, pull.number
                ))
                .await?
                .unwrap_or_default();
            let last = batch.len() < REVIEW_PAGE_SIZE;
            all.extend(batch);
            if last {
                break;
            }
        }
        Ok(all)
    }

    async fn verdict(
        &self,
        pull: &PullRef,
        status: TrackStatus,
        owner: &str,
    ) -> Result<Verdict, String> {
        let Some(found) = self.pull(pull).await? else {
            return Ok(Verdict::Missing);
        };
        let reviews = if needs_reviews(&found, status) {
            self.reviews(pull).await?
        } else {
            Vec::new()
        };
        Ok(decide(&found, &reviews, owner, status).map_or(Verdict::Open, Verdict::Finished))
    }
}

fn http_client(api: &str) -> Result<reqwest::Client, String> {
    let builder = if api.starts_with("https://") {
        home_tls::public_https_client().map_err(|error| error.to_string())?
    } else {
        home_tls::install_crypto_provider();
        reqwest::Client::builder()
    };
    builder
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| error.without_url().to_string())
}

fn log(event: &str, mut fields: serde_json::Value) {
    if let Some(map) = fields.as_object_mut() {
        map.insert("event".to_owned(), json!(event));
    }
    eprintln!("{fields}");
}

fn tracked_pulls(tracks: Vec<Track>) -> Vec<(Track, Vec<PullRef>)> {
    tracks
        .into_iter()
        .filter(|track| TrackStatus::OPEN.contains(&track.status))
        .map(|track| {
            let pulls = track
                .sources
                .iter()
                .filter_map(|source| PullRef::parse(source))
                .collect::<Vec<_>>();
            (track, pulls)
        })
        .filter(|(_, pulls)| !pulls.is_empty())
        .collect()
}

impl Tracks {
    fn github_token(&self, config: &GithubConfig) -> Option<String> {
        self.host
            .config
            .process()
            .and_then(|process| process.secret_env.0.get(&config.token_env).cloned())
            .or_else(|| std::env::var(&config.token_env).ok())
            .map(|token| token.trim().to_owned())
            .filter(|token| !token.is_empty())
    }

    pub async fn resolve_github(&self) -> Option<ResolverRun> {
        let config = self.host.config.tracks.as_ref()?.github.clone()?;
        let _running = self.resolving.lock().await;
        let mut run = ResolverRun {
            at: self.now(),
            ..ResolverRun::default()
        };
        let mut errors = Vec::new();
        match (self.github_token(&config), http_client(&config.api_url)) {
            (None, _) => errors.push(format!("{} is not set", config.token_env)),
            (_, Err(error)) => errors.push(error),
            (Some(token), Ok(http)) => {
                let client = Client {
                    http,
                    api: config.api_url.trim_end_matches('/').to_owned(),
                    token: &token,
                };
                let pulls = tracked_pulls(self.store.list(false).unwrap_or_default());
                run.checked = pulls.len();
                let owner = config.owner_login.as_str();
                let client = &client;
                let verdicts: Vec<_> = futures::stream::iter(pulls)
                    .map(|(track, pulls)| async move {
                        let mut verdicts = Vec::new();
                        for pull in &pulls {
                            let verdict = client.verdict(pull, track.status, owner).await;
                            verdicts.push((pull.key(), verdict));
                        }
                        (track, verdicts)
                    })
                    .buffer_unordered(CONCURRENCY)
                    .collect()
                    .await;
                for (track, verdicts) in verdicts {
                    let mut finished = Vec::new();
                    let mut open = false;
                    for (source, verdict) in verdicts {
                        match verdict {
                            Ok(Verdict::Finished(note)) => finished.push((source, note)),
                            Ok(Verdict::Open) => open = true,
                            Ok(Verdict::Missing) => {}
                            Err(error) => {
                                open = true;
                                log(
                                    "track_github_error",
                                    json!({ "track": track.id, "source": source, "error": error }),
                                );
                                errors.push(format!("{source}: {error}"));
                            }
                        }
                    }
                    if let Some((source, note)) = finished.last().filter(|_| !open)
                        && self.close_resolved(&track, source, note).await
                    {
                        run.closed += 1;
                    }
                }
            }
        }
        run.errors = errors.len();
        errors.truncate(MAX_ERRORS_SHOWN);
        run.error_lines = errors;
        log(
            "track_github_resolved",
            json!({ "checked": run.checked, "closed": run.closed, "errors": run.errors }),
        );
        *self
            .github_run
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(run.clone());
        Some(run)
    }

    async fn close_resolved(&self, track: &Track, source: &str, note: &str) -> bool {
        let still_open = self
            .store
            .get(&track.id)
            .is_ok_and(|current| TrackStatus::OPEN.contains(&current.status));
        if !still_open {
            return false;
        }
        match self.store.close(&track.id, Some(note), self.now()) {
            Ok(closed) => {
                log(
                    "track_github_closed",
                    json!({ "track": track.id, "source": source, "note": note }),
                );
                self.show(&closed, None).await;
                true
            }
            Err(error) => {
                log(
                    "track_github_error",
                    json!({ "track": track.id, "source": source, "error": error.to_string() }),
                );
                false
            }
        }
    }

    #[must_use]
    pub fn status(&self) -> serde_json::Value {
        let run = self
            .github_run
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        json!({
            "github": {
                "configured": self.host.config.tracks.as_ref().is_some_and(|tracks| tracks.github.is_some()),
                "last_run": run,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn review(login: &str, state: &str, commit: &str, at: &str) -> Review {
        Review {
            user: Some(User {
                login: login.to_owned(),
            }),
            state: state.to_owned(),
            commit_id: Some(commit.to_owned()),
            submitted_at: Some(at.to_owned()),
        }
    }

    fn open_pull(head: &str) -> Pull {
        Pull {
            state: "open".to_owned(),
            head: Head {
                sha: head.to_owned(),
            },
            ..Pull::default()
        }
    }

    #[test]
    fn parses_github_source_keys() {
        assert_eq!(
            PullRef::parse("github:example/repo#17"),
            Some(PullRef {
                owner: "example".into(),
                repo: "repo".into(),
                number: 17
            })
        );
        assert_eq!(PullRef::parse("jira:ABC-1"), None);
        assert_eq!(PullRef::parse("github:example/repo#0"), None);
        assert_eq!(PullRef::parse("github:ex/../x#1"), None);
    }

    #[test]
    fn owner_reviews_close_only_waiting_me_tracks() {
        let pull = open_pull("b");
        let approved = [review("Owner", "APPROVED", "a", "2026-01-02T10:00:00Z")];
        assert_eq!(
            decide(&pull, &approved, "owner", TrackStatus::WaitingMe).as_deref(),
            Some("ревью оставлено 2026-01-02")
        );
        assert_eq!(
            decide(&pull, &approved, "owner", TrackStatus::WaitingOthers),
            None
        );
        let stale_comment = [review("owner", "COMMENTED", "a", "2026-01-02T10:00:00Z")];
        assert_eq!(
            decide(&pull, &stale_comment, "owner", TrackStatus::WaitingMe),
            None
        );
        let fresh_comment = [review("owner", "COMMENTED", "b", "2026-01-03T10:00:00Z")];
        assert!(decide(&pull, &fresh_comment, "owner", TrackStatus::WaitingMe).is_some());
        let dismissed = [review("owner", "DISMISSED", "b", "2026-01-03T10:00:00Z")];
        assert_eq!(
            decide(&pull, &dismissed, "owner", TrackStatus::WaitingMe),
            None
        );
    }
}
