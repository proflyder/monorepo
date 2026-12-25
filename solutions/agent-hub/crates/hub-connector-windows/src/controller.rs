use std::sync::Arc;
use std::time::Duration;

use hub_connector::agent::Agent;
use hub_connector::approval::{Ask, Consent};
use hub_connector::channels::RelayDialers;
use hub_connector::keys::ClientKeys;
use hub_connector::registry::Alias;
use hub_connector::report::Report;
use hub_connector::toolkit::{ActionError, Toolkit};
use tokio::sync::{Notify, Semaphore, mpsc};
use tokio::time::MissedTickBehavior;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::menu::{TrayCommand, menu, tooltip};
use crate::notice::{ExpiryNotices, Ui};

const REFRESH_INTERVAL: Duration = Duration::from_secs(30);
const REDRAW_INTERVAL: Duration = Duration::from_secs(2);

pub struct Controller<K, C, D, U> {
    toolkit: Arc<Toolkit<K, C, D>>,
    agent: Arc<Agent<D>>,
    ui: Arc<U>,
    asking: Arc<Semaphore>,
    changed: Arc<Notify>,
}

impl<K, C, D, U> Controller<K, C, D, U>
where
    K: ClientKeys,
    C: Consent,
    D: RelayDialers,
    U: Ui,
{
    #[must_use]
    pub fn new(toolkit: Arc<Toolkit<K, C, D>>, agent: Arc<Agent<D>>, ui: Arc<U>) -> Self {
        Self {
            toolkit,
            agent,
            ui,
            asking: Arc::new(Semaphore::new(1)),
            changed: Arc::new(Notify::new()),
        }
    }

    pub async fn run(self, mut commands: mpsc::Receiver<TrayCommand>, stop: CancellationToken) {
        let controller = Arc::new(self);
        let tasks = TaskTracker::new();
        tasks.spawn(controller.clone().watch(stop.clone()));
        while let Some(Some(command)) = stop.run_until_cancelled(commands.recv()).await {
            if command == TrayCommand::Quit {
                break;
            }
            let (controller, stop) = (controller.clone(), stop.clone());
            tasks.spawn(async move { stop.run_until_cancelled(controller.act(command)).await });
        }
        stop.cancel();
        tasks.close();
        tasks.wait().await;
        controller.ui.quit();
    }

    async fn watch(self: Arc<Self>, stop: CancellationToken) {
        let mut notices = ExpiryNotices::default();
        let mut refresh = tokio::time::interval(REFRESH_INTERVAL);
        let mut redraw = tokio::time::interval(REDRAW_INTERVAL);
        refresh.set_missed_tick_behavior(MissedTickBehavior::Delay);
        redraw.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut report: Option<Report> = None;
        loop {
            let renew = tokio::select! {
                () = stop.cancelled() => return,
                () = self.changed.notified() => true,
                _ = refresh.tick() => true,
                _ = redraw.tick() => false,
            };
            if renew {
                let Some(fresh) = stop.run_until_cancelled(self.toolkit.report()).await else {
                    return;
                };
                match fresh {
                    Ok(fresh) => {
                        for text in notices.due(&fresh) {
                            self.ui.notify(text);
                        }
                        report = Some(fresh);
                    }
                    Err(error) => {
                        tracing::warn!(%error, "no status");
                        report = None;
                    }
                }
            }
            let entries = menu(report.as_ref(), &self.agent.states());
            self.ui.show(tooltip(report.as_ref()), entries);
        }
    }

    async fn act(&self, command: TrayCommand) {
        if let Err(error) = self.perform(command).await {
            tracing::warn!(%error, "an action failed");
            self.ui.notify(error.to_string());
        }
        self.changed.notify_one();
    }

    async fn perform(&self, command: TrayCommand) -> Result<(), ActionError> {
        match command {
            TrayCommand::Open { node, app, seconds } => {
                let duration_s = seconds;
                self.ask(&node, &Ask::Open { app, duration_s }).await
            }
            TrayCommand::Renew { node, app, seconds } => {
                let duration_s = seconds;
                self.ask(&node, &Ask::Renew { app, duration_s }).await
            }
            TrayCommand::Close { node, app } => self.toolkit.close(&node, &app).await.map(drop),
            TrayCommand::Lock { node } => self.toolkit.lock(&node).await.map(drop),
            TrayCommand::Refresh | TrayCommand::Quit => Ok(()),
        }
    }

    async fn ask(&self, node: &Alias, ask: &Ask) -> Result<(), ActionError> {
        let Ok(_turn) = self.asking.try_acquire() else {
            self.ui
                .notify("Another confirmation is still open".to_owned());
            return Ok(());
        };
        self.toolkit.ask(node, ask).await.map(drop)
    }
}

#[cfg(test)]
mod tests;
