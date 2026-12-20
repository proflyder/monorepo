use super::sanitize::normalize_utterance;

pub const SMOKE_PHRASE: &str = "Представься одним коротким предложением. Ничего не изменяй.";

#[must_use]
pub fn is_smoke(text: &str) -> bool {
    normalize_utterance(text) == normalize_utterance(SMOKE_PHRASE)
}

#[cfg(test)]
mod tests {
    use super::{SMOKE_PHRASE, is_smoke};

    #[test]
    fn only_the_exact_smoke_phrase_is_a_probe() {
        assert!(is_smoke(SMOKE_PHRASE));
        assert!(is_smoke(
            "  представься одним коротким предложением. ничего не изменяй. "
        ));
        assert!(!is_smoke("Представься."));
        assert!(!is_smoke(
            "Представься одним коротким предложением. Включи свет."
        ));
    }
}
