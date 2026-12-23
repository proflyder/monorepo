#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

use std::net::IpAddr;

pub mod catalog;
mod http;
mod metrics;
mod render;
pub mod system;

pub use metrics::{
    AssistantStage, EndedBy, Histogram, Metrics, PipelineResult, PlaybackKind, RunKind,
};

pub const DEFAULT_PORT: u16 = 9101;

static GLOBAL: Metrics = Metrics::new();

#[must_use]
pub fn global() -> &'static Metrics {
    &GLOBAL
}

pub fn start_http(port: u16, permits: impl Fn(IpAddr) -> bool + Send + 'static) {
    if let Err(e) = http::spawn(port, global(), permits) {
        tracing::warn!("metrics: cannot serve on port {port}: {e}");
    }
}

pub fn init(version: &str, model: &str) {
    global().set_info(version, model);
}

pub fn set_wake_model(model: &str, version: &str) {
    global().set_wake_model(model, version);
}

pub fn set_wake_detector_failed(failed: bool) {
    global().set_wake_detector_failed(failed);
}

pub fn set_wake_threshold(threshold: f64) {
    global().set_wake_threshold(threshold);
}

pub fn ha_connected(connected: bool) {
    global().set_ha_connected(connected);
}

pub fn ha_reconnect() {
    global().ha_reconnect();
}

pub fn pipeline_finished(result: PipelineResult) {
    global().pipeline_finished(result);
}

pub fn observe_wake_to_stt(seconds: f64) {
    global().observe_wake_to_stt(seconds);
}

pub fn observe_wake_to_answer(seconds: f64) {
    global().observe_wake_to_answer(seconds);
}

pub fn listening_ended(run: RunKind, by: EndedBy, since_voice: Option<f64>) {
    global().listening_ended(run, by, since_voice);
}

pub fn observe_stage(stage: AssistantStage, seconds: f64) {
    global().observe_stage(stage, seconds);
}

pub fn playback_started(kind: PlaybackKind) {
    global().playback_started(kind);
}

pub fn playback_finished(kind: PlaybackKind, ok: bool) {
    global().playback_finished(kind, ok);
}

pub fn alsa_xrun() {
    global().alsa_xrun();
}

pub fn set_mute(hardware: bool, software: bool) {
    global().set_mute(hardware, software);
}

pub fn set_volume(ratio: f64) {
    global().set_volume(ratio);
}

pub fn set_call_active(active: bool) {
    global().set_call_active(active);
}

pub fn call_incoming() {
    global().call_incoming();
}

pub fn call_ended(seconds: f64) {
    global().call_ended(seconds);
}

pub fn call_rx_packet() {
    global().call_rx_packet();
}

pub fn call_packet_lost(n: u64) {
    global().call_packet_lost(n);
}

pub fn call_fec() {
    global().call_fec();
}

pub fn call_plc() {
    global().call_plc();
}

pub fn call_decode_error() {
    global().call_decode_error();
}

pub fn call_underrun() {
    global().call_underrun();
}

pub fn call_overflow() {
    global().call_overflow();
}

pub fn wake_detected() {
    global().wake_detected();
}

pub fn wake_near() {
    global().wake_near();
}

pub fn wake_miss() {
    global().wake_miss();
}

pub fn wake_label_false_alarm() {
    global().wake_label(true);
}

pub fn wake_label_missed() {
    global().wake_label(false);
}

pub fn observe_wake_score(score: f64) {
    global().observe_wake_score(score);
}
