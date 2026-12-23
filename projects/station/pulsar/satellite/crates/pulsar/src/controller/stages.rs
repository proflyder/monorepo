use pulsar_esphome::VaEvent;
use pulsar_metrics::AssistantStage;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StageClock {
    speech_seen: bool,
    phrase_end_ms: Option<i64>,
    stt_end_ms: Option<i64>,
    intent_start_ms: Option<i64>,
    answer_ms: Option<i64>,
    playback_ms: Option<i64>,
}

impl StageClock {
    pub fn on_event(&mut self, ev: VaEvent, now_ms: i64) {
        match ev {
            VaEvent::RunStart if self.stt_end_ms.is_some() || self.intent_start_ms.is_some() => {
                *self = Self::default();
            }
            VaEvent::SttVadStart => self.speech_seen = true,
            VaEvent::SttVadEnd if self.speech_seen => self.phrase_ended(now_ms),
            VaEvent::SttEnd => {
                self.stt_end_ms.get_or_insert(now_ms);
            }
            VaEvent::IntentStart => {
                self.intent_start_ms.get_or_insert(now_ms);
            }
            _ => {}
        }
    }

    pub fn phrase_ended(&mut self, now_ms: i64) {
        if self.stt_end_ms.is_none() {
            self.phrase_end_ms.get_or_insert(now_ms);
        }
    }

    pub fn answer_ready(&mut self, now_ms: i64) {
        self.answer_ms.get_or_insert(now_ms);
    }

    pub fn playback_started(&mut self, now_ms: i64) {
        self.playback_ms.get_or_insert(now_ms);
    }

    pub fn finished(&self) -> impl Iterator<Item = (AssistantStage, f64)> {
        [
            (AssistantStage::Stt, self.phrase_end_ms, self.stt_end_ms),
            (AssistantStage::Intent, self.intent_start_ms, self.answer_ms),
            (AssistantStage::Tts, self.answer_ms, self.playback_ms),
        ]
        .into_iter()
        .filter_map(|(stage, from, to)| Some((stage, (to? - from?) as f64 / 1000.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn durations(clock: &StageClock) -> Vec<(AssistantStage, f64)> {
        clock.finished().collect()
    }

    #[test]
    fn a_full_run_splits_into_three_stages() {
        let mut c = StageClock::default();
        c.on_event(VaEvent::RunStart, 100);
        c.on_event(VaEvent::SttVadStart, 500);
        c.on_event(VaEvent::SttVadEnd, 2_000);
        c.on_event(VaEvent::SttEnd, 2_400);
        c.on_event(VaEvent::IntentStart, 2_450);
        c.on_event(VaEvent::IntentEnd, 5_400);
        c.answer_ready(5_450);
        c.playback_started(6_200);
        assert_eq!(
            durations(&c),
            [
                (AssistantStage::Stt, 0.4),
                (AssistantStage::Intent, 3.0),
                (AssistantStage::Tts, 0.75),
            ]
        );
    }

    #[test]
    fn the_first_phrase_end_wins() {
        let mut c = StageClock::default();
        c.on_event(VaEvent::SttVadStart, 500);
        c.phrase_ended(1_500);
        c.on_event(VaEvent::SttVadEnd, 1_900);
        c.on_event(VaEvent::SttEnd, 2_000);
        c.on_event(VaEvent::IntentEnd, 2_100);
        assert_eq!(durations(&c), [(AssistantStage::Stt, 0.5)]);
    }

    #[test]
    fn a_recognizer_that_ends_the_phrase_itself_has_no_stt_stage() {
        let mut c = StageClock::default();
        c.on_event(VaEvent::SttVadEnd, 1_999);
        c.on_event(VaEvent::SttEnd, 2_000);
        c.on_event(VaEvent::IntentStart, 2_000);
        c.on_event(VaEvent::IntentEnd, 2_900);
        c.answer_ready(3_000);
        assert_eq!(durations(&c), [(AssistantStage::Intent, 1.0)]);
    }

    #[test]
    fn stages_do_not_need_the_intent_end_event() {
        let mut c = StageClock::default();
        c.phrase_ended(1_000);
        c.on_event(VaEvent::SttEnd, 1_300);
        c.on_event(VaEvent::IntentStart, 1_300);
        c.answer_ready(2_000);
        c.playback_started(2_500);
        assert_eq!(
            durations(&c),
            [
                (AssistantStage::Stt, 0.3),
                (AssistantStage::Intent, 0.7),
                (AssistantStage::Tts, 0.5),
            ]
        );
    }

    #[test]
    fn a_second_run_in_the_dialog_starts_over_but_an_early_local_end_is_kept() {
        let mut c = StageClock::default();
        c.phrase_ended(1_000);
        c.on_event(VaEvent::RunStart, 1_100);
        c.on_event(VaEvent::SttEnd, 1_300);
        c.on_event(VaEvent::IntentEnd, 1_400);
        assert_eq!(durations(&c), [(AssistantStage::Stt, 0.3)]);
        c.on_event(VaEvent::RunStart, 5_000);
        assert_eq!(c, StageClock::default());
    }
}
