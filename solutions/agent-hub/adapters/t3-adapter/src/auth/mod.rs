mod keeper;
mod oauth;
mod pairing;
mod store;

use std::future::Future;

use home_secret::{Secret, Token};

use crate::t3::{Mode, T3Error};

pub use keeper::{TokenHandle, TokenKeeper};
pub use oauth::OAuthSignIn;
pub use pairing::PairingCommand;
pub use store::{FileTokenStore, TokenRecord};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    ReadOnly,
    UpTo(Mode),
}

impl Access {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::UpTo(mode) => mode.as_str(),
        }
    }

    #[must_use]
    pub const fn scopes(self) -> &'static [&'static str] {
        match self {
            Self::ReadOnly => &["orchestration:read"],
            Self::UpTo(_) => &["orchestration:read", "orchestration:operate"],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SignInError {
    #[error("the pairing command gave no code")]
    Pairing,
    #[error("the sign-in failed: {0}")]
    Server(#[from] T3Error),
    #[error("the sign-in answer does not belong to this request")]
    Mismatch,
    #[error("the token cannot be stored")]
    NotStored,
}

#[derive(Debug)]
pub struct IssuedToken {
    pub token: Token,
    pub lifetime_s: u32,
}

pub trait PairingCodes: Send + Sync + 'static {
    fn code(&self, access: Access) -> impl Future<Output = Result<Secret, SignInError>> + Send;
}

pub trait SignIn: Send + Sync + 'static {
    fn sign_in(&self) -> impl Future<Output = Result<IssuedToken, SignInError>> + Send;

    fn revoke(&self, token: &Token) -> impl Future<Output = Result<(), SignInError>> + Send;
}

pub trait TokenStore: Send + Sync + 'static {
    fn load(&self) -> std::io::Result<Option<TokenRecord>>;

    fn save(&self, record: &TokenRecord) -> std::io::Result<()>;
}
