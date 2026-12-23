use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use tokio::sync::{Mutex as AsyncMutex, mpsc};
use tracing::{debug, warn};
use zbus::{
    Connection, ObjectPath, OwnedObjectPath, OwnedVariant, Variant, object_server::SignalEmitter,
};

use crate::credentials::{CredentialField, Credentials};

pub const SERVICE_UUID: &str = "a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d";
pub const CHAR_SSID: &str = "a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c01";
pub const CHAR_PSK: &str = "a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c02";
pub const CHAR_TOKEN: &str = "a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c03";
pub const CHAR_COMMIT: &str = "a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c04";
pub const CHAR_STATUS: &str = "a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c05";
pub const APP_PATH: &str = "/com/station/gateway";
pub const ADV_PATH: &str = "/com/station/gateway/advertisement";
pub const SVC_PATH: &str = "/com/station/gateway/service0";
const CHAR_BASE: &str = "/com/station/gateway/service0/char";

#[rustfmt::skip] const CHARS: [(usize, &str, &[&str], Source); 5] = [
    (0, CHAR_SSID, &["read", "write"], Source::Credential(CredentialField::Ssid)),
    (1, CHAR_PSK, &["write"], Source::Credential(CredentialField::Psk)),
    (2, CHAR_TOKEN, &["write"], Source::Credential(CredentialField::Token)),
    (3, CHAR_COMMIT, &["write"], Source::Commit),
    (4, CHAR_STATUS, &["read", "notify"], Source::Status),
];

#[derive(Debug, zbus::DBusError)] #[zbus(prefix = "org.bluez.Error")] #[rustfmt::skip] pub enum BluezError { InvalidOffset, NotPermitted }

pub fn characteristic_path(index: usize) -> OwnedObjectPath {
    OwnedObjectPath::try_from(format!("{CHAR_BASE}{index}")).expect("valid characteristic path")
}

#[rustfmt::skip]
#[zbus::proxy(interface = "org.bluez.GattManager1", default_service = "org.bluez", default_path = "/org/bluez/hci0")]
trait GattManager1 {
    fn register_application(
        &self,
        application: ObjectPath<'_>,
        options: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<()>;
    fn unregister_application(&self, application: ObjectPath<'_>) -> zbus::Result<()>;
}

#[rustfmt::skip]
#[zbus::proxy(interface = "org.bluez.LEAdvertisingManager1", default_service = "org.bluez", default_path = "/org/bluez/hci0")]
trait LeAdvertisingManager1 {
    fn register_advertisement(
        &self,
        advertisement: ObjectPath<'_>,
        options: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<()>;
    fn unregister_advertisement(&self, advertisement: ObjectPath<'_>) -> zbus::Result<()>;
}

#[derive(Clone, Copy)] #[rustfmt::skip]
enum Source { Credential(CredentialField), Commit, Status }

#[rustfmt::skip]
struct Inner { index: usize, uuid: String, flags: Vec<String>, source: Source, credentials: Arc<Credentials>, commit: mpsc::Sender<Vec<u8>>, connection: Option<Connection>, value: Mutex<Vec<u8>>, notifying: AtomicBool }

#[derive(Clone)] #[rustfmt::skip]
pub(crate) struct Characteristic { inner: Arc<Inner> }

impl Characteristic {
    fn new(
        connection: Option<Connection>,
        (index, uuid, flags, source): (usize, &str, &[&str], Source),
        credentials: Arc<Credentials>,
        commit: mpsc::Sender<Vec<u8>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(Inner {
                index,
                uuid: uuid.to_string(),
                flags: flags.iter().map(|flag| (*flag).to_string()).collect(),
                source,
                credentials,
                commit,
                connection,
                value: Mutex::new(Vec::new()),
                notifying: AtomicBool::new(false),
            }),
        })
    }

    #[cfg(test)]
    pub(crate) fn detached_status() -> Arc<Self> {
        let (commit, _) = mpsc::channel(1);
        Self::new(None, CHARS[4], Arc::new(Credentials::default()), commit)
    }

    async fn emit(&self, value: &[u8]) {
        let Some(connection) = self.inner.connection.as_ref() else {
            return;
        };
        let Ok(emitter) = SignalEmitter::new(connection, characteristic_path(self.inner.index))
        else {
            return;
        };
        let changed = HashMap::from([("Value", Variant::from(value.to_vec()))]);
        if let Err(error) = emitter
            .emit(
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &("org.bluez.GattCharacteristic1", changed, Vec::<&str>::new()),
            )
            .await
        {
            warn!(%error, "PropertiesChanged");
        }
    }

    fn offset(options: &HashMap<String, OwnedVariant>) -> i64 {
        let Some(value) = options.get("offset") else {
            return 0;
        };
        u16::try_from(value.clone())
            .ok()
            .map(i64::from)
            .or_else(|| i32::try_from(value.clone()).ok().map(i64::from))
            .unwrap_or(0)
    }
}

#[zbus::interface(name = "org.bluez.GattCharacteristic1")]
impl Characteristic {
    #[zbus(property, name = "UUID")]
    fn prop_uuid(&self) -> String {
        self.inner.uuid.clone()
    }

    #[zbus(property, name = "Service")]
    fn prop_service(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(SVC_PATH).expect("valid service path")
    }

    #[zbus(property, name = "Flags")]
    fn prop_flags(&self) -> Vec<String> {
        self.inner.flags.clone()
    }

    #[zbus(property, name = "Value")]
    fn value(&self) -> Vec<u8> {
        match self.inner.source {
            Source::Credential(field) => self.inner.credentials.get(field),
            Source::Commit | Source::Status => self
                .inner
                .value
                .lock()
                .map_or_else(|_| Vec::new(), |value| value.clone()),
        }
    }

    #[zbus(property, name = "Notifying")]
    fn prop_notifying(&self) -> bool {
        self.inner.notifying.load(Ordering::SeqCst)
    }

    #[allow(clippy::needless_pass_by_value)]
    #[zbus(name = "ReadValue")]
    fn read_value(&self, options: HashMap<String, OwnedVariant>) -> Result<Vec<u8>, BluezError> {
        let value = self.value();
        let offset = Self::offset(&options);
        let offset = usize::try_from(offset).map_err(|_| BluezError::InvalidOffset)?;
        value
            .get(offset..)
            .map(<[u8]>::to_vec)
            .ok_or(BluezError::InvalidOffset)
    }

    #[zbus(name = "WriteValue")]
    async fn write_value(
        &self,
        value: Vec<u8>,
        options: HashMap<String, OwnedVariant>,
    ) -> Result<(), BluezError> {
        match self.inner.source {
            Source::Credential(field) => {
                let offset = usize::try_from(Self::offset(&options))
                    .map_err(|_| BluezError::InvalidOffset)?;
                if self.inner.credentials.write(field, &value, offset) {
                    Ok(())
                } else {
                    Err(BluezError::InvalidOffset)
                }
            }
            Source::Commit => self
                .inner
                .commit
                .send(value)
                .await
                .map_err(|_| BluezError::NotPermitted),
            Source::Status => Err(BluezError::NotPermitted),
        }
    }

    #[zbus(name = "StartNotify")]
    async fn start_notify(&self) -> Result<(), BluezError> {
        self.inner.notifying.store(true, Ordering::SeqCst);
        let value = self.value();
        self.emit(&value).await;
        Ok(())
    }

    #[zbus(name = "StopNotify")]
    fn stop_notify(&self) -> Result<(), BluezError> {
        self.inner.notifying.store(false, Ordering::SeqCst);
        Ok(())
    }
}

struct Service {
    characteristics: Vec<OwnedObjectPath>,
}

#[zbus::interface(name = "org.bluez.GattService1")]
impl Service {
    #[zbus(property, name = "UUID")]
    fn prop_uuid(&self) -> String {
        SERVICE_UUID.to_string()
    }

    #[zbus(property, name = "Primary")]
    fn prop_primary(&self) -> bool {
        true
    }

    #[zbus(property, name = "Characteristics")]
    fn prop_characteristics(&self) -> Vec<OwnedObjectPath> {
        self.characteristics.clone()
    }
}

struct Advertisement;

#[zbus::interface(name = "org.bluez.LEAdvertisement1")]
impl Advertisement {
    #[zbus(property, name = "Type")]
    fn prop_type(&self) -> String {
        "peripheral".to_string()
    }

    #[zbus(property, name = "ServiceUUIDs")]
    fn prop_service_uuids(&self) -> Vec<String> {
        vec![SERVICE_UUID.to_string()]
    }

    #[zbus(property, name = "LocalName")]
    fn prop_local_name(&self) -> String {
        "Station-Gateway".to_string()
    }

    #[zbus(name = "Release")]
    fn release(&self) {}
}

pub(crate) type BluezFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub(crate) trait Bluez: Send + Sync {
    fn owner(&self) -> BluezFuture<'_, Option<String>>;
    fn publish_service(&self) -> BluezFuture<'_, Result<Arc<Characteristic>>>;
    fn withdraw_service(&self) -> BluezFuture<'_, ()>;
    fn advertise(&self) -> BluezFuture<'_, Result<()>>;
    fn stop_advertising(&self) -> BluezFuture<'_, ()>;
}

#[derive(Default)]
struct Published {
    owner: Option<String>,
    status: Option<Arc<Characteristic>>,
}

pub struct Ble {
    bluez: Arc<dyn Bluez>,
    published: AsyncMutex<Published>,
    advertising: AtomicBool,
}

impl Ble {
    pub(crate) fn new(bluez: Arc<dyn Bluez>) -> Self {
        Self {
            bluez,
            published: AsyncMutex::default(),
            advertising: AtomicBool::new(false),
        }
    }

    pub(crate) fn advertising(&self) -> bool {
        self.advertising.load(Ordering::SeqCst)
    }

    pub(crate) async fn enable(&self) -> Result<()> {
        let mut published = self.published.lock().await;
        if self.advertising() {
            return Ok(());
        }
        if published.status.is_none() {
            let owner = self.bluez.owner().await;
            let status = self.bluez.publish_service().await?;
            *published = Published {
                owner,
                status: Some(status),
            };
        }
        drop(published);
        self.bluez.advertise().await?;
        self.advertising.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub(crate) async fn disable(&self) {
        let mut published = self.published.lock().await;
        if self.advertising.swap(false, Ordering::SeqCst) {
            self.bluez.stop_advertising().await;
        }
        if published.status.is_some() {
            self.bluez.withdraw_service().await;
        }
        *published = Published::default();
    }

    pub(crate) async fn forget_after_bluez_restart(&self) -> bool {
        let owner = self.published.lock().await.owner.clone();
        if owner.is_none() || owner == self.bluez.owner().await {
            return false;
        }
        self.disable().await;
        true
    }

    pub(crate) async fn notify_status(&self, value: &[u8]) {
        let status = self.published.lock().await.status.clone();
        if let Some(characteristic) = status {
            if let Ok(mut current) = characteristic.inner.value.lock() {
                current.clear();
                current.extend_from_slice(value);
            }
            if characteristic.inner.notifying.load(Ordering::SeqCst) {
                characteristic.emit(value).await;
            }
        }
    }
}

pub(crate) struct BluezBus {
    connection: Connection,
    credentials: Arc<Credentials>,
    commit: mpsc::Sender<Vec<u8>>,
}

impl BluezBus {
    pub(crate) const fn new(
        connection: Connection,
        credentials: Arc<Credentials>,
        commit: mpsc::Sender<Vec<u8>>,
    ) -> Self {
        Self {
            connection,
            credentials,
            commit,
        }
    }

    async fn export_service(&self) -> Result<Arc<Characteristic>> {
        let chars = CHARS.map(|spec| {
            Characteristic::new(
                Some(self.connection.clone()),
                spec,
                self.credentials.clone(),
                self.commit.clone(),
            )
        });
        let server = self.connection.object_server();
        for characteristic in &chars {
            server
                .at(
                    characteristic_path(characteristic.inner.index),
                    characteristic.as_ref().clone(),
                )
                .await
                .context("export characteristic")?;
        }
        server
            .at(
                object_path(SVC_PATH),
                Service {
                    characteristics: chars
                        .iter()
                        .map(|characteristic| characteristic_path(characteristic.inner.index))
                        .collect(),
                },
            )
            .await
            .context("export service")?;
        server
            .at(object_path(APP_PATH), zbus::fdo::ObjectManager)
            .await
            .context("export object manager")?;
        GattManager1Proxy::new(&self.connection)
            .await?
            .register_application(object_path(APP_PATH), HashMap::new())
            .await
            .context("RegisterApplication")?;
        let [.., status] = chars;
        Ok(status)
    }

    async fn make_connectable(&self) {
        if let Ok(properties) =
            zbus::fdo::PropertiesProxy::new(&self.connection, "org.bluez", "/org/bluez/hci0").await
            && let Ok(interface) = zbus::names::InterfaceName::try_from("org.bluez.Adapter1")
            && let Err(error) = properties
                .set(interface, "Connectable", &Variant::Bool(true))
                .await
        {
            warn!(%error, "set Connectable");
        }
    }

    async fn remove_advertisement(&self) {
        if let Err(error) = self
            .connection
            .object_server()
            .remove::<Advertisement, _>(object_path(ADV_PATH))
            .await
        {
            debug!(%error, "remove advertisement object");
        }
    }
}

impl Bluez for BluezBus {
    fn owner(&self) -> BluezFuture<'_, Option<String>> {
        Box::pin(async move {
            let bus = zbus::fdo::DBusProxy::new(&self.connection).await.ok()?;
            let name = zbus::names::BusName::try_from("org.bluez").ok()?;
            let owner = bus.get_name_owner(name).await.ok()?;
            Some(owner.to_string())
        })
    }

    fn publish_service(&self) -> BluezFuture<'_, Result<Arc<Characteristic>>> {
        Box::pin(async move {
            remove_gatt_objects(&self.connection).await;
            let exported = self.export_service().await;
            if exported.is_err() {
                remove_gatt_objects(&self.connection).await;
            }
            exported
        })
    }

    fn withdraw_service(&self) -> BluezFuture<'_, ()> {
        Box::pin(async move {
            match GattManager1Proxy::new(&self.connection).await {
                Ok(manager) => {
                    if let Err(error) = manager.unregister_application(object_path(APP_PATH)).await
                    {
                        warn!(%error, "UnregisterApplication");
                    }
                }
                Err(error) => warn!(%error, "GattManager1 proxy"),
            }
            remove_gatt_objects(&self.connection).await;
        })
    }

    fn advertise(&self) -> BluezFuture<'_, Result<()>> {
        Box::pin(async move {
            self.make_connectable().await;
            self.remove_advertisement().await;
            self.connection
                .object_server()
                .at(object_path(ADV_PATH), Advertisement)
                .await
                .context("export advertisement")?;
            LeAdvertisingManager1Proxy::new(&self.connection)
                .await?
                .register_advertisement(object_path(ADV_PATH), HashMap::new())
                .await
                .context("RegisterAdvertisement")
        })
    }

    fn stop_advertising(&self) -> BluezFuture<'_, ()> {
        Box::pin(async move {
            match LeAdvertisingManager1Proxy::new(&self.connection).await {
                Ok(manager) => {
                    if let Err(error) = manager
                        .unregister_advertisement(object_path(ADV_PATH))
                        .await
                    {
                        warn!(%error, "UnregisterAdvertisement");
                    }
                }
                Err(error) => warn!(%error, "LEAdvertisingManager1 proxy"),
            }
            self.remove_advertisement().await;
        })
    }
}

fn object_path(path: &str) -> ObjectPath<'_> {
    ObjectPath::try_from(path).expect("valid object path")
}

async fn remove_gatt_objects(connection: &Connection) {
    let server = connection.object_server();
    for index in 0..CHARS.len() {
        if let Err(error) = server
            .remove::<Characteristic, _>(characteristic_path(index))
            .await
        {
            debug!(%error, "remove characteristic object");
        }
    }
    if let Err(error) = server.remove::<Service, _>(object_path(SVC_PATH)).await {
        debug!(%error, "remove service object");
    }
    if let Err(error) = server
        .remove::<zbus::fdo::ObjectManager, _>(object_path(APP_PATH))
        .await
    {
        debug!(%error, "remove object manager");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::FakeBluez;

    fn characteristic(
        spec: (usize, &str, &[&str], Source),
    ) -> (
        Arc<Characteristic>,
        Arc<Credentials>,
        mpsc::Receiver<Vec<u8>>,
    ) {
        let credentials = Arc::new(Credentials::default());
        let (sender, receiver) = mpsc::channel(4);
        (
            Characteristic::new(None, spec, credentials.clone(), sender),
            credentials,
            receiver,
        )
    }

    fn ssid() -> (usize, &'static str, &'static [&'static str], Source) {
        CHARS[0]
    }

    fn offset(value: i32) -> HashMap<String, OwnedVariant> {
        HashMap::from([(
            "offset".to_string(),
            OwnedVariant::try_from(Variant::I32(value)).expect("owned value"),
        )])
    }

    #[tokio::test]
    async fn characteristic_read_write_offsets() {
        let (characteristic, _, _) = characteristic(ssid());
        characteristic
            .write_value(b"Home".to_vec(), HashMap::new())
            .await
            .expect("write initial");
        characteristic
            .write_value(b"WiFi".to_vec(), offset(4))
            .await
            .expect("write at offset");
        assert_eq!(characteristic.value(), b"HomeWiFi");
        assert_eq!(
            characteristic.read_value(offset(4)).expect("read offset"),
            b"WiFi"
        );
        assert!(characteristic.read_value(offset(99)).is_err());
        assert!(
            characteristic
                .write_value(b"x".to_vec(), offset(600))
                .await
                .is_err()
        );
        assert!(
            characteristic
                .write_value(b"x".to_vec(), offset(20))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn long_write_uses_uint16_offsets() {
        let (characteristic, _, _) = characteristic(CHARS[1]);
        characteristic
            .write_value(b"password".to_vec(), HashMap::new())
            .await
            .expect("first chunk");
        let offset8 = HashMap::from([(
            "offset".to_string(),
            OwnedVariant::try_from(Variant::U16(8)).expect("owned u16"),
        )]);
        characteristic
            .write_value(b"123".to_vec(), offset8.clone())
            .await
            .expect("second chunk");
        assert_eq!(characteristic.value(), b"password123");
        assert_eq!(characteristic.read_value(offset8).expect("read"), b"123");
        let past_end = HashMap::from([(
            "offset".to_string(),
            OwnedVariant::try_from(Variant::U16(20)).expect("owned u16"),
        )]);
        assert!(characteristic.read_value(past_end.clone()).is_err());
        assert!(
            characteristic
                .write_value(b"x".to_vec(), past_end)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn commit_writes_are_delivered_to_the_worker() {
        let (characteristic, _, mut receiver) = characteristic(CHARS[3]);
        characteristic
            .write_value(b"1".to_vec(), HashMap::new())
            .await
            .expect("commit");
        assert_eq!(receiver.recv().await, Some(b"1".to_vec()));
    }

    #[tokio::test]
    async fn commit_channel_closed_is_an_error() {
        let (characteristic, _, receiver) = characteristic(CHARS[3]);
        drop(receiver);
        assert!(
            characteristic
                .write_value(b"1".to_vec(), HashMap::new())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn status_notify_and_properties() {
        let (characteristic, _, _) = characteristic(CHARS[4]);
        characteristic.start_notify().await.expect("start notify");
        assert!(characteristic.prop_notifying());
        characteristic.stop_notify().expect("stop notify");
        assert!(!characteristic.prop_notifying());
        assert!(
            characteristic
                .write_value(b"x".to_vec(), HashMap::new())
                .await
                .is_err()
        );
        *characteristic.inner.value.lock().expect("value") = b"READY".to_vec();
        assert_eq!(characteristic.value(), b"READY");
        assert_eq!(characteristic.prop_flags(), vec!["read", "notify"]);
    }

    #[test]
    fn properties_match_the_bluez_contract() {
        let (characteristic, _, _) = characteristic(ssid());
        assert_eq!(characteristic.prop_uuid(), CHAR_SSID);
        assert_eq!(
            characteristic.prop_service(),
            OwnedObjectPath::try_from(SVC_PATH).expect("path")
        );
        let service = Service {
            characteristics: vec![characteristic_path(0)],
        };
        assert_eq!(service.prop_uuid(), SERVICE_UUID);
        assert!(service.prop_primary());
        assert_eq!(service.prop_characteristics().len(), 1);
        let advertisement = Advertisement;
        assert_eq!(advertisement.prop_local_name(), "Station-Gateway");
        assert_eq!(advertisement.prop_type(), "peripheral");
        assert_eq!(
            advertisement.prop_service_uuids(),
            vec![SERVICE_UUID.to_string()]
        );
        advertisement.release();
    }

    #[tokio::test]
    async fn a_rejected_service_is_published_again_before_advertising() {
        let bluez = Arc::new(FakeBluez::default());
        let ble = Ble::new(bluez.clone());
        bluez.reject_service(true);
        assert!(ble.enable().await.is_err());
        assert!(!ble.advertising());
        assert_eq!(bluez.take_calls(), ["publish"]);

        bluez.reject_service(false);
        ble.enable().await.expect("second attempt");
        assert!(ble.advertising());
        assert_eq!(bluez.take_calls(), ["publish", "advertise"]);

        ble.disable().await;
        assert!(!ble.advertising());
        assert_eq!(bluez.take_calls(), ["stop advertising", "withdraw"]);
    }

    #[tokio::test]
    async fn a_service_without_an_advertisement_is_withdrawn_on_disable() {
        let bluez = Arc::new(FakeBluez::default());
        let ble = Ble::new(bluez.clone());
        bluez.reject_advertisement(true);
        assert!(ble.enable().await.is_err());
        ble.disable().await;
        assert_eq!(bluez.take_calls(), ["publish", "advertise", "withdraw"]);
    }

    #[tokio::test]
    async fn only_a_new_bluez_owner_resets_the_registration() {
        let bluez = Arc::new(FakeBluez::default());
        let ble = Ble::new(bluez.clone());
        assert!(!ble.forget_after_bluez_restart().await);
        ble.enable().await.expect("enable");
        assert!(!ble.forget_after_bluez_restart().await);
        bluez.restart();
        assert!(ble.forget_after_bluez_restart().await);
        assert!(!ble.advertising());
        assert!(!ble.forget_after_bluez_restart().await);
    }

    #[test]
    fn characteristic_paths_are_stable() {
        assert_eq!(
            characteristic_path(4),
            OwnedObjectPath::try_from("/com/station/gateway/service0/char4").expect("path")
        );
    }
}
