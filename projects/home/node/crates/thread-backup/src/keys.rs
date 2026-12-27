use std::fmt;
use std::io::BufRead;
use std::str::FromStr;

use age::secrecy::ExposeSecret as _;
use anyhow::{anyhow, bail};
use zeroize::Zeroizing;

const PRIVATE: &str = "AGE-SECRET-KEY-";
const LONGEST_LINE: usize = 4096;

#[derive(Clone)]
pub struct PublicKey(age::pq::Recipient);

pub struct PrivateKey(age::pq::Identity);

impl PublicKey {
    pub(crate) fn recipient(&self) -> &dyn age::Recipient {
        &self.0
    }
}

impl fmt::Display for PublicKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl FromStr for PublicKey {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        if text.to_ascii_uppercase().contains(PRIVATE) {
            bail!("this is the private key: give only the public one, and make a new pair");
        }
        text.parse()
            .map(Self)
            .map_err(|error| anyhow!("this is not a public key of `backup keygen`: {error}"))
    }
}

impl PrivateKey {
    #[must_use]
    pub fn generate() -> Self {
        Self(age::pq::Identity::generate())
    }

    pub fn read(input: impl BufRead) -> anyhow::Result<Self> {
        let mut line = Zeroizing::new(String::with_capacity(LONGEST_LINE));
        input.take(LONGEST_LINE as u64).read_line(&mut line)?;
        line.parse()
    }

    #[must_use]
    pub fn public(&self) -> PublicKey {
        PublicKey(self.0.to_public())
    }

    #[must_use]
    pub fn text(&self) -> Zeroizing<String> {
        Zeroizing::new(self.0.to_string().expose_secret().to_owned())
    }

    pub(crate) fn identity(&self) -> &dyn age::Identity {
        &self.0
    }
}

impl FromStr for PrivateKey {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.trim()
            .parse()
            .map(Self)
            .map_err(|_| anyhow!("this is not a private key of `backup keygen`"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_survives_as_text_and_the_private_one_is_never_taken_for_the_public_one() {
        let key = PrivateKey::generate();
        let text = key.text();
        let again = PrivateKey::read(format!(" {}\nmore", *text).as_bytes()).expect("private");
        let public = key.public().to_string();
        assert_eq!(again.public().to_string(), public);
        assert_eq!(
            public.parse::<PublicKey>().expect("public").to_string(),
            public
        );
        for wrong in [text.as_str(), &text.to_lowercase(), "age1", ""] {
            let error = wrong
                .parse::<PublicKey>()
                .err()
                .expect("refused")
                .to_string();
            assert!(!error.contains(&text[PRIVATE.len()..]), "{error}");
        }
        let error = public.parse::<PrivateKey>().err().expect("refused");
        assert!(error.to_string().contains("not a private key"));
    }
}
