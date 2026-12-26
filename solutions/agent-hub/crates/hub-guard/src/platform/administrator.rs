use clap::Args;
use hub_identity::file::Trusted;

const ROOT: u32 = 0;

#[derive(Clone, Copy, Debug, Args)]
pub struct Administrator {
    #[cfg(target_os = "macos")]
    #[arg(
        long,
        help = "The user of this process administers the guard, not root"
    )]
    as_owner: bool,
}

impl Administrator {
    #[must_use]
    pub fn user(self) -> u32 {
        #[cfg(target_os = "macos")]
        if self.as_owner {
            return rustix::process::geteuid().as_raw();
        }
        ROOT
    }

    #[must_use]
    pub fn trusted(self) -> Trusted {
        match self.user() {
            ROOT => Trusted::Administrator,
            user => Trusted::User(user),
        }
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
        assert_eq!(line.administrator.user(), ROOT);
        assert_eq!(line.administrator.trusted(), Trusted::Administrator);
    }

    #[test]
    fn only_a_mac_knows_the_owner_as_administrator() {
        let line = Line::try_parse_from(["guard", "--as-owner"]);
        assert_eq!(line.is_ok(), cfg!(target_os = "macos"));
        #[cfg(target_os = "macos")]
        assert_eq!(
            line.map(|line| line.administrator.user()).ok(),
            Some(rustix::process::geteuid().as_raw())
        );
    }
}
