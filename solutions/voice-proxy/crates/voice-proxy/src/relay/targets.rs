use std::collections::HashMap;
use std::sync::Arc;

use axum::http::HeaderValue;

use super::upstream::{DEFAULT_TIMEOUT, Upstream, UpstreamError};
use crate::config::SecretSource;
use crate::domain::instances::RouteTable;
use crate::domain::profile::{PROFILES, Profile};

#[derive(Clone, Debug)]
pub struct Target {
    pub upstream: Upstream,
    pub key: Option<Arc<SecretSource>>,
}

impl Target {
    #[must_use]
    pub fn authorization(&self, incoming: Option<HeaderValue>) -> Option<HeaderValue> {
        self.key
            .as_ref()
            .map(|key| key.value())
            .filter(|key| !key.is_empty())
            .and_then(|key| HeaderValue::from_str(&format!("Bearer {key}")).ok())
            .or(incoming)
    }
}

pub type Targets = HashMap<Profile, Target>;

pub fn targets(routes: &RouteTable) -> Result<Targets, UpstreamError> {
    let instances: HashMap<&str, Target> = routes
        .instances
        .iter()
        .map(|(name, route)| {
            let key = route
                .key_file
                .as_ref()
                .map(|file| Arc::new(SecretSource::new(&file.to_string_lossy(), "")));
            Upstream::new(&route.upstream, DEFAULT_TIMEOUT)
                .map(|upstream| (name.as_str(), Target { upstream, key }))
        })
        .collect::<Result<_, _>>()?;
    Ok(PROFILES
        .into_iter()
        .filter_map(|profile| {
            let route = routes.route(profile)?;
            instances
                .get(route.instance.as_str())
                .map(|target| (profile, target.clone()))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_resolve_to_their_instance_and_key() {
        let dir = std::env::temp_dir().join(format!("voice-proxy-targets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let key = dir.join("work");
        std::fs::write(&key, "work-key\n").expect("key");
        let table = RouteTable::parse(&format!(
            "
profiles:
  personal: {{instance: personal, on_gateway_down: forward}}
  work: {{instance: work, on_gateway_down: refuse}}
instances:
  personal: {{upstream: \"http://127.0.0.1:8642\"}}
  work: {{upstream: \"http://work.invalid:8642\", key_file: {}}}
",
            key.display()
        ))
        .expect("table");
        let targets = targets(&table).expect("targets");
        let incoming = HeaderValue::from_static("Bearer from-ha");
        let work = &targets[&Profile::Work];
        assert_eq!(work.upstream.base(), "http://work.invalid:8642");
        assert_eq!(
            work.authorization(Some(incoming.clone())),
            Some(HeaderValue::from_static("Bearer work-key"))
        );
        let personal = &targets[&Profile::Personal];
        assert_eq!(personal.upstream.base(), "http://127.0.0.1:8642");
        assert_eq!(
            personal.authorization(Some(incoming.clone())),
            Some(incoming)
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
