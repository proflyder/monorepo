use std::collections::HashMap;

use pulsar_audio::endpoint::{EndOfSpeech, EndpointPrior};
use pulsar_bt::{BtAction, Playback};
use pulsar_core::{ClockShot, UiState, now_ms};
use pulsar_esphome::{AnnounceRequest, ButtonEvent, VaEvent};
use pulsar_media::{Channel, PlayId, PlayState};
use pulsar_metrics::{EndedBy, PipelineResult};
use pulsar_sendspin::Transport;
use tracing::{debug, info, warn};

use super::earcons;
use super::listening::{self, RunStart};
use super::logic::{self, Phase, VoiceCommand};
use super::media::MusicSource;
use super::stages::StageClock;
use super::wake::{ClaimToken, Decision};
use super::{Controller, LISTEN_LIMIT_MS, Pending, RESUME_LISTEN_MS, RunMetric, Tk, WakeRecord};

impl Controller {
    fn arbitration_on(&self) -> bool {
        self.st.nearest_answers && self.deps.arbiter.ok()
    }

    pub(super) fn play_announce(&mut self, urls: Vec<String>, done: Pending) {
        let speech = !matches!(done, Pending::Earcon { .. } | Pending::Ring);
        self.set_announce_speech(speech);
        pulsar_metrics::playback_started(done.playback_kind());
        let id = self.deps.player.play(Channel::Announce, urls);
        self.pending.insert(id, done);
    }

    pub(super) fn play_done(&mut self, p: Pending, ok: bool) {
        pulsar_metrics::playback_finished(p.playback_kind(), ok);
        match p {
            Pending::Tts { dialog } => {
                if dialog == self.session.current_id() && self.session.is_speaking() {
                    self.tts_finished(ok);
                }
                self.resume_ring();
            }
            Pending::Earcon { seq } => {
                if !self.session.finish_earcon(seq) {
                    return;
                }
                self.settle_audio();
            }
            Pending::Announce { conv, seq } => {
                self.deps.ha.voice_announce_finished(ok);
                if self.session.finish_announce(seq) {
                    if ok
                        && conv
                        && self.phase() == Phase::Idle
                        && !self.timers_ha.ringing()
                        && !self.mic_muted()
                    {
                        self.start_pipeline(&RunStart::Conversation);
                    }
                    self.end_announce();
                }
                self.resume_ring();
            }
            Pending::MediaAnnounce { seq } => {
                if self.session.finish_announce(seq) {
                    self.end_announce();
                }
                self.resume_ring();
            }
            Pending::Ring => {
                if self.timers_ha.ringing() && !self.timers.is_set(Tk::RingTick) {
                    self.timers.set(Tk::RingTick, 300);
                }
            }
        }
    }

    pub(super) fn on_voice_subscribed(&mut self, subscribed: bool) {
        info!(
            "voice assistant {}",
            if subscribed {
                "subscribed"
            } else {
                "unsubscribed"
            }
        );
        if !subscribed {
            self.voice_link_lost();
        }
    }

    pub(super) fn voice_link_lost(&mut self) {
        self.session.reset_run();
        self.session.reset_followup();
        self.session.drop_tts_report();
        if self.session.in_voice_request() {
            self.run_result = Some(PipelineResult::Error);
            self.mark_wake_cancelled();
            self.finish_interaction();
        }
    }

    pub(super) fn on_wake(
        &mut self,
        phrase: &str,
        level_db: f32,
        preroll: Vec<i16>,
        endpoint_prior: Option<EndpointPrior>,
        event_id: Option<String>,
    ) {
        if self.mic_muted() {
            return;
        }
        info!("wake word '{phrase}', level {level_db:.1} dB");
        let phrase = logic::wake_word_phrase(&self.st.wake_word).to_owned();
        let phrase = phrase.as_str();
        let rec = event_id.map(WakeRecord::new);
        if self.timers_ha.ringing() {
            self.drop_claim();
            if self.arbitration_on() {
                self.deps
                    .arbiter
                    .claim(&self.st.wake_word, level_db, true, false);
            }
            return self.stop_timer_ring();
        }
        self.drop_claim();
        if !self.arbitration_on() || !self.deps.ha.voice_subscribed() {
            return self.answer_wake(phrase, &preroll, &[], endpoint_prior, rec);
        }
        let busy = self.session.is_speaking() || self.session.announcing();
        let claim = self
            .deps
            .arbiter
            .claim(&self.st.wake_word, level_db, busy, true);
        self.wake.start(
            claim,
            phrase.to_owned(),
            level_db,
            preroll,
            endpoint_prior,
            rec,
        );
        self.settle_audio();
        self.update_ui();
    }

    fn answer_wake(
        &mut self,
        phrase: &str,
        preroll: &[i16],
        live: &[i16],
        endpoint_prior: Option<EndpointPrior>,
        rec: Option<WakeRecord>,
    ) {
        if self.timers_ha.ringing() {
            return self.stop_timer_ring();
        }
        if self.session.in_voice_request() {
            info!("wake word: replacing the active dialog");
            self.interrupt_speech();
            self.mark_wake_cancelled();
            self.end_dialog();
            self.error_shown = false;
            self.arm_watchdog();
        } else if self.session.is_speaking() || self.session.announcing() {
            self.mark_wake_cancelled();
            self.finish_wake_rec();
            self.interrupt_speech();
            self.count_current_run();
        }
        self.session.set_record(rec);
        self.start_pipeline(&RunStart::Wake {
            phrase,
            preroll,
            live,
            prior: endpoint_prior,
        });
        if !self.session.is_listening() {
            self.mark_wake_cancelled();
            self.finish_wake_rec();
        }
    }

    pub(super) fn on_arbiter_decided(
        &mut self,
        claim_id: ClaimToken,
        won: bool,
        best: &pulsar_arbiter::Claim,
        peers: usize,
    ) {
        let Some(decision) = self.wake.decided(claim_id, won, best, peers) else {
            return;
        };
        match decision {
            Decision::Lost {
                best,
                level_db,
                record,
            } => {
                self.finish_wake(record);
                info!(
                    "wake word: {} answers ({}{:.1} dB, ours {:.1} dB)",
                    best.station,
                    if best.busy { "busy, " } else { "" },
                    best.level_db,
                    level_db
                );
                self.wake.lost(now_ms());
                self.settle_audio();
                self.update_ui();
            }
            Decision::Won {
                phrase,
                preroll,
                live,
                endpoint,
                record,
                peers,
            } => {
                info!("wake word: this station answers ({peers} other station(s) heard it)");
                self.answer_wake(&phrase, &preroll, &live, endpoint, record);
            }
        }
    }

    pub(super) fn cancel_arbitration(&mut self) {
        self.drop_claim();
        self.settle_audio();
    }

    fn drop_claim(&mut self) {
        if !self.wake.is_claiming() {
            return;
        }
        let record = self.wake.cancel();
        self.finish_wake(record);
        self.deps.arbiter.cancel();
    }

    pub(super) fn start_pipeline(&mut self, start: &RunStart<'_>) {
        self.drop_claim();
        self.timers.cancel(Tk::FollowupWait);
        if !self.deps.ha.voice_subscribed() {
            self.settle_audio();
            warn!("wake ignored: Home Assistant voice assistant not subscribed");
            self.show_ui(UiState::Error);
            self.timers.set(Tk::UiAfterNotSubscribed, 1500);
            return;
        }
        let phrase = start.phrase();
        let explicit = start.explicit();
        info!("starting voice pipeline (wake='{phrase}')");
        self.begin_thinking_request();
        let wake_sound = self.st.wake_sound
            && (explicit || !self.session.announcing() && !self.session.closing_earcon());
        self.wake.clear();
        let started = now_ms();
        self.wake_level.remember(started, start.prior());
        let mut gate = EndOfSpeech::new(self.wake_level.recent(started));
        for pcm in start.recorded() {
            gate.push(pcm, true);
        }
        if !gate.armed() {
            info!("local end of speech: no recent wake level, waiting for HA to hear speech");
        }
        self.session.begin(started, start.kind(), gate);
        if self.local_endpointing && matches!(start, RunStart::Conversation) {
            self.session.set_followup(logic::Followup::conversation());
        }
        self.run_metric = Some(RunMetric {
            started_ms: started,
            wake: !phrase.is_empty(),
            answer_started: false,
            stages: Some(StageClock::default()),
        });
        if self.local_endpointing {
            self.timers.set(Tk::ListenLimit, LISTEN_LIMIT_MS);
        }
        self.run_result = None;
        self.settle_audio();
        match logic::wake_cue(explicit, wake_sound) {
            logic::WakeCue::Keep => {}
            logic::WakeCue::Sound => {
                let sound = earcons::path(self.model.earcons.wake);
                self.set_announce_speech(false);
                self.deps.player.play(Channel::Announce, vec![sound]);
            }
            logic::WakeCue::Cut => self.deps.player.stop(Channel::Announce),
        }
        self.send_tts_report(false);
        let run = self.deps.ha.voice_request_start(phrase);
        self.session.set_voice_run(run);
        for chunk in start.recorded().into_iter().flat_map(|pcm| pcm.chunks(512)) {
            self.deps.ha.voice_send_audio(chunk.to_vec());
        }
        self.arm_watchdog();
        self.update_ui();
    }

    pub(super) fn end_listening(&mut self, by: EndedBy) {
        self.report_listening(Some(by));
        self.close_listening();
    }

    fn report_listening(&mut self, by: Option<EndedBy>) {
        let Some((run, gate)) = self.session.listening() else {
            return;
        };
        listening::log_end(run, by, gate);
        let since_voice = gate.heard().since_voice_ms;
        if let Some(by) = by {
            (self.listening_ended)(run, by, since_voice.map(|ms| f64::from(ms) / 1000.0));
        }
    }

    fn stop_streaming(&mut self) {
        self.report_listening(None);
        self.close_listening();
    }

    fn close_listening(&mut self) {
        self.timers.cancel(Tk::FollowupWait);
        self.timers.cancel(Tk::ListenLimit);
        self.session.stop_listening();
        self.settle_audio();
    }

    pub(super) fn on_listening_audio(&mut self, pcm: Vec<i16>) {
        let earcon = matches!(
            self.deps.player.state(Channel::Announce),
            PlayState::Playing | PlayState::Loading
        );
        let Some((_, gate)) = self.session.listening() else {
            return;
        };
        let ended = gate.push(&pcm, earcon);
        let speech = gate.speech();
        self.deps.ha.voice_send_audio(pcm);
        if !self.local_endpointing {
            return;
        }
        if speech {
            self.timers.cancel(Tk::FollowupWait);
        }
        if ended {
            self.end_phrase(EndedBy::Local);
        }
    }

    pub(super) fn end_phrase(&mut self, by: EndedBy) {
        if self.session.stop_sent() || !self.session.is_listening() {
            return;
        }
        self.deps.ha.voice_send_audio_end();
        self.with_stages(StageClock::phrase_ended);
        self.end_listening(by);
        self.arm_watchdog();
        self.update_ui();
    }

    pub(super) fn mark_wake_cancelled(&mut self) {
        self.session.mark_wake_cancelled();
    }

    fn finish_wake(&mut self, rec: Option<WakeRecord>) {
        let Some(rec) = rec else { return };
        self.deps
            .frontend
            .wake_event_outcome(&rec.id, rec.outcome(), rec.stt.as_deref());
    }

    fn finish_wake_rec(&mut self) {
        let rec = self.session.take_record();
        self.finish_wake(rec);
    }

    pub(super) fn on_voice_event(&mut self, ev: VaEvent, data: &HashMap<String, String>) {
        let code = ev.code();
        if ev != VaEvent::IntentProgress {
            info!("voice event {code}");
        }
        if !self.session.accept(ev) {
            debug!("voice event {code}: from the replaced run, ignored");
            return;
        }
        if self.session.phase() == Phase::Idle {
            if ev == VaEvent::TtsStart {
                self.session.owe_tts_report();
                self.send_tts_report(false);
            }
            debug!("voice event {code}: dialog already ended, ignored");
            return;
        }
        self.with_stages(|stages, now| stages.on_event(ev, now));
        self.session.followup_on_event(
            ev,
            data.get("continue_conversation").is_some_and(|v| v == "1"),
        );
        match ev {
            VaEvent::RunStart => self.session.set_tts_url(get(data, "url")),
            VaEvent::SttStart => self.on_stt_start(),
            VaEvent::SttVadStart => self.on_ha_heard_speech(),
            VaEvent::SttVadEnd => self.finish_phrase(),
            VaEvent::SttEnd => self.on_stt_end(get(data, "text")),
            VaEvent::IntentStart => self.on_intent_start(),
            VaEvent::IntentProgress => {
                if get(data, "tts_start_streaming") == "1" {
                    self.play_tts();
                }
            }
            VaEvent::TtsStart => self.session.owe_tts_report(),
            VaEvent::TtsEnd => {
                self.session.update_tts_url(get(data, "url"));
                self.play_tts();
            }
            VaEvent::Error => {
                self.on_voice_error(data);
                if !self.session.run_active() {
                    self.finish_interaction();
                }
            }
            VaEvent::RunEnd => {
                self.stop_thinking_sound();
                if !self.session.is_listening() {
                    self.run_result.get_or_insert(PipelineResult::Ok);
                }
                self.stop_streaming();
                if !self.session.tts_played() {
                    self.record_stages();
                    self.finish_interaction();
                }
            }
            _ => {}
        }
        self.arm_watchdog();
    }

    fn on_stt_start(&mut self) {
        if let Some(run) = self.run_metric
            && run.wake
        {
            pulsar_metrics::observe_wake_to_stt((now_ms() - run.started_ms) as f64 / 1000.0);
        }
        if self.session.is_listening()
            && let Some(ms) = self.session.followup_window_ms(self.st.followup_duration_s)
        {
            self.timers.set(Tk::FollowupWait, ms);
        }
    }

    fn on_ha_heard_speech(&mut self) {
        self.timers.cancel(Tk::FollowupWait);
        if let Some((_, gate)) = self.session.listening() {
            gate.ha_heard_speech();
        }
    }

    fn finish_phrase(&mut self) {
        self.end_listening(EndedBy::Ha);
        self.update_ui();
    }

    fn on_stt_end(&mut self, text: &str) {
        self.session.record_stt(text);
        if self.session.in_voice_request()
            && self.session.wake_dialog()
            && self.deps.bluetooth.is_some()
            && let Some(on) = logic::stt_bluetooth(text)
        {
            info!(
                "voice command: Bluetooth speaker {}",
                if on { "on" } else { "off" }
            );
            self.set_bluetooth(on);
            self.run_result = Some(PipelineResult::Ok);
            return self.cancel_dialog();
        }
        if self.session.in_voice_request()
            && logic::stt_stop_action(text, self.session.wake_dialog())
                == logic::SttStopAction::Cancel
        {
            info!("voice command: stop word in STT text");
            if self.timers_ha.ringing() {
                self.stop_timer_ring();
            }
            return self.cancel_dialog();
        }
        self.finish_phrase();
    }

    fn on_intent_start(&mut self) {
        if self.session.is_listening() {
            self.end_listening(EndedBy::Ha);
        }
        self.start_thinking_sound();
        self.update_ui();
    }

    fn on_voice_error(&mut self, data: &HashMap<String, String>) {
        let _ = self.take_stages();
        self.stop_thinking_sound();
        let code = get(data, "code");
        if code == "duplicate_wake_up_detected" {
            info!("pipeline: another satellite answers this wake word (HA duplicate wake-up)");
            self.session.record_arbiter_lost();
            self.run_result = Some(PipelineResult::Cancelled);
            self.stop_streaming();
        } else if code == "stt-no-text-recognized" {
            info!("pipeline: no speech recognized, treating as cancel");
            self.session.record_stt("");
            self.run_result = Some(PipelineResult::Cancelled);
            self.end_listening(EndedBy::Ha);
        } else {
            warn!("pipeline error: {} {}", code, get(data, "message"));
            self.run_result = Some(PipelineResult::Error);
            self.session.record_error();
            self.stop_streaming();
            self.error_shown = true;
            self.show_ui(UiState::Error);
            let sound = earcons::path(self.model.earcons.error);
            self.play_closing_earcon(sound);
        }
    }

    fn play_tts(&mut self) {
        let Some((dialog, url)) = self.session.take_tts() else {
            return;
        };
        self.thinking_yields_to_answer();
        self.observe_answer_start();
        self.run_result.get_or_insert(PipelineResult::Ok);
        self.with_stages(StageClock::answer_ready);
        self.update_ui();
        self.play_announce(vec![url], Pending::Tts { dialog });
    }

    fn tts_finished(&mut self, ok: bool) {
        self.send_tts_report(ok);
        if ok {
            self.record_stages();
        }
        let followup = self.session.followup();
        if followup.should_continue(
            ok,
            self.st.followup_duration_s,
            self.timers_ha.ringing() || self.mic_muted(),
        ) {
            self.count_current_run();
            self.start_pipeline(&RunStart::Followup);
            if self.session.is_listening() {
                self.session.set_followup(followup.next_turn());
            }
            return;
        }
        self.finish_interaction();
    }

    fn send_tts_report(&mut self, ok: bool) {
        if !self.session.take_tts_report()
            || self
                .pending
                .values()
                .any(|p| matches!(p, Pending::Announce { .. }))
        {
            return;
        }
        info!("pipeline: answer finished reported to HA (ok={ok})");
        self.deps.ha.voice_answer_finished(ok);
    }

    fn end_dialog(&mut self) {
        self.stop_thinking_sound();
        self.report_listening(None);
        self.count_current_run();
        self.timers.cancel(Tk::FollowupWait);
        self.timers.cancel(Tk::ListenLimit);
        if self.session.stop_due() {
            self.deps.ha.voice_request_stop();
            self.session.mark_stop_sent();
        }
        self.session.no_run_follows();
        self.send_tts_report(false);
        self.session.finish();
        self.finish_wake_rec();
    }

    pub(super) fn finish_interaction(&mut self) {
        self.end_dialog();
        self.settle_audio();
        self.arm_watchdog();
        if self.error_shown {
            self.error_shown = false;
            self.timers.set(Tk::UiAfterError, 1200);
        } else {
            self.update_ui();
        }
    }

    pub(super) fn abort_dialog(&mut self, why: &str) {
        self.run_result.get_or_insert(PipelineResult::Error);
        warn!("voice pipeline: {why}");
        self.error_shown = true;
        self.show_ui(UiState::Error);
        self.mark_wake_cancelled();
        self.finish_interaction();
    }

    pub(super) fn on_voice_start_failed(&mut self, run: u64) {
        if run != self.session.voice_run() || !self.session.in_voice_request() {
            return;
        }
        self.session.no_run_follows();
        self.abort_dialog("Home Assistant refused to start it");
    }

    pub(super) fn on_voice_audio_overflow(&mut self, run: u64) {
        if run != self.session.voice_run() || !self.session.in_voice_request() {
            return;
        }
        self.session.mark_stop_sent();
        self.abort_dialog("network too slow for the microphone audio");
    }

    fn observe_answer_start(&mut self) {
        let now = now_ms();
        if let Some(latency) = self
            .run_metric
            .as_mut()
            .and_then(|run| run.answer_latency(now))
        {
            pulsar_metrics::observe_wake_to_answer(latency);
        }
    }

    fn with_stages(&mut self, update: impl FnOnce(&mut StageClock, i64)) {
        if let Some(stages) = self.run_metric.as_mut().and_then(|run| run.stages.as_mut()) {
            update(stages, now_ms());
        }
    }

    fn take_stages(&mut self) -> Option<StageClock> {
        self.run_metric.as_mut()?.stages.take()
    }

    fn record_stages(&mut self) {
        if let Some(stages) = self.take_stages() {
            for (stage, seconds) in stages.finished() {
                (self.observe_stage)(stage, seconds);
            }
        }
    }

    pub(super) fn on_announce_started(&mut self, id: PlayId) {
        if let Some(Pending::Tts { dialog }) = self.pending.get(&id)
            && *dialog == self.session.current_id()
        {
            self.with_stages(StageClock::playback_started);
        }
    }

    fn count_current_run(&mut self) {
        let result = self.run_result.take().unwrap_or(PipelineResult::Cancelled);
        if self.run_metric.take().is_some() {
            (self.pipeline_finished)(result);
        }
    }

    fn arm_watchdog(&mut self) {
        self.timers.cancel(Tk::Watchdog);
        if let Some(ms) = self.session.watchdog_ms() {
            self.timers.set(Tk::Watchdog, ms);
        }
    }

    pub(super) fn interrupt_speech(&mut self) {
        self.deps.player.stop(Channel::Announce);
        if self.session.announcing() {
            self.session.interrupt_announce();
        }
    }

    pub(super) fn play_closing_earcon(&mut self, path: String) {
        let seq = self.session.start_earcon();
        self.play_announce(vec![path], Pending::Earcon { seq });
    }

    fn cancel_dialog(&mut self) {
        self.interrupt_speech();
        self.play_closing_earcon(earcons::path(self.model.earcons.cancel));
        self.mark_wake_cancelled();
        self.finish_interaction();
    }

    pub(super) fn action_button(&mut self) {
        if self.timers_ha.ringing() {
            return self.stop_timer_ring();
        }
        if self.session.in_voice_request() {
            return self.cancel_dialog();
        }
        if self.session.is_speaking() || self.session.announcing() {
            self.mark_wake_cancelled();
            self.interrupt_speech();
            return self.finish_interaction();
        }
        self.start_pipeline(&RunStart::Button);
    }

    pub(super) fn on_announce(&mut self, req: AnnounceRequest) {
        info!(
            "announce: '{}'{}",
            req.text,
            if self.session.phase() == Phase::Idle {
                ""
            } else {
                " (during a dialog)"
            }
        );
        let mut urls = Vec::with_capacity(2);
        if !req.preannounce_media_id.is_empty() {
            urls.push(req.preannounce_media_id);
        }
        urls.push(req.media_id);
        let seq = self.session.start_announce();
        self.settle_audio();
        self.update_ui();
        self.publish_media();
        self.play_announce(
            urls,
            Pending::Announce {
                conv: req.start_conversation,
                seq,
            },
        );
    }

    pub(super) fn end_announce(&mut self) {
        self.settle_audio();
        self.update_ui();
        self.publish_media();
    }

    pub(super) fn settle_commands(&mut self) {
        let music = self.music_playing();
        let paused = self.owns_music() || self.bluetooth_playback() == Some(Playback::Paused);
        if music {
            self.music_was_playing = true;
            self.timers.cancel(Tk::ResumeWindow);
        } else if paused && self.music_was_playing {
            self.music_was_playing = false;
            self.timers.set(Tk::ResumeWindow, RESUME_LISTEN_MS);
        }
        let resumable = paused && self.timers.is_set(Tk::ResumeWindow);
        let dialog = self.session.in_voice_request() || self.wake.is_claiming();
        let on = !self.mic_muted()
            && !self.call_active
            && !dialog
            && (music || self.sounding() || resumable);
        if self.commands != on {
            self.commands = on;
            self.deps.frontend.set_commands(on);
        }
    }

    fn music_playing(&self) -> bool {
        matches!(
            self.deps.player.state(Channel::Music),
            PlayState::Playing | PlayState::Loading
        ) || self.sendspin_streaming()
            || self.bluetooth_playing()
    }

    fn sounding(&self) -> bool {
        self.session.is_speaking() || self.session.announcing() || self.timers_ha.ringing()
    }

    fn owns_music(&self) -> bool {
        self.session.owns_music(
            now_ms(),
            self.deps.player.state(Channel::Music),
            self.sendspin_streaming(),
            self.deps.sendspin.as_ref().is_some_and(|ss| ss.connected()),
        )
    }

    pub(super) fn music_pause(&self) -> Option<MusicSource> {
        if let Some(bt) = self.deps.bluetooth.as_ref().filter(|bt| bt.playing()) {
            bt.avr(BtAction::Pause);
            return Some(MusicSource::Bluetooth);
        }
        let sendspin = self.deps.sendspin.as_ref().filter(|ss| ss.streaming());
        if let Some(ss) = sendspin {
            ss.transport(Transport::Pause);
        }
        if matches!(
            self.deps.player.state(Channel::Music),
            PlayState::Playing | PlayState::Loading
        ) {
            self.deps.player.pause(Channel::Music);
            return Some(MusicSource::Player);
        }
        sendspin.map(|_| MusicSource::Sendspin)
    }

    pub(super) fn music_resume(&self, source: MusicSource) {
        match source {
            MusicSource::Bluetooth => {
                if let Some(bt) = &self.deps.bluetooth {
                    bt.avr(BtAction::Play);
                }
            }
            MusicSource::Player => self.deps.player.resume(Channel::Music),
            MusicSource::Sendspin => {
                let accepted = self
                    .deps
                    .sendspin
                    .as_ref()
                    .is_some_and(|ss| ss.transport(Transport::Play));
                if !accepted {
                    warn!("paused music was not resumed: the Sendspin server refused");
                }
            }
        }
    }

    fn paused_source(&self) -> MusicSource {
        if self.deps.player.state(Channel::Music) == PlayState::Paused {
            MusicSource::Player
        } else {
            MusicSource::Sendspin
        }
    }

    pub(super) fn on_command(&mut self, word: &str) {
        if self.mic_muted() {
            return;
        }
        let Some(c) = logic::command_of(word) else {
            return;
        };
        let now = now_ms();
        if self.wake.blocked(now) {
            info!("voice command '{word}' ignored: another station answers this wake word");
            return;
        }
        if self.session.in_voice_request() || self.wake.is_claiming() {
            let after_wake = logic::after_wake(
                self.session.phase(),
                self.session.wake_dialog(),
                now,
                self.session.listen_started_ms(),
            );
            info!(
                "voice command '{word}' left to Home Assistant during a voice request{}",
                if after_wake { " (after wake word)" } else { "" }
            );
            return;
        }
        let sounding = self.sounding();
        let resumes = c == VoiceCommand::Resume && self.timers.is_set(Tk::ResumeWindow);
        if !sounding && !self.music_playing() && !resumes {
            debug!("voice command '{word}' ignored: nothing is playing");
            return;
        }
        let local_music = self.owns_music();
        let bluetooth_action = match c {
            VoiceCommand::Pause => Some(BtAction::Pause),
            VoiceCommand::Resume => Some(BtAction::Play),
            VoiceCommand::Next => Some(BtAction::Next),
            VoiceCommand::Prev => Some(BtAction::Previous),
            VoiceCommand::Stop | VoiceCommand::Louder | VoiceCommand::Quieter => None,
        }
        .filter(|_| self.bluetooth_transport_source(local_music).is_some());
        let owns_music = local_music
            || bluetooth_action.is_some()
            || (matches!(c, VoiceCommand::Louder | VoiceCommand::Quieter)
                && self.bluetooth_playback().is_some());
        if !logic::command_allowed(c, sounding, owns_music) {
            info!("voice command '{word}' ignored: not for this station");
            return;
        }
        info!("voice command '{word}'");
        if let Some(action) = bluetooth_action
            && let Some(bt) = self.bluetooth_transport_source(local_music)
        {
            bt.avr(action);
            if action == BtAction::Pause {
                self.deps.display.clock.play(ClockShot::Pause);
            }
            return;
        }
        match c {
            VoiceCommand::Stop => self.stop_word(),
            VoiceCommand::Pause => {
                if self.music_pause().is_some() {
                    self.deps.display.clock.play(ClockShot::Pause);
                }
            }
            VoiceCommand::Resume => self.music_resume(self.paused_source()),
            VoiceCommand::Louder | VoiceCommand::Quieter => {
                let up = c == VoiceCommand::Louder;
                self.set_volume(pulsar_core::volume::step_alice(self.st.volume, up), true);
            }
            VoiceCommand::Next | VoiceCommand::Prev => {
                let (t, shot) = if c == VoiceCommand::Next {
                    (Transport::Next, ClockShot::Next)
                } else {
                    (Transport::Previous, ClockShot::Previous)
                };
                if self
                    .deps
                    .sendspin
                    .as_ref()
                    .is_some_and(|ss| ss.transport(t))
                {
                    self.deps.display.clock.play(shot);
                } else if c == VoiceCommand::Prev {
                    if !self.deps.ha.voice_subscribed() {
                        info!("'{word}' ignored: Home Assistant is not connected");
                        return;
                    }
                    info!("'{word}' handed over to Home Assistant");
                    self.deps.ha.fire_button(ButtonEvent::VoicePrevious);
                    self.deps.display.clock.play(shot);
                } else {
                    info!("'{word}' ignored: no Sendspin queue to skip in");
                }
            }
        }
    }

    fn stop_word(&mut self) {
        if self.timers_ha.ringing() {
            self.stop_timer_ring();
        } else if self.session.is_speaking() {
            self.mark_wake_cancelled();
            self.interrupt_speech();
            self.finish_interaction();
        } else if self.session.announcing() {
            self.mark_wake_cancelled();
            self.interrupt_speech();
            self.settle_audio();
            self.update_ui();
        } else if self.music_pause().is_some() {
            self.deps.display.clock.play(ClockShot::Pause);
        }
    }
}

fn get<'a>(data: &'a HashMap<String, String>, key: &str) -> &'a str {
    data.get(key).map_or("", String::as_str)
}
