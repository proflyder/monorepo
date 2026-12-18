use std::fmt::Write as _;
use std::time::Instant;

use crate::extract::Extractor;
use crate::priority;

pub const RATE: u32 = 48_000;

fn synth(seconds: usize) -> Vec<u8> {
    let frames = RATE as usize * seconds;
    let mut state = 1u32;
    let mut pcm = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (state >> 8) as f32 / 8_388_608.0 - 1.0;
        let beat = (i % 24_000) as f32 / RATE as f32;
        let kick = (-beat / 0.045).exp() * (std::f32::consts::TAU * 60.0 * beat).sin();
        let v = ((0.1 * noise + 0.6 * kick) * 32_767.0) as i16;
        let b = v.to_le_bytes();
        pcm.extend_from_slice(&[b[0], b[1], b[0], b[1]]);
    }
    pcm
}

#[must_use]
pub fn run(seconds: usize) -> String {
    let lowered = priority::lower_current_thread();
    let pcm = synth(seconds.max(1));
    let mut extractor = Extractor::default();
    let mut hops = 0u32;
    if !extractor.configure(RATE, 2, 16) {
        return "motion bench: analyzer rejected 48 kHz stereo".into();
    }
    let started = Instant::now();
    for chunk in pcm.chunks(4 * 1024) {
        extractor.push(chunk, |_| hops += 1);
    }
    let spent = started.elapsed();
    let per_hop = spent.as_secs_f64() * 1e6 / f64::from(hops.max(1));
    let mut out = String::new();
    let _ = write!(
        out,
        "{hops} hops in {:.1} ms: {per_hop:.1} us per 10 ms hop, {:.2} % of one core, nice {}",
        spent.as_secs_f64() * 1e3,
        per_hop / 100.0,
        if lowered {
            priority::BACKGROUND_NICE
        } else {
            0
        }
    );
    out
}
