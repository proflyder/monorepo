use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::channels::RelayDialers;
use crate::forward::{BindError, Forwarder, Route, routes};
use crate::registry::{Registry, RegistryStore, StoreError};

const RELOAD_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteState {
    pub route: Arc<Route>,
    pub problem: Option<BindError>,
}

struct Running {
    route: Arc<Route>,
    stop: CancellationToken,
    task: JoinHandle<()>,
}

pub struct Agent<D> {
    forwarder: Arc<Forwarder<D>>,
    running: tokio::sync::Mutex<HashMap<Route, Running>>,
    states: Mutex<Vec<RouteState>>,
}

impl<D: RelayDialers> Agent<D> {
    #[must_use]
    pub fn new(forwarder: Forwarder<D>) -> Self {
        Self {
            forwarder: Arc::new(forwarder),
            running: tokio::sync::Mutex::default(),
            states: Mutex::default(),
        }
    }

    #[must_use]
    pub fn states(&self) -> Vec<RouteState> {
        self.lock_states().clone()
    }

    fn lock_states(&self) -> MutexGuard<'_, Vec<RouteState>> {
        self.states.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub async fn apply(&self, registry: &Registry) {
        let wanted = routes(registry);
        let mut running = self.running.lock().await;
        let keep: HashSet<&Route> = wanted.iter().collect();
        let (kept, stopped): (HashMap<_, _>, HashMap<_, _>) = running
            .drain()
            .partition(|(route, active)| keep.contains(route) && !active.task.is_finished());
        *running = kept;
        for (_, active) in stopped {
            stop(active).await;
        }
        let mut states = Vec::with_capacity(wanted.len());
        for route in wanted {
            states.push(self.ensure(&mut running, route));
        }
        drop(running);
        self.note(states);
    }

    fn ensure(&self, running: &mut HashMap<Route, Running>, route: Route) -> RouteState {
        if let Some(active) = running.get(&route) {
            return RouteState {
                route: active.route.clone(),
                problem: None,
            };
        }
        let shared = Arc::new(route.clone());
        let listener = match self.forwarder.bind(&route) {
            Ok(listener) => listener,
            Err(problem) => {
                return RouteState {
                    route: shared,
                    problem: Some(problem),
                };
            }
        };
        let stop = CancellationToken::new();
        let run = self
            .forwarder
            .clone()
            .run(shared.clone(), listener, stop.clone());
        let active = Running {
            route: shared.clone(),
            stop,
            task: tokio::spawn(run),
        };
        running.insert(route, active);
        RouteState {
            route: shared,
            problem: None,
        }
    }

    fn note(&self, states: Vec<RouteState>) {
        let mut current = self.lock_states();
        for state in states.iter().filter(|state| !current.contains(state)) {
            let (node, app) = (&state.route.node, &state.route.app);
            let address = state.route.address;
            match state.problem {
                None => tracing::info!(%node, %app, %address, "listening"),
                Some(problem) => tracing::warn!(%node, %app, %address, %problem, "not listening"),
            }
        }
        *current = states;
    }

    pub async fn stop(&self) {
        let mut running = self.running.lock().await;
        for (_, active) in running.drain() {
            stop(active).await;
        }
        drop(running);
        self.lock_states().clear();
    }

    pub async fn follow(
        &self,
        store: &RegistryStore,
        stop: CancellationToken,
    ) -> Result<(), StoreError> {
        let _lock = store.lock_agent()?;
        let mut readable = true;
        loop {
            let registry = store.load();
            if let (Err(error), true) = (&registry, readable) {
                tracing::error!(%error, "all access is closed until the list can be read");
            }
            readable = registry.is_ok();
            match registry {
                Ok(registry) => {
                    self.forwarder.gate().open();
                    self.apply(&registry).await;
                }
                Err(_) => self.forwarder.gate().close(),
            }
            let pause = tokio::time::sleep(RELOAD_INTERVAL);
            if stop.run_until_cancelled(pause).await.is_none() {
                self.stop().await;
                return Ok(());
            }
        }
    }
}

async fn stop(active: Running) {
    active.stop.cancel();
    if let Err(error) = active.task.await {
        tracing::error!(%error, "a listener failed");
    }
}
