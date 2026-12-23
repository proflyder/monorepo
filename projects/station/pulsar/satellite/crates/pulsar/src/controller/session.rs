use std::mem;

use pulsar_audio::endpoint::EndOfSpeech;
use pulsar_esphome::VaEvent;
use pulsar_media::PlayState;
use pulsar_metrics::RunKind;

use super::logic::{self, Followup, Phase, RunBinding};
use super::{AnnounceId, DialogId, EarconSeq, LISTEN_TIMEOUT_MS, PROCESS_TIMEOUT_MS, WakeRecord};

pub enum DialogPhase {
    Listening { gate: EndOfSpeech },
    Processing,
    Speaking { played: bool },
}

pub struct Dialog {
    phase: DialogPhase,
    started_ms: i64,
    run: RunKind,
    tts_url: String,
}

#[derive(Default)]
pub struct Session {
    current_id: DialogId,
    dialog: Option<Dialog>,
    run: RunBinding,
    followup: Followup,
    stop_sent: bool,
    report_owed: bool,
    announce: Option<AnnounceId>,
    announce_seq: AnnounceId,
    earcon: Option<EarconSeq>,
    earcon_seq: EarconSeq,
    voice_run: u64,
    record: Option<WakeRecord>,
    music_paused_ms: Option<i64>,
    sendspin_ended_ms: Option<i64>,
}

impl Session {
    pub fn phase(&self) -> Phase {
        match self.dialog.as_ref().map(|d| &d.phase) {
            None => Phase::Idle,
            Some(DialogPhase::Listening { .. }) => Phase::Listening,
            Some(DialogPhase::Processing) => Phase::Processing,
            Some(DialogPhase::Speaking { .. }) => Phase::Speaking,
        }
    }

    pub fn current_id(&self) -> DialogId {
        self.current_id
    }

    pub fn is_listening(&self) -> bool {
        matches!(
            self.dialog.as_ref().map(|d| &d.phase),
            Some(DialogPhase::Listening { .. })
        )
    }

    pub fn is_speaking(&self) -> bool {
        matches!(
            self.dialog.as_ref().map(|d| &d.phase),
            Some(DialogPhase::Speaking { .. })
        )
    }

    pub fn tts_played(&self) -> bool {
        matches!(
            self.dialog.as_ref().map(|d| &d.phase),
            Some(DialogPhase::Speaking { played: true })
        )
    }

    pub fn in_voice_request(&self) -> bool {
        matches!(self.phase(), Phase::Listening | Phase::Processing)
    }

    pub fn announcing(&self) -> bool {
        self.announce.is_some()
    }

    pub fn closing_earcon(&self) -> bool {
        self.earcon.is_some()
    }

    pub fn wake_dialog(&self) -> bool {
        self.dialog.as_ref().is_some_and(|d| d.run == RunKind::Wake)
    }

    pub fn listen_started_ms(&self) -> i64 {
        self.dialog.as_ref().map_or(0, |d| d.started_ms)
    }

    pub fn watchdog_ms(&self) -> Option<u64> {
        match self.phase() {
            Phase::Listening => Some(LISTEN_TIMEOUT_MS),
            Phase::Processing => Some(PROCESS_TIMEOUT_MS),
            _ => None,
        }
    }

    pub fn accept(&mut self, ev: VaEvent) -> bool {
        self.run.accept(ev)
    }

    pub fn stop_due(&self) -> bool {
        (self.run.run_active || self.run.awaiting_run_start) && !self.stop_sent
    }

    pub fn mark_stop_sent(&mut self) {
        self.stop_sent = true;
    }

    pub fn stop_sent(&self) -> bool {
        self.stop_sent
    }

    pub fn run_active(&self) -> bool {
        self.run.run_active
    }

    pub fn no_run_follows(&mut self) {
        self.run.awaiting_run_start = false;
    }

    pub fn reset_run(&mut self) {
        self.run.reset();
    }

    pub fn voice_run(&self) -> u64 {
        self.voice_run
    }

    pub fn set_voice_run(&mut self, run: u64) {
        self.voice_run = run;
    }

    pub fn begin(&mut self, now: i64, run: RunKind, gate: EndOfSpeech) {
        self.current_id = self.current_id.next();
        self.stop_sent = false;
        self.followup = Followup::default();
        self.run.start();
        self.dialog = Some(Dialog {
            phase: DialogPhase::Listening { gate },
            started_ms: now,
            run,
            tts_url: String::new(),
        });
    }

    pub fn finish(&mut self) {
        self.run.awaiting_run_start = false;
        self.current_id = self.current_id.next();
        self.followup = Followup::default();
        self.dialog = None;
    }

    pub fn stop_listening(&mut self) {
        let Some(d) = &mut self.dialog else {
            return;
        };
        if matches!(d.phase, DialogPhase::Listening { .. }) {
            d.phase = DialogPhase::Processing;
        }
    }

    pub fn listening(&mut self) -> Option<(RunKind, &mut EndOfSpeech)> {
        match self.dialog.as_mut() {
            Some(Dialog {
                phase: DialogPhase::Listening { gate },
                run,
                ..
            }) => Some((*run, gate)),
            _ => None,
        }
    }

    pub fn set_tts_url(&mut self, url: &str) {
        let Some(d) = &mut self.dialog else {
            return;
        };
        url.clone_into(&mut d.tts_url);
        if let DialogPhase::Speaking { played } = &mut d.phase {
            *played = false;
        }
    }

    pub fn update_tts_url(&mut self, url: &str) {
        if url.is_empty() {
            return;
        }
        if let Some(d) = &mut self.dialog {
            url.clone_into(&mut d.tts_url);
        }
    }

    pub fn take_tts(&mut self) -> Option<(DialogId, String)> {
        let Some(d) = &mut self.dialog else {
            return None;
        };
        if matches!(d.phase, DialogPhase::Speaking { played: true }) || d.tts_url.is_empty() {
            return None;
        }
        d.phase = DialogPhase::Speaking { played: true };
        Some((self.current_id, mem::take(&mut d.tts_url)))
    }

    pub fn owe_tts_report(&mut self) {
        self.report_owed = true;
    }

    pub fn take_tts_report(&mut self) -> bool {
        mem::take(&mut self.report_owed)
    }

    pub fn drop_tts_report(&mut self) {
        self.report_owed = false;
    }

    pub fn followup_on_event(&mut self, ev: VaEvent, continue_conversation: bool) {
        self.followup.on_event(ev, continue_conversation);
    }

    pub fn followup(&self) -> Followup {
        self.followup
    }

    pub fn set_followup(&mut self, followup: Followup) {
        self.followup = followup;
    }

    pub fn followup_awaiting_speech(&self) -> bool {
        self.followup.awaiting_speech()
    }

    pub fn followup_window_ms(&self, seconds: u32) -> Option<u64> {
        self.followup.window_ms(seconds)
    }

    pub fn reset_followup(&mut self) {
        self.followup = Followup::default();
    }

    pub fn set_record(&mut self, record: Option<WakeRecord>) {
        self.record = record;
    }

    pub fn mark_wake_cancelled(&mut self) {
        if let Some(rec) = &mut self.record {
            rec.cancelled = true;
        }
    }

    pub fn record_stt(&mut self, text: &str) {
        if let Some(rec) = &mut self.record {
            rec.stt = Some(text.to_owned());
        }
    }

    pub fn record_arbiter_lost(&mut self) {
        if let Some(rec) = &mut self.record {
            rec.arbiter_lost = true;
        }
    }

    pub fn record_error(&mut self) {
        if let Some(rec) = &mut self.record {
            rec.error = true;
        }
    }

    pub fn take_record(&mut self) -> Option<WakeRecord> {
        self.record.take()
    }

    #[cfg(test)]
    pub fn announce_id(&self) -> Option<AnnounceId> {
        self.announce
    }

    pub fn start_announce(&mut self) -> AnnounceId {
        let seq = self.announce_seq.next();
        self.announce_seq = seq;
        self.announce = Some(seq);
        seq
    }

    pub fn finish_announce(&mut self, seq: AnnounceId) -> bool {
        if self.announce == Some(seq) {
            self.announce = None;
            true
        } else {
            false
        }
    }

    pub fn interrupt_announce(&mut self) {
        self.announce = None;
    }

    pub fn start_earcon(&mut self) -> EarconSeq {
        let seq = self.earcon_seq.next();
        self.earcon_seq = seq;
        self.earcon = Some(seq);
        seq
    }

    pub fn finish_earcon(&mut self, seq: EarconSeq) -> bool {
        if self.earcon == Some(seq) {
            self.earcon = None;
            true
        } else {
            false
        }
    }

    pub fn on_music_state(&mut self, s: PlayState, now: i64) {
        match s {
            PlayState::Paused => self.music_paused_ms = Some(now),
            PlayState::Loading | PlayState::Playing => self.sendspin_ended_ms = None,
            _ => {}
        }
    }

    pub fn on_sendspin_stream(&mut self, active: bool, taken_over: bool, now: i64) {
        self.sendspin_ended_ms = (!active && !taken_over).then_some(now);
    }

    pub fn owns_music(
        &self,
        now: i64,
        music: PlayState,
        sendspin_streaming: bool,
        sendspin_connected: bool,
    ) -> bool {
        logic::owns_music(
            now,
            music,
            self.music_paused_ms,
            sendspin_streaming,
            sendspin_connected,
            self.sendspin_ended_ms,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processing_gets_the_long_watchdog() {
        let mut s = Session::default();
        s.begin(0, RunKind::Followup, EndOfSpeech::new(None));
        assert_eq!(s.phase(), Phase::Listening);
        assert_eq!(s.watchdog_ms(), Some(LISTEN_TIMEOUT_MS));
        assert!(s.listening().is_some());
        s.stop_listening();
        assert!(s.listening().is_none());
        assert_eq!(s.phase(), Phase::Processing);
        assert_eq!(s.watchdog_ms(), Some(PROCESS_TIMEOUT_MS));
    }
}
