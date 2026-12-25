use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use hub_connector::forward::{Observer, Refusal, Route};
use hub_connector::registry::Alias;
use hub_connector::report::Report;
use hub_protocol::key::AppId;

use crate::menu::Entry;

const REPEAT_AFTER: Duration = Duration::from_secs(60);
const EXPIRES_SOON_S: u32 = 5 * 60;

pub trait Ui: Send + Sync + 'static {
    fn show(&self, tooltip: String, menu: Vec<Entry>);

    fn notify(&self, text: String);

    fn quit(&self);
}

pub struct RefusalNotices<U> {
    ui: Arc<U>,
    last: Mutex<HashMap<(Alias, AppId, String), Instant>>,
}

impl<U: Ui> RefusalNotices<U> {
    #[must_use]
    pub fn new(ui: Arc<U>) -> Self {
        Self {
            ui,
            last: Mutex::default(),
        }
    }

    fn is_due(&self, route: &Route, text: &str, now: Instant) -> bool {
        let key = (route.node.clone(), route.app.clone(), text.to_owned());
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        last.retain(|_, at| now.duration_since(*at) < REPEAT_AFTER);
        let due = !last.contains_key(&key);
        last.entry(key).or_insert(now);
        due
    }
}

impl<U: Ui> Observer for RefusalNotices<U> {
    fn refused(&self, route: &Route, refusal: Refusal) {
        let reason = refusal.to_string();
        if self.is_due(route, &reason, Instant::now()) {
            let (node, app) = (&route.node, &route.app);
            tracing::warn!(%node, %app, %reason, "connection refused");
            self.ui.notify(format!("{app} on {node}: {reason}"));
        }
    }
}

#[derive(Debug, Default)]
pub struct ExpiryNotices {
    warned: HashSet<(Alias, AppId)>,
}

impl ExpiryNotices {
    pub fn due(&mut self, report: &Report) -> Vec<String> {
        let ending: HashSet<(Alias, AppId)> = report
            .nodes
            .iter()
            .flat_map(|node| node.apps.iter().map(move |app| (node, app)))
            .filter(|(_, app)| app.remaining_s.is_some_and(|left| left <= EXPIRES_SOON_S))
            .map(|(node, app)| (node.alias.clone(), app.app.clone()))
            .collect();
        let texts = ending
            .difference(&self.warned)
            .map(|(node, app)| format!("Access to {app} on {node} ends soon"))
            .collect();
        self.warned = ending;
        texts
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddrV4;

    use hub_connector::channels::Endpoint;
    use hub_connector::report::{AppReport, NodeReport, NodeState};
    use hub_identity::signer::Signer as _;
    use hub_testing::signer;

    use super::*;

    #[derive(Default)]
    struct Texts(Mutex<Vec<String>>);

    impl Ui for Texts {
        fn show(&self, _: String, _: Vec<Entry>) {}

        fn notify(&self, text: String) {
            self.0.lock().expect("texts").push(text);
        }

        fn quit(&self) {}
    }

    fn app() -> AppId {
        AppId::parse("terminal").expect("application")
    }

    fn shop() -> Alias {
        Alias::parse("shop").expect("alias")
    }

    #[test]
    fn a_program_that_keeps_trying_gives_one_notice_a_minute() {
        let route = Route {
            node: shop(),
            endpoint: Endpoint {
                node_key: signer(1).public_key().digest(),
                relay_address: "192.0.2.10:7443".to_owned(),
            },
            app: app(),
            address: SocketAddrV4::new([127, 0, 0, 2].into(), 41_000),
        };
        let texts = Arc::new(Texts::default());
        let notices = RefusalNotices::new(texts.clone());
        for _ in 0..100 {
            notices.refused(&route, Refusal::ForeignProgram);
        }
        notices.refused(&route, Refusal::Busy);
        assert_eq!(texts.0.lock().expect("texts").len(), 2);
        let later = Instant::now() + REPEAT_AFTER;
        assert!(notices.is_due(&route, &Refusal::ForeignProgram.to_string(), later));
    }

    #[test]
    fn the_end_of_access_is_announced_once_per_grant() {
        let report = |remaining_s| Report {
            client_id: signer(1).public_key().digest().into(),
            nodes: vec![NodeReport {
                alias: shop(),
                node_id: signer(1).public_key().digest().into(),
                state: NodeState::Online,
                problem: None,
                clock_problem: None,
                assistant_apps: Vec::new(),
                role: None,
                apps: vec![AppReport {
                    app: app(),
                    address: String::new(),
                    running: None,
                    max_duration_s: None,
                    remaining_s,
                }],
            }],
        };
        let mut notices = ExpiryNotices::default();
        assert!(notices.due(&report(Some(301))).is_empty());
        assert_eq!(notices.due(&report(Some(300))).len(), 1);
        assert!(notices.due(&report(Some(200))).is_empty());
        assert!(notices.due(&report(Some(3600))).is_empty());
        assert_eq!(notices.due(&report(Some(100))).len(), 1);
        assert!(notices.due(&report(None)).is_empty());
    }
}
