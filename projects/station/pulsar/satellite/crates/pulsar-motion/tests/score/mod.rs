use std::f32::consts::TAU;

pub struct Score {
    pub rate: u32,
    pub samples: Vec<f32>,
}

pub struct Expect {
    pub impacts: Vec<u32>,
    pub tolerance: u32,
    pub quiet_after: u32,
}

fn numbers(fields: &[&str]) -> Vec<f32> {
    fields.iter().map(|f| f.parse().expect("number")).collect()
}

fn noise(state: &mut u32) -> f32 {
    *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    (*state >> 8) as f32 / 8_388_608.0 - 1.0
}

impl Score {
    pub fn parse(text: &str) -> Self {
        let mut rate = 48_000;
        let mut samples = Vec::new();
        let mut seed = 1u32;
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let v = numbers(&fields[1..]);
            let ms = |x: f32| (x * rate as f32 / 1000.0) as usize;
            match fields[0] {
                "rate" => rate = v[0] as u32,
                "seconds" => samples = vec![0.0; (v[0] * rate as f32) as usize],
                "tone" => {
                    for i in ms(v[0])..ms(v[0] + v[1]).min(samples.len()) {
                        samples[i] += v[3] * (TAU * v[2] * i as f32 / rate as f32).sin();
                    }
                }
                "kick" | "hat" => {
                    for n in 0..v[2] as usize {
                        let start = ms(v[0] + v[1] * n as f32);
                        for k in 0..ms(120.0) {
                            let Some(s) = samples.get_mut(start + k) else {
                                break;
                            };
                            let t = k as f32 / rate as f32;
                            *s += if fields[0] == "kick" {
                                v[3] * (-t / 0.045).exp()
                                    * (TAU * (55.0 + 90.0 * (-t / 0.02).exp()) * t).sin()
                            } else {
                                v[3] * (-t / 0.012).exp() * noise(&mut seed)
                            };
                        }
                    }
                }
                "silence" => {
                    let end = ms(v[0] + v[1]).min(samples.len());
                    samples[ms(v[0])..end].fill(0.0);
                }
                other => panic!("unknown score line {other}"),
            }
        }
        Self { rate, samples }
    }

    pub fn s16_stereo(&self) -> Vec<u8> {
        self.samples
            .iter()
            .flat_map(|s| {
                let v = (s.clamp(-1.0, 1.0) * 32_767.0) as i16;
                let b = v.to_le_bytes();
                [b[0], b[1], b[0], b[1]]
            })
            .collect()
    }
}

impl Expect {
    pub fn parse(text: &str) -> Self {
        let mut e = Self {
            impacts: Vec::new(),
            tolerance: 0,
            quiet_after: 0,
        };
        for line in text.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let values: Vec<u32> = fields[1..].iter().map(|f| f.parse().expect("ms")).collect();
            match fields[0] {
                "impacts" => e.impacts = values,
                "tolerance" => e.tolerance = values[0],
                "quiet_after" => e.quiet_after = values[0],
                other => panic!("unknown expect line {other}"),
            }
        }
        e
    }
}
