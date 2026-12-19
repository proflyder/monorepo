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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rebuild {
    Start,
    Desktop,
    Monitors,
    Wake,
}

impl Rebuild {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Start => "no screens",
            Self::Desktop => "desktop window replaced",
            Self::Monitors => "monitor layout changed",
            Self::Wake => "resumed from sleep",
        }
    }
}

#[must_use]
pub fn rebuild_reason(
    no_screens: bool,
    desktop: bool,
    monitors_changed: bool,
    woke: bool,
) -> Option<Rebuild> {
    if no_screens {
        Some(Rebuild::Start)
    } else if woke {
        Some(Rebuild::Wake)
    } else if desktop {
        Some(Rebuild::Desktop)
    } else if monitors_changed {
        Some(Rebuild::Monitors)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Child<H> {
    pub alive: bool,
    pub ancestor: Option<H>,
}

#[must_use]
pub fn attached<H: PartialEq>(parent_alive: bool, target: &H, children: &[Child<H>]) -> bool {
    parent_alive
        && children
            .iter()
            .all(|c| c.alive && c.ancestor.as_ref() == Some(target))
}

#[must_use]
pub fn parent_fits(parent: Option<Rect>, monitor: Rect) -> bool {
    parent.is_some_and(|p| monitor.covered_by(&p))
}

#[derive(Debug, Default)]
pub struct ChangeLog {
    last: Option<String>,
}

impl ChangeLog {
    pub fn fresh(&mut self, line: &str) -> bool {
        if self.last.as_deref() == Some(line) {
            return false;
        }
        self.last = Some(line.to_owned());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: Rect = Rect::new(0, 0, 2560, 1440);

    #[test]
    fn desktop_parent_must_cover_the_monitor() {
        assert!(parent_fits(Some(LEFT), LEFT));
        assert!(parent_fits(Some(Rect::new(-1920, 0, 4480, 1440)), LEFT));
        assert!(!parent_fits(Some(Rect::new(640, 0, 1920, 1440)), LEFT));
        assert!(!parent_fits(Some(Rect::new(0, 0, 0, 0)), LEFT));
        assert!(!parent_fits(None, LEFT));
    }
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

    #[test]
    fn restyled_child_stays_attached() {
        let progman = 1usize;
        let child = Child {
            alive: true,
            ancestor: Some(progman),
        };
        assert!(attached(true, &progman, &[child]));
        assert!(!attached(false, &progman, &[child]));
        assert!(!attached(
            true,
            &progman,
            &[Child {
                alive: false,
                ancestor: Some(progman)
            }]
        ));
        assert!(!attached(
            true,
            &progman,
            &[Child {
                alive: true,
                ancestor: Some(7)
            }]
        ));
    }

    #[test]
    fn steady_desktop_needs_no_rebuild() {
        assert_eq!(rebuild_reason(false, false, false, false), None);
        assert_eq!(rebuild_reason(true, true, true, true), Some(Rebuild::Start));
        assert_eq!(
            rebuild_reason(false, true, false, false),
            Some(Rebuild::Desktop)
        );
        assert_eq!(
            rebuild_reason(false, false, true, false),
            Some(Rebuild::Monitors)
        );
        assert_eq!(
            rebuild_reason(false, true, false, true),
            Some(Rebuild::Wake)
        );
    }

    #[test]
    fn same_line_is_logged_once() {
        let mut log = ChangeLog::default();
        assert!(log.fresh("wallpaper on 1 screen(s)"));
        assert!(!log.fresh("wallpaper on 1 screen(s)"));
        assert!(log.fresh("wallpaper on 2 screen(s)"));
        assert!(log.fresh("wallpaper on 1 screen(s)"));
    }
}
