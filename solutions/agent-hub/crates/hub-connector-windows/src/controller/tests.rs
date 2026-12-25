use std::sync::Mutex;

use hub_connector::Owner;
use hub_connector::approval::Prompt;
use hub_connector::channels::{Channels, Endpoint, TcpDialers};
use hub_connector::forward::{Forwarder, Silent, StdBinder};
use hub_connector::registry::RegistryStore;
use hub_identity::signer::{KeyStore, Signer as _, SignerError};
use hub_testing::{FixedOwner, TestApproval, TestSigner, signer};
use tokio::time::timeout;

use super::*;
use crate::menu::Entry;

const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Screen {
    menus: Mutex<Vec<String>>,
    texts: Mutex<Vec<String>>,
    changed: Notify,
}

impl Screen {
    async fn wait(&self, seen: impl Fn(&Self) -> bool) {
        timeout(PATIENCE, async {
            while !seen(self) {
                self.changed.notified().await;
            }
        })
        .await
        .expect("in time");
    }
}

impl Ui for Screen {
    fn show(&self, tooltip: String, menu: Vec<Entry>) {
        let shown = format!("{tooltip} {menu:?}");
        self.menus.lock().expect("menus").push(shown);
        self.changed.notify_one();
    }

    fn notify(&self, text: String) {
        self.texts.lock().expect("texts").push(text);
        self.changed.notify_one();
    }

    fn quit(&self) {
        self.notify("quit".to_owned());
    }
}

struct Keys;

impl KeyStore for Keys {
    type Channel = TestSigner;
    type Approval = TestApproval;

    fn channel(&self) -> Result<TestSigner, SignerError> {
        Ok(signer(1))
    }

    fn approval(&self) -> Result<TestApproval, SignerError> {
        Ok(TestApproval::webauthn(2))
    }
}

impl ClientKeys for Keys {
    async fn create_approval(&self) -> Result<TestApproval, SignerError> {
        self.approval()
    }
}

struct Never;

impl Consent for Never {
    async fn confirm(&self, _: Prompt<'_>) -> bool {
        false
    }
}

#[tokio::test]
async fn an_offline_node_is_shown_and_a_failed_action_is_explained() {
    let directory = tempfile::tempdir().expect("directory");
    let registry = RegistryStore::open(directory.path()).expect("store");
    let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let endpoint = Endpoint {
        node_key: signer(9).public_key().digest(),
        relay_address: closed.local_addr().expect("address").to_string(),
    };
    drop(closed);
    registry
        .update(|nodes| nodes.add(endpoint, None, "shop", vec![]))
        .expect("node");
    let hold = Duration::from_millis(300);
    let channels = Arc::new(Channels::new(TcpDialers, signer(1), hold).expect("channels"));
    let forwarder = Forwarder::new(
        channels.clone(),
        Arc::new(FixedOwner(Owner::Unknown)),
        Arc::new(StdBinder),
        Arc::new(Silent),
    );
    let toolkit = Toolkit {
        keys: Keys,
        consent: Never,
        channels,
        registry,
    };
    let screen = Arc::new(Screen::default());
    let agent = Arc::new(Agent::new(forwarder));
    let controller = Controller::new(Arc::new(toolkit), agent, screen.clone());
    let (sender, receiver) = mpsc::channel(4);
    let running = tokio::spawn(controller.run(receiver, CancellationToken::new()));
    screen
        .wait(|screen| {
            let menus = screen.menus.lock().expect("menus");
            menus.iter().any(|menu| menu.contains("shop (offline)"))
        })
        .await;
    let node = Alias::parse("shop").expect("alias");
    sender
        .send(TrayCommand::Lock { node })
        .await
        .expect("command");
    screen
        .wait(|screen| !screen.texts.lock().expect("texts").is_empty())
        .await;
    sender.send(TrayCommand::Quit).await.expect("command");
    timeout(PATIENCE, running)
        .await
        .expect("in time")
        .expect("controller");
    let texts = screen.texts.lock().expect("texts").clone();
    assert_eq!(texts, ["the relay cannot be reached", "quit"]);
}
