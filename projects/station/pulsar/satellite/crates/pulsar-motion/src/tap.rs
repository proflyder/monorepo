use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::pcm::SampleFormat;
use crate::wire::Datagram;

pub const QUEUE: usize = 16;
pub const CHUNK_BYTES: usize = 12_288;
pub const MAX_LISTENERS: usize = 4;
const LISTENER_QUEUE: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u8,
    pub bits: u8,
}

impl Format {
    fn bytes_per_second(self) -> u64 {
        SampleFormat::from_bits(self.bits).map_or(0, |sample| {
            u64::from(self.rate) * u64::from(self.channels) * sample.bytes() as u64
        })
    }
}

pub struct Chunk {
    pub generation: u32,
    pub pcm: Vec<u8>,
    pub due: Instant,
}

pub struct Shared {
    format: Mutex<Option<Format>>,
    generation: AtomicU32,
    listening: AtomicBool,
    listeners: Mutex<Vec<SyncSender<Datagram>>>,
    pool: Mutex<Vec<Vec<u8>>>,
    pooled: AtomicBool,
    dropped: AtomicU32,
    tx: SyncSender<Chunk>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub fn new() -> (Arc<Self>, Receiver<Chunk>) {
        let (tx, rx) = sync_channel(QUEUE);
        let shared = Arc::new(Self {
            format: Mutex::new(None),
            generation: AtomicU32::new(0),
            listening: AtomicBool::new(false),
            listeners: Mutex::new(Vec::with_capacity(MAX_LISTENERS)),
            pool: Mutex::new(Vec::with_capacity(QUEUE)),
            pooled: AtomicBool::new(false),
            dropped: AtomicU32::new(0),
            tx,
        });
        (shared, rx)
    }

    pub fn format(&self) -> Option<Format> {
        *lock(&self.format)
    }

    pub fn generation(&self) -> u32 {
        self.generation.load(Relaxed)
    }

    pub fn take_dropped(&self) -> u32 {
        self.dropped.swap(0, Relaxed)
    }

    pub fn recycle(&self, mut pcm: Vec<u8>) {
        if pcm.capacity() < CHUNK_BYTES {
            return;
        }
        pcm.clear();
        let mut pool = lock(&self.pool);
        if pool.len() < pool.capacity() {
            pool.push(pcm);
        }
    }

    fn fill_pool(&self) {
        if self.pooled.swap(true, Relaxed) {
            return;
        }
        lock(&self.pool).resize_with(QUEUE, || Vec::with_capacity(CHUNK_BYTES));
    }

    fn change(&self, format: Option<Format>) {
        *lock(&self.format) = format;
        let generation = self.generation.fetch_add(1, Relaxed).wrapping_add(1);
        self.send(Chunk {
            generation,
            pcm: Vec::new(),
            due: Instant::now(),
        });
    }

    fn send(&self, chunk: Chunk) {
        if let Err(TrySendError::Full(chunk)) = self.tx.try_send(chunk) {
            self.dropped.fetch_add(1, Relaxed);
            self.recycle(chunk.pcm);
        }
    }

    fn copy(&self, pcm: &[u8], due: Instant) {
        let Some(mut buf) = lock(&self.pool).pop() else {
            self.dropped.fetch_add(1, Relaxed);
            return;
        };
        buf.extend_from_slice(pcm);
        self.send(Chunk {
            generation: self.generation(),
            pcm: buf,
            due,
        });
    }

    pub fn subscribe(&self) -> Option<Receiver<Datagram>> {
        let (tx, rx) = sync_channel(LISTENER_QUEUE);
        {
            let mut listeners = lock(&self.listeners);
            if listeners.len() >= MAX_LISTENERS {
                return None;
            }
            listeners.push(tx);
        }
        self.fill_pool();
        if !self.listening.load(Relaxed) {
            self.generation.fetch_add(1, Relaxed);
            self.listening.store(true, Relaxed);
        }
        Some(rx)
    }

    pub fn broadcast(&self, datagram: &Datagram) {
        let mut listeners = lock(&self.listeners);
        listeners
            .retain(|tx| !matches!(tx.try_send(*datagram), Err(TrySendError::Disconnected(_))));
        self.listening.store(!listeners.is_empty(), Relaxed);
    }

    pub fn listener_count(&self) -> usize {
        lock(&self.listeners).len()
    }
}

#[derive(Clone)]
pub struct MotionTap {
    shared: Arc<Shared>,
}

impl MotionTap {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }

    pub fn configure(&self, rate: u32, channels: u8, bits: u8) {
        self.shared.change(Some(Format {
            rate,
            channels,
            bits,
        }));
    }

    pub fn stop(&self) {
        self.shared.change(None);
    }

    #[must_use]
    pub fn listening(&self) -> bool {
        self.shared.listening.load(Relaxed)
    }

    pub fn feed(&self, pcm: &[u8], plays_in: Duration) {
        if pcm.is_empty() || !self.listening() {
            return;
        }
        let rate = self.shared.format().map_or(0, Format::bytes_per_second);
        let mut due = Instant::now() + plays_in;
        for piece in pcm.chunks(CHUNK_BYTES) {
            self.shared.copy(piece, due);
            let nanos = (piece.len() as u64 * 1_000_000_000).checked_div(rate);
            due += Duration::from_nanos(nanos.unwrap_or(0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feeding_reuses_pooled_buffers() {
        let (shared, rx) = Shared::new();
        let tap = MotionTap::new(Arc::clone(&shared));
        let _listener = shared.subscribe().unwrap();
        tap.feed(&[1u8; CHUNK_BYTES + 4], Duration::ZERO);
        let first = rx.recv().unwrap();
        let second = rx.recv().unwrap();
        assert_eq!(first.pcm.len(), CHUNK_BYTES);
        assert_eq!(second.pcm.len(), 4);
        let pointer = first.pcm.as_ptr();
        shared.recycle(second.pcm);
        shared.recycle(first.pcm);
        tap.feed(&[2u8; 8], Duration::ZERO);
        assert_eq!(rx.recv().unwrap().pcm.as_ptr(), pointer);
    }

    #[test]
    fn each_piece_of_a_long_write_is_due_when_it_plays() {
        let (shared, rx) = Shared::new();
        let tap = MotionTap::new(Arc::clone(&shared));
        let _listener = shared.subscribe().unwrap();
        tap.configure(48_000, 2, 16);
        assert!(rx.recv().unwrap().pcm.is_empty());
        tap.feed(&[0u8; 2 * CHUNK_BYTES], Duration::from_millis(100));
        let first = rx.recv().unwrap();
        let second = rx.recv().unwrap();
        assert_eq!(second.due - first.due, Duration::from_millis(64));
    }

    #[test]
    fn an_empty_pool_drops_instead_of_allocating() {
        let (shared, rx) = Shared::new();
        let tap = MotionTap::new(Arc::clone(&shared));
        let _listener = shared.subscribe().unwrap();
        for _ in 0..QUEUE + 3 {
            tap.feed(&[0u8; 4], Duration::ZERO);
        }
        assert_eq!(shared.take_dropped(), 3);
        assert_eq!(rx.try_iter().count(), QUEUE);
    }
}
