use rand::rngs::StdRng;
use rand::{RngExt as _, SeedableRng as _};

use super::*;
use crate::adapter::{AdapterToGuard, GuardToAdapter};
use crate::channel::{ClientFrame, GuardFrame, OpenApp, StartTask, TaskRequest};
use crate::tunnel::{NodeFrame, RelayFrame};

const ROUNDS: usize = 20_000;

fn open_app() -> ClientFrame {
    ClientFrame {
        versions: buffa::MessageField::some(crate::contract::CHANNEL_VERSIONS.into()),
        request_id: 7,
        request: Some(
            OpenApp {
                app_id: "terminal".to_owned(),
                ..OpenApp::default()
            }
            .into(),
        ),
        ..ClientFrame::default()
    }
}

#[test]
fn a_frame_leaves_the_following_raw_bytes_alone() {
    let mut input = encode(&open_app()).expect("frame");
    let length = input.len();
    input.extend_from_slice(b"GET / HTTP/1.1\r\n");
    let frame = split(&input).expect("valid").expect("complete");
    assert_eq!(frame.consumed, length);
    assert_eq!(decode_body(frame.body), Ok(open_app()));
    assert_eq!(decode::<ClientFrame>(&input), Err(FrameError::Trailing));
}

#[test]
fn every_prefix_of_a_frame_asks_for_more() {
    let input = encode(&open_app()).expect("frame");
    for length in 0..input.len() {
        assert_eq!(split(&input[..length]), Ok(None));
        assert_eq!(
            decode::<ClientFrame>(&input[..length]),
            Err(FrameError::Truncated)
        );
    }
}

#[test]
fn the_length_is_checked_before_the_body_arrives() {
    let too_large = u32::try_from(MAX_FRAME_BYTES + 1).expect("length");
    assert_eq!(split(&too_large.to_be_bytes()), Err(FrameError::TooLarge));
    assert_eq!(split(&u32::MAX.to_be_bytes()), Err(FrameError::TooLarge));
    assert_eq!(split(&[0; 4]), Err(FrameError::Empty));
}

#[test]
fn a_message_that_is_empty_or_too_large_is_not_sent() {
    assert_eq!(encode(&ClientFrame::default()), Err(FrameError::Empty));
    let start = StartTask {
        text: "x".repeat(MAX_FRAME_BYTES),
        ..StartTask::default()
    };
    assert_eq!(encode(&start), Err(FrameError::TooLarge));
}

#[test]
fn the_longest_task_text_fits_into_a_frame() {
    let start = StartTask {
        alias: "x".repeat(crate::contract::MAX_NAME_BYTES),
        text: "x".repeat(crate::contract::MAX_TASK_TEXT_BYTES),
        idempotency_key: "x".repeat(crate::contract::MAX_IDEMPOTENCY_KEY_CHARS),
        ..StartTask::default()
    };
    let frame = ClientFrame {
        request: Some(
            TaskRequest {
                request: Some(start.into()),
                ..TaskRequest::default()
            }
            .into(),
        ),
        ..ClientFrame::default()
    };
    let bytes = encode(&frame).expect("frame");
    assert_eq!(decode(&bytes), Ok(frame));
}

fn survives<M: Message + PartialEq + std::fmt::Debug>(input: &[u8]) {
    let Ok(message) = decode::<M>(input) else {
        return;
    };
    match encode(&message) {
        Ok(encoded) => assert_eq!(decode(&encoded), Ok(message)),
        Err(error) => assert!(
            matches!(error, FrameError::Empty | FrameError::TooLarge),
            "{error}"
        ),
    }
}

fn check_all(input: &[u8]) {
    survives::<ClientFrame>(input);
    survives::<GuardFrame>(input);
    survives::<NodeFrame>(input);
    survives::<RelayFrame>(input);
    survives::<GuardToAdapter>(input);
    survives::<AdapterToGuard>(input);
}

#[test]
fn random_bodies_never_panic_and_accepted_ones_round_trip() {
    let mut random = StdRng::seed_from_u64(1);
    for _ in 0..ROUNDS {
        let length = random.random_range(1..200_usize);
        let mut input = u32::try_from(length)
            .expect("length")
            .to_be_bytes()
            .to_vec();
        input.extend((0..length).map(|_| random.random::<u8>()));
        check_all(&input);
    }
}

#[test]
fn mutated_frames_never_panic_and_accepted_ones_round_trip() {
    let mut random = StdRng::seed_from_u64(2);
    let original = encode(&open_app()).expect("frame");
    for _ in 0..ROUNDS {
        let mut input = original.clone();
        for _ in 0..random.random_range(1..4_usize) {
            let position = random.random_range(0..input.len());
            input[position] = random.random();
        }
        input.truncate(random.random_range(0..=input.len()));
        check_all(&input);
    }
}
