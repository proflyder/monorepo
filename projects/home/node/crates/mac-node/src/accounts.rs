use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, ensure};
use node_release::system::System;

use crate::config::Owner;
use crate::host::Person;

pub const NAME: &str = "_agentnode";
const REAL_NAME: &str = "Agent node guard";
const DSCL: &str = "/usr/bin/dscl";
const FREE: std::ops::Range<u32> = 400..500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guard {
    pub uid: u32,
    pub gid: u32,
}

impl Guard {
    #[must_use]
    pub fn person(self) -> Person<'static> {
        Person {
            uid: self.uid,
            gid: self.gid,
            home: Path::new("/var/empty"),
        }
    }
}

#[derive(Debug)]
struct Taken {
    users: BTreeMap<String, u32>,
    groups: BTreeMap<String, u32>,
}

impl Taken {
    fn read(system: &dyn System) -> anyhow::Result<Self> {
        Ok(Self {
            users: numbers(system, "/Users", "UniqueID")?,
            groups: numbers(system, "/Groups", "PrimaryGroupID")?,
        })
    }

    fn is_free(&self, id: u32) -> bool {
        !self
            .users
            .values()
            .chain(self.groups.values())
            .any(|&taken| taken == id)
    }

    fn guard(&self) -> Option<Guard> {
        Some(Guard {
            uid: *self.users.get(NAME)?,
            gid: *self.groups.get(NAME)?,
        })
    }

    fn choice(&self) -> anyhow::Result<Guard> {
        let mut free = FREE.filter(|&id| self.is_free(id));
        let mut next = || {
            free.next()
                .context("no free number for the account of the guard")
        };
        let gid = match self.groups.get(NAME) {
            Some(&gid) => gid,
            None => next()?,
        };
        let uid = match self.users.get(NAME) {
            Some(&uid) => uid,
            None if !self.users.values().any(|&taken| taken == gid) => gid,
            None => next()?,
        };
        Ok(Guard { uid, gid })
    }
}

fn numbers(
    system: &dyn System,
    kind: &str,
    attribute: &str,
) -> anyhow::Result<BTreeMap<String, u32>> {
    let list = system.run(DSCL, &[".", "-list", kind, attribute])?;
    Ok(list
        .lines()
        .filter_map(|line| line.rsplit_once(char::is_whitespace))
        .filter_map(|(name, id)| Some((name.trim().to_owned(), id.parse().ok()?)))
        .collect())
}

pub fn existing(system: &dyn System) -> anyhow::Result<Option<Guard>> {
    Ok(Taken::read(system)?.guard())
}

pub fn planned(system: &dyn System) -> anyhow::Result<Guard> {
    Taken::read(system)?.choice()
}

pub fn create(system: &dyn System) -> anyhow::Result<Guard> {
    let taken = Taken::read(system)?;
    if taken.users.contains_key(NAME) {
        let names = system.run(DSCL, &[".", "-read", &format!("/Users/{NAME}"), "RealName"])?;
        ensure!(
            names.contains(REAL_NAME),
            "the account {NAME} belongs to another program"
        );
    }
    let guard = taken.choice()?;
    let group = format!("/Groups/{NAME}");
    let user = format!("/Users/{NAME}");
    let (uid, gid) = (guard.uid.to_string(), guard.gid.to_string());
    for (record, attribute, value) in [
        (&group, "RealName", REAL_NAME),
        (&group, "Password", "*"),
        (&group, "PrimaryGroupID", &gid),
        (&user, "RealName", REAL_NAME),
        (&user, "Password", "*"),
        (&user, "IsHidden", "1"),
        (&user, "UserShell", "/usr/bin/false"),
        (&user, "NFSHomeDirectory", "/var/empty"),
        (&user, "PrimaryGroupID", &gid),
        (&user, "UniqueID", &uid),
    ] {
        system
            .run(DSCL, &[".", "-create", record, attribute, value])
            .with_context(|| format!("cannot create the account {NAME}"))?;
    }
    Ok(guard)
}

pub fn remove(system: &dyn System) -> anyhow::Result<()> {
    for record in present(system)? {
        system
            .run(DSCL, &[".", "-delete", &record])
            .with_context(|| format!("cannot remove {record}"))?;
    }
    Ok(())
}

pub fn present(system: &dyn System) -> anyhow::Result<Vec<String>> {
    let taken = Taken::read(system)?;
    Ok([("/Users", &taken.users), ("/Groups", &taken.groups)]
        .into_iter()
        .filter(|(_, names)| names.contains_key(NAME))
        .map(|(kind, _)| format!("{kind}/{NAME}"))
        .collect())
}

pub fn check_owner(system: &dyn System, owner: &Owner) -> anyhow::Result<()> {
    let record = system.run(
        DSCL,
        &[
            ".",
            "-read",
            &format!("/Users/{}", owner.name),
            "UniqueID",
            "PrimaryGroupID",
            "NFSHomeDirectory",
        ],
    )?;
    let home = owner.home.to_str().context("the home folder is not text")?;
    for (name, value) in [
        ("UniqueID", owner.uid.to_string().as_str()),
        ("PrimaryGroupID", owner.gid.to_string().as_str()),
        ("NFSHomeDirectory", home),
    ] {
        ensure!(
            record
                .lines()
                .any(|line| line.split_once(": ") == Some((name, value))),
            "owner in node.json differs from the account of this Mac in {name}"
        );
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::tests::example;
    use crate::host::tests::FakeHost;

    pub fn with_accounts(users: &str, groups: &str) -> FakeHost {
        let host = FakeHost::default();
        host.answer("-list /Users", users);
        host.answer("-list /Groups", groups);
        host
    }

    #[test]
    fn a_new_account_is_hidden_and_has_a_free_number_and_no_shell() {
        let host = with_accounts("_a   400\nowner  501\n", "_a  400\n_b   401\n");
        let guard = create(&host).expect("create");
        assert_eq!(guard, Guard { uid: 402, gid: 402 });
        let calls = host.calls().join("\n");
        for part in [
            "/Users/_agentnode UniqueID 402",
            "/Users/_agentnode UserShell /usr/bin/false",
            "/Users/_agentnode IsHidden 1",
            "/Users/_agentnode Password *",
            "/Groups/_agentnode PrimaryGroupID 402",
        ] {
            assert!(calls.contains(part), "{part}");
        }
    }

    #[test]
    fn a_second_run_keeps_the_numbers() {
        let host = with_accounts("_agentnode 450\n", "_agentnode 451\n");
        host.answer("RealName", "RealName:\n Agent node guard\n");
        assert_eq!(create(&host).expect("again"), Guard { uid: 450, gid: 451 });
        let half = with_accounts("", "_agentnode 451\n");
        assert_eq!(create(&half).expect("half"), Guard { uid: 451, gid: 451 });
    }

    #[test]
    fn a_foreign_account_of_that_name_is_not_touched() {
        let host = with_accounts("_agentnode 450\n", "");
        host.answer("-read", "RealName: Something else\n");
        assert!(create(&host).is_err());
        assert!(!host.system.called("-create"));
    }

    #[test]
    fn the_owner_must_be_the_account_of_this_mac() {
        let owner = example().owner;
        let host = FakeHost::default();
        host.answer(
            "-read",
            "NFSHomeDirectory: /Users/owner\nPrimaryGroupID: 20\nUniqueID: 501\n",
        );
        assert!(check_owner(&host, &owner).is_ok());
        let other = Owner { uid: 502, ..owner };
        assert!(check_owner(&host, &other).is_err());
    }
}
