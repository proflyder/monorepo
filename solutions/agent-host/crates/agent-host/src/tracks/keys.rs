use crate::watch::Link;

#[must_use]
pub fn canonical(raw: &str) -> String {
    let raw = raw.trim();
    url_key(raw).unwrap_or_else(|| raw.to_owned())
}

#[must_use]
pub fn link_keys(links: &[Link]) -> Vec<String> {
    let mut keys = Vec::new();
    for key in links.iter().filter_map(|link| url_key(link.url.trim())) {
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    keys
}

fn url_key(raw: &str) -> Option<String> {
    let rest = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))?;
    let (rest, _) = rest.split_once('#').unwrap_or((rest, ""));
    let (location, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (host, path) = location.split_once('/').unwrap_or((location, ""));
    let host = host.to_ascii_lowercase();
    let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    if host == "slack.com" || host.ends_with(".slack.com") {
        slack_key(&segments, query)
    } else if host == "github.com" || host == "www.github.com" {
        github_key(&segments)
    } else {
        jira_key(&segments)
    }
}

fn slack_key(segments: &[&str], query: &str) -> Option<String> {
    let ["archives", channel, message, ..] = segments else {
        return None;
    };
    let channel = channel.to_ascii_uppercase();
    if channel.is_empty() || !channel.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let thread = query.split('&').find_map(|pair| {
        pair.strip_prefix("thread_ts=")
            .map(|value| value.replace("%2E", ".").replace("%2e", "."))
            .filter(|value| is_timestamp(value))
    });
    let root = match thread {
        Some(ts) => ts,
        None => message_ts(message)?,
    };
    Some(format!("slack:{channel}:{root}"))
}

fn message_ts(segment: &str) -> Option<String> {
    let digits = segment.strip_prefix('p')?;
    if digits.len() <= 6 || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (seconds, micros) = digits.split_at(digits.len() - 6);
    Some(format!("{seconds}.{micros}"))
}

fn is_timestamp(value: &str) -> bool {
    value.split_once('.').is_some_and(|(seconds, micros)| {
        !seconds.is_empty()
            && !micros.is_empty()
            && seconds.chars().all(|c| c.is_ascii_digit())
            && micros.chars().all(|c| c.is_ascii_digit())
    })
}

fn github_key(segments: &[&str]) -> Option<String> {
    let [owner, repo, kind, number, ..] = segments else {
        return None;
    };
    if !matches!(*kind, "pull" | "issues") || number.is_empty() {
        return None;
    }
    if !number.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let number = number.trim_start_matches('0');
    if number.is_empty() {
        return None;
    }
    Some(format!(
        "github:{}/{}#{number}",
        owner.to_ascii_lowercase(),
        repo.trim_end_matches(".git").to_ascii_lowercase()
    ))
}

fn jira_key(segments: &[&str]) -> Option<String> {
    let position = segments.iter().position(|part| *part == "browse")?;
    let issue = segments.get(position + 1)?.to_ascii_uppercase();
    let (project, number) = issue.split_once('-')?;
    let valid_project = project
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && project
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    let valid_number = !number.is_empty() && number.chars().all(|c| c.is_ascii_digit());
    (valid_project && valid_number).then(|| format!("jira:{issue}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slack_permalinks_reduce_to_the_thread_root() {
        assert_eq!(
            canonical("https://example-team.slack.com/archives/c0fake123/p1700000000123456"),
            "slack:C0FAKE123:1700000000.123456"
        );
        assert_eq!(
            canonical(
                "https://example-team.slack.com/archives/C0FAKE123/p1700000500000001?thread_ts=1700000000.123456&cid=C0FAKE123"
            ),
            "slack:C0FAKE123:1700000000.123456"
        );
    }

    #[test]
    fn jira_and_github_urls_reduce_to_item_keys() {
        assert_eq!(
            canonical("https://example.atlassian.net/browse/abc-42?focusedCommentId=7"),
            "jira:ABC-42"
        );
        assert_eq!(
            canonical("https://github.com/Example/Repo/pull/17/files?w=1#diff"),
            "github:example/repo#17"
        );
        assert_eq!(
            canonical("https://github.com/example/repo/issues/9"),
            "github:example/repo#9"
        );
    }

    #[test]
    fn other_values_stay_as_given() {
        assert_eq!(canonical("  item-1 "), "item-1");
        assert_eq!(
            canonical("https://example.com/page"),
            "https://example.com/page"
        );
    }
}
