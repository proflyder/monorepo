use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use home_ha::{Entity, Error, RegistryEntity};

use crate::catalog::{self, Catalog, Light, LightInput, Raw, Rules, ToggleRule};

const DOMAINS: &str = "['script','scene','light','switch','button','binary_sensor','assist_satellite','media_player','number']";

pub trait HomeAssistant: Send + Sync {
    fn entities(&self) -> impl Future<Output = Result<Vec<Entity>, Error>> + Send;
    fn render_template(&self, template: &str)
    -> impl Future<Output = Result<String, Error>> + Send;

    fn entity_registry(&self) -> impl Future<Output = Result<Vec<RegistryEntity>, Error>> + Send {
        async { Ok(Vec::new()) }
    }
}

impl HomeAssistant for home_ha::Client {
    async fn entities(&self) -> Result<Vec<Entity>, Error> {
        self.entities().await
    }

    async fn render_template(&self, template: &str) -> Result<String, Error> {
        self.render_template(template).await
    }

    async fn entity_registry(&self) -> Result<Vec<RegistryEntity>, Error> {
        self.entity_registry().await
    }
}

impl<T: HomeAssistant + ?Sized> HomeAssistant for Arc<T> {
    fn entities(&self) -> impl Future<Output = Result<Vec<Entity>, Error>> + Send {
        (**self).entities()
    }

    fn render_template(
        &self,
        template: &str,
    ) -> impl Future<Output = Result<String, Error>> + Send {
        (**self).render_template(template)
    }

    fn entity_registry(&self) -> impl Future<Output = Result<Vec<RegistryEntity>, Error>> + Send {
        (**self).entity_registry()
    }
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub catalog: Arc<Catalog>,
    pub states_ok: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DiscoveryError {
    #[error("home assistant is not reachable")]
    Unavailable,
}

pub trait CatalogSource: Send + Sync {
    fn get(&self) -> Pin<Box<dyn Future<Output = Result<Snapshot, DiscoveryError>> + Send + '_>>;
}

pub struct Provider<H: HomeAssistant> {
    ha: H,
    rules: Rules,
    toggles: Vec<ToggleRule>,
    ttl: Duration,
    cache: tokio::sync::Mutex<Cache>,
}

#[derive(Default)]
struct Cache {
    known: Option<Arc<Catalog>>,
    answer: Option<(Result<Snapshot, DiscoveryError>, Instant)>,
}

struct Discovered {
    entries: Vec<catalog::Entry>,
    complete: bool,
}

impl<H: HomeAssistant> std::fmt::Debug for Provider<H> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Provider")
            .field("rules", &self.rules)
            .field("toggles", &self.toggles)
            .field("ttl", &self.ttl)
            .finish_non_exhaustive()
    }
}

impl<H: HomeAssistant> Provider<H> {
    #[must_use]
    pub fn new(ha: H, rules: Rules, toggles: Vec<ToggleRule>, ttl: Duration) -> Self {
        Self {
            ha,
            rules,
            toggles,
            ttl,
            cache: tokio::sync::Mutex::new(Cache::default()),
        }
    }

    async fn discover(&self) -> Result<Discovered, DiscoveryError> {
        let (entities, rooms, hidden, devices, registry, scenarios, profiles) = tokio::join!(
            self.ha.entities(),
            self.rooms(),
            self.hidden(),
            self.devices(),
            self.ha.entity_registry(),
            self.label_entities(&self.rules.scenario_label),
            self.label_entities(&self.rules.profile_label),
        );
        let entities = entities.map_err(|_error| DiscoveryError::Unavailable)?;
        let complete = hidden.is_some() && scenarios.is_some() && profiles.is_some();
        if !complete {
            tracing::warn!("could not read hidden flags or labels; the catalog is incomplete");
        }
        if rooms.is_none() || devices.is_none() {
            tracing::warn!("could not read areas or devices; rooms or device names stay empty");
        }
        let rooms = rooms.unwrap_or_default();
        let hidden = hidden.unwrap_or_default();
        let devices = devices.unwrap_or_default();
        let scenarios = scenarios.unwrap_or_default();
        let profiles = profiles.unwrap_or_default();
        let registry = registry
            .inspect_err(|error| {
                tracing::warn!(
                    %error,
                    "could not read the entity registry; entity roles stay unknown"
                );
            })
            .ok();

        let raws = entities
            .iter()
            .map(|entity| {
                let room = rooms
                    .iter()
                    .find(|(id, _)| id == &entity.entity_id)
                    .map(|(_, room)| room.clone())
                    .unwrap_or_default();
                let device = devices
                    .iter()
                    .find(|device| device.entity == entity.entity_id);
                let registry_entry = registry.as_ref().and_then(|entries| {
                    entries
                        .iter()
                        .find(|entry| entry.entity_id == entity.entity_id)
                });
                Raw {
                    entity: entity.entity_id.clone(),
                    state: entity.state.clone(),
                    name: entity.name().to_owned(),
                    icon: entity.icon().to_owned(),
                    device_class: entity
                        .attributes
                        .device_class
                        .as_deref()
                        .unwrap_or_default()
                        .to_owned(),
                    room,
                    device_id: device.map(|device| device.id.clone()).unwrap_or_default(),
                    device: device.map(|device| device.name.clone()).unwrap_or_default(),
                    role: registry_entry
                        .map(|entry| role_from_category(entry).to_owned())
                        .unwrap_or_default(),
                    hidden: hidden.iter().any(|id| id == &entity.entity_id),
                    scenario: scenarios.iter().any(|id| id == &entity.entity_id),
                    profile: profiles.iter().any(|id| id == &entity.entity_id),
                    light: light_of(entity),
                    volume_level: entity
                        .attributes
                        .other
                        .get("volume_level")
                        .and_then(serde_json::Value::as_f64),
                    volume_muted: entity
                        .attributes
                        .other
                        .get("is_volume_muted")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                }
            })
            .collect::<Vec<_>>();
        Ok(Discovered {
            entries: catalog::build_with_toggles(&raws, &self.rules, &self.toggles),
            complete,
        })
    }

    async fn rooms(&self) -> Option<Vec<(String, String)>> {
        let text = self
            .ha
            .render_template(&format!(
                "{{% for s in states if s.domain in {DOMAINS} %}}{{{{ s.entity_id }}}}|{{{{ area_name(s.entity_id) or '' }}}}\n{{% endfor %}}"
            ))
            .await
            .ok()?;
        Some(
            text.lines()
                .filter_map(|line| {
                    let (id, room) = line.trim().split_once('|')?;
                    let room = room.trim();
                    if room.is_empty() || room == "None" {
                        return None;
                    }
                    Some((id.to_owned(), room.to_owned()))
                })
                .collect(),
        )
    }

    async fn devices(&self) -> Option<Vec<DeviceRow>> {
        let text = self
            .ha
            .render_template(&format!(
                "{{% for s in states if s.domain in {DOMAINS} %}}\
                 {{% set d = device_id(s.entity_id) %}}\
                 {{{{ s.entity_id }}}}|{{{{ d or '' }}}}|\
                 {{{{ ((device_attr(d, 'name_by_user') or device_attr(d, 'name')) if d else '') or '' }}}}\n\
                 {{% endfor %}}"
            ))
            .await
            .ok()?;
        Some(
            text.lines()
                .filter_map(|line| {
                    let mut fields = line.trim().splitn(3, '|');
                    let entity = fields.next()?.trim();
                    if entity.is_empty() {
                        return None;
                    }
                    Some(DeviceRow {
                        entity: entity.to_owned(),
                        id: fields.next().unwrap_or_default().trim().to_owned(),
                        name: fields.next().unwrap_or_default().trim().to_owned(),
                    })
                })
                .collect(),
        )
    }

    async fn hidden(&self) -> Option<Vec<String>> {
        let text = self
            .ha
            .render_template(&format!(
                "{{% for s in states if s.domain in {DOMAINS} and is_hidden_entity(s.entity_id) %}}{{{{ s.entity_id }}}}\n{{% endfor %}}"
            ))
            .await
            .ok()?;
        Some(lines(&text))
    }

    async fn label_entities(&self, label: &str) -> Option<Vec<String>> {
        let text = self
            .ha
            .render_template(&format!(
                "{{{{ label_entities('{label}') | join('\\n') }}}}"
            ))
            .await
            .ok()?;
        Some(lines(&text))
    }
}

impl<H: HomeAssistant> CatalogSource for Provider<H> {
    fn get(&self) -> Pin<Box<dyn Future<Output = Result<Snapshot, DiscoveryError>> + Send + '_>> {
        Box::pin(async move { self.get_cached().await })
    }
}

impl<H: HomeAssistant> Provider<H> {
    async fn get_cached(&self) -> Result<Snapshot, DiscoveryError> {
        let mut cache = self.cache.lock().await;
        if let Some((answer, expires)) = &cache.answer
            && Instant::now() < *expires
        {
            return answer.clone();
        }
        let answer = self.refresh(&mut cache.known).await;
        cache.answer = Some((answer.clone(), Instant::now() + self.ttl));
        drop(cache);
        answer
    }

    async fn refresh(&self, known: &mut Option<Arc<Catalog>>) -> Result<Snapshot, DiscoveryError> {
        let discovered = self.discover().await;
        if let Ok(discovered) = discovered
            && (discovered.complete || known.is_none())
        {
            let catalog = Arc::new(Catalog::new(discovered.entries));
            if discovered.complete {
                *known = Some(Arc::clone(&catalog));
            }
            return Ok(Snapshot {
                catalog,
                states_ok: discovered.complete,
            });
        }
        let Some(catalog) = known else {
            return Err(DiscoveryError::Unavailable);
        };
        tracing::warn!("home assistant discovery failed; serving the last known catalog");
        Ok(Snapshot {
            catalog: Arc::new(catalog.mark_unavailable()),
            states_ok: false,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeviceRow {
    entity: String,
    id: String,
    name: String,
}

fn role_from_category(entry: &RegistryEntity) -> &'static str {
    match entry.entity_category.as_deref() {
        Some(category)
            if category.trim().eq_ignore_ascii_case("config")
                || category.trim().eq_ignore_ascii_case("diagnostic") =>
        {
            "setting"
        }
        _ => "primary",
    }
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

fn light_of(entity: &Entity) -> Option<Light> {
    if catalog::domain_of(&entity.entity_id) != "light" {
        return None;
    }
    let attributes = &entity.attributes;
    let (hue, saturation, has_hs) = match attributes.hs_color.as_deref() {
        Some([hue, saturation]) => (*hue, *saturation, true),
        _ => (0.0, 0.0, false),
    };
    Light::new(LightInput {
        color_modes: attributes.supported_color_modes.clone(),
        min_kelvin: int_of(attributes.min_color_temp_kelvin),
        max_kelvin: int_of(attributes.max_color_temp_kelvin),
        brightness: attributes
            .brightness
            .map_or(-1, |value| int_of(Some(value))),
        kelvin: int_of(attributes.color_temp_kelvin),
        hue,
        saturation,
        has_hs,
        color_mode: attributes.color_mode.clone().unwrap_or_default(),
        effects: attributes.effect_list.clone(),
    })
}

fn int_of(value: Option<f64>) -> i32 {
    #[allow(clippy::cast_possible_truncation)]
    value.map_or(0, |value| value as i32)
}

#[cfg(test)]
mod tests {
    use home_ha::{Entity, EntityAttributes};

    use super::*;

    fn entity(id: &str, friendly_name: &str) -> Entity {
        Entity {
            entity_id: id.to_owned(),
            state: "on".to_owned(),
            attributes: EntityAttributes {
                friendly_name: Some(friendly_name.to_owned()),
                ..EntityAttributes::default()
            },
        }
    }

    fn rules() -> Rules {
        Rules {
            scenario_label: "scenario".to_owned(),
            profile_label: "voice_profile".to_owned(),
            exclude: Vec::new(),
            station: catalog::test_station(),
        }
    }

    struct Fake {
        devices: Result<&'static str, ()>,
        registry: Result<Vec<RegistryEntity>, ()>,
    }

    impl HomeAssistant for Fake {
        async fn entities(&self) -> Result<Vec<Entity>, Error> {
            Ok(vec![
                entity("light.lamp", "Светильник  Light"),
                entity("switch.delay", "Светильник * yl-light delay-off"),
                entity("switch.mute", "Яндекс Станция Миди Mute microphones"),
            ])
        }

        async fn render_template(&self, template: &str) -> Result<String, Error> {
            if template.contains("device_attr") {
                return self.devices.map(str::to_owned).map_err(|()| Error::Status {
                    op: "render template",
                    status: 500,
                    message: String::new(),
                });
            }
            Ok(String::new())
        }

        async fn entity_registry(&self) -> Result<Vec<RegistryEntity>, Error> {
            self.registry.clone().map_err(|()| Error::Status {
                op: "read entity registry",
                status: 500,
                message: String::new(),
            })
        }
    }

    fn registry(rows: &[(&str, &str, Option<&str>)]) -> Vec<RegistryEntity> {
        rows.iter()
            .map(|(entity_id, device_id, category)| RegistryEntity {
                entity_id: (*entity_id).to_owned(),
                device_id: Some((*device_id).to_owned()),
                entity_category: category.map(str::to_owned),
            })
            .collect()
    }

    #[derive(Default)]
    struct Flaky {
        labels_down: std::sync::atomic::AtomicBool,
        reads: std::sync::atomic::AtomicUsize,
    }

    impl HomeAssistant for Flaky {
        async fn entities(&self) -> Result<Vec<Entity>, Error> {
            self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(20)).await;
            Ok(vec![entity("script.evening", "Evening")])
        }

        async fn render_template(&self, template: &str) -> Result<String, Error> {
            if !template.contains("label_entities('scenario')") {
                return Ok(String::new());
            }
            if self.labels_down.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(Error::Decode {
                    op: "render template",
                });
            }
            Ok("script.evening".to_owned())
        }
    }

    #[tokio::test]
    async fn a_failed_label_query_keeps_the_known_scripts() {
        let ha = Arc::new(Flaky::default());
        let provider = Provider::new(Arc::clone(&ha), rules(), Vec::new(), Duration::ZERO);
        let live = provider.get().await.expect("live");
        assert!(live.states_ok);
        assert!(live.catalog.lookup("script.evening").is_some());

        ha.labels_down
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let stale = provider.get().await.expect("stale");
        assert!(!stale.states_ok);
        assert!(stale.catalog.lookup("script.evening").is_some());
    }

    #[tokio::test]
    async fn parallel_requests_share_one_discovery() {
        let ha = Arc::new(Flaky::default());
        let provider = Provider::new(
            Arc::clone(&ha),
            rules(),
            Vec::new(),
            Duration::from_secs(60),
        );
        let (first, second, third) = tokio::join!(provider.get(), provider.get(), provider.get());
        assert!(first.is_ok() && second.is_ok() && third.is_ok());
        assert_eq!(ha.reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    const DEVICE_ROWS: &str = "light.lamp|dev-1|Светильник\n\
                               switch.delay|dev-1|Светильник\n\
                               switch.mute|dev-2|Яндекс Станция Миди\n";

    async fn entries(
        devices: Result<&'static str, ()>,
        registry: Result<Vec<RegistryEntity>, ()>,
    ) -> Vec<catalog::Entry> {
        let provider = Provider::new(
            Fake { devices, registry },
            rules(),
            Vec::new(),
            Duration::from_secs(0),
        );
        provider
            .get()
            .await
            .expect("snapshot")
            .catalog
            .entries()
            .to_vec()
    }

    #[tokio::test]
    async fn device_metadata_comes_from_the_template_and_roles_from_the_registry() {
        let entries = entries(
            Ok(DEVICE_ROWS),
            Ok(registry(&[
                ("light.lamp", "dev-1", None),
                ("switch.delay", "dev-1", Some("config")),
                ("switch.mute", "dev-2", None),
            ])),
        )
        .await;
        let lamp = entries
            .iter()
            .find(|entry| entry.id == "light.lamp")
            .expect("lamp");
        assert_eq!(lamp.title, "Light");
        assert_eq!(lamp.device_id, "dev-1");
        assert_eq!(lamp.device, "Светильник");
        assert_eq!(lamp.role, "primary");

        let delay = entries
            .iter()
            .find(|entry| entry.id == "switch.delay")
            .expect("delay-off");
        assert_eq!(delay.title, "yl-light delay-off");
        assert_eq!(delay.role, "setting");

        let mute = entries
            .iter()
            .find(|entry| entry.id == "switch.mute")
            .expect("mute");
        assert_eq!(mute.role, "primary");
    }

    #[tokio::test]
    async fn a_null_category_switch_next_to_a_light_is_a_setting() {
        let entries = entries(
            Ok(DEVICE_ROWS),
            Ok(registry(&[
                ("light.lamp", "dev-1", None),
                ("switch.delay", "dev-1", None),
            ])),
        )
        .await;
        let delay = entries
            .iter()
            .find(|entry| entry.id == "switch.delay")
            .expect("delay-off");
        assert_eq!(delay.role, "setting");
    }

    #[tokio::test]
    async fn a_failed_device_template_only_leaves_the_fields_empty() {
        let entries = entries(
            Err(()),
            Ok(registry(&[
                ("light.lamp", "dev-1", None),
                ("switch.delay", "dev-1", Some("config")),
                ("switch.mute", "dev-2", None),
            ])),
        )
        .await;
        assert_eq!(entries.len(), 3);
        for entry in &entries {
            assert!(entry.device_id.is_empty());
            assert!(entry.device.is_empty());
        }
        assert_eq!(
            entries
                .iter()
                .find(|entry| entry.id == "switch.delay")
                .expect("delay")
                .role,
            "setting"
        );
    }

    #[tokio::test]
    async fn a_registry_outage_leaves_roles_unknown_and_keeps_entities() {
        let entries = entries(Ok(DEVICE_ROWS), Err(())).await;
        assert_eq!(entries.len(), 3);
        for entry in &entries {
            assert!(entry.role.is_empty(), "{} got a role", entry.id);
        }
        assert_eq!(
            entries
                .iter()
                .find(|entry| entry.id == "switch.delay")
                .expect("delay")
                .title,
            "yl-light delay-off"
        );
    }

    #[test]
    fn effect_list_reaches_the_light_capabilities() {
        let mut lamp = entity("light.lamp", "Light");
        lamp.attributes.supported_color_modes = vec!["color_temp".to_owned()];
        lamp.attributes.effect_list = vec!["Day".to_owned(), "Night".to_owned()];
        let light = light_of(&lamp).expect("light");
        assert_eq!(light.effects, vec!["Day", "Night"]);
    }

    #[test]
    fn categories_map_to_roles() {
        let role = |category: Option<&str>| {
            role_from_category(&RegistryEntity {
                entity_id: "switch.x".to_owned(),
                device_id: None,
                entity_category: category.map(str::to_owned),
            })
        };
        assert_eq!(role(Some("config")), "setting");
        assert_eq!(role(Some("diagnostic")), "setting");
        assert_eq!(role(None), "primary");
        assert_eq!(role(Some("something")), "primary");
    }
}
