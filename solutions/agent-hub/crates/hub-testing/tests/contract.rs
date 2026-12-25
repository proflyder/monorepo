use hub_identity::approval::verify;
use hub_identity::signer::ApprovalSigner as _;
use hub_protocol::channel::{ClientFrame, GuardFrame, SignedEnvelope};
use hub_protocol::common::VersionRange;
use hub_protocol::enrolment::Invite;
use hub_protocol::frame::{self, FrameError};
use hub_protocol::statement::GrantTerms;
use hub_protocol::tunnel::{NodeFrame, RelayFrame};
use hub_protocol::version::Versions;
use hub_testing::{TestApproval, fixtures};
use serde_json::Value;

fn committed() -> Value {
    serde_json::from_str(include_str!("../../../testdata/contract/hub-v2.json")).expect("JSON")
}

fn cases<'a>(contract: &'a Value, name: &str) -> &'a [Value] {
    let cases = contract[name].as_array().expect("a list of cases");
    assert!(!cases.is_empty(), "{name}");
    cases
}

fn bytes(case: &Value, field: &str) -> Vec<u8> {
    hex::decode(case[field].as_str().expect("text")).expect("hex")
}

fn number(value: &Value) -> u32 {
    u32::try_from(value.as_u64().expect("number")).expect("range")
}

fn decode_frame(message: &str, input: &[u8]) -> Result<Vec<u8>, FrameError> {
    match message {
        "ClientFrame" => frame::decode::<ClientFrame>(input).and_then(|it| frame::encode(&it)),
        "GuardFrame" => frame::decode::<GuardFrame>(input).and_then(|it| frame::encode(&it)),
        "NodeFrame" => frame::decode::<NodeFrame>(input).and_then(|it| frame::encode(&it)),
        "RelayFrame" => frame::decode::<RelayFrame>(input).and_then(|it| frame::encode(&it)),
        other => panic!("{other}"),
    }
}

#[test]
fn the_committed_fixtures_match_the_code() {
    assert_eq!(
        committed(),
        fixtures::contract(),
        "regenerate testdata/contract/hub-v2.json with the contract_fixtures example"
    );
}

#[test]
fn committed_frames_decode_and_bad_ones_are_refused() {
    let contract = committed();
    for case in cases(&contract, "frames") {
        let input = bytes(case, "frame");
        let message = case["message"].as_str().expect("message");
        assert_eq!(decode_frame(message, &input), Ok(input), "{case}");
    }
    for case in cases(&contract, "rejected_frames") {
        let error = decode_frame("ClientFrame", &bytes(case, "frame")).expect_err("refused");
        assert_eq!(format!("{error:?}"), case["error"], "{case}");
    }
}

#[test]
fn committed_statements_and_invites_are_judged_as_recorded() {
    let contract = committed();
    let payload = bytes(&contract["statement"], "payload");
    assert_eq!(GrantTerms::decode(&payload), Ok(fixtures::terms()));
    for case in cases(&contract, "rejected_statements") {
        assert!(
            GrantTerms::decode(&bytes(case, "payload")).is_err(),
            "{case}"
        );
    }
    let invite = contract["enrolment"]["invite"].as_str().expect("invite");
    assert_eq!(Invite::parse(invite).expect("invite").to_text(), invite);
    for case in cases(&contract["enrolment"], "rejected_invites") {
        assert!(
            Invite::parse(case.as_str().expect("text")).is_err(),
            "{case}"
        );
    }
}

#[test]
fn committed_envelopes_verify_as_recorded() {
    let contract = committed();
    let ecdsa = TestApproval::ecdsa(13);
    let webauthn = TestApproval::webauthn(13);
    let issued = fixtures::statement();
    for case in cases(&contract, "envelopes") {
        let envelope: SignedEnvelope = frame::decode_body(&bytes(case, "envelope")).expect("bytes");
        let name = case["name"].as_str().expect("name");
        let (key, other) = if name.starts_with("webauthn") {
            (&webauthn, &ecdsa)
        } else {
            (&ecdsa, &webauthn)
        };
        let accepted = verify(&envelope, &issued, key.key()).is_ok();
        assert_eq!(accepted, case["valid"], "{name}");
        assert!(verify(&envelope, &issued, other.key()).is_err(), "{name}");
    }
}

#[test]
fn committed_version_ranges_negotiate_as_recorded() {
    for case in cases(&committed(), "versions") {
        let peer = VersionRange {
            min: number(&case["theirs"][0]),
            max: number(&case["theirs"][1]),
            ..VersionRange::default()
        };
        let ours = Versions::new(number(&case["ours"][0]), number(&case["ours"][1]));
        let version = ours.negotiate(Some(&peer)).ok();
        assert_eq!(serde_json::json!(version), case["version"], "{case}");
    }
}
