#[cfg(unix)]
mod system {
    use std::io;

    pub type Account = u32;

    pub const ADMINISTRATOR: Account = 0;

    pub fn own_account() -> io::Result<Account> {
        Ok(rustix::process::geteuid().as_raw())
    }
}

#[cfg(windows)]
mod system {
    use windows_owner::Sid;

    pub type Account = Sid;

    pub const ADMINISTRATOR: Account = Sid::LOCAL_SYSTEM;

    pub use windows_owner::process::own_sid as own_account;
}

pub use system::{ADMINISTRATOR, Account, own_account};
