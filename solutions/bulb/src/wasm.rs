use super::{
    audio::Analyzer,
    pipeline::{track_energy, track_seed},
    spectrum::Spectrum,
    styled, Look, Scene,
};
use std::cell::RefCell;
struct State {
    input: [f32; 9600],
    frames: [f32; 110],
    levels: [f32; 11],
    uniforms: [f32; 64],
    bands: [f32; 128],
    colors: [f32; 9],
    bytes: Vec<u8>,
    analyzer: Option<Analyzer>,
    spectrum: Spectrum,
    pending: Option<[f32; 10]>,
    scene: Scene,
}
thread_local! {static ENGINE:RefCell<State>=RefCell::new(State{
input:[0.;9600],frames:[0.;110],levels:[0.;11],uniforms:[0.;64],bands:[0.;128],colors:[0.;9],
bytes:Vec::new(),analyzer:None,spectrum:Spectrum::default(),pending:None,scene:Scene::new()
});}
#[no_mangle]
pub extern "C" fn init_audio(rate: u32) -> u32 {
    if rate != 44100 && rate != 48000 {
        return 0;
    }
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        s.analyzer = Some(Analyzer::new(rate));
        s.input.as_ptr() as u32
    })
}
#[no_mangle]
pub extern "C" fn features() -> u32 {
    ENGINE.with(|e| e.borrow().frames.as_ptr() as u32)
}
#[no_mangle]
pub extern "C" fn levels() -> u32 {
    ENGINE.with(|e| e.borrow().levels.as_ptr() as u32)
}
#[no_mangle]
pub extern "C" fn analyze(n: usize) -> usize {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        let s = &mut *s;
        let Some(a) = s.analyzer.as_mut() else {
            return 0;
        };
        let mut count = 0;
        for i in 0..n.min(4800) {
            if let Some(v) = a.push(s.input[i], s.input[4800 + i]) {
                s.frames[count * 10..count * 10 + 10].copy_from_slice(&v);
                s.levels[count] = a.level();
                count += 1;
            }
        }
        count
    })
}
#[no_mangle]
pub extern "C" fn reset() {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        let (look, smoothing, slope) = (s.scene.look, s.scene.smoothing, s.scene.slope);
        s.scene = Scene::new();
        s.scene.look = look;
        s.scene.smoothing = smoothing;
        s.scene.slope = slope;
        s.spectrum.reset();
        s.pending = None;
    });
}
#[no_mangle]
pub extern "C" fn response(level: f32, slope: f32) -> f32 {
    super::response(level, slope)
}
#[no_mangle]
pub extern "C" fn push(smooth: f32, level: f32, slope: f32) {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        let vals = s.frames[..10].try_into().unwrap();
        s.scene.smoothing = smooth;
        s.scene.slope = slope;
        s.scene.push_level(vals, level);
    });
}
#[no_mangle]
pub extern "C" fn push_frame(gain: f32) {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        let vals = s.frames[..10].try_into().unwrap();
        s.scene.push_scaled(vals, gain.clamp(0., 1.));
    });
}
#[no_mangle]
pub extern "C" fn gap() {
    ENGINE.with(|e| e.borrow_mut().scene.gap());
}
#[no_mangle]
pub extern "C" fn spectrum_input() -> u32 {
    ENGINE.with(|e| e.borrow().bands.as_ptr() as u32)
}
#[no_mangle]
pub extern "C" fn spectrum() -> u32 {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        let s = &mut *s;
        s.pending = s.spectrum.push(&s.bands);
        u32::from(s.pending.is_some())
    })
}
#[no_mangle]
pub extern "C" fn step(gain: f32) -> u32 {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        if let Some(v) = s.pending.take() {
            s.scene.push_scaled(v, gain.clamp(0., 1.));
            1
        } else {
            s.scene.gap();
            0
        }
    })
}
#[no_mangle]
pub extern "C" fn set_look(
    chroma: f32,
    rays: f32,
    glow: f32,
    clarity: f32,
    optics: f32,
    reflections: f32,
) -> u32 {
    ENGINE.with(|e| {
        Look::from_array([chroma, rays, glow, clarity, optics, reflections])
            .map(|look| e.borrow_mut().scene.look = look)
            .is_some()
            .into()
    })
}
#[no_mangle]
pub extern "C" fn palette_input() -> u32 {
    ENGINE.with(|e| e.borrow().colors.as_ptr() as u32)
}
#[no_mangle]
pub extern "C" fn set_palette(fade_ms: u32) {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        let colors = s.colors;
        s.scene.set_palette(colors, fade_ms.div_ceil(10));
    });
}
#[no_mangle]
pub extern "C" fn palette_output() -> u32 {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        s.colors = s.scene.palette();
        s.colors.as_ptr() as u32
    })
}
#[no_mangle]
pub extern "C" fn bytes_input(len: u32) -> u32 {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        s.bytes.clear();
        s.bytes.resize(len.min(1 << 22) as usize, 0);
        s.bytes.as_ptr() as u32
    })
}
#[no_mangle]
pub extern "C" fn set_track(playing: bool, loudness: f32) {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        let seed = track_seed(&s.bytes);
        s.scene.set_track(seed, track_energy(playing, loudness));
    });
}
#[no_mangle]
pub extern "C" fn set_artwork(width: u32, height: u32) -> u32 {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        let s = &mut *s;
        u32::from(s.scene.set_artwork(&s.bytes, width, height))
    })
}
#[no_mangle]
pub extern "C" fn gain() -> f32 {
    ENGINE.with(|e| e.borrow().scene.gain())
}
#[no_mangle]
pub extern "C" fn sample(t: f64, aspect: f32, script: bool) -> u32 {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        s.uniforms = if script {
            let (look, colors) = (s.scene.look, s.scene.palette());
            styled(t, aspect, |scene| {
                scene.look = look;
                scene.set_palette(colors, 0);
            })
        } else {
            s.scene.sample(t, aspect)
        };
        s.uniforms.as_ptr() as u32
    })
}
#[no_mangle]
pub extern "C" fn spill(cx: f32, cy: f32, radius: f32, aspect: f32) -> u32 {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        s.uniforms = super::spill(&s.uniforms, [cx, cy, radius, aspect]);
        s.uniforms.as_ptr() as u32
    })
}
