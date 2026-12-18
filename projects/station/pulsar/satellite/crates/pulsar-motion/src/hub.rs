use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use tracing::{debug, info};

use crate::extract::{Extractor, Frame};
use crate::tap::{Bytes, Chunk, Shared};
use crate::wire::{Kind, Packet};

pub const FRAMES_PER_PACKET: usize = 5;
pub const IDLE: Duration = Duration::from_secs(1);

pub struct Hub {
    shared: Arc<Shared>,
    extractor: Extractor,
    generation: u32,
    pending: Vec<Frame>,
    seq: u32,
    first: u32,
}

impl Hub {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            extractor: Extractor::default(),
            generation: 0,
            pending: Vec::with_capacity(FRAMES_PER_PACKET),
            seq: 0,
            first: 0,
        }
    }

    pub fn run(mut self, rx: &Receiver<Chunk>) {
        loop {
            match rx.recv_timeout(IDLE) {
                Ok(chunk) => self.handle(&chunk),
                Err(RecvTimeoutError::Timeout) => self.idle(),
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    pub fn handle(&mut self, chunk: &Chunk) {
        if chunk.generation != self.generation {
            self.generation = chunk.generation;
            self.reconfigure();
        }
        if chunk.pcm.is_empty() || !self.extractor.active() {
            return;
        }
        let mut frames = Vec::new();
        self.extractor.push(&chunk.pcm, |f| frames.push(f));
        for frame in frames {
            self.add(frame);
        }
    }

    pub fn idle(&mut self) {
        self.flush();
        let dropped = self.shared.take_dropped();
        if dropped > 0 {
            debug!("motion: {dropped} chunks dropped");
        }
        self.send(Kind::Idle, Vec::new());
    }

    fn reconfigure(&mut self) {
        self.flush();
        let Some(f) = self.shared.format() else {
            self.extractor.stop();
            self.send(Kind::Stop, Vec::new());
            return;
        };
        let ok = self.extractor.configure(f.rate, f.channels, f.bits);
        self.seq = 0;
        info!(
            "motion: stream {} Hz/{} ch/{} bit, analysis {}",
            f.rate,
            f.channels,
            f.bits,
            if ok { "on" } else { "unsupported" }
        );
    }

    fn add(&mut self, frame: Frame) {
        if self.pending.is_empty() {
            self.first = self.seq;
        }
        self.seq = self.seq.wrapping_add(1);
        self.pending.push(frame);
        if self.pending.len() >= FRAMES_PER_PACKET {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let frames = std::mem::take(&mut self.pending);
        self.pending.reserve(FRAMES_PER_PACKET);
        self.send(Kind::Frames, frames);
    }

    fn send(&self, kind: Kind, frames: Vec<Frame>) {
        let packet = Packet {
            kind,
            epoch: self.extractor.epoch(),
            seq: if kind == Kind::Frames {
                self.first
            } else {
                self.seq
            },
            frames,
        };
        let bytes: Bytes = packet.encode().into();
        self.shared.broadcast(&bytes);
    }
}
