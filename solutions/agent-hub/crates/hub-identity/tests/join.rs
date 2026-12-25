use hub_identity::join::{JoinError, prove, verify};
use hub_identity::signer::Signer as _;
use hub_protocol::key::NodeId;
use hub_testing::signer;

const TOKEN: [u8; 32] = [3; 32];
const EXPORTER: [u8; 32] = [4; 32];

#[test]
fn a_join_proof_holds_only_for_its_connection_key_and_token() {
    let node = signer(1);
    let tunnel = signer(2).public_key().digest();
    let proof = prove(&node, tunnel, &TOKEN, &EXPORTER).expect("proof");
    let verified = verify(&proof, tunnel, &EXPORTER).expect("verified");
    assert_eq!(verified.node, NodeId::from(node.public_key().digest()));

    let other_tunnel = signer(5).public_key().digest();
    assert_eq!(verify(&proof, other_tunnel, &EXPORTER), Err(JoinError));
    assert_eq!(verify(&proof, tunnel, &[9; 32]), Err(JoinError));

    let mut swapped_token = proof.clone();
    swapped_token.token = vec![9; 32];
    let mut stolen_identity = proof.clone();
    stolen_identity.node_public_key = signer(6).public_key().spki().to_vec();
    let mut forged = proof;
    forged.signature = signer(6).sign_der(&forged.statement).expect("signature");
    for proof in [swapped_token, stolen_identity, forged] {
        assert_eq!(verify(&proof, tunnel, &EXPORTER), Err(JoinError));
    }
}
