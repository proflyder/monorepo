#![cfg(windows)]

use std::cell::Cell;
use std::fs::File;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agent_hub_e2e::relay::{RelayProcess, relay_key};
use data_encoding::BASE64URL_NOPAD;
use node_release::bundle::archive::Hashing;
use node_release::bundle::components::{self, Platform};
use node_release::bundle::pack::{Inputs, pack};
use node_testing::workshop::{FakeProvenance, signed};
use owner_node::layout::{BACKUPS, LOGS, PRODUCT, T3_DATA};
use owner_node::system::setup::{Dialogue, Downloads, Setup};
use owner_node_e2e::{Lab, contained, processes, program};
use tokio::runtime::Runtime;

const PINNED: &[u8] = include_bytes!("../../../node/components.json");
const POLITE: Duration = Duration::from_secs(9);
const DATABASE: &str = "statev2.sqlite";
const DATABASE_HEADER: &[u8] = b"SQLite format 3";

struct Release {
    folder: tempfile::TempDir,
    bundle: PathBuf,
    sha256: String,
}

impl Release {
    fn new(version: &str) -> Self {
        let folder = tempfile::tempdir().expect("folder");
        let programs = folder.path().join("programs");
        std::fs::create_dir(&programs).expect("create");
        let sources = ["OWNER_NODE_BIN", "HUB_GUARD_BIN", "T3_ADAPTER_BIN"];
        for (name, variable) in PRODUCT.programs.iter().zip(sources) {
            std::fs::copy(program(variable), programs.join(name)).expect("copy");
        }
        let components = components::parse(PINNED, Platform::Win32X64).expect("components");
        let inputs = Inputs {
            product: &PRODUCT,
            version: version.parse().expect("version"),
            components: &components,
            programs: &programs,
        };
        let bundle = pack(&inputs, folder.path()).expect("pack");
        let digest = Hashing::new(File::open(&bundle).expect("open")).finish();
        Self {
            folder,
            bundle,
            sha256: digest.expect("digest"),
        }
    }
}

impl Downloads for Release {
    fn bundle(&self, sha256: &str, to: &Path) -> anyhow::Result<()> {
        assert_eq!(sha256, self.sha256);
        std::fs::copy(&self.bundle, to)?;
        Ok(())
    }

    fn attestation(&self, _: &str, to: &Path) -> anyhow::Result<()> {
        std::fs::copy(signed(&self.bundle), to)?;
        Ok(())
    }

    fn component(&self, _: &str, to: &Path) -> anyhow::Result<()> {
        std::fs::copy(program("T3_ARCHIVE"), to)?;
        Ok(())
    }
}

struct Owner<'a> {
    relay: &'a RelayProcess,
    runtime: &'a Runtime,
    agrees: bool,
    invited: Cell<u32>,
}

impl Dialogue for Owner<'_> {
    fn agrees(&self, _: &str) -> anyhow::Result<bool> {
        Ok(self.agrees)
    }

    fn invitation(&self) -> anyhow::Result<String> {
        self.invited.set(self.invited.get() + 1);
        let SocketAddr::V4(address) = self.relay.ports.nodes else {
            anyhow::bail!("no IPv4 address");
        };
        let token = self.runtime.block_on(self.relay.token());
        let text = format!(
            r#"{{"relay":{{"relay_address":"{address}","relay_key":"{}","client_relay_address":"relay.example.com:7444"}},"token":"{}"}}"#,
            hex::encode(relay_key().as_bytes()),
            token.to_text().as_str(),
        );
        Ok(format!(
            "hub-invitation-1.{}",
            BASE64URL_NOPAD.encode(text.as_bytes())
        ))
    }
}

fn set_up(lab: &Lab, version: &str, release: &Release, owner: &Owner<'_>) -> anyhow::Result<()> {
    Setup {
        root: &lab.root,
        version: version.parse().expect("version"),
        sha256: &release.sha256,
        node: "node-a",
        home: lab.folder.join("home"),
        caller_path: Some(lab.folder.join("agents").display().to_string()),
        work: release.folder.path(),
        downloads: release,
        dialogue: owner,
        provenance: &FakeProvenance { accepts: true },
    }
    .run()
}

fn assert_whole(folder: &Path) {
    let content = std::fs::read(folder.join(DATABASE)).expect("database");
    assert!(content.starts_with(DATABASE_HEADER));
    let journal = folder.join(format!("{DATABASE}-wal"));
    assert!(
        journal.metadata().map_or(0, |journal| journal.len()) == 0,
        "T3 did not close its database"
    );
}

fn log(lab: &Lab, name: &str) -> String {
    let path = lab.root.path(LOGS).join(format!("{name}.log"));
    std::fs::read_to_string(path).unwrap_or_default()
}

#[test]
fn a_node_with_the_real_t3_lives_its_whole_life() {
    contained("a_node_with_the_real_t3_lives_its_whole_life", |lab| {
        let runtime = Runtime::new().expect("runtime");
        let relay = runtime.block_on(RelayProcess::start());
        let mut owner = Owner {
            relay: &relay,
            runtime: &runtime,
            agrees: false,
            invited: Cell::new(0),
        };
        let first = Release::new("0.1.0");
        let refused = set_up(lab, "0.1.0", &first, &owner).expect_err("a no");
        assert!(refused.to_string().contains("nothing was changed"));
        assert!(!lab.root.base().exists());

        owner.agrees = true;
        if let Err(error) = set_up(lab, "0.1.0", &first, &owner) {
            panic!("{error:#}\n{}\n{}", log(lab, "supervisor"), log(lab, "t3"));
        }
        assert_eq!(owner.invited.get(), 2);
        assert!(lab.hub(&["joined"]).succeeded);
        lab.hub(&["pair"]).expect("");
        let status = lab.hub(&["status"]).expect("running   true");
        assert!(status.contains("version   0.1.0"), "{status}");

        let asked = Instant::now();
        lab.hub(&["stop"]).expect("stopped");
        assert!(asked.elapsed() < POLITE, "T3 had to be forced");
        assert!(processes(&lab.folder).is_empty());
        assert_whole(&lab.root.path(T3_DATA));

        set_up(lab, "0.1.0", &first, &owner).expect("start again");
        let second = Release::new("0.2.0");
        set_up(lab, "0.2.0", &second, &owner).expect("update");
        assert_eq!(owner.invited.get(), 2, "a joined node needs no invitation");
        assert_eq!(lab.version(), "0.2.0");
        assert_whole(&lab.root.path(BACKUPS).join("0.1.0"));
        let older = set_up(lab, "0.1.0", &first, &owner).expect_err("older");
        assert!(older.to_string().contains("use rollback"), "{older:#}");

        lab.hub(&["rollback", "--discard-newer-history"])
            .expect("0.1.0");
        assert!(lab.hub(&["self-check"]).succeeded);
        lab.hub(&["remove"]).expect("removed");
        assert!(!lab.root.base().exists());
    });
}
