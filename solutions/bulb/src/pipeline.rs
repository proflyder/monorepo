use std::f32::consts::TAU;

pub const HOLD_TICKS: u32 = 50;
pub const FADE_TICKS: u32 = 140;
pub const IMPACT: usize = 7;
pub const ACCENT: usize = 8;
pub const SECTION: usize = 9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    pub agc_target: f32,
    pub agc_max_gain: f32,
    pub agc_gate: f32,
    pub agc_attack: f32,
    pub agc_release: f32,
    pub knee: f32,
    pub beat_threshold: f32,
    pub beat_bias: f32,
    pub beat_floor_rise: f32,
    pub beat_floor_fall: f32,
    pub beat_refractory: u32,
    pub accent_air_rise: f32,
    pub accent_air_floor: f32,
    pub accent_flux_rise: f32,
    pub accent_flux_floor: f32,
    pub accent_refractory: u32,
    pub pulse_decay: f32,
    pub pulse_low: f32,
    pub pulse_impact: f32,
    pub level_low: f32,
}

pub const TUNING: Tuning = Tuning {
    agc_target: 0.3,
    agc_max_gain: 64.,
    agc_gate: 2e-4,
    agc_attack: 0.117,
    agc_release: 0.0247,
    knee: 0.6,
    beat_threshold: 0.16,
    beat_bias: 0.009,
    beat_floor_rise: 0.079955585,
    beat_floor_fall: 0.030766765,
    beat_refractory: 12,
    accent_air_rise: 0.07,
    accent_air_floor: 0.12,
    accent_flux_rise: 0.16,
    accent_flux_floor: 0.3,
    accent_refractory: 15,
    pulse_decay: 0.9417645,
    pulse_low: 0.09,
    pulse_impact: 0.19,
    level_low: 0.82,
};

fn sat(v: f32) -> f32 {
    v.clamp(0., 1.)
}

fn clean(v: f32) -> f32 {
    if v.is_finite() {
        sat(v)
    } else {
        0.
    }
}

fn soft(y: f32, knee: f32) -> f32 {
    if y <= knee {
        return y;
    }
    let room = 1. - knee;
    knee + room * (1. - (-(y - knee) / room).exp())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conditioner {
    pub gain: f32,
    floor: f32,
    air: f32,
    flux: f32,
    since_impact: u32,
    since_accent: u32,
    since_frame: u32,
    pulse: f32,
}

pub const MAX_FRAME_TICKS: u32 = 4;

fn over(rate: f32, ticks: u32) -> f32 {
    1. - (1. - rate).powi(ticks as i32)
}

impl Default for Conditioner {
    fn default() -> Self {
        Self {
            gain: 1.,
            floor: 0.,
            air: 0.,
            flux: 0.,
            since_impact: u32::MAX / 2,
            since_accent: u32::MAX / 2,
            since_frame: 0,
            pulse: 0.,
        }
    }
}

impl Conditioner {
    pub fn apply(&mut self, input: [f32; 10], tune: &Tuning) -> [f32; 10] {
        let v = input.map(clean);
        let ticks = (self.since_frame + 1).min(MAX_FRAME_TICKS);
        self.since_frame = 0;
        let envelope = (v[0] + v[1] + v[2] + v[3]) * 0.25;
        let desired = if envelope > tune.agc_gate {
            (tune.agc_target / envelope).clamp(1., tune.agc_max_gain)
        } else {
            1.
        };
        let rate = if desired > self.gain {
            tune.agc_attack
        } else {
            tune.agc_release
        };
        self.gain += (desired - self.gain) * over(rate, ticks);
        let mut out = v;
        for i in [0, 1, 2, 3, 6] {
            out[i] = soft(v[i] * self.gain, tune.knee);
        }
        self.since_impact = self.since_impact.saturating_add(1);
        self.since_accent = self.since_accent.saturating_add(1);
        let low = out[0];
        let rise = (low - self.floor).max(0.) / (tune.beat_bias + self.floor * 0.45);
        let detected = if rise > tune.beat_threshold && self.since_impact >= tune.beat_refractory {
            1. - (-2. * rise).exp()
        } else {
            0.
        };
        let impact = v[IMPACT].max(detected);
        if impact > 0. {
            self.since_impact = 0;
        }
        out[IMPACT] = impact;
        let floor_rate = if low > self.floor {
            tune.beat_floor_rise
        } else {
            tune.beat_floor_fall
        };
        self.floor += (low - self.floor) * over(floor_rate, ticks);
        let air_rise = (out[2] - self.air).max(0.);
        let flux_rise = (out[6] - self.flux).max(0.);
        let lively = (air_rise > tune.accent_air_rise && out[2] > tune.accent_air_floor)
            || (flux_rise > tune.accent_flux_rise && out[6] > tune.accent_flux_floor);
        let found = if lively && self.since_accent >= tune.accent_refractory {
            (air_rise * 3.4 + (out[6] - 0.2).max(0.) * 0.6).clamp(0.1, 0.9)
        } else {
            0.
        };
        let accent = v[ACCENT].max(found);
        if accent > 0. {
            self.since_accent = 0;
        }
        out[ACCENT] = accent;
        self.air = out[2];
        self.flux = out[6];
        self.pulse = (self.pulse * tune.pulse_decay).max(impact);
        out
    }

    pub fn size(&self, low: f32, tune: &Tuning) -> f32 {
        tune.pulse_low * low + tune.pulse_impact * self.pulse
    }

    pub fn relax(&mut self, tune: &Tuning) {
        self.pulse *= tune.pulse_decay;
        self.since_impact = self.since_impact.saturating_add(1);
        self.since_accent = self.since_accent.saturating_add(1);
        self.since_frame = self.since_frame.saturating_add(1);
    }
}

pub fn derived_level(v: &[f32; 10], tune: &Tuning) -> f32 {
    v[3].max(tune.level_low * v[0])
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ambient {
    pub seed: u32,
    pub energy: f32,
    announced: bool,
}

impl Default for Ambient {
    fn default() -> Self {
        Self {
            seed: 0,
            energy: REST_ENERGY,
            announced: false,
        }
    }
}

pub const REST_ENERGY: f32 = 0.04;
const ENERGY_FLOOR: f32 = 0.25;
const ENERGY_SPAN: f32 = 0.45;
const PERIODS: [f32; 3] = [7.3, 4.1, 2.9];

pub fn track_energy(playing: bool, loudness: f32) -> f32 {
    if playing {
        ENERGY_FLOOR + ENERGY_SPAN * clean(loudness)
    } else {
        REST_ENERGY
    }
}

pub fn track_seed(key: &[u8]) -> u32 {
    key.iter().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(*b)).wrapping_mul(0x0100_0193)
    })
}

impl Ambient {
    pub fn new(seed: u32, energy: f32) -> Self {
        Self {
            seed,
            energy: clean(energy),
            announced: false,
        }
    }

    pub fn at(&mut self, tick: u32, brightness: f32) -> [f32; 10] {
        let phase = (self.seed % 360) as f32 / 360. * TAU;
        let section = 0.2 + (self.seed % 4) as f32 / 3. * 0.8;
        let tone = 0.3 + (self.seed / 4 % 360) as f32 / 360. * 0.4;
        let turn = |period: f32| {
            let turns = f64::from(tick) / 100. / f64::from(period);
            TAU * turns.fract() as f32
        };
        let e = self.energy;
        let band = |period: f32| sat(e * (0.6 + 0.4 * (turn(period) + phase).sin()));
        let flux = sat((turn(PERIODS[1]) + phase).cos().abs() * e);
        let announce = if self.announced { 0. } else { section };
        self.announced = true;
        [
            band(PERIODS[0]),
            band(PERIODS[1]),
            band(PERIODS[2]),
            e,
            tone,
            clean(brightness),
            flux,
            0.,
            0.,
            announce,
        ]
    }
}

pub fn blend(from: [f32; 10], to: [f32; 10], k: f32) -> [f32; 10] {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * k)
}

pub fn fade_weight(held: u32) -> f32 {
    if held < HOLD_TICKS {
        return 0.;
    }
    let x = sat((held - HOLD_TICKS) as f32 / FADE_TICKS as f32);
    x * x * (3. - 2. * x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_follows_the_music_at_the_same_speed_for_every_frame_rate() {
        let quiet = [0.02; 10];
        let gain_after = |frame_every: u32, ticks: u32| {
            let mut c = Conditioner::default();
            for tick in 1..=ticks {
                if tick % frame_every == 0 {
                    c.apply(quiet, &TUNING);
                } else {
                    c.relax(&TUNING);
                }
            }
            c.gain
        };
        for ticks in [12, 30, 60] {
            let station = gain_after(1, ticks);
            let capture = gain_after(3, ticks);
            assert!(
                (station - capture).abs() < 0.01 * station,
                "{ticks} ticks: {station} {capture}"
            );
        }
    }

    #[test]
    fn a_long_pause_counts_as_a_short_one() {
        let mut c = Conditioner::default();
        for _ in 0..5_000 {
            c.relax(&TUNING);
        }
        c.apply([0.02; 10], &TUNING);
        assert!(c.gain < 1. + 14. * over(TUNING.agc_attack, MAX_FRAME_TICKS) + 1e-3);
        assert!(c.gain > 1.);
    }
}
