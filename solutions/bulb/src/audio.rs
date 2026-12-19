use std::f32::consts::TAU;

const N: usize = 2048;
const SHORT: usize = N / 2;

pub const SPECTRUM_BANDS: usize = 64;
pub const SPECTRUM_LOW_HZ: f32 = 30.;
pub const SPECTRUM_HIGH_HZ: f32 = 16_000.;
pub const SPECTRUM_FLOOR_DB: f32 = -60.;
pub const SPECTRUM_CEILING_DB: f32 = 0.;
const STEREO_POWER_TO_AMPLITUDE: f32 = 3.;

#[must_use]
pub fn band_edges(rate: u32, size: usize) -> [(usize, usize); SPECTRUM_BANDS] {
    let bin_hz = rate as f32 / size as f32;
    let high = SPECTRUM_HIGH_HZ.min(rate as f32 / 2.);
    let top = (high / bin_hz).floor() as usize;
    let ratio = (high / SPECTRUM_LOW_HZ).ln();
    let mut edges = [(0, 0); SPECTRUM_BANDS];
    let mut prev = ((SPECTRUM_LOW_HZ / bin_hz).floor() as usize).max(1);
    for (i, edge) in edges.iter_mut().enumerate() {
        let f = SPECTRUM_LOW_HZ * (ratio * (i + 1) as f32 / SPECTRUM_BANDS as f32).exp();
        let end = ((f / bin_hz).round() as usize).clamp(prev + 1, top.max(prev + 1));
        *edge = (prev, end);
        prev = end;
    }
    edges
}

#[must_use]
pub fn band_level(amplitude: f32) -> f32 {
    if amplitude.is_nan() || amplitude <= 0. {
        return 0.;
    }
    let db = 20. * amplitude.log10();
    ((db - SPECTRUM_FLOOR_DB) / (SPECTRUM_CEILING_DB - SPECTRUM_FLOOR_DB)).clamp(0., 1.)
}

fn sat(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}
fn db(power: f32) -> f32 {
    10.0 * power.max(1e-12).log10()
}
fn follow(v: &mut f32, target: f32, times: (f32, f32)) {
    let tau = if target > *v { times.0 } else { times.1 };
    *v += (target - *v) * (1.0 - (-10.0 / tau).exp());
    if v.abs() < 1e-12 {
        *v = 0.0;
    }
}

#[derive(Clone, Copy, Default)]
struct Pair(f32, f32);

impl Pair {
    fn norm(self) -> f32 {
        self.0 * self.0 + self.1 * self.1
    }
}

struct Spectrum {
    bins: Vec<f32>,
    scratch: Vec<Pair>,
    roots: Vec<Pair>,
    plan: Vec<(usize, f32)>,
    hz: f32,
}

impl Spectrum {
    fn new(n: usize, rate: u32) -> Self {
        let angle = TAU / n as f32;
        let plan = (0..n)
            .map(|k| {
                let i = k.reverse_bits() >> (usize::BITS - n.ilog2());
                (i, 0.5 - 0.5 * (angle * i as f32).cos())
            })
            .collect();
        let roots = (0..n / 2)
            .map(|i| {
                let (s, c) = (-angle * i as f32).sin_cos();
                Pair(c, s)
            })
            .collect();
        Self {
            bins: vec![0.0; n / 2 + 1],
            scratch: vec![Pair::default(); n],
            roots,
            plan,
            hz: rate as f32 / n as f32,
        }
    }

    fn transform(&mut self, pcm: &[Pair], end: usize) {
        let n = self.scratch.len();
        let base = end + N - n;
        for (dest, &(i, w)) in self.scratch.iter_mut().zip(&self.plan) {
            let x = pcm[(base + i) & (N - 1)];
            *dest = Pair(w * x.0, w * x.1);
        }
        let mut size = 2;
        while size <= n {
            let stride = n / size;
            for block in self.scratch.chunks_exact_mut(size) {
                let (lo, hi) = block.split_at_mut(size / 2);
                for (k, (a, b)) in lo.iter_mut().zip(hi).enumerate() {
                    let w = self.roots[k * stride];
                    let x = w.0 * b.0 - w.1 * b.1;
                    let y = w.0 * b.1 + w.1 * b.0;
                    *b = Pair(a.0 - x, a.1 - y);
                    *a = Pair(a.0 + x, a.1 + y);
                }
            }
            size *= 2;
        }
        let norm = 4.0 / (3 * n * n) as f32;
        self.bins[0] = self.scratch[0].norm() * norm;
        self.bins[n / 2] = self.scratch[n / 2].norm() * norm;
        for k in 1..n / 2 {
            self.bins[k] = (self.scratch[k].norm() + self.scratch[n - k].norm()) * norm;
        }
    }

    fn power(&self, lo: f32, hi: f32) -> f32 {
        let start = (lo + 0.5).floor() as usize;
        let end = (hi + 0.5).floor() as usize;
        if start == end {
            return self.bins[start] * (hi - lo);
        }
        self.bins[start] * (start as f32 + 0.5 - lo)
            + self.bins[start + 1..end].iter().sum::<f32>()
            + self.bins[end] * (hi + 0.5 - end as f32)
    }
}

struct Reference {
    samples: [u8; 1200],
    histogram: [u16; 93],
    count: usize,
    pos: usize,
    target: f32,
    value: f32,
}
impl Reference {
    fn new() -> Self {
        Self {
            samples: [255; 1200],
            histogram: [0; 93],
            count: 0,
            pos: 0,
            target: -24.0,
            value: -24.0,
        }
    }
    fn update(&mut self, d: f32) {
        let removed = self.samples[self.pos];
        if removed != 255 {
            self.histogram[removed as usize] -= 1;
            self.count -= 1;
        }
        self.samples[self.pos] = 255;
        if d > -64.0 {
            let bin = (d.round() + 80.0).clamp(0.0, 92.0) as usize;
            self.samples[self.pos] = bin as u8;
            self.histogram[bin] += 1;
            self.count += 1;
            if self.count == 1 || self.pos.is_multiple_of(10) {
                let mut total = 0;
                for (k, &n) in self.histogram.iter().enumerate() {
                    total += n as usize;
                    if total * 10 >= 9 * self.count {
                        self.target = (k as f32 - 80.0).clamp(-48.0, 0.0);
                        break;
                    }
                }
                if self.count == 1 {
                    self.value = self.target;
                }
            }
            follow(&mut self.value, self.target, (1500.0, 8000.0));
        }
        self.pos = (self.pos + 1) % self.samples.len();
    }
}

struct Trigger {
    history: [f32; 100],
    head: usize,
    n: usize,
    quiet: u8,
    cooldown: u8,
    ready: bool,
}
fn median(values: &mut [f32]) -> f32 {
    let n = values.len();
    let (lower, mid, _) = values.select_nth_unstable_by(n / 2, f32::total_cmp);
    if n.is_multiple_of(2) {
        (*mid + lower.iter().copied().fold(0.0, f32::max)) * 0.5
    } else {
        *mid
    }
}
impl Trigger {
    fn new() -> Self {
        Self {
            history: [0.; 100],
            head: 0,
            n: 0,
            quiet: 0,
            cooldown: 0,
            ready: true,
        }
    }
    fn step(&mut self, s: f32, min: f32, hold: u8) -> f32 {
        let threshold = if self.n >= 20 {
            let mut tmp = self.history;
            let v = &mut tmp[..self.n];
            let m = median(v);
            for x in v.iter_mut() {
                *x = (*x - m).abs();
            }
            (m + 4.4478 * median(v)).clamp(min, 0.85)
        } else {
            min
        };
        self.quiet = if s < 0.7 * threshold {
            self.quiet.saturating_add(1)
        } else {
            0
        };
        if self.quiet >= 2 {
            self.ready = true;
        }
        self.cooldown = self.cooldown.saturating_sub(1);
        let fire = self.ready
            && self.cooldown == 0
            && s >= threshold
            && s > self.history[(self.head + 99) % 100]
            && s >= self.history[(self.head + 98) % 100];
        self.history[self.head] = s;
        self.head = (self.head + 1) % 100;
        self.n = (self.n + 1).min(100);
        if fire {
            self.ready = false;
            self.cooldown = hold;
            sat(0.3 + 0.7 * (s - threshold) / (1.0 - threshold))
        } else {
            0.0
        }
    }
}

#[derive(Default)]
struct Changes {
    blocks: [[f32; 8]; 20],
    sum: [f32; 8],
    ticks: usize,
    n: usize,
    streak: u8,
    cooldown: u16,
    locked: bool,
}

impl Changes {
    fn step(&mut self, features: &[f32; 7], active: bool) -> f32 {
        self.cooldown = self.cooldown.saturating_sub(1);
        for (s, x) in self.sum.iter_mut().zip(features) {
            *s += x;
        }
        self.sum[7] += active as u8 as f32;
        self.ticks += 1;
        if self.ticks < 25 {
            return 0.0;
        }
        self.ticks = 0;
        self.blocks.rotate_left(1);
        self.blocks[19] = self.sum.map(|v| v / 25.);
        self.sum = [0.; 8];
        self.n = (self.n + 1).min(20);
        if self.n < 20 {
            return 0.0;
        }
        let mean = |s: &[[f32; 8]], i: usize| s.iter().map(|b| b[i]).sum::<f32>() / s.len() as f32;
        let (prev, now) = self.blocks.split_at(16);
        let delta = ((0..7)
            .map(|i| (mean(now, i) - mean(prev, i)).powi(2))
            .sum::<f32>()
            / 7.)
            .sqrt();
        if delta < 0.09 {
            self.locked = false;
        }
        if !active
            || self.locked
            || self.cooldown > 0
            || delta < 0.16
            || mean(now, 7) < 0.75
            || mean(prev, 7) < 0.75
        {
            self.streak = 0;
            return 0.;
        }
        self.streak += 1;
        if self.streak < 3 {
            return 0.;
        }
        self.locked = true;
        self.cooldown = 800;
        self.streak = 0;
        sat(delta / 0.35)
    }
}

struct Tempo {
    history: [f32; 600],
    n: usize,
    tick: u8,
    stale: u16,
    candidate: f32,
    streak: u8,
    misses: u8,
    period: f32,
    phase: f32,
    correction: f32,
    target: f32,
    confidence: f32,
}

impl Tempo {
    fn new() -> Self {
        Self {
            history: [0.; 600],
            n: 0,
            tick: 0,
            stale: 0,
            candidate: 0.,
            streak: 0,
            misses: 0,
            period: 0.,
            phase: 0.,
            correction: 0.,
            target: 0.,
            confidence: 0.,
        }
    }

    fn step(&mut self, u: f32) {
        if self.n == self.history.len() {
            self.history.rotate_left(1);
        } else {
            self.n += 1;
        }
        self.history[self.n - 1] = u;
        self.stale = if u >= 0.2 {
            0
        } else {
            self.stale.saturating_add(1)
        };
        if self.period > 0. {
            self.phase = (self.phase + 1. / self.period + self.correction).fract();
        }
        self.tick += 1;
        if self.tick == 25 {
            self.tick = 0;
            self.correction = 0.;
            if self.n >= 300 {
                let (period, phase, score, hit) = self.estimate();
                if score < 0.55 {
                    self.streak = 0;
                } else if (period - self.candidate).abs() <= 0.04 * self.candidate {
                    self.streak = self.streak.saturating_add(1);
                } else {
                    self.streak = 1;
                }
                self.candidate = period;
                if score < 0.55
                    || (self.period > 0. && (period - self.period).abs() > 0.08 * self.period)
                {
                    self.misses += 1;
                    self.target = 0.;
                    if self.misses >= 3 {
                        self.period = 0.;
                        self.misses = 0;
                        self.phase = 0.;
                        self.confidence = 0.;
                    }
                } else {
                    self.misses = 0;
                    if self.streak >= 3 {
                        if self.period == 0. {
                            self.period = period;
                            self.phase = phase;
                        } else {
                            self.period += 0.2 * (period - self.period);
                            let error = (phase - self.phase + 1.5).fract() - 0.5;
                            let limit = 2. / self.period;
                            self.correction = error.clamp(-limit, limit) / 25.;
                        }
                        self.target = sat((score - 0.45) / 0.4) * hit;
                    } else {
                        self.target = 0.;
                    }
                }
            }
        }
        if self.stale as f32 > 1.5 * self.period {
            self.target = 0.;
        }
        follow(&mut self.confidence, self.target, (400., 180.));
    }

    fn estimate(&self) -> (f32, f32, f32, f32) {
        let u = &self.history[..self.n];
        let mean = u.iter().sum::<f32>() / self.n as f32;
        let mut corr = [0.; 102];
        for lag in 32..=100 {
            let (mut aa, mut bb, mut ab) = (0., 0., 0.);
            for (&x, &y) in u.iter().zip(&u[lag..]) {
                let a = x - mean;
                let b = y - mean;
                aa += a * a;
                bb += b * b;
                ab += a * b;
            }
            if aa * bb > 1e-12 {
                corr[lag] = sat(ab / (aa * bb).sqrt());
            }
        }
        let preferred = if self.period > 0. { self.period } else { 50. };
        let mut best = (0., 0., 0., 0.);
        for lag in 32..=100 {
            let (a, b, c) = (corr[lag - 1], corr[lag], corr[lag + 1]);
            if b <= 0. || b < a || b < c {
                continue;
            }
            let curvature = a + c - 2. * b;
            let delta = if lag == 32 || lag == 100 || curvature.abs() < 1e-6 {
                0.
            } else {
                (0.5 * (a - c) / curvature).clamp(-0.5, 0.5)
            };
            let period = lag as f32 + delta;
            let (mut phase, mut strength, mut hit) = (0., 0., 0.);
            for offset in 0..period.ceil() as usize {
                let mut node = (self.n - 1 - offset) as f32;
                let (mut hits, mut count, mut sum) = (0., 0., 0.);
                while node >= 3. {
                    let center = node.round() as usize;
                    if center + 3 < self.n {
                        let peak = u[center - 3..=center + 3]
                            .iter()
                            .copied()
                            .fold(0., f32::max);
                        if peak >= 0.2 {
                            hits += 1.;
                        }
                        sum += peak;
                        count += 1.;
                    }
                    node -= period;
                }
                if count >= 4. && sum / count > strength {
                    strength = sum / count;
                    hit = hits / count;
                    phase = offset as f32 / period;
                }
            }
            let score = 0.55 * b + 0.30 * hit + 0.15 * strength;
            if score > best.2 + 0.04
                || ((score - best.2).abs() <= 0.04
                    && (period - preferred).abs() < (best.0 - preferred).abs())
            {
                best = (period, phase, score, hit);
            }
        }
        best
    }
}

pub struct Analyzer {
    tempo: Tempo,
    ring: Vec<Pair>,
    next: usize,
    hop: usize,
    pending: usize,
    seen: usize,
    dc: f32,
    last: Pair,
    power: f32,
    level: f32,
    open: bool,
    quiet: u16,
    short: Spectrum,
    long: Spectrum,
    edges: [f32; 49],
    ref_level: Reference,
    bass: [f32; 2],
    detail: [[f32; 48]; 2],
    head: usize,
    impacts: Trigger,
    accents: Trigger,
    changes: Changes,
    env: [f32; 7],
    spectrum_edges: [(usize, usize); SPECTRUM_BANDS],
    spectrum_fresh: bool,
}

impl Analyzer {
    pub fn new(sample_rate: u32) -> Self {
        assert!(
            (32000..=96000).contains(&sample_rate) && sample_rate.is_multiple_of(100),
            "sample rate must allow integer 10 ms hops in the range 32–96 kHz"
        );
        let short = Spectrum::new(SHORT, sample_rate);
        let edges =
            std::array::from_fn(|i| 180.0 / short.hz * (16000.0_f32 / 180.0).powf(i as f32 / 48.0));
        Self {
            tempo: Tempo::new(),
            ring: vec![Pair::default(); N],
            next: 0,
            hop: (sample_rate / 100) as usize,
            pending: 0,
            seen: 0,
            dc: (-TAU * 15.0 / sample_rate as f32).exp(),
            last: Pair::default(),
            power: 0.0,
            level: 0.,
            open: false,
            quiet: 0,
            short,
            long: Spectrum::new(N, sample_rate),
            edges,
            ref_level: Reference::new(),
            bass: [-120.; 2],
            detail: [[0.; 48]; 2],
            head: 0,
            impacts: Trigger::new(),
            accents: Trigger::new(),
            changes: Changes::default(),
            env: [0.; 7],
            spectrum_edges: band_edges(sample_rate, N),
            spectrum_fresh: false,
        }
    }

    pub fn beat(&self) -> [f32; 3] {
        if !self.open {
            return [0.0; 3];
        }
        [
            self.tempo.phase,
            self.tempo.confidence,
            self.tempo.period * 10.,
        ]
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    pub fn spectrum(&self, out: &mut [f32; SPECTRUM_BANDS]) {
        if !self.spectrum_fresh {
            out.fill(0.);
            return;
        }
        let bins = &self.long.bins;
        for (band, &(lo, hi)) in out.iter_mut().zip(&self.spectrum_edges) {
            let peak = bins[lo..hi.min(bins.len())]
                .iter()
                .copied()
                .fold(0., f32::max);
            *band = band_level((STEREO_POWER_TO_AMPLITUDE * peak).sqrt());
        }
    }

    #[inline]
    pub fn push(&mut self, left: f32, right: f32) -> Option<[f32; 10]> {
        let clean = |x: f32| {
            if x.is_finite() {
                x.clamp(-16., 16.)
            } else {
                0.
            }
        };
        let x = Pair(clean(left), clean(right));
        if self.seen == 0 {
            self.last = x;
        }
        let prev = self.ring[(self.next + N - 1) & (N - 1)];
        let filter = |v: f32| if v.abs() < 1e-20 { 0.0 } else { v };
        let y = Pair(
            filter(x.0 - self.last.0 + self.dc * prev.0),
            filter(x.1 - self.last.1 + self.dc * prev.1),
        );
        self.last = x;
        self.power += y.norm();
        self.ring[self.next] = y;
        self.next = (self.next + 1) & (N - 1);
        self.seen = (self.seen + 1).min(N + 2 * self.hop);
        self.pending += 1;
        if self.pending != self.hop {
            return None;
        }
        self.pending = 0;
        let mean_square = self.power / (2 * self.hop) as f32;
        let level = db(mean_square);
        let normalized = sat((level + 60.) / 54.);
        self.level = normalized * normalized.sqrt();
        self.power = 0.0;
        Some(self.step(level))
    }

    fn step(&mut self, level: f32) -> [f32; 10] {
        self.quiet = if level < -72.0 {
            self.quiet.saturating_add(1)
        } else {
            0
        };
        if self.quiet == 200 {
            self.ref_level = Reference::new();
        }
        if self.quiet == 100 {
            self.tempo = Tempo::new();
        }
        if self.quiet == 18 {
            self.open = false;
            self.impacts = Trigger::new();
            self.accents = Trigger::new();
            self.bass = [-120.; 2];
            self.detail = [[0.; 48]; 2];
            self.changes.streak = 0;
        }
        if level > -64.0 {
            self.open = true;
        }
        let active = self.open && self.quiet == 0;
        let mut targets = [0.; 7];
        self.spectrum_fresh = self.open && self.seen >= N;
        if self.spectrum_fresh {
            self.long.transform(&self.ring, self.next);
            self.sustain(&mut targets);
        } else {
            self.ref_level.update(-120.);
        }
        let mut result = [0.; 10];
        if self.open && self.seen >= SHORT {
            self.short.transform(&self.ring, self.next);
            let (b, a) = self.transients();
            if active && self.seen >= SHORT + 2 * self.hop {
                targets[6] = b.max(a);
                self.tempo.step(b.max(0.65 * a));
                result[7] = self.impacts.step(b, 0.24, 11);
                result[8] = self.accents.step(a, 0.20, 7);
            } else {
                self.tempo.step(0.);
                self.impacts.step(0., 0.24, 11);
                self.accents.step(0., 0.20, 7);
            }
        } else if self.tempo.n > 0 {
            self.tempo.step(0.);
        }
        let times = [
            (22., 190.),
            (50., 250.),
            (18., 110.),
            (35., 260.),
            (130., 300.),
            (90., 220.),
            (10., 80.),
        ];
        for i in 0..7 {
            follow(&mut self.env[i], targets[i], times[i]);
            result[i] = self.env[i];
        }
        result[9] = self.changes.step(&self.env, active);
        result
    }

    fn sustain(&mut self, out: &mut [f32; 7]) {
        let spec = &self.long;
        let hz = spec.hz;
        let low = spec.power(30. / hz, 160. / hz);
        let body = spec.power(160. / hz, 4000. / hz);
        let air = spec.power(4000. / hz, 16000. / hz);
        let d = db(low + body + air);
        self.ref_level.update(d);
        if d < -64. {
            return;
        }
        let r = self.ref_level.value;
        out[0] = sat((db(low) - r + 33.) / 37.);
        out[1] = sat((db(body) - r + 33.) / 37.);
        out[2] = sat((db(air) - r + 43.) / 44.);
        out[3] = sat((d - r + 30.) / 36.);
        if db(body) > d - 35. {
            let mid = &spec.bins[(160. / hz).ceil() as usize..=(4000. / hz) as usize];
            let avg = mid.iter().sum::<f32>() / mid.len() as f32;
            let g = (mid.iter().map(|p| p.max(1e-12).ln()).sum::<f32>() / mid.len() as f32).exp();
            out[4] = sat(1. - g / (0.6 * avg.max(1e-12)));
        }
        let mut sum = 0.;
        let mut weighted = 0.;
        for (k, &power) in spec.bins[..=(16000. / hz) as usize]
            .iter()
            .enumerate()
            .skip((30. / hz).ceil() as usize)
        {
            let mag = power.sqrt();
            sum += mag;
            weighted += mag * k as f32;
        }
        let centroid = hz * weighted / sum.max(1e-12);
        out[5] = sat((centroid.max(150.) / 150.).log2() / (6500.0_f32 / 150.).log2());
    }

    fn transients(&mut self) -> (f32, f32) {
        let spec = &self.short;
        let hz = spec.hz;
        let b = db(spec.power(30. / hz, 160. / hz));
        let total = db(spec.power(30. / hz, 16000. / hz));
        let r = self.ref_level.value;
        let bass = sat((b - self.bass[self.head]) / 12.)
            * sat((b - r + 30.) / 24.)
            * sat((b - total + 18.) / 12.);
        self.bass[self.head] = b;
        let old = &self.detail[self.head];
        let mut curr = [0.; 48];
        let floor = 10.0_f32.powf((r - 52.) / 10.);
        let mut sum = 0.;
        let mut peak = 0.0_f32;
        for (i, p) in curr.iter_mut().enumerate() {
            *p = spec.power(self.edges[i], self.edges[i + 1]);
            let previous = old[i]
                .max(old[i.saturating_sub(1)])
                .max(old[(i + 1).min(47)]);
            if *p > previous {
                let delta = 10. * ((floor + *p) / (floor + previous)).log10();
                peak = peak.max(delta);
                sum += delta;
            }
        }
        let accent =
            sat(0.6 * sum / 240. + 0.4 * peak / 18.) * sat((db(curr.iter().sum()) - r + 36.) / 25.);
        self.detail[self.head] = curr;
        self.head ^= 1;
        (bass, accent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vibrato_does_not_pump_the_visuals() {
        let out = run(48000, 2000, |n| {
            let t = (n % 48000) as f64 / 48000.;
            let tau = std::f64::consts::TAU;
            let value = 0.3 * (tau * 440. * t + (8. / 6.) * (tau * 6. * t).sin()).sin() as f32;
            (value, value)
        });
        let accents = out[100..].iter().filter(|f| f[8] > 0.).count();
        assert!(accents <= 2, "{accents} false accents");
        assert!(out[100..].iter().all(|f| f[7] == 0.));
    }

    #[test]
    fn input_gain_does_not_override_relative_energy() {
        let mut dsp = Analyzer::new(48000);
        let mut attenuated = Analyzer::new(48000);
        let gain = 10.0_f32.powf(-18. / 20.);
        let mut error = Vec::new();
        let mut rise = 0.;
        for n in 0..48000 * 16 {
            let x = if n % 48000 < 24000 { 0.125 } else { 0.50 };
            let v = x * (TAU * 1000. * (n % 48) as f32 / 48000.).sin();
            let normal = dsp.push(v, v);
            let quiet = attenuated.push(v * gain, v * gain);
            if n >= 48000 * 12 {
                if let (Some(a), Some(b)) = (normal, quiet) {
                    error.push((a[3] - b[3]).abs());
                    if n % 48000 == 23999 {
                        rise -= a[3];
                    }
                    if n % 48000 == 47999 {
                        rise += a[3];
                    }
                }
            }
        }
        assert!(median(&mut error) < 0.05 && rise > 0.5);
    }

    #[test]
    fn allocated_storage_stays_bounded() {
        use std::mem::{size_of, size_of_val};
        let analyzer = Analyzer::new(48000);
        let bytes = size_of::<Analyzer>()
            + size_of_val(analyzer.ring.as_slice())
            + [&analyzer.short, &analyzer.long]
                .into_iter()
                .map(|s| {
                    size_of_val(s.scratch.as_slice())
                        + size_of_val(s.plan.as_slice())
                        + size_of_val(s.bins.as_slice())
                        + size_of_val(s.roots.as_slice())
                })
                .sum::<usize>();
        println!("Analyzer state + vector contents: {bytes} bytes");
        assert!(bytes < 160 * 1024);
    }

    #[test]
    fn spectrum_puts_a_tone_in_its_band_at_its_level() {
        let rate = 48000;
        let mut dsp = Analyzer::new(rate);
        let mut bands = [0.; SPECTRUM_BANDS];
        assert!(dsp.push(0., 0.).is_none());
        dsp.spectrum(&mut bands);
        assert!(bands.iter().all(|b| *b == 0.));
        for n in 0..rate as usize {
            let v = 0.5 * (TAU * 1000. * n as f32 / rate as f32).sin();
            if dsp.push(v, v).is_some() {
                dsp.spectrum(&mut bands);
            }
        }
        let edges = band_edges(rate, N);
        let bin = (1000. * N as f32 / rate as f32).round() as usize;
        let tone = edges
            .iter()
            .position(|&(lo, hi)| (lo..hi).contains(&bin))
            .unwrap();
        let far = edges
            .iter()
            .position(|&(lo, hi)| (lo..hi).contains(&3))
            .unwrap();
        assert!(
            (bands[tone] - band_level(0.5)).abs() < 0.03,
            "{}",
            bands[tone]
        );
        assert!(bands[far] < 0.2, "{}", bands[far]);
        assert!(bands.iter().all(|b| (0.0..=1.0).contains(b)));
    }

    #[test]
    fn spectrum_edges_cover_the_range() {
        for rate in [44_100, 48_000, 96_000] {
            let e = band_edges(rate, N);
            assert!(e.windows(2).all(|w| w[0].1 == w[1].0 && w[0].0 < w[0].1));
            let bin_hz = rate as f32 / N as f32;
            assert!(e[SPECTRUM_BANDS - 1].1 as f32 * bin_hz >= SPECTRUM_HIGH_HZ - bin_hz);
        }
    }

    #[test]
    fn tempo_locks_and_releases() {
        let mut dsp = Analyzer::new(48000);
        let mut matches = 0;
        for n in 0..(48000 * 16) {
            let t = (n % 24000) as f32 / 48000.;
            let y = if (48000..48000 * 15).contains(&n) {
                0.5 * (TAU * 70. * t).sin() * (-t / 0.045).exp()
            } else {
                0.
            };
            if dsp.push(y, y).is_some() && (48000 * 7..48000 * 15).contains(&n) {
                let [phase, confidence, period] = dsp.beat();
                assert!((0.0..1.).contains(&phase));
                if confidence >= 0.65 && (period - 500.).abs() <= 10. {
                    matches += 1;
                }
            }
        }
        assert!(matches >= 720, "{matches}/800 steady hops locked");
        assert_eq!(dsp.beat(), [0.; 3]);
    }

    #[test]
    #[ignore = "set BULB_FFMPEG and BULB_DSP_FILES to a path-list of local audio sources"]
    fn benchmark_audio_files() {
        use std::{env, hint::black_box, process::Command, time::Instant};
        let ffmpeg = env::var_os("BULB_FFMPEG").unwrap();
        let mut times = Vec::new();
        let mut frames = 0;
        let mut impacts = 0;
        let mut accents = 0;
        let mut changes = 0;
        let mut beats = 0;
        for path in env::split_paths(&env::var_os("BULB_DSP_FILES").unwrap()) {
            let output = Command::new(&ffmpeg)
                .args(["-v", "error", "-i"])
                .arg(path)
                .args(["-vn", "-ar", "48000", "-ac", "2", "-f", "f32le", "pipe:1"])
                .output()
                .unwrap();
            assert!(output.status.success());
            let samples: Vec<_> = output
                .stdout
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            let mut dsp = Analyzer::new(48000);
            for hop in samples.as_chunks::<960>().0 {
                let start = Instant::now();
                let mut frame = None;
                for lr in hop.as_chunks::<2>().0 {
                    frame = dsp.push(lr[0], lr[1]);
                }
                let f = black_box(frame.unwrap());
                let beat = black_box(dsp.beat());
                times.push(start.elapsed().as_secs_f64() * 1e6);
                frames += 1;
                impacts += usize::from(f[7] > 0.);
                accents += usize::from(f[8] > 0.);
                changes += usize::from(f[9] > 0.);
                beats += usize::from(beat[1] >= 0.65);
            }
        }
        times.sort_unstable_by(f64::total_cmp);
        println!("{frames} hops, {impacts} impacts, {accents} accents, {changes} sections, {beats} locked hops");
        println!(
            "DSP microseconds per stereo 10 ms, avg {:.2} p50 {:.2} p95 {:.2} p99 {:.2} max {:.2}",
            times.iter().sum::<f64>() / frames as f64,
            times[frames / 2],
            times[95 * frames / 100],
            times[99 * frames / 100],
            times[frames - 1]
        );
    }

    fn run(rate: u32, hops: usize, mut pair: impl FnMut(usize) -> (f32, f32)) -> Vec<[f32; 10]> {
        let mut dsp = Analyzer::new(rate);
        let mut out = Vec::new();
        for n in 0..hops * (rate as usize / 100) {
            let (l, r) = pair(n);
            if let Some(f) = dsp.push(l, r) {
                assert!(f.iter().all(|x| (0.0..=1.0).contains(x)));
                out.push(f);
            }
        }
        assert_eq!(out.len(), hops);
        out
    }

    #[test]
    fn silence_dc_and_nonfinite_stay_quiet() {
        let out = run(48000, 210, |_| (f32::NAN, f32::INFINITY));
        assert!(out.iter().flatten().all(|x| *x == 0.0));
        let out = run(44100, 100, |_| (1., -1.));
        assert!(out.iter().flatten().all(|x| *x == 0.0));
    }

    #[test]
    fn band_separation_and_antiphase() {
        for rate in [44100, 48000] {
            for (band, hz) in [60., 1000., 8000.].into_iter().enumerate() {
                let sine = |n| 0.25 * (TAU * hz * n as f32 / rate as f32).sin();
                let normal = run(rate, 160, |n| (sine(n), sine(n)));
                let inverse = run(rate, 160, |n| (sine(n), -sine(n)));
                for (f, g) in normal[100..].iter().zip(&inverse[100..]) {
                    assert!(f[band] > 0.8);
                    assert!((f[band] - g[band]).abs() < 0.001);
                    assert!(f[..3]
                        .iter()
                        .enumerate()
                        .all(|(k, x)| k == band || *x < 0.1));
                    assert_eq!(f[7] + f[8], 0.);
                }
            }
        }
    }

    #[test]
    fn packed_fft_preserves_channel_power() {
        let mut spectrum = Spectrum::new(N, 48000);
        let pcm: Vec<_> = (0..N)
            .map(|k| Pair(0.25 * (TAU * 20. * k as f32 / N as f32).sin(), 0.0))
            .collect();
        spectrum.transform(&pcm, 0);
        let reference = (0.25_f32.powi(2) / 2.0) / 2.;
        assert!((spectrum.bins.iter().sum::<f32>() - reference).abs() < 1e-6);
        assert!((spectrum.power(15., 25.) - reference).abs() < 1e-6);
    }

    #[test]
    fn causal_kick_train() {
        let out = run(48000, 5100, |n| {
            let t = (n % 24000) as f32 / 48000.;
            let y = if n < 48000 {
                0.
            } else {
                0.5 * (TAU * 70. * t).sin() * (-t / 0.045).exp()
            };
            (y, y)
        });
        let mut early = 0;
        let mut events = 0;
        for group in out[100..].as_chunks::<50>().0 {
            if group[..4].iter().any(|f| f[7] > 0.) {
                early += 1;
            }
            events += group.iter().filter(|f| f[7] > 0.).count();
        }
        assert!(
            early >= 95 && events <= early + 2,
            "{early} on-time, {events} total"
        );
    }

    #[test]
    fn bright_attacks_without_impacts() {
        let out = run(44100, 3200, |n| {
            let k = n.saturating_sub(44100) % (441 * 31);
            let y = if n >= 44100 && k < 441 * 4 {
                0.25 * (TAU * 8000. * k as f32 / 44100.).sin()
            } else {
                0.
            };
            (y, y)
        });
        assert!(
            out[100..]
                .as_chunks::<31>()
                .0
                .iter()
                .filter(|group| group[..4].iter().any(|f| f[8] > 0.))
                .count()
                >= 90
        );
        assert!(out.iter().filter(|f| f[7] > 0.).count() <= 2);
    }

    #[test]
    fn sustained_change_fires_once() {
        let out = run(48000, 1350, |n| {
            let hz = if n < 480000 { 80.0 } else { 8000.0 };
            let v = 0.25 * (TAU * hz * (n % 48000) as f32 / 48000.).sin();
            (v, v)
        });
        assert_eq!(out.iter().filter(|f| f[9] > 0.).count(), 1);
        assert!(out[1000..1250].iter().any(|f| f[9] > 0.));
    }
}
