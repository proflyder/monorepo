use pulsar_bt::{BtAction, BtEvent, Playback};
use pulsar_core::ClockShot;
use pulsar_esphome::{SwitchId, TextSensorId};
use pulsar_media::{Channel, PlayState};
use tracing::{info, warn};

use super::ports::Bluetooth;
use super::{Controller, earcons, logic};

const CONNECTED_CUE: &str = "common/bluetooth_turning_on_jingle.opus";
const DISCONNECTED_CUE: &str = "common/bluetooth_turning_off_jingle.opus";

impl Controller {
    pub(super) fn on_bluetooth(&mut self, BtEvent::Changed { connection }: BtEvent) {
        let Some(bt) = &self.deps.bluetooth else {
            return;
        };
        let state = bt.state();
        self.deps
            .ha
            .publish_switch(SwitchId::Bluetooth, state.enabled);
        self.deps
            .ha
            .publish_text_sensor(TextSensorId::Bluetooth, &state.status);
        if self.bt_connection != connection {
            self.bt_connection = connection;
            let connected = connection.is_some();
            self.deps.display.leds.show_bt_link(connected);
            self.deps.display.clock.play(if connected {
                ClockShot::BluetoothConnected
            } else {
                ClockShot::BluetoothDisconnected
            });
            self.play_bluetooth_cue(connected);
        }
        if state.admitted && self.bt_starts != state.starts {
            self.bt_starts = state.starts;
            if state.starts > self.audio_start {
                self.audio_start = state.starts;
                self.bluetooth_takes_audio();
                if let Some(bt) = &self.deps.bluetooth {
                    bt.admit(state.starts);
                }
            } else if let Some(bt) = &self.deps.bluetooth {
                bt.preempt_before(self.audio_start);
            }
        }
        self.update_ui();
    }

    pub(super) fn set_bluetooth(&mut self, enabled: bool) {
        let Some(bt) = &self.deps.bluetooth else {
            return;
        };
        info!(
            "bluetooth: speaker mode {}",
            if enabled { "on" } else { "off" }
        );
        bt.set_enabled(enabled);
        if self.st.bluetooth_enabled != enabled {
            self.st.bluetooth_enabled = enabled;
            if !self.persist_now() {
                warn!("bluetooth: speaker mode not written to state.conf");
            }
        }
    }

    pub(super) fn on_bluetooth_action(&mut self, action: &str) {
        match action {
            "on" => self.set_bluetooth(true),
            "off" => self.set_bluetooth(false),
            _ => match (self.deps.bluetooth.as_ref(), BtAction::parse(action)) {
                (Some(bt), Some(a)) => bt.avr(a),
                (_, None) => warn!("bluetooth: unknown action"),
                (None, Some(_)) => {}
            },
        }
    }

    pub(super) fn local_music_takes_audio(&mut self, order: u64) {
        if order <= self.audio_start {
            return;
        }
        self.audio_start = order;
        if let Some(bt) = &self.deps.bluetooth {
            bt.preempt_before(order);
        }
    }

    pub(super) fn sendspin_takes_audio(&mut self) {
        self.local_music_takes_audio(pulsar_core::audio_start_order());
    }

    fn bluetooth_takes_audio(&mut self) {
        self.deps.player.stop_music_before(self.audio_start);
        if let Some(ss) = &self.deps.sendspin {
            ss.pause_for_bluetooth();
        }
    }

    fn play_bluetooth_cue(&self, connected: bool) {
        if self.st.muted
            || self.phase() != logic::Phase::Idle
            || self.wake.is_claiming()
            || self.session.announcing()
            || self.timers_ha.ringing()
            || self.session.closing_earcon()
            || self.deps.player.state(Channel::Announce) != PlayState::Idle
        {
            return;
        }
        let tone = earcons::path(if connected {
            CONNECTED_CUE
        } else {
            DISCONNECTED_CUE
        });
        if std::path::Path::new(&tone).is_file() {
            self.deps.player.play(Channel::Announce, vec![tone]);
        }
    }

    pub(super) fn bluetooth_playing(&self) -> bool {
        self.deps.bluetooth.as_ref().is_some_and(|bt| bt.playing())
    }

    pub(super) fn bluetooth_playback(&self) -> Option<Playback> {
        self.deps.bluetooth.as_ref()?.state().playback
    }

    pub(super) fn bluetooth_transport_source(&self, owns_music: bool) -> Option<&dyn Bluetooth> {
        let bt = self.deps.bluetooth.as_deref()?;
        let state = bt.state();
        let last_started = state.starts != 0 && state.starts == self.audio_start;
        (state.connected() && (last_started || !owns_music)).then_some(bt)
    }
}
