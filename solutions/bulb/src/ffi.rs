use crate::{
    audio::Analyzer,
    pipeline::{track_energy, track_seed},
    Look, Scene,
};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

const INVALID: i32 = -1;
const STALE: i32 = -2;
const RANGE: i32 = -3;
const GREY: i32 = -4;
const MAX_ARTWORK: usize = 1024 * 1024 * 4;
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
        match &self.analyzer {
            Some(a) => next.push_level(values, a.level() * self.gain),
            None => next.push_scaled(values, self.gain),
        }
        self.commit(next);
        self.last = values;
    }
    fn gap(&mut self) {
        let mut next = self.history[self.tick as usize % HISTORY];
        next.gap();
        self.commit(next);
    }
    fn commit(&mut self, next: Scene) {
        self.tick += 1;
        self.history[self.tick as usize % HISTORY] = next;
    }
    fn latest(&mut self) -> &mut Scene {
        &mut self.history[self.tick as usize % HISTORY]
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
    2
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
pub extern "C" fn bulb_gap(id: u64) -> i32 {
    with(id, |e| {
        if e.channels != 0 {
            return INVALID;
        }
        e.gap();
        0
    })
}
#[no_mangle]
pub unsafe extern "C" fn bulb_look(id: u64, input: *const [f32; 6]) -> i32 {
    if input.is_null() || !input.is_aligned() {
        return INVALID;
    }
    let Some(look) = Look::from_array(unsafe { input.read() }) else {
        return INVALID;
    };
    with(id, |e| {
        e.history.iter_mut().for_each(|s| s.look = look);
        0
    })
}
#[no_mangle]
pub unsafe extern "C" fn bulb_palette(id: u64, input: *const [f32; 9], fade_ms: u32) -> i32 {
    if input.is_null() || !input.is_aligned() {
        return INVALID;
    }
    let colors = unsafe { input.read() };
    if !colors.iter().all(|c| (0.0..=1.).contains(c)) {
        return INVALID;
    }
    with(id, |e| {
        e.latest().set_palette(colors, fade_ms.div_ceil(10));
        0
    })
}
#[no_mangle]
pub unsafe extern "C" fn bulb_track(
    id: u64,
    key: *const u8,
    len: u32,
    playing: u32,
    loudness: f32,
) -> i32 {
    if (key.is_null() && len > 0) || playing > 1 || !(0.0..=1.).contains(&loudness) {
        return INVALID;
    }
    let bytes = if len == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(key, len as usize) }
    };
    let seed = track_seed(bytes);
    with(id, |e| {
        e.latest()
            .set_track(seed, track_energy(playing == 1, loudness));
        0
    })
}
#[no_mangle]
pub unsafe extern "C" fn bulb_artwork(id: u64, rgba: *const u8, width: u32, height: u32) -> i32 {
    let Some(len) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return INVALID;
    };
    if rgba.is_null() || len == 0 || len > MAX_ARTWORK {
        return INVALID;
    }
    let pixels = unsafe { std::slice::from_raw_parts(rgba, len) };
    with(id, |e| {
        if e.latest().set_artwork(pixels, width, height) {
            0
        } else {
            GREY
        }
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
#[no_mangle]
pub unsafe extern "C" fn bulb_spill(
    input: *const [f32; 64],
    place: *const [f32; 4],
    output: *mut [f32; 64],
) -> i32 {
    if input.is_null() || place.is_null() || output.is_null() {
        return INVALID;
    }
    if !input.is_aligned() || !place.is_aligned() || !output.is_aligned() {
        return INVALID;
    }
    let state = crate::spill(unsafe { &input.read() }, unsafe { place.read() });
    unsafe { output.write(state) };
    0
}
