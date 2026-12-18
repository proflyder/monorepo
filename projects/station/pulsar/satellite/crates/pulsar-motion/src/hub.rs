use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use tracing::{debug, info};

use crate::extract::{CONTROLS, Extractor, Frame};
use crate::tap::{Chunk, Shared};
use crate::wire::{Datagram, Kind};

pub const FRAMES_PER_PACKET: usize = 5;
pub const IDLE: Duration = Duration::from_secs(1);
pub const HOP: Duration = Duration::from_millis(10);
pub const DELAY_SLOTS: usize = 128;

struct Batch {
    frames: [Frame; FRAMES_PER_PACKET],
    count: usize,
    seq: u32,
    first: u32,
    due: Instant,
}

impl Batch {
    fn new() -> Self {
        Self {
            frames: [[0; CONTROLS]; FRAMES_PER_PACKET],
            count: 0,
            seq: 0,
            first: 0,
            due: Instant::now(),
        }
    }

    fn add(&mut self, frame: Frame, due: Instant, epoch: u16) -> Option<(Instant, Datagram)> {
        if self.count == 0 {
            self.first = self.seq;
            self.due = due;
        }
        self.frames[self.count] = frame;
        self.count += 1;
        self.seq = self.seq.wrapping_add(1);
        (self.count == FRAMES_PER_PACKET).then(|| self.take(epoch))
    }

    fn take(&mut self, epoch: u16) -> (Instant, Datagram) {
        let datagram =
            Datagram::encode(Kind::Frames, epoch, self.first, &self.frames[..self.count]);
        self.count = 0;
        (self.due, datagram)
    }
}

struct Schedule {
    queue: VecDeque<(Instant, Datagram)>,
}

impl Schedule {
    fn push(&mut self, shared: &Shared, due: Instant, datagram: Datagram) {
        let due = self.queue.back().map_or(due, |(last, _)| due.max(*last));
        if self.queue.len() == DELAY_SLOTS
            && let Some((_, early)) = self.queue.pop_front()
        {
            shared.broadcast(&early);
        }
        self.queue.push_back((due, datagram));
    }

    fn release(&mut self, shared: &Shared, now: Instant) {
        while self.next().is_some_and(|due| due <= now) {
            if let Some((_, datagram)) = self.queue.pop_front() {
                shared.broadcast(&datagram);
            }
        }
    }

    fn next(&self) -> Option<Instant> {
        self.queue.front().map(|(due, _)| *due)
    }
}

pub struct Hub {
    shared: Arc<Shared>,
    extractor: Extractor,
    generation: u32,
    batch: Batch,
    schedule: Schedule,
    heard: Instant,
}

impl Hub {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            extractor: Extractor::default(),
            generation: 0,
            batch: Batch::new(),
            schedule: Schedule {
                queue: VecDeque::with_capacity(DELAY_SLOTS),
            },
            heard: Instant::now(),
        }
    }

    pub fn run(mut self, rx: &Receiver<Chunk>) {
        loop {
            let now = Instant::now();
            self.schedule.release(&self.shared, now);
            let wait = self
                .schedule
                .next()
                .map_or(IDLE, |due| due.saturating_duration_since(now))
                .min(IDLE);
            match rx.recv_timeout(wait) {
                Ok(chunk) => self.handle(chunk),
                Err(RecvTimeoutError::Timeout) => self.tick(),
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn tick(&mut self) {
        if self.heard.elapsed() >= IDLE {
            self.idle();
        }
    }

    pub fn handle(&mut self, chunk: Chunk) {
        self.heard = Instant::now();
        if chunk.generation != self.generation {
            self.generation = chunk.generation;
            self.reconfigure();
        }
        if !chunk.pcm.is_empty() && self.extractor.active() {
            self.analyze(&chunk);
        }
        self.shared.recycle(chunk.pcm);
    }

    fn analyze(&mut self, chunk: &Chunk) {
        let epoch = self.extractor.epoch();
        let Self {
            shared,
            extractor,
            batch,
            schedule,
            ..
        } = self;
        let mut due = chunk.due;
        extractor.push(&chunk.pcm, |frame| {
            if let Some((at, datagram)) = batch.add(frame, due, epoch) {
                schedule.push(shared, at, datagram);
            }
            due += HOP;
        });
    }

    pub fn idle(&mut self) {
        self.heard = Instant::now();
        self.flush();
        let dropped = self.shared.take_dropped();
        if dropped > 0 {
            debug!("motion: {dropped} chunks dropped");
        }
        self.control(Kind::Idle);
    }

    fn reconfigure(&mut self) {
        self.flush();
        let Some(f) = self.shared.format() else {
            self.extractor.stop();
            self.control(Kind::Stop);
            return;
        };
        let ok = self.extractor.configure(f.rate, f.channels, f.bits);
        self.batch.seq = 0;
        info!(
            "motion: stream {} Hz/{} ch/{} bit, analysis {}",
            f.rate,
            f.channels,
            f.bits,
            if ok { "on" } else { "unsupported" }
        );
    }

    fn flush(&mut self) {
        if self.batch.count == 0 {
            return;
        }
        let (due, datagram) = self.batch.take(self.extractor.epoch());
        self.schedule.push(&self.shared, due, datagram);
    }

    fn control(&mut self, kind: Kind) {
        let datagram = Datagram::encode(kind, self.extractor.epoch(), self.batch.seq, &[]);
        self.schedule.push(&self.shared, Instant::now(), datagram);
        self.schedule.release(&self.shared, Instant::now());
    }
}
