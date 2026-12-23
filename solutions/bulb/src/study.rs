use crate::Scene;
pub fn fixture(tick: u32) -> [f32; 10] {
    let mut v = match tick {
        50..=99 => [0., 0.3, 0.1, 0.3, 0.8, 0.35, 0., 0., 0., 0.],
        100..=111 => [0.9, 0.3, 0.1, 0.7, 0.8, 0.35, 0., 0., 0., 0.],
        112..=249 => [0.1, 0.3, 0.1, 0.4, 0.8, 0.35, 0., 0., 0., 0.],
        250..=329 => [0.8, 0.4, 0.2, 0.7, 0.6, 0.35, 0., 0., 0., 0.],
        330..=599 => {
            let x = ((tick - 330) as f32 / 220.).min(1.);
            [
                0.,
                0.25 + 0.65 * x,
                0.1 + 0.05 * x,
                0.45 + 0.2 * x,
                0.9,
                0.4 + 0.05 * x,
                0.,
                0.,
                0.,
                0.,
            ]
        }
        600..=614 => [0.1, 0.6, 1., 0.7, 0.4, 0.9, 0., 0., 0., 0.],
        615..=699 => [0.1, 0.6, 0.1, 0.6, 0.4, 0.5, 0., 0., 0., 0.],
        700..=999 => [0.9, 0.8, 0.6, 0.9, 0.35, 0.6, 0., 0., 0., 0.],
        _ => [0.; 10],
    };
    if matches!(tick, 100 | 250 | 268) {
        v[7] = 1.;
    }
    if tick == 600 {
        v[8] = 0.9;
    }
    if tick == 820 {
        v[9] = 0.8;
    }
    if (700..=805).contains(&tick) && (tick - 700).is_multiple_of(15) {
        v[7] = 0.75;
    }
    if (702..=807).contains(&tick) && (tick - 702).is_multiple_of(15) {
        v[8] = 0.6;
    }
    v
}
pub fn opacity(t: f32) -> f32 {
    1. - 0.65 * (1. - (t - 9.5).abs() * 2.).clamp(0., 1.)
}
thread_local! {static SCRIPT:Vec<Scene>={
 let mut s=Scene::new();s.drive=1.;s.last_drive=1.;let mut frames=vec![s];
 for tick in 1..=1200{s.advance(fixture(tick),None);frames.push(s);}frames
};}
pub fn study(t: f64, aspect: f32) -> [f32; 64] {
    styled(t, aspect, |_| ())
}
pub fn styled(t: f64, aspect: f32, style: impl FnOnce(&mut Scene)) -> [f32; 64] {
    let t = t.clamp(0., 12.);
    SCRIPT.with(|frames| {
        let mut scene = frames[(t * 100.).ceil() as usize];
        style(&mut scene);
        let mut out = scene.sample(t, aspect);
        out[3] = opacity(t as f32);
        out
    })
}
