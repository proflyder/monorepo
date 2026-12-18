use crate::{audio::Analyzer, Scene};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

const INVALID: i32 = -1;
const STALE: i32 = -2;
const RANGE: i32 = -3;
const HISTORY: usize = 51;
const MAX_SESSIONS: usize = 16;
static NEXT: AtomicU64 = AtomicU64::new(1);
struct Engine {
    id: u64,
    rate: u32,
    channels: u32,
    gain: f32,
    analyzer: Option<Analyzer>,
    history: Box<[Scene]>,
    last: [f32; 10],
    tick: u64,
}
impl Engine {
    fn push(&mut self, values: [f32; 10]) {
        let i = self.tick as usize % HISTORY;
        let mut next = self.history[i];
        if let Some(a) = &self.analyzer {
            next.push_level(values, a.level() * self.gain);
        } else {
            next.push_level(values, values[3] * self.gain);
        }
        self.tick += 1;
        self.history[self.tick as usize % HISTORY] = next;
        self.last = values;
    }
}
thread_local! {static SESSIONS:RefCell<Vec<Engine>>=const{RefCell::new(Vec::new())};}
fn with(id: u64, f: impl FnOnce(&mut Engine) -> i32) -> i32 {
    SESSIONS.with(|list| {
        list.borrow_mut()
            .iter_mut()
            .find(|e| e.id == id)
            .map_or(STALE, f)
    })
}
#[no_mangle]
pub extern "C" fn bulb_abi_version() -> u32 {
    1
}
#[no_mangle]
pub extern "C" fn bulb_create(rate: u32, channels: u32) -> u64 {
    let external = rate == 0 && channels == 0;
    if !external && (!matches!(rate, 44100 | 48000) || !matches!(channels, 1 | 2)) {
        return 0;
    }
    SESSIONS.with(|list| {
        let mut list = list.borrow_mut();
        if list.len() >= MAX_SESSIONS {
            return 0;
        }
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        list.push(Engine {
            id,
            rate,
            channels,
            gain: 1.,
            analyzer: (!external).then(|| Analyzer::new(rate)),
            history: vec![Scene::new(); HISTORY].into_boxed_slice(),
            last: [0.; 10],
            tick: 0,
        });
        id
    })
}
#[no_mangle]
pub extern "C" fn bulb_source_gain(id: u64, gain: f32) -> i32 {
    if !(0.0..=1.0).contains(&gain) {
        return INVALID;
    }
    with(id, |e| {
        e.gain = gain;
        0
    })
}
#[no_mangle]
pub extern "C" fn bulb_destroy(id: u64) -> i32 {
    SESSIONS.with(|list| {
        let mut list = list.borrow_mut();
        list.iter().position(|e| e.id == id).map_or(STALE, |i| {
            list.swap_remove(i);
            0
        })
    })
}
#[no_mangle]
pub extern "C" fn bulb_reset(id: u64) -> i32 {
    with(id, |e| {
        if e.rate != 0 {
            e.analyzer = Some(Analyzer::new(e.rate));
        }
        e.history.fill(Scene::new());
        e.last = [0.; 10];
        e.tick = 0;
        0
    })
}
#[no_mangle]
pub unsafe extern "C" fn bulb_pcm(id: u64, src: *const f32, frames: u32) -> i32 {
    if src.is_null() || !src.is_aligned() || frames == 0 || frames > 48000 {
        return INVALID;
    }
    with(id, |e| {
        let ch = e.channels as usize;
        if ch == 0 {
            return INVALID;
        }
        let data = unsafe { std::slice::from_raw_parts(src, frames as usize * ch) };
        for frame in data.chunks_exact(ch) {
            if let Some(v) = e.analyzer.as_mut().unwrap().push(frame[0], frame[ch - 1]) {
                e.push(v);
            }
        }
        0
    })
}
#[no_mangle]
pub unsafe extern "C" fn bulb_controls(id: u64, input: *const [f32; 10]) -> i32 {
    if input.is_null() || !input.is_aligned() {
        return INVALID;
    }
    let v = unsafe { input.read() };
    if !v.iter().all(|x| (0.0..=1.).contains(x)) {
        return INVALID;
    }
    with(id, |e| {
        if e.channels != 0 {
            return INVALID;
        }
        e.push(v);
        0
    })
}
#[no_mangle]
pub unsafe extern "C" fn bulb_latest(id: u64, tick: *mut u64, output: *mut [f32; 10]) -> i32 {
    if tick.is_null() || output.is_null() || !tick.is_aligned() || !output.is_aligned() {
        return INVALID;
    }
    with(id, |e| {
        unsafe {
            tick.write(e.tick);
            output.write(e.last);
        };
        0
    })
}
#[no_mangle]
pub unsafe extern "C" fn bulb_sample(
    id: u64,
    time_us: u64,
    aspect: f32,
    output: *mut [f32; 64],
) -> i32 {
    if output.is_null() || !output.is_aligned() || !aspect.is_finite() || aspect <= 0. {
        return INVALID;
    }
    with(id, |e| {
        let tick = time_us.div_ceil(10_000);
        if tick > e.tick || e.tick - tick >= HISTORY as u64 {
            return RANGE;
        }
        let state = e.history[tick as usize % HISTORY].sample(time_us as f32 * 1e-6, aspect);
        unsafe { output.write(state) };
        0
    })
}
