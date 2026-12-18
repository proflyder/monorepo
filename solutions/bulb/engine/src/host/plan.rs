#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    #[must_use]
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    #[must_use]
    pub fn intersection_area(&self, o: &Self) -> u64 {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = (i64::from(self.x) + i64::from(self.w)).min(i64::from(o.x) + i64::from(o.w));
        let y1 = (i64::from(self.y) + i64::from(self.h)).min(i64::from(o.y) + i64::from(o.h));
        let w = (x1 - i64::from(x0)).max(0);
        let h = (y1 - i64::from(y0)).max(0);
        (w * h) as u64
    }

    #[must_use]
    pub fn covered_by(&self, o: &Self) -> bool {
        let area = u64::from(self.w) * u64::from(self.h);
        area > 0 && self.intersection_area(o) * 100 >= area * 98
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub paused: bool,
    pub covered: Vec<Rect>,
    pub rebuild: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub active: Vec<bool>,
    pub all_idle: bool,
}

#[must_use]
pub fn decide(screens: &[(Rect, bool)], status: &Status) -> Decision {
    let active: Vec<bool> = screens
        .iter()
        .map(|(rect, occluded)| {
            !status.paused && !*occluded && !status.covered.iter().any(|c| rect.covered_by(c))
        })
        .collect();
    let all_idle = !active.iter().any(|a| *a);
    Decision { active, all_idle }
}

pub const SLEEP_GAP_SECS: f64 = 5.;

#[must_use]
pub fn slept(wall_delta: f64, mono_delta: f64) -> bool {
    wall_delta - mono_delta > SLEEP_GAP_SECS || mono_delta > SLEEP_GAP_SECS * 6.
}

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub rect: Rect,
    pub scale: f64,
}

#[must_use]
pub fn same_monitors(a: &[Monitor], b: &[Monitor]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.rect == y.rect && (x.scale - y.scale).abs() < 1e-6)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: Rect = Rect::new(0, 0, 2560, 1440);
    const RIGHT: Rect = Rect::new(2560, 0, 1920, 1080);

    #[test]
    fn coverage_needs_almost_the_whole_screen() {
        assert!(LEFT.covered_by(&LEFT));
        assert!(LEFT.covered_by(&Rect::new(-8, -8, 2576, 1456)));
        assert!(!LEFT.covered_by(&Rect::new(0, 0, 2560, 1300)));
        assert!(!LEFT.covered_by(&RIGHT));
        assert!(!Rect::new(0, 0, 0, 0).covered_by(&LEFT));
    }

    #[test]
    fn fullscreen_game_pauses_only_its_monitor() {
        let status = Status {
            covered: vec![RIGHT],
            ..Status::default()
        };
        let d = decide(&[(LEFT, false), (RIGHT, false)], &status);
        assert_eq!(d.active, vec![true, false]);
        assert!(!d.all_idle);
    }

    #[test]
    fn lock_or_occlusion_idles_everything() {
        let locked = Status {
            paused: true,
            ..Status::default()
        };
        assert!(decide(&[(LEFT, false), (RIGHT, false)], &locked).all_idle);
        let d = decide(&[(LEFT, true), (RIGHT, true)], &Status::default());
        assert!(d.all_idle);
        assert!(decide(&[], &Status::default()).all_idle);
    }

    #[test]
    fn sleep_is_a_wall_clock_jump() {
        assert!(!slept(1.0, 1.0));
        assert!(slept(600., 1.));
        assert!(slept(60., 60.));
        assert!(!slept(2., 1.));
    }

    #[test]
    fn monitor_changes() {
        let a = vec![Monitor {
            rect: LEFT,
            scale: 1.,
        }];
        let mut b = a.clone();
        assert!(same_monitors(&a, &b));
        b[0].scale = 1.5;
        assert!(!same_monitors(&a, &b));
        assert!(!same_monitors(&a, &[]));
    }
}
