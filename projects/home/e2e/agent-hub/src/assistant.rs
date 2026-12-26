use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use home_runtime::Supervisor;
use serde_json::{Map, Value, json};
use t3_adapter::app;
use t3_adapter::auth::PairingSocket;
use t3_adapter::config::Common;
use t3_adapter::private_file::{private_folder, replace_private};
use t3_adapter::tasks::RulesFile;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, UnixListener};

use crate::client::Device;
use crate::{PATIENCE, eventually};

const TIME: &str = "2026-01-01T00:00:00.000Z";
const MODE: &str = "auto-accept-edits";

fn targets(clients: &[(&Device, &[&str])]) -> Vec<u8> {
    let target = |alias: &&str| {
        let target = json!({
            "project": "p-1", "mode": MODE,
            "agents": [{ "provider": "claudeAgent", "model": "m" }],
        });
        ((*alias).to_owned(), target)
    };
    let clients = clients.iter().map(|(device, aliases)| {
        let targets: Map<_, _> = aliases.iter().map(target).collect();
        (device.id().to_string(), json!({ "targets": targets }))
    });
    let clients: Map<_, _> = clients.collect();
    json!({ "clients": clients }).to_string().into_bytes()
}

#[derive(Default)]
struct World {
    calls: Vec<(String, Value)>,
    threads: Vec<Thread>,
    signed_in: bool,
}

struct Thread {
    id: String,
    title: String,
    waits: bool,
}

type SharedWorld = Arc<Mutex<World>>;

pub struct TestAdapter {
    world: SharedWorld,
    folder: TempDir,
    supervisor: Supervisor,
}

fn locked(world: &SharedWorld) -> MutexGuard<'_, World> {
    world.lock().expect("world")
}

impl TestAdapter {
    pub async fn start(
        guard_folder: &Path,
        guard_user: u32,
        clients: &[(&Device, &[&str])],
    ) -> Self {
        let world = SharedWorld::default();
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("port");
        let origin = format!("http://{}", listener.local_addr().expect("address"));
        let router = Router::new()
            .route("/oauth/mcp/register", post(register))
            .route("/oauth/mcp/decision", post(decide))
            .route("/oauth/mcp/token", post(token))
            .route("/mcp", post(call))
            .with_state(world.clone());
        let supervisor = Supervisor::new();
        let stopping = supervisor.token();
        supervisor.spawn("stand-in", async move {
            stopping
                .run_until_cancelled(async { axum::serve(listener, router).await })
                .await;
        });
        let folder = tempfile::Builder::new()
            .prefix("hub")
            .tempdir_in("/tmp")
            .expect("folder");
        let common = Common {
            t3_origin: origin.parse().expect("origin"),
            pairing_socket: folder.path().join("pairing.sock"),
            guard_socket: guard_folder.join("tasks.tasks.sock"),
            guard_uid: guard_user,
            state_dir: folder.path().join("state"),
            metrics_addr: None,
        };
        let pairing = pairing(common.pairing_socket.clone());
        let rules = folder.path().join("rules");
        private_folder(&rules).expect("rules");
        let list = rules.join("targets.json");
        replace_private(&list, &targets(clients)).expect("targets");
        let rules = RulesFile::new(list, rustix::process::geteuid().as_raw());
        app::tasks(&supervisor, &common, pairing, rules)
            .await
            .expect("adapter");
        let adapter = Self {
            world,
            folder,
            supervisor,
        };
        eventually("the adapter signs in", PATIENCE, async || {
            locked(&adapter.world).signed_in
        })
        .await;
        adapter
    }

    pub fn let_all_wait_for_the_owner(&self) {
        let mut world = locked(&self.world);
        world
            .threads
            .iter_mut()
            .for_each(|thread| thread.waits = true);
    }

    #[must_use]
    pub fn tools(&self) -> Vec<String> {
        let world = locked(&self.world);
        world.calls.iter().map(|(tool, _)| tool.clone()).collect()
    }

    #[must_use]
    pub fn stops(&self) -> usize {
        let tools = self.tools();
        let stops = tools.iter().filter(|tool| *tool == "t3_thread_interrupt");
        stops.count()
    }

    #[must_use]
    pub fn calls_with(&self, text: &str) -> usize {
        let world = locked(&self.world);
        let holds = |(_, arguments): &&(String, Value)| arguments.to_string().contains(text);
        let count = world.calls.iter().filter(holds).count();
        drop(world);
        count
    }

    #[must_use]
    pub fn state(&self) -> Vec<u8> {
        let files = std::fs::read_dir(self.folder.path().join("state")).expect("state");
        files
            .flat_map(|file| std::fs::read(file.expect("file").path()).expect("content"))
            .collect()
    }

    pub async fn stop(&self) {
        let unfinished = self.supervisor.shutdown(PATIENCE).await;
        assert!(unfinished.is_empty());
    }
}

fn pairing(path: PathBuf) -> PairingSocket {
    let listener = UnixListener::bind(&path).expect("pairing socket");
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let written = stream.write_all(b"{\"credential\":\"PAIRING\"}\n").await;
            written.expect("answer");
            stream.shutdown().await.expect("end");
            let _closed = stream.read(&mut [0; 1]).await;
        }
    });
    PairingSocket::new(path, rustix::process::geteuid().as_raw())
}

async fn register() -> Json<Value> {
    Json(json!({ "client_id": "client-1" }))
}

async fn decide(body: String) -> Json<Value> {
    let request: Value = serde_json::from_str(&body).expect("decision");
    let asked = &request["authorization"];
    let text = |name: &str| asked[name].as_str().expect("text").to_owned();
    let resource = text("resource");
    let issuer = resource.trim_end_matches("/mcp");
    let redirect = format!(
        "{}?code=code-1&state={}&iss={}",
        text("redirect_uri"),
        text("state"),
        issuer.replace(':', "%3A").replace('/', "%2F"),
    );
    Json(json!({ "redirectTo": redirect }))
}

async fn token(State(world): State<SharedWorld>) -> Json<Value> {
    locked(&world).signed_in = true;
    Json(json!({
        "access_token": "secret-token", "token_type": "Bearer", "expires_in": 2_592_000,
        "scope": "orchestration:read orchestration:operate",
    }))
}

async fn call(State(world): State<SharedWorld>, Json(request): Json<Value>) -> Json<Value> {
    let tool = request["params"]["name"].as_str().expect("tool");
    let arguments = &request["params"]["arguments"];
    let content = locked(&world).answer(tool, arguments);
    Json(json!({
        "jsonrpc": "2.0", "id": request["id"],
        "result": { "content": [], "structuredContent": content },
    }))
}

impl World {
    fn answer(&mut self, tool: &str, arguments: &Value) -> Value {
        self.calls.push((tool.to_owned(), arguments.clone()));
        if tool == "t3_thread_launch" {
            let id = format!("thread-{}", self.threads.len());
            self.threads.push(Thread {
                id: id.clone(),
                title: arguments["title"].as_str().expect("title").to_owned(),
                waits: false,
            });
            return json!({ "threadId": id, "runId": "run-1", "status": "running" });
        }
        if tool == "t3_thread_list" {
            let threads: Vec<_> = self.threads.iter().map(Thread::entry).collect();
            return json!({ "projectId": null, "threads": threads, "nextCursor": null });
        }
        let wanted = arguments["threadId"].as_str().expect("thread");
        let thread = self.threads.iter().find(|thread| thread.id == wanted);
        thread.expect("a known thread").page()
    }
}

impl Thread {
    fn entry(&self) -> Value {
        json!({
            "threadId": self.id, "title": self.title, "status": "running",
            "waitingForInput": self.waits, "updatedAt": TIME,
        })
    }

    fn page(&self) -> Value {
        json!({
            "thread": {
                "threadId": self.id, "title": self.title, "status": "running", "runCount": 1,
                "projectId": "p-1", "runtimeMode": MODE,
                "pendingRequestCount": u8::from(self.waits), "updatedAt": TIME,
            },
            "items": [],
        })
    }
}
