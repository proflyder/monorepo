use std::collections::BTreeSet;

use x509_parser::asn1_rs::{Any, FromDer};

use crate::Error;
use crate::description::children;

const DIGEST_BYTES: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplicationId {
    pub packages: BTreeSet<String>,
    pub signing_certificates: BTreeSet<[u8; DIGEST_BYTES]>,
}

impl ApplicationId {
    #[must_use]
    pub fn is_exactly(&self, package: &str, signing_certificate: &[u8; DIGEST_BYTES]) -> bool {
        self.packages.len() == 1
            && self.packages.contains(package)
            && self.signing_certificates.len() == 1
            && self.signing_certificates.contains(signing_certificate)
    }
}

pub fn application_id(value: &[u8]) -> Option<ApplicationId> {
    parse(value).ok()
}

fn parse(value: &[u8]) -> Result<ApplicationId, Error> {
    let (rest, root) = Any::from_der(value).map_err(|_| Error::Extension)?;
    let root = root.as_sequence().map_err(|_| Error::Extension)?;
    let [packages, digests] = &children(&root)?[..] else {
        return Err(Error::Extension);
    };
    if !rest.is_empty() {
        return Err(Error::Extension);
    }
    Ok(ApplicationId {
        packages: members(packages)?
            .iter()
            .map(package_name)
            .collect::<Result<_, _>>()?,
        signing_certificates: members(digests)?
            .iter()
            .map(digest)
            .collect::<Result<_, _>>()?,
    })
}

fn members<'a>(set: &'a Any<'a>) -> Result<Vec<Any<'a>>, Error> {
    set.tag()
        .assert_eq(x509_parser::asn1_rs::Tag::Set)
        .map_err(|_| Error::Extension)?;
    let mut rest = set.as_bytes();
    let mut items = Vec::new();
    while !rest.is_empty() {
        let (next, item) = Any::from_der(rest).map_err(|_| Error::Extension)?;
        items.push(item);
        rest = next;
    }
    Ok(items)
}

fn package_name(info: &Any<'_>) -> Result<String, Error> {
    let info = info.as_sequence().map_err(|_| Error::Extension)?;
    let items = children(&info)?;
    let name = items
        .first()
        .ok_or(Error::Extension)?
        .as_octetstring()
        .map_err(|_| Error::Extension)?;
    String::from_utf8(name.as_ref().to_vec()).map_err(|_| Error::Extension)
}

fn digest(item: &Any<'_>) -> Result<[u8; DIGEST_BYTES], Error> {
    let digest = item.as_octetstring().map_err(|_| Error::Extension)?;
    digest.as_ref().try_into().map_err(|_| Error::Extension)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACKAGE: &str = "org.example.app";

    fn item(tag: u8, body: &[u8]) -> Vec<u8> {
        let length = u8::try_from(body.len()).expect("a short item");
        [&[tag, length], body].concat()
    }

    fn encoded(packages: &[&str], digests: &[&[u8]]) -> Vec<u8> {
        let packages: Vec<u8> = packages
            .iter()
            .flat_map(|name| {
                item(
                    0x30,
                    &[item(0x04, name.as_bytes()), item(0x02, &[1])].concat(),
                )
            })
            .collect();
        let digests: Vec<u8> = digests
            .iter()
            .flat_map(|digest| item(0x04, digest))
            .collect();
        item(
            0x30,
            &[item(0x31, &packages), item(0x31, &digests)].concat(),
        )
    }

    #[test]
    fn only_the_one_package_with_the_one_certificate_matches() {
        let own = application_id(&encoded(&[PACKAGE], &[&[7; 32]])).expect("application");
        assert!(own.is_exactly(PACKAGE, &[7; 32]));
        assert!(!own.is_exactly("org.example", &[7; 32]));
        assert!(!own.is_exactly(PACKAGE, &[8; 32]));
        for shared in [
            encoded(&[PACKAGE, "org.other"], &[&[7; 32]]),
            encoded(&[PACKAGE], &[&[7; 32], &[8; 32]]),
            encoded(&[], &[&[7; 32]]),
            encoded(&[PACKAGE], &[]),
        ] {
            let shared = application_id(&shared).expect("application");
            assert!(!shared.is_exactly(PACKAGE, &[7; 32]));
        }
    }

    #[test]
    fn a_damaged_application_is_none() {
        let whole = encoded(&[PACKAGE], &[&[7; 32]]);
        for length in 0..whole.len() {
            assert_eq!(application_id(&whole[..length]), None);
        }
        assert_eq!(application_id(&[&whole[..], &[0]].concat()), None);
        assert_eq!(application_id(&encoded(&[PACKAGE], &[&[7; 31]])), None);
        for index in 0..whole.len() {
            for value in 0..=u8::MAX {
                let mut changed = whole.clone();
                changed[index] = value;
                let _ = application_id(&changed);
            }
        }
    }
}
