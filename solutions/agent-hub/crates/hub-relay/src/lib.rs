pub mod admission;
pub mod app;
pub mod clients;
pub mod config;
pub mod gate;
pub mod health;
pub mod hello;
pub mod key;
pub mod metrics;
pub mod nodes;
pub mod relay;
pub mod router;
pub mod signals;
mod splice;
pub mod store;

use std::sync::{Mutex, MutexGuard, PoisonError};

pub use signals::forward_signal;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
