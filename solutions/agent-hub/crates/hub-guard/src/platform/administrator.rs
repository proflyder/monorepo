use std::io;

use clap::Args;
#[cfg(any(target_os = "macos", windows))]
use hub_identity::account::own_account;
use hub_identity::account::{ADMINISTRATOR, Account};
use hub_identity::file::Trusted;

#[derive(Clone, Copy, Debug, Args)]
pub struct Administrator {
    #[cfg(any(target_os = "macos", windows))]
    #[arg(
        long,
        help = "The user of this process administers the guard, not root"
    )]
    as_owner: bool,
}

impl Administrator {
    pub fn user(self) -> io::Result<Account> {
        #[cfg(any(target_os = "macos", windows))]
        if self.as_owner {
            return own_account();
        }
        Ok(ADMINISTRATOR)
    }

    pub fn trusted(self) -> io::Result<Trusted> {
        Ok(match self.user()? {
            ADMINISTRATOR => Trusted::Administrator,
            user => Trusted::User(user),
        })
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct Line {
        #[command(flatten)]
        administrator: Administrator,
    }

    #[test]
    fn root_is_the_administrator_by_default() {
        let line = Line::try_parse_from(["guard"]).expect("arguments");
        assert_eq!(line.administrator.user().expect("user"), ADMINISTRATOR);
        let trusted = line.administrator.trusted().expect("trusted");
        assert_eq!(trusted, Trusted::Administrator);
    }

    #[test]
    fn only_a_personal_computer_knows_the_owner_as_administrator() {
        let line = Line::try_parse_from(["guard", "--as-owner"]);
        assert_eq!(line.is_ok(), cfg!(any(target_os = "macos", windows)));
        #[cfg(any(target_os = "macos", windows))]
        assert_eq!(
            line.map(|line| line.administrator.user().ok()).ok(),
            Some(own_account().ok())
        );
    }
}
