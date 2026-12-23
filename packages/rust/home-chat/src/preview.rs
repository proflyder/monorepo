use crate::cards::Card;
use crate::model::Message;
use crate::store::truncate;

pub const PUSH_BODY_CHARS: usize = 300;

#[must_use]
pub fn push_body(message: &Message) -> String {
    let text = match (&message.alert, &message.card) {
        (Some(alert), _) => plain_text(alert.headline()),
        (None, Some(card)) => card_preview(card),
        (None, None) => plain_text(&message.text),
    };
    truncate(&text, PUSH_BODY_CHARS)
}

#[must_use]
pub fn card_preview(card: &Card) -> String {
    let title = plain_line(&card.title);
    if title.is_empty() {
        plain_preview(&card.body)
    } else {
        title
    }
}

#[must_use]
pub fn plain_preview(text: &str) -> String {
    plain_lines(text).next().unwrap_or_default()
}

#[must_use]
pub fn plain_text(text: &str) -> String {
    plain_lines(text).collect::<Vec<_>>().join("\n")
}

fn plain_lines(text: &str) -> impl Iterator<Item = String> + '_ {
    text.lines()
        .filter(|line| !is_decoration(line.trim()))
        .map(plain_line)
        .filter(|line| !line.is_empty())
}

fn is_decoration(line: &str) -> bool {
    line.starts_with("```")
        || line.starts_with("~~~")
        || (line.len() >= 3
            && line
                .chars()
                .all(|c| matches!(c, '-' | '*' | '_' | '=' | ' ')))
}

fn plain_line(line: &str) -> String {
    let chars: Vec<char> = strip_block_prefix(line.trim()).chars().collect();
    collapse(&inline(&chars))
}

fn strip_block_prefix(line: &str) -> &str {
    let mut rest = line;
    loop {
        let next = strip_marker(rest).trim_start();
        if next.len() == rest.len() {
            return rest;
        }
        rest = next;
    }
}

fn strip_marker(line: &str) -> &str {
    let hashes = line.len() - line.trim_start_matches('#').len();
    if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
        return &line[hashes..];
    }
    if let Some(rest) = line.strip_prefix('>') {
        return rest;
    }
    for marker in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ ", "• "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return rest;
        }
    }
    let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let after = &line[digits..];
    if digits > 0 && (after.starts_with(". ") || after.starts_with(") ")) {
        return &after[1..];
    }
    line
}

fn inline(chars: &[char]) -> String {
    let mut out = String::new();
    let mut index = 0;
    while let Some(&current) = chars.get(index) {
        if let Some((label, next)) = link_at(chars, index) {
            out.push_str(&inline(label));
            index = next;
            continue;
        }
        if !is_markup(chars, index, current) {
            out.push(current);
        }
        index += 1;
    }
    out
}

fn link_at(chars: &[char], start: usize) -> Option<(&[char], usize)> {
    let open = match chars.get(start) {
        Some('!') if chars.get(start + 1) == Some(&'[') => start + 1,
        Some('[') => start,
        _ => return None,
    };
    let close = open + chars[open..].iter().position(|&c| c == ']')?;
    if chars.get(close + 1) != Some(&'(') {
        return None;
    }
    let end = close + 1 + chars[close + 1..].iter().position(|&c| c == ')')?;
    Some((&chars[open + 1..close], end + 1))
}

fn is_markup(chars: &[char], index: usize, current: char) -> bool {
    let before = index.checked_sub(1).and_then(|i| chars.get(i)).copied();
    let after = chars.get(index + 1).copied();
    match current {
        '*' | '`' => true,
        '~' => before == Some('~') || after == Some('~'),
        '_' => {
            !before.is_some_and(char::is_alphanumeric) || !after.is_some_and(char::is_alphanumeric)
        }
        _ => false,
    }
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::{card_preview, plain_preview};
    use crate::cards::Card;

    #[test]
    fn bold_title_becomes_plain() {
        assert_eq!(
            plain_preview("**Рабочий дайджест 2026-12-01**\n\nТри задачи"),
            "Рабочий дайджест 2026-12-01"
        );
    }

    #[test]
    fn heading_and_emphasis_are_stripped() {
        assert_eq!(plain_preview("## _Итоги_ ~~дня~~"), "Итоги дня");
        assert_eq!(
            plain_preview("snake_case_name stays"),
            "snake_case_name stays"
        );
    }

    #[test]
    fn links_keep_label() {
        assert_eq!(
            plain_preview("См. [PR #12](https://example.test/pr/12) и ![схема](x.png)"),
            "См. PR #12 и схема"
        );
    }

    #[test]
    fn lists_and_quotes_lose_markers() {
        assert_eq!(plain_preview("\n\n- [ ] купить   хлеб"), "купить хлеб");
        assert_eq!(plain_preview("1. первый шаг"), "первый шаг");
        assert_eq!(plain_preview("> > цитата"), "цитата");
    }

    #[test]
    fn code_fences_are_skipped() {
        assert_eq!(plain_preview("```rust\nlet x = 1;\n```"), "let x = 1;");
        assert_eq!(
            plain_preview("Запусти `mise run test` 🚀!"),
            "Запусти mise run test 🚀!"
        );
        assert_eq!(plain_preview("---\nПосле линии"), "После линии");
    }

    #[test]
    fn card_prefers_title_then_body() {
        let titled = Card {
            title: "**Сборка** готова".to_owned(),
            body: "тело".to_owned(),
            ..Card::default()
        };
        assert_eq!(card_preview(&titled), "Сборка готова");
        let untitled = Card {
            body: "\n- **первая** строка\nвторая".to_owned(),
            ..Card::default()
        };
        assert_eq!(card_preview(&untitled), "первая строка");
    }
}
