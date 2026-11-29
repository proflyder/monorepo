use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Extension, Request, State};
use axum::http::{Response, StatusCode, header};
use axum::routing::{any, get};
use home_app_auth::Principal;
use serde::{Deserialize, Serialize};
use tower::ServiceExt as _;

pub const INSTANCE_HEADER: &str = "x-assistant-instance";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryFile {
    pub title: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub token_file: Option<String>,
    #[serde(default)]
    pub agents: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectoryFile {
    pub default: String,
    pub instances: BTreeMap<String, EntryFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    pub url: String,
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub upstream: Option<Upstream>,
    pub agents: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directory {
    pub default: String,
    pub entries: Vec<Entry>,
    pub skipped: Vec<String>,
}

impl Directory {
    pub fn parse(
        text: &str,
        read_token: impl Fn(&str) -> Result<String, String>,
    ) -> Result<Self, String> {
        let file: DirectoryFile = serde_saphyr::from_str(text)
            .map_err(|error| format!("MCP_ASSISTANTS_FILE: {error}"))?;
        if !file.instances.contains_key(&file.default) {
            return Err(format!(
                "MCP_ASSISTANTS_FILE: default instance {} is not listed",
                file.default
            ));
        }
        let mut entries = Vec::new();
        let mut skipped = Vec::new();
        for (id, entry) in file.instances {
            match entry_of(id.clone(), entry, &read_token)? {
                Some(entry) => entries.push(entry),
                None if id == file.default => {
                    return Err(format!(
                        "MCP_ASSISTANTS_FILE: default instance {id} has no readable token"
                    ));
                }
                None => skipped.push(id),
            }
        }
        Ok(Self {
            default: file.default,
            entries,
            skipped,
        })
    }
}

fn entry_of(
    id: String,
    entry: EntryFile,
    read_token: &impl Fn(&str) -> Result<String, String>,
) -> Result<Option<Entry>, String> {
    let valid = !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid || entry.title.trim().is_empty() {
        return Err(format!(
            "MCP_ASSISTANTS_FILE: instance {id:?} needs a [a-z0-9-] id and a title"
        ));
    }
    let upstream = match (entry.url, entry.token_file) {
        (None, None) => None,
        (Some(url), Some(file)) => match read_token(&file) {
            Ok(token) => Some(Upstream { url, token }),
            Err(_) => return Ok(None),
        },
        _ => {
            return Err(format!(
                "MCP_ASSISTANTS_FILE: instance {id} needs both url and token_file"
            ));
        }
    };
    Ok(Some(Entry {
        id,
        title: entry.title,
        upstream,
        agents: entry.agents,
    }))
}

pub struct Assistant {
    pub id: String,
    pub title: String,
    pub chat: Option<Router>,
    pub panel: Option<Router>,
}

pub struct Assistants {
    default: String,
    list: Vec<Assistant>,
}

#[derive(Debug, Serialize)]
struct Listed<'a> {
    id: &'a str,
    title: &'a str,
}

#[derive(Debug, Serialize)]
struct Listing<'a> {
    default: &'a str,
    instances: Vec<Listed<'a>>,
}

#[derive(Clone, Copy)]
enum Surface {
    Chat,
    Panel,
}

impl Assistants {
    #[must_use]
    pub fn new(default: String, list: Vec<Assistant>) -> Self {
        Self { default, list }
    }

    fn allowed(&self, principal: Option<&Principal>, id: &str) -> bool {
        id == self.default || principal.is_some_and(|principal| principal.allows_assistant(id))
    }

    fn surface(&self, id: &str, surface: Surface) -> Option<Router> {
        let assistant = self.list.iter().find(|assistant| assistant.id == id)?;
        match surface {
            Surface::Chat => assistant.chat.clone(),
            Surface::Panel => assistant.panel.clone(),
        }
    }
}

pub fn router<S: Clone + Send + Sync + 'static>(assistants: Arc<Assistants>) -> Router<S> {
    Router::new()
        .route("/v1/instances", get(list))
        .route("/v1/chat/{*rest}", any(chat))
        .route("/v1/hermes/{*rest}", any(panel))
        .with_state(assistants)
}

async fn list(
    State(assistants): State<Arc<Assistants>>,
    principal: Option<Extension<Principal>>,
) -> Response<Body> {
    let principal = principal.as_ref().map(|Extension(principal)| principal);
    let instances = assistants
        .list
        .iter()
        .filter(|assistant| assistants.allowed(principal, &assistant.id))
        .map(|assistant| Listed {
            id: &assistant.id,
            title: &assistant.title,
        })
        .collect::<Vec<_>>();
    tracing::info!(
        event = "assistant_instances",
        http_status = StatusCode::OK.as_u16(),
        instances = instances.len(),
        "assistant instances listed"
    );
    json(
        StatusCode::OK,
        &Listing {
            default: &assistants.default,
            instances,
        },
    )
}

async fn chat(
    State(assistants): State<Arc<Assistants>>,
    principal: Option<Extension<Principal>>,
    request: Request,
) -> Response<Body> {
    dispatch(&assistants, principal, request, Surface::Chat).await
}

async fn panel(
    State(assistants): State<Arc<Assistants>>,
    principal: Option<Extension<Principal>>,
    request: Request,
) -> Response<Body> {
    dispatch(&assistants, principal, request, Surface::Panel).await
}

async fn dispatch(
    assistants: &Assistants,
    principal: Option<Extension<Principal>>,
    request: Request,
    surface: Surface,
) -> Response<Body> {
    let id = request
        .headers()
        .get(INSTANCE_HEADER)
        .and_then(|value| value.to_str().ok())
        .map_or_else(
            || assistants.default.clone(),
            |value| value.trim().to_owned(),
        );
    let principal = principal.as_ref().map(|Extension(principal)| principal);
    if !assistants.allowed(principal, &id) {
        return json(
            StatusCode::FORBIDDEN,
            &serde_json::json!({"code": "assistant_forbidden"}),
        );
    }
    let Some(routes) = assistants.surface(&id, surface) else {
        return json(
            StatusCode::NOT_FOUND,
            &serde_json::json!({"code": "assistant_unknown"}),
        );
    };
    routes
        .oneshot(without_outer_route(request, principal.cloned()))
        .await
        .unwrap_or_else(|never| match never {})
}

fn without_outer_route(request: Request, principal: Option<Principal>) -> Request {
    let (parts, body) = request.into_parts();
    let mut fresh = Request::new(body);
    *fresh.method_mut() = parts.method;
    *fresh.uri_mut() = parts.uri;
    *fresh.version_mut() = parts.version;
    *fresh.headers_mut() = parts.headers;
    if let Some(principal) = principal {
        fresh.extensions_mut().insert(principal);
    }
    fresh
}

fn json<T: Serialize>(status: StatusCode, value: &T) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(serde_json::to_vec(value).unwrap_or_default()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Method;

    const FILE: &str = "
default: personal
instances:
  personal:
    title: Личный
    agents: true
  work:
    title: Рабочий
    url: http://work.invalid:8642
    token_file: /run/keys/work
";

    #[test]
    fn the_directory_reads_titles_and_upstream_tokens() {
        let directory = Directory::parse(FILE, |path| {
            assert_eq!(path, "/run/keys/work");
            Ok("work-key".to_owned())
        })
        .expect("directory");
        assert_eq!(directory.default, "personal");
        let work = directory
            .entries
            .iter()
            .find(|entry| entry.id == "work")
            .expect("work");
        assert_eq!(work.title, "Рабочий");
        assert_eq!(
            work.upstream,
            Some(Upstream {
                url: "http://work.invalid:8642".to_owned(),
                token: "work-key".to_owned(),
            })
        );
        assert!(!work.agents);
    }

    #[test]
    fn the_directory_rejects_broken_entries() {
        let token = |_: &str| Ok("key".to_owned());
        assert!(
            Directory::parse(&FILE.replace("default: personal", "default: home"), token).is_err()
        );
        assert!(
            Directory::parse(&FILE.replace("    token_file: /run/keys/work\n", ""), token).is_err()
        );
        assert!(Directory::parse(&FILE.replace("  work:", "  Work_1:"), token).is_err());
    }

    #[test]
    fn an_instance_without_a_readable_key_is_skipped() {
        let directory = Directory::parse(FILE, |_| Err("missing".to_owned())).expect("directory");
        assert_eq!(directory.skipped, vec!["work".to_owned()]);
        assert_eq!(directory.entries.len(), 1);
    }

    fn principal(modules: &[&str]) -> Principal {
        let snapshot = home_app_auth::AccessSnapshot {
            revision: 1,
            tokens: vec![home_app_auth::TokenRecord {
                id: "phone".to_owned(),
                name: "phone".to_owned(),
                sha256: home_app_auth::sha256_hex("phone-token"),
                owner: false,
                modules: modules.iter().map(|module| (*module).to_owned()).collect(),
            }],
        };
        snapshot
            .authenticate_token("phone-token")
            .expect("principal")
    }

    fn named(id: &'static str) -> Assistant {
        let answer = move || async move { id };
        Assistant {
            id: id.to_owned(),
            title: id.to_uppercase(),
            chat: Some(Router::new().route("/v1/chat/sessions", get(answer)).route(
                "/v1/chat/sessions/{id}",
                axum::routing::delete(
                    move |axum::extract::Path(session): axum::extract::Path<String>| async move {
                        format!("{id}:{session}")
                    },
                ),
            )),
            panel: Some(Router::new().route("/v1/hermes/voice", get(answer))),
        }
    }

    async fn call(
        principal: Principal,
        path: &str,
        instance: Option<&str>,
    ) -> (StatusCode, String) {
        send(principal, Method::GET, path, instance).await
    }

    async fn send(
        principal: Principal,
        method: Method,
        path: &str,
        instance: Option<&str>,
    ) -> (StatusCode, String) {
        let assistants = Arc::new(Assistants::new(
            "personal".to_owned(),
            vec![named("personal"), named("work")],
        ));
        let app: Router = router(assistants).layer(Extension(principal));
        let mut request = Request::builder().method(method).uri(path);
        if let Some(instance) = instance {
            request = request.header(INSTANCE_HEADER, instance);
        }
        let response = app
            .oneshot(request.body(Body::empty()).expect("request"))
            .await
            .expect("response");
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 1 << 16)
            .await
            .expect("body");
        (status, String::from_utf8_lossy(&body).into_owned())
    }

    #[tokio::test]
    async fn requests_reach_the_instance_from_the_header() {
        let granted = principal(&["chat", "assistant:work"]);
        assert_eq!(
            call(granted.clone(), "/v1/chat/sessions", None).await,
            (StatusCode::OK, "personal".to_owned())
        );
        assert_eq!(
            call(granted.clone(), "/v1/chat/sessions", Some("work")).await,
            (StatusCode::OK, "work".to_owned())
        );
        assert_eq!(
            call(granted, "/v1/hermes/voice", Some("work")).await,
            (StatusCode::OK, "work".to_owned())
        );
    }

    #[tokio::test]
    async fn a_token_without_the_grant_sees_only_the_default_instance() {
        let plain = principal(&["chat"]);
        let (status, _) = call(plain.clone(), "/v1/chat/sessions", Some("work")).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, body) = call(plain, "/v1/instances", None).await;
        assert_eq!(status, StatusCode::OK);
        let listing: serde_json::Value = serde_json::from_str(&body).expect("json");
        assert_eq!(listing["default"], "personal");
        assert_eq!(
            listing["instances"],
            serde_json::json!([{"id": "personal", "title": "PERSONAL"}])
        );
        let granted = principal(&["chat", "assistant:work"]);
        let (_, body) = call(granted.clone(), "/v1/instances", None).await;
        assert!(body.contains("\"work\""), "{body}");
        let (status, _) = call(granted, "/v1/chat/sessions", Some("missing")).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn deleting_a_session_reaches_each_instance_with_its_path_id() {
        let granted = principal(&["chat", "assistant:work"]);
        for (instance, expected) in [(None, "personal:s1"), (Some("work"), "work:s1")] {
            assert_eq!(
                send(
                    granted.clone(),
                    Method::DELETE,
                    "/v1/chat/sessions/s1",
                    instance
                )
                .await,
                (StatusCode::OK, expected.to_owned())
            );
        }
    }
}
