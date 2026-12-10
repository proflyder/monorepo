use super::keys;
use super::store::Track;

pub const WORKER_TITLE_CHARS: usize = 60;
const SEPARATOR: &str = " · ";
const ELLIPSIS: char = '…';
const COMMENT_WORDS: usize = 5;
const EDGE_PUNCTUATION: &[char] = &[
    ':', '-', '–', '—', '·', '|', '/', ',', ';', '.', '[', ']', '(', ')', '#',
];

struct Reference {
    shown: String,
    needles: Vec<String>,
}

#[must_use]
pub fn worker_title(track: &Track, comment: Option<&str>) -> String {
    let reference = primary_reference(track);
    let needles = reference
        .as_ref()
        .map_or_else(Vec::new, |found| found.needles.clone());
    let mut subject = strip_reference(track.title.trim(), &needles);
    if subject.is_empty() {
        subject = strip_reference(track.next_step.trim(), &needles);
    }
    let mut parts: Vec<String> = Vec::new();
    if let Some(found) = reference {
        parts.push(found.shown);
    }
    if !subject.is_empty() {
        parts.push(subject);
    }
    if let Some(gist) = comment.map(comment_gist).filter(|gist| !gist.is_empty()) {
        parts.push(gist);
    }
    if parts.is_empty() {
        parts.push(track.id.trim().to_owned());
    }
    fit(&parts.join(SEPARATOR), WORKER_TITLE_CHARS)
}

fn primary_reference(track: &Track) -> Option<Reference> {
    let pull = track.links.iter().any(|link| link.url.contains("/pull/"));
    let mut candidates: Vec<String> = track
        .sources
        .iter()
        .map(|source| keys::canonical(source))
        .collect();
    candidates.extend(keys::link_keys(&track.links));
    let mut slack = false;
    for key in &candidates {
        if let Some(issue) = key.strip_prefix("jira:") {
            return Some(Reference {
                shown: issue.to_owned(),
                needles: vec![issue.to_owned()],
            });
        }
        if let Some(item) = key.strip_prefix("github:") {
            let Some((path, number)) = item.split_once('#') else {
                continue;
            };
            let repo = path.rsplit('/').next().unwrap_or(path);
            let label = if pull || !track.links.iter().any(|link| link.url.contains("/issues/")) {
                "PR "
            } else {
                ""
            };
            return Some(Reference {
                shown: format!("{label}{repo}#{number}"),
                needles: vec![
                    format!("{path}#{number}"),
                    format!("{repo}#{number}"),
                    format!("PR #{number}"),
                    format!("#{number}"),
                ],
            });
        }
        slack |= key.starts_with("slack:");
    }
    slack.then(|| Reference {
        shown: "Slack".to_owned(),
        needles: Vec::new(),
    })
}

fn strip_reference(text: &str, needles: &[String]) -> String {
    let mut rest = text.to_owned();
    for needle in needles {
        while let Some(start) = find_ignoring_case(&rest, needle) {
            rest.replace_range(start..start + needle.len(), " ");
        }
    }
    let words: Vec<&str> = rest.split_whitespace().collect();
    words
        .join(" ")
        .trim_matches(|c: char| c.is_whitespace() || EDGE_PUNCTUATION.contains(&c))
        .to_owned()
}

fn find_ignoring_case(haystack: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let lower = haystack.to_ascii_lowercase();
    let target = needle.to_ascii_lowercase();
    let mut from = 0;
    while let Some(offset) = lower[from..].find(&target) {
        let start = from + offset;
        let end = start + target.len();
        let before = lower[..start].chars().next_back();
        let after = lower[end..].chars().next();
        let bounded = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
        if bounded(before) && bounded(after) {
            return Some(start);
        }
        from = end;
    }
    None
}

fn comment_gist(comment: &str) -> String {
    comment
        .split_whitespace()
        .take(COMMENT_WORDS)
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(|c: char| EDGE_PUNCTUATION.contains(&c))
        .to_owned()
}

fn fit(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let room: String = text.chars().take(limit - 1).collect();
    let next = text.chars().nth(limit - 1);
    let cut = if next.is_some_and(char::is_whitespace) {
        room.as_str()
    } else {
        room.rfind(char::is_whitespace)
            .map_or(room.as_str(), |at| &room[..at])
    };
    let cut = cut.trim_end_matches(|c: char| c.is_whitespace() || EDGE_PUNCTUATION.contains(&c));
    format!("{cut}{ELLIPSIS}")
}

#[cfg(test)]
mod tests {
    use super::{WORKER_TITLE_CHARS, worker_title};
    use crate::tracks::store::{Track, TrackStatus};
    use crate::watch::Link;

    fn track(title: &str, sources: &[&str], links: &[&str]) -> Track {
        Track {
            id: "track-1".into(),
            title: title.into(),
            status: TrackStatus::InProgress,
            next_step: String::new(),
            links: links
                .iter()
                .map(|url| Link {
                    label: String::new(),
                    url: (*url).into(),
                })
                .collect(),
            sources: sources.iter().map(|source| (*source).into()).collect(),
            history: Vec::new(),
            reply: None,
            created: 0,
            updated: 0,
        }
    }

    #[test]
    fn jira_key_prefix_moves_into_the_reference() {
        let epic = track(
            "ABC-42 Move build settings into shared module",
            &["jira:ABC-42"],
            &["https://example.atlassian.net/browse/ABC-42"],
        );
        assert_eq!(
            worker_title(&epic, None),
            "ABC-42 · Move build settings into shared module"
        );
        let bracketed = track("[ABC-42]: Fix login", &["jira:ABC-42"], &[]);
        assert_eq!(worker_title(&bracketed, None), "ABC-42 · Fix login");
    }

    #[test]
    fn github_pull_request_uses_short_repo_reference() {
        let pr = track(
            "example/repo#17 Bump toolchain",
            &[],
            &["https://github.com/example/repo/pull/17"],
        );
        assert_eq!(worker_title(&pr, None), "PR repo#17 · Bump toolchain");
    }

    #[test]
    fn slack_only_track_is_labelled_slack() {
        let thread = track(
            "Question about release dates",
            &["slack:C0FAKE123:1700000000.123456"],
            &[],
        );
        assert_eq!(
            worker_title(&thread, None),
            "Slack · Question about release dates"
        );
        let plain = track("Tidy notes", &[], &[]);
        assert_eq!(worker_title(&plain, None), "Tidy notes");
    }

    #[test]
    fn key_only_title_falls_back_to_next_step_and_comment_gist() {
        let mut bare = track("ABC-7", &["jira:ABC-7"], &[]);
        bare.next_step = "Answer review questions".into();
        assert_eq!(worker_title(&bare, None), "ABC-7 · Answer review questions");
        assert_eq!(
            worker_title(&bare, Some("  check the flaky test first, then rebase ")),
            "ABC-7 · Answer review questions · check the flaky test first"
        );
    }

    #[test]
    fn long_titles_are_cut_on_a_word_boundary() {
        let long = track(
            "ABC-42 Split platform dependencies into standalone packages for every target",
            &["jira:ABC-42"],
            &[],
        );
        let title = worker_title(&long, None);
        assert!(title.chars().count() <= WORKER_TITLE_CHARS);
        assert_eq!(
            title,
            "ABC-42 · Split platform dependencies into standalone…"
        );
    }

    #[test]
    fn cyrillic_titles_are_cut_safely() {
        let long = track(
            "Разобраться с медленной сборкой приложения на удалённых раннерах",
            &["slack:C0FAKE123:1700000000.123456"],
            &[],
        );
        let title = worker_title(&long, Some("сначала логи"));
        assert!(title.chars().count() <= WORKER_TITLE_CHARS);
        assert!(title.ends_with('…'));
        assert_eq!(
            title,
            "Slack · Разобраться с медленной сборкой приложения на…"
        );
    }
}
