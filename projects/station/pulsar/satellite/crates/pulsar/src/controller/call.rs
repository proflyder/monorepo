use pulsar_call::{CallEvent, CallPhase};
use pulsar_core::now_ms;
use pulsar_media::Channel;
use tracing::info;

use super::logic::Phase;
use super::{Controller, earcons};

impl Controller {
    pub(super) fn on_call_event(&mut self, ev: Option<CallEvent>) {
        let Some(ev) = ev else {
            self.rx.call = None;
            return;
        };
        match ev {
            CallEvent::Incoming { .. } => {
                if self.call_active {
                    return;
                }
                self.call_active = true;
                self.call_started_ms = now_ms();
                pulsar_metrics::set_call_active(true);
                pulsar_metrics::call_incoming();
                info!("call: incoming, station answers");
                self.end_dialog_for_call();
                self.update_detection();
                self.deps.call.set_muted(self.mic_muted());
                self.call_paused = self.music_pause();
                self.deps.player.play(
                    Channel::Announce,
                    vec![earcons::path(self.model.earcons.timer)],
                );
                self.update_ui();
            }
            CallEvent::Active => {
                if self.call_active {
                    info!("call: media active");
                    self.deps.player.stop(Channel::Announce);
                    self.update_ui();
                }
            }
            CallEvent::Ended => {
                if !self.call_active {
                    return;
                }
                self.call_active = false;
                pulsar_metrics::set_call_active(false);
                pulsar_metrics::call_ended((now_ms() - self.call_started_ms) as f64 / 1000.0);
                info!("call: ended");
                self.deps.player.stop(Channel::Announce);
                self.settle_audio();
                self.update_detection();
                if let Some(source) = self.call_paused.take() {
                    self.music_resume(source);
                }
                self.resume_ring();
                self.update_ui();
                self.publish_media();
            }
        }
    }

    fn end_dialog_for_call(&mut self) {
        self.cancel_arbitration();
        if self.session.phase() != Phase::Idle {
            self.mark_wake_cancelled();
            self.interrupt_speech();
            self.finish_interaction();
        }
        if self.timers_ha.ringing() {
            self.ring_timer();
        }
    }

    #[cfg(test)]
    pub(super) fn in_call(&self) -> bool {
        self.call_active
    }

    pub(super) fn call_phase(&self) -> CallPhase {
        self.deps.call.phase()
    }
}
