mod app;
mod clock;
mod directory;
pub mod fixtures;
mod key;
mod node;
mod owner;
mod signal;
mod tunnel;

pub use app::MemoryApps;
pub use clock::ManualClock;
pub use directory::PrivateDirectory;
pub use hub_guard::platform::{LocalListener, LocalStream};
pub use key::{TestApproval, TestKeyStore, TestSigner, signer};
pub use node::{MemoryAudit, MemoryGrants, StaticPolicy};
pub use owner::FixedOwner;
pub use signal::{MemorySignals, signal};
pub use tunnel::{MemoryRelay, MemoryTunnel, memory_tunnel};

use std::sync::{Mutex, MutexGuard, PoisonError};

const DUPLEX_BYTES: usize = 64 * 1024;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
