use sha2::{Digest as _, Sha256};

use hub_protocol::contract::{EXPORTER_BYTES, JOIN_PAYLOAD_TYPE, JOIN_TOKEN_BYTES};
use hub_protocol::dsse::pre_authentication_encoding;
use hub_protocol::key::{KeyDigest, NodeId, PublicKey};
use hub_protocol::statement::JoinTerms;
use hub_protocol::tunnel::JoinProof;

use crate::signer::{Signer, SignerError};
use crate::verifies;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the join proof does not hold for this connection")]
pub struct JoinError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedJoin {
    pub node: NodeId,
    pub token_sha256: [u8; 32],
}

pub fn prove(
    node_key: &impl Signer,
    tunnel_key: KeyDigest,
    token: &[u8; JOIN_TOKEN_BYTES],
    tls_exporter: &[u8; EXPORTER_BYTES],
) -> Result<JoinProof, SignerError> {
    let statement = JoinTerms {
        node: NodeId::from(node_key.public_key().digest()),
        tunnel_key,
        token_sha256: Sha256::digest(token).into(),
        tls_exporter: *tls_exporter,
    }
    .encode();
    let signed = pre_authentication_encoding(JOIN_PAYLOAD_TYPE, &statement);
    Ok(JoinProof {
        token: token.to_vec(),
        node_public_key: node_key.public_key().spki().to_vec(),
        signature: node_key.sign_der(&signed)?,
        statement,
        ..JoinProof::default()
    })
}

pub fn verify(
    proof: &JoinProof,
    tunnel_key: KeyDigest,
    tls_exporter: &[u8; EXPORTER_BYTES],
) -> Result<VerifiedJoin, JoinError> {
    let key = PublicKey::from_spki(&proof.node_public_key).map_err(|_| JoinError)?;
    let terms = JoinTerms::decode(&proof.statement).map_err(|_| JoinError)?;
    let token_sha256: [u8; 32] = Sha256::digest(&proof.token).into();
    let signed = pre_authentication_encoding(JOIN_PAYLOAD_TYPE, &proof.statement);
    let holds = proof.token.len() == JOIN_TOKEN_BYTES
        && terms.node == NodeId::from(key.digest())
        && terms.tunnel_key == tunnel_key
        && terms.token_sha256 == token_sha256
        && terms.tls_exporter == *tls_exporter
        && verifies(&key, &signed, &proof.signature);
    if holds {
        Ok(VerifiedJoin {
            node: terms.node,
            token_sha256,
        })
    } else {
        Err(JoinError)
    }
}
