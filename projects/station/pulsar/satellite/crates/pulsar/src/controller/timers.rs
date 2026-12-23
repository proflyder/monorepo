use std::collections::{BTreeMap, BTreeSet};

use pulsar_core::now_ms;
use pulsar_esphome::{TimerEvent, TimerInfo};
use tracing::{info, warn};

use super::earcons;
use super::logic::{self, HaTimer, Phase};
use super::ports::Display;
use super::{Controller, Pending, Tk};

pub const TIMER_RING_MAX_MS: i64 = 15 * 60 * 1000;
const HA_FINISH_GRACE_MS: i64 = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingStep {
    Stop,
    Yield,
    Play,
}

#[derive(Debug, Default)]
pub struct Ring {
    ringing: bool,
    yielded: bool,
    started_ms: i64,
}

impl Ring {
    pub fn ringing(&self) -> bool {
        self.ringing
    }

    pub fn start(&mut self, now: i64) {
        self.ringing = true;
        self.yielded = false;
        self.started_ms = now;
    }

    pub fn stop(&mut self) {
        self.ringing = false;
        self.yielded = false;
    }

    pub fn next(&mut self, now: i64, busy: bool) -> Option<RingStep> {
        if !self.ringing {
            return None;
        }
        if now - self.started_ms > TIMER_RING_MAX_MS {
            return Some(RingStep::Stop);
        }
        if busy {
            self.yielded = true;
            return Some(RingStep::Yield);
        }
        Some(RingStep::Play)
    }

    pub fn take_yield(&mut self) -> bool {
        std::mem::take(&mut self.yielded)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimerEffects {
    pub started: bool,
    pub finished: bool,
}

#[derive(Debug, Default)]
pub struct HaTimers {
    timers: BTreeMap<String, HaTimer>,
    rung_without_ha: BTreeSet<String>,
    shown_timer: String,
    shown: HaTimer,
    ring: Ring,
}

impl HaTimers {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ringing(&self) -> bool {
        self.ring.ringing()
    }

    pub fn on_event(&mut self, t: TimerInfo, now: i64) -> TimerEffects {
        let mut effects = TimerEffects::default();
        let data = HaTimer {
            active: t.is_active,
            end_ms: now + i64::from(t.seconds_left) * 1000,
            seconds_left: t.seconds_left,
        };
        match t.event {
            TimerEvent::Started => {
                effects.started = !self.timers.contains_key(&t.id);
                self.timers.insert(t.id, data);
            }
            TimerEvent::Updated => {
                self.timers.insert(t.id, data);
            }
            TimerEvent::Cancelled => {
                self.timers.remove(&t.id);
            }
            TimerEvent::Finished => {
                self.timers.remove(&t.id);
                effects.finished = !self.rung_without_ha.remove(&t.id);
            }
        }
        effects
    }

    pub fn take_overdue(&mut self, now: i64) -> bool {
        let overdue = |t: &HaTimer| t.active && now >= t.end_ms + HA_FINISH_GRACE_MS;
        let ids: Vec<String> = self
            .timers
            .iter()
            .filter(|(_, t)| overdue(t))
            .map(|(id, _)| id.clone())
            .collect();
        for id in &ids {
            self.timers.remove(id);
        }
        let found = !ids.is_empty();
        self.rung_without_ha.extend(ids);
        found
    }

    fn overdue_in(&self, now: i64) -> Option<u64> {
        self.timers
            .values()
            .filter(|t| t.active)
            .map(|t| (t.end_ms + HA_FINISH_GRACE_MS - now).max(0) as u64)
            .min()
    }

    pub fn show(&mut self, display: &Display, now: i64) -> Option<u64> {
        let Some((id, best, left)) = logic::pick_timer(&self.timers, now) else {
            if !self.shown_timer.is_empty() {
                display.clock.set_timer(0, true);
            }
            self.shown_timer.clear();
            return None;
        };
        let same = id == self.shown_timer
            && best.active == self.shown.active
            && if best.active {
                best.end_ms == self.shown.end_ms
            } else {
                best.seconds_left == self.shown.seconds_left
            };
        if !same {
            display.clock.set_timer(left, best.active);
            self.shown_timer = id.to_owned();
            self.shown = best;
        }
        best.active.then_some(left as u64)
    }

    pub fn ring(&mut self, now: i64, busy: bool) -> Option<RingStep> {
        self.ring.next(now, busy)
    }

    pub fn start_ring(&mut self, now: i64) {
        self.ring.start(now);
    }

    pub fn stop_ring(&mut self) {
        self.ring.stop();
    }

    pub fn take_yield(&mut self) -> bool {
        self.ring.take_yield()
    }
}

impl Controller {
    pub(super) fn on_timer_event(&mut self, t: TimerInfo) {
        info!(
            "timer {} '{}' ({}) left={} active={}",
            t.event as u32,
            t.name,
            t.id,
            t.seconds_left,
            u8::from(t.is_active)
        );
        let now = now_ms();
        let effects = self.timers_ha.on_event(t, now);
        if effects.started {
            self.deps.display.leds.show_timer_started();
        }
        if effects.finished {
            self.start_timer_ring(now);
        }
        self.show_timers();
    }

    fn start_timer_ring(&mut self, now: i64) {
        if self.timers_ha.ringing() {
            return;
        }
        self.timers_ha.start_ring(now);
        self.settle_audio();
        self.update_ui();
        self.ring_timer();
    }

    pub(super) fn show_timers(&mut self) {
        self.timers.cancel(Tk::TimerTick);
        let now = now_ms();
        if self.timers_ha.take_overdue(now) {
            warn!("timer ended without an event from Home Assistant");
            self.start_timer_ring(now);
        }
        let end = self.timers_ha.show(&self.deps.display, now);
        if let Some(ms) = end.into_iter().chain(self.timers_ha.overdue_in(now)).min() {
            self.timers.set(Tk::TimerTick, ms);
        }
    }

    pub(super) fn ring_timer(&mut self) {
        self.timers.cancel(Tk::RingTick);
        let busy =
            self.session.announcing() || matches!(self.phase(), Phase::Speaking | Phase::Call);
        match self.timers_ha.ring(now_ms(), busy) {
            None | Some(RingStep::Yield) => {}
            Some(RingStep::Stop) => self.stop_timer_ring(),
            Some(RingStep::Play) => {
                let sound = earcons::path(self.model.earcons.timer);
                self.play_announce(vec![sound], Pending::Ring);
            }
        }
    }

    pub(super) fn resume_ring(&mut self) {
        if self.timers_ha.take_yield() {
            self.ring_timer();
        }
    }

    pub(super) fn stop_timer_ring(&mut self) {
        self.timers_ha.stop_ring();
        self.timers.cancel(Tk::RingTick);
        self.interrupt_speech();
        self.settle_audio();
        self.update_ui();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::logic::pick_timer;

    fn timer(event: TimerEvent, id: &str, seconds_left: u32, active: bool) -> TimerInfo {
        TimerInfo {
            event,
            id: id.into(),
            name: "tea".into(),
            total_seconds: 60,
            seconds_left,
            is_active: active,
        }
    }

    #[test]
    fn started_updated_cancelled_and_finished() {
        let mut t = HaTimers::new();
        let now = 1_000_000;
        let e = t.on_event(timer(TimerEvent::Started, "a", 10, true), now);
        assert_eq!(
            e,
            TimerEffects {
                started: true,
                finished: false
            }
        );
        assert_eq!(t.timers.get("a").unwrap().end_ms, now + 10_000);
        let e = t.on_event(timer(TimerEvent::Started, "a", 9, true), now);
        assert!(!e.started);
        let e = t.on_event(timer(TimerEvent::Finished, "a", 0, false), now);
        assert!(e.finished);
        assert!(t.timers.is_empty());
    }

    #[test]
    fn a_timer_ha_never_finishes_is_overdue_once() {
        let mut t = HaTimers::new();
        t.on_event(timer(TimerEvent::Started, "a", 10, true), 0);
        t.on_event(timer(TimerEvent::Started, "paused", 1, false), 0);
        assert_eq!(t.overdue_in(0), Some(15_000));
        assert!(!t.take_overdue(14_999));
        assert!(t.take_overdue(15_000));
        assert!(!t.take_overdue(20_000));
        assert_eq!(t.overdue_in(20_000), None);
        let late = t.on_event(timer(TimerEvent::Finished, "a", 0, false), 21_000);
        assert!(!late.finished);
    }

    #[test]
    fn paused_timer_keeps_its_seconds() {
        let mut t = HaTimers::new();
        t.on_event(timer(TimerEvent::Started, "a", 5, false), 0);
        assert_eq!(pick_timer(&t.timers, 0), Some(("a", t.timers["a"], 5_000)));
    }

    #[test]
    fn ring_plays_yields_and_stops_at_the_ceiling() {
        let mut t = HaTimers::new();
        let t0 = 5_000;
        assert_eq!(t.ring(t0, false), None);
        t.start_ring(t0);
        assert!(t.ringing());
        assert_eq!(t.ring(t0, false), Some(RingStep::Play));
        assert_eq!(t.ring(t0 + 100, true), Some(RingStep::Yield));
        assert!(t.take_yield());
        assert!(!t.take_yield());
        assert_eq!(t.ring(t0 + 200, false), Some(RingStep::Play));
        assert_eq!(t.ring(t0 + TIMER_RING_MAX_MS, false), Some(RingStep::Play));
        assert_eq!(
            t.ring(t0 + TIMER_RING_MAX_MS + 1, false),
            Some(RingStep::Stop)
        );
        t.stop_ring();
        assert!(!t.ringing());
        assert_eq!(t.ring(t0, false), None);
    }
}
