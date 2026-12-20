use std::path::{Path, PathBuf};
use std::sync::Arc;

use pulsar_arbiter::{ArbiterEvent, ArbiterHandle};
use pulsar_audio::{FrontendEvent, FrontendHandle};
use pulsar_bt::{BtEvent, BtHandle, BtProbe};
use pulsar_call::{CallConfig, CallEvent, CallHandle, Downlink};
use pulsar_clock::ClockHandle;
use pulsar_esphome::{ApiConfig, ApiEvent, ApiHandle, DeviceIdentity, WakeWordInfo};
use pulsar_hw::{InputEvent, InputHandle, LedsHandle};
use pulsar_mdns::{MdnsHandle, MdnsService};
use pulsar_media::{Mixer, PlayerEvent, PlayerHandle};
use pulsar_model::{DeviceProfile, ZigbeeRadio};
use pulsar_sendspin::{SendspinConfig, SendspinEvent, SendspinHandle};
use pulsar_update::{UpdateEvent, UpdaterHandle};
use pulsar_zigbee::{ZigbeeConfig, ZigbeeEvent, ZigbeeHandle};
use thiserror::Error;
use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::sync::mpsc::UnboundedReceiver;
use tracing::{debug, error, info, warn};

use super::logic::{self, Ports};
use super::ports::{
    Arbiter, Bluetooth, Clock, Display, Frontend, HaLink, Leds, Mdns, Mixer as MixerPort, Player,
    Radio, Sendspin, Updater,
};
use super::{RICARDO_MODEL, Rx, WAKE_EVENTS_DIR, media, model_dir};
use crate::settings::Store;
use crate::version::{BUILD_TIME, VERSION};

pub struct Features {
    pub zigbee: bool,
}

pub const FEATURES: Features = Features { zigbee: false };

#[derive(Debug, Error)]
pub enum StartError {
    #[error("signals: {0}")]
    Signals(#[source] std::io::Error),
    #[error("invalid PULSAR_PORT_OFFSET")]
    Ports,
    #[error("ESPHome API server failed to start")]
    Api(#[source] pulsar_esphome::SpawnError),
}

fn playback_spec(model: &DeviceProfile) -> pulsar_alsa::PlaybackSpec {
    let playback = &model.audio.playback;
    pulsar_alsa::PlaybackSpec {
        pcm: playback.pcm,
        gates: pulsar_alsa::OutputGates {
            amp_enable_paths: playback.amp_enable_paths,
            spk_mute_ctl: playback.spk_mute_ctl,
        },
    }
}

pub fn prepare_process(model: &DeviceProfile) {
    model.audio.playback.apply_env();
    pulsar_alsa::init(model.audio.playback.alsa_lib());
}

struct ZigbeePlan {
    radio: &'static ZigbeeRadio,
    labels: Vec<String>,
}

impl ZigbeePlan {
    fn new(model: &'static DeviceProfile) -> Option<Self> {
        if !FEATURES.zigbee {
            return None;
        }
        let radio = model.zigbee.as_ref()?;
        Some(Self {
            radio,
            labels: pulsar_zigbee::ROLES
                .iter()
                .map(|r| r.label.to_owned())
                .collect(),
        })
    }
}

fn read_line(path: &str) -> String {
    std::fs::read(path)
        .map(|b| {
            let line = b.split(|&c| c == b'\n').next().unwrap_or_default();
            String::from_utf8_lossy(line).into_owned()
        })
        .unwrap_or_default()
}

struct Boot {
    model: &'static DeviceProfile,
    ports: Ports,
    store: Store,
    applied_tz: String,
    dir: PathBuf,
    id: DeviceIdentity,
    case_colors: Vec<String>,
    voice_colors: Vec<String>,
    zigbee: Option<ZigbeePlan>,
    changed: bool,
    media: media::Policy,
    term: Signal,
    int: Signal,
}

impl Boot {
    fn load(model: &'static DeviceProfile, state_path: PathBuf) -> Result<Self, StartError> {
        let term = signal(SignalKind::terminate()).map_err(StartError::Signals)?;
        let int = signal(SignalKind::interrupt()).map_err(StartError::Signals)?;
        let ports = logic::ports(std::env::var_os("PULSAR_PORT_OFFSET").as_deref())
            .ok_or(StartError::Ports)?;
        let dir = logic::state_dir(state_path.as_os_str());
        let mut store = Store::load(state_path);
        let mut applied_tz = String::new();
        if !store.tz.is_empty() {
            pulsar_core::tz::set_tz(&store.tz);
            applied_tz.clone_from(&store.tz);
        }
        if ports.offset != 0 {
            info!(
                "PULSAR_PORT_OFFSET={}: API {}, Sendspin {}, deCONZ {}, arbiter {}, metrics {}, motion {}, no mDNS",
                ports.offset,
                ports.api,
                ports.sendspin,
                ports.deconz,
                ports.arbiter,
                ports.metrics,
                ports.motion
            );
        }
        let id = logic::identity(
            &model.identity,
            &read_line("/sys/class/net/wlan0/address"),
            VERSION,
            BUILD_TIME,
        );
        if store.wake_word != "alisa" && store.wake_word != "yandex" && store.wake_word != "ricardo"
        {
            store.wake_word = "ricardo".into();
        }
        let voice_colors = pulsar_hw::VoiceColor::ALL
            .iter()
            .map(|c| c.as_str().to_owned())
            .collect();
        let announce_volume = store.announce_volume;
        Ok(Self {
            model,
            ports,
            store,
            applied_tz,
            dir,
            id,
            case_colors: pulsar_hw::case_colors(),
            voice_colors,
            zigbee: ZigbeePlan::new(model),
            changed: false,
            media: media::Policy::new(&model.volume, announce_volume),
            term,
            int,
        })
    }

    fn open_sensor(&mut self) -> Option<UnboundedReceiver<f32>> {
        match pulsar_clock::spawn_light_sensor(super::LUX_PERIOD_MS) {
            Ok(rx) => Some(rx),
            Err(e) if self.model.lux.as_ref().is_some_and(|l| !l.optional) => {
                error!("{e}");
                None
            }
            Err(e) => {
                info!("{e}");
                None
            }
        }
    }

    async fn probe_bluetooth(&self) -> Option<BtProbe> {
        match pulsar_bt::probe(playback_spec(self.model)).await {
            Ok(probe) => Some(probe),
            Err(reason) => {
                warn!("bluetooth: unavailable until Pulsar restarts: {reason}");
                None
            }
        }
    }

    fn start_bluetooth(
        &self,
        probe: Option<BtProbe>,
    ) -> Option<(BtHandle, UnboundedReceiver<BtEvent>)> {
        let probe = probe?;
        Some(pulsar_bt::spawn(
            playback_spec(self.model),
            self.store.bluetooth_enabled,
            probe,
        ))
    }

    fn bind_api(
        &self,
        listener: pulsar_esphome::ApiListener,
        lux_present: bool,
        bluetooth: bool,
    ) -> Result<(ApiHandle, UnboundedReceiver<ApiEvent>), StartError> {
        let strings = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let with_none = |l: Vec<String>| std::iter::once("None".to_owned()).chain(l).collect();
        let panel_present = self
            .model
            .clock
            .as_ref()
            .is_some_and(pulsar_clock::panel_present);
        let mut capabilities = logic::capabilities(
            self.model,
            panel_present,
            lux_present,
            self.case_colors.len() > 1,
            !self.voice_colors.is_empty(),
            self.zigbee.is_some(),
        );
        capabilities.bluetooth = bluetooth;
        let cfg = ApiConfig {
            port: self.ports.api,
            capabilities,
            wake_words: ["alisa", "yandex", "ricardo"]
                .into_iter()
                .map(|id| WakeWordInfo {
                    id: id.into(),
                    phrase: logic::wake_word_phrase(id).into(),
                    languages: vec!["ru".into()],
                })
                .collect(),
            active_wake_words: vec![self.store.wake_word.clone()],
            light_effects: strings(&pulsar_hw::effect_names()),
            clock_faces: with_none(strings(&pulsar_clock::face_names())),
            music_styles: strings(&pulsar_hw::music_styles()),
            case_colors: with_none(self.case_colors.clone()),
            clock_music_styles: strings(&pulsar_clock::music_styles()),
            voice_colors: self.voice_colors.clone(),
            zigbee_modes: self
                .zigbee
                .as_ref()
                .map_or_else(Vec::new, |z| z.labels.clone()),
            key_path: Some(logic::in_dir(&self.dir, "api_key")),
        };
        pulsar_esphome::spawn_bound(listener, self.id.clone(), cfg).map_err(StartError::Api)
    }

    fn spawn_player(&self) -> (PlayerHandle, UnboundedReceiver<PlayerEvent>) {
        let (player, rx) = pulsar_media::spawn(&self.model.audio.playback);
        player.set_speech_gain_db(self.store.speech_gain_db);
        (player, rx)
    }

    fn spawn_arbiter(&self) -> (ArbiterHandle, UnboundedReceiver<ArbiterEvent>) {
        pulsar_arbiter::spawn(self.id.name.clone(), self.ports.arbiter)
    }

    fn start_hardware(&mut self) -> (Box<dyn MixerPort>, ClockHandle, LedsHandle) {
        let leds = pulsar_hw::spawn_leds(&self.model.leds);
        let clock = pulsar_clock::spawn(self.model.clock.as_ref());
        clock.set_enabled(self.store.clock_on);
        clock.set_brightness(self.store.clock_brightness);
        clock.set_auto_brightness(self.store.clock_auto_brightness);
        clock.set_colon_blink(self.store.clock_colon_blink);
        clock.set_scroll_ms(self.store.clock_scroll_ms);
        clock.set_voice_indication(self.store.voice_indication);
        clock.set_music_style(super::clock_music(&self.store));
        leds.set_speed(self.store.led_speed);
        leds.set_voice_indication(self.store.voice_indication);
        leds.set_voice_color(super::voice_color(&self.store));
        leds.set_music_style(super::music_viz(&self.store));
        leds.set_user_light(
            self.store.light.on,
            super::light_rgb(self.store.light.r, self.store.light.g, self.store.light.b),
            self.store.light.brightness,
            super::light_effect(&self.store.light.effect),
            0,
        );

        let mut mixer: Box<dyn MixerPort> =
            match Mixer::open(&self.model.audio.playback, &self.model.volume) {
                Ok(mixer) => Box::new(mixer),
                Err(e) => {
                    error!("mixer: {e}");
                    Box::new(Mixer::fallback(&self.model.volume))
                }
            };
        if !mixer.available() {
            warn!("mixer unavailable");
        }
        let (volume, migrated) = logic::initial_volume(
            self.store.has_volume,
            self.store.volume,
            self.store.volume_legacy,
            self.store.legacy_on_stock,
            mixer.volume(),
            |v| pulsar_core::volume::from_legacy(&self.model.volume, v),
        );
        self.store.volume = volume;
        self.changed |= migrated;
        if migrated {
            info!(
                "volume {:.3} from an earlier build -> {:.3}",
                self.store.volume_legacy, self.store.volume
            );
        }
        mixer.set_volume(self.store.volume);
        mixer.set_muted(self.store.muted);
        if !self.store.led_case_color.is_empty() {
            let listed = self.case_colors.contains(&self.store.led_case_color);
            if !listed {
                warn!(
                    "case colour {} not in this firmware, none used",
                    self.store.led_case_color
                );
            }
            if listed {
                leds.set_case_color(pulsar_hw::CaseColor::new(&self.store.led_case_color));
            } else {
                self.store.led_case_color.clear();
                self.changed = true;
            }
        }
        if !self.store.update_attempt.is_empty() {
            if self.store.update_attempt == VERSION {
                info!("updated to {VERSION}");
                self.store.update_attempt.clear();
                self.changed = true;
            } else {
                warn!(
                    "update to {} did not stay installed (rolled back?); automatic updates skip it",
                    self.store.update_attempt
                );
            }
        }
        (mixer, clock, leds)
    }

    fn start_updater(&self) -> (UpdaterHandle, UnboundedReceiver<UpdateEvent>) {
        pulsar_update::spawn(pulsar_update::UPDATE_REPO.into(), VERSION)
    }

    fn start_input(&self) -> (Option<InputHandle>, Option<UnboundedReceiver<InputEvent>>) {
        match pulsar_hw::spawn_input(&self.model.input) {
            Ok((h, rx)) => (Some(h), Some(rx)),
            Err(e) => {
                warn!("{e}");
                (None, None)
            }
        }
    }

    fn start_frontend(&self) -> (FrontendHandle, UnboundedReceiver<FrontendEvent>) {
        let custom_wake = self.store.wake_word == "ricardo";
        let (mic, rx) = pulsar_audio::spawn(
            &self.model.audio.capture,
            self.model.wake_preroll.as_ref(),
            &if custom_wake {
                model_dir("alisa")
            } else {
                model_dir(&self.store.wake_word)
            },
            Some(Path::new(RICARDO_MODEL)),
            custom_wake,
            Some(PathBuf::from(super::COMMAND_MODEL)),
            Some(&pulsar_audio::WakeEventOptions {
                dir: logic::in_dir(&self.dir, WAKE_EVENTS_DIR),
                version: VERSION.into(),
                model: PathBuf::from(RICARDO_MODEL),
            }),
        );
        mic.set_preroll(self.store.wake_preroll);
        mic.set_wake_recording(self.store.wake_recording);
        mic.set_wake_dry_run(self.store.wake_dry_run);
        mic.set_mic_gain(self.store.mic_gain_db);
        (mic, rx)
    }

    fn start_sendspin(
        &self,
        motion_access: &pulsar_motion::SharedAccess,
    ) -> Option<(SendspinHandle, UnboundedReceiver<SendspinEvent>)> {
        let cfg = SendspinConfig {
            name: self.id.friendly_name.clone(),
            product_name: self.id.model.clone(),
            manufacturer: self.id.manufacturer.clone(),
            software_version: self.id.project_version.clone(),
            mac: self.id.mac.to_ascii_lowercase(),
            state_dir: logic::in_dir(&self.dir, "sendspin"),
            playback: &self.model.audio.playback,
            port: self.ports.sendspin,
            motion: pulsar_motion::spawn(self.ports.motion, motion_access.clone())
                .inspect_err(|e| warn!("motion: stream unavailable: {e}"))
                .ok(),
        };
        let master = self.media.master_gain(self.store.volume);
        match pulsar_sendspin::spawn(&cfg, self.store.volume, self.store.muted, master) {
            Ok((h, rx)) => Some((h, rx)),
            Err(e) => {
                debug!("{e}");
                error!("Sendspin player unavailable");
                None
            }
        }
    }

    fn advertise(&self, api: &ApiHandle, sendspin: bool) -> Option<MdnsHandle> {
        if self.ports.offset != 0 {
            return None;
        }
        match pulsar_mdns::spawn(&self.id.name) {
            Ok(m) => {
                m.add_service(MdnsService {
                    service: "_esphomelib._tcp".into(),
                    instance: self.id.name.clone(),
                    port: self.ports.api,
                    txt: HaLink::mdns_txt(api),
                });
                if sendspin {
                    m.add_service(MdnsService {
                        service: "_sendspin._tcp".into(),
                        instance: self.id.name.clone(),
                        port: self.ports.sendspin,
                        txt: vec![
                            "path=/sendspin".into(),
                            format!("name={}", self.id.friendly_name),
                        ],
                    });
                }
                Some(m)
            }
            Err(e) => {
                warn!("api: mDNS advertising unavailable: {e}");
                None
            }
        }
    }

    fn start_radio(
        &self,
        updater: &dyn Updater,
        mdns: Option<&MdnsHandle>,
    ) -> Option<(ZigbeeHandle, UnboundedReceiver<ZigbeeEvent>)> {
        if !FEATURES.zigbee {
            return None;
        }
        let plan = self.zigbee.as_ref()?;
        let zcfg = ZigbeeConfig {
            lines: pulsar_zigbee::RadioPaths {
                tty: plan.radio.tty.into(),
                reset: plan.radio.reset.into(),
                boot: plan.radio.boot.into(),
            },
            coordinator_image: logic::in_dir(&self.dir, "zigbee-coordinator.ybl"),
            router_image: logic::in_dir(&self.dir, "zigbee-router.ybl"),
            deconz_port: self.ports.deconz,
            failed_version: self.store.zigbee_flash_failed,
        };
        updater.add_extra_asset("zigbee-coordinator.ybl", zcfg.coordinator_image.clone());
        updater.add_extra_asset("zigbee-router.ybl", zcfg.router_image.clone());
        let mode = super::zigbee_role(&self.store);
        let (h, rx) = pulsar_zigbee::spawn(zcfg, mode);
        if mode == pulsar_zigbee::Mode::Coordinator
            && let Some(m) = mdns
        {
            m.add_service(MdnsService {
                service: "_zigbee-coordinator._tcp".into(),
                instance: self.id.name.clone(),
                port: self.ports.deconz,
                txt: vec![
                    "radio_type=deconz".into(),
                    format!("serial_number={}", self.id.name),
                    format!("name={}", self.id.friendly_name),
                ],
            });
        }
        Some((h, rx))
    }
}

struct CallSink(pulsar_playback::CallOut);

impl Downlink for CallSink {
    fn write(&self, pcm: &[i16]) {
        self.0.write(pcm);
    }

    fn flush(&self) {
        self.0.flush();
    }

    fn stats(&self) -> pulsar_call::SinkStats {
        let stats = self.0.stats();
        pulsar_call::SinkStats {
            queued_ms: stats.queued_ms,
            written_ms: stats.written_ms,
            partial: stats.partial,
            overflow: stats.overflow,
            xrun: stats.xrun,
        }
    }
}

fn start_call(model: &'static DeviceProfile) -> (CallHandle, UnboundedReceiver<CallEvent>) {
    let config = match CallConfig::load_dir(Path::new(pulsar_call::CALL_DIR)) {
        Ok(config) => config,
        Err(e) => {
            warn!("call: {e}");
            None
        }
    };
    let downlink = match (&config, pulsar_media::call_output(&model.audio.playback)) {
        (Some(_), Some(out)) => Some(Arc::new(CallSink(out)) as Arc<dyn Downlink>),
        (Some(_), None) => {
            warn!("call: playback channel unavailable, call disabled");
            return pulsar_call::spawn(None, None);
        }
        (None, _) => None,
    };
    pulsar_call::spawn(config, downlink)
}

pub struct Wired {
    pub deps: super::ports::Deps,
    pub rx: Rx,
    pub term: Signal,
    pub int: Signal,
    pub model: &'static DeviceProfile,
    pub store: Store,
    pub media: media::Policy,
    pub applied_tz: String,
    pub hw_mic_muted: bool,
    pub persist_on_start: bool,
    pub motion_access: pulsar_motion::SharedAccess,
}

pub async fn wire(model: &'static DeviceProfile, state_path: PathBuf) -> Result<Wired, StartError> {
    let mut boot = Boot::load(model, state_path)?;
    pulsar_metrics::init(VERSION, model.identity.model_name);
    pulsar_metrics::start_http(boot.ports.metrics);
    let lux_rx = boot.open_sensor();
    let api_listener = pulsar_esphome::bind(boot.ports.api).map_err(StartError::Api)?;
    let bt_probe = boot.probe_bluetooth().await;
    let (api, api_rx) = boot.bind_api(api_listener, lux_rx.is_some(), bt_probe.is_some())?;
    let bluetooth = boot.start_bluetooth(bt_probe);
    let (player, player_rx) = boot.spawn_player();
    let (arbiter, arbiter_rx) = boot.spawn_arbiter();
    let (mixer, clock, leds) = boot.start_hardware();
    let (updater, updater_rx) = boot.start_updater();
    let (input, input_rx) = boot.start_input();
    let (frontend, frontend_rx) = boot.start_frontend();
    let (call, call_rx) = start_call(model);
    let motion_access = pulsar_motion::SharedAccess::new(super::motion_access_choice(
        std::env::var(pulsar_motion::ALLOW_ENV).ok().as_deref(),
        &boot.store.motion_allow,
    ));
    let sendspin = boot.start_sendspin(&motion_access);
    let mdns = boot.advertise(&api, sendspin.is_some());
    let radio = boot.start_radio(&updater, mdns.as_ref());

    let (sendspin_handle, sendspin_rx) = sendspin.unzip();
    let (radio_handle, radio_rx) = radio.unzip();
    let (bt_handle, bt_rx) = bluetooth.unzip();
    let hw_mic_muted = input.as_ref().is_some_and(InputHandle::hw_muted);
    let Boot {
        ports: _,
        store,
        applied_tz,
        id: _,
        case_colors: _,
        voice_colors: _,
        zigbee: _,
        changed,
        media,
        term,
        int,
        dir: _,
        model: _,
    } = boot;
    Ok(Wired {
        deps: super::ports::Deps {
            sendspin: sendspin_handle.map(|h| Box::new(h) as Box<dyn Sendspin>),
            radio: radio_handle.map(|h| Box::new(h) as Box<dyn Radio>),
            bluetooth: bt_handle.map(|h| Box::new(h) as Box<dyn Bluetooth>),
            updater: Box::new(updater) as Box<dyn Updater>,
            arbiter: Box::new(arbiter) as Box<dyn Arbiter>,
            _input: input,
            display: Display {
                clock: Box::new(clock) as Box<dyn Clock>,
                leds: Box::new(leds) as Box<dyn Leds>,
            },
            mixer,
            player: Box::new(player) as Box<dyn Player>,
            frontend: Box::new(frontend) as Box<dyn Frontend>,
            mdns: mdns.map(|m| Box::new(m) as Box<dyn Mdns>),
            ha: Box::new(api) as Box<dyn HaLink>,
            call: Box::new(call) as Box<dyn super::ports::Call>,
        },
        rx: Rx {
            api: Some(api_rx),
            frontend: Some(frontend_rx),
            player: Some(player_rx),
            arbiter: Some(arbiter_rx),
            input: input_rx,
            lux: lux_rx,
            sendspin: sendspin_rx,
            zigbee: radio_rx,
            bluetooth: bt_rx,
            updater: Some(updater_rx),
            call: Some(call_rx),
        },
        term,
        int,
        model,
        store,
        media,
        applied_tz,
        hw_mic_muted,
        persist_on_start: changed,
        motion_access,
    })
}
