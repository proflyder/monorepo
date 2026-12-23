use std::collections::VecDeque;

use crate::level::{LEVEL_SAMPLES, LevelDb, SILENCE_DB};

pub const BLOCK_MS: u32 = 32;
const ONSET_BLOCKS: u32 = 5;
const ONSET_GAP_BLOCKS: u32 = 8;
const SILENT_STEP: u32 = 2;
const QUIET_STEP: u32 = 1;
const END_STEPS: u32 = 88;
const VOICE_BELOW_REFERENCE_DB: f32 = 15.0;
const QUIET_BELOW_REFERENCE_DB: f32 = 25.0;
const NOISE_MARGIN_DB: f32 = 6.0;
const NOISE_BLOCKS: usize = 47;
const NOISE_MIN_BLOCKS: usize = 16;
const NOISE_QUANTILE: f32 = 0.10;
const LOUDEST_BLOCKS: usize = 8;
const HA_ONSET_BLOCKS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndpointPrior {
    pub noise_db: f32,
    pub speech_db: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heard {
    pub reference_db: Option<f32>,
    pub noise_db: f32,
    pub since_voice_ms: Option<u32>,
}

pub struct EndOfSpeech {
    reference_db: Option<f32>,
    wake_noise_db: Option<f32>,
    recent: VecDeque<f32>,
    pending: Vec<i16>,
    loudest: Vec<f32>,
    run: u32,
    quiet_blocks: u32,
    end_steps: u32,
    speech: bool,
}

impl EndOfSpeech {
    pub fn new(prior: Option<EndpointPrior>) -> Self {
        let prior = prior.filter(|p| p.noise_db.is_finite() && p.speech_db.is_finite());
        Self {
            reference_db: prior.map(|p| p.speech_db),
            wake_noise_db: prior.map(|p| p.noise_db),
            recent: VecDeque::with_capacity(NOISE_BLOCKS),
            pending: Vec::with_capacity(LEVEL_SAMPLES),
            loudest: Vec::with_capacity(LOUDEST_BLOCKS + 1),
            run: 0,
            quiet_blocks: 0,
            end_steps: 0,
            speech: false,
        }
    }

    pub fn push(&mut self, pcm: &[i16], masked: bool) -> bool {
        let mut ended = false;
        self.pending.extend_from_slice(pcm);
        while self.pending.len() >= LEVEL_SAMPLES {
            let level = LevelDb::from_pcm(&self.pending[..LEVEL_SAMPLES]).as_f32();
            self.pending.drain(..LEVEL_SAMPLES);
            ended |= self.push_level(level, masked);
        }
        ended
    }

    pub fn push_level(&mut self, level_db: f32, masked: bool) -> bool {
        if self.recent.len() == NOISE_BLOCKS {
            self.recent.pop_front();
        }
        self.recent.push_back(level_db);
        let Some(reference) = self.reference_db.filter(|_| !masked) else {
            return false;
        };
        let floor = self.noise_db() + NOISE_MARGIN_DB;
        if level_db > floor.max(reference - VOICE_BELOW_REFERENCE_DB) {
            self.voice(level_db);
        } else {
            let quiet_voice = level_db > floor.max(reference - QUIET_BELOW_REFERENCE_DB);
            self.no_voice(quiet_voice);
        }
        self.speech && self.end_steps >= END_STEPS
    }

    fn voice(&mut self, level_db: f32) {
        self.run += 1;
        self.quiet_blocks = 0;
        self.end_steps = 0;
        self.loudest.push(level_db);
        self.loudest.sort_unstable_by(|a, b| b.total_cmp(a));
        self.loudest.truncate(LOUDEST_BLOCKS);
        self.speech |= self.run >= ONSET_BLOCKS;
        if self.speech && self.loudest.len() == LOUDEST_BLOCKS {
            let phrase = mean(self.loudest.iter().copied());
            self.reference_db = self.reference_db.map(|r| r.max(phrase));
        }
    }

    fn no_voice(&mut self, quiet_voice: bool) {
        self.run = 0;
        self.quiet_blocks += 1;
        self.end_steps += if quiet_voice { QUIET_STEP } else { SILENT_STEP };
        if !self.speech && self.quiet_blocks > ONSET_GAP_BLOCKS {
            self.loudest.clear();
        }
    }

    pub fn ha_heard_speech(&mut self) {
        if self.reference_db.is_some() || self.recent.is_empty() {
            return;
        }
        let mut last: Vec<f32> = self
            .recent
            .iter()
            .rev()
            .take(HA_ONSET_BLOCKS)
            .copied()
            .collect();
        last.sort_unstable_by(|a, b| b.total_cmp(a));
        last.truncate(LOUDEST_BLOCKS);
        self.reference_db = Some(mean(last.into_iter()));
    }

    pub fn armed(&self) -> bool {
        self.reference_db.is_some()
    }

    pub fn speech(&self) -> bool {
        self.speech
    }

    pub fn heard(&self) -> Heard {
        Heard {
            reference_db: self.reference_db,
            noise_db: self.noise_db(),
            since_voice_ms: self.speech.then_some(self.quiet_blocks * BLOCK_MS),
        }
    }

    fn noise_db(&self) -> f32 {
        let live = (self.recent.len() >= NOISE_MIN_BLOCKS).then(|| {
            let mut s: Vec<f32> = self.recent.iter().copied().collect();
            s.sort_unstable_by(f32::total_cmp);
            s[((s.len() - 1) as f32 * NOISE_QUANTILE).round() as usize]
        });
        match (live, self.wake_noise_db) {
            (Some(live), Some(wake)) => live.min(wake),
            (live, wake) => live.or(wake).unwrap_or(SILENCE_DB),
        }
    }
}

fn mean(levels: impl ExactSizeIterator<Item = f32>) -> f32 {
    let n = levels.len() as f32;
    levels.sum::<f32>() / n
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAKE: EndpointPrior = EndpointPrior {
        noise_db: -56.0,
        speech_db: -22.0,
    };

    fn end_after(e: &mut EndOfSpeech, level_db: f32, blocks: u32) -> Option<u32> {
        (1..=blocks).find(|_| e.push_level(level_db, false))
    }

    fn after_phrase(level_db: f32) -> EndOfSpeech {
        let mut e = EndOfSpeech::new(Some(WAKE));
        assert_eq!(end_after(&mut e, -56.0, 20), None);
        assert_eq!(end_after(&mut e, level_db, 20), None);
        e
    }

    #[test]
    fn silence_after_the_phrase_ends_it_after_44_blocks() {
        let mut e = after_phrase(-22.0);
        assert_eq!(end_after(&mut e, -56.0, 100), Some(44));
        assert_eq!(e.heard().since_voice_ms, Some(1408));
    }

    #[test]
    fn a_pause_below_the_limit_does_not_end_the_phrase() {
        let mut e = after_phrase(-22.0);
        assert_eq!(end_after(&mut e, -56.0, 43), None);
        assert_eq!(end_after(&mut e, -22.0, 1), None);
        assert_eq!(end_after(&mut e, -56.0, 100), Some(44));
    }

    #[test]
    fn sound_between_the_two_thresholds_ends_at_half_speed() {
        let mut e = after_phrase(-22.0);
        assert_eq!(end_after(&mut e, -42.0, 200), Some(88));
    }

    #[test]
    fn an_answer_ten_db_below_the_wake_word_is_still_voice() {
        let mut e = after_phrase(-32.0);
        assert_eq!(e.heard().reference_db, Some(-22.0));
        assert_eq!(end_after(&mut e, -56.0, 100), Some(44));
    }

    #[test]
    fn a_louder_phrase_raises_the_reference() {
        let e = after_phrase(-12.0);
        assert_eq!(e.heard().reference_db, Some(-12.0));
    }

    #[test]
    fn an_answer_too_quiet_for_the_gate_is_left_to_ha() {
        let mut e = after_phrase(-40.0);
        assert!(!e.speech());
        assert_eq!(end_after(&mut e, -56.0, 1000), None);
        assert_eq!(e.heard().since_voice_ms, None);
    }

    #[test]
    fn silence_and_clicks_never_end_a_run() {
        let mut e = EndOfSpeech::new(Some(WAKE));
        for _ in 0..50 {
            assert_eq!(end_after(&mut e, -22.0, 4), None);
            assert_eq!(end_after(&mut e, -56.0, 20), None);
        }
        assert!(!e.speech());
    }

    #[test]
    fn masked_audio_is_not_voice() {
        let mut e = EndOfSpeech::new(Some(WAKE));
        for _ in 0..20 {
            assert!(!e.push_level(-22.0, true));
        }
        assert_eq!(end_after(&mut e, -56.0, 1000), None);
        assert!(!e.speech());
    }

    #[test]
    fn steady_noise_near_the_reference_is_not_voice() {
        let mut e = EndOfSpeech::new(Some(EndpointPrior {
            noise_db: -40.0,
            speech_db: -30.0,
        }));
        end_after(&mut e, -40.0, 20);
        end_after(&mut e, -28.0, 20);
        assert_eq!(end_after(&mut e, -39.0, 100), Some(44));
    }

    #[test]
    fn without_a_reference_the_gate_waits_for_ha() {
        let mut e = EndOfSpeech::new(None);
        end_after(&mut e, -56.0, 20);
        end_after(&mut e, -30.0, 12);
        assert!(!e.armed());
        assert_eq!(end_after(&mut e, -56.0, 100), None);
        end_after(&mut e, -30.0, 12);
        e.ha_heard_speech();
        assert_eq!(e.heard().reference_db, Some(-30.0));
        end_after(&mut e, -30.0, 10);
        assert_eq!(end_after(&mut e, -56.0, 100), Some(44));
    }

    #[test]
    fn ha_does_not_replace_a_wake_reference() {
        let mut e = after_phrase(-32.0);
        e.ha_heard_speech();
        assert_eq!(e.heard().reference_db, Some(-22.0));
    }

    #[test]
    fn half_size_chunks_give_the_same_time() {
        let speech = vec![3000i16; 256];
        let silence = vec![10i16; 256];
        let mut e = EndOfSpeech::new(Some(WAKE));
        assert!((0..40).all(|_| !e.push(&speech, false)));
        assert_eq!((1..200).find(|_| e.push(&silence, false)), Some(88));
    }
}
