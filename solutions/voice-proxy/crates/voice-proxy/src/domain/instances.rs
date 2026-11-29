use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Deserialize;

use super::profile::{PROFILES, Profile};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GatewayDown {
    Forward,
    Refuse,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileRoute {
    pub instance: String,
    pub on_gateway_down: GatewayDown,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstanceRoute {
    pub upstream: String,
    #[serde(default)]
    pub key_file: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteTable {
    pub profiles: BTreeMap<String, ProfileRoute>,
    pub instances: BTreeMap<String, InstanceRoute>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RouteTableError {
    #[error("assistant routes: {0}")]
    Parse(String),
    #[error("assistant routes: profile {0} has no route")]
    MissingProfile(&'static str),
    #[error("assistant routes: profile {profile} points to unknown instance {instance}")]
    UnknownInstance { profile: String, instance: String },
}

impl RouteTable {
    pub fn parse(text: &str) -> Result<Self, RouteTableError> {
        let table: Self = serde_saphyr::from_str(text)
            .map_err(|error| RouteTableError::Parse(error.to_string()))?;
        table.validate()?;
        Ok(table)
    }

    #[must_use]
    pub fn single(upstream: &str) -> Self {
        let instance = "default".to_owned();
        let route = |on_gateway_down| ProfileRoute {
            instance: instance.clone(),
            on_gateway_down,
        };
        Self {
            profiles: BTreeMap::from([
                (
                    Profile::Work.as_str().to_owned(),
                    route(GatewayDown::Refuse),
                ),
                (
                    Profile::Personal.as_str().to_owned(),
                    route(GatewayDown::Forward),
                ),
            ]),
            instances: BTreeMap::from([(
                instance.clone(),
                InstanceRoute {
                    upstream: upstream.to_owned(),
                    key_file: None,
                },
            )]),
        }
    }

    fn validate(&self) -> Result<(), RouteTableError> {
        for profile in PROFILES {
            let route = self
                .profiles
                .get(profile.as_str())
                .ok_or(RouteTableError::MissingProfile(profile.as_str()))?;
            if !self.instances.contains_key(&route.instance) {
                return Err(RouteTableError::UnknownInstance {
                    profile: profile.as_str().to_owned(),
                    instance: route.instance.clone(),
                });
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn route(&self, profile: Profile) -> Option<&ProfileRoute> {
        self.profiles.get(profile.as_str())
    }

    #[must_use]
    pub fn upstream_of(&self, profile: Profile) -> Option<&str> {
        let route = self.route(profile)?;
        self.instances
            .get(&route.instance)
            .map(|instance| instance.upstream.as_str())
    }

    #[must_use]
    pub fn on_gateway_down(&self, profile: Profile) -> GatewayDown {
        self.route(profile)
            .map_or(GatewayDown::Refuse, |route| route.on_gateway_down)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "
profiles:
  personal: {instance: personal, on_gateway_down: forward}
  work: {instance: work, on_gateway_down: refuse}
instances:
  personal: {upstream: \"http://127.0.0.1:8642\"}
  work: {upstream: \"http://work.invalid:8642\", key_file: /run/keys/work}
";

    #[test]
    fn profiles_point_to_instances() {
        let table = RouteTable::parse(TABLE).expect("table");
        assert_eq!(table.route(Profile::Work).expect("work").instance, "work");
        assert_eq!(
            table.on_gateway_down(Profile::Personal),
            GatewayDown::Forward
        );
        assert_eq!(table.on_gateway_down(Profile::Work), GatewayDown::Refuse);
        assert_eq!(
            table.instances["work"].key_file.as_deref(),
            Some(std::path::Path::new("/run/keys/work"))
        );
    }

    #[test]
    fn every_profile_needs_a_known_instance() {
        let missing = TABLE.replace("  work: {instance: work, on_gateway_down: refuse}\n", "");
        assert_eq!(
            RouteTable::parse(&missing),
            Err(RouteTableError::MissingProfile("work"))
        );
        let unknown = TABLE.replace("instance: work,", "instance: nowhere,");
        assert!(matches!(
            RouteTable::parse(&unknown),
            Err(RouteTableError::UnknownInstance { .. })
        ));
    }

    #[test]
    fn a_single_upstream_keeps_the_previous_behaviour() {
        let table = RouteTable::single("http://127.0.0.1:8642");
        assert_eq!(
            table.on_gateway_down(Profile::Personal),
            GatewayDown::Forward
        );
        assert_eq!(table.on_gateway_down(Profile::Work), GatewayDown::Refuse);
        assert_eq!(
            table.route(Profile::Work).expect("work").instance,
            "default"
        );
    }
}
