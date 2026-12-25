use std::sync::Arc;
use std::time::SystemTime;

use buffa::MessageField;
use hub_identity::join;
use hub_protocol::contract::{EXPORTER_BYTES, TUNNEL_VERSIONS};
use hub_protocol::key::{KeyDigest, NodeId};
use hub_protocol::tunnel::{Error, ErrorCode, NodeHello};

use crate::store::{JoinOutcome, Store};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Admitted {
    pub node: NodeId,
    pub version: u32,
}

pub struct Admission {
    store: Arc<Store>,
    max_nodes: u32,
}

impl Admission {
    #[must_use]
    pub const fn new(store: Arc<Store>, max_nodes: u32) -> Self {
        Self { store, max_nodes }
    }

    pub async fn admit(
        &self,
        hello: &NodeHello,
        tunnel_key: KeyDigest,
        exporter: &[u8; EXPORTER_BYTES],
        now: SystemTime,
    ) -> Result<Admitted, ErrorCode> {
        let version = TUNNEL_VERSIONS
            .negotiate(hello.versions.as_option())
            .map_err(|_| ErrorCode::ERROR_CODE_VERSION_UNSUPPORTED)?;
        let node =
            NodeId::parse(&hello.node_id).map_err(|_| ErrorCode::ERROR_CODE_PROTOCOL_VIOLATION)?;
        let registered = self
            .store
            .is_registered(&node, tunnel_key)
            .await
            .map_err(|error| internal(&error))?;
        if !registered {
            self.join(&node, hello, tunnel_key, exporter, now).await?;
        }
        Ok(Admitted { node, version })
    }

    async fn join(
        &self,
        node: &NodeId,
        hello: &NodeHello,
        tunnel_key: KeyDigest,
        exporter: &[u8; EXPORTER_BYTES],
        now: SystemTime,
    ) -> Result<(), ErrorCode> {
        let proof = hello
            .join
            .as_option()
            .ok_or(ErrorCode::ERROR_CODE_JOIN_REQUIRED)?;
        let verified = join::verify(proof, tunnel_key, exporter)
            .map_err(|_| ErrorCode::ERROR_CODE_JOIN_REFUSED)?;
        if verified.node != *node {
            return Err(ErrorCode::ERROR_CODE_NODE_ID_MISMATCH);
        }
        let outcome = self
            .store
            .join(verified, tunnel_key, self.max_nodes, now)
            .await
            .map_err(|error| internal(&error))?;
        match outcome {
            JoinOutcome::Joined => Ok(()),
            JoinOutcome::TokenRefused => Err(ErrorCode::ERROR_CODE_JOIN_REFUSED),
            JoinOutcome::NodeLimit => Err(ErrorCode::ERROR_CODE_NODE_LIMIT),
        }
    }
}

fn internal(error: &home_sqlite::SqliteError) -> ErrorCode {
    tracing::error!(%error, "the node registry failed");
    ErrorCode::ERROR_CODE_INTERNAL
}

#[must_use]
pub fn refusal(code: ErrorCode) -> Error {
    let supported = if code == ErrorCode::ERROR_CODE_VERSION_UNSUPPORTED {
        MessageField::some(TUNNEL_VERSIONS.into())
    } else {
        MessageField::none()
    };
    Error {
        code: code.into(),
        supported,
        ..Error::default()
    }
}

#[cfg(test)]
mod tests {
    use hub_identity::signer::Signer as _;
    use hub_protocol::common::VersionRange;
    use hub_testing::signer;
    use sha2::{Digest as _, Sha256};

    use super::*;

    const TOKEN: [u8; 32] = [7; 32];
    const EXPORTER: [u8; 32] = [8; 32];

    fn hello(claimed: u8, key: u8, tunnel: u8) -> NodeHello {
        let proof = join::prove(
            &signer(key),
            signer(tunnel).public_key().digest(),
            &TOKEN,
            &EXPORTER,
        )
        .expect("proof");
        NodeHello {
            versions: MessageField::some(TUNNEL_VERSIONS.into()),
            node_id: NodeId::from(signer(claimed).public_key().digest()).to_string(),
            join: MessageField::some(proof),
            ..NodeHello::default()
        }
    }

    async fn admission() -> Admission {
        let store = Store::open_in_memory().expect("store");
        let digest = Sha256::digest(TOKEN).into();
        assert!(
            store
                .add_token(digest, SystemTime::now())
                .await
                .expect("token")
        );
        Admission::new(Arc::new(store), 8)
    }

    async fn admit(
        admission: &Admission,
        hello: &NodeHello,
        tunnel: u8,
        exporter: &[u8; 32],
    ) -> Result<Admitted, ErrorCode> {
        let tunnel_key = signer(tunnel).public_key().digest();
        admission
            .admit(hello, tunnel_key, exporter, SystemTime::now())
            .await
    }

    #[tokio::test]
    async fn a_joined_node_needs_its_tunnel_key_and_no_token() {
        let admission = admission().await;
        assert!(
            admit(&admission, &hello(1, 1, 2), 2, &EXPORTER)
                .await
                .is_ok()
        );
        let mut later = hello(1, 1, 2);
        later.join = MessageField::none();
        assert!(admit(&admission, &later, 2, &[9; 32]).await.is_ok());
        assert_eq!(
            admit(&admission, &later, 3, &EXPORTER).await,
            Err(ErrorCode::ERROR_CODE_JOIN_REQUIRED)
        );
        assert_eq!(
            admit(&admission, &hello(4, 4, 5), 5, &EXPORTER).await,
            Err(ErrorCode::ERROR_CODE_JOIN_REFUSED)
        );
    }

    #[tokio::test]
    async fn a_refused_proof_does_not_use_up_the_token() {
        let admission = admission().await;
        assert_eq!(
            admit(&admission, &hello(1, 6, 2), 2, &EXPORTER).await,
            Err(ErrorCode::ERROR_CODE_NODE_ID_MISMATCH)
        );
        for (tunnel, exporter) in [(3, EXPORTER), (2, [9; 32])] {
            assert_eq!(
                admit(&admission, &hello(1, 1, 2), tunnel, &exporter).await,
                Err(ErrorCode::ERROR_CODE_JOIN_REFUSED)
            );
        }
        assert!(
            admit(&admission, &hello(1, 1, 2), 2, &EXPORTER)
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn a_node_without_a_common_version_learns_the_range() {
        let admission = admission().await;
        let mut hello = hello(1, 1, 2);
        hello.versions = MessageField::some(VersionRange {
            min: 9,
            max: 9,
            ..VersionRange::default()
        });
        let code = ErrorCode::ERROR_CODE_VERSION_UNSUPPORTED;
        assert_eq!(admit(&admission, &hello, 2, &EXPORTER).await, Err(code));
        assert!(refusal(code).supported.as_option().is_some());
    }
}
