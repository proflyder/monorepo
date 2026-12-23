use super::Result;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc,
    },
    time::Instant,
};

pub struct Track {
    frames: Arc<Vec<[f32; 2]>>,
    rate: u32,
    analyzed: usize,
    epoch_start: usize,
    analyzer: bulb::audio::Analyzer,
    scene: bulb::Scene,
    start: Instant,
    offset: Arc<AtomicI64>,
    stream: Option<cpal::Stream>,
}
impl Track {
    pub fn load(path: &Path) -> Result<Self> {
        let mut wav = hound::WavReader::open(path)?;
        let spec = wav.spec();
        let rate = spec.sample_rate;
        if !matches!(spec.channels, 1 | 2) || !matches!(rate, 44100 | 48000) {
            return Err("Expected mono/stereo 44.1 or 48 kHz WAV".into());
        }
        if wav.duration() == 0 || wav.duration() > rate * 600 {
            return Err("Expected nonempty WAV, up to 10 minutes".into());
        }
        let mut frames = Vec::with_capacity(wav.duration() as usize);
        let mut left = None;
        let mut push = |sample: f32| {
            let s = if sample.is_finite() {
                sample.clamp(-1., 1.)
            } else {
                0.
            };
            if spec.channels == 1 {
                frames.push([s, s])
            } else if let Some(l) = left.take() {
                frames.push([l, s])
            } else {
                left = Some(s)
            }
        };
        match spec.sample_format {
            hound::SampleFormat::Float => {
                for s in wav.samples::<f32>() {
                    push(s?)
                }
            }
            hound::SampleFormat::Int => {
                let full = 2f32.powi(i32::from(spec.bits_per_sample) - 1);
                for s in wav.samples::<i32>() {
                    push(s? as f32 / full)
                }
            }
        }
        if frames.is_empty() || left.is_some() {
            return Err("Incomplete WAV frames".into());
        }
        Ok(Self {
            frames: Arc::new(frames),
            rate,
            analyzed: 0,
            epoch_start: 0,
            analyzer: bulb::audio::Analyzer::new(rate),
            scene: bulb::Scene::new(),
            start: Instant::now(),
            offset: Arc::new(AtomicI64::new(i64::MAX)),
            stream: None,
        })
    }
    pub fn start(&mut self) -> Result<()> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("Missing audio output")?;
        let format = device.default_output_config()?;
        let config: cpal::StreamConfig = format.clone().into();
        let ch = config.channels as usize;
        if ch < 2 || format.sample_format() != cpal::SampleFormat::F32 {
            return Err("Windows test host requires a floating-point stereo output".into());
        }
        let rate = config.sample_rate.0 as f64;
        let ratio = self.rate as f64 / rate;
        let mut index = 0u64;
        let frames = self.frames.clone();
        let anchor = self.offset.clone();
        self.start = Instant::now();
        let origin = self.start;
        let stream = device.build_output_stream(
            &config,
            move |buf: &mut [f32], info: &cpal::OutputCallbackInfo| {
                let stamp = info.timestamp();
                let latency = stamp
                    .playback
                    .duration_since(&stamp.callback)
                    .unwrap_or_default();
                let measured = (origin.elapsed() + latency).as_micros() as i64
                    - (index as f64 * 1e6 / rate) as i64;
                let prev = anchor.load(Ordering::Relaxed);
                let anchor_us = if prev == i64::MAX || (measured - prev).abs() > 50000 {
                    measured
                } else {
                    prev + (measured - prev) / 16
                };
                anchor.store(anchor_us, Ordering::Relaxed);
                buf.fill(0.);
                for out in buf.chunks_exact_mut(ch) {
                    let f = index as f64 * ratio;
                    let at = f as usize;
                    if let Some(a) = frames.get(at) {
                        let b = frames.get(at + 1).unwrap_or(a);
                        for c in 0..2 {
                            out[c] = a[c] + (b[c] - a[c]) * f.fract() as f32
                        }
                    }
                    index += 1;
                }
            },
            |e| eprintln!("Audio stream: {e}"),
            None,
        )?;
        stream.play()?;
        self.stream = Some(stream);
        Ok(())
    }
    pub fn time(&self) -> f64 {
        let origin = self.offset.load(Ordering::Relaxed);
        if origin == i64::MAX {
            return 0.;
        }
        (self.start.elapsed().as_micros() as i64 - origin).max(0) as f64 * 1e-6
    }
    pub fn ended(&self, t: f64) -> bool {
        t > self.frames.len() as f64 / f64::from(self.rate) + 1.5
    }
    pub fn sample(&mut self, t: f64, aspect: f32) -> [f32; 64] {
        let hop = self.rate as usize / 100;
        let end = ((t * 100.).ceil() as usize * hop).max(self.analyzed);
        if end.saturating_sub(self.analyzed) > self.rate as usize {
            self.analyzer = bulb::audio::Analyzer::new(self.rate);
            self.analyzed = end.saturating_sub(self.rate as usize / 2);
            self.epoch_start = self.analyzed;
            self.scene = bulb::Scene::new();
        }
        for i in self.analyzed..end {
            let [l, r] = self.frames.get(i).copied().unwrap_or_default();
            if let Some(s) = self.analyzer.push(l, r) {
                self.scene.push_level(s, self.analyzer.level());
            }
        }
        self.analyzed = end;
        self.scene.sample(
            (t - self.epoch_start as f64 / f64::from(self.rate)).max(0.),
            aspect,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wav_fixture_survives_frame_skips_and_resume() -> Result<()> {
        let path =
            std::env::temp_dir().join(format!("bulb-native-{}-fixture.wav", std::process::id()));
        let mut writer = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 2,
                sample_rate: 48000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for i in 0..120000 {
            let t = i as f32 / 48000.;
            let v = if t < 0.25 {
                0
            } else {
                ((t * 70. * std::f32::consts::TAU).sin() * 16000.) as i16
            };
            writer.write_sample(v)?;
            writer.write_sample(-v)?;
        }
        writer.finalize()?;
        let mut a = Track::load(&path)?;
        let mut b = Track::load(&path)?;
        std::fs::remove_file(path)?;
        for tick in 0..76 {
            a.sample(f64::from(tick) * 0.01, 1.);
        }
        let v = b.sample(0.75, 1.);
        assert_eq!(a.sample(0.75, 1.), v);
        assert!(v[4] > v[6]);
        assert!(a.sample(2.2, 1.).iter().all(|x| x.is_finite()));
        Ok(())
    }
}
