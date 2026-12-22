use crate::Query;
use crate::text::{Chunker, Interner, Stems, words};

fn split(text: impl AsRef<[u8]>) -> Vec<String> {
    let mut found = Vec::new();
    words(text.as_ref(), &mut Vec::new(), |word| {
        found.push(String::from_utf8(word.to_vec()).unwrap());
    });
    found
}

#[test]
fn splits_identifiers() {
    let cases: [(&str, &[&str]); 12] = [
        ("camelCaseName", &["camel", "case", "name"]),
        ("snake_case_name", &["snake", "case", "name"]),
        ("SCREAMING_SNAKE", &["screaming", "snake"]),
        ("HTTPServer", &["http", "server"]),
        ("parseJSON", &["parse", "json"]),
        ("getHTTPSUrl", &["get", "https", "url"]),
        ("sha256Sum", &["sha256", "sum"]),
        ("HTTP2Server", &["http2", "server"]),
        ("utf8", &["utf8"]),
        ("a.b::cd", &["cd"]),
        ("", &[]),
        ("kebab-case/path.rs", &["kebab", "case", "path", "rs"]),
    ];
    for (text, expected) in cases {
        assert_eq!(split(text), expected, "{text}");
    }
}

#[test]
fn splits_russian_and_folds_yo() {
    assert_eq!(split("ОчередьЗадач и ещё"), ["очередь", "задач", "еще"]);
    assert_eq!(split("ДОМ, кот—пёс"), ["дом", "кот", "пес"]);
}

#[test]
fn drops_words_outside_the_length_limits() {
    let longest = "a".repeat(40);
    assert_eq!(split(format!("x {longest} {longest}a")), [longest]);
    let russian = "я".repeat(40);
    assert_eq!(split(format!("{russian} {russian}я")), [russian]);
}

#[test]
fn treats_invalid_unicode_as_a_break() {
    assert_eq!(split(b"left\xff\xfe\xd0right\xe2\x82"), ["left", "right"]);
}

#[test]
fn query_joins_forms_of_a_word() {
    assert_eq!(Query::new("leases leased"), Query::new("lease"));
    assert_eq!(Query::new("очереди очередь"), Query::new("Очередью"));
    assert!(Query::new("? -- a").is_empty());
}

#[test]
fn query_drops_stop_words_unless_nothing_remains() {
    let dropped = "how are expired leases returned to the queue and why is this only before all";
    assert_eq!(
        Query::new(dropped),
        Query::new("expired leases returned queue")
    );
    assert_eq!(
        Query::new("как и где очередь для задач"),
        Query::new("очередь задач")
    );
    assert_eq!(Query::new("Every"), Query::new("every"));
    assert!(!Query::new("the who").is_empty());
    assert_ne!(Query::new("the who"), Query::new("who"));
}

#[test]
fn stems_random_words_without_panics() {
    let stems = Stems::new();
    let alphabet: Vec<char> = ('a'..='z').chain('а'..='я').chain("0ıß'".chars()).collect();
    let mut seed = 7_u64;
    for _ in 0..200_000 {
        let mut word = String::new();
        for _ in 0..=super::equivalence::next(&mut seed) % 12 {
            word.push(
                alphabet[(super::equivalence::next(&mut seed) % alphabet.len() as u64) as usize],
            );
        }
        stems.stem(word.as_bytes());
    }
}

#[test]
fn chunks_overlap_and_cover_every_line() {
    for lines in [0, 1, 20, 21, 119, 120, 121, 220, 221, 1000] {
        let text: String = (0..lines).map(|line| format!("w{line}\n")).collect();
        let mut chunker = Chunker::default();
        let mut seen = Interner::default();
        chunker.read("p", text.as_bytes(), |word| seen.intern(word).0);
        let chunks: Vec<Vec<u32>> = chunker.chunks().map(|chunk| chunk.body.to_vec()).collect();
        let mut expected = Vec::new();
        let mut start = 0;
        loop {
            let end = (start + 120).min(lines);
            expected.push((start..end).collect::<Vec<u32>>());
            if end == lines {
                break;
            }
            start += 100;
        }
        assert_eq!(chunks, expected, "{lines} lines");
    }
}

#[test]
fn interner_returns_stable_ids_after_growth() {
    let mut interner = Interner::default();
    let word = |index: u32| format!("word{index}");
    for index in 0..5000 {
        assert_eq!(interner.intern(word(index).as_bytes()), (index, true));
    }
    for index in 0..5000 {
        assert_eq!(interner.intern(word(index).as_bytes()), (index, false));
        assert_eq!(interner.get(index), word(index).as_bytes());
    }
}
