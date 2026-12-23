use std::fs::File;
use std::io::{self, Write as _};
use std::os::fd::AsRawFd as _;

use pulsar_core::Timers;
use pulsar_media::PlayId;
use tracing::warn;

use super::logic::Phase;
use super::{Controller, Tk};
use crate::settings::THINKING_SOUNDS;

const PERIOD_MS: u64 = 3_000;

#[derive(Default)]
pub(super) struct ThinkingSound {
    waves: [Option<File>; THINKING_SOUNDS.len()],
    playback: Option<PlayId>,
    awaiting_intent: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cue {
    Preview,
    Tick,
}

#[derive(Clone, Copy, Debug, Default)]
struct Busy {
    muted: bool,
    arbitrating: bool,
    announcing: bool,
    ringing: bool,
    closing: bool,
    calling: bool,
}

impl Busy {
    const fn any(self) -> bool {
        self.muted
            || self.arbitrating
            || self.announcing
            || self.ringing
            || self.closing
            || self.calling
    }
}

impl Cue {
    fn allowed(self, phase: Phase, busy: Busy) -> bool {
        !busy.any()
            && matches!(
                (self, phase),
                (Self::Preview, Phase::Idle) | (Self::Tick, Phase::Processing)
            )
    }
}

impl ThinkingSound {
    fn playback_path(&mut self, index: usize) -> io::Result<String> {
        let slot = &mut self.waves[index];
        let wave = if let Some(wave) = slot {
            wave
        } else {
            let mut wave = crate::sys::memfd(c"pulsar-thinking-cue")?;
            wave.write_all(THINKING_SOUNDS[index])?;
            slot.insert(wave)
        };
        Ok(format!("/proc/self/fd/{}", wave.as_raw_fd()))
    }

    pub(super) const fn is_playing(&self) -> bool {
        self.playback.is_some()
    }

    pub(super) const fn begin_request(&mut self, selected: Option<usize>) {
        self.awaiting_intent = selected.is_some();
    }

    fn arm(&mut self, timers: &mut Timers<Tk>, phase: Phase) {
        if phase == Phase::Processing && std::mem::take(&mut self.awaiting_intent) {
            timers.set_repeating(Tk::ThinkingCue, PERIOD_MS, PERIOD_MS);
        }
    }

    pub(super) fn disarm(&mut self, timers: &mut Timers<Tk>) -> Option<PlayId> {
        self.awaiting_intent = false;
        timers.cancel(Tk::ThinkingCue);
        self.playback.take()
    }

    fn change(
        &mut self,
        timers: &mut Timers<Tk>,
        phase: Phase,
        selected: Option<usize>,
    ) -> (Option<PlayId>, bool) {
        if selected.is_none() {
            (self.disarm(timers), false)
        } else if phase == Phase::Idle {
            (self.playback.take(), true)
        } else {
            (None, false)
        }
    }

    pub(super) fn complete(&mut self, id: PlayId, ok: bool, timers: &mut Timers<Tk>) -> bool {
        let matched = self.playback.take_if(|active| *active == id).is_some();
        if matched && !ok {
            timers.cancel(Tk::ThinkingCue);
        }
        matched
    }
}

impl Controller {
    fn thinking_busy(&self) -> Busy {
        Busy {
            muted: self.st.muted,
            arbitrating: self.wake.is_claiming(),
            announcing: self.session.announcing(),
            ringing: self.timers_ha.ringing(),
            closing: self.session.closing_earcon(),
            calling: self.call_active,
        }
    }

    pub(super) fn begin_thinking_request(&mut self) {
        self.stop_thinking_sound();
        self.thinking.begin_request(self.st.thinking_sound);
    }

    pub(super) fn start_thinking_sound(&mut self) {
        let phase = self.phase();
        self.thinking.arm(&mut self.timers, phase);
    }

    pub(super) fn thinking_sound_changed(&mut self) {
        let phase = self.phase();
        let (stop, preview) = self
            .thinking
            .change(&mut self.timers, phase, self.st.thinking_sound);
        if let Some(id) = stop {
            self.deps.player.stop_announce(id);
        }
        if preview {
            self.try_thinking_cue(Cue::Preview);
        }
        self.settle_audio();
    }

    pub(super) fn play_thinking_cue(&mut self) {
        self.try_thinking_cue(Cue::Tick);
        self.settle_audio();
    }

    fn try_thinking_cue(&mut self, cue: Cue) {
        let Some(index) = self.st.thinking_sound else {
            return;
        };
        if self.thinking.is_playing() || !cue.allowed(self.phase(), self.thinking_busy()) {
            return;
        }
        match self.thinking.playback_path(index) {
            Ok(path) => self.thinking.playback = self.deps.player.play_idle_announce(path),
            Err(err) => {
                self.timers.cancel(Tk::ThinkingCue);
                warn!("thinking sound unavailable: {err}");
            }
        }
    }

    pub(super) fn interrupt_thinking_cue(&mut self) {
        if let Some(id) = self.thinking.playback.take() {
            self.deps.player.stop_announce(id);
            self.settle_audio();
        }
    }

    pub(super) fn stop_thinking_sound(&mut self) {
        if let Some(id) = self.thinking.disarm(&mut self.timers) {
            self.deps.player.stop_announce(id);
            self.settle_audio();
        }
    }

    pub(super) fn thinking_yields_to_answer(&mut self) {
        self.thinking.disarm(&mut self.timers);
        self.settle_audio();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::{Duration, Instant, advance};

    #[test]
    fn embedded_wavs_reopen_from_the_start() {
        let mut cue = ThinkingSound::default();
        let paths: Vec<_> = (0..THINKING_SOUNDS.len())
            .map(|i| cue.playback_path(i).unwrap())
            .collect();
        for (i, path) in paths.iter().enumerate() {
            assert_eq!(cue.playback_path(i).unwrap(), *path);
            for _ in 0..2 {
                assert_eq!(std::fs::read(path).unwrap(), THINKING_SOUNDS[i]);
            }
        }
    }

    #[test]
    fn preview_and_tick_do_not_interrupt_voice() {
        for phase in [
            Phase::Idle,
            Phase::Listening,
            Phase::Processing,
            Phase::Speaking,
        ] {
            for flags in 0..64 {
                let busy = Busy {
                    muted: flags & 1 != 0,
                    arbitrating: flags & 2 != 0,
                    announcing: flags & 4 != 0,
                    ringing: flags & 8 != 0,
                    closing: flags & 16 != 0,
                    calling: flags & 32 != 0,
                };
                assert_eq!(
                    Cue::Preview.allowed(phase, busy),
                    phase == Phase::Idle && flags == 0
                );
                assert_eq!(
                    Cue::Tick.allowed(phase, busy),
                    phase == Phase::Processing && flags == 0
                );
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn ticks_follow_intent_not_playback_or_selection() {
        let mut timers = Timers::new();
        let mut cue = ThinkingSound::default();
        for initial in [None, Some(0)] {
            cue.begin_request(initial);
            if initial.is_some() {
                cue.change(&mut timers, Phase::Listening, None);
            }
            cue.change(&mut timers, Phase::Listening, Some(1));
            cue.arm(&mut timers, Phase::Processing);
            assert!(!timers.is_set(Tk::ThinkingCue));
        }
        cue.begin_request(Some(0));
        cue.arm(&mut timers, Phase::Processing);
        assert_eq!(
            cue.change(&mut timers, Phase::Processing, None),
            (None, false)
        );
        assert!(!timers.is_set(Tk::ThinkingCue));
        let start = Instant::now();
        cue.begin_request(Some(0));
        cue.arm(&mut timers, Phase::Processing);
        advance(Duration::from_millis(2999)).await;
        tokio::select! {
            biased;
            key = timers.next() => panic!("early {key:?}"),
            () = std::future::ready(()) => {}
        }
        assert_eq!(timers.next().await, Tk::ThinkingCue);
        assert_eq!(start.elapsed(), Duration::from_secs(3));
        assert_eq!(timers.next().await, Tk::ThinkingCue);
        assert_eq!(start.elapsed(), Duration::from_secs(6));
        cue.playback = Some(PlayId(1));
        assert_eq!(
            cue.change(&mut timers, Phase::Processing, Some(1)),
            (None, false)
        );
        assert!(cue.complete(PlayId(1), true, &mut timers));
        assert_eq!(timers.next().await, Tk::ThinkingCue);
        assert_eq!(start.elapsed(), Duration::from_secs(9));
        cue.playback = Some(PlayId(2));
        cue.disarm(&mut timers);
        assert!(!cue.is_playing());
        assert!(!timers.is_set(Tk::ThinkingCue));
        assert!(!cue.complete(PlayId(2), true, &mut timers));
    }

    #[test]
    fn failed_cue_stops_the_ticks() {
        let mut timers = Timers::new();
        let mut cue = ThinkingSound::default();
        cue.begin_request(Some(0));
        cue.arm(&mut timers, Phase::Processing);
        cue.playback = Some(PlayId(3));
        assert!(!cue.complete(PlayId(4), false, &mut timers));
        assert!(timers.is_set(Tk::ThinkingCue));
        assert!(cue.complete(PlayId(3), false, &mut timers));
        assert!(!timers.is_set(Tk::ThinkingCue));
    }

    #[test]
    fn preview_replaces_only_its_own_playback_and_off_stops_it() {
        let mut timers = Timers::new();
        let mut cue = ThinkingSound::default();
        assert_eq!(cue.change(&mut timers, Phase::Idle, Some(0)), (None, true));
        cue.playback = Some(PlayId(7));
        assert_eq!(
            cue.change(&mut timers, Phase::Idle, Some(1)),
            (Some(PlayId(7)), true)
        );
        cue.playback = Some(PlayId(8));
        assert!(!cue.complete(PlayId(7), true, &mut timers));
        assert!(cue.is_playing());
        assert!(cue.complete(PlayId(8), true, &mut timers));
        assert!(!cue.is_playing());
        cue.playback = Some(PlayId(10));
        assert_eq!(
            cue.change(&mut timers, Phase::Idle, None),
            (Some(PlayId(10)), false)
        );
        assert!(!cue.is_playing());
        cue.begin_request(Some(1));
        cue.arm(&mut timers, Phase::Processing);
        cue.playback = Some(PlayId(9));
        assert_eq!(
            cue.change(&mut timers, Phase::Processing, None),
            (Some(PlayId(9)), false)
        );
        assert!(!timers.is_set(Tk::ThinkingCue));
    }
}
