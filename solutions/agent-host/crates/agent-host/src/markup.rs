#[derive(Clone, Debug, PartialEq, Eq)]
enum Node {
    Text(String),
    Bold(Vec<Self>),
    Italic(Vec<Self>),
    Code(String),
    Link(Vec<Self>, String),
}

#[derive(Clone, Copy)]
enum Target {
    Html,
    Plain,
}

const BULLET: &str = "• ";
const LINK_SEPARATOR: &str = " · ";

#[must_use]
pub fn to_telegram_html(source: &str) -> String {
    render(source, Target::Html)
}

#[must_use]
pub fn to_plain(source: &str) -> String {
    render(source, Target::Plain)
}

#[must_use]
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

#[must_use]
pub fn html_to_plain(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for character in html.chars() {
        match character {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            other if !in_tag => out.push(other),
            _ => {}
        }
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

#[must_use]
pub fn bold_line(text: &str) -> String {
    let clean: String = text.chars().filter(|character| *character != '*').collect();
    match clean.trim() {
        "" => String::new(),
        trimmed => format!("**{trimmed}**"),
    }
}

#[must_use]
pub fn italic(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains(['_', '*', '`']) {
        return trimmed.to_owned();
    }
    format!("_{trimmed}_")
}

#[must_use]
pub fn link(label: &str, url: &str) -> String {
    let url = url.trim();
    let label: String = label
        .trim()
        .chars()
        .filter(|character| !matches!(character, '[' | ']'))
        .collect();
    if !is_link_url(url) {
        return if label.is_empty() {
            url.to_owned()
        } else {
            format!("{label}: {url}")
        };
    }
    let shown = if label.is_empty() {
        url
    } else {
        label.as_str()
    };
    format!("[{shown}]({url})")
}

#[must_use]
pub fn links_line(heading: &str, links: &[String]) -> Option<String> {
    (!links.is_empty()).then(|| format!("{heading} {}", links.join(LINK_SEPARATOR)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub html: String,
    pub plain: String,
}

#[must_use]
pub fn split_for_telegram(source: &str, limit: usize) -> Vec<Part> {
    let source = source.trim();
    if html_len(source) <= limit {
        return vec![part(source)];
    }
    let sections: Vec<&str> = source
        .split("\n\n")
        .filter(|section| !section.trim().is_empty())
        .collect();
    if sections.len() > 1 {
        return pack(&sections, "\n\n", limit);
    }
    let lines: Vec<&str> = source.lines().collect();
    if lines.len() > 1 {
        return pack(&lines, "\n", limit);
    }
    oversized(source, limit)
}

fn pack(units: &[&str], joiner: &str, limit: usize) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    let mut current = String::new();
    for unit in units {
        let candidate = if current.is_empty() {
            (*unit).to_owned()
        } else {
            format!("{current}{joiner}{unit}")
        };
        if html_len(&candidate) <= limit {
            current = candidate;
            continue;
        }
        if !current.is_empty() {
            parts.push(part(&current));
        }
        current = String::new();
        if html_len(unit) <= limit {
            (*unit).clone_into(&mut current);
        } else {
            parts.extend(split_for_telegram(unit, limit));
        }
    }
    if !current.is_empty() {
        parts.push(part(&current));
    }
    parts
}

fn part(source: &str) -> Part {
    Part {
        html: to_telegram_html(source),
        plain: to_plain(source),
    }
}

fn html_len(source: &str) -> usize {
    to_telegram_html(source).chars().count()
}

fn oversized(block: &str, limit: usize) -> Vec<Part> {
    let plain = to_plain(block);
    let mut size = limit;
    loop {
        let pieces = crate::telegram::text::split(&plain, size);
        if size <= 1
            || pieces
                .iter()
                .all(|piece| escape_html(piece).chars().count() <= limit)
        {
            return pieces
                .into_iter()
                .map(|piece| Part {
                    html: escape_html(&piece),
                    plain: piece,
                })
                .collect();
        }
        size /= 2;
    }
}

fn render(source: &str, target: Target) -> String {
    let mut out = String::with_capacity(source.len());
    let mut fenced = false;
    for (index, line) in source.lines().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            if let Target::Html = target {
                out.push_str(if fenced { "<pre>" } else { "</pre>" });
            }
            continue;
        }
        if fenced {
            push_text(&mut out, line, target);
            continue;
        }
        render_line(&mut out, line, target);
    }
    if fenced && let Target::Html = target {
        out.push_str("</pre>");
    }
    out.replace("<pre>\n", "<pre>")
        .replace("\n</pre>", "</pre>")
}

fn render_line(out: &mut String, line: &str, target: Target) {
    let trimmed = line.trim_start();
    let heading = trimmed.trim_start_matches('#');
    let is_heading =
        trimmed.starts_with('#') && trimmed.len() - heading.len() <= 6 && heading.starts_with(' ');
    if is_heading {
        push_nodes(out, &[Node::Bold(parse(heading.trim()))], target);
        return;
    }
    let bullet = ["- ", "* ", "• "]
        .iter()
        .find_map(|mark| trimmed.strip_prefix(mark));
    if let Some(rest) = bullet {
        out.push_str(BULLET);
        push_nodes(out, &parse(rest.trim_start()), target);
        return;
    }
    push_nodes(out, &parse(line), target);
}

fn push_nodes(out: &mut String, nodes: &[Node], target: Target) {
    for node in nodes {
        match (node, target) {
            (Node::Text(text), _) => push_text(out, text, target),
            (Node::Code(code), Target::Html) => {
                out.push_str("<code>");
                out.push_str(&escape_html(code));
                out.push_str("</code>");
            }
            (Node::Code(code), Target::Plain) => out.push_str(code),
            (Node::Bold(inner), Target::Html) => wrap(out, "b", inner, target),
            (Node::Italic(inner), Target::Html) => wrap(out, "i", inner, target),
            (Node::Bold(inner) | Node::Italic(inner), Target::Plain) => {
                push_nodes(out, inner, target);
            }
            (Node::Link(inner, url), Target::Html) => {
                out.push_str("<a href=\"");
                out.push_str(&escape_html(url));
                out.push_str("\">");
                push_nodes(out, inner, target);
                out.push_str("</a>");
            }
            (Node::Link(inner, _), Target::Plain) => push_nodes(out, inner, target),
        }
    }
}

fn wrap(out: &mut String, tag: &str, inner: &[Node], target: Target) {
    out.push('<');
    out.push_str(tag);
    out.push('>');
    push_nodes(out, inner, target);
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}

fn push_text(out: &mut String, text: &str, target: Target) {
    match target {
        Target::Html => out.push_str(&escape_html(text)),
        Target::Plain => out.push_str(text),
    }
}

fn parse(text: &str) -> Vec<Node> {
    let chars: Vec<char> = text.chars().collect();
    let mut nodes: Vec<Node> = Vec::new();
    let mut literal = String::new();
    let mut index = 0;
    while index < chars.len() {
        if let Some((node, next)) = token(&chars, index) {
            if !literal.is_empty() {
                nodes.push(Node::Text(std::mem::take(&mut literal)));
            }
            nodes.push(node);
            index = next;
        } else {
            literal.push(chars[index]);
            index += 1;
        }
    }
    if !literal.is_empty() {
        nodes.push(Node::Text(literal));
    }
    nodes
}

fn token(chars: &[char], at: usize) -> Option<(Node, usize)> {
    match chars[at] {
        '`' => {
            let close = find(chars, at + 1, &['`'])?;
            (close > at + 1).then(|| (Node::Code(collect(chars, at + 1, close)), close + 1))
        }
        '*' if chars.get(at + 1) == Some(&'*') => {
            let close = find(chars, at + 2, &['*', '*'])?;
            let inner = collect(chars, at + 2, close);
            (!inner.trim().is_empty()).then(|| (Node::Bold(parse(&inner)), close + 2))
        }
        mark @ ('_' | '*') => emphasis(chars, at, mark),
        '[' => link_token(chars, at),
        _ => None,
    }
}

fn emphasis(chars: &[char], at: usize, mark: char) -> Option<(Node, usize)> {
    let opens = at
        .checked_sub(1)
        .is_none_or(|before| !chars[before].is_alphanumeric())
        && chars
            .get(at + 1)
            .is_some_and(|next| !next.is_whitespace() && *next != mark);
    if !opens {
        return None;
    }
    let mut search = at + 1;
    while let Some(close) = find(chars, search, &[mark]) {
        let closes = !chars[close - 1].is_whitespace()
            && chars
                .get(close + 1)
                .is_none_or(|after| !after.is_alphanumeric() && *after != mark);
        if closes {
            return Some((
                Node::Italic(parse(&collect(chars, at + 1, close))),
                close + 1,
            ));
        }
        search = close + 1;
    }
    None
}

fn link_token(chars: &[char], at: usize) -> Option<(Node, usize)> {
    let close = find(chars, at + 1, &[']'])?;
    if chars.get(close + 1) != Some(&'(') || close == at + 1 {
        return None;
    }
    let end = find(chars, close + 2, &[')'])?;
    let url = collect(chars, close + 2, end);
    is_link_url(&url).then(|| {
        (
            Node::Link(parse(&collect(chars, at + 1, close)), url),
            end + 1,
        )
    })
}

#[must_use]
pub fn is_link_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() > "https://".len()
        && !url.contains(|character: char| {
            character.is_whitespace() || matches!(character, '(' | ')' | '<' | '>' | '"')
        })
}

fn find(chars: &[char], from: usize, pattern: &[char]) -> Option<usize> {
    (from..chars.len().saturating_sub(pattern.len() - 1))
        .find(|start| chars[*start..*start + pattern.len()] == *pattern)
}

fn collect(chars: &[char], from: usize, to: usize) -> String {
    chars[from..to].iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subset_becomes_telegram_html() {
        let html = to_telegram_html(
            "**Сборка** упала: _flaky_ `test_a` и [PR 552](https://example.com/pr/552)\n- первый\n# Итог",
        );
        assert_eq!(
            html,
            "<b>Сборка</b> упала: <i>flaky</i> <code>test_a</code> и <a href=\"https://example.com/pr/552\">PR 552</a>\n• первый\n<b>Итог</b>"
        );
    }

    #[test]
    fn special_characters_are_escaped_everywhere() {
        assert_eq!(
            to_telegram_html("a < b && c > d **<x>** `<y>`"),
            "a &lt; b &amp;&amp; c &gt; d <b>&lt;x&gt;</b> <code>&lt;y&gt;</code>"
        );
        assert_eq!(
            to_telegram_html("[q](https://example.com/?a=1&b=2)"),
            "<a href=\"https://example.com/?a=1&amp;b=2\">q</a>"
        );
    }

    #[test]
    fn nesting_is_rendered_inside_out() {
        assert_eq!(
            to_telegram_html("**жирный _курсив_ и [ссылка](https://example.com)**"),
            "<b>жирный <i>курсив</i> и <a href=\"https://example.com\">ссылка</a></b>"
        );
        assert_eq!(
            to_telegram_html("[**PR** 1](https://example.com)"),
            "<a href=\"https://example.com\"><b>PR</b> 1</a>"
        );
    }

    #[test]
    fn broken_markup_stays_literal() {
        assert_eq!(to_telegram_html("**не закрыто"), "**не закрыто");
        assert_eq!(
            to_telegram_html("snake_case_name и 2*3*4"),
            "snake_case_name и 2*3*4"
        );
        assert_eq!(to_telegram_html("`один"), "`один");
        assert_eq!(
            to_telegram_html("[a](ftp://x) [b](https://x y)"),
            "[a](ftp://x) [b](https://x y)"
        );
        assert_eq!(
            to_telegram_html("[a] (https://x.com)"),
            "[a] (https://x.com)"
        );
        assert_eq!(to_telegram_html("****"), "****");
        assert_eq!(to_telegram_html("_ a _"), "_ a _");
    }

    #[test]
    fn fences_become_pre_blocks() {
        assert_eq!(
            to_telegram_html("```\nx < y\n**z**\n```"),
            "<pre>x &lt; y\n**z**</pre>"
        );
        assert_eq!(to_telegram_html("```\nopen"), "<pre>open</pre>");
    }

    #[test]
    fn plain_text_drops_every_mark() {
        assert_eq!(
            to_plain(
                "# Итог\n**Сборка** _упала_, `код`, [PR 552](https://example.com/pr)\n- пункт"
            ),
            "Итог\nСборка упала, код, PR 552\n• пункт"
        );
        assert_eq!(to_plain("2 < 3 & snake_case"), "2 < 3 & snake_case");
    }

    #[test]
    fn card_helpers_build_safe_markup() {
        assert_eq!(bold_line(" a*b "), "**ab**");
        assert_eq!(bold_line("**"), "");
        assert_eq!(
            link("PR [552]", "https://example.com"),
            "[PR 552](https://example.com)"
        );
        assert_eq!(
            link("", "https://example.com"),
            "[https://example.com](https://example.com)"
        );
        assert_eq!(link("doc", "file:///x"), "doc: file:///x");
        assert_eq!(links_line("Ссылки:", &[]), None);
        assert_eq!(
            links_line("Ссылки:", &["a".to_owned(), "b".to_owned()]).as_deref(),
            Some("Ссылки: a · b")
        );
    }

    #[test]
    fn long_text_splits_on_sections_and_never_inside_an_entity() {
        let section = format!("**Раздел** {}", "слово ".repeat(40).trim_end());
        let source = [section.as_str(); 6].join("\n\n");
        let parts = split_for_telegram(&source, 600);
        assert!(parts.len() > 1);
        for part in &parts {
            assert!(part.html.chars().count() <= 600);
            assert_eq!(
                part.html.matches("<b>").count(),
                part.html.matches("</b>").count()
            );
            assert!(part.html.starts_with("<b>Раздел</b>"));
        }
        let rejoined: Vec<String> = parts.iter().map(|part| part.plain.clone()).collect();
        assert_eq!(rejoined.join("\n\n"), to_plain(&source));
    }

    #[test]
    fn an_oversized_line_falls_back_to_escaped_plain_pieces() {
        let source = format!("**{}**", "<&> ".repeat(100));
        let parts = split_for_telegram(&source, 120);
        assert!(parts.len() > 1);
        assert!(
            parts
                .iter()
                .all(|part| part.html.chars().count() <= 120 && !part.html.contains('<'))
        );
    }

    #[test]
    fn short_text_is_one_part() {
        assert_eq!(
            split_for_telegram("**a**", 4000),
            vec![Part {
                html: "<b>a</b>".to_owned(),
                plain: "a".to_owned()
            }]
        );
        assert_eq!(split_for_telegram("", 4000).len(), 1);
    }
}
