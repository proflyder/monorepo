use bulb::{attack, study, Scene};
#[test]
fn controls() {
    assert_eq!(attack(0.), 0.);
    assert!(attack(0.059) < attack(0.060) && attack(0.061) < attack(0.060));
    let at = |t| study(t, 16. / 9.);
    assert!(at(1.0)[12].abs() < 1e-4);
    assert!((at(1.06)[12] - 1.).abs() < 0.001);
    assert!((at(1.19)[16] - 0.5).abs() < 0.001);
    let m = at(2.78);
    assert!((m[16] - m[20]).abs() < 0.0001);
    assert!((m[16] - 0.736842).abs() < 0.0001);
    assert!(m[18] * m[22] < 0. && m[17] > 0. && m[21] > 0.);
    assert_eq!(at(5.5)[12], 0.);
    assert!(at(6.03)[11] > 0.2);
    assert!((at(9.5)[3] - 0.35).abs() < 0.001);
    assert_eq!(at(11.6), at(12.));
}
#[test]
fn event_boundaries_are_continuous() {
    for t in [
        1., 2.5, 2.68, 6., 7., 7.15, 7.3, 7.45, 7.6, 7.75, 7.9, 8.05, 8.2,
    ] {
        let a = study(t - 0.00001, 1.);
        let b = study(t + 0.00001, 1.);
        for j in 0..16 {
            assert!((a[j] - b[j]).abs() < 0.001, "{t} channel {j}");
        }
        let energy = |u: [f32; 64]| (0..8).map(|i| u[17 + 4 * i]).sum::<f32>();
        assert!((energy(a) - energy(b)).abs() < 0.002);
    }
}
#[test]
fn independent_views_skip_frames() {
    let mut s = Scene::new();
    let mut other = s;
    for i in 1..=1200 {
        let v = bulb::fixture(i);
        s.push(v);
        other.push(v);
        let t = f64::from(i) / 100.;
        let a = s.sample(t, 16. / 9.);
        assert!(a.iter().all(|v| v.is_finite()));
        if i % 7 != 0 {
            let _ = other.sample(t, 0.5);
            assert_eq!(other.sample(t, 16. / 9.), a);
        }
    }
}
#[test]
fn invalid_input_does_not_poison_motion() {
    let mut s = Scene::new();
    s.push([f32::NAN; 10]);
    assert!(s.sample(0.01, 1.).iter().all(|n| n.is_finite()));
}

#[test]
fn timbre_changes_colour_and_drifts_in_silence() {
    let render = |mut v: [f32; 10]| {
        let mut scene = Scene::new();
        for _ in 0..400 {
            scene.push(v);
        }
        let active = scene.sample(4., 1.);
        v.fill(0.);
        for _ in 0..160 {
            scene.push(v);
        }
        let held = scene.sample(5.6, 1.);
        for _ in 0..200 {
            scene.push(v);
        }
        let idle = scene.sample(7.6, 1.);
        assert!(idle[1] > held[1] && idle[63] > held[63]);
        assert_eq!(idle[2], 0.01);
        active
    };
    let a = render([0.8, 0.5, 0.1, 0.7, 0.9, 0.2, 0.3, 0., 0., 0.]);
    let b = render([0.5, 0.8, 0.7, 0.7, 0.5, 0.8, 0.3, 0., 0., 0.]);
    assert!((a[15] - b[15]).abs() > 1.);
    assert!(a[48..51]
        .iter()
        .zip(&b[48..51])
        .any(|(x, y)| (x - y).abs() > 0.25));
    let mut grey = a;
    grey[48..51].fill(0.5);
    bulb::tint(&mut grey, 1.);
    assert!(grey[48..51].iter().all(|x| (x - 0.5).abs() < 1e-6));
}

#[test]
fn level_curve_is_bounded_and_interpolated() {
    let mut s = Scene::new();
    let v = [0.8, 0.5, 0.3, 1., 0.5, 0.5, 0., 0., 0., 0.];
    let mut tick = 0;
    for gain in [1., 0.5, 0.25, 0., 1.] {
        let mut last = s.sample(f64::from(tick) * 0.01, 1.)[2];
        for _ in 0..500 {
            tick += 1;
            s.push_level(v, gain);
            let current = s.sample(f64::from(tick) * 0.01, 1.)[2];
            let half = s.sample((f64::from(tick) - 0.5) * 0.01, 1.)[2];
            assert!((0.01..=1.0).contains(&current));
            assert!((current - last).abs() < 0.080);
            assert!((half - (last + current) * 0.5).abs() < 0.0001);
            last = current;
        }
        assert!((last - bulb::response(gain, bulb::DEFAULT_SLOPE)).abs() < 0.0001);
    }
}

#[test]
fn absolute_meter_survives_adaptive_normalization() {
    for rate in [44100, 48000] {
        let mut dsp = bulb::audio::Analyzer::new(rate);
        let mut previous = -1.;
        for amplitude in [0., 0.005, 0.03, 0.1, 0.25, 0.5, 0.9] {
            for n in 0..rate * 2 {
                let x = amplitude
                    * (std::f32::consts::TAU * 400. * (n % rate) as f32 / rate as f32).sin();
                dsp.push(x, -x);
            }
            assert!(dsp.level() > previous);
            previous = dsp.level();
        }
    }
}

#[test]
fn response_is_continuous_and_concave() {
    use bulb::response;
    for slope in [1., 2., 5., 9., 15., 20.] {
        assert_eq!(response(0., slope), 0.01);
        assert!((response(1., slope) - 1.0).abs() < 1e-6);
        let mut previous = 1.;
        for i in 1..=1000 {
            let x = i as f32 / 1000.;
            let step = response(x, slope) - response((i - 1) as f32 / 1000., slope);
            assert!(step > 0. && step <= previous + 0.000001);
            if slope == 1. {
                assert!((response(x, slope) - (0.01 + 0.99 * x)).abs() < 1e-6);
            }
            previous = step;
        }
    }
}
