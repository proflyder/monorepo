use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pulsar_alsa::Format;
use pulsar_model::Playback;
use tracing::{debug, error, info, warn};

use crate::device::{AlsaDevice, PcmDevice, PcmInfo, PcmRequest, Recovery, recover};

const CHANNELS: u32 = 2;
const FRAME_BYTES: usize = 4;

#[derive(Clone, Copy, Debug)]
pub struct CallTuning {
    pub period_ms: u32,
    pub buffer_ms: u32,
    pub wait_ms: u32,
    pub queue_ms: u32,
    pub prime_ms: u32,
}

impl CallTuning {
    pub const CALL: Self = Self {
        period_ms: 5,
        buffer_ms: 50,
        wait_ms: 5,
        queue_ms: 120,
        prime_ms: 20,
    };
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CallStats {
    pub queued_ms: u32,
    pub written_ms: u64,
    pub partial: u64,
    pub overflow: u64,
    pub xrun: u64,
}

impl Default for CallTuning {
    fn default() -> Self {
        Self::CALL
    }
}

fn frames(rate: u32, ms: u32) -> usize {
    (rate as usize * ms as usize) / 1000
}

struct Shared {
    queue: Mutex<VecDeque<i16>>,
    doorbell: Condvar,
    flush_epoch: AtomicU32,
    stop: AtomicBool,
    rate: u32,
    capacity: usize,
    written_frames: AtomicU64,
    partial: AtomicU64,
    overflow: AtomicU64,
    xrun: AtomicU64,
}

impl Shared {
    fn new(rate: u32, capacity: usize) -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::new(VecDeque::new()),
            doorbell: Condvar::new(),
            flush_epoch: AtomicU32::new(0),
            stop: AtomicBool::new(false),
            rate,
            capacity,
            written_frames: AtomicU64::new(0),
            partial: AtomicU64::new(0),
            overflow: AtomicU64::new(0),
            xrun: AtomicU64::new(0),
        })
    }

    fn played_ms(&self) -> u64 {
        self.written_frames.load(Ordering::Relaxed) * 1000 / u64::from(self.rate)
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<i16>> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct CallOut {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl CallOut {
    pub fn spawn(playback: &'static Playback, tuning: CallTuning) -> Option<Self> {
        let rate = 48_000;
        let shared = Shared::new(rate, frames(rate, tuning.queue_ms));
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("call-out".into())
            .spawn(move || writer(worker, AlsaDevice::from_playback(playback), tuning))
            .inspect_err(|e| error!("call: output thread: {e}"))
            .ok()?;
        Some(Self {
            shared,
            thread: Some(thread),
        })
    }

    pub fn write(&self, pcm: &[i16]) {
        let mut queue = self.shared.lock();
        if queue.len() + pcm.len() > self.shared.capacity {
            let drop = pcm.len().min(queue.len());
            if drop > 0 {
                queue.drain(..drop);
                self.shared.overflow.fetch_add(1, Ordering::Relaxed);
                pulsar_metrics::call_overflow();
            }
        }
        queue.extend(pcm.iter().copied());
        if queue.len() > self.shared.capacity {
            let excess = queue.len() - self.shared.capacity;
            queue.drain(..excess);
            self.shared.overflow.fetch_add(1, Ordering::Relaxed);
            pulsar_metrics::call_overflow();
        }
        drop(queue);
        self.shared.doorbell.notify_one();
    }

    #[must_use]
    pub fn queued_ms(&self) -> u32 {
        u32::try_from(self.shared.lock().len() * 1000 / self.shared.rate as usize)
            .unwrap_or(u32::MAX)
    }

    #[must_use]
    pub fn stats(&self) -> CallStats {
        CallStats {
            queued_ms: self.queued_ms(),
            written_ms: self.played_ms(),
            partial: self.shared.partial.load(Ordering::Relaxed),
            overflow: self.shared.overflow.load(Ordering::Relaxed),
            xrun: self.shared.xrun.load(Ordering::Relaxed),
        }
    }

    pub fn flush(&self) {
        self.shared.flush_epoch.fetch_add(1, Ordering::Relaxed);
        self.shared.lock().clear();
        self.shared.doorbell.notify_all();
    }

    #[must_use]
    pub fn played_ms(&self) -> u64 {
        self.shared.played_ms()
    }
}

impl Drop for CallOut {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "the thread owns the Arc; a reference cannot move into a 'static thread"
)]
fn writer<D: PcmDevice>(shared: Arc<Shared>, mut device: D, tuning: CallTuning) {
    let req = PcmRequest {
        format: Format::S16Le,
        channels: CHANNELS,
        rate: shared.rate,
        rate_exact: true,
        period_frames: Some(frames(shared.rate, tuning.period_ms) as u64),
        buffer_frames: Some(frames(shared.rate, tuning.buffer_ms) as u64),
    };
    let mut info: Option<PcmInfo> = None;
    let mut silence = Vec::new();
    let mut primed = false;
    let mut epoch = shared.flush_epoch.load(Ordering::Relaxed);
    let prime_frames = frames(shared.rate, tuning.prime_ms);
    let mut last_report = Instant::now();

    while !shared.stop.load(Ordering::Relaxed) {
        let current = shared.flush_epoch.load(Ordering::Relaxed);
        if current != epoch {
            epoch = current;
            primed = false;
            if info.is_some() {
                let _ = device.drop_frames();
            }
        }
        if !primed {
            let queue = shared.lock();
            if queue.len() < prime_frames {
                let (queue, _) = shared
                    .doorbell
                    .wait_timeout(queue, Duration::from_millis(250))
                    .unwrap_or_else(PoisonError::into_inner);
                drop(queue);
                if info.is_some() {
                    device.close();
                    info = None;
                    debug!("call: output closed (idle)");
                }
                continue;
            }
            drop(queue);
            primed = true;
        }
        if info.is_none() {
            match device.open(&req) {
                Ok(open) => {
                    info!(
                        "call: output open (period {} buffer {} frames)",
                        open.period_frames, open.buffer_frames
                    );
                    silence.resize(open.period_frames * FRAME_BYTES, 0);
                    info = Some(open);
                }
                Err(e) => {
                    warn!("call: output open failed: {e}");
                    std::thread::sleep(Duration::from_millis(500));
                    primed = false;
                    continue;
                }
            }
        }
        let Some(open) = info else { continue };

        let avail = match device.avail() {
            Ok(a) => a.min(open.period_frames),
            Err(error) => {
                if !handle(&shared, &mut device, error) {
                    info = None;
                }
                continue;
            }
        };
        if avail == 0 {
            let _ = device.wait(i32::try_from(tuning.wait_ms).unwrap_or(5));
            continue;
        }

        let mut buffer = vec![0u8; avail * FRAME_BYTES];
        let taken = {
            let mut queue = shared.lock();
            let n = avail.min(queue.len());
            for i in 0..n {
                if let Some(sample) = queue.pop_front() {
                    let bytes = sample.to_le_bytes();
                    buffer[i * FRAME_BYTES] = bytes[0];
                    buffer[i * FRAME_BYTES + 1] = bytes[1];
                    buffer[i * FRAME_BYTES + 2] = bytes[0];
                    buffer[i * FRAME_BYTES + 3] = bytes[1];
                }
            }
            n
        };
        let to_write = if taken == 0 {
            buffer.copy_from_slice(&silence[..avail * FRAME_BYTES]);
            avail
        } else {
            if taken < avail {
                shared.partial.fetch_add(1, Ordering::Relaxed);
            }
            taken
        };
        match device.write(&buffer, to_write) {
            Ok(written) => {
                if taken > 0 {
                    shared
                        .written_frames
                        .fetch_add(written as u64, Ordering::Relaxed);
                }
            }
            Err(error) => {
                if !handle(&shared, &mut device, error) {
                    info = None;
                }
            }
        }
        if last_report.elapsed() >= Duration::from_secs(10) {
            last_report = Instant::now();
            debug!(
                "call: output {} ms played, queue {} samples",
                shared.played_ms(),
                shared.lock().len()
            );
        }
    }
    device.close();
}

fn handle(shared: &Shared, device: &mut impl PcmDevice, error: crate::PcmError) -> bool {
    let mut xruns = 0;
    match recover(device, error, &mut xruns) {
        Recovery::Retry => true,
        Recovery::Underrun | Recovery::Suspend => {
            let total = shared.xrun.fetch_add(1, Ordering::Relaxed) + 1;
            pulsar_metrics::call_underrun();
            warn!("call: output recovered ({total} xrun)");
            true
        }
        Recovery::Fatal(e) => {
            warn!("call: output failed: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FakeDevice, PcmError, Step};

    const RATE: u32 = 48_000;

    fn play(device: FakeDevice, pcm: &[i16], done: impl Fn(&CallOut) -> bool) -> CallStats {
        let shared = Shared::new(RATE, frames(RATE, CallTuning::CALL.queue_ms));
        let worker = Arc::clone(&shared);
        let out = CallOut {
            shared,
            thread: Some(std::thread::spawn(move || {
                writer(worker, device, CallTuning::CALL);
            })),
        };
        out.write(pcm);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(&out) {
            assert!(Instant::now() < deadline, "the writer did not finish");
            std::thread::sleep(Duration::from_millis(1));
        }
        out.stats()
    }

    #[test]
    fn a_mono_sample_is_written_to_both_channels() {
        let device = FakeDevice::new(4800, 240);
        let received = Arc::clone(&device.received);
        let pcm: Vec<i16> = (0..1200).map(|i| i * 7 - 4000).collect();
        let stats = play(device, &pcm, |out| out.played_ms() == 25);
        let received = received.lock().unwrap().clone();
        let stereo: Vec<i16> = received
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        let expected: Vec<i16> = pcm.iter().flat_map(|&s| [s, s]).collect();
        assert_eq!(&stereo[..expected.len()], expected);
        assert_eq!((stats.written_ms, stats.xrun), (25, 0));
    }

    #[test]
    fn an_underrun_is_counted_wherever_the_writer_meets_it() {
        for step in [Step::Avail, Step::Write] {
            let mut device = FakeDevice::new(4800, 240);
            let code = -libc::EPIPE;
            match step {
                Step::Avail => device.fail_avail = Some(code),
                _ => device.fail_write = Some(code),
            }
            let stats = play(device, &[1; 2400], |out| out.queued_ms() == 0);
            assert_eq!(stats.xrun, 1, "{step:?}");
        }
    }

    #[test]
    fn a_fatal_error_is_not_an_underrun() {
        let shared = Shared::new(RATE, 0);
        let mut device = FakeDevice::new(4800, 240);
        let error = PcmError::new(Step::Avail, -libc::ENODEV);
        assert!(!handle(&shared, &mut device, error));
        assert_eq!(shared.xrun.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn played_time_does_not_wrap_in_a_long_call() {
        let shared = Shared::new(RATE, 0);
        shared
            .written_frames
            .store(u64::from(u32::MAX) + 48_000, Ordering::Relaxed);
        assert_eq!(shared.played_ms(), 89_479_485);
    }

    #[test]
    fn the_queue_is_bounded_and_drops_the_oldest() {
        let shared = Shared::new(48_000, frames(48_000, CallTuning::CALL.queue_ms));
        let out = CallOut {
            shared: Arc::clone(&shared),
            thread: None,
        };
        let capacity = frames(48_000, CallTuning::CALL.queue_ms);
        out.write(&vec![7i16; capacity + 100]);
        assert_eq!(out.shared.lock().len(), capacity);
        assert_eq!(out.shared.lock().front().copied(), Some(7));
    }

    #[test]
    fn drift_drops_one_frame_instead_of_the_whole_queue() {
        let shared = Shared::new(48_000, 3 * 960);
        let out = CallOut {
            shared: Arc::clone(&shared),
            thread: None,
        };
        for value in [1i16, 2, 3] {
            out.write(&vec![value; 960]);
        }
        out.write(&vec![4i16; 960]);
        let queue = out.shared.lock();
        assert_eq!(queue.len(), 3 * 960);
        assert_eq!(
            queue.iter().copied().take(960).collect::<Vec<_>>(),
            vec![2; 960]
        );
        assert_eq!(out.shared.overflow.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn flush_clears_the_queue_and_bumps_the_epoch() {
        let shared = Shared::new(48_000, frames(48_000, CallTuning::CALL.queue_ms));
        let out = CallOut {
            shared: Arc::clone(&shared),
            thread: None,
        };
        out.write(&[1, 2, 3]);
        out.flush();
        assert!(out.shared.lock().is_empty());
        assert_eq!(out.shared.flush_epoch.load(Ordering::Relaxed), 1);
    }
}
