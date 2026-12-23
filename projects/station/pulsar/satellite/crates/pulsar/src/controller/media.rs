use pulsar_core::volume::curve_gain;
use pulsar_core::{ClockShot, now_ms};
use pulsar_esphome::{MediaCommand, MediaCommandRequest};
use pulsar_media::{Channel, PlayState};
use pulsar_model::VolumeCurve;
use pulsar_sendspin::SendspinEvent;
use tracing::debug;

use super::earcons;
use super::logic::{self, cxx_max, cxx_min};
use super::{Controller, Pending};

const DUCK_GAIN: f32 = 0.15;
const MAX_MUSIC_UNDER_SPEECH: f32 = 0.251_188_64;

pub struct Policy {
    curve: &'static VolumeCurve,
    ducked: bool,
    announce_volume: f32,
    announce_speech: bool,
}

impl Policy {
    pub fn new(curve: &'static VolumeCurve, announce_volume: f32) -> Self {
        Self {
            curve,
            ducked: false,
            announce_volume: cxx_min(1.0, cxx_max(0.0, announce_volume)),
            announce_speech: false,
        }
    }

    pub fn set_ducked(&mut self, want: bool) -> bool {
        if want == self.ducked {
            return false;
        }
        self.ducked = want;
        true
    }

    pub fn master_gain(&self, volume: f32) -> f32 {
        pulsar_core::volume::master_gain(self.curve, volume)
    }

    pub fn music_gain(&self, volume: f32, muted: bool) -> f32 {
        if muted {
            return 0.0;
        }
        let master = self.master_gain(volume);
        if !self.ducked {
            return master;
        }
        let ducked = master * DUCK_GAIN;
        if self.announce_speech {
            ducked.min(self.speech_gain(volume) * MAX_MUSIC_UNDER_SPEECH)
        } else {
            ducked
        }
    }

    pub fn announce_gain(&self, volume: f32, muted: bool) -> f32 {
        if muted {
            return 0.0;
        }
        if self.announce_speech {
            self.speech_gain(volume)
        } else {
            self.master_gain(volume)
        }
    }

    fn speech_gain(&self, volume: f32) -> f32 {
        let master = self.master_gain(volume);
        if !self.curve.software_volume {
            return master;
        }
        master
            .max(curve_gain(self.curve, self.announce_volume))
            .min(1.0)
    }

    pub fn set_announce_volume(&mut self, volume: f32) -> bool {
        let volume = cxx_min(1.0, cxx_max(0.0, volume));
        if volume == self.announce_volume {
            return false;
        }
        self.announce_volume = volume;
        self.announce_speech
    }

    pub fn set_announce_speech(&mut self, speech: bool) -> bool {
        if speech == self.announce_speech {
            return false;
        }
        self.announce_speech = speech;
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicSource {
    Bluetooth,
    Player,
    Sendspin,
}

impl Controller {
    pub(super) fn settle_audio(&mut self) {
        let streaming = self.call_active || self.session.is_listening() || self.wake.is_claiming();
        if self.streaming != streaming {
            self.streaming = streaming;
            self.deps.frontend.set_streaming(streaming);
        }
        let want = logic::want_duck(
            self.phase(),
            self.wake.is_claiming(),
            self.session.announcing(),
            self.timers_ha.ringing(),
            self.session.closing_earcon(),
            self.thinking.is_playing(),
        );
        if self.media.set_ducked(want) {
            self.apply_gains();
        }
    }

    pub(super) fn apply_gains(&self) {
        let music = self.media.music_gain(self.st.volume, self.st.muted);
        self.deps.player.set_channel_gain(Channel::Music, music);
        self.deps.player.set_channel_gain(
            Channel::Announce,
            self.media.announce_gain(self.st.volume, self.st.muted),
        );
        if let Some(ss) = &self.deps.sendspin {
            ss.set_duck_gain(music);
        }
        if let Some(bt) = &self.deps.bluetooth {
            bt.set_gain(music);
        }
    }

    pub(super) fn set_announce_speech(&mut self, speech: bool) {
        if self.media.set_announce_speech(speech) {
            self.apply_gains();
        }
    }

    pub(super) fn set_muted(&mut self, m: bool) {
        self.st.muted = m;
        if m {
            self.interrupt_thinking_cue();
        }
        self.deps.mixer.set_muted(m);
        self.apply_gains();
        if let Some(ss) = &self.deps.sendspin {
            ss.report_volume(self.st.volume, self.st.muted);
        }
        self.publish_media();
        self.persist();
    }

    pub(super) fn set_volume(&mut self, v: f32, feedback: bool) {
        let before = (self.st.volume, self.st.muted);
        self.st.volume = cxx_min(1.0, cxx_max(0.0, v));
        self.deps.mixer.set_volume(self.st.volume);
        if self.st.muted && feedback {
            self.st.muted = false;
            self.deps.mixer.set_muted(false);
        }
        self.apply_gains();
        if feedback {
            self.deps.display.leds.show_volume(self.st.volume);
            self.deps
                .display
                .clock
                .flash_number(self.st.volume.mul_add(100.0, 0.5) as i32);
            self.volume_click(before);
        }
        if let Some(ss) = &self.deps.sendspin {
            ss.report_volume(self.st.volume, self.st.muted);
        }
        self.publish_media();
        self.persist();
    }

    fn volume_click(&mut self, before: (f32, bool)) {
        if !logic::want_volume_click(
            before,
            (self.st.volume, self.st.muted),
            self.session.phase(),
            self.wake.is_claiming(),
            self.session.announcing(),
            self.timers_ha.ringing(),
            self.session.closing_earcon(),
        ) {
            return;
        }
        self.set_announce_speech(false);
        self.deps.player.play(
            Channel::Announce,
            vec![earcons::path(self.model.earcons.volume)],
        );
    }

    pub(super) fn publish_media(&mut self) {
        let s = logic::media_state(
            self.session.announcing(),
            self.deps.player.state(Channel::Music),
            self.sendspin_streaming(),
        );
        self.deps.ha.publish_media(s, self.st.volume, self.st.muted);
        self.update_music();
        self.update_commands();
    }

    pub(super) fn update_music(&self) {
        let ps = self.deps.player.state(Channel::Music);
        let media =
            matches!(ps, PlayState::Playing | PlayState::Loading) || self.sendspin_streaming();
        self.deps.display.leds.set_media_playing(media);
        self.deps.display.clock.set_media_playing(media);
        self.deps.frontend.set_music_analysis(
            media
                && ((super::music_viz(&self.st) != pulsar_hw::MusicStyle::Off
                    && !self.st.light.on)
                    || (super::clock_music(&self.st) != pulsar_clock::ClockMusicStyle::Off
                        && self.st.clock_on)),
        );
    }

    pub(super) fn on_media_command(&mut self, cmd: MediaCommandRequest) {
        if let Some(url) = cmd.media_url {
            if cmd.announcement == Some(true) {
                let seq = self.session.start_announce();
                self.settle_audio();
                self.update_ui();
                self.set_announce_speech(true);
                let id = self.deps.player.play(Channel::Announce, vec![url]);
                self.pending.insert(id, Pending::MediaAnnounce { seq });
            } else {
                if let Some(ss) = &self.deps.sendspin {
                    ss.yield_to_local();
                }
                self.deps.player.play(Channel::Music, vec![url]);
            }
        }
        if let Some(v) = cmd.volume {
            self.set_volume(v, false);
        }
        if let Some(c) = cmd.command {
            let ss_on = self.sendspin_streaming();
            let music = || self.deps.player.state(Channel::Music);
            match c {
                MediaCommand::Play => {
                    if ss_on
                        && music() == PlayState::Paused
                        && let Some(ss) = &self.deps.sendspin
                    {
                        ss.yield_to_local();
                    }
                    self.deps.player.resume(Channel::Music);
                }
                MediaCommand::Pause => {
                    if ss_on || matches!(music(), PlayState::Playing | PlayState::Loading) {
                        self.deps.display.clock.play(ClockShot::Pause);
                    }
                    if ss_on
                        && music() != PlayState::Playing
                        && let Some(ss) = &self.deps.sendspin
                    {
                        ss.yield_to_local();
                    }
                    self.deps.player.pause(Channel::Music);
                }
                MediaCommand::Toggle => {
                    if music() == PlayState::Playing {
                        self.deps.display.clock.play(ClockShot::Pause);
                        self.deps.player.pause(Channel::Music);
                    } else if ss_on {
                        self.deps.display.clock.play(ClockShot::Pause);
                        if let Some(ss) = &self.deps.sendspin {
                            ss.yield_to_local();
                        }
                    } else {
                        self.deps.player.resume(Channel::Music);
                    }
                }
                MediaCommand::Stop => {
                    self.deps.player.stop(Channel::Music);
                    if ss_on && let Some(ss) = &self.deps.sendspin {
                        ss.yield_to_local();
                    }
                }
                MediaCommand::Mute | MediaCommand::Unmute => {
                    self.set_muted(c == MediaCommand::Mute);
                }
                MediaCommand::VolumeUp | MediaCommand::VolumeDown => {
                    let up = c == MediaCommand::VolumeUp;
                    self.set_volume(
                        pulsar_core::volume::step_level(&self.model.volume, self.st.volume, up),
                        false,
                    );
                }
                _ => debug!("media command {} ignored", c as u32),
            }
        }
        self.publish_media();
    }

    pub(super) fn on_sendspin(&mut self, ev: SendspinEvent) {
        match ev {
            SendspinEvent::Stream(active) => {
                if active {
                    self.sendspin_takes_audio();
                }
                if active && self.deps.player.state(Channel::Music) != PlayState::Idle {
                    self.deps.player.stop(Channel::Music);
                }
                let taken_over = matches!(
                    self.deps.player.state(Channel::Music),
                    PlayState::Playing | PlayState::Loading
                );
                self.session
                    .on_sendspin_stream(active, taken_over, now_ms());
                self.publish_media();
            }
            SendspinEvent::Volume(v) => self.set_volume(v, false),
            SendspinEvent::Mute(m) => self.set_muted(m),
            SendspinEvent::PairingCode(code) => {
                if code.is_empty() {
                    self.deps.display.clock.clear_code();
                } else {
                    self.deps.display.clock.show_code(code);
                }
            }
            SendspinEvent::PairingWindow(open) => {
                self.sendspin_pairing_prompt = open;
                if open {
                    self.deps.display.clock.show_code("----".into());
                } else {
                    self.deps.display.clock.clear_code();
                }
            }
            SendspinEvent::Music(f) => {
                self.deps.display.leds.music_frame(f, true);
                self.deps.display.clock.music_frame(f, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn midi() -> &'static pulsar_model::DeviceProfile {
        pulsar_model::profile_from_compatible(b"yandex,cucumber\0").unwrap()
    }

    fn mini() -> &'static pulsar_model::DeviceProfile {
        pulsar_model::profile_from_dt_id(b"axg_s420_v03\0").unwrap()
    }

    fn policy_for(model: &'static pulsar_model::DeviceProfile, announce_volume: f32) -> Policy {
        Policy::new(&model.volume, announce_volume)
    }

    fn db(ratio: f32) -> f32 {
        20.0 * ratio.log10()
    }

    #[test]
    fn hardware_volume_speech_plays_at_the_master_whatever_the_floor() {
        for floor in [0.0, 0.05, 0.5, 1.0] {
            let mut p = policy_for(midi(), floor);
            p.set_announce_speech(true);
            for volume in [0.05, 0.4, 1.0] {
                assert_eq!(p.announce_gain(volume, false), p.master_gain(volume));
            }
        }
    }

    #[test]
    fn software_volume_floor_raises_quiet_speech_above_the_master() {
        let model = mini();
        let mut p = policy_for(model, 0.8);
        p.set_announce_speech(true);
        let gain = p.announce_gain(0.4, false);
        assert!((gain - curve_gain(&model.volume, 0.8)).abs() < 1e-7);
        assert!(gain > p.master_gain(0.4));
        assert!(gain <= 1.0);
    }

    #[test]
    fn software_volume_low_floor_never_drops_speech_below_the_master() {
        let mut p = policy_for(mini(), 0.05);
        p.set_announce_speech(true);
        assert_eq!(p.announce_gain(0.4, false), p.master_gain(0.4));
        let mut p = policy_for(mini(), 0.0);
        p.set_announce_speech(true);
        assert_eq!(p.announce_gain(0.4, false), p.master_gain(0.4));
    }

    #[test]
    fn speech_gain_never_exceeds_unity() {
        for model in [midi(), mini()] {
            let mut p = policy_for(model, 1.0);
            p.set_announce_speech(true);
            for volume in [0.0, 0.05, 0.4, 1.0] {
                assert!(p.announce_gain(volume, false) <= 1.0);
            }
        }
    }

    #[test]
    fn ducked_music_stays_at_least_12_db_under_speech() {
        for model in [midi(), mini()] {
            for floor in [0.0, 0.05, 0.4, 1.0] {
                for volume in [0.05, 0.4, 1.0] {
                    let mut p = policy_for(model, floor);
                    p.set_announce_speech(true);
                    p.set_ducked(true);
                    let speech = p.announce_gain(volume, false);
                    let music = p.music_gain(volume, false);
                    assert!(
                        db(speech) - db(music) >= 12.0 - 1e-3,
                        "{} floor {floor} volume {volume}: {speech} vs {music}",
                        model.volume.software_volume
                    );
                }
            }
        }
    }

    #[test]
    fn ducking_without_speech_keeps_the_plain_duck_gain() {
        let mut p = policy_for(mini(), 1.0);
        p.set_ducked(true);
        assert!((p.music_gain(0.4, false) - p.master_gain(0.4) * DUCK_GAIN).abs() < 1e-7);
        assert!(p.set_ducked(false));
        assert_eq!(p.music_gain(0.4, false), p.master_gain(0.4));
    }

    #[test]
    fn mute_zeroes_speech_and_music() {
        let mut p = policy_for(mini(), 1.0);
        p.set_announce_speech(true);
        p.set_ducked(true);
        assert_eq!(p.announce_gain(0.5, true), 0.0);
        assert_eq!(p.music_gain(0.5, true), 0.0);
    }

    #[test]
    fn announce_volume_change_reapplies_only_while_speech_plays() {
        let mut p = policy_for(mini(), 1.0);
        assert!(!p.set_announce_volume(0.4));
        assert!(p.set_announce_speech(true));
        assert!(!p.set_announce_volume(0.4));
        assert!(p.set_announce_volume(0.8));
        assert!(p.announce_gain(0.5, false) > p.master_gain(0.5));
        assert!(p.set_announce_volume(0.0));
        assert_eq!(p.announce_gain(0.5, false), p.master_gain(0.5));
        assert!(p.set_announce_speech(false));
        assert_eq!(p.announce_gain(0.5, false), p.master_gain(0.5));
    }
}
