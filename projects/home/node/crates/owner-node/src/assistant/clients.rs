use anyhow::{Context, bail, ensure};
use node_release::root::Root;
use node_release::system::System as _;

use crate::launch::text;
use crate::layout::{ASSISTANT_APP, CONTROL_SOCKET, GUARD_PROGRAM, installed};
use crate::process::Local;
use crate::record::supervisor;

const COLUMNS: usize = 4;
const ROLE: &str = "Assistant";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Client {
    pub id: String,
    pub name: String,
}

pub fn ask_guard(root: &Root, action: &str, arguments: &[&str]) -> anyhow::Result<String> {
    ensure!(
        supervisor(root)?.is_some(),
        "the node is stopped: use start"
    );
    let socket = text(root, CONTROL_SOCKET);
    let arguments = [&[action, "--control-socket", &socket], arguments].concat();
    let guard = installed(root, GUARD_PROGRAM)?.display().to_string();
    let answer = Local.run(&guard, &arguments).context("the guard refused")?;
    Ok(answer.trim().to_owned())
}

pub fn enrolled(root: &Root) -> anyhow::Result<Vec<Client>> {
    Ok(ask_guard(root, "clients", &[])?
        .lines()
        .filter_map(client)
        .collect())
}

pub fn open_grants(root: &Root) -> anyhow::Result<usize> {
    let grants = ask_guard(root, "grants", &[])?;
    let of_the_assistant = |line: &&str| line.split_whitespace().nth(1) == Some(ASSISTANT_APP);
    Ok(grants.lines().filter(of_the_assistant).count())
}

pub fn named(clients: Vec<Client>, wanted: &str) -> anyhow::Result<Client> {
    let known: Vec<_> = clients.iter().map(|client| client.name.clone()).collect();
    let mut found = clients
        .into_iter()
        .filter(|client| client.id == wanted || client.name == wanted);
    match (found.next(), found.next()) {
        (Some(client), None) => Ok(client),
        (Some(_), Some(_)) => bail!("several clients are called {wanted}: use the id"),
        (None, _) => bail!(
            "no assistant is called {wanted}; enrolled: {}",
            if known.is_empty() {
                "none".to_owned()
            } else {
                known.join(", ")
            }
        ),
    }
}

fn client(line: &str) -> Option<Client> {
    let columns: Vec<_> = line.splitn(COLUMNS, "  ").collect();
    let [id, ROLE, _, name] = columns[..] else {
        return None;
    };
    Some(Client {
        id: id.to_owned(),
        name: name.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "aa  Owner  t3-owner  phone
bb  Assistant  t3-assistant  work
cc  Assistant  t3-assistant  home  lab
dd  Assistant  t3-assistant  home  lab";

    #[test]
    fn a_client_is_found_by_its_name_or_id() {
        let clients: Vec<_> = LIST.lines().filter_map(client).collect();
        let id = |wanted: &str| named(clients.clone(), wanted).map(|client| client.id);
        assert_eq!(clients.len(), 3);
        assert_eq!(id("work").expect("name"), "bb");
        assert_eq!(id("cc").expect("id"), "cc");
        assert!(id("home  lab").is_err());
        assert!(id("phone").is_err() && id("aa").is_err());
    }
}
