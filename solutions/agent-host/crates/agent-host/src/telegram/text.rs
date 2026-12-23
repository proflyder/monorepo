pub const MESSAGE_LIMIT: usize = 4000;
pub const PLACEHOLDER: &str = "…";

#[must_use]
pub fn split(text: &str, limit: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = text.trim_end();
    while rest.chars().count() > limit {
        let cut = rest
            .char_indices()
            .nth(limit)
            .map_or(rest.len(), |(index, _)| index);
        let window = &rest[..cut];
        let at = ["\n\n", "\n", " "]
            .into_iter()
            .filter_map(|separator| window.rfind(separator))
            .find(|position| *position > cut / 2)
            .unwrap_or(cut);
        parts.push(rest[..at].trim_end().to_owned());
        rest = rest[at..].trim_start();
    }
    if !rest.is_empty() || parts.is_empty() {
        parts.push(rest.to_owned());
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_one_part() {
        assert_eq!(split("hello", 10), vec!["hello"]);
        assert_eq!(split("", 10), vec![""]);
    }

    #[test]
    fn long_text_splits_on_paragraphs_and_respects_the_limit() {
        let text = format!("{}\n\n{}", "a".repeat(8), "b".repeat(8));
        assert_eq!(split(&text, 12), vec!["a".repeat(8), "b".repeat(8)]);
        let parts = split(&"x".repeat(25), 10);
        assert_eq!(parts, vec!["x".repeat(10), "x".repeat(10), "x".repeat(5)]);
        assert_eq!(split("a\n\nbbb ccc ddd", 10), vec!["a\n\nbbb", "ccc ddd"]);
        let cyrillic = "я".repeat(15);
        assert!(
            split(&cyrillic, 10)
                .iter()
                .all(|part| part.chars().count() <= 10)
        );
    }
}
