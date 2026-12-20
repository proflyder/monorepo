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
    pub id: u64,
    pub rect: Rect,
    pub scale: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[must_use]
pub fn points_frame(m: &Monitor) -> Frame {
    let scale = if m.scale > 0. { m.scale } else { 1. };
    Frame {
        x: f64::from(m.rect.x) / scale,
        y: f64::from(m.rect.y) / scale,
        w: f64::from(m.rect.w) / scale,
        h: f64::from(m.rect.h) / scale,
    }
}

pub const LAYOUT_SETTLE_SECS: f64 = 3.;

#[derive(Clone, Debug, Default)]
pub struct LayoutWatch {
    pending: Option<(Vec<Monitor>, f64)>,
}

impl LayoutWatch {
    pub fn changed(
        &mut self,
        current: &[Monitor],
        seen: &[Monitor],
        now: f64,
        displays_asleep: bool,
    ) -> bool {
        if same_monitors(current, seen) || (displays_asleep && seen.len() < current.len()) {
            self.pending = None;
            return false;
        }
        match &self.pending {
            Some((layout, since)) if same_monitors(layout, seen) => {
                if now - since >= LAYOUT_SETTLE_SECS {
                    self.pending = None;
                    true
                } else {
                    false
                }
            }
            _ => {
                self.pending = Some((seen.to_vec(), now));
                false
            }
        }
    }
}

#[must_use]
pub fn same_monitors(a: &[Monitor], b: &[Monitor]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.id == y.id && x.rect == y.rect && (x.scale - y.scale).abs() < 1e-6)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EventWatch {
    pending: Option<(&'static str, f64)>,
}

impl EventWatch {
    pub fn note(&mut self, reason: &'static str, now: f64) {
        self.pending = Some((reason, now));
    }

    pub fn due(&mut self, now: f64) -> Option<&'static str> {
        let (reason, since) = self.pending?;
        if now - since >= LAYOUT_SETTLE_SECS {
            self.pending = None;
            Some(reason)
        } else {
            None
        }
    }
}

pub const FRAME_SLACK_PX: i64 = 2;

#[must_use]
pub fn frame_matches(actual: Rect, expected: Rect) -> bool {
    let near = |a: i64, b: i64| (a - b).abs() <= FRAME_SLACK_PX;
    near(i64::from(actual.x), i64::from(expected.x))
        && near(i64::from(actual.y), i64::from(expected.y))
        && near(i64::from(actual.w), i64::from(expected.w))
        && near(i64::from(actual.h), i64::from(expected.h))
}

pub const FRAME_SLACK_POINTS: f64 = 2.;

#[must_use]
pub fn window_points(physical: Rect, window_scale: f64) -> Frame {
    points_frame(&Monitor {
        id: 0,
        rect: physical,
        scale: window_scale,
    })
}

#[must_use]
pub fn points_match(actual: Frame, expected: Frame) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() <= FRAME_SLACK_POINTS;
    near(actual.x, expected.x)
        && near(actual.y, expected.y)
        && near(actual.w, expected.w)
        && near(actual.h, expected.h)
}

#[must_use]
pub fn window_on_screen(physical: Rect, window_scale: f64, screen: &Monitor) -> bool {
    points_match(window_points(physical, window_scale), points_frame(screen))
}

pub const RETRY_FIRST_SECS: f64 = 1.;
pub const RETRY_MAX_SECS: f64 = 60.;
pub const RETRY_GIVE_UP: u32 = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Backoff {
    failures: u32,
    next_at: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retry {
    Later,
    GiveUp,
}

impl Backoff {
    #[must_use]
    pub fn ready(&self, now: f64) -> bool {
        now >= self.next_at
    }

    pub fn failed(&mut self, now: f64) -> Retry {
        self.failures += 1;
        if self.failures >= RETRY_GIVE_UP {
            return Retry::GiveUp;
        }
        let exp = i32::try_from(self.failures - 1).unwrap_or(i32::MAX);
        self.next_at = now + (RETRY_FIRST_SECS * 2_f64.powi(exp)).min(RETRY_MAX_SECS);
        Retry::Later
    }

    pub fn succeeded(&mut self) {
        *self = Self::default();
    }

    #[must_use]
    pub const fn failures(&self) -> u32 {
        self.failures
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Fine,
    Reposition,
    Rebuild,
}

#[must_use]
pub const fn placement(fits: bool, already_repositioned: bool) -> Placement {
    if fits {
        Placement::Fine
    } else if already_repositioned {
        Placement::Rebuild
    } else {
        Placement::Reposition
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rebuild {
    Start,
    Desktop,
    Monitors,
    Wake,
    Event(&'static str),
    Misplaced,
}

impl Rebuild {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Start => "no screens",
            Self::Desktop => "desktop window replaced",
            Self::Monitors => "monitor layout changed",
            Self::Wake => "resumed from sleep",
            Self::Event(reason) => reason,
            Self::Misplaced => "window still off its screen after repositioning",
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
            id: 1,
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

    fn mon(x: i32, y: i32, w: u32, h: u32, scale: f64) -> Monitor {
        Monitor {
            id: u64::from(x.unsigned_abs()),
            rect: Rect::new(x, y, w, h),
            scale,
        }
    }

    #[test]
    fn mixed_dpi_frames_land_on_their_own_screens() {
        let main = mon(0, 0, 3456, 2234, 2.);
        let frame = |x: f64, y: f64, w: f64, h: f64| Frame { x, y, w, h };
        assert_eq!(points_frame(&main), frame(0., 0., 1728., 1117.));
        assert_eq!(
            points_frame(&mon(1728, 0, 2560, 1440, 1.)),
            frame(1728., 0., 2560., 1440.)
        );
        assert_eq!(
            points_frame(&mon(0, -1440, 2560, 1440, 1.)),
            frame(0., -1440., 2560., 1440.)
        );
        assert_eq!(
            points_frame(&mon(0, 1117, 2560, 1440, 1.)),
            frame(0., 1117., 2560., 1440.)
        );
        assert_eq!(
            points_frame(&mon(3456, 0, 5120, 2880, 2.)),
            frame(1728., 0., 2560., 1440.)
        );
        let right = points_frame(&mon(1728, 0, 2560, 1440, 1.));
        let m = points_frame(&main);
        assert!(right.x >= m.x + m.w);
    }

    #[test]
    fn layout_change_waits_until_stable() {
        let one = vec![mon(0, 0, 3456, 2234, 2.)];
        let two = vec![one[0].clone(), mon(1728, 0, 2560, 1440, 1.)];
        let mut watch = LayoutWatch::default();
        assert!(!watch.changed(&two, &two, 0., false));
        assert!(!watch.changed(&one, &two, 0., false));
        assert!(!watch.changed(&one, &two, 2.9, false));
        assert!(watch.changed(&one, &two, 3., false));
        assert!(!watch.changed(&two, &two, 3.5, false));
    }

    #[test]
    fn flapping_layout_never_rebuilds() {
        let one = vec![mon(0, 0, 3456, 2234, 2.)];
        let two = vec![one[0].clone(), mon(1728, 0, 2560, 1440, 1.)];
        let mut watch = LayoutWatch::default();
        let mut rebuilt = false;
        for step in 0..20 {
            let seen = if step % 2 == 0 { &one } else { &two };
            rebuilt |= watch.changed(&two, seen, f64::from(step), false);
        }
        assert!(!rebuilt);
    }

    #[test]
    fn asleep_displays_do_not_drop_screens() {
        let one = vec![mon(0, 0, 3456, 2234, 2.)];
        let two = vec![one[0].clone(), mon(1728, 0, 2560, 1440, 1.)];
        let mut watch = LayoutWatch::default();
        for t in 0..10 {
            assert!(!watch.changed(&two, &one, f64::from(t), true));
            assert!(!watch.changed(&two, &[], f64::from(t), true));
        }
        assert!(!watch.changed(&one, &two, 0., true));
        assert!(watch.changed(&one, &two, 3., true));
    }

    #[test]
    fn same_count_with_moved_frame_rebuilds() {
        let before = vec![mon(0, 0, 3456, 2234, 2.), mon(1728, 0, 2560, 1440, 1.)];
        let mut after = before.clone();
        after[1].rect = Rect::new(1728, -300, 2560, 1440);
        assert!(!same_monitors(&before, &after));
        let mut watch = LayoutWatch::default();
        assert!(!watch.changed(&before, &after, 0., false));
        assert!(watch.changed(&before, &after, 3., false));
    }

    #[test]
    fn same_frames_with_new_display_id_rebuilds() {
        let before = vec![mon(0, 0, 3456, 2234, 2.), mon(1728, 0, 2560, 1440, 1.)];
        let mut after = before.clone();
        after[1].id = 77;
        assert!(!same_monitors(&before, &after));
        let mut watch = LayoutWatch::default();
        assert!(!watch.changed(&before, &after, 0., false));
        assert!(watch.changed(&before, &after, 3., false));
    }

    #[test]
    fn changed_scale_rebuilds() {
        let before = vec![mon(0, 0, 3456, 2234, 2.)];
        let mut after = before.clone();
        after[0].scale = 1.;
        assert!(!same_monitors(&before, &after));
    }

    #[test]
    fn identical_layout_is_steady() {
        let before = vec![mon(0, 0, 3456, 2234, 2.), mon(1728, 0, 2560, 1440, 1.)];
        assert!(same_monitors(&before, &before.clone()));
    }

    #[test]
    fn events_settle_before_rebuild() {
        let mut watch = EventWatch::default();
        assert_eq!(watch.due(0.), None);
        watch.note("system woke", 0.);
        assert_eq!(watch.due(2.), None);
        watch.note("screens woke", 2.);
        assert_eq!(watch.due(4.), None);
        assert_eq!(watch.due(5.), Some("screens woke"));
        assert_eq!(watch.due(9.), None);
    }

    #[test]
    fn window_frame_must_match_its_screen() {
        let screen = Rect::new(1728, 0, 2560, 1440);
        assert!(frame_matches(screen, screen));
        assert!(frame_matches(Rect::new(1729, 1, 2559, 1440), screen));
        assert!(!frame_matches(Rect::new(1728, -200, 2560, 1440), screen));
        assert!(!frame_matches(Rect::new(0, 0, 2560, 1440), screen));
        assert_eq!(placement(true, false), Placement::Fine);
        assert_eq!(placement(true, true), Placement::Fine);
        assert_eq!(placement(false, false), Placement::Reposition);
        assert_eq!(placement(false, true), Placement::Rebuild);
        assert_eq!(Rebuild::Event("system woke").label(), "system woke");
    }

    #[test]
    fn retina_window_after_wake_is_compared_in_points() {
        let external = Monitor {
            id: 2,
            rect: Rect::new(1728, -323, 2560, 1440),
            scale: 1.,
        };
        let woke = Rect::new(0, -646, 5120, 2880);
        let frame = |x: f64, y: f64, w: f64, h: f64| Frame { x, y, w, h };
        assert_eq!(window_points(woke, 2.), frame(0., -323., 2560., 1440.));
        assert!(!window_on_screen(woke, 2., &external));
        assert_eq!(points_frame(&external), frame(1728., -323., 2560., 1440.));
        assert!(window_on_screen(
            Rect::new(3456, -646, 5120, 2880),
            2.,
            &external
        ));
        assert!(window_on_screen(
            Rect::new(1728, -323, 2560, 1440),
            1.,
            &external
        ));
        assert!(!frame_matches(
            Rect::new(3456, -646, 5120, 2880),
            external.rect
        ));
    }

    #[test]
    fn retina_main_screen_matches_its_own_window() {
        let main = Monitor {
            id: 1,
            rect: Rect::new(0, 0, 3456, 2234),
            scale: 2.,
        };
        assert!(window_on_screen(Rect::new(0, 0, 3456, 2234), 2., &main));
        assert!(!window_on_screen(Rect::new(0, 0, 1728, 1117), 2., &main));
    }

    #[test]
    fn failed_rebuilds_back_off_then_give_up() {
        let mut b = Backoff::default();
        assert!(b.ready(0.));
        assert_eq!(b.failed(0.), Retry::Later);
        assert!(!b.ready(0.5));
        assert!(b.ready(1.));
        assert_eq!(b.failed(1.), Retry::Later);
        assert!(!b.ready(2.9));
        assert!(b.ready(3.));
        for _ in 2..RETRY_GIVE_UP - 1 {
            assert_eq!(b.failed(100.), Retry::Later);
        }
        assert!(b.ready(100. + RETRY_MAX_SECS));
        assert_eq!(b.failed(200.), Retry::GiveUp);
        b.succeeded();
        assert_eq!(b.failures(), 0);
        assert!(b.ready(0.));
    }
}
