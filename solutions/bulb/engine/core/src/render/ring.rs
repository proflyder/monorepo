use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use wgpu as w;

pub const SLOTS: usize = 3;
const MAPPED: u8 = 0;
const WRITTEN: u8 = 1;
const MAPPING: u8 = 2;

pub struct Uniform {
    device: w::Device,
    buffers: Vec<w::Buffer>,
    states: Vec<Arc<AtomicU8>>,
    current: usize,
}

#[must_use]
pub fn mappable(device: &w::Device) -> bool {
    device
        .features()
        .contains(w::Features::MAPPABLE_PRIMARY_BUFFERS)
}

impl Uniform {
    #[must_use]
    pub fn new(device: &w::Device, size: u64, label: &str) -> Self {
        let mapped = mappable(device);
        let count = if mapped { SLOTS } else { 1 };
        let usage = if mapped {
            w::BufferUsages::UNIFORM | w::BufferUsages::MAP_WRITE | w::BufferUsages::COPY_DST
        } else {
            w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST
        };
        let buffers = (0..count)
            .map(|_| {
                device.create_buffer(&w::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage,
                    mapped_at_creation: mapped,
                })
            })
            .collect();
        let initial = if mapped { MAPPED } else { WRITTEN };
        Self {
            device: device.clone(),
            buffers,
            states: (0..count)
                .map(|_| Arc::new(AtomicU8::new(initial)))
                .collect(),
            current: 0,
        }
    }

    #[must_use]
    pub fn buffers(&self) -> &[w::Buffer] {
        &self.buffers
    }

    pub fn bind<T>(&self, make: impl Fn(&w::Buffer) -> T) -> Vec<T> {
        self.buffers.iter().map(make).collect()
    }

    #[must_use]
    pub const fn current(&self) -> usize {
        self.current
    }

    fn free(&self) -> Option<usize> {
        self.states
            .iter()
            .position(|s| s.load(Ordering::Acquire) == MAPPED)
    }

    fn find(&self) -> Option<usize> {
        self.free().or_else(|| {
            self.device.poll(w::PollType::Poll).ok();
            self.free()
        })
    }

    fn wait(&self) -> Option<usize> {
        if !self
            .states
            .iter()
            .any(|s| s.load(Ordering::Acquire) == MAPPING)
        {
            return None;
        }
        self.device.poll(w::PollType::wait_indefinitely()).ok();
        self.free()
    }

    pub fn write(&mut self, queue: &w::Queue, data: &[u8]) -> usize {
        if self.buffers.len() == 1 {
            queue.write_buffer(&self.buffers[0], 0, data);
            return 0;
        }
        let Some(i) = self.find().or_else(|| self.wait()) else {
            queue.write_buffer(&self.buffers[self.current], 0, data);
            return self.current;
        };
        let buffer = &self.buffers[i];
        let slice = buffer.slice(..data.len() as u64);
        if let Ok(mut range) = slice.get_mapped_range_mut() {
            range.copy_from_slice(data);
            drop(range);
            buffer.unmap();
        } else {
            queue.write_buffer(buffer, 0, data);
        }
        self.states[i].store(WRITTEN, Ordering::Release);
        self.current = i;
        i
    }

    pub fn submitted(&self) {
        if self.buffers.len() == 1 {
            return;
        }
        for (buffer, state) in self.buffers.iter().zip(&self.states) {
            if state
                .compare_exchange(WRITTEN, MAPPING, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                continue;
            }
            let done = state.clone();
            buffer.slice(..).map_async(w::MapMode::Write, move |r| {
                done.store(if r.is_ok() { MAPPED } else { WRITTEN }, Ordering::Release);
            });
        }
    }
}
