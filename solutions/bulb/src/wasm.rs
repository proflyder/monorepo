use super::{audio::Analyzer, study, Scene};
use std::cell::RefCell;
struct State {
    input: [f32; 9600],
    frames: [f32; 110],
    levels: [f32; 11],
    uniforms: [f32; 64],
    analyzer: Option<Analyzer>,
    scene: Scene,
}
thread_local! {static ENGINE:RefCell<State>=RefCell::new(State{
input:[0.;9600],frames:[0.;110],levels:[0.;11],uniforms:[0.;64],analyzer:None,scene:Scene::new()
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
    ENGINE.with(|e| e.borrow_mut().scene = Scene::new());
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
pub extern "C" fn sample(t: f32, aspect: f32, script: bool) -> u32 {
    ENGINE.with(|e| {
        let mut s = e.borrow_mut();
        s.uniforms = if script {
            study(t, aspect)
        } else {
            s.scene.sample(t, aspect)
        };
        s.uniforms.as_ptr() as u32
    })
}

#[no_mangle]
pub extern "C" fn tint_palette(amount: f32) {
    ENGINE.with(|e| super::tint(&mut e.borrow_mut().uniforms, amount));
}
