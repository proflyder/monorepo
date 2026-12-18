use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub const QUEUE: usize = 64;
pub const MAX_LISTENERS: usize = 4;
const LISTENER_QUEUE: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u8,
    pub bits: u8,
}

pub struct Chunk {
    pub generation: u32,
    pub pcm: Vec<u8>,
}

pub type Bytes = Arc<[u8]>;

pub struct Shared {
    format: Mutex<Option<Format>>,
    generation: AtomicU32,
    listening: AtomicBool,
    listeners: Mutex<Vec<SyncSender<Bytes>>>,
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
            listeners: Mutex::new(Vec::new()),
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

    fn change(&self, format: Option<Format>) {
        *lock(&self.format) = format;
        let generation = self.generation.fetch_add(1, Relaxed).wrapping_add(1);
        self.send(Chunk {
            generation,
            pcm: Vec::new(),
        });
    }

    fn send(&self, chunk: Chunk) {
        if let Err(TrySendError::Full(_)) = self.tx.try_send(chunk) {
            self.dropped.fetch_add(1, Relaxed);
        }
    }

    pub fn subscribe(&self) -> Option<Receiver<Bytes>> {
        let (tx, rx) = sync_channel(LISTENER_QUEUE);
        {
            let mut listeners = lock(&self.listeners);
            if listeners.len() >= MAX_LISTENERS {
                return None;
            }
            listeners.push(tx);
        }
        if !self.listening.swap(true, Relaxed) {
            self.generation.fetch_add(1, Relaxed);
        }
        Some(rx)
    }

    pub fn broadcast(&self, bytes: &Bytes) {
        let mut listeners = lock(&self.listeners);
        listeners.retain(|tx| {
            !matches!(
                tx.try_send(Arc::clone(bytes)),
                Err(TrySendError::Disconnected(_))
            )
        });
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

    pub fn feed(&self, pcm: &[u8]) {
        if pcm.is_empty() || !self.listening() {
            return;
        }
        self.shared.send(Chunk {
            generation: self.shared.generation(),
            pcm: pcm.to_vec(),
        });
    }
}
