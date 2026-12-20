use super::bands::Analyzer;
use crate::feed::{BANDS, CONTROLS, Feed, Input, STEP_SECS, WAVE_BANDS};
use bulb::Scene;
use std::f32::consts::TAU;

const RATE: u32 = 48_000;
const LISTENING_GAIN: f32 = 0.1;
const MEASURE_SECS: f32 = 1.;
const ACTIVE: f32 = 0.15;

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / 8_388_608. - 1.
    }
}

fn pink(seconds: f32, amp: f32, seed: u32) -> Vec<f32> {
    let mut noise = Noise(seed);
    let mut b = [0f32; 6];
    let poles = [0.998_86, 0.993_32, 0.969, 0.8665, 0.55, -0.7616];
    let gains = [
        0.055_517_9,
        0.075_075_9,
        0.153_852,
        0.310_485_6,
        0.532_952_2,
        -0.016_898,
    ];
    (0..(seconds * RATE as f32) as usize)
        .map(|_| {
            let w = noise.next();
            for ((v, p), g) in b.iter_mut().zip(poles).zip(gains) {
                *v = *v * p + w * g;
            }
            (b.iter().sum::<f32>() + w * 0.5362) * amp * 0.11
        })
        .collect()
}

fn tone(seconds: f32) -> Vec<f32> {
    (0..(seconds * RATE as f32) as usize)
        .map(|i| 0.5 * (TAU * 1000. * i as f32 / RATE as f32).sin())
        .collect()
}

fn kick_and_hat(seconds: f32) -> Vec<f32> {
    let mut noise = Noise(7);
    let mut last = 0.;
    (0..(seconds * RATE as f32) as usize)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let kick_t = t % 0.5;
            let hat_t = (t + 0.125) % 0.25;
            let kick = 0.9
                * (-kick_t * 18.).exp()
                * (TAU * (50. + 60. * (-kick_t * 30.).exp()) * kick_t).sin();
            let n = noise.next();
            let hat = 0.35 * (-hat_t * 60.).exp() * (n - last);
            last = n;
            kick + hat
        })
        .collect()
}

#[derive(Debug)]
struct Shape {
    spread: f32,
    peak_to_mean: f32,
    mean: f32,
}

fn shape(waves: &[[f32; WAVE_BANDS]]) -> Shape {
    let mut spread = 0.;
    let mut ratio = 0.;
    let mut mean = 0.;
    let mut lit = 0;
    for w in waves {
        let peak = w.iter().copied().fold(0., f32::max);
        let m = w.iter().sum::<f32>() / WAVE_BANDS as f32;
        spread += w.iter().filter(|v| **v > ACTIVE).count() as f32 / WAVE_BANDS as f32;
        mean += m;
        if m > 1e-4 {
            ratio += peak / m;
            lit += 1;
        }
    }
    let n = waves.len() as f32;
    Shape {
        spread: spread / n,
        peak_to_mean: if lit > 0 { ratio / lit as f32 } else { 0. },
        mean: mean / n,
    }
}

fn steps(signal: &[f32]) -> usize {
    signal.len() / (RATE as usize / 100)
}

fn measured(waves: &[[f32; WAVE_BANDS]]) -> &[[f32; WAVE_BANDS]] {
    let keep = (MEASURE_SECS / STEP_SECS as f32) as usize;
    &waves[waves.len().saturating_sub(keep)..]
}

fn local(signal: &[f32]) -> Shape {
    let mut analyzer = Analyzer::new(RATE);
    let mut feed = Feed::new();
    let mut scene = Scene::new();
    let hop = RATE as usize / 100;
    let mut frames = Vec::new();
    let mut waves = Vec::new();
    for (i, chunk) in signal.chunks_exact(hop).enumerate() {
        let now = i as f64 * STEP_SECS;
        let quiet: Vec<f32> = chunk.iter().flat_map(|v| [v * LISTENING_GAIN; 2]).collect();
        analyzer.push_interleaved(&quiet, 2, &mut frames);
        for frame in frames.drain(..) {
            let bands: Box<[f32; BANDS]> = frame;
            feed.accept(Input::Bands(bands), now);
        }
        crate::wallpaper::bulb::push_controls(&mut scene, feed.step(now));
        waves.push(*feed.wave());
    }
    shape(measured(&waves))
}

fn station(signal: &[f32]) -> Shape {
    let mut analyzer = bulb::audio::Analyzer::new(RATE);
    let mut feed = Feed::new();
    let mut scene = Scene::new();
    let mut spectrum = [0f32; WAVE_BANDS];
    let mut waves = Vec::new();
    let mut i = 0;
    for &v in signal {
        if let Some(controls) = analyzer.push(v, v) {
            analyzer.spectrum(&mut spectrum);
            let bands = spectrum.map(|b| (b.clamp(0., 1.) * 255.).round() / 255.);
            let controls: [f32; CONTROLS] = controls.map(|c| c.clamp(0., 1.));
            feed.accept(Input::Station(controls, Box::new(bands)), 0.);
            let now = i as f64 * STEP_SECS;
            crate::wallpaper::bulb::push_controls(&mut scene, feed.step(now));
            waves.push(*feed.wave());
            i += 1;
        }
    }
    assert!(waves.len() + 2 >= steps(signal));
    shape(measured(&waves))
}

fn assert_alike(name: &str, signal: &[f32]) {
    let (l, s) = (local(signal), station(signal));
    println!("{name}: local {l:?} station {s:?}");
    assert!(
        (l.spread - s.spread).abs() < 0.12,
        "{name}: spread local {l:?} station {s:?}"
    );
    let ratio = s.peak_to_mean / l.peak_to_mean.max(1e-3);
    assert!(
        (0.7..1.45).contains(&ratio),
        "{name}: peak to mean local {l:?} station {s:?}"
    );
}

#[test]
fn single_tone_looks_the_same() {
    assert_alike("tone", &tone(3.));
}

#[test]
fn kick_and_hat_look_the_same() {
    assert_alike("kick", &kick_and_hat(3.));
}

#[test]
fn pink_noise_looks_the_same() {
    assert_alike("pink", &pink(3., 3., 1));
}

#[test]
fn quiet_passage_after_loud_stays_quiet() {
    let mut signal = pink(3., 3., 2);
    signal.extend(pink(2., 0.1, 3));
    let (l, s) = (local(&signal), station(&signal));
    println!("quiet: local {l:?} station {s:?}");
    assert!(s.mean < l.mean + 0.05, "local {l:?} station {s:?}");
    assert!(s.spread < l.spread + 0.12, "local {l:?} station {s:?}");
}
