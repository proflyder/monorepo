use std::collections::BTreeSet;

const MIN_STEM_CHARS: usize = 3;
const ONE_ERROR_FROM: usize = 5;
const TWO_ERRORS_FROM: usize = 10;

const ENDINGS: [&str; 44] = [
    "иями", "ями", "ами", "ией", "иям", "иях", "ого", "его", "ов", "ев", "ей", "ой", "ом", "ем",
    "ам", "ям", "ах", "ях", "ую", "юю", "ая", "яя", "ые", "ие", "ий", "ый", "ое", "ее", "ии", "ия",
    "ию", "ью", "ым", "им", "а", "я", "о", "е", "у", "ю", "ы", "и", "ь", "й",
];

const FILLERS: [&str; 13] = [
    "в",
    "во",
    "на",
    "для",
    "по",
    "с",
    "проект",
    "проекте",
    "проекта",
    "проекту",
    "репозиторий",
    "репозитории",
    "project",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    One(usize),
    Ambiguous,
    None,
}

#[must_use]
pub fn normalize(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut space = false;
    for character in value.trim().to_lowercase().chars() {
        let character = if character == 'ё' { 'е' } else { character };
        if character.is_alphanumeric() {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.push(character);
        } else {
            space = true;
        }
    }
    out
}

#[must_use]
pub fn best_match<'a>(
    spoken: &str,
    candidates: impl IntoIterator<Item = (usize, &'a str)>,
) -> Match {
    let wanted = normalize(spoken);
    if wanted.is_empty() {
        return Match::None;
    }
    let wanted_key = sound_key(&wanted);
    let limit = allowed_errors(&wanted_key);
    let mut exact = BTreeSet::new();
    let mut same_sound = BTreeSet::new();
    let mut close = BTreeSet::new();
    for (index, name) in candidates {
        let name = normalize(name);
        if name.is_empty() {
            continue;
        }
        if name == wanted {
            exact.insert(index);
        }
        let key = sound_key(&name);
        if key.trim().is_empty() {
            continue;
        }
        if key == wanted_key {
            same_sound.insert(index);
        }
        if distance(&key, &wanted_key) <= limit.min(allowed_errors(&key)) {
            close.insert(index);
        }
    }
    [exact, same_sound, close]
        .iter()
        .find(|found| !found.is_empty())
        .map_or(Match::None, |found| match found.first() {
            Some(index) if found.len() == 1 => Match::One(*index),
            _ => Match::Ambiguous,
        })
}

fn allowed_errors(key: &str) -> usize {
    match key.chars().count() {
        0..ONE_ERROR_FROM => 0,
        ONE_ERROR_FROM..TWO_ERRORS_FROM => 1,
        _ => 2,
    }
}

fn sound_key(normalized: &str) -> String {
    let words: Vec<&str> = normalized.split(' ').collect();
    let meaningful: Vec<&str> = words
        .iter()
        .copied()
        .filter(|word| !FILLERS.contains(word))
        .collect();
    let kept = if meaningful.is_empty() {
        words
    } else {
        meaningful
    };
    kept.into_iter()
        .map(|word| stem(word).chars().map(sound).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

fn stem(word: &str) -> &str {
    ENDINGS
        .iter()
        .filter_map(|ending| word.strip_suffix(ending))
        .find(|rest| rest.chars().count() >= MIN_STEM_CHARS)
        .unwrap_or(word)
}

const fn sound(character: char) -> &'static str {
    match character {
        'а' | 'о' | 'a' | 'o' => "a",
        'б' | 'b' => "b",
        'в' | 'v' | 'w' => "v",
        'г' | 'g' => "g",
        'д' | 'd' => "d",
        'е' | 'э' | 'и' | 'ы' | 'й' | 'e' | 'i' | 'y' => "i",
        'ж' => "zh",
        'з' | 'z' => "z",
        'к' | 'k' | 'c' | 'q' => "k",
        'л' | 'l' => "l",
        'м' | 'm' => "m",
        'н' | 'n' => "n",
        'п' | 'p' => "p",
        'р' | 'r' => "r",
        'с' | 's' => "s",
        'т' | 't' => "t",
        'у' | 'u' => "u",
        'ф' | 'f' => "f",
        'х' | 'h' => "h",
        'ц' => "ts",
        'ч' => "ch",
        'ш' | 'щ' => "sh",
        'ю' => "iu",
        'я' => "ia",
        'j' => "j",
        'x' => "ks",
        '0' => "0",
        '1' => "1",
        '2' => "2",
        '3' => "3",
        '4' => "4",
        '5' => "5",
        '6' => "6",
        '7' => "7",
        '8' => "8",
        '9' => "9",
        _ => "",
    }
}

fn distance(left: &str, right: &str) -> usize {
    let right: Vec<char> = right.chars().collect();
    let mut row: Vec<usize> = (0..=right.len()).collect();
    for (index, a) in left.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = index + 1;
        for (column, b) in right.iter().enumerate() {
            let substitution = diagonal + usize::from(a != *b);
            diagonal = row[column + 1];
            row[column + 1] = substitution.min(diagonal + 1).min(row[column] + 1);
        }
    }
    row[right.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [(usize, &str); 5] = [
        (0, "монорепа"),
        (0, "станция"),
        (1, "сайт"),
        (2, "блямба"),
        (3, "английские заметки"),
    ];

    #[test]
    fn normalization_folds_yo_and_punctuation() {
        assert_eq!(normalize("  Стан-Лэб!  "), "стан лэб");
        assert_eq!(normalize("Ещё"), "еще");
    }

    #[test]
    fn case_endings_and_near_misses_resolve() {
        for (spoken, index) in [
            ("монорепе", 0),
            ("монорепу", 0),
            ("в монорепе", 0),
            ("манарепа", 0),
            ("манарепе", 0),
            ("манурепу", 0),
            ("monorepo", 0),
            ("станции", 0),
            ("сайте", 1),
            ("проект сайт", 1),
            ("блямбу", 2),
            ("блямбой", 2),
            ("английских заметках", 3),
        ] {
            assert_eq!(best_match(spoken, NAMES), Match::One(index), "{spoken}");
        }
    }

    #[test]
    fn weak_and_ambiguous_names_are_refused() {
        for spoken in [
            "",
            "...",
            "сайга",
            "станок",
            "монолит",
            "работа",
            "погода",
            "проект",
        ] {
            assert_eq!(best_match(spoken, NAMES), Match::None, "{spoken}");
        }
        let close = [(0, "пульсар"), (1, "пульсат")];
        assert_eq!(best_match("пульсар", close), Match::One(0));
        assert_eq!(best_match("пульсак", close), Match::Ambiguous);
        assert_eq!(
            best_match("дом", [(0, "дом"), (1, "Дом")]),
            Match::Ambiguous
        );
    }

    #[test]
    fn letters_outside_both_alphabets_never_match_everything() {
        assert_eq!(best_match("项目", [(0, "日本")]), Match::None);
    }
}
