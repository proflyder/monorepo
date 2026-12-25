use x509_parser::asn1_rs::{Any, FromDer, Tag};
use x509_parser::oid_registry::Oid;

use crate::Error;
use crate::application::{ApplicationId, application_id};

const NO_AUTH_REQUIRED_TAG: u32 = 503;
const USER_AUTH_TYPE_TAG: u32 = 504;
const AUTH_TIMEOUT_TAG: u32 = 505;
const ORIGIN_TAG: u32 = 702;
const ROOT_OF_TRUST_TAG: u32 = 704;
const APPLICATION_ID_TAG: u32 = 709;
const ORIGIN_GENERATED: u32 = 0;
const BIOMETRIC_AUTHENTICATOR: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UserAuthenticator {
    None,
    Any,
    BiometricEachUse,
}

pub struct KeyDescription {
    pub security_level: u32,
    pub keymint_security_level: u32,
    pub challenge: Vec<u8>,
    pub enforced: Enforced,
    pub application: Option<ApplicationId>,
}

pub struct Enforced {
    pub verified_boot: &'static str,
    pub device_locked: bool,
    pub user_authentication: UserAuthenticator,
    pub generated: bool,
}

pub fn children<'a>(
    sequence: &'a x509_parser::asn1_rs::Sequence<'a>,
) -> Result<Vec<Any<'a>>, Error> {
    let mut rest: &'a [u8] = sequence.content.as_ref();
    let mut items = Vec::new();
    while !rest.is_empty() {
        let (next, item) = Any::from_der(rest).map_err(|_| Error::Extension)?;
        items.push(item);
        rest = next;
    }
    Ok(items)
}

pub fn attestation_oid() -> Oid<'static> {
    Oid::from(&[1, 3, 6, 1, 4, 1, 11129, 2, 1, 17]).expect("attestation OID")
}

pub fn key_description(value: &[u8]) -> Result<KeyDescription, Error> {
    let (_, root) = Any::from_der(value).map_err(|_| Error::Extension)?;
    let sequence = root.as_sequence().map_err(|_| Error::Extension)?;
    let items = children(&sequence)?;
    let mut items = items.into_iter();
    let _version = items
        .next()
        .ok_or(Error::Extension)?
        .as_u32()
        .map_err(|_| Error::Extension)?;
    let security_level = items
        .next()
        .ok_or(Error::Extension)?
        .as_enumerated()
        .map_err(|_| Error::Extension)?
        .0;
    let _keymint_version = items
        .next()
        .ok_or(Error::Extension)?
        .as_u32()
        .map_err(|_| Error::Extension)?;
    let keymint_security_level = items
        .next()
        .ok_or(Error::Extension)?
        .as_enumerated()
        .map_err(|_| Error::Extension)?
        .0;
    let challenge = items
        .next()
        .ok_or(Error::Extension)?
        .as_octetstring()
        .map_err(|_| Error::Extension)?
        .as_ref()
        .to_vec();
    let _unique_id = items.next().ok_or(Error::Extension)?;
    let software = items.next().ok_or(Error::Extension)?;
    let hardware = items.next().ok_or(Error::Extension)?;
    Ok(KeyDescription {
        security_level,
        keymint_security_level,
        challenge,
        enforced: hardware_enforced(&hardware)?,
        application: application(&software),
    })
}

fn application(software: &Any<'_>) -> Option<ApplicationId> {
    let list = software.as_sequence().ok()?;
    let items = children(&list).ok()?;
    let mut found = items
        .iter()
        .filter(|item| item.tag() == Tag(APPLICATION_ID_TAG));
    let item = found.next()?;
    if found.next().is_some() {
        return None;
    }
    let (_, inner) = Any::from_der(item.as_bytes()).ok()?;
    application_id(inner.as_octetstring().ok()?.as_ref())
}

fn hardware_enforced(list: &Any<'_>) -> Result<Enforced, Error> {
    let list = list.as_sequence().map_err(|_| Error::Extension)?;
    let mut enforced = Enforced {
        verified_boot: "unknown",
        device_locked: false,
        user_authentication: UserAuthenticator::None,
        generated: false,
    };
    let mut authentication_waived = false;
    let mut valid_for_a_time = false;
    let mut authenticators = 0;
    for item in children(&list)? {
        match item.tag() {
            Tag(NO_AUTH_REQUIRED_TAG) => authentication_waived = true,
            Tag(USER_AUTH_TYPE_TAG) => authenticators = tagged_integer(&item)?,
            Tag(AUTH_TIMEOUT_TAG) => valid_for_a_time = true,
            Tag(ORIGIN_TAG) => enforced.generated = tagged_integer(&item)? == ORIGIN_GENERATED,
            Tag(ROOT_OF_TRUST_TAG) => {
                (enforced.device_locked, enforced.verified_boot) = root_of_trust(&item)?;
            }
            _ => {}
        }
    }
    enforced.user_authentication = match authenticators {
        _ if authentication_waived => UserAuthenticator::None,
        0 => UserAuthenticator::None,
        BIOMETRIC_AUTHENTICATOR if !valid_for_a_time => UserAuthenticator::BiometricEachUse,
        _ => UserAuthenticator::Any,
    };
    Ok(enforced)
}

fn tagged_integer(item: &Any<'_>) -> Result<u32, Error> {
    let (_, inner) = Any::from_der(item.as_bytes()).map_err(|_| Error::Extension)?;
    inner.as_u32().map_err(|_| Error::Extension)
}

fn root_of_trust(item: &Any<'_>) -> Result<(bool, &'static str), Error> {
    let (_, inner) = Any::from_der(item.as_bytes()).map_err(|_| Error::Extension)?;
    let trust = inner.as_sequence().map_err(|_| Error::Extension)?;
    let mut parts = children(&trust)?.into_iter();
    let _boot_key = parts.next().ok_or(Error::Extension)?;
    let device_locked = parts
        .next()
        .ok_or(Error::Extension)?
        .as_bool()
        .map_err(|_| Error::Extension)?;
    let state = parts
        .next()
        .ok_or(Error::Extension)?
        .as_enumerated()
        .map_err(|_| Error::Extension)?
        .0;
    let verified_boot = match state {
        0 => "verified",
        1 => "self_signed",
        2 => "unverified",
        3 => "failed",
        _ => "unknown",
    };
    Ok((device_locked, verified_boot))
}
